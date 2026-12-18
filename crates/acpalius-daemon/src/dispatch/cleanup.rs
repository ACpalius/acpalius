//! The cleanup tool. What may go is decided here: the panel only says which
//! of the known kinds to clean. Databases, sites, backups, the panel's own
//! state and the system itself are not among them.

use std::path::PathBuf;
use std::time::Duration;

use acpalius_core::cleanup::{CleanupAction, CleanupEntry, CleanupKind, CleanupReport};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::cleanup::{self, Found};
use crate::system::CommandRunner;

const DAY: Duration = Duration::from_secs(86_400);
const LOOK: Duration = Duration::from_secs(60);

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn cleanup(&self, action: CleanupAction) -> Outcome {
        match action {
            CleanupAction::Scan => {
                let mut entries = Vec::new();
                for kind in CleanupKind::ALL {
                    entries.push(self.cleanup_scan(kind).await);
                }
                Ok(DaemonResponse::Cleanup {
                    report: CleanupReport { entries },
                })
            }
            CleanupAction::Run(kinds) => {
                let _gate = self.gate.lock().await;
                // apt holds its lock while the panel or a package is updated.
                for unit in ["acpalius-update", "acpalius-packages"] {
                    if self.unit_active(unit).await? {
                        return Err((ErrorCode::Conflict, "an update is running".to_owned()));
                    }
                }
                let mut entries = Vec::new();
                for kind in CleanupKind::ALL.into_iter().filter(|k| kinds.contains(k)) {
                    entries.push(self.cleanup_run(kind).await);
                }
                tracing::info!(
                    freed = entries.iter().map(|e| e.bytes).sum::<u64>(),
                    "cleaned"
                );
                Ok(DaemonResponse::Cleanup {
                    report: CleanupReport { entries },
                })
            }
        }
    }

    /// Where a kind lives and how old a file has to be.
    fn cleanup_places(&self, kind: CleanupKind) -> Vec<Found> {
        let root = &self.layout.root;
        let owner = self.cleanup_owner();
        let live = |name: &str| !name.starts_with('.');
        match kind {
            CleanupKind::Apt => cleanup::collect(
                &root.join("var/cache/apt/archives"),
                0,
                Duration::ZERO,
                owner,
                &|name| name.ends_with(".deb"),
            ),
            CleanupKind::Logs => [root.join("var/log")]
                .iter()
                .flat_map(|dir| cleanup::collect(dir, 3, 30 * DAY, owner, &cleanup::is_rotated_log))
                .collect(),
            // Only what lies directly in them: these are folders anybody
            // can write to, so nothing below is entered or removed.
            CleanupKind::Tmp => ["tmp", "var/tmp"]
                .iter()
                .flat_map(|dir| cleanup::collect(&root.join(dir), 0, 3 * DAY, owner, &live))
                .collect(),
            CleanupKind::Crashes => ["var/crash", "var/lib/systemd/coredump"]
                .iter()
                .flat_map(|dir| cleanup::collect(&root.join(dir), 0, 7 * DAY, owner, &live))
                .collect(),
            CleanupKind::Downloads => {
                let dir: PathBuf = self.layout.backup_downloads.clone();
                cleanup::collect(&dir, 0, DAY, owner, &live)
            }
            CleanupKind::Journal => Vec::new(),
        }
    }

    /// Only folders root owns are entered; tests run as somebody else.
    fn cleanup_owner(&self) -> Option<u32> {
        (self.layout.root == std::path::Path::new("/")).then_some(0)
    }

    async fn journal_size(&self) -> u64 {
        let output = self.runner.run("journalctl", &["--disk-usage"]).await;
        output
            .ok()
            .and_then(|output| cleanup::journal_bytes(&output.stdout))
            .unwrap_or(0)
    }

    async fn cleanup_scan(&self, kind: CleanupKind) -> CleanupEntry {
        if kind == CleanupKind::Journal {
            return CleanupEntry {
                kind,
                files: 0,
                bytes: self.journal_size().await,
            };
        }
        let found = self.cleanup_places(kind);
        CleanupEntry {
            kind,
            files: found.len() as u64,
            bytes: found.iter().map(|item| item.bytes).sum(),
        }
    }

    async fn cleanup_run(&self, kind: CleanupKind) -> CleanupEntry {
        let failed = internal("cleanup");
        let (files, bytes) = match kind {
            CleanupKind::Journal => {
                let before = self.journal_size().await;
                let done = self
                    .runner
                    .run_with("journalctl", &["--vacuum-time=7d"], &[], LOOK)
                    .await;
                if let Err(error) = done {
                    let _ = failed(&error);
                    (0, 0)
                } else {
                    (0, before.saturating_sub(self.journal_size().await))
                }
            }
            CleanupKind::Apt => {
                let found = self.cleanup_places(kind);
                let (files, bytes) = (found.len() as u64, found.iter().map(|f| f.bytes).sum());
                let done = self.runner.run("apt-get", &["clean"]).await;
                if done.is_ok_and(|output| output.success) {
                    (files, bytes)
                } else {
                    (0, 0)
                }
            }
            other => cleanup::remove(&self.cleanup_places(other)),
        };
        CleanupEntry { kind, files, bytes }
    }
}

#[cfg(test)]
mod tests {
    use acpalius_core::cleanup::{CleanupAction, CleanupKind};
    use acpalius_core::ipc::{DaemonRequest, DaemonResponse};

    use crate::dispatch::tests::dispatcher_for_tests;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;
    use acpalius_core::models::RuntimeMode;

    #[tokio::test]
    async fn a_scan_lists_every_kind_and_removes_nothing() {
        let (dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let tmp = dir.path().join("fs/tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("old.txt");
        std::fs::write(&file, "x").unwrap();
        let reply = dispatcher
            .handle(DaemonRequest::Cleanup {
                action: CleanupAction::Scan,
            })
            .await;
        let DaemonResponse::Cleanup { report } = reply else {
            panic!("{reply:?}");
        };
        assert_eq!(report.entries.len(), CleanupKind::ALL.len());
        assert!(file.exists());
    }

    #[tokio::test]
    async fn cleaning_runs_only_what_was_chosen() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let reply = dispatcher
            .handle(DaemonRequest::Cleanup {
                action: CleanupAction::Run(vec![CleanupKind::Apt]),
            })
            .await;
        let DaemonResponse::Cleanup { report } = reply else {
            panic!("{reply:?}");
        };
        assert_eq!(report.entries.len(), 1);
        let calls = dispatcher.runner.calls();
        assert!(calls.iter().any(|call| call.starts_with("apt-get clean")));
        assert!(!calls.iter().any(|call| call.starts_with("journalctl")));
    }
}
