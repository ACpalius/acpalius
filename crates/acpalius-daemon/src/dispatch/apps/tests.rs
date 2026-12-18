use std::sync::Arc;

use acpalius_core::admin::EmailAddress;
use acpalius_core::ipc::DaemonRequest;
use acpalius_core::models::RuntimeMode;
use acpalius_core::wordpress::{WpPassword, WpTitle, WpUser};

use super::super::tests::dispatcher_for_tests;
use super::*;
use crate::ipc_server::Handler;
use crate::testutil::MockRunner;

const ADMIN_PASSWORD: &str = "Adm1n-secret-pw";
/// What `php -m` prints on a server that has everything.
const MODULES: &str = "[PHP Modules]\ndom\ngd\nmbstring\nmysqli\npdo_mysql\nSimpleXML\nzip\n";

fn request(site_id: SiteId, app: App, password: &str) -> DaemonRequest {
    DaemonRequest::InstallApp {
        site_id,
        install: AppInstall {
            app,
            title: WpTitle::parse("My Site").unwrap(),
            admin_user: WpUser::parse("editor").unwrap(),
            admin_email: EmailAddress::parse("me@example.com").unwrap(),
            password: WpPassword::parse(password).unwrap(),
        },
    }
}

async fn ready(runner: MockRunner) -> (tempfile::TempDir, Dispatcher<MockRunner>, SiteId) {
    let (dir, dispatcher, id) = dispatcher_for_tests(runner, RuntimeMode::Fpm).await;
    sqlx::query("UPDATE sites SET status = 'active' WHERE id = ?")
        .bind(id.get())
        .execute(&dispatcher.pool)
        .await
        .unwrap();
    for file in [
        dispatcher.layout.composer.clone(),
        dispatcher.layout.root.join("usr/sbin/mariadbd"),
    ] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    (dir, dispatcher, id)
}

#[tokio::test]
async fn joomla_runs_as_the_site_user_and_keeps_passwords_off_the_command_line() {
    let runner = MockRunner::answering(&[("php8.4 -m", MODULES)]);
    let (_dir, dispatcher, id) = ready(runner).await;
    let runner: Arc<MockRunner> = dispatcher.runner.clone();

    let reply = dispatcher
        .handle(request(id, App::Joomla, ADMIN_PASSWORD))
        .await;

    assert_eq!(reply, DaemonResponse::Done, "{reply:?}");
    let calls = runner.calls();
    assert!(calls.iter().any(|call| call.contains("joomla.php install")));
    assert!(calls.iter().all(|call| !call.contains(ADMIN_PASSWORD)));
    assert!(
        runner
            .inputs()
            .iter()
            .any(|input| input.starts_with(ADMIN_PASSWORD))
    );
    assert_eq!(
        store::installed(&dispatcher.pool, id).await.unwrap(),
        Some(App::Joomla)
    );
}

#[tokio::test]
async fn a_site_with_files_is_left_alone() {
    let runner = MockRunner::answering(&[
        ("php8.4 -m", MODULES),
        ("! -type d", "/home/site_1/htdocs/x/notes.txt\n"),
    ]);
    let (_dir, dispatcher, id) = ready(runner).await;

    let reply = dispatcher
        .handle(request(id, App::Laravel, ADMIN_PASSWORD))
        .await;

    assert!(matches!(reply, DaemonResponse::Error { .. }), "{reply:?}");
    assert!(
        dispatcher
            .runner
            .calls()
            .iter()
            .all(|call| !call.contains("create-project"))
    );
}

#[tokio::test]
async fn a_failed_installer_takes_its_files_back() {
    let runner = MockRunner::answering(&[("php8.4 -m", MODULES), ("-printf", "index.php\n")])
        .and_failing_on("joomla.php install");
    let (_dir, dispatcher, id) = ready(runner).await;

    let reply = dispatcher
        .handle(request(id, App::Joomla, ADMIN_PASSWORD))
        .await;

    assert!(matches!(reply, DaemonResponse::Error { .. }), "{reply:?}");
    assert!(
        dispatcher
            .runner
            .calls()
            .iter()
            .any(|call| call.contains("rm -rf") && call.ends_with("/index.php"))
    );
    assert_eq!(store::installed(&dispatcher.pool, id).await.unwrap(), None);
}

#[tokio::test]
async fn a_short_password_is_refused_before_anything_runs() {
    let (_dir, dispatcher, id) = ready(MockRunner::default()).await;
    let reply = dispatcher.handle(request(id, App::Drupal, "short")).await;
    assert!(matches!(reply, DaemonResponse::Error { .. }), "{reply:?}");
    assert!(dispatcher.runner.calls().is_empty());
}
