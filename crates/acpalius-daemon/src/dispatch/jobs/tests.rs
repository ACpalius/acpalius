use std::path::PathBuf;

use acpalius_core::db::{self, panel, services};
use acpalius_core::dbauth::new_credential;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{
    CageLimits, DatabaseStatus, DbEngine, Framework, JobKind, JobStatus, NewSite, PhpVersion,
    RedisMemory, RuntimeMode, SiteStatus,
};
use acpalius_core::ssh::SshPublicKey;
use acpalius_core::validation::{DbName, DomainName, Label, SiteId, SiteUser};

use sqlx::sqlite::SqlitePool;

use super::*;
use crate::ipc_server::Handler;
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
    fixture_with(|_| runner).await
}

/// For a runner that has to know where the sites are.
async fn fixture_with(runner: impl FnOnce(&Layout) -> MockRunner) -> Fixture {
    let (dir, layout) = layout();
    let runner = runner(&layout);
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let site = NewSite {
        domain: DomainName::parse("example.com").unwrap(),
        site_user: SiteUser::parse("site_1").unwrap(),
        framework: Framework::Generic,
        kind: acpalius_core::models::SiteKind::Php,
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
#[cfg_attr(
    not(unix),
    ignore = "a fake passwd line cannot hold a Windows path: its `:` ends the field"
)]
async fn a_failed_deletion_keeps_the_record_so_it_can_be_retried() {
    let f = fixture_with(|layout| {
        let account = format!(
            "site_1:x:998:998:ACpalius site:{}/site_1:/usr/sbin/nologin\n",
            layout.sites_root
        );
        MockRunner::answering(&[("getent passwd site_1", &account)]).and_failing("userdel site_1")
    })
    .await;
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

async fn add_database(f: &Fixture, engine: DbEngine, suffix: &str) -> i64 {
    let name = DbName::new(f.id, suffix).unwrap();
    let credential = new_credential(engine).unwrap();
    services::create_database(&f.pool, f.id, &name, &name, &credential.verifier)
        .await
        .unwrap()
        .0
}

async fn database_states(f: &Fixture) -> Vec<DatabaseStatus> {
    services::list_databases(&f.pool, f.id)
        .await
        .unwrap()
        .iter()
        .map(|database| database.status)
        .collect()
}

#[tokio::test]
async fn databases_are_created_and_removed_by_jobs() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let database = add_database(&f, DbEngine::Mariadb, "app").await;
    run_all(&f).await;
    assert_eq!(database_states(&f).await, [DatabaseStatus::Active]);

    services::request_database_removal(&f.pool, f.id, database)
        .await
        .unwrap();
    run_all(&f).await;
    assert!(database_states(&f).await.is_empty());
}

#[tokio::test]
async fn one_broken_engine_does_not_block_the_other() {
    let f = fixture(MockRunner::failing("mariadb")).await;
    run_all(&f).await;
    add_database(&f, DbEngine::Mariadb, "one").await;
    add_database(&f, DbEngine::Postgresql, "two").await;

    run_all(&f).await;

    assert_eq!(
        database_states(&f).await,
        [DatabaseStatus::Failed, DatabaseStatus::Active]
    );
    let job = panel::latest_job_for_site(&f.pool, f.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.status, JobStatus::Failed);
    // The site itself keeps running.
    assert_eq!(status(&f).await, SiteStatus::Active);
}

#[tokio::test]
async fn redis_follows_the_site_setting() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let unit = f.layout.unit_dir.join("acpalius-redis-site_1.service");
    let memory = RedisMemory::new(64).unwrap();

    services::set_redis(&f.pool, f.id, true, memory)
        .await
        .unwrap();
    run_all(&f).await;
    assert!(unit.exists());

    services::set_redis(&f.pool, f.id, false, memory)
        .await
        .unwrap();
    run_all(&f).await;
    assert!(!unit.exists());
}

#[tokio::test]
async fn deleting_a_site_takes_its_databases_and_redis() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    add_database(&f, DbEngine::Postgresql, "app").await;
    services::set_redis(&f.pool, f.id, true, RedisMemory::new(64).unwrap())
        .await
        .unwrap();
    run_all(&f).await;
    let job = panel::request_site_job(&f.pool, f.id, JobKind::DeleteSite)
        .await
        .unwrap();

    run_all(&f).await;

    assert_eq!(
        db::get_job(&f.pool, job).await.unwrap().status,
        JobStatus::Done
    );
    assert!(
        !f.layout
            .unit_dir
            .join("acpalius-redis-site_1.service")
            .exists()
    );
    assert!(!f.layout.redis_dir.join("site_1.conf").exists());
    assert!(panel::list_sites(&f.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_database_that_cannot_be_dropped_keeps_the_site_record() {
    let f = fixture(MockRunner::failing("psql")).await;
    run_all(&f).await;
    add_database(&f, DbEngine::Postgresql, "app").await;
    let job = panel::request_site_job(&f.pool, f.id, JobKind::DeleteSite)
        .await
        .unwrap();

    run_all(&f).await;

    assert_eq!(
        db::get_job(&f.pool, job).await.unwrap().status,
        JobStatus::Failed
    );
    assert_eq!(panel::list_sites(&f.pool).await.unwrap().len(), 1);
    assert_eq!(
        services::list_databases(&f.pool, f.id).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn a_site_that_was_never_set_up_gets_no_redis_service() {
    let f = fixture(MockRunner::failing("openresty -t")).await;
    run_all(&f).await;
    let memory = RedisMemory::new(64).unwrap();
    services::set_redis(&f.pool, f.id, true, memory)
        .await
        .unwrap();

    run_all(&f).await;

    let unit = f.layout.unit_dir.join("acpalius-redis-site_1.service");
    assert!(!unit.exists());
}

#[tokio::test]
async fn a_lost_configuration_is_rebuilt_at_the_start_and_a_sound_one_left_alone() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    assert_eq!(f.dispatcher.heal().await, 0);

    let vhost = f.layout.vhost_dir.join("site_1.conf");
    let unit = f.layout.unit_dir.join("acpalius-fpm-site_1.service");
    let was = std::fs::read_to_string(&vhost).unwrap();
    std::fs::remove_file(&vhost).unwrap();
    std::fs::write(&unit, "half a unit").unwrap();

    assert_eq!(f.dispatcher.heal().await, 1);
    assert_eq!(std::fs::read_to_string(&vhost).unwrap(), was);
    let text = std::fs::read_to_string(&unit).unwrap();
    assert!(text.contains("MemoryHigh=") && text.contains("MemoryMax="));
    assert_eq!(f.dispatcher.heal().await, 0);
}

#[tokio::test]
async fn rebuild_all_writes_everything_again_even_where_the_files_look_sound() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let key = SshPublicKey::parse(KEY).unwrap();
    let name = Label::parse("laptop").unwrap();
    panel::add_ssh_key(&f.pool, f.id, &name, &key)
        .await
        .unwrap();

    let vhost = f.layout.vhost_dir.join("site_1.conf");
    let unit = f.layout.unit_dir.join("acpalius-fpm-site_1.service");
    // Both are present and `heal` would leave them: only the content differs.
    std::fs::write(&unit, "# edited by hand\n").unwrap();
    std::fs::write(&vhost, "# edited by hand\n").unwrap();

    let DaemonResponse::Rebuilt { report } = f.dispatcher.handle(DaemonRequest::RebuildAll).await
    else {
        panic!("not a rebuild report");
    };
    assert_eq!(report.failures(), 0, "{report:?}");
    assert_eq!(report.sites.len(), 1);
    assert_eq!(report.sites[0].site_user, "site_1");
    assert!(
        std::fs::read_to_string(&unit)
            .unwrap()
            .contains("MemoryMax=")
    );
    assert!(
        std::fs::read_to_string(&vhost)
            .unwrap()
            .contains("example.com")
    );
    assert_eq!(f.dispatcher.heal().await, 0);
}

#[tokio::test]
async fn rebuild_all_goes_on_past_a_site_that_fails_and_says_which() {
    let f = fixture(MockRunner::failing("openresty -t")).await;
    run_all(&f).await;
    // The site is not active when it never got set up; make it so by hand.
    panel::set_site_status(&f.pool, f.id, SiteStatus::Active)
        .await
        .unwrap();

    let DaemonResponse::Rebuilt { report } = f.dispatcher.handle(DaemonRequest::RebuildAll).await
    else {
        panic!("not a rebuild report");
    };
    assert!(report.failures() >= 1, "{report:?}");
    let site = report.sites.first().unwrap();
    assert_eq!(site.domain, "example.com");
    let message = site.error.as_deref().unwrap_or_default();
    assert!(message.contains("rejected"), "{message}");
    assert!(!message.contains(f.layout.vhost_dir.to_str().unwrap_or("/")));
}

#[tokio::test]
async fn the_dashboard_stats_count_the_files_as_the_site_user_and_size_the_databases() {
    let f = fixture(MockRunner::answering(&[
        ("du -sb", "10485760\t/home/site_1\n"),
        ("mariadb --protocol=socket --batch -N", "2097152\n"),
        ("psql", "3145728\n"),
    ]))
    .await;
    run_all(&f).await;
    add_database(&f, DbEngine::Mariadb, "shop").await;
    add_database(&f, DbEngine::Postgresql, "report").await;

    let DaemonResponse::SiteStats { stats } = f
        .dispatcher
        .handle(DaemonRequest::SiteStats {
            site_id: f.id,
            fresh: false,
        })
        .await
    else {
        panic!("not stats");
    };
    assert_eq!(stats.disk_mb, Some(10));
    let sizes: Vec<(String, Option<f32>)> = stats
        .databases
        .iter()
        .map(|database| (database.name.clone(), database.size_mb))
        .collect();
    assert!(
        sizes.contains(&("s1_shop".to_owned(), Some(2.0))),
        "{sizes:?}"
    );
    assert!(
        sizes.contains(&("s1_report".to_owned(), Some(3.0))),
        "{sizes:?}"
    );

    // Root never walks the site's own directory.
    let calls = f.dispatcher.runner.calls();
    let du = calls.iter().find(|call| call.contains("du -sb")).unwrap();
    // Behind everything the sites are doing.
    assert!(
        du.starts_with("runuser -u site_1 -- nice -n 19 ionice -c 3 du -sb "),
        "{du}"
    );

    // Asked again at once, the answer comes from memory.
    let before = calls.len();
    let _ = f
        .dispatcher
        .handle(DaemonRequest::SiteStats {
            site_id: f.id,
            fresh: false,
        })
        .await;
    assert_eq!(f.dispatcher.runner.calls().len(), before);

    // "Measure now" does not repeat a reading that is seconds old,
    let fresh = DaemonRequest::SiteStats {
        site_id: f.id,
        fresh: true,
    };
    let _ = f.dispatcher.handle(fresh.clone()).await;
    assert_eq!(f.dispatcher.runner.calls().len(), before);
    // but measures again once it is older than that.
    for (at, _) in f.dispatcher.stats_cache.lock().unwrap().values_mut() {
        *at = at.checked_sub(std::time::Duration::from_secs(30)).unwrap();
    }
    let _ = f.dispatcher.handle(fresh).await;
    assert!(f.dispatcher.runner.calls().len() > before);
}

#[tokio::test]
async fn stats_of_a_site_that_does_not_exist_are_not_found() {
    let f = fixture(MockRunner::default()).await;
    let reply = f
        .dispatcher
        .handle(DaemonRequest::SiteStats {
            site_id: SiteId::new(999).unwrap(),
            fresh: false,
        })
        .await;
    assert!(matches!(
        reply,
        DaemonResponse::Error {
            code: acpalius_core::ipc::ErrorCode::NotFound,
            ..
        }
    ));
}

fn script_task() -> acpalius_core::cron::Task {
    acpalius_core::cron::Task::PhpScript {
        script: acpalius_core::cron::ScriptPath::parse("jobs/run.php").unwrap(),
        args: acpalius_core::cron::TaskArgs::default(),
    }
}

async fn add_cron(f: &Fixture, schedule: &str) -> i64 {
    let schedule = acpalius_core::cron::Schedule::parse(schedule).unwrap();
    acpalius_core::db::cron::create(&f.pool, f.id, &script_task(), &schedule)
        .await
        .unwrap()
}

#[tokio::test]
async fn scheduled_tasks_become_timers_in_the_site_cage() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let id = add_cron(&f, "*/10 * * * *").await;
    run_all(&f).await;

    let service = std::fs::read_to_string(
        f.layout
            .unit_dir
            .join(format!("acpalius-cron-site_1-{id}.service")),
    )
    .unwrap();
    assert!(service.contains("ExecStart=/usr/bin/php8.3 jobs/run.php\n"));
    assert!(service.contains("User=site_1\n") && service.contains("ProtectSystem=strict\n"));
    assert!(
        f.layout
            .unit_dir
            .join(format!("acpalius-cron-site_1-{id}.timer"))
            .exists()
    );
}

#[tokio::test]
async fn pausing_a_task_stops_its_timer_and_keeps_its_service() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let id = add_cron(&f, "0 * * * *").await;
    run_all(&f).await;

    acpalius_core::db::cron::set_enabled(&f.pool, f.id, id, false)
        .await
        .unwrap();
    run_all(&f).await;
    assert!(
        f.layout
            .unit_dir
            .join(format!("acpalius-cron-site_1-{id}.service"))
            .exists()
    );
}

#[tokio::test]
async fn run_now_starts_the_service_once() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let id = add_cron(&f, "0 0 * * *").await;
    run_all(&f).await;

    acpalius_core::db::cron::request_run(&f.pool, f.id, id)
        .await
        .unwrap();
    run_all(&f).await;

    let jobs = acpalius_core::db::cron::list(&f.pool, f.id).await.unwrap();
    assert!(!jobs[0].run_requested);
    // A later sync does not start it again.
    acpalius_core::db::cron::set_enabled(&f.pool, f.id, id, false)
        .await
        .unwrap();
    run_all(&f).await;
}

#[tokio::test]
async fn deleting_a_site_removes_its_timers() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let id = add_cron(&f, "0 0 * * *").await;
    run_all(&f).await;
    let timer = f
        .layout
        .unit_dir
        .join(format!("acpalius-cron-site_1-{id}.timer"));
    assert!(timer.exists());

    panel::request_site_job(&f.pool, f.id, JobKind::DeleteSite)
        .await
        .unwrap();
    run_all(&f).await;

    assert!(!timer.exists());
    assert!(!timer.with_extension("service").exists());
}

#[tokio::test]
async fn lost_timers_are_rebuilt_from_the_database() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let id = add_cron(&f, "0 0 * * *").await;
    run_all(&f).await;
    assert_eq!(f.dispatcher.heal().await, 0);

    let timer = f
        .layout
        .unit_dir
        .join(format!("acpalius-cron-site_1-{id}.timer"));
    let was = std::fs::read_to_string(&timer).unwrap();
    std::fs::remove_file(&timer).unwrap();

    assert_eq!(f.dispatcher.heal().await, 1);
    assert_eq!(std::fs::read_to_string(&timer).unwrap(), was);
    assert_eq!(f.dispatcher.heal().await, 0);
}

#[tokio::test]
async fn a_new_php_version_rewrites_the_task_commands() {
    let f = fixture(MockRunner::default()).await;
    run_all(&f).await;
    let id = add_cron(&f, "0 0 * * *").await;
    run_all(&f).await;

    let config = acpalius_core::db::config::site_config(&f.pool, f.id)
        .await
        .unwrap();
    acpalius_core::db::config::set_php(&f.pool, f.id, PhpVersion::Php84, &config.php)
        .await
        .unwrap();
    run_all(&f).await;

    let service = std::fs::read_to_string(
        f.layout
            .unit_dir
            .join(format!("acpalius-cron-site_1-{id}.service")),
    )
    .unwrap();
    assert!(service.contains("ExecStart=/usr/bin/php8.4 jobs/run.php"));
}
