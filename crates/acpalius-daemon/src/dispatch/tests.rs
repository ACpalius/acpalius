use super::*;
use crate::testutil::{MockRunner, layout};
use acpalius_core::db;
use acpalius_core::ipc::ErrorCode;
use acpalius_core::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind};
use acpalius_core::service_settings::{
    MARIADB_SETTING, MariadbSettings, OPENRESTY_SETTING, OpenrestySettings, PostgresqlSettings,
    REDIS_SETTING, RedisPolicy, RedisSettings,
};
use acpalius_core::validation::{DomainName, SiteId};

/// For the tests of the modules beside this one.
pub(super) async fn dispatcher_for_tests(
    runner: MockRunner,
    mode: RuntimeMode,
) -> (tempfile::TempDir, Dispatcher<MockRunner>, SiteId) {
    dispatcher(runner, mode).await
}

async fn dispatcher(
    runner: MockRunner,
    mode: RuntimeMode,
) -> (tempfile::TempDir, Dispatcher<MockRunner>, SiteId) {
    let (dir, layout) = layout();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let id = db::insert_site(
        &pool,
        &NewSite {
            domain: DomainName::parse("example.com").unwrap(),
            site_user: SiteUser::parse("site_1").unwrap(),
            framework: Framework::Laravel,
            kind: SiteKind::Php,
            php_version: PhpVersion::Php84,
            runtime_mode: mode,
            limits: CageLimits::new(256, 50).unwrap(),
            redis_enabled: false,
            varnish_enabled: false,
        },
    )
    .await
    .unwrap();
    (dir, Dispatcher::new(pool, layout, runner), id)
}

fn code(response: DaemonResponse) -> Option<ErrorCode> {
    match response {
        DaemonResponse::Error { code, .. } => Some(code),
        _ => None,
    }
}

#[tokio::test]
async fn ping_reports_the_version() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    assert_eq!(
        dispatcher.handle(DaemonRequest::Ping).await,
        DaemonResponse::Pong {
            version: env!("CARGO_PKG_VERSION").into()
        }
    );
}

#[tokio::test]
async fn a_static_site_gets_a_vhost_and_an_account_but_no_php_service() {
    let (dir, dispatcher, id) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    sqlx::query("UPDATE sites SET kind = 'static'")
        .execute(&dispatcher.pool)
        .await
        .unwrap();
    for request in [
        DaemonRequest::ApplyVhost { site_id: id },
        DaemonRequest::ApplyCage { site_id: id },
    ] {
        assert_eq!(
            dispatcher.handle(request).await,
            DaemonResponse::Applied { site_id: id }
        );
    }
    let vhost = std::fs::read_to_string(dir.path().join("sites/site_1.conf")).unwrap();
    assert!(!vhost.contains("fastcgi_pass"));
    assert!(
        !dir.path()
            .join("systemd/acpalius-fpm-site_1.service")
            .exists()
    );
    let calls = dispatcher.runner.calls();
    assert!(
        calls.iter().any(|call| call.contains("useradd")),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .all(|call| !call.contains("acpalius-fpm-site_1"))
    );
}

#[tokio::test]
async fn applies_vhost_and_cage_from_the_database() {
    let (dir, dispatcher, id) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    for request in [
        DaemonRequest::ApplyVhost { site_id: id },
        DaemonRequest::ApplyCage { site_id: id },
    ] {
        assert_eq!(
            dispatcher.handle(request).await,
            DaemonResponse::Applied { site_id: id }
        );
    }
    assert!(dir.path().join("sites/site_1.conf").exists());
    assert!(
        dir.path()
            .join("systemd/acpalius-fpm-site_1.service")
            .exists()
    );
}

#[tokio::test]
async fn failures_map_to_error_codes() {
    let (_dir, ok, id) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let site_id = SiteId::new(404).unwrap();
    let missing = ok.handle(DaemonRequest::ApplyVhost { site_id }).await;
    assert_eq!(code(missing), Some(ErrorCode::NotFound));

    let (_dir2, rejecting, _) =
        dispatcher(MockRunner::failing("openresty -t"), RuntimeMode::Fpm).await;
    let rejected = rejecting
        .handle(DaemonRequest::ApplyVhost { site_id: id })
        .await;
    assert_eq!(code(rejected), Some(ErrorCode::ConfigRejected));

    let (_dir3, franken, _) = dispatcher(MockRunner::default(), RuntimeMode::FrankenPhp).await;
    let unsupported = franken
        .handle(DaemonRequest::ApplyCage { site_id: id })
        .await;
    assert_eq!(code(unsupported), Some(ErrorCode::Unsupported));
}

#[tokio::test]
async fn openresty_settings_are_written_and_kept_in_state_db() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let settings = OpenrestySettings::new(128, true, 30, 2048).unwrap();
    let reply = dispatcher
        .handle(DaemonRequest::SetOpenrestySettings {
            settings: settings.clone(),
        })
        .await;
    assert_eq!(reply, DaemonResponse::Done);

    let text = std::fs::read_to_string(&dispatcher.layout.openresty_conf).unwrap();
    for line in [
        "client_max_body_size 128m;",
        "keepalive_timeout 30;",
        "worker_connections 2048;",
        "gzip on;",
    ] {
        assert!(text.contains(line), "{line} missing in {text}");
    }
    let stored: OpenrestySettings = dispatcher.stored_settings(OPENRESTY_SETTING).await;
    assert_eq!(stored, settings);
}

#[tokio::test]
async fn openresty_settings_the_server_rejects_are_not_kept() {
    let (_dir, dispatcher, _) =
        dispatcher(MockRunner::failing("openresty -t"), RuntimeMode::Fpm).await;
    let settings = OpenrestySettings::new(128, true, 30, 2048).unwrap();
    let reply = dispatcher
        .handle(DaemonRequest::SetOpenrestySettings { settings })
        .await;
    assert_eq!(code(reply), Some(ErrorCode::ServiceConfigRejected));
    let text = std::fs::read_to_string(&dispatcher.layout.openresty_conf).unwrap_or_default();
    assert!(!text.contains("128m"), "{text}");
    let stored: OpenrestySettings = dispatcher.stored_settings(OPENRESTY_SETTING).await;
    assert_eq!(stored, OpenrestySettings::default());
}

#[tokio::test]
async fn the_next_server_configuration_uses_the_stored_openresty_settings() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let settings = OpenrestySettings::new(256, false, 10, 4096).unwrap();
    dispatcher
        .store(
            OPENRESTY_SETTING,
            &serde_json::to_string(&settings).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        dispatcher.handle(DaemonRequest::ApplyServerConfig).await,
        DaemonResponse::ServerConfigured
    );
    let text = std::fs::read_to_string(&dispatcher.layout.openresty_conf).unwrap();
    assert!(text.contains("client_max_body_size 256m;"), "{text}");
}

#[tokio::test]
async fn mariadb_settings_need_mariadb() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let reply = dispatcher
        .handle(DaemonRequest::SetMariadbSettings {
            settings: MariadbSettings::default(),
        })
        .await;
    assert_eq!(code(reply), Some(ErrorCode::Unsupported));
}

#[tokio::test]
async fn mariadb_settings_survive_a_change_of_profile() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let root = &dispatcher.layout.root;
    for (file, text) in [
        ("proc/meminfo", "MemTotal: 8388608 kB\n"),
        ("usr/sbin/mariadbd", ""),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let settings = MariadbSettings::new(Some(321), None, None, false, 2).unwrap();
    assert_eq!(
        dispatcher
            .handle(DaemonRequest::SetMariadbSettings { settings })
            .await,
        DaemonResponse::Done
    );
    assert_eq!(
        dispatcher
            .handle(DaemonRequest::ApplyDbProfile {
                profile: acpalius_core::models::Profile::HighTraffic
            })
            .await,
        DaemonResponse::Done
    );
    let text = std::fs::read_to_string(&dispatcher.layout.mariadb_conf).unwrap();
    assert!(text.contains("max_connections = 321"), "{text}");
    assert!(text.contains("Profile high_traffic"), "{text}");
}

#[tokio::test]
async fn a_lost_mariadb_file_is_written_again_from_state_db() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let root = &dispatcher.layout.root;
    for (file, text) in [
        ("proc/meminfo", "MemTotal: 8388608 kB\n"),
        ("usr/sbin/mariadbd", ""),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    // Nothing stored: nothing to restore.
    dispatcher.restore_mariadb_settings().await.unwrap();
    assert!(!dispatcher.layout.mariadb_conf.exists());

    let settings = MariadbSettings::new(Some(250), None, None, false, 2).unwrap();
    dispatcher
        .store(MARIADB_SETTING, &serde_json::to_string(&settings).unwrap())
        .await
        .unwrap();
    dispatcher.restore_mariadb_settings().await.unwrap();
    let text = std::fs::read_to_string(&dispatcher.layout.mariadb_conf).unwrap();
    assert!(text.contains("max_connections = 250"), "{text}");

    // A file that is there is left alone: no restart on every start.
    std::fs::write(&dispatcher.layout.mariadb_conf, "mine").unwrap();
    dispatcher.restore_mariadb_settings().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&dispatcher.layout.mariadb_conf).unwrap(),
        "mine"
    );
}

#[tokio::test]
async fn postgresql_settings_need_postgresql() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let reply = dispatcher
        .handle(DaemonRequest::SetPostgresqlSettings {
            settings: PostgresqlSettings::default(),
        })
        .await;
    assert_eq!(code(reply), Some(ErrorCode::Unsupported));
}

#[tokio::test]
async fn postgresql_settings_are_kept_and_survive_a_profile_and_a_lost_file() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let root = &dispatcher.layout.root;
    for (file, text) in [
        ("proc/meminfo", "MemTotal: 8388608 kB\n"),
        ("usr/lib/postgresql/16/bin/postgres", ""),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let file = dispatcher
        .layout
        .postgresql_etc
        .join("16/main/conf.d/99-acpalius.conf");
    // Nothing stored: nothing to restore.
    dispatcher.restore_postgresql_settings().await.unwrap();
    assert!(!file.exists());

    let settings = PostgresqlSettings::new(Some(222), None, None, Some(300)).unwrap();
    assert_eq!(
        dispatcher
            .handle(DaemonRequest::SetPostgresqlSettings { settings })
            .await,
        DaemonResponse::Done
    );
    assert_eq!(
        dispatcher
            .handle(DaemonRequest::ApplyDbProfile {
                profile: acpalius_core::models::Profile::HighTraffic
            })
            .await,
        DaemonResponse::Done
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("max_connections = 222"), "{text}");
    assert!(text.contains("Profile high_traffic"), "{text}");

    std::fs::remove_file(&file).unwrap();
    dispatcher.restore_postgresql_settings().await.unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("log_min_duration_statement = 300"), "{text}");
    // A file that is there is left alone.
    std::fs::write(&file, "mine").unwrap();
    dispatcher.restore_postgresql_settings().await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
}

async fn with_redis(dispatcher: &Dispatcher<MockRunner>, id: SiteId) {
    sqlx::query(
        "UPDATE sites SET redis_enabled = 1, redis_memory_mb = 64, status = 'active' WHERE id = ?",
    )
    .bind(id.get())
    .execute(&dispatcher.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn redis_settings_reach_the_config_of_every_site_with_redis() {
    let (_dir, dispatcher, id) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    with_redis(&dispatcher, id).await;
    let settings = RedisSettings::new(RedisPolicy::Noeviction, 120, Some(200)).unwrap();
    assert_eq!(
        dispatcher
            .handle(DaemonRequest::SetRedisSettings {
                settings: settings.clone(),
            })
            .await,
        DaemonResponse::Done
    );
    let text = std::fs::read_to_string(dispatcher.layout.redis_dir.join("site_1.conf")).unwrap();
    for line in [
        "maxmemory-policy noeviction",
        "timeout 120",
        "maxclients 200",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
    let stored: RedisSettings = dispatcher.stored_settings(REDIS_SETTING).await;
    assert_eq!(stored, settings);
}

#[tokio::test]
async fn redis_settings_a_site_cannot_start_with_are_not_kept() {
    let (_dir, dispatcher, id) = dispatcher(
        MockRunner::failing("restart acpalius-redis-site_1"),
        RuntimeMode::Fpm,
    )
    .await;
    with_redis(&dispatcher, id).await;
    let settings = RedisSettings::new(RedisPolicy::Noeviction, 120, None).unwrap();
    let reply = dispatcher
        .handle(DaemonRequest::SetRedisSettings { settings })
        .await;
    assert!(code(reply).is_some());
    assert_eq!(dispatcher.redis.settings(), RedisSettings::default());
    let stored: RedisSettings = dispatcher.stored_settings(REDIS_SETTING).await;
    assert_eq!(stored, RedisSettings::default());
    assert!(!dispatcher.layout.redis_dir.join("site_1.conf").exists());
}

#[tokio::test]
async fn the_stored_redis_settings_are_loaded_with_the_server_configuration() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let settings = RedisSettings::new(RedisPolicy::AllkeysLru, 0, None).unwrap();
    dispatcher
        .store(REDIS_SETTING, &serde_json::to_string(&settings).unwrap())
        .await
        .unwrap();
    dispatcher.handle(DaemonRequest::ApplyServerConfig).await;
    assert_eq!(dispatcher.redis.settings(), settings);
}

async fn with_nft(dispatcher: &Dispatcher<MockRunner>) {
    let path = dispatcher.layout.root.join("usr/sbin/nft");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "").unwrap();
}

#[tokio::test]
async fn a_firewall_policy_is_kept_while_the_firewall_is_off_and_loaded_with_it() {
    use acpalius_core::admin::FirewallChange;
    use acpalius_core::firewall_policy::{FirewallPolicy, Preset};
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    with_nft(&dispatcher).await;
    let policy = FirewallPolicy::preset(Preset::Maximum, Vec::new());
    let reply = dispatcher
        .handle(DaemonRequest::SetFirewallPolicy {
            policy: policy.clone(),
        })
        .await;
    assert_eq!(reply, DaemonResponse::Done);
    // Off: nothing was loaded, but the choice is remembered.
    assert!(!dispatcher.layout.nft_conf.exists());
    match dispatcher.handle(DaemonRequest::FirewallStatus).await {
        DaemonResponse::Firewall { status } => assert_eq!(status.policy, policy),
        other => panic!("{other:?}"),
    }
    let reply = dispatcher
        .handle(DaemonRequest::ManageFirewall {
            change: FirewallChange::Enable,
        })
        .await;
    assert_eq!(reply, DaemonResponse::Done);
    let text = std::fs::read_to_string(&dispatcher.layout.nft_conf).unwrap();
    assert!(text.contains("icmp type echo-request drop"), "{text}");
}

#[tokio::test]
async fn the_firewall_keeps_the_panel_port_open_until_the_panel_has_a_domain() {
    use acpalius_core::admin::FirewallChange;
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    with_nft(&dispatcher).await;
    let enable = DaemonRequest::ManageFirewall {
        change: FirewallChange::Enable,
    };
    assert_eq!(dispatcher.handle(enable).await, DaemonResponse::Done);
    let text = std::fs::read_to_string(&dispatcher.layout.nft_conf).unwrap();
    assert!(text.contains("8870"), "{text}");
    // It is shown as fixed: nobody can close the port they sign in through.
    match dispatcher.handle(DaemonRequest::FirewallStatus).await {
        DaemonResponse::Firewall { status } => {
            assert!(status.fixed.iter().any(|rule| rule.port == 8870));
        }
        other => panic!("{other:?}"),
    }

    // With a domain the panel listens on loopback: no reason to keep it open.
    dispatcher
        .store(
            acpalius_core::admin::PANEL_DOMAIN_SETTING,
            "panel.example.com",
        )
        .await
        .unwrap();
    dispatcher.restore_firewall().await;
    let text = std::fs::read_to_string(&dispatcher.layout.nft_conf).unwrap();
    assert!(!text.contains("8870"), "{text}");
}

#[tokio::test]
async fn a_firewall_policy_the_server_rejects_is_not_kept() {
    use acpalius_core::firewall_policy::{FirewallPolicy, Preset};
    let (_dir, dispatcher, _) = dispatcher(MockRunner::failing("nft -c"), RuntimeMode::Fpm).await;
    with_nft(&dispatcher).await;
    dispatcher.store("firewall_enabled", "1").await.unwrap();
    let reply = dispatcher
        .handle(DaemonRequest::SetFirewallPolicy {
            policy: FirewallPolicy::preset(Preset::Medium, Vec::new()),
        })
        .await;
    assert!(code(reply).is_some());
    match dispatcher.handle(DaemonRequest::FirewallStatus).await {
        DaemonResponse::Firewall { status } => assert_eq!(status.policy, FirewallPolicy::default()),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_cloudflare_token_is_removed_for_its_own_account_only() {
    use acpalius_core::db::{accounts, cloudflare};
    use acpalius_core::validation::Username;
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let mut ids = Vec::new();
    for name in ["alice", "bobby"] {
        let name = Username::parse(name).unwrap();
        let id = accounts::create_user(&dispatcher.pool, &name, "hash")
            .await
            .unwrap();
        cloudflare::save(&dispatcher.pool, id, "sealed", "abcd")
            .await
            .unwrap();
        ids.push(id);
    }
    let answer = dispatcher
        .handle(DaemonRequest::SetCloudflareToken {
            user_id: ids[0],
            token: None,
        })
        .await;
    assert_eq!(answer, DaemonResponse::Done);
    assert!(
        cloudflare::account(&dispatcher.pool, ids[0])
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        cloudflare::account(&dispatcher.pool, ids[1])
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn a_cloudflare_token_for_an_unknown_account_is_refused() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let answer = dispatcher
        .handle(DaemonRequest::SetCloudflareToken {
            user_id: 4242,
            token: None,
        })
        .await;
    assert_eq!(code(answer), Some(ErrorCode::Rejected));
}

mod certificates {
    use super::*;
    use acpalius_core::certificate::{ChainPem, PrivateKeyPem};
    use acpalius_core::db::certificates as store;

    const BODY: &str = "MIIBszCCAVmgAwIBAgIUQ0lQZ2V0QW55dGhpbmdIZXJlMDEwDQYJKoZIhvcNAQEL";

    fn chain() -> ChainPem {
        ChainPem::parse(&format!(
            "-----BEGIN CERTIFICATE-----\n{BODY}\n-----END CERTIFICATE-----\n"
        ))
        .unwrap()
    }

    fn key() -> PrivateKeyPem {
        PrivateKeyPem::parse(&format!(
            "-----BEGIN PRIVATE KEY-----\n{BODY}\n-----END PRIVATE KEY-----\n"
        ))
        .unwrap()
    }

    fn printed() -> String {
        format!(
            "notBefore=Jan  1 00:00:00 2020 GMT\nnotAfter=Jan  1 00:00:00 2099 GMT\nissuer=CN = Test CA\nsha256 Fingerprint={}\n",
            ["AB"; 32].join(":")
        )
    }

    fn openssl(from_key: &str) -> MockRunner {
        MockRunner::answering(&[
            ("-startdate", &printed()),
            ("-checkhost", "Hostname example.com does match certificate"),
            ("-pubkey", "PUB"),
            ("-pubout", from_key),
        ])
    }

    async fn ready(runner: MockRunner) -> (tempfile::TempDir, Dispatcher<MockRunner>, SiteId) {
        let (dir, dispatcher, id) = dispatcher(runner, RuntimeMode::Fpm).await;
        panel::set_site_status(&dispatcher.pool, id, SiteStatus::Active)
            .await
            .unwrap();
        (dir, dispatcher, id)
    }

    fn install(site_id: SiteId) -> DaemonRequest {
        DaemonRequest::InstallCertificate {
            site_id,
            chain: chain(),
            key: key(),
        }
    }

    fn vhost(dir: &tempfile::TempDir) -> String {
        std::fs::read_to_string(dir.path().join("sites/site_1.conf")).unwrap()
    }

    #[tokio::test]
    async fn an_installed_certificate_is_sealed_written_and_served() {
        let (dir, dispatcher, id) = ready(openssl("PUB")).await;
        assert_eq!(dispatcher.handle(install(id)).await, DaemonResponse::Done);
        let (chain_path, key_path) = dispatcher.layout.site_cert_files(id);
        assert!(
            std::fs::read_to_string(chain_path)
                .unwrap()
                .contains("CERTIFICATE")
        );
        assert!(
            std::fs::read_to_string(key_path)
                .unwrap()
                .contains("PRIVATE KEY")
        );
        assert!(vhost(&dir).contains("listen 443 ssl;"));
        let stored = store::material(&dispatcher.pool, id)
            .await
            .unwrap()
            .unwrap();
        assert!(!stored.sealed_key.contains("PRIVATE KEY") && !stored.sealed_key.contains(BODY));
        let info = store::installed(&dispatcher.pool, id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((info.source.as_str(), info.force_https), ("manual", false));
    }

    #[tokio::test]
    async fn a_key_that_does_not_fit_stores_nothing() {
        let (dir, dispatcher, id) = ready(openssl("OTHER")).await;
        let reply = dispatcher.handle(install(id)).await;
        assert_eq!(code(reply.clone()), Some(ErrorCode::Rejected));
        assert!(matches!(reply, DaemonResponse::Error { message, .. } if message == "ssl_key"));
        assert!(
            store::installed(&dispatcher.pool, id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(!dispatcher.layout.site_cert_files(id).0.exists());
        assert!(!vhost_exists(&dir));
    }

    fn vhost_exists(dir: &tempfile::TempDir) -> bool {
        dir.path().join("sites/site_1.conf").exists()
    }

    #[tokio::test]
    async fn a_vhost_openresty_refuses_leaves_no_certificate_behind() {
        let runner = openssl("PUB").and_failing_on("openresty -t");
        let (_dir, dispatcher, id) = ready(runner).await;
        let reply = dispatcher.handle(install(id)).await;
        assert_eq!(code(reply), Some(ErrorCode::ConfigRejected));
        assert!(
            store::installed(&dispatcher.pool, id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(!dispatcher.layout.site_cert_files(id).0.exists());
    }

    #[tokio::test]
    async fn removing_the_certificate_serves_the_site_over_http_again() {
        let (dir, dispatcher, id) = ready(openssl("PUB")).await;
        dispatcher.handle(install(id)).await;
        assert_eq!(
            dispatcher
                .handle(DaemonRequest::RemoveCertificate { site_id: id })
                .await,
            DaemonResponse::Done
        );
        assert!(!vhost(&dir).contains("443"));
        assert!(!dispatcher.layout.site_cert_files(id).0.exists());
        assert!(
            store::installed(&dispatcher.pool, id)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn https_is_forced_only_for_a_site_with_a_certificate() {
        let (dir, dispatcher, id) = ready(openssl("PUB")).await;
        let force = |enabled| DaemonRequest::SetForceHttps {
            site_id: id,
            enabled,
        };
        assert_eq!(
            code(dispatcher.handle(force(true)).await),
            Some(ErrorCode::NotFound)
        );
        dispatcher.handle(install(id)).await;
        assert_eq!(dispatcher.handle(force(true)).await, DaemonResponse::Done);
        assert!(vhost(&dir).contains("return 301 https://"));
        // A new certificate keeps the choice.
        dispatcher.handle(install(id)).await;
        assert!(vhost(&dir).contains("return 301 https://"));
        assert_eq!(dispatcher.handle(force(false)).await, DaemonResponse::Done);
        assert!(!vhost(&dir).contains("return 301"));
    }

    #[tokio::test]
    async fn a_site_that_is_not_set_up_takes_no_certificate() {
        let (_dir, dispatcher, id) = dispatcher(openssl("PUB"), RuntimeMode::Fpm).await;
        assert_eq!(
            code(dispatcher.handle(install(id)).await),
            Some(ErrorCode::Refused)
        );
    }

    #[tokio::test]
    async fn a_missing_certificate_file_is_written_again_from_state_db() {
        let (_dir, dispatcher, id) = ready(openssl("PUB")).await;
        dispatcher.handle(install(id)).await;
        let (chain_path, key_path) = dispatcher.layout.site_cert_files(id);
        let key_before = std::fs::read_to_string(&key_path).unwrap();
        std::fs::remove_file(&key_path).unwrap();
        assert!(!dispatcher.certificate_is_current(id).await.unwrap());
        dispatcher.ensure_certificate_files(id).await.unwrap();
        assert!(dispatcher.certificate_is_current(id).await.unwrap());
        assert_eq!(std::fs::read_to_string(key_path).unwrap(), key_before);
        assert!(chain_path.exists());
    }
}

mod dns {
    use super::*;
    use crate::testutil::Script;
    use acpalius_core::db::{accounts, cloudflare};
    use acpalius_core::dns::{CfId, DnsRecordInput, DnsType};
    use acpalius_core::validation::{DomainName, Username};
    use serde_json::{Value, json};

    fn hex(n: char) -> String {
        n.to_string().repeat(32)
    }

    fn ok(result: Value) -> (u16, Value) {
        (200, json!({ "success": true, "result": result }))
    }

    fn record_json(n: char, name: &str) -> Value {
        json!({ "id": hex(n), "type": "A", "name": name, "content": "203.0.113.7", "ttl": 1, "proxied": false })
    }

    /// A site `example.com`, an account with a sealed token, and a script.
    async fn ready(
        replies: Vec<(u16, Value)>,
        with_token: bool,
    ) -> (
        tempfile::TempDir,
        Dispatcher<MockRunner>,
        SiteId,
        i64,
        Arc<Script>,
    ) {
        let (dir, dispatcher, site) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
        let script = Arc::new(Script::new(replies));
        let dispatcher = dispatcher.with_cloudflare(script.clone());
        let user =
            accounts::create_user(&dispatcher.pool, &Username::parse("alice").unwrap(), "hash")
                .await
                .unwrap();
        if with_token {
            let sealed = crate::secrets::seal(&dispatcher.layout.secret_key, "tok-ALICE").unwrap();
            cloudflare::save(&dispatcher.pool, user, &sealed, "LICE")
                .await
                .unwrap();
        }
        (dir, dispatcher, site, user, script)
    }

    fn rejected(reply: DaemonResponse) -> Option<String> {
        match reply {
            DaemonResponse::Error {
                code: ErrorCode::Rejected,
                message,
            } => Some(message),
            _ => None,
        }
    }

    fn a_record(name: &str) -> DnsRecordInput {
        let domain = DomainName::parse("example.com").unwrap();
        DnsRecordInput::new(&domain, DnsType::A, name, "203.0.113.9", 1, false, None).unwrap()
    }

    #[tokio::test]
    async fn without_an_account_of_their_own_nothing_is_asked() {
        let (_dir, dispatcher, site, user, script) = ready(vec![], false).await;
        let reply = dispatcher
            .handle(DaemonRequest::DnsList {
                user_id: user,
                site_id: site,
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_no_token"));
        // Nobody else's token is borrowed.
        let other =
            accounts::create_user(&dispatcher.pool, &Username::parse("bobby").unwrap(), "h")
                .await
                .unwrap();
        let sealed = crate::secrets::seal(&dispatcher.layout.secret_key, "tok-BOBBY").unwrap();
        cloudflare::save(&dispatcher.pool, other, &sealed, "OBBY")
            .await
            .unwrap();
        let reply = dispatcher
            .handle(DaemonRequest::DnsList {
                user_id: user,
                site_id: site,
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_no_token"));
        assert!(script.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_records_come_from_the_zone_with_the_callers_token() {
        let replies = vec![
            ok(json!([{ "id": hex('a') }])),
            ok(json!([
                record_json('b', "www.example.com"),
                record_json('c', "other.org")
            ])),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let reply = dispatcher
            .handle(DaemonRequest::DnsList {
                user_id: user,
                site_id: site,
            })
            .await;
        let DaemonResponse::Dns { view } = reply else {
            panic!("no view");
        };
        assert_eq!(view.zone.name, "example.com");
        assert_eq!(view.records.len(), 1);
        assert!(
            script
                .asked
                .lock()
                .unwrap()
                .iter()
                .all(|call| call.3 == "tok-ALICE")
        );
    }

    #[tokio::test]
    async fn a_domain_outside_the_account_has_no_zone() {
        let (_dir, dispatcher, site, user, _) = ready(vec![ok(json!([]))], true).await;
        let reply = dispatcher
            .handle(DaemonRequest::DnsList {
                user_id: user,
                site_id: site,
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_no_zone"));
    }

    #[tokio::test]
    async fn a_record_is_created_in_the_zone() {
        let replies = vec![ok(json!([{ "id": hex('a') }])), ok(json!({}))];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let reply = dispatcher
            .handle(DaemonRequest::DnsSave {
                user_id: user,
                site_id: site,
                record_id: None,
                record: a_record("www"),
            })
            .await;
        assert_eq!(reply, DaemonResponse::Done);
        let asked = script.asked.lock().unwrap();
        assert_eq!(asked[1].1, format!("/zones/{}/dns_records", hex('a')));
    }

    #[tokio::test]
    async fn a_record_outside_the_domain_is_never_changed_or_deleted() {
        let foreign = record_json('b', "mail.example.org");
        let replies = vec![
            ok(json!([{ "id": hex('a') }])),
            ok(foreign.clone()),
            ok(json!([{ "id": hex('a') }])),
            ok(foreign.clone()),
            ok(json!([{ "id": hex('a') }])),
            ok(foreign),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let id = CfId::parse(&hex('b')).unwrap();
        for request in [
            DaemonRequest::DnsSave {
                user_id: user,
                site_id: site,
                record_id: Some(id.clone()),
                record: a_record("www"),
            },
            DaemonRequest::DnsDelete {
                user_id: user,
                site_id: site,
                record_id: id.clone(),
            },
            DaemonRequest::DnsProxy {
                user_id: user,
                site_id: site,
                record_id: id.clone(),
                proxied: true,
            },
        ] {
            let reply = dispatcher.handle(request).await;
            assert_eq!(rejected(reply).as_deref(), Some("dns_foreign"));
        }
        // Only reads went out: no change reached Cloudflare.
        let asked = script.asked.lock().unwrap();
        assert!(asked.iter().all(|call| call.0 == crate::dns::Method::Get));
    }

    #[tokio::test]
    async fn a_record_that_is_not_the_sites_own_is_refused_before_the_network() {
        let (_dir, dispatcher, site, user, script) = ready(vec![], true).await;
        let mut record = a_record("www");
        record.name = "victim.example.org".into();
        let reply = dispatcher
            .handle(DaemonRequest::DnsSave {
                user_id: user,
                site_id: site,
                record_id: None,
                record,
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_invalid"));
        assert!(script.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_record_is_deleted_and_the_proxy_switched() {
        let own = record_json('b', "www.example.com");
        let replies = vec![
            ok(json!([{ "id": hex('a') }])),
            ok(own.clone()),
            ok(json!({})),
            ok(json!([{ "id": hex('a') }])),
            ok(own),
            ok(json!({})),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let id = CfId::parse(&hex('b')).unwrap();
        let delete = DaemonRequest::DnsDelete {
            user_id: user,
            site_id: site,
            record_id: id.clone(),
        };
        assert_eq!(dispatcher.handle(delete).await, DaemonResponse::Done);
        let proxy = DaemonRequest::DnsProxy {
            user_id: user,
            site_id: site,
            record_id: id,
            proxied: true,
        };
        assert_eq!(dispatcher.handle(proxy).await, DaemonResponse::Done);
        let asked = script.asked.lock().unwrap();
        assert_eq!(asked[2].0, crate::dns::Method::Delete);
        assert_eq!(asked[5].0, crate::dns::Method::Patch);
    }
}

mod cfssl {
    use super::*;
    use crate::testutil::Script;
    use acpalius_core::cfssl::{CfSslMode, CfSslState, ChosenMode, OriginValidity};
    use acpalius_core::db::{accounts, certificates as store, cloudflare};
    use acpalius_core::validation::Username;
    use serde_json::{Value, json};

    const BODY: &str = "MIIBszCCAVmgAwIBAgIUQ0lQZ2V0QW55dGhpbmdIZXJlMDEwDQYJKoZIhvcNAQEL";

    fn hex(n: char) -> String {
        n.to_string().repeat(32)
    }

    fn ok(result: Value) -> (u16, Value) {
        (200, json!({ "success": true, "result": result }))
    }

    fn printed() -> String {
        format!(
            "notBefore=Jan  1 00:00:00 2020 GMT\nnotAfter=Jan  1 00:00:00 2099 GMT\nissuer=CN = CloudFlare Origin SSL ECC Certificate Authority\nsha256 Fingerprint={}\n",
            ["AB"; 32].join(":")
        )
    }

    fn openssl() -> MockRunner {
        MockRunner::answering(&[
            ("-startdate", &printed()),
            ("-checkhost", "Hostname example.com does match certificate"),
            ("-pubkey", "PUB"),
            ("-pubout", "PUB"),
        ])
    }

    async fn ready(
        replies: Vec<(u16, Value)>,
    ) -> (
        tempfile::TempDir,
        Dispatcher<MockRunner>,
        SiteId,
        i64,
        Arc<Script>,
    ) {
        let (dir, dispatcher, site) = dispatcher(openssl(), RuntimeMode::Fpm).await;
        panel::set_site_status(&dispatcher.pool, site, SiteStatus::Active)
            .await
            .unwrap();
        let script = Arc::new(Script::new(replies));
        let dispatcher = dispatcher.with_cloudflare(script.clone());
        let user = accounts::create_user(&dispatcher.pool, &Username::parse("alice").unwrap(), "h")
            .await
            .unwrap();
        let sealed = crate::secrets::seal(&dispatcher.layout.secret_key, "tok-ALICE").unwrap();
        cloudflare::save(&dispatcher.pool, user, &sealed, "LICE")
            .await
            .unwrap();
        (dir, dispatcher, site, user, script)
    }

    #[tokio::test]
    async fn the_mode_and_the_proxy_are_read_from_the_account_of_the_caller() {
        let proxied = json!({ "id": hex('b'), "type": "A", "name": "example.com", "content": "203.0.113.7", "ttl": 1, "proxied": true });
        let replies = vec![
            ok(json!([{ "id": hex('a') }])),
            ok(json!({ "value": "strict" })),
            ok(json!([proxied])),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies).await;
        let reply = dispatcher
            .handle(DaemonRequest::CfSslGet {
                user_id: user,
                site_id: site,
            })
            .await;
        assert_eq!(
            reply,
            DaemonResponse::CfSsl {
                state: CfSslState {
                    mode: CfSslMode::Strict,
                    proxied: true
                }
            }
        );
        assert!(
            script
                .asked
                .lock()
                .unwrap()
                .iter()
                .all(|call| call.3 == "tok-ALICE")
        );
    }

    #[tokio::test]
    async fn only_full_and_strict_can_be_set() {
        let replies = vec![ok(json!([{ "id": hex('a') }])), ok(json!({}))];
        let (_dir, dispatcher, site, user, script) = ready(replies).await;
        let set = DaemonRequest::CfSslSet {
            user_id: user,
            site_id: site,
            mode: ChosenMode::Strict,
        };
        assert_eq!(dispatcher.handle(set).await, DaemonResponse::Done);
        let asked = script.asked.lock().unwrap();
        assert_eq!(asked[1].0, crate::dns::Method::Patch);
        assert_eq!(asked[1].1, format!("/zones/{}/settings/ssl", hex('a')));
        assert_eq!(asked[1].2, Some(json!({ "value": "strict" })));
        // `off` and `flexible` are not even a value the request can hold.
        let attempt = serde_json::from_str::<DaemonRequest>(
            r#"{"op":"cf_ssl_set","user_id":1,"site_id":1,"mode":"flexible"}"#,
        );
        assert!(attempt.is_err());
    }

    fn stage(dispatcher: &Dispatcher<MockRunner>, site: SiteId) -> std::path::PathBuf {
        dispatcher
            .layout
            .ssl_dir
            .join(format!(".origin-{}", site.file_stem()))
    }

    #[tokio::test]
    async fn an_origin_certificate_is_requested_for_the_domain_and_installed() {
        let issued = format!("-----BEGIN CERTIFICATE-----\n{BODY}\n-----END CERTIFICATE-----\n");
        let replies = vec![
            ok(json!([{ "id": hex('a') }])),
            ok(json!({ "certificate": issued })),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies).await;
        // What `openssl req` would have written.
        let dir = stage(&dispatcher, site);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("key.pem"),
            format!("-----BEGIN PRIVATE KEY-----\n{BODY}\n-----END PRIVATE KEY-----\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("request.csr"),
            format!(
                "-----BEGIN CERTIFICATE REQUEST-----\n{BODY}\n-----END CERTIFICATE REQUEST-----\n"
            ),
        )
        .unwrap();
        let reply = dispatcher
            .handle(DaemonRequest::IssueOriginCertificate {
                user_id: user,
                site_id: site,
                validity: OriginValidity::Years15,
            })
            .await;
        assert_eq!(reply, DaemonResponse::Done);
        let body = {
            let asked = script.asked.lock().unwrap();
            assert_eq!(asked[1].1, "/certificates");
            asked[1].2.clone().unwrap()
        };
        assert_eq!(body["hostnames"], json!(["example.com", "*.example.com"]));
        assert_eq!(body["requested_validity"], 5475);
        assert!(
            body["csr"]
                .as_str()
                .unwrap()
                .starts_with("-----BEGIN CERTIFICATE REQUEST")
        );
        let info = store::installed(&dispatcher.pool, site)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(info.source, "cloudflare_origin");
        assert!(
            !stage(&dispatcher, site).exists(),
            "the key must not stay in the work folder"
        );
        assert!(dispatcher.layout.site_cert_files(site).1.exists());
    }

    #[tokio::test]
    async fn no_key_is_made_for_a_domain_outside_the_account() {
        let (_dir, dispatcher, site, user, _) = ready(vec![ok(json!([])), ok(json!([]))]).await;
        let reply = dispatcher
            .handle(DaemonRequest::IssueOriginCertificate {
                user_id: user,
                site_id: site,
                validity: OriginValidity::Year1,
            })
            .await;
        assert!(matches!(reply, DaemonResponse::Error { message, .. } if message == "dns_no_zone"));
        assert!(!stage(&dispatcher, site).exists());
        assert!(
            store::installed(&dispatcher.pool, site)
                .await
                .unwrap()
                .is_none()
        );
    }
}

mod letsencrypt {
    use super::*;
    use crate::dns::Method;
    use crate::testutil::{Ca, Script};
    use acpalius_core::acme::{ACME_STAGING_SETTING, AcmeMethod, AcmePlan};
    use acpalius_core::db::{accounts, acme as store, audit, certificates, cloudflare, config};
    use acpalius_core::models::SiteStatus;
    use acpalius_core::validation::Username;
    use serde_json::{Value, json};

    const BODY: &str = "MIIBszCCAVmgAwIBAgIUQ0lQZ2V0QW55dGhpbmdIZXJlMDEwDQYJKoZIhvcNAQEL";

    fn chain() -> String {
        format!("-----BEGIN CERTIFICATE-----\n{BODY}\n-----END CERTIFICATE-----\n")
    }

    fn printed(not_after: &str) -> String {
        format!(
            "notBefore=Jan  1 00:00:00 2020 GMT\nnotAfter={not_after}\nissuer=CN = R11\nsha256 Fingerprint={}\n",
            ["AB"; 32].join(":")
        )
    }

    fn openssl(not_after: &str) -> MockRunner {
        MockRunner::answering(&[
            ("-startdate", &printed(not_after)),
            ("-checkhost", "Hostname example.com does match certificate"),
            ("-pubkey", "PUB"),
            ("-pubout", "PUB"),
        ])
    }

    fn stage(dispatcher: &Dispatcher<MockRunner>, site: SiteId) -> std::path::PathBuf {
        dispatcher
            .layout
            .ssl_dir
            .join(format!(".origin-{}", site.file_stem()))
    }

    /// What `openssl req` would have written.
    fn request_files(dispatcher: &Dispatcher<MockRunner>, site: SiteId) {
        let dir = stage(dispatcher, site);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("key.pem"),
            format!("-----BEGIN PRIVATE KEY-----\n{BODY}\n-----END PRIVATE KEY-----\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("request.csr"),
            format!(
                "-----BEGIN CERTIFICATE REQUEST-----\n{BODY}\n-----END CERTIFICATE REQUEST-----\n"
            ),
        )
        .unwrap();
    }

    async fn ready(
        email: Option<&str>,
        replies: Vec<(u16, Value)>,
    ) -> (
        tempfile::TempDir,
        Dispatcher<MockRunner>,
        SiteId,
        i64,
        Arc<Ca>,
        Arc<Script>,
    ) {
        ready_with(openssl("Jan  1 00:00:00 2099 GMT"), email, replies).await
    }

    async fn ready_with(
        runner: MockRunner,
        email: Option<&str>,
        replies: Vec<(u16, Value)>,
    ) -> (
        tempfile::TempDir,
        Dispatcher<MockRunner>,
        SiteId,
        i64,
        Arc<Ca>,
        Arc<Script>,
    ) {
        let (dir, dispatcher, site) = dispatcher(runner, RuntimeMode::Fpm).await;
        panel::set_site_status(&dispatcher.pool, site, SiteStatus::Active)
            .await
            .unwrap();
        let user = accounts::create_user(&dispatcher.pool, &Username::parse("alice").unwrap(), "h")
            .await
            .unwrap();
        if let Some(email) = email {
            accounts::set_email(
                &dispatcher.pool,
                user,
                &acpalius_core::admin::EmailAddress::parse(email).unwrap(),
            )
            .await
            .unwrap();
        }
        let sealed = crate::secrets::seal(&dispatcher.layout.secret_key, "tok-ALICE").unwrap();
        cloudflare::save(&dispatcher.pool, user, &sealed, "LICE")
            .await
            .unwrap();
        let ca = Arc::new(Ca::new(&chain(), &dispatcher.layout.acme_dir));
        let script = Arc::new(Script::new(replies));
        let dispatcher = dispatcher
            .with_acme(ca.clone())
            .with_cloudflare(script.clone());
        request_files(&dispatcher, site);
        (dir, dispatcher, site, user, ca, script)
    }

    fn plan(method: AcmeMethod, www: bool, wildcard: bool) -> AcmePlan {
        AcmePlan {
            method,
            include_www: www,
            wildcard,
        }
    }

    fn issue(user: i64, site: SiteId, plan: AcmePlan) -> DaemonRequest {
        DaemonRequest::IssueLetsEncrypt {
            user_id: user,
            site_id: site,
            plan,
        }
    }

    #[tokio::test]
    async fn the_http_challenge_is_served_from_the_challenge_folder_and_removed() {
        let (_dir, dispatcher, site, user, ca, _) = ready(Some("alice@example.org"), vec![]).await;
        let reply = dispatcher
            .handle(issue(user, site, plan(AcmeMethod::Http, true, false)))
            .await;
        assert_eq!(reply, DaemonResponse::Done);
        let served = ca.token_file.lock().unwrap().clone().unwrap();
        assert!(served.starts_with("tokenhttp."), "{served}");
        assert!(
            !dispatcher.layout.acme_dir.join("tokenhttp").exists(),
            "the token must not stay"
        );
        let info = certificates::installed(&dispatcher.pool, site)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(info.source, "letsencrypt");
        let renewal = store::renewal_of(&dispatcher.pool, site)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(renewal.user_id, user);
        assert_eq!(
            renewal.plan.names("example.com"),
            ["example.com", "www.example.com"]
        );
        // The vhost serves the challenge location.
        let served = std::fs::read_dir(&dispatcher.layout.vhost_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .any(|text| text.contains("/.well-known/acme-challenge/"));
        assert!(served);
        // The request names both hosts.
        assert!(
            dispatcher
                .runner
                .calls()
                .iter()
                .any(|call| call.contains("subjectAltName=DNS:example.com,DNS:www.example.com"))
        );
    }

    #[tokio::test]
    async fn the_account_is_made_once_and_its_key_is_sealed() {
        let (_dir, dispatcher, site, user, ca, _) = ready(Some("alice@example.org"), vec![]).await;
        let ask = || issue(user, site, plan(AcmeMethod::Http, false, false));
        assert_eq!(dispatcher.handle(ask()).await, DaemonResponse::Done);
        request_files(&dispatcher, site);
        assert_eq!(dispatcher.handle(ask()).await, DaemonResponse::Done);
        let registrations = ca.urls().iter().filter(|u| u.ends_with("/account")).count();
        assert_eq!(registrations, 1);
        let saved = store::account(&dispatcher.pool, user, "production")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.email, "alice@example.org");
        assert!(!saved.key_enc.is_empty() && saved.key_enc.len() > 44);
        assert!(
            store::account(&dispatcher.pool, user, "staging")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_changed_address_is_sent_to_the_account() {
        let (_dir, dispatcher, site, user, ca, _) = ready(Some("alice@example.org"), vec![]).await;
        let ask = || issue(user, site, plan(AcmeMethod::Http, false, false));
        assert_eq!(dispatcher.handle(ask()).await, DaemonResponse::Done);
        accounts::set_email(
            &dispatcher.pool,
            user,
            &acpalius_core::admin::EmailAddress::parse("new@example.org").unwrap(),
        )
        .await
        .unwrap();
        request_files(&dispatcher, site);
        assert_eq!(dispatcher.handle(ask()).await, DaemonResponse::Done);
        assert!(ca.urls().iter().any(|u| u.ends_with("/acct/1")));
        let saved = store::account(&dispatcher.pool, user, "production")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.email, "new@example.org");
    }

    #[tokio::test]
    async fn the_test_servers_are_used_when_the_administrator_says_so() {
        let (_dir, dispatcher, site, user, ca, _) = ready(Some("alice@example.org"), vec![]).await;
        assert_eq!(
            dispatcher
                .handle(DaemonRequest::SetAcmeStaging { enabled: true })
                .await,
            DaemonResponse::Done
        );
        assert_eq!(
            config::setting(&dispatcher.pool, ACME_STAGING_SETTING)
                .await
                .unwrap()
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            dispatcher
                .handle(issue(user, site, plan(AcmeMethod::Http, false, false)))
                .await,
            DaemonResponse::Done
        );
        assert!(
            store::account(&dispatcher.pool, user, "staging")
                .await
                .unwrap()
                .is_some()
        );
        assert!(ca.urls()[0].contains("staging"), "{:?}", ca.urls());
    }

    #[tokio::test]
    async fn nothing_is_ordered_without_an_address() {
        let (_dir, dispatcher, site, user, ca, _) = ready(None, vec![]).await;
        let reply = dispatcher
            .handle(issue(user, site, plan(AcmeMethod::Http, false, false)))
            .await;
        assert!(
            matches!(reply, DaemonResponse::Error { message, .. } if message == "acme_no_email")
        );
        assert!(ca.urls().is_empty());
    }

    #[tokio::test]
    async fn a_wildcard_is_refused_for_the_file_challenge() {
        let (_dir, dispatcher, site, user, ca, _) = ready(Some("a@example.org"), vec![]).await;
        let reply = dispatcher
            .handle(issue(user, site, plan(AcmeMethod::Http, false, true)))
            .await;
        assert!(matches!(reply, DaemonResponse::Error { message, .. } if message == "acme_method"));
        assert!(ca.urls().is_empty());
    }

    #[tokio::test]
    async fn the_dns_challenge_uses_the_token_of_the_asker_and_cleans_up() {
        let txt = json!({ "id": "a".repeat(32), "type": "TXT", "name": "_acme-challenge.example.com", "content": "x", "ttl": 60, "proxied": false });
        let replies = vec![
            (
                200,
                json!({ "success": true, "result": [{ "id": "b".repeat(32) }] }),
            ),
            (200, json!({ "success": true, "result": {} })),
            (200, json!({ "success": true, "result": [txt] })),
            (200, json!({ "success": true, "result": {} })),
        ];
        let (_dir, dispatcher, site, user, _ca, script) =
            ready(Some("alice@example.org"), replies).await;
        let reply = dispatcher
            .handle(issue(user, site, plan(AcmeMethod::Dns, false, true)))
            .await;
        assert_eq!(reply, DaemonResponse::Done);
        let asked = script.asked.lock().unwrap();
        // The record found is not the one we made: it stays.
        assert!(asked.iter().all(|call| call.0 != Method::Delete));
        assert!(asked.iter().all(|call| call.3 == "tok-ALICE"));
        let create = asked.iter().find(|call| call.2.is_some()).unwrap();
        let body = create.2.clone().unwrap();
        assert_eq!(body["type"], "TXT");
        assert_eq!(body["name"], "_acme-challenge.example.com");
        assert_eq!(body["content"].as_str().unwrap().len(), 43);
        assert_eq!(body["ttl"], 60);
    }

    #[tokio::test]
    async fn the_dns_challenge_needs_a_connected_account() {
        let (_dir, dispatcher, site, user, ca, _) = ready(Some("a@example.org"), vec![]).await;
        cloudflare::remove(&dispatcher.pool, user).await.unwrap();
        let reply = dispatcher
            .handle(issue(user, site, plan(AcmeMethod::Dns, false, false)))
            .await;
        assert!(
            matches!(reply, DaemonResponse::Error { message, .. } if message == "dns_no_token")
        );
        assert!(ca.urls().is_empty());
    }

    #[tokio::test]
    async fn a_refused_proof_leaves_nothing_behind() {
        let (_dir, dispatcher, site, user, _ca, _) = ready(Some("a@example.org"), vec![]).await;
        let mut ca = Ca::new(&chain(), &dispatcher.layout.acme_dir);
        ca.deny = true;
        let dispatcher = dispatcher.with_acme(Arc::new(ca));
        let reply = dispatcher
            .handle(issue(user, site, plan(AcmeMethod::Http, false, false)))
            .await;
        assert!(
            matches!(reply, DaemonResponse::Error { message, .. } if message == "acme_challenge")
        );
        assert!(!dispatcher.layout.acme_dir.join("tokenhttp").exists());
        assert!(
            certificates::installed(&dispatcher.pool, site)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store::renewal_of(&dispatcher.pool, site)
                .await
                .unwrap()
                .is_none()
        );
    }

    async fn with_certificate_ending(
        dispatcher: &Dispatcher<MockRunner>,
        site: SiteId,
        user: i64,
        not_after: i64,
    ) {
        certificates::save(
            &dispatcher.pool,
            site,
            &certificates::NewCertificate {
                source: "letsencrypt",
                chain_pem: &chain(),
                sealed_key: "sealed",
                issuer: "R11",
                fingerprint: "AA",
                not_before: 0,
                not_after,
            },
        )
        .await
        .unwrap();
        store::set_renewal(
            &dispatcher.pool,
            site,
            user,
            plan(AcmeMethod::Http, true, false),
        )
        .await
        .unwrap();
    }

    fn now() -> i64 {
        i64::try_from(unix_now()).unwrap()
    }

    #[tokio::test]
    async fn a_certificate_that_ends_soon_is_renewed_and_noted() {
        let (_dir, dispatcher, site, user, _ca, _) = ready(Some("a@example.org"), vec![]).await;
        with_certificate_ending(&dispatcher, site, user, now() + 5 * 86_400).await;
        assert_eq!(dispatcher.renew_due().await, 1);
        let info = certificates::installed(&dispatcher.pool, site)
            .await
            .unwrap()
            .unwrap();
        assert!(
            info.not_after > now() + 30 * 86_400,
            "a new certificate is served"
        );
        let renewal = store::renewal_of(&dispatcher.pool, site)
            .await
            .unwrap()
            .unwrap();
        assert!(renewal.last_attempt > 0 && renewal.last_error.is_empty());
        let log = audit::latest(&dispatcher.pool, 10).await.unwrap();
        assert!(
            log.iter()
                .any(|row| row.action == "ssl.renew" && row.success)
        );
        // Nothing is due any more.
        assert_eq!(dispatcher.renew_due().await, 0);
    }

    #[tokio::test]
    async fn a_certificate_far_from_its_end_is_left_alone() {
        let (_dir, dispatcher, site, user, ca, _) = ready(Some("a@example.org"), vec![]).await;
        with_certificate_ending(&dispatcher, site, user, now() + 60 * 86_400).await;
        assert_eq!(dispatcher.renew_due().await, 0);
        assert!(ca.urls().is_empty());
    }

    #[tokio::test]
    async fn a_failed_renewal_is_written_down_and_tried_again_later() {
        let (_dir, dispatcher, site, user, _ca, _) = ready(None, vec![]).await;
        with_certificate_ending(&dispatcher, site, user, now() + 5 * 86_400).await;
        assert_eq!(dispatcher.renew_due().await, 1);
        let renewal = store::renewal_of(&dispatcher.pool, site)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(renewal.last_error, "acme_no_email");
        let log = audit::latest(&dispatcher.pool, 10).await.unwrap();
        assert!(
            log.iter()
                .any(|row| row.action == "ssl.renew" && !row.success)
        );
        // Not again within the hour.
        assert_eq!(dispatcher.renew_due().await, 0);
    }

    #[tokio::test]
    async fn removing_the_certificate_stops_the_renewal() {
        let (_dir, dispatcher, site, user, _ca, _) = ready(Some("a@example.org"), vec![]).await;
        assert_eq!(
            dispatcher
                .handle(issue(user, site, plan(AcmeMethod::Http, false, false)))
                .await,
            DaemonResponse::Done
        );
        assert_eq!(
            dispatcher
                .handle(DaemonRequest::RemoveCertificate { site_id: site })
                .await,
            DaemonResponse::Done
        );
        assert!(
            store::renewal_of(&dispatcher.pool, site)
                .await
                .unwrap()
                .is_none()
        );
    }
    // ---- the panel's own certificate ----

    const PANEL: &str = "panel.example.com";

    fn panel_request_files(dispatcher: &Dispatcher<MockRunner>) {
        let dir = dispatcher.layout.ssl_dir.join(".origin-panel");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("key.pem"),
            format!("-----BEGIN PRIVATE KEY-----\n{BODY}\n-----END PRIVATE KEY-----\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("request.csr"),
            format!(
                "-----BEGIN CERTIFICATE REQUEST-----\n{BODY}\n-----END CERTIFICATE REQUEST-----\n"
            ),
        )
        .unwrap();
    }

    async fn named_panel(dispatcher: &Dispatcher<MockRunner>) {
        config::set_setting(&dispatcher.pool, "panel_domain", PANEL)
            .await
            .unwrap();
        panel_request_files(dispatcher);
    }

    fn panel_issue(user: i64, method: AcmeMethod) -> DaemonRequest {
        DaemonRequest::IssuePanelLetsEncrypt {
            user_id: user,
            method,
        }
    }

    fn panel_files(
        dispatcher: &Dispatcher<MockRunner>,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        (
            dispatcher.layout.panel_dir.join("fullchain.pem"),
            dispatcher.layout.panel_dir.join("privkey.pem"),
        )
    }

    #[tokio::test]
    async fn the_panel_gets_a_certificate_for_its_own_name_only() {
        let (_dir, dispatcher, _site, user, ca, _) = ready(Some("alice@example.org"), vec![]).await;
        named_panel(&dispatcher).await;
        let reply = dispatcher.handle(panel_issue(user, AcmeMethod::Http)).await;
        assert_eq!(reply, DaemonResponse::Done);
        // The challenge was served on port 80 of the panel's vhost.
        let vhost =
            std::fs::read_to_string(dispatcher.layout.panel_dir.join("panel.conf")).unwrap();
        assert!(vhost.contains("/.well-known/acme-challenge/"), "{vhost}");
        assert!(vhost.contains("server_name panel.example.com;"));
        // Only the panel's name is ordered: no www, no wildcard.
        let calls = dispatcher.runner.calls();
        assert!(
            calls
                .iter()
                .any(|call| call.contains("subjectAltName=DNS:panel.example.com")
                    && !call.contains(",DNS:")),
            "{calls:?}"
        );
        // It is served, tested before the reload, and remembered for renewal.
        let (chain, key) = panel_files(&dispatcher);
        assert_eq!(std::fs::read_to_string(chain).unwrap(), ca.chain);
        assert!(
            std::fs::read_to_string(key)
                .unwrap()
                .contains("PRIVATE KEY")
        );
        let tested = calls
            .iter()
            .rposition(|call| call == "openresty -t")
            .unwrap();
        let reloaded = calls
            .iter()
            .rposition(|call| call.contains("reload") && call.ends_with("openresty"))
            .unwrap();
        assert!(tested < reloaded);
        let kept = store::panel_renewal(&dispatcher.pool)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((kept.user_id, kept.method), (user, AcmeMethod::Http));
        assert_eq!(kept.domain, PANEL);
        assert!(kept.not_after > now() + 30 * 86_400);
        // The key is sealed in state.db, never kept as text.
        assert!(!kept.key_enc.contains("PRIVATE KEY"));
        // Nothing is left of the working folders.
        assert!(!dispatcher.layout.ssl_dir.join(".origin-panel").exists());
        assert!(!dispatcher.layout.ssl_dir.join(".check-panel").exists());
    }

    #[tokio::test]
    async fn only_an_administrator_can_ask_and_nothing_is_ordered_without_a_panel_name() {
        let (_dir, dispatcher, _site, user, ca, _) = ready(Some("alice@example.org"), vec![]).await;
        // No public name yet.
        let reply = dispatcher.handle(panel_issue(user, AcmeMethod::Http)).await;
        assert!(
            matches!(reply, DaemonResponse::Error { message, .. } if message == "acme_no_panel")
        );
        named_panel(&dispatcher).await;
        // A site manager is refused, whatever the request says.
        sqlx::query("UPDATE users SET role = 'site_manager' WHERE id = ?")
            .bind(user)
            .execute(&dispatcher.pool)
            .await
            .unwrap();
        let reply = dispatcher.handle(panel_issue(user, AcmeMethod::Http)).await;
        assert!(
            matches!(reply, DaemonResponse::Error { message, .. } if message == "acme_not_admin")
        );
        let reply = dispatcher
            .handle(panel_issue(user + 99, AcmeMethod::Http))
            .await;
        assert!(
            matches!(reply, DaemonResponse::Error { message, .. } if message == "acme_not_admin")
        );
        assert!(ca.urls().is_empty());
        assert!(
            store::panel_renewal(&dispatcher.pool)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn the_panel_dns_challenge_uses_the_token_of_the_administrator_who_asked() {
        let replies = vec![
            (
                200,
                json!({ "success": true, "result": [{ "id": "b".repeat(32) }] }),
            ),
            (200, json!({ "success": true, "result": {} })),
            (200, json!({ "success": true, "result": [] })),
        ];
        let (_dir, dispatcher, _site, user, _ca, script) =
            ready(Some("alice@example.org"), replies).await;
        named_panel(&dispatcher).await;
        let reply = dispatcher.handle(panel_issue(user, AcmeMethod::Dns)).await;
        assert_eq!(reply, DaemonResponse::Done);
        let asked = script.asked.lock().unwrap();
        assert!(asked.iter().all(|call| call.3 == "tok-ALICE"));
        let create = asked.iter().find(|call| call.2.is_some()).unwrap();
        let body = create.2.clone().unwrap();
        assert!(
            body["name"]
                .as_str()
                .unwrap()
                .starts_with("_acme-challenge.")
        );
        assert_eq!(body["type"], "TXT");
    }

    #[tokio::test]
    async fn the_panel_dns_challenge_needs_a_connected_account() {
        let (_dir, dispatcher, _site, user, ca, _) = ready(Some("a@example.org"), vec![]).await;
        named_panel(&dispatcher).await;
        cloudflare::remove(&dispatcher.pool, user).await.unwrap();
        let reply = dispatcher.handle(panel_issue(user, AcmeMethod::Dns)).await;
        assert!(
            matches!(reply, DaemonResponse::Error { message, .. } if message == "dns_no_token")
        );
        assert!(ca.urls().is_empty());
        assert!(!panel_files(&dispatcher).0.exists());
    }

    #[tokio::test]
    async fn a_certificate_openresty_refuses_keeps_the_one_the_panel_has() {
        let runner = openssl("Jan  1 00:00:00 2099 GMT");
        let replies = vec![
            (
                200,
                json!({ "success": true, "result": [{ "id": "b".repeat(32) }] }),
            ),
            (200, json!({ "success": true, "result": {} })),
            (200, json!({ "success": true, "result": [] })),
        ];
        let (_dir, dispatcher, _site, user, _ca, _) = ready_with(
            runner.and_failing_on("openresty -t"),
            Some("a@example.org"),
            replies,
        )
        .await;
        named_panel(&dispatcher).await;
        std::fs::create_dir_all(&dispatcher.layout.panel_dir).unwrap();
        let (chain, key) = panel_files(&dispatcher);
        std::fs::write(&chain, "old chain").unwrap();
        std::fs::write(&key, "old key").unwrap();
        let reply = dispatcher.handle(panel_issue(user, AcmeMethod::Dns)).await;
        assert!(
            matches!(reply, DaemonResponse::Error { ref message, .. } if message == "ssl_config"),
            "{reply:?}"
        );
        assert_eq!(std::fs::read_to_string(chain).unwrap(), "old chain");
        assert_eq!(std::fs::read_to_string(key).unwrap(), "old key");
        // And nothing is renewed on the strength of a certificate not in use.
        assert!(
            store::panel_renewal(&dispatcher.pool)
                .await
                .unwrap()
                .is_none()
        );
    }

    async fn with_panel_certificate_ending(
        dispatcher: &Dispatcher<MockRunner>,
        user: i64,
        not_after: i64,
    ) {
        named_panel(dispatcher).await;
        let sealed = crate::secrets::seal(&dispatcher.layout.secret_key, "stored key").unwrap();
        store::set_panel_renewal(
            &dispatcher.pool,
            &store::PanelRenewal {
                user_id: user,
                method: AcmeMethod::Http,
                domain: PANEL.into(),
                chain_pem: "stored chain".into(),
                key_enc: sealed,
                not_after,
                last_attempt: 0,
                last_error: String::new(),
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn the_panel_certificate_is_renewed_thirty_days_before_it_ends() {
        let (_dir, dispatcher, _site, user, _ca, _) = ready(Some("a@example.org"), vec![]).await;
        with_panel_certificate_ending(&dispatcher, user, now() + 5 * 86_400).await;
        assert_eq!(dispatcher.renew_due().await, 1);
        let kept = store::panel_renewal(&dispatcher.pool)
            .await
            .unwrap()
            .unwrap();
        assert!(
            kept.not_after > now() + 30 * 86_400,
            "a new certificate is served"
        );
        assert!(kept.last_attempt > 0 && kept.last_error.is_empty());
        let log = audit::latest(&dispatcher.pool, 10).await.unwrap();
        assert!(
            log.iter()
                .any(|row| row.action == "panel.ssl_renew" && row.success && row.actor == "system")
        );
        assert_eq!(dispatcher.renew_due().await, 0);
    }

    #[tokio::test]
    async fn a_panel_certificate_far_from_its_end_is_left_alone() {
        let (_dir, dispatcher, _site, user, _ca, _) = ready(Some("a@example.org"), vec![]).await;
        with_panel_certificate_ending(&dispatcher, user, now() + 60 * 86_400).await;
        assert_eq!(dispatcher.renew_due().await, 0);
    }

    #[tokio::test]
    async fn a_failed_panel_renewal_is_written_down_and_not_repeated_within_hours() {
        let (_dir, dispatcher, _site, user, _ca, _) = ready(None, vec![]).await;
        with_panel_certificate_ending(&dispatcher, user, now() + 5 * 86_400).await;
        assert_eq!(dispatcher.renew_due().await, 1);
        let kept = store::panel_renewal(&dispatcher.pool)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.last_error, "acme_no_email");
        let log = audit::latest(&dispatcher.pool, 10).await.unwrap();
        assert!(
            log.iter()
                .any(|row| row.action == "panel.ssl_renew" && !row.success)
        );
        assert_eq!(dispatcher.renew_due().await, 0);
    }

    #[tokio::test]
    async fn a_certificate_brought_by_hand_stops_the_renewal() {
        let (_dir, dispatcher, _site, user, _ca, _) = ready(Some("a@example.org"), vec![]).await;
        with_panel_certificate_ending(&dispatcher, user, now() + 5 * 86_400).await;
        let reply = dispatcher
            .handle(DaemonRequest::SetPanelAccess {
                access: acpalius_core::admin::PanelAccess {
                    port: 8870,
                    domain: Some(acpalius_core::validation::DomainName::parse(PANEL).unwrap()),
                    certificate: acpalius_core::admin::Certificate::Provided {
                        chain: "-----BEGIN CERTIFICATE-----\nbrought".into(),
                        key: "-----BEGIN PRIVATE KEY-----\nbrought".into(),
                    },
                },
            })
            .await;
        assert_eq!(reply, DaemonResponse::Done, "{reply:?}");
        assert!(
            store::panel_renewal(&dispatcher.pool)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn the_panel_files_are_written_again_from_the_stored_certificate() {
        let (_dir, dispatcher, _site, user, _ca, _) = ready(Some("a@example.org"), vec![]).await;
        with_panel_certificate_ending(&dispatcher, user, now() + 60 * 86_400).await;
        dispatcher.restore_panel_certificate().await;
        let (chain, key) = panel_files(&dispatcher);
        assert_eq!(std::fs::read_to_string(chain).unwrap(), "stored chain");
        assert_eq!(std::fs::read_to_string(key).unwrap(), "stored key");
    }
}

mod email {
    use super::*;
    use crate::dns::Method;
    use crate::testutil::Script;
    use acpalius_core::admin::EmailAddress;
    use acpalius_core::db::{accounts, cloudflare};
    use acpalius_core::dns::CfId;
    use acpalius_core::email::{Action, CatchAllInput, EmailRuleInput};
    use acpalius_core::validation::Username;
    use serde_json::{Value, json};

    fn hex(n: char) -> String {
        n.to_string().repeat(32)
    }

    fn ok(result: Value) -> (u16, Value) {
        (200, json!({ "success": true, "result": result }))
    }

    fn rule_json(n: char, address: &str) -> Value {
        json!({
            "id": hex(n), "name": "r", "enabled": true,
            "matchers": [{ "type": "literal", "field": "to", "value": address }],
            "actions": [{ "type": "forward", "value": ["me@example.org"] }],
        })
    }

    fn zone_reply() -> (u16, Value) {
        ok(json!([{ "id": hex('a') }]))
    }

    fn account_reply() -> (u16, Value) {
        ok(json!({ "id": hex('a'), "account": { "id": hex('9') } }))
    }

    fn addresses_reply() -> (u16, Value) {
        ok(json!([
            { "id": hex('1'), "email": "me@example.org", "verified": "2024-01-01T00:00:00Z" },
            { "id": hex('2'), "email": "new@example.org", "verified": null },
        ]))
    }

    async fn ready(
        replies: Vec<(u16, Value)>,
        with_token: bool,
    ) -> (
        tempfile::TempDir,
        Dispatcher<MockRunner>,
        SiteId,
        i64,
        Arc<Script>,
    ) {
        let (dir, dispatcher, site) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
        let script = Arc::new(Script::new(replies));
        let dispatcher = dispatcher.with_cloudflare(script.clone());
        let user =
            accounts::create_user(&dispatcher.pool, &Username::parse("alice").unwrap(), "hash")
                .await
                .unwrap();
        if with_token {
            let sealed = crate::secrets::seal(&dispatcher.layout.secret_key, "tok-ALICE").unwrap();
            cloudflare::save(&dispatcher.pool, user, &sealed, "LICE")
                .await
                .unwrap();
        }
        (dir, dispatcher, site, user, script)
    }

    fn rejected(reply: DaemonResponse) -> Option<String> {
        match reply {
            DaemonResponse::Error {
                code: ErrorCode::Rejected,
                message,
            } => Some(message),
            _ => None,
        }
    }

    fn forward(to: &str) -> Action {
        Action::Forward(EmailAddress::parse(to).unwrap())
    }

    fn rule(local: &str, to: &str) -> EmailRuleInput {
        EmailRuleInput::new("", local, forward(to), true).unwrap()
    }

    fn mutating(script: &Script) -> usize {
        script
            .asked
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.0 != Method::Get)
            .count()
    }

    #[tokio::test]
    async fn nobody_else_token_is_borrowed_and_nothing_is_asked_without_one() {
        let (_dir, dispatcher, site, user, script) = ready(vec![], false).await;
        let other =
            accounts::create_user(&dispatcher.pool, &Username::parse("bobby").unwrap(), "h")
                .await
                .unwrap();
        let sealed = crate::secrets::seal(&dispatcher.layout.secret_key, "tok-BOBBY").unwrap();
        cloudflare::save(&dispatcher.pool, other, &sealed, "OBBY")
            .await
            .unwrap();
        let reply = dispatcher
            .handle(DaemonRequest::EmailList {
                user_id: user,
                site_id: site,
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_no_token"));
        assert!(script.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_view_lists_only_rules_of_the_site_read_with_the_callers_token() {
        let mut everything = rule_json('d', "x@example.com");
        everything["matchers"] = json!([{ "type": "all" }]);
        let replies = vec![
            zone_reply(),
            ok(json!({ "enabled": true, "status": "ready" })),
            ok(json!([
                rule_json('b', "info@example.com"),
                rule_json('c', "info@evil.org"),
                everything,
            ])),
            ok(json!({ "enabled": true, "actions": [{ "type": "drop" }] })),
            account_reply(),
            addresses_reply(),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let reply = dispatcher
            .handle(DaemonRequest::EmailList {
                user_id: user,
                site_id: site,
            })
            .await;
        let DaemonResponse::Email { view } = reply else {
            panic!("no view: {reply:?}");
        };
        assert_eq!(view.zone.name, "example.com");
        assert!(view.enabled);
        assert_eq!(view.rules.len(), 1);
        assert_eq!(view.rules[0].local, "info");
        assert!(view.catch_all.is_some());
        assert_eq!(view.destinations.len(), 2);
        assert!(
            script
                .asked
                .lock()
                .unwrap()
                .iter()
                .all(|call| call.3 == "tok-ALICE")
        );
        assert_eq!(mutating(&script), 0);
    }

    #[tokio::test]
    async fn a_site_below_a_zone_cannot_change_the_zones_email() {
        let (_dir, dispatcher, _site, user, script) =
            ready(vec![ok(json!([])), zone_reply()], true).await;
        let sub = db::insert_site(
            &dispatcher.pool,
            &NewSite {
                domain: DomainName::parse("shop.example.com").unwrap(),
                site_user: SiteUser::parse("site_2").unwrap(),
                framework: Framework::Generic,
                kind: SiteKind::Php,
                php_version: PhpVersion::Php84,
                runtime_mode: RuntimeMode::Fpm,
                limits: CageLimits::new(256, 50).unwrap(),
                redis_enabled: false,
                varnish_enabled: false,
            },
        )
        .await
        .unwrap();
        let reply = dispatcher
            .handle(DaemonRequest::EmailCatchAll {
                user_id: user,
                site_id: sub,
                catch_all: CatchAllInput {
                    action: Action::Drop,
                    enabled: true,
                },
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("email_apex"));
        assert_eq!(mutating(&script), 0);
    }

    #[tokio::test]
    async fn a_rule_of_another_domain_cannot_be_changed_or_deleted() {
        let foreign = || rule_json('b', "info@evil.org");
        let replies = vec![
            // save
            zone_reply(),
            account_reply(),
            addresses_reply(),
            ok(foreign()),
            // delete
            zone_reply(),
            ok(foreign()),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let id = CfId::parse(&hex('b')).unwrap();
        let reply = dispatcher
            .handle(DaemonRequest::EmailRuleSave {
                user_id: user,
                site_id: site,
                rule_id: Some(id.clone()),
                rule: rule("info", "me@example.org"),
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_foreign"));
        let reply = dispatcher
            .handle(DaemonRequest::EmailRuleDelete {
                user_id: user,
                site_id: site,
                rule_id: id,
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_foreign"));
        assert_eq!(mutating(&script), 0);
    }

    #[tokio::test]
    async fn the_catch_all_cannot_be_deleted_as_if_it_were_a_rule() {
        let mut everything = rule_json('c', "x@example.com");
        everything["matchers"] = json!([{ "type": "all" }]);
        let (_dir, dispatcher, site, user, script) =
            ready(vec![zone_reply(), ok(everything)], true).await;
        let reply = dispatcher
            .handle(DaemonRequest::EmailRuleDelete {
                user_id: user,
                site_id: site,
                rule_id: CfId::parse(&hex('c')).unwrap(),
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_foreign"));
        assert_eq!(mutating(&script), 0);
    }

    #[tokio::test]
    async fn a_rule_is_created_for_an_address_of_the_site_only() {
        let replies = vec![
            zone_reply(),
            account_reply(),
            addresses_reply(),
            ok(json!({})),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let reply = dispatcher
            .handle(DaemonRequest::EmailRuleSave {
                user_id: user,
                site_id: site,
                rule_id: None,
                rule: rule("sales", "me@example.org"),
            })
            .await;
        assert_eq!(reply, DaemonResponse::Done);
        let asked = script.asked.lock().unwrap();
        let post = asked.iter().find(|call| call.0 == Method::Post).unwrap();
        assert_eq!(post.1, format!("/zones/{}/email/routing/rules", hex('a')));
        assert_eq!(
            post.2.as_ref().unwrap()["matchers"][0]["value"],
            "sales@example.com"
        );
    }

    #[tokio::test]
    async fn an_unverified_or_unknown_destination_is_refused_before_anything_is_written() {
        let replies = vec![
            zone_reply(),
            account_reply(),
            addresses_reply(),
            zone_reply(),
            account_reply(),
            addresses_reply(),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        for (to, expected) in [
            ("new@example.org", "email_unverified"),
            ("stranger@example.org", "dns_invalid"),
        ] {
            let reply = dispatcher
                .handle(DaemonRequest::EmailCatchAll {
                    user_id: user,
                    site_id: site,
                    catch_all: CatchAllInput {
                        action: forward(to),
                        enabled: true,
                    },
                })
                .await;
            assert_eq!(rejected(reply).as_deref(), Some(expected), "{to}");
        }
        assert_eq!(mutating(&script), 0);
    }

    #[tokio::test]
    async fn a_destination_the_account_does_not_hold_cannot_be_deleted() {
        let replies = vec![zone_reply(), account_reply(), addresses_reply()];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        let reply = dispatcher
            .handle(DaemonRequest::EmailDestinationDelete {
                user_id: user,
                site_id: site,
                destination_id: CfId::parse(&hex('7')).unwrap(),
            })
            .await;
        assert_eq!(rejected(reply).as_deref(), Some("dns_foreign"));
        assert_eq!(mutating(&script), 0);
    }

    #[tokio::test]
    async fn routing_and_destinations_are_changed_in_the_callers_account() {
        let replies = vec![
            zone_reply(),
            ok(json!({})),
            zone_reply(),
            account_reply(),
            ok(json!({})),
            zone_reply(),
            account_reply(),
            addresses_reply(),
            ok(json!({})),
        ];
        let (_dir, dispatcher, site, user, script) = ready(replies, true).await;
        assert_eq!(
            dispatcher
                .handle(DaemonRequest::EmailSetRouting {
                    user_id: user,
                    site_id: site,
                    enabled: true,
                })
                .await,
            DaemonResponse::Done
        );
        assert_eq!(
            dispatcher
                .handle(DaemonRequest::EmailDestinationAdd {
                    user_id: user,
                    site_id: site,
                    address: EmailAddress::parse("new@example.org").unwrap(),
                })
                .await,
            DaemonResponse::Done
        );
        assert_eq!(
            dispatcher
                .handle(DaemonRequest::EmailDestinationDelete {
                    user_id: user,
                    site_id: site,
                    destination_id: CfId::parse(&hex('2')).unwrap(),
                })
                .await,
            DaemonResponse::Done
        );
        let asked = script.asked.lock().unwrap();
        assert!(asked.iter().all(|call| call.3 == "tok-ALICE"));
        let writes: Vec<_> = asked
            .iter()
            .filter(|call| call.0 != Method::Get)
            .map(|call| (call.0, call.1.clone()))
            .collect();
        assert_eq!(
            writes,
            [
                (
                    Method::Post,
                    format!("/zones/{}/email/routing/enable", hex('a'))
                ),
                (
                    Method::Post,
                    format!("/accounts/{}/email/routing/addresses", hex('9'))
                ),
                (
                    Method::Delete,
                    format!(
                        "/accounts/{}/email/routing/addresses/{}",
                        hex('9'),
                        hex('2')
                    )
                ),
            ]
        );
    }
}
