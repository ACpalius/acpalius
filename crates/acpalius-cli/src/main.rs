//! `acpalius-cli`: emergency and installation tool, run as root on the server.

mod daemon;
mod health;
mod update;

use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use acpalius_core::auth::{AuthError, hash_password};
use acpalius_core::db::{self, DbError, SqlitePool, accounts};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, RebuildReport};
use acpalius_core::statefile::STATE_DB;
use acpalius_core::validation::{Username, ValidationError};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "acpalius-cli", version, about = "ACpalius administration")]
struct Cli {
    /// State database
    #[arg(long, global = true, default_value = STATE_DB)]
    db: PathBuf,
    /// The daemon's socket
    #[arg(long, global = true, default_value = DEFAULT_SOCKET)]
    socket: PathBuf,
    #[command(subcommand)]
    command: Command,
}

const DEFAULT_SOCKET: &str = "/run/acpalius/daemon.sock";
/// Every site is built one after the other.
const REBUILD_WAIT: Duration = Duration::from_secs(30 * 60);
const NOT_CHECKED: &str = "not checked: the daemon does not answer";
const ASK_WAIT: Duration = Duration::from_secs(10);

#[derive(Subcommand)]
enum Command {
    /// Create a panel administrator
    CreateAdmin {
        username: String,
        /// Read the password from standard input instead of asking for it
        #[arg(long)]
        password_stdin: bool,
    },
    /// Turn an administrator's two-factor login off and log them out
    #[command(name = "reset-2fa")]
    Reset2fa { username: String },
    /// Write every server and site file again from state.db
    #[command(name = "rebuild-all")]
    RebuildAll,
    /// Report the daemon, state.db, the services and the disk
    Health,
    /// Bring the server to the newest version and run the installer again
    Update {
        /// Only say whether a newer version exists
        #[arg(long)]
        check: bool,
        /// Reinstall even when this is already the newest version
        #[arg(long)]
        force: bool,
        /// Another branch or tag, for example v1.0.8
        #[arg(long)]
        branch: Option<String>,
    },
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Name(#[from] ValidationError),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Daemon(#[from] daemon::DaemonError),
    #[error(transparent)]
    Update(#[from] update::UpdateError),
    #[error("the daemon answered something else than a rebuild report")]
    NotAReport,
    #[error("{0} of the things to rebuild failed")]
    RebuildFailed(usize),
    #[error("the server is not healthy")]
    Unhealthy,
    #[error("the passwords do not match")]
    Mismatch,
    #[error("user '{0}' already exists")]
    Exists(Username),
    #[error("no such user: {0}")]
    NoSuchUser(Username),
    #[error("{0} does not exist; is acpalius installed?")]
    NoDatabase(PathBuf),
    #[cfg(unix)]
    #[error("system group '{0}' does not exist")]
    MissingGroup(&'static str),
}

/// The real state database needs the ownership the panel expects, whether the
/// daemon or this tool creates it.
#[cfg(unix)]
fn prepare(database: &Path) -> Result<(), CliError> {
    use acpalius_core::statefile::{GROUP, group_id, prepare};

    if database != Path::new(STATE_DB) {
        return Ok(());
    }
    let groups = std::fs::read_to_string("/etc/group")?;
    let gid = group_id(&groups, GROUP).ok_or(CliError::MissingGroup(GROUP))?;
    prepare(database, gid)?;
    Ok(())
}

#[cfg(not(unix))]
fn prepare(_database: &Path) -> Result<(), CliError> {
    Ok(())
}

/// Never taken from the arguments, which other users can see in `ps`.
fn read_password(from_stdin: bool) -> Result<String, CliError> {
    if from_stdin {
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_owned());
    }
    let first = rpassword::prompt_password("Password: ")?;
    if rpassword::prompt_password("Password again: ")? != first {
        return Err(CliError::Mismatch);
    }
    Ok(first)
}

async fn create_admin(
    pool: &SqlitePool,
    username: Username,
    password: &str,
) -> Result<(), CliError> {
    let hash = hash_password(password)?;
    match accounts::create_user(pool, &username, &hash).await {
        Ok(_) => {}
        Err(DbError::Conflict) => return Err(CliError::Exists(username)),
        Err(error) => return Err(error.into()),
    }
    println!("Created administrator '{username}'.");
    println!("Two-factor login is off. Turn it on in the panel under Security.");
    Ok(())
}

async fn reset_2fa(pool: &SqlitePool, username: Username) -> Result<(), CliError> {
    match accounts::reset_totp(pool, &username).await {
        Ok(()) => {}
        Err(DbError::NotFound) => return Err(CliError::NoSuchUser(username)),
        Err(error) => return Err(error.into()),
    }
    println!("Two-factor login of '{username}' is off and its sessions ended.");
    Ok(())
}

fn show_rebuild(report: &RebuildReport) -> String {
    let mut text = String::new();
    match &report.server_error {
        None => text.push_str("server settings: rebuilt\n"),
        Some(why) => text.push_str(&format!("server settings: FAILED: {why}\n")),
    }
    for site in &report.sites {
        match &site.error {
            None => text.push_str(&format!("{} ({}): rebuilt\n", site.domain, site.site_user)),
            Some(why) => text.push_str(&format!(
                "{} ({}): FAILED: {why}\n",
                site.domain, site.site_user
            )),
        }
    }
    text.push_str(&format!(
        "{} active site(s), {} failure(s).\n",
        report.sites.len(),
        report.failures()
    ));
    text
}

async fn rebuild_all(socket: &Path) -> Result<(), CliError> {
    println!("Rebuilding everything from state.db; this can take a few minutes.");
    match daemon::call(socket, DaemonRequest::RebuildAll, REBUILD_WAIT).await? {
        DaemonResponse::Rebuilt { report } => {
            print!("{}", show_rebuild(&report));
            match report.failures() {
                0 => Ok(()),
                failures => Err(CliError::RebuildFailed(failures)),
            }
        }
        DaemonResponse::Error { message, .. } => Err(daemon::DaemonError::Protocol(message).into()),
        _ => Err(CliError::NotAReport),
    }
}

/// Reads everything, then reports; one check that fails does not hide the rest.
async fn health(database: &Path, socket: &Path) -> Vec<health::Check> {
    let ask = |request| async move {
        daemon::call(socket, request, ASK_WAIT)
            .await
            .map_err(|error| error.to_string())
    };
    let version = match ask(DaemonRequest::Ping).await {
        Ok(DaemonResponse::Pong { version }) => Ok(version),
        Ok(_) => Err("the daemon answered something unexpected".to_owned()),
        Err(reason) => Err(reason),
    };
    let reachable = version.is_ok();
    let integrity = match db::open_existing(database).await {
        Ok(pool) => {
            let result = db::integrity_check(&pool)
                .await
                .map_err(|error| error.to_string());
            pool.close().await;
            result
        }
        Err(error) => Err(format!("{} cannot be opened: {error}", database.display())),
    };
    let services = if reachable {
        match ask(DaemonRequest::Services).await {
            Ok(DaemonResponse::Services { services }) => Ok(services),
            Ok(_) => Err("the daemon answered something unexpected".to_owned()),
            Err(reason) => Err(reason),
        }
    } else {
        Err(NOT_CHECKED.to_owned())
    };
    let disk = if reachable {
        match ask(DaemonRequest::SystemInfo).await {
            Ok(DaemonResponse::SystemInfo { info }) => Ok(info),
            Ok(_) => Err("the daemon answered something unexpected".to_owned()),
            Err(reason) => Err(reason),
        }
    } else {
        Err(NOT_CHECKED.to_owned())
    };
    vec![
        health::daemon(version),
        health::database(database, integrity),
        health::services(services),
        health::disk(disk),
    ]
}

#[tokio::main(flavor = "current_thread")]
async fn run(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::CreateAdmin {
            username,
            password_stdin,
        } => {
            let username = Username::parse(&username)?;
            let password = read_password(password_stdin)?;
            prepare(&cli.db)?;
            let pool = db::connect(&cli.db).await?;
            let result = create_admin(&pool, username, &password).await;
            pool.close().await;
            result
        }
        Command::Reset2fa { username } => {
            let username = Username::parse(&username)?;
            if !cli.db.try_exists()? {
                return Err(CliError::NoDatabase(cli.db));
            }
            prepare(&cli.db)?;
            let pool = db::connect(&cli.db).await?;
            let result = reset_2fa(&pool, username).await;
            pool.close().await;
            result
        }
        Command::RebuildAll => rebuild_all(&cli.socket).await,
        Command::Update {
            check,
            force,
            branch,
        } => Ok(update::run(check, force, branch)?),
        Command::Health => {
            let checks = health(&cli.db, &cli.socket).await;
            print!("{}", health::render(&checks));
            if health::healthy(&checks) {
                Ok(())
            } else {
                Err(CliError::Unhealthy)
            }
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
