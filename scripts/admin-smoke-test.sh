#!/usr/bin/env bash
# End-to-end check of the Admin Area on a real, DISPOSABLE Ubuntu 24.04 server:
# that its forms change the server, not only the database.
#
#   cargo build --release
#   sudo ./scripts/admin-smoke-test.sh --yes-this-server-is-disposable
#
# Run dev-setup-ubuntu.sh first. The hostname, the time zone, the firewall, the
# panel's port and its public name are changed and then put back. The firewall
# is on for a few seconds with only SSH, 80, 443 and one test port open. The
# script installs ACpalius and leaves one test account behind.
set -euo pipefail

PANEL=https://127.0.0.1:8870
# Without a name the panel serves HTTPS with its own certificate.
curl() { command curl -k "$@"; }
repo="$(cd "$(dirname "$0")/.." && pwd)"
bin="$(readlink -f "${BIN_DIR:-$repo/target/release}")"

die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n==> %s\n' "$*"; }
failures=0
pass() { printf '  PASS  %s\n' "$*"; }
fail() { printf '  FAIL  %s\n' "$*"; failures=$((failures + 1)); }
expect() {
  if [ "$2" = "$3" ]; then pass "$1: $2"; else fail "$1: '$2', expected '$3'"; fi
}

[ "${1:-}" = --yes-this-server-is-disposable ] ||
  die "this changes the server; pass --yes-this-server-is-disposable"
[ "$(id -u)" -eq 0 ] || die "run with sudo"
for tool in curl runuser nft openssl timedatectl hostnamectl; do
  command -v "$tool" >/dev/null || die "$tool is missing; run dev-setup-ubuntu.sh"
done

work="$(mktemp -d)"
sleeper=""
old_host="" old_zone="" wall_was=""
cleanup() {
  status=$?
  [ -z "$sleeper" ] || kill "$sleeper" 2>/dev/null || true
  # Put the server back even when a step failed half way.
  [ -z "$old_host" ] || [ "$(hostname)" = "$old_host" ] || hostnamectl set-hostname "$old_host"
  [ -z "$old_zone" ] || timedatectl set-timezone "$old_zone"
  [ "$wall_was" != off ] || nft delete table inet acpalius 2>/dev/null || true
  if [ "$status" -ne 0 ]; then
    journalctl -u acpalius-daemon -u acpalius-web --no-pager -n 60 || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT
cd /
umask 022

wait_panel() {
  for _ in $(seq 1 100); do
    curl -sf -o /dev/null "$1/login" && return 0
    sleep 0.2
  done
  return 1
}

step "Install"
"$repo/scripts/install.sh" "$bin"
wait_panel "$PANEL" || die "the panel did not start"

step "Administrator and sign in"
admin="adm$(date +%s)"
password="$(head -c 24 /dev/urandom | base64)"
printf '%s\n' "$password" | acpalius-cli create-admin "$admin" --password-stdin >/dev/null
# Files keep passwords out of the process list.
install -m 0600 /dev/null "$work/password"
printf '%s' "$password" >"$work/password"

web() { curl -s --max-time 200 -b "$work/jar" -c "$work/jar" "$@"; }
web -o /dev/null --data-urlencode "username=$admin" \
  --data-urlencode "password@$work/password" "$PANEL/login"
csrf="$(web "$PANEL/" | grep -o 'name="_csrf" value="[0-9a-f]*"' |
  head -n 1 | grep -o '[0-9a-f]\{16,\}' || true)"
[ -n "$csrf" ] && pass "signed in as $admin" || die "could not sign in"

# post <path> [field=value]...; prints the path and query it sends the browser to.
post() {
  local path="$1" field
  shift
  local fields=(--data-urlencode "_csrf=$csrf")
  for field in "$@"; do
    fields+=(--data-urlencode "$field")
  done
  web -o /dev/null -w '%{redirect_url}' "${fields[@]}" "$PANEL$path" | sed "s|^$PANEL||"
}

step "Pages"
for path in / /admin/instance /admin/databases /admin/users /admin/security /admin/events \
  /admin/settings; do
  expect "GET $path" "$(web -o "$work/page" -w '%{http_code}' "$PANEL$path")" 200
done

step "Hostname"
old_host="$(hostname)"
expect "change it" "$(post /admin/settings/hostname hostname=acp-smoke)" "/admin/settings?done=1"
expect "hostname" "$(hostname)" acp-smoke
expect "/etc/hosts" "$(grep -c '^127\.0\.1\.1[[:space:]].*acp-smoke' /etc/hosts || true)" 1
expect "a bad name" "$(post /admin/settings/hostname 'hostname=a b')" "/admin/settings?error=invalid"
expect "put back" "$(post /admin/settings/hostname "hostname=$old_host")" "/admin/settings?done=1"
expect "hostname again" "$(hostname)" "${old_host,,}"

step "Time zone"
old_zone="$(timedatectl show -p Timezone --value)"
utc="$(date +%s)"
expect "change it" "$(post /admin/settings/timezone timezone=Asia/Tokyo)" "/admin/settings?done=1"
expect "timedatectl" "$(timedatectl show -p Timezone --value)" Asia/Tokyo
expect "date" "$(date +%Z)" JST
expect "put back" "$(post /admin/settings/timezone "timezone=$old_zone")" "/admin/settings?done=1"
expect "time zone again" "$(timedatectl show -p Timezone --value)" "$old_zone"
drift=$(($(date +%s) - utc))
[ "${drift#-}" -lt 60 ] && pass "the clock itself did not move" || fail "the clock moved by $drift s"

step "Services"
before="$(systemctl show -p MainPID --value openresty)"
expect "restart OpenResty" "$(post /admin/instance/service service=openresty action=restart)" \
  "/admin/instance?done=1"
after="$(systemctl show -p MainPID --value openresty)"
[ "$after" != 0 ] && [ "$after" != "$before" ] && pass "new process: $before -> $after" ||
  fail "the process did not change: $before -> $after"
web "$PANEL/admin/instance" >"$work/instance"
grep -q ">$after<" "$work/instance" && pass "the page shows the new PID" || fail "old PID on the page"
case "$(post /admin/instance/service service=daemon action=stop)" in
  "/admin/instance?error="*) pass "the daemon cannot be stopped from the panel" ;;
  *) fail "stopping the daemon was not refused" ;;
esac
expect "daemon still runs" "$(systemctl is-active acpalius-daemon)" active

step "Processes"
runuser -u nobody -- sleep 600 &
sleeper=$!
# The daemon samples the processes every five seconds.
sleep 7
pid="$(pgrep -u nobody -f '^sleep 600$' | head -n 1)"
started="$(awk '{print $22}' "/proc/$pid/stat")"
web "$PANEL/admin/instance/processes" >"$work/processes"
grep -q "data-pid=\"$pid\"" "$work/processes" && pass "the process is listed" || fail "not listed"
expect "terminate it" "$(post /admin/instance/signal "pid=$pid" "started=$started" command=sleep)" \
  "/admin/instance?done=1"
sleep 1
[ ! -e "/proc/$pid" ] && pass "it is gone" || fail "it still runs"
daemon="$(systemctl show -p MainPID --value acpalius-daemon)"
expect "the daemon is protected" \
  "$(post /admin/instance/signal "pid=$daemon" "started=$(awk '{print $22}' "/proc/$daemon/stat")" \
    command=acpalius-daemon)" "/admin/instance?error=refused"

step "Firewall"
if nft list table inet acpalius >/dev/null 2>&1; then wall_was=on; else wall_was=off; fi
if [ "$wall_was" = off ]; then
  expect "turn on" "$(post /admin/security/firewall change=enable)" "/admin/security?done=1"
fi
expect "policy" "$(nft list table inet acpalius | grep -c 'policy drop' || true)" 1
expect "open 2222" "$(post /admin/security/firewall change=open port=2222 protocol=tcp)" \
  "/admin/security?done=1"
nft list table inet acpalius | grep -q 2222 && pass "rule is loaded" || fail "rule is missing"
wait_panel "$PANEL" && pass "the panel still answers" || fail "the panel is cut off"
expect "close 2222" "$(post /admin/security/firewall change=close port=2222 protocol=tcp)" \
  "/admin/security?done=1"
nft list table inet acpalius | grep -q 2222 && fail "rule is still loaded" || pass "rule is gone"
if [ "$wall_was" = off ]; then
  expect "turn off" "$(post /admin/security/firewall change=disable)" "/admin/security?done=1"
  nft list table inet acpalius >/dev/null 2>&1 && fail "the table is still there" ||
    pass "the table is gone"
fi

step "Panel name and certificate"
name=panel.acpalius.test
expect "set it" \
  "$(post /admin/settings/panel port=8870 "domain=$name" certificate=self_signed)" \
  "/admin/settings?done=1"
sleep 1
subject="$(openssl s_client -connect 127.0.0.1:443 -servername "$name" </dev/null 2>/dev/null |
  openssl x509 -noout -subject 2>/dev/null || true)"
case "$subject" in *"$name"*) pass "certificate is served" ;; *) fail "certificate: $subject" ;; esac
# A hosted site runs on this server; it must not reach the panel this way.
for address in 127.0.0.1 $(hostname -I); do
  case "$address" in *:*) continue ;; esac
  expect "from this server via $address" \
    "$(curl -sk --max-time 10 -o /dev/null -w '%{http_code}' --resolve "$name:443:$address" \
      "https://$name/login" || true)" 403
done
expect "remove it" "$(post /admin/settings/panel port=8870 domain=)" "/admin/settings?done=1"

step "Panel port"
expect "move to 8871" "$(post /admin/settings/panel port=8871 domain=)" "/admin/settings?done=1"
wait_panel https://127.0.0.1:8871 && pass "the panel answers on 8871" || fail "not on 8871"
PANEL=https://127.0.0.1:8871
expect "move back" "$(post /admin/settings/panel port=8870 domain=)" "/admin/settings?done=1"
PANEL=https://127.0.0.1:8870
# Without a name the panel serves HTTPS with its own certificate.
curl() { command curl -k "$@"; }
wait_panel "$PANEL" && pass "the panel answers on 8870" || fail "not back on 8870"

step "Cloudflare token"
# Needs the internet: Cloudflare itself says whether a token works.
expect "a made up token" \
  "$(post /admin/settings/cloudflare "token=notarealtoken$(date +%s)")" \
  "/admin/settings?error=rejected"

step "Events"
web "$PANEL/admin/events" >"$work/events"
for action in server.hostname server.timezone panel.access; do
  grep -q "$action" "$work/events" && pass "noted: $action" || fail "not noted: $action"
done

step "Result"
if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
