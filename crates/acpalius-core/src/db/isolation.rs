//! Isolation profiles, what an account may hand out, and the limits of a site
//! written as a whole.

use sqlx::{FromRow, SqliteConnection, SqlitePool};

use super::panel::{ensure_site_accepts, queue};
use super::{DbError, conflict_on_duplicate};
use crate::isolation::{Isolation, ProfileName};
use crate::models::{CageLimits, JobKind};
use crate::validation::SiteId;

/// A named set of limits and how many sites and accounts follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: i64,
    pub name: ProfileName,
    pub limits: CageLimits,
    pub sites: u32,
    pub accounts: u32,
}

#[derive(FromRow)]
struct ProfileRow {
    id: i64,
    name: String,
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
    sites: i64,
    accounts: i64,
}

fn number(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Stored values are checked again: the web process can write this file.
impl TryFrom<ProfileRow> for Profile {
    type Error = DbError;

    fn try_from(row: ProfileRow) -> Result<Self, Self::Error> {
        let limits = CageLimits::with_quotas(
            number(row.memory_limit_mb),
            number(row.cpu_quota_pct),
            number(row.disk_limit_gb),
            number(row.monthly_transfer_gb),
        )?
        .with_isolation(Isolation::new(
            number(row.tasks_max),
            number(row.io_weight),
            number(row.io_read_mbps),
            number(row.io_write_mbps),
            number(row.inodes),
            number(row.php_workers),
            number(row.db_connections),
            number(row.db_queries_per_hour),
        )?);
        Ok(Self {
            id: row.id,
            name: ProfileName::parse(&row.name)?,
            limits,
            sites: number(row.sites),
            accounts: number(row.accounts),
        })
    }
}

const PROFILE_SELECT: &str = "SELECT p.id, p.name, p.memory_limit_mb, p.cpu_quota_pct,
        p.disk_limit_gb, p.monthly_transfer_gb, p.tasks_max, p.io_weight, p.io_read_mbps,
        p.io_write_mbps, p.inodes, p.php_workers, p.db_connections, p.db_queries_per_hour,
        (SELECT COUNT(*) FROM sites s WHERE s.profile_id = p.id) AS sites,
        (SELECT COUNT(*) FROM users u WHERE u.profile_id = p.id) AS accounts
    FROM isolation_profiles p";

pub async fn profiles(pool: &SqlitePool) -> Result<Vec<Profile>, DbError> {
    let rows: Vec<ProfileRow> =
        // The text is made of constants only; nothing a person typed is in it.
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{PROFILE_SELECT} ORDER BY p.memory_limit_mb, p.name"
        )))
            .fetch_all(pool)
            .await?;
    rows.into_iter().map(Profile::try_from).collect()
}

pub async fn profile(pool: &SqlitePool, id: i64) -> Result<Profile, DbError> {
    let row: ProfileRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{PROFILE_SELECT} WHERE p.id = ?"
    )))
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound)?;
    row.try_into()
}

/// How many profiles there may be: the page lists them all.
pub const MAX_PROFILES: i64 = 200;

pub async fn create_profile(
    pool: &SqlitePool,
    name: &ProfileName,
    limits: CageLimits,
) -> Result<i64, DbError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM isolation_profiles")
        .fetch_one(pool)
        .await?;
    if count >= MAX_PROFILES {
        return Err(DbError::LimitExceeded);
    }
    let isolation = limits.isolation();
    let inserted = sqlx::query(
        "INSERT INTO isolation_profiles
            (name, memory_limit_mb, cpu_quota_pct, disk_limit_gb, monthly_transfer_gb, tasks_max,
             io_weight, io_read_mbps, io_write_mbps, inodes, php_workers, db_connections,
             db_queries_per_hour)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(name.as_str())
    .bind(i64::from(limits.memory_limit_mb()))
    .bind(i64::from(limits.cpu_quota_pct()))
    .bind(i64::from(limits.disk_limit_gb()))
    .bind(i64::from(limits.monthly_transfer_gb()))
    .bind(i64::from(isolation.tasks_max()))
    .bind(i64::from(isolation.io_weight()))
    .bind(i64::from(isolation.io_read_mbps()))
    .bind(i64::from(isolation.io_write_mbps()))
    .bind(i64::from(isolation.inodes()))
    .bind(i64::from(isolation.php_workers()))
    .bind(i64::from(isolation.db_connections()))
    .bind(i64::from(isolation.db_queries_per_hour()))
    .execute(pool)
    .await
    .map_err(conflict_on_duplicate)?;
    Ok(inserted.last_insert_rowid())
}

/// Writes every limit of `limits` into a site, and says which profile they came
/// from (`None`: they are the site's own).
async fn write_site_limits(
    conn: &mut SqliteConnection,
    id: SiteId,
    limits: CageLimits,
    profile_id: Option<i64>,
) -> Result<(), DbError> {
    let isolation = limits.isolation();
    sqlx::query(
        "UPDATE sites SET memory_limit_mb = ?, cpu_quota_pct = ?, disk_limit_gb = ?,
             monthly_transfer_gb = ?, tasks_max = ?, io_weight = ?, io_read_mbps = ?,
             io_write_mbps = ?, inodes = ?, php_workers = ?, db_connections = ?,
             db_queries_per_hour = ?, profile_id = ? WHERE id = ?",
    )
    .bind(i64::from(limits.memory_limit_mb()))
    .bind(i64::from(limits.cpu_quota_pct()))
    .bind(i64::from(limits.disk_limit_gb()))
    .bind(i64::from(limits.monthly_transfer_gb()))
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
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The limits of a site, set by hand: they are its own from now on.
pub async fn set_site_limits(
    pool: &SqlitePool,
    id: SiteId,
    limits: CageLimits,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    write_site_limits(&mut tx, id, limits, None).await?;
    require_budgets_of_site(&mut tx, id).await?;
    let job = queue(&mut tx, id, JobKind::ApplySite).await?;
    tx.commit().await?;
    Ok(job)
}

/// Gives a site the limits of a profile. The site follows the profile from now
/// on: when the profile changes, the page can change the site with it.
pub async fn assign_profile(
    pool: &SqlitePool,
    site: SiteId,
    profile_id: i64,
) -> Result<i64, DbError> {
    let wanted = profile(pool, profile_id).await?;
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::ApplySite).await?;
    write_site_limits(&mut tx, site, wanted.limits, Some(profile_id)).await?;
    require_budgets_of_site(&mut tx, site).await?;
    let job = queue(&mut tx, site, JobKind::ApplySite).await?;
    tx.commit().await?;
    Ok(job)
}

/// Changes a profile. With `apply`, every site that follows it gets the new
/// limits in the same transaction and its job is queued; the ids of the jobs
/// come back. Without, the sites keep what they have and are shown as behind.
pub async fn update_profile(
    pool: &SqlitePool,
    id: i64,
    name: &ProfileName,
    limits: CageLimits,
    apply: bool,
) -> Result<Vec<i64>, DbError> {
    let mut tx = pool.begin().await?;
    let isolation = limits.isolation();
    let changed = sqlx::query(
        "UPDATE isolation_profiles SET name = ?, memory_limit_mb = ?, cpu_quota_pct = ?,
             disk_limit_gb = ?, monthly_transfer_gb = ?, tasks_max = ?, io_weight = ?,
             io_read_mbps = ?, io_write_mbps = ?, inodes = ?, php_workers = ?,
             db_connections = ?, db_queries_per_hour = ? WHERE id = ?",
    )
    .bind(name.as_str())
    .bind(i64::from(limits.memory_limit_mb()))
    .bind(i64::from(limits.cpu_quota_pct()))
    .bind(i64::from(limits.disk_limit_gb()))
    .bind(i64::from(limits.monthly_transfer_gb()))
    .bind(i64::from(isolation.tasks_max()))
    .bind(i64::from(isolation.io_weight()))
    .bind(i64::from(isolation.io_read_mbps()))
    .bind(i64::from(isolation.io_write_mbps()))
    .bind(i64::from(isolation.inodes()))
    .bind(i64::from(isolation.php_workers()))
    .bind(i64::from(isolation.db_connections()))
    .bind(i64::from(isolation.db_queries_per_hour()))
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(conflict_on_duplicate)?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    let mut jobs = Vec::new();
    if apply {
        let followers: Vec<(i64, String)> =
            sqlx::query_as("SELECT id, status FROM sites WHERE profile_id = ? ORDER BY id")
                .bind(id)
                .fetch_all(&mut *tx)
                .await?;
        for (follower, status) in followers {
            let site = SiteId::new(follower)?;
            match ensure_site_accepts(&mut tx, site, JobKind::ApplySite).await {
                Ok(()) => {}
                // A site that is being removed is not worth a job.
                Err(DbError::Conflict) => continue,
                Err(error) => return Err(error),
            }
            write_site_limits(&mut tx, site, limits, Some(id)).await?;
            require_budgets_of_site(&mut tx, site).await?;
            // A site that is not installed yet reads its limits when it is.
            if matches!(status.as_str(), "active" | "suspended") {
                jobs.push(queue(&mut tx, site, JobKind::ApplySite).await?);
            }
        }
    }
    tx.commit().await?;
    Ok(jobs)
}

/// A profile that sites or accounts still follow stays.
pub async fn delete_profile(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM isolation_profiles WHERE id = ?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if known == 0 {
        return Err(DbError::NotFound);
    }
    let used: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM sites WHERE profile_id = ?1)
              + (SELECT COUNT(*) FROM users WHERE profile_id = ?1)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if used > 0 {
        return Err(DbError::Conflict);
    }
    // The last profile is not removed: a new site has to start from something.
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM isolation_profiles")
        .fetch_one(&mut *tx)
        .await?;
    if total <= 1 {
        return Err(DbError::Conflict);
    }
    sqlx::query("DELETE FROM isolation_profiles WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// The profile every site follows, by site; sites with limits of their own are
/// not in the list.
pub async fn site_profiles(pool: &SqlitePool) -> Result<Vec<(SiteId, i64)>, DbError> {
    let rows: Vec<(i64, i64)> =
        sqlx::query_as("SELECT id, profile_id FROM sites WHERE profile_id IS NOT NULL ORDER BY id")
            .fetch_all(pool)
            .await?;
    rows.into_iter()
        .map(|(site, profile)| Ok((SiteId::new(site)?, profile)))
        .collect()
}

/// What an account starts new sites with and may hand out in all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AccountIsolation {
    pub profile_id: Option<i64>,
    /// Megabytes of memory all the account's sites may add up to; 0 for no ceiling.
    pub budget_memory_mb: u32,
    /// Gigabytes of disk likewise.
    pub budget_disk_gb: u32,
}

impl AccountIsolation {
    pub const MEMORY_MB: (u32, u32) = (64, 4_194_304);
    pub const DISK_GB: (u32, u32) = (1, 1_073_741_824);
}

pub async fn account(pool: &SqlitePool, user_id: i64) -> Result<AccountIsolation, DbError> {
    let row: (Option<i64>, i64, i64) = sqlx::query_as(
        "SELECT profile_id, budget_memory_mb, budget_disk_gb FROM users WHERE id = ?",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(AccountIsolation {
        profile_id: row.0,
        budget_memory_mb: number(row.1),
        budget_disk_gb: number(row.2),
    })
}

pub async fn set_account(
    pool: &SqlitePool,
    user_id: i64,
    settings: AccountIsolation,
) -> Result<(), DbError> {
    for (field, value, range) in [
        (
            "budget_memory_mb",
            settings.budget_memory_mb,
            AccountIsolation::MEMORY_MB,
        ),
        (
            "budget_disk_gb",
            settings.budget_disk_gb,
            AccountIsolation::DISK_GB,
        ),
    ] {
        if value != 0 && !(range.0..=range.1).contains(&value) {
            return Err(crate::validation::ValidationError::OutOfRange {
                field,
                min: range.0,
                max: range.1,
            }
            .into());
        }
    }
    let mut tx = pool.begin().await?;
    if let Some(profile) = settings.profile_id {
        let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM isolation_profiles WHERE id = ?")
            .bind(profile)
            .fetch_one(&mut *tx)
            .await?;
        if known == 0 {
            return Err(DbError::NotFound);
        }
    }
    let changed = sqlx::query(
        "UPDATE users SET profile_id = ?, budget_memory_mb = ?, budget_disk_gb = ? WHERE id = ?",
    )
    .bind(settings.profile_id)
    .bind(i64::from(settings.budget_memory_mb))
    .bind(i64::from(settings.budget_disk_gb))
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    // A ceiling below what the account already has would be broken at birth.
    require_budget(&mut tx, user_id).await?;
    tx.commit().await?;
    Ok(())
}

/// What the sites of an account add up to now: megabytes of memory and
/// gigabytes of disk.
pub async fn budget_use(pool: &SqlitePool, user_id: i64) -> Result<(u64, u64), DbError> {
    let used: (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(s.memory_limit_mb), 0), COALESCE(SUM(s.disk_limit_gb), 0)
         FROM sites s JOIN user_sites u ON u.site_id = s.id WHERE u.user_id = ?",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    Ok((
        u64::try_from(used.0).unwrap_or(0),
        u64::try_from(used.1).unwrap_or(0),
    ))
}

/// The ceilings of an account hold: what its sites add up to is within them.
/// Administrators have none.
pub(super) async fn require_budget(
    conn: &mut SqliteConnection,
    user_id: i64,
) -> Result<(), DbError> {
    let used_and_budget: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT u.budget_memory_mb, u.budget_disk_gb,
                COALESCE((SELECT SUM(s.memory_limit_mb
                              + CASE WHEN s.redis_enabled THEN s.redis_memory_mb ELSE 0 END + s.memcached_mb)
                          FROM sites s
                          JOIN user_sites us ON us.site_id = s.id WHERE us.user_id = u.id), 0),
                COALESCE((SELECT SUM(s.disk_limit_gb) FROM sites s
                          JOIN user_sites us ON us.site_id = s.id WHERE us.user_id = u.id), 0)
         FROM users u WHERE u.id = ? AND u.role != 'admin'",
    )
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .unwrap_or((0, 0, 0, 0));
    let (budget_memory, budget_disk, memory, disk) = used_and_budget;
    if (budget_memory > 0 && memory > budget_memory) || (budget_disk > 0 && disk > budget_disk) {
        Err(DbError::LimitExceeded)
    } else {
        Ok(())
    }
}

/// The ceilings of every account the site is assigned to.
pub(super) async fn require_budgets_of_site(
    conn: &mut SqliteConnection,
    site: SiteId,
) -> Result<(), DbError> {
    let owners: Vec<i64> = sqlx::query_scalar("SELECT user_id FROM user_sites WHERE site_id = ?")
        .bind(site.get())
        .fetch_all(&mut *conn)
        .await?;
    for owner in owners {
        require_budget(conn, owner).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
