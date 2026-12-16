//! Tests of the PHP branch worker, with a runner that records instead of running.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use acpalius_core::admin::PhpExtension;
use acpalius_core::db::{self, config, panel, php_versions as store};
use acpalius_core::models::{
    CageLimits, Framework, JobStatus, NewSite, PhpTaskAction, PhpVersion, RuntimeMode, SiteKind,
};
use acpalius_core::php_versions::Queued;
use acpalius_core::validation::{DomainName, SiteUser};
use sqlx::SqlitePool;

use super::*;
use crate::testutil::{MockRunner, layout};

struct Fixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    pool: SqlitePool,
    mock: Arc<MockRunner>,
    versions: Versions<MockRunner>,
}

async fn fixture(mock: MockRunner) -> Fixture {
    let (dir, layout) = layout();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let root = layout.root.clone();
    let mock = Arc::new(mock);
    let versions = Versions::new(pool.clone(), Arc::new(layout), mock.clone());
    Fixture {
        _dir: dir,
        root,
        pool,
        mock,
        versions,
    }
}

fn put(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

async fn site_on(pool: &SqlitePool, version: PhpVersion) {
    let new = NewSite {
        domain: DomainName::parse("example.com").unwrap(),
        site_user: SiteUser::parse("s1").unwrap(),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: version,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    panel::create_site(pool, &new).await.unwrap();
}

/// What a finished installation leaves: the FPM program and the loader.
fn installed_files(root: &Path, version: &str) {
    put(root, &format!("usr/sbin/php-fpm{version}"), "");
    put(
        root,
        &format!("usr/local/lib/acpalius-ioncube/ioncube_loader_lin_{version}.so"),
        "",
    );
}

async fn install(f: &Fixture, version: PhpVersion) -> acpalius_core::php_versions::PhpTask {
    let Queued::Task(_) = store::queue(&f.pool, version, PhpTaskAction::Install)
        .await
        .unwrap()
    else {
        panic!("not queued");
    };
    assert!(f.versions.run_next().await.unwrap());
    store::recent(&f.pool, 1).await.unwrap().remove(0)
}

#[tokio::test]
async fn an_install_adds_the_repository_updates_installs_and_switches_the_shared_pool_off() {
    let f = fixture(MockRunner::default()).await;
    installed_files(&f.root, "7.4");
    let task = install(&f, PhpVersion::Php74).await;
    assert_eq!(task.status, JobStatus::Done, "{}", task.message);

    let calls = f.mock.calls();
    let position = |needle: &str| calls.iter().position(|line| line.contains(needle));
    let repository = position("add-apt-repository -y ppa:ondrej/php").unwrap();
    let update = position("apt-get -y -o DPkg::Lock::Timeout=300 update").unwrap();
    let essentials = position("php7.4-fpm php7.4-cli php7.4-common").unwrap();
    let modules = position("php7.4-apcu php7.4-bcmath").unwrap();
    let service = position("systemctl disable --now php7.4-fpm").unwrap();
    assert!(repository < update && update < essentials && essentials < modules);
    assert!(modules < service);
    // The loader was there, so nothing is downloaded.
    assert!(!calls.iter().any(|line| line.starts_with("curl ")));
    assert!(
        f.mock
            .envs()
            .iter()
            .any(|(line, env)| line.contains("update")
                && env.contains(&("DEBIAN_FRONTEND".into(), "noninteractive".into())))
    );
    assert_eq!(
        store::installed(&f.pool).await.unwrap(),
        Some(vec![PhpVersion::Php74])
    );
}

#[tokio::test]
async fn the_repository_is_not_added_twice() {
    let f = fixture(MockRunner::default()).await;
    installed_files(&f.root, "8.4");
    put(
        &f.root,
        "etc/apt/sources.list.d/ondrej-ubuntu-php-noble.sources",
        "",
    );
    install(&f, PhpVersion::Php84).await;
    assert!(
        !f.mock
            .calls()
            .iter()
            .any(|line| line.contains("add-apt-repository"))
    );
}

#[tokio::test]
async fn ioncube_comes_with_the_branch_and_stays_off() {
    let f = fixture(MockRunner::default()).await;
    installed_files(&f.root, "7.4");
    // The packages enabled what they brought.
    put(
        &f.root,
        "etc/php/7.4/mods-available/gd.ini",
        "extension=gd\n",
    );
    put(
        &f.root,
        "etc/php/7.4/fpm/conf.d/20-gd.ini",
        "extension=gd\n",
    );
    install(&f, PhpVersion::Php74).await;

    let ini = fs::read_to_string(f.root.join("etc/php/7.4/mods-available/ioncube.ini")).unwrap();
    assert!(ini.contains("ioncube_loader_lin_7.4.so"));
    assert!(ini.contains("priority=00"));
    assert!(
        !f.root
            .join("etc/php/7.4/fpm/conf.d/00-ioncube.ini")
            .exists()
    );
    assert!(
        !f.mock
            .calls()
            .iter()
            .any(|line| line.contains("phpenmod") && line.contains("ioncube"))
    );

    let layout = layout_of(&f);
    let configuration = php_config::configuration(&f.pool, &layout, PhpVersion::Php74)
        .await
        .unwrap();
    let state = |name: &str| {
        configuration
            .extensions
            .iter()
            .find(|status| status.extension.as_str() == name)
            .map(|status| status.enabled)
    };
    assert_eq!(state("gd"), Some(true));
    assert_eq!(state("ioncube"), Some(false));
}

fn layout_of(f: &Fixture) -> Layout {
    let (_dir, mut layout) = layout();
    layout.root = f.root.clone();
    layout
}

#[tokio::test]
async fn a_package_a_branch_does_not_have_is_skipped_and_the_rest_installed() {
    let f = fixture(MockRunner::failing("php8.5-apcu php8.5-bcmath")).await;
    installed_files(&f.root, "8.5");
    let task = install(&f, PhpVersion::Php85).await;
    assert_eq!(task.status, JobStatus::Done, "{}", task.message);
    let calls = f.mock.calls();
    for package in ["php8.5-zip", "php8.5-gd", "php8.5-redis"] {
        assert!(
            calls
                .iter()
                .any(|line| line.ends_with(&format!("--no-install-recommends {package}"))),
            "{package} was not tried alone"
        );
    }
}

#[tokio::test]
async fn an_install_that_fails_says_why_and_sets_nothing_up() {
    let f = fixture(MockRunner::failing("php7.3-fpm php7.3-cli")).await;
    let task = install(&f, PhpVersion::Php73).await;
    assert_eq!(task.status, JobStatus::Failed);
    assert_eq!(task.message, "mock failure");
    assert!(
        !f.root
            .join("etc/php/7.3/mods-available/ioncube.ini")
            .exists()
    );
    assert_eq!(store::installed(&f.pool).await.unwrap(), Some(Vec::new()));
}

#[tokio::test]
async fn a_branch_without_a_loader_simply_has_no_ioncube() {
    // The download is mocked and puts nothing there.
    let f = fixture(MockRunner::default()).await;
    put(&f.root, "usr/sbin/php-fpm8.5", "");
    let task = install(&f, PhpVersion::Php85).await;
    assert_eq!(task.status, JobStatus::Done, "{}", task.message);
    assert!(
        !f.root
            .join("etc/php/8.5/mods-available/ioncube.ini")
            .exists()
    );
    assert!(f.mock.calls().iter().any(|line| line.starts_with("curl")
        && line.contains("--proto =https")
        && line.contains("https://downloads.ioncube.com/")));
}

#[tokio::test]
async fn a_removal_purges_only_that_branch_and_forgets_it() {
    let f = fixture(MockRunner::default()).await;
    put(&f.root, "etc/php/7.4/fpm/conf.d/99-acpalius-custom.ini", "");
    put(&f.root, "etc/php/8.3/fpm/conf.d/99-acpalius-custom.ini", "");
    config::set_setting(&f.pool, "php_server_7_4", "{}")
        .await
        .unwrap();
    assert!(
        store::set_active(&f.pool, PhpVersion::Php74, false)
            .await
            .unwrap()
    );

    let Queued::Task(_) = store::queue(&f.pool, PhpVersion::Php74, PhpTaskAction::Remove)
        .await
        .unwrap()
    else {
        panic!("not queued");
    };
    assert!(f.versions.run_next().await.unwrap());
    let task = store::recent(&f.pool, 1).await.unwrap().remove(0);
    assert_eq!(task.status, JobStatus::Done, "{}", task.message);

    assert!(
        f.mock
            .calls()
            .iter()
            .any(|line| line == "apt-get -y -o DPkg::Lock::Timeout=300 purge ^php7\\.4-")
    );
    assert!(!f.root.join("etc/php/7.4").exists());
    assert!(f.root.join("etc/php/8.3").exists());
    assert_eq!(
        config::setting(&f.pool, "php_server_7_4").await.unwrap(),
        None
    );
    assert!(store::inactive(&f.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_worker_refuses_to_remove_a_branch_sites_use_even_if_it_was_queued() {
    let f = fixture(MockRunner::default()).await;
    site_on(&f.pool, PhpVersion::Php74).await;
    // Queued behind the check, as a stale row would be.
    sqlx::query("INSERT INTO php_tasks (version, action) VALUES ('7.4', 'remove')")
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(f.versions.run_next().await.unwrap());
    let task = store::recent(&f.pool, 1).await.unwrap().remove(0);
    assert_eq!(task.status, JobStatus::Failed);
    assert_eq!(task.message, "sites still use this PHP branch");
    assert!(f.mock.calls().iter().all(|line| !line.contains("purge")));
}

#[tokio::test]
async fn any_module_of_a_branch_is_listed_and_switched_and_a_stranger_is_refused() {
    let f = fixture(MockRunner::default()).await;
    put(&f.root, "usr/sbin/php-fpm8.4", "");
    for module in ["gd", "mbstring", "pdo_mysql", "zip"] {
        put(
            &f.root,
            &format!("etc/php/8.4/mods-available/{module}.ini"),
            "",
        );
    }
    // Not a module name: never listed, never switched.
    put(&f.root, "etc/php/8.4/mods-available/Bad Name.ini", "");
    put(&f.root, "etc/php/8.4/fpm/conf.d/20-gd.ini", "");
    let layout = layout_of(&f);

    let configuration = php_config::configuration(&f.pool, &layout, PhpVersion::Php84)
        .await
        .unwrap();
    let names: Vec<_> = configuration
        .extensions
        .iter()
        .map(|status| (status.extension.as_str().to_owned(), status.enabled))
        .collect();
    assert_eq!(
        names,
        [
            ("gd".to_owned(), true),
            ("mbstring".to_owned(), false),
            ("pdo_mysql".to_owned(), false),
            ("zip".to_owned(), false),
        ]
    );

    let runner = MockRunner::default();
    php_config::set_extension(
        &f.pool,
        &layout,
        &runner,
        PhpVersion::Php84,
        PhpExtension::parse("mbstring").unwrap(),
        true,
    )
    .await
    .unwrap();
    let calls = runner.calls();
    assert!(calls.contains(&"/usr/sbin/phpenmod -v 8.4 -s fpm mbstring".to_owned()));
    assert!(calls.contains(&"/usr/sbin/php-fpm8.4 -t".to_owned()));

    let refused = php_config::set_extension(
        &f.pool,
        &layout,
        &runner,
        PhpVersion::Php84,
        PhpExtension::parse("nosuchmodule").unwrap(),
        true,
    )
    .await;
    assert!(matches!(
        refused,
        Err(php_config::PhpConfigError::ExtensionNotInstalled)
    ));
}

#[tokio::test]
async fn the_branches_found_on_the_server_are_written_for_the_panel() {
    let f = fixture(MockRunner::default()).await;
    put(&f.root, "usr/sbin/php-fpm8.3", "");
    put(&f.root, "usr/sbin/php-fpm8.0", "");
    f.versions.publish().await.unwrap();
    assert_eq!(
        store::installed(&f.pool).await.unwrap(),
        Some(vec![PhpVersion::Php80, PhpVersion::Php83])
    );
}
