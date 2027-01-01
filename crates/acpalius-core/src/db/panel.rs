//! What the panel does with sites: every change that needs root is recorded
//! together with the job that makes the daemon carry it out.

use sqlx::sqlite::{SqliteConnection, SqlitePool};

use super::{DbError, JobRow, SiteRow, conflict_on_duplicate};
use crate::models::{CageLimits, Job, JobKind, JobPayload, NewSite, Site, SiteStatus};
use crate::php::WebRoot;
use crate::ssh::SshPublicKey;
use crate::validation::{DomainName, Label, ProxyUpstream, SiteId, SiteUser};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshKey {
    pub id: i64,
    pub site_id: SiteId,
    pub name: Label,
    pub key: SshPublicKey,
    pub created_at: String,
}

pub async fn list_sites(pool: &SqlitePool) -> Result<Vec<Site>, DbError> {
    let rows = sqlx::query_as!(
        SiteRow,
        r#"SELECT id AS "id!: i64", domain, site_user, COALESCE(NULLIF(template, ''), framework) AS "framework!: String", kind, proxy_upstream, php_version, runtime_mode, memory_limit_mb,
                  cpu_quota_pct, disk_limit_gb, monthly_transfer_gb,
                  tasks_max, io_weight, io_read_mbps, io_write_mbps, inodes, php_workers,
                  db_connections, db_queries_per_hour,
                  redis_enabled AS "redis_enabled: bool",
                  varnish_enabled AS "varnish_enabled: bool", cf_zone_id, status
           FROM sites ORDER BY id"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(Site::try_from).collect()
}

/// Most sites one search returns.
pub const SEARCH_LIMIT: i64 = 20;

/// Sites whose domain contains `text`, by domain, at most [`SEARCH_LIMIT`].
/// The panel asks while somebody types, so it never lists every site.
pub async fn search_sites(
    pool: &SqlitePool,
    text: &str,
) -> Result<Vec<(SiteId, DomainName)>, DbError> {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    // `%`, `_` and the escape itself are literal characters here.
    let mut pattern = String::from("%");
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, domain FROM sites WHERE domain LIKE ? ESCAPE '\\' ORDER BY domain LIMIT ?",
    )
    .bind(pattern)
    .bind(SEARCH_LIMIT)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(id, domain)| Ok((SiteId::new(id)?, DomainName::parse(&domain)?)))
        .collect()
}

/// Inserts the site and queues its provisioning in one transaction.
pub async fn create_site(pool: &SqlitePool, site: &NewSite) -> Result<(SiteId, i64), DbError> {
    create_site_with_owner(pool, site, None, None, None).await
}

/// Same, for a site the daemon then fills with what `source` holds.
pub async fn create_copy(
    pool: &SqlitePool,
    site: &NewSite,
    source: SiteId,
) -> Result<(SiteId, i64), DbError> {
    create_site_with_owner(pool, site, None, Some(source), None).await
}

/// The site `id` still has to be filled from.
pub async fn copy_source(pool: &SqlitePool, id: SiteId) -> Result<Option<SiteId>, DbError> {
    let source: Option<i64> = sqlx::query_scalar("SELECT copy_of FROM sites WHERE id = ?")
        .bind(id.get())
        .fetch_one(pool)
        .await?;
    Ok(source.map(SiteId::new).transpose()?)
}

pub async fn clear_copy(pool: &SqlitePool, id: SiteId) -> Result<(), DbError> {
    sqlx::query("UPDATE sites SET copy_of = NULL WHERE id = ?")
        .bind(id.get())
        .execute(pool)
        .await?;
    Ok(())
}

/// The name suggested for the domain, numbered when a site has it already.
pub async fn free_site_user(pool: &SqlitePool, domain: &DomainName) -> Result<SiteUser, DbError> {
    let taken: Vec<String> = list_sites(pool)
        .await?
        .into_iter()
        .map(|site| site.site_user.as_str().to_owned())
        .collect();
    let base = SiteUser::suggest(domain);
    let mut name = base.clone();
    let mut number = 1_u32;
    while taken.iter().any(|other| other == name.as_str()) {
        number += 1;
        let suffix = number.to_string();
        let kept = base.as_str().len().min(32 - suffix.len());
        name = SiteUser::parse(&format!("{}{suffix}", &base.as_str()[..kept]))?;
    }
    Ok(name)
}

/// Creates a site and optionally assigns it to a panel user in the same
/// transaction as its provisioning job.
pub async fn create_site_for_user(
    pool: &SqlitePool,
    site: &NewSite,
    user_id: i64,
) -> Result<(SiteId, i64), DbError> {
    create_site_with_owner(pool, site, Some(user_id), None, None).await
}

/// Creates a site whose limits were copied from an isolation profile, so that
/// the page can say which profile the site follows.
pub async fn create_site_in_profile(
    pool: &SqlitePool,
    site: &NewSite,
    owner_user_id: Option<i64>,
    profile_id: Option<i64>,
) -> Result<(SiteId, i64), DbError> {
    create_site_with_owner(pool, site, owner_user_id, None, profile_id).await
}

const DEFAULT_MEMCACHED_MB: i64 = 64;

async fn create_site_with_owner(
    pool: &SqlitePool,
    site: &NewSite,
    owner_user_id: Option<i64>,
    copy_of: Option<SiteId>,
    profile_id: Option<i64>,
) -> Result<(SiteId, i64), DbError> {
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

    let mut tx = pool.begin().await?;
    // A name another site sends visitors on from is as taken as a site's own.
    let claimed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sites
         WHERE instr(char(10) || redirect_domains || char(10), char(10) || ? || char(10)) > 0",
    )
    .bind(domain)
    .fetch_one(&mut *tx)
    .await?;
    if claimed > 0 {
        return Err(DbError::Conflict);
    }
    // Nor is the panel's own name, or the www name of a site that answers to it.
    let used: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM settings WHERE name = ?2 AND value IN (?1, 'www.' || ?1))
              + (SELECT COUNT(*) FROM sites
                 WHERE (www_redirect != '' AND 'www.' || domain = ?1) OR domain = 'www.' || ?1)",
    )
    .bind(domain)
    .bind(crate::admin::PANEL_DOMAIN_SETTING)
    .fetch_one(&mut *tx)
    .await?;
    if used > 0 {
        return Err(DbError::Conflict);
    }
    let inserted = sqlx::query!(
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
    .execute(&mut *tx)
    .await
    .map_err(conflict_on_duplicate)?;
    let id = SiteId::new(inserted.last_insert_rowid())?;
    if let Some(profile) = profile_id {
        let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM isolation_profiles WHERE id = ?")
            .bind(profile)
            .fetch_one(&mut *tx)
            .await?;
        if known == 0 {
            return Err(DbError::NotFound);
        }
    }
    let isolation = site.limits.isolation();
    sqlx::query(
        "UPDATE sites SET tasks_max = ?, io_weight = ?, io_read_mbps = ?, io_write_mbps = ?,
             inodes = ?, php_workers = ?, db_connections = ?, db_queries_per_hour = ?,
             profile_id = ? WHERE id = ?",
    )
    .bind(i64::from(isolation.tasks_max()))
    .bind(i64::from(isolation.io_weight()))
    .bind(i64::from(isolation.io_read_mbps()))
    .bind(i64::from(isolation.io_write_mbps()))
    .bind(i64::from(isolation.inodes()))
    .bind(i64::from(isolation.php_workers()))
    .bind(i64::from(isolation.db_connections()))
    .bind(i64::from(isolation.db_queries_per_hour()))
    .bind(profile_id)
    .bind(id.get())
    .execute(&mut *tx)
    .await?;
    if let Some(root) = WebRoot::for_new_site(site.framework) {
        let (key, path) = (id.get(), root.as_str());
        sqlx::query!("UPDATE sites SET root_dir = ? WHERE id = ?", path, key)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(user_id) = owner_user_id {
        let account = sqlx::query!("SELECT role, max_sites FROM users WHERE id = ?", user_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(DbError::NotFound)?;
        if account.role == "site_manager" {
            let assigned = sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "count!: i64" FROM user_sites WHERE user_id = ?"#,
                user_id
            )
            .fetch_one(&mut *tx)
            .await?;
            if assigned >= account.max_sites {
                return Err(DbError::LimitExceeded);
            }
        }
        sqlx::query!(
            "INSERT INTO user_sites (user_id, site_id) VALUES (?, ?)",
            user_id,
            id.get()
        )
        .execute(&mut *tx)
        .await
        .map_err(conflict_on_duplicate)?;
        if account.role == "site_manager" {
            super::isolation::require_budget(&mut tx, user_id).await?;
        }
    }
    if site.kind.runs_php() {
        // Unasked for, so it takes nothing from an account's memory ceiling.
        sqlx::query(
            "UPDATE sites SET memcached_mb = ? WHERE id = ? AND NOT EXISTS
                 (SELECT 1 FROM users WHERE id = ? AND role != 'admin' AND budget_memory_mb > 0)",
        )
        .bind(DEFAULT_MEMCACHED_MB)
        .bind(id.get())
        .bind(owner_user_id)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(source) = copy_of {
        sqlx::query("UPDATE sites SET copy_of = ? WHERE id = ?")
            .bind(source.get())
            .bind(id.get())
            .execute(&mut *tx)
            .await?;
    }
    let job = queue(&mut tx, id, JobKind::ProvisionSite).await?;
    tx.commit().await?;
    Ok((id, job))
}

/// Updates the site's resource limits and queues their application atomically.
pub async fn set_site_limits(
    pool: &SqlitePool,
    id: SiteId,
    limits: CageLimits,
) -> Result<i64, DbError> {
    super::isolation::set_site_limits(pool, id, limits).await
}

/// Takes an installed site off the air, or puts it back, and queues the job
/// that makes the server match.
pub async fn set_suspended(pool: &SqlitePool, id: SiteId, suspended: bool) -> Result<i64, DbError> {
    let status = if suspended {
        SiteStatus::Suspended
    } else {
        SiteStatus::Active
    };
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    let changed = sqlx::query(
        "UPDATE sites SET status = ? WHERE id = ? AND status IN ('active', 'suspended')",
    )
    .bind(status.as_str())
    .bind(id.get())
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::Conflict);
    }
    let job = queue(&mut tx, id, JobKind::ApplySite).await?;
    tx.commit().await?;
    Ok(job)
}

/// Queues `kind` for an existing site. An identical job that has not started
/// yet is reused. Nothing but the deletion itself is accepted once a site is
/// being deleted.
pub async fn request_site_job(
    pool: &SqlitePool,
    id: SiteId,
    kind: JobKind,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, kind).await?;
    if kind == JobKind::ProvisionSite {
        // Only a setup that did not finish can be asked for again: building a
        // suspended site would lift the suspension.
        let status: String = sqlx::query_scalar("SELECT status FROM sites WHERE id = ?")
            .bind(id.get())
            .fetch_one(&mut *tx)
            .await?;
        if !matches!(status.as_str(), "failed" | "pending") {
            return Err(DbError::Conflict);
        }
        // A setup that is running now is the one asked for.
        let payload = serde_json::to_string(&JobPayload { site_id: id })
            .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        let running: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM jobs WHERE job_type = ? AND payload_json = ? AND status = 'running'",
        )
        .bind(kind.as_str())
        .bind(payload)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(job) = running {
            return Ok(job);
        }
        update_status(&mut tx, id, SiteStatus::Pending).await?;
    }
    let job = queue(&mut tx, id, kind).await?;
    tx.commit().await?;
    Ok(job)
}

pub(super) async fn ensure_site_accepts(
    conn: &mut SqliteConnection,
    id: SiteId,
    kind: JobKind,
) -> Result<(), DbError> {
    let key = id.get();
    // Writing first takes the write lock, so the checks cannot go stale.
    let found = sqlx::query!("UPDATE sites SET status = status WHERE id = ?", key)
        .execute(&mut *conn)
        .await?;
    if found.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    if kind == JobKind::DeleteSite {
        return Ok(());
    }
    let deleting = JobKind::DeleteSite.as_str();
    let open: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "open!: i64" FROM jobs
           WHERE job_type = ? AND status IN ('pending', 'running')
             AND json_extract(payload_json, '$.site_id') = ?"#,
        deleting,
        key
    )
    .fetch_one(&mut *conn)
    .await?;
    if open == 0 {
        Ok(())
    } else {
        Err(DbError::Conflict)
    }
}

pub(super) async fn queue(
    conn: &mut SqliteConnection,
    id: SiteId,
    kind: JobKind,
) -> Result<i64, DbError> {
    let job_type = kind.as_str();
    let payload = serde_json::to_string(&JobPayload { site_id: id })
        .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    let pending = sqlx::query_scalar!(
        r#"SELECT id AS "id!" FROM jobs
           WHERE job_type = ? AND payload_json = ? AND status = 'pending'
           ORDER BY id LIMIT 1"#,
        job_type,
        payload
    )
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(job) = pending {
        return Ok(job);
    }
    let inserted = sqlx::query!(
        "INSERT INTO jobs (job_type, payload_json) VALUES (?, ?)",
        job_type,
        payload
    )
    .execute(conn)
    .await?;
    Ok(inserted.last_insert_rowid())
}

pub async fn latest_job_for_site(pool: &SqlitePool, id: SiteId) -> Result<Option<Job>, DbError> {
    let key = id.get();
    let row = sqlx::query_as!(
        JobRow,
        r#"SELECT id AS "id!", job_type, payload_json, status, log_output, created_at,
                  finished_at
           FROM jobs WHERE json_extract(payload_json, '$.site_id') = ?
           ORDER BY id DESC LIMIT 1"#,
        key
    )
    .fetch_optional(pool)
    .await?;
    row.map(Job::try_from).transpose()
}

pub async fn set_site_status(
    pool: &SqlitePool,
    id: SiteId,
    status: SiteStatus,
) -> Result<(), DbError> {
    // What a setup job finds never lifts a suspension made while it ran.
    let key = id.get();
    let status = status.as_str();
    sqlx::query!(
        "UPDATE sites SET status = ? WHERE id = ? AND status != 'suspended'",
        status,
        key
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn update_status(
    conn: &mut SqliteConnection,
    id: SiteId,
    status: SiteStatus,
) -> Result<(), DbError> {
    let key = id.get();
    let status = status.as_str();
    sqlx::query!("UPDATE sites SET status = ? WHERE id = ?", status, key)
        .execute(conn)
        .await?;
    Ok(())
}

/// Removes the site record; its SSH keys go with it.
pub async fn delete_site_row(pool: &SqlitePool, id: SiteId) -> Result<(), DbError> {
    let key = id.get();
    sqlx::query!("DELETE FROM sites WHERE id = ?", key)
        .execute(pool)
        .await?;
    Ok(())
}

/// Jobs left `running` by a daemon that stopped are started over.
pub async fn requeue_running_jobs(pool: &SqlitePool) -> Result<u64, DbError> {
    let result = sqlx::query!("UPDATE jobs SET status = 'pending' WHERE status = 'running'")
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn list_ssh_keys(pool: &SqlitePool, site_id: SiteId) -> Result<Vec<SshKey>, DbError> {
    let key = site_id.get();
    let rows = sqlx::query!(
        r#"SELECT id AS "id!", name, public_key, created_at
           FROM ssh_keys WHERE site_id = ? ORDER BY id"#,
        key
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(SshKey {
                id: row.id,
                site_id,
                name: Label::parse(&row.name)?,
                key: SshPublicKey::parse(&row.public_key)?,
                created_at: row.created_at,
            })
        })
        .collect()
}

/// Largest number of SSH keys of one site.
pub const MAX_SSH_KEYS_PER_SITE: i64 = 50;

/// Stores the key and queues the job that writes the site's key file.
/// Returns the key id and the job id.
pub async fn add_ssh_key(
    pool: &SqlitePool,
    site_id: SiteId,
    name: &Label,
    key: &SshPublicKey,
) -> Result<(i64, i64), DbError> {
    let site = site_id.get();
    let (name, line, fingerprint) = (name.as_str(), key.as_str(), key.fingerprint());
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site_id, JobKind::SyncSshKeys).await?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ssh_keys WHERE site_id = ?")
        .bind(site)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_SSH_KEYS_PER_SITE {
        return Err(DbError::LimitExceeded);
    }
    let inserted = sqlx::query!(
        "INSERT INTO ssh_keys (site_id, name, public_key, fingerprint) VALUES (?, ?, ?, ?)",
        site,
        name,
        line,
        fingerprint
    )
    .execute(&mut *tx)
    .await
    .map_err(conflict_on_duplicate)?;
    let job = queue(&mut tx, site_id, JobKind::SyncSshKeys).await?;
    tx.commit().await?;
    Ok((inserted.last_insert_rowid(), job))
}

/// Returns the id of the job that rewrites the key file.
pub async fn delete_ssh_key(
    pool: &SqlitePool,
    site_id: SiteId,
    key_id: i64,
) -> Result<i64, DbError> {
    let site = site_id.get();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site_id, JobKind::SyncSshKeys).await?;
    let removed = sqlx::query!(
        "DELETE FROM ssh_keys WHERE id = ? AND site_id = ?",
        key_id,
        site
    )
    .execute(&mut *tx)
    .await?;
    if removed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    let job = queue(&mut tx, site_id, JobKind::SyncSshKeys).await?;
    tx.commit().await?;
    Ok(job)
}

#[cfg(test)]
mod tests;
