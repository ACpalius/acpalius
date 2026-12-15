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
    let (chain, key) = certificate_files(layout);
    let text = PanelTemplate {
        domain: domain.as_str(),
        certificate: chain.display().to_string(),
        key: key.display().to_string(),
        log_root: &layout.log_root,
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

/// The listen address of the panel as a drop-in; takes effect after restart.
async fn move_port<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    port: u16,
) -> Result<(), PanelError> {
    let target = &layout.web_dropin;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = format!(
        "# Managed by ACpalius.\n[Service]\nEnvironment=ACPALIUS_WEB_LISTEN=127.0.0.1:{port}\n"
    );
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
    if let Some(domain) = domain {
        install_certificate(runner, layout, domain, certificate).await?;
    }
    apply_vhost(runner, layout, domain, port, own_addresses).await?;
    if moves {
        move_port(runner, layout, port).await?;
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

    #[tokio::test]
    async fn moving_the_port_often_does_not_run_into_the_start_limit() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        move_port(&runner, &layout, 9000).await.unwrap();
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
