//! OpenResty vhosts: render with Askama, test, then swap in atomically.

mod pages;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use acpalius_core::db::access::{Access, Addresses, WwwRedirect};
use acpalius_core::db::config::{SiteConfig, TlsSettings};
use acpalius_core::models::{Framework, IpAction, RuntimeMode, Site, SiteKind, SiteStatus};
use acpalius_core::validation::SiteId;
use acpalius_core::vhost::{self, VhostError, VhostRules};
use acpalius_core::vhost_rules::{RuleKind, VhostOptions};
use askama::Template;
use tokio::sync::Mutex;

use crate::atomic::{Committed, StagedFile, remove_if_exists};
use crate::layout::Layout;
use crate::system::CommandRunner;

const MAX_TOOL_OUTPUT: usize = 4096;

#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("{0} is not supported yet")]
    Unsupported(&'static str),
    #[error("template rendering failed: {0}")]
    Render(#[from] askama::Error),
    #[error("file operation failed: {0}")]
    Io(#[from] io::Error),
    #[error("{tool} rejected the new configuration: {output}")]
    Rejected { tool: String, output: String },
    #[error("{tool} failed: {output}")]
    CommandFailed { tool: String, output: String },
    #[error("activation failed, previous configuration restored: {0}")]
    Activation(String),
    #[error("{0} does not contain the expected vhost include line")]
    MissingInclude(PathBuf),
    #[error("the edited vhost is not allowed: {0}")]
    Vhost(#[from] VhostError),
    #[error("state.db: {0}")]
    State(#[from] acpalius_core::db::DbError),
}

/// Runs a config checker and turns a non-zero exit into `Rejected`.
pub(crate) async fn check<R: CommandRunner>(
    runner: &R,
    program: &str,
    args: &[&str],
) -> Result<(), ApplyError> {
    let output = runner.run(program, args).await?;
    if output.success {
        return Ok(());
    }
    Err(ApplyError::Rejected {
        tool: program.to_owned(),
        output: output.stderr.chars().take(MAX_TOOL_OUTPUT).collect(),
    })
}

/// How OpenResty is reloaded. The daemon's unit comes after it, so while a
/// stop of the daemon is pending systemd would hold a plain reload back until
/// the daemon has stopped, and the daemon waits for the reload: neither moves
/// until the command times out and the new configuration is rolled back.
pub(crate) const RELOAD_OPENRESTY: &[&str] =
    &["reload", "--job-mode=ignore-dependencies", "openresty"];

/// Tells systemd to pick up committed files; restores them if that fails.
pub(crate) async fn activate<R: CommandRunner>(
    runner: &R,
    args: &[&str],
    committed: Vec<Committed>,
) -> Result<(), ApplyError> {
    let reason = match runner.run("systemctl", args).await {
        Ok(output) if output.success => return Ok(()),
        Ok(output) => output.stderr,
        Err(error) => error.to_string(),
    };
    for file in committed {
        file.rollback()?;
    }
    Err(ApplyError::Activation(reason))
}

macro_rules! vhost_template {
    ($name:ident, $path:literal) => {
        #[derive(Template)]
        #[template(path = $path, escape = "none")]
        // Every template takes the same values and reads the ones it needs.
        #[allow(dead_code)]
        struct $name<'a> {
            domain: &'a str,
            document_root: &'a str,
            log_dir: &'a str,
            fpm_socket: &'a str,
            home_dir: &'a str,
            max_body_mb: u32,
            read_timeout: u32,
            /// Only a reverse proxy has one.
            upstream: &'a str,
            /// Plain PHP: unknown addresses answer 404, not the home page.
            strict_404: bool,
        }
    };
}

#[derive(Template)]
#[template(path = "openresty/front.conf", escape = "none")]
struct FrontTemplate<'a> {
    domain: &'a str,
    log_dir: &'a str,
    front_socket: &'a str,
    max_body_mb: u32,
    read_timeout: u32,
    access: &'a [String],
    strip_authorization: bool,
}

vhost_template!(GenericVhost, "openresty/site.conf");
vhost_template!(LaravelVhost, "openresty/laravel.conf");
vhost_template!(SymfonyVhost, "openresty/symfony.conf");
vhost_template!(WordpressVhost, "openresty/wordpress.conf");
vhost_template!(StaticVhost, "openresty/static.conf");
vhost_template!(ProxyVhost, "openresty/proxy.conf");
vhost_template!(CpaliusVhost, "openresty/cpalius.conf");
vhost_template!(WhmcsVhost, "openresty/whmcs.conf");
vhost_template!(OpencartVhost, "openresty/opencart.conf");

/// What an edited vhost of `site` is held to.
pub fn vhost_rules(layout: &Layout, site: &Site) -> VhostRules {
    VhostRules {
        domain: site.domain.as_str().to_owned(),
        site_dir: layout.site_project_dir(&site.site_user, &site.domain),
        home_dir: layout.site_dir(&site.site_user),
        log_dir: layout.web_log_dir(site.id),
        fpm_socket: layout.fpm_socket(&site.site_user),
    }
}

/// The vhost of a site: the edited one, checked, or the generated one. Pure:
/// same database rows, same text.
pub fn render_vhost(
    layout: &Layout,
    site: &Site,
    config: &SiteConfig,
) -> Result<String, ApplyError> {
    if site.runtime_mode != RuntimeMode::Fpm {
        return Err(ApplyError::Unsupported("the FrankenPHP runtime"));
    }
    if let Some(edited) = &config.vhost {
        vhost::validate(edited, &vhost_rules(layout, site))?;
        return Ok(edited.clone());
    }
    let domain = site.domain.as_str();
    let site_dir = layout.site_project_dir(&site.site_user, &site.domain);
    let document_root = config.web_root.below(&site_dir);
    let home_dir = &layout.site_dir(&site.site_user);
    let log_dir = &layout.web_log_dir(site.id);
    let fpm_socket = &layout.fpm_socket(&site.site_user);
    let values = config.php.values();
    let upstream = site
        .kind
        .upstream()
        .map_or("", |upstream| upstream.as_str());
    let max_body_mb = values.post_max_size_mb;
    // PHP gives up first, so its error is the one that shows.
    let read_timeout = values.max_execution_time + 30;

    macro_rules! render {
        ($template:ident) => {
            $template {
                domain,
                document_root: &document_root,
                log_dir,
                fpm_socket,
                home_dir,
                max_body_mb,
                read_timeout,
                upstream,
                strict_404: config.access.options.strict_404,
            }
            .render()
        };
    }
    Ok(match (&site.kind, site.framework) {
        (SiteKind::Wordpress, _) => render!(WordpressVhost),
        (SiteKind::Static, _) => render!(StaticVhost),
        (SiteKind::Proxy(_), _) => render!(ProxyVhost),
        (SiteKind::Php, Framework::Generic) => render!(GenericVhost),
        (SiteKind::Php, Framework::Laravel) => render!(LaravelVhost),
        (SiteKind::Php, Framework::Symfony) => render!(SymfonyVhost),
        (SiteKind::Php, Framework::Cpalius) => render!(CpaliusVhost),
        (SiteKind::Php, Framework::Whmcs) => render!(WhmcsVhost),
        (SiteKind::Php, Framework::Opencart) => render!(OpencartVhost),
    }?)
}

/// The directives of a site's IP rules and Basic Auth. Refusals come first;
/// with anything allowed, everyone else is refused.
fn access_lines(layout: &Layout, site: &Site, access: &Access) -> Vec<String> {
    let mut lines = Vec::new();
    for action in [IpAction::Deny, IpAction::Allow] {
        for rule in access.rules.iter().filter(|rule| rule.action == action) {
            lines.push(format!("{} {};", action.as_str(), rule.network));
        }
    }
    if access
        .rules
        .iter()
        .any(|rule| rule.action == IpAction::Allow)
    {
        lines.push("deny all;".into());
    }
    if access.cloudflare_only {
        lines.extend(cloudflare_lines(site));
    } else {
        lines.extend(cloudflare_real_ip());
    }
    // With folders that have users of their own, the map of those folders
    // carries the site-wide sign-in too: `auth_basic` may be given only once.
    let folders = access
        .path_rules
        .iter()
        .any(|rule| rule.kind == RuleKind::Protect);
    if access.auth_enabled && !folders {
        lines.push("auth_basic \"Restricted\";".into());
        lines.push(format!(
            "auth_basic_user_file \"{}\";",
            layout.password_file(site.id).display()
        ));
    }
    lines
}

/// The name of the variable that says whether a request came from Cloudflare.
fn cloudflare_var(site: &Site) -> String {
    format!("$acpalius_cf_{}", site.id)
}

/// Before the server block: one yes or no per connecting address, taken from
/// the socket and not from a header, so it cannot be forged.
fn cloudflare_geo(site: &Site) -> String {
    let mut text = format!(
        "geo $realip_remote_addr {} {{\n    default 0;\n",
        cloudflare_var(site)
    );
    for range in acpalius_core::cloudflare_ips::RANGES {
        text.push_str(&format!("    {range} 1;\n"));
    }
    text.push_str("}\n\n");
    text
}

/// The visitor's own address, from the header Cloudflare sets, trusted only
/// when the request came from one of Cloudflare's ranges. Without it a site
/// behind the orange cloud logs, and its IP rules and CrowdSec see,
/// Cloudflare's address for every visitor.
fn cloudflare_real_ip() -> Vec<String> {
    let mut lines: Vec<String> = acpalius_core::cloudflare_ips::RANGES
        .iter()
        .map(|range| format!("set_real_ip_from {range};"))
        .collect();
    lines.push("real_ip_header CF-Connecting-IP;".into());
    lines
}

/// Inside the server block: the visitor's address comes from Cloudflare's
/// header, and anything that did not come through Cloudflare is refused. The
/// Let's Encrypt challenge is let through, as it never comes through Cloudflare.
fn cloudflare_lines(site: &Site) -> Vec<String> {
    let var = cloudflare_var(site);
    let ok = format!("$acpalius_cfok_{}", site.id);
    let mut lines = cloudflare_real_ip();
    lines.push(format!("set {ok} {var};"));
    lines.push(format!(
        "if ($uri ~ \"^/\\.well-known/acme-challenge/\") {{ set {ok} 1; }}"
    ));
    lines.push(format!("if ({ok} = 0) {{ return 403; }}"));
    lines
}

/// Where Let's Encrypt finds the token of an HTTP challenge. It is served
/// whatever the site's own rules say, from a folder only root writes to.
fn challenge_location(layout: &Layout) -> String {
    format!(
        "location ^~ /.well-known/acme-challenge/ {{ alias {}/; auth_basic off; allow all; default_type text/plain; }}",
        layout.acme_dir.display()
    )
}

fn challenge_file(id: SiteId) -> String {
    format!("acme-{}.conf", id.file_stem())
}

/// What serves a site over HTTPS: the certificate files only root can read
/// and, when asked, the redirect from plain HTTP.
fn tls_lines(layout: &Layout, site: &Site, tls: TlsSettings) -> Vec<String> {
    let (chain, key) = layout.site_cert_files(site.id);
    let mut lines = vec![
        "listen 443 ssl;".to_owned(),
        "listen [::]:443 ssl;".to_owned(),
        "http2 on;".to_owned(),
        format!("ssl_certificate \"{}\";", chain.display()),
        format!("ssl_certificate_key \"{}\";", key.display()),
        "ssl_protocols TLSv1.2 TLSv1.3;".to_owned(),
    ];
    if tls.force_https {
        lines.push("if ($scheme = http) { return 301 https://$host$request_uri; }".to_owned());
    }
    lines
}

/// A suspended site answers every request this way. Its certificate can still
/// be renewed.
const SUSPENDED: &str = r#"if ($uri !~ "^/\.well-known/acme-challenge/") { return 503; }"#;

/// The answer while the owner works on the site.
const MAINTENANCE: [&str; 3] = [
    "error_page 503 @acpalius_down;",
    r#"location @acpalius_down { default_type "text/html; charset=utf-8"; add_header Retry-After 600 always; return 503 "<!doctype html><meta name=viewport content='width=device-width'><title>Maintenance</title><body style='font:18px sans-serif;text-align:center;padding:20vh 1em'><h1>Down for maintenance</h1><p>Please try again shortly. &middot; Bak&#305;m &ccedil;al&#305;&#351;mas&#305; var, l&uuml;tfen birazdan tekrar deneyin.</p>"; }"#,
    r#"if ($uri !~ "^/\.well-known/acme-challenge/") { return 503; }"#,
];

fn page_cache_name(site: &Site) -> String {
    format!("acpalius_{}", site.id.file_stem())
}

/// Where the pages of one site are kept.
fn page_cache_path(layout: &Layout, site: &Site) -> PathBuf {
    layout.page_cache_dir.join(site.id.file_stem())
}

/// Before the server block: a store of the site's own, so that it can be
/// emptied alone and no site reads another's pages.
fn page_cache_zone(layout: &Layout, site: &Site, days: u16) -> String {
    let (max, inactive) = if days > 0 {
        ("1g", format!("{days}d"))
    } else {
        ("256m", "60m".to_owned())
    };
    format!(
        "fastcgi_cache_path \"{}\" levels=1:2 keys_zone={}:10m max_size={max} inactive={inactive};\n\n",
        page_cache_path(layout, site).display(),
        page_cache_name(site)
    )
}

/// Query strings adverts and mail campaigns add; they do not change a page.
const TRACKING: &str = "((utm_[a-z]+|fbclid|gclid|msclkid|yclid)=[^&]*(&|$))+$";

/// The static HTML cache: every page a stranger can see is answered from the
/// store for days, whatever the application says about caching. What it says
/// about cookies is taken off the answer, so nobody is given somebody else's.
fn static_cache_lines(site: &Site, days: u16, skip_paths: &str) -> Vec<String> {
    let id = site.id.get();
    let skip = format!("$acpalius_skip_{id}");
    let uri = format!("$acpalius_uri_{id}");
    let name = page_cache_name(site);
    let mut lines = vec![
        format!("set {skip} 0;"),
        format!("set {uri} $request_uri;"),
        format!("if ($query_string != \"\") {{ set {skip} 1; }}"),
        format!("if ($args ~ \"^{TRACKING}\") {{ set {skip} 0; }}"),
        format!("if ($request_uri ~ \"^([^?]*)\\?{TRACKING}\") {{ set {uri} $1; }}"),
        format!("if ($request_method !~ ^(GET|HEAD)$) {{ set {skip} 1; }}"),
        format!("if ($http_authorization != \"\") {{ set {skip} 1; }}"),
        // Visitors carry counting cookies; only a sign-in or a cart is personal.
        format!(
            "if ($http_cookie ~* \"(sess|logged|auth|token|remember|comment_author|cart)\") {{ set {skip} 1; }}"
        ),
        format!(
            "if ($request_uri ~* \"^/(wp-admin|wp-login|cart|checkout|my-account|admin|login|account)\") {{ set {skip} 1; }}"
        ),
    ];
    let paths: Vec<String> = skip_paths
        .lines()
        .map(|path| path.replace('.', "\\."))
        .collect();
    if !paths.is_empty() {
        let paths = paths.join("|");
        lines.push(format!(
            "if ($request_uri ~ \"^({paths})\") {{ set {skip} 1; }}"
        ));
    }
    lines.extend([
        format!("fastcgi_cache {name};"),
        format!("fastcgi_cache_key \"$scheme$request_method$host{uri}\";"),
        format!("fastcgi_cache_valid 200 301 {days}d;"),
        "fastcgi_cache_valid 404 1m;".to_owned(),
        "fastcgi_ignore_headers Set-Cookie Cache-Control Expires X-Accel-Expires;".to_owned(),
        "fastcgi_cache_lock on;".to_owned(),
        "fastcgi_cache_background_update on;".to_owned(),
        "fastcgi_cache_use_stale error timeout updating http_500 http_503;".to_owned(),
        format!("fastcgi_cache_bypass {skip};"),
        format!("fastcgi_no_cache {skip};"),
        format!(
            "header_filter_by_lua_block {{ if ngx.var.acpalius_skip_{id} == \"0\" then ngx.header[\"Set-Cookie\"] = nil end }}"
        ),
        "add_header X-Cache $upstream_cache_status always;".to_owned(),
    ]);
    lines
}

/// Only plain visits by strangers are answered from the store: anything with a
/// query, a session or a shopping cart goes to PHP. OpenResty itself keeps no
/// answer that sets a cookie or says it is private.
fn page_cache_lines(site: &Site) -> Vec<String> {
    let skip = format!("$acpalius_skip_{}", site.id.get());
    let name = page_cache_name(site);
    vec![
        format!("set {skip} 0;"),
        format!("if ($request_method !~ ^(GET|HEAD)$) {{ set {skip} 1; }}"),
        format!("if ($query_string != \"\") {{ set {skip} 1; }}"),
        format!("if ($http_authorization != \"\") {{ set {skip} 1; }}"),
        // Any cookie may be what tells a visitor apart: a list of known names
        // misses one, and that visitor's page goes to strangers.
        format!("if ($http_cookie != \"\") {{ set {skip} 1; }}"),
        format!(
            "if ($request_uri ~* \"/(wp-admin|wp-login|cart|checkout|my-account|admin|login|account)\") {{ set {skip} 1; }}"
        ),
        format!("fastcgi_cache {name};"),
        "fastcgi_cache_key \"$scheme$request_method$host$request_uri\";".to_owned(),
        "fastcgi_cache_valid 200 301 10m;".to_owned(),
        "fastcgi_cache_lock on;".to_owned(),
        "fastcgi_cache_use_stale error timeout updating http_500 http_503;".to_owned(),
        format!("fastcgi_cache_bypass {skip};"),
        format!("fastcgi_no_cache {skip};"),
        "add_header X-Cache $upstream_cache_status always;".to_owned(),
    ]
}

/// The names a site answers to besides its own.
fn server_name_line(site: &Site, addresses: &Addresses) -> Option<String> {
    let mut names: Vec<String> = addresses
        .redirects
        .iter()
        .map(|name| name.as_str().to_owned())
        .collect();
    if addresses.www != WwwRedirect::Off {
        names.push(format!("www.{}", site.domain.as_str()));
    }
    (!names.is_empty()).then(|| format!("server_name {};", names.join(" ")))
}

/// Sends every other name of the site to the one it is known by.
fn address_lines(site: &Site, addresses: &Addresses) -> Vec<String> {
    let Some(names) = server_name_line(site, addresses) else {
        return Vec::new();
    };
    let domain = site.domain.as_str();
    let www = format!("www.{domain}");
    let mut moved: Vec<&str> = addresses
        .redirects
        .iter()
        .map(|name| name.as_str())
        .collect();
    let known_as = match addresses.www {
        WwwRedirect::Off => domain,
        WwwRedirect::ToApex => {
            moved.push(&www);
            domain
        }
        WwwRedirect::ToWww => {
            moved.push(domain);
            &www
        }
    };
    let pattern = moved.join("|").replace('.', "\\.");
    vec![
        names,
        format!(
            "if ($host ~* \"^({pattern})$\") {{ return 301 $scheme://{known_as}$request_uri; }}"
        ),
    ]
}

/// Files that are left behind by editors, dumps and key handling; none of
/// them is meant for a visitor.
const SENSITIVE_FILES: &str =
    r"location ~* \.(sql|sql\.gz|bak|old|orig|swp|env|pem|key|sqlite3?|log)$ { return 404; }";

fn hardening_lines(site: &Site, config: &SiteConfig) -> Vec<String> {
    let hardening = config.access.hardening;
    let mut lines = Vec::new();
    if hardening.security_headers {
        lines.extend(
            [
                "add_header X-Content-Type-Options \"nosniff\" always;",
                "add_header X-Frame-Options \"SAMEORIGIN\" always;",
                "add_header Referrer-Policy \"strict-origin-when-cross-origin\" always;",
            ]
            .map(str::to_owned),
        );
    }
    if hardening.hsts && config.tls.is_some() {
        lines.push("add_header Strict-Transport-Security \"max-age=31536000\" always;".to_owned());
    }
    // A proxied application decides about its own paths.
    if !matches!(site.kind, SiteKind::Proxy(_)) {
        lines.push(SENSITIVE_FILES.to_owned());
    }
    if site.kind == SiteKind::Wordpress {
        // Slows password guessing down; the zone is keyed for wp-login.php only.
        lines.push("limit_req zone=acpalius_login burst=10 nodelay;".to_owned());
        if hardening.block_xmlrpc {
            lines.push("location = /xmlrpc.php { return 404; }".to_owned());
        }
    }
    lines
}

/// The word of a folder in a `map`: the folder itself and everything below it,
/// also when asked for through the front controller (`/index.php/admin`).
fn folder_pattern(path: &str) -> String {
    format!("\"~^(/index\\.php)?{}(/|$)\"", path.replace('.', "\\."))
}

/// What an asset location must leave to the template's deny rules: a location
/// with a regex that matches first wins over them.
fn asset_exclusions(site: &Site) -> &'static str {
    match site.framework {
        Framework::Laravel => r"(?!.*/\.)(?!/var(?:/|$))",
        Framework::Symfony | Framework::Cpalius => r"(?!.*/\.)(?!/(?:storage|var)(?:/|$))",
        Framework::Whmcs => {
            r"(?!.*/\.)(?!/(?:attachments|downloads|templates_c|vendor|crons)(?:/|$))"
        }
        Framework::Opencart => r"(?!.*/\.)(?!/system/storage(?:/|$))",
        _ => r"(?!.*/\.)",
    }
}

/// The ready-made settings. Those that need a place of their own to serve
/// files from are left out where the vhost has none: a proxy, or Varnish.
fn option_lines(site: &Site, options: VhostOptions) -> Vec<String> {
    let mut lines = Vec::new();
    if options.gzip {
        lines.push("gzip on;".to_owned());
        lines.push("gzip_vary on;".to_owned());
        lines.push("gzip_comp_level 5;".to_owned());
        lines.push("gzip_min_length 256;".to_owned());
        lines.push("gzip_proxied any;".to_owned());
        lines.push(
            "gzip_types text/plain text/css text/xml text/javascript application/javascript \
             application/json application/xml application/rss+xml application/atom+xml \
             image/svg+xml font/ttf font/otf application/vnd.ms-fontobject;"
                .to_owned(),
        );
    }
    if options.block_bots {
        lines.push(
            "if ($http_user_agent ~* \"(?:semrushbot|ahrefsbot|mj12bot|dotbot|blexbot|petalbot|bytespider|dataforseobot|megaindex|serpstatbot)\") { return 403; }"
                .to_owned(),
        );
    }
    if options.limit_methods {
        lines.push(
            "if ($request_method !~ \"^(GET|HEAD|POST|PUT|PATCH|DELETE|OPTIONS)$\") { return 405; }"
                .to_owned(),
        );
    }
    if options.permissions_policy {
        lines.push(
            "add_header Permissions-Policy \"camera=(), microphone=(), geolocation=(), payment=()\" always;"
                .to_owned(),
        );
    }
    if options.assets_apply(matches!(site.kind, SiteKind::Proxy(_)) || site.varnish_enabled) {
        let expires = if options.asset_cache {
            " expires 30d;"
        } else {
            ""
        };
        let skip = asset_exclusions(site);
        if options.hotlink {
            lines.push(format!(
                "location ~* \"^{skip}.*\\.(?:jpe?g|png|gif|webp|avif|svg)$\" {{ valid_referers none blocked server_names \"~\\.(google|bing|yahoo|duckduckgo|yandex)\\.\"; if ($invalid_referer) {{ return 403; }}{expires} }}"
            ));
        }
        if options.asset_cache {
            lines.push(format!(
                "location ~* \"^{skip}.*\\.(?:css|js|ico|woff2?|ttf|eot|mp4|webm|jpe?g|png|gif|webp|avif|svg)$\" {{ expires 30d; }}"
            ));
        }
    }
    lines
}

/// What the rules about single folders and files add: `before` goes ahead of
/// the server block, `lines` into it. Where a folder needs a password or an
/// address check, a `map` on the path decides, so PHP in it is covered too.
fn path_rule_lines(layout: &Layout, site: &Site, access: &Access) -> (String, Vec<String>) {
    let mut before = String::new();
    let mut lines = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut place = |lines: &mut Vec<String>, key: String, text: String| {
        if seen.insert(key) {
            lines.push(text);
        }
    };
    let mut realm = String::new();
    let mut files = String::new();
    let mut ip_groups: std::collections::BTreeMap<&str, Vec<&str>> =
        std::collections::BTreeMap::new();
    for rule in &access.path_rules {
        let path = rule.path.as_str();
        // An application with a front controller answers the same route with
        // `/index.php` in front of it.
        let front = format!("/index.php{path}");
        let spellings = [path, front.as_str()];
        match rule.kind {
            RuleKind::Hide => {
                for path in spellings {
                    place(
                        &mut lines,
                        format!("^~{path}/"),
                        format!("location ^~ {path}/ {{ return 404; }}"),
                    );
                    place(
                        &mut lines,
                        format!("={path}"),
                        format!("location = {path} {{ return 404; }}"),
                    );
                }
            }
            RuleKind::Deny => {
                for path in spellings {
                    place(
                        &mut lines,
                        format!("={path}"),
                        format!("location = {path} {{ return 403; }}"),
                    );
                }
            }
            RuleKind::Redirect => {
                let (code, target) = rule.redirect();
                for path in spellings {
                    place(
                        &mut lines,
                        format!("={path}"),
                        format!("location = {path} {{ return {code} \"{target}\"; }}"),
                    );
                }
            }
            RuleKind::Protect => {
                realm.push_str(&format!("    {} \"Restricted\";\n", folder_pattern(path)));
                files.push_str(&format!(
                    "    {} \"{}\";\n",
                    folder_pattern(path),
                    layout.rule_password_file(site.id, rule.id).display()
                ));
            }
            RuleKind::IpOnly => ip_groups.entry(path).or_default().push(&rule.value),
        }
    }
    if !realm.is_empty() {
        let (auth, file) = (
            format!("$acpalius_dirauth_{}", site.id),
            format!("$acpalius_dirfile_{}", site.id),
        );
        let (other_realm, other_file) = if access.auth_enabled {
            (
                "\"Restricted\"",
                layout.password_file(site.id).display().to_string(),
            )
        } else {
            ("off", String::new())
        };
        before.push_str(&format!(
            "map $uri {auth} {{\n    default {other_realm};\n{realm}}}\n\nmap $uri {file} {{\n    default \"{other_file}\";\n{files}}}\n\n"
        ));
        lines.push(format!("auth_basic {auth};"));
        lines.push(format!("auth_basic_user_file {file};"));
    }
    for (number, (path, networks)) in ip_groups.into_iter().enumerate() {
        let (need, ok) = (
            format!("$acpalius_ipneed_{}_{number}", site.id),
            format!("$acpalius_ipok_{}_{number}", site.id),
        );
        before.push_str(&format!("geo $remote_addr {ok} {{\n    default 0;\n"));
        for network in networks {
            before.push_str(&format!("    {network} 1;\n"));
        }
        before.push_str(&format!(
            "}}\n\nmap $uri {need} {{\n    default 0;\n    {} 1;\n}}\n\n",
            folder_pattern(path)
        ));
        lines.push(format!("if (\"{need}{ok}\" = \"10\") {{ return 403; }}"));
    }
    (before, lines)
}

/// The file OpenResty serves: the site's vhost with its access rules added
/// and, when it uses Varnish, turned into the backend behind a public block.
pub fn compose_vhost(
    layout: &Layout,
    site: &Site,
    config: &SiteConfig,
    base: &str,
) -> Result<String, ApplyError> {
    if site.status == SiteStatus::Suspended {
        return suspended_vhost(layout, site, config, base);
    }
    let mut access = access_lines(layout, site, &config.access);
    let geo = if config.access.cloudflare_only {
        cloudflare_geo(site)
    } else {
        String::new()
    };
    access.extend(hardening_lines(site, config));
    access.extend(option_lines(site, config.access.options));
    let (rule_before, rule_lines) = path_rule_lines(layout, site, &config.access);
    access.extend(rule_lines);
    let geo = geo + &rule_before;
    let addresses = &config.access.addresses;
    access.extend(address_lines(site, addresses));
    // Static sites and proxies have no PHP answers to keep.
    let cached = config.access.page_cache && site.kind.runs_php();
    let days = config.access.page_cache_days;
    let zone = if cached {
        access.extend(if days > 0 {
            static_cache_lines(site, days, &config.access.page_cache_skip)
        } else {
            page_cache_lines(site)
        });
        page_cache_zone(layout, site, days)
    } else {
        String::new()
    };
    let geo = geo + &zone;
    if addresses.maintenance {
        access.extend(MAINTENANCE.map(str::to_owned));
    }
    access.extend(pages::error_lines());
    access.insert(0, challenge_location(layout));
    if let Some(tls) = config.tls {
        // With Varnish the block that faces the visitor is the one that speaks TLS.
        access.splice(0..0, tls_lines(layout, site, tls));
    }
    if !site.varnish_enabled {
        access.insert(
            0,
            format!(
                "access_log {}/quota.log acpalius_quota;",
                layout.web_log_dir(site.id)
            ),
        );
        access.insert(0, "if ($acpalius_over_quota) { return 509; }".into());
        return Ok(geo + &vhost::compose(base, &access, None)?);
    }
    let values = config.php.values();
    let front = FrontTemplate {
        domain: site.domain.as_str(),
        log_dir: &layout.web_log_dir(site.id),
        front_socket: &layout.varnish_front_socket(),
        max_body_mb: values.post_max_size_mb,
        read_timeout: values.max_execution_time + 30,
        access: &access,
        strip_authorization: config.access.auth_enabled,
    }
    .render()?;
    // The visitor's address, as the public block saw it.
    let mut real_ip = vec![
        "if ($acpalius_over_quota) { return 509; }".to_owned(),
        "set_real_ip_from unix:;".to_owned(),
        "real_ip_header X-Real-IP;".to_owned(),
    ];
    // The backend picks the site by name, and must know the extra ones.
    real_ip.extend(server_name_line(site, addresses));
    real_ip.extend(pages::error_lines());
    let listen = format!("unix:{}", layout.varnish_backend_socket());
    Ok(geo + &front + &vhost::compose(base, &real_ip, Some(&listen))?)
}

/// A suspended site answers 503 and nothing else. None of the settings its
/// managers make go in: one the server cannot load (a redirect name too long
/// for its tables) must not keep the site serving.
fn suspended_vhost(
    layout: &Layout,
    site: &Site,
    config: &SiteConfig,
    base: &str,
) -> Result<String, ApplyError> {
    let mut lines = vec![challenge_location(layout), SUSPENDED.to_owned()];
    lines.extend(pages::suspended_lines());
    lines.extend(pages::error_lines());
    if let Some(tls) = config.tls {
        lines.splice(0..0, tls_lines(layout, site, tls));
    }
    if config.access.addresses.www != WwwRedirect::Off {
        lines.push(format!("server_name www.{};", site.domain.as_str()));
    }
    Ok(vhost::compose(base, &lines, None)?)
}

/// The main config with the vhost glob replaced by an explicit list in which
/// the live file `name` is swapped for `candidate`. Without this,
/// `openresty -t` would never read a `.tmp` file.
fn test_config(layout: &Layout, name: &str, candidate: &Path) -> Result<String, ApplyError> {
    let main = fs::read_to_string(&layout.openresty_conf)?;
    let glob = format!("include {}/*.conf;", layout.vhost_dir.display());
    if !main.lines().any(|line| line.trim() == glob) {
        return Err(ApplyError::MissingInclude(layout.openresty_conf.clone()));
    }

    let mut files = Vec::new();
    for entry in fs::read_dir(&layout.vhost_dir)? {
        let path = entry?.path();
        let is_vhost = path.extension().is_some_and(|ext| ext == "conf");
        if is_vhost && path.file_name().is_some_and(|file| file != name) {
            files.push(path);
        }
    }
    files.sort();
    files.push(candidate.to_path_buf());
    let includes: String = files
        .iter()
        .map(|path| format!("include \"{}\";\n", path.display()))
        .collect();

    Ok(main
        .lines()
        .map(|line| {
            if line.trim() == glob {
                includes.clone()
            } else {
                format!("{line}\n")
            }
        })
        .collect())
}

fn test_site_limits_map_config(layout: &Layout, candidate: &Path) -> Result<String, ApplyError> {
    let main = fs::read_to_string(&layout.openresty_conf)?;
    let include = format!("include {};", layout.site_limits_map.display());
    if !main.lines().any(|line| line.trim() == include) {
        return Err(ApplyError::MissingInclude(layout.site_limits_map.clone()));
    }
    let candidate_include = format!("include \"{}\";", candidate.display());
    Ok(main
        .lines()
        .map(|line| {
            if line.trim() == include {
                format!("        {candidate_include}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect())
}

pub struct VhostWriter<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    lock: Mutex<()>,
}

impl<R: CommandRunner> VhostWriter<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            layout,
            runner,
            lock: Mutex::new(()),
        }
    }

    /// Whether the served vhost is what would be written now.
    pub fn is_current(&self, site: &Site, config: &SiteConfig) -> Result<bool, ApplyError> {
        let base = render_vhost(&self.layout, site, config)?;
        let text = compose_vhost(&self.layout, site, config, &base)?;
        let file = self
            .layout
            .vhost_dir
            .join(format!("{}.conf", site.id.file_stem()));
        Ok(fs::read_to_string(file).is_ok_and(|found| found == text))
    }

    /// Empties the site's page store. OpenResty runs on; it notices the files
    /// are gone and fills the store again.
    pub fn purge_pages(&self, site: &Site) -> Result<(), ApplyError> {
        let folder = page_cache_path(&self.layout, site);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            // `file_type` does not follow links.
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    /// Atomically changes the host map used to block sites over their
    /// monthly transfer limit.
    pub async fn apply_site_limits_map(&self, content: &str) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        if fs::read_to_string(&self.layout.site_limits_map).is_ok_and(|found| found == content) {
            return Ok(());
        }

        let mut candidate = self.layout.site_limits_map.clone().into_os_string();
        candidate.push(".tmp");
        let candidate = PathBuf::from(candidate);
        let staged = StagedFile::write(
            self.layout.site_limits_map.clone(),
            candidate.clone(),
            content,
        )?;
        let harness_text = test_site_limits_map_config(&self.layout, &candidate)?;
        let mut harness_path = self.layout.openresty_conf.clone().into_os_string();
        harness_path.push(".acpalius-test");
        let harness_path = PathBuf::from(harness_path);
        let harness = StagedFile::write(harness_path.clone(), harness_path, &harness_text)?;
        let harness_arg = harness.path().display().to_string();
        check(
            self.runner.as_ref(),
            "openresty",
            &["-t", "-c", &harness_arg],
        )
        .await?;
        drop(harness);

        let committed = staged.commit()?;
        activate(self.runner.as_ref(), RELOAD_OPENRESTY, vec![committed]).await
    }

    /// Returns the path of the active vhost file.
    pub async fn apply(&self, site: &Site, config: &SiteConfig) -> Result<PathBuf, ApplyError> {
        let base = render_vhost(&self.layout, site, config)?;
        let text = compose_vhost(&self.layout, site, config, &base)?;
        // One writer at a time: the test config must match what gets committed.
        let _guard = self.lock.lock().await;

        let name = format!("{}.conf", site.id.file_stem());
        let target = self.layout.vhost_dir.join(&name);
        let candidate = self.layout.vhost_dir.join(format!("{name}.tmp"));
        let harness_text = test_config(&self.layout, &name, &candidate)?;

        if config.access.page_cache {
            // OpenResty makes the site's own folder; the one above must exist.
            fs::create_dir_all(&self.layout.page_cache_dir)?;
        }
        let log_dir = self.layout.web_log_dir(site.id);
        check(
            self.runner.as_ref(),
            "install",
            &["-d", "-o", "root", "-g", "root", "-m", "0750", &log_dir],
        )
        .await?;
        let pass = format!("u:{}:x", self.layout.web_user);
        check(self.runner.as_ref(), "setfacl", &["-m", &pass, &log_dir]).await?;
        // Before the vhost that names it.
        self.write_password_file(site.id, &config.access).await?;
        self.write_rule_files(site.id, &config.access).await?;
        // One left by a daemon that stopped mid-order would shadow the site.
        remove_if_exists(&self.layout.vhost_dir.join(challenge_file(site.id)))?;
        let staged = StagedFile::write(target.clone(), candidate, &text)?;

        // Next to the main config so its relative includes keep resolving.
        // Never committed, so it is removed when dropped.
        let mut harness_path = self.layout.openresty_conf.clone().into_os_string();
        harness_path.push(".acpalius-test");
        let harness_path = PathBuf::from(harness_path);
        let harness = StagedFile::write(harness_path.clone(), harness_path, &harness_text)?;

        let harness_arg = harness.path().display().to_string();
        check(
            self.runner.as_ref(),
            "openresty",
            &["-t", "-c", &harness_arg],
        )
        .await?;
        drop(harness);

        let committed = staged.commit()?;
        activate(self.runner.as_ref(), RELOAD_OPENRESTY, vec![committed]).await?;
        // Only now does no live vhost name it any more.
        if !config.access.auth_enabled {
            remove_if_exists(&self.layout.password_file(site.id))?;
        }
        self.remove_stale_rule_files(site.id, &config.access)?;
        // Only shown in the editor, so written once the vhost is live.
        fs::create_dir_all(&self.layout.base_dir)?;
        let shown = self.layout.base_dir.join(&name);
        let staged = self.layout.base_dir.join(format!("{name}.tmp"));
        StagedFile::write(shown, staged, &base)?
            .commit()?
            .discard()?;
        Ok(target)
    }

    /// Readable by root and the OpenResty workers only.
    async fn write_password_file(&self, id: SiteId, access: &Access) -> Result<(), ApplyError> {
        if !access.auth_enabled {
            return Ok(());
        }
        fs::create_dir_all(&self.layout.access_dir)?;
        let text: String = access
            .users
            .iter()
            .map(|user| format!("{}:{}\n", user.name.as_str(), user.password_hash))
            .collect();
        self.write_secret_file(self.layout.password_file(id), &text)
            .await
    }

    /// The users of every password-protected folder, one file each.
    async fn write_rule_files(&self, id: SiteId, access: &Access) -> Result<(), ApplyError> {
        if access.auth_enabled {
            return Ok(());
        }
        fs::create_dir_all(&self.layout.access_dir)?;
        for rule in access
            .path_rules
            .iter()
            .filter(|rule| rule.kind == RuleKind::Protect)
        {
            let (name, hash) = rule.login();
            self.write_secret_file(
                self.layout.rule_password_file(id, rule.id),
                &format!("{name}:{hash}\n"),
            )
            .await?;
        }
        Ok(())
    }

    /// Files of folders that are no longer protected.
    fn remove_stale_rule_files(&self, id: SiteId, access: &Access) -> Result<(), ApplyError> {
        let prefix = format!("{}_r", id.file_stem());
        let Ok(entries) = fs::read_dir(&self.layout.access_dir) else {
            return Ok(());
        };
        let keep: Vec<PathBuf> = access
            .path_rules
            .iter()
            .filter(|rule| rule.kind == RuleKind::Protect && !access.auth_enabled)
            .map(|rule| self.layout.rule_password_file(id, rule.id))
            .collect();
        for entry in entries.flatten() {
            let path = entry.path();
            let ours = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".htpasswd"));
            if ours && !keep.contains(&path) {
                remove_if_exists(&path)?;
            }
        }
        Ok(())
    }

    /// Readable by root and the OpenResty workers only.
    async fn write_secret_file(&self, target: PathBuf, text: &str) -> Result<(), ApplyError> {
        let mut staged = target.clone().into_os_string();
        staged.push(".tmp");
        let staged = StagedFile::write_mode(target, staged.into(), text, 0o600)?;
        let path = staged.path().display().to_string();
        let owner = format!("root:{}", self.layout.web_user);
        check(self.runner.as_ref(), "chown", &[&owner, &path]).await?;
        check(self.runner.as_ref(), "chmod", &["0640", &path]).await?;
        staged.commit()?.discard()?;
        Ok(())
    }

    /// Takes the vhost out of service. It is put back if OpenResty refuses
    /// the configuration without it or cannot reload.
    /// While a domain is being proven, answers its names on 443 too, with the
    /// certificate and key given. A proxy in front (Cloudflare "Full") asks
    /// over HTTPS, and a site without a certificate refuses the handshake.
    pub async fn open_challenge(
        &self,
        id: SiteId,
        names: &[String],
        cert: &Path,
        key: &Path,
    ) -> Result<PathBuf, ApplyError> {
        let text = format!(
            "server {{\n    listen 443 ssl;\n    listen [::]:443 ssl;\n    server_name {};\n    ssl_certificate \"{}\";\n    ssl_certificate_key \"{}\";\n    {}\n    location / {{ return 404; }}\n}}\n",
            names.join(" "),
            cert.display(),
            key.display(),
            challenge_location(&self.layout),
        );
        let _guard = self.lock.lock().await;
        let path = self.layout.vhost_dir.join(challenge_file(id));
        fs::write(&path, text)?;
        if let Err(error) = self.test_and_reload().await {
            remove_if_exists(&path)?;
            return Err(error);
        }
        Ok(path)
    }

    pub async fn close_challenge(&self, id: SiteId) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let path = self.layout.vhost_dir.join(challenge_file(id));
        if !path.try_exists()? {
            return Ok(());
        }
        fs::remove_file(&path)?;
        self.test_and_reload().await
    }

    pub async fn remove(&self, id: SiteId) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let name = format!("{}.conf", id.file_stem());
        let target = self.layout.vhost_dir.join(&name);
        remove_if_exists(&self.layout.vhost_dir.join(format!("{name}.bak")))?;
        remove_if_exists(&self.layout.base_dir.join(&name))?;
        if !target.try_exists()? {
            remove_if_exists(&self.layout.password_file(id))?;
            self.remove_stale_rule_files(id, &Access::default())?;
            return Ok(());
        }
        // Not `*.conf`, so OpenResty no longer sees it.
        let parked = self.layout.vhost_dir.join(format!("{name}.removed"));
        fs::rename(&target, &parked)?;
        if let Err(error) = self.test_and_reload().await {
            fs::rename(&parked, &target)?;
            return Err(error);
        }
        remove_if_exists(&parked)?;
        remove_if_exists(&self.layout.password_file(id))?;
        self.remove_stale_rule_files(id, &Access::default())?;
        Ok(())
    }

    async fn test_and_reload(&self) -> Result<(), ApplyError> {
        let conf = self.layout.openresty_conf.display().to_string();
        check(self.runner.as_ref(), "openresty", &["-t", "-c", &conf]).await?;
        activate(self.runner.as_ref(), RELOAD_OPENRESTY, Vec::new()).await
    }
}

#[cfg(test)]
mod tests;
