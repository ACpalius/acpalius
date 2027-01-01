//! Installing and removing one service unit together with its config file.

use std::path::Path;

use crate::atomic::{Committed, StagedFile, remove_if_exists};
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::ApplyError;

/// Commits the already tested `config` and `unit` (and `also`, a file the unit
/// depends on, such as its slice), then enables and restarts the service. A
/// failure restores what was there before.
pub(crate) async fn install<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    name: &str,
    config: StagedFile,
    unit: StagedFile,
    also: Option<StagedFile>,
) -> Result<(), ApplyError> {
    let had_service = layout.unit_dir.join(name).try_exists()?;
    // What the unit names goes first.
    let mut committed = Vec::new();
    for staged in also.into_iter().chain([config, unit]) {
        match staged.commit() {
            Ok(done) => committed.push(done),
            Err(error) => {
                for done in committed {
                    done.rollback()?;
                }
                return Err(error.into());
            }
        }
    }
    let Err(reason) = enable_and_restart(runner, name).await else {
        return Ok(());
    };
    restore(runner, name, had_service, committed).await?;
    Err(ApplyError::Activation(reason))
}

/// [`install`] for a service that takes everything on its command line.
pub(crate) async fn install_unit<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    name: &str,
    unit: StagedFile,
) -> Result<(), ApplyError> {
    let had_service = layout.unit_dir.join(name).try_exists()?;
    let committed = vec![unit.commit()?];
    let Err(reason) = enable_and_restart(runner, name).await else {
        return Ok(());
    };
    restore(runner, name, had_service, committed).await?;
    Err(ApplyError::Activation(reason))
}

async fn restore<R: CommandRunner>(
    runner: &R,
    name: &str,
    had_service: bool,
    committed: Vec<Committed>,
) -> Result<(), ApplyError> {
    // `disable` needs the unit file, so it goes before the rollback.
    if !had_service {
        best_effort(runner, &["disable", name]).await;
    }
    for file in committed {
        file.rollback()?;
    }
    best_effort(runner, &["daemon-reload"]).await;
    if had_service {
        best_effort(runner, &["restart", name]).await;
    }
    Ok(())
}

/// Stops the service and removes its unit, config and their backups. Safe to
/// repeat after a failure.
pub(crate) async fn uninstall<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    name: &str,
    config: &Path,
) -> Result<(), ApplyError> {
    let unit = layout.unit_dir.join(name);
    let installed = unit.try_exists()?;
    if installed {
        required(runner, &["disable", "--now", name]).await?;
    }
    for path in [unit.as_path(), config] {
        let mut backup = path.as_os_str().to_owned();
        backup.push(".bak");
        remove_if_exists(path)?;
        remove_if_exists(backup.as_ref())?;
    }
    required(runner, &["daemon-reload"]).await?;
    best_effort(runner, &["reset-failed", name]).await;
    Ok(())
}

async fn enable_and_restart<R: CommandRunner>(runner: &R, name: &str) -> Result<(), String> {
    systemctl(runner, &["daemon-reload"]).await?;
    systemctl(runner, &["enable", name]).await?;
    // Clears the start limit, which repeated applies would otherwise hit.
    // Fails harmlessly for a unit that was never started.
    best_effort(runner, &["reset-failed", name]).await;
    systemctl(runner, &["restart", name]).await
}

async fn systemctl<R: CommandRunner>(runner: &R, args: &[&str]) -> Result<(), String> {
    match runner.run("systemctl", args).await {
        Ok(output) if output.success => Ok(()),
        Ok(output) => Err(output.stderr),
        Err(error) => Err(error.to_string()),
    }
}

async fn required<R: CommandRunner>(runner: &R, args: &[&str]) -> Result<(), ApplyError> {
    systemctl(runner, args)
        .await
        .map_err(|output| ApplyError::CommandFailed {
            tool: "systemctl".into(),
            output,
        })
}

/// For cleanup and optional steps, where the first error matters more.
async fn best_effort<R: CommandRunner>(runner: &R, args: &[&str]) {
    if let Err(error) = systemctl(runner, args).await {
        tracing::debug!(?args, %error, "systemctl failed, continuing");
    }
}
