//! The FTP server (Pure-FTPd) for programs that cannot speak SFTP.
//!
//! Accounts are virtual users: no Linux account, no shell. Each is shut into
//! one folder of its site and acts as that site's own user, so the files it
//! writes belong to the site. The server's whole password file is rebuilt from
//! `state.db` whenever an account changes, and the server's settings are files
//! this module writes. Plain FTP is refused unless the administrator allows it.
//!
//! Root never descends into a site's folders: that a folder exists, and is
//! really where it should be, is asked of the site's own user.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use acpalius_core::db::ftp as store;
use acpalius_core::ftp::{
    FTP_LIMITS_SETTING, FTP_SETTING, FTP_TLS_SETTING, FtpLimits, PASSIVE_PORTS,
};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::SiteStatus;
use acpalius_core::validation::SiteUser;

use super::admin::{Outcome, internal};
use super::{Dispatcher, Failure};
use crate::atomic::StagedFile;
use crate::system::CommandRunner;
use crate::webserver::ApplyError;

const SERVICE: &str = "pure-ftpd.service";
/// Never a system account: a user id below this is refused.
const MIN_UID: u32 = 1000;

/// The server's options, one file each, as Debian's wrapper reads them.
fn options(
    tls_required: bool,
    limits: FtpLimits,
    certificate: &Path,
    pdb: &Path,
) -> Vec<(&'static str, String)> {
    let _ = certificate;
    vec![
        ("ChrootEveryone", "yes".into()),
        ("NoAnonymous", "yes".into()),
        ("PureDB", pdb.display().to_string()),
        // Only virtual users: nobody signs in with a Linux or PAM account.
        ("UnixAuthentication", "no".into()),
        ("PAMAuthentication", "no".into()),
        // 3: the file transfers too, not only the sign-in and commands.
        ("TLS", if tls_required { "3" } else { "1" }.into()),
        ("TLSCipherSuite", "HIGH:MEDIUM:+TLSv1:!SSLv2:!SSLv3".into()),
        (
            "PassivePortRange",
            format!("{} {}", PASSIVE_PORTS.0, PASSIVE_PORTS.1),
        ),
        ("MinUID", MIN_UID.to_string()),
        ("MaxClientsNumber", limits.max_clients.to_string()),
        ("MaxClientsPerIP", limits.per_ip.to_string()),
        ("MaxIdleTime", limits.idle_minutes.to_string()),
        ("Umask", "022 022".into()),
        ("DontResolve", "yes".into()),
        ("CustomerProof", "yes".into()),
        ("LimitRecursion", "10000 8".into()),
        ("BrokenClientsCompatibility", "no".into()),
    ]
}

/// The folder of one line of the password file.
fn home_of(line: &str) -> Option<&str> {
    line.split(':').nth(5)?.strip_suffix("/./")
}

/// One line of the password file. Every field is a checked type or a number,
/// and none of them can hold a `:` or a newline.
fn passwd_line(name: &str, hash: &str, uid: u32, gid: u32, home: &str) -> String {
    // `/./` shuts the user into the folder; the twelve empty fields after it
    // are the limits the server takes and we leave at its defaults.
    format!("{name}:{hash}:{uid}:{gid}::{home}/./::::::::::::\n")
}

fn broken(tool: &str, output: impl Into<String>) -> Failure {
    Failure::Apply(ApplyError::CommandFailed {
        tool: tool.to_owned(),
        output: output.into().chars().take(2000).collect(),
    })
}

/// Writes `contents` through a staged file with the given mode.
fn put(target: &Path, contents: &str, mode: u32) -> std::io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut staged = target.as_os_str().to_owned();
    staged.push(".tmp");
    StagedFile::write_mode(target.to_path_buf(), staged.into(), contents, mode)?
        .commit()?
        .discard()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(target, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn ftp_on(&self) -> bool {
        self.setting(FTP_SETTING).await.ok().flatten().as_deref() == Some("on")
    }

    /// TLS is required unless the administrator turned that off.
    async fn ftp_tls_required(&self) -> bool {
        self.setting(FTP_TLS_SETTING)
            .await
            .ok()
            .flatten()
            .as_deref()
            != Some("off")
    }

    fn ftp_installed(&self) -> bool {
        self.layout.root.join("usr/sbin/pure-ftpd").exists()
            && self.layout.root.join("usr/bin/pure-pw").exists()
    }

    pub(super) async fn set_ftp(
        &self,
        enabled: bool,
        require_tls: bool,
        limits: FtpLimits,
    ) -> Outcome {
        let _gate = self.gate.lock().await;
        let kept = serde_json::to_string(&limits).map_err(|e| internal("FTP limits")(&e))?;
        self.store(FTP_LIMITS_SETTING, &kept)
            .await
            .map_err(|e| internal("FTP setting")(&e))?;
        if enabled {
            if !self.ftp_installed() {
                return Err((
                    ErrorCode::Unsupported,
                    "Pure-FTPd is not installed: run the installer again with FTP".into(),
                ));
            }
            self.store(FTP_TLS_SETTING, if require_tls { "on" } else { "off" })
                .await
                .map_err(|e| internal("FTP setting")(&e))?;
            self.write_ftp_settings(require_tls, limits)
                .await
                .map_err(|failure| failure.public())?;
            self.store(FTP_SETTING, "on")
                .await
                .map_err(|e| internal("FTP setting")(&e))?;
            self.write_ftp_accounts()
                .await
                .map_err(|failure| failure.public())?;
            self.ftp_service("restart").await.map_err(|f| f.public())?;
            self.ftp_service("enable").await.map_err(|f| f.public())?;
        } else {
            let runner = self.runner.as_ref();
            if let Err(error) = runner
                .run("systemctl", &["disable", "--now", SERVICE])
                .await
            {
                tracing::debug!(%error, "the FTP server was not running");
            }
            self.store(FTP_SETTING, "off")
                .await
                .map_err(|e| internal("FTP setting")(&e))?;
        }
        // Its ports are open to everyone while it is on.
        self.restore_firewall().await;
        tracing::info!(enabled, require_tls, "FTP server changed");
        Ok(DaemonResponse::Done)
    }

    /// Before the services page starts the server: its files must be there, and
    /// it only runs while FTP is turned on in the settings.
    pub(super) async fn prepare_ftp_start(&self) -> Result<(), (ErrorCode, String)> {
        if !self.ftp_on().await {
            return Err((
                ErrorCode::Conflict,
                "FTP is off: turn it on in Service Settings, FTP, first".into(),
            ));
        }
        let tls = self.ftp_tls_required().await;
        self.write_ftp_settings(tls, self.ftp_limits().await)
            .await
            .map_err(|failure| failure.public())?;
        self.write_ftp_accounts()
            .await
            .map_err(|failure| failure.public())
    }

    /// Settings, accounts and service again from `state.db`, if FTP is on.
    pub(super) async fn restore_ftp(&self) {
        if !self.ftp_installed() {
            return;
        }
        if !self.ftp_on().await {
            // apt enables the unit on installation; off, it only fails.
            for args in [["disable", "--now"], ["reset-failed", "--quiet"]] {
                let args = [args[0], args[1], SERVICE];
                if let Err(error) = self.runner.run("systemctl", &args).await {
                    tracing::warn!(%error, "the unused FTP server could not be stopped");
                }
            }
            return;
        }
        let tls = self.ftp_tls_required().await;
        let done = async {
            self.write_ftp_settings(tls, self.ftp_limits().await)
                .await?;
            self.write_ftp_accounts().await?;
            self.ftp_service("restart").await
        }
        .await;
        if let Err(error) = done {
            tracing::error!(%error, "the FTP server could not be restored");
            let text = format!("the FTP server could not be restored after the start: {error}");
            let _ = acpalius_core::db::events::record(
                &self.pool,
                acpalius_core::db::events::Severity::Warning,
                "ftp",
                &text,
                true,
            )
            .await;
        }
    }

    async fn ftp_service(&self, action: &str) -> Result<(), Failure> {
        let done = self
            .runner
            .run("systemctl", &[action, SERVICE])
            .await
            .map_err(|error| Failure::Apply(error.into()))?;
        if done.success {
            return Ok(());
        }
        // "see journalctl" helps nobody in a browser: the lines are told here.
        let journal = self
            .runner
            .run(
                "journalctl",
                &["-u", SERVICE, "-n", "15", "--no-pager", "-o", "cat"],
            )
            .await
            .map(|output| output.stdout)
            .unwrap_or_default();
        Err(broken("systemctl", format!("{}\n{}", done.stderr, journal)))
    }

    /// The accounts, if the server is on. Nothing to do while it is off: they
    /// are written when it is turned on.
    /// The folders were checked when the password file was built. A site user
    /// can have swapped one for a link since, which the FTP server would follow
    /// at the next sign-in: such an account is taken out again.
    // shortcut: looked at every few seconds, not at each sign-in; a mount only
    // root can change per account would close the gap.
    pub async fn check_ftp_homes(&self) {
        let passwd = self.layout.ftp_dir.join("pureftpd.passwd");
        let Ok(lines) = fs::read_to_string(passwd) else {
            return;
        };
        let moved = lines
            .lines()
            .filter_map(home_of)
            .any(|home| fs::canonicalize(home).map_or(true, |real| real != Path::new(home)));
        if !moved {
            return;
        }
        let _gate = self.gate.lock().await;
        if let Err(error) = self.sync_ftp().await {
            tracing::warn!(%error, "an FTP account may lead outside its site");
        }
    }

    pub(super) async fn sync_ftp(&self) -> Result<(), Failure> {
        if !self.ftp_on().await || !self.ftp_installed() {
            return Ok(());
        }
        self.write_ftp_accounts().await
    }

    async fn ftp_limits(&self) -> FtpLimits {
        self.stored_settings(FTP_LIMITS_SETTING).await
    }

    async fn write_ftp_settings(
        &self,
        tls_required: bool,
        limits: FtpLimits,
    ) -> Result<(), Failure> {
        let dir = &self.layout.ftp_dir;
        let pdb = dir.join("pureftpd.pdb");
        let certificate = &self.layout.ftp_certificate;
        self.ensure_ftp_certificate().await?;
        for (name, value) in options(tls_required, limits, certificate, &pdb) {
            put(&dir.join("conf").join(name), &format!("{value}\n"), 0o644)?;
        }
        // Debian's wrapper takes the ways to sign in from this folder: ours
        // only, so no system account can.
        let auth = dir.join("auth");
        fs::create_dir_all(&auth)?;
        for entry in fs::read_dir(&auth)? {
            let path = entry?.path();
            if path.file_name().and_then(|name| name.to_str()) != Some("50pure") {
                fs::remove_file(&path)?;
            }
        }
        #[cfg(unix)]
        {
            let link = auth.join("50pure");
            if fs::symlink_metadata(&link).is_err() {
                std::os::unix::fs::symlink("../conf/PureDB", &link)?;
            }
        }
        Ok(())
    }

    /// A certificate of the server's own, once. Clients ask whether to trust
    /// it the first time; it is only there to encrypt.
    async fn ensure_ftp_certificate(&self) -> Result<(), Failure> {
        let target = &self.layout.ftp_certificate;
        if target.is_file() {
            return Ok(());
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let path = target.display().to_string();
        let made = self
            .runner
            .run(
                "openssl",
                &[
                    "req",
                    "-x509",
                    "-nodes",
                    "-newkey",
                    "ec",
                    "-pkeyopt",
                    "ec_paramgen_curve:prime256v1",
                    "-days",
                    "3650",
                    "-subj",
                    "/CN=ACpalius FTP",
                    "-keyout",
                    &path,
                    "-out",
                    &path,
                ],
            )
            .await
            .map_err(|error| Failure::Apply(error.into()))?;
        if !made.success {
            return Err(broken("openssl", made.stderr));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(target, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    /// The numeric user and group of a site's Linux account.
    async fn site_ids(&self, user: &SiteUser) -> Option<(u32, u32)> {
        let ask = |flag: &'static str| async move {
            let out = self.runner.run("id", &[flag, user.as_str()]).await.ok()?;
            out.success
                .then(|| out.stdout.trim().parse::<u32>().ok())
                .flatten()
        };
        let uid = ask("-u").await?;
        let gid = ask("-g").await?;
        (uid >= MIN_UID && gid >= MIN_UID).then_some((uid, gid))
    }

    /// Makes sure a folder is there and is really inside the site: the site's
    /// own user makes it, and the real path it resolves to must be the same
    /// as the one asked for, so no link leads out.
    async fn ensure_ftp_folder(&self, user: &SiteUser, folder: &str) -> bool {
        let runner = self.runner.as_ref();
        let name = user.as_str();
        let made = runner
            .run("runuser", &["-u", name, "--", "mkdir", "-p", "--", folder])
            .await;
        if !made.is_ok_and(|out| out.success) {
            return false;
        }
        let real = runner
            .run(
                "runuser",
                &["-u", name, "--", "realpath", "-e", "--", folder],
            )
            .await;
        real.is_ok_and(|out| out.success && out.stdout.trim() == folder)
    }

    /// The server's password file and index, from every account of every site
    /// that is set up and running.
    async fn write_ftp_accounts(&self) -> Result<(), Failure> {
        let accounts = store::list_all(&self.pool).await?;
        let mut ids: HashMap<String, Option<(u32, u32)>> = HashMap::new();
        let mut lines = String::new();
        for found in accounts {
            if !found.account.enabled || found.site_status != SiteStatus::Active {
                continue;
            }
            let user = found.site_user.clone();
            if !ids.contains_key(user.as_str()) {
                let looked_up = self.site_ids(&user).await;
                ids.insert(user.as_str().to_owned(), looked_up);
            }
            let Some(Some((uid, gid))) = ids.get(user.as_str()).copied() else {
                tracing::warn!(account = %found.account.name, "FTP account skipped: no usable Linux user");
                continue;
            };
            let home = found
                .account
                .folder
                .absolute(&self.layout.sites_root, &user, &found.domain);
            if !self.ensure_ftp_folder(&user, &home).await {
                tracing::warn!(account = %found.account.name, "FTP account skipped: its folder is not inside the site");
                continue;
            }
            lines.push_str(&passwd_line(
                found.account.name.as_str(),
                found.account.hash.as_str(),
                uid,
                gid,
                &home,
            ));
        }
        let dir = &self.layout.ftp_dir;
        let passwd = dir.join("pureftpd.passwd");
        let pdb = dir.join("pureftpd.pdb");
        let before = fs::read_to_string(&passwd).unwrap_or_default();
        // An account that left, or whose password or folder changed.
        let gone = before
            .lines()
            .any(|old| !lines.lines().any(|line| line == old));
        put(&passwd, &lines, 0o600)?;
        let built = self
            .runner
            .run(
                "pure-pw",
                &[
                    "mkdb",
                    &pdb.display().to_string(),
                    "-f",
                    &passwd.display().to_string(),
                ],
            )
            .await
            .map_err(|error| Failure::Apply(error.into()))?;
        if !built.success {
            return Err(broken("pure-pw", built.stderr));
        }
        if gone {
            // Open sessions keep their rights. `kill` takes every process of
            // the unit, however it was generated; then the server starts again.
            let _ = self.runner.run("systemctl", &["kill", SERVICE]).await;
            self.ftp_service("restart").await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod home_tests {
    use super::{home_of, passwd_line};

    #[test]
    fn the_folder_is_read_back_from_its_line() {
        let line = passwd_line("s1_a", "$6$x", 1001, 1001, "/home/s1/htdocs/a.example");
        assert_eq!(home_of(line.trim_end()), Some("/home/s1/htdocs/a.example"));
    }
}
