//! `acpalius-cli`: emergency and installation tool, run as root on the server.

mod confine;
mod daemon;
mod doctor;
mod health;
mod import;
mod manage;
mod packages;
mod secret;
mod server_import;
mod update;

use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use acpalius_core::auth::{AuthError, hash_password, random_token, token_digest};
use acpalius_core::db::events::{self, Severity};
use acpalius_core::db::{self, DbError, SqlitePool, accounts};
use acpalius_core::integrity;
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
enum ServerImport {
    Fingerprint { host: String, port: u16 },
    Scan { job: PathBuf },
    Run { job: PathBuf },
}

#[derive(Subcommand)]
enum Command {
    /// Used by the panel to move sites in from another server
    #[command(subcommand, hide = true)]
    ServerImport(ServerImport),
    /// Create a panel administrator
    CreateAdmin {
        username: String,
        /// Read the password from standard input instead of asking for it
        #[arg(long)]
        password_stdin: bool,
    },
    /// Print a new one-time token for the first-run page (/setup?token=...)
    #[command(name = "setup-token")]
    SetupToken,
    /// Turn an administrator's two-factor login off and log them out
    #[command(name = "reset-2fa")]
    Reset2fa { username: String },
    /// Set a panel account's password and end its sessions
    #[command(name = "reset-password")]
    ResetPassword {
        username: String,
        /// Read the password from standard input instead of asking for it
        #[arg(long)]
        password_stdin: bool,
    },
    /// Copy the key that stored secrets and backups depend on, or put it back
    #[command(name = "secret-key", subcommand)]
    SecretKey(SecretKey),
    /// Run a program that may write only under the named paths (used by backups)
    #[command(hide = true)]
    Confine {
        #[arg(long)]
        write: Vec<PathBuf>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Watch over the files that decide who has root
    #[command(subcommand)]
    Integrity(Integrity),
    /// Make a site from files and an SQL dump brought from another server
    Import {
        domain: String,
        /// The folder with the site's files (its web root)
        #[arg(long)]
        files: PathBuf,
        /// A MariaDB or MySQL dump of its database
        #[arg(long)]
        sql: Option<PathBuf>,
        #[arg(long, default_value = "8.3")]
        php: String,
        /// Memory limit in MB
        #[arg(long, default_value_t = 512)]
        memory: u32,
    },
    /// Write every server and site file again from state.db
    #[command(name = "rebuild-all")]
    RebuildAll,
    /// Report the daemon, state.db, the services and the disk
    Health,
    /// Look for known breakages; writes nothing
    Doctor,
    /// Fix what doctor finds; without a flag it only reports
    Repair {
        /// The fixes that cannot lose anything
        #[arg(long)]
        auto: bool,
        /// Also write every generated file again; hand edits are lost
        #[arg(long, requires = "yes")]
        all: bool,
        #[arg(long)]
        yes: bool,
    },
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
    /// Remove ACpalius, with every site and database unless --keep-data
    Uninstall {
        /// Remove only the panel; sites, databases and packages stay
        #[arg(long)]
        keep_data: bool,
        /// The server's name, to run without the question
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Install an optional component: postgresql or varnish
    InstallComponent { component: String },
    /// Upgrade the system packages of one component and restart its services
    UpgradePackages {
        /// php, openresty, mariadb, postgresql, redis, varnish, crowdsec, ftp, ssh or openssl
        component: String,
    },
    /// Restart sites' PHP that still runs a program an upgrade replaced
    RestartStale,
    /// The panel.s accounts
    #[command(subcommand)]
    Users(manage::Users),
    /// The sites: list, delete, certificates
    #[command(subcommand)]
    Sites(manage::Sites),
}

#[derive(Subcommand)]
enum Integrity {
    /// Say which watched files changed
    Check,
    /// Take the files as they are now as the right ones
    Accept,
}

#[derive(Subcommand)]
enum SecretKey {
    /// Print the key; keep it somewhere safe, away from this server
    Export,
    /// Read a key from standard input and install it
    Import {
        /// Replace a different key, keeping it as secret.key.old
        #[arg(long)]
        replace: bool,
    },
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Key(#[from] secret::KeyError),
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
    #[error(transparent)]
    Import(#[from] import::ImportError),
    #[error(transparent)]
    Packages(#[from] packages::PackagesError),
    #[error(transparent)]
    Manage(#[from] manage::ManageError),
    #[error("the daemon answered something else than a rebuild report")]
    NotAReport,
    #[error("ACpalius was not removed")]
    Uninstall,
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
    #[error("an account exists already; the first-run page stays closed")]
    AccountExists,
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

async fn setup_token(pool: &SqlitePool) -> Result<(), CliError> {
    if accounts::has_users(pool).await? {
        return Err(CliError::AccountExists);
    }
    let token = random_token()?;
    accounts::set_setup_token_expiring(pool, &token_digest(&token)).await?;
    println!("{token}");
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

async fn reset_password(
    pool: &SqlitePool,
    username: Username,
    password: &str,
) -> Result<(), CliError> {
    let hash = hash_password(password)?;
    let Some(user) = accounts::find_user(pool, username.as_str()).await? else {
        return Err(CliError::NoSuchUser(username));
    };
    // No session's token hash is empty, so every one ends.
    accounts::set_password(pool, user.id, &hash, "").await?;
    println!("Password of '{username}' changed and its sessions ended.");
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
        health::modules(
            std::fs::read_to_string("/proc/modules").map_err(|error| error.to_string()),
        ),
    ]
}

async fn doctor_report(database: &Path, socket: &Path) -> Vec<health::Check> {
    let mut checks = health(database, socket).await;
    let daemon = match daemon::call(socket, DaemonRequest::Ping, ASK_WAIT).await {
        Ok(DaemonResponse::Pong { version }) => Ok(version),
        _ => Err("the daemon does not answer"),
    };
    checks.push(doctor::versions(
        daemon.as_deref().map_err(|reason| *reason),
        env!("CARGO_PKG_VERSION"),
    ));
    let sites = match db::open_existing(database).await {
        Ok(pool) => {
            let sites = db::panel::list_sites(&pool)
                .await
                .map_err(|error| error.to_string());
            pool.close().await;
            sites
        }
        Err(error) => Err(error.to_string()),
    };
    checks.extend(doctor::checks(database, sites));
    checks
}

fn said(what: &str, done: bool) {
    println!("{}: {what}", if done { "done" } else { "FAILED" });
}

/// The fixes that only put back what is expected; nothing is overwritten.
fn repair_safely(database: &Path) -> Result<(), CliError> {
    prepare(database)?;
    said("state.db permissions", true);
    if doctor::mode_of(Path::new(doctor::SECRET)).is_some_and(|(mode, _)| mode != 0o600) {
        said(
            "secret.key permissions",
            doctor::succeeds("chmod", &["600", doctor::SECRET]),
        );
    }
    if doctor::needs_reload() {
        said(
            "systemctl daemon-reload",
            doctor::succeeds("systemctl", &["daemon-reload"]),
        );
    }
    let socket_gone = !Path::new(doctor::SOCKET_DIR).is_dir();
    for unit in doctor::ESSENTIAL {
        let down = !doctor::succeeds("systemctl", &["is-active", "--quiet", unit]);
        if down || (socket_gone && unit == "acpalius-daemon") {
            said(
                &format!("restart {unit}"),
                doctor::succeeds("systemctl", &["restart", unit]),
            );
        }
    }
    Ok(())
}

/// Puts an event in the panel's bell; without a database there is no panel.
async fn tell(database: &Path, severity: Severity, message: &str) {
    let Ok(pool) = db::open_existing(database).await else {
        return;
    };
    if let Err(error) = events::record(&pool, severity, "updates", message, true).await {
        eprintln!("the panel was not told: {error}");
    }
}

/// The script travels inside the program, so what is removed is what this
/// version installed, also with the source folder gone.
fn uninstall(keep_data: bool, confirm: Option<&str>) -> Result<(), CliError> {
    let mut command = std::process::Command::new("bash");
    command.args([
        "-c",
        include_str!("../../../scripts/uninstall.sh"),
        "uninstall",
    ]);
    if keep_data {
        command.arg("--keep-data");
    }
    if let Some(name) = confirm {
        command.args(["--confirm", name]);
    }
    if command.status()?.success() {
        Ok(())
    } else {
        Err(CliError::Uninstall)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn run(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Uninstall { keep_data, confirm } => uninstall(keep_data, confirm.as_deref()),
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
        Command::SetupToken => {
            prepare(&cli.db)?;
            let pool = db::connect(&cli.db).await?;
            let result = setup_token(&pool).await;
            pool.close().await;
            result
        }
        Command::Import {
            domain,
            files,
            sql,
            php,
            memory,
        } => {
            if !cli.db.try_exists()? {
                return Err(CliError::NoDatabase(cli.db));
            }
            prepare(&cli.db)?;
            let pool = db::connect(&cli.db).await?;
            let wordpress = files.join("wp-config.php").is_file();
            let what = import::Import {
                domain,
                wordpress,
                kind: acpalius_core::migrate::SourceKind::Php,
                password_to_file: false,
                files: import::Files::Folder(files),
                sql: sql.into_iter().collect(),
                keep: Vec::new(),
                php,
                memory,
                htaccess: true,
            };
            let result = import::run(&pool, what, None, &|_, _| {}).await.map(drop);
            pool.close().await;
            Ok(result?)
        }
        Command::ServerImport(ServerImport::Fingerprint { host, port }) => {
            Ok(server_import::fingerprint(&host, port).await?)
        }
        Command::ServerImport(ServerImport::Scan { job }) => Ok(server_import::scan(&job).await?),
        Command::ServerImport(ServerImport::Run { job }) => {
            prepare(&cli.db)?;
            let pool = db::connect(&cli.db).await?;
            let result = server_import::run(&pool, &job).await;
            pool.close().await;
            Ok(result?)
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
        Command::ResetPassword {
            username,
            password_stdin,
        } => {
            let username = Username::parse(&username)?;
            if !cli.db.try_exists()? {
                return Err(CliError::NoDatabase(cli.db));
            }
            let password = read_password(password_stdin)?;
            prepare(&cli.db)?;
            let pool = db::connect(&cli.db).await?;
            let result = reset_password(&pool, username, &password).await;
            pool.close().await;
            result
        }
        Command::RebuildAll => rebuild_all(&cli.socket).await,
        Command::Confine { write, command } => Err(confine::run(&write, &command).into()),
        Command::Integrity(Integrity::Accept) => {
            let watched = integrity::accept(Path::new("/"))?;
            println!("{watched} files accepted.");
            Ok(())
        }
        Command::Integrity(Integrity::Check) => {
            match integrity::changed(Path::new("/")) {
                None => println!("Nothing accepted yet: run acpalius-cli integrity accept."),
                Some(changed) if changed.is_empty() => println!("Nothing changed."),
                Some(changed) => println!("Changed:\n{}", changed.join("\n")),
            }
            Ok(())
        }
        Command::SecretKey(SecretKey::Export) => {
            println!("{}", secret::export(Path::new(doctor::SECRET))?);
            eprintln!("Store it away from this server. Whoever has it can read your backups.");
            Ok(())
        }
        Command::SecretKey(SecretKey::Import { replace }) => {
            let mut line = String::new();
            io::stdin().lock().read_line(&mut line)?;
            secret::import(Path::new(doctor::SECRET), &line, replace)?;
            println!("The key is in place.");
            Ok(())
        }
        Command::Update {
            check,
            force,
            branch,
        } => {
            let done = update::run(check, force, branch);
            if done.is_err() && !check {
                let message = "the panel update failed; see Tools → Updates";
                tell(&cli.db, Severity::Warning, message).await;
            }
            Ok(done?)
        }
        Command::UpgradePackages { component } => {
            let done = packages::upgrade(&component);
            let (severity, message) = match done {
                Ok(()) => (Severity::Info, format!("packages updated: {component}")),
                Err(_) => (
                    Severity::Warning,
                    format!("updating {component} failed; see Tools → Updates"),
                ),
            };
            tell(&cli.db, severity, &message).await;
            Ok(done?)
        }
        Command::InstallComponent { component } => {
            let done = packages::install(&component);
            let (severity, message) = match done {
                Ok(()) => (Severity::Info, format!("installed: {component}")),
                Err(_) => (
                    Severity::Warning,
                    format!("could not be installed: {component}"),
                ),
            };
            tell(&cli.db, severity, &message).await;
            Ok(done?)
        }
        Command::RestartStale => Ok(packages::restart_stale()?),
        Command::Users(command) => {
            let pool = db::open_existing(&cli.db).await?;
            let result = manage::users(&pool, command).await;
            pool.close().await;
            Ok(result?)
        }
        Command::Sites(command) => {
            let pool = db::open_existing(&cli.db).await?;
            let result = manage::sites(&pool, &cli.socket, command).await;
            pool.close().await;
            Ok(result?)
        }
        Command::Doctor => {
            let checks = doctor_report(&cli.db, &cli.socket).await;
            print!("{}", health::render(&checks));
            if health::healthy(&checks) {
                Ok(())
            } else {
                Err(CliError::Unhealthy)
            }
        }
        Command::Repair { auto, all, yes: _ } => {
            if auto || all {
                repair_safely(&cli.db)?;
            }
            if all {
                rebuild_all(&cli.socket).await?;
            }
            let checks = doctor_report(&cli.db, &cli.socket).await;
            print!("{}", health::render(&checks));
            if health::healthy(&checks) {
                Ok(())
            } else {
                Err(CliError::Unhealthy)
            }
        }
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
