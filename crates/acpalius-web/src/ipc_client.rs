//! The panel's end of `/run/acpalius/daemon.sock`. Work goes through the
//! `jobs` table; the socket only answers whether the daemon is there.

use std::path::Path;

pub const DEFAULT_SOCKET: &str = "/run/acpalius/daemon.sock";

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

#[cfg(not(unix))]
pub async fn ping(_socket: &Path) -> Option<String> {
    None
}
