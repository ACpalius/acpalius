//! `acpalius-cli import`: makes a site from files and an SQL dump brought over
//! from any other panel or server.
//!
//! The site and its database are made the way the panel makes them. Files are
//! unpacked by the site's own user, and the dump is loaded by the new database
//! user, so neither can reach anything that is not the new site's.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use acpalius_core::db::{self, DbError, SqlitePool, panel, services};
use acpalius_core::dbauth::{DbVerifier, new_credential};
use acpalius_core::migrate::SourceKind;
use acpalius_core::migrate::htaccess;
use acpalius_core::models::JobKind;
use acpalius_core::models::{
    CageLimits, DatabaseStatus, DbEngine, Framework, NewSite, PhpVersion, RuntimeMode, Site,
    SiteKind, SiteStatus,
};
use acpalius_core::validation::{DbName, DomainName, SiteId, SiteUser, ValidationError};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const SITES_ROOT: &str = "/home";
/// Outside the panel's own folder, which site users cannot pass through.
const WORK: &str = "/var/lib/acpalius-backup-work";
const WP_CLI: &str = "/usr/local/bin/wp";
/// How long the daemon may take to build the site or the database.
const WAIT: Duration = Duration::from_secs(10 * 60);
const EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0} is not a folder")]
    NoFiles(PathBuf),
    #[error("{0} is not a file")]
    NoDump(PathBuf),
    #[error("{0}")]
    Invalid(#[from] ValidationError),
    #[error("a site named {0} is already here: delete it first, then retry")]
    Exists(String),
    #[error("the database refused: {0}")]
    Db(#[from] DbError),
    #[error("{0}")]
    Credential(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("the daemon could not build the {0}; see Events in the panel")]
    NotBuilt(&'static str),
    #[error("{0} failed: {1}")]
    Tool(String, String),
}

pub enum Files {
    Folder(PathBuf),
    /// A tar file, as fetched from another server.
    Archive(PathBuf),
}

/// A database as the old server had it.
pub struct Kept {
    pub name: String,
    /// The one the application signs in as comes first.
    pub users: Vec<KeptUser>,
}

pub struct KeptUser {
    pub name: String,
    /// The server's hash of the password, never the password.
    pub verifier: DbVerifier,
    pub read_only: bool,
}

pub struct Import {
    pub domain: String,
    pub files: Files,
    pub wordpress: bool,
    pub kind: acpalius_core::migrate::SourceKind,
    /// Dumps, one database each; the first is the one the application uses.
    pub sql: Vec<PathBuf>,
    /// For each dump, what its database was called and who signed in to it on
    /// the old server; that then stays. Missing ones get new names.
    pub keep: Vec<Option<Kept>>,
    pub php: String,
    pub memory: u32,
    /// Keep the new password out of the output, which is a log when the panel
    /// started the move.
    pub password_to_file: bool,
    /// Whether the old server obeyed `.htaccess`, so its rules are worth carrying.
    pub htaccess: bool,
}

fn new_site(import: &Import, kind: SiteKind, domain: DomainName) -> Result<NewSite, ImportError> {
    Ok(NewSite {
        // Replaced by a name no other site has.
        site_user: acpalius_core::validation::SiteUser::suggest(&domain),
        domain,
        framework: Framework::parse(match import.kind {
            SourceKind::Laravel => "laravel",
            SourceKind::Symfony => "symfony",
            _ => "generic",
        })?,
        kind,
        php_version: PhpVersion::parse(&import.php)?,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(import.memory, 100)?,
        redis_enabled: false,
        varnish_enabled: false,
    })
}

/// What the caller is told as the work goes: the step reached (see
/// `acpalius_core::migrate::STEPS`) and the site.
pub type Report<'a> = &'a (dyn Fn(u8, SiteId) + Send + Sync);

/// `at` is a site an earlier, unfinished move made: it is filled rather than
/// made again. What is returned is anything still to be looked at.
pub async fn run(
    pool: &SqlitePool,
    import: Import,
    at: Option<SiteId>,
    report: Report<'_>,
) -> Result<Option<String>, ImportError> {
    match &import.files {
        Files::Folder(path) if !path.is_dir() => {
            return Err(ImportError::NoFiles(path.clone()));
        }
        Files::Archive(path) if !path.is_file() => {
            return Err(ImportError::NoFiles(path.clone()));
        }
        _ => {}
    }
    if let Some(sql) = import.sql.iter().find(|sql| !sql.is_file()) {
        return Err(ImportError::NoDump(sql.clone()));
    }
    let wordpress = import.wordpress;
    let kind = if wordpress {
        SiteKind::Wordpress
    } else if import.kind == SourceKind::Static {
        SiteKind::Static
    } else {
        SiteKind::Php
    };
    let domain = DomainName::parse(&import.domain)?;
    let id = match at {
        Some(id) => {
            if db::get_site(pool, id).await?.status == SiteStatus::Failed {
                panel::request_site_job(pool, id, JobKind::ProvisionSite).await?;
            }
            id
        }
        None => {
            let mut site = new_site(&import, kind, domain)?;
            site.site_user = panel::free_site_user(pool, &site.domain).await?;
            match panel::create_site(pool, &site).await {
                Ok((id, _)) => id,
                Err(DbError::Conflict) => return Err(ImportError::Exists(import.domain.clone())),
                Err(error) => return Err(error.into()),
            }
        }
    };
    report(3, id);
    println!("Building the site {} ...", import.domain);
    let site = wait_for_site(pool, id).await?;
    let user = site.site_user.as_str().to_owned();
    let home = format!("{SITES_ROOT}/{user}");
    let project = format!("{home}/htdocs/{}", site.domain.as_str());

    report(4, id);
    println!("Copying the files ...");
    copy_files(&import.files, &user, &project).await?;
    let web = if matches!(import.kind, SourceKind::Laravel | SourceKind::Symfony) {
        format!("{project}/public")
    } else {
        project.clone()
    };
    // Said again with whatever else the move has to report.
    let rules = if import.htaccess {
        carry_htaccess(pool, id, &user, &web).await?
    } else {
        None
    };
    let and_rules = |note: Option<String>| match (note, &rules) {
        (Some(note), Some(rules)) => Some(format!("{note}; {rules}")),
        (note, rules) => note.or_else(|| rules.clone()),
    };

    if import.sql.is_empty() {
        println!("Done. No database was asked for.");
        return Ok(and_rules(None));
    }
    report(5, id);
    println!("Loading the databases ...");
    let mut made = Vec::new();
    // Whether every name, user and password is what it was.
    let mut unchanged = true;
    for (number, sql) in import.sql.iter().enumerate() {
        let kept = import.keep.get(number).and_then(Option::as_ref);
        let first = kept.and_then(|kept| kept.users.first());
        let names = match (kept, first) {
            (Some(kept), Some(first)) => keepable(pool, id, &kept.name, &first.name).await?,
            _ => None,
        };
        let as_before = names.is_some();
        let (name, dbuser) = match names {
            Some(names) => names,
            None => {
                let name = free_name(pool, id).await?;
                (name.clone(), name)
            }
        };
        let credential = new_credential(DbEngine::Mariadb)
            .map_err(|error| ImportError::Credential(error.to_string()))?;
        // One an earlier go of this move left is filled again.
        let earlier = services::list_databases(pool, id)
            .await?
            .into_iter()
            .find(|one| one.name == name);
        let row = match earlier {
            Some(one) => {
                services::set_database_verifier(pool, id, one.id, &credential.verifier).await?;
                one.id
            }
            None => {
                services::create_database(pool, id, &name, &dbuser, &credential.verifier)
                    .await?
                    .0
            }
        };
        wait_for_database(pool, &site, &name).await?;
        load(
            sql,
            &user,
            dbuser.as_str(),
            name.as_str(),
            &credential.password,
        )
        .await?;
        // The temporary password was only for loading; the old one goes back.
        let password = match first {
            Some(first) => {
                let read_only = as_before && first.read_only;
                services::set_database_user(pool, id, row, 0, Some(&first.verifier), read_only)
                    .await?;
                wait_for_database(pool, &site, &name).await?;
                None
            }
            None => Some(credential.password),
        };
        unchanged &= as_before && password.is_none();
        if as_before {
            println!("Database {name} keeps its name, user {dbuser} and password.");
            for other in kept.map_or(&[][..], |kept| &kept.users[1..]) {
                let added = match DbName::kept(&other.name) {
                    Ok(other_name) => services::add_database_user(
                        pool,
                        id,
                        row,
                        &other_name,
                        &other.verifier,
                        other.read_only,
                    )
                    .await
                    .is_ok(),
                    Err(_) => false,
                };
                if added {
                    wait_for_database(pool, &site, &name).await?;
                    println!("  and its user {}", other.name);
                } else {
                    println!("  the user {} was not made: its name is taken", other.name);
                }
            }
        }
        made.push((name, dbuser, password));
    }
    let Some((name, dbuser, password)) = made.first() else {
        return Ok(and_rules(None));
    };

    if wordpress {
        for (key, value) in [("DB_NAME", name), ("DB_USER", dbuser)] {
            wp(
                &site,
                &project,
                &["config", "set", key, value.as_str()],
                None,
            )
            .await?;
        }
        if let Some(password) = password {
            wp(
                &site,
                &project,
                &["config", "set", "DB_PASSWORD", "--prompt=value"],
                Some(password),
            )
            .await?;
        }
        wp(
            &site,
            &project,
            &["config", "set", "DB_HOST", "localhost"],
            None,
        )
        .await?;
        acpalius_core::db::wordpress::mark_installed(pool, id).await?;
        println!("Done. WordPress now uses its new database.");
        if made.len() == 1 {
            return Ok(and_rules(None));
        }
    }
    let settings: Vec<String> = made
        .iter()
        .map(|(name, dbuser, password)| {
            format!(
                "database={name}\nuser={dbuser}\npassword={password}\nhost=localhost",
                name = name.as_str(),
                dbuser = dbuser.as_str(),
                password = password.as_deref().unwrap_or("(the same as before)")
            )
        })
        .collect();
    let settings = settings.join("\n\n");
    if !import.password_to_file {
        println!("Done. Put these into the application's settings (shown once):");
        println!("{settings}");
        return Ok(and_rules(None));
    }
    let file = format!("{home}/tmp/new-database.txt");
    let mut empty = as_user(&user);
    empty.args(["install", "-m", "600", "/dev/null", &file]);
    check(empty, "install", None).await?;
    write_as(&user, &file, &settings).await?;
    println!("Done. The new database settings are in {file}");
    let login = (name.as_str(), dbuser.as_str(), password.as_deref());
    let written = wordpress || set_env(&user, &project, login).await?;
    // With nothing changed, settings that were not rewritten still work.
    if unchanged {
        return Ok(and_rules(None));
    }
    if written {
        return Ok(and_rules(Some(format!("new database settings: {file}"))));
    }
    Ok(and_rules(Some(format!(
        "put the new database settings into the application: {file}"
    ))))
}

/// The next `s<site>_db` name this site has not used.
async fn free_name(pool: &SqlitePool, id: SiteId) -> Result<DbName, ImportError> {
    // A second go does not write into what the first one left.
    let taken = services::list_databases(pool, id).await?;
    let mut name = DbName::new(id, "db")?;
    for number in 2..100 {
        if !taken.iter().any(|one| one.name == name) {
            break;
        }
        name = DbName::new(id, &format!("db{number}"))?;
    }
    Ok(name)
}

/// The old database and user names, if the panel may use them here: nobody
/// else's, neither in its own list nor on the server.
async fn keepable(
    pool: &SqlitePool,
    id: SiteId,
    name: &str,
    user: &str,
) -> Result<Option<(DbName, DbName)>, ImportError> {
    let (Ok(name), Ok(user)) = (DbName::kept(name), DbName::kept(user)) else {
        println!("The old database names cannot be used here: new ones are made.");
        return Ok(None);
    };
    let ours = services::list_databases(pool, id)
        .await?
        .iter()
        .any(|one| one.name == name && one.user == user);
    if ours {
        return Ok(Some((name, user)));
    }
    let elsewhere = services::database_names_taken(pool, &name, &user).await?;
    // Both names passed the check above: letters, digits, `_` and `-` only.
    let query = format!(
        "SELECT (SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = '{}') \
         + (SELECT COUNT(*) FROM mysql.user WHERE User = '{}')",
        name.as_str(),
        user.as_str()
    );
    let on_server = Command::new("mariadb")
        .args([
            "--protocol=socket",
            "--batch",
            "--skip-column-names",
            "-e",
            &query,
        ])
        .stdin(Stdio::null())
        .output()
        .await?;
    let free =
        on_server.status.success() && String::from_utf8_lossy(&on_server.stdout).trim() == "0";
    if elsewhere || !free {
        println!("{name} or {user} is already taken on this server: new names are made.");
        return Ok(None);
    }
    Ok(Some((name, user)))
}

const MAX_HTACCESS_BYTES: usize = 64 * 1024;

/// Makes the panel's own rules from the site's `.htaccess`. What is returned
/// says which lines were not understood.
async fn carry_htaccess(
    pool: &SqlitePool,
    id: SiteId,
    user: &str,
    web: &str,
) -> Result<Option<String>, ImportError> {
    let read = as_user(user)
        .args(["head", "-c", &MAX_HTACCESS_BYTES.to_string()])
        .arg(format!("{web}/.htaccess"))
        .kill_on_drop(true)
        .output()
        .await?;
    if !read.status.success() {
        return Ok(None);
    }
    let found = htaccess::convert(&String::from_utf8_lossy(&read.stdout));
    let mut left = found.left;
    let mut made = 0;
    let existing = db::config::site_config(pool, id).await?.access.path_rules;
    for rule in found.rules {
        // Already there from an earlier go.
        if existing
            .iter()
            .any(|one| one.kind == rule.kind && one.path == rule.path && one.value == rule.value)
        {
            continue;
        }
        let text = format!(
            "{} {} {}",
            rule.kind.as_str(),
            rule.path.as_str(),
            rule.value
        );
        match db::access::add_path_rule(pool, id, rule).await {
            Ok(_) => made += 1,
            // Twice in the file, or no room for another rule.
            Err(_) => left.push(text),
        }
    }
    println!("{made} rules of .htaccess were carried over.");
    if left.is_empty() {
        return Ok(None);
    }
    println!("Not carried over from .htaccess, to be looked at:");
    for line in &left {
        println!("  {line}");
    }
    Ok(Some(format!(
        "{} lines of .htaccess were not carried over, see the log",
        left.len()
    )))
}

const MAX_ENV_BYTES: usize = 256 * 1024;

/// Writes `text` where only the site's user can read it; the path is returned.
pub(crate) async fn keep_private(
    user: &SiteUser,
    name: &str,
    text: &str,
) -> Result<String, ImportError> {
    let file = format!("{SITES_ROOT}/{user}/tmp/{name}");
    let mut empty = as_user(user.as_str());
    empty.args(["install", "-m", "600", "/dev/null", &file]);
    check(empty, "install", None).await?;
    write_as(user.as_str(), &file, text).await?;
    Ok(file)
}

/// A command run as a site user, in a session of its own: without one it keeps
/// root's terminal and could type into the operator's shell.
fn as_user(user: &str) -> Command {
    let mut command = Command::new("setsid");
    command.args(["--wait", "runuser", "-u", user, "--"]);
    command
}

/// `tee` reads the pipe it is handed; it cannot be opened as /dev/stdin.
async fn write_as(user: &str, file: &str, text: &str) -> Result<(), ImportError> {
    let mut save = as_user(user);
    save.args(["tee", file]).stdout(Stdio::null());
    check(save, "tee", Some(text)).await
}

/// Database, user, and the password when it is a new one.
type Login<'a> = (&'a str, &'a str, Option<&'a str>);

/// Points a project that keeps its settings in `.env` files at the new
/// database. Whether there was something to change.
async fn set_env(user: &str, project: &str, login: Login<'_>) -> Result<bool, ImportError> {
    // A dumped Symfony environment is read in place of the files.
    let dumped = as_user(user)
        .args(["test", "-e", &format!("{project}/.env.local.php")])
        .kill_on_drop(true)
        .status()
        .await?;
    let mut found = false;
    // Symfony lets `.env.local` override `.env`.
    for file in [".env.local", ".env"] {
        let file = format!("{project}/{file}");
        // The site controls this file: one that fills the limit is left alone.
        let read = as_user(user)
            .args(["head", "-c", &MAX_ENV_BYTES.to_string(), &file])
            .kill_on_drop(true)
            .output()
            .await?;
        let Some(changed) = (read.status.success() && read.stdout.len() < MAX_ENV_BYTES)
            .then(|| String::from_utf8(read.stdout).ok())
            .flatten()
            .and_then(|env| with_database(&env, login))
        else {
            continue;
        };
        write_as(user, &file, &changed).await?;
        found = true;
    }
    if !found {
        return Ok(false);
    }
    // Laravel reads its cached settings in place of the file.
    let mut forget = as_user(user);
    forget.args(["rm", "-f"]);
    forget.arg(format!("{project}/bootstrap/cache/config.php"));
    check(forget, "rm", None).await?;
    Ok(!dumped.success())
}

/// A MariaDB `DATABASE_URL` value pointed at the new database; anything else
/// is not ours to change.
fn with_url(value: &str, (name, user, password): Login<'_>) -> Option<String> {
    let value = value.trim();
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
    let url = match quote {
        Some(quote) => value.get(1..)?.split(quote).next()?,
        None => value,
    };
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "mysql" | "mysql2" | "mariadb" | "pdo-mysql") {
        return None;
    }
    let (authority, path) = rest.split_once('/')?;
    let old = authority
        .rsplit_once('@')
        .and_then(|(login, _)| login.split_once(':'))
        .map_or("", |(_, password)| password);
    let password = match password {
        Some(new) => new
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    char::from(b).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect(),
        None => old.to_owned(),
    };
    let query = path.find('?').map_or("", |at| &path[at..]);
    let quote = quote.map(String::from).unwrap_or_default();
    Some(format!(
        "{quote}{scheme}://{user}:{password}@localhost/{name}{query}{quote}"
    ))
}

/// The text of a `.env` file with its database lines replaced, if it has any.
/// Without a password the one in the file stays.
fn with_database(env: &str, login: Login<'_>) -> Option<String> {
    let (name, user, password) = login;
    let mut found = false;
    let lines: Vec<String> = env
        .lines()
        .map(|line| {
            if let Some(url) = line
                .strip_prefix("DATABASE_URL=")
                .and_then(|value| with_url(value, login))
            {
                found = true;
                return format!("DATABASE_URL={url}");
            }
            let value = match line.split_once('=').map(|(key, _)| key.trim()) {
                Some("DB_DATABASE") => {
                    found = true;
                    name
                }
                Some("DB_USERNAME") => user,
                Some("DB_PASSWORD") if password.is_some() => password.unwrap_or_default(),
                Some("DB_HOST") => "localhost",
                _ => return line.to_owned(),
            };
            let key = line.split_once('=').map_or(line, |(key, _)| key);
            format!("{key}={value}")
        })
        .collect();
    found.then(|| lines.join("\n"))
}

async fn wait_for_site(pool: &SqlitePool, id: SiteId) -> Result<Site, ImportError> {
    let until = tokio::time::Instant::now() + WAIT;
    loop {
        let site = db::get_site(pool, id).await?;
        match site.status {
            SiteStatus::Active => return Ok(site),
            SiteStatus::Failed => break,
            _ if tokio::time::Instant::now() > until => break,
            _ => tokio::time::sleep(EVERY).await,
        }
    }
    Err(ImportError::NotBuilt("site"))
}

async fn wait_for_database(
    pool: &SqlitePool,
    site: &Site,
    name: &DbName,
) -> Result<(), ImportError> {
    let until = tokio::time::Instant::now() + WAIT;
    while tokio::time::Instant::now() < until {
        let ready = services::list_databases(pool, site.id)
            .await?
            .iter()
            .any(|one| &one.name == name && one.status == DatabaseStatus::Active);
        if ready {
            return Ok(());
        }
        tokio::time::sleep(EVERY).await;
    }
    Err(ImportError::NotBuilt("database"))
}

async fn check(mut command: Command, name: &str, input: Option<&str>) -> Result<(), ImportError> {
    command.stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.kill_on_drop(true).spawn()?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
    }
    let output = child.wait_with_output().await?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(ImportError::Tool(
        name.to_owned(),
        said.chars().take(600).collect(),
    ))
}

/// Root packs, the site's user unpacks: a link or a path in the source cannot
/// make anything be written outside what that user may write.
async fn copy_files(source: &Files, user: &str, project: &str) -> Result<(), ImportError> {
    let folder = Path::new(WORK).join(format!("import_{user}"));
    fs::create_dir_all(&folder)?;
    restrict(Path::new(WORK), 0o711)?;
    restrict(&folder, 0o750)?;
    let archive = folder.join("files.tar");
    let group = format!("root:{user}");

    let result = async {
        match source {
            Files::Folder(source) => {
                let mut pack = Command::new("tar");
                pack.arg("--create")
                    .arg("--file")
                    .arg(&archive)
                    .arg("--directory")
                    .arg(source)
                    .arg(".");
                check(pack, "tar", None).await?;
            }
            Files::Archive(source) => {
                fs::rename(source, &archive)?;
            }
        }
        for path in [&folder, &archive] {
            let mut own = Command::new("chown");
            own.arg(&group).arg(path);
            check(own, "chown", None).await?;
        }
        restrict(&archive, 0o640)?;
        // The page a new site starts with would hide an index.html.
        let mut clear = as_user(user);
        clear.args(["rm", "-f"]);
        clear.arg(format!("{project}/index.php"));
        check(clear, "rm", None).await?;
        let mut unpack = as_user(user);
        unpack
            .args(["tar", "--extract"])
            .args(["--no-same-permissions", "--file"])
            .arg(&archive)
            .args(["--directory", project]);
        check(unpack, "tar", None).await
    }
    .await;
    fs::remove_dir_all(&folder)?;
    result
}

pub(crate) fn restrict(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// The client runs as the site's user and signs in as the new database's user,
/// so whatever the dump holds stays inside that database.
async fn load(
    sql: &Path,
    user: &str,
    dbuser: &str,
    database: &str,
    password: &str,
) -> Result<(), ImportError> {
    // The password goes in the environment, never on the command line.
    let mut client = as_user(user);
    client
        .args(["mariadb", "--protocol=socket"])
        .arg(format!("--user={dbuser}"))
        // `--sandbox`: no `\!` or `system` line of a dump runs a command.
        .args(["--sandbox", "--local-infile=0", "--batch", database])
        .env("MYSQL_PWD", password)
        .stdin(Stdio::from(File::open(sql)?));
    check(client, "mariadb", None).await
}

async fn wp(
    site: &Site,
    project: &str,
    args: &[&str],
    input: Option<&str>,
) -> Result<(), ImportError> {
    let mut command = as_user(site.site_user.as_str());
    command
        .arg(format!("/usr/bin/php{}", site.php_version.as_str()))
        .arg(WP_CLI)
        .args(args)
        .arg(format!("--path={project}"));
    check(command, "wp", input).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import(php: &str, memory: u32) -> Import {
        Import {
            domain: "example.com".to_owned(),
            files: Files::Folder(PathBuf::from(".")),
            wordpress: false,
            kind: SourceKind::Php,
            password_to_file: false,
            htaccess: true,
            sql: Vec::new(),
            keep: Vec::new(),
            php: php.to_owned(),
            memory,
        }
    }

    #[test]
    fn only_the_database_lines_of_env_change() {
        let env = "APP_KEY=x\nDB_HOST=127.0.0.1\nDB_DATABASE=old\nDB_PASSWORD=\"o\"";
        assert_eq!(
            with_database(env, ("s1_db", "s1_db", Some("new"))).as_deref(),
            Some("APP_KEY=x\nDB_HOST=localhost\nDB_DATABASE=s1_db\nDB_PASSWORD=new")
        );
        assert_eq!(
            with_database("APP_KEY=x", ("s1_db", "s1_db", Some("new"))),
            None
        );
        let kept = with_database(env, ("s1_db", "s1_db", None)).expect("env");
        assert!(kept.ends_with("DB_PASSWORD=\"o\""));
    }

    #[test]
    fn a_symfony_database_url_is_pointed_at_the_new_database() {
        let env = "A=1\nDATABASE_URL=\"mysql://old:p%40@127.0.0.1:3306/shop?serverVersion=8.0\"";
        assert_eq!(
            with_database(env, ("s1_db", "s1_db", Some("a$b"))).as_deref(),
            Some("A=1\nDATABASE_URL=\"mysql://s1_db:a%24b@localhost/s1_db?serverVersion=8.0\"")
        );
        assert_eq!(
            with_url("mysql://old:p%40@db/shop", ("shop", "bob", None)).as_deref(),
            Some("mysql://bob:p%40@localhost/shop")
        );
        let other = "DATABASE_URL=postgresql://u:p@localhost/x";
        assert_eq!(with_database(other, ("s1_db", "s1_db", Some("new"))), None);
    }

    #[test]
    fn what_the_site_is_made_with_is_checked_like_in_the_panel() {
        let domain = DomainName::parse("example.com").expect("domain");
        assert!(new_site(&import("8.3", 512), SiteKind::Php, domain.clone()).is_ok());
        assert!(new_site(&import("7.0; rm", 512), SiteKind::Php, domain.clone()).is_err());
        assert!(new_site(&import("8.3", 0), SiteKind::Php, domain).is_err());
    }
}
