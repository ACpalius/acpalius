#!/usr/bin/env bash
# Prepare a blank Ubuntu 24.04 server for ACpalius development and smoke tests.
#
#   sudo ./scripts/dev-setup-ubuntu.sh [--php 8.3|8.4] [--with-rust]
#       [--with-mariadb] [--with-postgresql] [--with-redis] [--with-varnish]
#       [--with-crowdsec] [--with-ftp] [--with-maldet]
#
# Database engines, Redis and Varnish are installed only when asked for; the panel offers
# only what is installed. --with-rust also installs rustup for the user who ran
# sudo, to build here. Safe to run again, also to add an engine later.
set -euo pipefail

PHP=8.3
WITH_RUST=0
WITH_MARIADB=0
WITH_POSTGRESQL=0
WITH_REDIS=0
WITH_VARNISH=0
WITH_CROWDSEC=0
WITH_FTP=0
WITH_MALDET=0
while [ $# -gt 0 ]; do
  case "$1" in
    --php) PHP="${2:-}"; shift 2 ;;
    --with-rust) WITH_RUST=1; shift ;;
    --with-mariadb) WITH_MARIADB=1; shift ;;
    --with-postgresql) WITH_POSTGRESQL=1; shift ;;
    --with-redis) WITH_REDIS=1; shift ;;
    --with-varnish) WITH_VARNISH=1; shift ;;
    --with-crowdsec) WITH_CROWDSEC=1; shift ;;
    --with-ftp) WITH_FTP=1; shift ;;
    --with-maldet) WITH_MALDET=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n==> %s\n' "$*"; }

case "$PHP" in 8.3 | 8.4) ;; *) die "--php must be 8.3 or 8.4" ;; esac
[ "$(id -u)" -eq 0 ] || die "run with sudo"
[ -d /run/systemd/system ] || die "systemd is not running"
# shellcheck source=/dev/null
. /etc/os-release
[ "$ID" = ubuntu ] && [ "$VERSION_ID" = 24.04 ] || die "Ubuntu 24.04 is required, found $PRETTY_NAME"
for conflicting in nginx apache2; do
  ! systemctl is-active --quiet "$conflicting" || die "$conflicting is running; this script is for a blank server"
done

export DEBIAN_FRONTEND=noninteractive

step "OpenResty APT repository"
# Wait for the package lock a fresh server holds during its first-boot updates.
printf 'DPkg::Lock::Timeout "900";\n' >/etc/apt/apt.conf.d/99acpalius-lock-wait
apt-get update
apt-get install -y --no-install-recommends wget curl git gnupg ca-certificates lsb-release
wget -qO - https://openresty.org/package/pubkey.gpg |
  gpg --dearmor --yes -o /usr/share/keyrings/openresty.gpg
arch="$(dpkg --print-architecture)"
case "$arch" in
  amd64) repo=https://openresty.org/package/ubuntu ;;
  arm64) repo=https://openresty.org/package/arm64/ubuntu ;;
  *) die "unsupported architecture: $arch" ;;
esac
echo "deb [arch=$arch signed-by=/usr/share/keyrings/openresty.gpg] $repo $(lsb_release -sc) main" \
  >/etc/apt/sources.list.d/openresty.list

# The panel installs other PHP versions on request, from ppa:ondrej/php; it
# needs add-apt-repository for that.
apt-get install -y --no-install-recommends software-properties-common
if [ "$PHP" = 8.4 ]; then
  step "PHP 8.4 repository (ppa:ondrej/php)"
  add-apt-repository -y ppa:ondrej/php
fi

step "Packages"
apt-get update
apt-get install -y openresty "php${PHP}-fpm" "php${PHP}-zip" openssh-server openssh-client sshpass \
  acl socat sqlite3 logrotate build-essential nftables openssl quota
engines=()
[ "$WITH_MARIADB" -eq 0 ] || engines+=(mariadb-server)
[ "$WITH_POSTGRESQL" -eq 0 ] || engines+=(postgresql)
[ "$WITH_REDIS" -eq 0 ] || engines+=(redis-server memcached)
[ "$WITH_VARNISH" -eq 0 ] || engines+=(varnish)
[ "$WITH_CROWDSEC" -eq 0 ] || engines+=(crowdsec)
[ "$WITH_FTP" -eq 0 ] || engines+=(pure-ftpd)
[ "${#engines[@]}" -eq 0 ] || apt-get install -y "${engines[@]}"
# CrowdSec only detects; the bouncer is what drops the banned addresses. In a
# step of its own: it registers itself only with a CrowdSec already set up.
if [ "$WITH_CROWDSEC" -eq 1 ]; then
  apt-get install -y crowdsec-firewall-bouncer && systemctl enable --now crowdsec-firewall-bouncer ||
    echo "WARNING: the CrowdSec bouncer could not be started; bans are listed but nothing is blocked" >&2
fi
# PHP needs a client for every engine here, also one from an earlier run.
extensions=()
[ ! -x /usr/sbin/mariadbd ] || extensions+=("php${PHP}-mysql")
! compgen -G '/usr/lib/postgresql/*/bin/postgres' >/dev/null || extensions+=("php${PHP}-pgsql")
[ ! -x /usr/bin/redis-server ] || extensions+=("php${PHP}-redis")
[ ! -x /usr/bin/memcached ] || extensions+=("php${PHP}-memcached")
[ "${#extensions[@]}" -eq 0 ] || apt-get install -y "${extensions[@]}"

step "Services"
# Every site gets its own FPM unit; the distribution's shared pool is not used.
systemctl disable --now "php${PHP}-fpm"
systemctl enable --now openresty
[ "$WITH_MARIADB" -eq 0 ] || systemctl enable --now mariadb
[ "$WITH_POSTGRESQL" -eq 0 ] || systemctl enable --now postgresql
# Every site gets its own Redis; a shared one must never run.
if [ "$WITH_REDIS" -eq 1 ] && [ "$(systemctl is-enabled redis-server 2>/dev/null)" != masked ]; then
  systemctl disable --now redis-server
  systemctl mask redis-server
fi
# The same for Memcached: the package starts a shared one on 127.0.0.1.
if [ "$WITH_REDIS" -eq 1 ] && [ "$(systemctl is-enabled memcached 2>/dev/null)" != masked ]; then
  systemctl disable --now memcached
  systemctl mask memcached
fi
# The package listens on a public port. The daemon gives Varnish its own unit
# settings (Unix sockets only) and starts it.
if [ "$WITH_VARNISH" -eq 1 ] && [ ! -f /etc/systemd/system/varnish.service.d/acpalius.conf ]; then
  systemctl disable --now varnish varnishncsa
  systemctl reset-failed varnish varnishncsa 2>/dev/null || true
fi
# The package starts a server with its own defaults on port 21. The daemon
# configures it and starts it only when an administrator turns FTP on.
ftp_state=$(sqlite3 /var/lib/acpalius/state.db "SELECT value FROM settings WHERE name = 'ftp'" 2>/dev/null || true)
if [ "$WITH_FTP" -eq 1 ] && [ "$ftp_state" != on ]; then
  systemctl disable --now pure-ftpd 2>/dev/null || true
fi
# Linux Malware Detect, for the malware scans of the panel. Only its scanner is
# used: the panel's daemon runs it and schedules it, so the cron job and the
# monitor service it installs are removed. A failed download does not stop the
# installation; the panel then says the scanner is missing.
if [ "$WITH_MALDET" -eq 1 ] && [ ! -x /usr/local/sbin/maldet ]; then
  step "Linux Malware Detect"
  maldet_tmp="$(mktemp -d)"
  # A fixed release, held to its commit: nothing else is run as root.
  maldet_tag=1.6.6.1
  maldet_commit=77d2712c48bf91735ce6d9633e2e90723300b52d
  if git clone -q --depth 1 --branch "$maldet_tag" \
       https://github.com/rfxn/linux-malware-detect "$maldet_tmp/maldet" &&
     [ "$(git -C "$maldet_tmp/maldet" rev-parse HEAD)" = "$maldet_commit" ] &&
     (cd "$maldet_tmp/maldet" && ./install.sh); then
    echo "Linux Malware Detect is installed"
  else
    echo "WARNING: Linux Malware Detect could not be installed; malware scans stay unavailable" >&2
  fi
  rm -rf "$maldet_tmp"
fi
rm -f /etc/cron.daily/maldet /etc/cron.d/maldet_pub
systemctl disable --now maldet 2>/dev/null || true

# Sites that already run load new PHP extensions.
[ "${#extensions[@]}" -eq 0 ] || systemctl try-restart 'acpalius-fpm-*.service'
# Ubuntu 24.04 starts sshd through its socket; keep that unless it already runs.
systemctl is-active --quiet ssh || systemctl enable --now ssh.socket

conf=/usr/local/openresty/nginx/conf/nginx.conf
[ -e "$conf.dist" ] || cp -p "$conf" "$conf.dist"

step "Group and directories"
getent group acpalius >/dev/null || groupadd --system acpalius
install -d -o root -g root -m 0755 /etc/acpalius /etc/acpalius/openresty \
  /etc/acpalius/openresty/sites /etc/acpalius/php /etc/acpalius/redis \
  /etc/acpalius/ssh /etc/acpalius/ssh/keys
# setgid and sticky: the panel writes the database but cannot replace it.
install -d -o root -g acpalius -m 3770 /var/lib/acpalius
install -d -o root -g root -m 0750 /var/log/acpalius
setfacl -m u:www-data:x /var/log/acpalius

if [ "$WITH_RUST" -eq 1 ]; then
  step "Rust toolchain"
  user="${SUDO_USER:-root}"
  home="$(getent passwd "$user" | cut -d: -f6)"
  if [ -x "$home/.cargo/bin/cargo" ]; then
    echo "rustup is already installed for $user"
  else
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
      runuser -u "$user" -- env HOME="$home" sh -s -- -y --profile minimal
  fi
fi

# --- restic (backups). Here, not in install-server.sh: an update runs the old
# installer, but this script from the new release.
# Ubuntu's restic is too old for what the panel asks of it, so the official
# build, with pinned checksums.
RESTIC_VERSION=0.20.0
RESTIC=/usr/local/bin/restic
case "$(dpkg --print-architecture)" in
  amd64) restic_sha=0ccd9fa7885074a24603b051e01bf9bd8b5e45d6a1791e9d9887e9e9372107f7 ;;
  arm64) restic_sha=1188daded239bccb5952a01d2ad33e77a0d3dc34f9d9fc1e7fdda618d44938ef ;;
  *) restic_sha="" ;;
esac
if "$RESTIC" version 2>/dev/null | grep -q "^restic $RESTIC_VERSION "; then
  echo "already installed"
else
  tmp="$(mktemp -d)"
  if [ -n "$restic_sha" ] && curl -fsSL -o "$tmp/restic.bz2" \
      "https://github.com/restic/restic/releases/download/v$RESTIC_VERSION/restic_${RESTIC_VERSION}_linux_$(dpkg --print-architecture).bz2" \
    && echo "$restic_sha  $tmp/restic.bz2" | sha256sum -c --quiet - && bunzip2 "$tmp/restic.bz2"; then
    install -m 0755 -o root -g root "$tmp/restic" "$RESTIC"
    echo "restic $RESTIC_VERSION installed"
  else
    echo "warning: restic could not be downloaded or its checksum did not match; backups do not work until the installer runs again"
  fi
  rm -rf "$tmp"
fi

step "Hardening"
# Network protocols no hosting server speaks, each with a history of kernel
# holes. A module that is already loaded stays until the next reboot.
printf 'install %s /bin/false\n' sctp dccp rds tipc >/etc/modprobe.d/acpalius.conf
chmod 0644 /etc/modprobe.d/acpalius.conf
# Security updates install on their own. Set up once: an owner who switches
# them off afterwards is not overruled by the next update of the panel.
apt-get install -y unattended-upgrades
if [ ! -e /etc/acpalius/auto-upgrades.configured ]; then
  printf 'APT::Periodic::Update-Package-Lists "1";\nAPT::Periodic::Unattended-Upgrade "1";\n' \
    >/etc/apt/apt.conf.d/20auto-upgrades
  touch /etc/acpalius/auto-upgrades.configured
fi

step "Done"
echo "Build:       . ~/.cargo/env && cargo build --release"
echo "Install:     sudo ./scripts/install.sh"
echo "Smoke tests: sudo ./scripts/smoke-test.sh --yes-this-server-is-disposable"
echo "             sudo ./scripts/panel-smoke-test.sh --yes-this-server-is-disposable"
echo "             sudo ./scripts/admin-smoke-test.sh --yes-this-server-is-disposable"
if [ "${#extensions[@]}" -ne 0 ]; then
  echo "             sudo ./scripts/services-smoke-test.sh --yes-this-server-is-disposable"
  echo "A running panel notices a new engine after a restart (install.sh does that)."
fi
