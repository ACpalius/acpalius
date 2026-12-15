#!/usr/bin/env bash
# End-to-end check of Phase 1 on a real, DISPOSABLE Ubuntu 24.04 server.
#
#   cargo build --release
#   sudo ./scripts/smoke-test.sh --yes-this-server-is-disposable
#   (reboot)
#   sudo ./scripts/smoke-test.sh --after-reboot
#
# Run dev-setup-ubuntu.sh first. The first form installs the daemon, creates
# site_1 (Laravel layout) and site_2 (generic), replaces the OpenResty main
# config and adds sshd rules. --after-reboot changes no configuration and starts
# no site: it checks that everything came back on its own.
# DAEMON_BIN and PHP_VERSION override the defaults.
set -euo pipefail

SOCK=/run/acpalius/daemon.sock
DB=/var/lib/acpalius/state.db
KEY_FILE=/etc/acpalius/ssh/keys/site_1
repo="$(cd "$(dirname "$0")/.." && pwd)"
DAEMON_BIN="$(readlink -f "${DAEMON_BIN:-$repo/target/release/acpalius-daemon}")"

die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n==> %s\n' "$*"; }

failures=0
pass() { printf '  PASS  %s\n' "$*"; }
fail() { printf '  FAIL  %s\n' "$*"; failures=$((failures + 1)); }

case "${1:-}" in
  --yes-this-server-is-disposable) mode=setup ;;
  --after-reboot) mode=verify ;;
  *) die "this rewrites server configuration; pass --yes-this-server-is-disposable" ;;
esac
[ "$(id -u)" -eq 0 ] || die "run with sudo"
if [ -z "${PHP_VERSION:-}" ]; then
  if [ -x /usr/sbin/php-fpm8.4 ]; then PHP_VERSION=8.4; else PHP_VERSION=8.3; fi
fi
case "$PHP_VERSION" in 8.3 | 8.4) ;; *) die "PHP_VERSION must be 8.3 or 8.4" ;; esac
[ -x "/usr/sbin/php-fpm$PHP_VERSION" ] || die "php-fpm$PHP_VERSION is missing"
for tool in openresty sshd setfacl socat sqlite3 curl sftp ssh ssh-keygen runuser; do
  command -v "$tool" >/dev/null || die "$tool is missing; run dev-setup-ubuntu.sh"
done
getent group acpalius >/dev/null || die "group acpalius is missing; run dev-setup-ubuntu.sh"
[ "$mode" = verify ] || [ -x "$DAEMON_BIN" ] || die "$DAEMON_BIN not found; build it first"

work="$(mktemp -d)"
key_installed=0
cleanup() {
  status=$?
  [ "$key_installed" -eq 0 ] || rm -f "$KEY_FILE"
  if [ "$status" -ne 0 ]; then
    printf '\n--- daemon log ---\n'
    journalctl -u acpalius-daemon --no-pager -n 60 || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT
# Site users must not inherit a working directory they cannot enter.
cd /
umask 022

if [ "$mode" = setup ]; then
  step "Install ACpalius"
  "$repo/scripts/install.sh" "$(dirname "$DAEMON_BIN")"
else
  step "Wait for the boot to finish"
  timeout 180 systemctl is-system-running --wait || true
fi
for _ in $(seq 1 100); do
  [ -S "$SOCK" ] && break
  sleep 0.2
done
[ -S "$SOCK" ] || die "the daemon did not create $SOCK"
[ "$(stat -c '%a %G' "$SOCK")" = "660 acpalius" ] && pass "socket is 0660, group acpalius" ||
  fail "socket permissions: $(stat -c '%a %G' "$SOCK")"

# Sends one request and requires exactly the expected response.
request() {
  local body="$1" expected="$2" response
  response="$(printf '%s\n' "$body" | socat -t 120 - "UNIX-CONNECT:$SOCK")"
  [ "$response" = "$expected" ] || die "$body -> ${response:-no response}"
  pass "$body -> $response"
}
docroot() {
  if [ "$1" -eq 1 ]; then
    echo /home/site_1/htdocs/site1.acpalius.test/public
  else
    echo /home/site_2/htdocs/site2.acpalius.test
  fi
}
# Writes stdin to a file as the site user; root never writes into site trees.
write_as() { runuser -u "$1" -- tee "$2" >/dev/null; }

setup_sites() {
step "Seed state.db (there is no API for creating sites yet)"
sqlite3 -cmd '.timeout 5000' "$DB" "INSERT OR IGNORE INTO sites
  (id, domain, site_user, framework, php_version, memory_limit_mb, cpu_quota_pct, root_dir, status) VALUES
  (1, 'site1.acpalius.test', 'site_1', 'laravel', '$PHP_VERSION', 256, 100, 'public', 'active'),
  (2, 'site2.acpalius.test', 'site_2', 'generic', '$PHP_VERSION', 256, 100, '', 'active');"
# These two rows are this script's: a root folder changed in the panel since
# an earlier run would otherwise survive the INSERT above.
sqlite3 -cmd '.timeout 5000' "$DB" \
  "UPDATE sites SET root_dir = CASE id WHEN 1 THEN 'public' ELSE '' END, vhost_custom = NULL
   WHERE id IN (1, 2) AND domain = 'site' || id || '.acpalius.test'"
rows="$(sqlite3 -cmd '.timeout 5000' "$DB" \
  "SELECT id, domain, framework, php_version FROM sites WHERE id IN (1, 2) ORDER BY id")"
[ "$rows" = "1|site1.acpalius.test|laravel|$PHP_VERSION
2|site2.acpalius.test|generic|$PHP_VERSION" ] ||
  die "state.db already holds other data for sites 1 and 2: $rows"

step "Apply configuration over the socket"
request '{"op":"apply_server_config"}' '{"result":"server_configured"}'
for id in 1 2; do
  request "{\"op\":\"apply_cage\",\"site_id\":$id}" "{\"result\":\"applied\",\"site_id\":$id}"
done
for id in 1 2; do
  request "{\"op\":\"apply_vhost\",\"site_id\":$id}" "{\"result\":\"applied\",\"site_id\":$id}"
done

step "Test content"
for id in 1 2; do
  other=$((3 - id))
  {
    printf '<?php\n$self = "site_%s";\n$other = "site_%s";\n$secret = "%s/secret.txt";\n' \
      "$id" "$other" "$(docroot "$other")"
    cat <<'PHP'
if (isset($_GET['probe'])) {
    $open = fn (string $site) => @stream_socket_client("unix:///run/acpalius/$site/fpm.sock") !== false;
    echo 'self=', $open($self) ? 'open' : 'closed';
    echo ' socket=', $open($other) ? 'open' : 'denied';
    echo ' read=', @file_get_contents($secret) === false ? 'denied' : 'open';
    exit;
}
echo "ACPALIUS $self user=", posix_getpwuid(posix_geteuid())['name'];
PHP
  } | write_as "site_$id" "$(docroot "$id")/index.php"
  echo "secret of site_$id" | write_as "site_$id" "$(docroot "$id")/secret.txt"
done
echo 'APP_KEY=secret' | write_as site_1 "$(docroot 1)/.env"
storage=/home/site_1/htdocs/site1.acpalius.test/storage/app/public
echo 'static file' | write_as site_1 "$storage/hello.txt"
echo '<?php echo "executed";' | write_as site_1 "$storage/evil.php"
runuser -u site_1 -- ln -sfn ../storage/app/public "$(docroot 1)/storage"
}
# Called from an `if`, not `||`, which would switch off `set -e` inside.
if [ "$mode" = setup ]; then
  setup_sites
fi

step "Services: running and enabled, without this script starting them"
request '{"op":"ping"}' '{"result":"pong","version":"0.1.0"}'
for unit in acpalius-daemon openresty acpalius-fpm-site_1 acpalius-fpm-site_2; do
  state="$(systemctl is-active "$unit" || true) $(systemctl is-enabled "$unit" || true)"
  if [ "$state" = "active enabled" ]; then
    pass "$unit is active and enabled"
  else
    fail "$unit is $state"
    journalctl -u "$unit" --no-pager -n 30
  fi
done

# status <host> <path>: prints the HTTP status, the body goes to $work/body.
status() {
  : >"$work/body"
  curl -s --max-time 20 -o "$work/body" -w '%{http_code}' -H "Host: $1" "http://127.0.0.1$2" || true
}
expect_status() {
  local host="$1" path="$2" expected="$3" actual
  actual="$(status "$host" "$path")"
  [ "$actual" = "$expected" ] && pass "$host$path -> $actual" ||
    fail "$host$path -> $actual, expected $expected: $(head -c 300 "$work/body")"
}
expect_body() {
  grep -qF -- "$1" "$work/body" && pass "body contains '$1'" ||
    fail "body lacks '$1': $(head -c 300 "$work/body")"
}

step "HTTP"
for id in 1 2; do
  expect_status "site$id.acpalius.test" / 200
  expect_body "ACPALIUS site_$id user=site_$id"
done
expect_status site1.acpalius.test /storage/hello.txt 200
expect_body "static file"
expect_status site1.acpalius.test /storage/evil.php 404
expect_status site1.acpalius.test /.env 404
# An unclaimed host name is dropped without a response (nginx 444).
expect_status nobody.acpalius.test / 000

step "Isolation: kernel permissions"
# Positive controls, so that a refusal below cannot be caused by a dead socket.
can_connect() { runuser -u "$1" -- socat -u OPEN:/dev/null "UNIX-CONNECT:$2"; }
for user in www-data site_2; do
  can_connect "$user" /run/acpalius/site_2/fpm.sock && pass "$user can connect to site_2's socket" ||
    fail "$user cannot connect to site_2's socket"
done
runuser -u site_1 -- cat "$(docroot 1)/secret.txt" >/dev/null && pass "site_1 reads its own file" ||
  fail "site_1 cannot read its own file"

# denied <description> <user> <command...>: must fail with "Permission denied".
denied() {
  local what="$1" user="$2" output
  shift 2
  if output="$(LC_ALL=C runuser -u "$user" -- "$@" 2>&1)"; then
    fail "$what: it succeeded"
  elif grep -qi 'permission denied' <<<"$output"; then
    pass "$what: permission denied"
  else
    fail "$what: failed for another reason: $output"
  fi
}
for id in 1 2; do
  me="site_$id"
  other=$((3 - id))
  # The home itself is root's and readable, as the SFTP chroot needs it to be.
  denied "$me lists site_$other's projects" "$me" ls "/home/site_$other/htdocs"
  denied "$me reads site_$other's file" "$me" cat "$(docroot "$other")/secret.txt"
  denied "$me connects to site_$other's FPM socket" "$me" \
    socat -u OPEN:/dev/null "UNIX-CONNECT:/run/acpalius/site_$other/fpm.sock"
  denied "$me reads site_$other's access log" "$me" cat "/var/log/acpalius/site_$other/access.log"
  denied "$me connects to the root daemon" "$me" socat -u OPEN:/dev/null "UNIX-CONNECT:$SOCK"
  denied "$me reads state.db" "$me" cat "$DB"
done

step "Isolation: from PHP inside each site"
for id in 1 2; do
  expect_status "site$id.acpalius.test" '/?probe=1' 200
  expect_body "self=open socket=denied read=denied"
done

step "Log rotation"
log=/var/log/acpalius/site_1/access.log
mv "$log" "$log.1"
openresty -s reopen
sleep 1
expect_status site1.acpalius.test / 200
sleep 1
[ -s "$log" ] && pass "OpenResty reopened the site log" || fail "nothing was written to the new $log"

step "SFTP: key only, chrooted, no shell"
[ ! -e "$KEY_FILE" ] || die "$KEY_FILE already exists; not overwriting it"
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
install -o root -g root -m 0644 "$work/key.pub" "$KEY_FILE"
key_installed=1
options=(-i "$work/key" -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=10
  -o StrictHostKeyChecking=no -o "UserKnownHostsFile=$work/known_hosts")

if listing="$(printf 'cd /..\npwd\nls -1\n' | sftp -q -b - "${options[@]}" site_1@127.0.0.1 2>&1)"; then
  pass "site_1 logs in with its key"
  grep -q 'htdocs' <<<"$listing" && ! grep -qw 'etc' <<<"$listing" &&
    pass "the session is confined to the site directory" || fail "unexpected listing: $listing"
else
  fail "SFTP login failed: $listing"
  journalctl -u ssh --no-pager -n 20
fi
output="$(ssh "${options[@]}" site_1@127.0.0.1 id </dev/null 2>&1 || true)"
grep -q 'uid=' <<<"$output" && fail "site_1 ran a command over SSH: $output" ||
  pass "no command execution over SSH"
if printf 'pwd\n' | sftp -q -b - "${options[@]}" site_2@127.0.0.1 >/dev/null 2>&1; then
  fail "site_1's key opened site_2"
else
  pass "site_1's key does not open site_2"
fi

step "Result"
if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
