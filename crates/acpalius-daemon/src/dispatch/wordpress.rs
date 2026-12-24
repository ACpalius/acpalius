//! WordPress, installed with WP-CLI as the site's own user.
//!
//! The daemon makes the database and its login, then runs four WP-CLI steps:
//! download, configuration, installation. Nothing runs through a shell: every
//! value is an argument of its own, and the two passwords arrive on standard
//! input, so neither shows in the process list. Root never reads the site's
//! folders; whether WordPress is already there is asked of WP-CLI itself.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use acpalius_core::auth::random_token;
use acpalius_core::cron::{Schedule, ScriptPath, Task, TaskArgs};
use acpalius_core::db::{self, cron, services, wordpress as store};
use acpalius_core::dbauth::new_credential;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::{DbEngine, Site, SiteKind, SiteStatus};
use acpalius_core::validation::{DbName, SiteId};
use acpalius_core::wordpress::WpInstall;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

/// The sign-in file; `{expires}` is replaced with the last second it works.
const LOGIN_PHP: &str = include_str!("../../../../templates/wordpress/login.php");
const LOGIN_PREFIX: &str = "acpalius-login-";
const LOGIN_SECS: u64 = 5 * 60;
/// WP-Cron's own schedule, run by systemd instead of by visitors.
const CRON_EVERY: &str = "*/5 * * * *";

/// WP-CLI gives up on a download before this much memory is used.
const PHP_MEMORY: &str = "memory_limit=512M";
/// The suffix of the site's database and user: `s<id>_wp`.
const DATABASE_SUFFIX: &str = "wp";

fn refuse<T>(code: ErrorCode, message: &str) -> Result<T, (ErrorCode, String)> {
    Err((code, message.to_owned()))
}

/// WP-CLI calls it a failure when what is installed is newer than the latest
/// release and there was therefore nothing to update.
fn nothing_newer(stderr: &str) -> bool {
    let mut lines = stderr
        .lines()
        .filter(|line| !line.trim().is_empty())
        .peekable();
    lines.peek().is_some()
        && lines.all(|line| {
            line.starts_with("Warning: ") && line.ends_with("version higher than expected.")
                || line == "Error: No themes updated."
                || line == "Error: No plugins updated."
        })
}

/// Holds a site's one WordPress run; let go when dropped.
struct Busy<'a> {
    sites: &'a Mutex<HashSet<SiteId>>,
    id: SiteId,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        if let Ok(mut sites) = self.sites.lock() {
            sites.remove(&self.id);
        }
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    fn wordpress_run(&self, id: SiteId) -> Result<Busy<'_>, (ErrorCode, String)> {
        let claimed = self
            .wordpress_busy
            .lock()
            .is_ok_and(|mut sites| sites.insert(id));
        if !claimed {
            return refuse(
                ErrorCode::Conflict,
                "WordPress is already busy on this site",
            );
        }
        Ok(Busy {
            sites: &self.wordpress_busy,
            id,
        })
    }

    pub(super) async fn install_wordpress(&self, id: SiteId, install: WpInstall) -> Outcome {
        let _busy = self.wordpress_run(id)?;
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|e| internal("site lookup")(&e))?;
        if site.kind != SiteKind::Wordpress || site.status != SiteStatus::Active {
            return refuse(ErrorCode::Conflict, "this site cannot get WordPress now");
        }
        if !self.layout.wp_cli.is_file() || !self.layout.root.join("usr/sbin/mariadbd").is_file() {
            return refuse(
                ErrorCode::Unsupported,
                "WP-CLI or MariaDB is not installed: run the installer again",
            );
        }
        if store::installed(&self.pool, id)
            .await
            .map_err(|e| internal("WordPress state")(&e))?
        {
            return refuse(ErrorCode::Conflict, "WordPress is already installed");
        }
        let (name, password) = {
            let _gate = self.gate.lock().await;
            self.site_database(&site, DATABASE_SUFFIX).await?
        };
        let path = self.layout.site_project_dir(&site.site_user, &site.domain);
        let path_arg = format!("--path={path}");

        // Already there and working: nothing to do but remember it.
        if self
            .wp(&site, &["core", "is-installed", &path_arg], None)
            .await
            .is_ok()
        {
            store::mark_installed(&self.pool, id)
                .await
                .map_err(|e| internal("WordPress state")(&e))?;
            return Ok(DaemonResponse::Done);
        }

        let (db_name, db_user) = (format!("--dbname={name}"), format!("--dbuser={name}"));
        self.wp(&site, &["core", "download", &path_arg, "--force"], None)
            .await?;
        self.wp(
            &site,
            &[
                "config",
                "create",
                &path_arg,
                &db_name,
                &db_user,
                "--dbhost=localhost",
                "--prompt=dbpass",
                "--force",
            ],
            Some(&format!("{password}\n")),
        )
        .await?;

        let url = format!("--url=http://{}", site.domain);
        let title = format!("--title={}", install.title.as_str());
        let admin = format!("--admin_user={}", install.admin_user.as_str());
        let email = format!("--admin_email={}", install.admin_email.as_str());
        let command = if install.multisite {
            "multisite-install"
        } else {
            "install"
        };
        let installed = self
            .wp(
                &site,
                &[
                    "core",
                    command,
                    &path_arg,
                    &url,
                    &title,
                    &admin,
                    &email,
                    "--prompt=admin_password",
                    "--skip-email",
                ],
                Some(&format!("{}\n", install.password.expose())),
            )
            .await;
        if let Err(failure) = installed {
            // Settings without tables: whoever comes first would install it.
            let config = format!("{path}/wp-config.php");
            let remove = ["-u", site.site_user.as_str(), "--", "rm", "-f", &config];
            if let Err(error) = self.runner.run("runuser", &remove).await {
                tracing::warn!(site_id = %id, %error, "wp-config.php stays");
            }
            return Err(failure);
        }
        store::mark_installed(&self.pool, id)
            .await
            .map_err(|e| internal("WordPress state")(&e))?;
        // A site without the task still works, so a failure here is only noted.
        if let Err((_, reason)) = self.real_cron(&site, &path_arg).await {
            tracing::warn!(site_id = %id, %reason, "WP-Cron stays with the visitors");
        }
        tracing::info!(site_id = %id, "WordPress installed");
        Ok(DaemonResponse::Done)
    }

    /// Has a systemd timer run the scheduled work, so that it happens on time
    /// on a quiet site and costs visitors of a busy one nothing.
    async fn real_cron(&self, site: &Site, path_arg: &str) -> Result<(), (ErrorCode, String)> {
        let task = Task::PhpScript {
            script: ScriptPath::parse("wp-cron.php").map_err(|e| internal("cron")(&e))?,
            args: TaskArgs::parse("").map_err(|e| internal("cron")(&e))?,
        };
        let schedule = Schedule::parse(CRON_EVERY).map_err(|e| internal("cron")(&e))?;
        cron::create(&self.pool, site.id, &task, &schedule)
            .await
            .map_err(|e| internal("cron")(&e))?;
        self.wp(
            site,
            &[
                "config",
                "set",
                "DISABLE_WP_CRON",
                "true",
                "--raw",
                path_arg,
            ],
            None,
        )
        .await?;
        Ok(())
    }

    /// Puts the one-use sign-in file into the web root, as the site's user.
    pub(super) async fn wordpress_login(&self, id: SiteId) -> Outcome {
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|e| internal("site lookup")(&e))?;
        if site.kind != SiteKind::Wordpress
            || site.status != SiteStatus::Active
            || !store::installed(&self.pool, id)
                .await
                .map_err(|e| internal("WordPress state")(&e))?
        {
            return refuse(ErrorCode::Conflict, "there is no WordPress to sign in to");
        }
        let failed = internal("sign-in file");
        let folder = self.layout.site_project_dir(&site.site_user, &site.domain);
        let user = site.site_user.as_str();
        // Files nobody used: they no longer work, so they only take room.
        let stale = format!("{LOGIN_PREFIX}*.php");
        let swept = [
            "-u",
            user,
            "--",
            "find",
            &folder,
            "-maxdepth",
            "1",
            "-type",
            "f",
            "-name",
            &stale,
            "-mmin",
            "+5",
            "-delete",
        ];
        if let Err(error) = self.runner.run("runuser", &swept).await {
            tracing::warn!(site_id = %id, %error, "could not sweep old sign-in files");
        }
        let token = random_token().map_err(|e| failed(&e))?;
        let file = format!("{LOGIN_PREFIX}{token}.php");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| failed(&e))?
            .as_secs();
        let code = LOGIN_PHP.replace("{expires}", &(now + LOGIN_SECS).to_string());
        let target = format!("{folder}/{file}");
        // `tee`, not `install`: the file must take the folder's default ACL,
        // which is how the web server may read it. The user cannot open the
        // pipe again as /dev/stdin, only read the one it is handed.
        let write = ["-u", user, "--", "tee", &target];
        let written = self
            .runner
            .run_input("runuser", &write, &code)
            .await
            .map_err(|e| failed(&e))?;
        if !written.success {
            return Err(failed(&written.stderr));
        }
        Ok(DaemonResponse::WordpressLogin { file })
    }

    /// Saves the database next to the site, outside its web root, then updates
    /// WordPress. Nothing is updated when the copy cannot be made.
    pub(super) async fn wordpress_update(&self, id: SiteId) -> Outcome {
        let _busy = self.wordpress_run(id)?;
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|e| internal("site lookup")(&e))?;
        if site.kind != SiteKind::Wordpress
            || site.status != SiteStatus::Active
            || !store::installed(&self.pool, id)
                .await
                .map_err(|e| internal("WordPress state")(&e))?
        {
            return refuse(ErrorCode::Conflict, "there is no WordPress to update");
        }
        let path = format!(
            "--path={}",
            self.layout.site_project_dir(&site.site_user, &site.domain)
        );
        let copy = format!(
            "{}/tmp/wp-before-update.sql",
            self.layout.site_dir(&site.site_user)
        );
        self.wp(&site, &["db", "export", &copy, &path], None)
            .await?;
        for step in [
            &["core", "update"][..],
            &["core", "update-db"],
            &["plugin", "update", "--all"],
            &["theme", "update", "--all"],
        ] {
            let mut args = step.to_vec();
            args.push(&path);
            self.wp(&site, &args, None).await?;
        }
        tracing::info!(site_id = %id, "WordPress updated");
        Ok(DaemonResponse::Done)
    }

    /// An installer's database, made or given a new password, and its name and
    /// login. The password is only ever held here.
    pub(super) async fn site_database(
        &self,
        site: &Site,
        suffix: &str,
    ) -> Result<(String, String), (ErrorCode, String)> {
        let name = DbName::new(site.id, suffix)
            .map_err(|_| (ErrorCode::Internal, "database name".to_owned()))?;
        let credential =
            new_credential(DbEngine::Mariadb).map_err(|e| internal("database password")(&e))?;
        let existing = services::list_databases(&self.pool, site.id)
            .await
            .map_err(|e| internal("database list")(&e))?
            .into_iter()
            .find(|database| database.name == name);
        match existing {
            Some(database) => {
                services::set_database_verifier(
                    &self.pool,
                    site.id,
                    database.id,
                    &credential.verifier,
                )
                .await
                .map_err(|e| internal("database password")(&e))?;
            }
            None => {
                services::create_database(&self.pool, site.id, &name, &name, &credential.verifier)
                    .await
                    .map_err(|e| internal("database")(&e))?;
            }
        }
        self.sync_databases(site.id)
            .await
            .map_err(|failure| failure.public())?;
        Ok((name.as_str().to_owned(), credential.password))
    }

    /// One WP-CLI command as the site's user. A failure says which step it was;
    /// what WP-CLI wrote goes to the log, not to the page.
    /// What a WP-CLI command that only reads prints.
    pub(super) async fn wp_read(
        &self,
        site: &Site,
        args: &[&str],
    ) -> Result<String, super::Failure> {
        let php = format!("/usr/bin/php{}", site.php_version.as_str());
        let cli = self.layout.wp_cli.display().to_string();
        let mut full = vec![
            "-u",
            site.site_user.as_str(),
            "--",
            &php,
            "-d",
            PHP_MEMORY,
            &cli,
        ];
        full.extend_from_slice(args);
        let output = self.runner.run("runuser", &full).await?;
        if output.success {
            Ok(output.stdout)
        } else {
            Err(super::copy::refused("wp", &output.stderr))
        }
    }

    pub(super) async fn wp(&self, site: &Site, args: &[&str], input: Option<&str>) -> Outcome {
        let php = format!("/usr/bin/php{}", site.php_version.as_str());
        let cli = self.layout.wp_cli.display().to_string();
        let mut full = vec![
            "-u",
            site.site_user.as_str(),
            "--",
            &php,
            "-d",
            PHP_MEMORY,
            &cli,
        ];
        full.extend_from_slice(args);
        let result = match input {
            Some(input) => self.runner.run_input("runuser", &full, input).await,
            None => self.runner.run("runuser", &full).await,
        };
        match result {
            Ok(output) if output.success || nothing_newer(&output.stderr) => {
                Ok(DaemonResponse::Done)
            }
            Ok(output) => {
                let step = args.get(..2).map(|step| step.join(" ")).unwrap_or_default();
                tracing::warn!(step, stderr = %output.stderr, "WP-CLI failed");
                Err((ErrorCode::Rejected, format!("WP-CLI failed at: {step}")))
            }
            Err(error) => Err(internal("WP-CLI")(&error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acpalius_core::admin::EmailAddress;
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::wordpress::{WpPassword, WpTitle, WpUser};

    use super::super::tests::dispatcher_for_tests;
    use super::*;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;

    const ADMIN_PASSWORD: &str = "Adm1n-secret-pw";

    fn install(multisite: bool) -> WpInstall {
        WpInstall {
            title: WpTitle::parse("My Blog").unwrap(),
            admin_user: WpUser::parse("editor").unwrap(),
            admin_email: EmailAddress::parse("me@example.com").unwrap(),
            password: WpPassword::parse(ADMIN_PASSWORD).unwrap(),
            multisite,
        }
    }

    /// A WordPress site that is up, with WP-CLI and MariaDB "installed".
    async fn ready(runner: MockRunner) -> (tempfile::TempDir, Dispatcher<MockRunner>, SiteId) {
        let (dir, dispatcher, id) =
            dispatcher_for_tests(runner, acpalius_core::models::RuntimeMode::Fpm).await;
        sqlx::query("UPDATE sites SET kind = 'wordpress', status = 'active' WHERE id = ?")
            .bind(id.get())
            .execute(&dispatcher.pool)
            .await
            .unwrap();
        for file in [
            dispatcher.layout.wp_cli.clone(),
            dispatcher.layout.root.join("usr/sbin/mariadbd"),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        (dir, dispatcher, id)
    }

    fn message(reply: &DaemonResponse) -> String {
        match reply {
            DaemonResponse::Error { message, .. } => message.clone(),
            _ => String::new(),
        }
    }

    #[tokio::test]
    async fn installs_with_wp_cli_as_the_site_user_and_keeps_passwords_off_the_command_line() {
        let runner = MockRunner::failing("core is-installed");
        let (_dir, dispatcher, id) = ready(runner).await;
        let runner: Arc<MockRunner> = dispatcher.runner.clone();

        let reply = dispatcher
            .handle(DaemonRequest::InstallWordpress {
                site_id: id,
                install: install(false),
            })
            .await;

        assert_eq!(reply, DaemonResponse::Done, "{reply:?}");
        let calls = runner.calls();
        let wp: Vec<&String> = calls
            .iter()
            .filter(|call| call.starts_with("runuser -u site_1 -- /usr/bin/php8.4"))
            .collect();
        assert!(wp.iter().any(|call| call.contains("core download")));
        assert!(wp.iter().any(|call| call.contains("config create")));
        assert!(wp.iter().any(|call| call.contains("core install")));
        assert!(wp.iter().all(|call| call.contains("wp-cli.phar")));
        // Neither password is an argument of any command.
        assert!(calls.iter().all(|call| !call.contains(ADMIN_PASSWORD)));
        let inputs = runner.inputs();
        assert!(inputs.iter().any(|input| input.trim() == ADMIN_PASSWORD));
        assert!(
            db::wordpress::installed(&dispatcher.pool, id)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn a_new_install_gets_a_real_cron_task() {
        let (_dir, dispatcher, id) = ready(MockRunner::failing("core is-installed")).await;
        let runner = dispatcher.runner.clone();
        dispatcher
            .handle(DaemonRequest::InstallWordpress {
                site_id: id,
                install: install(false),
            })
            .await;
        let tasks = cron::list(&dispatcher.pool, id).await.unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].task.target(), "wp-cron.php");
        assert!(
            runner
                .calls()
                .iter()
                .any(|call| call.contains("config set DISABLE_WP_CRON true"))
        );
    }

    #[tokio::test]
    async fn the_sign_in_file_is_written_by_the_site_user_and_only_after_an_install() {
        let (_dir, dispatcher, id) = ready(MockRunner::failing("core is-installed")).await;
        let login = || DaemonRequest::WordpressLogin { site_id: id };
        let early = dispatcher.handle(login()).await;
        assert_eq!(message(&early), "there is no WordPress to sign in to");

        store::mark_installed(&dispatcher.pool, id).await.unwrap();
        let runner = dispatcher.runner.clone();
        let DaemonResponse::WordpressLogin { file } = dispatcher.handle(login()).await else {
            panic!("no sign-in");
        };
        assert!(file.starts_with("acpalius-login-") && file.len() == 15 + 64 + 4);
        let write = runner
            .calls()
            .into_iter()
            .find(|call| call.contains("-- tee "))
            .unwrap();
        assert!(write.starts_with("runuser -u site_1 -- ") && write.ends_with(&file));
        let code = runner.inputs().pop().unwrap();
        assert!(code.contains("unlink(__FILE__)") && !code.contains("{expires}"));
    }

    #[tokio::test]
    async fn an_update_saves_the_database_before_it_touches_anything() {
        let (_dir, dispatcher, id) = ready(MockRunner::default()).await;
        let update = || DaemonRequest::WordpressUpdate { site_id: id };
        let early = dispatcher.handle(update()).await;
        assert!(message(&early).contains("no WordPress"), "{early:?}");
        store::mark_installed(&dispatcher.pool, id)
            .await
            .expect("installed");
        assert!(matches!(
            dispatcher.handle(update()).await,
            DaemonResponse::Done
        ));
        let calls = dispatcher.runner.calls();
        let at = |part: &str| calls.iter().position(|call| call.contains(part));
        assert!(at("db export") < at("core update"));
        assert!(at("plugin update --all").is_some());
    }

    #[test]
    fn only_nothing_to_update_is_forgiven() {
        assert!(super::nothing_newer(
            "Warning: twentytwentyfive: version higher than expected.\nError: No themes updated.\n"
        ));
        assert!(!super::nothing_newer(
            "Error: No themes updated.\nError: disk full"
        ));
        assert!(!super::nothing_newer("Warning: akismet: download failed."));
        assert!(!super::nothing_newer(""));
    }

    #[tokio::test]
    async fn a_network_uses_the_multisite_installer() {
        let (_dir, dispatcher, id) = ready(MockRunner::failing("core is-installed")).await;
        let runner = dispatcher.runner.clone();
        dispatcher
            .handle(DaemonRequest::InstallWordpress {
                site_id: id,
                install: install(true),
            })
            .await;
        assert!(
            runner
                .calls()
                .iter()
                .any(|call| call.contains("core multisite-install"))
        );
    }

    #[tokio::test]
    async fn a_failed_step_is_named_and_nothing_is_marked_installed() {
        let (_dir, dispatcher, id) = ready(MockRunner::failing(" core ")).await;
        let reply = dispatcher
            .handle(DaemonRequest::InstallWordpress {
                site_id: id,
                install: install(false),
            })
            .await;
        assert_eq!(message(&reply), "WP-CLI failed at: core download");
        assert!(
            !db::wordpress::installed(&dispatcher.pool, id)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn it_is_done_once_and_only_on_a_wordpress_site() {
        let (_dir, dispatcher, id) = ready(MockRunner::failing("core is-installed")).await;
        let request = || DaemonRequest::InstallWordpress {
            site_id: id,
            install: install(false),
        };
        assert_eq!(dispatcher.handle(request()).await, DaemonResponse::Done);
        let again = dispatcher.handle(request()).await;
        assert_eq!(message(&again), "WordPress is already installed");

        sqlx::query("UPDATE sites SET kind = 'static'")
            .execute(&dispatcher.pool)
            .await
            .unwrap();
        let other = dispatcher.handle(request()).await;
        assert_eq!(message(&other), "this site cannot get WordPress now");
    }

    #[tokio::test]
    async fn without_wp_cli_the_person_is_told_to_run_the_installer() {
        let (_dir, dispatcher, id) = ready(MockRunner::failing("core is-installed")).await;
        std::fs::remove_file(&dispatcher.layout.wp_cli).unwrap();
        let reply = dispatcher
            .handle(DaemonRequest::InstallWordpress {
                site_id: id,
                install: install(false),
            })
            .await;
        assert!(
            message(&reply).contains("run the installer again"),
            "{reply:?}"
        );
    }
}
