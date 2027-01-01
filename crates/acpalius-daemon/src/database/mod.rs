//! MariaDB and PostgreSQL: one user per database, limited to it.
//!
//! SQL goes to the client's stdin, so hashes stay out of the process list.
//! Names and verifiers are checked types ([`DbName`], [`DbVerifier`]) whose
//! alphabets cannot close a quoted string.
//!
//! [`DbName`]: acpalius_core::validation::DbName
//! [`DbVerifier`]: acpalius_core::dbauth::DbVerifier

use acpalius_core::db::services::Database;
use acpalius_core::isolation::Isolation;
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

/// The further MariaDB sign-ins: made, changed or dropped.
fn others_sql(database: &Database, pattern: &str) -> String {
    database
        .others
        .iter()
        .map(|one| {
            let user = one.user.as_str();
            if one.deleting {
                return format!("DROP USER IF EXISTS `{user}`@`localhost`;\n");
            }
            format!(
                "CREATE OR REPLACE USER `{user}`@`localhost` IDENTIFIED BY PASSWORD '{secret}';\n\
                 GRANT {what} ON `{pattern}`.* TO `{user}`@`localhost`;\n",
                secret = one.verifier.as_str(),
                what = privileges(one.read_only)
            )
        })
        .collect()
}

fn privileges(read_only: bool) -> &'static str {
    if read_only {
        "SELECT, SHOW VIEW"
    } else {
        "ALL PRIVILEGES"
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
                 GRANT {what} ON `{pattern}`.* TO `{user}`@`localhost`;\n\
                 {others}DROP USER IF EXISTS `{manager}`@`localhost`;\n",
                what = privileges(database.read_only),
                others = others_sql(database, &pattern),
                manager = manager_user(database.id)
            )
        }
        // The manager's sign-in goes with every change of the password: it is
        // made anew when the database is opened again.
        DbEngine::Postgresql => format!(
            "SELECT 'CREATE ROLE \"{user}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{user}')\\gexec\n\
             ALTER ROLE \"{user}\" WITH LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION \
             PASSWORD '{secret}';\n\
             SELECT 'CREATE DATABASE \"{name}\" OWNER \"{user}\" TEMPLATE template0' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = '{name}')\\gexec\n\
             REVOKE CONNECT, TEMPORARY ON DATABASE \"{name}\" FROM PUBLIC;\n\
             REVOKE CONNECT, TEMPORARY ON DATABASE template1 FROM PUBLIC;\n\
             REVOKE CONNECT, TEMPORARY ON DATABASE postgres FROM PUBLIC;\n\
             DROP ROLE IF EXISTS \"{manager}\";\n",
            manager = manager_user(database.id)
        ),
    }
}

fn remove_sql(database: &Database) -> String {
    let manager = manager_user(database.id);
    let name = database.name.as_str();
    let user = database.user.as_str();
    match database.engine() {
        DbEngine::Mariadb => {
            let others: String = database
                .others
                .iter()
                .map(|one| format!("DROP USER IF EXISTS `{}`@`localhost`;\n", one.user.as_str()))
                .collect();
            format!(
                "DROP DATABASE IF EXISTS `{name}`;\nDROP USER IF EXISTS `{user}`@`localhost`;\n\
                 {others}DROP USER IF EXISTS `{manager}`@`localhost`;\n"
            )
        }
        DbEngine::Postgresql => {
            // What the role left in the shared databases would keep it alive.
            let owned = format!(
                "SELECT 'DROP OWNED BY \"{user}\"' \
                 WHERE EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{user}')\\gexec\n"
            );
            let loader = loader_user(database.id);
            format!(
                "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE);\n\
                 DROP ROLE IF EXISTS \"{manager}\";\nDROP ROLE IF EXISTS \"{loader}\";\n\
                 \\connect template1\n{owned}\\connect postgres\n{owned}\
                 DROP ROLE IF EXISTS \"{user}\";\n"
            )
        }
    }
}

/// The ceilings of a site's database user, as the engine writes them. MariaDB
/// counts connections and queries; PostgreSQL counts connections. `0` is no
/// ceiling for either. Every number is a checked integer, so nothing but digits
/// is ever added to the SQL.
fn limits_sql(database: &Database, isolation: Isolation) -> String {
    let user = database.user.as_str();
    match database.engine() {
        DbEngine::Mariadb => std::iter::once(user)
            .chain(
                database
                    .others
                    .iter()
                    .filter(|one| !one.deleting)
                    .map(|one| one.user.as_str()),
            )
            .map(|user| {
                format!(
                    "ALTER USER `{user}`@`localhost` WITH MAX_USER_CONNECTIONS {} MAX_QUERIES_PER_HOUR {};\n",
                    isolation.db_connections(),
                    isolation.db_queries_per_hour()
                )
            })
            .collect(),
        DbEngine::Postgresql => {
            let connections = match isolation.db_connections() {
                0 => "-1".to_owned(),
                limit => limit.to_string(),
            };
            format!("ALTER ROLE \"{user}\" CONNECTION LIMIT {connections};\n")
        }
    }
}

/// Creates what is missing and sets the password. Safe to repeat.
pub async fn apply<R: CommandRunner>(runner: &R, database: &Database) -> Result<(), ApplyError> {
    send(runner, database.engine(), &apply_sql(database)).await
}

/// As [`apply`], and the user gets the ceilings of its site in the same
/// statement batch: a user made new has none until it is told.
pub async fn apply_limited<R: CommandRunner>(
    runner: &R,
    database: &Database,
    isolation: Isolation,
) -> Result<(), ApplyError> {
    let sql = format!("{}{}", apply_sql(database), limits_sql(database, isolation));
    send(runner, database.engine(), &sql).await
}

/// Gives an existing user the ceilings of its site, or takes them away.
pub async fn set_limits<R: CommandRunner>(
    runner: &R,
    database: &Database,
    isolation: Isolation,
) -> Result<(), ApplyError> {
    send(runner, database.engine(), &limits_sql(database, isolation)).await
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

/// Takes the account's login away. The PostgreSQL role stays, without one: it
/// may own what the administrator made.
pub async fn lock_admin<R: CommandRunner>(runner: &R, engine: DbEngine) -> Result<(), ApplyError> {
    let sql = match engine {
        DbEngine::Mariadb => format!("DROP USER IF EXISTS `{ADMIN_USER}`@`localhost`;\n"),
        DbEngine::Postgresql => format!(
            "SELECT 'ALTER ROLE \"{ADMIN_USER}\" WITH NOLOGIN NOSUPERUSER PASSWORD NULL' \
             WHERE EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{ADMIN_USER}')\\gexec\n"
        ),
    };
    send(runner, engine, &sql).await
}

/// The sign-in the database manager uses for one database, so nobody types a
/// password there. It reaches that database and no other, and its password is
/// made new every time the database is opened, so none is kept.
pub fn manager_user(database_id: i64) -> String {
    format!("acpm_{database_id}")
}

/// Most connections of one sign-in of the database manager.
const MANAGER_CONNECTIONS: u32 = 10;

/// The sign-in a dump is replayed with. See [`set_loader`].
pub fn loader_user(database_id: i64) -> String {
    format!("acpl_{database_id}")
}

fn manager_sql(database: &Database, user: &str, secret: &str) -> String {
    let name = database.name.as_str();
    let owner = database.user.as_str();
    match database.engine() {
        DbEngine::Mariadb => {
            let pattern = name.replace('_', "\\_");
            format!(
                "CREATE OR REPLACE USER `{user}`@`localhost` IDENTIFIED BY PASSWORD '{secret}' \
                 WITH MAX_USER_CONNECTIONS {MANAGER_CONNECTIONS};\n\
                 GRANT ALL PRIVILEGES ON `{pattern}`.* TO `{user}`@`localhost`;\n"
            )
        }
        // A member of the database's own role that acts as it from the first
        // statement, so what it makes belongs to the application's user.
        DbEngine::Postgresql => format!(
            "SELECT 'CREATE ROLE \"{user}\"' \
             WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{user}')\\gexec\n\
             ALTER ROLE \"{user}\" WITH LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION \
             CONNECTION LIMIT {MANAGER_CONNECTIONS} PASSWORD '{secret}';\n\
             GRANT \"{owner}\" TO \"{user}\";\n\
             GRANT CONNECT, TEMPORARY ON DATABASE \"{name}\" TO \"{user}\";\n\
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
        &manager_sql(database, &manager_user(database.id), verifier.as_str()),
    )
    .await
}

/// Makes a sign-in that is no superuser and reaches `database` only, to replay
/// a dump with. What a dump holds is the site's own code: in a superuser's
/// session it could take the whole server, whatever role that session set.
pub async fn set_loader<R: CommandRunner>(
    runner: &R,
    database: &Database,
    verifier: &acpalius_core::dbauth::DbVerifier,
) -> Result<(), ApplyError> {
    send(
        runner,
        database.engine(),
        &manager_sql(database, &loader_user(database.id), verifier.as_str()),
    )
    .await
}

/// Takes the sign-in of [`set_loader`] away again.
pub async fn drop_loader<R: CommandRunner>(
    runner: &R,
    database: &Database,
) -> Result<(), ApplyError> {
    let sql = format!("DROP ROLE IF EXISTS \"{}\";\n", loader_user(database.id));
    send(runner, database.engine(), &sql).await
}

/// Takes the database manager's sign-in of `database` away.
pub async fn drop_manager_user<R: CommandRunner>(
    runner: &R,
    database: &Database,
) -> Result<(), ApplyError> {
    let user = manager_user(database.id);
    let sql = match database.engine() {
        DbEngine::Mariadb => format!("DROP USER IF EXISTS `{user}`@`localhost`;\n"),
        DbEngine::Postgresql => format!("DROP ROLE IF EXISTS \"{user}\";\n"),
    };
    send(runner, database.engine(), &sql).await
}

/// Replays the dump `file` into the PostgreSQL `database`, as the Linux user
/// `run_as` and signed in as a role that is no superuser.
pub async fn replay<R: CommandRunner>(
    runner: &R,
    database: &Database,
    run_as: &str,
    file: &str,
    timeout: std::time::Duration,
) -> Result<(), ApplyError> {
    let credential = acpalius_core::dbauth::new_credential(DbEngine::Postgresql).map_err(|_| {
        ApplyError::CommandFailed {
            tool: "psql".to_owned(),
            output: "no password could be made".to_owned(),
        }
    })?;
    set_loader(runner, database, &credential.verifier).await?;
    let user = loader_user(database.id);
    let loaded = runner
        .run_with(
            "runuser",
            &[
                "-u",
                run_as,
                "--",
                "psql",
                "-X",
                "-q",
                "-v",
                "ON_ERROR_STOP=1",
                // Whole or not at all.
                "--single-transaction",
                "-h",
                "127.0.0.1",
                "-U",
                &user,
                "-d",
                database.name.as_str(),
                "-f",
                file,
            ],
            &[("PGPASSWORD", &credential.password)],
            timeout,
        )
        .await;
    drop_loader(runner, database).await?;
    let output = loaded?;
    if output.success {
        Ok(())
    } else {
        Err(ApplyError::CommandFailed {
            tool: "psql".to_owned(),
            output: output.stderr.chars().take(2000).collect(),
        })
    }
}

#[cfg(test)]
mod tests;
