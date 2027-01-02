use acpalius_core::validation::{CacheExclusions, DomainName};

use super::*;
use crate::testutil::{MockRunner, layout};

fn cached(exclusions: &str) -> Vec<Cached> {
    vec![Cached {
        domain: DomainName::parse("app.example.com").unwrap(),
        exclusions: CacheExclusions::parse(exclusions).unwrap(),
    }]
}

struct Fixture {
    _dir: tempfile::TempDir,
    layout: Layout,
    varnish: Varnish<MockRunner>,
    runner: Arc<MockRunner>,
}

fn fixture(runner: MockRunner) -> Fixture {
    let (dir, layout) = layout();
    std::fs::write(&layout.varnishd, "").unwrap();
    std::fs::create_dir_all(layout.varnish_vcl.parent().unwrap()).unwrap();
    let runner = Arc::new(runner);
    Fixture {
        _dir: dir,
        varnish: Varnish::new(Arc::new(layout.clone()), runner.clone()),
        layout,
        runner,
    }
}

#[test]
fn excluded_paths_are_passed_only_for_their_site() {
    let (_dir, layout) = layout();
    let text = render_vcl(&layout, &cached("/admin\n/wp-login.php")).unwrap();
    assert!(
        text.contains("if (req.http.host == \"app.example.com\") {"),
        "{text}"
    );
    assert!(text.contains("if (req.url ~ \"^/admin\")"), "{text}");
    assert!(
        text.contains(r#"if (req.url ~ "^/wp-login\.php")"#),
        "{text}"
    );
    assert!(text.contains(".path = "), "{text}");
    assert!(
        !render_vcl(&layout, &cached(""))
            .unwrap()
            .contains("req.http.host")
    );
}

#[tokio::test]
async fn a_vcl_that_does_not_compile_leaves_the_old_one() {
    let f = fixture(MockRunner::failing("varnishd -C"));
    std::fs::write(&f.layout.varnish_vcl, "old").unwrap();
    assert!(f.varnish.sync(&cached("/admin")).await.is_err());
    assert_eq!(
        std::fs::read_to_string(&f.layout.varnish_vcl).unwrap(),
        "old"
    );
    assert!(!f.runner.calls().iter().any(|call| call.contains("reload")));
}

#[tokio::test]
async fn an_unchanged_vcl_is_not_reloaded() {
    let f = fixture(MockRunner::default());
    f.varnish.sync(&cached("")).await.unwrap();
    let calls = f.runner.calls().len();
    f.varnish.sync(&cached("")).await.unwrap();
    assert_eq!(
        f.runner.calls()[calls..],
        ["systemctl enable --now varnish"]
    );
}

#[tokio::test]
async fn it_runs_only_while_a_site_uses_it() {
    let f = fixture(MockRunner::default());
    f.varnish.prepare(false).await.unwrap();
    let stop = "systemctl disable --now varnish".to_owned();
    assert!(f.runner.calls().contains(&stop));
    assert!(!f.runner.calls().iter().any(|c| c.contains("start")));

    // No excluded paths: the VCL is the same, and it still has to start.
    f.varnish.sync(&cached("")).await.unwrap();
    assert_eq!(
        f.runner.calls().last().map(String::as_str),
        Some("systemctl enable --now varnish")
    );
    f.varnish.sync(&[]).await.unwrap();
    assert_eq!(f.runner.calls().last(), Some(&stop));
}

#[tokio::test]
async fn purging_bans_one_host() {
    let f = fixture(MockRunner::default());
    let domain = DomainName::parse("app.example.com").unwrap();
    f.varnish.purge(&domain).await.unwrap();
    assert_eq!(
        f.runner.calls(),
        ["varnishadm ban req.http.host == app.example.com"]
    );
}

#[test]
fn an_older_vcl_gets_the_probe_guard_first() {
    for old in [
        "sub vcl_recv {\n    return (pass);\n}\n",
        "sub vcl_recv {\r\n}",
    ] {
        let new = super::guarded(old).expect("has vcl_recv");
        assert!(new.find(super::PROBE_GUARD) < new.find('}'));
        assert!(new.contains(super::PROBE_GUARD));
    }
    assert!(super::guarded("vcl 4.1;").is_none());
}
