use acpalius_core::models::{Framework, RuntimeMode};

use super::*;
use crate::testutil::{MockRunner, layout, site};

async fn provisioner(
    layout: &Layout,
    runner: MockRunner,
) -> (CageProvisioner<MockRunner>, Arc<MockRunner>) {
    let runner = Arc::new(runner);
    let dir = tempfile::tempdir().unwrap().keep();
    let pool = acpalius_core::db::connect(&dir.join("state.db"))
        .await
        .unwrap();
    (
        CageProvisioner::new(Arc::new(layout.clone()), runner.clone(), pool),
        runner,
    )
}

fn has_line(text: &str, line: &str) {
    assert!(
        text.lines().any(|l| l == line),
        "{line:?} missing in:\n{text}"
    );
}

fn section<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text.find(name).unwrap() + name.len();
    let rest = &text[start..];
    &rest[..rest.find("\n[").unwrap_or(rest.len())]
}

/// The account of the test site as `getent` shows it.
fn account(layout: &Layout) -> String {
    format!(
        "site_1:x:998:998:ACpalius site:{}/site_1:/usr/sbin/nologin\n",
        layout.sites_root
    )
}

fn with_quotas(layout: &Layout) {
    std::fs::create_dir_all(layout.root.join("proc")).unwrap();
    std::fs::write(
        layout.root.join("proc/mounts"),
        "/dev/sda1 / ext4 rw,relatime,usrquota 0 0\n",
    )
    .unwrap();
}

#[test]
fn unit_contains_every_mandatory_cage_directive() {
    let text = render_unit(&Layout::default(), &site(Framework::Laravel)).unwrap();
    let service = section(&text, "[Service]");
    for line in [
        "User=site_1",
        "Group=site_1",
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
        "Restart=on-failure",
        "RestartSec=2s",
        "RuntimeDirectory=acpalius/site_1",
        "ExecStart=/usr/sbin/php-fpm8.3 --nodaemonize --fpm-config /etc/acpalius/php/site_1.conf",
    ] {
        has_line(service, line);
    }
    // systemd only honours these in [Unit].
    let unit = section(&text, "[Unit]");
    has_line(unit, "StartLimitBurst=5");
    has_line(unit, "OnFailure=acpalius-notify@%n.service");
    // Joining a shared group would let one site reach another's socket.
    assert!(!text.contains("SupplementaryGroups"));
}

#[test]
fn pool_is_private_to_the_site() {
    let text = render_pool(
        &Layout::default(),
        &site(Framework::Generic),
        &Default::default(),
    )
    .unwrap();
    for line in [
        "[site_1]",
        "user = site_1",
        "group = site_1",
        "listen = /run/acpalius/site_1/fpm.sock",
        "listen.mode = 0660",
        "listen.acl_users = www-data",
        "pm = ondemand",
        "pm.max_children = 8",
        "php_admin_value[open_basedir] = /home/site_1/",
    ] {
        has_line(&text, line);
    }
}

#[test]
fn frankenphp_is_refused_for_now() {
    let mut franken = site(Framework::Laravel);
    franken.runtime_mode = RuntimeMode::FrankenPhp;
    assert!(render_unit(&Layout::default(), &franken).is_err());
    assert!(render_pool(&Layout::default(), &franken, &Default::default()).is_err());
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake /proc/mounts cannot hold a Windows path with spaces in it"
)]
async fn apply_tests_both_files_then_reloads_systemd() {
    let (_dir, layout) = layout();
    with_quotas(&layout);
    let (cage, runner) = provisioner(&layout, MockRunner::default()).await;

    cage.apply(&site(Framework::Laravel), &Default::default())
        .await
        .unwrap();

    let all_calls = runner.calls();
    assert_eq!(
        all_calls[0], "getent passwd site_1",
        "the account comes first"
    );
    assert!(all_calls.iter().any(|call| {
        call == &format!(
            "setquota -u site_1 10485760 10485760 0 0 {}",
            layout.sites_root
        )
    }));
    let calls = &all_calls[all_calls.len() - 8..];
    // As the site user: as root, the test would open logs the user controls.
    assert!(calls[0].starts_with("runuser -u site_1 -- /usr/sbin/php-fpm8.3 -t --fpm-config "));
    assert!(calls[0].ends_with("site_1.conf.tmp"));
    assert!(calls[1].starts_with("systemd-analyze verify --recursive-errors=no "));
    assert!(calls[1].ends_with("acpalius-fpm-site_1.service"));
    assert!(calls[2].starts_with("systemd-analyze verify --recursive-errors=no "));
    assert!(
        calls[2].ends_with("acpalius-cage-1.slice"),
        "the slice is tested too"
    );
    assert!(calls[3].starts_with("setquota -u site_1 "));
    // Enabled so that the site is back after a reboot, restarted so that
    // changed sandbox settings take effect.
    assert_eq!(
        calls[4..],
        [
            "systemctl daemon-reload",
            "systemctl enable acpalius-fpm-site_1.service",
            "systemctl reset-failed acpalius-fpm-site_1.service",
            "systemctl restart acpalius-fpm-site_1.service",
        ]
    );
    let unit = layout.unit_dir.join("acpalius-fpm-site_1.service");
    let unit = std::fs::read_to_string(unit).unwrap();
    assert!(unit.contains("MemoryMax=512M"));
    assert!(unit.contains("Slice=acpalius-cage-1.slice"));
    let slice = layout.unit_dir.join("acpalius-cage-1.slice");
    assert!(
        std::fs::read_to_string(slice)
            .unwrap()
            .contains("MemoryMax=512M")
    );
    assert!(layout.pool_dir.join("site_1.conf").exists());
    assert_eq!(
        std::fs::read_to_string(layout.quota_dir.join("site_1")).unwrap(),
        "10\n0\n"
    );
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake /proc/mounts cannot hold a Windows path with spaces in it"
)]
async fn unavailable_disk_quotas_refuse_to_start_the_site() {
    let (_dir, layout) = layout();
    with_quotas(&layout);
    let (cage, runner) = provisioner(&layout, MockRunner::failing("setquota")).await;

    let result = cage
        .apply(&site(Framework::Generic), &Default::default())
        .await;

    assert!(matches!(result, Err(ApplyError::Rejected { .. })));
    assert!(!layout.unit_dir.join("acpalius-fpm-site_1.service").exists());
    assert!(!layout.quota_dir.join("site_1").exists());
    assert!(
        !runner
            .calls()
            .iter()
            .any(|call| call.contains("systemctl enable"))
    );
}

#[tokio::test]
async fn a_filesystem_without_quotas_still_hosts_sites() {
    let (_dir, layout) = layout();
    let (cage, runner) = provisioner(&layout, MockRunner::default()).await;

    cage.apply(&site(Framework::Generic), &Default::default())
        .await
        .unwrap();

    assert!(!runner.calls().iter().any(|c| c.starts_with("setquota")));
    assert!(!quotas_active(&layout));
}

#[tokio::test]
async fn a_rejected_file_installs_neither() {
    for failing in ["php-fpm8.3 -t", "systemd-analyze verify"] {
        let (_dir, layout) = layout();
        let (cage, runner) = provisioner(&layout, MockRunner::failing(failing)).await;

        let result = cage
            .apply(&site(Framework::Generic), &Default::default())
            .await;

        assert!(
            matches!(result, Err(ApplyError::Rejected { .. })),
            "{failing}"
        );
        assert!(!layout.pool_dir.join("site_1.conf").exists(), "{failing}");
        assert!(
            !layout.pool_dir.join("site_1.conf.tmp").exists(),
            "{failing}"
        );
        assert!(
            !layout.unit_dir.join("acpalius-fpm-site_1.service").exists(),
            "{failing}"
        );
        assert!(!runner.calls().iter().any(|c| c.contains("daemon-reload")));
    }
}

#[tokio::test]
async fn a_failed_daemon_reload_restores_both_files() {
    let (_dir, layout) = layout();
    let pool = layout.pool_dir.join("site_1.conf");
    let unit = layout.unit_dir.join("acpalius-fpm-site_1.service");
    std::fs::write(&pool, "; old pool").unwrap();
    std::fs::write(&unit, "# old unit").unwrap();
    let (cage, _) = provisioner(&layout, MockRunner::failing("daemon-reload")).await;

    let result = cage
        .apply(&site(Framework::Generic), &Default::default())
        .await;

    assert!(matches!(result, Err(ApplyError::Activation(_))));
    assert_eq!(std::fs::read_to_string(pool).unwrap(), "; old pool");
    assert_eq!(std::fs::read_to_string(unit).unwrap(), "# old unit");
}

#[tokio::test]
async fn a_new_site_whose_service_does_not_start_leaves_nothing_behind() {
    let (_dir, layout) = layout();
    let (cage, runner) = provisioner(&layout, MockRunner::failing("systemctl restart")).await;

    let result = cage
        .apply(&site(Framework::Generic), &Default::default())
        .await;

    assert!(matches!(result, Err(ApplyError::Activation(_))));
    assert!(!layout.pool_dir.join("site_1.conf").exists());
    assert!(!layout.unit_dir.join("acpalius-fpm-site_1.service").exists());
    let calls = runner.calls();
    let at = |call: &str| calls.iter().rposition(|c| c == call);
    // Disabled while the unit file still exists, then forgotten by systemd.
    let disabled = at("systemctl disable acpalius-fpm-site_1.service");
    assert!(disabled.is_some(), "{calls:#?}");
    assert!(disabled < at("systemctl daemon-reload"), "{calls:#?}");
}

#[tokio::test]
async fn a_failed_restart_brings_the_previous_service_back() {
    let (_dir, layout) = layout();
    let pool = layout.pool_dir.join("site_1.conf");
    let unit = layout.unit_dir.join("acpalius-fpm-site_1.service");
    std::fs::write(&pool, "; old pool").unwrap();
    std::fs::write(&unit, "# old unit").unwrap();
    let (cage, runner) = provisioner(&layout, MockRunner::failing("systemctl restart")).await;

    let result = cage
        .apply(&site(Framework::Generic), &Default::default())
        .await;

    assert!(matches!(result, Err(ApplyError::Activation(_))));
    assert_eq!(std::fs::read_to_string(pool).unwrap(), "; old pool");
    assert_eq!(std::fs::read_to_string(unit).unwrap(), "# old unit");
    let calls = runner.calls();
    assert_eq!(
        calls.last().map(String::as_str),
        Some("systemctl restart acpalius-fpm-site_1.service")
    );
    assert!(!calls.iter().any(|c| c.contains("systemctl disable")));
}

/// The directories a site has, with one file planted in the user's area.
fn site_tree(layout: &Layout) -> String {
    let site = site(Framework::Generic);
    let root = layout.site_dir(&site.site_user);
    for dir in ["htdocs", "logs", "tmp"] {
        std::fs::create_dir_all(format!("{root}/{dir}")).unwrap();
    }
    root
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake passwd line cannot hold a Windows path: its `:` ends the field"
)]
async fn removal_empties_user_directories_as_the_site_user() {
    let (_dir, layout) = layout();
    let root = site_tree(&layout);
    std::fs::write(layout.unit_dir.join("acpalius-fpm-site_1.service"), "unit").unwrap();
    std::fs::write(layout.pool_dir.join("site_1.conf"), "pool").unwrap();
    let line = account(&layout);
    let answers = [("getent passwd site_1", line.as_str())];
    let (provisioner, runner) = provisioner(&layout, MockRunner::answering(&answers)).await;

    let site = site(Framework::Generic);
    provisioner.remove(site.id, &site.site_user).await.unwrap();

    let calls = runner.calls();
    let index = |line: &str| {
        calls
            .iter()
            .position(|call| call == line)
            .unwrap_or_else(|| panic!("{line:?} not in {calls:#?}"))
    };
    let stop = index("systemctl disable --now acpalius-fpm-site_1.service");
    let kill = index("pkill -KILL -u site_1");
    let delete = index(&format!(
        "runuser -u site_1 -- find {root}/htdocs -mindepth 1 -delete"
    ));
    let account = index("userdel site_1");
    assert!(stop < kill && kill < delete && delete < account);
    // Root itself never walks into what the site user controls.
    assert!(
        !calls
            .iter()
            .any(|call| call.starts_with("find ") || call.starts_with("rm "))
    );
    assert!(!std::path::Path::new(&root).exists());
    assert!(!layout.unit_dir.join("acpalius-fpm-site_1.service").exists());
    assert!(!layout.pool_dir.join("site_1.conf").exists());
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake passwd line cannot hold a Windows path: its `:` ends the field"
)]
async fn removal_stops_when_the_user_directories_cannot_be_emptied() {
    let (_dir, layout) = layout();
    let root = site_tree(&layout);
    let line = format!("runuser -u site_1 -- find {root}/htdocs -mindepth 1 -delete");
    let account = account(&layout);
    let answers = [("getent passwd site_1", account.as_str())];
    let runner = MockRunner::answering(&answers).and_failing(&line);
    let (provisioner, runner) = provisioner(&layout, runner).await;
    let site = site(Framework::Generic);

    assert!(provisioner.remove(site.id, &site.site_user).await.is_err());

    assert!(
        !runner
            .calls()
            .iter()
            .any(|call| call.starts_with("userdel"))
    );
    assert!(std::path::Path::new(&root).exists());
}

#[tokio::test]
async fn removal_of_a_site_that_never_existed_succeeds() {
    let (_dir, layout) = layout();
    let (provisioner, runner) = provisioner(&layout, MockRunner::default()).await;

    let site = site(Framework::Generic);
    provisioner.remove(site.id, &site.site_user).await.unwrap();

    let calls = runner.calls();
    assert!(!calls.iter().any(|call| {
        call.starts_with("userdel") || call.starts_with("pkill") || call.contains("disable")
    }));
}

fn caged(isolation: acpalius_core::isolation::Isolation) -> Site {
    let mut caged = site(Framework::Laravel);
    caged.limits = caged.limits.with_isolation(isolation);
    caged
}

fn strict() -> acpalius_core::isolation::Isolation {
    acpalius_core::isolation::Isolation::new(32, 20, 40, 15, 250_000, 6, 12, 3_000).unwrap()
}

#[test]
fn the_unit_hides_the_machine_from_the_site() {
    let text = render_unit(&Layout::default(), &site(Framework::Laravel)).unwrap();
    let service = section(&text, "[Service]");
    for line in [
        "ProtectProc=invisible",
        "ProtectKernelTunables=true",
        "ProtectKernelModules=true",
        "ProtectKernelLogs=true",
        "ProtectControlGroups=true",
        "ProtectClock=true",
        "ProtectHostname=true",
        "RestrictNamespaces=true",
        "RestrictRealtime=true",
        "RestrictSUIDSGID=true",
        "LockPersonality=true",
        "SystemCallArchitectures=native",
        "CapabilityBoundingSet=",
        "AmbientCapabilities=",
        "Slice=acpalius-cage-1.slice",
    ] {
        has_line(service, line);
    }
    let hidden = service
        .lines()
        .find(|line| line.starts_with("InaccessiblePaths="))
        .unwrap();
    for path in [
        "/etc/acpalius/ssl",
        "/var/lib/acpalius",
        "/var/lib/acpalius-backup",
    ] {
        assert!(hidden.contains(&format!("-{path}")), "{path}");
    }
    // The pool file lives next to them and has to stay readable.
    assert!(!hidden.contains(" -/etc/acpalius/php") && !hidden.contains("=-/etc/acpalius "));
    // A site may not be made more powerful than it was.
    for forbidden in [
        "CAP_",
        "Delegate=",
        "PrivateUsers=no",
        "NoNewPrivileges=false",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn the_slice_carries_every_limit_of_the_site() {
    let text = render_slice(&caged(strict()), Some("/dev/vda1")).unwrap();
    let slice = section(&text, "[Slice]");
    for line in [
        "MemoryAccounting=true",
        "CPUAccounting=true",
        "IOAccounting=true",
        "TasksAccounting=true",
        "MemoryHigh=461M",
        "MemoryMax=512M",
        "CPUQuota=150%",
        "TasksMax=32",
        "IOWeight=20",
        "IOReadBandwidthMax=/dev/vda1 40M",
        "IOWriteBandwidthMax=/dev/vda1 15M",
    ] {
        has_line(slice, line);
    }
    has_line(section(&text, "[Unit]"), "Before=slices.target");
    assert!(text.contains("site 1"));
}

#[test]
fn the_default_slice_asks_for_nothing_the_site_did_not_have() {
    let text = render_slice(&site(Framework::Laravel), Some("/dev/vda1")).unwrap();
    assert!(!text.contains("BandwidthMax"));
    has_line(section(&text, "[Slice]"), "TasksMax=64");
    has_line(section(&text, "[Slice]"), "IOWeight=100");
}

#[test]
fn the_speed_of_a_disk_is_limited_only_where_the_disk_is_known() {
    let text = render_slice(&caged(strict()), None).unwrap();
    assert!(!text.contains("BandwidthMax"), "{text}");
    has_line(section(&text, "[Slice]"), "IOWeight=20");
}

#[test]
fn only_a_device_path_gets_into_a_unit_file() {
    for good in [
        "/dev/sda1",
        "/dev/nvme0n1p2",
        "/dev/mapper/ubuntu--vg-ubuntu--lv",
        "/dev/disk/by-uuid/0a1b",
        "  /dev/vda1\n",
    ] {
        assert_eq!(clean_device(good), Some(good.trim()), "{good:?}");
    }
    for bad in [
        "",
        "overlay",
        "tmpfs",
        "/dev/",
        "/etc/passwd",
        "/dev/sda1 100M\nExecStartPre=/bin/sh",
        "/dev/sda1\n[Service]",
        "/dev/../etc/shadow",
        "/dev//sda",
        "/dev/sda1;id",
        "/dev/sda1 \"x\"",
        "/dev/sd%a",
        "/dev/sd$a",
        "/dev/sd\\a",
        "/dev/sda1\0",
        &format!("/dev/{}", "a".repeat(80)),
    ] {
        assert_eq!(clean_device(bad), None, "{bad:?}");
    }
    // Even a path that slipped through could not add a line.
    let sneaky = render_slice(&caged(strict()), Some("/dev/sda1\nExecStart=/bin/sh")).unwrap();
    assert!(!sneaky.contains("ExecStart"));
}

#[test]
fn the_pool_follows_the_workers_the_administrator_chose() {
    let chosen = render_pool(&Layout::default(), &caged(strict()), &Default::default()).unwrap();
    has_line(&chosen, "pm.max_children = 6");
    let mut roomy = site(Framework::Generic);
    roomy.limits = roomy.limits.with_isolation(
        acpalius_core::isolation::Isolation::new(16, 100, 0, 0, 0, 0, 0, 0).unwrap(),
    );
    let capped = render_pool(&Layout::default(), &roomy, &Default::default()).unwrap();
    // 512 MB would be 8 workers; 16 processes leave room for 8 of them.
    has_line(&capped, "pm.max_children = 8");
}

#[tokio::test]
async fn the_disk_is_asked_for_once_and_only_when_its_speed_is_limited() {
    let (_dir, layout) = layout();
    let answers = [("findmnt", "/dev/vda1\n")];
    let (cage, runner) = provisioner(&layout, MockRunner::answering(&answers)).await;

    cage.apply(&site(Framework::Generic), &Default::default())
        .await
        .unwrap();
    assert!(!runner.calls().iter().any(|c| c.starts_with("findmnt")));

    cage.apply(&caged(strict()), &Default::default())
        .await
        .unwrap();
    cage.apply(&caged(strict()), &Default::default())
        .await
        .unwrap();
    let asked = runner
        .calls()
        .iter()
        .filter(|c| c.starts_with("findmnt"))
        .count();
    assert_eq!(asked, 1);
    let slice = std::fs::read_to_string(layout.unit_dir.join("acpalius-cage-1.slice")).unwrap();
    has_line(&slice, "IOReadBandwidthMax=/dev/vda1 40M");
}

#[tokio::test]
async fn a_disk_that_cannot_be_named_leaves_the_speed_alone_and_the_site_up() {
    for answer in ["overlay\n", "", "/dev/sda1\nExecStart=/bin/sh\n"] {
        let (_dir, layout) = layout();
        let answers = [("findmnt", answer)];
        let (cage, _) = provisioner(&layout, MockRunner::answering(&answers)).await;
        cage.apply(&caged(strict()), &Default::default())
            .await
            .unwrap();
        let slice = std::fs::read_to_string(layout.unit_dir.join("acpalius-cage-1.slice")).unwrap();
        // Only the first line is the disk; what follows it goes nowhere.
        assert_eq!(
            slice.contains("BandwidthMax"),
            answer.starts_with("/dev/"),
            "{answer:?}"
        );
        assert!(!slice.contains("ExecStart"), "{answer:?}");
    }
}

#[tokio::test]
async fn a_slice_the_system_refuses_installs_nothing() {
    let (_dir, layout) = layout();
    let refusing = MockRunner::failing("acpalius-cage-1.slice");
    let (cage, runner) = provisioner(&layout, refusing).await;
    let result = cage
        .apply(&site(Framework::Generic), &Default::default())
        .await;
    assert!(matches!(result, Err(ApplyError::Rejected { .. })));
    assert!(!layout.unit_dir.join("acpalius-cage-1.slice").exists());
    assert!(!layout.unit_dir.join("acpalius-fpm-site_1.service").exists());
    assert!(!runner.calls().iter().any(|c| c.contains("daemon-reload")));
}

#[tokio::test]
async fn a_slice_goes_back_with_the_service_when_the_service_will_not_start() {
    let (_dir, layout) = layout();
    let slice = layout.unit_dir.join("acpalius-cage-1.slice");
    std::fs::write(&slice, "# old slice").unwrap();
    let (cage, _) = provisioner(&layout, MockRunner::failing("systemctl restart")).await;
    let result = cage
        .apply(&site(Framework::Generic), &Default::default())
        .await;
    assert!(matches!(result, Err(ApplyError::Activation(_))));
    assert_eq!(std::fs::read_to_string(slice).unwrap(), "# old slice");

    let (_dir2, layout) = crate::testutil::layout();
    let (cage, _) = provisioner(&layout, MockRunner::failing("systemctl restart")).await;
    cage.apply(&site(Framework::Generic), &Default::default())
        .await
        .unwrap_err();
    assert!(
        !layout.unit_dir.join("acpalius-cage-1.slice").exists(),
        "a first slice leaves nothing"
    );
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake /proc/mounts cannot hold a Windows path with spaces in it"
)]
async fn the_file_limit_goes_to_the_quota_with_the_disk_limit() {
    let (_dir, layout) = layout();
    with_quotas(&layout);
    let (cage, runner) = provisioner(&layout, MockRunner::default()).await;
    cage.apply(&caged(strict()), &Default::default())
        .await
        .unwrap();
    assert!(runner.calls().iter().any(|call| {
        call == &format!(
            "setquota -u site_1 10485760 10485760 250000 250000 {}",
            layout.sites_root
        )
    }));
    assert_eq!(
        std::fs::read_to_string(layout.quota_dir.join("site_1")).unwrap(),
        "10\n250000\n"
    );
}

#[tokio::test]
async fn removing_a_site_removes_its_slice() {
    let (_dir, layout) = layout();
    let (cage, _runner) = provisioner(&layout, MockRunner::default()).await;
    let the_site = site(Framework::Generic);
    cage.apply(&the_site, &Default::default()).await.unwrap();
    assert!(layout.unit_dir.join("acpalius-cage-1.slice").exists());
    cage.remove(the_site.id, &the_site.site_user).await.unwrap();
    assert!(!layout.unit_dir.join("acpalius-cage-1.slice").exists());
    assert!(!layout.unit_dir.join("acpalius-cage-1.slice.bak").exists());
}

#[test]
fn the_slice_is_named_by_number_so_that_no_two_sites_nest() {
    use acpalius_core::validation::SiteId;
    assert_eq!(
        slice_name(SiteId::new(12).unwrap()),
        "acpalius-cage-12.slice"
    );
    // A user called "a-b" would sit inside the slice of "a" if names were used.
    assert!(!slice_name(SiteId::new(1).unwrap()).contains("site_"));
}

/// Not a test of its own. The Linux job of CI runs it to get the files that
/// the panel would write for a site, then installs them on a real systemd and
/// attacks them (`scripts/ci/isolation-pentest.sh`).
#[test]
#[ignore = "feeds the isolation job of CI, which installs the files on a real systemd"]
fn writes_the_units_for_the_real_systemd_job() {
    let out = std::path::PathBuf::from(std::env::var("ACPALIUS_UNIT_OUT").unwrap());
    let (_dir, mut layout) = layout();
    layout.sites_root = "/home".into();
    layout.pool_dir = "/etc/acpalius/php".into();
    layout.run_root = "/run/acpalius".into();
    let mut the_site = site(Framework::Generic);
    the_site.site_user = acpalius_core::validation::SiteUser::parse("acpsite1").unwrap();
    let isolation = acpalius_core::isolation::Isolation::new(40, 100, 40, 20, 0, 0, 0, 0).unwrap();
    the_site.limits = acpalius_core::models::CageLimits::with_quotas(256, 50, 10, 100)
        .unwrap()
        .with_isolation(isolation);
    let device = std::env::var("ACPALIUS_DEVICE").ok();
    let device = device.as_deref().and_then(clean_device);
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(
        out.join(slice_name(the_site.id)),
        render_slice(&the_site, device).unwrap(),
    )
    .unwrap();
    std::fs::write(
        out.join(unit_name(&the_site.site_user)),
        render_unit(&layout, &the_site).unwrap(),
    )
    .unwrap();
    std::fs::write(
        out.join("acpsite1.conf"),
        render_pool(&layout, &the_site, &Default::default()).unwrap(),
    )
    .unwrap();
}
