//! The database manager: Adminer, one tool for MariaDB and PostgreSQL, on its
//! own port. Off until the administrator turns it on.
//!
//! It runs as a service account of its own, under PHP's built-in server, in a
//! locked-down unit. Adminer sits outside the web root and the front page in
//! it holds every visitor to this server's own databases, so the page is no
//! way to reach other machines.

use std::fs;
use std::path::Path;

use acpalius_core::admin::{DB_MANAGER_PORT, DB_MANAGER_SETTING};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use askama::Template;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::atomic::StagedFile;
use crate::system::CommandRunner;

const USER: &str = "acpalius-dbadmin";
const UNIT: &str = "acpalius-dbadmin.service";
/// Adminer as released (SHA-256 in `VENDORED.md`), and the page in front of it.
const ADMINER: &str = include_str!("../../dbadmin/adminer.php");
const FRONT_PAGE: &str = include_str!("../../dbadmin/public/index.php");
/// Newest first.
const PHP_BINARIES: [&str; 2] = ["/usr/bin/php8.4", "/usr/bin/php8.3"];

#[derive(Template)]
#[template(path = "systemd/dbadmin.service", escape = "none")]
struct UnitTemplate<'a> {
    user: &'a str,
    php: &'a str,
    docroot: &'a str,
    port: u16,
}

fn refused(what: &str, error: impl std::fmt::Display) -> (ErrorCode, String) {
    tracing::error!(%error, "database manager: {what} failed");
    (
        ErrorCode::Internal,
        format!("{what} failed; see the daemon log"),
    )
}

/// Writes `contents` through a staged file, readable by everyone.
fn put(target: &Path, contents: &str) -> std::io::Result<()> {
    let mut staged = target.as_os_str().to_owned();
    staged.push(".tmp");
    StagedFile::write(target.to_path_buf(), staged.into(), contents)?
        .commit()?
        .discard()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(target, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn db_manager_on(&self) -> bool {
        self.setting(DB_MANAGER_SETTING)
            .await
            .ok()
            .flatten()
            .as_deref()
            == Some("on")
    }

    fn php_binary(&self) -> Option<&'static str> {
        let root = &self.layout.root;
        PHP_BINARIES
            .into_iter()
            .find(|binary| root.join(binary.trim_start_matches('/')).exists())
    }

    pub(super) async fn set_db_manager(&self, enabled: bool) -> Outcome {
        let _gate = self.gate.lock().await;
        if enabled {
            self.install_db_manager().await?;
        } else {
            // A manager that was never installed has nothing to stop.
            let runner = self.runner.as_ref();
            if let Err(error) = runner.run("systemctl", &["disable", "--now", UNIT]).await {
                tracing::debug!(%error, "database manager was not running");
            }
        }
        self.store(DB_MANAGER_SETTING, if enabled { "on" } else { "off" })
            .await
            .map_err(|e| internal("database manager setting")(&e))?;
        // Its port is open to everyone while it is on.
        self.restore_firewall().await;
        tracing::info!(enabled, "database manager changed");
        Ok(DaemonResponse::Done)
    }

    /// Writes the files and unit again and starts the service, if it is on.
    pub(super) async fn restore_db_manager(&self) {
        if !self.db_manager_on().await {
            return;
        }
        if let Err((_, message)) = self.install_db_manager().await {
            tracing::error!(%message, "the database manager could not be restored");
        }
    }

    async fn install_db_manager(&self) -> Result<(), (ErrorCode, String)> {
        let runner = self.runner.as_ref();
        let Some(php) = self.php_binary() else {
            return Err((
                ErrorCode::Unsupported,
                "PHP is not installed: the database manager runs on it".into(),
            ));
        };
        let account = runner.run("id", &["-u", USER]).await;
        if !account.is_ok_and(|output| output.success) {
            let created = runner
                .run(
                    "useradd",
                    &[
                        "--system",
                        "--no-create-home",
                        "--home-dir",
                        "/nonexistent",
                        "--shell",
                        "/usr/sbin/nologin",
                        "--comment",
                        "ACpalius service",
                        USER,
                    ],
                )
                .await
                .map_err(|e| refused("creating its account", e))?;
            if !created.success {
                return Err(refused("creating its account", created.stderr));
            }
        }

        let dir = &self.layout.dbadmin_dir;
        let public = dir.join("public");
        fs::create_dir_all(&public).map_err(|e| refused("creating its folder", e))?;
        // The front page is tested before it replaces the old one.
        let front = public.join("index.php");
        let staged_path = public.join("index.php.check");
        let staged = StagedFile::write(front.clone(), staged_path, FRONT_PAGE)
            .map_err(|e| refused("writing its front page", e))?;
        let check = runner
            .run("php", &["-l", &staged.path().display().to_string()])
            .await
            .map_err(|e| refused("checking its front page", e))?;
        if !check.success {
            return Err(refused("checking its front page", check.stdout));
        }
        staged
            .commit()
            .and_then(|done| done.discard())
            .map_err(|e| refused("writing its front page", e))?;
        put(&dir.join("adminer.php"), ADMINER).map_err(|e| refused("writing Adminer", e))?;

        let unit = UnitTemplate {
            user: USER,
            php,
            docroot: &dir.display().to_string(),
            port: DB_MANAGER_PORT,
        }
        .render()
        .map_err(|e| refused("rendering its unit", e))?;
        put(&self.layout.unit_dir.join(UNIT), &unit).map_err(|e| refused("writing its unit", e))?;

        for args in [
            vec!["daemon-reload"],
            vec!["enable", UNIT],
            vec!["restart", UNIT],
        ] {
            let done = runner
                .run("systemctl", &args)
                .await
                .map_err(|e| refused("starting it", e))?;
            if !done.success {
                return Err(refused("starting it", done.stderr));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::dispatcher_for_tests;
    use super::*;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::models::RuntimeMode;
    use sha2::{Digest, Sha256};

    /// The Adminer that was vetted is the one that ships.
    #[test]
    fn the_vendored_adminer_is_the_released_file() {
        let sum = format!("{:x}", Sha256::digest(ADMINER.as_bytes()));
        assert_eq!(
            sum,
            "818b2f21c0a7b230e6cf30899a941ad858d2d0209d186350247197f4c0929f28"
        );
    }

    #[test]
    fn the_front_page_holds_visitors_to_this_server() {
        for needle in [
            "ACP_ALLOWED",
            "'server' => ['', 'localhost']",
            "'pgsql' => ['127.0.0.1:5432', '127.0.0.1']",
            "acp_refuse()",
            "require __DIR__ . '/../adminer.php'",
        ] {
            assert!(FRONT_PAGE.contains(needle), "{needle}");
        }
    }

    fn with_php(dispatcher: &Dispatcher<MockRunner>) {
        let bin = dispatcher.layout.root.join("usr/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("php8.3"), "").unwrap();
    }

    #[tokio::test]
    async fn turning_it_on_writes_the_files_and_starts_a_sandboxed_unit() {
        let (_dir, dispatcher, _) = dispatcher_for_tests(
            MockRunner::failing_exactly("id -u acpalius-dbadmin"),
            RuntimeMode::Fpm,
        )
        .await;
        with_php(&dispatcher);
        let reply = dispatcher
            .handle(DaemonRequest::SetDbManager { enabled: true })
            .await;
        assert_eq!(reply, DaemonResponse::Done);

        let dir = &dispatcher.layout.dbadmin_dir;
        assert!(dir.join("adminer.php").is_file());
        assert!(dir.join("public/index.php").is_file());
        assert!(!dir.join("public/index.php.check").exists());
        let unit = fs::read_to_string(dispatcher.layout.unit_dir.join(UNIT)).unwrap();
        for line in [
            "User=acpalius-dbadmin",
            "/usr/bin/php8.3 ",
            "-S 0.0.0.0:8871",
            "ProtectSystem=strict",
            "NoNewPrivileges=true",
            "CapabilityBoundingSet=",
            "MemoryMax=256M",
        ] {
            assert!(unit.contains(line), "{line}");
        }
        let calls = dispatcher.runner.calls();
        assert!(
            calls
                .iter()
                .any(|call| call.starts_with("useradd --system --no-create-home"))
        );
        assert!(calls.iter().any(|call| call.starts_with("php -l ")));
        assert!(calls.contains(&"systemctl restart acpalius-dbadmin.service".to_owned()));
        assert!(dispatcher.db_manager_on().await);
    }

    #[tokio::test]
    async fn without_php_it_says_so_and_stays_off() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let reply = dispatcher
            .handle(DaemonRequest::SetDbManager { enabled: true })
            .await;
        assert!(matches!(
            reply,
            DaemonResponse::Error {
                code: ErrorCode::Unsupported,
                ..
            }
        ));
        assert!(!dispatcher.db_manager_on().await);
        assert!(dispatcher.runner.calls().is_empty());
    }

    #[tokio::test]
    async fn a_front_page_php_rejects_is_not_installed() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::failing("php -l"), RuntimeMode::Fpm).await;
        with_php(&dispatcher);
        let reply = dispatcher
            .handle(DaemonRequest::SetDbManager { enabled: true })
            .await;
        assert!(matches!(reply, DaemonResponse::Error { .. }));
        assert!(
            !dispatcher
                .layout
                .dbadmin_dir
                .join("public/index.php")
                .exists()
        );
        assert!(!dispatcher.db_manager_on().await);
    }

    #[tokio::test]
    async fn turning_it_off_stops_the_service_and_closes_its_port() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        with_php(&dispatcher);
        dispatcher
            .handle(DaemonRequest::SetDbManager { enabled: true })
            .await;
        let reply = dispatcher
            .handle(DaemonRequest::SetDbManager { enabled: false })
            .await;
        assert_eq!(reply, DaemonResponse::Done);
        assert!(
            dispatcher
                .runner
                .calls()
                .contains(&"systemctl disable --now acpalius-dbadmin.service".to_owned())
        );
        assert!(!dispatcher.db_manager_on().await);
    }
}
