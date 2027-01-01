//! Which optional services the server was set up with. The installer adds only
//! what was asked for, and the panel offers only what is there.

use std::fs;
use std::path::Path;

use acpalius_core::models::{DbEngine, PhpVersion};

/// A set of PHP branches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhpSet(u16);

impl PhpSet {
    pub const NONE: Self = Self(0);

    const fn bit(version: PhpVersion) -> u16 {
        1 << (version as u16)
    }

    pub const fn of(versions: &[PhpVersion]) -> Self {
        let mut bits = 0;
        let mut at = 0;
        while at < versions.len() {
            bits |= Self::bit(versions[at]);
            at += 1;
        }
        Self(bits)
    }

    /// 8.3, 8.4 and 8.5 as asked for, one flag each.
    pub const fn supported(php83: bool, php84: bool, php85: bool) -> Self {
        let mut bits = 0;
        if php83 {
            bits |= Self::bit(PhpVersion::Php83);
        }
        if php84 {
            bits |= Self::bit(PhpVersion::Php84);
        }
        if php85 {
            bits |= Self::bit(PhpVersion::Php85);
        }
        Self(bits)
    }

    pub fn insert(&mut self, version: PhpVersion) {
        self.0 |= Self::bit(version);
    }

    pub fn contains(self, version: PhpVersion) -> bool {
        self.0 & Self::bit(version) != 0
    }

    /// The branches in the set, oldest first.
    pub fn list(self) -> Vec<PhpVersion> {
        PhpVersion::ALL
            .iter()
            .copied()
            .filter(|version| self.contains(*version))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Installed {
    pub php: PhpSet,
    pub mariadb: bool,
    pub postgresql: bool,
    pub redis: bool,
    pub memcached: bool,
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
        let mut php = PhpSet::NONE;
        for version in PhpVersion::ALL {
            if root
                .join(format!("usr/sbin/php-fpm{}", version.as_str()))
                .is_file()
            {
                php.insert(*version);
            }
        }
        Self {
            php,
            mariadb: root.join("usr/sbin/mariadbd").is_file(),
            postgresql,
            redis: root.join("usr/bin/redis-server").is_file(),
            memcached: root.join("usr/bin/memcached").is_file(),
            varnish: root.join("usr/sbin/varnishd").is_file(),
        }
    }

    /// The PHP branches found on the file system. The supported ones when none
    /// is found, as on a development machine.
    pub fn php_versions(&self) -> Vec<PhpVersion> {
        let found = self.php.list();
        if found.is_empty() {
            PhpVersion::SUPPORTED.to_vec()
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
