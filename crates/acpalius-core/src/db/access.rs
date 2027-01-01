//! Who may reach a site over HTTP, and what Varnish keeps of it. As elsewhere,
//! every change the daemon has to act on is recorded together with its job.

use sqlx::sqlite::{SqliteConnection, SqlitePool};

use super::panel::{ensure_site_accepts, queue};
use super::{DbError, conflict_on_duplicate};
use crate::models::{Egress, IpAction, JobKind};
use crate::validation::{
    AuthName, CacheExclusions, DomainName, IpNetwork, SiteId, SiteUser, ValidationError,
};
use crate::vhost_rules::{MAX_RULES, NewRule, Rule, VhostOptions};

/// Largest number of Basic Auth users, and of IP rules, of one site.
pub const MAX_ENTRIES: i64 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthUser {
    pub id: i64,
    pub name: AuthName,
    /// A crypt(3) SHA-512 string.
    pub password_hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpRule {
    pub id: i64,
    pub action: IpAction,
    pub network: IpNetwork,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Access {
    pub auth_enabled: bool,
    /// Only traffic that came through Cloudflare is let in.
    pub cloudflare_only: bool,
    pub hardening: Hardening,
    pub addresses: Addresses,
    /// Finished pages are kept by the web server for a while.
    pub page_cache: bool,
    /// Above zero: the static HTML cache, keeping pages this many days.
    pub page_cache_days: u16,
    /// Paths the static cache never answers, one per line.
    pub page_cache_skip: String,
    pub users: Vec<AuthUser>,
    pub rules: Vec<IpRule>,
    /// The ready-made vhost settings the person switched on.
    pub options: VhostOptions,
    /// Rules about single folders and files.
    pub path_rules: Vec<Rule>,
}

/// What a site adds to every answer and refuses to serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hardening {
    /// nosniff, no framing by other sites and a short referrer.
    pub security_headers: bool,
    /// Sent only while the site has a certificate.
    pub hsts: bool,
    /// WordPress: `xmlrpc.php` answers 404.
    pub block_xmlrpc: bool,
}

impl Default for Hardening {
    fn default() -> Self {
        Self {
            security_headers: true,
            hsts: false,
            block_xmlrpc: true,
        }
    }
}

/// Which of the two usual names a site answers on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WwwRedirect {
    #[default]
    Off,
    /// `www.` leads to the bare name.
    ToApex,
    /// The bare name leads to `www.`.
    ToWww,
}

impl WwwRedirect {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "",
            Self::ToApex => "apex",
            Self::ToWww => "www",
        }
    }

    pub fn parse(text: &str) -> Result<Self, ValidationError> {
        [Self::Off, Self::ToApex, Self::ToWww]
            .into_iter()
            .find(|way| way.as_str() == text)
            .ok_or(ValidationError::Unsupported("www redirect"))
    }
}

/// Largest number of extra domains of one site.
pub const MAX_REDIRECT_DOMAINS: usize = 20;

/// How a site is reached besides its own name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Addresses {
    /// Every visitor is told the site is down for maintenance.
    pub maintenance: bool,
    pub www: WwwRedirect,
    /// Domains that lead to the site's own.
    pub redirects: Vec<DomainName>,
}

/// Stored one per line, and checked again on the way out.
fn domains(text: &str) -> Result<Vec<DomainName>, ValidationError> {
    text.lines().map(DomainName::parse).collect()
}

/// Saves the addresses. A name that another site or the panel already answers
/// to is a `Conflict`: one account must not take another's visitors.
/// Whether a site answers to `name`: its own, its `www`, or one it redirects.
pub async fn name_of_a_site(pool: &SqlitePool, name: &DomainName) -> Result<bool, DbError> {
    let sites: Vec<(String, String)> = sqlx::query_as("SELECT domain, redirect_domains FROM sites")
        .fetch_all(pool)
        .await?;
    let name = name.as_str();
    Ok(sites.iter().any(|(domain, extra)| {
        domain == name
            || name.strip_prefix("www.") == Some(domain.as_str())
            || extra.lines().any(|line| line == name)
    }))
}

pub async fn set_addresses(
    pool: &SqlitePool,
    id: SiteId,
    addresses: &Addresses,
) -> Result<i64, DbError> {
    if addresses.redirects.len() > MAX_REDIRECT_DOMAINS {
        return Err(ValidationError::Unsupported("that many domains").into());
    }
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    let sites: Vec<(i64, String, String, String)> =
        sqlx::query_as("SELECT id, domain, www_redirect, redirect_domains FROM sites")
            .fetch_all(&mut *tx)
            .await?;
    let panel: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE name = ?")
        .bind(crate::admin::PANEL_DOMAIN_SETTING)
        .fetch_optional(&mut *tx)
        .await?;
    let mut own = None;
    let mut taken: Vec<String> = panel.into_iter().collect();
    for (other, domain, _, extra) in sites {
        if other == id.get() {
            own = Some(domain);
            continue;
        }
        // With or without a redirect today: the name belongs to that site.
        taken.push(format!("www.{domain}"));
        taken.extend(extra.lines().map(str::to_owned));
        taken.push(domain);
    }
    let own = own.ok_or(DbError::NotFound)?;
    let www = format!("www.{own}");
    let clash = addresses.redirects.iter().any(|name| {
        let name = name.as_str();
        name == own || name == www || taken.iter().any(|other| other == name)
    });
    if clash || (addresses.www != WwwRedirect::Off && taken.contains(&www)) {
        return Err(DbError::Conflict);
    }
    let listed: Vec<&str> = addresses.redirects.iter().map(DomainName::as_str).collect();
    sqlx::query(
        "UPDATE sites SET maintenance = ?, www_redirect = ?, redirect_domains = ? WHERE id = ?",
    )
    .bind(addresses.maintenance)
    .bind(addresses.www.as_str())
    .bind(listed.join("\n"))
    .bind(id.get())
    .execute(&mut *tx)
    .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

/// The hash is written into a password file, one `name:hash` per line.
fn is_crypt_hash(hash: &str) -> bool {
    hash.starts_with("$6$")
        && hash.len() <= 200
        && hash
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'$' | b'.' | b'/' | b'='))
}

fn checked_hash(hash: &str) -> Result<(), DbError> {
    if is_crypt_hash(hash) {
        Ok(())
    } else {
        Err(ValidationError::Unsupported("password hash").into())
    }
}

/// Stored values are validated again: the web process can write this file.
pub async fn access(pool: &SqlitePool, id: SiteId) -> Result<Access, DbError> {
    let key = id.get();
    let (auth_enabled, cloudflare_only) = sqlx::query!(
        r#"SELECT basic_auth_enabled AS "auth: bool", cloudflare_only AS "cloudflare: bool"
           FROM sites WHERE id = ?"#,
        key
    )
    .fetch_optional(pool)
    .await?
    .map(|row| (row.auth, row.cloudflare))
    .ok_or(DbError::NotFound)?;

    let hardening: (bool, bool, bool) =
        sqlx::query_as("SELECT security_headers, hsts, block_xmlrpc FROM sites WHERE id = ?")
            .bind(key)
            .fetch_one(pool)
            .await?;

    let (maintenance, www, extra): (bool, String, String) = sqlx::query_as(
        "SELECT maintenance, www_redirect, redirect_domains FROM sites WHERE id = ?",
    )
    .bind(key)
    .fetch_one(pool)
    .await?;

    let (page_cache, page_cache_days, page_cache_skip): (bool, u16, String) = sqlx::query_as(
        "SELECT page_cache, page_cache_days, page_cache_skip FROM sites WHERE id = ?",
    )
    .bind(key)
    .fetch_one(pool)
    .await?;

    let users = sqlx::query!(
        r#"SELECT id AS "id!", username, password_hash FROM site_auth_users
           WHERE site_id = ? ORDER BY username"#,
        key
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| {
        checked_hash(&row.password_hash)?;
        Ok(AuthUser {
            id: row.id,
            name: AuthName::parse(&row.username)?,
            password_hash: row.password_hash,
        })
    })
    .collect::<Result<_, DbError>>()?;

    let rules = sqlx::query!(
        r#"SELECT id AS "id!", action, network FROM site_ip_rules
           WHERE site_id = ? ORDER BY id"#,
        key
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| {
        Ok(IpRule {
            id: row.id,
            action: IpAction::parse(&row.action)?,
            network: IpNetwork::parse(&row.network)?,
        })
    })
    .collect::<Result<_, DbError>>()?;

    let options: String = sqlx::query_scalar("SELECT vhost_options FROM sites WHERE id = ?")
        .bind(key)
        .fetch_one(pool)
        .await?;
    let path_rules = path_rules(pool, id).await?;

    Ok(Access {
        auth_enabled,
        cloudflare_only,
        hardening: Hardening {
            security_headers: hardening.0,
            hsts: hardening.1,
            block_xmlrpc: hardening.2,
        },
        addresses: Addresses {
            maintenance,
            www: WwwRedirect::parse(&www)?,
            redirects: domains(&extra)?,
        },
        page_cache,
        page_cache_days,
        page_cache_skip,
        users,
        rules,
        options: VhostOptions::parse(&options),
        path_rules,
    })
}

pub const MAX_CACHE_DAYS: u16 = 365;

/// The paths that stay live, as they are written into the vhost: each starts
/// with `/` and holds only characters that mean nothing to nginx but `.`.
pub fn cache_skip(input: &str) -> Option<String> {
    let lines: Vec<&str> = input
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let plain = |line: &&str| {
        line.starts_with('/')
            && line.len() <= 200
            && line
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/_-.~%".contains(c))
    };
    (lines.len() <= 100 && lines.iter().all(plain)).then(|| lines.join("\n"))
}

pub async fn set_page_cache(
    pool: &SqlitePool,
    id: SiteId,
    enabled: bool,
    days: u16,
    skip: &str,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query(
        "UPDATE sites SET page_cache = ?, page_cache_days = ?, page_cache_skip = ? WHERE id = ?",
    )
    .bind(enabled)
    .bind(days.min(MAX_CACHE_DAYS))
    .bind(skip)
    .bind(id.get())
    .execute(&mut *tx)
    .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn egress_of(pool: &SqlitePool, id: SiteId) -> Result<Egress, DbError> {
    let egress: String = sqlx::query_scalar("SELECT egress FROM sites WHERE id = ?")
        .bind(id.get())
        .fetch_one(pool)
        .await?;
    Ok(Egress::parse(&egress)?)
}

pub async fn set_egress(pool: &SqlitePool, id: SiteId, egress: Egress) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query("UPDATE sites SET egress = ? WHERE id = ?")
        .bind(egress.as_str())
        .bind(id.get())
        .execute(&mut *tx)
        .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

/// The sites whose outgoing connections are watched or limited. Only those
/// that are set up, and `applying`: their accounts exist.
pub async fn egress_sites(
    pool: &SqlitePool,
    applying: Option<SiteId>,
    leaving: Option<SiteId>,
) -> Result<Vec<(SiteUser, Egress)>, DbError> {
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT id, site_user, egress, status FROM sites WHERE egress != '' ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    let mut sites = Vec::new();
    for (id, user, egress, status) in rows {
        let set_up = matches!(status.as_str(), "active" | "suspended")
            || applying.is_some_and(|site| site.get() == id);
        if set_up && leaving.is_none_or(|site| site.get() != id) {
            sites.push((SiteUser::parse(&user)?, Egress::parse(&egress)?));
        }
    }
    Ok(sites)
}

/// The limited sites whose setup failed. Some of them have an account that
/// runs things all the same; the caller looks which.
pub async fn failed_egress_sites(
    pool: &SqlitePool,
    applying: Option<SiteId>,
    leaving: Option<SiteId>,
) -> Result<Vec<(SiteUser, Egress)>, DbError> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id, site_user, egress FROM sites
         WHERE egress != '' AND status = 'failed' ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    let mut sites = Vec::new();
    for (id, user, egress) in rows {
        if [applying, leaving]
            .iter()
            .all(|skipped| skipped.is_none_or(|site| site.get() != id))
        {
            sites.push((SiteUser::parse(&user)?, Egress::parse(&egress)?));
        }
    }
    Ok(sites)
}

async fn apply_site(conn: &mut SqliteConnection, id: SiteId) -> Result<i64, DbError> {
    queue(conn, id, JobKind::ApplySite).await
}

/// Lets in only what came through Cloudflare, or everyone again.
pub async fn set_cloudflare_only(
    pool: &SqlitePool,
    id: SiteId,
    enabled: bool,
) -> Result<i64, DbError> {
    let key = id.get();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query!(
        "UPDATE sites SET cloudflare_only = ? WHERE id = ?",
        enabled,
        key
    )
    .execute(&mut *tx)
    .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn set_hardening(
    pool: &SqlitePool,
    id: SiteId,
    hardening: Hardening,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query("UPDATE sites SET security_headers = ?, hsts = ?, block_xmlrpc = ? WHERE id = ?")
        .bind(hardening.security_headers)
        .bind(hardening.hsts)
        .bind(hardening.block_xmlrpc)
        .bind(id.get())
        .execute(&mut *tx)
        .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

/// Basic Auth without a user would lock everyone out, so it is refused.
pub async fn set_basic_auth(pool: &SqlitePool, id: SiteId, enabled: bool) -> Result<i64, DbError> {
    let key = id.get();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    if enabled {
        let users = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM site_auth_users WHERE site_id = ?"#,
            key
        )
        .fetch_one(&mut *tx)
        .await?;
        if users == 0 {
            return Err(DbError::Conflict);
        }
    }
    sqlx::query!(
        "UPDATE sites SET basic_auth_enabled = ? WHERE id = ?",
        enabled,
        key
    )
    .execute(&mut *tx)
    .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

/// Adds a user, or gives an existing one the new password.
pub async fn put_auth_user(
    pool: &SqlitePool,
    id: SiteId,
    name: &AuthName,
    password_hash: &str,
) -> Result<i64, DbError> {
    checked_hash(password_hash)?;
    let (key, name) = (id.get(), name.as_str());
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query!(
        "INSERT INTO site_auth_users (site_id, username, password_hash) VALUES (?, ?, ?)
         ON CONFLICT (site_id, username) DO UPDATE SET password_hash = excluded.password_hash",
        key,
        name,
        password_hash
    )
    .execute(&mut *tx)
    .await?;
    let users = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM site_auth_users WHERE site_id = ?"#,
        key
    )
    .fetch_one(&mut *tx)
    .await?;
    if users > MAX_ENTRIES {
        return Err(DbError::Conflict);
    }
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

/// Removing the last user turns Basic Auth off.
pub async fn delete_auth_user(pool: &SqlitePool, id: SiteId, user: i64) -> Result<i64, DbError> {
    let key = id.get();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    let deleted = sqlx::query!(
        "DELETE FROM site_auth_users WHERE id = ? AND site_id = ?",
        user,
        key
    )
    .execute(&mut *tx)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!(
        "UPDATE sites SET basic_auth_enabled = 0 WHERE id = ?
         AND NOT EXISTS (SELECT 1 FROM site_auth_users WHERE site_id = sites.id)",
        key
    )
    .execute(&mut *tx)
    .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn add_ip_rule(
    pool: &SqlitePool,
    id: SiteId,
    action: IpAction,
    network: IpNetwork,
) -> Result<i64, DbError> {
    let (key, action, network) = (id.get(), action.as_str(), network.to_string());
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query!(
        "INSERT INTO site_ip_rules (site_id, action, network) VALUES (?, ?, ?)",
        key,
        action,
        network
    )
    .execute(&mut *tx)
    .await
    .map_err(conflict_on_duplicate)?;
    let rules = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM site_ip_rules WHERE site_id = ?"#,
        key
    )
    .fetch_one(&mut *tx)
    .await?;
    if rules > MAX_ENTRIES {
        return Err(DbError::Conflict);
    }
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn delete_ip_rule(pool: &SqlitePool, id: SiteId, rule: i64) -> Result<i64, DbError> {
    let key = id.get();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    let deleted = sqlx::query!(
        "DELETE FROM site_ip_rules WHERE id = ? AND site_id = ?",
        rule,
        key
    )
    .execute(&mut *tx)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn cache_exclusions(pool: &SqlitePool, id: SiteId) -> Result<CacheExclusions, DbError> {
    let key = id.get();
    let text = sqlx::query_scalar!("SELECT varnish_exclude FROM sites WHERE id = ?", key)
        .fetch_optional(pool)
        .await?
        .ok_or(DbError::NotFound)?;
    Ok(CacheExclusions::parse(&text)?)
}

pub async fn set_varnish(
    pool: &SqlitePool,
    id: SiteId,
    enabled: bool,
    exclusions: &CacheExclusions,
) -> Result<i64, DbError> {
    let (key, text) = (id.get(), exclusions.text());
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query!(
        "UPDATE sites SET varnish_enabled = ?, varnish_exclude = ? WHERE id = ?",
        enabled,
        text,
        key
    )
    .execute(&mut *tx)
    .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

#[cfg(test)]
mod tests;

/// The rules about folders and files, oldest first.
pub async fn path_rules(pool: &SqlitePool, id: SiteId) -> Result<Vec<Rule>, DbError> {
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT id, kind, path, value FROM site_rules WHERE site_id = ? ORDER BY id",
    )
    .bind(id.get())
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(id, kind, path, value)| Ok(Rule::from_row(id, &kind, &path, &value)?))
        .collect()
}

pub async fn set_vhost_options(
    pool: &SqlitePool,
    id: SiteId,
    options: VhostOptions,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query("UPDATE sites SET vhost_options = ? WHERE id = ?")
        .bind(options.to_text())
        .bind(id.get())
        .execute(&mut *tx)
        .await?;
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn add_path_rule(pool: &SqlitePool, id: SiteId, rule: NewRule) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query("INSERT INTO site_rules (site_id, kind, path, value) VALUES (?, ?, ?, ?)")
        .bind(id.get())
        .bind(rule.kind.as_str())
        .bind(rule.path.as_str())
        .bind(&rule.value)
        .execute(&mut *tx)
        .await
        .map_err(conflict_on_duplicate)?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM site_rules WHERE site_id = ?")
        .bind(id.get())
        .fetch_one(&mut *tx)
        .await?;
    if count > MAX_RULES {
        return Err(DbError::Conflict);
    }
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn delete_path_rule(pool: &SqlitePool, id: SiteId, rule: i64) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    let deleted = sqlx::query("DELETE FROM site_rules WHERE id = ? AND site_id = ?")
        .bind(rule)
        .bind(id.get())
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    let job = apply_site(&mut tx, id).await?;
    tx.commit().await?;
    Ok(job)
}
