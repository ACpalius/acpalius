//! Shared fixtures: a recording command runner and a layout in a temp directory.

use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::dns::{ApiReply, ApiRequest, Method, Sent, Transport};
use acpalius_core::dns::DnsProblem;
use serde_json::Value;

use acpalius_core::models::{CageLimits, Framework, PhpVersion, RuntimeMode, Site, SiteStatus};
use acpalius_core::validation::{DomainName, SiteId, SiteUser};

use crate::layout::Layout;
use crate::system::{CommandOutput, CommandRunner};

/// Records every call. A call fails when its command line contains `fail_on`.
/// Contents of file arguments are captured at call time.
#[derive(Default)]
pub struct MockRunner {
    fail_on: Option<String>,
    fail_exactly: Option<String>,
    /// What a call whose command line contains the key prints.
    answers: Vec<(String, String)>,
    calls: Mutex<Vec<String>>,
    seen_files: Mutex<Vec<(PathBuf, String)>>,
    inputs: Mutex<Vec<String>>,
    envs: Mutex<Vec<Recorded>>,
}

/// A command line and the environment it was given.
type Recorded = (String, Vec<(String, String)>);

impl MockRunner {
    pub fn failing(needle: &str) -> Self {
        Self {
            fail_on: Some(needle.to_owned()),
            ..Self::default()
        }
    }

    /// Fails only the call whose whole command line is `line`.
    pub fn failing_exactly(line: &str) -> Self {
        Self {
            fail_exactly: Some(line.to_owned()),
            ..Self::default()
        }
    }

    pub fn answering(answers: &[(&str, &str)]) -> Self {
        Self {
            answers: answers
                .iter()
                .map(|(key, out)| ((*key).to_owned(), (*out).to_owned()))
                .collect(),
            ..Self::default()
        }
    }

    /// Also fails every call whose command line contains `needle`.
    pub fn and_failing_on(mut self, needle: &str) -> Self {
        self.fail_on = Some(needle.to_owned());
        self
    }

    /// Also fails the call whose whole command line is `line`.
    pub fn and_failing(mut self, line: &str) -> Self {
        self.fail_exactly = Some(line.to_owned());
        self
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// Everything fed to stdin, one entry per call that had input.
    pub fn inputs(&self) -> Vec<String> {
        self.inputs.lock().unwrap().clone()
    }

    /// The command line and the environment of every call made with one.
    pub fn envs(&self) -> Vec<(String, Vec<(String, String)>)> {
        self.envs.lock().unwrap().clone()
    }

    pub fn seen_files(&self) -> Vec<(PathBuf, String)> {
        self.seen_files.lock().unwrap().clone()
    }
}

impl CommandRunner for MockRunner {
    async fn run_with(
        &self,
        program: &str,
        args: &[&str],
        env: &[(&str, &str)],
        _timeout: std::time::Duration,
    ) -> io::Result<CommandOutput> {
        let line = format!("{program} {}", args.join(" "));
        let env = env
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        self.envs.lock().unwrap().push((line, env));
        self.run(program, args).await
    }

    async fn run_input(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
    ) -> io::Result<CommandOutput> {
        self.inputs.lock().unwrap().push(input.to_owned());
        self.run(program, args).await
    }

    async fn run(&self, program: &str, args: &[&str]) -> io::Result<CommandOutput> {
        let line = format!("{program} {}", args.join(" "));
        // Never a device: reading /dev/stdin waits for as long as the terminal is open.
        for arg in args.iter().filter(|arg| !arg.starts_with("/dev/")) {
            if let Ok(contents) = std::fs::read_to_string(arg) {
                self.seen_files
                    .lock()
                    .unwrap()
                    .push((PathBuf::from(arg), contents));
            }
        }
        let fail = self
            .fail_on
            .as_ref()
            .is_some_and(|needle| line.contains(needle.as_str()))
            || self.fail_exactly.as_ref() == Some(&line);
        let stdout = self
            .answers
            .iter()
            .find(|(key, _)| line.contains(key.as_str()))
            .map(|(_, out)| out.clone())
            .unwrap_or_default();
        self.calls.lock().unwrap().push(line);
        Ok(CommandOutput {
            success: !fail,
            stdout,
            stderr: if fail {
                "mock failure".into()
            } else {
                String::new()
            },
        })
    }
}

/// A layout rooted in a fresh temp directory with a minimal OpenResty config.
pub fn layout() -> (tempfile::TempDir, Layout) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let layout = Layout {
        sites_root: root.join("home").display().to_string(),
        log_root: root.join("log").display().to_string(),
        sshd_dropin: root.join("sshd_config.d/acpalius-sftp.conf"),
        ssh_keys_dir: root.join("keys"),
        openresty_conf: root.join("nginx.conf"),
        vhost_dir: root.join("sites"),
        pool_dir: root.join("php"),
        unit_dir: root.join("systemd"),
        redis_dir: root.join("redis"),
        base_dir: root.join("base"),
        cron_dir: root.join("cron"),
        access_dir: root.join("access"),
        quota_dir: root.join("quotas"),
        logrotate_dir: root.join("logrotate"),
        site_limits_map: root.join("site-limits.map"),
        varnishd: root.join("varnishd"),
        varnish_vcl: root.join("varnish/acpalius.vcl"),
        varnish_dropin: root.join("varnish.service.d/acpalius.conf"),
        varnish_tmpfiles: root.join("tmpfiles.d/acpalius-varnish.conf"),
        varnish_run_dir: root.join("run-varnish").display().to_string(),
        mariadb_conf: root.join("mariadb/99-acpalius.cnf"),
        postgresql_etc: root.join("postgresql"),
        panel_dir: root.join("panel"),
        panel_tls_dir: root.join("panel-tls"),
        web_dropin: root.join("acpalius-web.service.d/listen.conf"),
        nft_conf: root.join("nftables.conf"),
        crowdsec_dir: root.join("crowdsec"),
        secret_key: root.join("secret.key"),
        dbadmin_dir: root.join("dbadmin"),
        dbadmin_run: root.join("dbadmin-run"),
        pma_dir: root.join("phpmyadmin"),
        ftp_dir: root.join("pure-ftpd"),
        ftp_certificate: root.join("pure-ftpd.pem"),
        wp_cli: root.join("wp-cli.phar"),
        composer: root.join("composer.phar"),
        backup_work: root.join("backup-work"),
        backup_downloads: root.join("backup-downloads"),
        backup_dir: root.join("backup"),
        ssl_dir: root.join("ssl"),
        acme_dir: root.join("acme"),
        page_cache_dir: root.join("pages"),
        root: root.join("fs"),
        ..Layout::default()
    };
    for path in [&layout.vhost_dir, &layout.pool_dir, &layout.unit_dir] {
        std::fs::create_dir_all(path).unwrap();
    }
    std::fs::create_dir_all(root.join("sshd_config.d")).unwrap();
    std::fs::write(
        &layout.openresty_conf,
        format!(
            "events {{}}\nhttp {{\n    map $host $acpalius_over_quota {{\n        default 0;\n        include {};\n    }}\n    include {}/*.conf;\n}}\n",
            layout.site_limits_map.display(),
            layout.vhost_dir.display()
        ),
    )
    .unwrap();
    (dir, layout)
}

pub fn site(framework: Framework) -> Site {
    Site {
        id: SiteId::new(1).unwrap(),
        site_user: SiteUser::parse("site_1").unwrap(),
        domain: DomainName::parse("app.example.com").unwrap(),
        framework,
        kind: acpalius_core::models::SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(512, 150).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
        cf_zone_id: None,
        status: SiteStatus::Pending,
    }
}

/// Untouched settings of a site of this framework.
pub fn config(framework: Framework) -> acpalius_core::db::config::SiteConfig {
    acpalius_core::db::config::SiteConfig {
        web_root: acpalius_core::php::WebRoot::default_for(framework),
        php: Default::default(),
        vhost: None,
        access: Default::default(),
        cache_exclusions: Default::default(),
        tls: None,
    }
}

/// Method, path, body and token of one call.
pub type Asked = (Method, String, Option<Value>, String);

/// Answers from a script and remembers what was asked.
pub struct Script {
    replies: Mutex<Vec<(u16, Value)>>,
    pub asked: Mutex<Vec<Asked>>,
}

impl Script {
    pub fn new(replies: Vec<(u16, Value)>) -> Self {
        let mut replies = replies;
        replies.reverse();
        Self {
            replies: Mutex::new(replies),
            asked: Mutex::new(Vec::new()),
        }
    }
}

impl Transport for Script {
    fn send<'a>(&'a self, token: &'a str, request: ApiRequest) -> Sent<'a> {
        self.asked.lock().unwrap().push((
            request.method,
            request.path,
            request.body,
            token.to_owned(),
        ));
        let next = self.replies.lock().unwrap().pop();
        Box::pin(async move {
            next.map(|(status, body)| ApiReply { status, body })
                .ok_or(DnsProblem::Api)
        })
    }
}

/// A Let's Encrypt that agrees to everything: every challenge is proven once
/// it has been answered, and the certificate is the one it was given.
pub struct Ca {
    pub chain: String,
    pub sent: Mutex<Vec<(String, Option<String>)>>,
    /// What the challenge file held at the moment the challenge was answered.
    pub token_file: Mutex<Option<String>>,
    pub acme_dir: std::path::PathBuf,
    answered: Mutex<bool>,
    /// Makes the proof fail.
    pub deny: bool,
}

impl Ca {
    pub fn new(chain: &str, acme_dir: &std::path::Path) -> Self {
        Self {
            chain: chain.to_owned(),
            sent: Mutex::new(Vec::new()),
            token_file: Mutex::new(None),
            acme_dir: acme_dir.to_owned(),
            answered: Mutex::new(false),
            deny: false,
        }
    }

    pub fn urls(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|(url, _)| url.clone())
            .collect()
    }
}

impl crate::acme::Http for Ca {
    fn send<'a>(
        &'a self,
        _verb: crate::acme::Verb,
        url: &'a str,
        body: Option<String>,
    ) -> crate::acme::Sent<'a> {
        use crate::acme::Reply;
        use serde_json::json;
        self.sent.lock().unwrap().push((url.to_owned(), body));
        let reply = |status: u16, value: serde_json::Value, location: Option<&str>| Reply {
            status,
            nonce: Some("n".to_owned()),
            location: location.map(str::to_owned),
            body: value.to_string().into_bytes(),
        };
        let answer = if url.ends_with("/directory") {
            reply(
                200,
                json!({
                    "newNonce": "https://ca.test/nonce",
                    "newAccount": "https://ca.test/account",
                    "newOrder": "https://ca.test/order",
                }),
                None,
            )
        } else if url.ends_with("/account") {
            reply(201, json!({}), Some("https://ca.test/acct/1"))
        } else if url.ends_with("/acct/1") || url.ends_with("/finalize") {
            reply(200, json!({}), None)
        } else if url.ends_with("/order") {
            reply(
                201,
                json!({
                    "authorizations": ["https://ca.test/authz/1"],
                    "finalize": "https://ca.test/finalize",
                }),
                Some("https://ca.test/order/1"),
            )
        } else if url.ends_with("/authz/1") {
            let answered = *self.answered.lock().unwrap();
            let status = match (answered, self.deny) {
                (true, true) => "invalid",
                (true, false) => "valid",
                (false, _) => "pending",
            };
            reply(
                200,
                json!({
                    "identifier": { "type": "dns", "value": "example.com" },
                    "status": status,
                    "challenges": [
                        { "type": "http-01", "url": "https://ca.test/chall/http", "token": "tokenhttp" },
                        { "type": "dns-01", "url": "https://ca.test/chall/dns", "token": "tokendns" },
                    ],
                }),
                None,
            )
        } else if url.ends_with("/chall/http") || url.ends_with("/chall/dns") {
            *self.token_file.lock().unwrap() =
                std::fs::read_to_string(self.acme_dir.join("tokenhttp")).ok();
            *self.answered.lock().unwrap() = true;
            reply(200, json!({}), None)
        } else if url.ends_with("/order/1") {
            reply(
                200,
                json!({ "status": "valid", "certificate": "https://ca.test/cert/1" }),
                None,
            )
        } else if url.ends_with("/cert/1") {
            Reply {
                status: 200,
                nonce: Some("n".to_owned()),
                location: None,
                body: self.chain.clone().into_bytes(),
            }
        } else {
            reply(200, serde_json::Value::Null, None)
        };
        Box::pin(async move { Ok(answer) })
    }
}

/// An empty state database in the layout's temporary directory.
pub async fn pool(dir: &tempfile::TempDir) -> sqlx::sqlite::SqlitePool {
    acpalius_core::db::connect(&dir.path().join("state.db"))
        .await
        .unwrap()
}
