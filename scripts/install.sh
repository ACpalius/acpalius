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

# Both stop first, so nothing holds the database while it is upgraded.
systemctl stop acpalius-web acpalius-daemon 2>/dev/null || true

install -o root -g root -m 0755 "$bin/acpalius-daemon" /usr/local/sbin/acpalius-daemon
install -o root -g root -m 0755 "$bin/acpalius-cli" /usr/local/sbin/acpalius-cli
install -o root -g root -m 0755 "$bin/acpalius-web" /usr/local/bin/acpalius-web
for unit in acpalius-daemon.service acpalius-web.service; do
  install -o root -g root -m 0644 "$repo/templates/systemd/$unit" "/etc/systemd/system/$unit"
done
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
# A deliberate start: earlier starts in quick succession must not count
# against the units' start limit.
systemctl reset-failed acpalius-daemon acpalius-web 2>/dev/null || true
rm -f /run/acpalius/daemon.sock
systemctl restart acpalius-daemon
# The panel needs the database the daemon creates before it opens its socket.
for _ in $(seq 1 100); do
  [ -S /run/acpalius/daemon.sock ] && break
  sleep 0.2
done
[ -S /run/acpalius/daemon.sock ] || die "the daemon did not start; see journalctl -u acpalius-daemon"
systemctl restart acpalius-web

echo "ACpalius is installed."
echo "First account:  sudo acpalius-cli create-admin <name>"
echo "Open the panel: ssh -L 8870:127.0.0.1:8870 <user>@<server>, then http://127.0.0.1:8870"
