//! Backups of a site: who may start, restore, delete and download, what is
//! queued and noted, and that a download never leaves its own folder.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::backup::{
    BackupOrigin, BackupScope, BackupSettings, BackupTarget, Policy, RunItem, TaskAction,
    TaskStatus,
};
use acpalius_core::db::{accounts, audit, backup as store, panel};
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

/// Sites 1 and 2, both set up, a place for backups switched on, and a manager
/// of site 1 only.
async fn setup() -> (App, Login, Login) {
    let app = App::with_installed(SERVER).await;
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
    while let Some(job) = acpalius_core::db::claim_next_job(&app.pool).await.unwrap() {
        acpalius_core::db::finish_job(&app.pool, job.id, true, "")
            .await
            .unwrap();
    }
    for id in 1..=2 {
        panel::set_site_status(&app.pool, site(id), SiteStatus::Active)
            .await
            .unwrap();
    }
    store::save_settings(&app.pool, &BackupSettings::default())
        .await
        .unwrap();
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

async fn a_backup(app: &App, site: SiteId) -> i64 {
    store::add_run(
        &app.pool,
        site,
        BackupTarget::Local,
        BackupScope::All,
        BackupOrigin::Manual,
        &[
            RunItem {
                name: "files".into(),
                snapshot: "0123456789abcdef".into(),
                bytes: 2048,
            },
            RunItem {
                name: "db_shop".into(),
                snapshot: "fedcba9876543210".into(),
                bytes: 100,
            },
        ],
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_manual_backup_is_queued_and_noted() {
    let (app, admin, _) = setup().await;
    let reply = app
        .submit(
            "/sites/1/backups",
            &admin,
            &[("target", "local"), ("scope", "files")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(reply.header("location"), "/sites/1/backups");
    let tasks = store::tasks(&app.pool, site(1), 5).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].action, TaskAction::Backup);
    assert_eq!(tasks[0].origin, BackupOrigin::Manual);
    assert_eq!(tasks[0].status, TaskStatus::Pending);
    let entries = audit::latest(&app.pool, 5).await.unwrap();
    assert!(entries.iter().any(|entry| entry.action == "backup.run"
        && entry.success
        && entry.detail.contains("site 1")));
    // The page keeps asking while something waits.
    let page = app.get("/sites/1/backups", Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("hx-trigger=\"every 3s\""));
}

#[tokio::test]
async fn a_place_that_is_off_cannot_be_used() {
    let (app, admin, _) = setup().await;
    let reply = app
        .submit(
            "/sites/1/backups",
            &admin,
            &[("target", "r2"), ("scope", "all")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(reply.header("location").contains("error=backup_place"));
    assert!(
        store::tasks(&app.pool, site(1), 5)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_manager_reaches_their_own_site_and_no_other() {
    let (app, _, manager) = setup().await;
    assert_eq!(
        app.get("/sites/1/backups", Some(&manager)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        app.get("/sites/2/backups", Some(&manager)).await.status,
        StatusCode::FORBIDDEN
    );
    let theirs = app
        .submit(
            "/sites/1/backups",
            &manager,
            &[("target", "local"), ("scope", "all")],
        )
        .await;
    assert_eq!(theirs.status, StatusCode::SEE_OTHER);
    let other = app
        .submit(
            "/sites/2/backups",
            &manager,
            &[("target", "local"), ("scope", "all")],
        )
        .await;
    assert_eq!(other.status, StatusCode::FORBIDDEN);
    assert!(
        store::tasks(&app.pool, site(2), 5)
            .await
            .unwrap()
            .is_empty()
    );
    // Nor another site's backup, even by its number.
    let run = a_backup(&app, site(2)).await;
    let reply = app
        .submit(&format!("/sites/1/backups/{run}/restore"), &manager, &[])
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(reply.header("location").contains("error=backup_gone"));
    assert!(
        store::tasks(&app.pool, site(1), 5)
            .await
            .unwrap()
            .iter()
            .all(|task| task.action != TaskAction::Restore)
    );
}

#[tokio::test]
async fn restore_delete_and_download_are_queued_and_noted() {
    let (app, admin, _) = setup().await;
    let run = a_backup(&app, site(1)).await;
    let restore = app
        .submit(&format!("/sites/1/backups/{run}/restore"), &admin, &[])
        .await;
    assert_eq!(restore.header("location"), "/sites/1/backups");
    let download = app
        .submit(
            &format!("/sites/1/backups/{run}/download"),
            &admin,
            &[("item", "db_shop")],
        )
        .await;
    assert_eq!(download.header("location"), "/sites/1/backups");
    let bad = app
        .submit(
            &format!("/sites/1/backups/{run}/download"),
            &admin,
            &[("item", "../../etc/passwd")],
        )
        .await;
    assert!(bad.header("location").contains("error=backup_gone"));
    let delete = app
        .submit(&format!("/sites/1/backups/{run}/delete"), &admin, &[])
        .await;
    assert_eq!(delete.header("location"), "/sites/1/backups");

    let actions: Vec<_> = store::tasks(&app.pool, site(1), 10)
        .await
        .unwrap()
        .into_iter()
        .map(|task| task.action)
        .collect();
    for wanted in [
        TaskAction::Restore,
        TaskAction::Download,
        TaskAction::Delete,
    ] {
        assert!(actions.contains(&wanted), "{wanted:?} was not queued");
    }
    let entries = audit::latest(&app.pool, 10).await.unwrap();
    for action in ["backup.restore", "backup.download", "backup.delete"] {
        assert!(
            entries.iter().any(|entry| entry.action == action),
            "{action}"
        );
    }
}

#[tokio::test]
async fn the_schedule_is_checked_against_what_the_administrator_allows() {
    let (app, admin, _) = setup().await;
    let form = |keep: &'static str, r2: &'static str| {
        vec![
            ("enabled", "yes"),
            ("frequency", "weekly"),
            ("weekday", "2"),
            ("scope", "files"),
            ("keep", keep),
            ("local", "yes"),
            ("r2", r2),
        ]
    };
    // More than the server's most.
    let over = app
        .submit("/admin/backups/policy/1", &admin, &form("6", ""))
        .await;
    assert!(over.header("location").contains("error=backup_range"));
    // A place that is off.
    let off = app
        .submit("/admin/backups/policy/1", &admin, &form("3", "yes"))
        .await;
    assert!(off.header("location").contains("error=backup_place"));
    assert_eq!(
        store::policy(&app.pool, site(1)).await.unwrap(),
        Policy::default()
    );
    let good = app
        .submit("/admin/backups/policy/1", &admin, &form("3", ""))
        .await;
    assert_eq!(good.header("location"), "/admin/backups");
    let saved = store::policy(&app.pool, site(1)).await.unwrap();
    assert!(saved.enabled);
    assert_eq!(saved.keep, 3);
    assert_eq!(saved.weekday, 2);
    assert_eq!(saved.targets, [BackupTarget::Local]);
}

/// Makes a finished download of `item` and its file; returns the task's number.
async fn prepared(app: &App, run: i64, item: &str, token: &str, body: &[u8]) -> i64 {
    let task = store::queue_download(&app.pool, site(1), run, item)
        .await
        .unwrap();
    store::claim_next_task(&app.pool).await.unwrap().unwrap();
    store::finish_task(&app.pool, task, true, "", token)
        .await
        .unwrap();
    let folder = app.downloads.join(token);
    std::fs::create_dir_all(&folder).unwrap();
    let name = if item == "files" {
        "files.tar".to_owned()
    } else {
        format!("{item}.sql")
    };
    std::fs::write(folder.join(name), body).unwrap();
    task
}

#[tokio::test]
async fn a_prepared_download_is_handed_out_as_an_attachment() {
    let (app, admin, manager) = setup().await;
    let run = a_backup(&app, site(1)).await;
    let task = prepared(
        &app,
        run,
        "db_shop",
        "0123456789abcdef01234567",
        b"SELECT 1;",
    )
    .await;
    let page = app.get("/sites/1/backups", Some(&admin)).await;
    assert!(page.body.contains(&format!("/sites/1/backups/file/{task}")));

    for login in [&admin, &manager] {
        let reply = app
            .get(&format!("/sites/1/backups/file/{task}"), Some(login))
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.body, "SELECT 1;");
        assert!(
            reply
                .header("content-disposition")
                .starts_with("attachment;")
        );
        assert!(reply.header("content-disposition").contains("db_shop.sql"));
        assert_eq!(reply.header("x-content-type-options"), "nosniff");
    }
    // Another site's manager cannot reach it, nor can the same task be asked
    // for through another site.
    let other = app
        .get(&format!("/sites/2/backups/file/{task}"), Some(&admin))
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
    let denied = app
        .get(&format!("/sites/2/backups/file/{task}"), Some(&manager))
        .await;
    assert!(
        [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND].contains(&denied.status),
        "{}",
        denied.status
    );
}

#[tokio::test]
async fn a_download_that_is_not_ready_or_is_a_link_is_not_served() {
    let (app, admin, _) = setup().await;
    let run = a_backup(&app, site(1)).await;
    // Still waiting.
    let waiting = store::queue_download(&app.pool, site(1), run, "files")
        .await
        .unwrap();
    assert_eq!(
        app.get(&format!("/sites/1/backups/file/{waiting}"), Some(&admin))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    // A result that is not a token of the daemon's making.
    store::claim_next_task(&app.pool).await.unwrap().unwrap();
    store::finish_task(&app.pool, waiting, true, "", "../../etc")
        .await
        .unwrap();
    assert_eq!(
        app.get(&format!("/sites/1/backups/file/{waiting}"), Some(&admin))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    // The file replaced by a link to something else.
    #[cfg(unix)]
    {
        let run = a_backup(&app, site(1)).await;
        let task = prepared(&app, run, "files", "aaaaaaaaaaaaaaaaaaaaaaaa", b"x").await;
        let file = app.downloads.join("aaaaaaaaaaaaaaaaaaaaaaaa/files.tar");
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", &file).unwrap();
        assert_eq!(
            app.get(&format!("/sites/1/backups/file/{task}"), Some(&admin))
                .await
                .status,
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn the_server_settings_are_for_the_administrator_and_keep_secrets_out() {
    let (app, admin, manager) = setup().await;
    assert_eq!(
        app.get("/admin/backups", Some(&manager)).await.status,
        StatusCode::FORBIDDEN
    );
    let secret = "SECRETSECRETSECRETSECRET1234";
    let fields = [
        ("window_start", "2"),
        ("window_end", "5"),
        ("max_keep", "4"),
        ("local_on", "yes"),
        ("local_dir", "/var/backups/acpalius"),
        ("r2_on", "yes"),
        ("r2_account", "0123456789abcdef0123456789abcdef"),
        ("r2_bucket", "site-backups"),
        ("r2_prefix", ""),
        ("r2_key_id", "ACCESSKEYID1234567890"),
        ("r2_secret", secret),
    ];
    // There is no daemon to answer, so the change is refused; what matters is
    // what was written down about it.
    let reply = app.submit("/admin/backups/settings", &admin, &fields).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(reply.header("location").contains("error=daemon"));
    let entries = audit::latest(&app.pool, 5).await.unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.action == "backup.settings")
        .expect("the attempt is noted");
    assert!(!entry.detail.contains(secret));
    // Numbers out of range never leave the panel.
    let mut bad = fields.to_vec();
    bad[2] = ("max_keep", "99");
    let reply = app.submit("/admin/backups/settings", &admin, &bad).await;
    assert!(reply.header("location").contains("error=invalid"));
    // The page never shows a key.
    let page = app.get("/admin/backups", Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.body.contains(secret));
}

#[tokio::test]
async fn automatic_backups_are_set_up_by_the_administrator_alone() {
    let (app, admin, manager) = setup().await;
    let form = [
        ("enabled", "yes"),
        ("frequency", "daily"),
        ("scope", "all"),
        ("keep", "2"),
        ("local", "yes"),
    ];
    // Not even for their own site.
    let refused = app.submit("/admin/backups/policy/1", &manager, &form).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    // The old address on the site is gone.
    let old = app.submit("/sites/1/backups/policy", &manager, &form).await;
    assert_ne!(old.status, StatusCode::SEE_OTHER);
    assert_eq!(
        store::policy(&app.pool, site(1)).await.unwrap(),
        Policy::default()
    );
    for login in [&admin, &manager] {
        let page = app.get("/sites/1/backups", Some(login)).await;
        assert!(!page.body.contains("name=\"frequency\""));
        assert!(!page.body.contains("name=\"keep\""));
    }
    let page = app.get("/admin/backups", Some(&admin)).await;
    assert!(page.body.contains("action=\"/admin/backups/policy/2\""));
    assert!(page.body.contains("mine.example.com"));
}

#[tokio::test]
async fn a_manager_takes_downloads_and_restores_but_does_not_delete() {
    let (app, admin, manager) = setup().await;
    let run = a_backup(&app, site(1)).await;
    let action = format!("/sites/1/backups/{run}/delete");
    let page = app.get("/sites/1/backups", Some(&manager)).await;
    assert!(!page.body.contains(&action));
    assert!(
        page.body
            .contains(&format!("/sites/1/backups/{run}/restore"))
    );
    let refused = app.submit(&action, &manager, &[]).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(
        store::tasks(&app.pool, site(1), 5)
            .await
            .unwrap()
            .is_empty()
    );
    let page = app.get("/sites/1/backups", Some(&admin)).await;
    assert!(page.body.contains(&action));
    let restore = app
        .submit(&format!("/sites/1/backups/{run}/restore"), &manager, &[])
        .await;
    assert_eq!(restore.header("location"), "/sites/1/backups");
}
