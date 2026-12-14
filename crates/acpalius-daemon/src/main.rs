//! `acpalius-daemon`: runs as root and listens on `/run/acpalius/daemon.sock`.

use std::process::ExitCode;

#[cfg(unix)]
mod daemon {
    use std::io;
    use std::path::Path;
    use std::sync::Arc;

    use acpalius_core::db::{self, DbError};
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::statefile::{GROUP, STATE_DB, group_id, prepare};
    use acpalius_daemon::dispatch::Dispatcher;
    use acpalius_daemon::ipc_server::{Handler, bind, serve};
    use acpalius_daemon::layout::Layout;
    use acpalius_daemon::system::SystemRunner;
    use tokio::signal::unix::{SignalKind, signal};
    use tokio::sync::watch;

    const SOCKET: &str = "/run/acpalius/daemon.sock";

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
        std::fs::create_dir_all(&layout.vhost_dir)?;
        std::fs::create_dir_all(&layout.pool_dir)?;

        let groups = std::fs::read_to_string("/etc/group")?;
        let gid = group_id(&groups, GROUP).ok_or(DaemonError::MissingGroup)?;
        prepare(Path::new(STATE_DB), gid)?;
        let pool = db::connect(Path::new(STATE_DB)).await?;
        let listener = bind(Path::new(SOCKET), gid)?;

        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let (stop, stopped) = watch::channel(false);
        tokio::spawn(async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
            stop.send_replace(true);
        });
        // Also resolves if the sender is gone.
        let shutdown = |mut stopped: watch::Receiver<bool>| async move {
            let _ = stopped.wait_for(|stop| *stop).await;
        };

        tracing::info!(socket = SOCKET, "acpalius-daemon listening");
        let dispatcher = Arc::new(Dispatcher::new(pool, layout, SystemRunner::default()));
        // Jobs need the server wide configuration in place; safe to repeat.
        // A failure is logged by the dispatcher and does not stop the daemon.
        dispatcher.handle(DaemonRequest::ApplyServerConfig).await;
        tokio::join!(
            serve(listener, dispatcher.clone(), shutdown(stopped.clone())),
            dispatcher.sample(shutdown(stopped.clone())),
            dispatcher.work(shutdown(stopped)),
        );
        tracing::info!("acpalius-daemon stopped");
        Ok(())
    }
}

#[cfg(unix)]
fn main() -> ExitCode {
    // The daemon starts itself again, as a site user, for the file manager.
    // Nothing but the protocol may reach stdout then.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == "files-helper") {
        let Some(site_dir) = args.next() else {
            return ExitCode::FAILURE;
        };
        return match acpalius_daemon::files::helper_main(std::path::Path::new(&site_dir)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("files-helper: {error}");
                ExitCode::FAILURE
            }
        };
    }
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
