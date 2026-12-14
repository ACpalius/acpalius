//! Which optional services the server was set up with. The installer adds only
//! what was asked for, and the panel offers only what is there.

use std::fs;
use std::path::Path;

use acpalius_core::models::{DbEngine, PhpVersion};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Installed {
    pub php83: bool,
    pub php84: bool,
    pub php85: bool,
    pub mariadb: bool,
    pub postgresql: bool,
    pub redis: bool,
    pub varnish: bool,
}

impl Installed {
    /// Looks for the server programs below `root`.
    pub fn detect(root: &Path) -> Self {
        let postgresql = fs::read_dir(root.join("usr/lib/postgresql")).is_ok_and(|versions| {
            versions
                .flatten()
                .any(|version| version.path().join("bin/postgres").is_file())
        });
        let fpm = |version: &str| root.join(format!("usr/sbin/php-fpm{version}")).is_file();
        Self {
            php83: fpm("8.3"),
            php84: fpm("8.4"),
            php85: fpm("8.5"),
            mariadb: root.join("usr/sbin/mariadbd").is_file(),
            postgresql,
            redis: root.join("usr/bin/redis-server").is_file(),
            varnish: root.join("usr/sbin/varnishd").is_file(),
        }
    }

    /// The PHP versions to offer. All of them when none is found, as on a
    /// development machine.
    pub fn php_versions(&self) -> Vec<PhpVersion> {
        let found: Vec<_> = PhpVersion::ALL
            .iter()
            .copied()
            .filter(|version| match version {
                PhpVersion::Php83 => self.php83,
                PhpVersion::Php84 => self.php84,
                PhpVersion::Php85 => self.php85,
            })
            .collect();
        if found.is_empty() {
            PhpVersion::ALL.to_vec()
        } else {
            found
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

        touch(dir.path(), "usr/sbin/php-fpm8.4");
        assert_eq!(
            Installed::detect(dir.path()).php_versions(),
            [PhpVersion::Php84]
        );

        touch(dir.path(), "usr/lib/postgresql/16/bin/postgres");
        touch(dir.path(), "usr/bin/redis-server");
        touch(dir.path(), "usr/sbin/varnishd");
        let found = Installed::detect(dir.path());
        assert_eq!(found.engines(), [DbEngine::Postgresql]);
        assert!(found.redis && found.varnish && found.databases() && !found.mariadb);
    }
}
