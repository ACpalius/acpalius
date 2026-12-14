//! `acpalius-daemon`: runs as root and listens on `/run/acpalius/daemon.sock`.

use std::process::ExitCode;

#[cfg(unix)]
mod daemon {
    use std::io;
    use std::path::Path;
    use std::sync::Arc;

    use acpalius_core::db::{self, DbError};
    use acpalius_daemon::dispatch::Dispatcher;
    use acpalius_daemon::ipc_server::{bind, group_id, serve};
    use acpalius_daemon::layout::Layout;
    use acpalius_daemon::system::SystemRunner;
    use tokio::signal::unix::{SignalKind, signal};

    const STATE_DB: &str = "/var/lib/acpalius/state.db";
    const SOCKET: &str = "/run/acpalius/daemon.sock";
    const GROUP: &str = "acpalius";

    #[derive(Debug, thiserror::Error)]
    pub enum DaemonError {
        #[error(transparent)]
        Db(#[from] DbError),
        #[error(transparent)]
        Io(#[from] io::Error),
        #[error("system group '{GROUP}' does not exist")]
        MissingGroup,
    }

    #[tokio::main]
    pub async fn run() -> Result<(), DaemonError> {
        let layout = Layout::default();
        if let Some(dir) = Path::new(STATE_DB).parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::create_dir_all(&layout.vhost_dir)?;
        std::fs::create_dir_all(&layout.pool_dir)?;

        let pool = db::connect(Path::new(STATE_DB)).await?;
        let groups = std::fs::read_to_string("/etc/group")?;
        let gid = group_id(&groups, GROUP).ok_or(DaemonError::MissingGroup)?;
        let listener = bind(Path::new(SOCKET), gid)?;

        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let shutdown = async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
        };

        tracing::info!(socket = SOCKET, "acpalius-daemon listening");
        let dispatcher = Arc::new(Dispatcher::new(pool, layout, SystemRunner::default()));
        serve(listener, dispatcher, shutdown).await;
        tracing::info!("acpalius-daemon stopped");
        Ok(())
    }
}

#[cfg(unix)]
fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    match daemon::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "acpalius-daemon failed");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("acpalius-daemon runs on Linux only");
    ExitCode::FAILURE
}
