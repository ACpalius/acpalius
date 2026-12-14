//! Which database servers there are, as systemd units.

use std::fs;

use acpalius_core::models::DbEngine;

use crate::layout::Layout;

fn installed(layout: &Layout, file: &str) -> bool {
    layout.root.join(file).is_file()
}

/// The major versions with a PostgreSQL server.
pub fn postgresql_versions(layout: &Layout) -> Vec<u32> {
    let mut versions: Vec<u32> = fs::read_dir(layout.root.join("usr/lib/postgresql"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join("bin/postgres").is_file())
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect();
    versions.sort_unstable();
    versions
}

/// The units of an engine. `postgresql.service` alone says nothing about the
/// clusters, so each cluster is named.
pub fn engine_units(layout: &Layout, engine: DbEngine) -> Vec<String> {
    match engine {
        DbEngine::Mariadb if installed(layout, "usr/sbin/mariadbd") => vec!["mariadb".into()],
        DbEngine::Mariadb => Vec::new(),
        DbEngine::Postgresql => postgresql_versions(layout)
            .iter()
            .map(|version| format!("postgresql@{version}-main"))
            .collect(),
    }
}
