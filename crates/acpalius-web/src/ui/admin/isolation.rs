//! Tools → Isolation: what every site may take from the server.
//!
//! Profiles are named sets of limits; a site follows one or has limits of its
//! own; an account has a default profile and a budget. The page only writes
//! rows: the daemon applies them to systemd, the disk quota and the database
//! users, and every number is checked again where it is read.

use std::collections::HashMap;
use std::time::Duration;

use acpalius_core::db::isolation::{self as store, AccountIsolation, Profile};
use acpalius_core::db::{DbError, accounts, panel};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::isolation::{CagePressure, Isolation, ProfileName};
use acpalius_core::models::{CageLimits, Role, Site};
use acpalius_core::validation::{SiteId, ValidationError};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, not_found, redirect, render};

const PAGE: &str = "/admin/isolation";
const WAIT: Duration = Duration::from_secs(5);

/// The limits of a profile or a site as the page's fields show them. A `0` in
/// the optional ones is "no limit" (or "automatic" for the workers).
pub(super) struct Numbers {
    memory: u32,
    cpu: u32,
    disk: u32,
    transfer: u32,
    tasks: u32,
    io_weight: u32,
    io_read: u32,
    io_write: u32,
    inodes: u32,
    workers: u32,
    db_conn: u32,
    db_queries: u32,
}

impl Numbers {
    fn of(limits: CageLimits) -> Self {
        let isolation = limits.isolation();
        Self {
            memory: limits.memory_limit_mb(),
            cpu: limits.cpu_quota_pct(),
            disk: limits.disk_limit_gb(),
            transfer: limits.monthly_transfer_gb(),
            tasks: isolation.tasks_max(),
            io_weight: isolation.io_weight(),
            io_read: isolation.io_read_mbps(),
            io_write: isolation.io_write_mbps(),
            inodes: isolation.inodes(),
            workers: isolation.php_workers(),
            db_conn: isolation.db_connections(),
            db_queries: isolation.db_queries_per_hour(),
        }
    }
}

pub(super) struct ProfileRow {
    id: i64,
    name: String,
    n: Numbers,
    sites: u32,
    accounts: u32,
    /// Sites that follow the profile but no longer have its limits.
    behind: u32,
}

pub(super) struct SiteRow {
    id: i64,
    domain: String,
    /// `0` when the limits are the site's own.
    profile_id: i64,
    behind: bool,
    n: Numbers,
    used_mb: u64,
    used_pct: u64,
    tasks_now: u64,
    hit_memory: u64,
    hit_oom: u64,
    hit_cpu: u64,
    hit_cpu_recent: u64,
    /// The window of `hit_cpu_recent`, in whole hours and in whole minutes.
    recent_hours: u64,
    recent_minutes: u64,
    /// Held back so often that a bigger profile is worth a look.
    cpu_busy: bool,
    hit_tasks: u64,
    known: bool,
}

pub(super) struct AccountRow {
    id: i64,
    name: String,
    admin: bool,
    profile_id: i64,
    budget_memory: u32,
    budget_disk: u32,
    used_memory: u64,
    used_disk: u64,
    sites: usize,
}

pub(super) struct Choice {
    id: i64,
    name: String,
}

page!("web/admin/isolation.html" IsolationTemplate {
    profiles: Vec<ProfileRow>,
    sites: Vec<SiteRow>,
    accounts: Vec<AccountRow>,
    choices: Vec<Choice>,
    fresh: Numbers,
    promised_mb: u64,
    ram_mb: u64,
    over: bool,
    quota_off: bool
});

/// About a minute of held-back processor within what was watched: that is a
/// site that asks for more than it has, not a passing burst.
const BUSY_PERIODS: u64 = 600;

fn cpu_busy(seen: &CagePressure) -> bool {
    let count = if seen.recent_secs > 0 {
        seen.cpu_throttled_recent
    } else {
        seen.cpu_throttled
    };
    count >= BUSY_PERIODS
}

fn behind(follower: &Site, profile: &Profile) -> bool {
    follower.limits != profile.limits
}

async fn pressure(state: &AppState) -> HashMap<SiteId, CagePressure> {
    match ipc_client::request(&state.daemon_socket, DaemonRequest::CagePressure, WAIT).await {
        Some(DaemonResponse::CagePressure { cages }) => cages.into_iter().collect(),
        _ => HashMap::new(),
    }
}

async fn ram_mb(state: &AppState) -> u64 {
    match ipc_client::request(&state.daemon_socket, DaemonRequest::SystemInfo, WAIT).await {
        Some(DaemonResponse::SystemInfo { info }) => info.ram_mb,
        _ => 0,
    }
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let profiles = store::profiles(&state.pool).await?;
    let all_sites = panel::list_sites(&state.pool).await?;
    let following: HashMap<SiteId, i64> = store::site_profiles(&state.pool)
        .await?
        .into_iter()
        .collect();
    let by_id: HashMap<i64, &Profile> = profiles.iter().map(|p| (p.id, p)).collect();
    let cages = pressure(&state).await;

    let mut site_rows = Vec::with_capacity(all_sites.len());
    for site in &all_sites {
        let followed = following.get(&site.id).copied();
        let profile = followed.and_then(|id| by_id.get(&id).copied());
        let seen = cages.get(&site.id);
        let used_bytes = seen.map_or(0, |p| p.memory_bytes);
        let used_mb = used_bytes / 1_048_576;
        let limit = u64::from(site.limits.memory_limit_mb()).max(1);
        site_rows.push(SiteRow {
            id: site.id.get(),
            domain: site.domain.as_str().to_owned(),
            profile_id: followed.unwrap_or(0),
            behind: profile.is_some_and(|p| behind(site, p)),
            n: Numbers::of(site.limits),
            used_mb,
            used_pct: (used_mb * 100 / limit).min(100),
            tasks_now: seen.map_or(0, |p| p.tasks),
            hit_memory: seen.map_or(0, |p| p.memory_max),
            hit_oom: seen.map_or(0, |p| p.oom_kills),
            hit_cpu: seen.map_or(0, |p| p.cpu_throttled),
            hit_cpu_recent: seen.map_or(0, |p| p.cpu_throttled_recent),
            recent_hours: seen.map_or(0, |p| p.recent_secs / 3600),
            recent_minutes: seen.map_or(0, |p| p.recent_secs / 60),
            cpu_busy: seen.is_some_and(|p| cpu_busy(p)),
            hit_tasks: seen.map_or(0, |p| p.tasks_denied),
            known: seen.is_some(),
        });
    }

    let profile_rows = profiles
        .iter()
        .map(|profile| ProfileRow {
            id: profile.id,
            name: profile.name.as_str().to_owned(),
            n: Numbers::of(profile.limits),
            sites: profile.sites,
            accounts: profile.accounts,
            behind: all_sites
                .iter()
                .filter(|site| following.get(&site.id) == Some(&profile.id))
                .filter(|site| behind(site, profile))
                .count() as u32,
        })
        .collect();

    let mut account_rows = Vec::new();
    for account in accounts::list_users(&state.pool).await? {
        let settings = store::account(&state.pool, account.id).await?;
        let (used_memory, used_disk) = store::budget_use(&state.pool, account.id).await?;
        account_rows.push(AccountRow {
            id: account.id,
            name: account.username.as_str().to_owned(),
            admin: account.role == Role::Admin,
            profile_id: settings.profile_id.unwrap_or(0),
            budget_memory: settings.budget_memory_mb,
            budget_disk: settings.budget_disk_gb,
            used_memory,
            used_disk,
            sites: account.sites.len(),
        });
    }

    let promised_mb: u64 = all_sites
        .iter()
        .map(|site| u64::from(site.limits.memory_limit_mb()))
        .sum();
    let ram = ram_mb(&state).await;
    let choices = profiles
        .iter()
        .map(|profile| Choice {
            id: profile.id,
            name: profile.name.as_str().to_owned(),
        })
        .collect();
    let fresh = Numbers::of(
        CageLimits::with_quotas(512, 100, 10, 100)
            .map_err(DbError::from)?
            .with_isolation(Isolation::standard()),
    );
    let quota_off = crate::ui::health::quota_not_enforced(&state.pool).await?;
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&IsolationTemplate::of(
        frame,
        "tools",
        profile_rows,
        site_rows,
        account_rows,
        choices,
        fresh,
        promised_mb,
        ram,
        ram > 0 && promised_mb > ram * 2,
        quota_off,
    ))
}

/// Every number of a profile or of a site's own limits, as typed.
#[derive(Deserialize, Default)]
pub(super) struct LimitForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    memory_limit_mb: String,
    #[serde(default)]
    cpu_quota_pct: String,
    #[serde(default)]
    disk_limit_gb: String,
    #[serde(default)]
    monthly_transfer_gb: String,
    #[serde(default)]
    tasks_max: String,
    #[serde(default)]
    io_weight: String,
    #[serde(default)]
    io_read_mbps: String,
    #[serde(default)]
    io_write_mbps: String,
    #[serde(default)]
    inodes: String,
    #[serde(default)]
    php_workers: String,
    #[serde(default)]
    db_connections: String,
    #[serde(default)]
    db_queries_per_hour: String,
    #[serde(default)]
    apply: String,
}

/// A number that has to be there. What is not a number is refused, never read as zero.
fn needed(field: &'static str, text: &str) -> Result<u32, ValidationError> {
    text.trim()
        .parse()
        .map_err(|_| ValidationError::Unsupported(field))
}

/// A number that may be left empty, which is "no limit". Something that is not
/// a number is still refused: a typo must not switch a limit off.
fn optional(field: &'static str, text: &str) -> Result<u32, ValidationError> {
    if text.trim().is_empty() {
        Ok(0)
    } else {
        needed(field, text)
    }
}

impl LimitForm {
    fn limits(&self) -> Result<CageLimits, ValidationError> {
        let isolation = Isolation::new(
            needed("tasks_max", &self.tasks_max)?,
            needed("io_weight", &self.io_weight)?,
            optional("io_read_mbps", &self.io_read_mbps)?,
            optional("io_write_mbps", &self.io_write_mbps)?,
            optional("inodes", &self.inodes)?,
            optional("php_workers", &self.php_workers)?,
            optional("db_connections", &self.db_connections)?,
            optional("db_queries_per_hour", &self.db_queries_per_hour)?,
        )?;
        Ok(CageLimits::with_quotas(
            needed("memory_limit_mb", &self.memory_limit_mb)?,
            needed("cpu_quota_pct", &self.cpu_quota_pct)?,
            needed("disk_limit_gb", &self.disk_limit_gb)?,
            needed("monthly_transfer_gb", &self.monthly_transfer_gb)?,
        )?
        .with_isolation(isolation))
    }
}

fn invalid() -> Page {
    redirect(&format!("{PAGE}?error=invalid"))
}

fn finished(result: Result<(), DbError>) -> Page {
    match result {
        Ok(()) => redirect(&format!("{PAGE}?done=1")),
        Err(DbError::Conflict) => redirect(&format!("{PAGE}?error=exists")),
        Err(DbError::LimitExceeded) => redirect(&format!("{PAGE}?error=limit")),
        Err(DbError::NotFound) => not_found(),
        Err(DbError::Corrupt(_)) => invalid(),
        Err(error) => Err(error.into()),
    }
}

pub(super) async fn create(State(state): State<AppState>, request: Protected<LimitForm>) -> Page {
    let Ok(name) = ProfileName::parse(&request.form.name) else {
        return invalid();
    };
    let Ok(limits) = request.form.limits() else {
        return invalid();
    };
    let result = store::create_profile(&state.pool, &name, limits).await;
    let actor = request.user.username.as_str();
    audit::record(
        &state,
        actor,
        "isolation.profile.create",
        name.as_str(),
        result.is_ok(),
    )
    .await;
    finished(result.map(drop))
}

pub(super) async fn update(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<LimitForm>,
) -> Page {
    let Ok(name) = ProfileName::parse(&request.form.name) else {
        return invalid();
    };
    let Ok(limits) = request.form.limits() else {
        return invalid();
    };
    let apply = !request.form.apply.is_empty();
    let result = store::update_profile(&state.pool, id, &name, limits, apply).await;
    let actor = request.user.username.as_str();
    let detail = format!("{}{}", name.as_str(), if apply { " (applied)" } else { "" });
    audit::record(
        &state,
        actor,
        "isolation.profile.update",
        &detail,
        result.is_ok(),
    )
    .await;
    finished(result.map(drop))
}

#[derive(Deserialize)]
pub(super) struct Nothing {}

pub(super) async fn delete(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<Nothing>,
) -> Page {
    let result = store::delete_profile(&state.pool, id).await;
    let actor = request.user.username.as_str();
    audit::record(
        &state,
        actor,
        "isolation.profile.delete",
        &id.to_string(),
        result.is_ok(),
    )
    .await;
    finished(result)
}

#[derive(Deserialize)]
pub(super) struct AssignForm {
    #[serde(default)]
    profile_id: String,
}

pub(super) async fn assign(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<AssignForm>,
) -> Page {
    let (Ok(site), Ok(profile)) = (
        SiteId::new(id),
        request.form.profile_id.trim().parse::<i64>(),
    ) else {
        return invalid();
    };
    let result = store::assign_profile(&state.pool, site, profile).await;
    let actor = request.user.username.as_str();
    let detail = format!("site {id} profile {profile}");
    audit::record(
        &state,
        actor,
        "isolation.site.profile",
        &detail,
        result.is_ok(),
    )
    .await;
    finished(result.map(drop))
}

pub(super) async fn site_limits(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<LimitForm>,
) -> Page {
    let Ok(site) = SiteId::new(id) else {
        return invalid();
    };
    let Ok(limits) = request.form.limits() else {
        return invalid();
    };
    let result = store::set_site_limits(&state.pool, site, limits).await;
    let actor = request.user.username.as_str();
    audit::record(
        &state,
        actor,
        "isolation.site.limits",
        &id.to_string(),
        result.is_ok(),
    )
    .await;
    finished(result.map(drop))
}

#[derive(Deserialize)]
pub(super) struct AccountForm {
    #[serde(default)]
    profile_id: String,
    #[serde(default)]
    budget_memory_mb: String,
    #[serde(default)]
    budget_disk_gb: String,
}

pub(super) async fn account(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<AccountForm>,
) -> Page {
    let form = &request.form;
    let profile_id = if form.profile_id.trim().is_empty() {
        None
    } else {
        match form.profile_id.trim().parse::<i64>() {
            Ok(profile) => Some(profile),
            Err(_) => return invalid(),
        }
    };
    let (Ok(budget_memory_mb), Ok(budget_disk_gb)) = (
        optional("budget_memory_mb", &form.budget_memory_mb),
        optional("budget_disk_gb", &form.budget_disk_gb),
    ) else {
        return invalid();
    };
    // An administrator has no ceiling to be kept under.
    let admin = accounts::list_users(&state.pool)
        .await?
        .iter()
        .any(|account| account.id == id && account.role == Role::Admin);
    let settings = AccountIsolation {
        profile_id,
        budget_memory_mb: if admin { 0 } else { budget_memory_mb },
        budget_disk_gb: if admin { 0 } else { budget_disk_gb },
    };
    let result = store::set_account(&state.pool, id, settings).await;
    let actor = request.user.username.as_str();
    audit::record(
        &state,
        actor,
        "isolation.account",
        &id.to_string(),
        result.is_ok(),
    )
    .await;
    finished(result)
}
