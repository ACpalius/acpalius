//! Shared by every request.

use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acpalius_core::auth::{AuthError, hash_password, random_token};
use sqlx::sqlite::SqlitePool;
use tokio::sync::Semaphore;

use crate::auth::limit::RateLimiter;
use crate::installed::Installed;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub daemon_socket: PathBuf,
    /// What the server can offer; the panel hides the rest.
    pub installed: Installed,
    /// The address the server reaches the internet from, if it has one.
    pub detected_ip: Option<IpAddr>,
    /// Where the daemon writes the vhosts it built, before anything is added
    /// around them for the cache.
    pub vhost_dir: PathBuf,
    pub(crate) auth: Arc<Guards>,
}

pub(crate) struct Guards {
    /// Failed logins, per address and per user name.
    pub logins: RateLimiter,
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
            detected_ip: detect_ip(),
            vhost_dir: "/etc/acpalius/openresty/base".into(),
            auth: Arc::new(Guards {
                logins: RateLimiter::new(5, Duration::from_secs(15 * 60)),
                bad_keys: RateLimiter::new(10, Duration::from_secs(5 * 60)),
                api_calls: RateLimiter::new(300, Duration::from_secs(60)),
                dummy_hash: hash_password(&random_token()?)?,
                hashing: Semaphore::new(2),
            }),
        })
    }

    pub fn with_vhost_dir(mut self, vhost_dir: PathBuf) -> Self {
        self.vhost_dir = vhost_dir;
        self
    }

    pub fn with_installed(mut self, installed: Installed) -> Self {
        self.installed = installed;
        self
    }
}

/// Connecting a UDP socket sends nothing; it only picks the source address the
/// routing table would use.
fn detect_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // A documentation address: nothing is ever sent to it.
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then_some(address)
}
