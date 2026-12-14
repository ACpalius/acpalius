//! Writes the database settings of a performance profile: test, swap in,
//! restart, and put the old file back if the engine does not come up.

use std::fs;
use std::path::PathBuf;

use acpalius_core::models::{DbEngine, Profile};
use acpalius_core::profile::{DbTuning, Hardware, tune};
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
}

#[derive(Template)]
#[template(path = "db/postgresql.conf", escape = "none")]
struct PostgresqlTemplate<'a> {
    profile: &'a str,
    tuning: DbTuning,
}

pub fn render(profile: Profile, engine: DbEngine, tuning: DbTuning) -> Result<String, ApplyError> {
    let profile = profile.as_str();
    Ok(match engine {
        DbEngine::Mariadb => MariadbTemplate { profile, tuning }.render()?,
        DbEngine::Postgresql => PostgresqlTemplate { profile, tuning }.render()?,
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

    if mariadb {
        let text = render(profile, DbEngine::Mariadb, tuning)?;
        if let Some(parent) = layout.mariadb_conf.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = staged(layout.mariadb_conf.clone(), &text)?;
        // Reads only this file: an unknown setting or bad value fails here.
        let defaults = format!("--defaults-file={}", file.path().display());
        check(runner, "mariadbd", &[&defaults, "--help", "--verbose"]).await?;
        activate(runner, file, "mariadb").await?;
    }
    for version in versions {
        let text = render(profile, DbEngine::Postgresql, tuning)?;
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
