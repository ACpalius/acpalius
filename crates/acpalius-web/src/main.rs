//! `acpalius-web`: the panel, run as the unprivileged user `acpalius-web`.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use acpalius_core::db;
use acpalius_core::statefile::STATE_DB;
use acpalius_web::config::{ConfigError, DEFAULT_LISTEN, parse_listen, runs_as_root};
use acpalius_web::installed::Installed;
use acpalius_web::ipc_client::DEFAULT_SOCKET;
use acpalius_web::peer::{Guard, refuse_site_users};
use acpalius_web::security::DirectTls;
use acpalius_web::serve::serve;
use acpalius_web::state::AppState;
use acpalius_web::tls::{self, TlsListener};
use axum::middleware;
use axum::{Extension, Router};
use tokio_rustls::TlsAcceptor;

/// Where the installer puts the panel's own certificate.
const TLS_DIR: &str = "/etc/acpalius/panel-tls";

/// TLS for a panel that faces the network. On loopback OpenResty does it. A
/// certificate that cannot be read leaves plain HTTP, so that nobody is locked
/// out of their server, and says so loudly.
fn network_tls(listen: SocketAddr) -> Option<TlsAcceptor> {
    if listen.ip().is_loopback() {
        return None;
    }
    let directory = PathBuf::from(env_or("ACPALIUS_TLS_DIR", TLS_DIR));
    match tls::acceptor(&directory) {
        Ok(acceptor) => Some(acceptor),
        Err(error) => {
            tracing::error!(%error, "the panel is reachable over plain HTTP: run the installer again");
            None
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum WebError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Db(#[from] db::DbError),
    #[error(transparent)]
    Auth(#[from] acpalius_core::auth::AuthError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

#[cfg(unix)]
async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};

    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        }
        Err(error) => {
            tracing::warn!(%error, "cannot listen for SIGTERM");
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

#[cfg(not(unix))]
async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
}

/// Only Linux can tell who owns a connection, and only Linux hosts sites.
fn restrict(router: Router, guard: Option<&Guard>) -> Router {
    match guard {
        Some(guard) => router.layer(middleware::from_fn_with_state(
            guard.clone(),
            refuse_site_users,
        )),
        None => router,
    }
}

/// The addresses the administrator gave the server, for a server behind NAT.
async fn public_addresses(pool: &sqlx::SqlitePool) -> Result<Vec<IpAddr>, db::DbError> {
    let set = db::config::setting(pool, "server_ip").await?;
    Ok(set
        .as_deref()
        .unwrap_or_default()
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|part| part.parse().ok())
        .collect())
}

#[tokio::main]
async fn run() -> Result<(), WebError> {
    // Only Linux has this file; elsewhere there is no root to refuse.
    if std::fs::read_to_string("/proc/self/status").is_ok_and(|status| runs_as_root(&status)) {
        return Err(ConfigError::Root.into());
    }
    let listen = parse_listen(&env_or("ACPALIUS_WEB_LISTEN", DEFAULT_LISTEN))?;
    let database = PathBuf::from(env_or("ACPALIUS_STATE_DB", STATE_DB));
    let socket = PathBuf::from(env_or("ACPALIUS_SOCKET", DEFAULT_SOCKET));

    let pool = db::open_existing(&database).await?;
    let installed = Installed::detect(Path::new("/"));
    tracing::info!(?installed, "optional services");
    let public = public_addresses(&pool).await?;
    let state = AppState::new(pool, socket)?.with_installed(installed);
    tokio::spawn(acpalius_web::watch_releases(state.clone()));
    let router = acpalius_web::router(state);
    let listener = tokio::net::TcpListener::bind(listen).await?;
    // Port 0 would leave the table lookup with the wrong port.
    let server = listener.local_addr()?;
    let guard = cfg!(target_os = "linux").then(|| Guard {
        server,
        public: public.into(),
    });
    let router = restrict(router, guard.as_ref());
    let acceptor = network_tls(listen);
    tracing::info!(%listen, tls = acceptor.is_some(), "acpalius-web listening");
    let Some(acceptor) = acceptor else {
        serve(listener, router, guard, shutdown()).await;
        return Ok(());
    };
    let router = router.layer(Extension(DirectTls));
    let listener = TlsListener::new(listener, acceptor)?;
    serve(listener, router, guard, shutdown()).await;
    Ok(())
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "acpalius-web failed");
            ExitCode::FAILURE
        }
    }
}
