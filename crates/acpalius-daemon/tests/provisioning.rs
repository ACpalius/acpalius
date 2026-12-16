//! A fresh server to a configured site, over the IPC protocol, with the system
//! commands recorded instead of run.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::db;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, read_message, write_message};
use acpalius_core::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind};
use acpalius_core::validation::{DomainName, SiteUser};
use acpalius_daemon::dispatch::Dispatcher;
use acpalius_daemon::ipc_server::serve_connection;
use acpalius_daemon::layout::Layout;
use acpalius_daemon::system::{CommandOutput, CommandRunner};
use tokio::io::BufReader;

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<String>>>);

impl CommandRunner for Recorder {
    async fn run_input(&self, program: &str, args: &[&str], _: &str) -> io::Result<CommandOutput> {
        self.run(program, args).await
    }

    async fn run(&self, program: &str, args: &[&str]) -> io::Result<CommandOutput> {
        self.0
            .lock()
            .unwrap()
            .push(format!("{program} {}", args.join(" ")));
        Ok(CommandOutput {
            stdout: String::new(),
            success: true,
            stderr: String::new(),
        })
    }
}

#[tokio::test]
async fn a_fresh_server_can_host_a_laravel_site() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let layout = Layout {
        sites_root: root.join("srv").display().to_string(),
        log_root: root.join("log").display().to_string(),
        openresty_conf: root.join("nginx.conf"),
        vhost_dir: root.join("sites"),
        pool_dir: root.join("php"),
        unit_dir: root.join("systemd"),
        sshd_dropin: root.join("sshd_config.d/acpalius-sftp.conf"),
        ssh_keys_dir: root.join("keys"),
        redis_dir: root.join("redis"),
        base_dir: root.join("base"),
        quota_dir: root.join("quotas"),
        logrotate_dir: root.join("logrotate"),
        site_limits_map: root.join("site-limits.map"),
        backup_work: root.join("backup-work"),
        backup_downloads: root.join("backup-downloads"),
        backup_dir: root.join("backup"),
        acme_dir: root.join("acme"),
        access_dir: root.join("access"),
        varnishd: root.join("no-varnishd"),
        mariadb_conf: root.join("mariadb.cnf"),
        postgresql_etc: root.join("postgresql"),
        panel_dir: root.join("panel"),
        web_dropin: root.join("web.service.d/listen.conf"),
        nft_conf: root.join("nftables.conf"),
        secret_key: root.join("secret.key"),
        root: root.to_path_buf(),
        ..Layout::default()
    };

    let pool = db::connect(&root.join("state.db")).await.unwrap();
    let site_id = db::insert_site(
        &pool,
        &NewSite {
            domain: DomainName::parse("shop.example.com").unwrap(),
            site_user: SiteUser::parse("site_1").unwrap(),
            framework: Framework::Laravel,
            kind: SiteKind::Php,
            php_version: PhpVersion::Php84,
            runtime_mode: RuntimeMode::Fpm,
            limits: CageLimits::new(512, 100).unwrap(),
            redis_enabled: false,
            varnish_enabled: false,
        },
    )
    .await
    .unwrap();

    let recorder = Recorder::default();
    let dispatcher = Dispatcher::new(pool, layout.clone(), recorder.clone());
    let (client, server) = tokio::io::duplex(4096);
    let serving =
        tokio::spawn(
            async move { serve_connection(server, &dispatcher, Duration::from_secs(5)).await },
        );
    let (read, mut write) = tokio::io::split(client);
    let mut reader = BufReader::new(read);

    for (request, expected) in [
        (
            DaemonRequest::ApplyServerConfig,
            DaemonResponse::ServerConfigured,
        ),
        (
            DaemonRequest::ApplyCage { site_id },
            DaemonResponse::Applied { site_id },
        ),
        (
            DaemonRequest::ApplyVhost { site_id },
            DaemonResponse::Applied { site_id },
        ),
    ] {
        write_message(&mut write, &request).await.unwrap();
        let response: Option<DaemonResponse> = read_message(&mut reader).await.unwrap();
        assert_eq!(response, Some(expected), "{request:?}");
    }
    drop((reader, write));
    serving.await.unwrap().unwrap();

    // The vhost writer accepted the main config that the server step generated.
    assert!(layout.vhost_dir.join("site_1.conf").exists());
    assert!(layout.pool_dir.join("site_1.conf").exists());
    assert!(layout.unit_dir.join("acpalius-fpm-site_1.service").exists());
    let calls = recorder.0.lock().unwrap().clone();
    assert!(calls.iter().any(|c| c.starts_with("getent passwd site_1")));
}
