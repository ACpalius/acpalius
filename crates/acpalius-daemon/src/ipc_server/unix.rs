//! The Unix socket side of the IPC server.

use std::fs::{self, DirBuilder, Permissions};
use std::future::Future;
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt, chown};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::UnixListener;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use super::{Handler, serve_peer};

const MAX_CONNECTIONS: usize = 32;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Creates the socket with mode 0660 and group `gid`. It is prepared inside a
/// private directory and renamed into place, so it is never reachable with
/// looser permissions.
pub fn bind(path: &Path, gid: u32) -> io::Result<UnixListener> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_socket() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", path.display()),
            ));
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "socket path has no parent"))?;
    fs::create_dir_all(parent)?;
    fs::set_permissions(parent, Permissions::from_mode(0o755))?;

    let stage = parent.join(".sock-stage");
    match fs::remove_dir_all(&stage) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    DirBuilder::new().mode(0o700).create(&stage)?;
    let staged = stage.join("s");
    let listener = UnixListener::bind(&staged)?;
    chown(&staged, None, Some(gid))?;
    fs::set_permissions(&staged, Permissions::from_mode(0o660))?;
    fs::rename(&staged, path)?;
    fs::remove_dir(&stage)?;
    Ok(listener)
}

/// Accepts connections until `shutdown` resolves, then lets the open ones
/// finish so that no apply is cut off halfway.
pub async fn serve<H: Handler>(
    listener: UnixListener,
    handler: Arc<H>,
    shutdown: impl Future<Output = ()>,
) {
    let limit = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    tokio::pin!(shutdown);

    loop {
        let accepted = tokio::select! {
            () = &mut shutdown => break,
            accepted = async {
                let permit = limit.clone().acquire_owned().await;
                (permit, listener.accept().await)
            } => accepted,
        };
        match accepted {
            (Ok(permit), Ok((stream, _))) => {
                let handler = handler.clone();
                // Who connected, as the kernel knows it. If it cannot say, the
                // peer is not root.
                let peer_is_root = stream.peer_cred().is_ok_and(|cred| cred.uid() == 0);
                connections.spawn(async move {
                    let _permit = permit;
                    if let Err(error) =
                        serve_peer(stream, handler.as_ref(), IDLE_TIMEOUT, peer_is_root).await
                    {
                        tracing::warn!(%error, "IPC connection failed");
                    }
                });
            }
            (_, Err(error)) => {
                tracing::warn!(%error, "IPC accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            // The semaphore is never closed.
            (Err(_), _) => break,
        }
        while connections.try_join_next().is_some() {}
    }
    while connections.join_next().await.is_some() {}
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use acpalius_core::ipc::{DaemonRequest, DaemonResponse, read_message, write_message};
    use tokio::io::BufReader;
    use tokio::net::UnixStream;

    use super::*;

    struct Echo;

    impl Handler for Echo {
        async fn handle(&self, _request: DaemonRequest) -> DaemonResponse {
            DaemonResponse::Pong {
                version: "test".into(),
            }
        }
    }

    #[tokio::test]
    async fn socket_is_group_only_and_answers_requests() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.sock");
        let gid = fs::metadata(dir.path()).unwrap().gid();

        // A stale socket from an earlier run is replaced.
        drop(bind(&path, gid).unwrap());
        let listener = bind(&path, gid).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o660);

        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(serve(listener, Arc::new(Echo), async {
            let _ = stopped.await;
        }));

        let (read, mut write) = UnixStream::connect(&path).await.unwrap().into_split();
        write_message(&mut write, &DaemonRequest::Ping)
            .await
            .unwrap();
        let mut reader = BufReader::new(read);
        let response: Option<DaemonResponse> = read_message(&mut reader).await.unwrap();
        assert!(matches!(response, Some(DaemonResponse::Pong { .. })));

        drop((reader, write));
        stop.send(()).unwrap();
        server.await.unwrap();
    }

    /// The kernel's answer decides, over a real socket: this process is both
    /// ends, so a rebuild is refused unless the tests run as root.
    #[tokio::test]
    async fn a_rebuild_over_the_socket_is_for_root_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.sock");
        let gid = fs::metadata(dir.path()).unwrap().gid();
        let listener = bind(&path, gid).unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(serve(listener, Arc::new(Echo), async {
            let _ = stopped.await;
        }));

        let stream = UnixStream::connect(&path).await.unwrap();
        let running_as_root = stream.peer_cred().unwrap().uid() == 0;
        let (read, mut write) = stream.into_split();
        write_message(&mut write, &DaemonRequest::RebuildAll)
            .await
            .unwrap();
        let mut reader = BufReader::new(read);
        let response: Option<DaemonResponse> = read_message(&mut reader).await.unwrap();
        match response {
            Some(DaemonResponse::Pong { .. }) => assert!(running_as_root),
            Some(DaemonResponse::Error { code, .. }) => {
                assert!(!running_as_root);
                assert_eq!(code, acpalius_core::ipc::ErrorCode::Refused);
            }
            other => panic!("unexpected answer: {other:?}"),
        }

        drop((reader, write));
        stop.send(()).unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn refuses_to_replace_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.sock");
        fs::write(&path, "data").unwrap();
        assert!(bind(&path, 0).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "data");
    }
}
