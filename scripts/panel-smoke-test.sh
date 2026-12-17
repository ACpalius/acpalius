#!/usr/bin/env bash
# End-to-end check of the panel on a real, DISPOSABLE Ubuntu 24.04 server:
# creates a site through the API, reaches it over HTTP and SFTP, deletes it.
#
#   cargo build --release
#   sudo ./scripts/panel-smoke-test.sh --yes-this-server-is-disposable
#
# Run dev-setup-ubuntu.sh first. The script installs ACpalius, adds a test
# administrator and an API key, and leaves both behind. PHP_VERSION and BIN_DIR
# override the defaults.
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

[ "${1:-}" = --yes-this-server-is-disposable ] ||
  die "this changes the server; pass --yes-this-server-is-disposable"
[ "$(id -u)" -eq 0 ] || die "run with sudo"
if [ -z "${PHP_VERSION:-}" ]; then
  if [ -x /usr/sbin/php-fpm8.4 ]; then PHP_VERSION=8.4; else PHP_VERSION=8.3; fi
fi
for tool in curl python3 sftp ssh-keygen runuser ss; do
  command -v "$tool" >/dev/null || die "$tool is missing"
done

work="$(mktemp -d)"
cleanup() {
  status=$?
  if [ "$status" -ne 0 ]; then
    journalctl -u acpalius-daemon -u acpalius-web --no-pager -n 60 || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT
cd /
umask 022

step "Install"
"$repo/scripts/install.sh" "$bin"
for _ in $(seq 1 50); do
  curl -sf -o /dev/null "$PANEL/login" && break
  sleep 0.2
done

step "Privileges and permissions"
expect() {
  [ "$2" = "$3" ] && pass "$1: $2" || fail "$1: '$2', expected '$3'"
}
expect "panel service" "$(systemctl is-active acpalius-web || true)" active
pid="$(systemctl show -p MainPID --value acpalius-web)"
expect "panel user" "$(ps -o user:20= -p "$pid" | tr -d ' ')" acpalius-web
expect "panel address" "$(ss -ltnH 'sport = :8870' | awk '{print $4}')" 0.0.0.0:8870
expect "state directory" "$(stat -c '%a %U %G' /var/lib/acpalius)" "3770 root acpalius"
expect "state database" "$(stat -c '%a %U %G' /var/lib/acpalius/state.db)" "660 root acpalius"
# The panel's user must not be able to swap the database for a link.
runuser -u acpalius-web -- mv /var/lib/acpalius/state.db /var/lib/acpalius/x 2>/dev/null &&
  fail "the panel user renamed state.db" || pass "the panel user cannot replace state.db"

step "Administrator and API key"
admin="smoke$(date +%s)"
password="$(head -c 24 /dev/urandom | base64)"
printf '%s\n' "$password" | acpalius-cli create-admin "$admin" --password-stdin >/dev/null
# Credentials go through the environment, not the argument list.
token="$(PANEL="$PANEL" ADMIN="$admin" PASSWORD="$password" python3 - <<'PY'
import http.cookiejar, os, re
import urllib.parse, urllib.request
import ssl

panel = os.environ["PANEL"]
opener = urllib.request.build_opener(urllib.request.HTTPSHandler(context=ssl._create_unverified_context()),
                                     urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

def page(path, fields=None):
    data = urllib.parse.urlencode(fields).encode() if fields is not None else None
    return opener.open(panel + path, data, timeout=30).read().decode()

# A new administrator has two-factor login off.
page("/login", {"username": os.environ["ADMIN"], "password": os.environ["PASSWORD"]})
csrf = re.search(r'name="_csrf" value="([0-9a-f]+)"', page("/")).group(1)
created = page("/api-keys", {"_csrf": csrf, "name": os.environ["ADMIN"], "scope": "write",
                             "allowed_ips": "127.0.0.1"})
print(re.search(r"acp_[0-9a-f]{64}", created).group(0))
PY
)"
[ -n "$token" ] && pass "logged in and created an API key" || die "no API key"
# A header file keeps the token out of the process list.
install -m 0600 /dev/null "$work/auth"
printf 'Authorization: Bearer %s\n' "$token" >"$work/auth"

api() { curl -s --max-time 30 -H "@$work/auth" -H 'Content-Type: application/json' "$@"; }
field() { python3 -c 'import json,sys; print(json.load(sys.stdin)[sys.argv[1]])' "$1"; }
wait_job() {
  local status=""
  for _ in $(seq 1 240); do
    status="$(api "$PANEL/api/v1/jobs/$1" | field status)"
    case "$status" in done | failed) break ;; esac
    sleep 0.5
  done
  [ "$status" = done ] && pass "job $1 ($2) finished" ||
    { fail "job $1 ($2) is $status: $(api "$PANEL/api/v1/jobs/$1")"; return 1; }
}

step "Create a site through the API"
domain="$admin.acpalius.test"
user="p${admin#smoke}"
created="$(api -d "{\"domain\":\"$domain\",\"site_user\":\"$user\",\"framework\":\"generic\",\"php_version\":\"$PHP_VERSION\",\"memory_limit_mb\":256,\"cpu_quota_pct\":100}" "$PANEL/api/v1/sites")"
id="$(field site_id <<<"$created")"
wait_job "$(field job_id <<<"$created")" provision
expect "site status" "$(api "$PANEL/api/v1/sites/$id" | field status)" active
echo '<?php echo "panel-ok ", posix_getpwuid(posix_geteuid())["name"];' |
  runuser -u "$user" -- tee "/home/$user/htdocs/$domain/index.php" >/dev/null
# OpenResty reloads gracefully, so give the new vhost a moment.
body=""
for _ in $(seq 1 20); do
  body="$(curl -s --max-time 20 -H "Host: $domain" http://127.0.0.1/ || true)"
  [ "$body" = "panel-ok $user" ] && break
  sleep 0.25
done
expect "HTTP" "$body" "panel-ok $user"

step "A site cannot reach the panel"
expect "panel from root" "$(curl -s -o /dev/null -w '%{http_code}' "$PANEL/login")" 200
expect "panel from $user" \
  "$(runuser -u "$user" -- curl -ks -o /dev/null -w '%{http_code}' "$PANEL/login")" 403

expect "plain HTTP is sent to HTTPS" \
  "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:8870/login")" 301

step "SSH key and SFTP"
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
added="$(api -d "{\"name\":\"smoke\",\"public_key\":\"$(cat "$work/key.pub")\"}" "$PANEL/api/v1/sites/$id/ssh-keys")"
wait_job "$(field job_id <<<"$added")" "ssh keys"
options=(-i "$work/key" -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=10
  -o StrictHostKeyChecking=no -o "UserKnownHostsFile=$work/known_hosts")
printf 'pwd\n' | sftp -q -b - "${options[@]}" "$user@127.0.0.1" >/dev/null 2>&1 &&
  pass "$user logs in over SFTP with the key from the panel" || fail "SFTP login failed"

step "Delete the site"
deleted="$(api -X DELETE "$PANEL/api/v1/sites/$id")"
wait_job "$(field job_id <<<"$deleted")" delete
expect "site record" "$(api -o /dev/null -w '%{http_code}' "$PANEL/api/v1/sites/$id")" 404
id -u "$user" >/dev/null 2>&1 && fail "user $user still exists" || pass "user $user is gone"
for path in "/home/$user" "/etc/acpalius/ssh/keys/$user" \
  "/etc/acpalius/openresty/sites/site_$id.conf" "/etc/acpalius/php/$user.conf" \
  "/etc/systemd/system/acpalius-fpm-$user.service"; do
  [ ! -e "$path" ] && pass "removed $path" || fail "$path is still there"
done

step "Result"
if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
