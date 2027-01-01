//! Tools → Isolation, attacked the way a person with a browser (or a script)
//! would: without a session, as a site manager reaching for a bigger cage,
//! with forged and malformed numbers, and with names that carry markup.
//! Whatever is refused must leave the stored limits exactly as they were.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::db::isolation::{self as store, AccountIsolation};
use acpalius_core::db::{self, accounts};
use acpalius_core::models::{CageLimits, Role, Site, SiteCountLimit};
use acpalius_core::validation::{SiteId, Username};
use acpalius_web::installed::{Installed, PhpSet};
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};

const SERVER: Installed = Installed {
    php: PhpSet::supported(true, true, false),
    mariadb: true,
    postgresql: true,
    redis: true,
    memcached: true,
    varnish: true,
};

fn site_id(id: i64) -> SiteId {
    SiteId::new(id).unwrap()
}

async fn finish_jobs(app: &App) {
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, true, "").await.unwrap();
    }
}

async fn site(app: &App, id: i64) -> Site {
    db::get_site(&app.pool, site_id(id)).await.unwrap()
}

async fn profile_named(app: &App, name: &str) -> store::Profile {
    store::profiles(&app.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|profile| profile.name.as_str() == name)
        .unwrap()
}

/// An administrator, two sites that follow "Standard", and a site manager who
/// owns the first one.
async fn world() -> (App, Login, Login, i64) {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    let standard = profile_named(&app, "Standard").await.id.to_string();
    for domain in ["mine.example.com", "other.example.com"] {
        let fields = [
            ("domain", domain),
            ("framework", "generic"),
            ("php_version", "8.3"),
            ("profile_id", standard.as_str()),
        ];
        let reply = app.submit("/sites", &admin, &fields).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    }
    finish_jobs(&app).await;
    let hash = auth::hash_password(PASSWORD).unwrap();
    let name = Username::parse("helper").unwrap();
    let id = accounts::create_account(
        &app.pool,
        &name,
        &hash,
        Role::SiteManager,
        &[site_id(1)],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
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
    (app, admin, Login { csrf, ..login }, id)
}

/// Every number of the limits form, valid ones; a test overrides one.
fn form<'a>(name: &'a str, over: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields = vec![
        ("name", name),
        ("memory_limit_mb", "512"),
        ("cpu_quota_pct", "100"),
        ("disk_limit_gb", "10"),
        ("monthly_transfer_gb", "100"),
        ("tasks_max", "64"),
        ("io_weight", "100"),
        ("io_read_mbps", ""),
        ("io_write_mbps", ""),
        ("inodes", ""),
        ("php_workers", ""),
        ("db_connections", ""),
        ("db_queries_per_hour", ""),
    ];
    for (key, value) in over {
        for field in &mut fields {
            if field.0 == *key {
                field.1 = value;
            }
        }
    }
    fields
}

fn refused(reply: &common::Reply) -> bool {
    matches!(
        reply.status,
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED
    ) || (reply.status == StatusCode::SEE_OTHER && reply.header("location").starts_with("/login"))
}

/// All the writes of the page, with a body that would be valid.
fn writes() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    vec![
        ("/admin/isolation/profiles", form("Intruder", &[])),
        ("/admin/isolation/profiles/1/update", form("Starter", &[])),
        ("/admin/isolation/profiles/1/delete", vec![]),
        (
            "/admin/isolation/sites/1/profile",
            vec![("profile_id", "1")],
        ),
        (
            "/admin/isolation/sites/1/limits",
            form("", &[("memory_limit_mb", "65536")]),
        ),
        (
            "/admin/isolation/accounts/2",
            vec![
                ("profile_id", "4"),
                ("budget_memory_mb", ""),
                ("budget_disk_gb", ""),
            ],
        ),
    ]
}

#[tokio::test]
async fn nobody_without_a_session_reads_or_writes_isolation() {
    let (app, _, _, _) = world().await;
    let before = site(&app, 1).await.limits;
    let profiles = store::profiles(&app.pool).await.unwrap().len();
    assert!(refused(&app.get("/admin/isolation", None).await));
    for (path, fields) in writes() {
        let reply = app.post(path, None, &fields).await;
        assert!(refused(&reply), "{path}: {:?}", reply.status);
    }
    assert_eq!(site(&app, 1).await.limits, before);
    assert_eq!(store::profiles(&app.pool).await.unwrap().len(), profiles);
}

#[tokio::test]
async fn a_site_manager_cannot_raise_their_own_cage() {
    let (app, _, manager, id) = world().await;
    let before = site(&app, 1).await.limits;
    let page = app.get("/admin/isolation", Some(&manager)).await;
    assert!(refused(&page), "{:?}", page.status);
    assert!(!page.body.contains("Intruder"));
    let mut attacks = writes();
    // The one that matters most: their own account's budget and profile.
    attacks.push((
        Box::leak(format!("/admin/isolation/accounts/{id}").into_boxed_str()),
        vec![
            ("profile_id", "4"),
            ("budget_memory_mb", ""),
            ("budget_disk_gb", ""),
        ],
    ));
    for (path, fields) in attacks {
        let reply = app.submit(path, &manager, &fields).await;
        assert!(refused(&reply), "{path}: {:?}", reply.status);
    }
    assert_eq!(site(&app, 1).await.limits, before);
    let account = store::account(&app.pool, id).await.unwrap();
    assert_eq!(account.profile_id, None);
    assert_eq!(account.budget_memory_mb, 0);
    // The tools menu does not even show the card.
    let tools = app.get("/admin/tools", Some(&manager)).await;
    assert!(!tools.body.contains("/admin/isolation"));
}

#[tokio::test]
async fn a_post_without_the_csrf_token_changes_nothing() {
    let (app, admin, _, _) = world().await;
    let before = site(&app, 1).await.limits;
    let profiles = store::profiles(&app.pool).await.unwrap().len();
    for (path, fields) in writes() {
        let reply = app.post(path, Some(&admin), &fields).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path}");
    }
    let wrong = app
        .post(
            "/admin/isolation/profiles",
            Some(&admin),
            &[("_csrf", "0000"), ("name", "Forged")],
        )
        .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    assert_eq!(site(&app, 1).await.limits, before);
    assert_eq!(store::profiles(&app.pool).await.unwrap().len(), profiles);
}

#[tokio::test]
async fn the_page_lists_profiles_sites_and_accounts() {
    let (app, admin, _, _) = world().await;
    let page = app.get("/admin/isolation", Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    for text in [
        "Starter",
        "Standard",
        "Business",
        "Performance",
        "mine.example.com",
        "other.example.com",
        "helper",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    let tools = app.get("/admin/tools", Some(&admin)).await;
    assert!(tools.body.contains("href=\"/admin/isolation\""));
}

#[tokio::test]
async fn a_profile_is_made_and_a_site_takes_its_limits() {
    let (app, admin, _, _) = world().await;
    let fields = form(
        "Big shop",
        &[
            ("memory_limit_mb", "2048"),
            ("tasks_max", "256"),
            ("php_workers", "20"),
        ],
    );
    let reply = app
        .submit("/admin/isolation/profiles", &admin, &fields)
        .await;
    assert_eq!(
        reply.header("location"),
        "/admin/isolation?done=1",
        "{}",
        reply.body
    );
    let made = profile_named(&app, "Big shop").await;
    assert_eq!(made.limits.memory_limit_mb(), 2048);
    assert_eq!(made.limits.isolation().tasks_max(), 256);

    let id = made.id.to_string();
    let reply = app
        .submit(
            "/admin/isolation/sites/2/profile",
            &admin,
            &[("profile_id", &id)],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/isolation?done=1");
    let taken = site(&app, 2).await.limits;
    assert_eq!(taken, made.limits);
    // The other site did not move.
    assert_eq!(site(&app, 1).await.limits.memory_limit_mb(), 512);
    // A job to apply it is waiting.
    assert!(db::claim_next_job(&app.pool).await.unwrap().is_some());
}

#[tokio::test]
async fn malformed_numbers_are_refused_and_never_read_as_unlimited() {
    let (app, admin, _, _) = world().await;
    let before = site(&app, 1).await.limits;
    let hostile = [
        "abc",
        "-1",
        "1e9",
        "0x10",
        "1.5",
        " ",
        "99999999999999999999999",
        "4294967296",
        "１２",
        "1;DROP TABLE sites",
        "1 OR 1=1",
        "<script>1</script>",
        "%00",
    ];
    for field in [
        "memory_limit_mb",
        "cpu_quota_pct",
        "disk_limit_gb",
        "monthly_transfer_gb",
        "tasks_max",
        "io_weight",
        "io_read_mbps",
        "io_write_mbps",
        "inodes",
        "php_workers",
        "db_connections",
        "db_queries_per_hour",
    ] {
        for value in hostile {
            let optional = matches!(
                field,
                "io_read_mbps"
                    | "io_write_mbps"
                    | "inodes"
                    | "php_workers"
                    | "db_connections"
                    | "db_queries_per_hour"
            );
            // A blank optional number is "no limit" and is a valid request;
            // anything else odd is refused.
            if optional && value.trim().is_empty() {
                continue;
            }
            let fields = form("", &[(field, value)]);
            let reply = app
                .submit("/admin/isolation/sites/1/limits", &admin, &fields)
                .await;
            assert_eq!(
                reply.header("location"),
                "/admin/isolation?error=invalid",
                "{field}={value:?}"
            );
            assert_eq!(site(&app, 1).await.limits, before, "{field}={value:?}");
        }
    }
}

#[tokio::test]
async fn limits_outside_their_range_are_refused() {
    let (app, admin, _, _) = world().await;
    let before = site(&app, 1).await.limits;
    for over in [
        vec![("memory_limit_mb", "63")],
        vec![("memory_limit_mb", "65537")],
        vec![("cpu_quota_pct", "4")],
        vec![("disk_limit_gb", "0")],
        vec![("tasks_max", "15")],
        vec![("tasks_max", "4097")],
        vec![("io_weight", "0")],
        vec![("io_weight", "10001")],
        vec![("inodes", "999")],
        vec![("db_queries_per_hour", "99")],
        // More workers than processes to run them in.
        vec![("tasks_max", "64"), ("php_workers", "60")],
    ] {
        let fields = form("", &over);
        let reply = app
            .submit("/admin/isolation/sites/1/limits", &admin, &fields)
            .await;
        assert_eq!(
            reply.header("location"),
            "/admin/isolation?error=invalid",
            "{over:?}"
        );
    }
    assert_eq!(site(&app, 1).await.limits, before);
}

#[tokio::test]
async fn profile_names_cannot_carry_markup_or_repeat() {
    let (app, admin, _, _) = world().await;
    let count = store::profiles(&app.pool).await.unwrap().len();
    for name in [
        "<script>alert(1)</script>",
        "\"><img src=x onerror=alert(1)>",
        "a'; DROP TABLE isolation_profiles; --",
        "../../etc/passwd",
        "",
        "   ",
        "two  spaces",
        "tab\there",
        "line\nbreak",
        "NUL\0byte",
        &"x".repeat(41),
    ] {
        let reply = app
            .submit("/admin/isolation/profiles", &admin, &form(name, &[]))
            .await;
        assert_eq!(
            reply.header("location"),
            "/admin/isolation?error=invalid",
            "{name:?}"
        );
    }
    // The same name in another case is the same profile.
    let reply = app
        .submit("/admin/isolation/profiles", &admin, &form("STANDARD", &[]))
        .await;
    assert_eq!(reply.header("location"), "/admin/isolation?error=exists");
    assert_eq!(store::profiles(&app.pool).await.unwrap().len(), count);
}

#[tokio::test]
async fn a_name_that_got_into_the_database_is_never_printed_as_markup() {
    let (app, admin, _, _) = world().await;
    // Somebody with write access to the file skips the web form.
    sqlx::query("UPDATE isolation_profiles SET name = ?1 WHERE name = 'Starter'")
        .bind("<img src=x onerror=alert(1)>")
        .execute(&app.pool)
        .await
        .unwrap();
    let page = app.get("/admin/isolation", Some(&admin)).await;
    assert!(!page.body.contains("<img src=x"), "{}", page.body);
}

#[tokio::test]
async fn changing_a_profile_moves_its_sites_only_when_asked() {
    let (app, admin, _, _) = world().await;
    let standard = profile_named(&app, "Standard").await;
    let path = format!("/admin/isolation/profiles/{}/update", standard.id);

    let plain = form("Standard", &[("memory_limit_mb", "1024")]);
    let reply = app.submit(&path, &admin, &plain).await;
    assert_eq!(reply.header("location"), "/admin/isolation?done=1");
    assert_eq!(
        profile_named(&app, "Standard")
            .await
            .limits
            .memory_limit_mb(),
        1024
    );
    // The sites keep what they had, and the page says they are behind.
    assert_eq!(site(&app, 1).await.limits.memory_limit_mb(), 512);
    let page = app.get("/admin/isolation", Some(&admin)).await;
    assert!(page.body.contains("badge"), "{}", page.body);

    let mut apply = form("Standard", &[("memory_limit_mb", "1024")]);
    apply.push(("apply", "1"));
    let reply = app.submit(&path, &admin, &apply).await;
    assert_eq!(reply.header("location"), "/admin/isolation?done=1");
    assert_eq!(site(&app, 1).await.limits.memory_limit_mb(), 1024);
    assert_eq!(site(&app, 2).await.limits.memory_limit_mb(), 1024);
}

#[tokio::test]
async fn a_profile_in_use_or_the_last_one_cannot_be_deleted() {
    let (app, admin, _, _) = world().await;
    let standard = profile_named(&app, "Standard").await;
    let reply = app
        .submit(
            &format!("/admin/isolation/profiles/{}/delete", standard.id),
            &admin,
            &[],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/isolation?error=exists");
    // An unused one goes.
    let free = profile_named(&app, "Performance").await;
    let reply = app
        .submit(
            &format!("/admin/isolation/profiles/{}/delete", free.id),
            &admin,
            &[],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/isolation?done=1");
    // A profile that is not there is not found.
    let reply = app
        .submit("/admin/isolation/profiles/99999/delete", &admin, &[])
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_site_or_profile_that_does_not_exist_is_not_found() {
    let (app, admin, _, _) = world().await;
    let reply = app
        .submit(
            "/admin/isolation/sites/999/profile",
            &admin,
            &[("profile_id", "1")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = app
        .submit(
            "/admin/isolation/sites/1/profile",
            &admin,
            &[("profile_id", "99999")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = app
        .submit(
            "/admin/isolation/sites/1/profile",
            &admin,
            &[("profile_id", "x")],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/isolation?error=invalid");
    let reply = app
        .submit("/admin/isolation/sites/0/limits", &admin, &form("", &[]))
        .await;
    assert!(
        reply.status == StatusCode::NOT_FOUND
            || reply.header("location") == "/admin/isolation?error=invalid"
    );
}

#[tokio::test]
async fn an_account_budget_stops_a_manager_from_outgrowing_it() {
    let (app, admin, manager, id) = world().await;
    let path = format!("/admin/isolation/accounts/{id}");
    // The manager owns site 1 at 512 MB; the budget leaves no room for more.
    let business = profile_named(&app, "Business").await.id.to_string();
    let fields = [
        ("profile_id", business.as_str()),
        ("budget_memory_mb", "600"),
        ("budget_disk_gb", ""),
    ];
    let reply = app.submit(&path, &admin, &fields).await;
    assert_eq!(
        reply.header("location"),
        "/admin/isolation?done=1",
        "{}",
        reply.body
    );

    // They add a site: it takes their profile whatever they send.
    let performance = profile_named(&app, "Performance").await.id.to_string();
    let reply = app
        .submit(
            "/sites",
            &manager,
            &[
                ("domain", "third.example.com"),
                ("framework", "generic"),
                ("php_version", "8.3"),
                ("profile_id", &performance),
                ("memory_limit_mb", "65536"),
            ],
        )
        .await;
    assert_eq!(
        reply.header("location"),
        "/sites?error=limit",
        "{}",
        reply.body
    );
    let all = acpalius_core::db::panel::list_sites(&app.pool)
        .await
        .unwrap();
    assert!(all.iter().all(|s| s.domain.as_str() != "third.example.com"));

    // With room, the site is theirs, in their profile, not the one they asked for.
    let fields = [
        ("profile_id", business.as_str()),
        ("budget_memory_mb", "100000"),
        ("budget_disk_gb", ""),
    ];
    app.submit(&path, &admin, &fields).await;
    let reply = app
        .submit(
            "/sites",
            &manager,
            &[
                ("domain", "third.example.com"),
                ("framework", "generic"),
                ("php_version", "8.3"),
                ("profile_id", &performance),
            ],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let made = acpalius_core::db::panel::list_sites(&app.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.domain.as_str() == "third.example.com")
        .unwrap();
    let business = profile_named(&app, "Business").await;
    assert_eq!(made.limits, business.limits);
}

#[tokio::test]
async fn an_administrator_never_gets_a_budget() {
    let (app, admin, _, _) = world().await;
    let me = accounts::list_users(&app.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|account| account.role == Role::Admin)
        .unwrap();
    let reply = app
        .submit(
            &format!("/admin/isolation/accounts/{}", me.id),
            &admin,
            &[
                ("profile_id", ""),
                ("budget_memory_mb", "64"),
                ("budget_disk_gb", "1"),
            ],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/isolation?done=1");
    let after = store::account(&app.pool, me.id).await.unwrap();
    assert_eq!(after.budget_memory_mb, 0);
    assert_eq!(after.budget_disk_gb, 0);
}

#[tokio::test]
async fn budgets_refuse_nonsense() {
    let (app, admin, _, id) = world().await;
    let path = format!("/admin/isolation/accounts/{id}");
    for (memory, disk) in [
        ("abc", ""),
        ("63", ""),
        ("", "1073741825"),
        ("-5", ""),
        ("", "x"),
    ] {
        let reply = app
            .submit(
                &path,
                &admin,
                &[
                    ("profile_id", ""),
                    ("budget_memory_mb", memory),
                    ("budget_disk_gb", disk),
                ],
            )
            .await;
        assert_eq!(
            reply.header("location"),
            "/admin/isolation?error=invalid",
            "{memory:?} {disk:?}"
        );
    }
    assert_eq!(
        store::account(&app.pool, id).await.unwrap(),
        AccountIsolation::default()
    );
}

#[tokio::test]
async fn the_old_limits_form_and_the_api_keep_what_isolation_set() {
    let (app, admin, _, _) = world().await;
    // Give site 1 its own isolation numbers.
    let fields = form(
        "",
        &[
            ("tasks_max", "200"),
            ("io_read_mbps", "50"),
            ("inodes", "500000"),
            ("php_workers", "12"),
        ],
    );
    let reply = app
        .submit("/admin/isolation/sites/1/limits", &admin, &fields)
        .await;
    assert_eq!(
        reply.header("location"),
        "/admin/isolation?done=1",
        "{}",
        reply.body
    );
    let set = site(&app, 1).await.limits.isolation();
    assert_eq!(set.tasks_max(), 200);

    let reply = app
        .submit(
            "/sites/1/limits",
            &admin,
            &[
                ("memory_limit_mb", "768"),
                ("cpu_quota_pct", "100"),
                ("disk_limit_gb", "10"),
                ("monthly_transfer_gb", "100"),
            ],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let after = site(&app, 1).await.limits;
    assert_eq!(after.memory_limit_mb(), 768);
    assert_eq!(after.isolation(), set);
}

#[tokio::test]
async fn every_new_limit_reaches_the_site_it_was_set_on() {
    let (app, admin, _, _) = world().await;
    let fields = form(
        "",
        &[
            ("tasks_max", "300"),
            ("io_weight", "250"),
            ("io_read_mbps", "40"),
            ("io_write_mbps", "20"),
            ("inodes", "250000"),
            ("php_workers", "9"),
            ("db_connections", "15"),
            ("db_queries_per_hour", "90000"),
        ],
    );
    let reply = app
        .submit("/admin/isolation/sites/2/limits", &admin, &fields)
        .await;
    assert_eq!(
        reply.header("location"),
        "/admin/isolation?done=1",
        "{}",
        reply.body
    );
    let got = site(&app, 2).await.limits;
    let iso = got.isolation();
    assert_eq!(
        (
            iso.tasks_max(),
            iso.io_weight(),
            iso.io_read_mbps(),
            iso.io_write_mbps(),
            iso.inodes(),
            iso.php_workers(),
            iso.db_connections(),
            iso.db_queries_per_hour()
        ),
        (300, 250, 40, 20, 250_000, 9, 15, 90_000)
    );
    // Own limits mean the site no longer follows a profile.
    let page = app.get("/admin/isolation", Some(&admin)).await;
    assert!(page.body.contains("other.example.com"));
    let _: CageLimits = got;
}
