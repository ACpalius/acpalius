//! Panel accounts, browser sessions and API keys.

use super::config;
use std::net::IpAddr;

use sqlx::sqlite::{SqliteConnection, SqlitePool};

use super::{DbError, conflict_on_duplicate, panel};
use crate::models::{ApiScope, JobKind, Role, SiteCountLimit};
use crate::validation::{Label, SiteId, Username, ValidationError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub username: Username,
    pub password_hash: String,
    /// `None` means two-factor login is off.
    pub totp_secret: Option<String>,
    /// Shown to the user, waiting for a first code.
    pub totp_pending: Option<String>,
    pub totp_last_step: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub user_id: i64,
    pub username: Username,
    pub role: Role,
    pub csrf_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKey {
    pub id: i64,
    pub name: Label,
    pub scope: ApiScope,
    /// Empty means any address.
    pub allowed_ips: Vec<IpAddr>,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

pub async fn create_user(
    pool: &SqlitePool,
    username: &Username,
    password_hash: &str,
) -> Result<i64, DbError> {
    let username = username.as_str();
    let result = sqlx::query!(
        "INSERT INTO users (username, password_hash, totp_secret) VALUES (?, ?, '')",
        username,
        password_hash
    )
    .execute(pool)
    .await
    .map_err(conflict_on_duplicate)?;
    Ok(result.last_insert_rowid())
}

/// True once any panel account exists. The first-run page is open only before.
pub async fn has_users(pool: &SqlitePool) -> Result<bool, DbError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?;
    Ok(count > 0)
}

/// Creates the first administrator, and only while no account exists: the
/// check and the insert are one statement, so two people filling in the
/// first-run page at once cannot both win. `None` means someone already did.
pub async fn create_first_admin(
    pool: &SqlitePool,
    username: &Username,
    password_hash: &str,
) -> Result<Option<i64>, DbError> {
    let result = sqlx::query(
        "INSERT INTO users (username, password_hash, totp_secret) \
         SELECT ?, ?, '' WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .bind(username.as_str())
    .bind(password_hash)
    .execute(pool)
    .await?;
    Ok((result.rows_affected() == 1).then(|| result.last_insert_rowid()))
}

/// Where the digest of the first-run token is kept.
const SETUP_TOKEN: &str = "setup_token";

const SETUP_TOKEN_EXPIRES: &str = "setup_token_expires";
/// How long the address of the first-run page works when nobody opens it.
pub const SETUP_TOKEN_SECONDS: i64 = 3600;

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Like [`set_setup_token`], and the token stops working after
/// [`SETUP_TOKEN_SECONDS`]. A new one is made with `acpalius-cli setup-token`.
pub async fn set_setup_token_expiring(pool: &SqlitePool, digest: &str) -> Result<(), DbError> {
    let until = now_seconds()
        .saturating_add(SETUP_TOKEN_SECONDS)
        .to_string();
    config::set_setting(pool, SETUP_TOKEN_EXPIRES, &until).await?;
    config::set_setting(pool, SETUP_TOKEN, digest).await
}

/// Keeps the digest of the token that opens the first-run page; an empty one
/// closes it.
pub async fn set_setup_token(pool: &SqlitePool, digest: &str) -> Result<(), DbError> {
    config::set_setting(pool, SETUP_TOKEN_EXPIRES, "").await?;
    config::set_setting(pool, SETUP_TOKEN, digest).await
}

/// Whether `token` is the one that opens the first-run page. Compared in the
/// same time wherever it differs.
pub async fn setup_token_matches(pool: &SqlitePool, token: &str) -> Result<bool, DbError> {
    let Some(stored) = config::setting(pool, SETUP_TOKEN).await? else {
        return Ok(false);
    };
    if let Some(until) = config::setting(pool, SETUP_TOKEN_EXPIRES).await?
        && let Ok(until) = until.parse::<i64>()
        && now_seconds() > until
    {
        return Ok(false);
    }
    let given = crate::auth::token_digest(token);
    let difference = stored
        .bytes()
        .zip(given.bytes())
        .fold(stored.len() ^ given.len(), |all, (a, b)| {
            all | usize::from(a ^ b)
        });
    Ok(difference == 0)
}

pub async fn find_user(pool: &SqlitePool, username: &str) -> Result<Option<User>, DbError> {
    let row = sqlx::query!(
        r#"SELECT id AS "id!", username, password_hash, totp_secret, totp_pending,
                  totp_last_step
           FROM users WHERE username = ?"#,
        username
    )
    .fetch_optional(pool)
    .await?;
    row.map(|row| {
        Ok(User {
            id: row.id,
            username: Username::parse(&row.username)?,
            password_hash: row.password_hash,
            totp_secret: Some(row.totp_secret).filter(|secret| !secret.is_empty()),
            totp_pending: Some(row.totp_pending).filter(|secret| !secret.is_empty()),
            totp_last_step: row.totp_last_step,
        })
    })
    .transpose()
}

/// A panel account as the Users page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub username: Username,
    pub two_factor: bool,
    pub created_at: String,
    pub role: Role,
    pub max_sites: SiteCountLimit,
    /// Assigned sites; only a site manager is limited to them.
    pub sites: Vec<SiteId>,
}

impl Account {
    pub fn manages(&self, site: &SiteId) -> bool {
        self.sites.contains(site)
    }
}

pub async fn list_users(pool: &SqlitePool) -> Result<Vec<Account>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!", username, totp_secret != '' AS "two_factor!: bool", created_at,
                  role, max_sites
           FROM users ORDER BY username"#
    )
    .fetch_all(pool)
    .await?;
    let mut accounts = Vec::with_capacity(rows.len());
    for row in rows {
        accounts.push(Account {
            id: row.id,
            username: Username::parse(&row.username)?,
            two_factor: row.two_factor,
            created_at: row.created_at,
            role: Role::parse(&row.role)?,
            max_sites: SiteCountLimit::new(u32::try_from(row.max_sites).unwrap_or(0))?,
            sites: assigned_sites(pool, row.id).await?,
        });
    }
    Ok(accounts)
}

pub async fn assigned_sites(pool: &SqlitePool, user_id: i64) -> Result<Vec<SiteId>, DbError> {
    let rows = sqlx::query_scalar!(
        r#"SELECT site_id AS "site_id!" FROM user_sites WHERE user_id = ? ORDER BY site_id"#,
        user_id
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(|id| Ok(SiteId::new(id)?)).collect()
}

pub async fn manages_site(pool: &SqlitePool, user_id: i64, site: SiteId) -> Result<bool, DbError> {
    let site = site.get();
    let found = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM user_sites WHERE user_id = ? AND site_id = ?"#,
        user_id,
        site
    )
    .fetch_one(pool)
    .await?;
    Ok(found > 0)
}

async fn replace_sites(
    conn: &mut SqliteConnection,
    user_id: i64,
    sites: &[SiteId],
) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM user_sites WHERE user_id = ?", user_id)
        .execute(&mut *conn)
        .await?;
    for site in sites {
        let site = site.get();
        // A site deleted meanwhile is skipped.
        sqlx::query!(
            "INSERT OR IGNORE INTO user_sites (user_id, site_id)
             SELECT ?, id FROM sites WHERE id = ?",
            user_id,
            site
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The role of an account; `None` when there is no such account.
pub async fn role_of(pool: &SqlitePool, id: i64) -> Result<Option<Role>, DbError> {
    let found = sqlx::query_scalar!("SELECT role FROM users WHERE id = ?", id)
        .fetch_optional(pool)
        .await?;
    Ok(found.and_then(|role| Role::parse(&role).ok()))
}

/// Where the person can be reached; `None` while none was given.
pub async fn email(pool: &SqlitePool, id: i64) -> Result<Option<String>, DbError> {
    let found = sqlx::query_scalar!("SELECT email FROM users WHERE id = ?", id)
        .fetch_optional(pool)
        .await?;
    Ok(found.filter(|email| !email.is_empty()))
}

pub async fn set_email(
    pool: &SqlitePool,
    id: i64,
    email: &crate::admin::EmailAddress,
) -> Result<(), DbError> {
    let email = email.as_str();
    let result = sqlx::query!("UPDATE users SET email = ? WHERE id = ?", email, id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 1 {
        Ok(())
    } else {
        Err(DbError::NotFound)
    }
}

/// Where to write to the owners of a site: the site managers it is assigned
/// to who have an e-mail address.
pub async fn site_owner_emails(pool: &SqlitePool, site: SiteId) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar(
        "SELECT u.email FROM users u JOIN user_sites s ON s.user_id = u.id
         WHERE s.site_id = ? AND u.role = 'site_manager' AND u.email != ''
         ORDER BY u.id",
    )
    .bind(site.get())
    .fetch_all(pool)
    .await?)
}

/// Creates an account with a role and, for a site manager, its sites.
pub async fn create_account(
    pool: &SqlitePool,
    username: &Username,
    password_hash: &str,
    role: Role,
    sites: &[SiteId],
    max_sites: SiteCountLimit,
) -> Result<i64, DbError> {
    let username = username.as_str();
    let role_text = role.as_str();
    let max_sites = i64::from(max_sites.get());
    let mut tx = pool.begin().await?;
    let id = sqlx::query!(
        "INSERT INTO users (username, password_hash, totp_secret, role, max_sites)
         VALUES (?, ?, '', ?, ?)",
        username,
        password_hash,
        role_text,
        max_sites
    )
    .execute(&mut *tx)
    .await
    .map_err(conflict_on_duplicate)?
    .last_insert_rowid();
    replace_sites(&mut tx, id, sites).await?;
    require_site_quota(&mut tx, id, role, max_sites).await?;
    tx.commit().await?;
    Ok(id)
}

/// Changes what an account may do. The last administrator cannot be demoted.
pub async fn set_access(
    pool: &SqlitePool,
    user_id: i64,
    role: Role,
    sites: &[SiteId],
    max_sites: SiteCountLimit,
) -> Result<(), DbError> {
    let role_text = role.as_str();
    let max_sites_db = i64::from(max_sites.get());
    let mut tx = pool.begin().await?;
    let before: Option<String> = sqlx::query_scalar("SELECT role FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
    let changed = sqlx::query!(
        "UPDATE users SET role = ?1, max_sites = ?3 WHERE id = ?2
         AND (?1 = 'admin'
              OR EXISTS (SELECT 1 FROM users WHERE role = 'admin' AND id != ?2))",
        role_text,
        user_id,
        max_sites_db
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        let exists = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM users WHERE id = ?"#,
            user_id
        )
        .fetch_one(&mut *tx)
        .await?;
        return Err(if exists == 0 {
            DbError::NotFound
        } else {
            DbError::Conflict
        });
    }
    let held: Vec<i64> = sqlx::query_scalar("SELECT site_id FROM user_sites WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(&mut *tx)
        .await?;
    replace_sites(&mut tx, user_id, sites).await?;
    require_site_quota(&mut tx, user_id, role, max_sites_db).await?;
    // Ends the database manager's sign-ins of the sites that are lost.
    for site in held {
        if sites.iter().all(|kept| kept.get() != site) {
            panel::queue(&mut tx, SiteId::new(site)?, JobKind::SyncDatabases).await?;
        }
    }
    if role != Role::Admin {
        remove_added_access(&mut tx, user_id).await?;
    }
    if before.as_deref() != Some(role_text) {
        // What was handed out under the old role does not carry over.
        for statement in [
            "DELETE FROM sessions WHERE user_id = ?",
            "DELETE FROM sessions WHERE actor = (SELECT username FROM users WHERE id = ?)",
            "DELETE FROM support_links WHERE user_id = ?",
        ] {
            sqlx::query(statement)
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
        }
        if role == Role::Admin {
            sqlx::query("DELETE FROM user_roles WHERE user_id = ?")
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query("DELETE FROM api_keys WHERE added_by = ?")
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Removes the SSH keys and FTP accounts the account added to sites it no
/// longer manages, and queues the daemon to rewrite their login files.
async fn remove_added_access(conn: &mut SqliteConnection, user_id: i64) -> Result<(), DbError> {
    for (table, kind) in [
        ("ssh_keys", JobKind::SyncSshKeys),
        ("site_ftp_accounts", JobKind::SyncFtp),
    ] {
        let lost = "added_by = ?1 AND site_id NOT IN \
             (SELECT site_id FROM user_sites WHERE user_id = ?1)";
        let sites: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT DISTINCT site_id FROM {table} WHERE {lost}"
        )))
        .bind(user_id)
        .fetch_all(&mut *conn)
        .await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE {lost}"
        )))
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
        for site in sites {
            panel::queue(conn, SiteId::new(site)?, kind).await?;
        }
    }
    Ok(())
}

/// The records that carry who added them.
#[derive(Debug, Clone, Copy)]
pub enum Added {
    SshKey,
    Ftp,
    ApiKey,
}

/// Remembers which account added a record, so it goes with that account.
pub async fn set_added_by(
    pool: &SqlitePool,
    what: Added,
    id: i64,
    user_id: i64,
) -> Result<(), DbError> {
    let statement = match what {
        Added::SshKey => "UPDATE ssh_keys SET added_by = ? WHERE id = ?",
        Added::Ftp => "UPDATE site_ftp_accounts SET added_by = ? WHERE id = ?",
        Added::ApiKey => "UPDATE api_keys SET added_by = ? WHERE id = ?",
    };
    sqlx::query(statement)
        .bind(user_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

async fn require_site_quota(
    conn: &mut SqliteConnection,
    user_id: i64,
    role: Role,
    max_sites: i64,
) -> Result<(), DbError> {
    if role == Role::Admin {
        return Ok(());
    }
    let assigned = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM user_sites WHERE user_id = ?"#,
        user_id
    )
    .fetch_one(&mut *conn)
    .await?;
    if assigned > max_sites {
        Err(DbError::LimitExceeded)
    } else {
        Ok(())
    }
}

/// Whether an account with this id exists.
pub async fn user_exists(pool: &SqlitePool, id: i64) -> Result<bool, DbError> {
    let count = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM users WHERE id = ?"#,
        id
    )
    .fetch_one(pool)
    .await?;
    Ok(count > 0)
}

/// Removes an account and its sessions. The last administrator stays, so the
/// panel can always be administered.
pub async fn delete_user(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let username: Option<String> = sqlx::query_scalar("SELECT username FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    let held: Vec<i64> = sqlx::query_scalar("SELECT site_id FROM user_sites WHERE user_id = ?")
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    let result = sqlx::query!(
        "DELETE FROM users WHERE id = ?1
         AND (role != 'admin'
              OR EXISTS (SELECT 1 FROM users WHERE role = 'admin' AND id != ?1))",
        id
    )
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 1 {
        // `user_sites` went with the row, so every added login is now lost.
        remove_added_access(&mut tx, id).await?;
        for site in held {
            panel::queue(&mut tx, SiteId::new(site)?, JobKind::SyncDatabases).await?;
        }
        sqlx::query("DELETE FROM api_keys WHERE added_by = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM sessions WHERE actor = ?")
            .bind(username)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(());
    }
    drop(tx);
    let exists = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM users WHERE id = ?"#,
        id
    )
    .fetch_one(pool)
    .await?;
    Err(if exists == 0 {
        DbError::NotFound
    } else {
        DbError::Conflict
    })
}

/// A new password ends every session of the account but `keep_token_hash`.
pub async fn set_password(
    pool: &SqlitePool,
    user_id: i64,
    password_hash: &str,
    keep_token_hash: &str,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let changed = sqlx::query!(
        "UPDATE users SET password_hash = ? WHERE id = ?",
        password_hash,
        user_id
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = ? AND token_hash != ?",
        user_id,
        keep_token_hash
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM sessions WHERE actor = (SELECT username FROM users WHERE id = ?) \
         AND token_hash != ?",
    )
    .bind(user_id)
    .bind(keep_token_hash)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM support_links WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    // Somebody else set it: whoever held the account may have added a passkey.
    if keep_token_hash.is_empty() {
        sqlx::query("DELETE FROM passkeys WHERE user_id = ?")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Records a used TOTP time step. `false` means it, or a later one, was
/// already used.
pub async fn accept_totp_step(pool: &SqlitePool, user_id: i64, step: u64) -> Result<bool, DbError> {
    let step = i64::try_from(step).unwrap_or(i64::MAX);
    let result = sqlx::query!(
        "UPDATE users SET totp_last_step = ? WHERE id = ? AND totp_last_step < ?",
        step,
        user_id,
        step
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Replaces the recovery codes of an account.
pub async fn replace_recovery_codes(
    pool: &SqlitePool,
    user_id: i64,
    hashes: &[String],
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    for hash in hashes {
        sqlx::query("INSERT INTO recovery_codes (user_id, code_hash) VALUES (?, ?)")
            .bind(user_id)
            .bind(hash)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Spends a recovery code; `false` when the account has no such code.
pub async fn use_recovery_code(
    pool: &SqlitePool,
    user_id: i64,
    hash: &str,
) -> Result<bool, DbError> {
    let spent = sqlx::query("DELETE FROM recovery_codes WHERE user_id = ? AND code_hash = ?")
        .bind(user_id)
        .bind(hash)
        .execute(pool)
        .await?;
    Ok(spent.rows_affected() == 1)
}

/// Keeps a new secret aside until a code proves the user's app has it.
pub async fn set_pending_totp(
    pool: &SqlitePool,
    user_id: i64,
    secret: &str,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE users SET totp_pending = ? WHERE id = ?",
        secret,
        user_id
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Turns two-factor login on with the pending secret. `step` is the confirming
/// code's time step. Every session but `keep_token_hash` ends.
pub async fn enable_totp(
    pool: &SqlitePool,
    user_id: i64,
    step: u64,
    keep_token_hash: &str,
) -> Result<(), DbError> {
    let step = i64::try_from(step).unwrap_or(i64::MAX);
    let mut tx = pool.begin().await?;
    let changed = sqlx::query!(
        "UPDATE users SET totp_secret = totp_pending, totp_pending = '', totp_last_step = ?
         WHERE id = ? AND totp_pending != ''",
        step,
        user_id
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = ? AND token_hash != ?",
        user_id,
        keep_token_hash
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM support_links WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn disable_totp(pool: &SqlitePool, user_id: i64) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE users SET totp_secret = '', totp_pending = '', totp_last_step = 0 WHERE id = ?",
        user_id
    )
    .execute(pool)
    .await?;
    replace_recovery_codes(pool, user_id, &[]).await
}

/// Recovery for a lost authenticator: two-factor login off, sessions ended.
pub async fn reset_totp(pool: &SqlitePool, username: &Username) -> Result<(), DbError> {
    let username = username.as_str();
    let mut tx = pool.begin().await?;
    let changed = sqlx::query!(
        "UPDATE users SET totp_secret = '', totp_pending = '', totp_last_step = 0
         WHERE username = ?",
        username
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = (SELECT id FROM users WHERE username = ?)",
        username
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM support_links WHERE user_id = (SELECT id FROM users WHERE username = ?)",
    )
    .bind(username)
    .execute(&mut *tx)
    .await?;
    // A second factor that is reset takes the passkeys with it.
    sqlx::query("DELETE FROM passkeys WHERE user_id = (SELECT id FROM users WHERE username = ?)")
        .bind(username)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM recovery_codes WHERE user_id = (SELECT id FROM users WHERE username = ?)",
    )
    .bind(username)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Stores a session valid for `ttl` seconds and drops the expired ones.
pub async fn create_session(
    pool: &SqlitePool,
    user_id: i64,
    token_hash: &str,
    csrf_token: &str,
    now: i64,
    ttl: i64,
) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM sessions WHERE expires_at <= ?", now)
        .execute(pool)
        .await?;
    let expires_at = now.saturating_add(ttl);
    sqlx::query!(
        "INSERT INTO sessions (token_hash, user_id, csrf_token, expires_at) VALUES (?, ?, ?, ?)",
        token_hash,
        user_id,
        csrf_token,
        expires_at
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Like [`create_session`] for a sign-in: nothing is opened, and `false` is
/// answered, when the password or the second factor changed since they were
/// checked.
pub async fn create_login_session(
    pool: &SqlitePool,
    user: &User,
    token_hash: &str,
    csrf_token: &str,
    now: i64,
    ttl: i64,
) -> Result<bool, DbError> {
    sqlx::query!("DELETE FROM sessions WHERE expires_at <= ?", now)
        .execute(pool)
        .await?;
    let inserted = sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, csrf_token, expires_at) \
         SELECT ?, id, ?, ? FROM users WHERE id = ? AND password_hash = ? AND totp_secret = ?",
    )
    .bind(token_hash)
    .bind(csrf_token)
    .bind(now.saturating_add(ttl))
    .bind(user.id)
    .bind(&user.password_hash)
    .bind(user.totp_secret.as_deref().unwrap_or_default())
    .execute(pool)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

pub async fn find_session(
    pool: &SqlitePool,
    token_hash: &str,
    now: i64,
) -> Result<Option<Session>, DbError> {
    let row = sqlx::query!(
        r#"SELECT users.id AS "user_id!", users.username, users.role, sessions.csrf_token
         FROM sessions JOIN users ON users.id = sessions.user_id
         WHERE sessions.token_hash = ? AND sessions.expires_at > ?"#,
        token_hash,
        now
    )
    .fetch_optional(pool)
    .await?;
    row.map(|row| {
        Ok(Session {
            user_id: row.user_id,
            username: Username::parse(&row.username)?,
            role: Role::parse(&row.role)?,
            csrf_token: row.csrf_token,
        })
    })
    .transpose()
}

/// Signs an account out everywhere.
pub async fn delete_sessions_of(pool: &SqlitePool, user_id: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(user_id)
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM support_links WHERE user_id = ?")
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_session(pool: &SqlitePool, token_hash: &str) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM sessions WHERE token_hash = ?", token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

struct ApiKeyRow {
    id: i64,
    name: String,
    scopes: String,
    allowed_ips: String,
    created_at: String,
    last_used_at: Option<String>,
}

impl TryFrom<ApiKeyRow> for ApiKey {
    type Error = DbError;

    fn try_from(row: ApiKeyRow) -> Result<Self, Self::Error> {
        // A damaged list must fail, never widen to "any address".
        let allowed_ips = row
            .allowed_ips
            .split_whitespace()
            .map(|ip| {
                ip.parse()
                    .map_err(|_| ValidationError::Unsupported("allowed_ips"))
            })
            .collect::<Result<_, _>>()?;
        Ok(ApiKey {
            id: row.id,
            name: Label::parse(&row.name)?,
            scope: ApiScope::parse(&row.scopes)?,
            allowed_ips,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        })
    }
}

pub async fn create_api_key(
    pool: &SqlitePool,
    name: &Label,
    key_hash: &str,
    scope: ApiScope,
    allowed_ips: &[IpAddr],
) -> Result<i64, DbError> {
    let name = name.as_str();
    let scope = scope.as_str();
    let ips = allowed_ips
        .iter()
        .map(IpAddr::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    let result = sqlx::query!(
        "INSERT INTO api_keys (name, key_hash, scopes, allowed_ips) VALUES (?, ?, ?, ?)",
        name,
        key_hash,
        scope,
        ips
    )
    .execute(pool)
    .await
    .map_err(conflict_on_duplicate)?;
    Ok(result.last_insert_rowid())
}

pub async fn find_api_key(pool: &SqlitePool, key_hash: &str) -> Result<Option<ApiKey>, DbError> {
    let row = sqlx::query_as!(
        ApiKeyRow,
        r#"SELECT id AS "id!", name, scopes, allowed_ips, created_at, last_used_at
           FROM api_keys WHERE key_hash = ?"#,
        key_hash
    )
    .fetch_optional(pool)
    .await?;
    row.map(ApiKey::try_from).transpose()
}

pub async fn list_api_keys(pool: &SqlitePool) -> Result<Vec<ApiKey>, DbError> {
    let rows = sqlx::query_as!(
        ApiKeyRow,
        r#"SELECT id AS "id!", name, scopes, allowed_ips, created_at, last_used_at
           FROM api_keys ORDER BY id"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(ApiKey::try_from).collect()
}

pub async fn touch_api_key(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE api_keys SET last_used_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
        id
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_api_key(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let result = sqlx::query!("DELETE FROM api_keys WHERE id = ?", id)
        .execute(&mut *tx)
        .await?;
    if result.rows_affected() != 1 {
        return Err(DbError::NotFound);
    }
    // The sign-ins this key handed out end with it.
    for statement in [
        "DELETE FROM sessions WHERE api_key_id = ?",
        "DELETE FROM support_links WHERE api_key_id = ?",
    ] {
        sqlx::query(statement).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests;
