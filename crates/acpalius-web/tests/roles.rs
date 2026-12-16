//! What a site manager can reach, and the Security and Cache cards of a site.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::admin::PANEL_DOMAIN_SETTING;
use acpalius_core::auth;
use acpalius_core::db::{self, access, accounts, config};
use acpalius_core::models::{Role, SiteCountLimit};
use acpalius_core::validation::{SiteId, Username};
use acpalius_web::installed::Installed;
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};

const SERVER: Installed = Installed {
    php83: true,
    php84: true,
    php85: false,
    mariadb: true,
    postgresql: true,
    redis: true,
    varnish: true,
};

async fn finish_jobs(app: &App) {
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, true, "").await.unwrap();
    }
}

fn site(id: i64) -> SiteId {
    SiteId::new(id).unwrap()
}

/// Two sites, the administrator, and a manager of the first site only.
async fn with_manager() -> (App, Login, Login) {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    for domain in ["mine.example.com", "other.example.com"] {
        let fields = [
            ("domain", domain),
            ("framework", "generic"),
            ("php_version", "8.3"),
            ("memory_limit_mb", "256"),
            ("cpu_quota_pct", "100"),
        ];
        let reply = app.submit("/sites", &admin, &fields).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    }
    finish_jobs(&app).await;
    let hash = auth::hash_password(PASSWORD).unwrap();
    let name = Username::parse("helper").unwrap();
    accounts::create_account(
        &app.pool,
        &name,
        &hash,
        Role::SiteManager,
        &[site(1)],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
    let manager = manager_login(&app).await;
    (app, admin, manager)
}

async fn manager_login(app: &App) -> Login {
    let reply = app.attempt("helper", PASSWORD, "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let cookie = reply
        .header("set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let login = Login {
        cookie,
        csrf: String::new(),
    };
    let page = app.get("/account", Some(&login)).await;
    let csrf = page
        .body
        .split("name=\"_csrf\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned();
    Login { csrf, ..login }
}

#[tokio::test]
async fn a_manager_sees_their_site_and_nothing_of_the_server() {
    let (app, _, manager) = with_manager().await;
    let home = app.get("/", Some(&manager)).await;
    assert_eq!(home.header("location"), "/sites");

    let list = app.get("/sites", Some(&manager)).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(list.body.contains("mine.example.com"));
    assert!(!list.body.contains("other.example.com"));
    assert!(!list.body.contains("href=\"/admin\""));
    // A manager may add sites, but neither size them nor hand them on.
    assert!(list.body.contains("action=\"/sites\""));
    for field in [
        "memory_limit_mb",
        "cpu_quota_pct",
        "disk_limit_gb",
        "owner_user_id",
    ] {
        assert!(!list.body.contains(&format!("name=\"{field}\"")), "{field}");
    }

    let own = app.get("/sites/1", Some(&manager)).await;
    assert_eq!(own.status, StatusCode::OK);
    assert!(!own.body.contains("/sites/1/vhost"));
    assert!(!own.body.contains("action=\"/sites/1/delete\""));
    assert!(!own.body.contains("action=\"/sites/1/limits\""));
    for tab in [
        "settings",
        "databases",
        "cache",
        "security",
        "ssh",
        "files",
        "email",
        "stats",
    ] {
        let page = app.get(&format!("/sites/1/{tab}"), Some(&manager)).await;
        assert_eq!(page.status, StatusCode::OK, "{tab}");
    }
}

#[tokio::test]
async fn the_site_dashboard_opens_first_and_says_when_the_daemon_is_silent() {
    let (app, admin, manager) = with_manager().await;
    for login in [&admin, &manager] {
        let page = app.get("/sites/1", Some(login)).await;
        assert_eq!(page.status, StatusCode::OK);
        assert!(page.body.contains("data-metrics=\"/sites/1/metrics\""));
        assert!(page.body.contains("hx-get=\"/sites/1/stats\""));
        assert!(page.body.contains("/assets/site-dashboard.js"));
        // The forms live under Settings, not on the landing page.
        assert!(!page.body.contains("action=\"/sites/1/php\""));
    }
    let reply = app.get("/sites/1/metrics?range=1h", Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    let stats = app.get("/sites/1/stats", Some(&admin)).await;
    assert_eq!(stats.status, StatusCode::OK);
    let missing = app.get("/sites/99/metrics", Some(&admin)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let script = app.get("/assets/site-dashboard.js", None).await;
    assert_eq!(script.status, StatusCode::OK);
}

#[tokio::test]
async fn connection_details_show_only_for_a_cache_that_is_on_and_sftp_is_not_in_settings() {
    let (app, admin, _) = with_manager().await;
    let cache = app.get("/sites/1/cache", Some(&admin)).await.body;
    // Both caches are off: no connection button, no details.
    assert!(cache.contains("id=\"cache\""));
    assert!(!cache.contains("modal-redis"));
    assert!(!cache.contains("modal-varnish"));
    assert!(!cache.contains("acp-kv-caption"));
    let settings = app.get("/sites/1/settings", Some(&admin)).await.body;
    assert!(!settings.contains("sftp "));
    let ssh = app.get("/sites/1/ssh", Some(&admin)).await.body;
    assert!(ssh.contains("sftp "));
}

#[tokio::test]
async fn a_manager_is_refused_by_address_too() {
    let (app, _, manager) = with_manager().await;
    for uri in [
        "/sites/2",
        "/sites/2/settings",
        "/sites/2/metrics",
        "/sites/2/stats",
        "/sites/2/databases",
        "/sites/2/files",
        "/sites/2/email",
        "/sites/2/fs/list",
        "/sites/1/vhost",
        "/sites/%31",
        "/admin",
        "/admin/instance",
        "/admin/instance/processes",
        "/admin/instance/settings/php",
        "/admin/databases",
        "/admin/roles",
        "/admin/users",
        "/admin/users/site-search?q=a",
        "/admin/security",
        "/admin/events",
        "/admin/backups",
        "/admin/settings",
        "/dashboard/metrics",
    ] {
        let reply = app.get(uri, Some(&manager)).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "GET {uri}");
    }
    for uri in [
        "/admin/security/root-login",
        "/sites/2/retry",
        "/sites/2/security/users",
        "/sites/1/vhost",
        "/sites/1/vhost/reset",
        "/sites/1/limits",
        "/sites/1/delete",
        "/admin/instance/service",
        "/admin/instance/signal",
        "/admin/databases/service",
        "/admin/databases/profile",
        "/admin/databases/manager",
        "/admin/roles",
        "/admin/roles/1",
        "/admin/roles/1/delete",
        "/admin/users",
        "/admin/users/1/access",
        "/admin/users/1/delete",
        "/admin/security/firewall",
        "/admin/security/unban",
        "/admin/settings",
        "/admin/settings/hostname",
        "/admin/settings/acme",
        "/admin/settings/panel/letsencrypt",
        "/admin/settings/timezone",
        "/admin/settings/panel",
        "/admin/settings/notify",
        "/admin/settings/notify/test",
        "/admin/settings/notify/remove",
        "/api-keys",
    ] {
        let reply = app.submit(uri, &manager, &[]).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "POST {uri}");
    }
}

#[tokio::test]
async fn a_site_a_manager_adds_is_theirs_and_of_the_standard_size() {
    let (app, _, manager) = with_manager().await;
    let fields = [
        ("domain", "new.example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        // Not theirs to choose.
        ("memory_limit_mb", "65536"),
        ("cpu_quota_pct", "6400"),
        ("disk_limit_gb", "1000"),
        ("monthly_transfer_gb", "1000"),
        ("owner_user_id", "1"),
    ];

    let reply = app.submit("/sites", &manager, &fields).await;

    assert_eq!(reply.header("location"), "/sites/3", "{}", reply.body);
    let added = db::get_site(&app.pool, site(3)).await.unwrap();
    assert_eq!(added.site_user.as_str(), "new");
    assert_eq!(
        (
            added.limits.memory_limit_mb(),
            added.limits.cpu_quota_pct(),
            added.limits.disk_limit_gb(),
            added.limits.monthly_transfer_gb(),
        ),
        (512, 100, 10, 100)
    );
    let own = app.get("/sites/3", Some(&manager)).await;
    assert_eq!(own.status, StatusCode::OK);
}

#[tokio::test]
async fn the_panel_domain_cannot_become_a_site() {
    let (app, _, manager) = with_manager().await;
    config::set_setting(&app.pool, PANEL_DOMAIN_SETTING, "panel.example.com")
        .await
        .unwrap();
    let fields = [
        ("domain", "panel.example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
    ];

    let reply = app.submit("/sites", &manager, &fields).await;

    assert_eq!(reply.header("location"), "/sites?error=exists");
}

#[tokio::test]
async fn a_manager_changes_their_own_password() {
    let (app, _, manager) = with_manager().await;
    let fields = [
        ("password", PASSWORD),
        ("new_password", "a brand new secret"),
        ("repeat", "a brand new secret"),
    ];
    let reply = app.submit("/account/password", &manager, &fields).await;
    assert_eq!(reply.header("location"), "/account?done=1");
    let reply = app.attempt("helper", "a brand new secret", "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn taking_a_site_away_takes_effect_at_once() {
    let (app, admin, manager) = with_manager().await;
    let users = accounts::list_users(&app.pool).await.unwrap();
    let helper = users
        .iter()
        .find(|user| user.username.as_str() == "helper")
        .unwrap();
    // The login used the current code, so the proof takes the next one.
    let code = auth::totp_code(&app.secret, common::now() + 30).unwrap();
    let uri = format!("/admin/users/{}/access", helper.id);
    let fields = [
        ("role", "site_manager"),
        ("site_2", "on"),
        ("max_sites", "10"),
        ("password", PASSWORD),
        ("code", code.as_str()),
    ];
    let reply = app.submit(&uri, &admin, &fields).await;
    assert_eq!(reply.header("location"), "/admin/users?done=1");
    let old = app.get("/sites/1", Some(&manager)).await;
    // Either the session ended or the site is closed.
    assert!(matches!(
        old.status,
        StatusCode::FORBIDDEN | StatusCode::SEE_OTHER
    ));
}

#[tokio::test]
async fn a_manager_cannot_be_assigned_more_sites_than_their_limit() {
    let (app, admin, _) = with_manager().await;
    let helper = accounts::list_users(&app.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|user| user.username.as_str() == "helper")
        .unwrap();
    let code = auth::totp_code(&app.secret, common::now() + 30).unwrap();
    let uri = format!("/admin/users/{}/access", helper.id);
    let fields = [
        ("role", "site_manager"),
        ("site_1", "on"),
        ("site_2", "on"),
        ("max_sites", "1"),
        ("password", PASSWORD),
        ("code", code.as_str()),
    ];

    let reply = app.submit(&uri, &admin, &fields).await;

    assert_eq!(reply.header("location"), "/admin/users?error=site_limit");
    let unchanged = accounts::list_users(&app.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|user| user.id == helper.id)
        .unwrap();
    assert_eq!(unchanged.sites, [site(1)]);
    assert_eq!(unchanged.max_sites.get(), 10);
}

#[tokio::test]
async fn basic_auth_and_address_rules_are_kept_per_site() {
    let (app, _, manager) = with_manager().await;
    let tab = "/sites/1/security";
    let short = [("name", "guest"), ("new_password", "short")];
    let reply = app
        .submit("/sites/1/security/users", &manager, &short)
        .await;
    assert_eq!(
        reply.header("location"),
        format!("{tab}?error=short_password")
    );

    let guest = [("name", "guest"), ("new_password", "open sesame 42")];
    let reply = app
        .submit("/sites/1/security/users", &manager, &guest)
        .await;
    assert_eq!(reply.header("location"), tab);
    let reply = app
        .submit("/sites/1/security/auth", &manager, &[("enabled", "yes")])
        .await;
    assert_eq!(reply.header("location"), tab);
    let rule = [("action", "allow"), ("network", "203.0.113.9/24")];
    let reply = app.submit("/sites/1/security/ip", &manager, &rule).await;
    assert_eq!(reply.header("location"), tab);
    let bad = [("action", "deny"), ("network", "1.2.3.4; }")];
    let reply = app.submit("/sites/1/security/ip", &manager, &bad).await;
    assert_eq!(reply.header("location"), format!("{tab}?error=invalid"));

    let kept = access::access(&app.pool, site(1)).await.unwrap();
    assert!(kept.auth_enabled);
    assert!(kept.users[0].password_hash.starts_with("$6$"));
    assert!(!kept.users[0].password_hash.contains("sesame"));
    let page = app.get(tab, Some(&manager)).await.body;
    assert!(page.contains("guest") && page.contains("203.0.113.0/24"));
    assert!(!page.contains("$6$"));

    // The rows of one site cannot be removed through another.
    let user = kept.users[0].id;
    let other = access::access(&app.pool, site(2)).await.unwrap();
    assert!(other.users.is_empty() && other.rules.is_empty());
    let uri = format!("/sites/1/security/users/{user}/delete");
    let reply = app.submit(&uri, &manager, &[]).await;
    assert_eq!(reply.header("location"), tab);
    let kept = access::access(&app.pool, site(1)).await.unwrap();
    assert!(kept.users.is_empty() && !kept.auth_enabled);
}

#[tokio::test]
async fn varnish_is_switched_and_purged_per_site() {
    let (app, admin, _) = with_manager().await;
    let tab = "/sites/1/cache";
    let reply = app.submit("/sites/1/cache/purge", &admin, &[]).await;
    assert_eq!(reply.header("location"), format!("{tab}?error=invalid"));

    let bad = [("enabled", "yes"), ("exclusions", "/a/../b")];
    let reply = app.submit("/sites/1/cache/varnish", &admin, &bad).await;
    assert_eq!(reply.header("location"), format!("{tab}?error=invalid"));

    let on = [("enabled", "yes"), ("exclusions", "/admin\r\n/cart")];
    let reply = app.submit("/sites/1/cache/varnish", &admin, &on).await;
    assert_eq!(reply.header("location"), tab);
    assert!(
        db::get_site(&app.pool, site(1))
            .await
            .unwrap()
            .varnish_enabled
    );
    finish_jobs(&app).await;
    let page = app.get(tab, Some(&admin)).await.body;
    assert!(page.contains("/admin\n/cart"));

    let reply = app.submit("/sites/1/cache/purge", &admin, &[]).await;
    assert_eq!(reply.header("location"), tab);
    let job = db::claim_next_job(&app.pool).await.unwrap().unwrap();
    assert_eq!(job.job_type, "purge_varnish");
}

#[tokio::test]
async fn the_dashboard_says_when_the_daemon_is_silent() {
    let (app, admin, _) = with_manager().await;
    let page = app.get("/", Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("dashboard.js"));
    let reply = app.get("/dashboard/metrics?range=15m", Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    let script = app.get("/assets/dashboard.js", None).await;
    assert_eq!(script.status, StatusCode::OK);
}

#[tokio::test]
async fn a_manager_connects_a_cloudflare_account_of_their_own() {
    let (app, _admin, manager) = with_manager().await;
    let page = app.get("/account", Some(&manager)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("/account/cloudflare"));
    let reply = app
        .submit("/account/cloudflare", &manager, &[("token", "has space")])
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.header("location"), "/account?error=invalid");
}

#[tokio::test]
async fn the_ssl_tab_of_another_site_is_closed_to_a_manager() {
    let (app, _admin, manager) = with_manager().await;
    let reply = app.get("/sites/2/ssl", Some(&manager)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let fields = [("chain", "x"), ("key", "y"), ("enabled", "yes")];
    for uri in [
        "/sites/2/ssl/install",
        "/sites/2/ssl/remove",
        "/sites/2/ssl/force",
        "/sites/2/ssl/letsencrypt",
        "/sites/2/ssl/cf-mode",
        "/sites/2/ssl/origin",
    ] {
        let reply = app.submit(uri, &manager, &fields).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "POST {uri}");
    }
    let own = app.get("/sites/1/ssl", Some(&manager)).await;
    assert_eq!(own.status, StatusCode::OK);
    assert!(own.body.contains("/sites/1/ssl/install"));
}

#[tokio::test]
async fn text_that_is_not_pem_never_reaches_the_daemon() {
    let (app, _admin, manager) = with_manager().await;
    for (chain, key, error) in [
        ("hello", "world", "ssl_format"),
        (
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----",
            "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----",
            "ssl_encrypted",
        ),
    ] {
        let reply = app
            .submit(
                "/sites/1/ssl/install",
                &manager,
                &[("chain", chain), ("key", key)],
            )
            .await;
        assert_eq!(
            reply.header("location"),
            format!("/sites/1/ssl?error={error}")
        );
    }
    // The refusals are in the audit trail.
    let entries = acpalius_core::db::audit::latest(&app.pool, 10)
        .await
        .unwrap();
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.action == "ssl.install" && !entry.success)
            .count(),
        2
    );
}

#[tokio::test]
async fn the_dns_tab_of_another_site_is_closed_to_a_manager() {
    let (app, _admin, manager) = with_manager().await;
    assert_eq!(
        app.get("/sites/2/dns", Some(&manager)).await.status,
        StatusCode::FORBIDDEN
    );
    for uri in [
        "/sites/2/dns/save",
        "/sites/2/dns/delete",
        "/sites/2/dns/proxy",
    ] {
        let reply = app
            .submit(uri, &manager, &[("kind", "A"), ("record_id", "x")])
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "POST {uri}");
    }
    // Their own site: the page opens, and says Cloudflare is not reachable
    // from here rather than showing anything.
    let own = app.get("/sites/1/dns", Some(&manager)).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
}

#[tokio::test]
async fn the_search_finds_help_text_and_sites_but_keeps_admin_pages_from_a_manager() {
    let (app, admin, manager) = with_manager().await;
    let found = app.get("/search?q=ftp", Some(&admin)).await;
    assert_eq!(found.status, StatusCode::OK);
    assert!(found.body.contains("/admin/settings"), "{}", found.body);
    let one = app.get("/search?q=a", Some(&admin)).await;
    assert!(one.body.trim().is_empty());
    let own = app.get("/search?q=ftp", Some(&manager)).await;
    assert_eq!(own.status, StatusCode::OK);
    assert!(!own.body.contains("/admin/"), "{}", own.body);
    assert!(own.body.contains("/sites/1/ssh"), "{}", own.body);
}
