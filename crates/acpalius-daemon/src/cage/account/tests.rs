use acpalius_core::models::Framework;

use super::*;
use crate::testutil::{MockRunner, layout, site};

/// Commands with the temporary sites root shortened to `/srv/sites`.
async fn run(framework: Framework, runner: MockRunner, layout: &Layout) -> Vec<String> {
    ensure(&runner, layout, &site(framework)).await.unwrap();
    runner
        .calls()
        .iter()
        .map(|call| call.replace(&layout.sites_root, "/srv/sites"))
        .collect()
}

fn has(calls: &[String], call: &str) {
    assert!(
        calls.iter().any(|c| c == call),
        "{call:?} not in {calls:#?}"
    );
}

#[tokio::test]
async fn creates_a_shell_less_system_account_when_missing() {
    let (_dir, layout) = layout();
    let calls = run(Framework::Generic, MockRunner::failing("id -u"), &layout).await;
    assert_eq!(calls[0], "id -u site_1");
    assert_eq!(
        calls[1],
        "useradd --system --user-group --no-create-home --home-dir /srv/sites/site_1 \
         --shell /usr/sbin/nologin site_1"
    );
}

#[tokio::test]
async fn an_existing_account_is_forced_back_to_nologin() {
    let (_dir, layout) = layout();
    let calls = run(Framework::Generic, MockRunner::default(), &layout).await;
    assert_eq!(calls[1], "usermod --shell /usr/sbin/nologin site_1");
    assert!(!calls.iter().any(|c| c.starts_with("useradd")));
    // No shared group: that would break the isolation between sites.
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("--groups") || c.contains("-aG"))
    );
}

#[tokio::test]
async fn the_chroot_is_root_owned_and_the_contents_belong_to_the_site() {
    let (_dir, layout) = layout();
    let calls = run(Framework::Generic, MockRunner::default(), &layout).await;
    has(
        &calls,
        "install -d -o root -g site_1 -m 0750 /srv/sites/site_1",
    );
    has(
        &calls,
        "install -d -o site_1 -g site_1 -m 0750 /srv/sites/site_1/releases \
         /srv/sites/site_1/shared /srv/sites/site_1/logs",
    );
    has(
        &calls,
        "install -d -o site_1 -g site_1 -m 0700 /srv/sites/site_1/tmp",
    );
    has(
        &calls,
        "setfacl -m u:www-data:x /srv/sites/site_1 /srv/sites/site_1/shared",
    );
    has(
        &calls,
        "setfacl -m u:www-data:rx,d:u:www-data:rx /srv/sites/site_1/releases",
    );
    has(
        &calls,
        "ln -s -n releases/initial /srv/sites/site_1/current",
    );
    // The web server follows this link only if its owner matches the target's.
    has(&calls, "chown -h site_1:site_1 /srv/sites/site_1/current");
}

#[tokio::test]
async fn root_never_works_below_a_directory_the_site_user_controls() {
    let (_dir, layout) = layout();
    let calls = run(Framework::Laravel, MockRunner::default(), &layout).await;
    for call in &calls {
        let nested = ["/releases/", "/shared/", "/tmp/", "/logs/"]
            .iter()
            .any(|part| call.contains(part));
        assert!(
            !nested || call.starts_with("runuser -u site_1 -- "),
            "root would follow user symlinks: {call}"
        );
    }
    has(
        &calls,
        "runuser -u site_1 -- install -d -m 0750 /srv/sites/site_1/releases/initial \
         /srv/sites/site_1/releases/initial/public",
    );
    has(
        &calls,
        "runuser -u site_1 -- setfacl -m u:www-data:rx,d:u:www-data:rx \
         /srv/sites/site_1/shared/storage/app/public",
    );
}

#[tokio::test]
async fn an_existing_release_link_is_left_alone() {
    let (_dir, layout) = layout();
    let site_dir = std::path::PathBuf::from(format!("{}/site_1", layout.sites_root));
    std::fs::create_dir_all(&site_dir).unwrap();
    std::fs::write(site_dir.join("current"), "a deployed release").unwrap();

    let calls = run(Framework::Laravel, MockRunner::default(), &layout).await;

    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("ln ") || c.contains("releases/initial"))
    );
}

#[tokio::test]
async fn a_failing_command_stops_provisioning() {
    let (_dir, layout) = layout();
    let runner = MockRunner::failing("setfacl");
    let result = ensure(&runner, &layout, &site(Framework::Generic)).await;
    assert!(matches!(result, Err(ApplyError::CommandFailed { .. })));
    assert!(!runner.calls().iter().any(|c| c.starts_with("ln ")));
}
