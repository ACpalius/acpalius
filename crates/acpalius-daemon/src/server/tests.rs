use super::*;
use crate::testutil::{MockRunner, layout};

fn configurator(
    layout: &Layout,
    runner: MockRunner,
) -> (ServerConfigurator<MockRunner>, Arc<MockRunner>) {
    let runner = Arc::new(runner);
    (
        ServerConfigurator::new(Arc::new(layout.clone()), runner.clone()),
        runner,
    )
}

fn has_line(text: &str, line: &str) {
    assert!(
        text.lines().any(|l| l.trim() == line),
        "{line:?} missing in:\n{text}"
    );
}

#[test]
fn openresty_config_loads_the_vhosts_and_drops_unknown_hosts() {
    let text = render_openresty(&Layout::default(), &OpenrestySettings::default()).unwrap();
    for line in [
        "user www-data;",
        "worker_processes auto;",
        "include mime.types;",
        "server_tokens off;",
        "client_max_body_size 64m;",
        "keepalive_timeout 65;",
        "worker_connections 1024;",
        "log_format acpalius_quota '$time_iso8601 $request_length $bytes_sent';",
        "map $server_name $acpalius_over_quota {",
        "ssl_reject_handshake on;",
        "include /etc/acpalius/openresty/site-limits.map;",
        "listen 80 default_server;",
        "default_type \"text/html; charset=utf-8\";",
        // Exactly the line the vhost writer looks for.
        "include /etc/acpalius/openresty/sites/*.conf;",
    ] {
        has_line(&text, line);
    }
}

#[test]
fn site_users_get_chrooted_sftp_and_nothing_else() {
    let users = [SiteUser::parse("site_1").unwrap()];
    let text = render_sshd(&Layout::default(), &users).unwrap();
    for line in [
        "Match User site_1",
        "ChrootDirectory /home/%u",
        "ForceCommand internal-sftp -u 0027",
        "AuthorizedKeysFile /etc/acpalius/ssh/keys/%u",
        "DisableForwarding yes",
        "PermitTTY no",
        "Match all",
    ] {
        has_line(&text, line);
    }
}

#[test]
fn notify_unit_logs_the_failed_unit_without_a_shell() {
    let text = render_notify_unit().unwrap();
    has_line(&text, "Type=oneshot");
    has_line(
        &text,
        "ExecStart=/usr/bin/logger --priority daemon.err --tag acpalius-notify \"unit %i failed\"",
    );
    assert!(!text.contains("sh -c"));
}

#[tokio::test]
async fn apply_tests_every_file_before_reloading_its_service() {
    let (_dir, layout) = layout();
    let (server, runner) = configurator(&layout, MockRunner::default());

    server.apply(&[]).await.unwrap();

    let calls = runner.calls();
    let at = |prefix: &str| {
        let found = calls.iter().position(|c| c.starts_with(prefix));
        assert!(found.is_some(), "{prefix:?} not in {calls:#?}");
        found.unwrap_or_default()
    };
    assert!(at("systemd-analyze verify") < at("systemctl daemon-reload"));
    assert!(
        at("openresty -t -c ") < at("systemctl reload --job-mode=ignore-dependencies openresty")
    );
    assert!(at("sshd -t -f ") < at("systemctl try-reload-or-restart ssh"));
    assert!(calls[at("openresty -t -c ")].ends_with("nginx.conf.tmp"));

    assert!(layout.unit_dir.join(NOTIFY_UNIT).exists());
    assert!(layout.sshd_dropin.exists());
    assert!(layout.site_limits_map.exists());
    let main = std::fs::read_to_string(&layout.openresty_conf).unwrap();
    assert!(main.contains("default_server"));
}

#[tokio::test]
async fn a_rejected_main_config_keeps_the_old_one() {
    let (_dir, layout) = layout();
    let before = std::fs::read_to_string(&layout.openresty_conf).unwrap();
    let (server, runner) = configurator(&layout, MockRunner::failing("openresty -t"));

    let result = server.apply(&[]).await;

    assert!(matches!(result, Err(ApplyError::Rejected { .. })));
    assert_eq!(
        std::fs::read_to_string(&layout.openresty_conf).unwrap(),
        before
    );
    assert!(
        !runner
            .calls()
            .iter()
            .any(|c| c == "systemctl reload --job-mode=ignore-dependencies openresty")
    );
}

#[tokio::test]
async fn an_sshd_config_that_breaks_the_whole_is_rolled_back() {
    let (_dir, layout) = layout();
    std::fs::write(&layout.sshd_dropin, "# old").unwrap();
    // `sshd -t` alone is the check of the complete configuration.
    let (server, runner) = configurator(&layout, MockRunner::failing_exactly("sshd -t"));

    let result = server.apply(&[]).await;

    assert!(matches!(result, Err(ApplyError::Rejected { .. })));
    assert_eq!(
        std::fs::read_to_string(&layout.sshd_dropin).unwrap(),
        "# old"
    );
    assert!(!runner.calls().iter().any(|c| c.ends_with(" ssh")));
}

#[tokio::test]
async fn openresty_workers_can_reopen_logs_that_others_cannot_reach() {
    let (_dir, layout) = layout();
    let (server, runner) = configurator(&layout, MockRunner::default());

    server.apply(&[]).await.unwrap();

    let calls = runner.calls();
    let root = &layout.log_root;
    let closed = format!("install -d -o root -g root -m 0750 {root}");
    // Traverse only: workers reopen their log files by path on rotation.
    let pass = format!("setfacl -m u:www-data:x {root}");
    assert!(calls.contains(&closed), "{calls:#?}");
    assert!(calls.contains(&pass), "{calls:#?}");
}

/// Ubuntu 24.04 starts sshd on the first connection: until then `/run/sshd`
/// does not exist, and there is no running service to reload.
#[tokio::test]
async fn sshd_can_be_configured_while_it_is_only_socket_activated() {
    let (_dir, layout) = layout();
    let (server, runner) = configurator(&layout, MockRunner::default());

    server.apply(&[]).await.unwrap();

    let calls = runner.calls();
    let privsep = calls
        .iter()
        .position(|c| c == "install -d -o root -g root -m 0755 /run/sshd");
    let test = calls.iter().position(|c| c.starts_with("sshd -t"));
    assert!(privsep.is_some() && privsep < test, "{calls:#?}");
    assert!(!calls.iter().any(|c| c == "systemctl reload ssh"));
}

#[test]
fn the_daemon_unit_restarts_and_leaves_the_sites_alone() {
    let unit = include_str!("../../../../templates/systemd/acpalius-daemon.service");
    for line in [
        "ExecStart=/usr/local/sbin/acpalius-daemon",
        "Restart=on-failure",
        // Only the daemon gets SIGTERM, so a running apply can finish.
        "KillMode=mixed",
        "WantedBy=multi-user.target",
    ] {
        has_line(unit, line);
    }
    // systemd would delete /run/acpalius, and every site's socket with it.
    assert!(!unit.contains("RuntimeDirectory"));
}

#[test]
fn openresty_fine_settings_land_in_main_events_and_http() {
    use acpalius_core::tweaks::{Service, Tweaks, Value};
    let tweaks = Tweaks::new(
        Service::Openresty,
        [
            ("worker_rlimit_nofile".to_owned(), Value::Int(65_535)),
            ("multi_accept".to_owned(), Value::Bool(true)),
            ("send_timeout".to_owned(), Value::Int(30)),
        ]
        .into(),
    )
    .unwrap();
    let settings = OpenrestySettings::default().with_tweaks(tweaks);
    let text = render_openresty(&Layout::default(), &settings).unwrap();
    for line in [
        "worker_rlimit_nofile 65535;",
        "multi_accept on;",
        "send_timeout 30s;",
    ] {
        has_line(&text, line);
    }
    let at = |needle: &str| text.find(needle).unwrap();
    // Each directive sits in the block that allows it.
    assert!(at("worker_rlimit_nofile") < at("events {"));
    assert!(at("events {") < at("multi_accept"));
    assert!(at("multi_accept") < at("http {"));
    assert!(at("http {") < at("send_timeout"));
}
