#!/usr/bin/env bash
# Install or upgrade ACpalius and (re)start both services.
#
#   sudo ./scripts/install.sh [directory with the built binaries]
#
# Run dev-setup-ubuntu.sh first. Safe to run again.
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
bin="${1:-$repo/target/release}"

die() { echo "error: $*" >&2; exit 1; }

[ "$(id -u)" -eq 0 ] || die "run with sudo"
for name in acpalius-daemon acpalius-web acpalius-cli; do
  [ -x "$bin/$name" ] || die "$bin/$name not found; run cargo build --release"
done
getent group acpalius >/dev/null || die "group acpalius is missing; run dev-setup-ubuntu.sh"

id -u acpalius-web >/dev/null 2>&1 ||
  useradd --system --gid acpalius --no-create-home --home-dir /nonexistent \
    --shell /usr/sbin/nologin acpalius-web

command -v setquota >/dev/null 2>&1 || die "quota tools are missing; run dev-setup-ubuntu.sh"
command -v quotaon >/dev/null 2>&1 || die "quota tools are missing; run dev-setup-ubuntu.sh"
command -v logrotate >/dev/null 2>&1 || die "logrotate is missing; run dev-setup-ubuntu.sh"

mount_options="$(findmnt --noheadings --output OPTIONS --target /home 2>/dev/null || true)"
case ",$mount_options," in
  *,usrquota,*|*,uquota,*)
    if ! quotaon -u /home; then
      echo "warning: user quotas could not be activated for /home; site setup will fail until they are enabled" >&2
    fi
    ;;
  *)
    echo "warning: /home has no user quotas, so site disk limits are not enforced; mount it with usrquota (ext4) or uquota (XFS)" >&2
    ;;
esac

# Both stop first, so nothing holds the database while it is upgraded. From
# here on, leaving for any reason must not leave the panel stopped.
finished=0
on_exit() {
  local status=$?
  [ "$finished" = 1 ] && return
  echo "the installation stopped early; starting the panel again" >&2
  if declare -f restore_previous >/dev/null && [ -n "${previous:-}" ] && restore_previous; then
    echo "the previous version is running again" >&2
  else
    systemctl start acpalius-daemon acpalius-web 2>/dev/null || true
  fi
  exit "$status"
}
trap on_exit EXIT
trap 'exit 1' INT TERM
systemctl stop acpalius-web acpalius-daemon 2>/dev/null || true

# What runs now, kept to go back to if the new version does not start. The
# database too: an older program cannot open a newer schema.
previous=/var/lib/acpalius-previous
programs=(/usr/local/sbin/acpalius-daemon /usr/local/sbin/acpalius-cli /usr/local/bin/acpalius-web
  /etc/systemd/system/acpalius-daemon.service /etc/systemd/system/acpalius-web.service)
rm -rf "$previous"
if [ -x /usr/local/sbin/acpalius-daemon ]; then
  install -d -o root -g root -m 0700 "$previous" "$previous/db"
  for file in "${programs[@]}"; do
    [ ! -e "$file" ] || cp -a "$file" "$previous/"
  done
  find /var/lib/acpalius -maxdepth 1 -name 'state.db*' -exec cp -a {} "$previous/db/" \; 2>/dev/null || true
fi

install -o root -g root -m 0755 "$bin/acpalius-daemon" /usr/local/sbin/acpalius-daemon
install -o root -g root -m 0755 "$bin/acpalius-cli" /usr/local/sbin/acpalius-cli
install -o root -g root -m 0755 "$bin/acpalius-web" /usr/local/bin/acpalius-web
for unit in acpalius-daemon.service acpalius-web.service; do
  install -o root -g root -m 0644 "$repo/templates/systemd/$unit" "/etc/systemd/system/$unit"
done
# New programs: the watchdog must not report them as tampered with.
rm -f /etc/acpalius/integrity
# The panel's own certificate, for as long as it has no name: it encrypts what
# would otherwise cross the network in the clear. The panel's group reads it;
# site users are not in that group.
tls=/etc/acpalius/panel-tls
if [ ! -s "$tls/fullchain.pem" ] || [ ! -s "$tls/privkey.pem" ]; then
  install -d -o root -g acpalius -m 0750 "$tls"
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -days 3650 -subj "/CN=ACpalius panel" \
    -keyout "$tls/privkey.pem" -out "$tls/fullchain.pem" 2>/dev/null
fi
chgrp acpalius "$tls/fullchain.pem" "$tls/privkey.pem"
chmod 0640 "$tls/fullchain.pem" "$tls/privkey.pem"
# SQLite side files left by a root-only installation would keep the panel out.
if [ -d /var/lib/acpalius ]; then
  find /var/lib/acpalius -maxdepth 1 -type f -name 'state.db-*' \
    -exec chgrp acpalius {} + -exec chmod 0660 {} +
fi

# The system keeps its own files; everything below is a drop-in of ours.
drop_in() { # path, content
  install -d -o root -g root -m 0755 "$(dirname "$1")"
  printf '# Written by ACpalius scripts/install.sh.\n%s\n' "$2" >"$1"
  chmod 0644 "$1"
}

# When memory runs out the kernel takes a site cage, not what keeps the server
# reachable. PostgreSQL's processes belong to the template units.
for unit in acpalius-daemon acpalius-web openresty ssh mariadb postgresql postgresql@; do
  drop_in "/etc/systemd/system/$unit.service.d/oom.conf" $'[Service]\nOOMScoreAdjust=-900'
done
drop_in /etc/sysctl.d/99-acpalius.conf \
  $'kernel.panic = 10\nkernel.panic_on_oops = 1\nvm.swappiness = 10'
drop_in /etc/systemd/system.conf.d/99-acpalius.conf \
  $'[Manager]\nRuntimeWatchdogSec=30s\nRebootWatchdogSec=2min'
drop_in /etc/systemd/journald.conf.d/99-acpalius.conf \
  $'[Journal]\nSystemMaxUse=500M\nMaxRetentionSec=14day'
install -o root -g root -m 0644 "$repo/templates/logrotate/acpalius" /etc/logrotate.d/acpalius
# A container may refuse kernel settings; the files still apply after a boot.
sysctl -q -p /etc/sysctl.d/99-acpalius.conf || echo "warning: kernel settings apply after a reboot" >&2
systemctl daemon-reexec
systemctl restart systemd-journald

systemctl daemon-reload
systemctl enable acpalius-daemon acpalius-web

# The programs, units and database as they were before this run.
restore_previous() {
  [ -x "$previous/acpalius-daemon" ] || return 1
  systemctl stop acpalius-web acpalius-daemon 2>/dev/null || true
  for file in "${programs[@]}"; do
    [ ! -e "$previous/${file##*/}" ] || cp -a "$previous/${file##*/}" "$file"
  done
  # Without a copy of the database the one that is there stays.
  if [ -n "$(find "$previous/db" -type f -print -quit 2>/dev/null)" ]; then
    rm -f /var/lib/acpalius/state.db*
    find "$previous/db" -type f -exec cp -a {} /var/lib/acpalius/ \;
  fi
  systemctl daemon-reload
  start
}

# Both services running, and still running a few seconds later.
start() {
  # A deliberate start: earlier starts in quick succession must not count
  # against the units' start limit.
  systemctl reset-failed acpalius-daemon acpalius-web 2>/dev/null || true
  rm -f /run/acpalius/daemon.sock
  systemctl restart acpalius-daemon || return 1
  # The panel needs the database the daemon creates before it opens its socket.
  for _ in $(seq 1 100); do
    [ -S /run/acpalius/daemon.sock ] && break
    sleep 0.2
  done
  [ -S /run/acpalius/daemon.sock ] || return 1
  systemctl restart acpalius-web || return 1
  sleep 5
  systemctl is-active --quiet acpalius-daemon && systemctl is-active --quiet acpalius-web &&
    [ "$(systemctl show -p NRestarts --value acpalius-web)" = 0 ]
}

if ! start; then
  [ -d "$previous" ] || die "the new version did not start; see journalctl -u acpalius-daemon -u acpalius-web"
  echo "the new version did not start; putting the previous one back" >&2
  finished=1
  restore_previous || die "the previous version does not start either; see journalctl -u acpalius-daemon -u acpalius-web"
  die "the update failed and the previous version is running again"
fi
finished=1

echo "ACpalius is installed."
echo "First account:  sudo acpalius-cli create-admin <name>"
echo "Open the panel: https://<server-ip>:8870"
