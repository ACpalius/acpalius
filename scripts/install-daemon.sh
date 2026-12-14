#!/usr/bin/env bash
# Install acpalius-daemon as a systemd service and (re)start it.
#
#   sudo ./scripts/install-daemon.sh [path/to/acpalius-daemon]
#
# Run dev-setup-ubuntu.sh first. Safe to run again.
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
binary="${1:-$repo/target/release/acpalius-daemon}"

die() { echo "error: $*" >&2; exit 1; }

[ "$(id -u)" -eq 0 ] || die "run with sudo"
[ -x "$binary" ] || die "$binary not found; build it first"
getent group acpalius >/dev/null || die "group acpalius is missing; run dev-setup-ubuntu.sh"

install -o root -g root -m 0755 "$binary" /usr/local/sbin/acpalius-daemon
install -o root -g root -m 0644 "$repo/templates/systemd/acpalius-daemon.service" \
  /etc/systemd/system/acpalius-daemon.service
systemctl daemon-reload
systemctl enable acpalius-daemon
systemctl restart acpalius-daemon
echo "acpalius-daemon is installed and running"
