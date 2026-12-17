#!/usr/bin/env bash
# End-to-end check of roles, the dashboard, Basic Auth, address rules, Varnish
# and the database profiles on a real, DISPOSABLE Ubuntu 24.04 server.
#
#   cargo build --release
#   sudo ./scripts/access-smoke-test.sh --yes-this-server-is-disposable
#
# Run dev-setup-ubuntu.sh first; add --with-varnish, --with-mariadb and
# --with-postgresql to check those parts too. Applying a profile restarts the
# database engines. The script installs ACpalius, adds two test accounts and
# leaves them behind. PHP_VERSION and BIN_DIR override the defaults.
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
for tool in curl runuser python3; do
  command -v "$tool" >/dev/null || die "$tool is missing"
done
varnish=0
[ ! -x /usr/sbin/varnishd ] || varnish=1
engines=()
[ ! -x /usr/sbin/mariadbd ] || engines+=(mariadb)
! compgen -G '/usr/lib/postgresql/*/bin/postgres' >/dev/null || engines+=(postgresql)

work="$(mktemp -d)"
cleanup() {
  status=$?
  if [ "$status" -ne 0 ]; then
    journalctl -u acpalius-daemon -u acpalius-web -u varnish --no-pager -n 60 || true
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
stamp="$(date +%s)"
admin="acc$stamp"
password="$(head -c 24 /dev/urandom | base64)"
printf '%s\n' "$password" | acpalius-cli create-admin "$admin" --password-stdin >/dev/null
# Files keep passwords out of the process list.
install -m 0600 /dev/null "$work/password"
printf '%s' "$password" >"$work/password"

# web <who> <curl arguments>
web() { local who="$1"; shift; curl -s --max-time 200 -b "$work/$who.jar" -c "$work/$who.jar" "$@"; }
code() { local who="$1"; shift; web "$who" -o /dev/null -w '%{http_code}' "$@"; }
token_of() {
  web "$1" "$PANEL$2" | grep -o 'name="_csrf" value="[0-9a-f]*"' |
    head -n 1 | grep -o '[0-9a-f]\{16,\}' || true
}
sign_in() {
  web "$1" -o /dev/null --data-urlencode "username=$2" \
    --data-urlencode "password@$work/password" "$PANEL/login"
}
sign_in admin "$admin"
declare -A csrf
csrf[admin]="$(token_of admin /)"
[ -n "${csrf[admin]}" ] && pass "signed in as $admin" || die "could not sign in"

# post <who> <path> [field=value]...; prints where it sends the browser.
post() {
  local who="$1" path="$2" field
  shift 2
  local fields=(--data-urlencode "_csrf=${csrf[$who]}")
  for field in "$@"; do
    fields+=(--data-urlencode "$field")
  done
  web "$who" -o "$work/answer" -w '%{redirect_url}' "${fields[@]}" "$PANEL$path"
}
wait_site() {
  local state=""
  for _ in $(seq 1 240); do
    state="$(web admin "$PANEL/sites/$1/status" | grep -o 'data-state="[a-z]*"' | cut -d'"' -f2 || true)"
    case "$state" in done | failed) break ;; esac
    sleep 0.5
  done
  [ "$state" = done ] && pass "$2" || fail "$2: the job is '$state'"
}
# apply <site> <what> <path> [field=value]...
apply() {
  local id="$1" what="$2" path="$3" location
  shift 3
  location="$(post admin "$path" "$@")"
  case "$location" in
  "" | *error=*) fail "$what: not accepted (${location:-no redirect})" ;;
  *) wait_site "$id" "$what" ;;
  esac
}

step "Two sites"
declare -a id user domain
for n in 1 2; do
  domain[n]="s$n.$admin.acpalius.test"
  user[n]="s${n}x$stamp"
  location="$(post admin /sites "domain=${domain[n]}" "site_user=${user[n]}" framework=generic "php_version=$PHP_VERSION" \
    memory_limit_mb=256 cpu_quota_pct=100)"
  id[n]="${location##*/}"
  [[ "${id[n]}" =~ ^[0-9]+$ ]] || die "site ${domain[n]} was not created: $location"
  wait_site "${id[n]}" "created ${user[n]}"
done
a="${id[1]}" b="${id[2]}" ua="${user[1]}"

step "Default web root"
[ -f "/home/$ua/htdocs/${domain[1]}/index.php" ] && pass "site project index.php exists" ||
  fail "no welcome page"
expect "owner" "$(stat -c %U "/home/$ua/htdocs/${domain[1]}/index.php" || true)" "$ua"
curl -s --max-time 20 -H "Host: ${domain[1]}" http://127.0.0.1/ >"$work/welcome"
grep -q 'Your site is ready' "$work/welcome" && pass "the welcome page is served" ||
  fail "no welcome page: $(head -c 200 "$work/welcome")"

step "Site manager"
manager="mgr$stamp"
location="$(post admin /admin/users "username=$manager" "new_password=$password" \
  "password=$password" role=site_manager max_sites=10 "site_$a=on")"
expect "account created" "$location" "$PANEL/admin/users?done=1"
sign_in manager "$manager"
csrf[manager]="$(token_of manager /account)"
[ -n "${csrf[manager]}" ] && pass "signed in as $manager" || die "the manager could not sign in"
expect "home goes to the sites" \
  "$(web manager -o /dev/null -w '%{redirect_url}' "$PANEL/")" "$PANEL/sites"
web manager "$PANEL/sites" >"$work/list"
expect "own site is listed" "$(grep -c ">${domain[1]}</a>" "$work/list" || true)" 1
expect "the other is not" "$(grep -c "${domain[2]}" "$work/list" || true)" 0
expect "no Admin Area button" "$(grep -c 'href="/admin"' "$work/list" || true)" 0
for path in "/sites/$a" "/sites/$a/security" "/sites/$a/cache" "/sites/$a/files" /account; do
  expect "manager $path" "$(code manager "$PANEL$path")" 200
done
for path in "/sites/$b" "/sites/$b/files" "/sites/$b/fs/list" "/sites/$a/vhost" /admin \
  /admin/instance /admin/instance/processes /admin/users /admin/databases /admin/security \
  /admin/events /admin/settings /admin/instance/settings/php /dashboard/metrics; do
  expect "manager $path" "$(code manager "$PANEL$path")" 403
done
expect "manager deletes own site" \
  "$(code manager --data-urlencode "_csrf=${csrf[manager]}" "$PANEL/sites/$a/delete")" 403

step "Dashboard"
web admin "$PANEL/" >"$work/dashboard"
expect "system card" "$(grep -c "$(hostname)" "$work/dashboard" | grep -c '^[1-9]' || true)" 1
expect "no service or process tables" "$(grep -c '/admin/instance' "$work/dashboard" || true)" 0
# Two samples are needed for a rate.
sleep 12
web admin "$PANEL/dashboard/metrics?range=15m" >"$work/metrics"
summary="$(python3 - "$work/metrics" "$ua" <<'PY'
import json, sys
metrics = json.load(open(sys.argv[1]))
series = ["cpu", "memory", "disk_io", "network", "load"]
print(int(len(metrics["times"]) > 0 and all(metrics[name] for name in series)),
      int(any(site["user"] == sys.argv[2] and site["memory_mb"] > 0 for site in metrics["sites"])))
PY
)"
read -r charts cages <<<"$summary"
expect "chart series" "$charts" 1
expect "site cage usage" "$cages" 1
web admin "$PANEL/admin/instance" >"$work/instance"
grep -q 'data-service="openresty"' "$work/instance" && pass "OpenResty is listed" ||
  fail "no OpenResty row"
grep -q 'data-pid=' "$work/instance" && pass "processes are listed" || fail "no process rows"

# The status of one request to a site. status <n> [curl arguments]
status() {
  local n="$1"
  shift
  curl -s --max-time 20 -o /dev/null -w '%{http_code}' -H "Host: ${domain[n]}" "$@" http://127.0.0.1/
}
# OpenResty reloads gracefully, so give the new one a moment.
expect_status() {
  local what="$1" want="$2" got=""
  shift 2
  for _ in $(seq 1 20); do
    got="$(status "$@")"
    [ "$got" = "$want" ] && break
    sleep 0.25
  done
  expect "$what" "$got" "$want"
}

step "Basic Auth"
secret="open-sesame-$stamp"
apply_auth() {
  local location
  location="$(post manager "$1" "${@:2}")"
  case "$location" in
  "" | *error=*) fail "$1: not accepted (${location:-no redirect})" ;;
  *) wait_site "$a" "$1 applied" ;;
  esac
}
apply_auth "/sites/$a/security/users" name=guest "new_password=$secret"
apply_auth "/sites/$a/security/auth" enabled=yes
expect_status "without a password" 401 1
expect_status "with the password" 200 1 -u "guest:$secret"
expect_status "with a wrong password" 401 1 -u guest:wrong-password
expect_status "the other site is open" 200 2
htpasswd="/etc/acpalius/openresty/access/site_$a.htpasswd"
expect "password file" "$(stat -c '%a %U %G' "$htpasswd" || true)" "640 root www-data"
grep -qF -- "$secret" "$htpasswd" && fail "the password is in clear text" || pass "only a hash is stored"
runuser -u "$ua" -- cat "$htpasswd" >/dev/null 2>&1 &&
  fail "the site user can read the password file" || pass "the site user cannot read it"
apply_auth "/sites/$a/security/auth" enabled=
expect_status "password switched off" 200 1

step "Address rules"
rule_ids() { web admin "$PANEL/sites/$a/security" | grep -o "security/ip/[0-9]*/delete" | grep -o '[0-9]*'; }
clear_rules() {
  local rule
  for rule in $(rule_ids || true); do
    apply "$a" "rule removed" "/sites/$a/security/ip/$rule/delete"
  done
}
apply "$a" "block 127.0.0.1" "/sites/$a/security/ip" action=deny network=127.0.0.1
expect_status "blocked address" 403 1
clear_rules
apply "$a" "allow another network only" "/sites/$a/security/ip" action=allow network=203.0.113.0/24
expect_status "not on the allow list" 403 1
apply "$a" "allow 127.0.0.1 too" "/sites/$a/security/ip" action=allow network=127.0.0.1
expect_status "on the allow list" 200 1
clear_rules
expect_status "no rules" 200 1

if [ "$varnish" -eq 1 ]; then
  step "Varnish"
  runuser -u "$ua" -- tee "/home/$ua/htdocs/${domain[1]}/index.php" >/dev/null <<'PHP'
<?php echo hrtime(true);
PHP
  get() { curl -s --max-time 20 -H "Host: ${domain[1]}" "${@:2}" "http://127.0.0.1$1"; }
  apply "$a" "Varnish enabled" "/sites/$a/cache/varnish" enabled=yes exclusions=/nocache
  expect "Varnish runs" "$(systemctl is-active varnish || true)" active
  # Only its own management channel, on loopback and behind a secret.
  expect "no public port" \
    "$(ss -ltnpH | grep varnishd | awk '{print $4}' | grep -vcE '^(127\.0\.0\.1|\[::1\]):' || true)" 0
  runuser -u "$ua" -- cat /var/lib/varnish/varnishd/_.secret >/dev/null 2>&1 &&
    fail "the site user can read the management secret" ||
    pass "the site user cannot read the management secret"
  sleep 1
  first="$(get /)"
  second="$(get /)"
  [[ "$first" =~ ^[0-9]+$ ]] && pass "served through Varnish" || fail "answer: $first"
  expect "second request comes from the cache" "$second" "$first"
  [ "$(get /nocache)" != "$(get /nocache)" ] && pass "an excluded path is not cached" ||
    fail "an excluded path was cached"
  [ "$(get / -H 'Cookie: s=1')" != "$first" ] && pass "a request with a cookie is not cached" ||
    fail "a request with a cookie was answered from the cache"
  apply "$a" "cache purged" "/sites/$a/cache/purge"
  [ "$(get /)" != "$first" ] && pass "the purge dropped the page" || fail "still the old page"
  runuser -u "$ua" -- curl -s --max-time 5 --unix-socket /run/acpalius-varnish/front.sock \
    http://localhost/ >/dev/null 2>&1 &&
    fail "the site user reaches Varnish directly" || pass "the site user cannot reach Varnish"

  apply_auth "/sites/$a/security/auth" enabled=yes
  expect_status "cached site still asks for a password" 401 1
  expect_status "and accepts it" 200 1 -u "guest:$secret"
  one="$(get / -u "guest:$secret")"
  expect "a protected page is still cached" "$(get / -u "guest:$secret")" "$one"
  apply_auth "/sites/$a/security/auth" enabled=
  apply "$a" "block 127.0.0.1 in front of the cache" "/sites/$a/security/ip" action=deny network=127.0.0.1
  expect_status "blocked in front of Varnish" 403 1
  clear_rules

  apply "$a" "Varnish disabled" "/sites/$a/cache/varnish"
  sleep 1
  [ "$(get /)" != "$(get /)" ] && pass "no longer cached" || fail "still cached"
else
  step "Varnish (skipped: varnishd is not installed)"
fi

step "Database engines"
if [ "${#engines[@]}" -ne 0 ]; then
  web admin "$PANEL/admin/databases" >"$work/databases"
  expect "no site databases on the page" "$(grep -c "${domain[1]}" "$work/databases" || true)" 0
  expect "profile cards" "$(grep -c 'name="profile"' "$work/databases" || true)" 3
  expect "apply balanced" "$(post admin /admin/databases/profile profile=balanced)" \
    "$PANEL/admin/databases?done=1"
  for engine in "${engines[@]}"; do
    service="$engine"
    if [ "$engine" = postgresql ]; then
      versions=(/usr/lib/postgresql/*/bin/postgres)
      version="${versions[-1]#/usr/lib/postgresql/}"
      service="postgresql-${version%%/*}"
    fi
    expect "restart $engine" \
      "$(post admin /admin/databases/service "service=$service" action=restart)" \
      "$PANEL/admin/databases?done=1"
    if [ "$engine" = mariadb ]; then
      expect "mariadb answers" "$(mariadb --protocol=socket -N -B -e 'SELECT 1' || true)" 1
      [ -f /etc/mysql/mariadb.conf.d/99-acpalius.cnf ] && pass "MariaDB settings written" ||
        fail "no MariaDB settings"
    else
      expect "postgresql answers" "$(runuser -u postgres -- psql -X -t -A -c 'SELECT 1' || true)" 1
      compgen -G '/etc/postgresql/*/main/conf.d/99-acpalius.conf' >/dev/null &&
        pass "PostgreSQL settings written" || fail "no PostgreSQL settings"
    fi
  done
else
  step "Database engines (skipped: none is installed)"
fi

step "Delete the sites"
for n in 1 2; do
  post admin "/sites/${id[n]}/delete" "confirm=${domain[n]}" >/dev/null
  status_code=""
  for _ in $(seq 1 240); do
    status_code="$(code admin "$PANEL/sites/${id[n]}")"
    [ "$status_code" != 404 ] || break
    sleep 0.5
  done
  expect "${user[n]} page" "$status_code" 404
done
for path in "/etc/acpalius/openresty/base/site_$a.conf" "/etc/acpalius/openresty/access/site_$a.htpasswd"; do
  [ ! -e "$path" ] && pass "removed $path" || fail "$path is still there"
done

step "Result"
if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
