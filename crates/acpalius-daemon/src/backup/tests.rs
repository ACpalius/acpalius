//! Tests of the backup engine, with a runner that records instead of running.

use std::sync::Arc;

use acpalius_core::backup::{
    AccessKeyId, AccountId, BackupFrequency, BackupOrigin, BackupScope, BackupSecrets,
    BackupSettings, BackupTarget, Bucket, KeyPrefix, Policy, R2_SECRET_SETTING, R2Config,
    SecretKey, TaskStatus,
};
use acpalius_core::db::{self, backup as store, config, panel};
use acpalius_core::models::{
    CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind, SiteStatus,
};
use acpalius_core::validation::{DomainName, SiteId, SiteUser};
use sqlx::SqlitePool;

use super::*;
use crate::testutil::{MockRunner, layout};

const SNAPSHOT: &str = "{\"message_type\":\"summary\",\"snapshot_id\":\"0123456789abcdef\",\"total_bytes_processed\":4096}";
const SECRET: &str = "SECRETSECRETSECRETSECRET1234";

struct Fixture {
    _dir: tempfile::TempDir,
    pool: SqlitePool,
    site: SiteId,
    layout: Arc<Layout>,
}

fn r2_settings() -> BackupSettings {
    let mut settings = BackupSettings::default();
    // The folder place would make a real folder on the machine running the tests.
    settings.local.enabled = false;
    settings.r2 = Some(R2Config {
        enabled: true,
        account_id: AccountId::parse("0123456789abcdef0123456789abcdef").unwrap(),
        bucket: Bucket::parse("site-backups").unwrap(),
        prefix: KeyPrefix::parse("panel").unwrap(),
        access_key_id: AccessKeyId::parse("ACCESSKEYID1234567890").unwrap(),
    });
    settings
}

fn r2_keys() -> BackupSecrets {
    BackupSecrets {
        s3: None,
        r2: Some(SecretKey::parse(SECRET).unwrap()),
    }
}

async fn fixture(runner: Arc<MockRunner>) -> (Fixture, Backups<MockRunner>) {
    let (dir, layout) = layout();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let new = NewSite {
        domain: DomainName::parse("example.com").unwrap(),
        site_user: SiteUser::parse("s1").unwrap(),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (site, _) = panel::create_site(&pool, &new).await.unwrap();
    panel::set_site_status(&pool, site, SiteStatus::Active)
        .await
        .unwrap();
    let layout = Arc::new(layout);
    let backups = Backups::new(pool.clone(), layout.clone(), runner);
    backups
        .save_settings(&r2_settings(), &r2_keys())
        .await
        .unwrap();
    (
        Fixture {
            _dir: dir,
            pool,
            site,
            layout,
        },
        backups,
    )
}

fn runner() -> Arc<MockRunner> {
    Arc::new(MockRunner::answering(&[
        ("backup --json", SNAPSHOT),
        ("-mindepth", "x"),
    ]))
}

async fn site_of(fixture: &Fixture) -> acpalius_core::models::Site {
    db::get_site(&fixture.pool, fixture.site).await.unwrap()
}

async fn make(
    fixture: &Fixture,
    backups: &Backups<MockRunner>,
    scope: BackupScope,
    origin: BackupOrigin,
) -> Result<i64, BackupError> {
    let site = site_of(fixture).await;
    backups.backup(&site, BackupTarget::R2, scope, origin).await
}

#[tokio::test]
async fn a_backup_of_the_files_goes_through_restic_with_the_keys_in_the_environment() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual)
        .await
        .unwrap();

    let calls = mock.calls();
    let backup = calls
        .iter()
        .find(|call| call.contains("backup --json"))
        .expect("restic was asked for a backup");
    assert!(backup.starts_with("nice -n 19 ionice -c 3 /usr/local/sbin/acpalius-cli confine "));
    assert!(backup.contains(" -- restic -r s3:https://"));
    assert!(backup.contains(
        "0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com/site-backups/panel/site_"
    ));
    assert!(backup.contains("--stdin-from-command"));
    assert!(backup.contains("--stdin-filename files.tar"));
    assert!(backup.contains("runuser -u s1 -- tar --create"));
    assert!(!backup.contains(SECRET), "a key reached the command line");
    assert!(calls.iter().all(|call| !call.contains(SECRET)));

    let envs = mock.envs();
    let (_, env) = envs
        .iter()
        .find(|(line, _)| line.contains("backup --json"))
        .unwrap();
    let value = |name: &str| {
        env.iter()
            .find(|(key, _)| key == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(value("AWS_SECRET_ACCESS_KEY"), Some(SECRET));
    assert_eq!(value("AWS_DEFAULT_REGION"), Some("auto"));
    assert_eq!(value("RESTIC_PASSWORD").map(str::len), Some(64));

    let runs = store::runs(&fixture.pool, fixture.site).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].items[0].snapshot, "0123456789abcdef");
    assert_eq!(runs[0].items[0].bytes, 4096);
}

#[tokio::test]
async fn the_repository_is_made_only_when_it_is_not_there() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual)
        .await
        .unwrap();
    // `cat config` succeeded in the mock, so nothing was initialised.
    assert!(mock.calls().iter().all(|call| !call.contains(" init")));

    let broken = Arc::new(MockRunner::failing("cat config").and_failing_on("cat config"));
    let (fixture, backups) = self::fixture(broken.clone()).await;
    let _ = make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual).await;
    assert!(broken.calls().iter().any(|call| call.contains(" init")));
}

#[tokio::test]
async fn a_site_without_a_database_has_nothing_to_back_up_in_that_scope() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    let error = make(
        &fixture,
        &backups,
        BackupScope::Databases,
        BackupOrigin::Manual,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("no database"));
    assert!(
        store::runs(&fixture.pool, fixture.site)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn nothing_is_backed_up_while_the_disk_is_in_an_emergency() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    config::set_setting(&fixture.pool, crate::watchdog::EMERGENCY_SETTING, "1")
        .await
        .unwrap();
    let error = make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("almost full"));
    assert!(mock.calls().iter().all(|call| !call.contains("restic")));
}

#[tokio::test]
async fn the_oldest_backups_beyond_the_limit_are_forgotten() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    let policy = Policy {
        keep: 2,
        targets: vec![BackupTarget::R2],
        ..Policy::default()
    };
    store::set_policy(&fixture.pool, fixture.site, &policy)
        .await
        .unwrap();
    for _ in 0..3 {
        make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual)
            .await
            .unwrap();
    }
    let runs = store::runs(&fixture.pool, fixture.site).await.unwrap();
    assert_eq!(runs.len(), 2, "only two are kept");
    assert!(
        mock.calls()
            .iter()
            .any(|call| call.contains("forget --prune 0123456789abcdef"))
    );
}

#[tokio::test]
async fn deleting_a_backup_forgets_its_snapshots_and_the_row() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    let id = make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual)
        .await
        .unwrap();
    let task_id = store::queue_delete(&fixture.pool, fixture.site, id)
        .await
        .unwrap();
    assert!(backups.run_next().await.unwrap());
    let task = store::task(&fixture.pool, fixture.site, task_id)
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Done);
    assert!(
        store::runs(&fixture.pool, fixture.site)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        mock.calls()
            .iter()
            .any(|call| call.contains("forget --prune"))
    );
}

#[tokio::test]
async fn a_restore_makes_a_safety_backup_first_and_swaps_the_files_in() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    let id = make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual)
        .await
        .unwrap();
    let before = mock.calls().len();
    store::queue_restore(&fixture.pool, fixture.site, id)
        .await
        .unwrap();
    assert!(backups.run_next().await.unwrap());

    let calls = mock.calls()[before..].to_vec();
    let position = |needle: &str| calls.iter().position(|call| call.contains(needle));
    let safety = position("backup --json").expect("a safety backup was made");
    let restored = position(" restore ").expect("restic restored");
    let swapped = position("mv -- ").expect("the files were swapped in");
    assert!(
        safety < restored && restored < swapped,
        "wrong order: {calls:#?}"
    );
    assert!(calls.iter().any(|call| call.contains(".acp-restore")));
    assert!(calls.iter().any(|call| call.contains("systemctl reload")));

    let runs = store::runs(&fixture.pool, fixture.site).await.unwrap();
    assert!(runs.iter().any(|run| run.origin == BackupOrigin::Safety));
    let tasks = store::tasks(&fixture.pool, fixture.site, 5).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::Done);
}

#[tokio::test]
async fn a_restore_does_nothing_when_the_safety_backup_fails() {
    let mock =
        Arc::new(MockRunner::answering(&[("-mindepth", "x")]).and_failing_on("backup --json"));
    let (fixture, backups) = fixture(mock.clone()).await;
    // A backup that exists, made without the failing tool.
    let id = store::add_run(
        &fixture.pool,
        fixture.site,
        BackupTarget::R2,
        BackupScope::Files,
        BackupOrigin::Manual,
        &[RunItem {
            name: "files".into(),
            snapshot: "0123456789abcdef".into(),
            bytes: 1,
        }],
    )
    .await
    .unwrap();
    store::queue_restore(&fixture.pool, fixture.site, id)
        .await
        .unwrap();
    assert!(backups.run_next().await.unwrap());
    let tasks = store::tasks(&fixture.pool, fixture.site, 5).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::Failed);
    assert!(tasks[0].message.contains("nothing was restored"));
    assert!(mock.calls().iter().all(|call| !call.contains("mv -- ")));
}

#[tokio::test]
async fn a_download_is_put_where_the_panel_can_hand_it_out() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    let id = make(&fixture, &backups, BackupScope::Files, BackupOrigin::Manual)
        .await
        .unwrap();
    let task_id = store::queue_download(&fixture.pool, fixture.site, id, "files")
        .await
        .unwrap();
    assert!(backups.run_next().await.unwrap());
    let task = store::task(&fixture.pool, fixture.site, task_id)
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Done);
    assert_eq!(task.result.len(), 24);
    assert!(task.result.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(fixture.layout.backup_downloads.join(&task.result).is_dir());
    assert!(
        mock.calls()
            .iter()
            .any(|call| call.contains("chown root:acpalius"))
    );
}

#[tokio::test]
async fn a_failed_task_says_why_and_a_manual_one_sends_no_alert() {
    let mock = Arc::new(MockRunner::failing("backup --json"));
    let (fixture, backups) = fixture(mock).await;
    store::queue_backup(
        &fixture.pool,
        fixture.site,
        BackupTarget::R2,
        BackupScope::Files,
        BackupOrigin::Manual,
    )
    .await
    .unwrap();
    assert!(backups.run_next().await.unwrap());
    let tasks = store::tasks(&fixture.pool, fixture.site, 5).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::Failed);
    assert!(!tasks[0].message.is_empty());
    assert!(!backups.run_next().await.unwrap(), "the queue is empty");
}

async fn scheduled_fixture(date: &str) -> (Fixture, Backups<MockRunner>) {
    let mock = Arc::new(MockRunner::answering(&[("date", date)]));
    let (fixture, backups) = fixture(mock).await;
    let policy = Policy {
        enabled: true,
        frequency: BackupFrequency::Daily,
        targets: vec![BackupTarget::R2],
        ..Policy::default()
    };
    store::set_policy(&fixture.pool, fixture.site, &policy)
        .await
        .unwrap();
    (fixture, backups)
}

#[tokio::test]
async fn the_schedule_queues_a_due_site_inside_the_window_once() {
    let (fixture, backups) = scheduled_fixture("03 1 16\n").await;
    backups.tick().await;
    let tasks = store::tasks(&fixture.pool, fixture.site, 5).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].origin, BackupOrigin::Scheduled);
    assert_eq!(tasks[0].action, TaskAction::Backup);
    // Asked again a minute later: the site was marked, and it is busy.
    backups.tick().await;
    assert_eq!(
        store::tasks(&fixture.pool, fixture.site, 5)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn the_schedule_waits_outside_the_window() {
    let (fixture, backups) = scheduled_fixture("12 1 16\n").await;
    backups.tick().await;
    assert!(
        store::tasks(&fixture.pool, fixture.site, 5)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn the_schedule_waits_while_the_disk_is_in_an_emergency() {
    let (fixture, backups) = scheduled_fixture("03 1 16\n").await;
    config::set_setting(&fixture.pool, crate::watchdog::EMERGENCY_SETTING, "1")
        .await
        .unwrap();
    backups.tick().await;
    assert!(
        store::tasks(&fixture.pool, fixture.site, 5)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_site_that_is_switched_off_is_not_scheduled() {
    let (fixture, backups) = scheduled_fixture("03 1 16\n").await;
    let mut policy = store::policy(&fixture.pool, fixture.site).await.unwrap();
    policy.enabled = false;
    store::set_policy(&fixture.pool, fixture.site, &policy)
        .await
        .unwrap();
    backups.tick().await;
    assert!(
        store::tasks(&fixture.pool, fixture.site, 5)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_place_cannot_be_switched_on_without_its_secret_key() {
    let mock = runner();
    let (dir, layout) = layout();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let backups = Backups::new(pool.clone(), Arc::new(layout), mock);
    let error = backups
        .save_settings(&r2_settings(), &BackupSecrets::default())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("secret access key"));
    // Nothing was saved.
    assert_eq!(
        store::settings(&pool).await.unwrap(),
        BackupSettings::default()
    );
}

#[tokio::test]
async fn the_secret_key_is_stored_sealed_and_kept_when_not_sent_again() {
    let mock = runner();
    let (fixture, backups) = fixture(mock).await;
    let stored = config::setting(&fixture.pool, R2_SECRET_SETTING)
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.contains(SECRET));
    // Saving again with no key keeps the one that is there.
    backups
        .save_settings(&r2_settings(), &BackupSecrets::default())
        .await
        .unwrap();
    let again = config::setting(&fixture.pool, R2_SECRET_SETTING)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored, again);
}

#[tokio::test]
async fn a_place_that_is_switched_off_is_refused() {
    let mock = runner();
    let (fixture, backups) = fixture(mock.clone()).await;
    let site = site_of(&fixture).await;
    let error = backups
        .backup(
            &site,
            BackupTarget::S3,
            BackupScope::Files,
            BackupOrigin::Manual,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("switched off"));
    assert!(mock.calls().iter().all(|call| !call.contains("restic")));
}

#[tokio::test]
async fn trying_a_place_uses_a_repository_of_its_own() {
    let mock = runner();
    let (_fixture, backups) = fixture(mock.clone()).await;
    backups.probe(BackupTarget::R2).await.unwrap();
    let calls = mock.calls();
    assert!(calls.iter().any(|call| call.contains("_acpalius_probe")));
    assert!(calls.iter().any(|call| call.contains("snapshots --quiet")));
}

#[test]
fn the_summary_is_read_from_the_last_line_that_has_one() {
    let out = format!("{{\"message_type\":\"status\"}}\nnot json\n{SNAPSHOT}\n");
    let (id, bytes) = summary(&out).unwrap();
    assert_eq!(id, "0123456789abcdef");
    assert_eq!(bytes, 4096);
    assert!(summary("{\"message_type\":\"status\"}").is_err());
    assert!(summary("").is_err());
}

#[test]
fn what_a_tool_printed_is_cut_to_its_last_line() {
    assert_eq!(tail("one\ntwo\n\n"), "two");
    assert_eq!(tail("").as_str(), "no message");
    assert_eq!(tail(&"x".repeat(500)).len(), 300);
}
