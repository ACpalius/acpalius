//! The SQL and the Redis config of the daemon against real servers.
//!
//! Unix only. Ignored by default: it needs throwaway MariaDB and PostgreSQL servers that
//! the current user administers, and a `redis-server` binary. Run with
//! `cargo test -p acpalius-daemon --test engines -- --ignored` and:
//!
//! - `ACP_MARIADB_SOCKET`: MariaDB socket where this user has all privileges
//! - `ACP_PG_HOST`, `ACP_PG_PORT`: PostgreSQL socket directory and port, with a
//!   superuser of this user's name and password logins (scram) on 127.0.0.1
//! - `ACP_MARIADB`, `ACP_PSQL`, `ACP_REDIS_SERVER`, `ACP_REDIS_CLI`: binaries

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use acpalius_core::db::services::Database;
use acpalius_core::dbauth::{DbVerifier, new_credential};
use acpalius_core::models::{
    CageLimits, DatabaseStatus, DbEngine, Framework, PhpVersion, RedisMemory, RuntimeMode, Site,
    SiteStatus,
};
use acpalius_core::validation::{DbName, DomainName, SiteId, SiteUser};
use acpalius_daemon::system::{CommandOutput, CommandRunner};
use acpalius_daemon::{cache, database};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn run(program: &str, args: &[&str], password: Option<&str>, input: &str) -> Output {
    let mut command = Command::new(program);
    command
        .args(args)
        .env_remove("MYSQL_PWD")
        .env_remove("PGPASSWORD")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(password) = password {
        command
            .env("MYSQL_PWD", password)
            .env("PGPASSWORD", password);
    }
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Sends the daemon's commands to the throwaway servers, arguments unchanged
/// apart from the address and the `runuser` prefix.
struct Redirect;

impl CommandRunner for Redirect {
    async fn run(&self, program: &str, _: &[&str]) -> io::Result<CommandOutput> {
        Err(io::Error::other(format!("unexpected command {program}")))
    }

    async fn run_input(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
    ) -> io::Result<CommandOutput> {
        let (binary, mut arguments) = match program {
            "mariadb" => (
                env("ACP_MARIADB"),
                vec![format!("--socket={}", env("ACP_MARIADB_SOCKET"))],
            ),
            "runuser" => {
                assert_eq!(&args[..4], ["-u", "postgres", "--", "psql"]);
                (
                    env("ACP_PSQL"),
                    vec![
                        "-h".to_owned(),
                        env("ACP_PG_HOST"),
                        "-p".to_owned(),
                        env("ACP_PG_PORT"),
                    ],
                )
            }
            other => return Err(io::Error::other(format!("unexpected command {other}"))),
        };
        let skip = if program == "runuser" { 4 } else { 0 };
        arguments.extend(args[skip..].iter().map(|arg| (*arg).to_owned()));
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let output = run(&binary, &arguments, None, input);
        Ok(CommandOutput {
            stdout: String::new(),
            success: output.status.success(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

fn credential(engine: DbEngine, site: i64, suffix: &str) -> (Database, String) {
    let site_id = SiteId::new(site).unwrap();
    let credential = new_credential(engine).unwrap();
    let database = Database {
        id: site,
        site_id,
        name: DbName::new(site_id, suffix).unwrap(),
        user: DbName::new(site_id, suffix).unwrap(),
        verifier: DbVerifier::parse(engine, credential.verifier.as_str()).unwrap(),
        status: DatabaseStatus::Pending,
        created_at: String::new(),
        read_only: false,
        others: Vec::new(),
    };
    (database, credential.password)
}

/// Logs in with a password, as an application would, and runs `sql`.
fn login(engine: DbEngine, user: &str, password: &str, database: &str, sql: &str) -> Output {
    match engine {
        DbEngine::Mariadb => {
            let socket = format!("--socket={}", env("ACP_MARIADB_SOCKET"));
            let user = format!("--user={user}");
            run(
                &env("ACP_MARIADB"),
                &[&socket, &user, "--batch", "--skip-column-names", database],
                Some(password),
                sql,
            )
        }
        DbEngine::Postgresql => {
            let port = env("ACP_PG_PORT");
            run(
                &env("ACP_PSQL"),
                &[
                    "-X",
                    "-q",
                    "-t",
                    "-A",
                    "-v",
                    "ON_ERROR_STOP=1",
                    "-h",
                    "127.0.0.1",
                    "-p",
                    &port,
                    "-U",
                    user,
                    "-d",
                    database,
                ],
                Some(password),
                sql,
            )
        }
    }
}

fn accepted(output: &Output, what: &str) {
    assert!(
        output.status.success(),
        "{what}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn refused(output: &Output, what: &str) {
    assert!(!output.status.success(), "{what}: was accepted");
}

const WRITE: &str = "CREATE TABLE IF NOT EXISTS t (v int); INSERT INTO t VALUES (7); \
                     SELECT v FROM t LIMIT 1;";

async fn exercise(engine: DbEngine) {
    let (one, one_password) = credential(engine, 1, "app");
    let (two, two_password) = credential(engine, 2, "app");
    let (one_name, two_name) = (one.name.as_str(), two.name.as_str());

    database::apply(&Redirect, &one).await.unwrap();
    database::apply(&Redirect, &two).await.unwrap();
    // A rebuild from state.db repeats every apply.
    database::apply(&Redirect, &one).await.unwrap();

    let written = login(engine, one_name, &one_password, one_name, WRITE);
    accepted(&written, "owner writes");
    assert_eq!(String::from_utf8_lossy(&written.stdout).trim(), "7");
    accepted(
        &login(engine, two_name, &two_password, two_name, WRITE),
        "second owner writes",
    );
    refused(
        &login(engine, one_name, "wrong", one_name, "SELECT 1;"),
        "wrong password",
    );
    refused(
        &login(engine, one_name, &one_password, two_name, "SELECT 1;"),
        "another site's database",
    );

    // A new password replaces the old one.
    let (rotated, new_password) = credential(engine, 1, "app");
    database::apply(&Redirect, &rotated).await.unwrap();
    refused(
        &login(engine, one_name, &one_password, one_name, "SELECT 1;"),
        "old password",
    );
    let kept = login(
        engine,
        one_name,
        &new_password,
        one_name,
        "SELECT v FROM t LIMIT 1;",
    );
    accepted(&kept, "new password");
    assert_eq!(String::from_utf8_lossy(&kept.stdout).trim(), "7");

    // Removing twice is fine.
    database::remove(&Redirect, &rotated).await.unwrap();
    database::remove(&Redirect, &rotated).await.unwrap();
    database::remove(&Redirect, &two).await.unwrap();
    refused(
        &login(engine, one_name, &new_password, one_name, "SELECT 1;"),
        "removed user",
    );
}

#[tokio::test]
#[ignore = "needs real database servers"]
async fn mariadb_users_reach_only_their_own_database() {
    exercise(DbEngine::Mariadb).await;

    // `_` in a grant is a wildcard unless escaped: `s3_x` must not cover `s3ax`.
    let (database, password) = credential(DbEngine::Mariadb, 3, "x");
    database::apply(&Redirect, &database).await.unwrap();
    let socket = format!("--socket={}", env("ACP_MARIADB_SOCKET"));
    let admin = |sql: &str| run(&env("ACP_MARIADB"), &[&socket], None, sql);
    accepted(&admin("CREATE DATABASE IF NOT EXISTS s3ax;"), "look-alike");
    refused(
        &login(DbEngine::Mariadb, "s3_x", &password, "s3ax", "SELECT 1;"),
        "look-alike database",
    );
    accepted(&admin("DROP DATABASE s3ax;"), "cleanup");
    database::remove(&Redirect, &database).await.unwrap();
}

#[tokio::test]
#[ignore = "needs real database servers"]
async fn postgresql_users_reach_only_their_own_database() {
    exercise(DbEngine::Postgresql).await;
}

#[test]
#[ignore = "needs redis-server"]
fn redis_accepts_the_config_and_is_private() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("redis.sock");
    let site = Site {
        id: SiteId::new(1).unwrap(),
        site_user: SiteUser::parse("testsite").unwrap(),
        domain: DomainName::parse("app.example.com").unwrap(),
        framework: Framework::Generic,
        kind: acpalius_core::models::SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 100).unwrap(),
        redis_enabled: true,
        varnish_enabled: false,
        cf_zone_id: None,
        status: SiteStatus::Active,
    };
    let config = cache::render_config(&site, RedisMemory::new(32).unwrap(), &Default::default())
        .unwrap()
        .replace(
            &site.id.redis_socket(&site.site_user),
            socket.to_str().unwrap(),
        );
    let config_path = directory.path().join("redis.conf");
    std::fs::write(&config_path, config).unwrap();

    let mut server = Command::new(env("ACP_REDIS_SERVER"))
        .arg(&config_path)
        .current_dir(directory.path())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let cli = |args: &[&str]| {
        let mut all = vec!["-s", socket.to_str().unwrap()];
        all.extend_from_slice(args);
        let output = run(&env("ACP_REDIS_CLI"), &all, None, "");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let ping = cli(&["ping"]);
    let memory = cli(&["info", "memory"]);
    let server_info = cli(&["info", "server"]);
    let config_command = cli(&["config", "set", "maxmemory", "0"]);
    let mode = std::fs::metadata(&socket).map(|meta| meta.permissions().mode() & 0o777);
    server.kill().unwrap();
    server.wait().unwrap();

    assert_eq!(ping.trim(), "PONG");
    assert!(memory.contains("maxmemory:33554432"), "{memory}");
    assert!(memory.contains("maxmemory_policy:volatile-lru"), "{memory}");
    assert!(server_info.contains("tcp_port:0"), "{server_info}");
    assert!(
        config_command.contains("unknown command"),
        "{config_command}"
    );
    assert_eq!(mode.unwrap(), 0o700);
}
