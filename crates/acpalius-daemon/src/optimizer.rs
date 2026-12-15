//! Writes the database settings of a performance profile: test, swap in,
//! restart, and put the old file back if the engine does not come up.

use std::fs;
use std::path::PathBuf;

use acpalius_core::models::{DbEngine, Profile};
use acpalius_core::profile::{DbTuning, Hardware, tune};
use acpalius_core::service_settings::{MariadbSettings, PostgresqlSettings};
use acpalius_core::tweaks::{Place, Service};
use askama::Template;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::metrics::system;
use crate::services;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, check};

#[derive(Template)]
#[template(path = "db/mariadb.cnf", escape = "none")]
struct MariadbTemplate<'a> {
    profile: &'a str,
    tuning: DbTuning,
    settings: &'a MariadbSettings,
    tweak_lines: Vec<String>,
}

#[derive(Template)]
#[template(path = "db/postgresql.conf", escape = "none")]
struct PostgresqlTemplate<'a> {
    profile: &'a str,
    tuning: DbTuning,
    settings: &'a PostgresqlSettings,
    tweak_lines: Vec<String>,
}

/// What the profile computed, with the numbers the administrator set on top.
fn with_overrides(tuning: DbTuning, settings: &MariadbSettings) -> DbTuning {
    DbTuning {
        max_connections: settings.max_connections().unwrap_or(tuning.max_connections),
        innodb_buffer_pool_mb: settings
            .innodb_buffer_pool_mb()
            .map_or(tuning.innodb_buffer_pool_mb, u64::from),
        ..tuning
    }
}

/// The administrator's settings of both engines.
#[derive(Debug, Clone, Default)]
pub struct EngineSettings {
    pub mariadb: MariadbSettings,
    pub postgresql: PostgresqlSettings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Engines {
    All,
    Mariadb,
    Postgresql,
}

fn with_postgresql_overrides(tuning: DbTuning, settings: &PostgresqlSettings) -> DbTuning {
    DbTuning {
        max_connections: settings.max_connections().unwrap_or(tuning.max_connections),
        shared_buffers_mb: settings
            .shared_buffers_mb()
            .map_or(tuning.shared_buffers_mb, u64::from),
        work_mem_mb: settings.work_mem_mb().map_or(tuning.work_mem_mb, u64::from),
        ..tuning
    }
}

pub fn render(
    profile: Profile,
    engine: DbEngine,
    tuning: DbTuning,
    settings: &EngineSettings,
) -> Result<String, ApplyError> {
    let profile = profile.as_str();
    Ok(match engine {
        DbEngine::Mariadb => MariadbTemplate {
            profile,
            tuning: with_overrides(tuning, &settings.mariadb),
            settings: &settings.mariadb,
            tweak_lines: settings
                .mariadb
                .tweaks()
                .lines(Service::Mariadb, Place::Anywhere),
        }
        .render()?,
        DbEngine::Postgresql => PostgresqlTemplate {
            profile,
            tuning: with_postgresql_overrides(tuning, &settings.postgresql),
            settings: &settings.postgresql,
            tweak_lines: settings
                .postgresql
                .tweaks()
                .lines(Service::Postgresql, Place::Anywhere),
        }
        .render()?,
    })
}

fn staged(target: PathBuf, text: &str) -> Result<StagedFile, ApplyError> {
    // Not `*.cnf` or `*.conf`, so no engine reads it before the test.
    let mut name = target.clone().into_os_string();
    name.push(".tmp");
    Ok(StagedFile::write(target, name.into(), text)?)
}

/// Commits and restarts; a unit that does not come back gets the old file.
async fn activate<R: CommandRunner>(
    runner: &R,
    file: StagedFile,
    unit: &str,
) -> Result<(), ApplyError> {
    let committed = file.commit()?;
    let Err(error) = check(runner, "systemctl", &["restart", unit]).await else {
        committed.discard()?;
        return Ok(());
    };
    committed.rollback()?;
    check(runner, "systemctl", &["restart", unit]).await?;
    Err(error)
}

/// Applies `profile` to every installed engine.
pub async fn apply<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    profile: Profile,
    settings: &EngineSettings,
) -> Result<(), ApplyError> {
    apply_engines(runner, layout, profile, settings, Engines::All).await
}

/// Writes MariaDB's file alone: the profile with the administrator's settings.
pub async fn apply_mariadb<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    profile: Profile,
    settings: &MariadbSettings,
) -> Result<(), ApplyError> {
    let settings = EngineSettings {
        mariadb: settings.clone(),
        ..EngineSettings::default()
    };
    apply_engines(runner, layout, profile, &settings, Engines::Mariadb).await
}

/// Writes the drop-in of every PostgreSQL cluster alone.
pub async fn apply_postgresql<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    profile: Profile,
    settings: &PostgresqlSettings,
) -> Result<(), ApplyError> {
    let settings = EngineSettings {
        postgresql: settings.clone(),
        ..EngineSettings::default()
    };
    apply_engines(runner, layout, profile, &settings, Engines::Postgresql).await
}

async fn apply_engines<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    profile: Profile,
    settings: &EngineSettings,
    engines: Engines,
) -> Result<(), ApplyError> {
    let info = system::info(&layout.root);
    if info.ram_mb == 0 {
        return Err(ApplyError::Unsupported("tuning a server of unknown size"));
    }
    let hardware = Hardware {
        ram_mb: info.ram_mb,
        ssd: info.ssd,
    };
    let mariadb = !services::engine_units(layout, DbEngine::Mariadb).is_empty();
    let versions = services::postgresql_versions(layout);
    let tuning = tune(profile, hardware, mariadb && !versions.is_empty());

    if mariadb && engines != Engines::Postgresql {
        let text = render(profile, DbEngine::Mariadb, tuning, settings)?;
        if let Some(parent) = layout.mariadb_conf.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = staged(layout.mariadb_conf.clone(), &text)?;
        // Reads only this file: an unknown setting or bad value fails here.
        let defaults = format!("--defaults-file={}", file.path().display());
        check(runner, "mariadbd", &[&defaults, "--help", "--verbose"]).await?;
        activate(runner, file, "mariadb").await?;
    }
    for version in versions.into_iter().filter(|_| engines != Engines::Mariadb) {
        let text = render(profile, DbEngine::Postgresql, tuning, settings)?;
        let etc = layout.postgresql_etc.join(format!("{version}/main"));
        let drop_ins = etc.join("conf.d");
        fs::create_dir_all(&drop_ins)?;
        let file = staged(drop_ins.join("99-acpalius.conf"), &text)?;
        // The server parses the file alone against its data directory.
        let server = format!("/usr/lib/postgresql/{version}/bin/postgres");
        let config = format!("--config-file={}", file.path().display());
        let data = format!("/var/lib/postgresql/{version}/main");
        check(
            runner,
            "runuser",
            &[
                "-u",
                "postgres",
                "--",
                &server,
                &config,
                "-D",
                &data,
                "-C",
                "shared_buffers",
            ],
        )
        .await?;
        activate(runner, file, &format!("postgresql@{version}-main")).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
