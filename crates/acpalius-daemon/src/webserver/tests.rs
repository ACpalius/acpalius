use acpalius_core::models::{Framework, RuntimeMode};

use super::*;
use crate::testutil::{MockRunner, layout, site};

fn writer(layout: &Layout, runner: MockRunner) -> (VhostWriter<MockRunner>, Arc<MockRunner>) {
    let runner = Arc::new(runner);
    (
        VhostWriter::new(Arc::new(layout.clone()), runner.clone()),
        runner,
    )
}

fn position(haystack: &str, needle: &str) -> usize {
    let found = haystack.find(needle);
    assert!(found.is_some(), "{needle:?} missing in:\n{haystack}");
    found.unwrap_or_default()
}

#[test]
fn generic_vhost_serves_the_site_through_its_own_socket() {
    let text = render_vhost(&Layout::default(), &site(Framework::Generic)).unwrap();
    position(&text, "server_name app.example.com;");
    position(&text, "root /srv/sites/site_1/current;");
    position(&text, "fastcgi_pass unix:/run/acpalius/site_1/fpm.sock;");
    position(&text, "access_log /var/log/acpalius/site_1/access.log;");
    position(&text, "disable_symlinks if_not_owner from=$document_root;");
    assert!(!text.contains("(storage|var)"));
}

#[test]
fn framework_vhosts_lock_sensitive_paths_before_php() {
    for (framework, directory_rule) in [
        (
            Framework::Laravel,
            r"location ~* ^/var(/|$) { return 404; }",
        ),
        (
            Framework::Symfony,
            r"location ~* ^/(storage|var)(/|$) { return 404; }",
        ),
    ] {
        let text = render_vhost(&Layout::default(), &site(framework)).unwrap();
        position(&text, "root /srv/sites/site_1/current/public;");
        let php = position(&text, "location = /index.php");
        for rule in [
            r"location ~ /\.(?!well-known/) { return 404; }",
            r"location ~* /composer\.[^/]*$ { return 404; }",
            directory_rule,
        ] {
            assert!(position(&text, rule) < php, "{rule} must precede PHP");
        }
        // Only the front controller may execute.
        position(&text, r"location ~ \.php$ { return 404; }");
        assert_eq!(text.matches("fastcgi_pass").count(), 1);
    }
}

/// The URI patterns of all `location ~* ^/storage... { return 404; }` rules.
fn storage_rules(framework: Framework) -> Vec<regex::Regex> {
    render_vhost(&Layout::default(), &site(framework))
        .unwrap()
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("location ~* ")?
                .strip_suffix(" { return 404; }")
        })
        .filter(|pattern| pattern.contains("storage"))
        .map(|pattern| regex::Regex::new(&format!("(?i){pattern}")).unwrap())
        .collect()
}

#[test]
fn laravel_serves_storage_files_but_never_php_under_storage() {
    let rules = storage_rules(Framework::Laravel);
    let blocked = |uri: &str| rules.iter().any(|rule| rule.is_match(uri));
    for uri in [
        "/storage/avatar.png",
        "/storage/a/b/report.pdf",
        "/storage/php-guide.txt",
    ] {
        assert!(!blocked(uri), "{uri} must be served");
    }
    for uri in [
        "/storage/shell.php",
        "/storage/a/b/SHELL.PhP",
        "/storage/shell.php/x.png",
        "/storage/index.php",
        "/storage/x.phtml",
        "/storage/x.phar",
        "/storage/x.php7",
    ] {
        assert!(blocked(uri), "{uri} must be 404");
    }
}

#[test]
fn symfony_keeps_the_whole_storage_directory_closed() {
    let rules = storage_rules(Framework::Symfony);
    assert!(
        rules
            .iter()
            .any(|rule| rule.is_match("/storage/avatar.png"))
    );
}

#[test]
fn frankenphp_is_refused_for_now() {
    let mut franken = site(Framework::Laravel);
    franken.runtime_mode = RuntimeMode::FrankenPhp;
    assert!(matches!(
        render_vhost(&Layout::default(), &franken),
        Err(ApplyError::Unsupported(_))
    ));
}

#[tokio::test]
async fn apply_tests_the_candidate_before_activating_it() {
    let (_dir, layout) = layout();
    std::fs::write(layout.vhost_dir.join("site_2.conf"), "# other").unwrap();
    std::fs::write(layout.vhost_dir.join("site_1.conf"), "# old").unwrap();
    let (writer, runner) = writer(&layout, MockRunner::default());

    let path = writer.apply(&site(Framework::Laravel)).await.unwrap();

    assert_eq!(path, layout.vhost_dir.join("site_1.conf"));
    let live = std::fs::read_to_string(&path).unwrap();
    assert!(live.contains("server_name app.example.com;"));

    let calls = runner.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].starts_with("openresty -t -c "));
    assert_eq!(calls[1], "systemctl reload openresty");

    // The tested config includes the candidate and the other vhosts, not the old file.
    let harness = &runner.seen_files()[0].1;
    assert!(harness.contains("site_1.conf.tmp\";"));
    assert!(harness.contains("site_2.conf\";"));
    assert!(!harness.contains("site_1.conf\";"));
    assert!(!harness.contains("*.conf"));

    assert!(!layout.vhost_dir.join("site_1.conf.tmp").exists());
    assert!(std::path::Path::new(&layout.web_log_dir(site(Framework::Laravel).id)).is_dir());
    let leftovers: Vec<_> = std::fs::read_dir(layout.openresty_conf.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("acpalius-test"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test]
async fn a_rejected_config_changes_nothing() {
    let (_dir, layout) = layout();
    let live = layout.vhost_dir.join("site_1.conf");
    std::fs::write(&live, "# old").unwrap();
    let (writer, runner) = writer(&layout, MockRunner::failing("openresty -t"));

    let result = writer.apply(&site(Framework::Generic)).await;

    assert!(matches!(result, Err(ApplyError::Rejected { .. })));
    assert_eq!(std::fs::read_to_string(&live).unwrap(), "# old");
    assert!(!layout.vhost_dir.join("site_1.conf.tmp").exists());
    assert!(!runner.calls().iter().any(|c| c.contains("reload")));
}

#[tokio::test]
async fn a_failed_reload_restores_the_previous_vhost() {
    let (_dir, layout) = layout();
    let live = layout.vhost_dir.join("site_1.conf");
    std::fs::write(&live, "# old").unwrap();
    let (writer, _) = writer(&layout, MockRunner::failing("reload"));

    let result = writer.apply(&site(Framework::Generic)).await;

    assert!(matches!(result, Err(ApplyError::Activation(_))));
    assert_eq!(std::fs::read_to_string(&live).unwrap(), "# old");
}

#[tokio::test]
async fn refuses_to_guess_when_the_include_line_is_missing() {
    let (_dir, layout) = layout();
    std::fs::write(&layout.openresty_conf, "events {}\nhttp {}\n").unwrap();
    let (writer, runner) = writer(&layout, MockRunner::default());

    let result = writer.apply(&site(Framework::Generic)).await;

    assert!(matches!(result, Err(ApplyError::MissingInclude(_))));
    assert!(runner.calls().is_empty());
    assert!(!layout.vhost_dir.join("site_1.conf").exists());
}

#[tokio::test]
async fn removing_a_vhost_reloads_openresty() {
    let (_dir, layout) = layout();
    let (writer, runner) = writer(&layout, MockRunner::default());
    let target = writer.apply(&site(Framework::Generic)).await.unwrap();

    writer.remove(site(Framework::Generic).id).await.unwrap();

    assert!(!target.exists());
    assert_eq!(std::fs::read_dir(&layout.vhost_dir).unwrap().count(), 0);
    let calls = runner.calls();
    assert_eq!(calls.last().unwrap(), "systemctl reload openresty");
    assert!(calls[calls.len() - 2].starts_with("openresty -t -c "));
}

#[tokio::test]
async fn a_vhost_stays_when_openresty_rejects_its_removal() {
    let (_dir, layout) = layout();
    let (first, _) = writer(&layout, MockRunner::default());
    let target = first.apply(&site(Framework::Generic)).await.unwrap();
    let before = std::fs::read_to_string(&target).unwrap();

    let (failing, _) = writer(&layout, MockRunner::failing("openresty -t"));
    assert!(failing.remove(site(Framework::Generic).id).await.is_err());

    assert_eq!(std::fs::read_to_string(&target).unwrap(), before);
}

#[tokio::test]
async fn removing_a_missing_vhost_does_nothing() {
    let (_dir, layout) = layout();
    let (writer, runner) = writer(&layout, MockRunner::default());
    writer.remove(site(Framework::Generic).id).await.unwrap();
    assert!(runner.calls().is_empty());
}
