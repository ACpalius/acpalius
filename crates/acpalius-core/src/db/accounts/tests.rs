use std::net::IpAddr;

use super::*;
use crate::db::connect;
use crate::validation::SiteUser;

async fn open() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    (dir, pool)
}

fn name(value: &str) -> Username {
    Username::parse(value).unwrap()
}

#[tokio::test]
async fn users_are_unique_and_start_without_two_factor() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash").await.unwrap();
    let user = find_user(&pool, "admin").await.unwrap().unwrap();
    assert_eq!((user.id, user.password_hash.as_str()), (id, "hash"));
    assert_eq!((user.totp_secret, user.totp_pending), (None, None));
    assert!(find_user(&pool, "nobody").await.unwrap().is_none());
    assert!(matches!(
        create_user(&pool, &name("admin"), "h").await,
        Err(DbError::Conflict)
    ));
}

#[tokio::test]
async fn two_factor_is_on_only_after_the_pending_secret_is_confirmed() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash").await.unwrap();
    for token in ["mine", "other"] {
        create_session(&pool, id, token, "csrf", 1000, 60)
            .await
            .unwrap();
    }
    assert!(matches!(
        enable_totp(&pool, id, 7, "mine").await,
        Err(DbError::NotFound)
    ));

    set_pending_totp(&pool, id, "NEW").await.unwrap();
    let user = find_user(&pool, "admin").await.unwrap().unwrap();
    assert_eq!(
        (user.totp_secret.as_deref(), user.totp_pending.as_deref()),
        (None, Some("NEW"))
    );

    enable_totp(&pool, id, 7, "mine").await.unwrap();
    let user = find_user(&pool, "admin").await.unwrap().unwrap();
    assert_eq!(
        (user.totp_secret.as_deref(), user.totp_pending.as_deref()),
        (Some("NEW"), None)
    );
    assert_eq!(user.totp_last_step, 7);
    // Sessions opened without the second factor end; the one enabling it stays.
    assert!(find_session(&pool, "mine", 1000).await.unwrap().is_some());
    assert!(find_session(&pool, "other", 1000).await.unwrap().is_none());

    disable_totp(&pool, id).await.unwrap();
    let user = find_user(&pool, "admin").await.unwrap().unwrap();
    assert_eq!((user.totp_secret, user.totp_last_step), (None, 0));
}

#[tokio::test]
async fn a_totp_step_is_accepted_once() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash").await.unwrap();
    assert!(accept_totp_step(&pool, id, 100).await.unwrap());
    assert!(!accept_totp_step(&pool, id, 100).await.unwrap());
    assert!(!accept_totp_step(&pool, id, 99).await.unwrap());
    assert!(accept_totp_step(&pool, id, 101).await.unwrap());
}

#[tokio::test]
async fn sessions_expire_and_can_be_revoked() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash").await.unwrap();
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
async fn resetting_totp_turns_it_off_and_logs_the_user_out() {
    let (_dir, pool) = open().await;
    let id = create_user(&pool, &name("admin"), "hash").await.unwrap();
    set_pending_totp(&pool, id, "OLD").await.unwrap();
    enable_totp(&pool, id, 500, "none").await.unwrap();
    create_session(&pool, id, "digest", "csrf", 1000, 60)
        .await
        .unwrap();

    reset_totp(&pool, &name("admin")).await.unwrap();

    let user = find_user(&pool, "admin").await.unwrap().unwrap();
    assert_eq!((user.totp_secret, user.totp_last_step), (None, 0));
    assert!(find_session(&pool, "digest", 1000).await.unwrap().is_none());
    assert!(matches!(
        reset_totp(&pool, &name("nobody")).await,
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

#[tokio::test]
async fn the_last_account_cannot_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::db::connect(&dir.path().join("state.db"))
        .await
        .unwrap();
    let name = |text| crate::validation::Username::parse(text).unwrap();
    let first = create_user(&pool, &name("first"), "hash").await.unwrap();
    assert!(matches!(
        delete_user(&pool, first).await,
        Err(DbError::Conflict)
    ));
    let second = create_user(&pool, &name("second"), "hash").await.unwrap();
    create_session(&pool, second, "token", "csrf", 0, 60)
        .await
        .unwrap();

    delete_user(&pool, second).await.unwrap();
    assert!(matches!(
        delete_user(&pool, second).await,
        Err(DbError::NotFound)
    ));
    assert_eq!(find_session(&pool, "token", 1).await.unwrap(), None);
    let left = list_users(&pool).await.unwrap();
    assert_eq!(left.len(), 1);
    assert!(!left[0].two_factor);
}

#[tokio::test]
async fn a_new_password_ends_the_other_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::db::connect(&dir.path().join("state.db"))
        .await
        .unwrap();
    let name = crate::validation::Username::parse("admin").unwrap();
    let id = create_user(&pool, &name, "old").await.unwrap();
    create_session(&pool, id, "mine", "csrf", 0, 60)
        .await
        .unwrap();
    create_session(&pool, id, "other", "csrf", 0, 60)
        .await
        .unwrap();

    set_password(&pool, id, "new", "mine").await.unwrap();
    assert!(find_session(&pool, "mine", 1).await.unwrap().is_some());
    assert!(find_session(&pool, "other", 1).await.unwrap().is_none());
    assert_eq!(
        find_user(&pool, "admin")
            .await
            .unwrap()
            .unwrap()
            .password_hash,
        "new"
    );
}

#[tokio::test]
async fn a_site_manager_is_limited_to_assigned_sites_and_an_admin_remains() {
    use crate::models::{
        CageLimits, Framework, NewSite, PhpVersion, Role, RuntimeMode, SiteCountLimit, SiteKind,
    };
    use crate::validation::DomainName;

    let (_dir, pool) = open().await;
    let admin = create_user(&pool, &name("admin"), "hash").await.unwrap();
    let site = NewSite {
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
    let (id, _) = crate::db::panel::create_site(&pool, &site).await.unwrap();
    let gone = SiteId::new(99).unwrap();
    let manager = create_account(
        &pool,
        &name("jane"),
        "hash",
        Role::SiteManager,
        &[id, gone],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(assigned_sites(&pool, manager).await.unwrap(), [id]);
    assert!(manages_site(&pool, manager, id).await.unwrap());
    assert!(!manages_site(&pool, manager, gone).await.unwrap());

    // Only a site manager of the site with an address is its owner.
    assert!(site_owner_emails(&pool, id).await.unwrap().is_empty());
    let email = crate::admin::EmailAddress::parse("jane@example.com").unwrap();
    set_email(&pool, manager, &email).await.unwrap();
    let boss = crate::admin::EmailAddress::parse("boss@example.com").unwrap();
    set_email(&pool, admin, &boss).await.unwrap();
    assert_eq!(
        site_owner_emails(&pool, id).await.unwrap(),
        ["jane@example.com"]
    );

    create_session(&pool, manager, "digest", "csrf", 1000, 60)
        .await
        .unwrap();
    let session = find_session(&pool, "digest", 1001).await.unwrap().unwrap();
    assert_eq!(
        (session.user_id, session.role),
        (manager, Role::SiteManager)
    );

    // The only administrator can neither be demoted nor removed.
    assert!(matches!(
        set_access(
            &pool,
            admin,
            Role::SiteManager,
            &[],
            SiteCountLimit::new(1).unwrap()
        )
        .await,
        Err(DbError::Conflict)
    ));
    assert!(matches!(
        delete_user(&pool, admin).await,
        Err(DbError::Conflict)
    ));
    set_access(
        &pool,
        manager,
        Role::SiteManager,
        &[],
        SiteCountLimit::new(1).unwrap(),
    )
    .await
    .unwrap();
    assert!(!manages_site(&pool, manager, id).await.unwrap());
}

#[tokio::test]
async fn site_manager_assignments_cannot_exceed_the_saved_limit() {
    use crate::models::{
        CageLimits, Framework, NewSite, PhpVersion, Role, RuntimeMode, SiteCountLimit, SiteKind,
    };
    use crate::validation::DomainName;

    let (_dir, pool) = open().await;
    create_user(&pool, &name("admin"), "hash").await.unwrap();
    let mut ids = Vec::new();
    for domain in ["one.example.com", "two.example.com"] {
        let site = NewSite {
            domain: DomainName::parse(domain).unwrap(),
            site_user: SiteUser::suggest(&DomainName::parse(domain).unwrap()),
            framework: Framework::Generic,
            kind: SiteKind::Php,
            php_version: PhpVersion::Php83,
            runtime_mode: RuntimeMode::Fpm,
            limits: CageLimits::new(256, 50).unwrap(),
            redis_enabled: false,
            varnish_enabled: false,
        };
        ids.push(crate::db::panel::create_site(&pool, &site).await.unwrap().0);
    }

    assert!(matches!(
        create_account(
            &pool,
            &name("jane"),
            "hash",
            Role::SiteManager,
            &ids,
            SiteCountLimit::new(1).unwrap()
        )
        .await,
        Err(DbError::LimitExceeded)
    ));
    let manager = create_account(
        &pool,
        &name("jane"),
        "hash",
        Role::SiteManager,
        &ids[..1],
        SiteCountLimit::new(1).unwrap(),
    )
    .await
    .unwrap();
    assert!(matches!(
        set_access(
            &pool,
            manager,
            Role::SiteManager,
            &ids,
            SiteCountLimit::new(1).unwrap()
        )
        .await,
        Err(DbError::LimitExceeded)
    ));
    assert_eq!(assigned_sites(&pool, manager).await.unwrap(), ids[..1]);

    let accounts = list_users(&pool).await.unwrap();
    assert_eq!(
        accounts
            .iter()
            .find(|account| account.id == manager)
            .map(|account| account.max_sites.get()),
        Some(1)
    );
}

#[tokio::test]
async fn the_first_administrator_can_be_made_once_and_only_on_an_empty_panel() {
    let (_dir, pool) = open().await;
    assert!(!has_users(&pool).await.unwrap());
    let id = create_first_admin(&pool, &name("owner"), "hash")
        .await
        .unwrap();
    assert!(id.is_some());
    assert!(has_users(&pool).await.unwrap());
    let user = find_user(&pool, "owner").await.unwrap().unwrap();
    assert_eq!(Some(user.id), id);
    assert_eq!(user.totp_secret, None);
    // A second try, whatever its name, finds the panel taken.
    assert_eq!(
        create_first_admin(&pool, &name("other"), "hash")
            .await
            .unwrap(),
        None
    );
    assert!(find_user(&pool, "other").await.unwrap().is_none());
    let accounts = list_users(&pool).await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].role, Role::Admin);
}

#[tokio::test]
async fn a_setup_token_stops_working_after_its_time() {
    let (_dir, pool) = open().await;
    let digest = crate::auth::token_digest("abc");
    set_setup_token_expiring(&pool, &digest).await.unwrap();
    assert!(setup_token_matches(&pool, "abc").await.unwrap());
    config::set_setting(&pool, SETUP_TOKEN_EXPIRES, "1")
        .await
        .unwrap();
    assert!(!setup_token_matches(&pool, "abc").await.unwrap());
    // One without a time limit, as an older install left it, still works.
    set_setup_token(&pool, &digest).await.unwrap();
    assert!(setup_token_matches(&pool, "abc").await.unwrap());
}
