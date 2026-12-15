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

#[tokio::test]
async fn the_editor_gets_text_but_not_binary_or_oversized_files() {
    let files = Files::new().await;
    let root = files.site.path();
    fs::write(root.join("a.txt"), "héllo\n").unwrap();
    fs::write(root.join("b.bin"), b"ab\0cd").unwrap();
    fs::write(root.join("latin.txt"), b"caf\xe9").unwrap();
    fs::write(
        root.join("big.txt"),
        vec![b'x'; usize::try_from(acpalius_core::files::MAX_EDIT_BYTES).unwrap() + 1],
    )
    .unwrap();
    let get = |name: &'static str| {
        let files = &files;
        async move {
            let reply = files
                .app
                .get(&format!("/sites/1/fs/text?path={name}"), Some(&files.login))
                .await;
            assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
            serde_json::from_str::<serde_json::Value>(&reply.body).unwrap()
        }
    };
    assert_eq!(get("a.txt").await["text"], "héllo\n");
    assert_eq!(get("b.bin").await["error"], "binary");
    assert_eq!(get("latin.txt").await["error"], "binary");
    assert_eq!(get("big.txt").await["error"], "too_large");
}

#[tokio::test]
async fn a_syntax_check_does_not_save() {
    let files = Files::new().await;
    let request = files.request(
        "POST",
        "/sites/1/fs/check?path=conf.json",
        b"{\"a\": ".to_vec(),
    );
    let reply = files.app.send(request).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let report: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(report["checked"], true);
    assert_eq!(report["issues"].as_array().unwrap().len(), 1);
    assert!(!files.site.path().join("conf.json").exists());
    // Without the token, as from another site's page, nothing is read.
    let mut request = files.request("POST", "/sites/1/fs/check?path=conf.json", b"{}".to_vec());
    request.headers_mut().remove("x-csrf-token");
    assert_eq!(files.app.send(request).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_search_returns_hits_and_refuses_empty_text() {
    let files = Files::new().await;
    fs::write(
        files.site.path().join("current/readme.txt"),
        "find the NEEDLE\n",
    )
    .unwrap();
    let reply = files
        .app
        .get(
            "/sites/1/fs/search?q=needle&content=true",
            Some(&files.login),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("current/readme.txt"), "{}", reply.body);
    for bad in ["q=", "q=%0A", "q=a&path=../x"] {
        let reply = files
            .app
            .get(&format!("/sites/1/fs/search?{bad}"), Some(&files.login))
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn an_upload_name_is_made_safe_and_changes_are_audited() {
    let files = Files::new().await;
    let upload = files.request(
        "PUT",
        "/sites/1/fs/file?path=current/a%5Cb%0Ac.txt",
        b"x".to_vec(),
    );
    assert_eq!(files.app.send(upload).await.status, StatusCode::BAD_REQUEST);
    // Control characters are refused by the path itself; a backslash is not
    // a separator on this host and is replaced.
    let upload = files.request(
        "PUT",
        "/sites/1/fs/file?path=current/a%5Cb.txt",
        b"x".to_vec(),
    );
    assert_eq!(files.app.send(upload).await.status, StatusCode::NO_CONTENT);
    assert!(files.site.path().join("current/a_b.txt").is_file());

    files.op(r#"{"kind":"mkdir","path":"current/d"}"#).await;
    files
        .op(r#"{"kind":"chmod","path":"current/d","mode":493,"recursive":true,"scope":"dirs"}"#)
        .await;
    files
        .op(r#"{"kind":"delete","paths":["current/a_b.txt"]}"#)
        .await;
    let entries = acpalius_core::db::audit::latest(&files.app.pool, 20)
        .await
        .unwrap();
    let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
    for wanted in ["files.write", "files.chmod", "files.delete"] {
        assert!(actions.contains(&wanted), "{wanted} missing in {actions:?}");
    }
    // A plain mkdir is not worth an entry.
    assert!(!actions.contains(&"files.mkdir"));
}

#[tokio::test]
async fn unpacking_answers_with_the_count_and_a_refused_one_with_its_reason() {
    use std::io::Write;

    let files = Files::new().await;
    let root = files.site.path();
    let mut zip = zip::ZipWriter::new(fs::File::create(root.join("x.zip")).unwrap());
    zip.start_file("a.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"12345").unwrap();
    zip.finish().unwrap();
    fs::create_dir(root.join("out")).unwrap();
    let request = files.request(
        "POST",
        "/sites/1/fs/op",
        br#"{"kind":"extract","path":"x.zip","to":"out"}"#.to_vec(),
    );
    let reply = files.app.send(request).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let report: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(
        (report["files"].as_u64(), report["bytes"].as_u64()),
        (Some(1), Some(5))
    );
    // Protected folders cannot be deleted from the panel.
    fs::create_dir(root.join("htdocs")).unwrap();
    assert_eq!(
        files.op(r#"{"kind":"delete","paths":["htdocs"]}"#).await,
        StatusCode::FORBIDDEN
    );
    assert!(root.join("htdocs").is_dir());
}
