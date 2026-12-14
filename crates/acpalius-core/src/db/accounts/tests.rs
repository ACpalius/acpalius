use std::net::IpAddr;

use super::*;
use crate::db::connect;

async fn open() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    (dir, pool)
}

fn name(value: &str) -> Username {
    Username::parse(value).unwrap()
}

#[tokio::test]
async fn users_are_unique_and_looked_up_by_name() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash", "SECRET")
        .await
        .unwrap();
    let user = find_user(&pool, "admin").await.unwrap().unwrap();
    assert_eq!(
        (
            user.id,
            user.password_hash.as_str(),
            user.totp_secret.as_str()
        ),
        (id, "hash", "SECRET")
    );
    assert!(find_user(&pool, "nobody").await.unwrap().is_none());
    assert!(matches!(
        create_user(&pool, &name("admin"), "h", "s").await,
        Err(DbError::Conflict)
    ));
}

#[tokio::test]
async fn a_totp_step_is_accepted_once() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash", "SECRET")
        .await
        .unwrap();
    assert!(accept_totp_step(&pool, id, 100).await.unwrap());
    assert!(!accept_totp_step(&pool, id, 100).await.unwrap());
    assert!(!accept_totp_step(&pool, id, 99).await.unwrap());
    assert!(accept_totp_step(&pool, id, 101).await.unwrap());
}

#[tokio::test]
async fn sessions_expire_and_can_be_revoked() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash", "SECRET")
        .await
        .unwrap();
    create_session(&pool, id, "digest", "csrf", 1000, 60)
        .await
        .unwrap();

    let session = find_session(&pool, "digest", 1059).await.unwrap().unwrap();
    assert_eq!(
        (session.username.as_str(), session.csrf_token.as_str()),
        ("admin", "csrf")
    );
    assert!(find_session(&pool, "digest", 1060).await.unwrap().is_none());
    assert!(find_session(&pool, "other", 1000).await.unwrap().is_none());

    delete_session(&pool, "digest").await.unwrap();
    assert!(find_session(&pool, "digest", 1000).await.unwrap().is_none());
}

#[tokio::test]
async fn resetting_totp_logs_the_user_out() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash", "OLD")
        .await
        .unwrap();
    accept_totp_step(&pool, id, 500).await.unwrap();
    create_session(&pool, id, "digest", "csrf", 1000, 60)
        .await
        .unwrap();

    reset_totp(&pool, &name("admin"), "NEW").await.unwrap();

    let user = find_user(&pool, "admin").await.unwrap().unwrap();
    assert_eq!((user.totp_secret.as_str(), user.totp_last_step), ("NEW", 0));
    assert!(find_session(&pool, "digest", 1000).await.unwrap().is_none());
    assert!(matches!(
        reset_totp(&pool, &name("nobody"), "NEW").await,
        Err(DbError::NotFound)
    ));
}

#[tokio::test]
async fn api_keys_carry_scope_and_allowed_addresses() {
    let (_dir, pool) = open().await;
    let ips: Vec<IpAddr> = vec!["127.0.0.1".parse().unwrap(), "2001:db8::1".parse().unwrap()];
    let label = Label::parse("whmcs").unwrap();
    let id = create_api_key(&pool, &label, "digest", ApiScope::Read, &ips)
        .await
        .unwrap();

    let key = find_api_key(&pool, "digest").await.unwrap().unwrap();
    assert_eq!(
        (key.id, key.scope, &key.allowed_ips),
        (id, ApiScope::Read, &ips)
    );
    assert_eq!(key.last_used_at, None);
    touch_api_key(&pool, id).await.unwrap();
    assert!(
        list_api_keys(&pool).await.unwrap()[0]
            .last_used_at
            .is_some()
    );

    assert!(matches!(
        create_api_key(&pool, &label, "other", ApiScope::Write, &[]).await,
        Err(DbError::Conflict)
    ));
    delete_api_key(&pool, id).await.unwrap();
    assert!(find_api_key(&pool, "digest").await.unwrap().is_none());
    assert!(matches!(
        delete_api_key(&pool, id).await,
        Err(DbError::NotFound)
    ));
}
