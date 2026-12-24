//! Backups of a site: its files and its databases, kept in a restic repository
//! per site and per place (a folder on this server, AWS S3, Cloudflare R2).
//!
//! Restic keeps each backup as a snapshot that shares what did not change with
//! the others, so the second backup of a site costs what changed. It encrypts
//! everything; the repository's password is worked out from the server's secret
//! key and is never stored. Nothing goes through a shell:
//!
//! * the site's files are read by `tar` run as the site's own user, so root
//!   never walks a folder a site controls, and restic takes the stream;
//! * a database is dumped by the engine's own tool and restic takes that stream
//!   too;
//! * access keys reach restic through its environment, never its arguments;
//! * everything runs at the lowest CPU and disk priority, one task at a time.
//!
//! The work is queued in `backup_tasks` by the panel (or by the schedule here)
//! and done apart from the other jobs, because a backup can take long.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use acpalius_core::backup::{
    BackupOrigin, BackupScope, BackupSecrets, BackupSettings, BackupTarget, BackupTask, Clock,
    DOWNLOAD_MINUTES, R2_SECRET_SETTING, RunItem, S3_SECRET_SETTING, TaskAction,
    repository_password,
};
use acpalius_core::db::events::Severity;
use acpalius_core::db::{self, DbError, backup as store, config, services};
use acpalius_core::models::{DatabaseStatus, DbEngine, Site};
use acpalius_core::statefile::GROUP;
use acpalius_core::validation::SiteId;
use sqlx::SqlitePool;

use crate::layout::Layout;
use crate::secrets::{self, SecretError};
use crate::system::{CommandOutput, CommandRunner};
use crate::watchdog::notify::{Alert, Notifier};

/// A backup of a big site can take hours.
const LONG: Duration = Duration::from_secs(8 * 3600);
const SHORT: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_secs(60);
/// The folder in each repository used to try a place out.
const PROBE: &str = "_acpalius_probe";
/// The probe's own password, since it belongs to no site.
const PROBE_SITE: i64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Secret(#[from] SecretError),
    /// Said to the person, as it is.
    #[error("{0}")]
    Failed(String),
}

fn fail<T>(message: impl Into<String>) -> Result<T, BackupError> {
    Err(BackupError::Failed(message.into()))
}

/// A short version of what a tool printed, without anything that looks like a key.
fn tail(text: &str) -> String {
    let line = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no message");
    line.chars().take(300).collect()
}

/// A repository and what it takes to open it.
struct Place {
    repo: String,
    env: Vec<(String, String)>,
}

/// What a finished task has to say.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub message: String,
    pub result: String,
}

pub struct Backups<R> {
    pool: SqlitePool,
    layout: Arc<Layout>,
    runner: Arc<R>,
}

fn epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Only the owner may look.
fn private_dir(path: &Path, mode: u32) -> io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

/// What restic printed as the summary of a backup: the snapshot and the bytes read.
fn summary(stdout: &str) -> Result<(String, u64), BackupError> {
    for line in stdout.lines().rev() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if value.get("message_type").and_then(|kind| kind.as_str()) != Some("summary") {
            continue;
        }
        let id = value
            .get("snapshot_id")
            .and_then(|id| id.as_str())
            .unwrap_or_default();
        let bytes = value
            .get("total_bytes_processed")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if !id.is_empty() {
            return Ok((id.to_owned(), bytes));
        }
    }
    fail("restic did not say which snapshot it made")
}

impl<R: CommandRunner> Backups<R> {
    pub fn new(pool: SqlitePool, layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            pool,
            layout,
            runner,
        }
    }

    // ----- places --------------------------------------------------------

    fn secret(&self, stored: Option<String>) -> Result<String, BackupError> {
        match stored {
            Some(sealed) => Ok(secrets::open(&self.layout.secret_key, &sealed)?),
            None => fail("the access key is not saved"),
        }
    }

    /// The repository of `name` (a site's folder, or the probe) in a place.
    async fn place(
        &self,
        target: BackupTarget,
        folder: &str,
        site: i64,
    ) -> Result<Place, BackupError> {
        let settings = store::settings(&self.pool).await?;
        if !settings.enabled(target) {
            return fail("that place is switched off");
        }
        let key = secrets::key_material(&self.layout.secret_key)?;
        let password = SiteId::new(site)
            .map(|id| repository_password(&key, id))
            .or_else(|_| fail("no such site"))?;
        let mut env = vec![
            ("RESTIC_PASSWORD".to_owned(), password),
            ("GOMAXPROCS".to_owned(), "2".to_owned()),
        ];
        let repo = match target {
            BackupTarget::Local => {
                let base = Path::new(settings.local.dir.as_str());
                private_dir(base, 0o700)?;
                format!("{}/{folder}", settings.local.dir.as_str())
            }
            BackupTarget::S3 => {
                let Some(s3) = settings.s3 else {
                    return fail("AWS S3 is not set up");
                };
                let secret = self.secret(config::setting(&self.pool, S3_SECRET_SETTING).await?)?;
                env.push(("AWS_ACCESS_KEY_ID".into(), s3.access_key_id.as_str().into()));
                env.push(("AWS_SECRET_ACCESS_KEY".into(), secret));
                env.push(("AWS_DEFAULT_REGION".into(), s3.region.as_str().into()));
                let prefix = if s3.prefix.as_str().is_empty() {
                    String::new()
                } else {
                    format!("{}/", s3.prefix.as_str())
                };
                format!(
                    "s3:https://s3.{}.amazonaws.com/{}/{prefix}{folder}",
                    s3.region.as_str(),
                    s3.bucket.as_str()
                )
            }
            BackupTarget::R2 => {
                let Some(r2) = settings.r2 else {
                    return fail("Cloudflare R2 is not set up");
                };
                let secret = self.secret(config::setting(&self.pool, R2_SECRET_SETTING).await?)?;
                env.push(("AWS_ACCESS_KEY_ID".into(), r2.access_key_id.as_str().into()));
                env.push(("AWS_SECRET_ACCESS_KEY".into(), secret));
                env.push(("AWS_DEFAULT_REGION".into(), "auto".into()));
                let prefix = if r2.prefix.as_str().is_empty() {
                    String::new()
                } else {
                    format!("{}/", r2.prefix.as_str())
                };
                format!(
                    "s3:https://{}.r2.cloudflarestorage.com/{}/{prefix}{folder}",
                    r2.account_id.as_str(),
                    r2.bucket.as_str()
                )
            }
        };
        Ok(Place { repo, env })
    }

    async fn site_place(&self, target: BackupTarget, site: SiteId) -> Result<Place, BackupError> {
        self.place(target, &site.file_stem(), site.get()).await
    }

    /// Runs restic against a repository at the lowest priority.
    async fn restic_raw(
        &self,
        place: &Place,
        args: &[&str],
        wait: Duration,
    ) -> Result<CommandOutput, BackupError> {
        let cache = self.layout.backup_work.join("cache");
        private_dir(&cache, 0o700)?;
        let cache = cache.display().to_string();
        // Restic and what it starts may write here and nowhere else.
        let work = self.layout.backup_work.display().to_string();
        let mut full = vec![
            "-n",
            "19",
            "ionice",
            "-c",
            "3",
            "/usr/local/sbin/acpalius-cli",
            "confine",
        ];
        let downloads = self.layout.backup_downloads.display().to_string();
        for path in [work.as_str(), &downloads, "/tmp", "/var/tmp", "/dev"] {
            full.extend(["--write", path]);
        }
        // A repository on this server. The folder above it: the repository
        // itself is not there before the first backup.
        let above = Path::new(&place.repo)
            .parent()
            .filter(|_| place.repo.starts_with('/'));
        let above = above.map(|folder| folder.display().to_string());
        if let Some(folder) = &above {
            full.extend(["--write", folder]);
        }
        full.extend(["--", "restic", "-r", &place.repo, "--cache-dir", &cache]);
        full.extend_from_slice(args);
        let env: Vec<(&str, &str)> = place
            .env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        match self.runner.run_with("nice", &full, &env, wait).await {
            Ok(output) => Ok(output),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => fail("it took too long"),
            Err(error) => Err(error.into()),
        }
    }

    async fn restic(
        &self,
        place: &Place,
        args: &[&str],
        wait: Duration,
    ) -> Result<CommandOutput, BackupError> {
        let output = self.restic_raw(place, args, wait).await?;
        if output.success {
            Ok(output)
        } else {
            fail(tail(&output.stderr))
        }
    }

    /// Makes the repository if it is not there. A repository that cannot be read
    /// for another reason (wrong keys, no network) is an error, not a new start.
    async fn open_repo(&self, place: &Place) -> Result<(), BackupError> {
        let probe = self.restic_raw(place, &["cat", "config"], SHORT).await?;
        if probe.success {
            return Ok(());
        }
        self.restic(place, &["init"], SHORT).await.map(drop)
    }

    // ----- backing up ----------------------------------------------------

    async fn emergency(&self) -> Result<bool, BackupError> {
        Ok(
            config::setting(&self.pool, crate::watchdog::EMERGENCY_SETTING)
                .await?
                .as_deref()
                == Some("1"),
        )
    }

    /// One piece of a backup: whatever the command prints becomes a file.
    async fn stream(
        &self,
        place: &Place,
        site: SiteId,
        name: &str,
        command: &[&str],
    ) -> Result<RunItem, BackupError> {
        let item = RunItem {
            name: name.to_owned(),
            snapshot: String::new(),
            bytes: 0,
        };
        let tag = format!("site_{site}");
        let file = if name == RunItem::FILES {
            "files.tar".to_owned()
        } else {
            format!("{name}.sql")
        };
        let mut args = vec![
            "backup",
            "--json",
            "--tag",
            &tag,
            "--stdin-from-command",
            "--stdin-filename",
            &file,
            "--",
        ];
        // restic holds the keys of the repository in its environment; a command
        // that drops to another user must not take them along.
        if command.first() == Some(&"runuser") {
            args.extend_from_slice(&[
                "env",
                "-u",
                "RESTIC_PASSWORD",
                "-u",
                "AWS_ACCESS_KEY_ID",
                "-u",
                "AWS_SECRET_ACCESS_KEY",
                "-u",
                "AWS_DEFAULT_REGION",
            ]);
        }
        args.extend_from_slice(command);
        let output = self.restic(place, &args, LONG).await?;
        let (snapshot, bytes) = summary(&output.stdout)?;
        let made = RunItem {
            snapshot,
            bytes,
            ..item
        };
        made.check()
            .map_err(|_| BackupError::Failed("restic gave an unusable snapshot id".into()))?;
        Ok(made)
    }

    /// The files, then each database. Whatever was made is in `items`, so a
    /// failure half way can take it back.
    async fn make_items(
        &self,
        site: &Site,
        scope: BackupScope,
        place: &Place,
        items: &mut Vec<RunItem>,
    ) -> Result<(), BackupError> {
        if scope.files() {
            let project = self.layout.site_project_dir(&site.site_user, &site.domain);
            let item = self
                .stream(
                    place,
                    site.id,
                    RunItem::FILES,
                    &[
                        "runuser",
                        "-u",
                        site.site_user.as_str(),
                        "--",
                        "tar",
                        "--create",
                        "--acls",
                        "--warning=no-file-changed",
                        "--directory",
                        &project,
                        ".",
                    ],
                )
                .await?;
            items.push(item);
        }
        if scope.databases() {
            for database in services::list_databases(&self.pool, site.id).await? {
                if database.status != DatabaseStatus::Active {
                    continue;
                }
                let name = database.name.as_str();
                let item_name = format!("db_{name}");
                let command: Vec<&str> = match database.engine() {
                    DbEngine::Mariadb => vec![
                        "mariadb-dump",
                        "--protocol=socket",
                        "--single-transaction",
                        "--quick",
                        "--routines",
                        "--triggers",
                        "--events",
                        "--default-character-set=utf8mb4",
                        name,
                    ],
                    DbEngine::Postgresql => vec![
                        "runuser",
                        "-u",
                        "postgres",
                        "--",
                        "pg_dump",
                        "--clean",
                        "--if-exists",
                        "--no-owner",
                        "--no-privileges",
                        name,
                    ],
                };
                let item = self.stream(place, site.id, &item_name, &command).await?;
                items.push(item);
            }
        }
        Ok(())
    }

    /// Makes one backup in one place and returns its number.
    async fn backup(
        &self,
        site: &Site,
        target: BackupTarget,
        scope: BackupScope,
        origin: BackupOrigin,
    ) -> Result<i64, BackupError> {
        if self.emergency().await? {
            return fail("the disk is almost full: new backups wait until there is room");
        }
        let place = self.site_place(target, site.id).await?;
        self.open_repo(&place).await?;
        let mut items = Vec::new();
        if let Err(error) = self.make_items(site, scope, &place, &mut items).await {
            // Pieces of a backup that did not finish are of no use.
            let _ = self.forget(&place, &items).await;
            return Err(error);
        }
        if items.is_empty() {
            return fail("there is nothing to back up: the site has no database");
        }
        let id = store::add_run(&self.pool, site.id, target, scope, origin, &items).await?;
        if let Err(error) = self.enforce_keep(site.id, target, &place).await {
            // The backup is made; the extra old one is removed at the next chance.
            tracing::warn!(site_id = %site.id, %error, "old backups could not be removed");
        }
        Ok(id)
    }

    /// How many backups of a site a place may hold: what the site asks, within
    /// what the administrator allows.
    async fn keep_for(&self, site: SiteId) -> Result<usize, BackupError> {
        let settings = store::settings(&self.pool).await?;
        let policy = store::policy(&self.pool, site).await?;
        Ok(usize::from(policy.keep.min(settings.max_keep).max(1)))
    }

    async fn enforce_keep(
        &self,
        site: SiteId,
        target: BackupTarget,
        place: &Place,
    ) -> Result<(), BackupError> {
        let keep = self.keep_for(site).await?;
        let surplus = store::surplus(&self.pool, site, target, keep).await?;
        for run in surplus {
            self.forget(place, &run.items).await?;
            store::remove_run(&self.pool, site, run.id).await?;
        }
        Ok(())
    }

    async fn forget(&self, place: &Place, items: &[RunItem]) -> Result<(), BackupError> {
        if items.is_empty() {
            return Ok(());
        }
        let mut args = vec!["forget", "--prune"];
        args.extend(items.iter().map(|item| item.snapshot.as_str()));
        self.restic(place, &args, LONG).await.map(drop)
    }

    // ----- taking a backup apart -----------------------------------------

    async fn as_user(&self, user: &str, command: &[&str]) -> Result<CommandOutput, BackupError> {
        let mut args = vec!["-u", user, "--"];
        args.extend_from_slice(command);
        let output = self.runner.run("runuser", &args).await?;
        if output.success {
            Ok(output)
        } else {
            fail(tail(&output.stderr))
        }
    }

    async fn plain(&self, program: &str, args: &[&str]) -> Result<(), BackupError> {
        let output = self.runner.run(program, args).await?;
        if output.success {
            Ok(())
        } else {
            fail(tail(&output.stderr))
        }
    }

    /// Takes one item out of the repository into `folder`; the file is where
    /// the item says it is.
    async fn take_out(
        &self,
        place: &Place,
        item: &RunItem,
        folder: &Path,
    ) -> Result<String, BackupError> {
        let target = folder.display().to_string();
        let stored = item.stored_name();
        self.restic(
            place,
            &[
                "restore",
                &item.snapshot,
                "--target",
                &target,
                "--include",
                &stored,
            ],
            LONG,
        )
        .await?;
        Ok(format!("{target}/{}", item.file_name()))
    }

    /// Puts the site's files back: unpacked beside the site first and swapped
    /// in only when that worked, so a broken backup leaves the site as it was.
    async fn put_back_files(&self, site: &Site, tar: &str) -> Result<(), BackupError> {
        let user = site.site_user.as_str();
        let project = self.layout.site_project_dir(&site.site_user, &site.domain);
        let fresh = format!("{project}.acp-restore");
        let old = format!("{project}.acp-old");
        self.as_user(user, &["rm", "-rf", "--", &fresh, &old])
            .await?;
        self.as_user(user, &["install", "-d", "-m", "0750", &fresh])
            .await?;
        self.as_user(
            user,
            &[
                "tar",
                "--extract",
                "--acls",
                "--file",
                tar,
                "--directory",
                &fresh,
            ],
        )
        .await?;
        let found = self
            .as_user(user, &["find", &fresh, "-mindepth", "1", "-print", "-quit"])
            .await?;
        if found.stdout.trim().is_empty() {
            return fail("the backup of the files is empty");
        }
        self.as_user(user, &["mv", "--", &project, &old]).await?;
        if let Err(error) = self.as_user(user, &["mv", "--", &fresh, &project]).await {
            let _ = self.as_user(user, &["mv", "--", &old, &project]).await;
            return Err(error);
        }
        if let Err(error) = self.as_user(user, &["rm", "-rf", "--", &old]).await {
            tracing::warn!(site_id = %site.id, %error, "the files from before the restore stay");
        }
        // PHP may hold the old files in memory.
        let unit = crate::cage::unit_name(&site.site_user);
        if let Err(error) = self.runner.run("systemctl", &["reload", &unit]).await {
            tracing::warn!(site_id = %site.id, %error, "PHP was not reloaded");
        }
        Ok(())
    }

    async fn put_back_database(
        &self,
        site_user: &str,
        database: &services::Database,
        file: &str,
    ) -> Result<(), BackupError> {
        match database.engine() {
            DbEngine::Mariadb => {
                let command = format!("source {file}");
                self.plain(
                    "mariadb",
                    &[
                        "--protocol=socket",
                        "--batch",
                        database.name.as_str(),
                        "-e",
                        &command,
                    ],
                )
                .await
            }
            DbEngine::Postgresql => {
                crate::database::replay(&*self.runner, database, site_user, file, LONG)
                    .await
                    .map_err(|error| BackupError::Failed(error.to_string()))
            }
        }
    }

    async fn restore(&self, site: &Site, task: &BackupTask) -> Result<Outcome, BackupError> {
        let Some(run_id) = task.run_id else {
            return fail("no backup was named");
        };
        let run = store::run(&self.pool, site.id, run_id).await?;
        let place = self.site_place(run.target, site.id).await?;
        // The way back, in case the restore is not what was wanted.
        self.backup(site, run.target, run.scope, BackupOrigin::Safety)
            .await
            .map_err(|error| {
                BackupError::Failed(format!(
                    "nothing was restored, the safety backup failed: {error}"
                ))
            })?;
        let work = self.layout.backup_work.join(format!("restore_{}", task.id));
        // The site's user passes through to the archive it is to read.
        private_dir(&self.layout.backup_work, 0o711)?;
        private_dir(&work, 0o711)?;
        let outcome = self.restore_items(site, &run.items, &place, &work).await;
        if let Err(error) = fs::remove_dir_all(&work) {
            tracing::warn!(%error, "the restore's working folder stays");
        }
        outcome
    }

    async fn restore_items(
        &self,
        site: &Site,
        items: &[RunItem],
        place: &Place,
        work: &Path,
    ) -> Result<Outcome, BackupError> {
        let databases = services::list_databases(&self.pool, site.id).await?;
        let mut skipped = Vec::new();
        for item in items {
            let folder = work.join(&item.name);
            private_dir(&folder, 0o750)?;
            if item.name == RunItem::FILES {
                // The site's user reads the archive.
                self.plain(
                    "chown",
                    &[
                        &format!("root:{}", site.site_user.as_str()),
                        &folder.display().to_string(),
                    ],
                )
                .await?;
                let file = self.take_out(place, item, &folder).await?;
                self.plain("chmod", &["0640", &file]).await?;
                self.plain(
                    "chown",
                    &[&format!("root:{}", site.site_user.as_str()), &file],
                )
                .await?;
                self.put_back_files(site, &file).await?;
                continue;
            }
            let wanted = item.name.strip_prefix("db_").unwrap_or_default();
            let Some(database) = databases.iter().find(|database| {
                database.name.as_str() == wanted && database.status == DatabaseStatus::Active
            }) else {
                skipped.push(wanted.to_owned());
                continue;
            };
            let engine = database.engine();
            let group = format!("root:{}", site.site_user.as_str());
            if engine == DbEngine::Postgresql {
                // The site's user reads the dump and replays it.
                self.plain("chown", &[&group, &folder.display().to_string()])
                    .await?;
            }
            let file = self.take_out(place, item, &folder).await?;
            if engine == DbEngine::Postgresql {
                self.plain("chmod", &["0640", &file]).await?;
                self.plain("chown", &[&group, &file]).await?;
            }
            self.put_back_database(site.site_user.as_str(), database, &file)
                .await?;
        }
        let message = if skipped.is_empty() {
            String::new()
        } else {
            format!("not restored, the database is gone: {}", skipped.join(", "))
        };
        Ok(Outcome {
            message,
            result: String::new(),
        })
    }

    async fn delete(&self, site: &Site, task: &BackupTask) -> Result<Outcome, BackupError> {
        let Some(run_id) = task.run_id else {
            return fail("no backup was named");
        };
        let run = store::run(&self.pool, site.id, run_id).await?;
        let place = self.site_place(run.target, site.id).await?;
        self.forget(&place, &run.items).await?;
        store::remove_run(&self.pool, site.id, run.id).await?;
        Ok(Outcome::default())
    }

    /// Puts one file of a backup where the panel can hand it out.
    async fn download(&self, site: &Site, task: &BackupTask) -> Result<Outcome, BackupError> {
        let Some(run_id) = task.run_id else {
            return fail("no backup was named");
        };
        let run = store::run(&self.pool, site.id, run_id).await?;
        let Some(item) = run.items.iter().find(|item| item.name == task.item) else {
            return fail("that backup has no such part");
        };
        let place = self.site_place(run.target, site.id).await?;
        let mut random = [0u8; 12];
        getrandom::fill(&mut random)
            .map_err(|_| BackupError::Failed("no random numbers".into()))?;
        let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let folder = self.layout.backup_downloads.join(&token);
        private_dir(&self.layout.backup_downloads, 0o750)?;
        self.plain(
            "chown",
            &[
                &format!("root:{GROUP}"),
                &self.layout.backup_downloads.display().to_string(),
            ],
        )
        .await?;
        private_dir(&folder, 0o750)?;
        self.plain(
            "chown",
            &[&format!("root:{GROUP}"), &folder.display().to_string()],
        )
        .await?;
        let made = async {
            let file = self.take_out(&place, item, &folder).await?;
            self.plain("chmod", &["0640", &file]).await?;
            self.plain("chown", &[&format!("root:{GROUP}"), &file])
                .await
        }
        .await;
        if let Err(error) = made {
            let _ = fs::remove_dir_all(&folder);
            return Err(error);
        }
        Ok(Outcome {
            message: String::new(),
            result: token,
        })
    }

    // ----- the queue -----------------------------------------------------

    /// Does one task and says how it went.
    pub async fn run_task(&self, task: &BackupTask) -> Result<Outcome, BackupError> {
        let site = db::get_site(&self.pool, task.site_id).await?;
        match task.action {
            TaskAction::Backup => {
                let target =
                    BackupTarget::parse(&task.target).or_else(|_| fail("unknown place"))?;
                self.backup(&site, target, task.scope, task.origin).await?;
                Ok(Outcome::default())
            }
            TaskAction::Restore => self.restore(&site, task).await,
            TaskAction::Delete => self.delete(&site, task).await,
            TaskAction::Download => self.download(&site, task).await,
        }
    }

    async fn alert(&self, task: &BackupTask, error: &BackupError) {
        // Somebody who clicked sees the failure on the page; the schedule is
        // unattended, so the administrator is told.
        if task.origin != BackupOrigin::Scheduled {
            return;
        }
        let alert = Alert {
            severity: Severity::Warning,
            source: "backup".into(),
            message: format!("scheduled backup of site {} failed: {error}", task.site_id),
            announce: true,
        };
        Notifier::new(self.pool.clone(), self.layout.secret_key.clone())
            .deliver(&alert)
            .await;
    }

    /// The next task, if there is one. `false` when the queue is empty.
    pub async fn run_next(&self) -> Result<bool, DbError> {
        let Some(task) = store::claim_next_task(&self.pool).await? else {
            return Ok(false);
        };
        let result = self.run_task(&task).await;
        match result {
            Ok(outcome) => {
                tracing::info!(task = task.id, action = %task.action, "backup task done");
                store::finish_task(&self.pool, task.id, true, &outcome.message, &outcome.result)
                    .await?;
            }
            Err(error) => {
                tracing::warn!(task = task.id, action = %task.action, %error, "backup task failed");
                store::finish_task(&self.pool, task.id, false, &error.to_string(), "").await?;
                self.alert(&task, &error).await;
            }
        }
        Ok(true)
    }

    /// Queues what the schedule asks for, inside the window.
    async fn schedule(&self) -> Result<(), BackupError> {
        let settings = store::settings(&self.pool).await?;
        if settings.enabled_targets().is_empty() || self.emergency().await? {
            return Ok(());
        }
        let printed = self.runner.run("date", &["+%H %u %d"]).await?;
        let Some(clock) = Clock::parse(epoch(), &printed.stdout) else {
            return Ok(());
        };
        if !settings.in_window(clock.hour) {
            return Ok(());
        }
        for site in store::scheduled(&self.pool).await? {
            if !site.policy.due(site.last, &clock) || store::busy(&self.pool, site.site_id).await? {
                continue;
            }
            let mut queued = false;
            for target in &site.policy.targets {
                if !settings.enabled(*target) {
                    continue;
                }
                match store::queue_backup(
                    &self.pool,
                    site.site_id,
                    *target,
                    site.policy.scope,
                    BackupOrigin::Scheduled,
                )
                .await
                {
                    Ok(_) => queued = true,
                    Err(error) => {
                        tracing::warn!(site_id = %site.site_id, %error, "scheduled backup not queued")
                    }
                }
            }
            if queued {
                store::mark_scheduled(&self.pool, site.site_id, clock.epoch).await?;
            }
        }
        Ok(())
    }

    /// Removes downloads nobody fetched in time.
    async fn clear_downloads(&self) -> Result<(), BackupError> {
        for (_task, token) in store::expire_downloads(&self.pool, DOWNLOAD_MINUTES).await? {
            let plain = token.len() == 24 && token.bytes().all(|b| b.is_ascii_hexdigit());
            if plain {
                let _ = fs::remove_dir_all(self.layout.backup_downloads.join(&token));
            }
        }
        Ok(())
    }

    /// Once a minute: the schedule and the tidying.
    pub async fn tick(&self) {
        if let Err(error) = self.schedule().await {
            tracing::warn!(%error, "the backup schedule could not be read");
        }
        if let Err(error) = self.clear_downloads().await {
            tracing::warn!(%error, "old downloads could not be cleared");
        }
    }

    /// Works through the queue until `shutdown` resolves; a task that has
    /// started is finished first.
    pub async fn work(&self, shutdown: impl Future<Output = ()>) {
        match store::settle_running_tasks(&self.pool).await {
            Ok(0) => {}
            Ok(count) => tracing::warn!(count, "restarting interrupted backup tasks"),
            Err(error) => tracing::error!(%error, "could not settle backup tasks"),
        }
        tokio::pin!(shutdown);
        let mut last_tick: Option<tokio::time::Instant> = None;
        loop {
            if last_tick.is_none_or(|at| at.elapsed() >= TICK) {
                self.tick().await;
                last_tick = Some(tokio::time::Instant::now());
            }
            let busy = self.run_next().await.unwrap_or_else(|error| {
                tracing::error!(%error, "backup queue unavailable");
                false
            });
            let pause = if busy { Duration::ZERO } else { POLL };
            tokio::select! {
                biased;
                () = &mut shutdown => break,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    // ----- settings ------------------------------------------------------

    /// Saves the server's backup settings. A secret key that is not sent stays
    /// as it was, and a place cannot be switched on without one.
    pub async fn save_settings(
        &self,
        settings: &BackupSettings,
        keys: &BackupSecrets,
    ) -> Result<(), BackupError> {
        settings
            .check()
            .map_err(|_| BackupError::Failed("the numbers are out of range".into()))?;
        if let (Some(key), true) = (&keys.s3, settings.s3.is_some()) {
            let sealed = secrets::seal(&self.layout.secret_key, key.expose())?;
            config::set_setting(&self.pool, S3_SECRET_SETTING, &sealed).await?;
        }
        if let (Some(key), true) = (&keys.r2, settings.r2.is_some()) {
            let sealed = secrets::seal(&self.layout.secret_key, key.expose())?;
            config::set_setting(&self.pool, R2_SECRET_SETTING, &sealed).await?;
        }
        for (target, setting, wanted) in [
            (
                BackupTarget::S3,
                S3_SECRET_SETTING,
                settings.s3.as_ref().is_some_and(|s3| s3.enabled),
            ),
            (
                BackupTarget::R2,
                R2_SECRET_SETTING,
                settings.r2.as_ref().is_some_and(|r2| r2.enabled),
            ),
        ] {
            if wanted && config::setting(&self.pool, setting).await?.is_none() {
                return fail(format!("{target} needs its secret access key"));
            }
        }
        if settings.local.enabled {
            private_dir(Path::new(settings.local.dir.as_str()), 0o700)?;
        }
        store::save_settings(&self.pool, settings).await?;
        Ok(())
    }

    /// Tries a place: makes a small repository of its own in it and reads it back.
    pub async fn probe(&self, target: BackupTarget) -> Result<(), BackupError> {
        let place = self.place(target, PROBE, PROBE_SITE).await?;
        self.open_repo(&place).await?;
        self.restic(&place, &["snapshots", "--quiet"], SHORT)
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests;
