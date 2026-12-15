//! The first-run page: open while the panel has no account, gone after.

mod common;

use acpalius_core::db::accounts;
use axum::http::StatusCode;
use common::App;

const NEW_PASSWORD: &str = "a long first password";

async fn setup(app: &App, username: &str, password: &str, again: &str) -> common::Reply {
    app.post(
        "/setup",
        None,
        &[
            ("username", username),
            ("password", password),
            ("again", again),
        ],
    )
    .await
}

#[tokio::test]
async fn a_panel_without_accounts_sends_the_login_page_to_the_setup_page() {
    let app = App::without_accounts().await;
    let login = app.get("/login", None).await;
    assert_eq!(login.status, StatusCode::SEE_OTHER);
    assert_eq!(login.header("location"), "/setup");
    let page = app.get("/setup", None).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("action=\"/setup\""));
    assert!(page.body.contains("name=\"again\""));
}

#[tokio::test]
async fn the_first_administrator_is_made_and_signed_in() {
    let app = App::without_accounts().await;
    let reply = setup(&app, "owner", NEW_PASSWORD, NEW_PASSWORD).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.header("location"), "/");
    let cookie = reply.header("set-cookie").split(';').next().unwrap();
    assert!(cookie.starts_with("acp_session="), "{cookie}");

    let users = accounts::list_users(&app.pool).await.unwrap();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].username.as_str(), "owner");
    assert_eq!(users[0].role, acpalius_core::models::Role::Admin);
    assert!(!users[0].two_factor, "two-factor is the owner's choice");

    // The new account signs in the ordinary way, with the chosen password.
    let again = app.attempt("owner", NEW_PASSWORD, "").await;
    assert_eq!(again.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn once_an_account_exists_the_page_is_closed() {
    let app = App::without_accounts().await;
    setup(&app, "owner", NEW_PASSWORD, NEW_PASSWORD).await;
    for reply in [
        app.get("/setup", None).await,
        setup(&app, "intruder", NEW_PASSWORD, NEW_PASSWORD).await,
    ] {
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.header("location"), "/login");
    }
    let users = accounts::list_users(&app.pool).await.unwrap();
    assert_eq!(users.len(), 1, "no second account through the setup page");

    // A panel that always had an administrator never opens it.
    let old = App::new().await;
    let page = old.get("/setup", None).await;
    assert_eq!(page.header("location"), "/login");
    assert_eq!(old.get("/login", None).await.status, StatusCode::OK);
}

#[tokio::test]
async fn two_people_racing_for_the_first_account_get_one_winner() {
    let app = App::without_accounts().await;
    let (a, b) = tokio::join!(
        setup(&app, "first", NEW_PASSWORD, NEW_PASSWORD),
        setup(&app, "second", NEW_PASSWORD, NEW_PASSWORD),
    );
    let signed_in = [&a, &b]
        .iter()
        .filter(|reply| reply.header("location") == "/")
        .count();
    assert_eq!(signed_in, 1);
    assert_eq!(accounts::list_users(&app.pool).await.unwrap().len(), 1);
}

#[tokio::test]
async fn bad_input_makes_no_account_and_keeps_the_name_typed() {
    let app = App::without_accounts().await;
    for (name, password, again) in [
        ("Owner", NEW_PASSWORD, NEW_PASSWORD),
        ("ab", NEW_PASSWORD, NEW_PASSWORD),
        ("owner", NEW_PASSWORD, "something else entirely"),
        ("owner", "short", "short"),
    ] {
        let reply = setup(&app, name, password, again).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
        assert!(reply.body.contains("alert-danger"), "{name}");
    }
    let reply = setup(&app, "owner", "short", "short").await;
    assert!(reply.body.contains("value=\"owner\""));
    assert!(accounts::list_users(&app.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn guessing_at_the_setup_page_is_rate_limited() {
    let app = App::without_accounts().await;
    let mut last = StatusCode::OK;
    for _ in 0..30 {
        last = setup(&app, "Bad Name", "x", "y").await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}
