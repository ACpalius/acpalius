//! Moving sites in from another server. The daemon only starts `acpalius-cli
//! server-import`, the move itself in a unit of its own, and reports on it. The
//! old server's password goes into a file only root can read, which the command
//! removes as soon as it has read it; it is never stored or logged.

use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use acpalius_core::admin::RunKind;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::migrate::{
    ImportAction, ImportState, MigrateJob, PROGRESS_FILE, Progress, SCAN_FILE, SCAN_SINCE_FILE,
    SKIP_FILE, ScanResult, SiteState, SourcePanel, is_host,
};

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

const CLI: &str = "/usr/local/sbin/acpalius-cli";
const UNIT: &str = "acpalius-migrate";
const SCAN_UNIT: &str = "acpalius-migrate-scan";
const LOG_LINES: &str = "300";

/// The end of a log that still fits, with the site list, in one IPC frame.
const LOG_BYTES: usize = 32 * 1024;

pub(super) fn tail(log: String) -> String {
    // What PAM and systemd say about their own housekeeping is not the move's.
    let mut log: String = log
        .split_inclusive('\n')
        .filter(|line| {
            !line.starts_with("pam_unix(") && !line.contains("Failed to open /run/systemd/")
        })
        .collect();
    let mut start = log.len().saturating_sub(LOG_BYTES);
    while !log.is_char_boundary(start) {
        start += 1;
    }
    log.split_off(start)
}

/// Everything the command said went wrong, for the person to read.
fn reason(stderr: &str, fallback: &str) -> String {
    let said: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let said = said.join(" ");
    let said = said.strip_prefix("error: ").unwrap_or(&said);
    if said.is_empty() {
        fallback.to_owned()
    } else {
        said.chars().take(600).collect()
    }
}

fn refuse<T>(code: ErrorCode, message: &str) -> Result<T, (ErrorCode, String)> {
    Err((code, message.to_owned()))
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) fn work_folder(&self) -> PathBuf {
        self.layout.root.join("var/lib/acpalius-backup-work")
    }

    /// What the command last wrote. A site it never finished, with nothing
    /// running, was cut off.
    fn progress(&self, running: bool) -> Progress {
        let mut progress: Progress =
            std::fs::read_to_string(self.work_folder().join(PROGRESS_FILE))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
        if !running {
            for site in &mut progress.sites {
                if matches!(site.state, SiteState::Running | SiteState::Waiting) {
                    site.state = SiteState::Failed;
                    site.note = "stopped before it finished".to_owned();
                }
            }
        }
        progress
    }

    fn job_file(&self, job: &MigrateJob) -> Result<PathBuf, (ErrorCode, String)> {
        let failed = internal("move job");
        let folder = self.work_folder();
        std::fs::create_dir_all(&folder).map_err(|e| failed(&e))?;
        let path = folder.join("migrate-job.json");
        let text = serde_json::to_string(job).map_err(|e| failed(&e))?;
        let _ = std::fs::remove_file(&path);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path).map_err(|e| failed(&e))?;
        file.write_all(text.as_bytes()).map_err(|e| failed(&e))?;
        Ok(path)
    }

    pub(super) async fn server_import(&self, action: ImportAction) -> Outcome {
        let runner = self.runner.as_ref();
        let failed = internal("server move");
        let mut state = ImportState::default();
        let active = |unit: &'static str| async move {
            let said = runner.run("systemctl", &["is-active", unit]).await;
            said.map(|output| matches!(output.stdout.trim(), "active" | "activating"))
        };
        let running = || active(UNIT);
        let scanning = || active(SCAN_UNIT);
        match action {
            ImportAction::Status => {}
            ImportAction::Skip => {
                if !running().await.map_err(|e| failed(&e))? {
                    return refuse(ErrorCode::Conflict, "no move is running");
                }
                std::fs::write(self.work_folder().join(SKIP_FILE), "").map_err(|e| failed(&e))?;
                return Ok(DaemonResponse::Done);
            }
            ImportAction::Cancel => {
                let stopped = runner
                    .run("systemctl", &["stop", UNIT])
                    .await
                    .map_err(|e| failed(&e))?;
                if !stopped.success {
                    return refuse(ErrorCode::Internal, "the move could not be stopped");
                }
                // What was fetched and not yet used goes with it.
                let _ = std::fs::remove_dir_all(self.work_folder().join("incoming"));
                let _ = std::fs::remove_file(self.work_folder().join("migrate-job.json"));
                tracing::info!("server move cancelled");
                return Ok(DaemonResponse::Done);
            }
            ImportAction::Fingerprint { host, port, panel } => {
                if !is_host(&host) || port == 0 {
                    return refuse(ErrorCode::Rejected, "not a server address");
                }
                // FTP has no key to confirm; the page only needs to know it is FTP.
                if panel == SourcePanel::Ftp {
                    state.fingerprint = Some("ftp".to_owned());
                    return Ok(DaemonResponse::ServerImport { state });
                }
                let port = port.to_string();
                let output = runner
                    .run(CLI, &["server-import", "fingerprint", &host, &port])
                    .await
                    .map_err(|e| failed(&e))?;
                if !output.success {
                    tracing::warn!(stderr = %output.stderr, "no SSH key from the old server");
                    return refuse(
                        ErrorCode::Rejected,
                        &reason(&output.stderr, "the server did not answer"),
                    );
                }
                state.fingerprint = Some(output.stdout.trim().to_owned());
            }
            ImportAction::Scan { job } => {
                if job.validate().is_err() {
                    return refuse(ErrorCode::Rejected, "not a server login");
                }
                let _gate = self.gate.lock().await;
                if running().await.map_err(|e| failed(&e))?
                    || scanning().await.map_err(|e| failed(&e))?
                {
                    return refuse(ErrorCode::Conflict, "a move is running");
                }
                let folder = self.work_folder();
                std::fs::create_dir_all(&folder).map_err(|e| failed(&e))?;
                let _ = std::fs::remove_file(folder.join(SCAN_FILE));
                let since = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |time| time.as_secs());
                std::fs::write(folder.join(SCAN_SINCE_FILE), since.to_string())
                    .map_err(|e| failed(&e))?;
                let file = self.job_file(&job)?;
                let path = file.display().to_string();
                let started = runner
                    .run(
                        "systemd-run",
                        &[
                            "--quiet",
                            "--collect",
                            "--unit",
                            SCAN_UNIT,
                            "--setenv=HOME=/root",
                            CLI,
                            "server-import",
                            "scan",
                            &path,
                        ],
                    )
                    .await;
                if !matches!(&started, Ok(output) if output.success) {
                    let _ = std::fs::remove_file(&file);
                    return refuse(ErrorCode::Internal, "the reading could not be started");
                }
                tracing::info!("server scan started");
                return Ok(DaemonResponse::Done);
            }
            ImportAction::ScanStatus => {
                state.scanning = scanning().await.map_err(|e| failed(&e))?;
                let since = std::fs::read_to_string(self.work_folder().join(SCAN_SINCE_FILE))
                    .unwrap_or_default();
                let since = format!("@{}", since.trim().parse::<u64>().unwrap_or(0));
                let log = runner
                    .run(
                        "journalctl",
                        &[
                            "-u",
                            SCAN_UNIT,
                            "--since",
                            &since,
                            "-n",
                            LOG_LINES,
                            "--no-pager",
                            "-o",
                            "cat",
                        ],
                    )
                    .await
                    .map_err(|e| failed(&e))?;
                state.log = tail(log.stdout);
                if !state.scanning {
                    let result: Option<ScanResult> =
                        std::fs::read_to_string(self.work_folder().join(SCAN_FILE))
                            .ok()
                            .and_then(|text| serde_json::from_str(&text).ok());
                    state.scan_done = true;
                    match result {
                        Some(result) => {
                            state.sites = result.sites;
                            state.error = result.error;
                        }
                        None => {
                            state.error = Some("the reading stopped before it finished".to_owned());
                        }
                    }
                }
                return Ok(DaemonResponse::ServerImport { state });
            }
            ImportAction::Start { job } => {
                if job.validate().is_err() || job.domains.is_empty() {
                    return refuse(ErrorCode::Rejected, "not a move");
                }
                let _gate = self.gate.lock().await;
                if running().await.map_err(|e| failed(&e))?
                    || scanning().await.map_err(|e| failed(&e))?
                {
                    return refuse(ErrorCode::Conflict, "a move is running");
                }
                let file = self.job_file(&job)?;
                let _ = std::fs::remove_file(self.work_folder().join(SKIP_FILE));
                let path = file.display().to_string();
                let (log, [out, err]) = self.new_run(RunKind::Move).map_err(|e| failed(&e))?;
                let started = runner
                    .run(
                        "systemd-run",
                        &[
                            "--quiet",
                            "--collect",
                            "--unit",
                            UNIT,
                            "--setenv=HOME=/root",
                            &out,
                            &err,
                            CLI,
                            "server-import",
                            "run",
                            &path,
                        ],
                    )
                    .await;
                if !matches!(&started, Ok(output) if output.success) {
                    let _ = std::fs::remove_file(&file);
                    let _ = std::fs::remove_file(&log);
                    return refuse(ErrorCode::Internal, "the move could not be started");
                }
                tracing::info!(sites = job.domains.len(), "server move started");
                return Ok(DaemonResponse::Done);
            }
        }
        state.running = running().await.map_err(|e| failed(&e))?;
        state.log = tail(self.latest_log(RunKind::Move));
        state.progress = self.progress(state.running);
        Ok(DaemonResponse::ServerImport { state })
    }
}

#[cfg(test)]
mod tests {
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::migrate::RemoteLogin;
    use acpalius_core::validation::DomainName;

    use super::*;
    use crate::dispatch::tests::dispatcher_for_tests;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;

    #[test]
    fn a_long_log_keeps_its_end_and_an_error_all_its_lines() {
        let log = tail(format!("{}end", "ş".repeat(LOG_BYTES)));
        assert!(log.len() <= LOG_BYTES && log.ends_with("end"));
        assert_eq!(
            tail("a\npam_unix(runuser:session): x\nb".to_owned()),
            "a\nb"
        );
        assert_eq!(reason("error: first\r\nsecond\n", "x"), "first second");
        assert_eq!(reason("\n", "x"), "x");
    }

    #[tokio::test]
    async fn the_password_reaches_the_command_only_through_the_job_file() {
        let (_dir, dispatcher, _) = dispatcher_for_tests(
            MockRunner::default(),
            acpalius_core::models::RuntimeMode::Fpm,
        )
        .await;
        let job = MigrateJob {
            login: RemoteLogin::new(
                SourcePanel::CloudPanel,
                "203.0.113.5",
                22,
                "root",
                "Old-Secret-1",
            )
            .expect("login"),
            fingerprint: format!("SHA256:{}", "a".repeat(43)),
            domains: vec![DomainName::parse("example.com").expect("domain")],
            databases: Vec::new(),
            ftp: None,
        };
        let reply = dispatcher
            .handle(DaemonRequest::ServerImport {
                action: ImportAction::Start { job },
            })
            .await;
        assert!(matches!(reply, DaemonResponse::Done), "{reply:?}");
        let calls = dispatcher.runner.calls();
        assert!(
            calls
                .iter()
                .any(|call| call.contains("server-import run") && call.contains("systemd-run"))
        );
        assert!(!calls.iter().any(|call| call.contains("Old-Secret-1")));
    }

    #[tokio::test]
    async fn a_reading_starts_in_its_own_unit_without_the_password() {
        let (_dir, dispatcher, _) = dispatcher_for_tests(
            MockRunner::default(),
            acpalius_core::models::RuntimeMode::Fpm,
        )
        .await;
        let job = MigrateJob {
            login: RemoteLogin::new(
                SourcePanel::CloudPanel,
                "203.0.113.5",
                22,
                "root",
                "Old-Secret-1",
            )
            .expect("login"),
            fingerprint: format!("SHA256:{}", "a".repeat(43)),
            domains: Vec::new(),
            databases: Vec::new(),
            ftp: None,
        };
        let reply = dispatcher
            .handle(DaemonRequest::ServerImport {
                action: ImportAction::Scan { job },
            })
            .await;
        assert!(matches!(reply, DaemonResponse::Done), "{reply:?}");
        let calls = dispatcher.runner.calls();
        assert!(
            calls
                .iter()
                .any(|call| call.contains("acpalius-migrate-scan"))
        );
        assert!(!calls.iter().any(|call| call.contains("Old-Secret-1")));
    }
}
