//! The one Varnish of the server, used by the sites that turn it on. OpenResty
//! talks to it, and it to OpenResty, over Unix sockets in a closed directory.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use acpalius_core::validation::{CacheExclusions, DomainName};
use askama::Template;
use tokio::sync::Mutex;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, activate, check};

/// Cache memory. Fixed for now; the unit's drop-in carries it.
const MEMORY_MB: u32 = 256;

/// Answers the loopback port; the template has the same line.
const PROBE_GUARD: &str = r#"if (local.socket == "probe") { return (synth(200, "Varnish")); }"#;

/// A site that uses the cache.
pub struct Cached {
    pub domain: DomainName,
    pub exclusions: CacheExclusions,
}

struct VclSite {
    domain: String,
    patterns: Vec<String>,
}

#[derive(Template)]
#[template(path = "varnish/acpalius.vcl", escape = "none")]
struct VclTemplate<'a> {
    backend_socket: &'a str,
    sites: Vec<VclSite>,
}

#[derive(Template)]
#[template(path = "varnish/varnish.service.conf", escape = "none")]
struct DropInTemplate<'a> {
    front_socket: &'a str,
    web_user: &'a str,
    vcl: &'a str,
    memory_mb: u32,
}

#[derive(Template)]
#[template(path = "varnish/tmpfiles.conf", escape = "none")]
struct TmpfilesTemplate<'a> {
    run_dir: &'a str,
    web_user: &'a str,
}

/// The VCL of these sites. `.` is the only character of a path prefix that
/// means something in a pattern.
pub fn render_vcl(layout: &Layout, sites: &[Cached]) -> Result<String, ApplyError> {
    let sites = sites
        .iter()
        .map(|site| VclSite {
            domain: site.domain.as_str().to_owned(),
            patterns: site
                .exclusions
                .prefixes()
                .iter()
                .map(|prefix| format!("^{}", prefix.replace('.', "\\.")))
                .collect(),
        })
        .collect();
    Ok(VclTemplate {
        backend_socket: &layout.varnish_backend_socket(),
        sites,
    }
    .render()?)
}

pub struct Varnish<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    lock: Mutex<()>,
}

impl<R: CommandRunner> Varnish<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            layout,
            runner,
            lock: Mutex::new(()),
        }
    }

    pub fn installed(&self) -> bool {
        self.layout.varnishd.is_file()
    }

    /// Closed socket directory, a unit that listens on nothing else, and a VCL
    /// if there is none yet. It runs only while a site uses it: idle, it would
    /// hold memory and threads for nothing. Nothing happens without Varnish.
    pub async fn prepare(&self, in_use: bool) -> Result<(), ApplyError> {
        if !self.installed() {
            return Ok(());
        }
        let _guard = self.lock.lock().await;
        let layout = &self.layout;
        for path in [
            &layout.varnish_vcl,
            &layout.varnish_dropin,
            &layout.varnish_tmpfiles,
        ] {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmpfiles = TmpfilesTemplate {
            run_dir: &layout.varnish_run_dir,
            web_user: &layout.web_user,
        }
        .render()?;
        self.write(&layout.varnish_tmpfiles, &tmpfiles)?
            .commit()?
            .discard()?;
        let conf = layout.varnish_tmpfiles.display().to_string();
        check(
            self.runner.as_ref(),
            "systemd-tmpfiles",
            &["--create", &conf],
        )
        .await?;

        if !layout.varnish_vcl.try_exists()? {
            let text = render_vcl(layout, &[])?;
            self.write(&layout.varnish_vcl, &text)?
                .commit()?
                .discard()?;
        }
        // A VCL from before the probe port would pass its requests on to the
        // sites: the guard goes in before the port is opened.
        let current = fs::read_to_string(&layout.varnish_vcl)?;
        if !current.contains(PROBE_GUARD) {
            let guarded = guarded(&current).ok_or(ApplyError::Unsupported("this VCL"))?;
            self.write(&layout.varnish_vcl, &guarded)?
                .commit()?
                .discard()?;
        }
        let vcl = layout.varnish_vcl.display().to_string();
        let dropin = DropInTemplate {
            front_socket: &layout.varnish_front_socket(),
            web_user: &layout.web_user,
            vcl: &vcl,
            memory_mb: MEMORY_MB,
        }
        .render()?;
        let changed = fs::read_to_string(&layout.varnish_dropin).ok().as_deref() != Some(&dropin);
        if changed {
            let committed = self.write(&layout.varnish_dropin, &dropin)?.commit()?;
            activate(self.runner.as_ref(), &["daemon-reload"], vec![committed]).await?;
        }
        if !in_use {
            return self.stop().await;
        }
        check(self.runner.as_ref(), "systemctl", &["enable", "varnish"]).await?;
        let verb = if changed { "restart" } else { "start" };
        check(self.runner.as_ref(), "systemctl", &[verb, "varnish"]).await
    }

    async fn stop(&self) -> Result<(), ApplyError> {
        let args = ["disable", "--now", "varnish"];
        check(self.runner.as_ref(), "systemctl", &args).await
    }

    fn write(&self, target: &Path, text: &str) -> Result<StagedFile, ApplyError> {
        let mut staged = target.to_path_buf().into_os_string();
        staged.push(".tmp");
        Ok(StagedFile::write(
            target.to_path_buf(),
            staged.into(),
            text,
        )?)
    }

    /// Compiles the VCL of `sites`, swaps it in and reloads. A VCL that does
    /// not compile, or a failed reload, leaves the previous one.
    pub async fn sync(&self, sites: &[Cached]) -> Result<(), ApplyError> {
        if !self.installed() {
            return if sites.is_empty() {
                Ok(())
            } else {
                Err(ApplyError::Unsupported("Varnish on this server"))
            };
        }
        let text = render_vcl(&self.layout, sites)?;
        let _guard = self.lock.lock().await;
        // A site without excluded paths leaves the VCL as it was: whether it
        // runs is decided by the sites, not by the file.
        if fs::read_to_string(&self.layout.varnish_vcl).ok().as_deref() == Some(&text) {
            if sites.is_empty() {
                return self.stop().await;
            }
            let args = ["enable", "--now", "varnish"];
            return check(self.runner.as_ref(), "systemctl", &args).await;
        }
        let staged = self.write(&self.layout.varnish_vcl, &text)?;
        let path = staged.path().display().to_string();
        // `-C` only compiles; its work directory is thrown away.
        let workdir = format!("{path}.check");
        let result = check(
            self.runner.as_ref(),
            "varnishd",
            &["-C", "-n", &workdir, "-f", &path],
        )
        .await;
        // Best effort: absent when varnishd made none.
        let _ = fs::remove_dir_all(&workdir);
        result?;
        let committed = staged.commit()?;
        if sites.is_empty() {
            committed.discard()?;
            return self.stop().await;
        }
        check(self.runner.as_ref(), "systemctl", &["enable", "varnish"]).await?;
        activate(
            self.runner.as_ref(),
            &["reload-or-restart", "varnish"],
            vec![committed],
        )
        .await
    }

    /// Forgets everything cached for `domain`.
    pub async fn purge(&self, domain: &DomainName) -> Result<(), ApplyError> {
        let args = ["ban", "req.http.host", "==", domain.as_str()];
        let output = self.runner.run("varnishadm", &args).await?;
        if output.success {
            Ok(())
        } else {
            Err(ApplyError::CommandFailed {
                tool: "varnishadm".into(),
                output: output.stderr,
            })
        }
    }
}

/// `vcl` with [`PROBE_GUARD`] as the first thing it does with a request;
/// `None` when there is no `vcl_recv` to put it in.
fn guarded(vcl: &str) -> Option<String> {
    let at = vcl.find("sub vcl_recv {")? + "sub vcl_recv {".len();
    let mut out = vcl.to_owned();
    out.insert_str(at, &format!("\n    {PROBE_GUARD}"));
    Some(out)
}

#[cfg(test)]
mod tests;
