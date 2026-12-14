use std::path::PathBuf;

use acpalius_core::db::{self, panel};
use acpalius_core::models::{
    CageLimits, Framework, JobKind, JobStatus, NewSite, PhpVersion, RuntimeMode, SiteStatus,
};
use acpalius_core::ssh::SshPublicKey;
use acpalius_core::validation::{DomainName, Label, SiteId};

use sqlx::sqlite::SqlitePool;

use super::*;
use crate::layout::Layout;
use crate::testutil::{MockRunner, layout};

const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAQtLgrE26OJTz5p6hC/Ysl9wfyWuNOA+ti4leqDfu5v";

struct Fixture {
    _dir: tempfile::TempDir,
    layout: Layout,
    pool: SqlitePool,
    dispatcher: Dispatcher<MockRunner>,
    id: SiteId,
    job: i64,
}

async fn fixture(runner: MockRunner) -> Fixture {
    let (dir, layout) = layout();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let site = NewSite {
        domain: DomainName::parse("example.com").unwrap(),
        framework: Framework::Generic,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (id, job) = panel::create_site(&pool, &site).await.unwrap();
    let dispatcher = Dispatcher::new(pool.clone(), layout.clone(), runner);
    Fixture {
        _dir: dir,
        layout,
        pool,
        dispatcher,
        id,
        job,
    }
}

async fn run_all(fixture: &Fixture) {
    while fixture.dispatcher.run_next_job().await.unwrap() {}
}

async fn status(fixture: &Fixture) -> SiteStatus {
    db::get_site(&fixture.pool, fixture.id)
        .await
        .unwrap()
        .status
}

#[tokio::test]
async fn provisioning_builds_the_site_and_marks_it_active() {
    let f = fixture(MockRunner::default()).await;
    assert!(f.dispatcher.run_next_job().await.unwrap());
    assert!(!f.dispatcher.run_next_job().await.unwrap());

    assert_eq!(
        db::get_job(&f.pool, f.job).await.unwrap().status,
        JobStatus::Done
    );
    assert_eq!(status(&f).await, SiteStatus::Active);
    assert!(f.layout.vhost_dir.join("site_1.conf").exists());
    assert!(
        f.layout
            .unit_dir
            .join("acpalius-fpm-site_1.service")
            .exists()
    );
    assert!(f.layout.ssh_keys_dir.join("site_1").exists());
}

#[tokio::test]
async fn a_failed_provisioning_marks_the_site_failed() {
    let f = fixture(MockRunner::failing("openresty -t")).await;
    run_all(&f).await;

    let job = db::get_job(&f.pool, f.job).await.unwrap();
    assert_eq!(job.status, JobStatus::Failed);
    assert_eq!(job.log_output, "openresty rejected the new configuration");
    assert_eq!(status(&f).await, SiteStatus::Failed);
}

#[tokio::test]
async fn key_changes_reach_the_key_file() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let key = SshPublicKey::parse(KEY).unwrap();
    panel::add_ssh_key(&f.pool, f.id, &Label::parse("laptop").unwrap(), &key)
        .await
        .unwrap();

    run_all(&f).await;

    let text = std::fs::read_to_string(f.layout.ssh_keys_dir.join("site_1")).unwrap();
    assert!(text.lines().any(|line| line == KEY));
}

#[tokio::test]
async fn deletion_removes_every_trace_of_the_site() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let job = panel::request_site_job(&f.pool, f.id, JobKind::DeleteSite)
        .await
        .unwrap();

    run_all(&f).await;

    assert_eq!(
        db::get_job(&f.pool, job).await.unwrap().status,
        JobStatus::Done
    );
    assert!(panel::list_sites(&f.pool).await.unwrap().is_empty());
    for gone in [
        f.layout.vhost_dir.join("site_1.conf"),
        f.layout.unit_dir.join("acpalius-fpm-site_1.service"),
        f.layout.pool_dir.join("site_1.conf"),
        f.layout.ssh_keys_dir.join("site_1"),
        PathBuf::from(f.layout.web_log_dir(f.id)),
    ] {
        assert!(!gone.exists(), "{}", gone.display());
    }
}

#[tokio::test]
async fn a_failed_deletion_keeps_the_record_so_it_can_be_retried() {
    let f = fixture(MockRunner::failing_exactly("userdel site_1")).await;
    run_all(&f).await;
    let job = panel::request_site_job(&f.pool, f.id, JobKind::DeleteSite)
        .await
        .unwrap();

    run_all(&f).await;

    assert_eq!(
        db::get_job(&f.pool, job).await.unwrap().status,
        JobStatus::Failed
    );
    assert_eq!(panel::list_sites(&f.pool).await.unwrap().len(), 1);
}

#[tokio::test]
async fn unknown_jobs_and_forged_payloads_fail() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    for (kind, payload) in [
        ("run_shell", r#"{"site_id":1}"#),
        ("provision_site", r#"{"site_id":1,"command":"id"}"#),
        ("delete_site", r#"{"site_id":"../.."}"#),
    ] {
        let job = db::enqueue_job(&f.pool, kind, payload).await.unwrap();
        run_all(&f).await;
        let job = db::get_job(&f.pool, job).await.unwrap();
        assert_eq!(job.status, JobStatus::Failed, "{kind} {payload}");
    }
    assert_eq!(panel::list_sites(&f.pool).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_worker_resumes_interrupted_jobs_and_stops_on_request() {
    let f = fixture(MockRunner::default()).await;
    db::claim_next_job(&f.pool).await.unwrap();

    f.dispatcher
        .work(async {
            while db::get_job(&f.pool, f.job).await.unwrap().status != JobStatus::Done {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await;

    assert_eq!(status(&f).await, SiteStatus::Active);
}
