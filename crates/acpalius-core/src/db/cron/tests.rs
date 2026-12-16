#![allow(clippy::unwrap_used)]

use super::*;
use crate::cron::{ConsoleCommand, ScriptPath, TaskArgs};
use crate::db::{claim_next_job, connect};
use crate::models::{
    CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind, SiteStatus,
};
use crate::validation::{DomainName, SiteUser};

async fn open() -> (tempfile::TempDir, SqlitePool, SiteId, SiteId) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    let first = active_site(&pool, "example.com").await;
    let second = active_site(&pool, "other.org").await;
    (dir, pool, first, second)
}

async fn active_site(pool: &SqlitePool, domain: &str) -> SiteId {
    let domain = DomainName::parse(domain).unwrap();
    let new = NewSite {
        site_user: SiteUser::suggest(&domain),
        domain,
        framework: Framework::Laravel,
        kind: SiteKind::Php,
        php_version: PhpVersion::Php84,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (id, _) = panel::create_site(pool, &new).await.unwrap();
    panel::set_site_status(pool, id, SiteStatus::Active)
        .await
        .unwrap();
    drain(pool).await;
    id
}

async fn drain(pool: &SqlitePool) -> Vec<String> {
    let mut kinds = Vec::new();
    while let Some(job) = claim_next_job(pool).await.unwrap() {
        kinds.push(job.job_type);
    }
    kinds
}

fn script() -> Task {
    Task::PhpScript {
        script: ScriptPath::parse("jobs/run.php").unwrap(),
        args: TaskArgs::parse("--fast").unwrap(),
    }
}

fn every_five() -> Schedule {
    Schedule::parse("*/5 * * * *").unwrap()
}

#[tokio::test]
async fn a_task_is_stored_and_the_daemon_is_asked_to_build_it() {
    let (_dir, pool, id, _) = open().await;
    let job = create(&pool, id, &script(), &every_five()).await.unwrap();
    assert_eq!(drain(&pool).await, ["sync_cron"]);

    let listed = list(&pool, id).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, job);
    assert_eq!(listed[0].task, script());
    assert_eq!(listed[0].schedule.as_str(), "*/5 * * * *");
    assert!(listed[0].enabled && !listed[0].run_requested);
}

#[tokio::test]
async fn tasks_belong_to_one_site() {
    let (_dir, pool, id, other) = open().await;
    let job = create(&pool, id, &script(), &every_five()).await.unwrap();
    drain(&pool).await;

    assert!(matches!(
        set_enabled(&pool, other, job, false).await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        request_run(&pool, other, job).await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        delete(&pool, other, job).await,
        Err(DbError::NotFound)
    ));
    assert!(drain(&pool).await.is_empty());
    assert!(list(&pool, other).await.unwrap().is_empty());
    assert!(list(&pool, id).await.unwrap()[0].enabled);
}

#[tokio::test]
async fn pausing_running_and_deleting_queue_the_daemon() {
    let (_dir, pool, id, _) = open().await;
    let job = create(&pool, id, &Task::LaravelSchedule, &every_five())
        .await
        .unwrap();
    drain(&pool).await;

    set_enabled(&pool, id, job, false).await.unwrap();
    assert!(!list(&pool, id).await.unwrap()[0].enabled);
    assert_eq!(drain(&pool).await, ["sync_cron"]);

    request_run(&pool, id, job).await.unwrap();
    assert!(list(&pool, id).await.unwrap()[0].run_requested);
    assert_eq!(drain(&pool).await, ["sync_cron"]);
    clear_run_request(&pool, id, job).await.unwrap();
    assert!(!list(&pool, id).await.unwrap()[0].run_requested);

    delete(&pool, id, job).await.unwrap();
    assert!(list(&pool, id).await.unwrap().is_empty());
    assert_eq!(drain(&pool).await, ["sync_cron"]);
}

#[tokio::test]
async fn a_site_has_a_limited_number_of_tasks() {
    let (_dir, pool, id, other) = open().await;
    for _ in 0..MAX_JOBS_PER_SITE {
        create(&pool, id, &script(), &every_five()).await.unwrap();
    }
    assert!(matches!(
        create(&pool, id, &script(), &every_five()).await,
        Err(DbError::LimitExceeded)
    ));
    create(&pool, other, &script(), &every_five())
        .await
        .unwrap();
}

#[tokio::test]
async fn only_a_site_that_is_set_up_gets_tasks() {
    let (_dir, pool, id, _) = open().await;
    panel::set_site_status(&pool, id, SiteStatus::Failed)
        .await
        .unwrap();
    assert!(matches!(
        create(&pool, id, &script(), &every_five()).await,
        Err(DbError::Conflict)
    ));
    let missing = SiteId::new(999).unwrap();
    assert!(matches!(
        create(&pool, missing, &script(), &every_five()).await,
        Err(DbError::NotFound)
    ));
}

#[tokio::test]
async fn deleting_the_site_removes_its_tasks() {
    let (_dir, pool, id, _) = open().await;
    let task = Task::SymfonyConsole {
        command: ConsoleCommand::parse("app:report").unwrap(),
        args: TaskArgs::default(),
    };
    create(&pool, id, &task, &every_five()).await.unwrap();
    panel::delete_site_row(&pool, id).await.unwrap();
    assert!(list(&pool, id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_row_that_fails_validation_is_reported() {
    let (_dir, pool, id, _) = open().await;
    let key = id.get();
    sqlx::query!(
        "INSERT INTO site_cron_jobs (site_id, kind, target, args, schedule)
         VALUES (?, 'php_script', '../x.php', '', '* * * * *')",
        key
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(list(&pool, id).await, Err(DbError::Corrupt(_))));
}
