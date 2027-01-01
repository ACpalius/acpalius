//! Fills a new site with the files and databases of another one, for a staging
//! site or a change of domain. Files cross over in an archive that only root
//! can swap; each side reads or writes it as its own user.

use std::fs;
use std::path::Path;
use std::time::Duration;

use acpalius_core::db::{self, panel, services, wordpress as store};
use acpalius_core::dbauth::new_credential;
use acpalius_core::models::{DatabaseStatus, DbEngine, Site};
use acpalius_core::validation::{DbName, SiteId};

use super::{Dispatcher, Failure};
use crate::system::CommandRunner;
use crate::webserver::ApplyError;

const LONG: Duration = Duration::from_secs(4 * 60 * 60);

pub(super) fn refused(tool: &str, output: &str) -> Failure {
    Failure::Apply(ApplyError::CommandFailed {
        tool: tool.to_owned(),
        output: output.chars().take(2000).collect(),
    })
}

fn open_to(path: &Path, mode: u32) -> std::io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

impl<R: CommandRunner> Dispatcher<R> {
    async fn long(&self, program: &str, args: &[&str]) -> Result<(), Failure> {
        let output = self.runner.run_with(program, args, &[], LONG).await?;
        if output.success {
            Ok(())
        } else {
            Err(refused(program, &output.stderr))
        }
    }

    /// Does nothing for a site that is not a copy.
    pub(super) async fn copy_content(&self, id: SiteId) -> Result<(), Failure> {
        let Some(from) = panel::copy_source(&self.pool, id).await? else {
            return Ok(());
        };
        let from = db::get_site(&self.pool, from).await?;
        let to = db::get_site(&self.pool, id).await?;
        let work = self.layout.backup_work.join(format!("copy_{id}"));
        // Others pass through to the one file that is theirs.
        open_to(&self.layout.backup_work, 0o711)?;
        open_to(&work, 0o711)?;
        let done = self.copy_into(&from, &to, &work).await;
        if let Err(error) = fs::remove_dir_all(&work) {
            tracing::warn!(site_id = %id, %error, "the copy's work folder stays");
        }
        done?;
        panel::clear_copy(&self.pool, id).await?;
        Ok(())
    }

    async fn copy_into(&self, from: &Site, to: &Site, work: &Path) -> Result<(), Failure> {
        self.copy_files(from, to, work).await?;
        let wordpress = store::installed(&self.pool, from.id).await?;
        let project = self.layout.site_project_dir(&to.site_user, &to.domain);
        let path = format!("--path={project}");
        // Each copied database: the source's name, the copy's, its password.
        let mut copies = Vec::new();
        for source in services::list_databases(&self.pool, from.id).await? {
            if source.status != DatabaseStatus::Active {
                continue;
            }
            let prefix = format!("s{}_", from.id);
            let suffix = source.name.as_str().trim_start_matches(&prefix);
            // A name kept from another server need not make a suffix.
            let name = DbName::new(to.id, suffix)
                .or_else(|_| DbName::new(to.id, &format!("db{}", source.id)))
                .map_err(|_| refused("copy", "database name"))?;
            let credential = new_credential(source.engine())
                .map_err(|_| refused("copy", "database password"))?;
            let made = services::list_databases(&self.pool, to.id)
                .await?
                .into_iter()
                .find(|database| database.name == name);
            // One left by an earlier attempt gets the new password too.
            match made {
                Some(database) => {
                    services::set_database_verifier(
                        &self.pool,
                        to.id,
                        database.id,
                        &credential.verifier,
                    )
                    .await?;
                }
                None => {
                    services::create_database(
                        &self.pool,
                        to.id,
                        &name,
                        &name,
                        &credential.verifier,
                    )
                    .await?;
                }
            }
            self.sync_databases(to.id).await?;
            let into = services::list_databases(&self.pool, to.id)
                .await?
                .into_iter()
                .find(|database| database.name == name)
                .ok_or_else(|| refused("copy", "the new database"))?;
            self.copy_database(source.name.as_str(), &into, to.site_user.as_str(), work)
                .await?;
            copies.push((
                source.name.as_str().to_owned(),
                name.as_str().to_owned(),
                credential.password,
            ));
        }
        // WordPress is pointed at its own database; another application's
        // settings are its owner's to change.
        if wordpress {
            // Whatever its name: the copied settings still hold the source's
            // login, and the rewrite below must never reach the source.
            let used = self
                .wp_read(to, &["config", "get", "DB_NAME", &path])
                .await?;
            let used = used.trim();
            let Some((_, name, password)) = copies
                .iter()
                .find(|(source, name, _)| source == used || name == used)
            else {
                return Err(refused(
                    "copy",
                    "WordPress uses a database that was not copied",
                ));
            };
            self.wordpress_config(to, &path, name, password).await?;
            let (old, new) = (from.domain.as_str(), to.domain.as_str());
            self.wp_step(
                to,
                &[
                    "search-replace",
                    old,
                    new,
                    &path,
                    "--all-tables",
                    "--precise",
                    "--skip-columns=guid",
                ],
                None,
            )
            .await?;
            store::mark_installed(&self.pool, to.id).await?;
        }
        Ok(())
    }

    async fn wordpress_config(
        &self,
        site: &Site,
        path: &str,
        name: &str,
        password: &str,
    ) -> Result<(), Failure> {
        for key in ["DB_NAME", "DB_USER"] {
            self.wp_step(site, &["config", "set", key, name, path], None)
                .await?;
        }
        self.wp_step(
            site,
            &["config", "set", "DB_PASSWORD", path, "--prompt=value"],
            Some(&format!("{password}\n")),
        )
        .await
    }

    async fn wp_step(
        &self,
        site: &Site,
        args: &[&str],
        input: Option<&str>,
    ) -> Result<(), Failure> {
        match self.wp(site, args, input).await {
            Ok(_) => Ok(()),
            Err((_, message)) => Err(refused("wp", &message)),
        }
    }

    async fn copy_files(&self, from: &Site, to: &Site, work: &Path) -> Result<(), Failure> {
        let folder = work.join("files");
        open_to(&folder, 0o750)?;
        let dir = folder.display().to_string();
        let tar = folder.join("files.tar");
        let file = tar.display().to_string();
        let (source, target) = (from.site_user.as_str(), to.site_user.as_str());
        // The source writes, the target's group will read.
        self.long("chown", &[&format!("{source}:{target}"), &dir])
            .await?;
        let project = self.layout.site_project_dir(&from.site_user, &from.domain);
        self.long(
            "runuser",
            &[
                "-u",
                source,
                "--",
                "tar",
                "--create",
                "--acls",
                "--warning=no-file-changed",
                "--file",
                &file,
                "--directory",
                &project,
                ".",
            ],
        )
        .await?;
        // Taken back first, so the source cannot swap what root touches next;
        // the mode too, which the source could have opened to everyone.
        self.long("chown", &[&format!("root:{target}"), &dir])
            .await?;
        self.long("chmod", &["0750", &dir]).await?;
        if !cfg!(test) && !fs::symlink_metadata(&tar)?.is_file() {
            return Err(refused("copy", "the archive is not a file"));
        }
        // A new file: the source may still hold the old one open for writing.
        let kept = folder.join("kept.tar").display().to_string();
        self.long("cp", &["--no-dereference", "--reflink=auto", &file, &kept])
            .await?;
        self.long("rm", &["-f", "--", &file]).await?;
        let file = kept;
        self.long("chown", &[&format!("root:{target}"), &file])
            .await?;
        self.long("chmod", &["0640", &file]).await?;

        let project = self.layout.site_project_dir(&to.site_user, &to.domain);
        self.long(
            "runuser",
            &[
                "-u",
                target,
                "--",
                "tar",
                "--extract",
                "--acls",
                "--file",
                &file,
                "--directory",
                &project,
            ],
        )
        .await
    }

    async fn copy_database(
        &self,
        from: &str,
        into: &services::Database,
        run_as: &str,
        work: &Path,
    ) -> Result<(), Failure> {
        let to = into.name.as_str();
        let engine = into.engine();
        let folder = work.join(to);
        open_to(&folder, 0o700)?;
        let dir = folder.display().to_string();
        let file = folder.join("dump.sql").display().to_string();
        match engine {
            DbEngine::Mariadb => {
                let result = format!("--result-file={file}");
                self.long(
                    "mariadb-dump",
                    &[
                        "--protocol=socket",
                        "--single-transaction",
                        "--quick",
                        "--routines",
                        "--triggers",
                        "--default-character-set=utf8mb4",
                        &result,
                        from,
                    ],
                )
                .await?;
                let read = format!("source {file}");
                self.long(
                    "mariadb",
                    &["--protocol=socket", "--batch", to, "-e", &read],
                )
                .await
            }
            DbEngine::Postgresql => {
                self.long("chown", &["postgres", &dir]).await?;
                self.long(
                    "runuser",
                    &[
                        "-u",
                        "postgres",
                        "--",
                        "pg_dump",
                        "--no-owner",
                        "--no-privileges",
                        "--file",
                        &file,
                        from,
                    ],
                )
                .await?;
                let group = format!("root:{run_as}");
                self.long("chown", &[&group, &dir]).await?;
                self.long("chmod", &["0750", &dir]).await?;
                self.long("chown", &[&group, &file]).await?;
                self.long("chmod", &["0640", &file]).await?;
                // What is loaded belongs to the copy's own role.
                crate::database::replay(&*self.runner, into, run_as, &file, LONG)
                    .await
                    .map_err(|error| refused("psql", &error.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use acpalius_core::db::{self, panel};
    use acpalius_core::models::{NewSite, RuntimeMode};
    use acpalius_core::validation::{DomainName, SiteUser};

    use crate::dispatch::tests::dispatcher_for_tests;
    use crate::testutil::MockRunner;

    #[tokio::test]
    async fn each_side_touches_the_files_as_itself_and_the_mark_is_cleared() {
        let (_dir, dispatcher, from) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let source = db::get_site(&dispatcher.pool, from).await.expect("source");
        let copy = NewSite {
            domain: DomainName::parse("staging.example.com").expect("domain"),
            site_user: SiteUser::parse("staging").expect("user"),
            framework: source.framework,
            kind: source.kind,
            php_version: source.php_version,
            runtime_mode: source.runtime_mode,
            limits: source.limits,
            redis_enabled: false,
            varnish_enabled: false,
        };
        let (to, _) = panel::create_copy(&dispatcher.pool, &copy, from)
            .await
            .expect("copy");
        dispatcher.copy_content(to).await.expect("fill");
        let calls = dispatcher.runner.calls();
        assert!(
            calls
                .iter()
                .any(|call| call.starts_with("runuser -u site_1 -- tar --create"))
        );
        assert!(
            calls
                .iter()
                .any(|call| call.starts_with("runuser -u staging -- tar --extract"))
        );
        let left = panel::copy_source(&dispatcher.pool, to)
            .await
            .expect("read");
        assert_eq!(left, None);
    }
}
