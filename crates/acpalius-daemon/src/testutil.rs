//! Shared fixtures: a recording command runner and a layout in a temp directory.

use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use acpalius_core::models::{CageLimits, Framework, PhpVersion, RuntimeMode, Site, SiteStatus};
use acpalius_core::validation::{DomainName, SiteId};

use crate::layout::Layout;
use crate::system::{CommandOutput, CommandRunner};

/// Records every call. A call fails when its command line contains `fail_on`.
/// Contents of file arguments are captured at call time.
#[derive(Default)]
pub struct MockRunner {
    fail_on: Option<String>,
    fail_exactly: Option<String>,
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
        self.calls.lock().unwrap().push(line);
        Ok(CommandOutput {
            success: !fail,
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
        sites_root: root.join("srv").display().to_string(),
        log_root: root.join("log").display().to_string(),
        sshd_dropin: root.join("sshd_config.d/acpalius-sftp.conf"),
        ssh_keys_dir: root.join("keys"),
        openresty_conf: root.join("nginx.conf"),
        vhost_dir: root.join("sites"),
        pool_dir: root.join("php"),
        unit_dir: root.join("systemd"),
        redis_dir: root.join("redis"),
        ..Layout::default()
    };
    for path in [&layout.vhost_dir, &layout.pool_dir, &layout.unit_dir] {
        std::fs::create_dir_all(path).unwrap();
    }
    std::fs::create_dir_all(root.join("sshd_config.d")).unwrap();
    std::fs::write(
        &layout.openresty_conf,
        format!(
            "events {{}}\nhttp {{\n    include {}/*.conf;\n}}\n",
            layout.vhost_dir.display()
        ),
    )
    .unwrap();
    (dir, layout)
}

pub fn site(framework: Framework) -> Site {
    Site {
        id: SiteId::new(1).unwrap(),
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
    }
}
