//! Databases and Redis, from the panel and the API.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::db::{self, services};
use acpalius_core::models::{DatabaseStatus, DbEngine};
use acpalius_core::validation::SiteId;
use acpalius_web::installed::Installed;
use axum::http::StatusCode;
use common::{App, Login};

const ALL: Installed = Installed {
    php83: true,
    php84: true,
    php85: false,
    mariadb: true,
    postgresql: true,
    redis: true,
};

async fn with_site(installed: Installed) -> (App, Login, SiteId) {
    let app = App::with_installed(installed).await;
    let login = app.login().await;
    let fields = [
        ("domain", "example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    let reply = app.submit("/sites", &login, &fields).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let id = SiteId::new(1).unwrap();
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, true, "").await.unwrap();
    }
    (app, login, id)
}

fn shown_password(page: &str) -> String {
    page.split("data-password=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn a_database_password_is_shown_once_and_only_its_hash_is_kept() {
    let (app, login, id) = with_site(ALL).await;
    let reply = app
        .submit(
            "/sites/1/databases",
            &login,
            &[("engine", "mariadb"), ("name", "shop")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let password = shown_password(&reply.body);
    assert_eq!(password.len(), 32);
    for detail in ["s1_shop", "localhost"] {
        assert!(reply.body.contains(detail), "{detail}");
    }

    let database = &services::list_databases(&app.pool, id).await.unwrap()[0];
    assert_eq!(database.engine(), DbEngine::Mariadb);
    assert!(database.verifier.as_str().starts_with('*'));
    assert!(!database.verifier.as_str().contains(&password));
    let page = app.get("/sites/1/databases", Some(&login)).await.body;
    assert!(page.contains("s1_shop") && !page.contains(&password));
}

#[tokio::test]
async fn bad_duplicate_and_unavailable_databases_are_refused() {
    let only_maria = Installed {
        mariadb: true,
        ..Installed::default()
    };
    let (app, login, id) = with_site(only_maria).await;
    let create = |engine: &'static str, name: &'static str| {
        let (app, login) = (&app, &login);
        async move {
            app.submit(
                "/sites/1/databases",
                login,
                &[("engine", engine), ("name", name)],
            )
            .await
        }
    };
    assert_eq!(create("mariadb", "ok").await.status, StatusCode::OK);
    for (engine, name, code) in [
        ("mariadb", "ok", "exists"),
        ("mariadb", "no-dash", "invalid"),
        ("postgresql", "fine", "not_installed"),
        ("sqlite", "fine", "invalid"),
    ] {
        assert_eq!(
            create(engine, name).await.header("location"),
            format!("/sites/1/databases?error={code}"),
            "{engine} {name}"
        );
    }
    assert_eq!(
        services::list_databases(&app.pool, id).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn a_database_is_removed_only_when_its_name_is_typed() {
    let (app, login, id) = with_site(ALL).await;
    app.submit(
        "/sites/1/databases",
        &login,
        &[("engine", "postgresql"), ("name", "shop")],
    )
    .await;
    let database = services::list_databases(&app.pool, id).await.unwrap()[0].id;
    let uri = format!("/sites/1/databases/{database}/delete");

    let reply = app.submit(&uri, &login, &[("confirm", "s1_sho")]).await;
    assert_eq!(
        reply.header("location"),
        "/sites/1/databases?error=confirm_name"
    );

    let reply = app.submit(&uri, &login, &[("confirm", "s1_shop")]).await;
    assert_eq!(reply.header("location"), "/sites/1/databases");
    assert_eq!(
        services::list_databases(&app.pool, id).await.unwrap()[0].status,
        DatabaseStatus::Deleting
    );
}

#[tokio::test]
async fn a_new_password_replaces_the_hash() {
    let (app, login, id) = with_site(ALL).await;
    app.submit(
        "/sites/1/databases",
        &login,
        &[("engine", "postgresql"), ("name", "shop")],
    )
    .await;
    let before = services::list_databases(&app.pool, id).await.unwrap()[0].clone();

    let reply = app
        .submit(
            &format!("/sites/1/databases/{}/password", before.id),
            &login,
            &[],
        )
        .await;
    assert_eq!(shown_password(&reply.body).len(), 32);
    let after = &services::list_databases(&app.pool, id).await.unwrap()[0];
    assert_ne!(after.verifier, before.verifier);
}

#[tokio::test]
async fn redis_is_turned_on_with_a_memory_limit() {
    let (app, login, id) = with_site(ALL).await;
    let reply = app
        .submit(
            "/sites/1/cache",
            &login,
            &[("enabled", "yes"), ("memory_mb", "128")],
        )
        .await;
    assert_eq!(reply.header("location"), "/sites/1/cache");
    assert!(db::get_site(&app.pool, id).await.unwrap().redis_enabled);
    assert_eq!(
        services::redis_memory_mb(&app.pool, id)
            .await
            .unwrap()
            .get(),
        128
    );
    let page = app.get("/sites/1/cache", Some(&login)).await.body;
    assert!(page.contains("/run/acpalius-redis/site_1/redis.sock"));

    let reply = app
        .submit(
            "/sites/1/cache",
            &login,
            &[("enabled", "yes"), ("memory_mb", "8")],
        )
        .await;
    assert_eq!(reply.header("location"), "/sites/1/cache?error=invalid");

    app.submit("/sites/1/cache", &login, &[("memory_mb", "128")])
        .await;
    assert!(!db::get_site(&app.pool, id).await.unwrap().redis_enabled);
}

#[tokio::test]
async fn the_panel_shows_only_what_the_server_has() {
    let (app, login, _) = with_site(Installed::default()).await;
    // The tabs are always there; without the server they offer nothing.
    let page = app.get("/sites/1/databases", Some(&login)).await.body;
    assert!(!page.contains("name=\"engine\""));
    let page = app.get("/sites/1/cache", Some(&login)).await.body;
    assert!(!page.contains("action=\"/sites/1/cache\""));
    let menu = app.get("/admin/users", Some(&login)).await.body;
    assert!(!menu.contains("href=\"/admin/databases\""));
    let reply = app
        .submit(
            "/sites/1/cache",
            &login,
            &[("enabled", "yes"), ("memory_mb", "64")],
        )
        .await;
    assert_eq!(
        reply.header("location"),
        "/sites/1/cache?error=not_installed"
    );

    let (app, login, _) = with_site(ALL).await;
    app.submit(
        "/sites/1/databases",
        &login,
        &[("engine", "mariadb"), ("name", "shop")],
    )
    .await;
    let page = app.get("/sites/1/databases", Some(&login)).await.body;
    assert!(page.contains("name=\"engine\""));
    let all = app.get("/admin/databases", Some(&login)).await.body;
    assert!(all.contains("s1_shop") && all.contains("example.com"));
}
