//! What an administrator does in the panel.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::db::{self, accounts, panel};
use acpalius_core::models::{JobStatus, SiteStatus};
use acpalius_core::validation::SiteId;
use axum::http::StatusCode;
use common::{App, Login};

const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAQtLgrE26OJTz5p6hC/Ysl9wfyWuNOA+ti4leqDfu5v ali@laptop";

fn site_fields(domain: &str) -> [(&str, &str); 5] {
    [
        ("domain", domain),
        ("framework", "laravel"),
        ("php_version", "8.4"),
        ("memory_limit_mb", "512"),
        ("cpu_quota_pct", "100"),
    ]
}

async fn with_site() -> (App, Login, SiteId) {
    let app = App::new().await;
    let login = app.login().await;
    let reply = app
        .submit("/sites", &login, &site_fields("example.com"))
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let id = panel::list_sites(&app.pool).await.unwrap()[0].id;
    assert_eq!(reply.header("location"), format!("/sites/{id}"));
    (app, login, id)
}

async fn finish_jobs(app: &App, success: bool, log: &str) {
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, success, log)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn creating_a_site_queues_it_for_the_daemon() {
    let (app, login, id) = with_site().await;
    let site = db::get_site(&app.pool, id).await.unwrap();
    assert_eq!(
        (site.domain.as_str(), site.status),
        ("example.com", SiteStatus::Pending)
    );
    assert_eq!(site.limits.disk_limit_gb(), 10);
    assert_eq!(site.limits.monthly_transfer_gb(), 100);
    let job = panel::latest_job_for_site(&app.pool, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (job.job_type.as_str(), job.status),
        ("provision_site", JobStatus::Pending)
    );

    let list = app.get("/sites", Some(&login)).await;
    assert!(list.body.contains("example.com"));
    // The size of a new site is a profile of Isolation, not four numbers.
    assert!(list.body.contains("name=\"profile_id\""));
    assert!(!list.body.contains("name=\"disk_limit_gb\""));
    // The page keeps checking while the job is open.
    let page = app.get(&format!("/sites/{id}"), Some(&login)).await;
    assert!(
        page.body
            .contains(&format!("hx-get=\"/sites/{id}/status\""))
    );
    let settings = app
        .get(&format!("/sites/{id}/settings"), Some(&login))
        .await;
    assert!(settings.body.contains("href=\"/admin/isolation\""));
}

#[tokio::test]
async fn administrators_can_change_site_resource_limits() {
    let (app, login, id) = with_site().await;
    finish_jobs(&app, true, "").await;
    let fields = [
        ("memory_limit_mb", "768"),
        ("cpu_quota_pct", "150"),
        ("disk_limit_gb", "25"),
        ("monthly_transfer_gb", "300"),
    ];

    let reply = app
        .submit(&format!("/sites/{id}/limits"), &login, &fields)
        .await;

    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let saved = db::get_site(&app.pool, id).await.unwrap();
    assert_eq!(saved.limits.memory_limit_mb(), 768);
    assert_eq!(saved.limits.cpu_quota_pct(), 150);
    assert_eq!(saved.limits.disk_limit_gb(), 25);
    assert_eq!(saved.limits.monthly_transfer_gb(), 300);
    assert_eq!(
        panel::latest_job_for_site(&app.pool, id)
            .await
            .unwrap()
            .unwrap()
            .job_type,
        "apply_site"
    );
}

#[tokio::test]
async fn polling_reloads_the_page_once_the_job_ends() {
    let (app, login, id) = with_site().await;
    let uri = format!("/sites/{id}/status");
    let running = app.get(&uri, Some(&login)).await;
    assert_eq!(running.header("hx-refresh"), "");
    assert!(running.body.contains("hx-get"));

    finish_jobs(&app, false, "openresty rejected <the> configuration").await;

    assert_eq!(
        app.get(&uri, Some(&login)).await.header("hx-refresh"),
        "true"
    );
    let page = app.get(&format!("/sites/{id}"), Some(&login)).await;
    assert!(
        page.body
            .contains("openresty rejected &#60;the&#62; configuration")
    );
    assert!(
        !page
            .body
            .contains(&format!("hx-get=\"/sites/{id}/status\""))
    );
}

#[tokio::test]
async fn bad_or_duplicate_sites_are_reported_and_not_queued() {
    let (app, login, _) = with_site().await;
    for (domain, code) in [("example.com", "exists"), ("bad domain;", "invalid")] {
        let reply = app.submit("/sites", &login, &site_fields(domain)).await;
        assert_eq!(
            reply.header("location"),
            format!("/sites?error={code}"),
            "{domain}"
        );
    }
    let mut unsupported = site_fields("old.example.com");
    for version in ["5.6", "8.6", "7.4"] {
        // 7.4 is a known branch, but it is not installed on this server.
        unsupported[2] = ("php_version", version);
        let reply = app.submit("/sites", &login, &unsupported).await;
        assert_eq!(
            reply.header("location"),
            "/sites?error=invalid",
            "{version}"
        );
    }
    assert_eq!(panel::list_sites(&app.pool).await.unwrap().len(), 1);
}

#[tokio::test]
async fn deletion_needs_the_domain_typed_out() {
    let (app, login, id) = with_site().await;
    finish_jobs(&app, true, "").await;
    let uri = format!("/sites/{id}/delete");

    let reply = app.submit(&uri, &login, &[("confirm", "example.co")]).await;
    assert_eq!(
        reply.header("location"),
        format!("/sites/{id}/settings?error=confirm")
    );
    assert!(db::claim_next_job(&app.pool).await.unwrap().is_none());

    let reply = app
        .submit(&uri, &login, &[("confirm", "example.com")])
        .await;
    assert_eq!(reply.header("location"), format!("/sites/{id}"));
    let job = db::claim_next_job(&app.pool).await.unwrap().unwrap();
    assert_eq!(job.job_type, "delete_site");
}

#[tokio::test]
async fn a_failed_site_can_be_retried() {
    let (app, login, id) = with_site().await;
    finish_jobs(&app, false, "boom").await;
    panel::set_site_status(&app.pool, id, SiteStatus::Failed)
        .await
        .unwrap();

    app.submit(&format!("/sites/{id}/retry"), &login, &[]).await;

    let job = db::claim_next_job(&app.pool).await.unwrap().unwrap();
    assert_eq!(job.job_type, "provision_site");
}

#[tokio::test]
async fn ssh_keys_are_added_listed_and_removed() {
    let (app, login, id) = with_site().await;
    let add = format!("/sites/{id}/ssh-keys");

    let reply = app
        .submit(&add, &login, &[("name", "<laptop>"), ("public_key", KEY)])
        .await;
    assert_eq!(
        reply.header("location"),
        format!("/sites/{id}/ssh"),
        "{}",
        reply.body
    );
    let page = app
        .get(&format!("/sites/{id}/ssh"), Some(&login))
        .await
        .body;
    assert!(page.contains("SHA256:w11XLDyfXrS3a7441/LpnW3qNev+r3CXfVdMMf+lupg"));
    assert!(page.contains("&#60;laptop&#62;") && !page.contains("<laptop>"));

    for (key, code) in [(KEY, "exists"), ("ssh-ed25519 nonsense", "invalid_key")] {
        let reply = app
            .submit(&add, &login, &[("name", "x"), ("public_key", key)])
            .await;
        assert_eq!(
            reply.header("location"),
            format!("/sites/{id}/ssh?error={code}")
        );
    }

    let key_id = panel::list_ssh_keys(&app.pool, id).await.unwrap()[0].id;
    app.submit(&format!("{add}/{key_id}/delete"), &login, &[])
        .await;
    assert!(
        panel::list_ssh_keys(&app.pool, id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn an_api_key_is_shown_once_and_stored_hashed() {
    let app = App::new().await;
    let login = app.login().await;
    let reply = app
        .submit(
            "/api-keys",
            &login,
            &[
                ("name", "whmcs"),
                ("scope", "write"),
                ("allowed_ips", "10.0.0.5, ::1"),
                ("password", common::PASSWORD),
                (
                    "code",
                    &acpalius_core::auth::totp_code(&app.secret, common::now() + 30).unwrap(),
                ),
            ],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let token = reply
        .body
        .split("acp_")
        .nth(1)
        .map(|rest| format!("acp_{}", &rest[..64]))
        .unwrap();

    let keys = accounts::list_api_keys(&app.pool).await.unwrap();
    assert_eq!(keys[0].allowed_ips.len(), 2);
    let digest = acpalius_core::auth::token_digest(&token);
    assert!(
        accounts::find_api_key(&app.pool, &digest)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        !app.get("/admin/api-keys", Some(&login))
            .await
            .body
            .contains(&token)
    );

    let reply = app
        .submit(
            "/api-keys",
            &login,
            &[
                ("name", "x"),
                ("scope", "read"),
                ("allowed_ips", "999.1.1.1"),
            ],
        )
        .await;
    assert_eq!(
        reply.header("location"),
        "/admin/security/api-keys?error=invalid"
    );

    app.submit(&format!("/api-keys/{}/delete", keys[0].id), &login, &[])
        .await;
    assert!(accounts::list_api_keys(&app.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn missing_sites_are_not_found() {
    let app = App::new().await;
    let login = app.login().await;
    for uri in ["/sites/9", "/sites/0", "/sites/abc"] {
        assert!(
            app.get(uri, Some(&login)).await.status.is_client_error(),
            "{uri}"
        );
    }
}

#[tokio::test]
async fn the_dashboard_says_when_the_daemon_is_not_answering() {
    let app = App::new().await;
    let login = app.login().await;
    let page = app.get("/", Some(&login)).await;
    assert!(page.body.contains("does not answer"));
}

fn hidden_secret(page: &str) -> String {
    page.split("data-secret=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned()
}

async fn two_factor_secret(app: &App) -> Option<String> {
    accounts::find_user(&app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .totp_secret
}

#[tokio::test]
async fn two_factor_is_turned_on_from_the_security_page() {
    let app = App::without_two_factor().await;
    let reply = app.attempt("admin", common::PASSWORD, "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let cookie = reply
        .header("set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let page = app
        .get(
            "/admin/security/two-factor",
            Some(&Login {
                cookie: cookie.clone(),
                csrf: String::new(),
            }),
        )
        .await
        .body;
    let csrf = page
        .split("name=\"_csrf\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned();
    let login = Login { cookie, csrf };

    // A stolen session alone must not be able to lock the owner out.
    let reply = app
        .submit(
            "/security/2fa/start",
            &login,
            &[("password", "wrong password!!")],
        )
        .await;
    assert_eq!(
        reply.header("location"),
        "/admin/security/two-factor?error=password"
    );

    let reply = app
        .submit(
            "/security/2fa/start",
            &login,
            &[("password", common::PASSWORD)],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("<svg") && reply.body.contains("otpauth://totp/ACpalius:admin?"));
    let secret = hidden_secret(&reply.body);
    assert_eq!(two_factor_secret(&app).await, None);

    let reply = app
        .submit("/security/2fa/confirm", &login, &[("code", "000000x")])
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(hidden_secret(&reply.body), secret);
    assert_eq!(two_factor_secret(&app).await, None);

    let code = acpalius_core::auth::totp_code(&secret, common::now()).unwrap();
    let reply = app
        .submit("/security/2fa/confirm", &login, &[("code", &code)])
        .await;
    // The recovery codes, once, with the way back.
    assert!(reply.body.contains("href=\"/admin/security/two-factor\""));
    assert_eq!(two_factor_secret(&app).await, Some(secret));
    // The secret is not shown again.
    let page = app
        .get("/admin/security/two-factor", Some(&login))
        .await
        .body;
    assert!(!page.contains("data-secret") && page.contains("/security/2fa/disable"));
}

#[tokio::test]
async fn turning_two_factor_off_needs_password_and_code() {
    let app = App::new().await;
    let login = app.login().await;
    // The login used the current step, so take the next one.
    let code = acpalius_core::auth::totp_code(&app.secret, common::now() + 30).unwrap();
    for (password, code, error) in [
        ("wrong password!!", code.as_str(), "password"),
        (common::PASSWORD, "000000x", "code"),
    ] {
        let reply = app
            .submit(
                "/security/2fa/disable",
                &login,
                &[("password", password), ("code", code)],
            )
            .await;
        assert_eq!(
            reply.header("location"),
            format!("/admin/security/two-factor?error={error}")
        );
        assert!(two_factor_secret(&app).await.is_some());
    }

    let reply = app
        .submit(
            "/security/2fa/disable",
            &login,
            &[("password", common::PASSWORD), ("code", &code)],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/security/two-factor");
    assert_eq!(two_factor_secret(&app).await, None);
}

#[tokio::test]
async fn polling_a_deleted_site_sends_the_browser_to_the_list() {
    let app = App::new().await;
    let login = app.login().await;
    let reply = app.get("/sites/9/status", Some(&login)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.header("hx-redirect"), "/sites");
}
