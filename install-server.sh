#!/usr/bin/env bash
# ACpalius: one command installs everything on a blank Ubuntu 24.04 server.
#
#   curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
#
# or, from a clone:
#
#   sudo ./install-server.sh [options]
#
# Options:
#   --php 8.3|8.4        PHP version for new sites (default 8.3)
#   --with-postgresql  --with-varnish   (left out by default; the panel can add them)
#   --all                both of those too
#   --minimal            also leave CrowdSec out
#   --without-crowdsec
#   --without-mariadb  --without-redis  --without-phpmyadmin  --without-ftp  --without-maldet
#   --public-ip A.B.C.D  the panel's public IPv4 address, when it cannot be
#                        found by itself (behind NAT, or no internet lookup)
#   --admin NAME         make the first administrator now, with a generated
#                        password (default: you create it in the browser)
#   --branch vX.Y.Z      install that release (default: the newest release)
#   --from-source        build --branch (default main) here instead of
#                        downloading a signed release (5 to 15 minutes)
#   --allow-downgrade    let an older release replace a newer one
#   --repo URL           repository (default: https://github.com/ACpalius/acpalius.git)
#
# While the repository is private, give a token that can read it:
#   GITHUB_TOKEN=... sudo -E ./install-server.sh
#
# Running it again upgrades: it pulls, rebuilds and restarts. Nothing is lost.
set -euo pipefail

# Releases are signed with this ed25519 key. Root can trust another one (a fork,
# an own build) by putting its public key in /etc/acpalius/release.pub.
RELEASE_KEY='-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEA+pGpCd3hUtRC8aLdxQUvyQWmIhLiofwBGb3GkhQGJZw=
-----END PUBLIC KEY-----'

# Everything is in one function, so that bash has read the whole script before
# it runs anything: `curl | bash` must not have a command eat the rest of it.
main() {

PHP=8.3
MARIADB=1
REDIS=1
POSTGRESQL=0
VARNISH=0
CROWDSEC=1
PHPMYADMIN=1
FTP=1
MALDET=1
ADMIN=
PUBLIC_IP=
BRANCH=
FROM_SOURCE=0
ALLOW_DOWNGRADE=0
VERIFIED=0
ARGS=("$@")
REPO=https://github.com/ACpalius/acpalius.git
SRC=/opt/acpalius-src
LOG=/var/log/acpalius-install.log

while [ $# -gt 0 ]; do
  case "$1" in
    --php) PHP="${2:-}"; shift 2 ;;
    --all) POSTGRESQL=1; VARNISH=1; shift ;;
    --with-postgresql) POSTGRESQL=1; shift ;;
    --with-varnish) VARNISH=1; shift ;;
    --minimal) POSTGRESQL=0; VARNISH=0; CROWDSEC=0; shift ;;
    --without-postgresql) POSTGRESQL=0; shift ;;
    --without-varnish) VARNISH=0; shift ;;
    --without-crowdsec) CROWDSEC=0; shift ;;
    --without-mariadb) MARIADB=0; shift ;;
    --without-phpmyadmin) PHPMYADMIN=0; shift ;;
    --without-ftp) FTP=0; shift ;;
    --without-maldet) MALDET=0; shift ;;
    --without-redis) REDIS=0; shift ;;
    --admin) ADMIN="${2:-}"; shift 2 ;;
    --public-ip) PUBLIC_IP="${2:-}"; shift 2 ;;
    --branch) BRANCH="${2:-}"; shift 2 ;;
    --repo) REPO="${2:-}"; shift 2 ;;
    --from-source) FROM_SOURCE=1; shift ;;
    --allow-downgrade) ALLOW_DOWNGRADE=1; shift ;;
    # Set by this script for the copy inside a release it has checked.
    --verified) VERIFIED=1; shift ;;
    -h | --help) sed -n '2,29p' "$0"; exit 0 ;;
    *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
  esac
done

# What this install was told, one argument per line: `acpalius-cli update`
# repeats it. The first administrator is not kept, an update never makes one.
if [ "$(id -u)" -eq 0 ] && { [ -d /etc/acpalius ] || mkdir -p /etc/acpalius; }; then
  {
    printf '%s\n' --php "$PHP" --repo "$REPO"
    # A release is never pinned: the next update takes the newest one.
    [ "$FROM_SOURCE" = 0 ] || printf '%s\n' --from-source --branch "${BRANCH:-main}"
    [ "$MARIADB" = 1 ] || echo --without-mariadb
    [ "$REDIS" = 1 ] || echo --without-redis
    [ "$POSTGRESQL" = 0 ] || echo --with-postgresql
    [ "$VARNISH" = 0 ] || echo --with-varnish
    [ "$CROWDSEC" = 1 ] || echo --without-crowdsec
    [ "$PHPMYADMIN" = 1 ] || echo --without-phpmyadmin
    [ "$FTP" = 1 ] || echo --without-ftp
    [ "$MALDET" = 1 ] || echo --without-maldet
  } >/etc/acpalius/install.args.new 2>/dev/null && mv /etc/acpalius/install.args.new /etc/acpalius/install.args || true
fi

die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
is_public_ipv4() {
  printf '%s\n' "$1" | awk -F '[.]' '
    NF == 4 {
      for (i = 1; i <= 4; i++)
        if ($i !~ /^[0-9]+$/ || $i < 0 || $i > 255) exit 1
      if ($1 == 10 || $1 == 127 || $1 == 0 ||
          ($1 == 169 && $2 == 254) ||
          ($1 == 172 && $2 >= 16 && $2 <= 31) ||
          ($1 == 192 && $2 == 168) ||
          ($1 == 100 && $2 >= 64 && $2 <= 127) ||
          $1 >= 224) exit 1
      exit 0
    }
    NF != 4 { exit 1 }
  '
}

[ "$(id -u)" -eq 0 ] || die "run as root: curl ... | sudo bash"
case "$PHP" in 8.3 | 8.4) ;; *) die "--php must be 8.3 or 8.4" ;; esac
[ -d /run/systemd/system ] || die "systemd is not running (a container?)"
# shellcheck source=/dev/null
. /etc/os-release
[ "${ID:-}" = ubuntu ] && [ "${VERSION_ID:-}" = 24.04 ] ||
  die "Ubuntu 24.04 is required, this is ${PRETTY_NAME:-unknown}"
case "$(dpkg --print-architecture)" in amd64 | arm64) ;; *) die "amd64 or arm64 is required" ;; esac
for web in nginx apache2; do
  ! systemctl is-active --quiet "$web" || die "$web is running; ACpalius needs a blank server"
done
disk_free_mb="$(df -Pm /opt | awk 'NR==2 {print $4}')"
disk_needed=2000
[ "$FROM_SOURCE" = 0 ] || disk_needed=6000
[ "$disk_free_mb" -ge "$disk_needed" ] ||
  die "at least $disk_needed MB of free disk is needed, found ${disk_free_mb} MB"

# The key a release must be signed with; empty while there is none, and then
# everything is built from source.
release_key=$RELEASE_KEY
if [ -f /etc/acpalius/release.pub ]; then
  release_key="$(cat /etc/acpalius/release.pub)"
fi
[ -n "$release_key" ] || FROM_SOURCE=1

if [ "$FROM_SOURCE" = 0 ] && [ "$VERIFIED" = 0 ]; then
  fetch_release
fi

mkdir -p "$(dirname "$LOG")"
# Root's alone. The password and the setup token go to the terminal (fd 3)
# only, never through the log.
touch "$LOG"
chmod 600 "$LOG"
exec 3>&1
exec > >(tee -a "$LOG") 2>&1
echo "ACpalius installation, $(date -u +%FT%TZ); log: $LOG"

export DEBIAN_FRONTEND=noninteractive

# A fresh server runs its own first-boot updates (cloud-init, unattended
# upgrades) and holds the package lock for minutes. Wait for it instead of
# failing: every apt-get below, including those of the helper scripts, waits up
# to 15 minutes for the lock.
if command -v cloud-init >/dev/null 2>&1; then
  echo "waiting for the server's first-boot setup to finish ..."
  timeout 600 cloud-init status --wait >/dev/null 2>&1 || true
fi
printf 'DPkg::Lock::Timeout "900";\n' >/etc/apt/apt.conf.d/99acpalius-lock-wait

if [ "$VERIFIED" = 1 ]; then
  step "Tools"
  apt-get update -qq
  apt-get install -y -qq --no-install-recommends git curl ca-certificates openssl sqlite3 >/dev/null
  cd "$SRC"
  echo "version: $(cat VERSION) (signed release)"
else
  BRANCH="${BRANCH:-main}"
  step "Tools for fetching and building"
  apt-get update -qq
  apt-get install -y -qq --no-install-recommends git curl ca-certificates build-essential pkg-config \
    openssl sqlite3 >/dev/null

  step "Source code ($REPO, $BRANCH)"
  # A token goes in a header for this one command, never into the remote URL.
  git_auth=()
  if [ -n "${GITHUB_TOKEN:-}" ]; then
    basic="$(printf 'x-access-token:%s' "$GITHUB_TOKEN" | base64 -w0)"
    # In the environment: a command line is readable by every user.
    git_auth=(GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.extraheader
      "GIT_CONFIG_VALUE_0=Authorization: Basic $basic")
  fi
  if [ -d "$SRC/.git" ]; then
    git -C "$SRC" remote set-url origin "$REPO"
    (
      [ "${#git_auth[@]}" -eq 0 ] || export "${git_auth[@]}"
      git -C "$SRC" fetch --depth 1 origin "$BRANCH"
    )
    git -C "$SRC" checkout -q -B "$BRANCH" FETCH_HEAD
  else
    # What a release left behind is not a clone.
    rm -rf "$SRC"
    (
      [ "${#git_auth[@]}" -eq 0 ] || export "${git_auth[@]}"
      git clone --depth 1 --branch "$BRANCH" "$REPO" "$SRC"
    ) || die "could not fetch $REPO; if it is private, run with GITHUB_TOKEN=<token that can read it>"
  fi
  cd "$SRC"
  echo "version: $(git rev-parse --short HEAD)"
  # An update started the old installer: carry on as the one just fetched.
  if [ -z "${ACPALIUS_REEXEC:-}" ] && ! cmp -s "$0" "$SRC/install-server.sh" && [ -f "$0" ]; then
    ACPALIUS_REEXEC=1 exec bash "$SRC/install-server.sh" "${ARGS[@]}"
  fi
fi

step "System packages (OpenResty, PHP $PHP, databases, firewall tools)"
args=(--php "$PHP")
[ "$MARIADB" -eq 0 ] || args+=(--with-mariadb)
[ "$REDIS" -eq 0 ] || args+=(--with-redis)
[ "$POSTGRESQL" -eq 0 ] || args+=(--with-postgresql)
[ "$VARNISH" -eq 0 ] || args+=(--with-varnish)
[ "$CROWDSEC" -eq 0 ] || args+=(--with-crowdsec)
[ "$FTP" -eq 0 ] || args+=(--with-ftp)
[ "$MALDET" -eq 0 ] || args+=(--with-maldet)
bash ./scripts/dev-setup-ubuntu.sh "${args[@]}"

bin="$SRC/bin"
if [ "$VERIFIED" = 0 ]; then
  bin="$SRC/target/release"

  step "Rust toolchain"
  export CARGO_HOME=/opt/acpalius-cargo RUSTUP_HOME=/opt/acpalius-rustup
  if [ ! -x "$CARGO_HOME/bin/cargo" ]; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path
  fi
  export PATH="$CARGO_HOME/bin:$PATH"
  cargo --version

  # Linking the panel needs about 2 GB. A small server gets a swap file for the
  # build only.
  swapfile=""
  mem_mb="$(awk '/MemTotal/ {print int($2/1024)}' /proc/meminfo)"
  swap_mb="$(awk '/SwapTotal/ {print int($2/1024)}' /proc/meminfo)"
  if [ $((mem_mb + swap_mb)) -lt 3500 ]; then
    step "Temporary swap file for the build (${mem_mb} MB memory)"
    # A folder only root enters, and the file is private from its first byte.
    install -d -m 0700 -o root -g root /var/lib/acpalius-build
    swapfile=/var/lib/acpalius-build/build.swap
    rm -f "$swapfile"
    (
      umask 077
      fallocate -l 3G "$swapfile" 2>/dev/null || dd if=/dev/zero of="$swapfile" bs=1M count=3072 status=none
    )
    chmod 600 "$swapfile"
    mkswap "$swapfile" >/dev/null
    swapon "$swapfile"
  fi
  cleanup() {
    if [ -n "$swapfile" ]; then swapoff "$swapfile" 2>/dev/null || true; rm -f "$swapfile"; fi
  }
  trap cleanup EXIT

  step "Building (about 5 to 15 minutes the first time)"
  cargo build --release --locked
fi

step "Installing the services"
bash ./scripts/install.sh "$bin"

step "WP-CLI (installs WordPress sites)"
# One PHP archive with a pinned checksum, run by the daemon as the site's user.
WPCLI_VERSION=3.0.1
WPCLI_SHA256=9fa301a5a49818abc77f5a0c70656978487cefc53150c1abc3ac2562d733a161
WPCLI=/usr/local/bin/wp-cli.phar
if [ -f "$WPCLI" ]; then
  echo "already installed"
else
  tmp="$(mktemp -d)"
  if curl -fsSL -o "$tmp/wp-cli.phar" \
      "https://github.com/wp-cli/wp-cli/releases/download/v$WPCLI_VERSION/wp-cli-$WPCLI_VERSION.phar" \
    && echo "$WPCLI_SHA256  $tmp/wp-cli.phar" | sha256sum -c --quiet -; then
    install -m 0644 -o root -g root "$tmp/wp-cli.phar" "$WPCLI"
    echo "WP-CLI $WPCLI_VERSION installed"
  else
    echo "warning: WP-CLI could not be downloaded or its checksum did not match; WordPress sites cannot be installed"
  fi
  rm -rf "$tmp"
fi

step "Security updates for PHP"
# Ubuntu's automatic updates leave out added repositories, and the sites' PHP
# comes from one. This only adds it to what is allowed; whether updates run at
# all stays the owner's choice.
cat >/etc/apt/apt.conf.d/52acpalius-php <<'CONF'
// Written by ACpalius.
Unattended-Upgrade::Allowed-Origins {
    "LP-PPA-ondrej-php:${distro_codename}";
};
CONF
# A replaced PHP keeps running until its service restarts.
cat >/etc/apt/apt.conf.d/53acpalius-restart <<'CONF'
// Written by ACpalius.
DPkg::Post-Invoke { "[ ! -x /usr/local/sbin/acpalius-cli ] || /usr/local/sbin/acpalius-cli restart-stale || true"; };
CONF
chmod 0644 /etc/apt/apt.conf.d/52acpalius-php /etc/apt/apt.conf.d/53acpalius-restart

step "Composer (the application store installs Drupal, Laravel and Symfony with it)"
# Pinned like WP-CLI. Joomla needs no Composer.
COMPOSER_VERSION=2.11.4
COMPOSER_SHA256=564e8ef1c09f08d3e3244b652e61379ee5153a8ea014debce0490ac9f81ec8de
COMPOSER=/usr/local/bin/composer.phar
if [ -f "$COMPOSER" ] && echo "$COMPOSER_SHA256  $COMPOSER" | sha256sum -c --quiet - >/dev/null 2>&1; then
  echo "already installed"
else
  tmp="$(mktemp -d)"
  if curl -fsSL -o "$tmp/composer.phar" \
      "https://github.com/composer/composer/releases/download/$COMPOSER_VERSION/composer.phar" \
    && echo "$COMPOSER_SHA256  $tmp/composer.phar" | sha256sum -c --quiet -; then
    install -m 0644 -o root -g root "$tmp/composer.phar" "$COMPOSER"
    echo "Composer $COMPOSER_VERSION installed"
  else
    echo "warning: Composer could not be downloaded or its checksum did not match; Drupal, Laravel and Symfony cannot be installed"
  fi
  rm -rf "$tmp"
fi

step "PHP modules the applications need"
# For every PHP from 8.3 on that is already there; the panel names what is
# still missing when an installation is refused.
for version in 8.3 8.4 8.5; do
  [ -x "/usr/bin/php$version" ] || continue
  apt-get install -y -qq -o DPkg::Lock::Timeout=900 \
    "php$version-gd" "php$version-mbstring" "php$version-mysql" "php$version-xml" "php$version-zip" >/dev/null \
    || echo "warning: some PHP $version modules could not be installed"
done

step "phpMyAdmin (the database manager can use it instead of Adminer)"
# A release with a pinned checksum, put where the daemon looks. phpMyAdmin 5.2
# does not support PHP 8.4, so it needs PHP 8.3 next to the sites' PHP.
PMA_VERSION=5.2.3
PMA_SHA256=03de2640bb25c9a6f96bc94eae316080b5fd5bd58d769e1318ba9dd94c83364c
PMA_DIR=/usr/share/acpalius/phpmyadmin
if [ "$PHPMYADMIN" -eq 0 ] || [ "$MARIADB" -eq 0 ]; then
  echo "skipped"
elif [ -f "$PMA_DIR/index.php" ]; then
  echo "already installed"
else
  if [ ! -x /usr/bin/php8.3 ]; then
    apt-get install -y -o DPkg::Lock::Timeout=900 php8.3-cli php8.3-mysql php8.3-mbstring php8.3-xml >/dev/null \
      || echo "warning: PHP 8.3 could not be installed; phpMyAdmin is left out"
  fi
  if [ -x /usr/bin/php8.3 ]; then
    tmp="$(mktemp -d)"
    if curl -fsSL -o "$tmp/pma.tar.gz" \
        "https://files.phpmyadmin.net/phpMyAdmin/$PMA_VERSION/phpMyAdmin-$PMA_VERSION-english.tar.gz" \
      && echo "$PMA_SHA256  $tmp/pma.tar.gz" | sha256sum -c --quiet -; then
      mkdir -p "$PMA_DIR"
      tar -xzf "$tmp/pma.tar.gz" --strip-components=1 -C "$PMA_DIR"
      # Not needed to run it, and not worth serving.
      rm -rf "$PMA_DIR/setup" "$PMA_DIR/examples" "$PMA_DIR/test"
      chown -R root:root "$PMA_DIR"
      echo "phpMyAdmin $PMA_VERSION installed"
    else
      echo "warning: phpMyAdmin could not be downloaded or its checksum did not match; it is left out"
    fi
    rm -rf "$tmp"
  fi
fi

step "Administrator"
db=/var/lib/acpalius/state.db
users=0
[ ! -f "$db" ] || users="$(sqlite3 "$db" 'SELECT COUNT(*) FROM users' 2>/dev/null || echo 0)"
cred=/root/acpalius-admin.txt

# Where the panel is. It listens on every address until it is given a domain.
ip="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for (i = 1; i < NF; i++) if ($i == "src") {print $(i + 1); exit}}')"
ip="${ip:-<server-ip>}"
panel_url="https://$ip:8870"
private_note=""
if [ -n "$PUBLIC_IP" ]; then
  # Given by hand: nothing is asked of the internet.
  is_public_ipv4 "$PUBLIC_IP" || die "--public-ip needs a public IPv4 address such as 203.0.113.7, not '$PUBLIC_IP'"
  ip="$PUBLIC_IP"
  panel_url="https://$ip:8870"
elif is_public_ipv4 "$ip"; then
  :
else
  public_ip=""
  public_found=0
  for endpoint in https://api.ipify.org https://ifconfig.me/ip; do
    public_ip="$(curl -4fsS --max-time 5 "$endpoint" 2>/dev/null |
      tr -d '[:space:]') || true"
    if is_public_ipv4 "$public_ip"; then
      ip="$public_ip"
      panel_url="https://$ip:8870"
      public_found=1
      break
    fi
  done
  if [ "$public_found" -eq 0 ]; then
    private_note="The public IP could not be detected; use the server's public IP instead, or run the installer again with --public-ip A.B.C.D."
  fi
fi
# A firewall that is already on must let the panel through.
if command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q '^Status: active'; then
  ufw allow 8870/tcp >/dev/null
fi

# By default nobody is created: the first person to open the panel chooses
# the name and password on the setup page, which closes once an account
# exists. --admin NAME makes one here instead, with a generated password.
password=""
if [ "$users" -gt 0 ]; then
  echo "an administrator exists already; nothing created"
elif [ -n "$ADMIN" ]; then
  password="$(openssl rand -base64 48 | tr -dc 'A-Za-z0-9' | head -c 20)"
  printf '%s\n' "$password" | acpalius-cli create-admin "$ADMIN" --password-stdin
else
  # The setup page opens only with this one-time token, so it is part of the
  # address: nobody who merely finds the panel can claim it.
  token="$(acpalius-cli setup-token)"
  panel_url="$panel_url/setup?token=$token"
  echo "no account yet: the address below opens the setup page for the first one."
  echo "It works once and for one hour. Make a new one with: sudo acpalius-cli setup-token"
fi

# Everything the person needs, in a file only root reads. A re-run keeps the
# password that is already there and refreshes the address lines.
umask 077
if [ -n "$password" ]; then
  printf 'user: %s\npassword: %s\n' "$ADMIN" "$password" >"$cred.new"
elif [ -f "$cred" ]; then
  grep -E '^(user|password):' "$cred" >"$cred.new" || : >"$cred.new"
else
  : >"$cred.new"
fi
{
  printf 'url: %s\n' "$panel_url"
  printf 'forum: https://a.cpalius.com/forum\n'
} >>"$cred.new"
mv "$cred.new" "$cred"
chmod 600 "$cred"

# The welcome of every SSH login: the panel address, the commands and the
# state of the server, never the password. It reads the live state at each
# login. Ubuntu's own notices are switched off so only this one shows; a
# re-run keeps them off.
install -m 0755 -o root -g root "$SRC/templates/motd/00-acpalius" /etc/update-motd.d/00-acpalius
for part in /etc/update-motd.d/*; do
  [ -e "$part" ] || continue
  # a-x, not -x: the umask above would keep some bits and make chmod fail.
  [ "$part" = /etc/update-motd.d/00-acpalius ] || chmod a-x "$part"
done
# The welcome an earlier installer wrote.
rm -f /etc/profile.d/acpalius-welcome.sh

# What this run installed is what the watchdog compares against from now on.
acpalius-cli integrity accept >/dev/null || true

step "Health check"
systemctl is-active acpalius-daemon acpalius-web openresty || die "a service is not running; see: journalctl -u acpalius-daemon -u acpalius-web"
curl -kfsS -o /dev/null https://127.0.0.1:8870/login && echo "panel answers on 127.0.0.1:8870" ||
  echo "note: nothing answers on port 8870 (a changed panel port is fine)"
acpalius-cli health || echo "acpalius-cli health reported a problem (see above)"

if [ -n "$password" ]; then
  signin="$(printf ' Sign in:\n\n        user:      %s\n        password:  %s\n\n These details are also saved in %s (readable by root only).\n Change the password in the panel after your first sign-in.' "$ADMIN" "$password" "$cred")"
elif [ "$users" -gt 0 ]; then
  signin=" An account exists already: sign in with it."
else
  signin=" The page asks you to create the administrator: choose your own user
 name and password there. The address above holds a one-time token and only
 it opens that page; the page closes for good once the account exists."
fi
cat >&3 <<DONE

===================================================================
 ACpalius is installed and ready.
===================================================================

 Open this address in your browser:

        $panel_url
$( [ -z "$private_note" ] || printf '\n        (%s)\n' "$private_note" )
$signin

 Until the panel has a domain it uses a certificate of its own on port
 8870, so the browser warns once: choose to continue. Give it a domain
 soon: Admin Area > Settings > Panel access (Let's Encrypt is built in).
 The panel then moves to that name and closes port 8870.
 Two-factor login can be turned on under Security.

 Health check any time:   acpalius-cli health
 Rebuild every config:    acpalius-cli rebuild-all
 Upgrade:                 acpalius-cli update
 Help and forum:          https://a.cpalius.com/forum
DONE

}

# Downloads the release, checks its signature and contents, and hands over to
# the installer inside it. Nothing from the download runs before the checks.
fetch_release() {
  local web tag arch name work installed wanted
  command -v curl >/dev/null 2>&1 && command -v openssl >/dev/null 2>&1 ||
    { apt-get update -qq && apt-get install -y -qq --no-install-recommends curl ca-certificates openssl; }
  web="${REPO%.git}"
  tag="$BRANCH"
  if [ -z "$tag" ] || [ "$tag" = main ]; then
    tag="$(curl -fsSL -o /dev/null -w '%{url_effective}' "$web/releases/latest")" ||
      die "cannot ask $web for the newest release"
    tag="${tag##*/}"
  fi
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
    die "'$tag' is not a release; to build a branch add --from-source"
  wanted="${tag#v}"
  installed="$(/usr/local/sbin/acpalius-cli --version 2>/dev/null | awk '{print $2}' || true)"
  if [ -n "$installed" ] && [ "$ALLOW_DOWNGRADE" = 0 ] && [ "$installed" != "$wanted" ] &&
    [ "$(printf '%s\n%s\n' "$wanted" "$installed" | sort -V | head -n1)" = "$wanted" ]; then
    die "$installed is installed and $wanted is older; an old release brings back fixed holes (--allow-downgrade to do it anyway)"
  fi

  arch="$(dpkg --print-architecture)"
  name="acpalius-$tag-linux-$arch.tar.gz"
  work="$(mktemp -d /var/tmp/acpalius-release.XXXXXX)"
  echo "downloading ACpalius $wanted ($arch)"
  for file in "$name" SHA256SUMS SHA256SUMS.sig; do
    curl -fsSL --retry 3 -o "$work/$file" "$web/releases/download/$tag/$file" ||
      die "release $tag has no $file (--from-source builds it instead)"
  done
  printf '%s\n' "$release_key" >"$work/release.pub"
  openssl pkeyutl -verify -pubin -inkey "$work/release.pub" -rawin \
    -in "$work/SHA256SUMS" -sigfile "$work/SHA256SUMS.sig" >/dev/null ||
    die "the signature of release $tag is wrong; nothing was installed"
  # The name carries the version, so a signed older file cannot pose as this one.
  awk -v name="$name" '$2 == name' "$work/SHA256SUMS" >"$work/wanted"
  [ -s "$work/wanted" ] || die "$name is not in the signed list; nothing was installed"
  (cd "$work" && sha256sum -c --quiet wanted) || die "$name is damaged; nothing was installed"

  rm -rf "$SRC.new"
  mkdir -m 0755 "$SRC.new"
  tar -xzf "$work/$name" -C "$SRC.new" --no-same-owner
  rm -rf "$SRC"
  mv "$SRC.new" "$SRC"
  rm -rf "$work"
  exec bash "$SRC/install-server.sh" "${ARGS[@]}" --verified </dev/null
}

main "$@" </dev/null
