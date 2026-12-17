//! How the panel is reached: its loopback port, and optionally its own public
//! name, served over TLS by OpenResty.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};

use acpalius_core::admin::{Certificate, MAX_PEM_BYTES};
use acpalius_core::validation::DomainName;
use askama::Template;

use crate::atomic::{StagedFile, remove_if_exists};
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, RELOAD_OPENRESTY, activate, check};

pub const DEFAULT_PORT: u16 = 8870;

#[derive(Debug, thiserror::Error)]
pub enum PanelError {
    #[error("that port is already in use or not allowed")]
    PortTaken,
    #[error("the certificate or its key is not usable for this name")]
    Certificate,
    #[error(transparent)]
    Apply(#[from] ApplyError),
    #[error("file operation failed: {0}")]
    Io(#[from] io::Error),
}

#[derive(Template)]
#[template(path = "openresty/panel.conf", escape = "none")]
struct PanelTemplate<'a> {
    domain: &'a str,
    certificate: String,
    key: String,
    log_root: &'a str,
    acme_dir: String,
    own_addresses: &'a [IpAddr],
    port: u16,
}

fn certificate_files(layout: &Layout) -> (PathBuf, PathBuf) {
    (
        layout.panel_dir.join("fullchain.pem"),
        layout.panel_dir.join("privkey.pem"),
    )
}

fn vhost(layout: &Layout) -> PathBuf {
    layout.panel_dir.join("panel.conf")
}

/// Whether nothing listens on loopback `port`.
fn port_is_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// A new file only root can read; OpenResty's master reads keys as root.
pub(crate) fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    remove_if_exists(path)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

/// The panel's certificate and key as they were, to put back when what
/// replaced them is refused. Copies are private (`0600`) like the originals.
pub(crate) struct CertBackup {
    files: Vec<(PathBuf, Option<PathBuf>)>,
}

impl CertBackup {
    pub(crate) fn take(layout: &Layout) -> io::Result<Self> {
        let (chain, key) = certificate_files(layout);
        let mut files = Vec::new();
        for path in [chain, key] {
            let copy = if path.is_file() {
                let copy = path.with_extension("pem.bak");
                write_private(&copy, &fs::read_to_string(&path)?)?;
                Some(copy)
            } else {
                None
            };
            files.push((path, copy));
        }
        Ok(Self { files })
    }

    /// What was there comes back; what was not there goes away again.
    pub(crate) fn restore(self) -> io::Result<()> {
        for (path, copy) in self.files {
            match copy {
                Some(copy) => fs::rename(copy, path)?,
                None => remove_if_exists(&path)?,
            }
        }
        Ok(())
    }

    pub(crate) fn discard(self) -> io::Result<()> {
        for (_, copy) in self.files {
            if let Some(copy) = copy {
                remove_if_exists(&copy)?;
            }
        }
        Ok(())
    }
}

/// Puts a certificate and key for `domain` in place, checked first.
async fn install_certificate<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    domain: &DomainName,
    certificate: &Certificate,
) -> Result<(), PanelError> {
    let (chain_path, key_path) = certificate_files(layout);
    let new_chain = chain_path.with_extension("pem.new");
    let new_key = key_path.with_extension("pem.new");
    let text = |path: &Path| path.display().to_string();
    match certificate {
        Certificate::Keep => {
            return if chain_path.is_file() && key_path.is_file() {
                Ok(())
            } else {
                Err(PanelError::Certificate)
            };
        }
        Certificate::Provided { chain, key } => {
            let fits = |pem: &str| pem.len() <= MAX_PEM_BYTES && pem.contains("-----BEGIN ");
            if !fits(chain) || !fits(key) {
                return Err(PanelError::Certificate);
            }
            write_private(&new_chain, chain)?;
            write_private(&new_key, key)?;
        }
        Certificate::SelfSigned => {
            remove_if_exists(&new_chain)?;
            remove_if_exists(&new_key)?;
            let subject = format!("/CN={domain}");
            let names = format!("subjectAltName=DNS:{domain}");
            check(
                runner,
                "openssl",
                &[
                    "req",
                    "-x509",
                    "-newkey",
                    "ec",
                    "-pkeyopt",
                    "ec_paramgen_curve:prime256v1",
                    "-nodes",
                    "-days",
                    "365",
                    "-subj",
                    &subject,
                    "-addext",
                    &names,
                    "-keyout",
                    &text(&new_key),
                    "-out",
                    &text(&new_chain),
                ],
            )
            .await?;
        }
    }
    let checked = runner
        .run(
            "openssl",
            &[
                "x509",
                "-noout",
                "-checkhost",
                domain.as_str(),
                "-in",
                &text(&new_chain),
            ],
        )
        .await?;
    // It exits 0 either way; only the words tell.
    if !checked.success || checked.stdout.contains("does NOT match") {
        remove_if_exists(&new_chain)?;
        remove_if_exists(&new_key)?;
        return Err(PanelError::Certificate);
    }
    fs::rename(&new_chain, &chain_path)?;
    fs::rename(&new_key, &key_path)?;
    Ok(())
}

/// Writes or removes the panel's vhost and reloads OpenResty, restoring the old
/// one if the whole configuration does not test.
pub async fn apply_vhost<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    domain: Option<&DomainName>,
    port: u16,
    own_addresses: &[IpAddr],
) -> Result<(), PanelError> {
    let target = vhost(layout);
    let Some(domain) = domain else {
        if target.is_file() {
            fs::remove_file(&target)?;
            check(runner, "systemctl", RELOAD_OPENRESTY).await?;
        }
        return Ok(());
    };
    fs::create_dir_all(&layout.panel_dir)?;
    let (chain, key) = certificate_files(layout);
    let text = PanelTemplate {
        domain: domain.as_str(),
        certificate: chain.display().to_string(),
        key: key.display().to_string(),
        log_root: &layout.log_root,
        acme_dir: layout.acme_dir.display().to_string(),
        own_addresses,
        port,
    }
    .render()
    .map_err(ApplyError::from)?;
    let staged = StagedFile::write(target.clone(), target.with_extension("conf.tmp"), &text)?;
    let committed = staged.commit()?;
    // Nothing is live until the reload, so a failed test only puts it back.
    if let Err(error) = check(runner, "openresty", &["-t"]).await {
        committed.rollback()?;
        return Err(error.into());
    }
    activate(runner, RELOAD_OPENRESTY, vec![committed]).await?;
    Ok(())
}

/// Serves a certificate the panel was issued (checked by the caller) from now
/// on. The old certificate and key come back if OpenResty refuses the new.
pub async fn replace_certificate<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    domain: &DomainName,
    chain: &str,
    key: &str,
    port: u16,
    own_addresses: &[IpAddr],
) -> Result<(), PanelError> {
    fs::create_dir_all(&layout.panel_dir)?;
    let (chain_path, key_path) = certificate_files(layout);
    let backup = CertBackup::take(layout)?;
    let applied = async {
        let (new_chain, new_key) = (
            chain_path.with_extension("pem.new"),
            key_path.with_extension("pem.new"),
        );
        write_private(&new_chain, chain)?;
        write_private(&new_key, key)?;
        fs::rename(&new_chain, &chain_path)?;
        fs::rename(&new_key, &key_path)?;
        apply_vhost(runner, layout, Some(domain), port, own_addresses).await
    }
    .await;
    if let Err(error) = applied {
        backup.restore()?;
        return Err(error);
    }
    backup.discard()?;
    Ok(())
}

/// Whether the certificate files are the given text (none: when missing).
pub fn is_current(layout: &Layout, chain: &str, key: &str) -> bool {
    let (chain_path, key_path) = certificate_files(layout);
    fs::read_to_string(chain_path).is_ok_and(|have| have == chain)
        && fs::read_to_string(key_path).is_ok_and(|have| have == key)
}

/// Writes the certificate files from stored text, without touching OpenResty.
pub fn write_files(layout: &Layout, chain: &str, key: &str) -> io::Result<()> {
    fs::create_dir_all(&layout.panel_dir)?;
    let (chain_path, key_path) = certificate_files(layout);
    write_private(&chain_path, chain)?;
    write_private(&key_path, key)
}

/// The drop-in that sets the panel's listen address. With a domain the panel
/// sits behind OpenResty and TLS and listens on loopback only; without one it
/// listens on every address, so `http://IP:port` works on a new server.
fn listen_dropin(port: u16, domain: bool) -> String {
    let host = if domain { "127.0.0.1" } else { "0.0.0.0" };
    format!("# Managed by ACpalius.\n[Service]\nEnvironment=ACPALIUS_WEB_LISTEN={host}:{port}\n")
}

/// What the panel listens on now: the drop-in, or the built-in default.
fn current_dropin(layout: &Layout) -> String {
    fs::read_to_string(&layout.web_dropin).unwrap_or_else(|_| listen_dropin(DEFAULT_PORT, false))
}

/// The listen address of the panel as a drop-in; takes effect after restart.
async fn move_port<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    port: u16,
    domain: bool,
) -> Result<(), PanelError> {
    let target = &layout.web_dropin;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = listen_dropin(port, domain);
    let staged = StagedFile::write(target.clone(), target.with_extension("conf.tmp"), &text)?;
    let committed = staged.commit()?;
    activate(runner, &["daemon-reload"], vec![committed]).await?;
    // systemd stops starting a unit after a few starts in a short time, which
    // would leave the panel off; asked for by hand, the count starts again.
    // It fails for a unit it has nothing on, which does not matter.
    let _ = runner
        .run("systemctl", &["reset-failed", "acpalius-web"])
        .await;
    // Without blocking, so the answer reaches the panel before it restarts.
    check(
        runner,
        "systemctl",
        &["restart", "--no-block", "acpalius-web"],
    )
    .await?;
    Ok(())
}

/// Applies all of it. The port moves last, once everything else worked.
pub async fn apply<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    current_port: u16,
    port: u16,
    domain: Option<&DomainName>,
    certificate: &Certificate,
    own_addresses: &[IpAddr],
) -> Result<(), PanelError> {
    let moves = port != current_port;
    if moves && (port < 1024 || !port_is_free(port)) {
        return Err(PanelError::PortTaken);
    }
    fs::create_dir_all(&layout.panel_dir)?;
    // A certificate OpenResty will not take must not replace the one in use.
    let backup = CertBackup::take(layout)?;
    let applied = async {
        if let Some(domain) = domain {
            install_certificate(runner, layout, domain, certificate).await?;
        }
        apply_vhost(runner, layout, domain, port, own_addresses).await
    }
    .await;
    if let Err(error) = applied {
        backup.restore()?;
        return Err(error);
    }
    backup.discard()?;
    // A new port, or a domain given or taken away, changes who may reach it.
    if moves || current_dropin(layout) != listen_dropin(port, domain.is_some()) {
        move_port(runner, layout, port, domain.is_some()).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MockRunner, layout};

    fn domain() -> DomainName {
        DomainName::parse("panel.example.com").unwrap()
    }

    #[tokio::test]
    async fn the_vhost_keeps_the_server_itself_out() {
        let (_dir, layout) = layout();
        fs::create_dir_all(&layout.panel_dir).unwrap();
        let own = ["203.0.113.7".parse().unwrap()];
        let runner = MockRunner::default();
        apply_vhost(&runner, &layout, Some(&domain()), 9000, &own)
            .await
            .unwrap();
        let text = fs::read_to_string(vhost(&layout)).unwrap();
        for line in [
            "server_name panel.example.com;",
            "deny 127.0.0.0/8;",
            "deny 203.0.113.7;",
            "proxy_pass http://127.0.0.1:9000;",
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        assert_eq!(
            runner.calls(),
            [
                "openresty -t",
                "systemctl reload --job-mode=ignore-dependencies openresty"
            ]
        );

        apply_vhost(&runner, &layout, None, 9000, &own)
            .await
            .unwrap();
        assert!(!vhost(&layout).exists());
    }

    #[tokio::test]
    async fn a_vhost_that_does_not_test_is_not_kept() {
        let (_dir, layout) = layout();
        fs::create_dir_all(&layout.panel_dir).unwrap();
        let runner = MockRunner::failing("openresty -t");
        assert!(
            apply_vhost(&runner, &layout, Some(&domain()), 9000, &[])
                .await
                .is_err()
        );
        assert!(!vhost(&layout).exists());
    }

    fn seed_certificate(layout: &Layout, text: &str) {
        fs::create_dir_all(&layout.panel_dir).unwrap();
        let (chain, key) = certificate_files(layout);
        fs::write(chain, format!("chain {text}")).unwrap();
        fs::write(key, format!("key {text}")).unwrap();
    }

    fn contents(layout: &Layout) -> (String, String) {
        let (chain, key) = certificate_files(layout);
        (
            fs::read_to_string(chain).unwrap(),
            fs::read_to_string(key).unwrap(),
        )
    }

    #[tokio::test]
    async fn a_certificate_openresty_refuses_leaves_the_old_one_in_place() {
        let (_dir, layout) = layout();
        seed_certificate(&layout, "old");
        let runner = MockRunner::failing("openresty -t");
        let result = replace_certificate(
            &runner,
            &layout,
            &domain(),
            "chain new",
            "key new",
            9000,
            &[],
        )
        .await;
        assert!(result.is_err());
        assert_eq!(contents(&layout), ("chain old".into(), "key old".into()));
        // Nothing is left beside them.
        let names: Vec<_> = fs::read_dir(&layout.panel_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|name| name.ends_with(".pem")), "{names:?}");
        assert!(!vhost(&layout).exists());
    }

    #[tokio::test]
    async fn a_refused_first_certificate_leaves_none_behind() {
        let (_dir, layout) = layout();
        let runner = MockRunner::failing("openresty -t");
        assert!(
            replace_certificate(&runner, &layout, &domain(), "c", "k", 9000, &[])
                .await
                .is_err()
        );
        let (chain, key) = certificate_files(&layout);
        assert!(!chain.exists() && !key.exists());
    }

    #[tokio::test]
    async fn an_accepted_certificate_replaces_the_old_one_and_reloads() {
        let (_dir, layout) = layout();
        seed_certificate(&layout, "old");
        let runner = MockRunner::default();
        replace_certificate(
            &runner,
            &layout,
            &domain(),
            "chain new",
            "key new",
            9000,
            &[],
        )
        .await
        .unwrap();
        assert_eq!(contents(&layout), ("chain new".into(), "key new".into()));
        assert!(is_current(&layout, "chain new", "key new"));
        assert!(!is_current(&layout, "chain old", "key new"));
        assert_eq!(
            runner.calls(),
            [
                "openresty -t",
                "systemctl reload --job-mode=ignore-dependencies openresty"
            ]
        );
        let text = fs::read_to_string(vhost(&layout)).unwrap();
        assert!(
            text.contains("location ^~ /.well-known/acme-challenge/"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn changing_the_access_puts_the_old_certificate_back_when_the_test_fails() {
        let (_dir, layout) = layout();
        seed_certificate(&layout, "old");
        let provided = Certificate::Provided {
            chain: "-----BEGIN CERTIFICATE-----\nnew".into(),
            key: "-----BEGIN PRIVATE KEY-----\nnew".into(),
        };
        let runner =
            MockRunner::answering(&[("-checkhost", "does match")]).and_failing_on("openresty -t");
        let result = apply(
            &runner,
            &layout,
            9000,
            9000,
            Some(&domain()),
            &provided,
            &[],
        )
        .await;
        assert!(result.is_err());
        assert_eq!(contents(&layout), ("chain old".into(), "key old".into()));
    }

    #[tokio::test]
    async fn moving_the_port_often_does_not_run_into_the_start_limit() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        move_port(&runner, &layout, 9000, false).await.unwrap();
        let text = fs::read_to_string(&layout.web_dropin).unwrap();
        assert!(text.contains("ACPALIUS_WEB_LISTEN=0.0.0.0:9000"), "{text}");
        assert_eq!(
            runner.calls(),
            [
                "systemctl daemon-reload",
                "systemctl reset-failed acpalius-web",
                "systemctl restart --no-block acpalius-web",
            ]
        );
    }

    #[tokio::test]
    async fn the_panel_is_public_without_a_domain_and_on_loopback_with_one() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        let keep = Certificate::Keep;
        seed_certificate(&layout, "kept");
        // A new server listens on every address and has no drop-in yet: giving
        // it a domain moves it behind OpenResty.
        let name = domain();
        apply(&runner, &layout, 8870, 8870, Some(&name), &keep, &[])
            .await
            .unwrap();
        let text = fs::read_to_string(&layout.web_dropin).unwrap();
        assert!(
            text.contains("ACPALIUS_WEB_LISTEN=127.0.0.1:8870"),
            "{text}"
        );
        assert!(
            runner
                .calls()
                .iter()
                .any(|call| call == "systemctl restart --no-block acpalius-web")
        );

        // Taking the domain away opens the port again.
        apply(&runner, &layout, 8870, 8870, None, &keep, &[])
            .await
            .unwrap();
        let text = fs::read_to_string(&layout.web_dropin).unwrap();
        assert!(text.contains("ACPALIUS_WEB_LISTEN=0.0.0.0:8870"), "{text}");
    }

    #[tokio::test]
    async fn applying_the_same_access_again_does_not_restart_the_panel() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        apply(&runner, &layout, 8870, 8870, None, &Certificate::Keep, &[])
            .await
            .unwrap();
        // No drop-in and the default listen address: nothing to change.
        assert!(!layout.web_dropin.exists());
        assert!(
            !runner
                .calls()
                .iter()
                .any(|call| call.contains("restart --no-block acpalius-web"))
        );
    }

    #[tokio::test]
    async fn a_taken_port_and_a_missing_certificate_change_nothing() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        let keep = Certificate::Keep;
        assert!(matches!(
            apply(&runner, &layout, 8870, port, None, &keep, &[]).await,
            Err(PanelError::PortTaken)
        ));
        assert!(matches!(
            apply(&runner, &layout, 8870, 8870, Some(&domain()), &keep, &[]).await,
            Err(PanelError::Certificate)
        ));
        assert!(runner.calls().is_empty());
    }
}
