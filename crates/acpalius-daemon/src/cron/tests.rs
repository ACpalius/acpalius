#![allow(clippy::unwrap_used)]

use acpalius_core::cron::{ConsoleCommand, Schedule, ScriptPath, Task, TaskArgs};
use acpalius_core::models::Framework;
use acpalius_core::validation::SiteId;

use super::*;
use crate::testutil::{MockRunner, layout, site};

fn job(id: i64, task: Task, schedule: &str, enabled: bool) -> CronJob {
    CronJob {
        id,
        site_id: SiteId::new(1).unwrap(),
        task,
        schedule: Schedule::parse(schedule).unwrap(),
        enabled,
        run_requested: false,
    }
}

fn script() -> Task {
    Task::PhpScript {
        script: ScriptPath::parse("jobs/run.php").unwrap(),
        args: TaskArgs::parse("--fast x=1").unwrap(),
    }
}

fn manager(layout: &Layout, runner: MockRunner) -> (CronManager<MockRunner>, Arc<MockRunner>) {
    let runner = Arc::new(runner);
    (
        CronManager::new(Arc::new(layout.clone()), runner.clone()),
        runner,
    )
}

fn has_line(text: &str, line: &str) {
    assert!(
        text.lines().any(|l| l == line),
        "{line:?} missing in:\n{text}"
    );
}

fn calls(runner: &MockRunner, needle: &str) -> usize {
    runner
        .calls()
        .iter()
        .filter(|call| call.contains(needle))
        .count()
}

#[test]
fn the_service_carries_the_same_cage_as_the_site() {
    let site = site(Framework::Generic);
    let layout = Layout::default();
    let text = render_service(&layout, &site, &job(7, script(), "*/5 * * * *", true)).unwrap();
    for line in [
        "Type=oneshot",
        "User=site_1",
        "Group=site_1",
        "WorkingDirectory=/home/site_1/htdocs/app.example.com",
        "ExecStart=/usr/bin/php8.3 jobs/run.php --fast x=1",
        "Environment=PHP_INI_SCAN_DIR=:/etc/php/8.3/acpalius-cron",
        "SocketBindDeny=any",
        "TimeoutStartSec=300",
        "ProtectSystem=strict",
        "PrivateTmp=true",
        "NoNewPrivileges=true",
        "TemporaryFileSystem=/home:ro,nosuid,nodev,noexec,mode=0555",
        "BindPaths=/home/site_1",
        "PrivateDevices=true",
        "ReadWritePaths=/home/site_1/htdocs /home/site_1/tmp /home/site_1/logs",
        "SystemCallFilter=@system-service",
        "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6",
        "MemoryHigh=461M",
        "MemoryMax=512M",
        "CPUQuota=150%",
        "TasksMax=64",
    ] {
        has_line(&text, line);
    }
    // Nothing that starts a shell, and no way to run as someone else.
    for forbidden in [
        "sh -c",
        "bash",
        "User=root",
        "ExecStartPre",
        "EnvironmentFile",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn each_kind_of_task_has_its_own_command_line() {
    let layout = Layout::default();
    let laravel = site(Framework::Laravel);
    let text = render_service(
        &layout,
        &laravel,
        &job(1, Task::LaravelSchedule, "* * * * *", true),
    )
    .unwrap();
    has_line(&text, "ExecStart=/usr/bin/php8.3 artisan schedule:run");

    let symfony = site(Framework::Symfony);
    let console = Task::SymfonyConsole {
        command: ConsoleCommand::parse("app:report").unwrap(),
        args: TaskArgs::parse("--daily").unwrap(),
    };
    let text = render_service(&layout, &symfony, &job(2, console, "0 3 * * *", true)).unwrap();
    has_line(
        &text,
        "ExecStart=/usr/bin/php8.3 bin/console app:report --daily",
    );
}

#[test]
fn a_task_for_another_framework_is_not_rendered() {
    let layout = Layout::default();
    let result = render_service(
        &layout,
        &site(Framework::Symfony),
        &job(1, Task::LaravelSchedule, "* * * * *", true),
    );
    assert!(matches!(result, Err(ApplyError::Unsupported(_))));
}

#[test]
fn the_timer_uses_the_translated_schedule() {
    let text = render_timer(
        &site(Framework::Generic),
        &job(7, script(), "0 6 * * 1-5", true),
    )
    .unwrap();
    has_line(&text, "OnCalendar=Mon,Tue,Wed,Thu,Fri *-*-* 6:0:00");
    has_line(&text, "Unit=acpalius-cron-site_1-7.service");
    has_line(&text, "WantedBy=timers.target");
    has_line(&text, "Persistent=false");
}

#[tokio::test]
async fn syncing_installs_verifies_and_enables() {
    let (dir, layout) = layout();
    let (manager, runner) = manager(&layout, MockRunner::default());
    let site = site(Framework::Generic);
    let jobs = [
        job(1, script(), "*/5 * * * *", true),
        job(2, script(), "0 0 * * *", false),
    ];

    manager.sync(&site, &jobs).await.unwrap();

    for name in [
        "acpalius-cron-site_1-1.service",
        "acpalius-cron-site_1-1.timer",
        "acpalius-cron-site_1-2.service",
        "acpalius-cron-site_1-2.timer",
    ] {
        assert!(layout.unit_dir.join(name).exists(), "{name}");
        assert!(!layout.unit_dir.join(format!("{name}.bak")).exists());
    }
    assert_eq!(calls(&runner, "systemd-analyze verify"), 2);
    assert_eq!(calls(&runner, "systemctl daemon-reload"), 1);
    let all = runner.calls();
    assert!(all.contains(&"systemctl enable --now acpalius-cron-site_1-1.timer".to_owned()));
    assert!(all.contains(&"systemctl disable --now acpalius-cron-site_1-2.timer".to_owned()));
    // Staged files are not left behind.
    let stage = layout.unit_dir.join(".acpalius-stage");
    assert_eq!(std::fs::read_dir(stage).unwrap().count(), 0);
    drop(dir);
}

#[tokio::test]
async fn a_second_sync_of_the_same_tasks_changes_nothing() {
    let (_dir, layout) = layout();
    let (manager, runner) = manager(&layout, MockRunner::default());
    let site = site(Framework::Generic);
    let jobs = [job(1, script(), "*/5 * * * *", true)];
    manager.sync(&site, &jobs).await.unwrap();
    assert!(manager.is_current(&site, &jobs).unwrap());

    manager.sync(&site, &jobs).await.unwrap();
    assert_eq!(calls(&runner, "systemd-analyze"), 1);
    assert_eq!(calls(&runner, "daemon-reload"), 1);
}

#[tokio::test]
async fn tasks_that_are_gone_lose_their_units() {
    let (_dir, layout) = layout();
    let (manager, runner) = manager(&layout, MockRunner::default());
    let site = site(Framework::Generic);
    let both = [
        job(1, script(), "*/5 * * * *", true),
        job(2, script(), "0 0 * * *", true),
    ];
    manager.sync(&site, &both).await.unwrap();

    manager.sync(&site, &both[..1]).await.unwrap();
    assert!(
        layout
            .unit_dir
            .join("acpalius-cron-site_1-1.timer")
            .exists()
    );
    for gone in [
        "acpalius-cron-site_1-2.timer",
        "acpalius-cron-site_1-2.service",
    ] {
        assert!(!layout.unit_dir.join(gone).exists(), "{gone}");
    }
    let all = runner.calls();
    let disable = all
        .iter()
        .position(|call| call == "systemctl disable --now acpalius-cron-site_1-2.timer")
        .unwrap();
    let reload = all
        .iter()
        .rposition(|call| call == "systemctl daemon-reload")
        .unwrap();
    assert!(disable < reload);
    assert!(manager.is_current(&site, &both[..1]).unwrap());
    assert!(!manager.is_current(&site, &both).unwrap());
}

#[tokio::test]
async fn units_of_other_accounts_are_left_alone() {
    let (_dir, layout) = layout();
    let (manager, _runner) = manager(&layout, MockRunner::default());
    let site = site(Framework::Generic);
    // Another site whose name starts the same way, and one that is not a task.
    for name in [
        "acpalius-cron-site_10-1.timer",
        "acpalius-cron-site_1-x.timer",
        "acpalius-cron-site_1-.timer",
        "acpalius-fpm-site_1.service",
    ] {
        std::fs::write(layout.unit_dir.join(name), "other").unwrap();
    }
    manager.sync(&site, &[]).await.unwrap();
    for name in [
        "acpalius-cron-site_10-1.timer",
        "acpalius-cron-site_1-x.timer",
        "acpalius-cron-site_1-.timer",
        "acpalius-fpm-site_1.service",
    ] {
        assert!(layout.unit_dir.join(name).exists(), "{name}");
    }
    assert!(manager.is_current(&site, &[]).unwrap());
}

#[tokio::test]
async fn a_unit_systemd_rejects_is_never_installed() {
    let (_dir, layout) = layout();
    let (manager, runner) = manager(&layout, MockRunner::failing("systemd-analyze"));
    let site = site(Framework::Generic);
    let result = manager
        .sync(&site, &[job(1, script(), "*/5 * * * *", true)])
        .await;
    assert!(matches!(result, Err(ApplyError::Rejected { .. })));
    assert!(
        !layout
            .unit_dir
            .join("acpalius-cron-site_1-1.service")
            .exists()
    );
    assert!(
        !layout
            .unit_dir
            .join("acpalius-cron-site_1-1.timer")
            .exists()
    );
    assert_eq!(calls(&runner, "daemon-reload"), 0);
}

#[tokio::test]
async fn a_failed_reload_restores_the_previous_units() {
    let (_dir, layout) = layout();
    let site = site(Framework::Generic);
    let before = [job(1, script(), "*/5 * * * *", true)];
    let (good, _) = manager(&layout, MockRunner::default());
    good.sync(&site, &before).await.unwrap();
    let old =
        std::fs::read_to_string(layout.unit_dir.join("acpalius-cron-site_1-1.timer")).unwrap();

    let (bad, _) = manager(
        &layout,
        MockRunner::failing_exactly("systemctl daemon-reload"),
    );
    let result = bad
        .sync(
            &site,
            &[
                job(1, script(), "0 0 * * *", true),
                job(2, script(), "0 0 * * *", true),
            ],
        )
        .await;
    assert!(matches!(result, Err(ApplyError::Activation(_))));
    let now =
        std::fs::read_to_string(layout.unit_dir.join("acpalius-cron-site_1-1.timer")).unwrap();
    assert_eq!(now, old);
    assert!(
        !layout
            .unit_dir
            .join("acpalius-cron-site_1-2.timer")
            .exists()
    );
}

#[tokio::test]
async fn starting_a_task_runs_its_service_without_waiting() {
    let (_dir, layout) = layout();
    let (manager, runner) = manager(&layout, MockRunner::default());
    let site = site(Framework::Generic);
    manager
        .start(&site, &job(4, script(), "0 0 * * *", false))
        .await
        .unwrap();
    assert!(
        runner
            .calls()
            .contains(&"systemctl start --no-block acpalius-cron-site_1-4.service".to_owned())
    );
}

#[tokio::test]
async fn removing_a_site_removes_all_its_timers() {
    let (_dir, layout) = layout();
    let (manager, runner) = manager(&layout, MockRunner::default());
    let site = site(Framework::Generic);
    let jobs = [
        job(1, script(), "*/5 * * * *", true),
        job(2, script(), "0 0 * * *", true),
    ];
    manager.sync(&site, &jobs).await.unwrap();

    manager.remove_all(&site.site_user).await.unwrap();
    assert_eq!(installed_ids(&layout, &site.site_user).unwrap().len(), 0);
    assert!(
        runner
            .calls()
            .contains(&"systemctl disable --now acpalius-cron-site_1-2.timer".to_owned())
    );
    // Repeating it is harmless.
    manager.remove_all(&site.site_user).await.unwrap();
}

const SHOWN: &str = "\
Id=acpalius-cron-site_1-1.service
ActiveState=inactive
Result=success
ExecMainStatus=0
ExecMainExitTimestamp=@1700000100

Id=acpalius-cron-site_1-1.timer
ActiveState=active
NextElapseUSecRealtime=@1700000400

Id=acpalius-cron-site_1-2.service
ActiveState=failed
Result=exit-code
ExecMainStatus=3
ExecMainExitTimestamp=@1700000200

Id=acpalius-cron-site_1-2.timer
ActiveState=inactive
NextElapseUSecRealtime=

Id=acpalius-cron-site_1-3.service
ActiveState=activating
Result=success
ExecMainStatus=0
ExecMainExitTimestamp=

Id=acpalius-cron-site_1-3.timer
ActiveState=active
NextElapseUSecRealtime=@1700000600

Id=acpalius-cron-site_1-4.service
ActiveState=inactive
Result=success
ExecMainStatus=0
ExecMainExitTimestamp=

Id=acpalius-cron-site_1-4.timer
ActiveState=active
NextElapseUSecRealtime=@1700000700
";

#[tokio::test]
async fn the_last_run_and_the_next_come_from_systemd() {
    let (_dir, layout) = layout();
    let (manager, runner) = manager(&layout, MockRunner::answering(&[("systemctl show", SHOWN)]));
    let site = site(Framework::Generic);
    let jobs: Vec<CronJob> = (1..=4)
        .map(|id| job(id, script(), "*/5 * * * *", id != 2))
        .collect();

    let runs = manager.status(&site.site_user, &jobs).await;
    assert_eq!(runs.len(), 4);
    assert_eq!(
        (
            runs[0].state,
            runs[0].last_run,
            runs[0].exit_code,
            runs[0].next_run
        ),
        (
            RunState::Succeeded,
            Some(1_700_000_100),
            Some(0),
            Some(1_700_000_400)
        )
    );
    assert_eq!(
        (runs[1].state, runs[1].exit_code, runs[1].next_run),
        (RunState::Failed, Some(3), None)
    );
    assert_eq!(runs[2].state, RunState::Running);
    assert_eq!(
        (runs[3].state, runs[3].last_run, runs[3].exit_code),
        (RunState::Never, None, None)
    );
    // One call for all of them, with real unit names only.
    assert_eq!(calls(&runner, "systemctl show"), 1);
    assert!(runner.calls()[0].contains("acpalius-cron-site_1-4.timer"));
}

#[tokio::test]
async fn without_an_answer_every_task_has_never_run() {
    let (_dir, layout) = layout();
    let (manager, _) = manager(&layout, MockRunner::failing("systemctl show"));
    let site = site(Framework::Generic);
    let jobs = [job(1, script(), "*/5 * * * *", true)];
    let runs = manager.status(&site.site_user, &jobs).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(
        (runs[0].state, runs[0].last_run, runs[0].next_run),
        (RunState::Never, None, None)
    );
    assert!(manager.status(&site.site_user, &[]).await.is_empty());
}

#[tokio::test]
async fn a_task_log_holds_only_the_site_users_lines() {
    let (_dir, layout) = layout();
    let runner = MockRunner::answering(&[("id -u", "1005\n"), ("journalctl", "hello\n")]);
    let (manager, runner) = manager(&layout, runner);
    let user = site(Framework::Generic).site_user;
    assert_eq!(manager.log(&user, 3).await.unwrap(), "hello\n");
    let call = runner.calls().pop().unwrap();
    assert!(call.contains("_UID=1005"), "{call}");
    assert!(call.contains(&format!("_SYSTEMD_UNIT={}", service_name(&user, 3))));
}

#[test]
fn the_next_run_is_read_whether_systemd_prints_unix_time_or_microseconds() {
    let text = |value: &str| Some(value.to_owned());
    assert_eq!(
        super::elapse_time(text("@1766414100").as_ref()),
        Some(1_766_414_100)
    );
    assert_eq!(
        super::elapse_time(text("1766414100000000").as_ref()),
        Some(1_766_414_100)
    );
    assert_eq!(super::elapse_time(text("n/a").as_ref()), None);
    assert_eq!(super::elapse_time(text("0").as_ref()), None);
    assert_eq!(super::elapse_time(None), None);
}

#[tokio::test]
async fn a_web_request_keeps_its_key_out_of_the_unit_files() {
    let (_dir, layout) = layout();
    let site = site(Framework::Generic);
    let call = acpalius_core::cron::HttpCall::new(
        "https://app.example.com/cron",
        true,
        vec!["Authorization: Bearer s3cr3t".into()],
        None,
    )
    .unwrap();
    let jobs = [job(3, Task::Http(call), "*/5 * * * *", true)];
    let (manager, _) = manager(&layout, MockRunner::default());

    manager.sync(&site, &jobs).await.unwrap();
    let unit = fs::read_to_string(layout.unit_dir.join("acpalius-cron-site_1-3.service")).unwrap();
    assert!(!unit.contains("s3cr3t"), "{unit}");
    has_line(&unit, "ExecStart=/usr/bin/curl --config %d/request");
    let request = layout.cron_dir.join("acpalius-cron-site_1-3.curl");
    has_line(
        &unit,
        &format!("LoadCredential=request:{}", request.display()),
    );
    assert!(
        fs::read_to_string(&request)
            .unwrap()
            .contains("Bearer s3cr3t")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&request).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(manager.is_current(&site, &jobs).unwrap());

    manager.sync(&site, &[]).await.unwrap();
    assert!(!request.exists());
}
