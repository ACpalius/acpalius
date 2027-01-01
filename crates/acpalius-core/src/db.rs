//! `state.db`: the single source of truth (SQLite in WAL mode).

pub mod access;
pub mod accounts;
pub mod acme;
pub mod apps;
pub mod audit;
pub mod backup;
pub mod certificates;
pub mod cloudflare;
pub mod config;
pub mod cron;
pub mod events;
pub mod firewall;
pub mod ftp;
pub mod isolation;
pub mod malware;
pub mod panel;
pub mod passkeys;
pub mod php_versions;
pub mod roles;
pub mod services;
pub mod support;
pub mod traffic;
pub mod wordpress;

use std::path::Path;
use std::time::Duration;

pub use sqlx::sqlite::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

use crate::models::{
    CageLimits, Framework, Job, JobStatus, NewSite, PhpVersion, RuntimeMode, Site, SiteKind,
    SiteStatus,
};
use crate::validation::{DomainName, ProxyUpstream, SiteId, SiteUser, ValidationError};

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database query failed: {0}")]
    Query(#[from] sqlx::Error),
    #[error("database migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("stored value failed validation: {0}")]
    Corrupt(#[from] ValidationError),
    #[error("record not found")]
    NotFound,
    #[error("record already exists or the change is not allowed now")]
    Conflict,
    #[error("stored site is missing its Linux user")]
    MissingSiteUser,
    #[error("site assignments exceed the account limit")]
    LimitExceeded,
}

/// Unique constraint violations are the caller's mistake, not a failed query.
fn conflict_on_duplicate(error: sqlx::Error) -> DbError {
    match error.as_database_error() {
        Some(db) if db.is_unique_violation() => DbError::Conflict,
        _ => DbError::Query(error),
    }
}

fn options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_millis(5000))
}

/// Opens a database the daemon has already created. Used by the panel.
pub async fn open_existing(path: &Path) -> Result<SqlitePool, DbError> {
    Ok(SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options(path))
        .await?)
}

/// SQLite's own check of the file: `ok`, or the first problems it found.
pub async fn integrity_check(pool: &SqlitePool) -> Result<String, DbError> {
    let lines: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(pool)
        .await?;
    Ok(lines.into_iter().take(3).collect::<Vec<_>>().join("; "))
}

/// Opens (creating if needed) the database and applies pending migrations.
pub async fn connect(path: &Path) -> Result<SqlitePool, DbError> {
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options(path).create_if_missing(true))
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;
    Ok(pool)
}

pub async fn insert_site(pool: &SqlitePool, site: &NewSite) -> Result<SiteId, DbError> {
    let domain = site.domain.as_str();
    let site_user = site.site_user.as_str();
    let (framework, template) = site.framework.columns();
    let kind = site.kind.name();
    let upstream = site.kind.upstream().map(ProxyUpstream::as_str);
    let php_version = site.php_version.as_str();
    let runtime_mode = site.runtime_mode.as_str();
    let memory = i64::from(site.limits.memory_limit_mb());
    let cpu = i64::from(site.limits.cpu_quota_pct());
    let disk = i64::from(site.limits.disk_limit_gb());
    let transfer = i64::from(site.limits.monthly_transfer_gb());
    let result = sqlx::query!(
        "INSERT INTO sites (domain, site_user, framework, kind, proxy_upstream, php_version, runtime_mode,
             memory_limit_mb, cpu_quota_pct, disk_limit_gb, monthly_transfer_gb,
             redis_enabled, varnish_enabled, template)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        domain,
        site_user,
        framework,
        kind,
        upstream,
        php_version,
        runtime_mode,
        memory,
        cpu,
        disk,
        transfer,
        site.redis_enabled,
        site.varnish_enabled,
        template,
    )
    .execute(pool)
    .await?;
    Ok(SiteId::new(result.last_insert_rowid())?)
}

struct SiteRow {
    id: i64,
    domain: String,
    site_user: Option<String>,
    framework: String,
    kind: String,
    proxy_upstream: Option<String>,
    php_version: String,
    runtime_mode: String,
    memory_limit_mb: i64,
    cpu_quota_pct: i64,
    disk_limit_gb: i64,
    monthly_transfer_gb: i64,
    tasks_max: i64,
    io_weight: i64,
    io_read_mbps: i64,
    io_write_mbps: i64,
    inodes: i64,
    php_workers: i64,
    db_connections: i64,
    db_queries_per_hour: i64,
    redis_enabled: bool,
    varnish_enabled: bool,
    cf_zone_id: Option<String>,
    status: String,
}

/// Stored values are validated again: the web process can write this file.
impl TryFrom<SiteRow> for Site {
    type Error = DbError;

    fn try_from(row: SiteRow) -> Result<Self, Self::Error> {
        let site_user = row.site_user.ok_or(DbError::MissingSiteUser)?;
        Ok(Site {
            id: SiteId::new(row.id)?,
            domain: DomainName::parse(&row.domain)?,
            site_user: SiteUser::parse(&site_user)?,
            framework: Framework::parse(&row.framework)?,
            kind: SiteKind::parse(&row.kind, row.proxy_upstream.as_deref())?,
            php_version: PhpVersion::parse(&row.php_version)?,
            runtime_mode: RuntimeMode::parse(&row.runtime_mode)?,
            limits: CageLimits::with_quotas(
                u32::try_from(row.memory_limit_mb).unwrap_or(0),
                u32::try_from(row.cpu_quota_pct).unwrap_or(0),
                u32::try_from(row.disk_limit_gb).unwrap_or(0),
                u32::try_from(row.monthly_transfer_gb).unwrap_or(0),
            )?
            .with_isolation({
                let number = |value: i64| u32::try_from(value).unwrap_or(u32::MAX);
                crate::isolation::Isolation::new(
                    number(row.tasks_max),
                    number(row.io_weight),
                    number(row.io_read_mbps),
                    number(row.io_write_mbps),
                    number(row.inodes),
                    number(row.php_workers),
                    number(row.db_connections),
                    number(row.db_queries_per_hour),
                )?
            }),
            redis_enabled: row.redis_enabled,
            varnish_enabled: row.varnish_enabled,
            cf_zone_id: row.cf_zone_id,
            status: SiteStatus::parse(&row.status)?,
        })
    }
}

pub async fn get_site(pool: &SqlitePool, id: SiteId) -> Result<Site, DbError> {
    let key = id.get();
    sqlx::query_as!(
        SiteRow,
        r#"SELECT id AS "id!: i64", domain, site_user, COALESCE(NULLIF(template, ''), framework) AS "framework!: String", kind, proxy_upstream, php_version, runtime_mode, memory_limit_mb,
                  cpu_quota_pct, disk_limit_gb, monthly_transfer_gb,
                  tasks_max, io_weight, io_read_mbps, io_write_mbps, inodes, php_workers,
                  db_connections, db_queries_per_hour,
                  redis_enabled AS "redis_enabled: bool",
                  varnish_enabled AS "varnish_enabled: bool", cf_zone_id, status
           FROM sites WHERE id = ?"#,
        key
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound)?
    .try_into()
}

pub async fn enqueue_job(
    pool: &SqlitePool,
    job_type: &str,
    payload_json: &str,
) -> Result<i64, DbError> {
    let result = sqlx::query!(
        "INSERT INTO jobs (job_type, payload_json) VALUES (?, ?)",
        job_type,
        payload_json
    )
    .execute(pool)
    .await?;
    Ok(result.last_insert_rowid())
}

struct JobRow {
    id: i64,
    job_type: String,
    payload_json: String,
    status: String,
    log_output: String,
    created_at: String,
    finished_at: Option<String>,
}

impl TryFrom<JobRow> for Job {
    type Error = DbError;

    fn try_from(row: JobRow) -> Result<Self, Self::Error> {
        Ok(Job {
            id: row.id,
            job_type: row.job_type,
            payload_json: row.payload_json,
            status: JobStatus::parse(&row.status)?,
            log_output: row.log_output,
            created_at: row.created_at,
            finished_at: row.finished_at,
        })
    }
}

/// How many jobs wait or run.
pub async fn active_jobs(pool: &SqlitePool) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM jobs WHERE status IN ('pending', 'running')"#
    )
    .fetch_one(pool)
    .await?)
}

/// The newest jobs first.
pub async fn latest_jobs(pool: &SqlitePool, limit: i64) -> Result<Vec<Job>, DbError> {
    let rows = sqlx::query_as!(
        JobRow,
        r#"SELECT id AS "id!", job_type AS "job_type!", payload_json AS "payload_json!",
                  status AS "status!", log_output AS "log_output!",
                  created_at AS "created_at!", finished_at
           FROM jobs ORDER BY id DESC LIMIT ?"#,
        limit
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(Job::try_from).collect()
}

/// Atomically moves the oldest pending job to `running` and returns it.
pub async fn claim_next_job(pool: &SqlitePool) -> Result<Option<Job>, DbError> {
    let row = sqlx::query_as!(
        JobRow,
        r#"UPDATE jobs SET status = 'running'
           WHERE id = (SELECT id FROM jobs WHERE status = 'pending' ORDER BY id LIMIT 1)
           RETURNING id AS "id!", job_type AS "job_type!",
                     payload_json AS "payload_json!", status AS "status!",
                     log_output AS "log_output!", created_at AS "created_at!",
                     finished_at"#
    )
    .fetch_optional(pool)
    .await?;
    row.map(Job::try_from).transpose()
}

/// Finishes a running job. Fails with `NotFound` if it is not running.
pub async fn finish_job(
    pool: &SqlitePool,
    id: i64,
    success: bool,
    log_output: &str,
) -> Result<(), DbError> {
    let status = if success {
        JobStatus::Done
    } else {
        JobStatus::Failed
    }
    .as_str();
    let result = sqlx::query!(
        "UPDATE jobs
         SET status = ?, log_output = ?,
             finished_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ? AND status = 'running'",
        status,
        log_output,
        id
    )
    .execute(pool)
    .await?;
    if result.rows_affected() == 1 {
        Ok(())
    } else {
        Err(DbError::NotFound)
    }
}

pub async fn get_job(pool: &SqlitePool, id: i64) -> Result<Job, DbError> {
    let row = sqlx::query_as!(
        JobRow,
        r#"SELECT id, job_type, payload_json, status, log_output, created_at, finished_at
           FROM jobs WHERE id = ?"#,
        id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound)?;
    Job::try_from(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn open() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = connect(&dir.path().join("state.db")).await.unwrap();
        (dir, pool)
    }

    fn new_site(domain: &str) -> NewSite {
        NewSite {
            domain: DomainName::parse(domain).unwrap(),
            site_user: SiteUser::parse("testsite").unwrap(),
            framework: Framework::Laravel,
            kind: SiteKind::Php,
            php_version: PhpVersion::Php83,
            runtime_mode: RuntimeMode::Fpm,
            limits: CageLimits::new(512, 100).unwrap(),
            redis_enabled: true,
            varnish_enabled: false,
        }
    }

    #[tokio::test]
    async fn connection_uses_the_mandatory_pragmas() {
        let (_dir, pool) = open().await;
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap();
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        let busy_timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            (journal.as_str(), foreign_keys, busy_timeout),
            ("wal", 1, 5000)
        );
    }

    #[tokio::test]
    async fn reopening_an_existing_database_keeps_data() {
        let (dir, pool) = open().await;
        let id = insert_site(&pool, &new_site("example.com")).await.unwrap();
        pool.close().await;

        let reopened = connect(&dir.path().join("state.db")).await.unwrap();
        assert_eq!(get_site(&reopened, id).await.unwrap().id, id);
    }

    #[tokio::test]
    async fn the_panel_cannot_create_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        assert!(open_existing(&path).await.is_err());
        assert!(!path.exists());

        connect(&path).await.unwrap().close().await;
        assert!(open_existing(&path).await.is_ok());
    }

    #[tokio::test]
    async fn sites_round_trip() {
        let (_dir, pool) = open().await;
        let new = new_site("example.com");
        let id = insert_site(&pool, &new).await.unwrap();
        let site = get_site(&pool, id).await.unwrap();

        assert_eq!(site.domain, new.domain);
        assert_eq!(site.framework, new.framework);
        assert_eq!(site.php_version, new.php_version);
        assert_eq!(site.runtime_mode, new.runtime_mode);
        assert_eq!(site.limits, new.limits);
        assert_eq!((site.redis_enabled, site.varnish_enabled), (true, false));
        assert_eq!(site.status, SiteStatus::Pending);
        assert_eq!(site.cf_zone_id, None);
        assert_eq!(site.site_user.as_str(), "testsite");
    }

    #[tokio::test]
    async fn domains_are_unique_and_ids_are_never_reused() {
        let (_dir, pool) = open().await;
        let first = insert_site(&pool, &new_site("example.com")).await.unwrap();
        assert!(insert_site(&pool, &new_site("example.com")).await.is_err());

        sqlx::query("DELETE FROM sites")
            .execute(&pool)
            .await
            .unwrap();
        let next = insert_site(&pool, &new_site("example.com")).await.unwrap();
        assert!(next.get() > first.get());
    }

    #[tokio::test]
    async fn missing_and_tampered_rows_are_errors() {
        let (_dir, pool) = open().await;
        let missing = SiteId::new(99).unwrap();
        assert!(matches!(
            get_site(&pool, missing).await,
            Err(DbError::NotFound)
        ));

        let id = insert_site(&pool, &new_site("example.com")).await.unwrap();
        sqlx::query("UPDATE sites SET domain = 'x.com;\nroot /;'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            get_site(&pool, id).await,
            Err(DbError::Corrupt(_))
        ));
    }

    #[tokio::test]
    async fn jobs_are_claimed_in_order_and_only_once() {
        let (_dir, pool) = open().await;
        let first = enqueue_job(&pool, "apply_vhost", r#"{"site_id":1}"#)
            .await
            .unwrap();
        let second = enqueue_job(&pool, "apply_cage", r#"{"site_id":1}"#)
            .await
            .unwrap();

        let claimed = claim_next_job(&pool).await.unwrap().unwrap();
        assert_eq!((claimed.id, claimed.status), (first, JobStatus::Running));
        assert_eq!(claim_next_job(&pool).await.unwrap().unwrap().id, second);
        assert!(claim_next_job(&pool).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn only_running_jobs_can_be_finished() {
        let (_dir, pool) = open().await;
        let id = enqueue_job(&pool, "apply_vhost", "{}").await.unwrap();
        assert!(finish_job(&pool, id, true, "").await.is_err());

        claim_next_job(&pool).await.unwrap();
        finish_job(&pool, id, false, "openresty -t failed")
            .await
            .unwrap();
        let job = get_job(&pool, id).await.unwrap();
        assert_eq!(job.status, JobStatus::Failed);
        assert_eq!(job.log_output, "openresty -t failed");
        assert!(job.finished_at.is_some());
        assert!(finish_job(&pool, id, true, "").await.is_err());
    }
}
