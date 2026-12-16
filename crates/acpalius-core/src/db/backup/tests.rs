use super::*;
use crate::backup::{BackupFrequency, BackupOrigin as Origin};
use crate::db::{connect, panel};
use crate::models::{
    CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind, SiteStatus,
};
use crate::validation::{DomainName, SiteUser};

async fn site_named(pool: &SqlitePool, domain: &str, user: &str, status: SiteStatus) -> SiteId {
    let new = NewSite {
        domain: DomainName::parse(domain).unwrap(),
        site_user: SiteUser::parse(user).unwrap(),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (id, _) = panel::create_site(pool, &new).await.unwrap();
    panel::set_site_status(pool, id, status).await.unwrap();
    id
}

async fn setup() -> (tempfile::TempDir, SqlitePool, SiteId) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    let id = site_named(&pool, "example.com", "s1", SiteStatus::Active).await;
    (dir, pool, id)
}

fn item(name: &str) -> RunItem {
    RunItem {
        name: name.into(),
        snapshot: "0123abcd".into(),
        bytes: 10,
    }
}

async fn add(pool: &SqlitePool, id: SiteId, origin: Origin) -> i64 {
    add_run(
        pool,
        id,
        BackupTarget::Local,
        BackupScope::All,
        origin,
        &[item("files"), item("db_site1_shop")],
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn settings_start_as_the_defaults_and_are_kept() {
    let (_dir, pool, _id) = setup().await;
    assert_eq!(settings(&pool).await.unwrap(), BackupSettings::default());
    let mut changed = BackupSettings {
        max_keep: 7,
        window_start: 1,
        ..BackupSettings::default()
    };
    save_settings(&pool, &changed).await.unwrap();
    assert_eq!(settings(&pool).await.unwrap(), changed);
    changed.max_keep = 0;
    assert!(save_settings(&pool, &changed).await.is_err());
}

#[tokio::test]
async fn a_policy_is_off_until_it_is_set_and_cannot_keep_more_than_allowed() {
    let (_dir, pool, id) = setup().await;
    assert!(!policy(&pool, id).await.unwrap().enabled);
    let wanted = Policy {
        enabled: true,
        frequency: BackupFrequency::Weekly,
        weekday: 2,
        scope: BackupScope::Files,
        keep: 3,
        targets: vec![BackupTarget::Local, BackupTarget::S3],
    };
    set_policy(&pool, id, &wanted).await.unwrap();
    assert_eq!(policy(&pool, id).await.unwrap(), wanted);
    let greedy = Policy {
        keep: 6,
        ..wanted.clone()
    };
    assert!(set_policy(&pool, id, &greedy).await.is_err());
    assert_eq!(policy(&pool, id).await.unwrap(), wanted);
}

#[tokio::test]
async fn only_sites_with_a_policy_on_are_scheduled() {
    let (_dir, pool, id) = setup().await;
    let other = site_named(&pool, "other.example", "s2", SiteStatus::Active).await;
    let failed = site_named(&pool, "third.example", "s3", SiteStatus::Failed).await;
    let on = Policy {
        enabled: true,
        ..Policy::default()
    };
    set_policy(&pool, id, &on).await.unwrap();
    set_policy(&pool, failed, &on).await.unwrap();
    set_policy(&pool, other, &Policy::default()).await.unwrap();
    let listed = scheduled(&pool).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].site_id, id);
    assert_eq!(listed[0].last, None);
    mark_scheduled(&pool, id, 12345).await.unwrap();
    assert_eq!(scheduled(&pool).await.unwrap()[0].last, Some(12345));
}

#[tokio::test]
async fn runs_belong_to_their_site_and_come_back_newest_first() {
    let (_dir, pool, id) = setup().await;
    let other = site_named(&pool, "other.example", "s2", SiteStatus::Active).await;
    let first = add(&pool, id, Origin::Manual).await;
    let second = add(&pool, id, Origin::Scheduled).await;
    let listed = runs(&pool, id).await.unwrap();
    assert_eq!(
        listed.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![second, first]
    );
    assert_eq!(listed[0].bytes, 20);
    assert!(matches!(
        run(&pool, other, first).await,
        Err(DbError::NotFound)
    ));
    assert!(runs(&pool, other).await.unwrap().is_empty());
    remove_run(&pool, other, first).await.unwrap();
    assert_eq!(
        runs(&pool, id).await.unwrap().len(),
        2,
        "another site's delete does nothing"
    );
    remove_run(&pool, id, first).await.unwrap();
    assert_eq!(runs(&pool, id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_bad_item_is_refused() {
    let (_dir, pool, id) = setup().await;
    let bad = RunItem {
        name: "../etc".into(),
        snapshot: "0123abcd".into(),
        bytes: 1,
    };
    assert!(
        add_run(
            &pool,
            id,
            BackupTarget::Local,
            BackupScope::All,
            Origin::Manual,
            &[bad]
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn the_oldest_beyond_the_limit_go_and_safety_copies_count_apart() {
    let (_dir, pool, id) = setup().await;
    let mut real = Vec::new();
    for _ in 0..4 {
        real.push(add(&pool, id, Origin::Scheduled).await);
    }
    let mut safe = Vec::new();
    for _ in 0..3 {
        safe.push(add(&pool, id, Origin::Safety).await);
    }
    let gone = surplus(&pool, id, BackupTarget::Local, 3).await.unwrap();
    // The oldest real backup and the oldest safety copy; nothing else.
    assert_eq!(
        gone.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![real[0], safe[0]]
    );
    assert!(
        surplus(&pool, id, BackupTarget::S3, 3)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        surplus(&pool, id, BackupTarget::Local, 9)
            .await
            .unwrap()
            .iter()
            .all(|r| r.origin == Origin::Safety)
    );
}

#[tokio::test]
async fn tasks_are_queued_once_claimed_one_at_a_time_and_finished() {
    let (_dir, pool, id) = setup().await;
    let first = queue_backup(
        &pool,
        id,
        BackupTarget::Local,
        BackupScope::All,
        Origin::Manual,
    )
    .await
    .unwrap();
    let again = queue_backup(
        &pool,
        id,
        BackupTarget::Local,
        BackupScope::All,
        Origin::Manual,
    )
    .await
    .unwrap();
    assert_eq!(first, again, "the same request is not queued twice");
    let other = queue_backup(
        &pool,
        id,
        BackupTarget::S3,
        BackupScope::Files,
        Origin::Manual,
    )
    .await
    .unwrap();
    assert_ne!(first, other);
    assert!(busy(&pool, id).await.unwrap());

    let claimed = claim_next_task(&pool).await.unwrap().unwrap();
    assert_eq!((claimed.id, claimed.action), (first, TaskAction::Backup));
    assert_eq!(claimed.status, TaskStatus::Running);
    finish_task(&pool, first, true, "", "").await.unwrap();
    let claimed = claim_next_task(&pool).await.unwrap().unwrap();
    assert_eq!(claimed.id, other);
    finish_task(&pool, other, false, "no space", "")
        .await
        .unwrap();
    assert!(claim_next_task(&pool).await.unwrap().is_none());
    assert!(!busy(&pool, id).await.unwrap());
    let shown = tasks(&pool, id, 10).await.unwrap();
    assert_eq!(shown[0].status, TaskStatus::Failed);
    assert_eq!(shown[0].message, "no space");
    assert_eq!(
        task(&pool, id, first).await.unwrap().status,
        TaskStatus::Done
    );
}

#[tokio::test]
async fn nothing_is_queued_for_a_site_that_is_not_set_up() {
    let (_dir, pool, _id) = setup().await;
    let failed = site_named(&pool, "broken.example", "s9", SiteStatus::Failed).await;
    let result = queue_backup(
        &pool,
        failed,
        BackupTarget::Local,
        BackupScope::All,
        Origin::Manual,
    )
    .await;
    assert!(matches!(result, Err(DbError::Conflict)));
    let missing = SiteId::new(999).unwrap();
    let result = queue_backup(
        &pool,
        missing,
        BackupTarget::Local,
        BackupScope::All,
        Origin::Manual,
    )
    .await;
    assert!(matches!(result, Err(DbError::NotFound)));
}

#[tokio::test]
async fn a_restore_delete_or_download_needs_a_backup_of_that_site() {
    let (_dir, pool, id) = setup().await;
    let other = site_named(&pool, "other.example", "s2", SiteStatus::Active).await;
    let run_id = add(&pool, id, Origin::Manual).await;
    assert!(matches!(
        queue_restore(&pool, other, run_id).await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        queue_delete(&pool, other, run_id).await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        queue_download(&pool, other, run_id, "files").await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        queue_download(&pool, id, run_id, "db_nothing").await,
        Err(DbError::NotFound)
    ));
    assert!(queue_restore(&pool, id, run_id).await.is_ok());
    assert!(
        queue_download(&pool, id, run_id, "db_site1_shop")
            .await
            .is_ok()
    );
    assert!(queue_delete(&pool, id, run_id).await.is_ok());
}

#[tokio::test]
async fn a_site_cannot_pile_up_work() {
    let (_dir, pool, id) = setup().await;
    let mut queued = 0;
    let mut refused = false;
    'all: for target in BackupTarget::ALL {
        for scope in BackupScope::ALL {
            for origin in BackupOrigin::ALL {
                match queue_backup(&pool, id, *target, *scope, *origin).await {
                    Ok(_) => queued += 1,
                    Err(DbError::Conflict) => {
                        refused = true;
                        break 'all;
                    }
                    Err(other) => panic!("{other}"),
                }
            }
        }
    }
    assert!(refused);
    assert_eq!(queued, MAX_PENDING_PER_SITE);
}

#[tokio::test]
async fn a_restore_that_was_running_is_failed_and_other_work_starts_over() {
    let (_dir, pool, id) = setup().await;
    let run_id = add(&pool, id, Origin::Manual).await;
    let restore = queue_restore(&pool, id, run_id).await.unwrap();
    let backup = queue_backup(
        &pool,
        id,
        BackupTarget::S3,
        BackupScope::All,
        Origin::Manual,
    )
    .await
    .unwrap();
    claim_next_task(&pool).await.unwrap();
    claim_next_task(&pool).await.unwrap();
    assert_eq!(settle_running_tasks(&pool).await.unwrap(), 1);
    assert_eq!(
        task(&pool, id, restore).await.unwrap().status,
        TaskStatus::Failed
    );
    assert_eq!(
        task(&pool, id, backup).await.unwrap().status,
        TaskStatus::Pending
    );
}

#[tokio::test]
async fn old_downloads_are_handed_back_once() {
    let (_dir, pool, id) = setup().await;
    let run_id = add(&pool, id, Origin::Manual).await;
    let download = queue_download(&pool, id, run_id, "files").await.unwrap();
    claim_next_task(&pool).await.unwrap();
    finish_task(&pool, download, true, "", "abc123")
        .await
        .unwrap();
    assert!(
        expire_downloads(&pool, 60).await.unwrap().is_empty(),
        "too new"
    );
    sqlx::query("UPDATE backup_tasks SET finished_at = '2000-01-01T00:00:00Z'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        expire_downloads(&pool, 60).await.unwrap(),
        vec![(download, "abc123".to_owned())]
    );
    assert!(expire_downloads(&pool, 60).await.unwrap().is_empty());
}

#[tokio::test]
async fn deleting_a_site_takes_its_backups_and_work_with_it() {
    let (_dir, pool, id) = setup().await;
    add(&pool, id, Origin::Manual).await;
    queue_backup(
        &pool,
        id,
        BackupTarget::Local,
        BackupScope::All,
        Origin::Manual,
    )
    .await
    .unwrap();
    set_policy(&pool, id, &Policy::default()).await.unwrap();
    sqlx::query("DELETE FROM sites WHERE id = ?")
        .bind(id.get())
        .execute(&pool)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM backup_runs) + (SELECT COUNT(*) FROM backup_tasks)
              + (SELECT COUNT(*) FROM site_backup_policy)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}
