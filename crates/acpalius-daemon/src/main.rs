//! `acpalius-daemon`: runs as root and listens on `/run/acpalius/daemon.sock`.

use std::process::ExitCode;

#[cfg(unix)]
mod daemon {
    use std::io;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use acpalius_core::db::events::Severity;
    use acpalius_core::db::{self, DbError};
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::statefile::{GROUP, STATE_DB, group_id, prepare};
    use acpalius_daemon::dispatch::Dispatcher;
    use acpalius_daemon::ipc_server::{Handler, bind, serve};
    use acpalius_daemon::layout::Layout;
    use acpalius_daemon::system::{CommandRunner, SystemRunner};
    use acpalius_daemon::watchdog::backup::{self, BackupError, Recovery};
    use acpalius_daemon::watchdog::notify::{Alert, Notifier};
    use tokio::signal::unix::{SignalKind, signal};
    use tokio::sync::watch;

    const SOCKET: &str = "/run/acpalius/daemon.sock";

    #[derive(Debug, thiserror::Error)]
    pub enum DaemonError {
        #[error(transparent)]
        Db(#[from] DbError),
        #[error(transparent)]
        Io(#[from] io::Error),
        #[error(transparent)]
        Backup(#[from] BackupError),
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
        // Before anything opens the database, including `prepare`, which
        // would create an empty one in the place of a lost one.
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let recovery = backup::recover(Path::new(STATE_DB), &layout.backup_dir, now).await?;
        prepare(Path::new(STATE_DB), gid)?;
        let pool = db::connect(Path::new(STATE_DB)).await?;
        let listener = bind(Path::new(SOCKET), gid)?;
        if let Recovery::Restored { aside } = &recovery {
            let alert = Alert {
                severity: Severity::Critical,
                source: "state.db".into(),
                message: format!(
                    "state.db was damaged or gone and was restored from the last backup{}",
                    aside
                        .as_ref()
                        .map(|path| format!("; the damaged file is {}", path.display()))
                        .unwrap_or_default()
                ),
                announce: true,
            };
            Notifier::new(pool.clone(), layout.secret_key.clone())
                .deliver(&alert)
                .await;
            // The panel may still hold the file that was moved away.
            let restart = ["try-restart", "--no-block", "acpalius-web.service"];
            if let Err(error) = SystemRunner::default().run("systemctl", &restart).await {
                tracing::error!(%error, "cannot restart the panel");
            }
        }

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
        if let Err(error) = dispatcher.restore_php_config().await {
            tracing::error!(%error, "PHP configuration restore failed");
        }
        dispatcher.publish_php_versions().await;
        if let Err(error) = dispatcher.restore_mariadb_settings().await {
            tracing::error!(%error, "MariaDB settings restore failed");
        }
        if let Err(error) = dispatcher.restore_postgresql_settings().await {
            tracing::error!(%error, "PostgreSQL settings restore failed");
        }
        dispatcher.heal().await;
        dispatcher.announce_version(env!("CARGO_PKG_VERSION")).await;
        tokio::join!(
            serve(listener, dispatcher.clone(), shutdown(stopped.clone())),
            dispatcher.sample(shutdown(stopped.clone())),
            dispatcher.work(shutdown(stopped.clone())),
            dispatcher.work_backups(shutdown(stopped.clone())),
            dispatcher.work_malware(shutdown(stopped.clone())),
            dispatcher.work_php_versions(shutdown(stopped.clone())),
            dispatcher.renew(shutdown(stopped.clone())),
            dispatcher.watch(shutdown(stopped.clone())),
            dispatcher.watch_db_manager(shutdown(stopped.clone())),
            async {
                let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
                let mut stopped = stopped;
                loop {
                    tokio::select! {
                        _ = stopped.wait_for(|stop| *stop) => break,
                        _ = tick.tick() => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |elapsed| elapsed.as_secs());
                            dispatcher.revert_firewall(now).await;
                            dispatcher.check_ftp_homes().await;
                        }
                    }
                }
            },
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
    acpalius_daemon::atomic::record_in("/etc/acpalius/generated".into());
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
