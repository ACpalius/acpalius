//! Moving sites in from another server. The daemon only starts `acpalius-cli
//! server-import`, the move itself in a unit of its own, and reports on it. The
//! old server's password goes into a file only root can read, which the command
//! removes as soon as it has read it; it is never stored or logged.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::migrate::{
    ImportAction, ImportState, MigrateJob, PROGRESS_FILE, Progress, SKIP_FILE, SiteState,
    SourcePanel, is_host,
};

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

const CLI: &str = "/usr/local/sbin/acpalius-cli";
const UNIT: &str = "acpalius-migrate";
const LOG_LINES: &str = "300";
/// Looking at many sites is one SSH command after another.
const SCAN_WAIT: Duration = Duration::from_secs(5 * 60);

/// What the command said went wrong, for the person to read: its `error:` line.
fn reason(stderr: &str, fallback: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(|line| line.strip_prefix("error: ").unwrap_or(line));
    line.map_or_else(
        || fallback.to_owned(),
        |line| line.chars().take(600).collect(),
    )
}

fn refuse<T>(code: ErrorCode, message: &str) -> Result<T, (ErrorCode, String)> {
    Err((code, message.to_owned()))
}

impl<R: CommandRunner> Dispatcher<R> {
    fn work_folder(&self) -> PathBuf {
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
        let running = || async {
            let active = runner.run("systemctl", &["is-active", UNIT]).await;
            active.map(|output| matches!(output.stdout.trim(), "active" | "activating"))
        };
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
                let file = self.job_file(&job)?;
                let path = file.display().to_string();
                let output = runner
                    .run_with(CLI, &["server-import", "scan", &path], &[], SCAN_WAIT)
                    .await;
                let _ = std::fs::remove_file(&file);
                let output = output.map_err(|e| failed(&e))?;
                if !output.success {
                    tracing::warn!(stderr = %output.stderr, "the old server could not be read");
                    return refuse(
                        ErrorCode::Rejected,
                        &reason(&output.stderr, "the old server could not be read"),
                    );
                }
                state.sites = serde_json::from_str(output.stdout.trim()).map_err(|e| failed(&e))?;
            }
            ImportAction::Start { job } => {
                if job.validate().is_err() || job.domains.is_empty() {
                    return refuse(ErrorCode::Rejected, "not a move");
                }
                let _gate = self.gate.lock().await;
                if running().await.map_err(|e| failed(&e))? {
                    return refuse(ErrorCode::Conflict, "a move is running");
                }
                let file = self.job_file(&job)?;
                let _ = std::fs::remove_file(self.work_folder().join(SKIP_FILE));
                let path = file.display().to_string();
                let started = runner
                    .run(
                        "systemd-run",
                        &[
                            "--quiet",
                            "--collect",
                            "--unit",
                            UNIT,
                            "--setenv=HOME=/root",
                            CLI,
                            "server-import",
                            "run",
                            &path,
                        ],
                    )
                    .await;
                if !matches!(&started, Ok(output) if output.success) {
                    let _ = std::fs::remove_file(&file);
                    return refuse(ErrorCode::Internal, "the move could not be started");
                }
                tracing::info!(sites = job.domains.len(), "server move started");
                return Ok(DaemonResponse::Done);
            }
        }
        state.running = running().await.map_err(|e| failed(&e))?;
        let log = runner
            .run(
                "journalctl",
                &["-u", UNIT, "-n", LOG_LINES, "--no-pager", "-o", "cat"],
            )
            .await
            .map_err(|e| failed(&e))?;
        state.log = log.stdout;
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
}
