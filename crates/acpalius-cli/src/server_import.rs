//! `acpalius-cli server-import`: reads the sites of an old server over SSH and
//! moves them in with [`crate::import`]. The panel starts it in a unit of its
//! own; nothing it prints may hold a password.
//!
//! Every command sent to the old server is fixed text around values that passed
//! a validator. The old server is only read, apart from a database dump that is
//! removed as soon as it has been sent.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use acpalius_core::db::SqlitePool;
use std::sync::Mutex;
use std::time::Duration;

use acpalius_core::migrate::{
    MigrateJob, PROGRESS_FILE, Progress, SCAN_FILE, SKIP_FILE, ScanResult, SiteProgress, SiteState,
    SourceKind, SourcePanel, SourceSite, cloudpanel,
};
use acpalius_core::validation::{DomainName, SiteId};
use std::io::Write as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::import::{self, Files, Import, ImportError};

const WORK: &str = "/var/lib/acpalius-backup-work";
/// Sites a move made and did not finish: the next go fills them.
const UNFINISHED: &str = "migrate-unfinished.json";
/// For sites the old server serves without PHP.
const DEFAULT_PHP: &str = "8.3";

/// What a failure most likely means, for the person who has to fix it.
fn explain(said: &str) -> Option<&'static str> {
    let said = said.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| said.contains(part));
    Some(if has(&["permission denied", "authentication failed"]) {
        "the old server refused the user name or password, or does not allow password sign-in for this user (for root: sshd's PermitRootLogin must be yes)"
    } else if has(&["connection refused"]) {
        "nothing listens on that address and port: check the port and that SSH runs on the old server"
    } else if has(&["timed out", "timeout"]) {
        "the old server did not answer in time: check the address and that its firewall lets this server in"
    } else if has(&[
        "could not resolve",
        "name or service not known",
        "nodename nor servname",
    ]) {
        "the address does not resolve: check the spelling of the host name"
    } else if has(&["no route to host", "network is unreachable"]) {
        "this server has no route to the old one: check the address"
    } else if has(&["host key verification failed", "key is not the one"]) {
        "the old server's key is not the one that was confirmed: start again and confirm the new fingerprint"
    } else if has(&[
        "connection reset",
        "closed by remote",
        "kex_exchange_identification",
        "connection closed",
    ]) {
        "the old server closed the connection: it may block this server's address or limit sign-ins (fail2ban, MaxStartups)"
    } else if has(&["mysqldump: command not found", "mysqldump: not found"]) {
        "mysqldump is not available to this user on the old server"
    } else if has(&["login failed", "login incorrect", "530 "]) {
        "the FTP server refused the user name or password"
    } else if has(&["access failed", "550 "]) {
        "the folder was not found or is not readable on the FTP server"
    } else if has(&["access denied"]) {
        "the database refused the login found in the site's settings"
    } else if has(&["no such file or directory"]) {
        "a folder or file was not found on the old server: is it really a CloudPanel server?"
    } else {
        return None;
    })
}

fn failed(what: &str, said: &[u8]) -> ImportError {
    let said = String::from_utf8_lossy(said);
    let said: String = said.trim().chars().take(600).collect();
    let text = match explain(&said) {
        Some(why) if said.is_empty() => why.to_owned(),
        Some(why) => format!("{why} [{said}]"),
        None => said,
    };
    ImportError::Tool(what.to_owned(), text)
}

/// A program the move needs, installed when this server does not have it yet.
async fn ensure_tool(tool: &str, package: &str) -> Result<(), ImportError> {
    let present = Command::new("sh")
        .args(["-c", &format!("command -v {tool}")])
        .output()
        .await
        .is_ok_and(|done| done.status.success());
    if present {
        return Ok(());
    }
    println!("Installing {package} ...");
    let done = Command::new("apt-get")
        .args([
            "install",
            "-y",
            "-qq",
            "-o",
            "DPkg::Lock::Timeout=300",
            package,
        ])
        .env("DEBIAN_FRONTEND", "noninteractive")
        .output()
        .await?;
    if done.status.success() {
        Ok(())
    } else {
        Err(failed(&format!("installing {package}"), &done.stderr))
    }
}

/// The host's keys, and the fingerprint of each as `ssh-keygen` prints it.
async fn host_keys(host: &str, port: u16) -> Result<Vec<(String, String)>, ImportError> {
    let scan = Command::new("ssh-keyscan")
        .args([
            "-v",
            "-T",
            "15",
            "-t",
            "ed25519,ecdsa,rsa",
            "-p",
            &port.to_string(),
            "--",
            host,
        ])
        .output()
        .await?;
    let mut keys = Vec::new();
    for line in String::from_utf8_lossy(&scan.stdout).lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let mut keygen = Command::new("ssh-keygen")
            .args(["-l", "-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = keygen.stdin.take() {
            stdin.write_all(format!("{line}\n").as_bytes()).await?;
        }
        let said = keygen.wait_with_output().await?;
        let text = String::from_utf8_lossy(&said.stdout);
        if let Some(print) = text.split_whitespace().nth(1) {
            keys.push((line.to_owned(), print.to_owned()));
        }
    }
    if keys.is_empty() {
        let said = if scan.stderr.is_empty() {
            format!(
                "no SSH key came back from {host} port {port} within 15 seconds: check the address and the port, that SSH runs there and that its firewall lets this server in"
            )
            .into_bytes()
        } else {
            scan.stderr.clone()
        };
        return Err(failed("reading the old server's SSH key", &said));
    }
    Ok(keys)
}

/// Prints the fingerprint the person is asked to confirm, the best key first.
pub async fn fingerprint(host: &str, port: u16) -> Result<(), ImportError> {
    let keys = host_keys(host, port).await?;
    let best = keys
        .iter()
        .find(|(line, _)| line.contains("ssh-ed25519"))
        .or_else(|| keys.first());
    if let Some((_, print)) = best {
        println!("{print}");
    }
    Ok(())
}

/// Kept free on the work volume whatever an old server sends.
const RESERVE: u64 = 1024 * 1024 * 1024;

/// Bytes a transfer may still write below `folder`.
async fn room(folder: &Path) -> Result<u64, ImportError> {
    let output = Command::new("df")
        .args(["-B1", "--output=avail"])
        .arg(folder)
        .kill_on_drop(true)
        .output()
        .await?;
    let free = String::from_utf8_lossy(&output.stdout)
        .lines()
        .nth(1)
        .and_then(|line| line.trim().parse::<u64>().ok())
        .ok_or_else(|| failed("reading the free disk space", &output.stderr))?;
    Ok(free.saturating_sub(RESERVE))
}

/// Copies the child's output into `target`, and stops it before the work
/// volume runs out of space.
async fn save_capped(
    what: &str,
    mut child: tokio::process::Child,
    target: &Path,
) -> Result<(), ImportError> {
    let mut left = room(target.parent().unwrap_or(Path::new(WORK))).await?;
    let mut file = File::create(target)?;
    import::restrict(target, 0o600)?;
    let mut errors = child.stderr.take();
    let complaints = tokio::spawn(async move {
        let mut said = Vec::new();
        if let Some(errors) = errors.take() {
            // What is past the first part is read and dropped.
            let mut errors = errors.take(8192);
            let _ = errors.read_to_end(&mut said).await;
            let _ = tokio::io::copy(&mut errors.into_inner(), &mut tokio::io::sink()).await;
        }
        said
    });
    if let Some(mut output) = child.stdout.take() {
        let mut chunk = vec![0; 64 * 1024];
        loop {
            let read = output.read(&mut chunk).await?;
            if read == 0 {
                break;
            }
            left = left
                .checked_sub(read as u64)
                .ok_or_else(|| failed(what, b"not enough free disk space on this server for it"))?;
            file.write_all(&chunk[..read])?;
        }
    }
    let status = child.wait().await?;
    let said = complaints.await.unwrap_or_default();
    if !status.success() {
        return Err(failed(what, &said));
    }
    Ok(())
}

struct Remote {
    job: MigrateJob,
    folder: PathBuf,
}

impl Remote {
    /// Trusts only the key with the confirmed fingerprint, before the password
    /// is sent anywhere.
    async fn connect(job: MigrateJob) -> Result<Self, ImportError> {
        job.validate()?;
        let login = &job.login;
        println!(
            "Connecting to {}:{} as {} ...",
            login.host(),
            login.port(),
            login.user()
        );
        ensure_tool("sshpass", "sshpass").await?;
        println!("Asking the server for its SSH keys ...");
        let keys = host_keys(job.login.host(), job.login.port()).await?;
        let Some((line, _)) = keys.iter().find(|(_, print)| *print == job.fingerprint) else {
            return Err(failed(
                "ssh",
                b"the server's key is not the one that was confirmed",
            ));
        };
        let folder = Path::new(WORK).join("incoming");
        fs::create_dir_all(&folder)?;
        import::restrict(Path::new(WORK), 0o711)?;
        import::restrict(&folder, 0o700)?;
        println!(
            "The server's key is the one you confirmed ({}).",
            job.fingerprint
        );
        fs::write(folder.join("known_hosts"), format!("{line}\n"))?;
        Ok(Self { job, folder })
    }

    fn command(&self, remote: &str) -> Command {
        let login = &self.job.login;
        let known = self.folder.join("known_hosts");
        let mut command = Command::new("sshpass");
        command
            .args(["-e", "ssh", "-T"])
            .arg("-o")
            .arg(format!("UserKnownHostsFile={}", known.display()))
            .args(["-o", "StrictHostKeyChecking=yes"])
            .args(["-o", "PubkeyAuthentication=no"])
            .args(["-o", "NumberOfPasswordPrompts=1"])
            .args(["-o", "ConnectTimeout=15"])
            .args(["-o", "ServerAliveInterval=30"])
            .args(["-p", &login.port().to_string(), "-l", login.user()])
            .args(["--", login.host(), remote])
            .env("SSHPASS", login.password())
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    /// What a command wrote, or `None` when it failed.
    async fn read(&self, remote: &str) -> Result<Option<String>, ImportError> {
        let output = self.command(remote).output().await?;
        Ok(output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned()))
    }

    /// Writes what `remote` prints into `target`. `input` is its first line of
    /// input, for a secret that must not be on a command line.
    async fn save(
        &self,
        remote: &str,
        target: &Path,
        input: Option<&str>,
    ) -> Result<(), ImportError> {
        let mut command = self.command(remote);
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin.write_all(format!("{text}\n").as_bytes()).await?;
        }
        save_capped("copying from the old server", child, target).await
    }

    fn is_root(&self) -> bool {
        self.job.login.user() == "root"
    }

    /// Signs in once with nothing to do, so a wrong password or a closed door
    /// is named before any work starts.
    async fn check_login(&self) -> Result<(), ImportError> {
        println!("Signing in with the password ...");
        let done = match self.command("true").output().await {
            Ok(done) => done,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(failed(
                    "signing in",
                    b"sshpass is not installed on this server: install the sshpass package",
                ));
            }
            Err(error) => return Err(error.into()),
        };
        if done.status.success() {
            println!("Signed in.");
            return Ok(());
        }
        let mut said = done.stderr;
        if said.is_empty() {
            said = format!("ssh ended with {}", done.status).into_bytes();
        }
        Err(failed("signing in to the old server", &said))
    }

    async fn sites(&self) -> Result<Vec<SourceSite>, ImportError> {
        self.check_login().await?;
        match self.job.login.panel {
            SourcePanel::CloudPanel => self.cloudpanel().await,
            SourcePanel::Ftp => Ok(Vec::new()),
        }
    }

    async fn cloudpanel(&self) -> Result<Vec<SourceSite>, ImportError> {
        println!("Listing the sites in {} ...", cloudpanel::VHOSTS);
        // shortcut: what the old server prints here is held in memory; the
        // person chose that server and signed in to it.
        let listed = self.command(&format!("ls {}", cloudpanel::VHOSTS));
        let listed = { listed }.output().await?;
        if !listed.status.success() {
            // CloudPanel makes /etc/nginx readable by root alone.
            if !self.is_root()
                && String::from_utf8_lossy(&listed.stderr).contains("ermission denied")
            {
                return Err(failed(
                    "listing the old server's sites",
                    b"CloudPanel lets only root read its site list: sign in as root, or move the site's files over FTP",
                ));
            }
            return Err(failed("listing the old server's sites", &listed.stderr));
        }
        // Without it, only the databases a settings file names are found.
        println!("Reading CloudPanel's own record of the databases ...");
        let databases = self.read(cloudpanel::DATABASES).await?.unwrap_or_default();
        println!("{} database records.", databases.lines().count());
        let mut sites = Vec::new();
        for file in String::from_utf8_lossy(&listed.stdout).lines() {
            let Some(domain) = cloudpanel::domain_of(file) else {
                println!("Skipping {file}: not a site's vhost.");
                continue;
            };
            println!("Reading {domain} ...");
            let path = format!("{}/{domain}.conf", cloudpanel::VHOSTS);
            let Some(vhost) = self.read(&format!("cat {path}")).await? else {
                continue;
            };
            let Some(root) = cloudpanel::web_root(&vhost) else {
                println!("  skipped: no plain web root under /home/<user>/htdocs in its vhost");
                continue;
            };
            let php = match cloudpanel::php_port(&vhost) {
                Some(port) => self
                    .read(&format!(
                        "grep -lE '^listen *= *127\\.0\\.0\\.1:{port}$' /etc/php/*/fpm/pool.d/*.conf"
                    ))
                    .await?
                    .and_then(|found| found.lines().find_map(cloudpanel::pool_version)),
                None => None,
            };
            let project = root.strip_suffix("/public").unwrap_or(&root);
            let wordpress = self.read(&format!("cat {root}/wp-config.php")).await?;
            let env = self.read(&format!("cat {project}/.env")).await?;
            let found = cloudpanel::site(domain, &vhost, php, wordpress.as_deref(), env.as_deref());
            // A site's own user reaches only what is under its home.
            let own = format!("/home/{}/", self.job.login.user());
            let found = found.filter(|site| self.is_root() || site.folder.starts_with(&own));
            sites.extend(found.map(|mut site| {
                // As root any database can be exported, so without the record
                // of who owns which, none is taken from a settings file.
                if self.is_root() && databases.trim().is_empty() {
                    site.databases.clear();
                }
                cloudpanel::add_databases(&mut site, &databases);
                println!(
                    "  {}: {:?}, PHP {}, folder {}, databases: {}",
                    site.domain,
                    site.kind,
                    site.php.as_deref().unwrap_or("none"),
                    site.folder,
                    if site.databases.is_empty() {
                        "none".to_owned()
                    } else {
                        site.databases.join(", ")
                    }
                );
                site
            }));
        }
        println!("{} sites found.", sites.len());
        Ok(sites)
    }

    /// The database user and password in the site's own settings.
    async fn database_login(&self, site: &SourceSite) -> Result<(String, String), ImportError> {
        let wordpress = self
            .read(&format!("cat {}/wp-config.php", site.folder))
            .await?;
        let env = self.read(&format!("cat {}/.env", site.folder)).await?;
        cloudpanel::database_login(wordpress.as_deref(), env.as_deref()).ok_or_else(|| {
            failed(
                "reading the database login",
                b"no database user and password were found in wp-config.php or .env: sign in as root, or put them in one of those files",
            )
        })
    }

    /// Fetches one site's files and databases and makes it here.
    async fn bring(
        &self,
        pool: &SqlitePool,
        site: &SourceSite,
        board: &Board,
    ) -> Result<Option<String>, ImportError> {
        // Said before anything is made: a site cannot be built without it.
        if let Some(php) = &site.php
            && !Path::new(&format!("/usr/sbin/php-fpm{php}")).exists()
        {
            return Err(failed(
                "checking PHP",
                format!(
                    "PHP {php} is not installed here: install it in Service settings, then retry"
                )
                .as_bytes(),
            ));
        }
        board.step(&site.domain, 1);
        let archive = self.folder.join(format!("{}.tar", site.domain));
        println!("Fetching the files: tar of {} over SSH ...", site.folder);
        // As the site's own account: a link it put in place of its folder then
        // reaches only what it could read anyway.
        let account = site
            .folder
            .strip_prefix("/home/")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default();
        let tar = if self.is_root() {
            format!("runuser -u {account} -- tar -C {} -cf - .", site.folder)
        } else {
            format!("tar -C {} -cf - .", site.folder)
        };
        self.save(&tar, &archive, None).await?;
        let size = fs::metadata(&archive).map_or(0, |meta| meta.len());
        println!("Fetched {size} bytes of files.");
        let given: Vec<&String> = self
            .job
            .databases
            .iter()
            .filter(|(domain, _)| *domain == site.domain)
            .map(|(_, name)| name)
            .collect();
        let names = if given.is_empty() {
            site.databases.iter().collect()
        } else {
            given
        };
        let login = if self.is_root() || names.is_empty() {
            None
        } else {
            Some(self.database_login(site).await?)
        };
        let mut sql = Vec::new();
        for (number, name) in names.iter().enumerate() {
            board.step(&site.domain, 2);
            println!(
                "Fetching the database {name} ({}) ...",
                if login.is_some() {
                    "mysqldump with the site's own login"
                } else {
                    "clpctl db:export"
                }
            );
            let packed = self.folder.join(format!("{}.{number}.sql.gz", site.domain));
            let remote =
                cloudpanel::dump_command(name, login.as_ref().map(|(user, _)| user.as_str()));
            let password = login.as_ref().map(|(_, password)| password.as_str());
            self.save(&remote, &packed, password).await?;
            let unpacked_to = packed.with_extension("");
            let unpack = Command::new("gzip")
                .args(["-d", "-c"])
                .arg(&packed)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()?;
            save_capped("gzip", unpack, &unpacked_to).await?;
            fs::remove_file(&packed)?;
            let size = fs::metadata(&unpacked_to).map_or(0, |meta| meta.len());
            println!("Fetched the database {name}: {size} bytes of SQL.");
            sql.push(unpacked_to);
        }
        let no_database = sql.is_empty() && site.kind != SourceKind::Static;
        let what = Import {
            domain: site.domain.to_string(),
            files: Files::Archive(archive),
            wordpress: site.kind == SourceKind::Wordpress && !sql.is_empty(),
            kind: site.kind,
            sql,
            php: site.php.clone().unwrap_or_else(|| DEFAULT_PHP.to_owned()),
            memory: 512,
            password_to_file: true,
        };
        let at = resume_at(pool, &site.domain).await;
        let note = import::run(pool, what, at, &|step, id| {
            board.step(&site.domain, step);
            keep_unfinished(&site.domain, Some(id.get()));
        })
        .await?;
        keep_unfinished(&site.domain, None);
        Ok(note.or_else(|| {
            no_database.then(|| "no database was found: only the files were moved".to_owned())
        }))
    }
}

/// Only a site that is still there is filled again.
async fn resume_at(pool: &SqlitePool, domain: &DomainName) -> Option<SiteId> {
    let (_, id) = read_unfinished()
        .into_iter()
        .find(|(one, _)| one == domain)?;
    let id = SiteId::new(id).ok()?;
    acpalius_core::db::get_site(pool, id)
        .await
        .is_ok_and(|found| found.domain == *domain)
        .then_some(id)
}

fn read_unfinished() -> Vec<(DomainName, i64)> {
    fs::read_to_string(Path::new(WORK).join(UNFINISHED))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn keep_unfinished(domain: &DomainName, id: Option<i64>) {
    let mut list = read_unfinished();
    list.retain(|(one, _)| one != domain);
    list.extend(id.map(|id| (domain.clone(), id)));
    write_json(UNFINISHED, serde_json::to_string(&list));
}

/// Whole or not at all. A move goes on when its figures cannot be written.
fn write_json(name: &str, text: serde_json::Result<String>) {
    let Ok(text) = text else {
        return;
    };
    let path = Path::new(WORK).join(name);
    let staged = path.with_extension("tmp");
    let written = fs::write(&staged, text)
        .and_then(|()| import::restrict(&staged, 0o600))
        .and_then(|()| fs::rename(&staged, &path));
    if let Err(error) = written {
        println!("could not write {name}: {error}");
    }
}

/// The figures the panel shows.
struct Board(Mutex<Progress>);

impl Board {
    fn new(domains: &[DomainName]) -> Self {
        let mut sites: Vec<SiteProgress> = Vec::new();
        // One site alone is a retry: the others' results stay in view.
        if domains.len() == 1 {
            let before: Progress = fs::read_to_string(Path::new(WORK).join(PROGRESS_FILE))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
            sites = before.sites;
            sites.retain(|site| !domains.contains(&site.domain));
        }
        sites.extend(domains.iter().map(|domain| SiteProgress {
            domain: domain.clone(),
            state: SiteState::Waiting,
            step: 0,
            note: String::new(),
        }));
        let progress = Progress { sites };
        write_json(PROGRESS_FILE, serde_json::to_string(&progress));
        Self(Mutex::new(progress))
    }

    fn change(&self, domain: &DomainName, change: impl FnOnce(&mut SiteProgress)) {
        let Ok(mut progress) = self.0.lock() else {
            return;
        };
        if let Some(site) = progress
            .sites
            .iter_mut()
            .find(|site| site.domain == *domain)
        {
            change(site);
        }
        write_json(PROGRESS_FILE, serde_json::to_string(&*progress));
    }

    fn step(&self, domain: &DomainName, step: u8) {
        self.change(domain, |site| {
            site.state = SiteState::Running;
            site.step = step;
        });
    }

    fn end(&self, domain: &DomainName, state: SiteState, note: String) {
        self.change(domain, |site| {
            site.state = state;
            site.note = note;
        });
    }
}

/// Resolves when the person asks to leave the current site.
async fn skip_asked() {
    let file = Path::new(WORK).join(SKIP_FILE);
    while !file.exists() {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let _ = fs::remove_file(file);
}

/// The job holds the old server's password: it is gone once read.
fn take_job(path: &Path) -> Result<MigrateJob, ImportError> {
    let text = fs::read_to_string(path)?;
    fs::remove_file(path)?;
    serde_json::from_str(&text).map_err(|_| failed("reading the job", b"it is not a job"))
}

/// Leaves what the reading found, or why it failed, for the daemon.
fn write_scan(result: &ScanResult) {
    if let Err(error) = fs::create_dir_all(WORK) {
        println!("could not write the result: {error}");
        return;
    }
    write_json(SCAN_FILE, serde_json::to_string(result));
}

/// Reads the old server's sites. The log goes to the journal, the result to a
/// file the daemon reads.
pub async fn scan(job: &Path) -> Result<(), ImportError> {
    let job = take_job(job)?;
    // Over FTP nothing can be listed: the person says which folder is the site.
    if job.login.panel == SourcePanel::Ftp {
        write_scan(&ScanResult::default());
        return Ok(());
    }
    let read = async {
        let remote = Remote::connect(job).await?;
        remote.sites().await
    }
    .await;
    match read {
        Ok(sites) => {
            println!("Done: {} sites can be moved.", sites.len());
            write_scan(&ScanResult { sites, error: None });
            Ok(())
        }
        Err(error) => {
            write_scan(&ScanResult {
                sites: Vec::new(),
                error: Some(error.to_string()),
            });
            Err(error)
        }
    }
}

pub async fn run(pool: &SqlitePool, job: &Path) -> Result<(), ImportError> {
    let job = take_job(job)?;
    if job.login.panel == SourcePanel::Ftp {
        return run_ftp(pool, job).await;
    }
    let board = Board::new(&job.domains);
    let domains = job.domains.clone();
    let found = async {
        let remote = Remote::connect(job).await?;
        let sites = remote.sites().await?;
        Ok::<_, ImportError>((remote, sites))
    }
    .await;
    let (remote, sites) = match found {
        Ok(found) => found,
        Err(error) => {
            for domain in &domains {
                board.end(domain, SiteState::Failed, error.to_string());
            }
            return Err(error);
        }
    };
    let (mut moved, mut lost) = (0, 0);
    let count = domains.len();
    for (number, domain) in domains.iter().enumerate() {
        println!("[{}/{count}] {domain}", number + 1);
        let Some(site) = sites.iter().find(|site| site.domain == *domain) else {
            lost += 1;
            let why = "not found on the old server".to_owned();
            board.end(domain, SiteState::Failed, why);
            continue;
        };
        // One site that cannot be moved does not stop the others.
        tokio::select! {
            result = remote.bring(pool, site, &board) => match result {
                Ok(note) => {
                    moved += 1;
                    board.end(domain, SiteState::Done, note.unwrap_or_default());
                }
                Err(error) => {
                    lost += 1;
                    println!("FAILED {domain}: {error}");
                    board.end(domain, SiteState::Failed, error.to_string());
                }
            },
            () = skip_asked() => {
                lost += 1;
                println!("SKIPPED {domain}");
                board.end(domain, SiteState::Skipped, String::new());
            }
        }
    }
    fs::remove_dir_all(&remote.folder)?;
    println!("Finished: {moved} moved, {lost} not moved.");
    Ok(())
}

/// A word for lftp's script.
fn lftp_word(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Moves one site whose files are fetched over FTP or FTPS. No database comes
/// with it: FTP cannot reach one.
async fn run_ftp(pool: &SqlitePool, job: MigrateJob) -> Result<(), ImportError> {
    let (Some(domain), Some(ftp)) = (job.domains.first().cloned(), job.ftp.clone()) else {
        return Err(failed("reading the job", b"no site was named"));
    };
    let board = Board::new(&job.domains);
    println!("[1/1] {domain}");
    let folder = Path::new(WORK).join("incoming");
    let result = fetch_ftp(pool, &job, &domain, &ftp, &folder, &board).await;
    let _ = fs::remove_dir_all(&folder);
    match result {
        Ok(note) => {
            board.end(&domain, SiteState::Done, note);
            println!("Finished: 1 moved, 0 not moved.");
        }
        Err(error) => {
            println!("FAILED {domain}: {error}");
            board.end(&domain, SiteState::Failed, error.to_string());
            println!("Finished: 0 moved, 1 not moved.");
        }
    }
    Ok(())
}

async fn fetch_ftp(
    pool: &SqlitePool,
    job: &MigrateJob,
    domain: &DomainName,
    ftp: &acpalius_core::migrate::FtpSite,
    folder: &Path,
    board: &Board,
) -> Result<String, ImportError> {
    ensure_tool("lftp", "lftp").await?;
    fs::create_dir_all(folder)?;
    import::restrict(Path::new(WORK), 0o711)?;
    import::restrict(folder, 0o700)?;
    let local = folder.join(format!("{domain}.files"));
    fs::create_dir_all(&local)?;
    let login = &job.login;
    // The password is in a file only root reads, not on a command line.
    let script = folder.join("fetch.lftp");
    let text = format!(
        "set cmd:fail-exit yes\nset net:max-retries 2\nset net:timeout 20\n\
         set ftp:ssl-allow yes\nset ftp:ssl-protect-data yes\n{tls}\
         open -u {} -p {} {}\nmirror --parallel=3 --no-perms {} {}\n",
        lftp_word(&format!("{},{}", login.user(), login.password())),
        login.port(),
        login.host(),
        lftp_word(&ftp.folder),
        lftp_word(&local.display().to_string()),
        tls = if ftp.insecure {
            "set ssl:verify-certificate no\n"
        } else {
            "set ssl:verify-certificate yes\nset ftp:ssl-force yes\n"
        },
    );
    fs::write(&script, text)?;
    import::restrict(&script, 0o600)?;
    board.step(domain, 1);
    println!("Fetching the files over FTP ...");
    let fetched = Command::new("lftp")
        .arg("-f")
        .arg(&script)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await;
    let _ = fs::remove_file(&script);
    let fetched = fetched?;
    if !fetched.status.success() {
        return Err(failed("fetching over FTP", &fetched.stderr));
    }
    let what = Import {
        domain: domain.to_string(),
        files: Files::Folder(local),
        wordpress: false,
        kind: ftp.kind,
        sql: Vec::new(),
        php: DEFAULT_PHP.to_owned(),
        memory: 512,
        password_to_file: true,
    };
    let at = resume_at(pool, domain).await;
    import::run(pool, what, at, &|step, id| {
        board.step(domain, step);
        keep_unfinished(domain, Some(id.get()));
    })
    .await?;
    keep_unfinished(domain, None);
    Ok("moved over FTP: the files only, the database was not moved".to_owned())
}
