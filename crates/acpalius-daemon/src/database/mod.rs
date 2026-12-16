//! MariaDB and PostgreSQL: one user per database, limited to it.
//!
//! SQL goes to the client's stdin, so hashes stay out of the process list.
//! Names and verifiers are checked types ([`DbName`], [`DbVerifier`]) whose
//! alphabets cannot close a quoted string.
//!
//! [`DbName`]: acpalius_core::validation::DbName
//! [`DbVerifier`]: acpalius_core::dbauth::DbVerifier

use acpalius_core::db::services::Database;
use acpalius_core::models::DbEngine;

use crate::system::CommandRunner;
use crate::webserver::ApplyError;

/// Root reaches MariaDB through `unix_socket` authentication.
const MARIADB: (&str, &[&str]) = ("mariadb", &["--protocol=socket", "--batch"]);
/// PostgreSQL trusts its own system user on the local socket.
const POSTGRESQL: (&str, &[&str]) = (
    "runuser",
    &[
        "-u",
        "postgres",
        "--",
        "psql",
        "-X",
        "-q",
        "-v",
        "ON_ERROR_STOP=1",
        "-d",
        "postgres",
    ],
);

async fn send<R: CommandRunner>(runner: &R, engine: DbEngine, sql: &str) -> Result<(), ApplyError> {
    let (program, args) = match engine {
        DbEngine::Mariadb => MARIADB,
        DbEngine::Postgresql => POSTGRESQL,
    };
    let output = runner.run_input(program, args, sql).await?;
    if output.success {
        Ok(())
    } else {
        Err(ApplyError::CommandFailed {
            tool: program.to_owned(),
            output: output.stderr.chars().take(2000).collect(),
        })
    }
}

fn apply_sql(database: &Database) -> String {
    let name = database.name.as_str();
    let user = database.user.as_str();
    let secret = database.verifier.as_str();
    match database.engine() {
        DbEngine::Mariadb => {
            // In a grant `_` matches any character unless escaped.
            let pattern = name.replace('_', "\\_");
            format!(
                "CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4;\n\
                 CREATE OR REPLACE USER `{user}`@`localhost` IDENTIFIED BY PASSWORD '{secret}';\n\
                 GRANT ALL PRIVILEGES ON `{pattern}`.* TO `{user}`@`localhost`;\n"
            )
        }
        DbEngine::Postgresql => format!(
            "SELECT 'CREATE ROLE \"{user}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{user}')\\gexec\n\
             ALTER ROLE \"{user}\" WITH LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION \
             PASSWORD '{secret}';\n\
             SELECT 'CREATE DATABASE \"{name}\" OWNER \"{user}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = '{name}')\\gexec\n\
             REVOKE CONNECT, TEMPORARY ON DATABASE \"{name}\" FROM PUBLIC;\n"
        ),
    }
}

fn remove_sql(database: &Database) -> String {
    let manager = manager_user(database.id);
    let name = database.name.as_str();
    let user = database.user.as_str();
    match database.engine() {
        DbEngine::Mariadb => format!(
            "DROP DATABASE IF EXISTS `{name}`;\nDROP USER IF EXISTS `{user}`@`localhost`;\n\
             DROP USER IF EXISTS `{manager}`@`localhost`;\n"
        ),
        DbEngine::Postgresql => format!(
            "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE);\nDROP ROLE IF EXISTS \"{manager}\";\n\
             DROP ROLE IF EXISTS \"{user}\";\n"
        ),
    }
}

/// Creates what is missing and sets the password. Safe to repeat.
pub async fn apply<R: CommandRunner>(runner: &R, database: &Database) -> Result<(), ApplyError> {
    send(runner, database.engine(), &apply_sql(database)).await
}

/// Drops the database and its user. Safe to repeat.
pub async fn remove<R: CommandRunner>(runner: &R, database: &Database) -> Result<(), ApplyError> {
    send(runner, database.engine(), &remove_sql(database)).await
}

/// The administrator account of the database manager. It is not a site's: it
/// can see every database of its engine, so it exists only after the
/// administrator asks, and its password is shown once and never stored.
pub const ADMIN_USER: &str = "acpalius_admin";

fn admin_sql(engine: DbEngine, secret: &str) -> String {
    match engine {
        DbEngine::Mariadb => format!(
            "CREATE OR REPLACE USER `{ADMIN_USER}`@`localhost` IDENTIFIED BY PASSWORD '{secret}';\n\
             GRANT ALL PRIVILEGES ON *.* TO `{ADMIN_USER}`@`localhost` WITH GRANT OPTION;\n"
        ),
        DbEngine::Postgresql => format!(
            "SELECT 'CREATE ROLE \"{ADMIN_USER}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{ADMIN_USER}')\\gexec\n\
             ALTER ROLE \"{ADMIN_USER}\" WITH LOGIN SUPERUSER PASSWORD '{secret}';\n"
        ),
    }
}

/// Makes the account, or gives it a new password. Safe to repeat.
pub async fn set_admin<R: CommandRunner>(
    runner: &R,
    engine: DbEngine,
    verifier: &acpalius_core::dbauth::DbVerifier,
) -> Result<(), ApplyError> {
    send(runner, engine, &admin_sql(engine, verifier.as_str())).await
}

/// The sign-in the database manager uses for one database, so nobody types a
/// password there. It reaches that database and no other, and its password is
/// made new every time the database is opened, so none is kept.
pub fn manager_user(database_id: i64) -> String {
    format!("acpm_{database_id}")
}

fn manager_sql(database: &Database, secret: &str) -> String {
    let name = database.name.as_str();
    let owner = database.user.as_str();
    let user = manager_user(database.id);
    match database.engine() {
        DbEngine::Mariadb => {
            let pattern = name.replace('_', "\\_");
            format!(
                "CREATE OR REPLACE USER `{user}`@`localhost` IDENTIFIED BY PASSWORD '{secret}';\n\
                 GRANT ALL PRIVILEGES ON `{pattern}`.* TO `{user}`@`localhost`;\n"
            )
        }
        // A member of the database's own role that acts as it from the first
        // statement, so what it makes belongs to the application's user.
        DbEngine::Postgresql => format!(
            "SELECT 'CREATE ROLE \"{user}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{user}')\\gexec\n\
             ALTER ROLE \"{user}\" WITH LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION \
             PASSWORD '{secret}';\n\
             GRANT \"{owner}\" TO \"{user}\";\n\
             ALTER ROLE \"{user}\" SET role = '{owner}';\n"
        ),
    }
}

/// Makes the manager's sign-in for `database`, or gives it a new password.
pub async fn set_manager_user<R: CommandRunner>(
    runner: &R,
    database: &Database,
    verifier: &acpalius_core::dbauth::DbVerifier,
) -> Result<(), ApplyError> {
    send(
        runner,
        database.engine(),
        &manager_sql(database, verifier.as_str()),
    )
    .await
}

#[cfg(test)]
mod tests;
