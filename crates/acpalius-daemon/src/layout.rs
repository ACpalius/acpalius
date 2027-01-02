//! Where things live on the server. Tests point these at temporary directories.

use std::path::PathBuf;

use acpalius_core::validation::{DomainName, SiteId, SiteUser};

#[derive(Debug, Clone)]
pub struct Layout {
    pub sites_root: String,
    pub log_root: String,
    pub run_root: String,
    /// User the OpenResty workers run as; granted access to FPM sockets.
    pub web_user: String,
    pub openresty_conf: PathBuf,
    pub vhost_dir: PathBuf,
    pub pool_dir: PathBuf,
    pub unit_dir: PathBuf,
    pub sshd_dropin: PathBuf,
    pub ssh_keys_dir: PathBuf,
    pub redis_dir: PathBuf,
    /// Vhosts as generated, before the panel's access rules and cache are
    /// added. The panel's editor shows these.
    pub base_dir: PathBuf,
    /// `curl` settings of the scheduled web requests; only root reads them.
    pub cron_dir: PathBuf,
    /// Password files of the sites' Basic Auth.
    pub access_dir: PathBuf,
    /// Generated user quota markers, keyed by the site's Linux account.
    pub quota_dir: PathBuf,
    /// One `logrotate` config per site for its PHP logs; only root writes it.
    pub logrotate_dir: PathBuf,
    /// OpenResty's host map for sites over their monthly transfer limit.
    pub site_limits_map: PathBuf,
    pub varnishd: PathBuf,
    pub varnish_vcl: PathBuf,
    pub varnish_dropin: PathBuf,
    pub varnish_tmpfiles: PathBuf,
    pub varnish_run_dir: String,
    pub mariadb_conf: PathBuf,
    /// `/etc/postgresql`, one directory per major version.
    pub postgresql_etc: PathBuf,
    /// The vhost of the panel's own name, and its certificate.
    pub panel_dir: PathBuf,
    /// The installer's self-signed certificate of the panel.
    pub panel_tls_dir: PathBuf,
    /// Listen address of the panel, as a drop-in of its unit.
    pub web_dropin: PathBuf,
    pub nft_conf: PathBuf,
    /// `/etc/crowdsec`: the panel writes its profile, log sources and whitelist here.
    pub crowdsec_dir: PathBuf,
    /// The key that encrypts tokens in `state.db`.
    pub secret_key: PathBuf,
    /// The database manager: Adminer outside the web root, its front page inside.
    pub dbadmin_dir: PathBuf,
    /// Where the manager finds the sign-ins the daemon leaves for it.
    pub dbadmin_run: PathBuf,
    /// The FTP server's settings, password file and index (Pure-FTPd).
    pub ftp_dir: PathBuf,
    /// Its certificate, with the key in the same file.
    pub ftp_certificate: PathBuf,
    /// WP-CLI, which installs WordPress.
    pub wp_cli: PathBuf,
    /// Composer, pinned by the installer; the application store uses it.
    pub composer: PathBuf,
    /// Where the installer puts phpMyAdmin.
    pub pma_dir: PathBuf,
    /// Where a restore unpacks what it takes out of a backup; only root may look.
    pub backup_work: PathBuf,
    /// Where a backup is put for the panel to hand out; root writes, the panel reads.
    pub backup_downloads: PathBuf,
    /// Where the hourly copy of `state.db` goes; only root may look.
    pub backup_dir: PathBuf,
    /// Certificates and keys of the sites, one folder each; only root reads them.
    pub ssl_dir: PathBuf,
    /// Tokens of Let's Encrypt's HTTP challenge; the web server reads them,
    /// so the folder is world-readable and only root writes to it.
    pub acme_dir: PathBuf,
    /// Pages kept by the web server, one folder per site.
    pub page_cache_dir: PathBuf,
    /// Where `/proc`, `/sys`, `/etc` and `/usr` are read from.
    pub root: PathBuf,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sites_root: "/home".into(),
            log_root: "/var/log/acpalius".into(),
            run_root: "/run/acpalius".into(),
            web_user: "www-data".into(),
            openresty_conf: "/usr/local/openresty/nginx/conf/nginx.conf".into(),
            vhost_dir: "/etc/acpalius/openresty/sites".into(),
            pool_dir: "/etc/acpalius/php".into(),
            unit_dir: "/etc/systemd/system".into(),
            sshd_dropin: "/etc/ssh/sshd_config.d/acpalius-sftp.conf".into(),
            ssh_keys_dir: "/etc/acpalius/ssh/keys".into(),
            redis_dir: "/etc/acpalius/redis".into(),
            base_dir: "/etc/acpalius/openresty/base".into(),
            cron_dir: "/etc/acpalius/cron".into(),
            access_dir: "/etc/acpalius/openresty/access".into(),
            quota_dir: "/etc/acpalius/quotas".into(),
            logrotate_dir: "/etc/acpalius/logrotate".into(),
            site_limits_map: "/etc/acpalius/openresty/site-limits.map".into(),
            varnishd: "/usr/sbin/varnishd".into(),
            varnish_vcl: "/etc/acpalius/varnish/acpalius.vcl".into(),
            varnish_dropin: "/etc/systemd/system/varnish.service.d/acpalius.conf".into(),
            varnish_tmpfiles: "/etc/tmpfiles.d/acpalius-varnish.conf".into(),
            varnish_run_dir: "/run/acpalius-varnish".into(),
            mariadb_conf: "/etc/mysql/mariadb.conf.d/99-acpalius.cnf".into(),
            postgresql_etc: "/etc/postgresql".into(),
            panel_dir: "/etc/acpalius/openresty/panel".into(),
            panel_tls_dir: "/etc/acpalius/panel-tls".into(),
            web_dropin: "/etc/systemd/system/acpalius-web.service.d/listen.conf".into(),
            nft_conf: "/etc/acpalius/nftables.conf".into(),
            crowdsec_dir: "/etc/crowdsec".into(),
            secret_key: "/etc/acpalius/secret.key".into(),
            dbadmin_dir: "/usr/share/acpalius/dbadmin".into(),
            dbadmin_run: "/run/acpalius-dbadmin".into(),
            pma_dir: "/usr/share/acpalius/phpmyadmin".into(),
            ftp_dir: "/etc/pure-ftpd".into(),
            ftp_certificate: "/etc/ssl/private/pure-ftpd.pem".into(),
            wp_cli: "/usr/local/bin/wp-cli.phar".into(),
            composer: "/usr/local/bin/composer.phar".into(),
            backup_work: "/var/lib/acpalius-backup-work".into(),
            backup_downloads: acpalius_core::backup::DOWNLOADS_DIR.into(),
            backup_dir: "/var/lib/acpalius-backup".into(),
            ssl_dir: "/etc/acpalius/ssl".into(),
            acme_dir: "/var/lib/acpalius-acme".into(),
            page_cache_dir: "/var/cache/acpalius/pages".into(),
            root: "/".into(),
        }
    }
}

impl Layout {
    /// `/home/{site_user}` — chroot home; root:root, 0755.
    pub fn site_dir(&self, user: &SiteUser) -> String {
        format!("{}/{}", self.sites_root, user.as_str())
    }

    /// Application directory below the site's SFTP chroot.
    pub fn site_project_dir(&self, user: &SiteUser, domain: &DomainName) -> String {
        format!("{}/htdocs/{}", self.site_dir(user), domain.as_str())
    }

    /// Root-owned OpenResty logs, outside the site user's chroot.
    pub fn web_log_dir(&self, id: SiteId) -> String {
        format!("{}/{}", self.log_root, id.file_stem())
    }

    /// Where Varnish listens for OpenResty.
    pub fn varnish_front_socket(&self) -> String {
        format!("{}/front.sock", self.varnish_run_dir)
    }

    /// Where OpenResty listens for Varnish.
    pub fn varnish_backend_socket(&self) -> String {
        format!("{}/backend.sock", self.varnish_run_dir)
    }

    /// The users of one password-protected folder.
    pub fn rule_password_file(&self, id: SiteId, rule: i64) -> PathBuf {
        self.access_dir
            .join(format!("{}_r{rule}.htpasswd", id.file_stem()))
    }

    pub fn password_file(&self, id: SiteId) -> PathBuf {
        self.access_dir.join(format!("{}.htpasswd", id.file_stem()))
    }

    /// The certificate chain and the private key of a site.
    pub fn site_cert_files(&self, id: SiteId) -> (PathBuf, PathBuf) {
        let dir = self.ssl_dir.join(id.file_stem());
        (dir.join("fullchain.pem"), dir.join("privkey.pem"))
    }

    pub fn fpm_socket(&self, user: &SiteUser) -> String {
        format!("{}/{}/fpm.sock", self.run_root, user.as_str())
    }
}
