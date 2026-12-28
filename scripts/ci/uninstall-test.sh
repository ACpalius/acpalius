#!/usr/bin/env bash
# Only for a throwaway machine: installs ACpalius and removes it again.
#   sudo bash scripts/ci/uninstall-test.sh target/release
set -euo pipefail
bin="$1"
fail() { echo "FAIL: $*" >&2; exit 1; }

systemctl disable --now apache2 nginx 2>/dev/null || true
bash scripts/dev-setup-ubuntu.sh
bash scripts/install.sh "$bin"

# A site as the panel records it, with its account and files.
useradd --create-home --home-dir /home/ci_site ci_site
mkdir -p /home/ci_site/htdocs
sqlite3 /var/lib/acpalius/state.db "INSERT INTO sites (domain, site_user, framework, php_version, memory_limit_mb, cpu_quota_pct)
  VALUES ('ci.example.com', 'ci_site', 'generic', '8.3', 256, 50)"
# An account that is not a site's stays.
useradd --create-home --home-dir /home/ci_other ci_other

acpalius-cli uninstall --confirm wrong-name && fail "a wrong name was accepted"
[ -x /usr/local/sbin/acpalius-daemon ] || fail "a wrong name removed something"

acpalius-cli uninstall --confirm "$(hostname)"

id ci_site >/dev/null 2>&1 && fail "the site account is left"
[ ! -e /home/ci_site ] || fail "the site files are left"
id ci_other >/dev/null 2>&1 || fail "an unrelated account was removed"
for path in /etc/acpalius /var/lib/acpalius /usr/local/openresty /usr/local/sbin/acpalius-cli \
  /usr/local/sbin/acpalius-daemon /usr/local/bin/acpalius-web /etc/ssh/sshd_config.d/acpalius-sftp.conf \
  /etc/systemd/system/acpalius-daemon.service.d /etc/systemd/system/acpalius-web.service.d; do
  [ ! -e "$path" ] || fail "$path is left"
done
# It ends with 1 when nothing matches, which is what is wanted here.
left="$(systemctl list-unit-files --plain --no-legend 'acpalius-*' || true)"
[ -z "$left" ] || fail "units are left: $left"
! command -v openresty >/dev/null 2>&1 || fail "openresty is left"
sshd -t || fail "sshd settings are broken"
echo "uninstall: all checks passed"
