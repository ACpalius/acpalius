//! Which optional services the server was set up with. The installer adds only
//! what was asked for, and the panel offers only what is there.

use std::fs;
use std::path::Path;

use acpalius_core::models::DbEngine;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Installed {
    pub mariadb: bool,
    pub postgresql: bool,
    pub redis: bool,
}

impl Installed {
    /// Looks for the server programs below `root`.
    pub fn detect(root: &Path) -> Self {
        let postgresql = fs::read_dir(root.join("usr/lib/postgresql")).is_ok_and(|versions| {
            versions
                .flatten()
                .any(|version| version.path().join("bin/postgres").is_file())
        });
        Self {
            mariadb: root.join("usr/sbin/mariadbd").is_file(),
            postgresql,
            redis: root.join("usr/bin/redis-server").is_file(),
        }
    }

    pub fn databases(&self) -> bool {
        self.mariadb || self.postgresql
    }

    pub fn has(&self, engine: DbEngine) -> bool {
        match engine {
            DbEngine::Mariadb => self.mariadb,
            DbEngine::Postgresql => self.postgresql,
        }
    }

    pub fn engines(&self) -> Vec<DbEngine> {
        DbEngine::ALL
            .iter()
            .copied()
            .filter(|engine| self.has(*engine))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, file: &str) {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    #[test]
    fn only_installed_servers_are_found() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Installed::detect(dir.path()), Installed::default());
        // Client programs alone do not count.
        touch(dir.path(), "usr/bin/mariadb");
        touch(dir.path(), "usr/lib/postgresql/16/bin/psql");
        assert_eq!(Installed::detect(dir.path()), Installed::default());

        touch(dir.path(), "usr/lib/postgresql/16/bin/postgres");
        touch(dir.path(), "usr/bin/redis-server");
        let found = Installed::detect(dir.path());
        assert_eq!(found.engines(), [DbEngine::Postgresql]);
        assert!(found.redis && found.databases() && !found.mariadb);
    }
}
