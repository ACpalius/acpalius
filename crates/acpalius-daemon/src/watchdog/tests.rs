use std::sync::Arc;

use acpalius_core::db::events;
use acpalius_core::db::{self, config, panel};
use acpalius_core::models::{Framework, NewSite, SiteStatus};
use acpalius_core::validation::{DomainName, SiteId, SiteUser};
use sqlx::sqlite::SqlitePool;

use super::*;
use crate::testutil::{MockRunner, layout, site};

fn block(id: &str, active: &str, extra: &str) -> String {
    format!(
        "Id={id}\nLoadState=loaded\nActiveState={active}\nType=simple\nUnitFileState=enabled\n{extra}ExecMainStatus=0\n\n"
    )
}

/// The answer to the first `systemctl show`: the critical units in their order,
/// with openresty as given.
fn critical(openresty: &str) -> String {
    let missing = "Id=sshd.service\nLoadState=not-found\nActiveState=inactive\n\n";
    [
        block("acpalius-daemon.service", "active", ""),
        block("acpalius-web.service", "active", ""),
        block("openresty.service", openresty, ""),
        block("ssh.service", "inactive", "TriggeredBy=ssh.socket\n"),
        missing.to_owned(),
        block(
            "systemd-journald.service",
            "active",
            "TriggeredBy=systemd-journald.socket\n",
        ),
        block("cron.service", "active", ""),
    ]
    .concat()
}

fn sockets() -> String {
    [
        block("ssh.socket", "active", ""),
        block("systemd-journald.socket", "active", ""),
    ]
    .concat()
}

fn runner(openresty: &str) -> Arc<MockRunner> {
    Arc::new(MockRunner::answering(&[
        (
            "show --property=Id,LoadState,ActiveState,Type,UnitFileState,TriggeredBy,ExecMainStatus acpalius-daemon",
            &critical(openresty),
        ),
        ("ssh.socket", &sockets()),
    ]))
}

async fn pool(dir: &std::path::Path) -> SqlitePool {
    db::connect(&dir.join("state.db")).await.unwrap()
}

fn restarts(runner: &MockRunner) -> Vec<String> {
    runner
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("systemctl restart"))
        .collect()
}

#[tokio::test]
async fn a_fallen_service_is_restarted_three_times_and_then_reported() {
    let (dir, layout) = layout();
    let runner = runner("failed");
    let mut watchdog = Watchdog::new(pool(dir.path()).await, Arc::new(layout), runner.clone());

    let first = watchdog.check_services(100).await;
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0].source, "openresty.service");
    assert_eq!(first[0].severity, Severity::Warning);
    assert!(first[0].announce);
    assert!(watchdog.check_services(115).await.is_empty());
    assert!(watchdog.check_services(130).await.is_empty());
    let last = watchdog.check_services(145).await;
    assert_eq!(last[0].severity, Severity::Critical);
    assert!(watchdog.check_services(160).await.is_empty());
    assert_eq!(
        restarts(&runner),
        ["systemctl restart --no-block openresty.service"; 3]
    );
}

#[tokio::test]
async fn a_resting_socket_service_is_left_alone() {
    let (dir, layout) = layout();
    let runner = runner("active");
    let mut watchdog = Watchdog::new(pool(dir.path()).await, Arc::new(layout), runner.clone());
    assert!(watchdog.check_services(100).await.is_empty());
    assert!(restarts(&runner).is_empty());
}

#[tokio::test]
async fn what_the_administrator_stopped_stays_stopped() {
    let (dir, layout) = layout();
    let pool = pool(dir.path()).await;
    set_paused(&pool, "openresty.service", true).await.unwrap();
    let runner = runner("inactive");
    let mut watchdog = Watchdog::new(pool.clone(), Arc::new(layout), runner.clone());
    assert!(watchdog.check_services(100).await.is_empty());
    assert!(restarts(&runner).is_empty());

    // Started again by whatever means: watched again.
    watchdog.runner = self::runner("active");
    watchdog.check_services(115).await;
    let stored = config::setting(&pool, PAUSED_SETTING).await.unwrap();
    assert_eq!(stored.unwrap_or_default(), "");
}

#[tokio::test]
async fn nothing_is_restarted_while_the_server_goes_down() {
    let (dir, layout) = layout();
    let runner = Arc::new(MockRunner::answering(&[(
        "is-system-running",
        "stopping\n",
    )]));
    let mut watchdog = Watchdog::new(pool(dir.path()).await, Arc::new(layout), runner.clone());
    assert!(watchdog.check_services(100).await.is_empty());
    assert_eq!(runner.calls(), ["systemctl is-system-running"]);
}

#[tokio::test]
async fn only_active_sites_have_their_cages_watched() {
    let (_dir, layout) = layout();
    let mut waiting = site(Framework::Laravel);
    waiting.id = SiteId::new(2).unwrap();
    let mut running = site(Framework::Laravel);
    running.status = SiteStatus::Active;
    running.redis_enabled = true;
    assert_eq!(
        applications(&layout, &[running, waiting]),
        [
            "acpalius-fpm-site_1.service",
            "acpalius-redis-site_1.service",
            "acpalius-sessions-site_1.service"
        ]
    );
}

#[tokio::test]
async fn a_nearly_full_disk_is_announced_once_and_cleaned_as_the_site_user() {
    let (dir, layout) = layout();
    let pool = pool(dir.path()).await;
    let from = site(Framework::Laravel);
    let new = NewSite {
        domain: from.domain,
        site_user: from.site_user,
        framework: from.framework,
        kind: from.kind,
        php_version: from.php_version,
        runtime_mode: from.runtime_mode,
        limits: from.limits,
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (id, _) = panel::create_site(&pool, &new).await.unwrap();
    panel::set_site_status(&pool, id, SiteStatus::Active)
        .await
        .unwrap();
    // Never set up: the name may be somebody else's account, so nothing is
    // deleted as that user.
    let pending = NewSite {
        domain: DomainName::parse("pending.example.com").unwrap(),
        site_user: SiteUser::parse("somebody").unwrap(),
        ..new.clone()
    };
    panel::create_site(&pool, &pending).await.unwrap();
    let runner = Arc::new(MockRunner::default());
    let mut watchdog = Watchdog::new(pool.clone(), Arc::new(layout), runner.clone());

    assert!(watchdog.judge_disk(50, 0).await.is_empty());
    let warned = watchdog.judge_disk(88, 60).await;
    assert_eq!(warned.len(), 1);
    assert_eq!(
        (warned[0].severity, warned[0].announce),
        (Severity::Warning, true)
    );
    assert!(watchdog.judge_disk(89, 120).await.is_empty());
    assert!(runner.calls().is_empty());

    let full = watchdog.judge_disk(96, 180).await;
    assert_eq!(full.len(), 1);
    assert_eq!(full[0].severity, Severity::Critical);
    let calls = runner.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[0].starts_with("runuser -u site_1 -- find "),
        "{calls:?}"
    );
    assert!(calls[0].ends_with("/tmp -xdev -mindepth 1 -type f -mmin +1440 -delete"));
    let emergency = config::setting(&pool, EMERGENCY_SETTING).await.unwrap();
    assert_eq!(emergency.as_deref(), Some("1"));

    // Back to fine in one go: told once.
    let calm = watchdog.judge_disk(40, 240).await;
    assert_eq!(
        calm.iter().filter(|alert| alert.announce).count(),
        1,
        "{calm:?}"
    );
    assert!(calm.iter().all(|alert| alert.severity == Severity::Info));
}

#[tokio::test]
async fn an_alert_rings_the_bell_only_when_it_is_announced() {
    let (dir, layout) = layout();
    let pool = pool(dir.path()).await;
    let notifier = Notifier::new(pool.clone(), layout.secret_key.clone());
    let mut alert = Alert {
        severity: Severity::Critical,
        source: "openresty.service".into(),
        message: "down".into(),
        announce: false,
    };
    notifier.deliver(&alert).await;
    assert_eq!(events::unread(&pool).await.unwrap(), 0);
    alert.announce = true;
    notifier.deliver(&alert).await;
    assert_eq!(events::unread(&pool).await.unwrap(), 1);
    assert_eq!(events::latest(&pool, 10).await.unwrap().len(), 2);
}

#[tokio::test]
async fn php_logs_are_looked_at_once_in_every_clock_hour() {
    let (dir, layout) = layout();
    let pool = pool(dir.path()).await;
    let from = site(Framework::Generic);
    let new = NewSite {
        domain: from.domain,
        site_user: from.site_user,
        framework: from.framework,
        kind: from.kind,
        php_version: from.php_version,
        runtime_mode: from.runtime_mode,
        limits: from.limits,
        redis_enabled: false,
        varnish_enabled: false,
    };
    let (id, _) = panel::create_site(&pool, &new).await.unwrap();
    panel::set_site_status(&pool, id, SiteStatus::Active)
        .await
        .unwrap();
    let runner = Arc::new(MockRunner::default());
    let mut watchdog = Watchdog::new(pool, Arc::new(layout), runner.clone());

    watchdog.rotate_logs(10 * HOUR + 5).await;
    watchdog.rotate_logs(10 * HOUR + 3000).await;
    assert_eq!(runner.calls().len(), 1, "{:?}", runner.calls());
    watchdog.rotate_logs(11 * HOUR).await;
    assert_eq!(runner.calls().len(), 2);
    assert!(runner.calls()[0].starts_with("runuser -u site_1 -- logrotate -s "));
}
