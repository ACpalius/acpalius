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
    Credential, DB_MANAGER_BACKEND_PORT, DB_MANAGER_IDLE_MINUTES, DB_MANAGER_PORT,
    DB_MANAGER_SETTING, DB_MANAGER_TOOL_SETTING, DbTool,
};
use acpalius_core::auth::random_token;
use acpalius_core::db::{panel, services};
use acpalius_core::dbauth::new_credential;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::{DatabaseStatus, DbEngine};
use acpalius_core::validation::SiteId;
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
/// The one-time sign-in page; `__TOOL__` is which program it signs in to.
const LAUNCHER: &str = include_str!("../../dbadmin/public/acp-login.php");
/// Run before every page, so the daemon knows when the manager was last visited.
const TOUCH: &str = include_str!("../../dbadmin/touch.php");
/// How long a sign-in token is good for.
const LOGIN_SECONDS: u64 = 120;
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
    /// `127.0.0.1` behind the panel's HTTPS front, every address otherwise.
    bind: &'a str,
    port: u16,
    /// Notes every visit, for the idle switch-off.
    prepend: &'a str,
}

/// Written into the front and into a file only the manager's service reads.
/// The loopback port answers no request that does not carry it.
const FRONT_SECRET: &str = "front-secret";

/// The manager behind the panel's HTTPS address and login.
#[derive(Template)]
#[template(path = "openresty/dbmanager.conf", escape = "none")]
struct ProxyTemplate<'a> {
    domain: &'a str,
    certificate: String,
    key: String,
    log_root: &'a str,
    own_addresses: &'a [std::net::IpAddr],
    port: u16,
    backend_port: u16,
    panel_port: u16,
    /// Without a name of the panel's own: its self-signed certificate, and the
    /// panel itself speaks TLS on the loopback address.
    named: bool,
    secret: &'a str,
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
    StagedFile::write_mode(target.to_path_buf(), staged.into(), contents, mode)?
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

/// Reloads OpenResty without waiting for the daemon's own stop job.
async fn reload_openresty<R: CommandRunner>(runner: &R) -> Result<(), String> {
    match runner
        .run("systemctl", crate::webserver::RELOAD_OPENRESTY)
        .await
    {
        Ok(output) if output.success => Ok(()),
        Ok(output) => Err(output.stderr),
        Err(error) => Err(error.to_string()),
    }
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
            if let Err((_, message)) = self.apply_db_manager_front(false).await {
                tracing::warn!(%message, "the manager's HTTPS front stays");
            }
            self.drop_manager_users().await;
            self.lock_db_admin().await;
        }
        self.store(DB_MANAGER_SETTING, if enabled { "on" } else { "off" })
            .await
            .map_err(|e| internal("database manager setting")(&e))?;
        // Its port is open to everyone while it is on.
        self.restore_firewall().await;
        tracing::info!(enabled, tool = tool.as_str(), "database manager changed");
        Ok(DaemonResponse::Done)
    }

    /// Takes the database administrator's login away on every engine. Asking
    /// for it again makes it anew.
    pub(super) async fn lock_db_admin(&self) {
        for engine in [DbEngine::Mariadb, DbEngine::Postgresql] {
            // An engine that is not installed has no such login.
            if let Err(error) = database::lock_admin(self.runner.as_ref(), engine).await {
                tracing::debug!(%error, engine = engine.as_str(), "no administrator login to lock");
            }
        }
    }

    /// A sign-in of the manager lives only while the manager is on.
    async fn drop_manager_users(&self) {
        let Ok(sites) = panel::list_sites(&self.pool).await else {
            tracing::warn!("the manager's sign-ins stay: the sites could not be read");
            return;
        };
        for site in sites {
            for database in services::list_databases(&self.pool, site.id)
                .await
                .unwrap_or_default()
            {
                if let Err(error) =
                    database::drop_manager_user(self.runner.as_ref(), &database).await
                {
                    tracing::warn!(%error, "a sign-in of the manager stays");
                }
            }
        }
    }

    /// Whether the panel has a name and a certificate for it.
    async fn db_manager_named(&self) -> bool {
        let named = matches!(self.panel_domain().await, Ok(Some(_)));
        named && self.layout.panel_dir.join("fullchain.pem").is_file()
    }

    /// The secret the front sends with each request, made once.
    async fn front_secret(&self) -> Result<String, (ErrorCode, String)> {
        let file = self.layout.dbadmin_dir.join(FRONT_SECRET);
        if let Ok(secret) = fs::read_to_string(&file)
            && !secret.is_empty()
        {
            return Ok(secret);
        }
        let secret = random_token().map_err(|e| refused("making its secret", e))?;
        fs::create_dir_all(&self.layout.dbadmin_dir)
            .map_err(|e| refused("creating its folder", e))?;
        put_mode(&file, &secret, 0o640).map_err(|e| refused("writing its secret", e))?;
        let group = format!("root:{USER}");
        let done = self
            .runner
            .as_ref()
            .run("chown", &[&group, &file.display().to_string()])
            .await
            .map_err(|e| refused("setting its owner", e))?;
        if !done.success {
            return Err(refused("setting its owner", done.stderr));
        }
        Ok(secret)
    }

    /// Writes or removes the HTTPS front of the manager and reloads OpenResty.
    /// A front that the configuration test refuses is taken away again.
    async fn apply_db_manager_front(&self, wanted: bool) -> Result<(), (ErrorCode, String)> {
        let target = self.layout.panel_dir.join("dbmanager.conf");
        let runner = self.runner.as_ref();
        if !wanted {
            if target.is_file() {
                fs::remove_file(&target).map_err(|e| refused("removing its HTTPS front", e))?;
                reload_openresty(runner)
                    .await
                    .map_err(|e| refused("reloading", e))?;
            }
            return Ok(());
        }
        let named = self.db_manager_named().await;
        let certificates = if named {
            &self.layout.panel_dir
        } else {
            &self.layout.panel_tls_dir
        };
        if !certificates.join("fullchain.pem").is_file() {
            tracing::warn!("no certificate: the database manager is reachable on loopback only");
            return Ok(());
        }
        let domain = match self.panel_domain().await {
            Ok(Some(domain)) if named => domain.as_str().to_owned(),
            _ => "_".to_owned(),
        };
        let secret = self.front_secret().await?;
        let own = self.own_addresses().await;
        let panel_port = self
            .panel_port()
            .await
            .map_err(|e| internal("panel port")(&e))?;
        let text = ProxyTemplate {
            domain: &domain,
            certificate: certificates.join("fullchain.pem").display().to_string(),
            key: certificates.join("privkey.pem").display().to_string(),
            log_root: &self.layout.log_root,
            own_addresses: &own,
            port: DB_MANAGER_PORT,
            backend_port: DB_MANAGER_BACKEND_PORT,
            panel_port,
            named,
            secret: &secret,
        }
        .render()
        .map_err(|e| refused("rendering its HTTPS front", e))?;
        fs::create_dir_all(&self.layout.panel_dir)
            .map_err(|e| refused("creating its folder", e))?;
        // It holds the secret; OpenResty's master reads it as root.
        put_mode(&target, &text, 0o600).map_err(|e| refused("writing its HTTPS front", e))?;
        let tested = match runner.run("openresty", &["-t"]).await {
            Ok(output) if output.success => Ok(()),
            Ok(output) => Err(output.stderr),
            Err(error) => Err(error.to_string()),
        };
        let applied = match tested {
            Ok(()) => reload_openresty(runner).await,
            Err(reason) => Err(reason),
        };
        if let Err(reason) = applied {
            let _ = fs::remove_file(&target);
            return Err(refused("putting it behind HTTPS", reason));
        }
        Ok(())
    }

    /// Switches the manager off when nobody has used it for
    /// [`DB_MANAGER_IDLE_MINUTES`]. A visit is noted by the file every page
    /// of it touches; turning it on counts as a visit too.
    pub(super) async fn switch_off_idle_db_manager(&self, now: std::time::SystemTime) {
        if !self.db_manager_on().await {
            return;
        }
        let seen = [
            self.layout.dbadmin_run.join("last-use"),
            self.layout.unit_dir.join(UNIT),
        ]
        .iter()
        .filter_map(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
        .max();
        let Some(seen) = seen else {
            return;
        };
        let idle = now.duration_since(seen).unwrap_or_default();
        if idle < std::time::Duration::from_secs(DB_MANAGER_IDLE_MINUTES * 60) {
            return;
        }
        let tool = self.db_manager_tool().await;
        match self.set_db_manager(false, tool).await {
            Ok(_) => {
                // Not the same as "off": whoever opens a database wakes it.
                if let Err(error) = self.store(DB_MANAGER_SETTING, "idle").await {
                    tracing::warn!(%error, "the idle manager reads as switched off");
                }
                tracing::info!(
                    minutes = DB_MANAGER_IDLE_MINUTES,
                    "database manager switched off: nobody used it"
                );
            }
            Err((_, message)) => tracing::error!(%message, "the idle database manager stays on"),
        }
    }

    /// Looks once a minute whether the manager has been left on and unused.
    pub async fn watch_db_manager(&self, shutdown: impl std::future::Future<Output = ()>) {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                biased;
                () = &mut shutdown => break,
                _ = ticker.tick() => {}
            }
            self.switch_off_idle_db_manager(std::time::SystemTime::now())
                .await;
        }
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

    /// Opens one database in the manager: makes a sign-in that reaches that
    /// database only, with a password that is new every time, leaves it for
    /// the manager's sign-in page and answers with the token that names it.
    pub(super) async fn open_db_manager(&self, site_id: SiteId, database_id: i64) -> Outcome {
        let asleep =
            matches!(self.setting(DB_MANAGER_SETTING).await, Ok(Some(ref s)) if s == "idle");
        if asleep {
            let tool = self.db_manager_tool().await;
            self.set_db_manager(true, tool).await?;
        }
        let _gate = self.gate.lock().await;
        if !self.db_manager_on().await {
            return Err((
                ErrorCode::Conflict,
                "the database manager is off: the administrator turns it on".into(),
            ));
        }
        let tool = self.db_manager_tool().await;
        let database = services::list_databases(&self.pool, site_id)
            .await
            .map_err(|e| internal("database list")(&e))?
            .into_iter()
            .find(|database| database.id == database_id)
            .ok_or_else(|| (ErrorCode::NotFound, "no such database".to_owned()))?;
        if database.status != DatabaseStatus::Active {
            return Err((ErrorCode::Conflict, "the database is not ready yet".into()));
        }
        let engine = database.engine();
        if tool == DbTool::PhpMyAdmin && engine == DbEngine::Postgresql {
            return Err((
                ErrorCode::Unsupported,
                "phpMyAdmin does not open PostgreSQL: the administrator picks Adminer".into(),
            ));
        }
        let credential = new_credential(engine).map_err(|e| internal("database password")(&e))?;
        database::set_manager_user(self.runner.as_ref(), &database, &credential.verifier)
            .await
            .map_err(|error| {
                tracing::error!(%error, "the manager's sign-in could not be made");
                (
                    ErrorCode::Internal,
                    "the sign-in could not be made; is the engine running?".into(),
                )
            })?;

        let token = random_token().map_err(|e| refused("making a token", e))?;
        let token = token[..32].to_owned();
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs())
            + LOGIN_SECONDS;
        let login = serde_json::json!({
            "engine": engine.as_str(),
            "user": database::manager_user(database.id),
            "password": credential.password,
            "db": database.name.as_str(),
            "expires": expires,
        });
        let run = &self.layout.dbadmin_run;
        fs::create_dir_all(run).map_err(|e| refused("preparing its folder", e))?;
        let file = run.join(format!("{token}.json"));
        put_mode(&file, &login.to_string(), 0o600)
            .map_err(|e| refused("leaving the sign-in", e))?;
        let owner = format!("{USER}:{USER}");
        // `-h`: the service owns the folder and could put a link there.
        let done = self
            .runner
            .as_ref()
            .run("chown", &["-h", &owner, &file.display().to_string()])
            .await
            .map_err(|e| refused("handing over the sign-in", e))?;
        if !done.success {
            return Err(refused("handing over the sign-in", done.stderr));
        }
        tracing::info!(site_id = %site_id, database_id, "database opened in the manager");
        Ok(DaemonResponse::DbManagerLogin { token })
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
        // Only OpenResty, with TLS and the panel login, faces the network.
        let (bind, port) = ("127.0.0.1", DB_MANAGER_BACKEND_PORT);
        let prepend = self.layout.dbadmin_dir.join("touch.php");
        fs::create_dir_all(&self.layout.dbadmin_dir)
            .map_err(|e| refused("creating its folder", e))?;
        put(&prepend, TOUCH).map_err(|e| refused("writing its visit marker", e))?;
        let prepend = prepend.display().to_string();
        let unit = UnitTemplate {
            title,
            user: USER,
            php,
            root: &root,
            workdir: &workdir,
            bind,
            port,
            prepend: &prepend,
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
        self.front_secret().await?;
        self.apply_db_manager_front(true).await?;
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
        put(
            &public.join("acp-login.php"),
            &LAUNCHER.replace("__TOOL__", "adminer"),
        )
        .map_err(|e| refused("writing its sign-in page", e))?;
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
        put(
            &dir.join("acp-login.php"),
            &LAUNCHER.replace("__TOOL__", "pma"),
        )
        .map_err(|e| refused("writing its sign-in page", e))?;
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
            "-S 127.0.0.1:18871",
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
    async fn with_a_panel_name_and_certificate_it_listens_on_loopback_behind_https() {
        let (_dir, dispatcher, _) = dispatcher_for_tests(
            MockRunner::failing_exactly("id -u acpalius-dbadmin"),
            RuntimeMode::Fpm,
        )
        .await;
        with_php(&dispatcher);
        dispatcher
            .store(
                acpalius_core::admin::PANEL_DOMAIN_SETTING,
                "panel.example.com",
            )
            .await
            .unwrap();
        fs::create_dir_all(&dispatcher.layout.panel_dir).unwrap();
        fs::write(dispatcher.layout.panel_dir.join("fullchain.pem"), "x").unwrap();
        let on = DaemonRequest::SetDbManager {
            enabled: true,
            tool: DbTool::Adminer,
        };
        assert_eq!(dispatcher.handle(on).await, DaemonResponse::Done);

        let unit = fs::read_to_string(dispatcher.layout.unit_dir.join(UNIT)).unwrap();
        assert!(unit.contains("-S 127.0.0.1:18871"));
        assert!(!unit.contains("0.0.0.0"));
        let front = dispatcher.layout.panel_dir.join("dbmanager.conf");
        let text = fs::read_to_string(&front).unwrap();
        for line in [
            "listen 8871 ssl;",
            "server_name panel.example.com;",
            "auth_request /_acpalius_auth;",
            "proxy_pass http://127.0.0.1:18871;",
            "/admin/dbmanager-auth;",
        ] {
            assert!(text.contains(line), "{line}");
        }

        let off = DaemonRequest::SetDbManager {
            enabled: false,
            tool: DbTool::Adminer,
        };
        assert_eq!(dispatcher.handle(off).await, DaemonResponse::Done);
        assert!(!front.exists());
    }

    fn code(reply: DaemonResponse) -> Option<ErrorCode> {
        match reply {
            DaemonResponse::Error { code, .. } => Some(code),
            _ => None,
        }
    }

    /// A database of the site, ready, and the manager on.
    async fn with_database(
        engine: DbEngine,
    ) -> (tempfile::TempDir, Dispatcher<MockRunner>, SiteId, i64) {
        let (dir, dispatcher, site) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let name = acpalius_core::validation::DbName::new(site, "shop").unwrap();
        let credential = new_credential(engine).unwrap();
        let (id, _) =
            services::create_database(&dispatcher.pool, site, &name, &name, &credential.verifier)
                .await
                .unwrap();
        services::set_database_status(&dispatcher.pool, id, DatabaseStatus::Active)
            .await
            .unwrap();
        dispatcher.store(DB_MANAGER_SETTING, "on").await.unwrap();
        (dir, dispatcher, site, id)
    }

    #[tokio::test]
    async fn opening_a_database_leaves_a_one_time_sign_in_that_reaches_only_that_database() {
        let (_dir, dispatcher, site, id) = with_database(DbEngine::Mariadb).await;
        let reply = dispatcher
            .handle(DaemonRequest::OpenDbManager {
                site_id: site,
                database_id: id,
            })
            .await;
        let DaemonResponse::DbManagerLogin { token } = reply else {
            panic!("{reply:?}");
        };
        assert_eq!(token.len(), 32);
        let file = dispatcher.layout.dbadmin_run.join(format!("{token}.json"));
        let login: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(login["user"], format!("acpm_{id}"));
        assert_eq!(login["db"], "s1_shop");
        assert_eq!(login["engine"], "mariadb");
        let password = login["password"].as_str().unwrap().to_owned();
        assert!(password.len() >= 16);

        // The engine got the sign-in, limited to the one database, as a hash;
        // the password is in no command line.
        let inputs = dispatcher.runner.inputs();
        let sql = inputs.last().unwrap();
        assert!(
            sql.contains("CREATE OR REPLACE USER `acpm_1`@`localhost`"),
            "{sql}"
        );
        assert!(sql.contains("GRANT ALL PRIVILEGES ON `s1\\_shop`.* TO `acpm_1`@`localhost`"));
        assert!(!sql.contains(&password));
        assert!(
            dispatcher
                .runner
                .calls()
                .iter()
                .all(|call| !call.contains(&password))
        );

        // A second opening is a new password: nothing is kept.
        let again = dispatcher
            .handle(DaemonRequest::OpenDbManager {
                site_id: site,
                database_id: id,
            })
            .await;
        assert_ne!(again, DaemonResponse::DbManagerLogin { token });
    }

    #[tokio::test]
    async fn a_postgresql_sign_in_acts_as_the_databases_own_role() {
        let (_dir, dispatcher, site, id) = with_database(DbEngine::Postgresql).await;
        dispatcher
            .handle(DaemonRequest::OpenDbManager {
                site_id: site,
                database_id: id,
            })
            .await;
        let inputs = dispatcher.runner.inputs();
        let sql = inputs.last().unwrap();
        assert!(sql.contains("GRANT \"s1_shop\" TO \"acpm_1\""), "{sql}");
        assert!(sql.contains("ALTER ROLE \"acpm_1\" SET role = 's1_shop'"));
    }

    #[tokio::test]
    async fn it_is_refused_while_off_for_a_stranger_and_for_the_wrong_program() {
        let (_dir, dispatcher, site, id) = with_database(DbEngine::Mariadb).await;
        let ask = |site_id, database_id| DaemonRequest::OpenDbManager {
            site_id,
            database_id,
        };
        // Another database id of this site.
        assert_eq!(
            code(dispatcher.handle(ask(site, id + 1)).await),
            Some(ErrorCode::NotFound)
        );
        dispatcher.store(DB_MANAGER_SETTING, "off").await.unwrap();
        assert_eq!(
            code(dispatcher.handle(ask(site, id)).await),
            Some(ErrorCode::Conflict)
        );
        assert!(fs::read_dir(&dispatcher.layout.dbadmin_run).is_err());

        let (_dir, dispatcher, site, id) = with_database(DbEngine::Postgresql).await;
        dispatcher
            .store(DB_MANAGER_TOOL_SETTING, "phpmyadmin")
            .await
            .unwrap();
        assert_eq!(
            code(dispatcher.handle(ask(site, id)).await),
            Some(ErrorCode::Unsupported)
        );
    }

    #[test]
    fn the_sign_in_page_takes_a_token_once_and_checks_its_shape() {
        for needle in [
            "preg_match('/^[0-9a-f]{32}$/'",
            "@rename($file, $taken)",
            "$login['expires'] < time()",
            "JSON_HEX_TAG",
            "__TOOL__",
        ] {
            assert!(LAUNCHER.contains(needle), "{needle}");
        }
    }

    #[tokio::test]
    async fn turning_it_on_also_writes_the_sign_in_page_with_its_program() {
        let (_dir, dispatcher, _) = dispatcher_for_tests(
            MockRunner::failing_exactly("id -u acpalius-dbadmin"),
            RuntimeMode::Fpm,
        )
        .await;
        with_php(&dispatcher);
        dispatcher
            .handle(DaemonRequest::SetDbManager {
                enabled: true,
                tool: DbTool::Adminer,
            })
            .await;
        let page =
            fs::read_to_string(dispatcher.layout.dbadmin_dir.join("public/acp-login.php")).unwrap();
        assert!(page.contains("const ACP_TOOL = 'adminer';"));
        assert!(!page.contains("__TOOL__"));
        let unit = fs::read_to_string(dispatcher.layout.unit_dir.join(UNIT)).unwrap();
        assert!(unit.contains("RuntimeDirectory=acpalius-dbadmin"));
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

    #[tokio::test]
    async fn an_unused_manager_switches_itself_off_and_a_visited_one_stays() {
        use std::time::{Duration, SystemTime};
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        with_php(&dispatcher);
        dispatcher
            .handle(DaemonRequest::SetDbManager {
                enabled: true,
                tool: DbTool::Adminer,
            })
            .await;
        let minutes = |count: u64| SystemTime::now() + Duration::from_secs(count * 60);
        // Just turned on: it counts as used.
        dispatcher
            .switch_off_idle_db_manager(minutes(DB_MANAGER_IDLE_MINUTES - 2))
            .await;
        assert!(dispatcher.db_manager_on().await);
        // A visit near the end of the wait keeps it on a while longer.
        fs::create_dir_all(&dispatcher.layout.dbadmin_run).unwrap();
        let visit = dispatcher.layout.dbadmin_run.join("last-use");
        fs::write(&visit, "").unwrap();
        fs::File::options()
            .write(true)
            .open(&visit)
            .unwrap()
            .set_modified(minutes(DB_MANAGER_IDLE_MINUTES - 5))
            .unwrap();
        dispatcher
            .switch_off_idle_db_manager(minutes(DB_MANAGER_IDLE_MINUTES + 10))
            .await;
        assert!(dispatcher.db_manager_on().await);
        // Nobody came for the whole wait.
        dispatcher
            .switch_off_idle_db_manager(minutes(DB_MANAGER_IDLE_MINUTES * 3))
            .await;
        assert!(!dispatcher.db_manager_on().await);
    }
}
