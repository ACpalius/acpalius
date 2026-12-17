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

fn failed(what: &str, said: &[u8]) -> ImportError {
    let said = String::from_utf8_lossy(said);
    ImportError::Tool(what.to_owned(), said.chars().take(600).collect())
}

/// The host's keys, and the fingerprint of each as `ssh-keygen` prints it.
async fn host_keys(host: &str, port: u16) -> Result<Vec<(String, String)>, ImportError> {
    let scan = Command::new("ssh-keyscan")
        .args(["-T", "15", "-p", &port.to_string(), "--", host])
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
        return Err(failed("ssh-keyscan", &scan.stderr));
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

    async fn sites(&self) -> Result<Vec<SourceSite>, ImportError> {
        match self.job.login.panel {
            SourcePanel::CloudPanel => self.cloudpanel().await,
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
            sites.extend(found.map(|mut site| {
                cloudpanel::add_databases(&mut site, &databases);
                site
            }));
        }
        Ok(sites)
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
        let mut sql = Vec::new();
        for (number, name) in names.iter().enumerate() {
            board.step(&site.domain, 2);
            println!("Fetching the database {name} ...");
            let packed = self.folder.join(format!("{}.{number}.sql.gz", site.domain));
            let remote = format!(
                "f=$HOME/acpalius-{name}.sql.gz; umask 077; \
                 clpctl db:export --databaseName={name} --file=$f >&2 && cat $f; \
                 s=$?; rm -f $f; exit $s"
            );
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
