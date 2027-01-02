//! The Logs tab against a stand-in daemon that reads real files the way the
//! daemon does: web logs from a root folder, PHP logs through the file helper.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::io::Cursor;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acpalius_core::auth;
use acpalius_core::db::{accounts, panel};
use acpalius_core::files::FileAction;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::models::{Role, SiteCountLimit, SiteStatus};
use acpalius_core::validation::{SiteId, Username};
use acpalius_daemon::files::{logs, ops};
use acpalius_daemon::ipc_server::{FileReply, Handler, serve_connection};
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};
use tokio::io::AsyncRead;
use tokio::net::UnixListener;

struct Disk {
    web: PathBuf,
    site: PathBuf,
}

impl Handler for Disk {
    async fn handle(&self, _: DaemonRequest) -> DaemonResponse {
        DaemonResponse::Error {
            code: ErrorCode::Unsupported,
            message: "logs only".into(),
        }
    }

    async fn files(
        &self,
        _: SiteId,
        action: FileAction,
        _: &mut (dyn AsyncRead + Unpin + Send),
        _: u64,
    ) -> FileReply {
        if let FileAction::LogClear { source } = &action {
            let folder = if source.is_web_server() {
                &self.web
            } else {
                &self.site.join("logs")
            };
            logs::clear(folder, *source).unwrap();
            return FileReply::Done {
                len: 0,
                body: Box::new(Cursor::new(Vec::new())),
            };
        }
        let FileAction::Log { request } = &action else {
            panic!("only logs");
        };
        let result = if request.source.is_web_server() {
            logs::read(&self.web, request).map(String::into_bytes)
        } else {
            match ops::perform(&self.site, &action, &mut Cursor::new(Vec::new()), 0) {
                Ok(ops::Output::Bytes(bytes)) => Ok(bytes),
                Ok(_) => panic!("text expected"),
                Err(error) => Err(error),
            }
        };
        match result {
            Ok(bytes) => FileReply::Done {
                len: bytes.len() as u64,
                body: Box::new(Cursor::new(bytes)),
            },
            Err(error) => FileReply::Failed {
                code: match error {
                    ops::FileError::NotFound => ErrorCode::NotFound,
                    ops::FileError::Refused(_) => ErrorCode::Refused,
                    _ => ErrorCode::Internal,
                },
                message: error.to_string(),
            },
        }
    }
}

struct Fixture {
    app: App,
    admin: Login,
    manager: Login,
    web: PathBuf,
    php: PathBuf,
    _dir: tempfile::TempDir,
}

fn site(id: i64) -> SiteId {
    SiteId::new(id).unwrap()
}

async fn fixture() -> Fixture {
    let app = App::new().await;
    let admin = app.login().await;
    for domain in ["mine.example.com", "other.example.com"] {
        let fields = [
            ("domain", domain),
            ("framework", "generic"),
            ("php_version", "8.3"),
            ("memory_limit_mb", "256"),
            ("cpu_quota_pct", "100"),
        ];
        app.submit("/sites", &admin, &fields).await;
    }
    for id in 1..=2 {
        panel::set_site_status(&app.pool, site(id), SiteStatus::Active)
            .await
            .unwrap();
    }
    let hash = auth::hash_password(PASSWORD).unwrap();
    accounts::create_account(
        &app.pool,
        &Username::parse("helper").unwrap(),
        &hash,
        Role::SiteManager,
        &[site(1)],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
    let reply = app.attempt("helper", PASSWORD, "").await;
    let cookie = reply
        .header("set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let login = Login {
        cookie,
        csrf: String::new(),
    };
    let page = app.get("/account", Some(&login)).await;
    let csrf = page
        .body
        .split("name=\"_csrf\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned();
    let manager = Login { csrf, ..login };

    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let web = base.join("web");
    let site_dir = base.join("home");
    fs::create_dir_all(&web).unwrap();
    fs::create_dir_all(site_dir.join("logs")).unwrap();
    let php = site_dir.join("logs");
    let disk = Arc::new(Disk {
        web: web.clone(),
        site: site_dir,
    });
    let listener = UnixListener::bind(&app.socket).unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let disk = disk.clone();
            tokio::spawn(async move {
                let _ = serve_connection(stream, disk.as_ref(), Duration::from_secs(10)).await;
            });
        }
    });
    Fixture {
        app,
        admin,
        manager,
        web,
        php,
        _dir: dir,
    }
}

fn numbered(prefix: &str, count: usize) -> String {
    (1..=count).map(|n| format!("{prefix} {n}\n")).collect()
}

#[tokio::test]
async fn the_last_hundred_lines_are_shown_by_default() {
    let f = fixture().await;
    fs::write(f.web.join("access.log"), numbered("GET /page", 300)).unwrap();
    let page = f.app.get("/sites/1/logs", Some(&f.admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("GET /page 300") && page.body.contains("GET /page 201"));
    assert!(!page.body.contains("GET /page 200\n"));
    for part in [
        "acp-log",
        "source=php-error",
        "source=error",
        "source=php-fpm",
        "/logs/download?source=access",
    ] {
        assert!(page.body.contains(part), "{part}");
    }
    let more = f.app.get("/sites/1/logs?lines=250", Some(&f.admin)).await;
    assert!(more.body.contains("GET /page 51\n"));
    assert!(!more.body.contains("GET /page 50\n"));
    let most = f.app.get("/sites/1/logs?lines=500", Some(&f.admin)).await;
    assert!(most.body.contains("GET /page 1\n"));
    // Anything else is the default, not a way to ask for more.
    for lines in ["1000", "0", "-5", "abc", "99999999999"] {
        let page = f
            .app
            .get(&format!("/sites/1/logs?lines={lines}"), Some(&f.admin))
            .await;
        assert!(!page.body.contains("GET /page 200\n"), "{lines}");
    }
}

#[tokio::test]
async fn each_source_reads_its_own_file() {
    let f = fixture().await;
    fs::write(f.web.join("access.log"), "access line\n").unwrap();
    fs::write(f.web.join("error.log"), "web error line\n").unwrap();
    fs::write(f.php.join("php-fpm.log"), "fpm line\n").unwrap();
    fs::write(f.php.join("php-error.log"), "php error line\n").unwrap();
    for (source, wanted) in [
        ("access", "access line"),
        ("error", "web error line"),
        ("php-fpm", "fpm line"),
        ("php-error", "php error line"),
    ] {
        let page = f
            .app
            .get(&format!("/sites/1/logs?source={source}"), Some(&f.admin))
            .await;
        assert!(page.body.contains(wanted), "{source}");
        let others = [
            "access line",
            "web error line",
            "fpm line",
            "php error line",
        ];
        for other in others.iter().filter(|other| **other != wanted) {
            assert!(!page.body.contains(other), "{source} shows {other}");
        }
    }
    // A path in place of a name is just an unknown name.
    let page = f
        .app
        .get("/sites/1/logs?source=../../etc/passwd", Some(&f.admin))
        .await;
    assert!(page.body.contains("access line") && !page.body.contains("root:"));
}

#[tokio::test]
async fn a_filter_is_plain_text() {
    let f = fixture().await;
    fs::write(
        f.web.join("access.log"),
        "GET /a 200\nPOST /b 500\nget /c 404\nGET /d.* 200\n",
    )
    .unwrap();
    let page = f.app.get("/sites/1/logs?q=POST", Some(&f.admin)).await.body;
    assert!(page.contains("POST /b 500") && !page.contains("GET /a 200"));
    let page = f.app.get("/sites/1/logs?q=.*", Some(&f.admin)).await.body;
    assert!(page.contains("GET /d.* 200") && !page.contains("POST /b"));
    // A filter that is not accepted is not applied, and the page says so.
    let page = f
        .app
        .get(
            &format!("/sites/1/logs?q={}", "a".repeat(101)),
            Some(&f.admin),
        )
        .await
        .body;
    assert!(page.contains("filter was not used") && page.contains("POST /b 500"));
    let page = f.app.get("/sites/1/logs?q=%00", Some(&f.admin)).await.body;
    assert!(page.contains("filter was not used"));
}

#[tokio::test]
async fn log_text_is_escaped_and_cannot_move_the_cursor() {
    let f = fixture().await;
    fs::write(
        f.web.join("access.log"),
        "<script>alert(1)</script>\n\u{1b}[2Jgone\n",
    )
    .unwrap();
    let page = f.app.get("/sites/1/logs", Some(&f.admin)).await.body;
    assert!(!page.contains("<script>alert(1)"));
    // Escaped, in whichever spelling the template engine uses.
    assert!(
        page.contains("alert(1)") && (page.contains("&lt;script") || page.contains("&#60;script"))
    );
    assert!(!page.contains('\u{1b}'));
}

#[tokio::test]
async fn the_log_alone_can_be_fetched_and_refreshed_on_a_timer() {
    let f = fixture().await;
    fs::write(f.web.join("access.log"), "hello\n").unwrap();
    let part = f
        .app
        .get("/sites/1/logs/view?source=access&auto=5", Some(&f.admin))
        .await;
    assert_eq!(part.status, StatusCode::OK);
    assert!(!part.body.contains("<html") && part.body.contains("id=\"log-view\""));
    assert!(part.body.contains("hx-trigger=\"every 5s\""));
    assert!(part.body.contains("auto=5"));
    // Only the offered intervals count.
    let part = f.app.get("/sites/1/logs/view?auto=1", Some(&f.admin)).await;
    assert!(!part.body.contains("hx-trigger"));
    let part = f.app.get("/sites/1/logs/view", Some(&f.admin)).await;
    assert!(!part.body.contains("hx-trigger"));
}

#[tokio::test]
async fn a_download_is_an_attachment_of_plain_text() {
    let f = fixture().await;
    fs::write(f.web.join("access.log"), numbered("row", 1000)).unwrap();
    let reply = f
        .app
        .get("/sites/1/logs/download?source=access", Some(&f.admin))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        reply
            .header("content-disposition")
            .starts_with("attachment; filename=\"")
    );
    assert!(
        reply
            .header("content-disposition")
            .ends_with("access.log\"")
    );
    assert!(reply.header("content-type").starts_with("text/plain"));
    assert_eq!(reply.header("x-content-type-options"), "nosniff");
    assert!(reply.body.ends_with("row 1000\n"));
    // More than a page holds, never more than the limit.
    assert!(reply.body.lines().count() > 500);
    assert!(reply.body.len() <= 512 * 1024);
    let reply = f
        .app
        .get(
            "/sites/1/logs/download?source=access&q=row%2099",
            Some(&f.admin),
        )
        .await;
    assert_eq!(reply.body.lines().count(), 11);
}

#[tokio::test]
async fn a_huge_log_is_cut_to_the_limit() {
    let f = fixture().await;
    let line = format!("{}\n", "x".repeat(2000));
    fs::write(f.web.join("access.log"), line.repeat(3000)).unwrap();
    let reply = f
        .app
        .get("/sites/1/logs/download?source=access", Some(&f.admin))
        .await;
    assert!(reply.body.len() <= 512 * 1024 && reply.body.len() > 400 * 1024);
}

#[tokio::test]
async fn a_log_that_is_not_there_yet_says_so() {
    let f = fixture().await;
    let page = f
        .app
        .get("/sites/1/logs?source=php-error", Some(&f.admin))
        .await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("not been written yet"));
    let reply = f
        .app
        .get("/sites/1/logs/download?source=php-error", Some(&f.admin))
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_link_in_place_of_a_log_is_never_followed() {
    let f = fixture().await;
    let secret = f._dir.path().join("secret.txt");
    fs::write(&secret, "top secret\n").unwrap();
    symlink(&secret, f.php.join("php-error.log")).unwrap();
    symlink(&secret, f.web.join("error.log")).unwrap();
    for source in ["php-error", "error"] {
        let page = f
            .app
            .get(&format!("/sites/1/logs?source={source}"), Some(&f.admin))
            .await;
        assert!(!page.body.contains("top secret"), "{source}");
        assert!(page.body.contains("cannot be read"), "{source}");
        let reply = f
            .app
            .get(
                &format!("/sites/1/logs/download?source={source}"),
                Some(&f.admin),
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{source}");
        assert!(!reply.body.contains("top secret"));
    }
}

#[tokio::test]
async fn without_the_daemon_the_page_still_opens() {
    let app = App::new().await;
    let admin = app.login().await;
    let fields = [
        ("domain", "mine.example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    app.submit("/sites", &admin, &fields).await;
    let page = app.get("/sites/1/logs", Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("daemon may be unavailable"));
}

#[tokio::test]
async fn a_manager_reads_the_logs_of_their_site_only() {
    let f = fixture().await;
    fs::write(f.web.join("access.log"), "mine\n").unwrap();
    for uri in [
        "/sites/1/logs",
        "/sites/1/logs/view",
        "/sites/1/logs/download",
    ] {
        assert_eq!(
            f.app.get(uri, Some(&f.manager)).await.status,
            StatusCode::OK,
            "{uri}"
        );
    }
    for uri in [
        "/sites/2/logs",
        "/sites/2/logs/view",
        "/sites/2/logs/download",
        "/sites/2/logs?source=php-error",
        "/sites/2/logs/download?source=access",
    ] {
        assert_eq!(
            f.app.get(uri, Some(&f.manager)).await.status,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
    }
    assert_eq!(
        f.app.get("/sites/1/logs", None).await.status,
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn a_log_can_be_cleared_and_only_that_one() {
    let f = fixture().await;
    fs::write(f.web.join("access.log"), "access line\n").unwrap();
    fs::write(f.web.join("access.log.1"), "older\n").unwrap();
    fs::write(f.php.join("php-error.log"), "php error line\n").unwrap();
    for source in ["access", "php-error"] {
        let reply = f
            .app
            .submit("/sites/1/logs/clear", &f.admin, &[("source", source)])
            .await;
        assert_eq!(
            reply.header("location"),
            format!("/sites/1/logs?source={source}&done=1")
        );
    }
    assert_eq!(fs::read_to_string(f.web.join("access.log")).unwrap(), "");
    assert_eq!(fs::read_to_string(f.php.join("php-error.log")).unwrap(), "");
    assert!(!f.web.join("access.log.1").exists());
    // No path can be named.
    let reply = f
        .app
        .submit(
            "/sites/1/logs/clear",
            &f.admin,
            &[("source", "../../etc/passwd")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}
