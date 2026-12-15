//! The daemon's socket, for the commands that ask it to do something.

use std::path::Path;
use std::time::Duration;

use acpalius_core::ipc::{DaemonRequest, DaemonResponse};

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("the daemon does not answer on {0}; is acpalius-daemon running?")]
    Unreachable(String),
    #[error("the daemon did not answer in {0} seconds")]
    TimedOut(u64),
    #[error("the daemon's answer could not be read: {0}")]
    Protocol(String),
    #[cfg(not(unix))]
    #[error("talking to the daemon needs Unix")]
    Unsupported,
}

/// One request and its answer. A rebuild builds every site, so the caller says
/// how long it may take.
#[cfg(unix)]
pub async fn call(
    socket: &Path,
    request: DaemonRequest,
    wait: Duration,
) -> Result<DaemonResponse, DaemonError> {
    use acpalius_core::ipc::{read_message, write_message};
    use tokio::io::BufReader;
    use tokio::net::UnixStream;

    let unreachable = || DaemonError::Unreachable(socket.display().to_string());
    let exchange = async {
        let mut stream = BufReader::new(
            UnixStream::connect(socket)
                .await
                .map_err(|_| unreachable())?,
        );
        write_message(&mut stream, &request)
            .await
            .map_err(|error| DaemonError::Protocol(error.to_string()))?;
        read_message(&mut stream)
            .await
            .map_err(|error| DaemonError::Protocol(error.to_string()))?
            .ok_or_else(|| DaemonError::Protocol("the daemon closed the connection".into()))
    };
    tokio::time::timeout(wait, exchange)
        .await
        .map_err(|_| DaemonError::TimedOut(wait.as_secs()))?
}

#[cfg(not(unix))]
pub async fn call(
    _socket: &Path,
    _request: DaemonRequest,
    _wait: Duration,
) -> Result<DaemonResponse, DaemonError> {
    Err(DaemonError::Unsupported)
}
