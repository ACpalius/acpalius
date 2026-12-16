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

pub(crate) async fn reset_password(
    state: &AppState,
    site: SiteId,
    database_id: i64,
    chosen: Option<&str>,
) -> Result<NewPassword, Refused> {
    let database = services::list_databases(&state.pool, site)
        .await?
        .into_iter()
        .find(|database| database.id == database_id)
        .ok_or(DbError::NotFound)?;
    let engine = database.engine();
    let credential = credential_for(engine, chosen)?.ok_or(Refused::Invalid)?;
    let job_id =
        services::set_database_verifier(&state.pool, site, database_id, &credential.verifier)
            .await?;
    Ok(NewPassword {
        database_id,
        job_id,
        engine,
        name: database.name,
        user: database.user,
        password: credential.password,
    })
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
