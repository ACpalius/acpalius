//! Serves the IPC protocol. The protocol loop works on any byte stream; only
//! binding the Unix socket is platform specific.

use std::future::Future;
use std::time::Duration;

use acpalius_core::files::FileAction;
use acpalius_core::ipc::{
    DaemonRequest, DaemonResponse, ErrorCode, FrameError, read_message, write_message,
};
use acpalius_core::validation::SiteId;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::timeout;

/// Largest upload, and the longest one file operation may take.
pub const MAX_BODY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const FILES_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// A transfer that moves nothing for this long is over.
const TRANSFER_IDLE: Duration = Duration::from_secs(60);

/// Held while one file transfer runs; gives its place back when dropped.
pub type Slot = Box<dyn std::any::Any + Send>;

/// `tokio::io::copy` that gives up on a peer that stops sending or reading, so
/// a stalled transfer does not keep a connection for the whole hour.
pub async fn copy_idle<R, W>(from: &mut R, to: &mut W) -> std::io::Result<()>
where
    R: AsyncRead + Unpin + ?Sized,
    W: AsyncWrite + Unpin + ?Sized,
{
    let stalled = |_| std::io::Error::from(std::io::ErrorKind::TimedOut);
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = timeout(TRANSFER_IDLE, from.read(&mut buffer))
            .await
            .map_err(stalled)??;
        if count == 0 {
            return Ok(());
        }
        timeout(TRANSFER_IDLE, to.write_all(&buffer[..count]))
            .await
            .map_err(stalled)??;
    }
}

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{bind, serve};

/// What follows the request, and the answer's own bytes.
pub type Body = Box<dyn AsyncRead + Unpin + Send>;

pub enum FileReply {
    Done { len: u64, body: Body },
    Failed { code: ErrorCode, message: String },
}

pub trait Handler: Send + Sync + 'static {
    fn handle(&self, request: DaemonRequest) -> impl Future<Output = DaemonResponse> + Send;

    /// A place for one file transfer of `_site_id`; `None` when it has its
    /// share, or all of them together have.
    fn transfer_slot(&self, _site_id: SiteId) -> Option<Slot> {
        Some(Box::new(()))
    }

    fn files(
        &self,
        _site_id: SiteId,
        _action: FileAction,
        _body: &mut (dyn AsyncRead + Unpin + Send),
        _body_len: u64,
    ) -> impl Future<Output = FileReply> + Send {
        async {
            FileReply::Failed {
                code: ErrorCode::Unsupported,
                message: "no file manager".into(),
            }
        }
    }
}

/// Hands the bytes after the request to the handler and sends its answer back.
async fn serve_files<R, W, H>(
    reader: &mut R,
    write: &mut W,
    handler: &H,
    site_id: SiteId,
    action: FileAction,
    body_len: u64,
) -> Result<(), FrameError>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin,
    H: Handler,
{
    if body_len > MAX_BODY_BYTES {
        let response = DaemonResponse::Error {
            code: ErrorCode::Refused,
            message: "the upload is too large".into(),
        };
        return write_message(write, &response).await;
    }
    // Transfers never take every connection the daemon has.
    let Some(_slot) = handler.transfer_slot(site_id) else {
        let response = DaemonResponse::Error {
            code: ErrorCode::Conflict,
            message: "too many file transfers at once; try again".into(),
        };
        return write_message(write, &response).await;
    };
    let mut body = reader.take(body_len);
    let reply = handler.files(site_id, action, &mut body, body_len).await;
    // What a refused operation did not read, so the peer can finish sending.
    copy_idle(&mut body, &mut tokio::io::sink()).await?;
    match reply {
        FileReply::Done { len, mut body } => {
            write_message(write, &DaemonResponse::Files { body_len: len }).await?;
            copy_idle(&mut (&mut body).take(len), write).await?;
            write.flush().await?;
            Ok(())
        }
        FileReply::Failed { code, message } => {
            write_message(write, &DaemonResponse::Error { code, message }).await
        }
    }
}

/// Requests only root may make. The socket is open to the `acpalius` group,
/// so the web process could send them; the daemon asks the kernel who is on
/// the other end (`SO_PEERCRED`) and refuses anybody else.
fn root_only(request: &DaemonRequest) -> bool {
    matches!(request, DaemonRequest::RebuildAll)
}

/// For a stream whose peer is not known: it is treated as not being root.
pub async fn serve_connection<S, H>(
    stream: S,
    handler: &H,
    idle: Duration,
) -> Result<(), FrameError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
    H: Handler,
{
    serve_peer(stream, handler, idle, false).await
}

/// Answers requests on one connection until the peer leaves, stays idle for
/// `idle`, or sends something that is not a valid request. `peer_is_root` is
/// what the kernel said about the connecting process.
pub async fn serve_peer<S, H>(
    stream: S,
    handler: &H,
    idle: Duration,
    peer_is_root: bool,
) -> Result<(), FrameError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
    H: Handler,
{
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);
    loop {
        let Ok(message) = timeout(idle, read_message::<_, DaemonRequest>(&mut reader)).await else {
            return Ok(());
        };
        let (response, close) = match message {
            // One per connection: the stream carries its bytes.
            Ok(Some(DaemonRequest::Files {
                site_id,
                action,
                body_len,
            })) => {
                let work = serve_files(&mut reader, &mut write, handler, site_id, action, body_len);
                return timeout(FILES_TIMEOUT, work).await.unwrap_or(Ok(()));
            }
            Ok(Some(request)) if root_only(&request) && !peer_is_root => {
                tracing::warn!(?request, "refused a request that only root may make");
                let response = DaemonResponse::Error {
                    code: ErrorCode::Refused,
                    message: "only root may do that".into(),
                };
                (response, false)
            }
            Ok(Some(request)) => (handler.handle(request).await, false),
            Ok(None) => return Ok(()),
            Err(error @ (FrameError::Decode(_) | FrameError::TooLarge)) => {
                tracing::warn!(%error, "rejected IPC request");
                let response = DaemonResponse::Error {
                    code: ErrorCode::BadRequest,
                    message: "invalid request".into(),
                };
                (response, true)
            }
            Err(error) => return Err(error),
        };
        // A peer that stops reading must not pin the connection either.
        match timeout(idle, write_message(&mut write, &response)).await {
            Ok(result) => result?,
            Err(_) => return Ok(()),
        }
        if close {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests;
