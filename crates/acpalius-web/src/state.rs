//! Shared by every request.

use std::collections::HashMap;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::auth::{AuthError, hash_password, random_token};
use acpalius_core::validation::SiteId;
use sqlx::sqlite::SqlitePool;
use tokio::sync::Semaphore;

use crate::auth::limit::{Enrolments, RateLimiter};
use crate::auth::passkey::Challenges;
use crate::installed::Installed;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub daemon_socket: PathBuf,
    /// What the server can offer; the panel hides the rest.
    pub installed: Installed,
    /// The addresses the server reaches the internet from: one IPv4 and one
    /// public IPv6 at most, as far as it has them.
    pub detected_ips: Vec<IpAddr>,
    /// Where the daemon writes the vhosts it built, before anything is added
    /// around them for the cache.
    pub vhost_dir: PathBuf,
    /// Where the daemon leaves the backups a person asked to download.
    pub backup_downloads: PathBuf,
    pub(crate) auth: Arc<Guards>,
    /// Sites an application is being installed on, with its name. A restart
    /// of the web process forgets them, along with the installations.
    installing: Arc<Mutex<HashMap<SiteId, &'static str>>>,
}

pub(crate) struct Guards {
    /// Failed logins, per address and per user name.
    pub logins: RateLimiter,
    /// Passkey challenges waiting for an answer.
    pub challenges: Challenges,
    /// Sessions that are setting up two-factor login.
    pub(crate) enrolments: Enrolments,
    /// Failed API keys, per address.
    pub bad_keys: RateLimiter,
    /// API requests, per key.
    pub api_calls: RateLimiter,
    /// Verified when the user does not exist, so both cases take as long.
    pub dummy_hash: String,
    /// Argon2 is deliberately expensive; only so many run at once.
    pub hashing: Semaphore,
}

impl AppState {
    pub fn new(pool: SqlitePool, daemon_socket: PathBuf) -> Result<Self, AuthError> {
        Ok(Self {
            pool,
            daemon_socket,
            installed: Installed::default(),
            detected_ips: detect_ips(),
            vhost_dir: "/etc/acpalius/openresty/base".into(),
            backup_downloads: acpalius_core::backup::DOWNLOADS_DIR.into(),
            installing: Arc::default(),
            auth: Arc::new(Guards {
                logins: RateLimiter::new(5, Duration::from_secs(15 * 60)),
                challenges: Challenges::default(),
                enrolments: Enrolments::default(),
                bad_keys: RateLimiter::new(10, Duration::from_secs(5 * 60)),
                api_calls: RateLimiter::new(300, Duration::from_secs(60)),
                dummy_hash: hash_password(&random_token()?)?,
                hashing: Semaphore::new(2),
            }),
        })
    }

    pub(crate) fn installing(&self, site: SiteId) -> Option<&'static str> {
        let installing = self.installing.lock();
        installing.ok().and_then(|map| map.get(&site).copied())
    }

    pub(crate) fn set_installing(&self, site: SiteId, app: Option<&'static str>) {
        let Ok(mut map) = self.installing.lock() else {
            return;
        };
        match app {
            Some(app) => map.insert(site, app),
            None => map.remove(&site),
        };
    }

    pub fn with_vhost_dir(mut self, vhost_dir: PathBuf) -> Self {
        self.vhost_dir = vhost_dir;
        self
    }

    pub fn with_backup_downloads(mut self, folder: PathBuf) -> Self {
        self.backup_downloads = folder;
        self
    }

    pub fn with_installed(mut self, installed: Installed) -> Self {
        self.installed = installed;
        self
    }
}

/// Connecting a UDP socket sends nothing; it only picks the source address the
/// routing table would use.
/// Where a connection to the outside would start from, for one family.
fn outbound(bind: &str, target: &str) -> Option<IpAddr> {
    let socket = UdpSocket::bind(bind).ok()?;
    // A documentation address: nothing is ever sent to it.
    socket.connect(target).ok()?;
    let address = socket.local_addr().ok()?.ip();
    let usable = match address {
        IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            // Not loopback, not link-local (fe80::/10), not unique local (fc00::/7).
            !v6.is_loopback()
                && !v6.is_unspecified()
                && (first & 0xffc0) != 0xfe80
                && (first & 0xfe00) != 0xfc00
        }
    };
    usable.then_some(address)
}

fn detect_ips() -> Vec<IpAddr> {
    [
        outbound("0.0.0.0:0", "192.0.2.1:9"),
        outbound("[::]:0", "[2001:db8::1]:9"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl AppState {
    /// The PHP branches on the server, switched on or off. The daemon writes
    /// what it found; until it has, the file system tells.
    pub async fn php_installed(&self) -> Vec<acpalius_core::models::PhpVersion> {
        match acpalius_core::db::php_versions::installed(&self.pool).await {
            Ok(Some(found)) if !found.is_empty() => found,
            _ => self.installed.php_versions(),
        }
    }

    /// The PHP branches a site may use: installed and switched on.
    pub async fn php_versions(&self) -> Vec<acpalius_core::models::PhpVersion> {
        let off = acpalius_core::db::php_versions::inactive(&self.pool)
            .await
            .unwrap_or_default();
        let mut found = self.php_installed().await;
        found.retain(|version| !off.contains(version));
        found
    }
}
