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
