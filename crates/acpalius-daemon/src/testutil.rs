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
}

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

    pub fn seen_files(&self) -> Vec<(PathBuf, String)> {
        self.seen_files.lock().unwrap().clone()
    }
}

impl CommandRunner for MockRunner {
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
        for arg in args {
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
        web_dropin: root.join("acpalius-web.service.d/listen.conf"),
        nft_conf: root.join("nftables.conf"),
        crowdsec_dir: root.join("crowdsec"),
        secret_key: root.join("secret.key"),
        backup_dir: root.join("backup"),
        ssl_dir: root.join("ssl"),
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
