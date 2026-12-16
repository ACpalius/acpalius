//! The file manager over the IPC protocol, with the real helper process. There
//! is no root here, so the helper runs as the current user.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use acpalius_core::db::{self, panel};
use acpalius_core::files::{FileAction, FilePath};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode, read_message, write_message};
use acpalius_core::models::{
    CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind, SiteStatus,
};
use acpalius_core::validation::{DomainName, SiteId, SiteUser};
use acpalius_daemon::dispatch::Dispatcher;
use acpalius_daemon::files::Helper;
use acpalius_daemon::ipc_server::serve_connection;
use acpalius_daemon::layout::Layout;
use acpalius_daemon::system::SystemRunner;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};

struct Daemon {
    dir: tempfile::TempDir,
    dispatcher: Arc<Dispatcher<SystemRunner>>,
    site: SiteId,
}

async fn daemon() -> Daemon {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let new = NewSite {
        domain: DomainName::parse("app.example.com").unwrap(),
        site_user: SiteUser::parse("site_1").unwrap(),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(512, 100).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (site, _) = panel::create_site(&pool, &new).await.unwrap();
    panel::set_site_status(&pool, site, SiteStatus::Active)
        .await
        .unwrap();
    let layout = Layout {
        sites_root: dir.path().display().to_string(),
        ..Layout::default()
    };
    std::fs::create_dir(dir.path().join("site_1")).unwrap();
    let helper = Helper {
        program: env!("CARGO_BIN_EXE_acpalius-daemon").into(),
        as_site_user: false,
    };
    let dispatcher = Dispatcher::new(pool, layout, SystemRunner::default()).with_helper(helper);
    Daemon {
        dir,
        dispatcher: Arc::new(dispatcher),
        site,
    }
}

impl Daemon {
    /// Sends one request with its bytes, returns the answer and its bytes.
    async fn call(
        &self,
        site_id: SiteId,
        action: FileAction,
        body: Vec<u8>,
    ) -> (DaemonResponse, Vec<u8>) {
        let (client, server) = tokio::io::duplex(8 * 1024);
        let dispatcher = self.dispatcher.clone();
        let served = tokio::spawn(async move {
            serve_connection(server, dispatcher.as_ref(), Duration::from_secs(10)).await
        });
        let (read, mut write) = tokio::io::split(client);
        let request = DaemonRequest::Files {
            site_id,
            action,
            body_len: body.len() as u64,
        };
        let sent = tokio::spawn(async move {
            write_message(&mut write, &request).await.unwrap();
            write.write_all(&body).await.unwrap();
            write
        });
        let mut read = BufReader::new(read);
        let response: DaemonResponse = read_message(&mut read).await.unwrap().unwrap();
        let mut bytes = Vec::new();
        read.read_to_end(&mut bytes).await.unwrap();
        drop(sent.await.unwrap());
        served.await.unwrap().unwrap();
        (response, bytes)
    }
}

fn path(text: &str) -> FilePath {
    FilePath::parse(text).unwrap()
}

#[tokio::test]
async fn a_large_file_goes_up_and_comes_back() {
    let daemon = daemon().await;
    let content: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();

    let write = FileAction::Write {
        path: path("big.bin"),
    };
    let (response, _) = daemon.call(daemon.site, write, content.clone()).await;
    assert_eq!(response, DaemonResponse::Files { body_len: 0 });

    let read = FileAction::Read {
        path: path("big.bin"),
    };
    let (response, bytes) = daemon.call(daemon.site, read, Vec::new()).await;
    assert_eq!(
        response,
        DaemonResponse::Files {
            body_len: 3_000_000
        }
    );
    assert!(bytes == content);
}

#[tokio::test]
async fn refusals_come_back_with_their_reason() {
    let daemon = daemon().await;
    let missing = FileAction::Read {
        path: path("nothing"),
    };
    let (response, _) = daemon.call(daemon.site, missing, Vec::new()).await;
    assert!(matches!(
        response,
        DaemonResponse::Error {
            code: ErrorCode::NotFound,
            ..
        }
    ));

    // A refused upload is still read to its end.
    let bad = FileAction::Write {
        path: path("no/such/folder/a"),
    };
    let (response, _) = daemon.call(daemon.site, bad, vec![1; 500_000]).await;
    assert!(matches!(response, DaemonResponse::Error { .. }));

    let unknown = SiteId::new(99).unwrap();
    let list = FileAction::List { path: path("") };
    let (response, _) = daemon.call(unknown, list, Vec::new()).await;
    assert!(matches!(
        response,
        DaemonResponse::Error {
            code: ErrorCode::NotFound,
            ..
        }
    ));
    drop(daemon.dir);
}
