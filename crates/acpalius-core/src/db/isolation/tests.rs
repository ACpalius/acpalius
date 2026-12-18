#![allow(clippy::unwrap_used)]

use super::*;
use crate::db::{claim_next_job, connect, finish_job, get_site, panel};
use crate::models::{
    Framework, JobKind, NewSite, PhpVersion, Role, RuntimeMode, SiteCountLimit, SiteKind,
};
use crate::validation::{DomainName, SiteUser, Username};

async fn open() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    (dir, pool)
}

fn new_site(domain: &str, memory: u32, disk: u32) -> NewSite {
    NewSite {
        domain: DomainName::parse(domain).unwrap(),
        site_user: SiteUser::suggest(&DomainName::parse(domain).unwrap()),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::with_quotas(memory, 50, disk, 10).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    }
}

fn name(text: &str) -> ProfileName {
    ProfileName::parse(text).unwrap()
}

fn big() -> CageLimits {
    CageLimits::with_quotas(2048, 300, 40, 500)
        .unwrap()
        .with_isolation(Isolation::new(200, 400, 80, 40, 900_000, 30, 25, 5_000).unwrap())
}

async fn drain(pool: &SqlitePool) -> Vec<String> {
    let mut jobs = Vec::new();
    while let Some(job) = claim_next_job(pool).await.unwrap() {
        finish_job(pool, job.id, true, "").await.unwrap();
        jobs.push(job.job_type);
    }
    jobs
}

async fn manager(pool: &SqlitePool, user: &str, sites: &[SiteId]) -> i64 {
    crate::db::accounts::create_account(
        pool,
        &Username::parse(user).unwrap(),
        "hash",
        Role::SiteManager,
        sites,
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_fresh_panel_has_four_profiles_and_every_one_is_valid() {
    let (_dir, pool) = open().await;
    let all = profiles(&pool).await.unwrap();
    let names: Vec<_> = all.iter().map(|p| p.name.as_str().to_owned()).collect();
    assert_eq!(names, ["Starter", "Standard", "Business", "Performance"]);
    let standard = all.iter().find(|p| p.name.as_str() == "Standard").unwrap();
    assert_eq!(standard.limits.memory_limit_mb(), 512);
    assert_eq!(standard.limits.isolation().tasks_max(), 64);
    assert!(all.iter().all(|p| p.sites == 0 && p.accounts == 0));
}

#[tokio::test]
async fn a_profile_name_is_unique_whatever_the_case() {
    let (_dir, pool) = open().await;
    create_profile(&pool, &name("Agency"), big()).await.unwrap();
    for same in ["agency", "AGENCY", "Agency"] {
        let again = create_profile(&pool, &name(same), big()).await;
        assert!(matches!(again, Err(DbError::Conflict)), "{same}");
    }
    let renamed = update_profile(&pool, 1, &name("agency"), big(), false).await;
    assert!(matches!(renamed, Err(DbError::Conflict)));
}

#[tokio::test]
async fn there_cannot_be_more_profiles_than_the_page_lists() {
    let (_dir, pool) = open().await;
    for n in 0..(MAX_PROFILES - 4) {
        create_profile(&pool, &name(&format!("p{n}")), big())
            .await
            .unwrap();
    }
    let one_more = create_profile(&pool, &name("last"), big()).await;
    assert!(matches!(one_more, Err(DbError::LimitExceeded)));
}

#[tokio::test]
async fn a_profile_copies_every_limit_into_the_site_and_is_remembered() {
    let (_dir, pool) = open().await;
    let (site, _) = panel::create_site(&pool, &new_site("a.example.com", 256, 5))
        .await
        .unwrap();
    drain(&pool).await;
    let profile_id = create_profile(&pool, &name("Agency"), big()).await.unwrap();
    super::assign_profile(&pool, site, profile_id)
        .await
        .unwrap();
    let stored = get_site(&pool, site).await.unwrap();
    assert_eq!(stored.limits, big());
    assert_eq!(site_profiles(&pool).await.unwrap(), [(site, profile_id)]);
    assert_eq!(drain(&pool).await, ["apply_site"]);
    assert_eq!(profile(&pool, profile_id).await.unwrap().sites, 1);
}

#[tokio::test]
async fn limits_set_by_hand_make_the_site_its_own() {
    let (_dir, pool) = open().await;
    let (site, _) = panel::create_site(&pool, &new_site("a.example.com", 256, 5))
        .await
        .unwrap();
    let profile_id = create_profile(&pool, &name("Agency"), big()).await.unwrap();
    super::assign_profile(&pool, site, profile_id)
        .await
        .unwrap();
    super::set_site_limits(&pool, site, big()).await.unwrap();
    assert!(site_profiles(&pool).await.unwrap().is_empty());
    assert_eq!(get_site(&pool, site).await.unwrap().limits, big());
}

#[tokio::test]
async fn changing_a_profile_reaches_its_sites_only_when_asked() {
    let (_dir, pool) = open().await;
    let profile_id = create_profile(&pool, &name("Agency"), big()).await.unwrap();
    let mut ids = Vec::new();
    for domain in ["a.example.com", "b.example.com"] {
        let (id, _) = panel::create_site(&pool, &new_site(domain, 256, 5))
            .await
            .unwrap();
        super::assign_profile(&pool, id, profile_id).await.unwrap();
        ids.push(id);
    }
    let (loner, _) = panel::create_site(&pool, &new_site("c.example.com", 256, 5))
        .await
        .unwrap();
    drain(&pool).await;
    let smaller = CageLimits::with_quotas(1024, 100, 20, 100).unwrap();

    let jobs = update_profile(&pool, profile_id, &name("Agency"), smaller, false)
        .await
        .unwrap();
    assert!(jobs.is_empty());
    assert_eq!(
        get_site(&pool, ids[0]).await.unwrap().limits,
        big(),
        "behind, not changed"
    );
    assert!(drain(&pool).await.is_empty());

    let jobs = update_profile(&pool, profile_id, &name("Agency"), smaller, true)
        .await
        .unwrap();
    assert!(
        jobs.is_empty(),
        "sites that are not installed yet need no job"
    );
    for id in &ids {
        assert_eq!(get_site(&pool, *id).await.unwrap().limits, smaller);
    }
    assert_eq!(
        get_site(&pool, loner)
            .await
            .unwrap()
            .limits
            .memory_limit_mb(),
        256,
        "a site that follows no profile is left alone"
    );
    assert!(drain(&pool).await.iter().all(|job| job != "apply_site"));
}

#[tokio::test]
async fn a_profile_in_use_stays_and_so_does_the_last_one() {
    let (_dir, pool) = open().await;
    let profile_id = create_profile(&pool, &name("Agency"), big()).await.unwrap();
    let (site, _) = panel::create_site(&pool, &new_site("a.example.com", 256, 5))
        .await
        .unwrap();
    super::assign_profile(&pool, site, profile_id)
        .await
        .unwrap();
    assert!(matches!(
        delete_profile(&pool, profile_id).await,
        Err(DbError::Conflict)
    ));

    super::set_site_limits(&pool, site, big()).await.unwrap();
    let owner = manager(&pool, "jane", &[]).await;
    set_account(
        &pool,
        owner,
        AccountIsolation {
            profile_id: Some(profile_id),
            ..AccountIsolation::default()
        },
    )
    .await
    .unwrap();
    assert!(
        matches!(
            delete_profile(&pool, profile_id).await,
            Err(DbError::Conflict)
        ),
        "an account's default is in use too"
    );
    set_account(&pool, owner, AccountIsolation::default())
        .await
        .unwrap();
    delete_profile(&pool, profile_id).await.unwrap();
    assert!(matches!(
        delete_profile(&pool, profile_id).await,
        Err(DbError::NotFound)
    ));

    for all in profiles(&pool).await.unwrap().iter().skip(1) {
        delete_profile(&pool, all.id).await.unwrap();
    }
    let last = profiles(&pool).await.unwrap();
    assert_eq!(last.len(), 1);
    assert!(matches!(
        delete_profile(&pool, last[0].id).await,
        Err(DbError::Conflict)
    ));
}

#[tokio::test]
async fn a_site_created_in_a_profile_is_stored_whole_and_a_wrong_profile_stores_nothing() {
    let (_dir, pool) = open().await;
    let profile_id = create_profile(&pool, &name("Agency"), big()).await.unwrap();
    let mut wanted = new_site("a.example.com", 2048, 40);
    wanted.limits = big();
    let (site, _) = panel::create_site_in_profile(&pool, &wanted, None, Some(profile_id))
        .await
        .unwrap();
    assert_eq!(get_site(&pool, site).await.unwrap().limits, big());
    assert_eq!(site_profiles(&pool).await.unwrap(), [(site, profile_id)]);

    let before = panel::list_sites(&pool).await.unwrap().len();
    let wrong =
        panel::create_site_in_profile(&pool, &new_site("b.example.com", 256, 5), None, Some(9_999))
            .await;
    assert!(matches!(wrong, Err(DbError::NotFound)));
    assert_eq!(
        panel::list_sites(&pool).await.unwrap().len(),
        before,
        "rolled back"
    );
}

#[tokio::test]
async fn what_the_web_process_wrote_is_checked_again_before_the_daemon_uses_it() {
    let (_dir, pool) = open().await;
    let (site, _) = panel::create_site(&pool, &new_site("a.example.com", 256, 5))
        .await
        .unwrap();
    // Each value is inside its own column's range, yet 56 workers cannot live
    // in 16 processes.
    sqlx::query("UPDATE sites SET tasks_max = 16, php_workers = 56 WHERE id = ?")
        .bind(site.get())
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        get_site(&pool, site).await,
        Err(DbError::Corrupt(_))
    ));
    // And a value outside the range cannot even be written.
    let refused = sqlx::query("UPDATE sites SET tasks_max = 5000 WHERE id = ?")
        .bind(site.get())
        .execute(&pool)
        .await;
    assert!(refused.is_err());
    let refused = sqlx::query("UPDATE sites SET inodes = 10 WHERE id = ?")
        .bind(site.get())
        .execute(&pool)
        .await;
    assert!(refused.is_err(), "inodes are 0 or at least 1000");
}

#[tokio::test]
async fn the_ceilings_of_an_account_stop_new_sites_and_bigger_limits() {
    let (_dir, pool) = open().await;
    let owner = manager(&pool, "jane", &[]).await;
    set_account(
        &pool,
        owner,
        AccountIsolation {
            profile_id: None,
            budget_memory_mb: 1024,
            budget_disk_gb: 20,
        },
    )
    .await
    .unwrap();
    let (first, _) = panel::create_site_for_user(&pool, &new_site("a.example.com", 512, 10), owner)
        .await
        .unwrap();
    panel::create_site_for_user(&pool, &new_site("b.example.com", 512, 10), owner)
        .await
        .unwrap();
    assert_eq!(budget_use(&pool, owner).await.unwrap(), (1024, 20));

    let over = panel::create_site_for_user(&pool, &new_site("c.example.com", 64, 1), owner).await;
    assert!(matches!(over, Err(DbError::LimitExceeded)));
    assert!(
        !panel::list_sites(&pool)
            .await
            .unwrap()
            .iter()
            .any(|s| s.domain.as_str() == "c.example.com"),
        "nothing is left of the refused site"
    );
    let bigger = CageLimits::with_quotas(600, 50, 10, 10).unwrap();
    assert!(matches!(
        super::set_site_limits(&pool, first, bigger).await,
        Err(DbError::LimitExceeded)
    ));
    assert_eq!(
        get_site(&pool, first)
            .await
            .unwrap()
            .limits
            .memory_limit_mb(),
        512
    );
    let profile_id = create_profile(&pool, &name("Agency"), big()).await.unwrap();
    assert!(matches!(
        super::assign_profile(&pool, first, profile_id).await,
        Err(DbError::LimitExceeded)
    ));
    // Smaller is always allowed.
    let smaller = CageLimits::with_quotas(128, 50, 2, 10).unwrap();
    super::set_site_limits(&pool, first, smaller).await.unwrap();

    // A ceiling under what the account already has is refused, and changes nothing.
    let too_low = set_account(
        &pool,
        owner,
        AccountIsolation {
            profile_id: None,
            budget_memory_mb: 64,
            budget_disk_gb: 20,
        },
    )
    .await;
    assert!(matches!(too_low, Err(DbError::LimitExceeded)));
    assert_eq!(account(&pool, owner).await.unwrap().budget_memory_mb, 1024);
}

#[tokio::test]
async fn a_ceiling_has_a_range_and_an_administrator_has_none() {
    let (_dir, pool) = open().await;
    let owner = manager(&pool, "jane", &[]).await;
    for (memory, disk) in [
        (1, 0),
        (63, 0),
        (4_194_305, 0),
        (0, 1_073_741_825),
        (u32::MAX, 0),
        (0, u32::MAX),
    ] {
        let refused = set_account(
            &pool,
            owner,
            AccountIsolation {
                profile_id: None,
                budget_memory_mb: memory,
                budget_disk_gb: disk,
            },
        )
        .await;
        assert!(refused.is_err(), "{memory} {disk}");
    }
    let admin =
        crate::db::accounts::create_user(&pool, &Username::parse("root_admin").unwrap(), "hash")
            .await
            .unwrap();
    sqlx::query("UPDATE users SET budget_memory_mb = 64 WHERE id = ?")
        .bind(admin)
        .execute(&pool)
        .await
        .unwrap();
    let (site, _) = panel::create_site_for_user(&pool, &new_site("a.example.com", 4096, 50), admin)
        .await
        .unwrap();
    assert_eq!(
        get_site(&pool, site)
            .await
            .unwrap()
            .limits
            .memory_limit_mb(),
        4096
    );
    assert!(matches!(
        account(&pool, 9_999).await,
        Err(DbError::NotFound)
    ));
    let unknown = set_account(&pool, 9_999, AccountIsolation::default()).await;
    assert!(matches!(unknown, Err(DbError::NotFound)));
    let wrong_profile = set_account(
        &pool,
        owner,
        AccountIsolation {
            profile_id: Some(9_999),
            ..AccountIsolation::default()
        },
    )
    .await;
    assert!(matches!(wrong_profile, Err(DbError::NotFound)));
}

#[tokio::test]
async fn an_installed_site_gets_a_job_and_a_site_being_removed_is_left_out() {
    use crate::models::SiteStatus;

    let (_dir, pool) = open().await;
    let profile_id = create_profile(&pool, &name("Agency"), big()).await.unwrap();
    let mut ids = Vec::new();
    for domain in ["a.example.com", "b.example.com"] {
        let (id, _) = panel::create_site(&pool, &new_site(domain, 256, 5))
            .await
            .unwrap();
        panel::set_site_status(&pool, id, SiteStatus::Active)
            .await
            .unwrap();
        super::assign_profile(&pool, id, profile_id).await.unwrap();
        ids.push(id);
    }
    drain(&pool).await;
    panel::request_site_job(&pool, ids[1], JobKind::DeleteSite)
        .await
        .unwrap();
    let smaller = CageLimits::with_quotas(1024, 100, 20, 100).unwrap();
    let jobs = update_profile(&pool, profile_id, &name("Agency"), smaller, true)
        .await
        .unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(get_site(&pool, ids[0]).await.unwrap().limits, smaller);
    assert_eq!(get_site(&pool, ids[1]).await.unwrap().limits, big());
}
