//! The search box of the header. It looks through the panel itself: the sites
//! and accounts the person may see, and every text of every page, so a
//! sentence of a setting's help finds the page that holds it. The texts come
//! from the page templates and the translation table, so nothing is listed
//! twice.

use std::sync::OnceLock;

use acpalius_core::db::{accounts, panel};
use acpalius_core::models::Site;
use askama::Template;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::get;
use serde::Deserialize;

use super::{Page, render};
use crate::auth::session::{CurrentUser, area_open};
use crate::i18n::{self, Texts};
use crate::state::AppState;

/// Fewer letters than this match almost everything.
const MIN_LETTERS: usize = 2;
const MAX_HITS: usize = 12;
const MAX_SITES: usize = 5;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/search", get(search))
}

macro_rules! source {
    ($($file:literal),+ $(,)?) => {
        &[$(include_str!(concat!("../../../../templates/web/", $file))),+]
    };
}

/// One page of the panel: where it is, its name, and the templates it is made of.
struct Entry {
    /// `{id}` stands for a site.
    url: &'static str,
    /// The part of a site the page is, if it is one; it decides who may open it.
    area: Option<&'static str>,
    title: fn(&Texts) -> &'static str,
    keys: OnceLock<Vec<&'static str>>,
    files: &'static [&'static str],
}

macro_rules! entry {
    ($url:literal, $area:expr, $title:expr, $files:expr) => {
        Entry {
            url: $url,
            area: $area,
            title: $title,
            keys: OnceLock::new(),
            files: $files,
        }
    };
}

static ENTRIES: [Entry; 25] = [
    entry!("/", None, |t| t.dashboard, source!("dashboard.html")),
    entry!("/sites", None, |t| t.sites, source!("sites.html")),
    entry!(
        "/account",
        None,
        |t| t.account_settings,
        source!("account.html")
    ),
    entry!(
        "/admin/instance",
        None,
        |t| t.instance,
        source!(
            "admin/instance.html",
            "admin/instance_tabs.html",
            "admin/processes.html"
        )
    ),
    entry!(
        "/admin/instance/settings",
        None,
        |t| t.service_settings,
        source!(
            "admin/services/layout.html",
            "admin/services/mariadb.html",
            "admin/services/openresty.html",
            "admin/services/php.html",
            "admin/services/postgresql.html",
            "admin/services/redis.html",
            "admin/services/tweaks.html"
        )
    ),
    entry!(
        "/admin/databases",
        None,
        |t| t.database_engines,
        source!("admin/databases.html")
    ),
    entry!(
        "/admin/users",
        None,
        |t| t.users,
        source!("admin/users.html", "parts/new_user_fields.html")
    ),
    entry!(
        "/admin/roles",
        None,
        |t| t.roles_title,
        source!("admin/roles.html")
    ),
    entry!(
        "/admin/events",
        None,
        |t| t.events,
        source!("admin/events.html")
    ),
    entry!(
        "/admin/backups",
        None,
        |t| t.backups,
        source!("admin/backups.html")
    ),
    entry!(
        "/admin/security",
        None,
        |t| t.security,
        source!("admin/security.html")
    ),
    entry!(
        "/admin/settings",
        None,
        |t| t.settings,
        source!(
            "admin/settings.html",
            "admin/cloudflare.html",
            "admin/email.html"
        )
    ),
    entry!(
        "/sites/{id}",
        Some(""),
        |t| t.site_dashboard,
        source!("site/dashboard.html")
    ),
    entry!(
        "/sites/{id}/settings",
        Some("settings"),
        |t| t.settings,
        source!("site/settings.html")
    ),
    entry!(
        "/sites/{id}/cache",
        Some("cache"),
        |t| t.cache,
        source!("site/cache.html")
    ),
    entry!(
        "/sites/{id}/vhost",
        Some("vhost"),
        |_| "Vhost",
        source!("site/vhost.html")
    ),
    entry!(
        "/sites/{id}/databases",
        Some("databases"),
        |t| t.databases,
        source!("site/databases.html")
    ),
    entry!(
        "/sites/{id}/ssl",
        Some("ssl"),
        |_| "SSL/TLS",
        source!("site/ssl.html")
    ),
    entry!(
        "/sites/{id}/dns",
        Some("dns"),
        |_| "DNS",
        source!("site/dns.html")
    ),
    entry!(
        "/sites/{id}/files",
        Some("files"),
        |t| t.file_manager,
        source!("site/files.html")
    ),
    entry!(
        "/sites/{id}/security",
        Some("security"),
        |t| t.security,
        source!("site/security.html")
    ),
    entry!(
        "/sites/{id}/ssh",
        Some("ssh"),
        |_| "SSH/FTP",
        source!("site/sftp.html", "site/ftp.html")
    ),
    entry!(
        "/sites/{id}/cron",
        Some("cron"),
        |t| t.cron_jobs,
        source!("site/cron.html")
    ),
    entry!(
        "/sites/{id}/backups",
        Some("backups"),
        |t| t.backups,
        source!("site/backups.html")
    ),
    entry!(
        "/sites/{id}/logs",
        Some("logs"),
        |t| t.logs,
        source!("site/logs.html", "site/logs_view.html")
    ),
];

/// The names of the texts a page uses: every `t.<name>` of its templates.
fn keys_of(files: &[&'static str]) -> Vec<&'static str> {
    let mut found = Vec::new();
    for source in files {
        let mut rest = *source;
        while let Some(at) = rest.find("t.") {
            let before = rest[..at].bytes().next_back();
            let after = &rest[at + 2..];
            let length = after
                .bytes()
                .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
                .count();
            let plain =
                !before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
            if plain && length > 0 {
                found.push(&after[..length]);
            }
            rest = &after[length..];
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

pub(super) struct Hit {
    pub url: String,
    pub title: &'static str,
    /// The line that matched, when it is not the title.
    pub snippet: String,
    /// The site a part of a site belongs to.
    pub site: String,
}

#[derive(Template)]
#[template(path = "web/parts/search_results.html")]
struct Results {
    t: &'static Texts,
    query: String,
    sites: Vec<(i64, String)>,
    accounts: Vec<String>,
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// The site of the page the search was typed on: htmx tells where it came from.
fn current_site(headers: &HeaderMap, sites: &[Site]) -> Option<usize> {
    let from = headers.get("hx-current-url")?.to_str().ok()?;
    let id: i64 = from
        .split("/sites/")
        .nth(1)?
        .split(['/', '?', '#'])
        .next()?
        .parse()
        .ok()?;
    sites.iter().position(|site| site.id.get() == id)
}

fn snippet(text: &str, needle: &str) -> String {
    let lower = text.to_lowercase();
    let start = lower.find(needle).unwrap_or(0);
    // Lowercasing can move byte positions; walk by characters instead.
    let skip = lower[..start].chars().count().saturating_sub(30);
    let cut: String = text.chars().skip(skip).take(120).collect();
    if skip > 0 { format!("…{cut}") } else { cut }
}

async fn search(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Page {
    let t = i18n::from_request(&headers);
    let needle = query.q.trim().to_lowercase();
    if needle.chars().count() < MIN_LETTERS {
        return render(&Results {
            t,
            query: String::new(),
            sites: Vec::new(),
            accounts: Vec::new(),
            hits: Vec::new(),
        });
    }
    let mut visible = panel::list_sites(&state.pool).await?;
    let own = accounts::assigned_sites(&state.pool, user.id).await?;
    if !user.permissions.views_sites() {
        visible.retain(|site| own.contains(&site.id));
    }
    let sites = visible
        .iter()
        .filter(|site| site.domain.as_str().contains(&needle))
        .take(MAX_SITES)
        .map(|site| (site.id.get(), site.domain.as_str().to_owned()))
        .collect();
    let accounts = if user.is_admin() {
        accounts::list_users(&state.pool)
            .await?
            .into_iter()
            .map(|account| account.username.as_str().to_owned())
            .filter(|name| name.to_lowercase().contains(&needle))
            .take(MAX_SITES)
            .collect()
    } else {
        Vec::new()
    };
    // Parts of a site are offered for the site the person is on, or else for
    // the first one they have.
    let site = current_site(&headers, &visible)
        .or(if visible.is_empty() { None } else { Some(0) })
        .and_then(|at| visible.get(at));
    let mut hits = Vec::new();
    for entry in &ENTRIES {
        let admin_page = entry.url.starts_with("/admin");
        if admin_page && !user.is_admin() {
            continue;
        }
        let url = match (entry.area, site) {
            (Some(area), Some(site)) => {
                let manages = own.contains(&site.id);
                if !area_open(&user, manages, area) {
                    continue;
                }
                entry.url.replace("{id}", &site.id.to_string())
            }
            (Some(_), None) => continue,
            (None, _) => entry.url.to_owned(),
        };
        let title = (entry.title)(t);
        let keys = entry.keys.get_or_init(|| keys_of(entry.files));
        let matched = if title.to_lowercase().contains(&needle) {
            Some(String::new())
        } else {
            keys.iter()
                .filter_map(|key| t.lookup(key))
                .find(|text| text.to_lowercase().contains(&needle))
                .map(|text| snippet(text, &needle))
        };
        if let Some(snippet) = matched {
            hits.push(Hit {
                url,
                title,
                snippet,
                site: entry
                    .area
                    .and(site)
                    .map(|site| site.domain.as_str().to_owned())
                    .unwrap_or_default(),
            });
        }
        if hits.len() >= MAX_HITS {
            break;
        }
    }
    // An exact page name first, then pages whose name contains it, then the rest.
    hits.sort_by_key(|hit| {
        let title = hit.title.to_lowercase();
        if title == needle {
            0
        } else if hit.snippet.is_empty() {
            1
        } else {
            2
        }
    });
    render(&Results {
        t,
        query: query.q,
        sites,
        accounts,
        hits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_the_texts_a_template_uses() {
        let found = keys_of(&[
            "{{ t.settings }} <a>{{ t.ssl_title }}</a> set.x {{ t.settings }} {{ t.job_kind(a) }}",
        ]);
        assert_eq!(found, ["job_kind", "settings", "ssl_title"]);
    }

    #[test]
    fn every_key_of_every_page_is_a_real_text() {
        for entry in &ENTRIES {
            for key in keys_of(entry.files) {
                // Functions such as `t.job_kind(…)` are not plain texts.
                let plain = !entry
                    .files
                    .iter()
                    .any(|file| file.contains(&format!("t.{key}(")));
                assert!(
                    !plain || i18n::EN.lookup(key).is_some(),
                    "{key} in {}",
                    entry.url
                );
            }
        }
    }

    #[test]
    fn the_snippet_shows_the_match() {
        let text =
            "a long sentence about the Panel domain and its certificate that goes on and on and on";
        assert!(snippet(text, "certificate").contains("certificate"));
        assert!(snippet("ÇŞĞ short", "short").contains("short"));
    }
}
