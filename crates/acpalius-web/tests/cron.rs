//! Scheduled tasks: what a form may ask for, who may ask, and what is kept.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::cron::MAX_JOBS_PER_SITE;
use acpalius_core::db::{self, accounts, audit, cron, panel};
use acpalius_core::models::{Role, SiteCountLimit, SiteStatus};
use acpalius_core::validation::{SiteId, Username};
use acpalius_web::installed::{Installed, PhpSet};
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};

const SERVER: Installed = Installed {
    php: PhpSet::supported(true, true, false),
    mariadb: false,
    postgresql: false,
    redis: false,
    memcached: false,
    varnish: false,
};

fn site(id: i64) -> SiteId {
    SiteId::new(id).unwrap()
}

async fn drain(app: &App) -> Vec<String> {
    let mut kinds = Vec::new();
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, true, "").await.unwrap();
        kinds.push(job.job_type);
    }
    kinds
}

/// Site 1 (generic), site 2 (Laravel), site 3 (Symfony), all set up, and a
/// manager of site 1 only.
async fn setup() -> (App, Login, Login) {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    for (domain, framework) in [
        ("mine.example.com", "generic"),
        ("other.example.com", "laravel"),
        ("third.example.com", "symfony"),
    ] {
        let fields = [
            ("domain", domain),
            ("framework", framework),
            ("php_version", "8.3"),
            ("memory_limit_mb", "256"),
            ("cpu_quota_pct", "100"),
        ];
        let reply = app.submit("/sites", &admin, &fields).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    }
    drain(&app).await;
    for id in 1..=3 {
        panel::set_site_status(&app.pool, site(id), SiteStatus::Active)
            .await
            .unwrap();
    }
    let hash = auth::hash_password(PASSWORD).unwrap();
    accounts::create_account(
        &app.pool,
        &Username::parse("helper").unwrap(),
        &hash,
        Role::SiteManager,
        &[site(1)],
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
    (app, admin, Login { csrf, ..login })
}

fn script_form<'a>(script: &'a str, args: &'a str, preset: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("kind", "php_script"),
        ("script", script),
        ("args", args),
        ("preset", preset),
        ("schedule", ""),
    ]
}

#[tokio::test]
async fn a_php_script_task_is_stored_queued_and_noted() {
    let (app, admin, _) = setup().await;
    let reply = app
        .submit(
            "/sites/1/cron",
            &admin,
            &script_form("cron/run.php", "--fast  x=1", "every_5_minutes"),
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(reply.header("location"), "/sites/1/cron");

    let jobs = cron::list(&app.pool, site(1)).await.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].task.target(), "cron/run.php");
    assert_eq!(jobs[0].task.args_text(), "--fast x=1");
    assert_eq!(jobs[0].schedule.as_str(), "*/5 * * * *");
    assert_eq!(drain(&app).await, ["sync_cron"]);

    let entries = audit::latest(&app.pool, 5).await.unwrap();
    assert!(entries.iter().any(|entry| entry.action == "cron.create"
        && entry.success
        && entry.detail.contains("site 1")
        && entry.detail.contains("cron/run.php")));

    let page = app.get("/sites/1/cron", Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    for part in [
        "php cron/run.php --fast x=1",
        "<code>*/5 * * * *</code>",
        "/sites/1/cron/1/run",
        "/sites/1/cron/1/toggle",
        "/sites/1/cron/1/delete",
    ] {
        assert!(page.body.contains(part), "{part}");
    }
}

#[tokio::test]
async fn a_custom_schedule_is_checked_before_it_is_stored() {
    let (app, admin, _) = setup().await;
    let mut form = script_form("a.php", "", "custom");
    form[4].1 = "30 2 * * 1-5";
    let reply = app.submit("/sites/1/cron", &admin, &form).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(
        cron::list(&app.pool, site(1)).await.unwrap()[0]
            .schedule
            .on_calendar(),
        "Mon,Tue,Wed,Thu,Fri *-*-* 2:30:00"
    );
}

#[tokio::test]
async fn what_is_not_a_plain_task_is_refused_and_nothing_is_kept() {
    let (app, admin, _) = setup().await;
    drain(&app).await;
    let cases: Vec<(Vec<(&str, &str)>, &str)> = vec![
        (script_form("../x.php", "", "hourly"), "script"),
        (script_form("/etc/x.php", "", "hourly"), "script"),
        (script_form("x.sh", "", "hourly"), "script"),
        (script_form("a b.php", "", "hourly"), "script"),
        (script_form("a.php;id", "", "hourly"), "script"),
        (script_form("a.php", "$(id)", "hourly"), "args"),
        (script_form("a.php", "a;b", "hourly"), "args"),
        (script_form("a.php", "`id`", "hourly"), "args"),
        (script_form("a.php", "../../x", "hourly"), "args"),
        (script_form("a.php", "a|b", "hourly"), "args"),
        (script_form("a.php", "a\nb;id", "hourly"), "args"),
        (script_form("a.php", "", "custom"), "empty schedule"),
        (script_form("a.php", "", "nope"), "unknown preset"),
        (
            vec![
                ("kind", "php_script"),
                ("script", "a.php"),
                ("preset", "custom"),
                ("schedule", "* * * *"),
            ],
            "four fields",
        ),
        (
            vec![
                ("kind", "php_script"),
                ("script", "a.php"),
                ("preset", "custom"),
                ("schedule", "0 0 1 * 1"),
            ],
            "day and weekday",
        ),
        (
            vec![
                ("kind", "php_script"),
                ("script", "a.php"),
                ("preset", "custom"),
                ("schedule", "@reboot"),
            ],
            "macro",
        ),
        (
            vec![("kind", "shell"), ("script", "id"), ("preset", "hourly")],
            "free command",
        ),
        (
            vec![("kind", "laravel_schedule"), ("preset", "hourly")],
            "laravel on a generic site",
        ),
        (
            vec![
                ("kind", "symfony_console"),
                ("command", "app:x"),
                ("preset", "hourly"),
            ],
            "symfony on a generic site",
        ),
    ];
    for (form, why) in cases {
        let reply = app.submit("/sites/1/cron", &admin, &form).await;
        assert_eq!(reply.status, StatusCode::OK, "{why}");
        assert!(reply.body.contains("alert-danger"), "{why}");
    }
    assert!(cron::list(&app.pool, site(1)).await.unwrap().is_empty());
    assert!(drain(&app).await.is_empty());
}

#[tokio::test]
async fn a_refused_task_keeps_what_was_typed_and_says_why() {
    let (app, admin, _) = setup().await;
    let reply = app
        .submit(
            "/sites/1/cron",
            &admin,
            &script_form("../x.php", "--a", "hourly"),
        )
        .await;
    assert!(reply.body.contains("value=\"../x.php\""));
    assert!(reply.body.contains("value=\"--a\""));
    assert!(
        reply.body.contains("&#039;..&#039; is not allowed")
            || reply.body.contains("'..' is not allowed")
            || reply.body.contains("..&#39;")
    );
    let entries = audit::latest(&app.pool, 5).await.unwrap();
    assert!(entries.iter().all(|entry| entry.action != "cron.create"));
}

#[tokio::test]
async fn laravel_and_symfony_sites_get_their_own_task_types() {
    let (app, admin, _) = setup().await;
    let reply = app
        .submit(
            "/sites/2/cron",
            &admin,
            &[("kind", "laravel_schedule"), ("preset", "every_minute")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let jobs = cron::list(&app.pool, site(2)).await.unwrap();
    assert_eq!(jobs[0].task.kind(), "laravel_schedule");

    let reply = app
        .submit(
            "/sites/3/cron",
            &admin,
            &[
                ("kind", "symfony_console"),
                ("command", "messenger:consume"),
                ("args", "async --time-limit=3600"),
                ("preset", "hourly"),
            ],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);

    // Commands outside the list, and the wrong kind for the site.
    for (uri, form) in [
        (
            "/sites/3/cron",
            vec![
                ("kind", "symfony_console"),
                ("command", "doctrine:schema:drop"),
                ("preset", "hourly"),
            ],
        ),
        (
            "/sites/3/cron",
            vec![("kind", "laravel_schedule"), ("preset", "hourly")],
        ),
        (
            "/sites/2/cron",
            vec![
                ("kind", "symfony_console"),
                ("command", "app:x"),
                ("preset", "hourly"),
            ],
        ),
    ] {
        let reply = app.submit(uri, &admin, &form).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri} {form:?}");
    }
    let page = app.get("/sites/2/cron", Some(&admin)).await.body;
    assert!(page.contains("php artisan schedule:run"));
    let page = app
        .get("/sites/2/cron?mode=advanced", Some(&admin))
        .await
        .body;
    assert!(
        page.contains("value=\"laravel_schedule\"") && !page.contains("value=\"symfony_console\"")
    );
}

#[tokio::test]
async fn pausing_running_and_deleting_are_queued_and_noted() {
    let (app, admin, _) = setup().await;
    app.submit("/sites/1/cron", &admin, &script_form("a.php", "", "hourly"))
        .await;
    drain(&app).await;

    let reply = app
        .submit("/sites/1/cron/1/toggle", &admin, &[("enabled", "no")])
        .await;
    assert_eq!(reply.header("location"), "/sites/1/cron");
    assert!(!cron::list(&app.pool, site(1)).await.unwrap()[0].enabled);
    assert_eq!(drain(&app).await, ["sync_cron"]);
    let page = app.get("/sites/1/cron", Some(&admin)).await.body;
    assert!(page.contains("Paused") && page.contains("Resume"));

    app.submit("/sites/1/cron/1/toggle", &admin, &[("enabled", "yes")])
        .await;
    assert!(cron::list(&app.pool, site(1)).await.unwrap()[0].enabled);
    drain(&app).await;

    app.submit("/sites/1/cron/1/run", &admin, &[]).await;
    assert!(cron::list(&app.pool, site(1)).await.unwrap()[0].run_requested);
    assert_eq!(drain(&app).await, ["sync_cron"]);
    let page = app.get("/sites/1/cron", Some(&admin)).await.body;
    assert!(page.contains("Start requested"));

    app.submit("/sites/1/cron/1/delete", &admin, &[]).await;
    assert!(cron::list(&app.pool, site(1)).await.unwrap().is_empty());
    assert_eq!(drain(&app).await, ["sync_cron"]);

    let actions: Vec<String> = audit::latest(&app.pool, 20)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action.starts_with("cron."))
        .map(|entry| entry.action)
        .collect();
    for wanted in ["cron.create", "cron.toggle", "cron.run", "cron.delete"] {
        assert!(actions.iter().any(|action| action == wanted), "{wanted}");
    }
    assert_eq!(actions.iter().filter(|a| *a == "cron.toggle").count(), 2);
}

#[tokio::test]
async fn a_task_of_one_site_cannot_be_reached_through_another() {
    let (app, admin, manager) = setup().await;
    app.submit(
        "/sites/2/cron",
        &admin,
        &[("kind", "laravel_schedule"), ("preset", "hourly")],
    )
    .await;
    drain(&app).await;
    let other = cron::list(&app.pool, site(2)).await.unwrap()[0].id;

    for action in ["toggle", "delete", "run"] {
        let uri = format!("/sites/1/cron/{other}/{action}");
        let reply = app.submit(&uri, &manager, &[("enabled", "no")]).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{action}");
        let reply = app.submit(&uri, &admin, &[("enabled", "no")]).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{action} as admin");
    }
    let job = &cron::list(&app.pool, site(2)).await.unwrap()[0];
    assert!(job.enabled && !job.run_requested);
    assert!(drain(&app).await.is_empty());
}

#[tokio::test]
async fn a_manager_runs_tasks_of_their_site_and_no_other() {
    let (app, _admin, manager) = setup().await;
    let own = app.get("/sites/1/cron", Some(&manager)).await;
    assert_eq!(own.status, StatusCode::OK);
    let reply = app
        .submit(
            "/sites/1/cron",
            &manager,
            &script_form("a.php", "", "daily"),
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    for action in ["toggle", "run", "delete"] {
        let reply = app
            .submit(
                &format!("/sites/1/cron/1/{action}"),
                &manager,
                &[("enabled", "no")],
            )
            .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{action}");
    }

    assert_eq!(
        app.get("/sites/2/cron", Some(&manager)).await.status,
        StatusCode::FORBIDDEN
    );
    for uri in [
        "/sites/2/cron",
        "/sites/2/cron/1/toggle",
        "/sites/2/cron/1/run",
        "/sites/2/cron/1/delete",
        "/sites/3/cron",
    ] {
        let reply = app
            .submit(uri, &manager, &script_form("a.php", "", "daily"))
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "POST {uri}");
    }
    assert!(cron::list(&app.pool, site(2)).await.unwrap().is_empty());
    assert!(cron::list(&app.pool, site(3)).await.unwrap().is_empty());
    // Every manager action is in the trail under their own name.
    let entries = audit::latest(&app.pool, 20).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.actor == "helper" && entry.action == "cron.create")
    );
}

#[tokio::test]
async fn nothing_changes_without_the_csrf_token() {
    let (app, admin, _) = setup().await;
    let reply = app
        .post(
            "/sites/1/cron",
            Some(&admin),
            &script_form("a.php", "", "hourly"),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(cron::list(&app.pool, site(1)).await.unwrap().is_empty());
    let reply = app.get("/sites/1/cron", None).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn a_site_has_a_limited_number_of_tasks() {
    let (app, admin, _) = setup().await;
    for _ in 0..MAX_JOBS_PER_SITE {
        let reply = app
            .submit("/sites/1/cron", &admin, &script_form("a.php", "", "hourly"))
            .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
    }
    let reply = app
        .submit("/sites/1/cron", &admin, &script_form("a.php", "", "hourly"))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("at most 20 scheduled tasks"));
    assert_eq!(
        cron::list(&app.pool, site(1)).await.unwrap().len() as i64,
        MAX_JOBS_PER_SITE
    );
    // The form is gone once there is no room.
    let page = app.get("/sites/1/cron", Some(&admin)).await.body;
    assert!(!page.contains("name=\"preset\""));
}

#[tokio::test]
async fn a_site_that_is_not_set_up_takes_no_tasks() {
    let (app, admin, _) = setup().await;
    panel::set_site_status(&app.pool, site(1), SiteStatus::Failed)
        .await
        .unwrap();
    let reply = app
        .submit("/sites/1/cron", &admin, &script_form("a.php", "", "hourly"))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        reply
            .body
            .contains("only be added to a site that is set up")
    );
    assert!(cron::list(&app.pool, site(1)).await.unwrap().is_empty());
    let page = app.get("/sites/1/cron", Some(&admin)).await.body;
    assert!(!page.contains("name=\"preset\""));
}

#[tokio::test]
async fn the_page_reads_in_turkish_too() {
    let (app, admin, _) = setup().await;
    let reply = app
        .send(
            axum::http::Request::get("/sites/1/cron")
                .header(axum::http::header::COOKIE, &admin.cookie)
                .header(axum::http::header::ACCEPT_LANGUAGE, "tr")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await;
    assert!(
        reply.body.contains("Henüz zamanlanmış görev yok."),
        "{}",
        reply.status
    );
}

#[tokio::test]
async fn pasted_commands_become_tasks_all_or_none() {
    let (app, admin, _) = setup().await;
    let lines = "/usr/bin/php8.4 /home/shopuser/htdocs/www.mine.example.com/cp-core/bin/console cp:cron:run --env=prod >/dev/null 2>&1\n\
        */5 * * * * curl -fsS -X POST -H 'Authorization: Bearer s3cr3t' 'https://www.mine.example.com/cron/execute' > /dev/null 2>&1";
    let form = [("kind", "auto"), ("line", lines), ("preset", "hourly")];
    let reply = app.submit("/sites/1/cron", &admin, &form).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let jobs = cron::list(&app.pool, site(1)).await.unwrap();
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].task.target(), "cp-core/bin/console");
    assert_eq!(jobs[0].schedule.as_str(), "0 * * * *");
    assert_eq!(jobs[1].task.kind(), "http");
    assert_eq!(jobs[1].schedule.as_str(), "*/5 * * * *");

    // The key is neither shown again nor written to the audit log.
    let page = app.get("/sites/1/cron", Some(&admin)).await.body;
    assert!(page.contains("POST https://www.mine.example.com/cron/execute"));
    assert!(!page.contains("s3cr3t"));
    let entries = audit::latest(&app.pool, 5).await.unwrap();
    assert!(entries.iter().all(|entry| !entry.detail.contains("s3cr3t")));

    // One bad line refuses the whole paste.
    let form = [
        ("kind", "auto"),
        ("line", "a.php\nrm -rf /"),
        ("preset", "hourly"),
    ];
    let reply = app.submit("/sites/1/cron", &admin, &form).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("alert-danger"));
    // The bad line is named, counted as it stands in the box.
    assert!(reply.body.contains("Line 2: "));
    assert_eq!(cron::list(&app.pool, site(1)).await.unwrap().len(), 2);
}
