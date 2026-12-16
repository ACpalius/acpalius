use super::*;
use crate::db::{self, panel};
use crate::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode};
use crate::php::PhpValues;
use crate::validation::{DomainName, SiteUser};

async fn site(framework: Framework) -> (tempfile::TempDir, SqlitePool, SiteId) {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let new = NewSite {
        domain: DomainName::parse("app.example.com").unwrap(),
        site_user: SiteUser::parse("s1").unwrap(),
        framework,
        kind: crate::models::SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(512, 100).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (id, _) = panel::create_site(&pool, &new).await.unwrap();
    (dir, pool, id)
}

#[tokio::test]
async fn a_new_site_has_the_defaults_of_its_framework() {
    let (_dir, pool, id) = site(Framework::Laravel).await;
    let config = site_config(&pool, id).await.unwrap();
    assert_eq!(config.web_root.as_str(), "public");
    assert_eq!(config.php, PhpSettings::default());
    assert_eq!(config.vhost, None);
}

#[tokio::test]
async fn saved_settings_come_back_and_queue_one_apply() {
    let (_dir, pool, id) = site(Framework::Generic).await;
    let first = set_web_root(&pool, id, &WebRoot::parse("web/public").unwrap())
        .await
        .unwrap();
    let settings = PhpSettings::new(
        PhpValues {
            memory_limit_mb: 384,
            ..PhpValues::default()
        },
        "date.timezone = UTC",
    )
    .unwrap();
    let second = set_php(&pool, id, PhpVersion::Php84, &settings)
        .await
        .unwrap();
    set_vhost(&pool, id, Some("server {}")).await.unwrap();
    // The waiting job reads the database when it runs, so one is enough.
    assert_eq!(first, second);

    let config = site_config(&pool, id).await.unwrap();
    assert_eq!(config.web_root.as_str(), "web/public");
    assert_eq!(config.php, settings);
    assert_eq!(config.vhost.as_deref(), Some("server {}"));
    assert_eq!(
        db::get_site(&pool, id).await.unwrap().php_version,
        PhpVersion::Php84
    );

    set_vhost(&pool, id, None).await.unwrap();
    assert_eq!(site_config(&pool, id).await.unwrap().vhost, None);
}

#[tokio::test]
async fn an_empty_web_root_is_not_the_framework_default() {
    let (_dir, pool, id) = site(Framework::Laravel).await;
    set_web_root(&pool, id, &WebRoot::default()).await.unwrap();
    assert_eq!(site_config(&pool, id).await.unwrap().web_root.as_str(), "");
}

#[tokio::test]
async fn stored_values_are_checked_again() {
    let (_dir, pool, id) = site(Framework::Generic).await;
    for damage in [
        "UPDATE sites SET root_dir = '../..'",
        "UPDATE sites SET root_dir = NULL, php_directives = 'open_basedir = /'",
        "UPDATE sites SET php_directives = '', php_memory_limit_mb = 999999",
    ] {
        sqlx::query(damage).execute(&pool).await.unwrap();
        assert!(
            matches!(site_config(&pool, id).await, Err(DbError::Corrupt(_))),
            "{damage}"
        );
    }
}

#[tokio::test]
async fn server_settings_are_replaced_and_removed() {
    let (_dir, pool, _) = site(Framework::Generic).await;
    assert_eq!(setting(&pool, "server_ip").await.unwrap(), None);
    set_setting(&pool, "server_ip", "203.0.113.7")
        .await
        .unwrap();
    set_setting(&pool, "server_ip", "203.0.113.8")
        .await
        .unwrap();
    assert_eq!(
        setting(&pool, "server_ip").await.unwrap().as_deref(),
        Some("203.0.113.8")
    );
    set_setting(&pool, "server_ip", "").await.unwrap();
    assert_eq!(setting(&pool, "server_ip").await.unwrap(), None);
}
