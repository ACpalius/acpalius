//! `rebuild-all` and `health`, run as the real binary against a stand-in
//! daemon on a temporary socket.

#![cfg(unix)]
// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

use acpalius_core::admin::{ServiceDetail, ServiceRef};
use acpalius_core::db::{self, accounts, config};
use acpalius_core::ipc::{
    DaemonRequest, DaemonResponse, RebuildReport, SiteRebuild, read_message, write_message,
};
use acpalius_core::metrics::SystemInfo;
use acpalius_core::validation::Username;
use tokio::io::BufReader;
use tokio::net::UnixListener;

fn run(database: &Path, socket: &Path, command: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_acpalius-cli"))
        .arg("--db")
        .arg(database)
        .arg("--socket")
        .arg(socket)
        .arg(command)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn service(service: ServiceRef, unit: &str, state: &str) -> ServiceDetail {
    ServiceDetail {
        service,
        unit: unit.into(),
        state: state.into(),
        pid: 1,
        memory_mb: None,
        uptime_secs: None,
        actions: Vec::new(),
    }
}

fn info(used: u64) -> SystemInfo {
    SystemInfo {
        os: "Ubuntu".into(),
        kernel: "6".into(),
        hostname: "h".into(),
        uptime_secs: 1,
        ipv4: None,
        ipv6: None,
        cpu_model: "cpu".into(),
        cores: 2,
        ram_mb: 2048,
        swap_mb: 0,
        disk_total_mb: 100,
        disk_used_mb: used,
        ssd: true,
        timezone: "UTC".into(),
        ..SystemInfo::default()
    }
}

/// Answers `connections` requests, one per connection, from `answer`; returns
/// the requests it saw.
fn stand_in(
    socket: &Path,
    connections: usize,
    answer: impl Fn(&DaemonRequest) -> DaemonResponse + Send + 'static,
) -> std::thread::JoinHandle<Vec<DaemonRequest>> {
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = UnixListener::from_std(listener).unwrap();
            let mut seen = Vec::new();
            for _ in 0..connections {
                let Ok(accepted) =
                    tokio::time::timeout(std::time::Duration::from_secs(20), listener.accept())
                        .await
                else {
                    break;
                };
                let (stream, _) = accepted.unwrap();
                let mut stream = BufReader::new(stream);
                let Some(request) = read_message::<_, DaemonRequest>(&mut stream).await.unwrap()
                else {
                    continue;
                };
                write_message(&mut stream, &answer(&request)).await.unwrap();
                seen.push(request);
            }
            seen
        })
    })
}

#[tokio::test]
async fn rebuild_all_asks_the_daemon_and_lists_every_site() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("daemon.sock");
    let daemon = stand_in(&socket, 1, |_| DaemonResponse::Rebuilt {
        report: RebuildReport {
            server_error: None,
            sites: vec![SiteRebuild {
                site_user: "site_1".into(),
                domain: "example.com".into(),
                error: None,
            }],
        },
    });

    let output = run(&dir.path().join("state.db"), &socket, "rebuild-all");

    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{stdout}{}", text(&output.stderr));
    assert!(stdout.contains("server settings: rebuilt"), "{stdout}");
    assert!(stdout.contains("example.com (site_1): rebuilt"), "{stdout}");
    assert_eq!(daemon.join().unwrap(), vec![DaemonRequest::RebuildAll]);
}

#[tokio::test]
async fn rebuild_all_fails_when_a_site_failed_but_still_lists_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("daemon.sock");
    let daemon = stand_in(&socket, 1, |_| DaemonResponse::Rebuilt {
        report: RebuildReport {
            server_error: None,
            sites: vec![
                SiteRebuild {
                    site_user: "site_1".into(),
                    domain: "a.example".into(),
                    error: Some("openresty rejected the new configuration".into()),
                },
                SiteRebuild {
                    site_user: "site_2".into(),
                    domain: "b.example".into(),
                    error: None,
                },
            ],
        },
    });

    let output = run(&dir.path().join("state.db"), &socket, "rebuild-all");

    assert!(!output.status.success());
    let stdout = text(&output.stdout);
    assert!(stdout.contains("a.example (site_1): FAILED: openresty rejected"));
    assert!(stdout.contains("b.example (site_2): rebuilt"));
    assert!(text(&output.stderr).contains("1 of the things to rebuild failed"));
    daemon.join().unwrap();
}

#[tokio::test]
async fn rebuild_all_without_a_daemon_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let output = run(
        &dir.path().join("state.db"),
        &dir.path().join("none.sock"),
        "rebuild-all",
    );
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("is acpalius-daemon running?"));
}

#[tokio::test]
async fn health_reports_all_four_checks_and_passes_on_a_sound_server() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");
    db::connect(&database).await.unwrap().close().await;
    let socket = dir.path().join("daemon.sock");
    let daemon = stand_in(&socket, 3, |request| match request {
        DaemonRequest::Ping => DaemonResponse::Pong {
            version: "9.9.9".into(),
        },
        DaemonRequest::Services => DaemonResponse::Services {
            services: vec![
                service(ServiceRef::Openresty, "openresty.service", "active"),
                service(ServiceRef::Daemon, "acpalius-daemon.service", "active"),
                service(ServiceRef::Web, "acpalius-web.service", "active"),
            ],
        },
        _ => DaemonResponse::SystemInfo { info: info(40) },
    });

    let output = run(&database, &socket, "health");

    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{stdout}{}", text(&output.stderr));
    for line in [
        "[OK  ] daemon",
        "version 9.9.9",
        "[OK  ] state.db",
        "[OK  ] services",
        "3 of 3 running",
        "[OK  ] disk",
        "40% used",
        "Healthy.",
    ] {
        assert!(stdout.contains(line), "{line} missing in {stdout}");
    }
    assert_eq!(daemon.join().unwrap().len(), 3);
}

#[tokio::test]
async fn health_without_a_daemon_still_checks_the_database_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");
    db::connect(&database).await.unwrap().close().await;

    let output = run(&database, &dir.path().join("none.sock"), "health");

    assert!(!output.status.success());
    let stdout = text(&output.stdout);
    assert!(stdout.contains("[FAIL] daemon"), "{stdout}");
    assert!(stdout.contains("[OK  ] state.db"), "{stdout}");
    assert!(stdout.contains("Not healthy."), "{stdout}");
}

#[tokio::test]
async fn health_fails_on_a_missing_database() {
    let dir = tempfile::tempdir().unwrap();
    let output = run(
        &dir.path().join("missing.db"),
        &dir.path().join("none.sock"),
        "health",
    );
    assert!(!output.status.success());
    assert!(text(&output.stdout).contains("[FAIL] state.db"));
}

#[tokio::test]
async fn setup_token_is_printed_stored_hashed_and_refused_once_somebody_exists() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");
    let socket = dir.path().join("none.sock");

    let output = run(&database, &socket, "setup-token");
    assert!(output.status.success(), "{}", text(&output.stderr));
    let token = text(&output.stdout).trim().to_owned();
    assert_eq!(token.len(), 64, "{token}");
    let pool = db::connect(&database).await.unwrap();
    assert!(accounts::setup_token_matches(&pool, &token).await.unwrap());
    let stored = config::setting(&pool, "setup_token").await.unwrap();
    assert_ne!(stored.as_deref(), Some(token.as_str()));

    accounts::create_user(&pool, &Username::parse("owner").unwrap(), "!")
        .await
        .unwrap();
    pool.close().await;
    let output = run(&database, &socket, "setup-token");
    assert!(!output.status.success());
    assert!(text(&output.stdout).is_empty());
}
