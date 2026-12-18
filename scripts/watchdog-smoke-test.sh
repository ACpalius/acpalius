#!/usr/bin/env bash
# End-to-end check of what looks after a real, DISPOSABLE Ubuntu 24.04 server:
# the watchdog, the repair at startup, the monthly transfer limit, log
# rotation, the state.db backup and the server-wide PHP settings.
#
#   cargo build --release
#   sudo ./scripts/watchdog-smoke-test.sh --yes-this-server-is-disposable
#
# Run dev-setup-ubuntu.sh first; add --with-redis to check the Redis cage too.
# The script damages state.db on purpose and lets the daemon restore it. It
# installs ACpalius, adds a test administrator and leaves it behind.
# PHP_VERSION and BIN_DIR override the defaults.
set -euo pipefail

PANEL=https://127.0.0.1:8870
# Without a name the panel serves HTTPS with its own certificate.
curl() { command curl -k "$@"; }
repo="$(cd "$(dirname "$0")/.." && pwd)"
bin="$(readlink -f "${BIN_DIR:-$repo/target/release}")"
db=/var/lib/acpalius/state.db
backup=/var/lib/acpalius-backup/state.db.backup

die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n==> %s\n' "$*"; }
failures=0
pass() { printf '  PASS  %s\n' "$*"; }
fail() { printf '  FAIL  %s\n' "$*"; failures=$((failures + 1)); }
expect() {
  [ "$2" = "$3" ] && pass "$1: $2" || fail "$1: '$2', expected '$3'"
}
# within <seconds> <what> <command...>: the watchdog works in rounds.
within() {
  local seconds="$1" what="$2" end
  shift 2
  end=$((SECONDS + seconds))
  until "$@" >/dev/null 2>&1; do
    if [ "$SECONDS" -ge "$end" ]; then
      fail "$what: not within ${seconds}s"
      return
    fi
    sleep 1
  done
  pass "$what"
}

[ "${1:-}" = --yes-this-server-is-disposable ] ||
  die "this changes the server; pass --yes-this-server-is-disposable"
[ "$(id -u)" -eq 0 ] || die "run with sudo"
if [ -z "${PHP_VERSION:-}" ]; then
  if [ -x /usr/sbin/php-fpm8.4 ]; then PHP_VERSION=8.4; else PHP_VERSION=8.3; fi
fi
for tool in curl runuser sqlite3 logrotate; do
  command -v "$tool" >/dev/null || die "$tool is missing"
done
redis=0
[ ! -x /usr/bin/redis-server ] || redis=1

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
panel_up() { curl -sf -o /dev/null "$PANEL/login"; }
within 20 "the panel answers" panel_up

step "Administrator and sign in"
admin="dog$(date +%s)"
password="$(head -c 24 /dev/urandom | base64)"
printf '%s\n' "$password" | acpalius-cli create-admin "$admin" --password-stdin >/dev/null
install -m 0600 /dev/null "$work/password"
printf '%s' "$password" >"$work/password"

web() { curl -s --max-time 60 -b "$work/jar" -c "$work/jar" "$@"; }
code() { web -o /dev/null -w '%{http_code}' "$@"; }
web -o /dev/null --data-urlencode "username=$admin" \
  --data-urlencode "password@$work/password" "$PANEL/login"
csrf="$(web "$PANEL/" | grep -o 'name="_csrf" value="[0-9a-f]*"' |
  head -n 1 | grep -o '[0-9a-f]\{16,\}' || true)"
[ -n "$csrf" ] && pass "signed in as $admin" || die "could not sign in"

post() {
  local path="$1" field
  shift
  local fields=(--data-urlencode "_csrf=$csrf")
  for field in "$@"; do
    fields+=(--data-urlencode "$field")
  done
  web -o "$work/answer" -w '%{redirect_url}' "${fields[@]}" "$PANEL$path"
}
wait_site() {
  local state=""
  for _ in $(seq 1 240); do
    state="$(web "$PANEL/sites/$1/status" | grep -o 'data-state="[a-z]*"' | cut -d'"' -f2 || true)"
    case "$state" in done | failed) break ;; esac
    sleep 0.5
  done
  [ "$state" = done ] && pass "$2" || fail "$2: the job is '$state'"
}

step "A site"
domain="w.$admin.acpalius.test"
user="wd$(date +%s | tail -c 6)"
location="$(post /sites "domain=$domain" "site_user=$user" framework=generic "php_version=$PHP_VERSION" \
  memory_limit_mb=256 cpu_quota_pct=100)"
id="${location##*/}"
[[ "$id" =~ ^[0-9]+$ ]] || die "the site was not created: $location"
wait_site "$id" "created $user"
project="/home/$user/htdocs/$domain"
runuser -u "$user" -- tee "$project/index.php" >/dev/null <<'PHP'
<?php echo ini_get('default_socket_timeout'), ' ', (int) extension_loaded('zip');
PHP
page() { curl -s --max-time 20 -H "Host: $domain" http://127.0.0.1/; }
status() { curl -s --max-time 20 -o /dev/null -w '%{http_code}' -H "Host: $domain" http://127.0.0.1/; }
page_is() { [ "$(page)" = "$1" ]; }
status_is() { [ "$(status)" = "$1" ]; }
within 10 "the site answers" status_is 200
fpm="acpalius-fpm-$user.service"
events() { sqlite3 "$db" "SELECT count(*) FROM events WHERE $1"; }
has_event() { [ "$(events "$1")" -gt 0 ]; }

step "The watchdog starts a stopped service again"
systemctl stop "$fpm"
# Its first round comes 30 s after the daemon started, then every 15 s.
within 60 "$fpm is active again" systemctl is-active --quiet "$fpm"
within 30 "it is written down" has_event "source = '$fpm'"

step "Missing files are rebuilt when the daemon starts"
rm "/etc/acpalius/openresty/sites/site_$id.conf" "/etc/acpalius/php/$user.conf"
systemctl restart acpalius-daemon
within 30 "vhost is back" test -f "/etc/acpalius/openresty/sites/site_$id.conf"
within 30 "pool is back" test -f "/etc/acpalius/php/$user.conf"
within 15 "the site answers" status_is 200
within 15 "the repair is written down" has_event "source = '$user' AND message LIKE '%rebuilt%'"

step "Monthly transfer limit"
limits=(memory_limit_mb=256 cpu_quota_pct=100 disk_limit_gb=10)
post "/sites/$id/limits" "${limits[@]}" monthly_transfer_gb=1 >/dev/null
wait_site "$id" "limit set to 1 GB"
quota_log="/var/log/acpalius/site_$id/quota.log"
printf '%s 1073741824 0\n' "$(date -u -Iseconds)" >>"$quota_log"
within 40 "a site over its limit answers 509" status_is 509
post "/sites/$id/limits" "${limits[@]}" monthly_transfer_gb=100 >/dev/null
wait_site "$id" "limit raised"
within 40 "and answers again below it" status_is 200

step "Log rotation"
used() { sqlite3 "$db" "SELECT bytes_used FROM site_traffic_usage WHERE site_id = $id"; }
used_more_than() { [ "$(used)" -gt "$1" ]; }
logrotate -f /etc/logrotate.d/acpalius && pass "logrotate accepts the file" || fail "logrotate failed"
[ -f "$quota_log.1" ] && pass "quota.log was rotated" || fail "no $quota_log.1"
before="$(used)"
expect "the site after rotation" "$(status)" 200
within 10 "OpenResty writes to the new log" test -s "$quota_log"
within 40 "transfer is still counted" used_more_than "$before"

step "state.db backup and restore"
rm -f "$backup"
systemctl restart acpalius-daemon
within 70 "a backup is taken" test -s "$backup"
expect "backup directory" "$(stat -c '%a %U' "$(dirname "$backup")")" "700 root"
systemctl stop acpalius-web acpalius-daemon
printf 'this is not a database\n' >"$db"
rm -f "$db-wal" "$db-shm"
systemctl start acpalius-daemon acpalius-web
within 30 "the database is sound again" sqlite3 "$db" "SELECT count(*) FROM sites"
within 20 "the panel answers" panel_up
expect "the site is still listed" "$(code "$PANEL/sites/$id")" 200
within 20 "the restore is written down" has_event "source = 'state.db'"
expect "database mode" "$(stat -c '%a %U %G' "$db")" "660 root acpalius"
rm -f "$db".corrupt-*

step "Service Settings: PHP"
base=/admin/instance/settings/php
override="/etc/php/$PHP_VERSION/fpm/conf.d/99-acpalius-custom.ini"
done_url="$PANEL$base?version=$PHP_VERSION&done=1"
expect "saving comes back as done" \
  "$(post "$base/custom" "version=$PHP_VERSION" "custom_ini=default_socket_timeout = 45")" "$done_url"
[ -f "$override" ] && pass "override written" || fail "no $override"
within 20 "the site sees the value" page_is "45 1"
location="$(post "$base/custom" "version=$PHP_VERSION" "custom_ini=ffi.enable = true")"
case "$location" in
*error=invalid*) pass "an unlisted directive is refused" ;;
*) fail "ffi.enable was not refused: $location" ;;
esac
expect "disable zip" \
  "$(post "$base/extension" "version=$PHP_VERSION" extension=zip enabled=false)" "$done_url"
within 20 "zip is not loaded" page_is "45 0"
expect "enable zip" \
  "$(post "$base/extension" "version=$PHP_VERSION" extension=zip enabled=true)" "$done_url"
within 20 "zip is loaded" page_is "45 1"
expect "reset" "$(post "$base/reset" "version=$PHP_VERSION")" "$done_url"
[ ! -e "$override" ] && pass "override removed" || fail "$override is still there"
within 20 "the default is back" page_is "60 1"

step "Service Settings: OpenResty"
base=/admin/instance/settings/openresty
conf=/etc/openresty/nginx.conf
expect "saving comes back as done" \
  "$(post "$base/save" client_max_body_mb=100 keepalive_timeout_s=20 worker_connections=512 gzip=on)" \
  "$PANEL$base?done=1"
loaded="$(openresty -T 2>/dev/null || true)"
for line in "client_max_body_size 100m;" "keepalive_timeout 20;" "worker_connections 512;" "gzip on;"; do
  case "$loaded" in
  *"$line"*) pass "OpenResty loads: $line" ;;
  *) fail "OpenResty does not load: $line" ;;
  esac
done
within 10 "the site still answers" status_is 200
location="$(post "$base/save" client_max_body_mb=0 keepalive_timeout_s=20 worker_connections=512)"
case "$location" in
*error=invalid*) pass "a body limit of 0 is refused" ;;
*) fail "a body limit of 0 was not refused: $location" ;;
esac
grep -q 'client_max_body_size 100m;' "$conf" && pass "the refused value left the file alone" ||
  fail "$conf changed"
expect "reset" "$(post "$base/reset")" "$PANEL$base?done=1"
grep -q 'client_max_body_size 64m;' "$conf" && pass "defaults are back" || fail "defaults are not back"
within 10 "the site still answers" status_is 200

if [ -x /usr/sbin/mariadbd ]; then
  step "Service Settings: MariaDB"
  base=/admin/instance/settings/mariadb
  cnf=/etc/mysql/mariadb.conf.d/99-acpalius.cnf
  expect "saving comes back as done" \
    "$(post "$base/save" max_connections=222 innodb_buffer_pool_mb= max_allowed_packet_mb=32 slow_query_log=on long_query_time_s=3)" \
    "$PANEL$base?done=1"
  asked() { mariadb -N -e "SELECT $1" 2>/dev/null; }
  within 60 "MariaDB runs with 222 connections" test "$(asked @@max_connections)" = 222
  expect "slow query log" "$(asked @@slow_query_log)" 1
  expect "long query time" "$(asked @@long_query_time)" "3.000000"
  expect "max allowed packet" "$(asked @@max_allowed_packet)" 33554432
  location="$(post "$base/save" max_connections=5 innodb_buffer_pool_mb= max_allowed_packet_mb= long_query_time_s=2)"
  case "$location" in
  *error=invalid*) pass "too few connections are refused" ;;
  *) fail "5 connections were not refused: $location" ;;
  esac
  expect "the refused value did not change MariaDB" "$(asked @@max_connections)" 222
  expect "reset" "$(post "$base/reset")" "$PANEL$base?done=1"
  within 60 "the profile's value is back" test "$(asked @@max_connections)" != 222
  expect "slow query log is off again" "$(asked @@slow_query_log)" 0
else
  step "Service Settings: MariaDB (skipped: mariadb is not installed)"
fi

if [ "$redis" -eq 1 ]; then
  step "Redis sees no home directory"
  post "/sites/$id/cache" enabled=yes memory_mb=32 back=settings >/dev/null
  wait_site "$id" "Redis enabled"
  pid="$(systemctl show -p MainPID --value "acpalius-redis-$user.service")"
  expect "entries of /home for Redis" "$(find "/proc/$pid/root/home" -mindepth 1 | wc -l)" 0
  expect "Redis answers" \
    "$(runuser -u "$user" -- redis-cli -s "/run/acpalius-redis/$user/redis.sock" ping)" PONG
else
  step "Redis cage (skipped: redis-server is not installed)"
fi

step "Delete the site"
post "/sites/$id/delete" "confirm=$domain" >/dev/null
gone() { [ "$(code "$PANEL/sites/$id")" = 404 ]; }
within 90 "the site is gone" gone
[ ! -e "/home/$user" ] && pass "removed /home/$user" || fail "/home/$user is still there"

step "Result"
if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
