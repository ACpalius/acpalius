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
#   --all                also install PostgreSQL, Varnish and CrowdSec
#   --with-postgresql  --with-varnish  --with-crowdsec
#   --without-mariadb  --without-redis
#   --admin NAME         first administrator (default: admin)
#   --branch NAME        branch to install (default: main)
#   --repo URL           repository (default: https://github.com/ACpalius/acpalius.git)
#
# While the repository is private, give a token that can read it:
#   GITHUB_TOKEN=... sudo -E ./install-server.sh
#
# Running it again upgrades: it pulls, rebuilds and restarts. Nothing is lost.
set -euo pipefail

# Everything is in one function, so that bash has read the whole script before
# it runs anything: `curl | bash` must not have a command eat the rest of it.
main() {

PHP=8.3
MARIADB=1
REDIS=1
POSTGRESQL=0
VARNISH=0
CROWDSEC=0
ADMIN=admin
BRANCH=main
REPO=https://github.com/ACpalius/acpalius.git
SRC=/opt/acpalius-src
LOG=/var/log/acpalius-install.log

while [ $# -gt 0 ]; do
  case "$1" in
    --php) PHP="${2:-}"; shift 2 ;;
    --all) POSTGRESQL=1; VARNISH=1; CROWDSEC=1; shift ;;
    --with-postgresql) POSTGRESQL=1; shift ;;
    --with-varnish) VARNISH=1; shift ;;
    --with-crowdsec) CROWDSEC=1; shift ;;
    --without-mariadb) MARIADB=0; shift ;;
    --without-redis) REDIS=0; shift ;;
    --admin) ADMIN="${2:-}"; shift 2 ;;
    --branch) BRANCH="${2:-}"; shift 2 ;;
    --repo) REPO="${2:-}"; shift 2 ;;
    -h | --help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
  esac
done

die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }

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
[ "$disk_free_mb" -ge 6000 ] || die "at least 6 GB of free disk is needed (building takes space), found ${disk_free_mb} MB"

mkdir -p "$(dirname "$LOG")"
exec > >(tee -a "$LOG") 2>&1
echo "ACpalius installation, $(date -u +%FT%TZ); log: $LOG"

export DEBIAN_FRONTEND=noninteractive

step "Tools for fetching and building"
apt-get update -qq
apt-get install -y -qq --no-install-recommends git curl ca-certificates build-essential pkg-config \
  openssl sqlite3 >/dev/null

step "Source code ($REPO, $BRANCH)"
# A token goes in a header for this one command, never into the remote URL.
git_auth=()
if [ -n "${GITHUB_TOKEN:-}" ]; then
  basic="$(printf 'x-access-token:%s' "$GITHUB_TOKEN" | base64 -w0)"
  git_auth=(-c "http.extraheader=Authorization: Basic $basic")
fi
if [ -d "$SRC/.git" ]; then
  git -C "$SRC" remote set-url origin "$REPO"
  git -C "$SRC" "${git_auth[@]}" fetch --depth 1 origin "$BRANCH"
  git -C "$SRC" checkout -q -B "$BRANCH" FETCH_HEAD
else
  git "${git_auth[@]}" clone --depth 1 --branch "$BRANCH" "$REPO" "$SRC" ||
    die "could not fetch $REPO; if it is private, run with GITHUB_TOKEN=<token that can read it>"
fi
cd "$SRC"
echo "version: $(git rev-parse --short HEAD)"

step "System packages (OpenResty, PHP $PHP, databases, firewall tools)"
args=(--php "$PHP")
[ "$MARIADB" -eq 0 ] || args+=(--with-mariadb)
[ "$REDIS" -eq 0 ] || args+=(--with-redis)
[ "$POSTGRESQL" -eq 0 ] || args+=(--with-postgresql)
[ "$VARNISH" -eq 0 ] || args+=(--with-varnish)
[ "$CROWDSEC" -eq 0 ] || args+=(--with-crowdsec)
bash ./scripts/dev-setup-ubuntu.sh "${args[@]}"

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
  swapfile=/var/tmp/acpalius-build.swap
  fallocate -l 3G "$swapfile" 2>/dev/null || dd if=/dev/zero of="$swapfile" bs=1M count=3072 status=none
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

step "Installing the services"
bash ./scripts/install.sh "$SRC/target/release"

step "First administrator"
db=/var/lib/acpalius/state.db
users=0
[ ! -f "$db" ] || users="$(sqlite3 "$db" 'SELECT COUNT(*) FROM users' 2>/dev/null || echo 0)"
cred=/root/acpalius-admin.txt
if [ "$users" -gt 0 ]; then
  echo "an administrator exists already; nothing created"
else
  password="$(openssl rand -base64 48 | tr -dc 'A-Za-z0-9' | head -c 20)"
  printf '%s\n' "$password" | acpalius-cli create-admin "$ADMIN" --password-stdin
  umask 077
  printf 'ACpalius panel\nuser: %s\npassword: %s\n' "$ADMIN" "$password" >"$cred"
  chmod 600 "$cred"
fi

ip="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for (i = 1; i < NF; i++) if ($i == "src") {print $(i + 1); exit}}')"
ip="${ip:-<server-ip>}"
step "Health check"
systemctl is-active acpalius-daemon acpalius-web openresty || die "a service is not running; see: journalctl -u acpalius-daemon -u acpalius-web"
curl -fsS -o /dev/null http://127.0.0.1:8870/login && echo "panel answers on 127.0.0.1:8870"

cat <<DONE

 ACpalius is installed.

 The panel listens on 127.0.0.1:8870 only. Open it with an SSH tunnel from your computer:

     ssh -L 8870:127.0.0.1:8870 root@$ip
     then browse to  http://127.0.0.1:8870

 Sign in:  $ADMIN
$( [ "$users" -gt 0 ] || printf ' Password: see %s (shown once; delete the file after saving it)\n' "$cred" )

 To use a domain with HTTPS for the panel: Admin Area > Settings > Panel access.
 Upgrade later by running this same command again.
DONE

}

main "$@" </dev/null
