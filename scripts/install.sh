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

systemctl daemon-reload
systemctl enable acpalius-daemon acpalius-web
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
