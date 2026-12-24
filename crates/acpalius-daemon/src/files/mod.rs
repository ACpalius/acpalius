//! The file manager. The daemon never touches a site's files itself: it starts
//! a helper as the site's own user, which does the work.
//!
//! Both directions use the IPC framing: one JSON line, then the bytes.

use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use acpalius_core::files::FileAction;
use acpalius_core::ipc::{
    DaemonRequest, DaemonResponse, ErrorCode, MAX_FRAME_BYTES, read_message, write_message,
};
use acpalius_core::validation::{SiteId, SiteUser};
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::ipc_server::{Body, FileReply};

pub mod logs;
pub mod ops;
pub mod owner;
pub mod syntax;

/// The site a helper works for.
pub struct SiteRef<'a> {
    pub id: SiteId,
    pub user: &'a SiteUser,
    pub dir: &'a str,
    /// The site's PHP command line, for syntax checks.
    pub php: Option<&'a str>,
}

/// How the daemon starts the helper.
#[derive(Debug, Clone)]
pub struct Helper {
    pub program: PathBuf,
    /// Off only in tests, which have no root to drop.
    pub as_site_user: bool,
}

impl Default for Helper {
    fn default() -> Self {
        Self {
            // Absolute even if the running binary cannot tell where it is.
            program: std::env::current_exe()
                .unwrap_or_else(|_| "/usr/local/sbin/acpalius-daemon".into()),
            as_site_user: true,
        }
    }
}

fn internal(context: &str, error: impl std::fmt::Display) -> FileReply {
    tracing::error!(%error, "file helper: {context}");
    FileReply::Failed {
        code: ErrorCode::Internal,
        message: "the file operation could not run".into(),
    }
}

/// The helper's output, which keeps its process alive while it is read.
struct FromHelper<R> {
    output: R,
    _child: Child,
}

impl<R: AsyncRead + Unpin> AsyncRead for FromHelper<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.output).poll_read(context, buffer)
    }
}

impl Helper {
    fn command(&self, site_user: &SiteUser, site_dir: &str, php: Option<&str>) -> Command {
        let mut command = if self.as_site_user {
            let mut command = crate::system::command("runuser");
            command
                .args(["-u", site_user.as_str(), "--"])
                .arg(&self.program);
            command
        } else {
            Command::new(&self.program)
        };
        command
            .args(["files-helper", site_dir])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        if let Some(php) = php {
            // Only the helper's syntax check reads this, and only accepts
            // `/usr/bin/php` and a version number.
            command.env("ACP_PHP", php);
        }
        if cfg!(unix) {
            command.current_dir("/");
        }
        command
    }

    pub async fn run(
        &self,
        site: &SiteRef<'_>,
        action: FileAction,
        body: &mut (dyn AsyncRead + Unpin + Send),
        body_len: u64,
    ) -> FileReply {
        let site_id = site.id;
        let mut child = match self.command(site.user, site.dir, site.php).spawn() {
            Ok(child) => child,
            Err(error) => return internal("could not start", error),
        };
        let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return internal("no pipes", "stdin or stdout missing");
        };
        let request = DaemonRequest::Files {
            site_id,
            action,
            body_len,
        };
        // A helper that refuses early closes its input; its answer says why.
        if write_message(&mut input, &request).await.is_ok() {
            let _ = crate::ipc_server::copy_idle(body, &mut input).await;
        }
        drop(input);

        let mut output = BufReader::new(output);
        match read_message::<_, DaemonResponse>(&mut output).await {
            Ok(Some(DaemonResponse::Files { body_len })) => {
                let body: Body = Box::new(FromHelper {
                    output: output.take(body_len),
                    _child: child,
                });
                FileReply::Done {
                    len: body_len,
                    body,
                }
            }
            Ok(Some(DaemonResponse::Error { code, message })) => {
                FileReply::Failed { code, message }
            }
            Ok(other) => internal("unexpected answer", format!("{other:?}")),
            Err(error) => internal("unreadable answer", error),
        }
    }
}

fn reply(out: &mut impl Write, response: &DaemonResponse) -> io::Result<()> {
    let mut line = serde_json::to_vec(response)?;
    line.push(b'\n');
    out.write_all(&line)
}

/// One operation: request from `input`, answer to `out`.
fn serve_one(root: &Path, input: &mut impl BufRead, out: &mut impl Write) -> io::Result<()> {
    let mut line = Vec::new();
    input
        .by_ref()
        .take(MAX_FRAME_BYTES as u64)
        .read_until(b'\n', &mut line)?;
    let Ok(DaemonRequest::Files {
        action, body_len, ..
    }) = serde_json::from_slice(&line)
    else {
        return Err(io::Error::other("not a file request"));
    };
    match ops::perform(root, &action, input, body_len) {
        Ok(ops::Output::Empty) => reply(out, &DaemonResponse::Files { body_len: 0 })?,
        Ok(ops::Output::Bytes(bytes)) => {
            let body_len = bytes.len() as u64;
            reply(out, &DaemonResponse::Files { body_len })?;
            out.write_all(&bytes)?;
        }
        Ok(ops::Output::File(file, len)) => {
            reply(out, &DaemonResponse::Files { body_len: len })?;
            // Never more than announced, should the file grow meanwhile.
            io::copy(&mut file.take(len), out)?;
        }
        Err(error) => {
            let code = match error {
                ops::FileError::NotFound => ErrorCode::NotFound,
                ops::FileError::Exists => ErrorCode::Conflict,
                ops::FileError::Refused(_) => ErrorCode::Refused,
                ops::FileError::Io(_) => ErrorCode::Internal,
            };
            let message = error.to_string();
            reply(out, &DaemonResponse::Error { code, message })?;
        }
    }
    out.flush()
}

/// Entry point of `acpalius-daemon files-helper <site directory>`.
pub fn helper_main(root: &Path) -> io::Result<()> {
    let mut input = io::BufReader::new(io::stdin().lock());
    let mut out = io::stdout().lock();
    limit_self();
    serve_one(root, &mut input, &mut out)
}

/// The most address space a helper gets.
#[cfg(unix)]
const HELPER_MEMORY: u64 = 2 * 1024 * 1024 * 1024;

/// What a helper handles is the site's to choose, so it gets a ceiling of its
/// own and is the first to go when memory runs out, not the daemon or a site.
fn limit_self() {
    #[cfg(unix)]
    {
        // Raising one's own score needs no privilege.
        let _ = std::fs::write("/proc/self/oom_score_adj", "500");
        let limit = rustix::process::Rlimit {
            current: Some(HELPER_MEMORY),
            maximum: Some(HELPER_MEMORY),
        };
        if let Err(error) = rustix::process::setrlimit(rustix::process::Resource::As, limit) {
            tracing::warn!(%error, "the file helper has no memory limit");
        }
    }
}

#[cfg(test)]
mod tests;
