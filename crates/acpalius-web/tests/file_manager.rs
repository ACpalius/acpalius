//! The file manager's requests against a stand-in daemon that does the real
//! file operations in a temporary folder.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acpalius_core::files::FileAction;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::validation::SiteId;
use acpalius_daemon::files::ops::{self, FileError, Output};
use acpalius_daemon::ipc_server::{FileReply, Handler, serve_connection};
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{App, HOST, Login};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::UnixListener;

struct Folder(PathBuf);

impl Handler for Folder {
    async fn handle(&self, _: DaemonRequest) -> DaemonResponse {
        DaemonResponse::Error {
            code: ErrorCode::Unsupported,
            message: "files only".into(),
        }
    }

    async fn files(
        &self,
        _: SiteId,
        action: FileAction,
        body: &mut (dyn AsyncRead + Unpin + Send),
        body_len: u64,
    ) -> FileReply {
        let mut bytes = Vec::new();
        body.read_to_end(&mut bytes).await.unwrap();
        match ops::perform(&self.0, &action, &mut Cursor::new(bytes), body_len) {
            Ok(output) => {
                let mut content = Vec::new();
                match output {
                    Output::Empty => {}
                    Output::Bytes(found) => content = found,
                    Output::File(mut file, _) => {
                        file.read_to_end(&mut content).unwrap();
                    }
                }
                FileReply::Done {
                    len: content.len() as u64,
                    body: Box::new(Cursor::new(content)),
                }
            }
            Err(error) => FileReply::Failed {
                code: match error {
                    FileError::NotFound => ErrorCode::NotFound,
                    FileError::Exists => ErrorCode::Conflict,
                    FileError::Refused(_) => ErrorCode::Refused,
                    FileError::Io(_) => ErrorCode::Internal,
                },
                message: error.to_string(),
            },
        }
    }
}

struct Files {
    app: App,
    login: Login,
    site: tempfile::TempDir,
}

impl Files {
    async fn new() -> Self {
        let app = App::new().await;
        let login = app.login().await;
        let fields = [
            ("domain", "example.com"),
            ("framework", "generic"),
            ("php_version", "8.3"),
            ("memory_limit_mb", "256"),
            ("cpu_quota_pct", "100"),
        ];
        app.submit("/sites", &login, &fields).await;
        let site = tempfile::tempdir().unwrap();
        fs::create_dir(site.path().join("current")).unwrap();
        let listener = UnixListener::bind(&app.socket).unwrap();
        let folder = Arc::new(Folder(site.path().to_owned()));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let folder = folder.clone();
                tokio::spawn(async move {
                    serve_connection(stream, folder.as_ref(), Duration::from_secs(10))
                        .await
                        .unwrap();
                });
            }
        });
        Self { app, login, site }
    }

    fn request(&self, method: &str, uri: &str, body: Vec<u8>) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, HOST)
            .header(header::COOKIE, &self.login.cookie)
            .header(header::CONTENT_LENGTH, body.len())
            .header("x-csrf-token", &self.login.csrf)
            .body(Body::from(body))
            .unwrap()
    }

    async fn op(&self, json: &str) -> StatusCode {
        let request = self.request("POST", "/sites/1/fs/op", json.as_bytes().to_vec());
        self.app.send(request).await.status
    }
}

#[tokio::test]
async fn a_file_is_uploaded_listed_and_downloaded_as_an_attachment() {
    let files = Files::new().await;
    // Larger than the limit other requests have.
    let content = "<script>alert(1)</script>\n".repeat(20_000);
    let upload = files.request(
        "PUT",
        "/sites/1/fs/file?path=current/page%20one.html",
        content.clone().into_bytes(),
    );
    let reply = files.app.send(upload).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let stored = fs::read_to_string(files.site.path().join("current/page one.html")).unwrap();
    assert_eq!(stored, content);

    let list = files
        .app
        .get("/sites/1/fs/list?path=current", Some(&files.login))
        .await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(list.body.contains("\"page one.html\""), "{}", list.body);

    let download = files
        .app
        .get(
            "/sites/1/fs/file?path=current/page%20one.html",
            Some(&files.login),
        )
        .await;
    assert_eq!(download.body, content);
    // Never shown as a page of the panel.
    assert_eq!(download.header("content-type"), "application/octet-stream");
    assert_eq!(
        download.header("content-disposition"),
        "attachment; filename*=UTF-8''page%20one.html"
    );
}

#[tokio::test]
async fn changes_reach_the_disk_and_refusals_keep_their_reason() {
    let files = Files::new().await;
    let status = files.op(r#"{"kind":"mkdir","path":"current/a"}"#).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(files.site.path().join("current/a").is_dir());
    assert_eq!(
        files.op(r#"{"kind":"mkdir","path":"current/a"}"#).await,
        StatusCode::CONFLICT
    );
    let status = files
        .op(r#"{"kind":"rename","from":"current/none","to":"current/b"}"#)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    std::os::unix::fs::symlink("/etc", files.site.path().join("current/out")).unwrap();
    let reply = files
        .app
        .get("/sites/1/fs/list?path=current/out", Some(&files.login))
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}
