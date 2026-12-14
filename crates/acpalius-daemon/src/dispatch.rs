//! Turns a request into work: load the site from `state.db`, apply, answer.

use std::sync::Arc;

use acpalius_core::db::{self, DbError, config};
use acpalius_core::files::FileAction;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::validation::SiteId;
use sqlx::sqlite::SqlitePool;
use tokio::io::AsyncRead;
use tokio::sync::Mutex;

use crate::cache::RedisProvisioner;
use crate::cage::CageProvisioner;
use crate::files::Helper;
use crate::ipc_server::{FileReply, Handler};
use crate::layout::Layout;
use crate::server::ServerConfigurator;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, VhostWriter};

#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Apply(#[from] ApplyError),
    #[error("file operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("unknown job type or malformed payload")]
    BadJob,
    #[error("database change failed: {0}")]
    Database(ApplyError),
}

impl Failure {
    /// What the unprivileged caller may learn. Details stay in the daemon log.
    fn public(&self) -> (ErrorCode, String) {
        match self {
            Self::Db(DbError::NotFound) => (ErrorCode::NotFound, "site not found".into()),
            Self::Apply(error @ ApplyError::Unsupported(_)) => {
                (ErrorCode::Unsupported, error.to_string())
            }
            Self::Apply(ApplyError::Rejected { tool, output }) => {
                let mut message = format!("{tool} rejected the new configuration");
                // The line that names the mistake in an edited vhost.
                if let Some(line) = output.lines().find(|line| line.contains("[emerg]")) {
                    message.push_str(": ");
                    message.extend(line.chars().take(300));
                }
                (ErrorCode::ConfigRejected, message)
            }
            // The administrator edited this text and needs to know what is wrong.
            Self::Apply(error @ ApplyError::Vhost(_)) => {
                (ErrorCode::ConfigRejected, error.to_string())
            }
            Self::BadJob => (ErrorCode::Unsupported, self.to_string()),
            Self::Database(_) => (
                ErrorCode::Internal,
                "the database server refused the change; see the daemon log".into(),
            ),
            Self::Db(_) | Self::Apply(_) | Self::Io(_) => {
                (ErrorCode::Internal, "internal daemon error".into())
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Target {
    Vhost,
    Cage,
}

pub struct Dispatcher<R> {
    pool: SqlitePool,
    layout: Arc<Layout>,
    /// Held for each IPC apply and each job, so they never touch the same
    /// files at once.
    gate: Mutex<()>,
    vhosts: VhostWriter<R>,
    cages: CageProvisioner<R>,
    redis: RedisProvisioner<R>,
    runner: Arc<R>,
    server: ServerConfigurator<R>,
    helper: Helper,
}

impl<R: CommandRunner> Dispatcher<R> {
    pub fn new(pool: SqlitePool, layout: Layout, runner: R) -> Self {
        let layout = Arc::new(layout);
        let runner = Arc::new(runner);
        Self {
            pool,
            layout: layout.clone(),
            gate: Mutex::new(()),
            vhosts: VhostWriter::new(layout.clone(), runner.clone()),
            cages: CageProvisioner::new(layout.clone(), runner.clone()),
            redis: RedisProvisioner::new(layout.clone(), runner.clone()),
            runner: runner.clone(),
            server: ServerConfigurator::new(layout, runner),
            helper: Helper::default(),
        }
    }

    /// Replaces how file operations are started.
    pub fn with_helper(mut self, helper: Helper) -> Self {
        self.helper = helper;
        self
    }

    async fn run(&self, target: Target, site_id: SiteId) -> Result<(), Failure> {
        let _gate = self.gate.lock().await;
        let site = db::get_site(&self.pool, site_id).await?;
        let config = config::site_config(&self.pool, site_id).await?;
        match target {
            Target::Vhost => {
                self.vhosts.apply(&site, &config).await?;
            }
            Target::Cage => self.cages.apply(&site, &config.php).await?,
        }
        Ok(())
    }

    async fn apply_server_config(&self) -> DaemonResponse {
        match self.server.apply().await {
            Ok(()) => {
                tracing::info!("applied server configuration");
                DaemonResponse::ServerConfigured
            }
            Err(error) => {
                tracing::error!(%error, "server configuration failed");
                let (code, message) = Failure::from(error).public();
                DaemonResponse::Error { code, message }
            }
        }
    }

    async fn apply(&self, target: Target, site_id: SiteId) -> DaemonResponse {
        match self.run(target, site_id).await {
            Ok(()) => {
                tracing::info!(%site_id, ?target, "applied");
                DaemonResponse::Applied { site_id }
            }
            Err(error) => {
                tracing::error!(%site_id, ?target, %error, "apply failed");
                let (code, message) = error.public();
                DaemonResponse::Error { code, message }
            }
        }
    }
}

impl<R: CommandRunner> Handler for Dispatcher<R> {
    async fn handle(&self, request: DaemonRequest) -> DaemonResponse {
        match request {
            DaemonRequest::Ping => DaemonResponse::Pong {
                version: env!("CARGO_PKG_VERSION").into(),
            },
            DaemonRequest::ApplyVhost { site_id } => self.apply(Target::Vhost, site_id).await,
            DaemonRequest::ApplyCage { site_id } => self.apply(Target::Cage, site_id).await,
            DaemonRequest::ApplyServerConfig => self.apply_server_config().await,
            // Served by `files`, which gets the bytes too.
            DaemonRequest::Files { .. } => DaemonResponse::Error {
                code: ErrorCode::BadRequest,
                message: "invalid request".into(),
            },
        }
    }

    async fn files(
        &self,
        site_id: SiteId,
        action: FileAction,
        body: &mut (dyn AsyncRead + Unpin + Send),
        body_len: u64,
    ) -> FileReply {
        // No gate: a long upload must not hold back the other sites' jobs.
        if let Err(error) = db::get_site(&self.pool, site_id).await {
            tracing::warn!(%site_id, %error, "file request refused");
            let (code, message) = Failure::from(error).public();
            return FileReply::Failed { code, message };
        }
        if !action.reads_only() {
            tracing::info!(%site_id, ?action, "file change");
        }
        let site_dir = self.layout.site_dir(site_id);
        self.helper
            .run(site_id, &site_dir, action, body, body_len)
            .await
    }
}

mod jobs;

#[cfg(test)]
mod tests;
