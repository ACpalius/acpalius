#!/usr/bin/env bash
# End-to-end check of the site area on a real, DISPOSABLE Ubuntu 24.04 server,
# driven the way a browser drives it: file manager, PHP settings, web root,
# vhost editor, Redis flush and site deletion.
#
#   cargo build --release
#   sudo ./scripts/site-smoke-test.sh --yes-this-server-is-disposable
#
# Run dev-setup-ubuntu.sh first; add --with-redis to check the Redis card too.
# The script installs ACpalius, adds a test administrator and leaves it behind.
# PHP_VERSION and BIN_DIR override the defaults.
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
  [ "$2" = "$3" ] && pass "$1: $2" || fail "$1: '$2', expected '$3'"
}

[ "${1:-}" = --yes-this-server-is-disposable ] ||
  die "this changes the server; pass --yes-this-server-is-disposable"
[ "$(id -u)" -eq 0 ] || die "run with sudo"
if [ -z "${PHP_VERSION:-}" ]; then
  if [ -x /usr/sbin/php-fpm8.4 ]; then PHP_VERSION=8.4; else PHP_VERSION=8.3; fi
fi
for tool in curl runuser cmp; do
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
for _ in $(seq 1 50); do
  curl -sf -o /dev/null "$PANEL/login" && break
  sleep 0.2
done

step "Administrator and sign in"
admin="site$(date +%s)"
password="$(head -c 24 /dev/urandom | base64)"
printf '%s\n' "$password" | acpalius-cli create-admin "$admin" --password-stdin >/dev/null
# A file keeps the password out of the process list.
install -m 0600 /dev/null "$work/password"
printf '%s' "$password" >"$work/password"

web() { curl -s --max-time 60 -b "$work/jar" -c "$work/jar" "$@"; }
code() { web -o /dev/null -w '%{http_code}' "$@"; }
web -o /dev/null --data-urlencode "username=$admin" \
  --data-urlencode "password@$work/password" "$PANEL/login"
csrf="$(web "$PANEL/" | grep -o 'name="_csrf" value="[0-9a-f]*"' |
  head -n 1 | grep -o '[0-9a-f]\{16,\}' || true)"
[ -n "$csrf" ] && pass "signed in as $admin" || die "could not sign in"

# A form of the panel; prints where it sends the browser.
post() {
  local path="$1" field
  shift
  local fields=(--data-urlencode "_csrf=$csrf")
  for field in "$@"; do
    fields+=(--data-urlencode "$field")
  done
  web -o "$work/answer" -w '%{redirect_url}' "${fields[@]}" "$PANEL$path"
}
# The latest job of a site, as its status card shows it.
wait_site() {
  local state=""
  for _ in $(seq 1 240); do
    state="$(web "$PANEL/sites/$1/status" | grep -o 'data-state="[a-z]*"' | cut -d'"' -f2 || true)"
    case "$state" in done | failed) break ;; esac
    sleep 0.5
  done
  [ "$state" = done ] && pass "$2" || fail "$2: the job is '$state'"
}
# A form that queues work: it must be accepted, then the work must succeed.
apply() {
  local id="$1" what="$2" path="$3" location
  shift 3
  location="$(post "$path" "$@")"
  case "$location" in
  "" | *error=*) fail "$what: not accepted (${location:-no redirect})" ;;
  *) wait_site "$id" "$what" ;;
  esac
}
# PHP and OpenResty reload gracefully, so give the new one a moment.
expect_page() {
  local body=""
  for _ in $(seq 1 20); do
    body="$(curl -s --max-time 20 -H "Host: $3" "http://127.0.0.1$4" || true)"
    [ "$body" = "$2" ] && break
    sleep 0.25
  done
  expect "$1" "$body" "$2"
}

step "Two sites"
declare -a id user domain
for n in 1 2; do
  domain[n]="s$n.$admin.acpalius.test"
  su="s${n}test"
  location="$(post /sites "domain=${domain[n]}" "site_user=$su" framework=generic "php_version=$PHP_VERSION" \
    memory_limit_mb=256 cpu_quota_pct=100)"
  id[n]="${location##*/}"
  [[ "${id[n]}" =~ ^[0-9]+$ ]] || die "site ${domain[n]} was not created: $location"
  user[n]="$su"
  wait_site "${id[n]}" "created ${user[n]}"
done
a="${id[1]}" ua="${user[1]}" ub="${user[2]}"
# The project folder, as the file manager and the server name it.
pa="htdocs/${domain[1]}"
pb="htdocs/${domain[2]}"
root_a="/home/$ua/$pa"
root_b="/home/$ub/$pb"

step "Panel pages"
for path in / /sites "/sites/$a" "/sites/$a/vhost" "/sites/$a/databases" "/sites/$a/cache" \
  "/sites/$a/ssl" "/sites/$a/security" "/sites/$a/ssh" "/sites/$a/files" "/sites/$a/cron" \
  "/sites/$a/logs" /admin/users /admin/instance /admin/security /admin/events /admin/settings /admin/databases /admin/instance/settings/php; do
  expect "$path" "$(code "$PANEL$path")" 200
done

step "File manager"
# upload <site> <path> <local file>
upload() {
  code -X PUT -H "X-CSRF-Token: $csrf" -H 'Content-Type: application/octet-stream' \
    --data-binary "@$3" "$PANEL/sites/$1/fs/file?path=$2"
}
operate() {
  code -H "X-CSRF-Token: $csrf" -H 'Content-Type: application/json' -d "$1" "$PANEL/sites/$a/fs/op"
}
printf 'first\n' >"$work/note"
expect "mkdir" "$(operate "{\"kind\":\"mkdir\",\"path\":\"$pa/docs\"}")" 204
expect "upload" "$(upload "$a" "$pa/docs/note.txt" "$work/note")" 204
expect "owner of the upload" "$(stat -c %U "$root_a/docs/note.txt")" "$ua"
web -o "$work/download" "$PANEL/sites/$a/fs/file?path=$pa/docs/note.txt"
cmp -s "$work/note" "$work/download" && pass "download matches" || fail "the download differs"
expect "listing" "$(web "$PANEL/sites/$a/fs/list?path=$pa/docs" | grep -c note.txt || true)" 1
expect "chmod" "$(operate "{\"kind\":\"chmod\",\"path\":\"$pa/docs/note.txt\",\"mode\":384}")" 204
expect "mode" "$(stat -c %a "$root_a/docs/note.txt")" 600
for format in zip tar.gz; do
  expect "compress $format" "$(operate "{\"kind\":\"compress\",\"paths\":[\"$pa/docs\"],\"to\":\"$pa/docs.$format\",\"format\":\"$format\"}")" 204
  out="out-${format%.gz}"
  expect "folder for $format" "$(operate "{\"kind\":\"mkdir\",\"path\":\"$pa/$out\"}")" 204
  expect "extract $format" "$(operate "{\"kind\":\"extract\",\"path\":\"$pa/docs.$format\",\"to\":\"$pa/$out\"}")" 204
  cmp -s "$work/note" "$root_a/$out/docs/note.txt" && pass "$format round trip" ||
    fail "$format round trip"
  expect "owner after $format" "$(stat -c %U "$root_a/$out/docs/note.txt")" "$ua"
done
expect "rename" "$(operate "{\"kind\":\"rename\",\"from\":\"$pa/docs.zip\",\"to\":\"$pa/old.zip\"}")" 204
expect "delete" "$(operate "{\"kind\":\"delete\",\"paths\":[\"$pa/old.zip\",\"$pa/docs.tar.gz\",\"$pa/out-zip\",\"$pa/out-tar\"]}")" 204
[ ! -e "$root_a/old.zip" ] && pass "deleted" || fail "old.zip is still there"

step "File manager stays inside the site"
expect "'..' is refused" "$(code "$PANEL/sites/$a/fs/file?path=../../etc/passwd")" 400
expect "a change without the token" \
  "$(code -H 'Content-Type: application/json' -d "{\"kind\":\"mkdir\",\"path\":\"$pa/x\"}" "$PANEL/sites/$a/fs/op")" 403
runuser -u "$ua" -- ln -s /etc "$root_a/etc-link"
expect "list through a link to /etc" "$(code "$PANEL/sites/$a/fs/list?path=$pa/etc-link")" 403
expect "read through a link to /etc" "$(code "$PANEL/sites/$a/fs/file?path=$pa/etc-link/hostname")" 403
runuser -u "$ua" -- ln -s "/home/$ub" "$root_a/other-link"
expect "list of the other site" "$(code "$PANEL/sites/$a/fs/list?path=$pa/other-link")" 403

step "PHP settings"
cat >"$work/index.php" <<'PHP'
<?php
echo posix_getpwuid(posix_geteuid())['name'];
foreach (['memory_limit', 'max_execution_time', 'max_input_vars', 'post_max_size',
    'upload_max_filesize', 'date.timezone'] as $name) {
    echo ' ', ini_get($name);
}
PHP
curl -s --max-time 20 -H "Host: ${domain[2]}" http://127.0.0.1/ >"$work/welcome"
grep -q 'Your site is ready' "$work/welcome" && pass "a new site shows the welcome page" ||
  fail "no welcome page: $(head -c 200 "$work/welcome")"
expect "upload index.php" "$(upload "$a" "$pa/index.php" "$work/index.php")" 204
php_fields=("php_version=$PHP_VERSION" memory_limit_mb=192 max_execution_time=90 max_input_time=60
  max_input_vars=2500 post_max_size_mb=32 upload_max_filesize_mb=16)
apply "$a" "PHP settings applied" "/sites/$a/php" "${php_fields[@]}" \
  "directives=date.timezone = Europe/Istanbul"
expect_page "PHP sees them" "$ua 192M 90 2500 32M 16M Europe/Istanbul" "${domain[1]}" /index.php
# A refused form is shown again instead of redirecting.
expect "open_basedir directive is refused" \
  "$(post "/sites/$a/php" "${php_fields[@]}" "directives=open_basedir = /")" ""
grep -qF 'php_value[open_basedir]' "/etc/acpalius/php/$ua.conf" &&
  fail "a directive overrode open_basedir" || pass "open_basedir cannot be overridden"

step "Web root"
printf '<?php echo "from-public";' >"$work/public.php"
expect "mkdir public" "$(operate "{\"kind\":\"mkdir\",\"path\":\"$pa/public\"}")" 204
expect "upload public/index.php" "$(upload "$a" "$pa/public/index.php" "$work/public.php")" 204
apply "$a" "web root set to public" "/sites/$a/domain" web_root=public
expect_page "served from public" from-public "${domain[1]}" /
apply "$a" "web root reset" "/sites/$a/domain" web_root=
expect_page "served from the project folder" "$ua 192M 90 2500 32M 16M Europe/Istanbul" "${domain[1]}" /

step "Vhost editor"
# What the editor shows: without the lines ACpalius adds to the served file.
vhost="/etc/acpalius/openresty/base/site_$a.conf"
# The generated file, left open so more can be added to its server block.
server_body() {
  head -n "$(($(grep -n '^}' "$vhost" | tail -n 1 | cut -d: -f1) - 1))" "$vhost"
}
{
  server_body
  printf '    location = /hello {\n        return 200 "hello";\n    }\n}\n'
} >"$work/vhost"
apply "$a" "edited vhost applied" "/sites/$a/vhost" "vhost=$(cat "$work/vhost")"
expect_page "edited vhost serves" hello "${domain[1]}" /hello
cp "$vhost" "$work/before"
{
  server_body
  printf '    include /etc/passwd;\n}\n'
} >"$work/hostile"
post "/sites/$a/vhost" "vhost=$(cat "$work/hostile")" >/dev/null
grep -q 'line [0-9][0-9]*: ' "$work/answer" && pass "a hostile include is refused" ||
  fail "a hostile include was not refused"
cmp -s "$work/before" "$vhost" && pass "the live vhost is unchanged" || fail "the live vhost changed"
apply "$a" "vhost reset" "/sites/$a/vhost/reset"
expect "generated vhost is back" "$(grep -c '/hello' "$vhost" || true)" 0

step "A link cannot serve another site's files"
printf 'secret of the other site\n' >"$work/secret"
expect "upload to the other site" "$(upload "${id[2]}" "$pb/secret.txt" "$work/secret")" 204
expect "the other site serves it" \
  "$(curl -s --max-time 20 -H "Host: ${domain[2]}" http://127.0.0.1/secret.txt)" \
  "secret of the other site"
runuser -u "$ua" -- ln -s "$root_b" "$root_a/leak"
runuser -u "$ua" -- ln -s "$root_b/secret.txt" "$root_a/leak.txt"
for path in /leak/secret.txt /leak/ /leak /leak.txt; do
  for method in GET POST; do
    status="$(curl -s --max-time 20 -X "$method" -o "$work/leaked" -w '%{http_code}' \
      -H "Host: ${domain[1]}" "http://127.0.0.1$path")"
    expect "$method $path through the link" "$status" 403
    ! grep -q 'secret of the other site' "$work/leaked" ||
      fail "$method $path served the other site's file"
  done
done
# Only what is missing goes to the front controller, whatever the method.
for method in GET POST PUT DELETE; do
  expect "$method of a route reaches index.php" \
    "$(curl -s --max-time 20 -X "$method" -H "Host: ${domain[1]}" 'http://127.0.0.1/no/such/route' |
      cut -d' ' -f1)" "$ua"
done

if [ "$redis" -eq 1 ]; then
  step "Redis card"
  apply "$a" "Redis enabled" "/sites/$a/cache" enabled=yes memory_mb=32 back=settings
  cli() { runuser -u "$ua" -- redis-cli -s "/run/acpalius-redis/$ua/redis.sock" "$@"; }
  cli set probe 7 >/dev/null || true
  expect "keys before the flush" "$(cli dbsize || true)" 1
  apply "$a" "cache flushed" "/sites/$a/cache/flush" back=settings
  expect "keys after the flush" "$(cli dbsize || true)" 0
else
  step "Redis card (skipped: redis-server is not installed)"
fi

step "Delete the sites"
for n in 1 2; do
  post "/sites/${id[n]}/delete" "confirm=${domain[n]}" >/dev/null
  status=""
  for _ in $(seq 1 240); do
    status="$(code "$PANEL/sites/${id[n]}")"
    [ "$status" != 404 ] || break
    sleep 0.5
  done
  expect "${user[n]} page" "$status" 404
  for path in "/home/${user[n]}" "/etc/acpalius/openresty/sites/site_${id[n]}.conf" \
    "/etc/acpalius/php/${user[n]}.conf" "/etc/acpalius/redis/${user[n]}.conf"; do
    [ ! -e "$path" ] && pass "removed $path" || fail "$path is still there"
  done
done

step "Result"
if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
