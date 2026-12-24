//! The application store: Joomla, Drupal, Laravel and Symfony on an empty PHP
//! site, each ready to use with no installation wizard left open.
//!
//! Everything that touches the site's folders runs as the site's user. Nothing
//! runs through a shell, and passwords arrive on standard input or in a file
//! written from it, never as an argument. Release archives and Composer are
//! pinned by SHA-256.

use std::time::Duration;

use acpalius_core::apps::{App, AppInstall, MIN_PASSWORD};
use acpalius_core::auth::random_token;
use acpalius_core::db::{self, apps as store, config, wordpress as wordpress_store};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::{Site, SiteKind, SiteStatus};
use acpalius_core::php::WebRoot;
use acpalius_core::validation::SiteId;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

const JOOMLA_URL: &str = "https://github.com/joomla/joomla-cms/releases/download/6.2.2/Joomla_6.2.2-Stable-Full_Package.tar.gz";
const JOOMLA_SHA256: &str = "b8987dfdef77427af23f5133670d847411f922fceefac24154a191905fb32283";
/// The frameworks and Drupal come from Packagist, held to one major version.
const DRUPAL_PACKAGE: &str = "drupal/recommended-project:^11";
const DRUSH_PACKAGE: &str = "drush/drush:^13";
const LARAVEL_PACKAGE: &str = "laravel/laravel:^13.0";
const SYMFONY_PACKAGE: &str = "symfony/skeleton:7.4.*";
const SYMFONY_HOME: &str = include_str!("../../../../templates/apps/symfony_home.php");
/// Reads the new password from standard input, so it is never an argument.
const DRUPAL_PASSWORD: &str = "$user = \\Drupal\\user\\Entity\\User::load(1); \
     $user->setPassword(rtrim(fgets(STDIN), \"\\n\")); $user->save();";
const DATABASE_SUFFIX: &str = "app";
/// The limit of one installer command; the web page waits a little longer.
const STEP_TIMEOUT: Duration = Duration::from_secs(4 * 60);

/// One installation at a time: they share a staging folder per site, and two of
/// them would fill a small server's memory.
static INSTALLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

type Failure = (ErrorCode, String);

fn refuse<T>(code: ErrorCode, message: &str) -> Result<T, Failure> {
    Err((code, message.to_owned()))
}

/// The paths of one installation.
struct Paths {
    project: String,
    /// Where the application is assembled before it is copied into the site.
    staging: String,
    files: String,
    php: String,
}

/// What the PHP of the site must have loaded.
fn extensions(app: App) -> &'static [&'static str] {
    match app {
        App::Joomla => &["mbstring", "mysqli", "simplexml", "zip"],
        App::Drupal => &["dom", "gd", "mbstring", "pdo_mysql", "simplexml"],
        App::Laravel => &["dom", "mbstring", "pdo_mysql"],
        App::Symfony => &["mbstring", "simplexml"],
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn install_app(&self, id: SiteId, install: AppInstall) -> Outcome {
        let _only = INSTALLING.lock().await;
        let app = install.app;
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|e| internal("site lookup")(&e))?;
        if site.kind != SiteKind::Php || site.status != SiteStatus::Active {
            return refuse(ErrorCode::Conflict, "applications go on an active PHP site");
        }
        if !App::runs_on(site.php_version) {
            return refuse(
                ErrorCode::Unsupported,
                "the application needs PHP 8.3 or newer",
            );
        }
        if app.has_login() && install.password.expose().chars().count() < MIN_PASSWORD {
            return refuse(ErrorCode::Rejected, "the password is too short");
        }
        if app != App::Joomla && !self.layout.composer.is_file() {
            return refuse(
                ErrorCode::Unsupported,
                "Composer is not installed: run the installer again",
            );
        }
        if app.has_database() && !self.layout.root.join("usr/sbin/mariadbd").is_file() {
            return refuse(ErrorCode::Unsupported, "MariaDB is not installed");
        }
        let taken = store::installed(&self.pool, id)
            .await
            .map_err(|e| internal("application state")(&e))?
            .is_some()
            || wordpress_store::installed(&self.pool, id)
                .await
                .map_err(|e| internal("application state")(&e))?;
        if taken {
            return refuse(ErrorCode::Conflict, "the site already has an application");
        }

        let paths = Paths {
            project: self.layout.site_project_dir(&site.site_user, &site.domain),
            staging: format!("{}/tmp/acpalius-app", self.layout.site_dir(&site.site_user)),
            files: format!(
                "{}/tmp/acpalius-app/site",
                self.layout.site_dir(&site.site_user)
            ),
            php: format!("/usr/bin/php{}", site.php_version.as_str()),
        };
        self.php_ready(&site, &paths, app).await?;
        let welcome = self.empty_project(&site, &paths).await?;
        let database = if app.has_database() {
            let _gate = self.gate.lock().await;
            Some(self.site_database(&site, DATABASE_SUFFIX).await?)
        } else {
            None
        };

        let built = self.assemble(&site, &paths, app).await;
        // These have a web installer that anyone could run until the command
        // line one has: the site answers 503 meanwhile.
        let held = matches!(app, App::Joomla | App::Drupal);
        if held && built.is_ok() {
            let _gate = self.gate.lock().await;
            let mut closed = site.clone();
            closed.status = SiteStatus::Suspended;
            self.reapply(&closed)
                .await
                .map_err(|failure| failure.public())?;
        }
        let installed = match built {
            Ok(()) => {
                self.place(&site, &paths, &welcome, &install, database.as_ref())
                    .await
            }
            Err(failure) => Err(failure),
        };
        // A failed install has taken its files out again: the site opens.
        if held && installed.is_err() {
            let _gate = self.gate.lock().await;
            if let Ok(site) = db::get_site(&self.pool, id).await
                && let Err(error) = self.reapply(&site).await
            {
                tracing::error!(site_id = %id, %error, "the site stays closed");
            }
        }
        if let Err(error) = self
            .as_user(&site, &["rm", "-rf", &paths.staging], None)
            .await
        {
            tracing::warn!(site_id = %id, reason = %error.1, "the staging folder stays");
        }
        installed?;

        let _gate = self.gate.lock().await;
        let root = WebRoot::parse(app.web_root()).map_err(|e| internal("web root")(&e))?;
        config::set_web_root(&self.pool, id, &root)
            .await
            .map_err(|e| internal("web root")(&e))?;
        store::mark_installed(&self.pool, id, app)
            .await
            .map_err(|e| internal("application state")(&e))?;
        // Read again: the framework, and with it the vhost, has changed.
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|e| internal("site lookup")(&e))?;
        self.reapply(&site)
            .await
            .map_err(|failure| failure.public())?;
        tracing::info!(site_id = %id, app = app.name(), "application installed");
        Ok(DaemonResponse::Done)
    }

    /// One command as the site's user. A failure names the program and what it
    /// was doing; what it printed goes to the log, not to the page.
    async fn as_user(
        &self,
        site: &Site,
        command: &[&str],
        input: Option<&str>,
    ) -> Result<String, Failure> {
        let mut args = vec!["-u", site.site_user.as_str(), "--"];
        args.extend_from_slice(command);
        let result = match input {
            Some(input) => {
                self.runner
                    .run_input_within("runuser", &args, input, STEP_TIMEOUT)
                    .await
            }
            None => {
                self.runner
                    .run_with("runuser", &args, &[], STEP_TIMEOUT)
                    .await
            }
        };
        let program = command.first().copied().unwrap_or_default();
        match result {
            Ok(output) if output.success => Ok(output.stdout),
            Ok(output) => {
                tracing::warn!(program, stderr = %output.stderr, "application step failed");
                Err((
                    ErrorCode::Rejected,
                    format!("the installation failed at: {program}"),
                ))
            }
            Err(error) => Err(internal("application installer")(&error)),
        }
    }

    async fn php_ready(&self, site: &Site, paths: &Paths, app: App) -> Result<(), Failure> {
        let listing = self.as_user(site, &[&paths.php, "-m"], None).await?;
        let loaded: Vec<String> = listing
            .lines()
            .map(|line| line.trim().to_ascii_lowercase())
            .collect();
        let missing: Vec<&str> = extensions(app)
            .iter()
            .copied()
            .filter(|wanted| !loaded.iter().any(|name| name == wanted))
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err((
                ErrorCode::Unsupported,
                format!("PHP extensions are missing: {}", missing.join(", ")),
            ))
        }
    }

    /// Only a site with nothing but the panel's welcome page takes an
    /// application. Returns that page's path, to remove it.
    async fn empty_project(&self, site: &Site, paths: &Paths) -> Result<Vec<String>, Failure> {
        let found = self
            .as_user(
                site,
                &["find", &paths.project, "-mindepth", "1", "!", "-type", "d"],
                None,
            )
            .await?;
        let files: Vec<String> = found.lines().map(str::to_owned).collect();
        let own = [
            format!("{}/index.php", paths.project),
            format!("{}/public/index.php", paths.project),
        ];
        let title = format!("<title>{} · ACpalius</title>", site.domain);
        for file in &files {
            let welcome = own.contains(file)
                && self
                    .as_user(site, &["grep", "-qF", &title, file], None)
                    .await
                    .is_ok();
            if !welcome {
                return refuse(
                    ErrorCode::Conflict,
                    "the site has files: an application goes on an empty site",
                );
            }
        }
        Ok(files)
    }

    /// Puts the application's files together in the staging folder, leaving the
    /// site as it is.
    async fn assemble(&self, site: &Site, paths: &Paths, app: App) -> Result<(), Failure> {
        self.as_user(site, &["rm", "-rf", &paths.staging], None)
            .await?;
        self.as_user(site, &["install", "-d", "-m", "0750", &paths.staging], None)
            .await?;
        match app {
            App::Joomla => {
                let archive = format!("{}/joomla.tar.gz", paths.staging);
                self.as_user(
                    site,
                    &[
                        "curl", "-fsSL", "--proto", "=https", "-o", &archive, JOOMLA_URL,
                    ],
                    None,
                )
                .await?;
                self.as_user(
                    site,
                    &["sha256sum", "-c", "--quiet", "-"],
                    Some(&format!("{JOOMLA_SHA256}  {archive}\n")),
                )
                .await?;
                self.as_user(site, &["install", "-d", "-m", "0750", &paths.files], None)
                    .await?;
                self.as_user(site, &["tar", "-xzf", &archive, "-C", &paths.files], None)
                    .await?;
            }
            App::Drupal => {
                self.composer(
                    site,
                    paths,
                    &["create-project", DRUPAL_PACKAGE, &paths.files, "--no-dev"],
                )
                .await?;
                let dir = format!("--working-dir={}", paths.files);
                self.composer(
                    site,
                    paths,
                    &["require", DRUSH_PACKAGE, &dir, "--update-no-dev"],
                )
                .await?;
            }
            App::Laravel | App::Symfony => {
                let package = if app == App::Laravel {
                    LARAVEL_PACKAGE
                } else {
                    SYMFONY_PACKAGE
                };
                self.composer(
                    site,
                    paths,
                    &["create-project", package, &paths.files, "--no-dev"],
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn composer(&self, site: &Site, paths: &Paths, args: &[&str]) -> Result<(), Failure> {
        // The site's home belongs to root, so Composer's own files go to the
        // staging folder.
        let home = format!("COMPOSER_HOME={}/composer", paths.staging);
        let phar = self.layout.composer.display().to_string();
        let mut command = vec![
            "env",
            &home,
            &paths.php,
            "-d",
            "memory_limit=1G",
            &phar,
            "--no-interaction",
            "--no-progress",
        ];
        command.extend_from_slice(args);
        self.as_user(site, &command, None).await.map(drop)
    }

    /// Copies the files into the site and configures them. When that fails, what
    /// was copied is taken out again.
    async fn place(
        &self,
        site: &Site,
        paths: &Paths,
        welcome: &[String],
        install: &AppInstall,
        database: Option<&(String, String)>,
    ) -> Result<(), Failure> {
        let listing = self
            .as_user(
                site,
                &[
                    "find",
                    &paths.files,
                    "-mindepth",
                    "1",
                    "-maxdepth",
                    "1",
                    "-printf",
                    "%f\n",
                ],
                None,
            )
            .await?;
        for file in welcome {
            self.as_user(site, &["rm", "-f", file], None).await?;
        }
        let from = format!("{}/.", paths.files);
        let into = format!("{}/", paths.project);
        // Not `cp -a`: new files take the folder's default ACL, which is how the
        // web server may read them.
        let result = match self.as_user(site, &["cp", "-R", &from, &into], None).await {
            Ok(_) => self.configure(site, paths, install, database).await,
            Err(failure) => Err(failure),
        };
        if result.is_err() {
            for name in listing.lines().filter(|name| !name.is_empty()) {
                let target = format!("{}/{name}", paths.project);
                if let Err(error) = self.as_user(site, &["rm", "-rf", &target], None).await {
                    tracing::warn!(reason = %error.1, "a copied file stays in the site");
                }
            }
        }
        result
    }

    /// Writes a file that only the site's user may read.
    async fn write_private(&self, site: &Site, path: &str, text: &str) -> Result<(), Failure> {
        self.as_user(site, &["install", "-m", "0600", "/dev/null", path], None)
            .await?;
        self.as_user(site, &["tee", path], Some(text))
            .await
            .map(drop)
    }

    async fn configure(
        &self,
        site: &Site,
        paths: &Paths,
        install: &AppInstall,
        database: Option<&(String, String)>,
    ) -> Result<(), Failure> {
        let project = &paths.project;
        let (name, password) = database.cloned().unwrap_or_default();
        let secret = || random_token().map_err(|e| internal("secret")(&e));
        match install.app {
            App::Joomla => {
                let cli = format!("{project}/installation/joomla.php");
                let prefix: String = secret()?.chars().filter(char::is_ascii_hexdigit).collect();
                let prefix = format!(
                    "--db-prefix=j{}_",
                    prefix.chars().take(5).collect::<String>()
                );
                let site_name = format!("--site-name={}", install.title.as_str());
                let full_name = format!("--admin-user={}", install.admin_user.as_str());
                let login = format!("--admin-username={}", install.admin_user.as_str());
                let email = format!("--admin-email={}", install.admin_email.as_str());
                let db_user = format!("--db-user={name}");
                let db_name = format!("--db-name={name}");
                // The two passwords are left out, so the installer asks for
                // them on standard input: the administrator's first.
                self.as_user(
                    site,
                    &[
                        &paths.php,
                        &cli,
                        "install",
                        &site_name,
                        &full_name,
                        &login,
                        &email,
                        "--db-type=mysqli",
                        "--db-host=localhost",
                        &db_user,
                        &db_name,
                        &prefix,
                        "--db-encryption=0",
                        "--public-folder=",
                    ],
                    Some(&format!("{}\n{password}\n", install.password.expose())),
                )
                .await?;
                // It would otherwise stay on the public site.
                let installer = format!("{project}/installation");
                self.as_user(site, &["rm", "-rf", &installer], None).await?;
            }
            App::Drupal => {
                let settings = format!("{project}/web/sites/default/settings.php");
                let salt = secret()?;
                let host = site.domain.as_str().replace('.', "\\\\.");
                let text = format!(
                    "<?php\n\
                     $databases['default']['default'] = [\n\
                     \x20 'driver' => 'mysql',\n\
                     \x20 'database' => '{name}',\n\
                     \x20 'username' => '{name}',\n\
                     \x20 'password' => '{}',\n\
                     \x20 'host' => 'localhost',\n\
                     ];\n\
                     $settings['hash_salt'] = '{salt}';\n\
                     $settings['config_sync_directory'] = '../config/sync';\n\
                     $settings['file_private_path'] = '../private';\n\
                     $settings['trusted_host_patterns'] = ['^{host}$', '^www\\\\.{host}$'];\n",
                    php_quoted(&password)
                );
                self.write_private(site, &settings, &text).await?;
                let drush = format!("{project}/vendor/bin/drush.php");
                let root = format!("--root={project}/web");
                let site_name = format!("--site-name={}", install.title.as_str());
                let login = format!("--account-name={}", install.admin_user.as_str());
                let email = format!("--account-mail={}", install.admin_email.as_str());
                self.as_user(
                    site,
                    &[
                        &paths.php,
                        &drush,
                        &root,
                        "site:install",
                        "standard",
                        "--yes",
                        &site_name,
                        &login,
                        &email,
                    ],
                    None,
                )
                .await?;
                self.as_user(
                    site,
                    &[&paths.php, &drush, &root, "php:eval", DRUPAL_PASSWORD],
                    Some(&format!("{}\n", install.password.expose())),
                )
                .await?;
            }
            App::Laravel => {
                let env = format!("{project}/.env");
                let text = format!(
                    "APP_NAME=Laravel\nAPP_ENV=production\nAPP_KEY=\nAPP_DEBUG=false\n\
                     APP_URL=http://{}\n\n\
                     DB_CONNECTION=mariadb\nDB_HOST=localhost\nDB_DATABASE={name}\n\
                     DB_USERNAME={name}\nDB_PASSWORD={password}\n\n\
                     SESSION_DRIVER=database\nCACHE_STORE=database\nQUEUE_CONNECTION=database\n",
                    site.domain
                );
                self.write_private(site, &env, &text).await?;
                let artisan = format!("{project}/artisan");
                for step in [
                    &["key:generate", "--force"][..],
                    // The database was made for this application alone.
                    &["migrate:fresh", "--force"],
                    &["storage:link", "--force"],
                ] {
                    let mut command = vec![paths.php.as_str(), artisan.as_str()];
                    command.extend_from_slice(step);
                    self.as_user(site, &command, None).await?;
                }
            }
            App::Symfony => {
                let env = format!("{project}/.env.local");
                let text = format!("APP_ENV=prod\nAPP_SECRET={}\n", secret()?);
                self.write_private(site, &env, &text).await?;
                // Without a page of its own a new project answers 404.
                let home = format!("{project}/src/Controller/HomeController.php");
                self.as_user(site, &["tee", &home], Some(SYMFONY_HOME))
                    .await?;
                let console = format!("{project}/bin/console");
                self.as_user(site, &[&paths.php, &console, "cache:clear"], None)
                    .await?;
            }
        }
        Ok(())
    }
}

/// `text` as the inside of a single-quoted PHP string.
fn php_quoted(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests;
