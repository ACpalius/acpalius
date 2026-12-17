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
use acpalius_core::dbauth::new_credential;
use acpalius_core::migrate::SourceKind;
use acpalius_core::models::{
    CageLimits, DatabaseStatus, DbEngine, Framework, NewSite, PhpVersion, RuntimeMode, Site,
    SiteKind, SiteStatus,
};
use acpalius_core::validation::{DbName, DomainName, ValidationError};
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

pub struct Import {
    pub domain: String,
    pub files: Files,
    pub wordpress: bool,
    pub kind: acpalius_core::migrate::SourceKind,
    pub sql: Option<PathBuf>,
    pub php: String,
    pub memory: u32,
    /// Keep the new password out of the output, which is a log when the panel
    /// started the move.
    pub password_to_file: bool,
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

pub async fn run(pool: &SqlitePool, import: Import) -> Result<(), ImportError> {
    match &import.files {
        Files::Folder(path) if !path.is_dir() => {
            return Err(ImportError::NoFiles(path.clone()));
        }
        Files::Archive(path) if !path.is_file() => {
            return Err(ImportError::NoFiles(path.clone()));
        }
        _ => {}
    }
    if let Some(sql) = import.sql.as_deref().filter(|sql| !sql.is_file()) {
        return Err(ImportError::NoDump(sql.to_owned()));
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
    let mut site = new_site(&import, kind, domain)?;
    site.site_user = panel::free_site_user(pool, &site.domain).await?;
    let (id, _) = panel::create_site(pool, &site).await?;
    println!("Building the site {} ...", site.domain.as_str());
    let site = wait_for_site(pool, id).await?;
    let user = site.site_user.as_str().to_owned();
    let home = format!("{SITES_ROOT}/{user}");
    let project = format!("{home}/htdocs/{}", site.domain.as_str());

    println!("Copying the files ...");
    copy_files(&import.files, &user, &project).await?;

    let Some(sql) = import.sql else {
        println!("Done. No database was asked for.");
        return Ok(());
    };
    println!("Loading the database ...");
    let name = DbName::new(id, "db")?;
    let credential = new_credential(DbEngine::Mariadb)
        .map_err(|error| ImportError::Credential(error.to_string()))?;
    services::create_database(pool, id, &name, &name, &credential.verifier).await?;
    wait_for_database(pool, &site, &name).await?;
    load(&sql, &user, name.as_str(), &credential.password).await?;

    if wordpress {
        for key in ["DB_NAME", "DB_USER"] {
            wp(
                &site,
                &project,
                &["config", "set", key, name.as_str()],
                None,
            )
            .await?;
        }
        wp(
            &site,
            &project,
            &["config", "set", "DB_PASSWORD", "--prompt=value"],
            Some(&credential.password),
        )
        .await?;
        wp(
            &site,
            &project,
            &["config", "set", "DB_HOST", "localhost"],
            None,
        )
        .await?;
        acpalius_core::db::wordpress::mark_installed(pool, id).await?;
        println!("Done. WordPress now uses its new database.");
    } else if import.password_to_file {
        let file = format!("{home}/tmp/new-database.txt");
        let text = format!(
            "database={name}\nuser={name}\npassword={password}\nhost=localhost",
            name = name.as_str(),
            password = credential.password
        );
        let mut empty = Command::new("runuser");
        empty.args([
            "-u",
            &user,
            "--",
            "install",
            "-m",
            "600",
            "/dev/null",
            &file,
        ]);
        check(empty, "install", None).await?;
        // `tee` reads the pipe it is handed; it cannot be opened as /dev/stdin.
        let mut save = Command::new("runuser");
        save.args(["-u", &user, "--", "tee", &file])
            .stdout(Stdio::null());
        check(save, "tee", Some(&text)).await?;
        println!("Done. The new database settings are in {file}");
    } else {
        println!("Done. Put these into the application's settings (shown once):");
        println!("  database: {}", name.as_str());
        println!("  user:     {}", name.as_str());
        println!("  password: {}", credential.password);
        println!("  host:     localhost");
    }
    Ok(())
}

async fn wait_for_site(
    pool: &SqlitePool,
    id: acpalius_core::validation::SiteId,
) -> Result<Site, ImportError> {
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
    let mut child = command.spawn()?;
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
        let mut clear = Command::new("runuser");
        clear.args(["-u", user, "--", "rm", "-f"]);
        clear.arg(format!("{project}/index.php"));
        check(clear, "rm", None).await?;
        let mut unpack = Command::new("runuser");
        unpack
            .args(["-u", user, "--", "tar", "--extract"])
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
async fn load(sql: &Path, user: &str, database: &str, password: &str) -> Result<(), ImportError> {
    // The password goes in the environment, never on the command line.
    let mut client = Command::new("runuser");
    client
        .args(["-u", user, "--", "mariadb", "--protocol=socket"])
        .arg(format!("--user={database}"))
        .args(["--local-infile=0", "--batch", database])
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
    let mut command = Command::new("runuser");
    command
        .args(["-u", site.site_user.as_str(), "--"])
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
            sql: None,
            php: php.to_owned(),
            memory,
        }
    }

    #[test]
    fn what_the_site_is_made_with_is_checked_like_in_the_panel() {
        let domain = DomainName::parse("example.com").expect("domain");
        assert!(new_site(&import("8.3", 512), SiteKind::Php, domain.clone()).is_ok());
        assert!(new_site(&import("7.0; rm", 512), SiteKind::Php, domain.clone()).is_err());
        assert!(new_site(&import("8.3", 0), SiteKind::Php, domain).is_err());
    }
}
