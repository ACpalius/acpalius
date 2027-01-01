//! PHP branches: the list, queuing an installation or removal, switching a
//! branch on or off, and that only the administrator does any of it.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::db::{accounts, audit, php_versions as store};
use acpalius_core::models::{PhpTaskAction, PhpVersion, Role, SiteCountLimit};
use acpalius_core::php_versions::Queued;
use acpalius_core::validation::Username;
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

const PAGE: &str = "/admin/instance/settings/php";
const INSTALL: &str = "/admin/instance/settings/php/version/install";
const REMOVE: &str = "/admin/instance/settings/php/version/remove";
const ACTIVE: &str = "/admin/instance/settings/php/version/active";

async fn setup() -> (App, Login) {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    (app, admin)
}

async fn site_on(app: &App, admin: &Login, version: &str) {
    let fields = [
        ("domain", "mine.example.com"),
        ("framework", "generic"),
        ("php_version", version),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    let reply = app.submit("/sites", admin, &fields).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
}

#[tokio::test]
async fn the_page_lists_every_branch_and_marks_the_old_ones() {
    let (app, admin) = setup().await;
    let page = app.get(PAGE, Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    for version in PhpVersion::ALL {
        assert!(
            page.body.contains(&format!("PHP {}", version.as_str())),
            "PHP {} is not listed",
            version.as_str()
        );
    }
    // An old branch can be installed; a new one that is there cannot.
    assert!(page.body.contains("name=\"version\" value=\"7.4\""));
    assert!(page.body.contains("No security fixes"));
    assert!(page.body.contains(INSTALL));
    assert!(page.body.contains(REMOVE));
}

#[tokio::test]
async fn an_installation_is_queued_noted_and_the_page_keeps_asking() {
    let (app, admin) = setup().await;
    let reply = app.submit(INSTALL, &admin, &[("version", "7.4")]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(reply.header("location"), &format!("{PAGE}?done=1"));
    let tasks = store::recent(&app.pool, 5).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].version, PhpVersion::Php74);
    assert_eq!(tasks[0].action, PhpTaskAction::Install);
    let entries = audit::latest(&app.pool, 5).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == "php.install" && entry.success && entry.detail == "7.4")
    );

    let page = app.get(PAGE, Some(&admin)).await;
    assert!(page.body.contains("hx-trigger=\"every 3s\""));

    // One at a time.
    let again = app.submit(INSTALL, &admin, &[("version", "8.0")]).await;
    assert_eq!(again.header("location"), &format!("{PAGE}?error=php_busy"));
    assert_eq!(store::recent(&app.pool, 5).await.unwrap().len(), 1);
}

#[tokio::test]
async fn only_a_branch_that_is_missing_is_installed_and_only_one_that_is_there_removed() {
    let (app, admin) = setup().await;
    for (uri, version) in [
        (INSTALL, "8.3"),
        (INSTALL, "5.6"),
        (INSTALL, "7.4; rm -rf /"),
        (REMOVE, "7.4"),
        (REMOVE, ""),
    ] {
        let reply = app.submit(uri, &admin, &[("version", version)]).await;
        assert_eq!(
            reply.header("location"),
            &format!("{PAGE}?error=invalid"),
            "{uri} {version:?}"
        );
    }
    assert!(store::recent(&app.pool, 5).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_branch_that_sites_use_stays_on_and_is_not_removed() {
    let (app, admin) = setup().await;
    site_on(&app, &admin, "8.3").await;
    let off = app
        .submit(ACTIVE, &admin, &[("version", "8.3"), ("active", "false")])
        .await;
    assert_eq!(off.header("location"), &format!("{PAGE}?error=php_in_use"));
    let remove = app.submit(REMOVE, &admin, &[("version", "8.3")]).await;
    assert_eq!(
        remove.header("location"),
        &format!("{PAGE}?error=php_in_use")
    );
    assert!(store::inactive(&app.pool).await.unwrap().is_empty());
    assert!(store::recent(&app.pool, 5).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_branch_switched_off_is_not_offered_to_sites_until_it_is_on_again() {
    let (app, admin) = setup().await;
    let before = app.get("/sites", Some(&admin)).await;
    assert!(before.body.contains("<option value=\"8.4\">"));

    let off = app
        .submit(ACTIVE, &admin, &[("version", "8.4"), ("active", "false")])
        .await;
    assert_eq!(off.header("location"), &format!("{PAGE}?done=1"));
    assert_eq!(
        store::inactive(&app.pool).await.unwrap(),
        [PhpVersion::Php84]
    );
    let after = app.get("/sites", Some(&admin)).await;
    assert!(!after.body.contains("<option value=\"8.4\">"));
    assert!(after.body.contains("<option value=\"8.3\">"));
    // Still listed for the administrator, who can switch it on.
    let page = app.get(PAGE, Some(&admin)).await;
    assert!(page.body.contains("PHP 8.4"));

    let on = app
        .submit(ACTIVE, &admin, &[("version", "8.4"), ("active", "true")])
        .await;
    assert_eq!(on.header("location"), &format!("{PAGE}?done=1"));
    assert!(store::inactive(&app.pool).await.unwrap().is_empty());
    let again = app.get("/sites", Some(&admin)).await;
    assert!(again.body.contains("<option value=\"8.4\">"));
    let entries = audit::latest(&app.pool, 5).await.unwrap();
    assert!(entries.iter().any(|entry| entry.action == "php.off"));
    assert!(entries.iter().any(|entry| entry.action == "php.on"));
}

#[tokio::test]
async fn what_the_daemon_found_decides_what_sites_may_use() {
    let (app, admin) = setup().await;
    store::set_installed(&app.pool, &[PhpVersion::Php74, PhpVersion::Php83])
        .await
        .unwrap();
    let sites = app.get("/sites", Some(&admin)).await;
    assert!(sites.body.contains("<option value=\"7.4\">"));
    assert!(sites.body.contains("<option value=\"8.3\">"));
    assert!(!sites.body.contains("<option value=\"8.4\">"));
    // A branch that is not there cannot be switched.
    let reply = app
        .submit(ACTIVE, &admin, &[("version", "8.4"), ("active", "false")])
        .await;
    assert_eq!(reply.header("location"), &format!("{PAGE}?error=invalid"));
    // And the one that is there can be removed.
    let removed = app.submit(REMOVE, &admin, &[("version", "7.4")]).await;
    assert_eq!(removed.header("location"), &format!("{PAGE}?done=1"));
    let tasks = store::recent(&app.pool, 5).await.unwrap();
    assert_eq!(tasks[0].action, PhpTaskAction::Remove);
}

#[tokio::test]
async fn a_task_that_failed_says_why_on_the_page() {
    let (app, admin) = setup().await;
    let Queued::Task(id) = store::queue(&app.pool, PhpVersion::Php71, PhpTaskAction::Install)
        .await
        .unwrap()
    else {
        panic!("not queued");
    };
    store::claim_next(&app.pool).await.unwrap().unwrap();
    store::finish(
        &app.pool,
        id,
        false,
        "E: Unable to locate package php7.1-fpm",
    )
    .await
    .unwrap();
    let page = app.get(PAGE, Some(&admin)).await;
    assert!(page.body.contains("Unable to locate package php7.1-fpm"));
    // Nothing is waiting any more, so the page stops asking.
    assert!(!page.body.contains("hx-trigger=\"every 3s\""));
}

#[tokio::test]
async fn a_site_manager_cannot_touch_php_branches() {
    let (app, admin) = setup().await;
    site_on(&app, &admin, "8.3").await;
    let hash = auth::hash_password(PASSWORD).unwrap();
    accounts::create_account(
        &app.pool,
        &Username::parse("helper").unwrap(),
        &hash,
        Role::SiteManager,
        &[acpalius_core::validation::SiteId::new(1).unwrap()],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
    let reply = app.attempt("helper", PASSWORD, "").await;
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
    let manager = Login { csrf, ..login };
    for (uri, fields) in [
        (INSTALL, vec![("version", "7.4")]),
        (REMOVE, vec![("version", "8.4")]),
        (ACTIVE, vec![("version", "8.4"), ("active", "false")]),
    ] {
        let reply = app.submit(uri, &manager, &fields).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(store::recent(&app.pool, 5).await.unwrap().is_empty());
    assert!(store::inactive(&app.pool).await.unwrap().is_empty());
    assert_eq!(
        app.get(PAGE, Some(&manager)).await.status,
        StatusCode::FORBIDDEN
    );
}
