//! Updating from the panel. The daemon only starts `acpalius-cli update` in a
//! unit of its own, so that restarting the panel and the daemon does not cut
//! it off, and reports on it. The web process never touches the download: root
//! fetches it and checks its signature.

use acpalius_core::admin::{RunKind, UpdateAction, UpdateInfo};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};

use super::Dispatcher;
use super::admin::{Outcome, internal};
use super::migrate::tail;
use crate::system::CommandRunner;

const CLI: &str = "/usr/local/sbin/acpalius-cli";
const UNIT: &str = "acpalius-update";

/// The release `update --check` names, when it is newer than the installed one.
pub(crate) fn newer(output: &str) -> Option<String> {
    output
        .contains("An update is available")
        .then(|| {
            output
                .lines()
                .find_map(|line| line.split_once("release:"))
                .map(|(_, tag)| tag.trim().to_owned())
        })
        .flatten()
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn update(&self, action: UpdateAction) -> Outcome {
        let runner = self.runner.as_ref();
        let failed = internal("panel update");
        let mut latest = None;
        let mut checked = false;
        match action {
            UpdateAction::Status => {}
            UpdateAction::Check => {
                let output = runner
                    .run(CLI, &["update", "--check"])
                    .await
                    .map_err(|e| failed(&e))?;
                if !output.success {
                    return Err((
                        ErrorCode::Rejected,
                        "the newest release cannot be asked for".to_owned(),
                    ));
                }
                latest = newer(&output.stdout);
                checked = true;
            }
            UpdateAction::Start => {
                // A second start fails here: the unit's name is taken.
                let (file, [out, err]) = self.new_run(RunKind::Update).map_err(|e| failed(&e))?;
                let output = runner
                    .run(
                        "systemd-run",
                        &[
                            "--quiet",
                            "--collect",
                            "--unit",
                            UNIT,
                            "--setenv=HOME=/root",
                            // Building from source on a small server is slow;
                            // anything past this is stuck.
                            "--property=RuntimeMaxSec=5400",
                            &out,
                            &err,
                            CLI,
                            "update",
                        ],
                    )
                    .await
                    .map_err(|e| failed(&e))?;
                if !output.success {
                    let _ = std::fs::remove_file(file);
                    return Err((ErrorCode::Conflict, "an update is running".to_owned()));
                }
            }
        }
        let active = runner
            .run("systemctl", &["is-active", UNIT])
            .await
            .map_err(|e| failed(&e))?;
        Ok(DaemonResponse::Update {
            info: UpdateInfo {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                latest,
                checked,
                running: matches!(active.stdout.trim(), "active" | "activating"),
                log: tail(self.latest_log(RunKind::Update)),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn a_newer_release_is_read_from_the_check() {
        let output = "installed: 1.1.0    release: v1.2.0\nAn update is available. Run: acpalius-cli update\n";
        assert_eq!(newer(output).as_deref(), Some("v1.2.0"));
        assert_eq!(
            newer("installed: 1.2.0    release: v1.2.0\nAlready up to date.\n"),
            None
        );
    }
}
