use sqlx::sqlite::SqlitePool;

use super::*;
use crate::db::{connect, get_site, panel};
use crate::dbauth::new_credential;
use crate::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind};
use crate::validation::{DbName, DomainName, SiteUser};

async fn open() -> (tempfile::TempDir, SqlitePool, SiteId) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    let id = site(&pool, "example.com").await;
    (dir, pool, id)
}

async fn site(pool: &SqlitePool, domain: &str) -> SiteId {
    let new = NewSite {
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
    panel::create_site(pool, &new).await.unwrap().0
}

async fn jobs(pool: &SqlitePool) -> Vec<String> {
    let mut kinds = Vec::new();
    while let Some(job) = crate::db::claim_next_job(pool).await.unwrap() {
        kinds.push(job.job_type);
    }
    kinds
}

async fn add(
    pool: &SqlitePool,
    id: SiteId,
    engine: DbEngine,
    suffix: &str,
) -> Result<i64, DbError> {
    let name = DbName::new(id, suffix).unwrap();
    let credential = new_credential(engine).unwrap();
    create_database(pool, id, &name, &name, &credential.verifier)
        .await
        .map(|(database, _)| database)
}

#[tokio::test]
async fn creating_a_database_records_it_and_queues_the_work() {
    let (_dir, pool, id) = open().await;
    jobs(&pool).await;
    let database = add(&pool, id, DbEngine::Mariadb, "app").await.unwrap();

    let list = list_databases(&pool, id).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].id, list[0].name.as_str(), list[0].status),
        (database, "s1_app", DatabaseStatus::Pending)
    );
    assert_eq!(list[0].verifier.engine(), DbEngine::Mariadb);
    assert_eq!(jobs(&pool).await, ["sync_databases"]);

    // The same name is free on the other engine only.
    assert!(matches!(
        add(&pool, id, DbEngine::Mariadb, "app").await,
        Err(DbError::Conflict)
    ));
    add(&pool, id, DbEngine::Postgresql, "app").await.unwrap();
}

#[tokio::test]
async fn removal_is_a_mark_the_daemon_acts_on() {
    let (_dir, pool, id) = open().await;
    let database = add(&pool, id, DbEngine::Postgresql, "app").await.unwrap();
    jobs(&pool).await;
    let other = site(&pool, "other.example.com").await;

    assert!(matches!(
        request_database_removal(&pool, other, database).await,
        Err(DbError::NotFound)
    ));
    request_database_removal(&pool, id, database).await.unwrap();
    assert_eq!(
        list_databases(&pool, id).await.unwrap()[0].status,
        DatabaseStatus::Deleting
    );
    // A database on its way out cannot come back through a password change.
    let credential = new_credential(DbEngine::Postgresql).unwrap();
    assert!(matches!(
        set_database_verifier(&pool, id, database, &credential.verifier).await,
        Err(DbError::NotFound)
    ));

    delete_database_row(&pool, database).await.unwrap();
    assert!(list_databases(&pool, id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_new_password_is_applied_by_another_sync() {
    let (_dir, pool, id) = open().await;
    let database = add(&pool, id, DbEngine::Mariadb, "app").await.unwrap();
    set_database_status(&pool, database, DatabaseStatus::Active)
        .await
        .unwrap();
    jobs(&pool).await;

    let credential = new_credential(DbEngine::Mariadb).unwrap();
    set_database_verifier(&pool, id, database, &credential.verifier)
        .await
        .unwrap();

    let database = &list_databases(&pool, id).await.unwrap()[0];
    assert_eq!(database.verifier, credential.verifier);
    assert_eq!(database.status, DatabaseStatus::Pending);
    assert_eq!(jobs(&pool).await, ["sync_databases"]);
}

#[tokio::test]
async fn redis_settings_are_stored_and_queued() {
    let (_dir, pool, id) = open().await;
    jobs(&pool).await;
    assert_eq!(redis_memory_mb(&pool, id).await.unwrap().get(), 64);

    set_redis(&pool, id, true, RedisMemory::new(128).unwrap())
        .await
        .unwrap();

    assert!(get_site(&pool, id).await.unwrap().redis_enabled);
    assert_eq!(redis_memory_mb(&pool, id).await.unwrap().get(), 128);
    assert_eq!(jobs(&pool).await, ["sync_redis"]);
    assert!(RedisMemory::new(15).is_err() && RedisMemory::new(4097).is_err());
}

#[tokio::test]
async fn nothing_is_added_to_a_site_being_deleted() {
    let (_dir, pool, id) = open().await;
    panel::request_site_job(&pool, id, JobKind::DeleteSite)
        .await
        .unwrap();
    assert!(matches!(
        add(&pool, id, DbEngine::Mariadb, "app").await,
        Err(DbError::Conflict)
    ));
    assert!(matches!(
        set_redis(&pool, id, true, RedisMemory::new(64).unwrap()).await,
        Err(DbError::Conflict)
    ));
}
