//! The database manager: Adminer (MariaDB and PostgreSQL) or phpMyAdmin
//! (MariaDB), whichever the administrator picks, on its own port. Off until
//! the administrator turns it on.
//!
//! It runs as a service account of its own, under PHP's built-in server, in a
//! locked-down unit. Adminer sits outside the web root and the front page in
//! it holds every visitor to this server's own databases, so the page is no
//! way to reach other machines. phpMyAdmin is not shipped in the binary: the
//! installer puts a release with a pinned checksum in `pma_dir`, and here its
//! settings are written so it can only reach this server's MariaDB.
//!
//! The manager also gets an administrator account in each engine, made on
//! request: its password is shown once and not kept.

use std::fs;
use std::path::Path;

use acpalius_core::admin::{
    Credential, DB_MANAGER_PORT, DB_MANAGER_SETTING, DB_MANAGER_TOOL_SETTING, DbTool,
};
use acpalius_core::auth::random_token;
use acpalius_core::dbauth::new_credential;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::DbEngine;
use askama::Template;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::atomic::StagedFile;
use crate::database;
use crate::system::CommandRunner;

const USER: &str = "acpalius-dbadmin";
const UNIT: &str = "acpalius-dbadmin.service";
/// Adminer as released (SHA-256 in `VENDORED.md`), and the page in front of it.
const ADMINER: &str = include_str!("../../dbadmin/adminer.php");
const FRONT_PAGE: &str = include_str!("../../dbadmin/public/index.php");
/// Newest first.
const PHP_BINARIES: [&str; 2] = ["/usr/bin/php8.4", "/usr/bin/php8.3"];
/// phpMyAdmin 5.2 does not support PHP 8.4, so only this one runs it.
const PMA_PHP: &str = "/usr/bin/php8.3";

#[derive(Template)]
#[template(path = "systemd/dbadmin.service", escape = "none")]
struct UnitTemplate<'a> {
    title: &'a str,
    user: &'a str,
    php: &'a str,
    /// What the built-in server serves.
    root: &'a str,
    workdir: &'a str,
    port: u16,
}

/// What phpMyAdmin is told: this server's MariaDB, a cookie secret of its own,
/// no way to type another server in.
#[derive(Template)]
#[template(path = "php/phpmyadmin.config.inc.php", escape = "none")]
struct PmaConfig<'a> {
    secret: &'a str,
}

fn refused(what: &str, error: impl std::fmt::Display) -> (ErrorCode, String) {
    tracing::error!(%error, "database manager: {what} failed");
    (
        ErrorCode::Internal,
        format!("{what} failed; see the daemon log"),
    )
}

/// Writes `contents` through a staged file with the given mode.
fn put_mode(target: &Path, contents: &str, mode: u32) -> std::io::Result<()> {
    let mut staged = target.as_os_str().to_owned();
    staged.push(".tmp");
    StagedFile::write(target.to_path_buf(), staged.into(), contents)?
        .commit()?
        .discard()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(target, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

/// Writes `contents` through a staged file, readable by everyone.
fn put(target: &Path, contents: &str) -> std::io::Result<()> {
    put_mode(target, contents, 0o644)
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

    /// The program chosen; Adminer until the administrator picks.
    pub(super) async fn db_manager_tool(&self) -> DbTool {
        self.setting(DB_MANAGER_TOOL_SETTING)
            .await
            .ok()
            .flatten()
            .and_then(|name| DbTool::parse(&name))
            .unwrap_or(DbTool::Adminer)
    }

    fn php_binary(&self, tool: DbTool) -> Option<&'static str> {
        let root = &self.layout.root;
        let wanted: &[&'static str] = match tool {
            DbTool::Adminer => &PHP_BINARIES,
            DbTool::PhpMyAdmin => &[PMA_PHP],
        };
        wanted
            .iter()
            .copied()
            .find(|binary| root.join(binary.trim_start_matches('/')).exists())
    }

    pub(super) async fn set_db_manager(&self, enabled: bool, tool: DbTool) -> Outcome {
        let _gate = self.gate.lock().await;
        if enabled {
            self.install_db_manager(tool).await?;
            self.store(DB_MANAGER_TOOL_SETTING, tool.as_str())
                .await
                .map_err(|e| internal("database manager tool")(&e))?;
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
        tracing::info!(enabled, tool = tool.as_str(), "database manager changed");
        Ok(DaemonResponse::Done)
    }

    /// Writes the files and unit again and starts the service, if it is on.
    pub(super) async fn restore_db_manager(&self) {
        if !self.db_manager_on().await {
            return;
        }
        let tool = self.db_manager_tool().await;
        if let Err((_, message)) = self.install_db_manager(tool).await {
            tracing::error!(%message, "the database manager could not be restored");
        }
    }

    /// Makes the administrator account of an engine, or gives it a new
    /// password, and hands the login back. Nothing keeps the password.
    pub(super) async fn reset_db_admin(&self, engine: DbEngine) -> Outcome {
        let _gate = self.gate.lock().await;
        let credential = new_credential(engine).map_err(|e| internal("database password")(&e))?;
        database::set_admin(self.runner.as_ref(), engine, &credential.verifier)
            .await
            .map_err(|error| {
                tracing::error!(%error, engine = engine.as_str(), "database administrator failed");
                (
                    ErrorCode::Internal,
                    "the database administrator could not be made; is the engine running?".into(),
                )
            })?;
        let password = Credential::parse(&credential.password)
            .map_err(|e| internal("database password")(&e))?;
        tracing::info!(
            engine = engine.as_str(),
            "database administrator account reset"
        );
        Ok(DaemonResponse::DbAdminLogin {
            user: database::ADMIN_USER.to_owned(),
            password,
        })
    }

    async fn install_db_manager(&self, tool: DbTool) -> Result<(), (ErrorCode, String)> {
        let runner = self.runner.as_ref();
        let Some(php) = self.php_binary(tool) else {
            return Err((
                ErrorCode::Unsupported,
                match tool {
                    DbTool::Adminer => "PHP is not installed: the database manager runs on it",
                    DbTool::PhpMyAdmin => {
                        "phpMyAdmin needs PHP 8.3, which is not installed: it does not support 8.4"
                    }
                }
                .into(),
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

        let (title, root, workdir) = match tool {
            DbTool::Adminer => {
                let dir = &self.layout.dbadmin_dir;
                self.write_adminer(dir).await?;
                (
                    "Adminer",
                    dir.join("public").display().to_string(),
                    dir.display().to_string(),
                )
            }
            DbTool::PhpMyAdmin => {
                let dir = &self.layout.pma_dir;
                self.write_phpmyadmin(dir).await?;
                (
                    "phpMyAdmin",
                    dir.display().to_string(),
                    dir.display().to_string(),
                )
            }
        };
        let unit = UnitTemplate {
            title,
            user: USER,
            php,
            root: &root,
            workdir: &workdir,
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

    async fn write_adminer(&self, dir: &Path) -> Result<(), (ErrorCode, String)> {
        let runner = self.runner.as_ref();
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
        Ok(())
    }

    /// phpMyAdmin itself comes from the installer; only its settings are ours.
    async fn write_phpmyadmin(&self, dir: &Path) -> Result<(), (ErrorCode, String)> {
        if !dir.join("index.php").is_file() {
            return Err((
                ErrorCode::Unsupported,
                "phpMyAdmin is not installed: run the installer again with --phpmyadmin".into(),
            ));
        }
        let mut secret = random_token().map_err(|e| refused("making its secret", e))?;
        secret.truncate(32);
        let config = PmaConfig { secret: &secret }
            .render()
            .map_err(|e| refused("rendering its settings", e))?;
        let target = dir.join("config.inc.php");
        // Only root and the service read the cookie secret.
        put_mode(&target, &config, 0o640).map_err(|e| refused("writing its settings", e))?;
        let owner = format!("root:{USER}");
        let done = self
            .runner
            .as_ref()
            .run("chown", &[&owner, &target.display().to_string()])
            .await
            .map_err(|e| refused("setting its owner", e))?;
        if !done.success {
            return Err(refused("setting its owner", done.stderr));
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
    use acpalius_core::admin::DbTool;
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
            .handle(DaemonRequest::SetDbManager {
                enabled: true,
                tool: DbTool::Adminer,
            })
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
            .handle(DaemonRequest::SetDbManager {
                enabled: true,
                tool: DbTool::Adminer,
            })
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
            .handle(DaemonRequest::SetDbManager {
                enabled: true,
                tool: DbTool::Adminer,
            })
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
            .handle(DaemonRequest::SetDbManager {
                enabled: true,
                tool: DbTool::Adminer,
            })
            .await;
        let reply = dispatcher
            .handle(DaemonRequest::SetDbManager {
                enabled: false,
                tool: DbTool::Adminer,
            })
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
