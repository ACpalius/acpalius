//! The system packages the panel can bring up to date, and how to read what
//! apt and dpkg say about them. Only packages of these components are ever
//! named to apt: nobody can type a package name.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Component {
    Php,
    Openresty,
    Mariadb,
    Postgresql,
    Redis,
    Varnish,
    Crowdsec,
    Ftp,
    Ssh,
    Openssl,
    /// Every other package of the operating system.
    System,
}

impl Component {
    pub const ALL: [Self; 11] = [
        Self::Php,
        Self::Openresty,
        Self::Mariadb,
        Self::Postgresql,
        Self::Redis,
        Self::Varnish,
        Self::Crowdsec,
        Self::Ftp,
        Self::Ssh,
        Self::Openssl,
        Self::System,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Php => "php",
            Self::Openresty => "openresty",
            Self::Mariadb => "mariadb",
            Self::Postgresql => "postgresql",
            Self::Redis => "redis",
            Self::Varnish => "varnish",
            Self::Crowdsec => "crowdsec",
            Self::Ftp => "ftp",
            Self::Ssh => "ssh",
            Self::Openssl => "openssl",
            Self::System => "system",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Php => "PHP",
            Self::Openresty => "OpenResty",
            Self::Mariadb => "MariaDB",
            Self::Postgresql => "PostgreSQL",
            Self::Redis => "Redis",
            Self::Varnish => "Varnish",
            Self::Crowdsec => "CrowdSec",
            Self::Ftp => "Pure-FTPd",
            Self::Ssh => "OpenSSH",
            Self::Openssl => "OpenSSL",
            Self::System => "Ubuntu",
        }
    }

    /// Left out by the installer and added from the panel when wanted.
    pub fn is_optional(self) -> bool {
        matches!(self, Self::Postgresql | Self::Varnish)
    }

    /// Whether it is the rest of the operating system, shown apart.
    pub fn is_os(self) -> bool {
        self == Self::System
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The component a package belongs to. A name that could be read as an
    /// option or as anything but a package belongs to none.
    pub fn of(package: &str) -> Option<Self> {
        let plain = package.starts_with(|c: char| c.is_ascii_lowercase())
            && package
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".+-".contains(&b))
            // `apt-get install x-` removes x.
            && !package.ends_with('-');
        if !plain {
            return None;
        }
        let starts = |prefix: &str| package.starts_with(prefix);
        Some(match package {
            _ if starts("php") => Self::Php,
            _ if starts("openresty") => Self::Openresty,
            _ if starts("mariadb") || starts("libmariadb") => Self::Mariadb,
            _ if starts("postgresql") || package == "libpq5" => Self::Postgresql,
            _ if starts("redis") => Self::Redis,
            _ if starts("varnish") || starts("libvarnishapi") => Self::Varnish,
            _ if starts("crowdsec") => Self::Crowdsec,
            _ if starts("pure-ftpd") => Self::Ftp,
            _ if starts("openssh-") => Self::Ssh,
            "openssl" | "libssl3" | "libssl3t64" => Self::Openssl,
            _ => Self::System,
        })
    }

    /// What `systemctl` is told after an upgrade, so that nothing keeps
    /// running the old program.
    pub fn restarts(self) -> &'static [&'static str] {
        const PHP: &str = "acpalius-fpm-*.service";
        match self {
            Self::Php => &[PHP, "acpalius-dbadmin.service"],
            Self::Openresty => &["openresty.service"],
            Self::Mariadb => &["mariadb.service"],
            Self::Postgresql => &["postgresql*.service"],
            Self::Redis => &[
                "redis-server.service",
                "acpalius-redis-*.service",
                "acpalius-sessions-*.service",
                "acpalius-memcached-*.service",
            ],
            Self::Varnish => &["varnish.service"],
            Self::Crowdsec => &["crowdsec.service", "crowdsec-firewall-bouncer.service"],
            Self::Ftp => &["pure-ftpd.service"],
            Self::Ssh => &["ssh.service"],
            Self::Openssl => &["openresty.service", "ssh.service", "pure-ftpd.service", PHP],
            // A replaced library or kernel asks for a restart of the server.
            Self::System => &[],
        }
    }
}

/// A newer version apt offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upgrade {
    pub package: String,
    pub from: String,
    pub to: String,
    /// It comes from the distribution's security pocket. Other repositories
    /// (the PHP one among them) do not say.
    pub security: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentState {
    pub component: Component,
    /// The installed versions of its main packages.
    pub installed: Vec<String>,
    pub upgrades: Vec<Upgrade>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageReport {
    pub components: Vec<ComponentState>,
    pub running: bool,
    pub log: String,
    pub reboot_required: bool,
}

impl PackageReport {
    pub fn has_os(&self) -> bool {
        self.components.iter().any(|state| state.component.is_os())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageAction {
    Status,
    /// Asks the repositories what is new.
    Refresh,
    Upgrade(Component),
    /// Adds an optional component ([`Component::is_optional`]).
    Install(Component),
}

/// The lines of `apt list --upgradable` that belong to a component:
/// `name/suite,suite version arch [upgradable from: old]`.
pub fn upgrades(apt_list: &str) -> Vec<(Component, Upgrade)> {
    apt_list
        .lines()
        .filter_map(|line| {
            let (package, rest) = line.split_once('/')?;
            let component = Component::of(package)?;
            let mut words = rest.split_whitespace();
            let suites = words.next()?;
            let to = words.next()?;
            let from = line.rsplit_once("from: ")?.1.trim_end_matches(']');
            Some((
                component,
                Upgrade {
                    package: package.to_owned(),
                    from: from.to_owned(),
                    to: to.to_owned(),
                    security: suites.contains("-security"),
                },
            ))
        })
        .collect()
}

/// Whether a package stands for its component on the page.
fn main_package(package: &str) -> bool {
    (package.starts_with("php") && package.ends_with("-fpm") && package != "php-fpm")
        || matches!(
            package,
            "openresty"
                | "mariadb-server"
                | "redis-server"
                | "varnish"
                | "crowdsec"
                | "pure-ftpd"
                | "openssh-server"
                | "openssl"
        )
        || package
            .strip_prefix("postgresql-")
            .is_some_and(|major| major.bytes().all(|b| b.is_ascii_digit()))
}

/// Each component that is installed, from
/// `dpkg-query -W -f='${Package}\t${Version}\t${db:Status-Status}\n'`, with
/// what apt offers for it.
pub fn report(dpkg: &str, apt_list: &str) -> Vec<ComponentState> {
    let offered = upgrades(apt_list);
    Component::ALL
        .into_iter()
        .filter_map(|component| {
            let installed: Vec<String> = dpkg
                .lines()
                .filter_map(|line| {
                    let mut fields = line.split('\t');
                    let (package, version) = (fields.next()?, fields.next()?);
                    let here = fields.next()? == "installed"
                        && Component::of(package) == Some(component)
                        && main_package(package);
                    here.then(|| format!("{package} {version}"))
                })
                .collect();
            let upgrades: Vec<Upgrade> = offered
                .iter()
                .filter(|(of, _)| *of == component)
                .map(|(_, upgrade)| upgrade.clone())
                .collect();
            (!installed.is_empty() || !upgrades.is_empty()).then_some(ComponentState {
                component,
                installed,
                upgrades,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "Listing...\n\
        php8.4-fpm/noble 8.4.29-1+ubuntu24.04.1+deb.sury.org+1 amd64 [upgradable from: 8.4.28-1]\n\
        openssl/noble-updates,noble-security 3.0.13-0ubuntu3.9 amd64 [upgradable from: 3.0.13-0ubuntu3.5]\n\
        vim/noble-updates 2:9.1 amd64 [upgradable from: 2:9.0]\n";

    #[test]
    fn only_packages_of_the_components_are_offered() {
        let found = upgrades(LIST);
        assert_eq!(found.len(), 3);
        assert_eq!(found[2].0, Component::System);
        assert_eq!(found[0].0, Component::Php);
        assert_eq!(found[0].1.from, "8.4.28-1");
        assert!(!found[0].1.security);
        assert!(found[1].1.security);
    }

    #[test]
    fn a_name_apt_would_read_otherwise_belongs_to_nothing() {
        for bad in ["-oAPT::x=1", "php-", "php8.4-fpm=1", "php fpm", "PHP", ""] {
            assert_eq!(Component::of(bad), None, "{bad}");
        }
    }

    #[test]
    fn installed_components_are_listed_even_when_current() {
        let dpkg = "redis-server\t7.0\tinstalled\nmariadb-server\t10.11\tconfig-files\n";
        let states = report(dpkg, "");
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].component, Component::Redis);
        assert!(states[0].upgrades.is_empty());
    }
}
