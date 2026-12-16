//! A panel over a temporary database, driven without a network socket.

#![allow(dead_code, clippy::unwrap_used)]

use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use acpalius_core::auth;
use acpalius_core::db::{self, accounts};
use acpalius_core::validation::Username;
use acpalius_web::installed::Installed;
use acpalius_web::state::AppState;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use sqlx::sqlite::SqlitePool;
use tower::ServiceExt;

pub const PASSWORD: &str = "correct horse battery";
pub const HOST: &str = "127.0.0.1:8870";

pub struct App {
    pub router: Router,
    pub pool: SqlitePool,
    pub secret: String,
    /// Where the panel looks for the daemon.
    pub socket: std::path::PathBuf,
    /// Where prepared backup downloads are looked for.
    pub downloads: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }
}

pub struct Login {
    pub cookie: String,
    pub csrf: String,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

pub fn encode(fields: &[(&str, &str)]) -> String {
    serde_urlencoded::to_string(fields).unwrap()
}

impl App {
    pub async fn new() -> Self {
        Self::with_installed(Installed::default()).await
    }

    /// A fresh panel nobody has made an account on yet.
    pub async fn without_accounts() -> Self {
        Self::build(Installed::default(), false).await
    }

    pub async fn with_installed(installed: Installed) -> Self {
        Self::build(installed, true).await
    }

    async fn build(installed: Installed, with_admin: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
        let secret = auth::new_totp_secret().unwrap();
        if with_admin {
            let hash = auth::hash_password(PASSWORD).unwrap();
            // Two factor on, so the code path is exercised by every login.
            let id = accounts::create_user(&pool, &Username::parse("admin").unwrap(), &hash)
                .await
                .unwrap();
            accounts::set_pending_totp(&pool, id, &secret)
                .await
                .unwrap();
            accounts::enable_totp(&pool, id, 0, "none").await.unwrap();
        }
        let socket = dir.path().join("daemon.sock");
        let state = AppState::new(pool.clone(), socket.clone())
            .unwrap()
            .with_backup_downloads(dir.path().join("downloads"))
            .with_installed(installed);
        Self {
            router: acpalius_web::router(state),
            pool,
            secret,
            socket,
            downloads: dir.path().join("downloads"),
            _dir: dir,
        }
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        self.send_from("127.0.0.1:40000", request).await
    }

    pub async fn send_from(&self, peer: &str, mut request: Request<Body>) -> Reply {
        let peer: SocketAddr = peer.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        if !request.headers().contains_key(header::HOST) {
            request
                .headers_mut()
                .insert(header::HOST, HOST.parse().unwrap());
        }
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        Reply {
            status,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }

    pub async fn get(&self, uri: &str, login: Option<&Login>) -> Reply {
        let mut request = Request::get(uri);
        if let Some(login) = login {
            request = request.header(header::COOKIE, &login.cookie);
        }
        self.send(request.body(Body::empty()).unwrap()).await
    }

    pub async fn post(&self, uri: &str, login: Option<&Login>, fields: &[(&str, &str)]) -> Reply {
        let mut request =
            Request::post(uri).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(login) = login {
            request = request.header(header::COOKIE, &login.cookie);
        }
        self.send(request.body(Body::from(encode(fields))).unwrap())
            .await
    }

    /// Posts a form of a logged in page, CSRF token included.
    pub async fn submit(&self, uri: &str, login: &Login, fields: &[(&str, &str)]) -> Reply {
        let mut all = vec![("_csrf", login.csrf.as_str())];
        all.extend_from_slice(fields);
        self.post(uri, Some(login), &all).await
    }

    pub async fn attempt(&self, username: &str, password: &str, code: &str) -> Reply {
        self.post(
            "/login",
            None,
            &[
                ("username", username),
                ("password", password),
                ("code", code),
            ],
        )
        .await
    }

    /// A panel whose administrator never turned two factor on.
    pub async fn without_two_factor() -> Self {
        let app = Self::new().await;
        let user = accounts::find_user(&app.pool, "admin")
            .await
            .unwrap()
            .unwrap();
        accounts::disable_totp(&app.pool, user.id).await.unwrap();
        app
    }

    pub async fn login(&self) -> Login {
        let code = auth::totp_code(&self.secret, now()).unwrap();
        let reply = self.attempt("admin", PASSWORD, &code).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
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
        let page = self.get("/", Some(&login)).await;
        let csrf = page
            .body
            .split("name=\"_csrf\" value=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        Login { csrf, ..login }
    }
}
