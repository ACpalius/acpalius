//! The top menu, the area of one site and the Admin Area.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::db::{self, accounts, config, panel};
use acpalius_core::validation::SiteId;
use acpalius_web::installed::{Installed, PhpSet};
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{App, HOST, Login, PASSWORD, now};

const SERVER: Installed = Installed {
    php: PhpSet::supported(true, true, false),
    mariadb: false,
    postgresql: false,
    redis: true,
    memcached: true,
    varnish: false,
};

async fn finish_jobs(app: &App) {
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, true, "").await.unwrap();
    }
}

async fn with_site() -> (App, Login, SiteId) {
    let app = App::with_installed(SERVER).await;
    let login = app.login().await;
    let fields = [
        ("domain", "example.com"),
        ("framework", "laravel"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    let reply = app.submit("/sites", &login, &fields).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    finish_jobs(&app).await;
    (app, login, SiteId::new(1).unwrap())
}

async fn next_job(app: &App) -> Option<String> {
    db::claim_next_job(&app.pool)
        .await
        .unwrap()
        .map(|job| job.job_type)
}

#[tokio::test]
async fn the_top_menu_reaches_every_area() {
    let (app, login, _) = with_site().await;
    let page = app.get("/", Some(&login)).await.body;
    for link in [
        "href=\"/\"",
        "href=\"/sites\"",
        "href=\"/admin/instance\"",
        "href=\"/lang/tr\"",
        "action=\"/logout\"",
    ] {
        assert!(page.contains(link), "{link}");
    }
    let admin = app.get("/admin", Some(&login)).await;
    assert_eq!(admin.header("location"), "/admin/instance");
    let page = app.get("/admin/instance", Some(&login)).await.body;
    // The way out of the area leads to the server's Dashboard.
    assert!(page.contains("class=\"app-back\" href=\"/\""));
    assert!(!page.contains("class=\"app-back\" href=\"/sites\""));
    for link in [
        "/admin/instance",
        "/admin/databases",
        "/admin/backups",
        "/admin/isolation",
        "/admin/updates",
        "/admin/users",
        "/admin/security",
        "/admin/events",
        "/admin/tools",
        "/admin/settings",
    ] {
        assert!(page.contains(&format!("href=\"{link}\"")), "{link}");
    }
}

#[tokio::test]
async fn service_settings_live_inside_instance() {
    let (app, login, _) = with_site().await;
    let instance = app.get("/admin/instance", Some(&login)).await.body;
    assert!(instance.contains("href=\"/admin/instance/settings\""));
    assert!(
        !instance.contains("href=\"/admin/php\""),
        "no menu entry of its own"
    );

    let first = app.get("/admin/instance/settings", Some(&login)).await;
    assert_eq!(first.header("location"), "/admin/instance/settings/php");

    let php = app.get("/admin/instance/settings/php", Some(&login)).await;
    assert_eq!(php.status, StatusCode::OK);
    for part in [
        // The side menu stays on Instance.
        "class=\"active\" aria-current=\"page\" href=\"/admin/instance\"",
        "href=\"/admin/instance/settings/php\"",
    ] {
        assert!(php.body.contains(part), "{part}");
    }
    // One entry per service; OpenResty is always there, MariaDB when installed.
    assert!(
        php.body
            .contains("href=\"/admin/instance/settings/openresty\"")
    );
    let openresty = app
        .get("/admin/instance/settings/openresty", Some(&login))
        .await;
    assert_eq!(openresty.status, StatusCode::OK);
    assert!(openresty.body.contains("name=\"client_max_body_mb\""));
    // The fine settings come as typed fields, a card per group.
    assert!(openresty.body.contains("name=\"t_worker_rlimit_nofile\""));
    assert!(
        openresty
            .body
            .contains("action=\"/admin/instance/settings/openresty/tweaks\"")
    );
    let mariadb = app
        .get("/admin/instance/settings/mariadb", Some(&login))
        .await;
    assert_eq!(mariadb.status, StatusCode::OK);
    let postgresql = app
        .get("/admin/instance/settings/postgresql", Some(&login))
        .await;
    assert_eq!(postgresql.status, StatusCode::OK);
    let redis = app
        .get("/admin/instance/settings/redis", Some(&login))
        .await;
    assert_eq!(redis.status, StatusCode::OK);
    let old = app.get("/admin/php", Some(&login)).await;
    assert_eq!(old.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn every_site_tab_opens_under_the_same_summary() {
    let (app, login, id) = with_site().await;
    let tabs = [
        "",
        "/settings",
        "/vhost",
        "/databases",
        "/cache",
        "/ssl",
        "/security",
        "/dns",
        "/ssh",
        "/files",
        "/cron",
        "/logs",
    ];
    for tab in tabs {
        let reply = app.get(&format!("/sites/{id}{tab}"), Some(&login)).await;
        assert_eq!(reply.status, StatusCode::OK, "{tab}");
        for other in tabs {
            let link = format!("href=\"/sites/{id}{other}\"");
            assert!(reply.body.contains(&link), "{tab} lacks {link}");
        }
        assert!(
            reply.body.contains("example.com") && reply.body.contains("data-copy=\"example\""),
            "{tab}"
        );
    }
    // The cache servers live on their own tab.
    let cache = app
        .get(&format!("/sites/{id}/cache"), Some(&login))
        .await
        .body;
    for name in ["Redis", "Memcached", "Varnish"] {
        assert!(cache.contains(name), "{name}");
    }
    let page = app
        .get(&format!("/sites/{id}/ssl"), Some(&login))
        .await
        .body;
    assert!(page.contains("This site has no certificate") && page.contains("/ssl/install"));
    let page = app
        .get(&format!("/sites/{id}/cron"), Some(&login))
        .await
        .body;
    assert!(page.contains("No scheduled tasks yet.") && !page.contains("Coming soon"));
    let page = app
        .get(&format!("/sites/{id}/logs"), Some(&login))
        .await
        .body;
    assert!(page.contains("acp-log-form") && !page.contains("Coming soon"));
}

#[tokio::test]
async fn the_server_address_can_be_set_by_hand() {
    let (app, login, id) = with_site().await;
    let reply = app
        .submit("/admin/settings", &login, &[("server_ip", "203.0.113.7")])
        .await;
    assert_eq!(reply.header("location"), "/admin/settings?done=1");
    let page = app
        .get(&format!("/sites/{id}/ssh"), Some(&login))
        .await
        .body;
    assert!(page.contains("sftp example@203.0.113.7"));
    // The settings tab no longer repeats the SFTP card: it lives under SSH/FTP.
    let settings = app
        .get(&format!("/sites/{id}/settings"), Some(&login))
        .await
        .body;
    assert!(!settings.contains("sftp example@"));

    let reply = app
        .submit("/admin/settings", &login, &[("server_ip", "<b>")])
        .await;
    assert_eq!(reply.header("location"), "/admin/settings?error=invalid");
}

fn php_fields(memory: &str, directives: &'static str) -> Vec<(&'static str, String)> {
    [
        ("php_version", "8.4"),
        ("memory_limit_mb", memory),
        ("max_execution_time", "120"),
        ("max_input_time", "60"),
        ("max_input_vars", "3000"),
        ("post_max_size_mb", "128"),
        ("upload_max_filesize_mb", "100"),
        ("directives", directives),
    ]
    .into_iter()
    .map(|(name, value)| (name, value.to_owned()))
    .collect()
}

fn borrowed<'a>(fields: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
    fields.iter().map(|(n, v)| (*n, v.as_str())).collect()
}

#[tokio::test]
async fn php_settings_are_saved_and_applied() {
    let (app, login, id) = with_site().await;
    let uri = format!("/sites/{id}/php");
    let fields = php_fields("512", "date.timezone = Europe/Istanbul");
    let reply = app.submit(&uri, &login, &borrowed(&fields)).await;
    assert_eq!(reply.header("location"), format!("/sites/{id}/settings"));
    assert_eq!(next_job(&app).await.as_deref(), Some("apply_site"));
    let saved = config::site_config(&app.pool, id).await.unwrap();
    assert_eq!(saved.php.values().memory_limit_mb, 512);
    assert_eq!(saved.php.directives().pairs().len(), 1);
}

#[tokio::test]
async fn refused_php_settings_stay_on_screen_and_change_nothing() {
    let (app, login, id) = with_site().await;
    let uri = format!("/sites/{id}/php");
    for fields in [
        php_fields("1", "date.timezone = UTC"),
        php_fields("512", "open_basedir = /"),
    ] {
        let reply = app.submit(&uri, &login, &borrowed(&fields)).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(reply.body.contains(&fields[7].1), "what was typed is kept");
    }
    // PHP 8.5 is not on this server.
    let mut fields = php_fields("512", "");
    fields[0].1 = "8.5".to_owned();
    let reply = app.submit(&uri, &login, &borrowed(&fields)).await;
    assert!(reply.body.contains("unsupported value for PHP version"));
    assert_eq!(next_job(&app).await, None);
}

#[tokio::test]
async fn the_root_directory_stays_inside_the_site() {
    let (app, login, id) = with_site().await;
    let uri = format!("/sites/{id}/domain");
    let reply = app
        .submit(&uri, &login, &[("web_root", "public/build")])
        .await;
    assert_eq!(reply.header("location"), format!("/sites/{id}/settings"));
    assert_eq!(next_job(&app).await.as_deref(), Some("apply_site"));
    for root in ["../other", "public;", "a b"] {
        let reply = app.submit(&uri, &login, &[("web_root", root)]).await;
        assert_eq!(
            reply.header("location"),
            format!("/sites/{id}/settings?error=invalid"),
            "{root}"
        );
    }
    assert_eq!(next_job(&app).await, None);
}

const VHOST: &str = "server {
    listen 80;
    server_name example.com;
    root /home/example/htdocs/example.com/public;
    disable_symlinks if_not_owner from=/home/example;
}
";

#[tokio::test]
async fn an_edited_vhost_is_checked_before_it_is_kept() {
    let (app, login, id) = with_site().await;
    let uri = format!("/sites/{id}/vhost");
    let typed = VHOST.replace('\n', "\r\n");
    let without = app.submit(&uri, &login, &[("vhost", &typed)]).await;
    assert_eq!(without.status, StatusCode::OK);
    assert_eq!(next_job(&app).await, None, "no password, no change");
    let save = |vhost: String| [("vhost", vhost), ("password", PASSWORD.to_owned())];
    let fields = save(typed.clone());
    let fields = fields.each_ref().map(|(k, v)| (*k, v.as_str()));
    let reply = app.submit(&uri, &login, &fields).await;
    assert_eq!(reply.header("location"), uri, "{}", reply.body);
    assert_eq!(next_job(&app).await.as_deref(), Some("apply_site"));
    let saved = config::site_config(&app.pool, id).await.unwrap().vhost;
    assert_eq!(saved.as_deref(), Some(VHOST));
    let page = app.get(&uri, Some(&login)).await.body;
    assert!(page.contains("disable_symlinks") && page.contains("/vhost/reset"));

    let hostile = VHOST.replace("listen 80;", "listen 80;\n include /etc/passwd;");
    let reply = app
        .submit(&uri, &login, &[("vhost", &hostile), ("password", PASSWORD)])
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("line 3:"), "{}", reply.body);
    assert_eq!(next_job(&app).await, None);

    app.submit(&format!("{uri}/reset"), &login, &[]).await;
    assert_eq!(next_job(&app).await.as_deref(), Some("apply_site"));
    assert_eq!(
        config::site_config(&app.pool, id).await.unwrap().vhost,
        None
    );
}

#[tokio::test]
async fn a_vhost_of_the_largest_size_reaches_the_check() {
    let (app, login, id) = with_site().await;
    // Longer than the limit every other form has, once encoded.
    let long = format!("{VHOST}{}", "# ;;;;;;;;;;;;;;;;;;;;\n".repeat(1200));
    let reply = app
        .submit(
            &format!("/sites/{id}/vhost"),
            &login,
            &[("vhost", &long), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.status);
}

#[tokio::test]
async fn flushing_needs_redis_to_be_on() {
    let (app, login, id) = with_site().await;
    let flush = format!("/sites/{id}/cache/flush");
    let reply = app.submit(&flush, &login, &[]).await;
    assert_eq!(
        reply.header("location"),
        format!("/sites/{id}/cache?error=invalid")
    );
    app.submit(
        &format!("/sites/{id}/cache"),
        &login,
        &[
            ("enabled", "yes"),
            ("memory_mb", "64"),
            ("back", "settings"),
        ],
    )
    .await;
    finish_jobs(&app).await;
    let reply = app.submit(&flush, &login, &[("back", "settings")]).await;
    assert_eq!(reply.header("location"), format!("/sites/{id}/settings"));
    assert_eq!(next_job(&app).await.as_deref(), Some("flush_redis"));
}

/// A file request as the script sends it.
fn file_request(
    method: &str,
    uri: &str,
    login: &Login,
    token: Option<&str>,
    body: &'static str,
) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::COOKIE, &login.cookie)
        .header(header::CONTENT_LENGTH, body.len());
    if let Some(token) = token {
        request = request.header("x-csrf-token", token);
    }
    request.body(Body::from(body)).unwrap()
}

#[tokio::test]
async fn file_changes_need_the_token_and_a_path_inside_the_site() {
    let (app, login, id) = with_site().await;
    let op = format!("/sites/{id}/fs/op");
    let mkdir = r#"{"kind":"mkdir","path":"current/x"}"#;
    let upload = format!("/sites/{id}/fs/file?path=current/x");
    for token in [None, Some("wrong")] {
        for request in [
            file_request("POST", &op, &login, token, mkdir),
            file_request("PUT", &upload, &login, token, "data"),
        ] {
            assert_eq!(app.send(request).await.status, StatusCode::FORBIDDEN);
        }
    }

    let token = Some(login.csrf.as_str());
    for body in [
        r#"{"kind":"delete","paths":["../site_2"]}"#,
        r#"{"kind":"mkdir","path":"/etc"}"#,
        r#"{"kind":"chmod","path":"current","mode":2541}"#,
        // Contents have their own requests.
        r#"{"kind":"read","path":"current"}"#,
        r#"{"kind":"write","path":"current"}"#,
        "not json",
    ] {
        let request = file_request("POST", &op, &login, token, body);
        let status = app.send(request).await.status;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    let outside = format!("/sites/{id}/fs/file?path=../../etc/passwd");
    assert_eq!(
        app.get(&outside, Some(&login)).await.status,
        StatusCode::BAD_REQUEST
    );
    let nobody = file_request("POST", "/sites/9/fs/op", &login, token, mkdir);
    assert_eq!(app.send(nobody).await.status, StatusCode::NOT_FOUND);

    // A well formed change, with no daemon to carry it out.
    let request = file_request("POST", &op, &login, token, mkdir);
    let reply = app.send(request).await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY, "{}", reply.body);
}

#[tokio::test]
async fn administrators_are_added_and_removed_only_with_a_fresh_proof() {
    let app = App::without_two_factor().await;
    let reply = app.attempt("admin", PASSWORD, "").await;
    let cookie = reply
        .header("set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let page = app
        .get(
            "/",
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
    let add = |name: &'static str, new: &'static str, proof: &'static str| {
        [
            ("username", name),
            ("email", "second@example.org"),
            ("new_password", new),
            ("max_sites", "2"),
            ("password", proof),
        ]
    };

    let no_address = [
        ("username", "second"),
        ("email", "not an address"),
        ("new_password", "another long secret"),
        ("max_sites", "2"),
        ("password", PASSWORD),
    ];
    let reply = app.submit("/admin/users", &login, &no_address).await;
    assert_eq!(reply.header("location"), "/admin/users?error=invalid");
    for (fields, code) in [
        (
            add("second", "another long secret", "wrong password!!"),
            "password",
        ),
        (add("second", "short", PASSWORD), "password_length"),
        (add("Bad Name", "another long secret", PASSWORD), "invalid"),
        (add("admin", "another long secret", PASSWORD), "exists"),
    ] {
        let reply = app.submit("/admin/users", &login, &fields).await;
        assert_eq!(
            reply.header("location"),
            format!("/admin/users?error={code}")
        );
    }
    let fields = add("second", "another long secret", PASSWORD);
    let reply = app.submit("/admin/users", &login, &fields).await;
    assert_eq!(reply.header("location"), "/admin/users?done=1");

    let users = accounts::list_users(&app.pool).await.unwrap();
    let id_of = |name: &str| {
        users
            .iter()
            .find(|user| user.username.as_str() == name)
            .unwrap()
            .id
    };
    let second = users
        .iter()
        .find(|user| user.username.as_str() == "second")
        .unwrap();
    assert_eq!(second.max_sites.get(), 2);
    assert_eq!(
        accounts::email(&app.pool, second.id)
            .await
            .unwrap()
            .as_deref(),
        Some("second@example.org")
    );
    let page = app.get("/admin/users", Some(&login)).await.body;
    assert!(page.contains("data-max-sites=\"2\""));
    // The panel's Content-Security-Policy runs no script written into a page.
    assert!(!page.contains("<script>"));
    assert!(page.contains("0 / 2"));
    let own = format!("/admin/users/{}/delete", id_of("admin"));
    let reply = app.submit(&own, &login, &[("password", PASSWORD)]).await;
    assert_eq!(reply.header("location"), "/admin/users?error=self");

    let other = format!("/admin/users/{}/delete", id_of("second"));
    let reply = app.submit(&other, &login, &[("password", "no")]).await;
    assert_eq!(reply.header("location"), "/admin/users?error=password");
    let reply = app.submit(&other, &login, &[("password", PASSWORD)]).await;
    assert_eq!(reply.header("location"), "/admin/users?done=1");
    assert_eq!(accounts::list_users(&app.pool).await.unwrap().len(), 1);
}

#[tokio::test]
async fn changing_the_password_needs_the_old_one_and_the_code() {
    let app = App::new().await;
    let login = app.login().await;
    // The login used the current step, so take the next one.
    let code = acpalius_core::auth::totp_code(&app.secret, now() + 30).unwrap();
    let uri = "/admin/users/password";
    let reply = app
        .submit(
            uri,
            &login,
            &[
                ("password", PASSWORD),
                ("code", &code),
                ("new_password", "a brand new secret"),
                ("repeat", "a brand new secrex"),
            ],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/users?error=repeat");

    let reply = app
        .submit(
            uri,
            &login,
            &[
                ("password", PASSWORD),
                ("code", &code),
                ("new_password", "a brand new secret"),
                ("repeat", "a brand new secret"),
            ],
        )
        .await;
    assert_eq!(reply.header("location"), "/admin/users?done=1");
    let user = accounts::find_user(&app.pool, "admin")
        .await
        .unwrap()
        .unwrap();
    assert!(acpalius_core::auth::verify_password(
        "a brand new secret",
        &user.password_hash
    ));
    // This session goes on.
    assert_eq!(app.get("/", Some(&login)).await.status, StatusCode::OK);
    assert!(panel::list_sites(&app.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn no_page_carries_a_script_the_browser_would_block() {
    let (app, login, id) = with_site().await;
    for path in [
        "/".to_owned(),
        "/sites".to_owned(),
        format!("/sites/{id}"),
        "/admin/users".to_owned(),
        "/admin/settings".to_owned(),
        "/admin/instance/settings/php".to_owned(),
    ] {
        let page = app.get(&path, Some(&login)).await.body;
        assert!(!page.contains("<script>"), "{path}");
    }
}

#[tokio::test]
async fn the_dashboard_adds_a_site_or_a_user_in_one_dialog() {
    let (app, login, _) = with_site().await;
    let page = app.get("/", Some(&login)).await.body;
    for part in [
        "data-ui-target=\"#modal-add-new\"",
        "action=\"/sites\"",
        "action=\"/admin/users\"",
        "name=\"domain\"",
        "name=\"username\"",
        "data-site-picker",
    ] {
        assert!(page.contains(part), "{part}");
    }
}

#[tokio::test]
async fn users_are_searched_and_sites_are_picked_by_typing_not_listed() {
    let (app, login, _) = with_site().await;
    let page = app.get("/admin/users", Some(&login)).await.body;
    for part in [
        "data-user-list",
        "data-user-filter=\"search\"",
        "data-user-filter=\"role\"",
        "data-user-filter=\"two_factor\"",
        "data-user-row",
        "data-site-picker",
        "data-url=\"/admin/users/site-search\"",
    ] {
        assert!(page.contains(part), "{part}");
    }
    // No box per site: the example site is not on the page at all.
    assert!(!page.contains("type=\"checkbox\"\n                           name=\"site_"));
    assert!(!page.contains("name=\"site_1\""));

    let found = app
        .get("/admin/users/site-search?q=EXAM", Some(&login))
        .await;
    assert_eq!(found.status, StatusCode::OK);
    assert!(
        found.body.contains("\"domain\":\"example.com\""),
        "{}",
        found.body
    );
    let none = app
        .get("/admin/users/site-search?q=zzz", Some(&login))
        .await;
    assert_eq!(none.body.trim(), "[]");
    let empty = app.get("/admin/users/site-search", Some(&login)).await;
    assert_eq!(empty.body.trim(), "[]");
}
