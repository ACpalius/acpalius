//! Databases and Redis, as the panel and the API both change them.

use acpalius_core::auth::AuthError;
use acpalius_core::db::{DbError, services};
use acpalius_core::dbauth::credential_for;
use acpalius_core::models::{DbEngine, RedisMemory};
use acpalius_core::validation::{DbName, SiteId};

use crate::state::AppState;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Refused {
    #[error("a value is not allowed")]
    Invalid,
    #[error("the service is not installed")]
    NotInstalled,
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Internal(#[from] AuthError),
}

/// The only time the password exists outside the client.
pub(crate) struct NewPassword {
    pub database_id: i64,
    pub job_id: i64,
    pub engine: DbEngine,
    pub name: DbName,
    pub user: DbName,
    pub password: String,
}

/// Where applications on this server find the engine.
pub(crate) fn address(engine: DbEngine) -> (&'static str, Option<u16>) {
    match engine {
        // `localhost` makes the client use the socket, which the user is for.
        DbEngine::Mariadb => ("localhost", None),
        // Password logins are on TCP; the local socket wants a matching OS user.
        DbEngine::Postgresql => ("127.0.0.1", Some(5432)),
    }
}

pub(crate) async fn add_database(
    state: &AppState,
    site: SiteId,
    engine: &str,
    suffix: &str,
    // Empty: the same as the database name.
    user_suffix: &str,
    chosen: Option<&str>,
) -> Result<NewPassword, Refused> {
    let engine = DbEngine::parse(engine).map_err(|_| Refused::Invalid)?;
    let name = DbName::new(site, suffix).map_err(|_| Refused::Invalid)?;
    let user = if user_suffix.trim().is_empty() {
        name.clone()
    } else {
        DbName::new(site, user_suffix.trim()).map_err(|_| Refused::Invalid)?
    };
    if !state.installed.has(engine) {
        return Err(Refused::NotInstalled);
    }
    let credential = credential_for(engine, chosen)?.ok_or(Refused::Invalid)?;
    let (database_id, job_id) =
        services::create_database(&state.pool, site, &name, &user, &credential.verifier).await?;
    Ok(NewPassword {
        database_id,
        job_id,
        engine,
        name,
        user,
        password: credential.password,
    })
}

/// A further sign-in for a MariaDB database.
pub(crate) async fn add_user(
    state: &AppState,
    site: SiteId,
    database_id: i64,
    suffix: &str,
    chosen: Option<&str>,
    read_only: bool,
) -> Result<NewPassword, Refused> {
    let user = DbName::new(site, suffix).map_err(|_| Refused::Invalid)?;
    let database = find_database(state, site, database_id).await?;
    let engine = database.engine();
    if engine != DbEngine::Mariadb {
        return Err(Refused::Invalid);
    }
    let credential = credential_for(engine, chosen)?.ok_or(Refused::Invalid)?;
    let job_id = services::add_database_user(
        &state.pool,
        site,
        database_id,
        &user,
        &credential.verifier,
        read_only,
    )
    .await?;
    Ok(NewPassword {
        database_id,
        job_id,
        engine,
        name: database.name,
        user,
        password: credential.password,
    })
}

async fn find_database(
    state: &AppState,
    site: SiteId,
    database_id: i64,
) -> Result<services::Database, Refused> {
    Ok(services::list_databases(&state.pool, site)
        .await?
        .into_iter()
        .find(|database| database.id == database_id)
        .ok_or(DbError::NotFound)?)
}

/// Saves one sign-in; `user_id` 0 is the database's own. `password`: `None`
/// keeps it, an empty one makes a new one. What is to be shown once comes back.
pub(crate) async fn edit_user(
    state: &AppState,
    site: SiteId,
    database_id: i64,
    user_id: i64,
    password: Option<&str>,
    read_only: bool,
) -> Result<Option<NewPassword>, Refused> {
    let database = find_database(state, site, database_id).await?;
    let engine = database.engine();
    let user = database
        .accounts()
        .into_iter()
        .find(|(id, ..)| *id == user_id)
        .map(|(_, user, _)| user.clone())
        .ok_or(DbError::NotFound)?;
    // PostgreSQL's user owns its database: there is nothing to narrow.
    let read_only = read_only && engine == DbEngine::Mariadb;
    let credential = match password {
        Some(chosen) => Some(credential_for(engine, Some(chosen))?.ok_or(Refused::Invalid)?),
        None => None,
    };
    let job_id = services::set_database_user(
        &state.pool,
        site,
        database_id,
        user_id,
        credential.as_ref().map(|new| &new.verifier),
        read_only,
    )
    .await?;
    Ok(credential.map(|credential| NewPassword {
        database_id,
        job_id,
        engine,
        name: database.name,
        user,
        password: credential.password,
    }))
}

/// Returns the job id.
pub(crate) async fn set_memcached(
    state: &AppState,
    site: SiteId,
    enabled: bool,
    memory_mb: u32,
) -> Result<i64, Refused> {
    let memory = match enabled {
        false => None,
        true if !state.installed.memcached => return Err(Refused::NotInstalled),
        true => Some(RedisMemory::new(memory_mb).map_err(|_| Refused::Invalid)?),
    };
    Ok(services::set_memcached(&state.pool, site, memory).await?)
}

/// Returns the job id.
pub(crate) async fn set_redis(
    state: &AppState,
    site: SiteId,
    enabled: bool,
    memory_mb: u32,
) -> Result<i64, Refused> {
    let memory = RedisMemory::new(memory_mb).map_err(|_| Refused::Invalid)?;
    // Turning it off must work even after the package was removed.
    if enabled && !state.installed.redis {
        return Err(Refused::NotInstalled);
    }
    Ok(services::set_redis(&state.pool, site, enabled, memory).await?)
}
