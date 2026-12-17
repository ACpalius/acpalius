//! The panel's update page: what it shows and what it may ask the daemon.

#![cfg(unix)]
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::admin::{UpdateAction, UpdateInfo};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_daemon::ipc_server::{Handler, serve_connection};
use axum::http::StatusCode;
use common::{App, Login};
use tokio::net::UnixListener;

#[derive(Default)]
struct Daemon(Mutex<Vec<UpdateAction>>);

impl Handler for Daemon {
    async fn handle(&self, request: DaemonRequest) -> DaemonResponse {
        match request {
            DaemonRequest::Update { action } => {
                self.0.lock().unwrap().push(action);
                DaemonResponse::Update {
                    info: UpdateInfo {
                        version: "1.1.0".to_owned(),
                        latest: (action == UpdateAction::Check).then(|| "v9.9.9".to_owned()),
                        checked: action == UpdateAction::Check,
                        running: false,
                        log: "<b>built</b>".to_owned(),
                    },
                }
            }
            _ => DaemonResponse::Done,
        }
    }
}

async fn panel() -> (App, Login, Arc<Daemon>) {
    let app = App::new().await;
    let login = app.login().await;
    let listener = UnixListener::bind(&app.socket).unwrap();
    let daemon = Arc::new(Daemon::default());
    let handler = daemon.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let handler = handler.clone();
            tokio::spawn(async move {
                serve_connection(stream, handler.as_ref(), Duration::from_secs(10))
                    .await
                    .unwrap();
            });
        }
    });
    (app, login, daemon)
}

#[tokio::test]
async fn the_page_shows_the_version_and_asks_only_when_told_to() {
    let (app, login, daemon) = panel().await;
    let page = app.get("/admin/instance/update", Some(&login)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("1.1.0"));
    assert!(!page.body.contains("v9.9.9"));
    // The log is text, never markup.
    assert!(!page.body.contains("<b>built</b>"));
    let page = app
        .get("/admin/instance/update?check=1", Some(&login))
        .await;
    assert!(page.body.contains("v9.9.9"));
    assert_eq!(
        *daemon.0.lock().unwrap(),
        [UpdateAction::Status, UpdateAction::Check]
    );
}

#[tokio::test]
async fn starting_needs_the_form_token() {
    let (app, login, daemon) = panel().await;
    let forged = app
        .post("/admin/instance/update", Some(&login), &[("_csrf", "no")])
        .await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER);
    assert!(daemon.0.lock().unwrap().is_empty());
    let reply = app.submit("/admin/instance/update", &login, &[]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(*daemon.0.lock().unwrap(), [UpdateAction::Start]);
}

#[tokio::test]
async fn nobody_signed_out_reaches_it() {
    let (app, _login, daemon) = panel().await;
    let page = app.get("/admin/instance/update", None).await;
    assert_ne!(page.status, StatusCode::OK);
    assert!(daemon.0.lock().unwrap().is_empty());
}
