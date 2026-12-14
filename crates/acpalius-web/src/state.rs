//! Shared by every request.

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
            auth: Arc::new(Guards {
                logins: RateLimiter::new(5, Duration::from_secs(15 * 60)),
                bad_keys: RateLimiter::new(10, Duration::from_secs(5 * 60)),
                api_calls: RateLimiter::new(300, Duration::from_secs(60)),
                dummy_hash: hash_password(&random_token()?)?,
                hashing: Semaphore::new(2),
            }),
        })
    }

    pub fn with_installed(mut self, installed: Installed) -> Self {
        self.installed = installed;
        self
    }
}
