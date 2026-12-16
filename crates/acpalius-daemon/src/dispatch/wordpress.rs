//! WordPress, installed with WP-CLI as the site's own user.
//!
//! The daemon makes the database and its login, then runs four WP-CLI steps:
//! download, configuration, installation. Nothing runs through a shell: every
//! value is an argument of its own, and the two passwords arrive on standard
//! input, so neither shows in the process list. Root never reads the site's
//! folders; whether WordPress is already there is asked of WP-CLI itself.

use acpalius_core::db::{self, services, wordpress as store};
use acpalius_core::dbauth::new_credential;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::{DbEngine, Site, SiteKind, SiteStatus};
use acpalius_core::validation::{DbName, SiteId};
use acpalius_core::wordpress::WpInstall;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

/// WP-CLI gives up on a download before this much memory is used.
const PHP_MEMORY: &str = "memory_limit=512M";
/// The suffix of the site's database and user: `s<id>_wp`.
const DATABASE_SUFFIX: &str = "wp";

fn refuse<T>(code: ErrorCode, message: &str) -> Result<T, (ErrorCode, String)> {
    Err((code, message.to_owned()))
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn install_wordpress(&self, id: SiteId, install: WpInstall) -> Outcome {
        let _gate = self.gate.lock().await;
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
        let (name, password) = self.wordpress_database(&site).await?;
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
        self.wp(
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
        .await?;
        store::mark_installed(&self.pool, id)
            .await
            .map_err(|e| internal("WordPress state")(&e))?;
        tracing::info!(site_id = %id, "WordPress installed");
        Ok(DaemonResponse::Done)
    }

    /// The site's WordPress database, made or given a new password, and its
    /// name and login. The password is only ever held here.
    async fn wordpress_database(
        &self,
        site: &Site,
    ) -> Result<(String, String), (ErrorCode, String)> {
        let name = DbName::new(site.id, DATABASE_SUFFIX)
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
    async fn wp(&self, site: &Site, args: &[&str], input: Option<&str>) -> Outcome {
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
            Ok(output) if output.success => Ok(DaemonResponse::Done),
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
