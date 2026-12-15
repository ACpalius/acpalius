//! Certificates people bring: checked with `openssl`, kept as files only root
//! can read, and written again from `state.db` when they go missing.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use acpalius_core::certificate::{CertProblem, ChainPem, Leaf, PrivateKeyPem, parse_leaf};
use acpalius_core::validation::{DomainName, SiteId};

use crate::atomic::remove_if_exists;
use crate::layout::Layout;
use crate::panel_access::write_private;
use crate::system::CommandRunner;

#[derive(Debug, thiserror::Error)]
pub enum CertError {
    #[error(transparent)]
    Problem(#[from] CertProblem),
    #[error("file operation failed: {0}")]
    Io(#[from] io::Error),
}

/// A folder only root may enter.
fn private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// The certificate and key as they were, to put back when a change fails.
pub struct Snapshot(Option<(String, String)>);

pub fn snapshot(layout: &Layout, id: SiteId) -> Snapshot {
    let (chain, key) = layout.site_cert_files(id);
    Snapshot(
        fs::read_to_string(chain)
            .ok()
            .zip(fs::read_to_string(key).ok()),
    )
}

pub fn restore(layout: &Layout, id: SiteId, snapshot: &Snapshot) -> io::Result<()> {
    match &snapshot.0 {
        Some((chain, key)) => write(layout, id, chain, key),
        None => remove_files(layout, id),
    }
}

/// Puts both files in place. The pair is swapped one file at a time, each by
/// rename, and checked by `openresty -t` before anything reloads.
pub fn write(layout: &Layout, id: SiteId, chain: &str, key: &str) -> io::Result<()> {
    let (chain_path, key_path) = layout.site_cert_files(id);
    let dir = chain_path
        .parent()
        .ok_or_else(|| io::Error::other("no folder"))?;
    private_dir(&layout.ssl_dir)?;
    private_dir(dir)?;
    for (path, text) in [(&chain_path, chain), (&key_path, key)] {
        let mut staged = path.clone().into_os_string();
        staged.push(".new");
        let staged = PathBuf::from(staged);
        write_private(&staged, text)?;
        fs::rename(&staged, path)?;
    }
    Ok(())
}

pub fn remove_files(layout: &Layout, id: SiteId) -> io::Result<()> {
    let (chain, key) = layout.site_cert_files(id);
    remove_if_exists(&chain)?;
    remove_if_exists(&key)?;
    if let Some(dir) = chain.parent() {
        // Only an empty folder goes; anything else stays for someone to see.
        let _ = fs::remove_dir(dir);
    }
    Ok(())
}

/// Whether the files on disk are these.
pub fn is_current(layout: &Layout, id: SiteId, chain: &str, key: &str) -> bool {
    let (chain_path, key_path) = layout.site_cert_files(id);
    fs::read_to_string(chain_path).is_ok_and(|found| found == chain)
        && fs::read_to_string(key_path).is_ok_and(|found| found == key)
}

/// A new key and a request for a certificate for `domain`. The key is read
/// back and the files are gone before this returns.
pub async fn new_request<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    id: SiteId,
    domain: &DomainName,
) -> Result<(PrivateKeyPem, String), CertError> {
    new_request_for(runner, layout, id, domain, &[]).await
}

/// The same, naming every host in `names` (as subject alternative names).
pub async fn new_request_for<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    id: SiteId,
    domain: &DomainName,
    names: &[String],
) -> Result<(PrivateKeyPem, String), CertError> {
    new_request_staged(runner, layout, &id.file_stem(), domain, names).await
}

/// The same, with the working folder named by `stem` (a site's file stem, or
/// `panel` for the panel's own certificate).
pub async fn new_request_staged<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    stem: &str,
    domain: &DomainName,
    names: &[String],
) -> Result<(PrivateKeyPem, String), CertError> {
    let stage = layout.ssl_dir.join(format!(".origin-{stem}"));
    private_dir(&layout.ssl_dir)?;
    private_dir(&stage)?;
    let made = async {
        let (key_path, csr_path) = (stage.join("key.pem"), stage.join("request.csr"));
        let (key_arg, csr_arg) = (
            key_path.display().to_string(),
            csr_path.display().to_string(),
        );
        let subject = format!("/CN={domain}");
        let alt = format!(
            "subjectAltName={}",
            names
                .iter()
                .map(|name| format!("DNS:{name}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let mut args = vec![
            "req",
            "-new",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-keyout",
            &key_arg,
            "-out",
            &csr_arg,
            "-subj",
            &subject,
        ];
        if !names.is_empty() {
            args.extend(["-addext", &alt]);
        }
        let output = runner.run("openssl", &args).await?;
        if !output.success {
            return Err(CertError::Io(io::Error::other(
                "openssl could not make a request",
            )));
        }
        let key = PrivateKeyPem::parse(&fs::read_to_string(&key_path)?)?;
        let csr = fs::read_to_string(&csr_path)?;
        let csr = csr.trim();
        let shaped = csr.starts_with("-----BEGIN CERTIFICATE REQUEST-----")
            && csr.ends_with("-----END CERTIFICATE REQUEST-----")
            && csr.len() < 4096
            && csr
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" +/=-\n\r".contains(&b));
        if !shaped {
            return Err(CertProblem::Format.into());
        }
        Ok((key, csr.to_owned()))
    }
    .await;
    // The key must not stay behind, whatever the answer was.
    let _ = fs::remove_dir_all(&stage);
    made
}

/// Looks at a certificate and key the way a visitor's browser will: does the
/// leaf cover `domain`, is it valid now, does the key belong to it.
pub async fn check<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    id: SiteId,
    domain: &DomainName,
    chain: &ChainPem,
    key: &PrivateKeyPem,
    now: i64,
) -> Result<Leaf, CertError> {
    check_staged(runner, layout, &id.file_stem(), domain, chain, key, now).await
}

/// The same, with the working folder named by `stem`.
pub async fn check_staged<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    stem: &str,
    domain: &DomainName,
    chain: &ChainPem,
    key: &PrivateKeyPem,
    now: i64,
) -> Result<Leaf, CertError> {
    let stage = layout.ssl_dir.join(format!(".check-{stem}"));
    private_dir(&layout.ssl_dir)?;
    private_dir(&stage)?;
    let result = examine(runner, &stage, domain, chain, key, now).await;
    // The key must not stay behind, whatever the answer was.
    let _ = fs::remove_dir_all(&stage);
    result
}

async fn examine<R: CommandRunner>(
    runner: &R,
    stage: &Path,
    domain: &DomainName,
    chain: &ChainPem,
    key: &PrivateKeyPem,
    now: i64,
) -> Result<Leaf, CertError> {
    let (chain_path, key_path) = (stage.join("chain.pem"), stage.join("key.pem"));
    write_private(&chain_path, chain.as_str())?;
    write_private(&key_path, key.expose())?;
    let (chain_arg, key_arg) = (
        chain_path.display().to_string(),
        key_path.display().to_string(),
    );
    let ask = async |args: &[&str]| runner.run("openssl", args).await.map_err(CertError::from);

    let printed = ask(&[
        "x509",
        "-in",
        &chain_arg,
        "-noout",
        "-startdate",
        "-enddate",
        "-issuer",
        "-fingerprint",
        "-sha256",
    ])
    .await?;
    let leaf = printed
        .success
        .then(|| parse_leaf(&printed.stdout))
        .flatten()
        .ok_or(CertProblem::Format)?;
    if leaf.not_after <= now {
        return Err(CertProblem::Expired.into());
    }
    if leaf.not_before > now {
        return Err(CertProblem::NotYetValid.into());
    }

    let hosts = ask(&[
        "x509",
        "-in",
        &chain_arg,
        "-noout",
        "-checkhost",
        domain.as_str(),
    ])
    .await?;
    // It exits 0 either way; only the words tell.
    if !hosts.success || !hosts.stdout.contains("does match") {
        return Err(CertProblem::NameMismatch.into());
    }

    let from_cert = ask(&["x509", "-in", &chain_arg, "-noout", "-pubkey"]).await?;
    let from_key = ask(&["pkey", "-in", &key_arg, "-pubout"]).await?;
    if !from_cert.success || !from_key.success || from_cert.stdout.trim().is_empty() {
        return Err(CertProblem::Format.into());
    }
    if from_cert.stdout.trim() != from_key.stdout.trim() {
        return Err(CertProblem::KeyMismatch.into());
    }
    Ok(leaf)
}

#[cfg(test)]
mod tests;
