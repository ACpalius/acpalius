use acpalius_core::db::config::{SiteConfig, TlsSettings};
use acpalius_core::models::{Framework, IpAction, RuntimeMode};

use super::*;
use crate::testutil::{MockRunner, config, layout, site};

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
    let text = render_vhost(
        &Layout::default(),
        &site(Framework::Generic),
        &config(Framework::Generic),
    )
    .unwrap();
    position(&text, "server_name app.example.com;");
    position(&text, "root /home/site_1/htdocs/app.example.com;");
    position(&text, "fastcgi_pass unix:/run/acpalius/site_1/fpm.sock;");
    position(&text, "access_log /var/log/acpalius/site_1/access.log;");
    position(&text, "disable_symlinks if_not_owner from=/home/site_1;");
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
        let text = render_vhost(&Layout::default(), &site(framework), &config(framework)).unwrap();
        position(&text, "root /home/site_1/htdocs/app.example.com/public;");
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

#[test]
fn templates_keep_their_own_paths_closed() {
    let render =
        |framework| render_vhost(&Layout::default(), &site(framework), &config(framework)).unwrap();
    let cpalius = render(Framework::Cpalius);
    position(&cpalius, "root /home/site_1/htdocs/app.example.com/public;");
    // A rewrite above `location /` would run before the site's access rules.
    assert!(
        position(&cpalius, "/page-cache/_ctx/$1/anon$uri/index.html last;")
            > position(&cpalius, "location / {")
    );
    assert_eq!(cpalius.matches("fastcgi_pass").count(), 1);
    let whmcs = render(Framework::Whmcs);
    let closed = position(&whmcs, "(attachments|downloads|templates_c|vendor|crons)");
    assert!(closed < position(&whmcs, r"location ~ \.php$"));
    let opencart = render(Framework::Opencart);
    position(
        &opencart,
        "location ~* ^/system/storage(/|$) { return 404; }",
    );
    position(&opencart, "_route_=$1");
}

/// `try_files` reads a refused symlink as "no such file" and answers with the
/// front controller. The static handler answers 403, so only a real 404 (or a
/// method static files do not take) may fall through to PHP.
#[test]
fn a_refused_link_is_answered_with_403_not_the_front_controller() {
    for framework in [Framework::Generic, Framework::Laravel, Framework::Symfony] {
        let text = render_vhost(&Layout::default(), &site(framework), &config(framework)).unwrap();
        position(&text, "error_page 404 405 = @front;");
        position(&text, "location @front {");
        position(&text, "rewrite ^ /index.php last;");
        assert!(!text.contains("try_files $uri $uri/"), "{text}");
    }
}

/// The URI patterns of all `location ~* ^/storage... { return 404; }` rules.
fn storage_rules(framework: Framework) -> Vec<regex::Regex> {
    render_vhost(&Layout::default(), &site(framework), &config(framework))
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
        render_vhost(&Layout::default(), &franken, &config(Framework::Generic)),
        Err(ApplyError::Unsupported(_))
    ));
}

#[tokio::test]
async fn apply_tests_the_candidate_before_activating_it() {
    let (_dir, layout) = layout();
    std::fs::write(layout.vhost_dir.join("site_2.conf"), "# other").unwrap();
    std::fs::write(layout.vhost_dir.join("site_1.conf"), "# old").unwrap();
    let (writer, runner) = writer(&layout, MockRunner::default());

    let path = writer
        .apply(&site(Framework::Laravel), &config(Framework::Laravel))
        .await
        .unwrap();

    assert_eq!(path, layout.vhost_dir.join("site_1.conf"));
    let live = std::fs::read_to_string(&path).unwrap();
    assert!(live.contains("server_name app.example.com;"));

    let calls = runner.calls();
    let log_dir = layout.web_log_dir(site(Framework::Laravel).id);
    assert_eq!(calls.len(), 4, "{calls:?}");
    // Root's own folder for the logs; the workers may only pass through it.
    assert_eq!(
        calls[0],
        format!("install -d -o root -g root -m 0750 {log_dir}")
    );
    assert_eq!(calls[1], format!("setfacl -m u:www-data:x {log_dir}"));
    assert!(calls[2].starts_with("openresty -t -c "));
    assert_eq!(
        calls[3],
        "systemctl reload --job-mode=ignore-dependencies openresty"
    );

    // The tested config includes the candidate and the other vhosts, not the old file.
    let harness = &runner.seen_files()[0].1;
    assert!(harness.contains("site_1.conf.tmp\";"));
    assert!(harness.contains("site_2.conf\";"));
    assert!(!harness.contains("site_1.conf\";"));
    assert!(!harness.contains("*.conf"));

    assert!(!layout.vhost_dir.join("site_1.conf.tmp").exists());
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

    let result = writer
        .apply(&site(Framework::Generic), &config(Framework::Generic))
        .await;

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

    let result = writer
        .apply(&site(Framework::Generic), &config(Framework::Generic))
        .await;

    assert!(matches!(result, Err(ApplyError::Activation(_))));
    assert_eq!(std::fs::read_to_string(&live).unwrap(), "# old");
}

#[tokio::test]
async fn refuses_to_guess_when_the_include_line_is_missing() {
    let (_dir, layout) = layout();
    std::fs::write(&layout.openresty_conf, "events {}\nhttp {}\n").unwrap();
    let (writer, runner) = writer(&layout, MockRunner::default());

    let result = writer
        .apply(&site(Framework::Generic), &config(Framework::Generic))
        .await;

    assert!(matches!(result, Err(ApplyError::MissingInclude(_))));
    assert!(runner.calls().is_empty());
    assert!(!layout.vhost_dir.join("site_1.conf").exists());
}

#[tokio::test]
async fn removing_a_vhost_reloads_openresty() {
    let (_dir, layout) = layout();
    let (writer, runner) = writer(&layout, MockRunner::default());
    let target = writer
        .apply(&site(Framework::Generic), &config(Framework::Generic))
        .await
        .unwrap();

    writer.remove(site(Framework::Generic).id).await.unwrap();

    assert!(!target.exists());
    assert_eq!(std::fs::read_dir(&layout.vhost_dir).unwrap().count(), 0);
    let calls = runner.calls();
    assert_eq!(
        calls.last().unwrap(),
        "systemctl reload --job-mode=ignore-dependencies openresty"
    );
    assert!(calls[calls.len() - 2].starts_with("openresty -t -c "));
}

#[tokio::test]
async fn a_vhost_stays_when_openresty_rejects_its_removal() {
    let (_dir, layout) = layout();
    let (first, _) = writer(&layout, MockRunner::default());
    let target = first
        .apply(&site(Framework::Generic), &config(Framework::Generic))
        .await
        .unwrap();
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

#[test]
fn every_generated_vhost_passes_the_rules_for_edited_ones() {
    let layout = Layout::default();
    for framework in Framework::ALL.iter().copied() {
        let site = site(framework);
        let text = render_vhost(&layout, &site, &config(framework)).unwrap();
        acpalius_core::vhost::validate(&text, &vhost_rules(&layout, &site))
            .unwrap_or_else(|error| panic!("{framework:?}: {error}\n{text}"));
    }
}

#[test]
fn an_edited_vhost_is_used_as_is_or_refused() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let mut edited = config(Framework::Generic);
    let generated = render_vhost(&layout, &site, &edited).unwrap();
    let changed = generated.replace("client_max_body_size 64m;", "client_max_body_size 1m;");
    edited.vhost = Some(changed.clone());
    assert_eq!(render_vhost(&layout, &site, &edited).unwrap(), changed);

    edited.vhost = Some(format!(
        "{changed}init_by_lua_block {{ os.execute('id') }}\n"
    ));
    assert!(matches!(
        render_vhost(&layout, &site, &edited),
        Err(ApplyError::Vhost(_))
    ));
}

#[test]
fn the_web_root_and_php_limits_reach_the_vhost() {
    let mut settings = config(Framework::Generic);
    settings.web_root = acpalius_core::php::WebRoot::parse("web/public").unwrap();
    let text = render_vhost(&Layout::default(), &site(Framework::Generic), &settings).unwrap();
    assert!(
        text.contains("root /home/site_1/htdocs/app.example.com/web/public;"),
        "{text}"
    );
    assert!(text.contains("disable_symlinks if_not_owner from=/home/site_1;"));
    assert!(text.contains("client_max_body_size 64m;"));
    assert!(text.contains("fastcgi_read_timeout 90s;"));
}

#[test]
fn the_panel_and_the_daemon_hold_a_vhost_to_the_same_rules() {
    let site = site(Framework::Generic);
    assert_eq!(
        vhost_rules(&Layout::default(), &site),
        acpalius_core::vhost::VhostRules::standard(site.id, &site.site_user, &site.domain)
    );
}

fn network(text: &str) -> acpalius_core::validation::IpNetwork {
    acpalius_core::validation::IpNetwork::parse(text).unwrap()
}

fn restricted() -> SiteConfig {
    use acpalius_core::db::access::{AuthUser, IpRule};
    let mut config = config(Framework::Generic);
    config.access.auth_enabled = true;
    config.access.users = vec![AuthUser {
        id: 1,
        name: acpalius_core::validation::AuthName::parse("jane").unwrap(),
        password_hash: "$6$salt$hash".into(),
    }];
    config.access.rules = vec![
        IpRule {
            id: 1,
            action: IpAction::Allow,
            network: network("10.0.0.0/8"),
        },
        IpRule {
            id: 2,
            action: IpAction::Deny,
            network: network("10.0.0.9"),
        },
    ];
    config
}

#[test]
fn access_rules_refuse_first_and_close_an_allow_list() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let config = restricted();
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    let denied = position(&text, "deny 10.0.0.9;");
    let allowed = position(&text, "allow 10.0.0.0/8;");
    let closed = position(&text, "deny all;");
    assert!(denied < allowed && allowed < closed);
    position(&text, "auth_basic \"Restricted\";");
    position(
        &text,
        &format!(
            "auth_basic_user_file \"{}\";",
            layout.password_file(site.id).display()
        ),
    );
}

#[test]
fn a_suspended_site_answers_503_even_with_an_edited_vhost() {
    let (_dir, layout) = layout();
    let mut site = site(Framework::Generic);
    let config = config(Framework::Generic);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let served = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(!served.contains("return 503; }"));

    site.status = acpalius_core::models::SiteStatus::Suspended;
    let served = compose_vhost(&layout, &site, &config, &base).unwrap();
    let condition = r#"if ($uri !~ "^/\.well-known/acme-challenge/") { return 503; }"#;
    assert!(served.contains(condition), "{served}");
}

#[test]
fn extra_names_redirect_and_maintenance_answers_503() {
    use acpalius_core::db::access::{Addresses, WwwRedirect};
    use acpalius_core::validation::DomainName;

    let (_dir, layout) = layout();
    let site = site(Framework::Generic);
    let mut config = config(Framework::Generic);
    config.access.addresses = Addresses {
        maintenance: true,
        www: WwwRedirect::ToWww,
        redirects: vec![DomainName::parse("old.example.net").unwrap()],
    };
    let base = render_vhost(&layout, &site, &config).unwrap();
    let served = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(
        served.contains("server_name old.example.net www.app.example.com;"),
        "{served}"
    );
    assert!(
        served.contains(r#""^(old\.example\.net|app\.example\.com)$""#),
        "{served}"
    );
    assert!(served.contains("return 301 $scheme://www.app.example.com$request_uri"));
    assert!(served.contains("location @acpalius_down"));
}

#[test]
fn an_unrestricted_vhost_gets_the_transfer_guard() {
    let layout = Layout::default();
    let site = site(Framework::Laravel);
    let config = config(Framework::Laravel);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let composed = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert_ne!(composed, base);
    position(&composed, "if ($acpalius_over_quota) { return 509; }");
    position(
        &composed,
        "access_log /var/log/acpalius/site_1/quota.log acpalius_quota;",
    );
}

#[test]
fn with_varnish_only_the_public_block_listens_on_port_80() {
    let layout = Layout::default();
    let mut site = site(Framework::Generic);
    site.varnish_enabled = true;
    let config = restricted();
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert_eq!(text.matches("listen 80;").count(), 1, "{text}");
    let backend = position(&text, "listen unix:/run/acpalius-varnish/backend.sock;");
    position(
        &text,
        "proxy_pass http://unix:/run/acpalius-varnish/front.sock:;",
    );
    position(&text, "proxy_set_header Authorization \"\";");
    // Visitors are checked where they arrive, not again behind the cache.
    assert!(position(&text, "auth_basic \"") < backend);
    assert_eq!(text.matches("auth_basic \"").count(), 1);
    assert!(
        text[backend..].contains("set_real_ip_from unix:;"),
        "{text}"
    );
}

#[tokio::test]
async fn transfer_block_map_is_tested_before_atomic_activation() {
    let (_dir, layout) = layout();
    std::fs::write(&layout.site_limits_map, "").unwrap();
    let (vhosts, runner) = writer(&layout, MockRunner::default());

    vhosts
        .apply_site_limits_map("app.example.com 1;\n")
        .await
        .unwrap();

    assert_eq!(
        std::fs::read_to_string(&layout.site_limits_map).unwrap(),
        "app.example.com 1;\n"
    );
    let calls = runner.calls();
    assert!(calls[0].starts_with("openresty -t -c "));
    assert_eq!(
        calls[1],
        "systemctl reload --job-mode=ignore-dependencies openresty"
    );
}

#[tokio::test]
async fn a_rejected_transfer_block_map_keeps_the_live_map() {
    let (_dir, layout) = layout();
    std::fs::write(&layout.site_limits_map, "old.example.com 1;\n").unwrap();
    let (vhosts, runner) = writer(&layout, MockRunner::failing("openresty -t"));

    let result = vhosts.apply_site_limits_map("app.example.com 1;\n").await;

    assert!(matches!(result, Err(ApplyError::Rejected { .. })));
    assert_eq!(
        std::fs::read_to_string(&layout.site_limits_map).unwrap(),
        "old.example.com 1;\n"
    );
    assert!(
        !runner
            .calls()
            .iter()
            .any(|call| call == "systemctl reload --job-mode=ignore-dependencies openresty")
    );
}

#[tokio::test]
async fn the_password_file_follows_basic_auth() {
    let (_dir, layout) = layout();
    let (vhosts, runner) = writer(&layout, MockRunner::default());
    let site = site(Framework::Generic);
    let file = layout.password_file(site.id);

    vhosts.apply(&site, &restricted()).await.unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "jane:$6$salt$hash\n");
    assert!(
        runner
            .calls()
            .iter()
            .any(|call| call.starts_with("chmod 0640"))
    );
    // The editor gets the vhost without what the panel added.
    let shown = fs::read_to_string(layout.base_dir.join("site_1.conf")).unwrap();
    assert!(!shown.contains("auth_basic"), "{shown}");

    vhosts
        .apply(&site, &config(Framework::Generic))
        .await
        .unwrap();
    assert!(!file.exists());
}

fn with_tls(force_https: bool) -> SiteConfig {
    let mut config = config(Framework::Generic);
    config.tls = Some(TlsSettings { force_https });
    config
}

#[test]
fn a_site_with_a_certificate_listens_on_443_from_its_own_files() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let config = with_tls(false);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    let (chain, key) = layout.site_cert_files(site.id);
    position(&text, "listen 443 ssl;");
    position(&text, "listen [::]:443 ssl;");
    position(&text, &format!("ssl_certificate \"{}\";", chain.display()));
    position(
        &text,
        &format!("ssl_certificate_key \"{}\";", key.display()),
    );
    position(&text, "ssl_protocols TLSv1.2 TLSv1.3;");
    assert!(!text.contains("return 301"), "{text}");
    // Still reachable over HTTP.
    assert_eq!(text.matches("listen 80;").count(), 1);
}

#[test]
fn forcing_https_redirects_plain_requests() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let config = with_tls(true);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    position(
        &text,
        "if ($scheme = http) { return 301 https://$host$request_uri; }",
    );
}

#[test]
fn without_a_certificate_there_is_no_tls() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let config = config(Framework::Generic);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(!text.contains("443") && !text.contains("ssl_"), "{text}");
}

#[test]
fn with_varnish_tls_ends_in_the_public_block() {
    let layout = Layout::default();
    let mut site = site(Framework::Generic);
    site.varnish_enabled = true;
    let config = with_tls(true);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    let backend = position(&text, "listen unix:/run/acpalius-varnish/backend.sock;");
    assert_eq!(text.matches("listen 443 ssl;").count(), 1, "{text}");
    assert!(position(&text, "listen 443 ssl;") < backend);
    assert!(position(&text, "ssl_certificate_key") < backend);
}

fn of_kind(kind: acpalius_core::models::SiteKind) -> String {
    let mut site = site(Framework::Generic);
    site.kind = kind;
    render_vhost(&Layout::default(), &site, &config(Framework::Generic)).unwrap()
}

#[test]
fn a_wordpress_vhost_keeps_php_out_of_uploads_and_hides_its_config() {
    let text = of_kind(acpalius_core::models::SiteKind::Wordpress);
    position(&text, "fastcgi_pass unix:/run/acpalius/site_1/fpm.sock;");
    position(&text, "wp-config");
    position(&text, "uploads");
    position(&text, "disable_symlinks if_not_owner from=/home/site_1;");
}

#[test]
fn a_static_vhost_runs_no_php_and_answers_php_files_with_404() {
    let text = of_kind(acpalius_core::models::SiteKind::Static);
    assert!(!text.contains("fastcgi_pass"), "{text}");
    position(&text, "root /home/site_1/htdocs/app.example.com;");
    position(&text, "disable_symlinks if_not_owner from=/home/site_1;");
    position(&text, "return 404");
}

#[test]
fn a_proxy_vhost_sends_requests_to_its_upstream_and_serves_no_files() {
    let upstream =
        acpalius_core::validation::ProxyUpstream::parse("http://203.0.113.10:3000").unwrap();
    let text = of_kind(acpalius_core::models::SiteKind::Proxy(upstream));
    assert!(!text.contains("fastcgi_pass"), "{text}");
    position(&text, "proxy_pass http://203.0.113.10:3000");
    position(&text, "server_name app.example.com;");
    position(&text, "X-Forwarded-For");
    position(&text, "access_log /var/log/acpalius/site_1/access.log;");
}

#[test]
fn a_cloudflare_only_site_refuses_what_did_not_come_through_cloudflare() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let mut config = config(Framework::Generic);
    config.access.cloudflare_only = true;
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(text.starts_with("geo $realip_remote_addr $acpalius_cf_1 {"));
    position(&text, "    173.245.48.0/20 1;");
    position(&text, "    2c0f:f248::/32 1;");
    position(&text, "set_real_ip_from 104.16.0.0/13;");
    position(&text, "real_ip_header CF-Connecting-IP;");
    position(&text, "set $acpalius_cfok_1 $acpalius_cf_1;");
    position(&text, "if ($acpalius_cfok_1 = 0) { return 403; }");
    // The certificate check must still reach the site.
    position(&text, "set $acpalius_cfok_1 1; }");
}

#[test]
fn a_site_that_takes_everyone_still_reads_the_visitor_address_from_cloudflare() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let config = config(Framework::Generic);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    // The real address is read for every site, so logs and IP rules see the
    // visitor; only traffic that is not from Cloudflare is refused when asked.
    position(&text, "set_real_ip_from 104.16.0.0/13;");
    position(&text, "real_ip_header CF-Connecting-IP;");
    assert!(!text.contains("geo "));
    assert!(!text.contains("return 403; }"));
}

#[test]
fn a_plain_php_site_can_answer_404_for_unknown_addresses() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let mut config = config(Framework::Generic);
    let base = render_vhost(&layout, &site, &config).unwrap();
    position(&base, "error_page 404 405 = @front;");
    config.access.options.strict_404 = true;
    let base = render_vhost(&layout, &site, &config).unwrap();
    assert!(!base.contains("error_page 404 405 = @front;"));
    assert!(base.contains("location ~ \\.php$"));
}

#[test]
fn a_site_is_hardened_unless_it_says_otherwise() {
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let mut config = config(Framework::Generic);
    let base = render_vhost(&layout, &site, &config).unwrap();

    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    position(
        &text,
        "add_header X-Content-Type-Options \"nosniff\" always;",
    );
    position(&text, SENSITIVE_FILES);
    // HSTS needs both the switch and a certificate.
    config.access.hardening.hsts = true;
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(!text.contains("Strict-Transport-Security"));
    config.tls = Some(TlsSettings { force_https: true });
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    position(&text, "Strict-Transport-Security");

    config.access.hardening.security_headers = false;
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(!text.contains("X-Frame-Options"));
    assert!(!text.contains("xmlrpc"));
}

#[test]
fn wordpress_loses_xmlrpc_and_gets_a_slower_sign_in() {
    let layout = Layout::default();
    let mut site = site(Framework::Generic);
    site.kind = SiteKind::Wordpress;
    let mut config = config(Framework::Generic);
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    position(&text, "location = /xmlrpc.php { return 404; }");
    position(&text, "limit_req zone=acpalius_login burst=10 nodelay;");
    config.access.hardening.block_xmlrpc = false;
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(!text.contains("xmlrpc"));
}

#[test]
fn ready_made_settings_and_path_rules_end_up_in_the_vhost() {
    use acpalius_core::vhost_rules::{NewRule, Rule, RuleKind, VhostOptions};

    let rule = |id, kind, path: &str, value: &str| {
        let new = NewRule::from_parts(kind, path, value).unwrap();
        Rule {
            id,
            kind: new.kind,
            path: new.path,
            value: new.value,
        }
    };
    let layout = Layout::default();
    let site = site(Framework::Generic);
    let mut config = config(Framework::Generic);
    config.access.options = VhostOptions::parse("gzip,hotlink,asset_cache,block_bots");
    config.access.path_rules = vec![
        rule(1, RuleKind::Hide, "/private/", ""),
        rule(2, RuleKind::Deny, "/dump.sql.bak", ""),
        rule(3, RuleKind::Protect, "/admin", "ann:$6$salt$abc"),
        rule(4, RuleKind::IpOnly, "/panel", "203.0.113.7"),
        rule(5, RuleKind::Redirect, "/old", "301 /new"),
    ];
    let base = render_vhost(&layout, &site, &config).unwrap();
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    for wanted in [
        "gzip on;",
        "location ^~ /private/ { return 404; }",
        "location = /private { return 404; }",
        "location = /dump.sql.bak { return 403; }",
        "location = /old { return 301 \"/new\"; }",
        "auth_basic $acpalius_dirauth_1;",
        "auth_basic_user_file $acpalius_dirfile_1;",
        "map $uri $acpalius_dirauth_1 {",
        "\"~^(/index\\.php)?/admin(/|$)\" \"Restricted\";",
        "location = /index.php/private { return 404; }",
        "_1_r3.htpasswd",
        "geo $remote_addr $acpalius_ipok_1_0 {",
        "if (\"$acpalius_ipneed_1_0$acpalius_ipok_1_0\" = \"10\") { return 403; }",
        "valid_referers none blocked server_names",
        "expires 30d;",
        "$http_user_agent",
    ] {
        position(&text, wanted);
    }
    // With sitewide Basic Auth the folder keeps its own users, and everything
    // else falls to the site's: still one `auth_basic`.
    config.access.auth_enabled = true;
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    position(&text, "default \"Restricted\";");
    position(&text, "auth_basic $acpalius_dirauth_1;");
    assert!(!text.contains("auth_basic \"Restricted\";"));
    // Nothing chosen, nothing added.
    config.access.path_rules.clear();
    config.access.options = VhostOptions::default();
    config.access.auth_enabled = false;
    let text = compose_vhost(&layout, &site, &config, &base).unwrap();
    assert!(!text.contains("gzip on;") && !text.contains("acpalius_dirauth"));
}

#[tokio::test]
async fn a_proof_is_answered_on_443_only_while_it_runs() {
    let (_dir, layout) = layout();
    let (writer, _) = writer(&layout, MockRunner::default());
    let id = site(Framework::Generic).id;
    let names = ["example.com".to_owned(), "www.example.com".to_owned()];

    let path = writer
        .open_challenge(id, &names, "/tls/c.pem".as_ref(), "/tls/k.pem".as_ref())
        .await
        .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("listen 443 ssl;"));
    assert!(text.contains("server_name example.com www.example.com;"));
    assert!(text.contains("/.well-known/acme-challenge/"));

    writer.close_challenge(id).await.unwrap();
    assert!(!path.exists());
}
