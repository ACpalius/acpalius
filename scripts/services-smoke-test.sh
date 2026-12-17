#!/usr/bin/env bash
# End-to-end check of databases and Redis on a real, DISPOSABLE Ubuntu 24.04
# server: two sites made through the API, PHP in one of them using its own
# services and being refused the other's, then both deleted.
#
#   cargo build --release
#   sudo ./scripts/services-smoke-test.sh --yes-this-server-is-disposable
#
# Run dev-setup-ubuntu.sh first with any of --with-mariadb, --with-postgresql,
# --with-redis; what is not installed is skipped. The script installs ACpalius,
# adds a test administrator and an API key, and leaves both behind. PHP_VERSION
# and BIN_DIR override the defaults.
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
for tool in curl python3 runuser ss; do
  command -v "$tool" >/dev/null || die "$tool is missing"
done
engines=()
[ ! -x /usr/sbin/mariadbd ] || engines+=(mariadb)
! compgen -G '/usr/lib/postgresql/*/bin/postgres' >/dev/null || engines+=(postgresql)
redis=0
[ ! -x /usr/bin/redis-server ] || redis=1
[ "${#engines[@]}" -ne 0 ] || [ "$redis" -eq 1 ] ||
  die "nothing to test; run dev-setup-ubuntu.sh with --with-mariadb, --with-postgresql or --with-redis"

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

step "Administrator and API key"
admin="svc$(date +%s)"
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

page("/login", {"username": os.environ["ADMIN"], "password": os.environ["PASSWORD"]})
csrf = re.search(r'name="_csrf" value="([0-9a-f]+)"', page("/")).group(1)
created = page("/api-keys", {"_csrf": csrf, "name": os.environ["ADMIN"], "scope": "write",
                             "allowed_ips": "127.0.0.1"})
print(re.search(r"acp_[0-9a-f]{64}", created).group(0))
PY
)"
[ -n "$token" ] && pass "logged in and created an API key" || die "no API key"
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

step "Two sites"
declare -a id user domain
for n in 1 2; do
  domain[n]="s$n.$admin.acpalius.test"
  user[n]="s${n}x${admin#svc}"
  created="$(api -d "{\"domain\":\"${domain[n]}\",\"site_user\":\"${user[n]}\",\"framework\":\"generic\",\"php_version\":\"$PHP_VERSION\",\"memory_limit_mb\":256,\"cpu_quota_pct\":100}" "$PANEL/api/v1/sites")"
  id[n]="$(field site_id <<<"$created")"
  wait_job "$(field job_id <<<"$created")" provision
done

# Root's view of the engines, to check what the daemon made.
mariadb_count() { mariadb --protocol=socket -N -B -e "$1"; }
postgres_count() { runuser -u postgres -- psql -X -t -A -c "$1"; }
# Databases and users of one site still on the server.
left_on() {
  local prefix="s${2}_"
  if [ "$1" = mariadb ]; then
    mariadb_count "SELECT (SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name LIKE '${prefix/_/\\_}%')
      + (SELECT COUNT(*) FROM mysql.user WHERE User LIKE '${prefix/_/\\_}%')"
  else
    postgres_count "SELECT (SELECT COUNT(*) FROM pg_database WHERE starts_with(datname, '$prefix'))
      + (SELECT COUNT(*) FROM pg_roles WHERE starts_with(rolname, '$prefix'))"
  fi
}

config="<?php return ["
declare -A secret
if [ "${#engines[@]}" -ne 0 ]; then
  step "Databases"
fi
for engine in "${engines[@]}"; do
  for n in 1 2; do
    created="$(api -d "{\"engine\":\"$engine\",\"name\":\"app\"}" "$PANEL/api/v1/sites/${id[n]}/databases")"
    wait_job "$(field job_id <<<"$created")" "$engine database of ${user[n]}"
    [ "$n" -ne 1 ] || secret[$engine]="$(field password <<<"$created")"
  done
  own="s${id[1]}_app"
  config+="'$engine' => ['name' => '$own', 'password' => '${secret[$engine]}', 'other' => 's${id[2]}_app'],"
  expect "$engine status" \
    "$(api "$PANEL/api/v1/sites/${id[1]}/databases" |
      python3 -c 'import json,sys; print({d["engine"]: d["status"] for d in json.load(sys.stdin)}[sys.argv[1]])' "$engine")" \
    active
  grep -qaF -- "${secret[$engine]}" /var/lib/acpalius/state.db* &&
    fail "$engine: the password is in state.db" || pass "$engine: the password is not in state.db"
done

# A site user has no database account of its own; only the password logs in.
for engine in "${engines[@]}"; do
  if [ "$engine" = mariadb ]; then
    runuser -u "${user[1]}" -- mariadb -e 'SELECT 1' >/dev/null 2>&1 &&
      fail "${user[1]} enters MariaDB without a password" ||
      pass "${user[1]} cannot enter MariaDB without a password"
  else
    runuser -u "${user[1]}" -- psql -X -w -d postgres -c 'SELECT 1' >/dev/null 2>&1 &&
      fail "${user[1]} enters PostgreSQL without a password" ||
      pass "${user[1]} cannot enter PostgreSQL without a password"
  fi
done

if [ "$redis" -eq 1 ]; then
  step "Redis"
  for n in 1 2; do
    changed="$(api -X PUT -d '{"enabled":true,"memory_mb":32}' "$PANEL/api/v1/sites/${id[n]}/redis")"
    wait_job "$(field job_id <<<"$changed")" "redis of ${user[n]}"
    unit="acpalius-redis-${user[n]}"
    expect "$unit" "$(systemctl is-active "$unit" || true) $(systemctl is-enabled "$unit" || true)" "active enabled"
    expect "${user[n]} socket" "$(stat -c '%a %U' "/run/acpalius-redis/${user[n]}/redis.sock")" "700 ${user[n]}"
  done
  config+="'redis' => ['own' => '/run/acpalius-redis/${user[1]}/redis.sock', 'other' => '/run/acpalius-redis/${user[2]}/redis.sock'],"
  expect "shared Redis" "$(systemctl is-active redis-server || true)" inactive
  expect "Redis TCP listeners" "$(ss -ltnpH | grep -c redis-server || true)" 0
  # 32 MiB of data, plus the server's own room.
  expect "cgroup limit" "$(systemctl show -p MemoryMax --value "acpalius-redis-${user[1]}")" $((80 * 1024 * 1024))
  cli() { runuser -u "$1" -- redis-cli -s "/run/acpalius-redis/$2/redis.sock" "${@:3}" 2>&1; }
  expect "maxmemory" "$(cli "${user[1]}" "${user[1]}" info memory | tr -d '\r' | grep '^maxmemory:')" \
    "maxmemory:33554432"
  # Captured first: redis-cli exits 1 when refused, which `pipefail` would
  # report as the whole check failing.
  answer="$(cli "${user[1]}" "${user[1]}" config set maxmemory 0 || true)"
  grep -qi 'unknown command' <<<"$answer" &&
    pass "CONFIG is disabled" || fail "a site can change its Redis limits: $answer"
  # Its own socket answers, so a refusal below is not a dead server.
  expect "${user[2]} reaches its own Redis" "$(cli "${user[2]}" "${user[2]}" ping || true)" PONG
  answer="$(cli "${user[1]}" "${user[2]}" ping || true)"
  grep -qi 'permission denied' <<<"$answer" &&
    pass "${user[1]} cannot open ${user[2]}'s socket" || fail "${user[1]} on ${user[2]}'s Redis: $answer"
fi

step "From PHP, as the site"
config+="];"
docroot="/home/${user[1]}/htdocs/${domain[1]}"
# Root never writes into site trees.
printf '%s\n' "$config" | runuser -u "${user[1]}" -- tee "$docroot/config.php" >/dev/null
runuser -u "${user[1]}" -- tee "$docroot/index.php" >/dev/null <<'PHP'
<?php
$config = require __DIR__ . '/config.php';
$probe = $_GET['probe'] ?? '';
$c = $config[$probe];
$connects = function (callable $connect): string {
    try {
        return @$connect() ? 'open' : 'denied';
    } catch (Throwable) {
        return 'denied';
    }
};
if ($probe === 'redis') {
    $redis = new Redis();
    $redis->connect($c['own']);
    $redis->set('probe', '7');
    echo 'own=', $redis->get('probe');
    echo ' other=', $connects(function () use ($c) {
        $other = new Redis();
        return $other->connect($c['other']) && $other->ping();
    });
    exit;
}
$open = function (string $database) use ($probe, $c) {
    if ($probe === 'mariadb') {
        mysqli_report(MYSQLI_REPORT_ERROR | MYSQLI_REPORT_STRICT);
        return new mysqli('localhost', $c['name'], $c['password'], $database);
    }
    return new PDO("pgsql:host=127.0.0.1;port=5432;dbname=$database", $c['name'], $c['password'],
        [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
};
$db = $open($c['name']);
$db->query('CREATE TABLE IF NOT EXISTS probe (v int)');
$db->query('INSERT INTO probe VALUES (7)');
$rows = $db->query('SELECT v FROM probe LIMIT 1');
echo 'own=', $probe === 'mariadb' ? $rows->fetch_row()[0] : $rows->fetchColumn();
echo ' other=', $connects(fn () => $open($c['other']));
PHP
probes=("${engines[@]}")
[ "$redis" -eq 0 ] || probes+=(redis)
for probe in "${probes[@]}"; do
  expect "$probe from PHP" \
    "$(curl -s --max-time 20 -H "Host: ${domain[1]}" "http://127.0.0.1/index.php?probe=$probe")" \
    "own=7 other=denied"
done

if [ "${#engines[@]}" -ne 0 ]; then
  step "Removing one database"
  engine="${engines[0]}"
  created="$(api -d "{\"engine\":\"$engine\",\"name\":\"extra\"}" "$PANEL/api/v1/sites/${id[2]}/databases")"
  wait_job "$(field job_id <<<"$created")" "second $engine database"
  before="$(left_on "$engine" "${id[2]}")"
  removed="$(api -X DELETE "$PANEL/api/v1/sites/${id[2]}/databases/$(field database_id <<<"$created")")"
  wait_job "$(field job_id <<<"$removed")" "database removal"
  # One database and its user.
  expect "$engine objects of ${user[2]}" "$(left_on "$engine" "${id[2]}")" $((before - 2))
fi

step "Delete the sites"
for n in 1 2; do
  deleted="$(api -X DELETE "$PANEL/api/v1/sites/${id[n]}")"
  wait_job "$(field job_id <<<"$deleted")" "delete ${user[n]}"
  expect "site record" "$(api -o /dev/null -w '%{http_code}' "$PANEL/api/v1/sites/${id[n]}")" 404
  for engine in "${engines[@]}"; do
    expect "$engine objects of ${user[n]}" "$(left_on "$engine" "${id[n]}")" 0
  done
  for path in "/etc/acpalius/redis/${user[n]}.conf" "/etc/systemd/system/acpalius-redis-${user[n]}.service" \
    "/run/acpalius-redis/${user[n]}"; do
    [ ! -e "$path" ] && pass "removed $path" || fail "$path is still there"
  done
  if [ "$n" -eq 1 ] && [ "$redis" -eq 1 ]; then
    expect "the other site's Redis" "$(systemctl is-active "acpalius-redis-${user[2]}" || true)" active
  fi
done

step "Result"
if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
