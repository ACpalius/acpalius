//! The REST API used by billing systems.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use std::net::IpAddr;

use acpalius_core::auth;
use acpalius_core::db::{self, accounts};
use acpalius_core::models::ApiScope;
use acpalius_core::validation::Label;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::{App, Reply};
use serde_json::{Value, json};

async fn key(app: &App, scope: ApiScope, ips: &[&str]) -> String {
    let token = format!("acp_{}", auth::random_token().unwrap());
    let ips: Vec<IpAddr> = ips.iter().map(|ip| ip.parse().unwrap()).collect();
    let name = Label::parse(&token[..12]).unwrap();
    accounts::create_api_key(&app.pool, &name, &auth::token_digest(&token), scope, &ips)
        .await
        .unwrap();
    token
}

async fn call(app: &App, method: Method, uri: &str, token: &str, body: Option<Value>) -> Reply {
    let mut request = Request::builder().method(method).uri(uri);
    if !token.is_empty() {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = match body {
        Some(value) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    app.send(request.body(body).unwrap()).await
}

fn value(reply: &Reply) -> Value {
    serde_json::from_str(&reply.body).unwrap()
}

fn new_site() -> Value {
    json!({
        "domain": "example.com", "framework": "generic", "php_version": "8.3",
        "memory_limit_mb": 256, "cpu_quota_pct": 50
    })
}

#[tokio::test]
async fn a_billing_system_suspends_resumes_and_changes_limits() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Write, &[]).await;
    let made = call(
        &app,
        Method::POST,
        "/api/v1/sites",
        &token,
        Some(new_site()),
    )
    .await;
    let id = value(&made)["site_id"].as_i64().unwrap();
    let suspend = format!("/api/v1/sites/{id}/suspend");
    let early = call(&app, Method::POST, &suspend, &token, None).await;
    assert_eq!(early.status, StatusCode::CONFLICT);

    let site = acpalius_core::validation::SiteId::new(id).unwrap();
    let active = acpalius_core::models::SiteStatus::Active;
    db::panel::set_site_status(&app.pool, site, active)
        .await
        .unwrap();
    let one = format!("/api/v1/sites/{id}");
    for (path, status) in [("suspend", "suspended"), ("resume", "active")] {
        let path = format!("{one}/{path}");
        let reply = call(&app, Method::POST, &path, &token, None).await;
        assert_eq!(reply.status, StatusCode::ACCEPTED);
        let now = call(&app, Method::GET, &one, &token, None).await;
        assert_eq!(value(&now)["status"], status);
    }

    let limits = json!({
        "memory_limit_mb": 1024, "cpu_quota_pct": 100,
        "disk_limit_gb": 20, "monthly_transfer_gb": 200
    });
    let path = format!("{one}/limits");
    let reply = call(&app, Method::PUT, &path, &token, Some(limits)).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    let now = call(&app, Method::GET, &one, &token, None).await;
    assert_eq!(value(&now)["memory_limit_mb"], 1024);
}

#[tokio::test]
async fn metrics_are_prometheus_text_behind_a_key() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Read, &[]).await;
    let closed = call(&app, Method::GET, "/api/v1/metrics", "", None).await;
    assert_eq!(closed.status, StatusCode::UNAUTHORIZED);
    let reply = call(&app, Method::GET, "/api/v1/metrics", &token, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    // No daemon runs in this test, and the answer says so.
    assert!(reply.body.contains("acpalius_daemon_up 0"));
    assert!(reply.body.contains("acpalius_sites{status=\"active\"} 0"));
}

#[tokio::test]
async fn the_api_description_lists_exactly_the_routes() {
    let source = include_str!("../src/api.rs");
    let routes: std::collections::BTreeSet<&str> = source
        .split(".route(")
        .skip(1)
        .filter_map(|rest| rest.split('"').nth(1))
        .collect();
    let document: Value = serde_json::from_str(include_str!("../src/openapi.json")).unwrap();
    let described: std::collections::BTreeSet<&str> = document["paths"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(routes, described);
}

#[tokio::test]
async fn requests_without_a_valid_key_are_refused() {
    let app = App::new().await;
    for token in ["", "acp_wrong"] {
        let reply = call(&app, Method::GET, "/api/v1/sites", token, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert_eq!(value(&reply)["error"], "unauthorized");
    }
    // A panel session does not open the API.
    let login = app.login().await;
    assert_eq!(
        app.get("/api/v1/sites", Some(&login)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn read_keys_cannot_change_anything() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Read, &[]).await;
    assert_eq!(
        call(&app, Method::GET, "/api/v1/sites", &token, None)
            .await
            .status,
        StatusCode::OK
    );
    let reply = call(
        &app,
        Method::POST,
        "/api/v1/sites",
        &token,
        Some(new_site()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(db::claim_next_job(&app.pool).await.unwrap().is_none());
}

#[tokio::test]
async fn keys_bound_to_addresses_work_only_from_them() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Read, &["10.0.0.5"]).await;
    let reply = call(&app, Method::GET, "/api/v1/sites", &token, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let request = Request::get("/api/v1/sites")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.send_from("10.0.0.5:5000", request).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_site_can_be_managed_end_to_end() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Write, &[]).await;

    let created = call(
        &app,
        Method::POST,
        "/api/v1/sites",
        &token,
        Some(new_site()),
    )
    .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let (id, job) = (
        value(&created)["site_id"].clone(),
        value(&created)["job_id"].clone(),
    );

    let job = call(
        &app,
        Method::GET,
        &format!("/api/v1/jobs/{job}"),
        &token,
        None,
    )
    .await;
    assert_eq!(value(&job)["status"], "pending");
    assert_eq!(value(&job)["job_type"], "provision_site");

    let site = call(
        &app,
        Method::GET,
        &format!("/api/v1/sites/{id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(value(&site)["domain"], "example.com");
    assert_eq!(value(&site)["status"], "pending");
    assert_eq!(value(&site)["disk_limit_gb"], 10);
    assert_eq!(value(&site)["monthly_transfer_gb"], 100);

    let keys = format!("/api/v1/sites/{id}/ssh-keys");
    let public = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAQtLgrE26OJTz5p6hC/Ysl9wfyWuNOA+ti4leqDfu5v";
    let added = call(
        &app,
        Method::POST,
        &keys,
        &token,
        Some(json!({"name": "ci", "public_key": public})),
    )
    .await;
    assert_eq!(added.status, StatusCode::ACCEPTED, "{}", added.body);
    let listed = call(&app, Method::GET, &keys, &token, None).await;
    assert_eq!(value(&listed)[0]["public_key"], public);
    let key_id = value(&added)["key_id"].clone();
    let removed = call(
        &app,
        Method::DELETE,
        &format!("{keys}/{key_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(removed.status, StatusCode::ACCEPTED);

    let deleted = call(
        &app,
        Method::DELETE,
        &format!("/api/v1/sites/{id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn api_site_creation_accepts_resource_limits() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Write, &[]).await;
    let mut body = new_site();
    body["disk_limit_gb"] = json!(30);
    body["monthly_transfer_gb"] = json!(400);
    let created = call(&app, Method::POST, "/api/v1/sites", &token, Some(body)).await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let id = value(&created)["site_id"].as_i64().unwrap();

    let site = call(
        &app,
        Method::GET,
        &format!("/api/v1/sites/{id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(value(&site)["disk_limit_gb"], 30);
    assert_eq!(value(&site)["monthly_transfer_gb"], 400);
}

#[tokio::test]
async fn errors_are_typed_json() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Write, &[]).await;
    call(
        &app,
        Method::POST,
        "/api/v1/sites",
        &token,
        Some(new_site()),
    )
    .await;

    let duplicate = call(
        &app,
        Method::POST,
        "/api/v1/sites",
        &token,
        Some(new_site()),
    )
    .await;
    assert_eq!(
        (duplicate.status, value(&duplicate)["error"].clone()),
        (StatusCode::CONFLICT, json!("conflict"))
    );

    let mut hostile = new_site();
    hostile["domain"] = json!("a.com; root /;");
    let mut extra = new_site();
    extra["command"] = json!("id");
    for body in [hostile, extra, json!({})] {
        let reply = call(&app, Method::POST, "/api/v1/sites", &token, Some(body)).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(value(&reply)["error"], "invalid");
    }
    for uri in [
        "/api/v1/sites/99",
        "/api/v1/jobs/99",
        "/api/v1/sites/99/ssh-keys",
    ] {
        let reply = call(&app, Method::GET, uri, &token, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn guessing_keys_is_rate_limited() {
    let app = App::new().await;
    let token = key(&app, ApiScope::Read, &[]).await;
    for _ in 0..10 {
        call(&app, Method::GET, "/api/v1/sites", "acp_guess", None).await;
    }
    let reply = call(&app, Method::GET, "/api/v1/sites", &token, None).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn billing_systems_manage_databases_and_redis() {
    let app = App::with_installed(acpalius_web::installed::Installed {
        mariadb: true,
        redis: true,
        ..acpalius_web::installed::Installed::default()
    })
    .await;
    let token = key(&app, ApiScope::Write, &[]).await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/sites",
        &token,
        Some(new_site()),
    )
    .await;
    assert_eq!(created.status, StatusCode::ACCEPTED);

    let body = json!({"engine": "mariadb", "name": "shop"});
    let reply = call(
        &app,
        Method::POST,
        "/api/v1/sites/1/databases",
        &token,
        Some(body),
    )
    .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let database = value(&reply);
    assert_eq!(database["database"], "s1_shop");
    assert_eq!(database["host"], "localhost");
    assert_eq!(database["password"].as_str().unwrap().len(), 32);

    let list = value(&call(&app, Method::GET, "/api/v1/sites/1/databases", &token, None).await);
    assert_eq!(list[0]["database"], "s1_shop");
    assert!(list[0].get("password").is_none() && list[0].get("password_hash").is_none());

    let body = json!({"engine": "postgresql", "name": "shop"});
    let reply = call(
        &app,
        Method::POST,
        "/api/v1/sites/1/databases",
        &token,
        Some(body),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    let uri = format!("/api/v1/sites/1/databases/{}", database["database_id"]);
    let reply = call(&app, Method::DELETE, &uri, &token, None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);

    let body = json!({"enabled": true, "memory_mb": 32});
    let reply = call(
        &app,
        Method::PUT,
        "/api/v1/sites/1/redis",
        &token,
        Some(body),
    )
    .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let redis = value(&call(&app, Method::GET, "/api/v1/sites/1/redis", &token, None).await);
    assert_eq!(redis["enabled"], true);
    assert_eq!(redis["memory_mb"], 32);
    assert_eq!(redis["socket"], "/run/acpalius-redis/example/redis.sock");
}
