//! The Linux account and directory tree of a site.
//!
//! `<sites_root>/site_<id>` is owned by root, as `ChrootDirectory` requires, so
//! the site user cannot rename or replace its direct children. Anything deeper
//! is controlled by the user, who could plant symlinks there; root therefore
//! never touches it, and those commands run as the site user.

use std::fs;
use std::io;
use std::path::Path;

use acpalius_core::models::{Framework, Site};
use acpalius_core::validation::SiteId;

use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::ApplyError;

const NOLOGIN: &str = "/usr/sbin/nologin";
/// The first page of a new site. `__DOMAIN__` is a validated domain name.
const WELCOME: &str = include_str!("../../../../templates/site/welcome.php");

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
    user: &str,
    command: &[&str],
) -> Result<(), ApplyError> {
    let mut args = vec!["-u", user, "--"];
    args.extend_from_slice(command);
    run(runner, "runuser", &args).await
}

/// Creates or repairs the account and directories. Safe to repeat.
pub(crate) async fn ensure<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    site: &Site,
) -> Result<(), ApplyError> {
    let user = site.id.user_name();
    let root = layout.site_dir(site.id);
    let path = |name: &str| format!("{root}/{name}");

    if runner.run("id", &["-u", &user]).await?.success {
        run(runner, "usermod", &["--shell", NOLOGIN, &user]).await?;
    } else {
        run(
            runner,
            "useradd",
            &[
                "--system",
                "--user-group",
                "--no-create-home",
                "--home-dir",
                &root,
                "--shell",
                NOLOGIN,
                &user,
            ],
        )
        .await?;
    }

    let (releases, shared) = (path("releases"), path("shared"));
    let (logs, tmp) = (path("logs"), path("tmp"));
    run(
        runner,
        "install",
        &["-d", "-o", "root", "-g", &user, "-m", "0750", &root],
    )
    .await?;
    run(
        runner,
        "install",
        &[
            "-d", "-o", &user, "-g", &user, "-m", "0750", &releases, &shared, &logs,
        ],
    )
    .await?;
    run(
        runner,
        "install",
        &["-d", "-o", &user, "-g", &user, "-m", "0700", &tmp],
    )
    .await?;

    // OpenResty may pass through the top levels and read the released code.
    let pass = format!("u:{}:x", layout.web_user);
    let read = format!("u:{0}:rx,d:u:{0}:rx", layout.web_user);
    run(runner, "setfacl", &["-m", &pass, &root, &shared]).await?;
    run(runner, "setfacl", &["-m", &read, &releases]).await?;

    if site.framework == Framework::Laravel {
        let storage = path("shared/storage");
        let app = path("shared/storage/app");
        let public = path("shared/storage/app/public");
        run_as(
            runner,
            &user,
            &["install", "-d", "-m", "0750", &storage, &app, &public],
        )
        .await?;
        run_as(runner, &user, &["setfacl", "-m", &pass, &storage, &app]).await?;
        run_as(runner, &user, &["setfacl", "-m", &read, &public]).await?;
    }

    // A first release, so that the vhost has a document root before any deploy.
    let current = path("current");
    let owner = format!("{user}:{user}");
    // `disable_symlinks` compares the owner of this link with that of the
    // release it leads to. The link stays put: its directory is root's.
    let chown = ["-h", &owner, &current];
    match fs::symlink_metadata(&current) {
        Ok(_) => return run(runner, "chown", &chown).await,
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        Err(_) => {}
    }
    // The folder the first vhost serves.
    let web = match site.framework {
        Framework::Generic => path("releases/initial/htdocs"),
        Framework::Laravel | Framework::Symfony => path("releases/initial/public"),
    };
    let initial = path("releases/initial");
    run_as(
        runner,
        &user,
        &["install", "-d", "-m", "0750", &initial, &web],
    )
    .await?;
    // A welcome page, written by the site user like every file of the site.
    let index = format!("{web}/index.php");
    let page = WELCOME.replace("__DOMAIN__", site.domain.as_str());
    let output = runner
        .run_input("runuser", &["-u", &user, "--", "tee", &index], &page)
        .await?;
    if !output.success {
        return Err(ApplyError::CommandFailed {
            tool: "tee".into(),
            output: output.stderr,
        });
    }
    run(runner, "ln", &["-s", "-n", "releases/initial", &current]).await?;
    run(runner, "chown", &chown).await
}

/// Deletes the directories and the account. What the site user owns is deleted
/// by that user; root only removes the then empty directories below the
/// root-owned site directory.
pub(crate) async fn remove<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    id: SiteId,
) -> Result<(), ApplyError> {
    let user = id.user_name();
    let root = layout.site_dir(id);
    let exists = runner.run("id", &["-u", &user]).await?.success;
    if exists {
        // Exits non-zero when there is nothing left to kill.
        runner.run("pkill", &["-KILL", "-u", &user]).await?;
    }

    let directories = ["releases", "shared", "logs", "tmp"].map(|name| format!("{root}/{name}"));
    for directory in &directories {
        let is_directory = fs::symlink_metadata(directory).is_ok_and(|meta| meta.is_dir());
        if exists && is_directory {
            // Best effort: restores access to directories the user locked.
            runner
                .run(
                    "runuser",
                    &["-u", &user, "--", "chmod", "-R", "u+rwX", directory],
                )
                .await?;
            run_as(
                runner,
                &user,
                &["find", directory, "-mindepth", "1", "-delete"],
            )
            .await?;
        }
    }

    gone(fs::remove_file(format!("{root}/current")))?;
    for directory in &directories {
        gone(fs::remove_dir(directory))?;
    }
    gone(fs::remove_dir(Path::new(&root)))?;

    if exists {
        run(runner, "userdel", &[&user]).await?;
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
