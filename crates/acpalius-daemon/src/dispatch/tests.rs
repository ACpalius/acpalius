use super::*;
use crate::testutil::{MockRunner, layout};
use acpalius_core::db;
use acpalius_core::ipc::ErrorCode;
use acpalius_core::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode};
use acpalius_core::service_settings::{
    MARIADB_SETTING, MariadbSettings, OPENRESTY_SETTING, OpenrestySettings, PostgresqlSettings,
    REDIS_SETTING, RedisPolicy, RedisSettings,
};
use acpalius_core::validation::{DomainName, SiteId};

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
