//! Downloads a file into a site as the site's own user, so it can reach and
//! write only what the site's own code could. Progress is kept in memory.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::db::{self, DbError};
use acpalius_core::fetch::{FetchAction, FetchNote, FetchOrder, FetchState, fetch_url};
use acpalius_core::files::{FileAction, FilePath, sanitize_name};
use acpalius_core::ftp::FtpFolder;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::malware::{ScanMode, ScanOrigin};
use acpalius_core::models::{Site, SiteStatus};
use acpalius_core::validation::SiteId;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Notify;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::files::{Helper, SiteRef};
use crate::ipc_server::FileReply;
use crate::system::CommandRunner;

/// Downloads running at once on the whole server.
const AT_ONCE: usize = 4;

pub(super) struct Job {
    state: Mutex<FetchState>,
    /// The file being written, looked at for the progress.
    part: String,
    cancel: Notify,
}

impl Job {
    fn now(&self) -> FetchState {
        let mut state = self.state.lock().map(|s| s.clone()).unwrap_or_default();
        if state.running
            && let Ok(found) = std::fs::symlink_metadata(&self.part)
        {
            state.bytes = found.len();
        }
        state
    }

    fn change(&self, change: impl FnOnce(&mut FetchState)) {
        if let Ok(mut state) = self.state.lock() {
            change(&mut state);
        }
    }
}

pub(super) type Fetches = Arc<Mutex<HashMap<SiteId, Arc<Job>>>>;

/// A program run as the site's user, killed when the daemon drops it.
fn as_user(site: &Site, program: &str) -> Command {
    let user = site.site_user.as_str();
    let mut command = Command::new("setpriv");
    command
        .args(["--reuid", user, "--regid", user, "--init-groups", "--"])
        .arg(program)
        .current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .kill_on_drop(true);
    command
}

/// Runs curl with the address on its input, where no other user can read it.
/// `Err` is what curl said was wrong.
async fn curl(site: &Site, url: &str, args: &[&str]) -> Result<String, String> {
    let mut command = as_user(site, "curl");
    command
        // No .curlrc of the site's, no globbing, and no address but web and FTP.
        .args(["-q", "--globoff", "-sSfL", "--max-redirs", "10"])
        .args(["--proto", "=http,https,ftp,ftps"])
        .args(["--proto-redir", "=http,https,ftp,ftps"])
        .args(["--connect-timeout", "30"])
        .args(args)
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    if let Some(mut input) = child.stdin.take() {
        input
            .write_all(format!("url = \"{url}\"\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
    }
    let done = child.wait_with_output().await.map_err(|e| e.to_string())?;
    if done.status.success() {
        Ok(String::from_utf8_lossy(&done.stdout).into_owned())
    } else {
        let said = String::from_utf8_lossy(&done.stderr);
        Err(said.trim().chars().take(300).collect())
    }
}

/// The size the server announces for the last answer of the redirects.
fn announced(headers: &str) -> Option<u64> {
    let last = headers
        .split("\r\n\r\n")
        .filter(|block| !block.trim().is_empty())
        .last()?;
    last.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())?
    })
}

async fn status(site: &Site, program: &str, args: &[&str]) -> bool {
    let done = as_user(site, program)
        .args(args)
        .stdin(Stdio::null())
        .status()
        .await;
    done.is_ok_and(|status| status.success())
}

struct Work {
    pool: sqlx::SqlitePool,
    helper: Helper,
    site: Site,
    site_dir: String,
    order: FetchOrder,
    job: Arc<Job>,
}

impl Work {
    async fn download(&self) -> Result<(), String> {
        let (site, order, job) = (&self.site, &self.order, &self.job);
        let folder = format!("{}/{}", self.site_dir, order.folder.as_str());
        let target = format!("{folder}/{}", order.name);
        if !status(site, "test", &["-d", &folder]).await {
            return Err("that folder does not exist".into());
        }
        if !order.overwrite && status(site, "test", &["-e", &target]).await {
            return Err("a file of that name is there already".into());
        }
        if let Ok(headers) = curl(site, &order.url, &["-I", "--max-time", "60"]).await {
            job.change(|state| state.total = announced(&headers));
        }
        let args = [
            "-o",
            job.part.as_str(),
            // Given up only when nothing arrives for five minutes.
            "--speed-limit",
            "1",
            "--speed-time",
            "300",
        ];
        curl(site, &order.url, &args).await?;
        let bytes = std::fs::symlink_metadata(&job.part).map_or(0, |found| found.len());
        job.change(|state| state.bytes = bytes);
        if !status(site, "mv", &["-f", "-T", "--", &job.part, &target]).await {
            return Err("the file could not be put in place".into());
        }
        Ok(())
    }

    async fn extract(&self) -> bool {
        let order = &self.order;
        let path = if order.folder.is_root() {
            order.name.clone()
        } else {
            format!("{}/{}", order.folder.as_str(), order.name)
        };
        let Ok(path) = FilePath::parse(&path) else {
            return false;
        };
        let action = FileAction::Extract {
            path,
            to: order.folder.clone(),
            overwrite: order.overwrite,
        };
        let site = SiteRef {
            id: self.site.id,
            user: &self.site.site_user,
            dir: &self.site_dir,
            php: None,
        };
        let reply = self
            .helper
            .run(&site, action, &mut tokio::io::empty(), 0)
            .await;
        match reply {
            FileReply::Done { mut body, .. } => {
                // Read to the end: the helper lives as long as its output.
                tokio::io::copy(&mut body, &mut tokio::io::sink())
                    .await
                    .is_ok()
            }
            FileReply::Failed { .. } => false,
        }
    }

    /// The scanner looks at folders of the project only.
    async fn queue_scan(&self) -> Result<(), DbError> {
        let project = format!("htdocs/{}", self.site.domain.as_str());
        let folder = self.order.folder.as_str();
        let inner = folder
            .strip_prefix(&project)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            .ok_or(DbError::NotFound)?
            .trim_start_matches('/');
        let inner = FtpFolder::parse(inner).map_err(DbError::from)?;
        db::malware::queue(
            &self.pool,
            self.site.id,
            &inner,
            ScanMode::Recent(1),
            ScanOrigin::Manual,
        )
        .await?;
        Ok(())
    }

    async fn run(self) {
        let cancelled = self.job.cancel.notified();
        let done = tokio::select! {
            done = self.download() => done,
            () = cancelled => Err("stopped".to_owned()),
        };
        let mut notes = Vec::new();
        if done.is_ok() {
            if self.order.extract {
                notes.push(if self.extract().await {
                    FetchNote::Extracted
                } else {
                    FetchNote::ExtractFailed
                });
            }
            if self.order.scan {
                notes.push(match self.queue_scan().await {
                    Ok(()) => FetchNote::ScanQueued,
                    Err(_) => FetchNote::ScanNotPossible,
                });
            }
        }
        // What is left of a download that did not finish.
        let _ = tokio::time::timeout(
            Duration::from_secs(30),
            status(&self.site, "rm", &["-f", "--", &self.job.part]),
        )
        .await;
        tracing::info!(site_id = %self.site.id, ok = done.is_ok(), "download into the site ended");
        self.job.change(|state| {
            state.running = false;
            state.error = done.err();
            state.notes = notes;
        });
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    fn fetch_job(&self, site: SiteId) -> Option<Arc<Job>> {
        self.fetches.lock().ok()?.get(&site).cloned()
    }

    async fn start_fetch(&self, id: SiteId, order: FetchOrder) -> Result<(), (ErrorCode, String)> {
        let refuse = |message: &str| (ErrorCode::Rejected, message.to_owned());
        if fetch_url(&order.url).is_none()
            || sanitize_name(&order.name).as_deref() != Some(order.name.as_str())
            || order.folder.is_root()
        {
            return Err(refuse("not a download"));
        }
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|e| internal("download")(&e))?;
        if !matches!(site.status, SiteStatus::Active | SiteStatus::Suspended) {
            return Err(refuse("the site is not set up"));
        }
        let site_dir = self.layout.site_dir(&site.site_user);
        let part = format!(
            "{site_dir}/{}/.{}.part",
            order.folder.as_str(),
            // Short enough for a name of any length with the two additions.
            order.name.chars().take(60).collect::<String>()
        );
        let job = Arc::new(Job {
            state: Mutex::new(FetchState {
                running: true,
                name: order.name.clone(),
                ..FetchState::default()
            }),
            part,
            cancel: Notify::new(),
        });
        {
            let Ok(mut fetches) = self.fetches.lock() else {
                return Err(refuse("try again"));
            };
            let running = |job: &Arc<Job>| job.now().running;
            if fetches.get(&id).is_some_and(running)
                || fetches.values().filter(|job| running(job)).count() >= AT_ONCE
            {
                return Err((ErrorCode::Conflict, "a download is running".to_owned()));
            }
            fetches.insert(id, job.clone());
        }
        tracing::info!(site_id = %id, folder = %order.folder, "download into the site started");
        let work = Work {
            pool: self.pool.clone(),
            helper: self.helper.clone(),
            site,
            site_dir,
            order,
            job,
        };
        tokio::spawn(work.run());
        Ok(())
    }

    pub(super) async fn fetch(&self, action: FetchAction) -> Outcome {
        let id = match action {
            FetchAction::Start { site_id, order } => {
                self.start_fetch(site_id, order).await?;
                site_id
            }
            FetchAction::Status { site_id } => site_id,
            FetchAction::Cancel { site_id } => {
                if let Some(job) = self.fetch_job(site_id) {
                    // Kept for a job that is not waiting yet.
                    job.cancel.notify_one();
                }
                site_id
            }
        };
        let state = self.fetch_job(id).map(|job| job.now()).unwrap_or_default();
        Ok(DaemonResponse::Fetch { state })
    }
}

#[cfg(test)]
mod tests {
    use super::announced;

    #[test]
    fn the_size_is_the_last_answers() {
        let headers = "HTTP/1.1 302 Found\r\nContent-Length: 10\r\n\r\n\
                       HTTP/2 200\r\ncontent-length: 5368709120\r\n\r\n";
        assert_eq!(announced(headers), Some(5_368_709_120));
        assert_eq!(announced("HTTP/2 200\r\n\r\n"), None);
        assert_eq!(announced(""), None);
    }
}
