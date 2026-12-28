#!/usr/bin/env bash
# Take ACpalius off this server: acpalius-cli uninstall
#
#   uninstall.sh [--keep-data] [--confirm HOSTNAME]
#
# Without --keep-data everything goes: the panel, every site and its account,
# every database, the backups kept on this server and the packages the
# installer added. Backups in S3 or R2 are not touched.
# With --keep-data only the panel goes; sites keep being served as they are.
set -uo pipefail

KEEP=0
CONFIRM=
while [ $# -gt 0 ]; do
  case "$1" in
    --keep-data) KEEP=1; shift ;;
    --confirm) CONFIRM="${2:-}"; shift 2 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
[ "$(id -u)" -eq 0 ] || { echo "error: run with sudo" >&2; exit 1; }

DB=/var/lib/acpalius/state.db
host="$(hostname)"
if [ "$KEEP" -eq 1 ]; then
  echo "This removes the ACpalius panel from $host. Sites, databases and packages stay."
else
  cat <<WARNING
This removes ACpalius from $host TOGETHER WITH EVERY SITE, EVERY DATABASE,
THE BACKUPS STORED ON THIS SERVER and the web server, PHP and database
packages. This cannot be undone.
WARNING
fi
if [ -z "$CONFIRM" ]; then
  printf 'Type the server name (%s) to continue: ' "$host"
  read -r CONFIRM || CONFIRM=
fi
[ "$CONFIRM" = "$host" ] || { echo "not confirmed; nothing was changed" >&2; exit 1; }

# The accounts of the sites, read while the database is still there. Without the
# list a full removal would leave them and their files behind.
users=
if [ "$KEEP" -eq 0 ] && [ -f "$DB" ]; then
  users="$(sqlite3 "$DB" 'SELECT site_user FROM sites WHERE site_user IS NOT NULL')" ||
    { echo "error: the site list in $DB cannot be read; nothing was changed" >&2; exit 1; }
fi

say() { printf '\n==> %s\n' "$*"; }
units() { systemctl list-units --all --plain --no-legend "$@" 2>/dev/null | awk '{print $1}'; }
stop_units() { # patterns
  local unit
  for unit in $( (units "$@"; systemctl list-unit-files --plain --no-legend "$@" 2>/dev/null | awk '{print $1}') | sort -u); do
    systemctl disable --now "$unit" >/dev/null 2>&1 || systemctl stop "$unit" >/dev/null 2>&1 || true
  done
}

say "Stopping the panel"
stop_units 'acpalius-daemon.service' 'acpalius-web.service' 'acpalius-dbadmin.service'

say "Removing the panel"
rm -f /usr/local/sbin/acpalius-daemon /usr/local/bin/acpalius-web \
  /etc/systemd/system/acpalius-daemon.service /etc/systemd/system/acpalius-web.service \
  /etc/systemd/system/acpalius-dbadmin.service \
  /etc/apt/apt.conf.d/53acpalius-restart /etc/apt/apt.conf.d/99acpalius-lock-wait \
  /etc/logrotate.d/acpalius /etc/update-motd.d/00-acpalius /root/acpalius-admin.txt
rm -rf /etc/systemd/system/acpalius-web.service.d /etc/systemd/system/acpalius-daemon.service.d \
  /usr/share/acpalius/dbadmin /run/acpalius-dbadmin \
  /opt/acpalius-src /opt/acpalius-cargo /opt/acpalius-rustup /var/lib/acpalius-previous /var/lib/acpalius-build
# The installer silenced Ubuntu's own login notices.
chmod a+x /etc/update-motd.d/* 2>/dev/null || true
for account in acpalius-web acpalius-dbadmin; do
  id -u "$account" >/dev/null 2>&1 && userdel "$account" 2>/dev/null
done
if command -v ufw >/dev/null 2>&1; then
  ufw delete allow 8870/tcp >/dev/null 2>&1 || true
fi

if [ "$KEEP" -eq 1 ]; then
  rm -f /usr/local/sbin/acpalius-cli
  systemctl daemon-reload
  echo
  echo "The panel is removed. Sites are served as before; certificates are no longer renewed."
  echo "Its settings are kept in /etc/acpalius and /var/lib/acpalius: installing again takes them over."
  exit 0
fi

say "Stopping every service of the sites"
stop_units 'acpalius-*' 'openresty.service' 'varnish*.service' 'mariadb.service' 'postgresql*' \
  'redis*' 'pure-ftpd*' 'crowdsec*'

say "Removing the sites and their accounts"
for user in $users; do
  # Only an account whose home is the folder the panel made for it.
  [ "$user" != root ] && [ "$(getent passwd "$user" | cut -d: -f6)" = "/home/$user" ] || continue
  pkill -KILL -u "$user" 2>/dev/null || true
  crontab -r -u "$user" 2>/dev/null || true
  userdel "$user" 2>/dev/null || true
  groupdel "$user" 2>/dev/null || true
  rm -rf --one-file-system "/home/${user:?}"
  echo "removed $user"
done

say "Removing packages"
export DEBIAN_FRONTEND=noninteractive
mapfile -t packages < <(dpkg-query -W -f '${db:Status-Abbrev} ${Package}\n' \
  'openresty*' 'php*' 'mariadb-*' 'mysql-common' 'postgresql*' 'redis*' 'varnish*' 'crowdsec*' 'pure-ftpd*' 2>/dev/null |
  awk '$1 !~ /^un/ {print $2}')
if [ "${#packages[@]}" -gt 0 ]; then
  apt-get purge -y -qq -o DPkg::Lock::Timeout=900 "${packages[@]}" >/dev/null ||
    echo "warning: some packages could not be removed; see: apt-get purge" >&2
  apt-get autoremove -y -qq -o DPkg::Lock::Timeout=900 >/dev/null || true
fi

say "Removing files"
if command -v nft >/dev/null 2>&1; then
  nft delete table inet acpalius 2>/dev/null || true
  nft delete table inet acpalius_egress 2>/dev/null || true
fi
rm -rf /etc/acpalius /var/lib/acpalius /var/lib/acpalius-acme /var/lib/acpalius-backup \
  /var/lib/acpalius-backup-work /var/lib/acpalius-backup-downloads /var/backups/acpalius \
  /var/log/acpalius /var/log/acpalius-install.log /var/cache/acpalius /usr/share/acpalius \
  /run/acpalius /run/acpalius-* /usr/local/openresty /var/lib/mysql /etc/mysql /var/lib/postgresql \
  /etc/postgresql /etc/php /etc/pure-ftpd /etc/crowdsec /var/lib/crowdsec /etc/varnish \
  /usr/local/maldetect /usr/local/sbin/maldet /usr/local/sbin/lmd /usr/local/lib/acpalius-ioncube \
  /usr/local/bin/restic /usr/local/bin/wp-cli.phar /usr/local/bin/composer.phar
rm -f /etc/ssl/private/pure-ftpd.pem /etc/cron.daily/maldet /etc/cron.d/maldet_pub \
  /etc/apt/apt.conf.d/52acpalius-php /etc/apt/sources.list.d/openresty.list /usr/share/keyrings/openresty.gpg \
  /etc/apt/sources.list.d/*ondrej*php* /etc/modprobe.d/acpalius.conf /etc/sysctl.d/99-acpalius.conf \
  /etc/systemd/system.conf.d/99-acpalius.conf /etc/systemd/journald.conf.d/99-acpalius.conf \
  /etc/tmpfiles.d/acpalius-varnish.conf /etc/ssh/sshd_config.d/acpalius-sftp.conf \
  /usr/local/sbin/acpalius-cli
rm -rf /etc/systemd/system/varnish.service.d
rm -rf /etc/systemd/system/acpalius-* /etc/systemd/system/*.wants/acpalius-*
find /etc/systemd/system -maxdepth 2 -path '*.service.d/oom.conf' -exec grep -lq 'ACpalius' {} \; -delete
# The package's shared Redis was masked so that it could never run.
systemctl unmask redis-server >/dev/null 2>&1 || true
getent group acpalius >/dev/null && groupdel acpalius 2>/dev/null
systemctl daemon-reload
systemctl reload ssh 2>/dev/null || true

echo
echo "ACpalius is removed from this server. Reboot once to reset kernel and service settings."
