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
    MigrateJob, PROGRESS_FILE, Progress, SKIP_FILE, SiteProgress, SiteState, SourceKind,
    SourcePanel, SourceSite, cloudpanel,
};
use acpalius_core::validation::{DomainName, SiteId};
use tokio::io::AsyncWriteExt;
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
        "the old server refused the user name or password, or does not allow password sign-in for this user"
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

struct Remote {
    job: MigrateJob,
    folder: PathBuf,
}

impl Remote {
    /// Trusts only the key with the confirmed fingerprint, before the password
    /// is sent anywhere.
    async fn connect(job: MigrateJob) -> Result<Self, ImportError> {
        job.validate()?;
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

    async fn save(&self, remote: &str, target: &Path) -> Result<(), ImportError> {
        let file = File::create(target)?;
        import::restrict(target, 0o600)?;
        // Not `output()`: that would send what is fetched to a pipe instead.
        let output = self
            .command(remote)
            .stdout(file)
            .stderr(Stdio::piped())
            .spawn()?
            .wait_with_output()
            .await?;
        if !output.status.success() {
            return Err(failed("copying from the old server", &output.stderr));
        }
        Ok(())
    }

    fn is_root(&self) -> bool {
        self.job.login.user() == "root"
    }

    /// Signs in once with nothing to do, so a wrong password or a closed door
    /// is named before any work starts.
    async fn check_login(&self) -> Result<(), ImportError> {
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
        let listed = self.command(&format!("ls {}", cloudpanel::VHOSTS));
        let listed = { listed }.output().await?;
        if !listed.status.success() {
            return Err(failed("listing the old server's sites", &listed.stderr));
        }
        // Without it, only the databases a settings file names are found.
        let databases = self.read(cloudpanel::DATABASES).await?.unwrap_or_default();
        let mut sites = Vec::new();
        for file in String::from_utf8_lossy(&listed.stdout).lines() {
            let Some(domain) = cloudpanel::domain_of(file) else {
                continue;
            };
            let path = format!("{}/{domain}.conf", cloudpanel::VHOSTS);
            let Some(vhost) = self.read(&format!("cat {path}")).await? else {
                continue;
            };
            let Some(root) = cloudpanel::web_root(&vhost) else {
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
                cloudpanel::add_databases(&mut site, &databases);
                site
            }));
        }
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
        println!("Fetching the files ...");
        self.save(&format!("tar -C {} -cf - .", site.folder), &archive)
            .await?;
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
            println!("Fetching the database {name} ...");
            let packed = self.folder.join(format!("{}.{number}.sql.gz", site.domain));
            let remote = match &login {
                None => format!(
                    "f=$HOME/acpalius-{name}.sql.gz; umask 077; \
                     clpctl db:export --databaseName={name} --file=$f >&2 && cat $f; \
                     s=$?; rm -f $f; exit $s"
                ),
                // Without root: the site's own database login, the password only in
                // the environment of the one command.
                Some((user, password)) => format!(
                    "f=$HOME/acpalius-{name}.sql; umask 077; \
                     MYSQL_PWD={} mysqldump -h 127.0.0.1 --single-transaction --no-tablespaces -u {} {name} > $f \
                     && gzip -f $f && cat $f.gz; s=$?; rm -f $f $f.gz; exit $s",
                    cloudpanel::shell_quote(password),
                    cloudpanel::shell_quote(user),
                ),
            };
            self.save(&remote, &packed).await?;
            let unpacked = Command::new("gzip")
                .args(["-d", "-f"])
                .arg(&packed)
                .kill_on_drop(true)
                .output()
                .await?;
            if !unpacked.status.success() {
                return Err(failed("gzip", &unpacked.stderr));
            }
            sql.push(packed.with_extension(""));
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
        // Only a site that is still there is filled again.
        let at = match read_unfinished()
            .into_iter()
            .find(|(domain, _)| *domain == site.domain)
        {
            Some((_, id)) => match SiteId::new(id) {
                Ok(id) => acpalius_core::db::get_site(pool, id)
                    .await
                    .is_ok_and(|found| found.domain == site.domain)
                    .then_some(id),
                Err(_) => None,
            },
            None => None,
        };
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
    let written = fs::write(&staged, text).and_then(|()| fs::rename(&staged, &path));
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

/// Prints the sites found, as JSON.
pub async fn scan(job: &Path) -> Result<(), ImportError> {
    let remote = Remote::connect(take_job(job)?).await?;
    let sites = remote.sites().await?;
    let text = serde_json::to_string(&sites).map_err(|_| failed("scan", b"cannot be written"))?;
    println!("{text}");
    Ok(())
}

pub async fn run(pool: &SqlitePool, job: &Path) -> Result<(), ImportError> {
    let job = take_job(job)?;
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
         set ftp:ssl-allow yes\nset ftp:ssl-protect-data yes\nset ssl:verify-certificate no\n\
         open -u {} -p {} {}\nmirror --parallel=3 --no-perms {} {}\n",
        lftp_word(&format!("{},{}", login.user(), login.password())),
        login.port(),
        login.host(),
        lftp_word(&ftp.folder),
        lftp_word(&local.display().to_string()),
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
