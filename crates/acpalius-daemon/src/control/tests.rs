use super::*;
use crate::testutil::{MockRunner, layout, site};
use acpalius_core::models::Framework;

/// openresty, daemon, web, one PHP pool.
const SHOWN: &str = "ActiveState=active\nMainPID=10\nMemoryCurrent=10485760\n\
ActiveEnterTimestampMonotonic=5000000\nCanReload=yes\n\n\
ActiveState=active\nMainPID=11\nCanReload=no\n\n\
ActiveState=active\nCanReload=no\n\n\
ActiveState=inactive\nMainPID=0\nMemoryCurrent=[not set]\nCanReload=yes\n";

#[tokio::test]
async fn the_table_offers_only_what_makes_sense() {
    let (_dir, layout) = layout();
    fs::create_dir_all(layout.root.join("proc")).unwrap();
    fs::write(layout.root.join("proc/uptime"), "65.3 1.0\n").unwrap();
    let runner = MockRunner::answering(&[("systemctl show", SHOWN)]);
    let listed = list(&runner, &layout, &[site(Framework::Generic)], false)
        .await
        .unwrap();

    let openresty = &listed[0];
    assert_eq!(openresty.pid, 10);
    assert_eq!(openresty.memory_mb, Some(10.0));
    assert_eq!(openresty.uptime_secs, Some(60));
    assert!(openresty.allows(ServiceAction::Stop) && openresty.allows(ServiceAction::Reload));
    assert!(!openresty.allows(ServiceAction::Start));
    // The panel can only be restarted.
    assert_eq!(listed[1].actions, [ServiceAction::Restart]);
    assert_eq!(listed[2].actions, [ServiceAction::Restart]);
    let php = &listed[3];
    assert_eq!(php.unit, "acpalius-fpm-site_1.service");
    assert_eq!(php.actions, [ServiceAction::Start, ServiceAction::Restart]);
}

#[tokio::test]
async fn control_runs_systemctl_only_for_what_is_offered() {
    let (_dir, layout) = layout();
    let runner = MockRunner::answering(&[("systemctl show", SHOWN)]);
    let sites = [site(Framework::Generic)];
    let run = |service, action| control(&runner, &layout, &sites, true, service, action);

    run(ServiceRef::Openresty, ServiceAction::Restart)
        .await
        .unwrap();
    run(ServiceRef::Daemon, ServiceAction::Restart)
        .await
        .unwrap();
    for (service, action) in [
        (ServiceRef::Daemon, ServiceAction::Stop),
        // Reached through it, so it stays up.
        (ServiceRef::Openresty, ServiceAction::Stop),
    ] {
        assert!(matches!(
            run(service, action).await,
            Err(ControlError::Refused)
        ));
    }
    assert!(matches!(
        run(ServiceRef::Varnish, ServiceAction::Restart).await,
        Err(ControlError::Unknown)
    ));
    let calls = runner.calls();
    assert!(calls.contains(&"systemctl restart openresty.service".to_owned()));
    assert!(calls.contains(&"systemctl restart --no-block acpalius-daemon.service".to_owned()));
    assert!(!calls.iter().any(|call| call.starts_with("systemctl stop")));
}

#[test]
fn only_the_listed_process_and_never_the_panel_is_signalled() {
    let (_dir, layout) = layout();
    let process = |pid: u32, cmdline: &str, cgroup: &str| {
        let dir = layout.root.join(format!("proc/{pid}"));
        fs::create_dir_all(&dir).unwrap();
        // Field 22 is the start time.
        let stat = format!("{pid} (x) S 1 1 1 0 -1 0 0 0 0 0 5 5 0 0 20 0 1 0 777 0 0");
        fs::write(dir.join("stat"), stat).unwrap();
        fs::write(dir.join("cmdline"), cmdline).unwrap();
        fs::write(dir.join("cgroup"), cgroup).unwrap();
    };
    process(
        50,
        "sleep",
        "0::/system.slice/acpalius-fpm-site_1.service\n",
    );
    process(60, "web", "0::/system.slice/acpalius-web.service\n");
    process(70, "", "0::/\n");
    process(1, "init", "0::/init.scope\n");

    assert!(may_signal(&layout.root, 50, 777).is_ok());
    for (pid, started) in [(50, 778), (99, 777)] {
        assert!(matches!(
            may_signal(&layout.root, pid, started),
            Err(ControlError::Gone)
        ));
    }
    for pid in [60, 70, 1] {
        assert!(
            matches!(
                may_signal(&layout.root, pid, 777),
                Err(ControlError::Refused)
            ),
            "{pid}"
        );
    }
}
