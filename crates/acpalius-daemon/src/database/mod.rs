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
    let secret = database.verifier.as_str();
    match database.engine() {
        DbEngine::Mariadb => {
            // In a grant `_` matches any character unless escaped.
            let pattern = name.replace('_', "\\_");
            format!(
                "CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4;\n\
                 CREATE OR REPLACE USER `{name}`@`localhost` IDENTIFIED BY PASSWORD '{secret}';\n\
                 GRANT ALL PRIVILEGES ON `{pattern}`.* TO `{name}`@`localhost`;\n"
            )
        }
        DbEngine::Postgresql => format!(
            "SELECT 'CREATE ROLE \"{name}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{name}')\\gexec\n\
             ALTER ROLE \"{name}\" WITH LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION \
             PASSWORD '{secret}';\n\
             SELECT 'CREATE DATABASE \"{name}\" OWNER \"{name}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = '{name}')\\gexec\n\
             REVOKE CONNECT, TEMPORARY ON DATABASE \"{name}\" FROM PUBLIC;\n"
        ),
    }
}

fn remove_sql(database: &Database) -> String {
    let name = database.name.as_str();
    match database.engine() {
        DbEngine::Mariadb => format!(
            "DROP DATABASE IF EXISTS `{name}`;\nDROP USER IF EXISTS `{name}`@`localhost`;\n"
        ),
        DbEngine::Postgresql => format!(
            "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE);\nDROP ROLE IF EXISTS \"{name}\";\n"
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

#[cfg(test)]
mod tests;
