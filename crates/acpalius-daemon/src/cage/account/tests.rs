use acpalius_core::models::Framework;

use super::*;
use crate::testutil::{MockRunner, layout, pool, site};

/// What `getent` prints for an account of the test site.
fn passwd(layout: &Layout, comment: &str, shell: &str) -> String {
    format!(
        "site_1:x:998:998:{comment}:{}/site_1:{shell}\n",
        layout.sites_root
    )
}

/// A server where the account of the test site is there already.
fn existing(layout: &Layout) -> MockRunner {
    let line = passwd(layout, "ACpalius site", NOLOGIN);
    MockRunner::answering(&[("getent passwd site_1", &line)])
}

/// Commands with the temporary sites root shortened to `/home`.
fn shortened(runner: &MockRunner, layout: &Layout) -> Vec<String> {
    runner
        .calls()
        .iter()
        .map(|call| call.replace(&layout.sites_root, "/home"))
        .collect()
}

async fn ensured(framework: Framework, runner: MockRunner, layout: &Layout) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(&dir).await;
    ensure(&runner, layout, &pool, &site(framework))
        .await
        .unwrap();
    shortened(&runner, layout)
}

fn has(calls: &[String], call: &str) {
    assert!(
        calls.iter().any(|c| c == call),
        "{call:?} not in {calls:#?}"
    );
}

#[tokio::test]
async fn creates_a_marked_shell_less_account_when_missing() {
    let (_dir, layout) = layout();
    let calls = ensured(Framework::Generic, MockRunner::default(), &layout).await;
    assert_eq!(calls[0], "getent passwd site_1");
    // A number of its own, never one a removed account had.
    has(&calls, "groupadd --gid 400000 site_1");
    has(
        &calls,
        "useradd --system --no-user-group --uid 400000 --gid 400000 --no-create-home \
         --home-dir /home/site_1 --shell /usr/sbin/nologin --comment ACpalius site site_1",
    );
    // No shared group: that would break the isolation between sites.
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("--groups") || c.contains("-aG"))
    );
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake passwd line cannot hold a Windows path: its `:` ends the field"
)]
async fn an_account_that_is_not_ours_is_never_taken_over() {
    let (_dir, layout) = layout();
    for line in [
        passwd(&layout, "Ali", NOLOGIN),
        passwd(&layout, "ACpalius site", "/bin/bash"),
        "site_1:x:1000:1000:ACpalius site:/root:/usr/sbin/nologin\n".to_owned(),
    ] {
        let runner = MockRunner::answering(&[("getent passwd site_1", &line)]);
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let result = ensure(&runner, &layout, &pool, &site(Framework::Generic)).await;
        assert!(
            matches!(result, Err(ApplyError::CommandFailed { .. })),
            "{line}"
        );
        assert_eq!(runner.calls(), ["getent passwd site_1"], "{line}");
    }
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake passwd line cannot hold a Windows path: its `:` ends the field"
)]
async fn deleting_a_site_leaves_another_persons_account_and_files_alone() {
    let (_dir, layout) = layout();
    let line = passwd(&layout, "Ali", "/bin/bash");
    let runner = MockRunner::answering(&[("getent passwd site_1", &line)]);
    let home = std::path::PathBuf::from(format!("{}/site_1", layout.sites_root));
    std::fs::create_dir_all(home.join("tmp")).unwrap();
    let site = site(Framework::Generic);

    remove(&runner, &layout, site.id, &site.site_user)
        .await
        .unwrap();

    assert_eq!(runner.calls(), ["getent passwd site_1"]);
    assert!(home.join("tmp").exists());
}

#[tokio::test]
async fn deleting_a_site_from_before_the_move_keeps_its_files() {
    let (_dir, layout) = layout();
    let line = "site_1:x:998:998::/srv/sites/site_1:/usr/sbin/nologin\n";
    let runner = MockRunner::answering(&[("getent passwd site_1", line)]);
    let site = site(Framework::Generic);

    remove(&runner, &layout, site.id, &site.site_user)
        .await
        .unwrap();

    assert_eq!(
        runner.calls(),
        [
            "getent passwd site_1",
            "pkill -KILL -u site_1",
            "userdel site_1"
        ]
    );
}

#[tokio::test]
#[cfg_attr(
    not(unix),
    ignore = "a fake passwd line cannot hold a Windows path: its `:` ends the field"
)]
async fn the_chroot_is_root_owned_and_the_contents_belong_to_the_site() {
    let (_dir, layout) = layout();
    let calls = ensured(Framework::Generic, existing(&layout), &layout).await;
    assert!(!calls.iter().any(|c| c.starts_with("useradd")));
    has(&calls, "install -d -o root -g root -m 0755 /home/site_1");
    has(
        &calls,
        "install -d -o site_1 -g site_1 -m 0750 /home/site_1/htdocs /home/site_1/tmp \
         /home/site_1/logs",
    );
    has(
        &calls,
        "runuser -u site_1 -- install -d -m 0750 /home/site_1/htdocs/app.example.com",
    );
    has(
        &calls,
        "runuser -u site_1 -- setfacl -m u:www-data:x /home/site_1/htdocs",
    );
    has(
        &calls,
        "runuser -u site_1 -- setfacl -m u:www-data:rx,d:u:www-data:rx \
         /home/site_1/htdocs/app.example.com",
    );
}

#[tokio::test]
async fn root_never_works_below_a_directory_the_site_user_controls() {
    let (_dir, layout) = layout();
    let calls = ensured(Framework::Laravel, existing(&layout), &layout).await;
    for call in &calls {
        let nested = ["/htdocs/", "/tmp/", "/logs/"]
            .iter()
            .any(|part| call.contains(part));
        assert!(
            !nested || call.starts_with("runuser -u site_1 -- "),
            "root would follow user symlinks: {call}"
        );
    }
    has(
        &calls,
        "runuser -u site_1 -- tee /home/site_1/htdocs/app.example.com/public/index.php",
    );
}

#[tokio::test]
async fn a_project_with_files_gets_no_welcome_page() {
    let (_dir, layout) = layout();
    let line = passwd(&layout, "ACpalius site", NOLOGIN);
    let runner = MockRunner::answering(&[
        ("getent passwd site_1", line.as_str()),
        ("-print -quit", "something\n"),
    ]);
    let calls = ensured(Framework::Generic, runner, &layout).await;
    assert!(!calls.iter().any(|c| c.contains(" tee ")));
}

#[tokio::test]
async fn a_failing_command_stops_provisioning() {
    let (_dir, layout) = layout();
    let runner = MockRunner::failing("setfacl");
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(&dir).await;
    let result = ensure(&runner, &layout, &pool, &site(Framework::Generic)).await;
    assert!(matches!(result, Err(ApplyError::CommandFailed { .. })));
    assert!(!runner.calls().iter().any(|c| c.contains(" tee ")));
}

#[test]
fn the_welcome_page_says_what_acpalius_is_and_where_to_ask() {
    use acpalius_core::models::SiteKind;
    let mut php = site(Framework::Generic);
    let (file, page) = welcome_page(&php, "app.example.com").unwrap();
    assert_eq!(file, "index.php");
    assert!(page.contains("app.example.com"));
    assert!(page.contains("PHP_MAJOR_VERSION"));
    assert!(page.contains("data:image/png;base64,"));
    assert!(page.contains("https://www.cpalius.com/tr/forums/forum/acpalius"));
    assert!(page.contains("https://github.com/ACpalius/acpalius"));
    assert!(!page.contains("__"), "a placeholder is left in the page");

    php.kind = SiteKind::Static;
    let (file, page) = welcome_page(&php, "app.example.com").unwrap();
    assert_eq!(file, "index.html");
    assert!(!page.contains("<?"));
}

#[test]
fn a_reverse_proxy_has_no_welcome_page() {
    use acpalius_core::models::SiteKind;
    use acpalius_core::validation::ProxyUpstream;
    let mut proxy = site(Framework::Generic);
    proxy.kind = SiteKind::Proxy(ProxyUpstream::parse("https://example.org").unwrap());
    assert!(welcome_page(&proxy, "app.example.com").is_none());
}
