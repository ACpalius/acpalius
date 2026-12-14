//! Where things live on the server. Tests point these at temporary directories.

use std::path::PathBuf;

use acpalius_core::validation::SiteId;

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
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sites_root: "/srv/sites".into(),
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
        }
    }
}

impl Layout {
    pub fn site_dir(&self, id: SiteId) -> String {
        format!("{}/{}", self.sites_root, id.user_name())
    }

    /// Root-owned on purpose: OpenResty opens its logs as root, so they must
    /// not sit in a directory where the site user could plant a symlink.
    pub fn web_log_dir(&self, id: SiteId) -> String {
        format!("{}/{}", self.log_root, id.user_name())
    }

    pub fn fpm_socket(&self, id: SiteId) -> String {
        format!("{}/{}/fpm.sock", self.run_root, id.user_name())
    }
}
