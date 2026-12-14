//! `acpalius-cli`: emergency and installation tool, run as root on the server.

use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use acpalius_core::auth::{AuthError, hash_password, new_totp_secret, totp_url};
use acpalius_core::db::{self, DbError, SqlitePool, accounts};
use acpalius_core::statefile::STATE_DB;
use acpalius_core::validation::{Username, ValidationError};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "acpalius-cli", version, about = "ACpalius administration")]
struct Cli {
    /// State database
    #[arg(long, global = true, default_value = STATE_DB)]
    db: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a panel administrator with two-factor login
    CreateAdmin {
        username: String,
        /// Read the password from standard input instead of asking for it
        #[arg(long)]
        password_stdin: bool,
    },
    /// Give an administrator a new authenticator secret and log them out
    #[command(name = "reset-2fa")]
    Reset2fa { username: String },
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

fn print_enrolment(username: &Username, secret: &str) -> Result<(), CliError> {
    let url = totp_url(secret, username.as_str())?;
    println!("Add this account to an authenticator app now; it is not shown again.");
    println!("  Secret: {secret}");
    println!("  URL:    {url}");
    Ok(())
}

async fn create_admin(
    pool: &SqlitePool,
    username: Username,
    password: &str,
) -> Result<(), CliError> {
    let hash = hash_password(password)?;
    let secret = new_totp_secret()?;
    match accounts::create_user(pool, &username, &hash, &secret).await {
        Ok(_) => {}
        Err(DbError::Conflict) => return Err(CliError::Exists(username)),
        Err(error) => return Err(error.into()),
    }
    println!("Created administrator '{username}'.");
    print_enrolment(&username, &secret)
}

async fn reset_2fa(pool: &SqlitePool, username: Username) -> Result<(), CliError> {
    let secret = new_totp_secret()?;
    match accounts::reset_totp(pool, &username, &secret).await {
        Ok(()) => {}
        Err(DbError::NotFound) => return Err(CliError::NoSuchUser(username)),
        Err(error) => return Err(error.into()),
    }
    println!("Two-factor login of '{username}' was reset and its sessions ended.");
    print_enrolment(&username, &secret)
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
