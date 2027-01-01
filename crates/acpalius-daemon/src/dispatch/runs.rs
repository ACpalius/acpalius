//! One file for every update, package upgrade and move, so each can be read,
//! downloaded and deleted by itself. The system journal cannot drop one run.

use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use acpalius_core::admin::{Run, RunKind, RunsAction};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

/// One piece of a log: small enough for an IPC frame once escaped.
const PIECE: usize = 8 * 1024;

/// The piece of `bytes` from `from`, cut after a line when there is more.
fn piece(bytes: &[u8], from: u64) -> (String, Option<u64>) {
    let from = usize::try_from(from).map_or(bytes.len(), |from| from.min(bytes.len()));
    let mut end = bytes.len().min(from + PIECE);
    if end < bytes.len()
        && let Some(at) = bytes[from..end].iter().rposition(|&b| b == b'\n')
    {
        end = from + at + 1;
    }
    let text = String::from_utf8_lossy(&bytes[from..end]).into_owned();
    (text, (end < bytes.len()).then_some(end as u64))
}

impl<R: CommandRunner> Dispatcher<R> {
    fn runs_folder(&self) -> PathBuf {
        self.work_folder().join("runs")
    }

    fn run_file(&self, kind: RunKind, id: u64) -> PathBuf {
        self.runs_folder().join(format!("{}-{id}.log", kind.name()))
    }

    /// The kept runs of a kind, newest first.
    fn kept_runs(&self, kind: RunKind) -> Vec<Run> {
        let prefix = format!("{}-", kind.name());
        let mut runs: Vec<Run> = std::fs::read_dir(self.runs_folder())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let id = name.to_str()?.strip_prefix(&prefix)?.strip_suffix(".log")?;
                Some(Run {
                    id: id.parse().ok()?,
                    size: entry.metadata().ok()?.len(),
                })
            })
            .collect();
        runs.sort_by_key(|run| std::cmp::Reverse(run.id));
        runs
    }

    /// The whole log of the latest run, or nothing.
    pub(super) fn latest_log(&self, kind: RunKind) -> String {
        self.kept_runs(kind)
            .first()
            .and_then(|run| std::fs::read(self.run_file(kind, run.id)).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    }

    /// Makes the log file of a run about to start and gives it with the two
    /// `systemd-run` properties that send the output there.
    pub(super) fn new_run(&self, kind: RunKind) -> io::Result<(PathBuf, [String; 2])> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.runs_folder())?;
        let mut id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        // A second start within the same second must not take the first's file.
        loop {
            let path = self.run_file(kind, id);
            let made = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path);
            match made {
                Ok(_) => {
                    let to = format!("append:{}", path.display());
                    let properties = [
                        format!("--property=StandardOutput={to}"),
                        format!("--property=StandardError={to}"),
                    ];
                    return Ok((path, properties));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => id += 1,
                Err(e) => return Err(e),
            }
        }
    }

    pub(super) async fn runs(&self, action: RunsAction) -> Outcome {
        let failed = internal("run logs");
        let missing = || (ErrorCode::Rejected, "no such log".to_owned());
        let (mut runs, mut text, mut next) = (Vec::new(), String::new(), None);
        match action {
            RunsAction::List { kind } => {
                runs = self.kept_runs(kind);
                // The run still going on is shown live, not in the history.
                if !runs.is_empty() && self.unit_active(kind.unit()).await? {
                    runs.remove(0);
                }
            }
            RunsAction::Read { kind, id, from } => {
                let bytes = std::fs::read(self.run_file(kind, id)).map_err(|_| missing())?;
                (text, next) = piece(&bytes, from);
            }
            RunsAction::Delete { kind, id } => {
                let newest = self.kept_runs(kind).first().is_some_and(|run| run.id == id);
                if newest && self.unit_active(kind.unit()).await? {
                    return Err((ErrorCode::Conflict, "it is still running".to_owned()));
                }
                std::fs::remove_file(self.run_file(kind, id)).map_err(|e| failed(&e))?;
            }
        }
        Ok(DaemonResponse::Runs { runs, text, next })
    }
}

#[cfg(test)]
mod tests {
    use acpalius_core::models::RuntimeMode;

    use super::*;
    use crate::dispatch::tests::dispatcher_for_tests;
    use crate::testutil::MockRunner;

    #[test]
    fn a_long_log_is_read_in_whole_lines() {
        let log = "0123456789\n".repeat(2000);
        let (mut got, mut from) = (String::new(), 0);
        loop {
            let (text, next) = piece(log.as_bytes(), from);
            assert!(text.len() <= PIECE && text.ends_with('\n'));
            got.push_str(&text);
            let Some(next) = next else { break };
            from = next;
        }
        assert_eq!(got, log);
        assert_eq!(piece(b"ab", 9), (String::new(), None));
    }

    #[tokio::test]
    async fn a_run_is_kept_listed_and_deleted() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let kind = RunKind::Move;
        let (first, _) = dispatcher.new_run(kind).unwrap();
        let (second, _) = dispatcher.new_run(kind).unwrap();
        assert_ne!(first, second);
        std::fs::write(&second, "moved").unwrap();
        assert_eq!(dispatcher.latest_log(kind), "moved");
        let id = dispatcher.kept_runs(kind)[0].id;
        let done = dispatcher.runs(RunsAction::Delete { kind, id }).await;
        assert!(done.is_ok(), "{done:?}");
        assert!(!second.exists() && first.exists());
        assert!(dispatcher.kept_runs(RunKind::Update).is_empty());
    }
}
