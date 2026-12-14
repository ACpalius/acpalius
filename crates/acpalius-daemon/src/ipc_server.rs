//! Serves the IPC protocol. The protocol loop works on any byte stream; only
//! binding the Unix socket is platform specific.

use std::future::Future;
use std::time::Duration;

use acpalius_core::ipc::{
    DaemonRequest, DaemonResponse, ErrorCode, FrameError, read_message, write_message,
};
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tokio::time::timeout;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{bind, serve};

pub trait Handler: Send + Sync + 'static {
    fn handle(&self, request: DaemonRequest) -> impl Future<Output = DaemonResponse> + Send;
}

/// Answers requests on one connection until the peer leaves, stays idle for
/// `idle`, or sends something that is not a valid request.
pub async fn serve_connection<S, H>(
    stream: S,
    handler: &H,
    idle: Duration,
) -> Result<(), FrameError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    H: Handler,
{
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);
    loop {
        let Ok(message) = timeout(idle, read_message::<_, DaemonRequest>(&mut reader)).await else {
            return Ok(());
        };
        let (response, close) = match message {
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

/// Looks a group up in `/etc/group` syntax.
pub fn group_id(etc_group: &str, name: &str) -> Option<u32> {
    etc_group.lines().find_map(|line| {
        let mut fields = line.split(':');
        if fields.next()? != name {
            return None;
        }
        fields.nth(1)?.parse().ok()
    })
}

#[cfg(test)]
mod tests;
