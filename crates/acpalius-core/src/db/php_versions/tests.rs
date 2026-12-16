use super::*;
use crate::db::{connect, panel};
use crate::models::{CageLimits, Framework, NewSite, RuntimeMode, SiteKind};
use crate::validation::{DomainName, SiteUser};

async fn pool_with_site(version: PhpVersion) -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    let new = NewSite {
        domain: DomainName::parse("example.com").unwrap(),
        site_user: SiteUser::parse("s1").unwrap(),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: version,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    panel::create_site(&pool, &new).await.unwrap();
    (dir, pool)
}

#[tokio::test]
async fn a_site_keeps_an_old_php_branch() {
    let (_dir, pool) = pool_with_site(PhpVersion::Php74).await;
    let sites = panel::list_sites(&pool).await.unwrap();
    assert_eq!(sites[0].php_version, PhpVersion::Php74);
    assert_eq!(sites_using(&pool, PhpVersion::Php74).await.unwrap(), 1);
    assert_eq!(sites_using(&pool, PhpVersion::Php83).await.unwrap(), 0);
}

#[tokio::test]
async fn the_installed_list_is_unknown_until_the_daemon_writes_it() {
    let (_dir, pool) = pool_with_site(PhpVersion::Php83).await;
    assert_eq!(installed(&pool).await.unwrap(), None);
    set_installed(&pool, &[PhpVersion::Php83, PhpVersion::Php84])
        .await
        .unwrap();
    assert_eq!(
        installed(&pool).await.unwrap(),
        Some(vec![PhpVersion::Php83, PhpVersion::Php84])
    );
    set_installed(&pool, &[]).await.unwrap();
    assert_eq!(installed(&pool).await.unwrap(), Some(Vec::new()));
}

#[tokio::test]
async fn a_branch_in_use_stays_on_and_an_unused_one_switches_off_and_on() {
    let (_dir, pool) = pool_with_site(PhpVersion::Php83).await;
    assert!(!set_active(&pool, PhpVersion::Php83, false).await.unwrap());
    assert!(inactive(&pool).await.unwrap().is_empty());

    assert!(set_active(&pool, PhpVersion::Php74, false).await.unwrap());
    assert!(set_active(&pool, PhpVersion::Php81, false).await.unwrap());
    assert_eq!(
        inactive(&pool).await.unwrap(),
        [PhpVersion::Php74, PhpVersion::Php81]
    );
    assert!(set_active(&pool, PhpVersion::Php74, true).await.unwrap());
    assert!(set_active(&pool, PhpVersion::Php81, true).await.unwrap());
    assert!(inactive(&pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn tasks_run_one_at_a_time_and_a_branch_in_use_is_not_removed() {
    let (_dir, pool) = pool_with_site(PhpVersion::Php83).await;
    assert_eq!(
        queue(&pool, PhpVersion::Php83, PhpTaskAction::Remove)
            .await
            .unwrap(),
        Queued::InUse
    );
    let Queued::Task(first) = queue(&pool, PhpVersion::Php74, PhpTaskAction::Install)
        .await
        .unwrap()
    else {
        panic!("expected a task");
    };
    assert_eq!(
        queue(&pool, PhpVersion::Php81, PhpTaskAction::Install)
            .await
            .unwrap(),
        Queued::Busy
    );

    let task = claim_next(&pool).await.unwrap().unwrap();
    assert_eq!(task.id, first);
    assert_eq!(task.version, PhpVersion::Php74);
    assert_eq!(task.action, PhpTaskAction::Install);
    assert_eq!(task.status, JobStatus::Running);
    assert!(task.open());
    assert!(claim_next(&pool).await.unwrap().is_none());

    finish(&pool, first, true, "").await.unwrap();
    let latest = &recent(&pool, 5).await.unwrap()[0];
    assert_eq!(latest.status, JobStatus::Done);
    assert!(!latest.open());
    assert!(latest.finished_at.is_some());

    assert!(matches!(
        queue(&pool, PhpVersion::Php81, PhpTaskAction::Install)
            .await
            .unwrap(),
        Queued::Task(_)
    ));
}

#[tokio::test]
async fn a_task_a_stopped_daemon_left_running_is_failed() {
    let (_dir, pool) = pool_with_site(PhpVersion::Php83).await;
    queue(&pool, PhpVersion::Php74, PhpTaskAction::Install)
        .await
        .unwrap();
    claim_next(&pool).await.unwrap().unwrap();
    settle_running(&pool).await.unwrap();
    let latest = &recent(&pool, 5).await.unwrap()[0];
    assert_eq!(latest.status, JobStatus::Failed);
    assert_eq!(latest.message, "interrupted");
}
