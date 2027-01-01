//! The Linux account and directory tree of a site.
//!
//! `/home/{site_user}` is owned by root:root (0755) as `ChrootDirectory`
//! requires. The site user owns everything below it.
//!
//! Layout:
//!   /home/{user}/          root:root  0755  (chroot anchor)
//!   /home/{user}/htdocs/   user:user  0750
//!   /home/{user}/htdocs/{domain}/  user:user  0750  (project root)
//!   /home/{user}/tmp/      user:user  0750  (PHP upload_tmp_dir)
//!   /home/{user}/logs/     user:user  0750  (PHP logs)

use std::fs;
use std::io;
use std::path::Path;

use acpalius_core::models::{Framework, Site, SiteKind};
use acpalius_core::validation::{SiteId, SiteUser};
use sqlx::sqlite::SqlitePool;

use super::ids;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::ApplyError;

const NOLOGIN: &str = "/usr/sbin/nologin";
/// Where sites lived before they moved to `/home`.
const OLD_SITES_ROOT: &str = "/srv/sites";
/// The first page of a new site. `__DOMAIN__` is a validated domain name.
const WELCOME: &str = include_str!("../../../../templates/site/welcome.html");
/// The logo on it, a small picture inlined so the page needs nothing else.
const WELCOME_LOGO: &str = include_str!("../../../../templates/site/welcome-logo.b64");

/// The first page of a site and the file it goes to; a reverse proxy has none.
fn welcome_page(site: &Site, domain: &str) -> Option<(&'static str, String)> {
    let (file, stack) = match site.kind {
        SiteKind::Proxy(_) => return None,
        SiteKind::Static => ("index.html", "OpenResty".to_owned()),
        SiteKind::Php | SiteKind::Wordpress => (
            "index.php",
            "<?= 'PHP ' . PHP_MAJOR_VERSION . '.' . PHP_MINOR_VERSION ?>".to_owned(),
        ),
    };
    let page = WELCOME
        .replace("__DOMAIN__", domain)
        .replace("__LOGO__", WELCOME_LOGO.trim())
        .replace("__STACK__", &stack);
    Some((file, page))
}

async fn run<R: CommandRunner>(runner: &R, program: &str, args: &[&str]) -> Result<(), ApplyError> {
    let output = runner.run(program, args).await?;
    if output.success {
        Ok(())
    } else {
        Err(ApplyError::CommandFailed {
            tool: program.to_owned(),
            output: output.stderr,
        })
    }
}

async fn run_as<R: CommandRunner>(
    runner: &R,
    user: &SiteUser,
    command: &[&str],
) -> Result<(), ApplyError> {
    let mut args = vec!["-u", user.as_str(), "--"];
    args.extend_from_slice(command);
    run(runner, "runuser", &args).await
}

/// What `/etc/passwd` says about a name.
struct Account {
    comment: String,
    home: String,
    shell: String,
}

impl Account {
    /// Created by ACpalius as the site account that lives in `home`.
    fn is_managed(&self, home: &str) -> bool {
        self.comment == SiteUser::ACCOUNT_COMMENT && self.home == home && self.shell == NOLOGIN
    }
}

async fn lookup<R: CommandRunner>(runner: &R, user: &str) -> Result<Option<Account>, ApplyError> {
    let output = runner.run("getent", &["passwd", user]).await?;
    let fields: Vec<&str> = output.stdout.trim_end().split(':').collect();
    match fields[..] {
        [name, _, _, _, comment, home, shell] if output.success && name == user => {
            Ok(Some(Account {
                comment: comment.to_owned(),
                home: home.to_owned(),
                shell: shell.to_owned(),
            }))
        }
        // `getent` says nothing about a name it does not know.
        _ if output.stderr.is_empty() => Ok(None),
        _ => Err(ApplyError::CommandFailed {
            tool: "getent".into(),
            output: output.stderr,
        }),
    }
}

/// A home that is there and is not root's: not left over by ACpalius.
fn belongs_to_someone(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(path).is_ok_and(|meta| meta.uid() != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Creates or repairs the account and directories. Safe to repeat.
pub(crate) async fn ensure<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    pool: &SqlitePool,
    site: &Site,
) -> Result<(), ApplyError> {
    let user = &site.site_user;
    let user_name = user.as_str();
    let domain = site.domain.as_str();
    let root = layout.site_dir(user);
    let htdocs = format!("{root}/htdocs");
    let project = format!("{htdocs}/{domain}");
    let tmp = format!("{root}/tmp");
    let logs = format!("{root}/logs");

    match lookup(runner, user_name).await? {
        Some(account) if account.is_managed(&root) => {}
        Some(_) => {
            return Err(ApplyError::CommandFailed {
                tool: "getent".into(),
                output: format!(
                    "the account {user_name} exists and is not a site account of ACpalius"
                ),
            });
        }
        None if belongs_to_someone(Path::new(&root)) => {
            return Err(ApplyError::CommandFailed {
                tool: "useradd".into(),
                output: format!("{root} already belongs to somebody else"),
            });
        }
        None => {
            // Never a number that was used before: see `ids`.
            let id = ids::reserve(runner, layout, pool).await?.to_string();
            run(runner, "groupadd", &["--gid", &id, user_name]).await?;
            let added = run(
                runner,
                "useradd",
                &[
                    "--system",
                    "--no-user-group",
                    "--uid",
                    &id,
                    "--gid",
                    &id,
                    "--no-create-home",
                    "--home-dir",
                    &root,
                    "--shell",
                    NOLOGIN,
                    "--comment",
                    SiteUser::ACCOUNT_COMMENT,
                    user_name,
                ],
            )
            .await;
            if added.is_err() {
                // Left behind, the group would block the next attempt.
                if let Err(error) = run(runner, "groupdel", &[user_name]).await {
                    tracing::warn!(%error, "the group of a failed account stays");
                }
            }
            added?;
        }
    }

    // Chroot anchor: root:root 0755 (OpenSSH ChrootDirectory requirement).
    run(
        runner,
        "install",
        &["-d", "-o", "root", "-g", "root", "-m", "0755", &root],
    )
    .await?;

    // Root creates only direct children of the root-owned chroot anchor.
    run(
        runner,
        "install",
        &[
            "-d", "-o", user_name, "-g", user_name, "-m", "0750", &htdocs, &tmp, &logs,
        ],
    )
    .await?;
    // The site user creates and owns its project directory.
    run_as(runner, user, &["install", "-d", "-m", "0750", &project]).await?;

    // OpenResty may traverse htdocs and read project files.
    let pass = format!("u:{}:x", layout.web_user);
    let read = format!("u:{0}:rx,d:u:{0}:rx", layout.web_user);
    run_as(runner, user, &["setfacl", "-m", &pass, &htdocs]).await?;
    run_as(runner, user, &["setfacl", "-m", &read, &project]).await?;

    // Looked at before anything is put in: only an empty project gets a
    // welcome page, so none comes back into a site somebody has filled.
    let listing = [
        "-u",
        user_name,
        "--",
        "find",
        &project,
        "-mindepth",
        "1",
        "-print",
        "-quit",
    ];
    let found = runner.run("runuser", &listing).await?;
    let fresh = found.success && found.stdout.is_empty();

    if site.framework == Framework::Laravel {
        let storage = format!("{project}/storage");
        let app = format!("{project}/storage/app");
        let public = format!("{project}/storage/app/public");
        run_as(
            runner,
            user,
            &["install", "-d", "-m", "0750", &storage, &app, &public],
        )
        .await?;
        run_as(runner, user, &["setfacl", "-m", &pass, &storage, &app]).await?;
        run_as(runner, user, &["setfacl", "-m", &read, &public]).await?;
    }

    if fresh {
        // The folder the first vhost serves.
        let web = match site.framework {
            Framework::Generic | Framework::Whmcs | Framework::Opencart => project.clone(),
            Framework::Laravel | Framework::Symfony | Framework::Cpalius => {
                format!("{project}/public")
            }
        };
        run_as(runner, user, &["install", "-d", "-m", "0750", &web]).await?;
        // A welcome page, written by the site user like every file of the site.
        if let Some((file, page)) = welcome_page(site, domain) {
            let index = format!("{web}/{file}");
            let output = runner
                .run_input("runuser", &["-u", user_name, "--", "tee", &index], &page)
                .await?;
            if !output.success {
                return Err(ApplyError::CommandFailed {
                    tool: "tee".into(),
                    output: output.stderr,
                });
            }
        }
    }
    Ok(())
}

/// Deletes the directories and the account. Safe to repeat after a failure.
/// An account that is not a site account of ACpalius is left entirely alone, so
/// that deleting a site which failed on somebody's name harms nobody.
pub(crate) async fn remove<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    id: SiteId,
    site_user: &SiteUser,
) -> Result<(), ApplyError> {
    let user = site_user.as_str();
    let root = layout.site_dir(site_user);
    let exists = match lookup(runner, user).await? {
        Some(account) if account.is_managed(&root) => true,
        // Made before sites moved to `/home`: the account goes, the files stay
        // where they are for the administrator to look at.
        Some(account)
            if user == id.file_stem() && account.home == format!("{OLD_SITES_ROOT}/{user}") =>
        {
            runner.run("pkill", &["-KILL", "-u", user]).await?;
            tracing::warn!(site_id = %id, directory = account.home, "old site files are kept");
            return run(runner, "userdel", &[user]).await;
        }
        Some(_) => {
            tracing::warn!(site_id = %id, user, "not a site account; it is left alone");
            return Ok(());
        }
        None if belongs_to_someone(Path::new(&root)) => return Ok(()),
        None => false,
    };
    if exists {
        runner.run("pkill", &["-KILL", "-u", user]).await?;
    }

    let directories = ["htdocs", "tmp", "logs"].map(|name| format!("{root}/{name}"));
    for directory in &directories {
        let is_directory = fs::symlink_metadata(directory).is_ok_and(|meta| meta.is_dir());
        if exists && is_directory {
            runner
                .run(
                    "runuser",
                    &["-u", user, "--", "chmod", "-R", "u+rwX", directory],
                )
                .await?;
            run_as(
                runner,
                site_user,
                &["find", directory, "-mindepth", "1", "-delete"],
            )
            .await?;
        }
    }

    for directory in &directories {
        gone(fs::remove_dir(directory))?;
    }
    gone(fs::remove_dir(Path::new(&root)))?;

    if exists {
        run(runner, "userdel", &[user]).await?;
    }
    Ok(())
}

fn gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;
