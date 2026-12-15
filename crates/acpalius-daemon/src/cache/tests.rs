use std::sync::Arc;

use acpalius_core::models::{Framework, RedisMemory};
use acpalius_core::service_settings::{RedisPolicy, RedisSettings};

use super::*;
use crate::testutil::{MockRunner, layout, site};

fn memory() -> RedisMemory {
    RedisMemory::new(100).unwrap()
}

#[test]
fn redis_listens_only_on_a_socket_private_to_the_site() {
    let config = render_config(
        &site(Framework::Generic),
        memory(),
        &RedisSettings::default(),
    )
    .unwrap();
    for line in [
        "port 0",
        "unixsocket /run/acpalius-redis/site_1/redis.sock",
        "unixsocketperm 700",
        "maxmemory 100mb",
        "maxmemory-policy volatile-lru",
        "rename-command CONFIG \"\"",
    ] {
        assert!(config.lines().any(|l| l == line), "{line}\n{config}");
    }
    assert!(!config.lines().any(|l| l.starts_with("bind ")));
}

#[test]
fn the_redis_unit_is_caged_as_the_site_user() {
    let (_dir, layout) = layout();
    let unit = render_unit(&layout, &site(Framework::Generic), memory()).unwrap();
    for line in [
        "User=site_1",
        "Group=site_1",
        "RuntimeDirectory=acpalius-redis/site_1",
        "RuntimeDirectoryMode=0700",
        "PrivateNetwork=true",
        "RestrictAddressFamilies=AF_UNIX",
        "ProtectSystem=strict",
        "NoNewPrivileges=true",
        // Room above maxmemory for the server itself.
        "MemoryMax=182M",
        "CPUQuota=150%",
    ] {
        assert!(unit.lines().any(|l| l == line), "{line}\n{unit}");
    }
    // Redis reads nothing of the site: no home directory is shown to it.
    assert!(unit.lines().any(|l| l == "ProtectHome=true"), "{unit}");
    assert!(!unit.contains("BindPaths"), "{unit}");
}

#[tokio::test]
async fn applying_writes_both_files_and_starts_the_service() {
    let (_dir, layout) = layout();
    let layout = Arc::new(layout);
    let runner = Arc::new(MockRunner::default());
    let redis = RedisProvisioner::new(layout.clone(), runner.clone());

    redis
        .apply(&site(Framework::Generic), memory())
        .await
        .unwrap();

    assert!(layout.redis_dir.join("site_1.conf").exists());
    assert!(
        layout
            .unit_dir
            .join("acpalius-redis-site_1.service")
            .exists()
    );
    let calls = runner.calls();
    assert!(
        calls
            .iter()
            .any(|c| c == "systemctl enable acpalius-redis-site_1.service")
    );
    assert!(
        calls
            .iter()
            .any(|c| c == "systemctl restart acpalius-redis-site_1.service")
    );
}

#[tokio::test]
async fn a_redis_that_does_not_start_leaves_nothing_behind() {
    let (_dir, layout) = layout();
    let layout = Arc::new(layout);
    let runner = Arc::new(MockRunner::failing("systemctl restart"));
    let redis = RedisProvisioner::new(layout.clone(), runner);

    assert!(
        redis
            .apply(&site(Framework::Generic), memory())
            .await
            .is_err()
    );

    assert!(!layout.redis_dir.join("site_1.conf").exists());
    assert!(
        !layout
            .unit_dir
            .join("acpalius-redis-site_1.service")
            .exists()
    );
}

#[tokio::test]
async fn removing_stops_the_service_and_is_safe_to_repeat() {
    let (_dir, layout) = layout();
    let layout = Arc::new(layout);
    let runner = Arc::new(MockRunner::default());
    let redis = RedisProvisioner::new(layout.clone(), runner.clone());
    let site = site(Framework::Generic);
    redis.apply(&site, memory()).await.unwrap();

    redis.remove(&site.site_user).await.unwrap();
    redis.remove(&site.site_user).await.unwrap();

    assert!(!layout.redis_dir.join("site_1.conf").exists());
    let disables = runner
        .calls()
        .iter()
        .filter(|c| c.as_str() == "systemctl disable --now acpalius-redis-site_1.service")
        .count();
    assert_eq!(disables, 1);
}

#[test]
fn the_settings_of_the_administrator_reach_the_config() {
    let settings = RedisSettings::new(RedisPolicy::Noeviction, 300, Some(500)).unwrap();
    let config = render_config(&site(Framework::Generic), memory(), &settings).unwrap();
    for line in [
        "maxmemory-policy noeviction",
        "timeout 300",
        "maxclients 500",
    ] {
        assert!(config.lines().any(|l| l == line), "{line}\n{config}");
    }
}

#[test]
fn the_standard_settings_add_no_lines_so_nothing_restarts_on_upgrade() {
    let config = render_config(
        &site(Framework::Generic),
        memory(),
        &RedisSettings::default(),
    )
    .unwrap();
    assert!(!config.contains("timeout"), "{config}");
    assert!(!config.contains("maxclients"), "{config}");
}

#[test]
fn redis_fine_settings_are_written_in_redis_syntax() {
    use acpalius_core::tweaks::{Service, Tweaks, Value};
    let tweaks = Tweaks::new(
        Service::Redis,
        [
            ("hz".to_owned(), Value::Int(20)),
            ("lazyfree-lazy-eviction".to_owned(), Value::Bool(true)),
            ("loglevel".to_owned(), Value::Word("warning".into())),
        ]
        .into(),
    )
    .unwrap();
    let settings = RedisSettings::default().with_tweaks(tweaks);
    let config = render_config(&site(Framework::Generic), memory(), &settings).unwrap();
    for line in ["hz 20", "lazyfree-lazy-eviction yes", "loglevel warning"] {
        assert!(config.lines().any(|l| l == line), "{line}\n{config}");
    }
    // The protections stay whatever is set.
    assert!(config.contains("rename-command CONFIG \"\""));
    assert!(config.contains("port 0"));
}
