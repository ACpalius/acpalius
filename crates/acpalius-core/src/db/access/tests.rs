use super::*;
use crate::db::{connect, panel};
use crate::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind};
use crate::validation::{DomainName, SiteUser};

const HASH: &str = "$6$abcdefgh$0123456789";

async fn site() -> (tempfile::TempDir, SqlitePool, SiteId) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    let new = NewSite {
        domain: DomainName::parse("example.com").unwrap(),
        site_user: SiteUser::parse("s1").unwrap(),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (id, _) = panel::create_site(&pool, &new).await.unwrap();
    (dir, pool, id)
}

#[tokio::test]
async fn basic_auth_needs_a_user_and_ends_with_the_last_one() {
    let (_dir, pool, id) = site().await;
    assert!(matches!(
        set_basic_auth(&pool, id, true).await,
        Err(DbError::Conflict)
    ));
    let name = AuthName::parse("jane").unwrap();
    put_auth_user(&pool, id, &name, HASH).await.unwrap();
    put_auth_user(&pool, id, &name, "$6$new$hash")
        .await
        .unwrap();
    set_basic_auth(&pool, id, true).await.unwrap();

    let stored = access(&pool, id).await.unwrap();
    assert!(stored.auth_enabled);
    assert_eq!(stored.users.len(), 1);
    assert_eq!(stored.users[0].password_hash, "$6$new$hash");

    delete_auth_user(&pool, id, stored.users[0].id)
        .await
        .unwrap();
    assert!(!access(&pool, id).await.unwrap().auth_enabled);
}

#[tokio::test]
async fn a_hash_that_would_break_the_password_file_is_refused() {
    let (_dir, pool, id) = site().await;
    let name = AuthName::parse("jane").unwrap();
    for hash in ["plain", "$6$a\nroot:$6$b", "$6$a:b", "$1$old$hash"] {
        assert!(
            put_auth_user(&pool, id, &name, hash).await.is_err(),
            "{hash:?}"
        );
    }
}

#[tokio::test]
async fn ip_rules_belong_to_their_site_and_are_unique() {
    let (_dir, pool, id) = site().await;
    let network = IpNetwork::parse("10.0.0.0/8").unwrap();
    add_ip_rule(&pool, id, IpAction::Allow, network)
        .await
        .unwrap();
    assert!(matches!(
        add_ip_rule(&pool, id, IpAction::Deny, network).await,
        Err(DbError::Conflict)
    ));
    let rule = access(&pool, id).await.unwrap().rules[0];
    assert_eq!((rule.action, rule.network), (IpAction::Allow, network));

    let other = SiteId::new(99).unwrap();
    assert!(delete_ip_rule(&pool, other, rule.id).await.is_err());
    delete_ip_rule(&pool, id, rule.id).await.unwrap();
    assert!(access(&pool, id).await.unwrap().rules.is_empty());
}

#[tokio::test]
async fn cloudflare_only_is_stored_and_queues_an_apply() {
    let (_dir, pool, id) = site().await;
    assert!(!access(&pool, id).await.unwrap().cloudflare_only);
    set_cloudflare_only(&pool, id, true).await.unwrap();
    assert!(access(&pool, id).await.unwrap().cloudflare_only);
    set_cloudflare_only(&pool, id, false).await.unwrap();
    assert!(!access(&pool, id).await.unwrap().cloudflare_only);
}
