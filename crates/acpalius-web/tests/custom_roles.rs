//! Roles the administrator makes: what they add to a site manager, that
//! several add up, and what no role can reach.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::db::{self, accounts, audit, roles};
use acpalius_core::models::{Permissions, Role, SiteCountLimit};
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

/// Two sites, an administrator, and `helper`, a manager of the first only.
async fn panel() -> (App, Login, Login, i64) {
    let app = App::with_installed(SERVER).await;
    let user = accounts::find_user(&app.pool, "admin")
        .await
        .unwrap()
        .unwrap();
    accounts::disable_totp(&app.pool, user.id).await.unwrap();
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
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, true, "").await.unwrap();
    }
    let hash = auth::hash_password(PASSWORD).unwrap();
    let id = accounts::create_account(
        &app.pool,
        &Username::parse("helper").unwrap(),
        &hash,
        Role::SiteManager,
        &[SiteId::new(1).unwrap()],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
    let helper = helper_login(&app).await;
    (app, admin, helper, id)
}

async fn helper_login(app: &App) -> Login {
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

async fn make_role(app: &App, admin: &Login, name: &str, ticked: &[(&str, &str)]) -> String {
    let mut fields = vec![("name", name), ("password", PASSWORD), ("code", "")];
    fields.extend_from_slice(ticked);
    let reply = app.submit("/admin/roles", admin, &fields).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    reply.header("location").to_owned()
}

async fn status(app: &App, login: &Login, uri: &str) -> StatusCode {
    app.get(uri, Some(login)).await.status
}

/// Saves a role with the given members and ticks.
async fn save_role(app: &App, admin: &Login, id: i64, name: &str, ticked: &[(&str, &str)]) {
    let mut fields = vec![("name", name), ("password", PASSWORD), ("code", "")];
    fields.extend_from_slice(ticked);
    let reply = app
        .submit(&format!("/admin/roles/{id}"), admin, &fields)
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(reply.header("location"), "/admin/roles?done=1");
}

async fn add_database(app: &App, login: &Login, site: u32) -> StatusCode {
    app.submit(
        &format!("/sites/{site}/databases"),
        login,
        &[("engine", "mariadb"), ("name", "shop")],
    )
    .await
    .status
}

#[tokio::test]
async fn without_a_role_a_manager_sees_only_their_own_site() {
    let (app, _, helper, _) = panel().await;
    let list = app.get("/sites", Some(&helper)).await.body;
    assert!(list.contains("mine.example.com") && !list.contains("other.example.com"));
    assert_eq!(
        status(&app, &helper, "/sites/2").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn a_viewing_role_reads_every_site_and_changes_none() {
    let (app, admin, helper, id) = panel().await;
    assert_eq!(
        make_role(&app, &admin, "Staff", &[("sites_view", "on")]).await,
        "/admin/roles?done=1"
    );
    let role = roles::list(&app.pool).await.unwrap()[0].id;
    save_role(
        &app,
        &admin,
        role,
        "Staff",
        &[("sites_view", "on"), (&format!("user_{id}"), "on")],
    )
    .await;

    let list = app.get("/sites", Some(&helper)).await.body;
    assert!(list.contains("mine.example.com") && list.contains("other.example.com"));
    for uri in [
        "/sites/2",
        "/sites/2/databases",
        "/sites/2/cron",
        "/sites/2/settings",
        "/sites/1/databases",
    ] {
        assert_eq!(status(&app, &helper, uri).await, StatusCode::OK, "{uri}");
    }
    // What can hold a secret stays closed, though the site is readable.
    for uri in [
        "/sites/2/files",
        "/sites/2/fs/list",
        "/sites/2/fs/text?path=htdocs",
        "/sites/2/logs",
        "/sites/2/ssh",
        "/sites/2/vhost",
    ] {
        assert_eq!(
            status(&app, &helper, uri).await,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
    }
    // What it may only read offers no controls; its own site does.
    let other = app.get("/sites/2/databases", Some(&helper)).await.body;
    let own = app.get("/sites/1/databases", Some(&helper)).await.body;
    assert!(other.contains("acp-readonly") && !own.contains("acp-readonly"));
    // Reading is all it does: a change is refused on another site...
    assert_eq!(add_database(&app, &helper, 2).await, StatusCode::FORBIDDEN);
    // ...while their own site stays theirs.
    assert_eq!(add_database(&app, &helper, 1).await, StatusCode::OK);
    // And the server's pages stay with administrators.
    for uri in ["/admin/roles", "/admin/users", "/admin/instance", "/admin"] {
        assert_eq!(
            status(&app, &helper, uri).await,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn an_editing_role_changes_every_site() {
    let (app, admin, helper, id) = panel().await;
    make_role(&app, &admin, "Operator", &[("sites_edit", "on")]).await;
    let role = roles::list(&app.pool).await.unwrap()[0].id;
    assert_eq!(add_database(&app, &helper, 2).await, StatusCode::FORBIDDEN);
    save_role(
        &app,
        &admin,
        role,
        "Operator",
        &[("sites_edit", "on"), (&format!("user_{id}"), "on")],
    )
    .await;
    assert_eq!(add_database(&app, &helper, 2).await, StatusCode::OK);
    assert_eq!(
        status(&app, &helper, "/sites/2/files").await,
        StatusCode::OK
    );
    // Still not the server.
    assert_eq!(
        status(&app, &helper, "/admin/users").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn several_roles_add_up_and_losing_one_takes_its_permissions() {
    let (app, admin, helper, id) = panel().await;
    make_role(&app, &admin, "Viewer", &[("sites_view", "on")]).await;
    make_role(&app, &admin, "Editor", &[("sites_edit", "on")]).await;
    let all = roles::list(&app.pool).await.unwrap();
    let (editor, viewer) = (all[0].id, all[1].id);
    let member = format!("user_{id}");
    save_role(
        &app,
        &admin,
        viewer,
        "Viewer",
        &[("sites_view", "on"), (&member, "on")],
    )
    .await;
    save_role(
        &app,
        &admin,
        editor,
        "Editor",
        &[("sites_edit", "on"), (&member, "on")],
    )
    .await;
    assert_eq!(
        roles::permissions_of(&app.pool, id).await.unwrap(),
        Permissions::ALL
    );
    assert_eq!(add_database(&app, &helper, 2).await, StatusCode::OK);

    // Taking the editor role away leaves reading.
    save_role(&app, &admin, editor, "Editor", &[("sites_edit", "on")]).await;
    assert_eq!(
        status(&app, &helper, "/sites/2/databases").await,
        StatusCode::OK
    );
    let again = app
        .submit(
            "/sites/2/databases",
            &helper,
            &[("engine", "mariadb"), ("name", "more")],
        )
        .await;
    assert_eq!(again.status, StatusCode::FORBIDDEN);

    // Deleting the last role takes the rest.
    let reply = app
        .submit(
            &format!("/admin/roles/{viewer}/delete"),
            &admin,
            &[("password", PASSWORD), ("code", "")],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/roles?done=1");
    assert_eq!(
        status(&app, &helper, "/sites/2").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn a_role_needs_the_administrators_password_and_is_audited() {
    let (app, admin, _, _) = panel().await;
    let reply = app
        .submit(
            "/admin/roles",
            &admin,
            &[
                ("name", "Staff"),
                ("password", "not my password"),
                ("code", ""),
                ("sites_view", "on"),
            ],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/roles?error=password");
    assert!(roles::list(&app.pool).await.unwrap().is_empty());

    assert_eq!(
        make_role(&app, &admin, "Staff", &[("sites_view", "on")]).await,
        "/admin/roles?done=1"
    );
    // The same name, in another case, is the same role.
    assert_eq!(
        make_role(&app, &admin, "staff", &[]).await,
        "/admin/roles?error=exists"
    );
    assert_eq!(
        make_role(&app, &admin, "   ", &[]).await,
        "/admin/roles?error=invalid"
    );
    let entries = audit::latest(&app.pool, 20).await.unwrap();
    assert!(entries.iter().any(|entry| entry.action == "role.create"));
    let page = app.get("/admin/roles", Some(&admin)).await.body;
    assert!(page.contains("Staff") && page.contains("action=\"/admin/roles\""));
}

#[tokio::test]
async fn an_administrator_cannot_be_given_a_role() {
    let (app, admin, _, _) = panel().await;
    make_role(&app, &admin, "Staff", &[("sites_view", "on")]).await;
    let role = roles::list(&app.pool).await.unwrap()[0].id;
    let boss = accounts::find_user(&app.pool, "admin")
        .await
        .unwrap()
        .unwrap();
    save_role(
        &app,
        &admin,
        role,
        "Staff",
        &[(&format!("user_{}", boss.id), "on")],
    )
    .await;
    assert!(roles::list(&app.pool).await.unwrap()[0].members.is_empty());
}
