//! The panel's end of `/run/acpalius/daemon.sock`. Changes go through the
//! `jobs` table; the socket answers whether the daemon is there, and carries the
//! file manager, whose work cannot wait in a queue.

use std::path::Path;

use acpalius_core::files::FileAction;
use acpalius_core::ipc::ErrorCode;
use acpalius_core::validation::SiteId;
use tokio::io::AsyncRead;

pub const DEFAULT_SOCKET: &str = "/run/acpalius/daemon.sock";

/// The bytes a file operation answers with.
pub struct FileResponse {
    pub len: u64,
    pub body: Box<dyn AsyncRead + Unpin + Send>,
}

#[derive(Debug)]
pub enum FileFailure {
    /// The daemon could not be reached or did not answer properly.
    Unavailable,
    Daemon {
        code: ErrorCode,
        message: String,
    },
}

/// The daemon's version, or `None` if it does not answer in time.
#[cfg(unix)]
pub async fn ping(socket: &Path) -> Option<String> {
    use std::time::Duration;

    use acpalius_core::ipc::{DaemonRequest, DaemonResponse, read_message, write_message};
    use tokio::io::BufReader;
    use tokio::net::UnixStream;

    let exchange = async {
        let mut stream = BufReader::new(UnixStream::connect(socket).await.ok()?);
        write_message(&mut stream, &DaemonRequest::Ping)
            .await
            .ok()?;
        match read_message(&mut stream).await.ok()?? {
            DaemonResponse::Pong { version } => Some(version),
            _ => None,
        }
    };
    tokio::time::timeout(Duration::from_secs(2), exchange)
        .await
        .ok()?
}

/// One file operation, with `body_len` bytes from `body`.
#[cfg(unix)]
pub async fn files(
    socket: &Path,
    site_id: SiteId,
    action: FileAction,
    body: &mut (dyn AsyncRead + Unpin + Send),
    body_len: u64,
) -> Result<FileResponse, FileFailure> {
    use acpalius_core::ipc::{DaemonRequest, DaemonResponse, read_message, write_message};
    use tokio::io::{AsyncReadExt, BufReader};
    use tokio::net::UnixStream;

    let mut stream = BufReader::new(
        UnixStream::connect(socket)
            .await
            .map_err(|_| FileFailure::Unavailable)?,
    );
    let request = DaemonRequest::Files {
        site_id,
        action,
        body_len,
    };
    write_message(&mut stream, &request)
        .await
        .map_err(|_| FileFailure::Unavailable)?;
    // An upload the browser gave up on must not look complete: dropping the
    // connection tells the daemon it was cut off.
    let sent = tokio::io::copy(&mut body.take(body_len), &mut stream)
        .await
        .map_err(|_| FileFailure::Unavailable)?;
    if sent != body_len {
        return Err(FileFailure::Unavailable);
    }
    match read_message(&mut stream).await {
        Ok(Some(DaemonResponse::Files { body_len })) => Ok(FileResponse {
            len: body_len,
            body: Box::new(stream.take(body_len)),
        }),
        Ok(Some(DaemonResponse::Error { code, message })) => {
            Err(FileFailure::Daemon { code, message })
        }
        _ => Err(FileFailure::Unavailable),
    }
}

#[cfg(not(unix))]
pub async fn ping(_socket: &Path) -> Option<String> {
    None
}

#[cfg(not(unix))]
pub async fn files(
    _socket: &Path,
    _site_id: SiteId,
    _action: FileAction,
    _body: &mut (dyn AsyncRead + Unpin + Send),
    _body_len: u64,
) -> Result<FileResponse, FileFailure> {
    Err(FileFailure::Unavailable)
}
