//! Strict validators. Every value that can reach a config file or a command
//! line is a type that can only be constructed through these checks,
//! including when it is deserialized from IPC or read back from the database.

use std::fmt;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("invalid domain name: {0}")]
    Domain(&'static str),
    #[error("invalid path: {0}")]
    Path(&'static str),
    #[error("site id must be a positive integer")]
    SiteId,
    #[error("{field} must be between {min} and {max}")]
    OutOfRange {
        field: &'static str,
        min: u32,
        max: u32,
    },
    #[error("unsupported value for {0}")]
    Unsupported(&'static str),
    #[error("invalid user name: {0}")]
    Username(&'static str),
    #[error("invalid name: {0}")]
    Label(&'static str),
    #[error("invalid SSH public key: {0}")]
    SshKey(&'static str),
    #[error("invalid scheduled task: {0}")]
    Cron(&'static str),
    #[error("invalid proxy address: {0}")]
    Upstream(&'static str),
    #[error("invalid log request: {0}")]
    Log(&'static str),
}

/// A lowercase, fully qualified host name such as `app.example.com`.
/// Internationalized names must already be in punycode.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DomainName(String);

impl DomainName {
    /// Second-level names under which country codes hand out domains.
    const SECOND_LEVEL: [&'static str; 18] = [
        "ac", "av", "bbs", "bel", "co", "com", "dr", "edu", "gen", "gov", "info", "k12", "name",
        "net", "org", "pol", "tv", "web",
    ];

    /// Whether this is a name below a registered one, for counting. The list
    /// above stands in for the public suffix list, so a rare suffix may be
    /// counted wrong.
    pub fn is_subdomain(&self) -> bool {
        let labels: Vec<&str> = self.0.split('.').collect();
        let registered = match labels.as_slice() {
            [.., second, country] if country.len() == 2 && Self::SECOND_LEVEL.contains(second) => 3,
            _ => 2,
        };
        labels.len() > registered
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = |reason| Err(ValidationError::Domain(reason));
        if input.is_empty() || input.len() > 253 {
            return fail("length must be 1-253 characters");
        }
        let mut labels = 0;
        let mut last = "";
        for label in input.split('.') {
            if label.is_empty() || label.len() > 63 {
                return fail("each label must be 1-63 characters");
            }
            if !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                return fail("only a-z, 0-9, '-' and '.' are allowed");
            }
            if label.starts_with('-') || label.ends_with('-') {
                return fail("labels cannot start or end with '-'");
            }
            labels += 1;
            last = label;
        }
        if labels < 2 {
            return fail("a fully qualified name needs at least two labels");
        }
        // Also excludes IPv4 literals.
        if !last.starts_with(|c: char| c.is_ascii_lowercase()) {
            return fail("top-level label must start with a letter");
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A path below a site directory, e.g. `current/public`. It is never
/// absolute and never contains `.` or `..` components.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelativePath(String);

impl RelativePath {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = |reason| Err(ValidationError::Path(reason));
        if input.is_empty() || input.len() > 255 {
            return fail("length must be 1-255 characters");
        }
        for part in input.split('/') {
            if part.is_empty() {
                return fail("absolute paths and empty components are not allowed");
            }
            if part == "." || part == ".." {
                return fail("'.' and '..' are not allowed");
            }
            if part.starts_with('-') {
                return fail("components cannot start with '-'");
            }
            if !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            {
                return fail("only A-Z, a-z, 0-9, '.', '_', '-' and '/' are allowed");
            }
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Joins the path under an absolute Unix base directory.
    pub fn under(&self, base: &str) -> String {
        format!("{}/{}", base.trim_end_matches('/'), self.0)
    }
}

macro_rules! string_newtype {
    ($name:ident) => {
        impl TryFrom<String> for $name {
            type Error = ValidationError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::parse(&value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_newtype!(DomainName);
string_newtype!(RelativePath);

/// Login name of a panel account.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Username(String);

impl Username {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = |reason| Err(ValidationError::Username(reason));
        if !(3..=32).contains(&input.len()) {
            return fail("length must be 3-32 characters");
        }
        if !input.starts_with(|c: char| c.is_ascii_lowercase()) {
            return fail("must start with a-z");
        }
        if !input.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        }) {
            return fail("only a-z, 0-9, '.', '_' and '-' are allowed");
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Human readable name of an API key or SSH key.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Label(String);

impl Label {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let name = input.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(ValidationError::Label("length must be 1-64 characters"));
        }
        if input.chars().any(char::is_control) {
            return Err(ValidationError::Label("control characters are not allowed"));
        }
        Ok(Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_newtype!(Username);
string_newtype!(Label);

/// A database and its user, `s<site id>_<suffix>`. The prefix keeps sites
/// apart and away from system databases. Safe between quotes in SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbName(String);

impl DbName {
    /// Keeps the longest name within the 32 characters both engines take.
    pub const SUFFIX_LENGTH: usize = 20;

    pub fn new(site: SiteId, suffix: &str) -> Result<Self, ValidationError> {
        let plain = suffix.starts_with(|c: char| c.is_ascii_lowercase())
            && suffix.len() <= Self::SUFFIX_LENGTH
            && suffix
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !plain {
            return Err(ValidationError::Unsupported("database name"));
        }
        Ok(Self(format!("s{site}_{suffix}")))
    }

    /// Accepts a full name only if it belongs to `site` or is a name kept from
    /// another server.
    pub fn parse(site: SiteId, name: &str) -> Result<Self, ValidationError> {
        match name.strip_prefix(&format!("s{site}_")) {
            Some(suffix) => Self::new(site, suffix),
            None => Self::kept(name),
        }
    }

    /// A database or user name a moved application already has. None of the
    /// servers' own, and nothing in the `s<site>_` space of another site.
    pub fn kept(name: &str) -> Result<Self, ValidationError> {
        const SYSTEM: [&str; 11] = [
            "mysql",
            "sys",
            "root",
            "information_schema",
            "performance_schema",
            "debian-sys-maint",
            "postgres",
            "template0",
            "template1",
            "phpmyadmin",
            "mariadb",
        ];
        let lower = name.to_ascii_lowercase();
        let plain = (1..=64).contains(&name.len())
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        let site_space = lower
            .strip_prefix('s')
            .and_then(|rest| rest.split_once('_'))
            .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let reserved = SYSTEM.contains(&lower.as_str())
            || ["acpalius", "acpm_", "acpl_"]
                .iter()
                .any(|start| lower.starts_with(start));
        if !plain || site_space || reserved {
            return Err(ValidationError::Unsupported("database name"));
        }
        Ok(Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DbName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Linux user name owned by a site.
///
/// Pattern: `^[a-z][a-z0-9_-]{1,31}$` — starts with a letter, 2–32 chars.
/// A fixed deny-list of OS accounts and a live /etc/passwd check at creation
/// time are enforced by the daemon; the type only checks the shape.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SiteUser(String);

impl SiteUser {
    /// Comment of every account ACpalius creates. Site accounts are told apart
    /// from all others by it, whatever their names.
    pub const ACCOUNT_COMMENT: &'static str = "ACpalius site";

    /// System accounts that may never be used as a site user.
    pub const DENIED: &'static [&'static str] = &[
        "root",
        "ubuntu",
        "daemon",
        "bin",
        "sys",
        "sync",
        "games",
        "man",
        "lp",
        "mail",
        "news",
        "uucp",
        "proxy",
        "www-data",
        "backup",
        "list",
        "irc",
        "nobody",
        "acpalius",
        "acpalius-web",
        "acpalius-daemon",
        "postgres",
        "mysql",
        "mariadb",
        "redis",
        "varnish",
        "crowdsec",
        "sshd",
        "systemd-network",
        "systemd-resolve",
        "messagebus",
        "pollinate",
        "syslog",
        "uuidd",
        "tcpdump",
        "landscape",
        "fwupd-refresh",
    ];

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = |reason| Err(ValidationError::Username(reason));
        if !(2..=32).contains(&input.len()) {
            return fail("length must be 2-32 characters");
        }
        if !input.starts_with(|c: char| c.is_ascii_lowercase()) {
            return fail("must start with a-z");
        }
        if !input
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        {
            return fail("only a-z, 0-9, '_' and '-' are allowed");
        }
        if Self::DENIED.contains(&input) {
            return fail("this name is reserved for system accounts");
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Suggests a site user name from a domain. Takes the leftmost label,
    /// strips everything after and including the first dot, lowercases,
    /// replaces `-` with `_`, drops other non-alphanumeric chars.
    /// Falls back to `"site"` if the result would be too short.
    pub fn suggest(domain: &DomainName) -> Self {
        let name = domain.as_str();
        let name = name.strip_prefix("www.").unwrap_or(name);
        let raw = name.split('.').next().unwrap_or("");
        let slug: String = raw
            .chars()
            .filter_map(|c| {
                if c.is_ascii_lowercase() || c.is_ascii_digit() {
                    Some(c)
                } else if c == '-' {
                    Some('_')
                } else {
                    None
                }
            })
            .take(32)
            .collect();
        // Ensure it starts with a letter and is long enough.
        let slug = if slug.starts_with(|c: char| c.is_ascii_lowercase()) && slug.len() >= 2 {
            slug
        } else {
            format!("s{slug}")
        };
        // If still too short or denied, append the id hint.
        let slug = if slug.len() >= 2 && !Self::DENIED.contains(&slug.as_str()) {
            slug
        } else {
            format!("site_{slug}")
        };
        // Safe: we built it ourselves — unwrap is fine.
        Self::parse(&slug).unwrap_or_else(|_| Self("site".into()))
    }
}

string_newtype!(SiteUser);

/// Database id of a site. Socket names derive from it; directories use
/// `site_user` instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct SiteId(u32);

impl SiteId {
    pub fn new(value: i64) -> Result<Self, ValidationError> {
        match u32::try_from(value) {
            Ok(id) if id > 0 => Ok(Self(id)),
            _ => Err(ValidationError::SiteId),
        }
    }

    pub fn get(self) -> i64 {
        i64::from(self.0)
    }

    /// Stable filesystem/config key that is distinct from the Linux account.
    pub fn file_stem(self) -> String {
        format!("site_{}", self.0)
    }

    /// The socket of the site's Redis; its directory is the unit's
    /// `RuntimeDirectory` under `/run`.
    pub fn redis_socket(self, site_user: &SiteUser) -> String {
        format!("/run/acpalius-redis/{}/redis.sock", site_user.as_str())
    }

    /// The second Redis, for sessions: never evicted, kept across restarts.
    pub fn sessions_socket(self, site_user: &SiteUser) -> String {
        format!("/run/acpalius-sessions/{}/redis.sock", site_user.as_str())
    }

    pub fn memcached_socket(self, site_user: &SiteUser) -> String {
        format!(
            "/run/acpalius-memcached/{}/memcached.sock",
            site_user.as_str()
        )
    }
}

impl TryFrom<i64> for SiteId {
    type Error = ValidationError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<SiteId> for i64 {
    fn from(value: SiteId) -> Self {
        value.get()
    }
}

impl fmt::Display for SiteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A user name of a site's HTTP Basic Auth. Never holds `:`, which separates
/// it from the hash in the password file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthName(String);

impl AuthName {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let plain = input
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@'));
        if plain && (1..=64).contains(&input.len()) {
            Ok(Self(input.to_owned()))
        } else {
            Err(ValidationError::Unsupported("user name"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An address or a CIDR block, written the way nginx's `allow` reads it. Host
/// bits of a block are cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct IpNetwork {
    address: IpAddr,
    prefix: u8,
}

impl IpNetwork {
    /// Whether `address` is inside the network.
    pub fn contains(&self, address: IpAddr) -> bool {
        let bits = |ip: IpAddr| match ip {
            IpAddr::V4(ip) => (u128::from(u32::from(ip)), 32),
            IpAddr::V6(ip) => (u128::from(ip), 128),
        };
        let ((network, width), (other, other_width)) = (bits(self.address), bits(address));
        let host = u32::from(width - self.prefix.min(width));
        width == other_width && network.checked_shr(host) == other.checked_shr(host)
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = ValidationError::Unsupported("IP address");
        let (address, prefix) = match input.trim().split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (input.trim(), None),
        };
        let address: IpAddr = address.parse().map_err(|_| fail.clone())?;
        let width = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(text) if text.bytes().all(|b| b.is_ascii_digit()) => {
                text.parse().map_err(|_| fail.clone())?
            }
            Some(_) => return Err(fail),
            None => width,
        };
        if prefix > width {
            return Err(fail);
        }
        let host_bits = u32::from(width - prefix);
        let address = match address {
            IpAddr::V4(ip) => {
                let mask = u32::MAX.checked_shl(host_bits).unwrap_or(0);
                IpAddr::V4((u32::from(ip) & mask).into())
            }
            IpAddr::V6(ip) => {
                let mask = u128::MAX.checked_shl(host_bits).unwrap_or(0);
                IpAddr::V6((u128::from(ip) & mask).into())
            }
        };
        Ok(Self { address, prefix })
    }
}

impl TryFrom<String> for IpNetwork {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, ValidationError> {
        Self::parse(&value)
    }
}

impl From<IpNetwork> for String {
    fn from(value: IpNetwork) -> String {
        value.to_string()
    }
}

impl fmt::Display for IpNetwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let width = if self.address.is_ipv4() { 32 } else { 128 };
        if self.prefix == width {
            write!(f, "{}", self.address)
        } else {
            write!(f, "{}/{}", self.address, self.prefix)
        }
    }
}

/// Path prefixes a cache must not keep, such as `/admin`. Each ends up inside a
/// quoted pattern of the VCL, so the alphabet is small.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CacheExclusions(Vec<String>);

impl CacheExclusions {
    pub const MAX: usize = 20;

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = Err(ValidationError::Unsupported("cache exclusion"));
        let mut prefixes = Vec::new();
        for line in input.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let plain = line
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'));
            if !line.starts_with('/')
                || !plain
                || line.len() > 100
                || line.contains("..")
                || prefixes.len() == Self::MAX
            {
                return fail;
            }
            prefixes.push(line.to_owned());
        }
        Ok(Self(prefixes))
    }

    pub fn prefixes(&self) -> &[String] {
        &self.0
    }

    pub fn text(&self) -> String {
        self.0.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_below_a_registered_one_is_a_subdomain() {
        for (name, expected) in [
            ("example.com", false),
            ("shop.example.com", true),
            ("magaza.com.tr", false),
            ("blog.magaza.com.tr", true),
            ("example.co.uk", false),
            ("a.b.example.de", true),
        ] {
            let domain = super::DomainName::parse(name).unwrap();
            assert_eq!(domain.is_subdomain(), expected, "{name}");
        }
    }

    #[test]
    fn accepts_ordinary_domains() {
        for input in [
            "example.com",
            "app.example.co.uk",
            "a-1.example.io",
            "xn--mez-1la.com.tr",
            "shop.xn--p1ai",
        ] {
            assert_eq!(DomainName::parse(input).unwrap().as_str(), input);
        }
    }

    #[test]
    fn rejects_hostile_or_malformed_domains() {
        let long_label = format!("{}.com", "a".repeat(64));
        let long_name = format!("{}com", "abcdefgh.".repeat(30));
        for input in [
            "",
            "localhost",
            "Example.com",
            "example.com.",
            ".example.com",
            "example..com",
            "-a.example.com",
            "a-.example.com",
            "*.example.com",
            "exa mple.com",
            "example.com;",
            "example.com\nserver_name evil.com",
            "example.com/..",
            "$host.com",
            "{a}.com",
            "ömez.com",
            "192.168.1.1",
            "example.123",
            long_label.as_str(),
            long_name.as_str(),
        ] {
            assert!(DomainName::parse(input).is_err(), "accepted {input:?}");
        }
    }

    #[test]
    fn accepts_relative_paths_below_a_base() {
        let path = RelativePath::parse("public").unwrap();
        assert_eq!(
            path.under("/home/cayci/htdocs/cayci.net"),
            "/home/cayci/htdocs/cayci.net/public"
        );
        assert!(RelativePath::parse("shared/.env").is_ok());
    }

    #[test]
    fn rejects_traversal_and_unsafe_paths() {
        for input in [
            "",
            "/etc/passwd",
            "..",
            "../x",
            "a/../../etc",
            "a/./b",
            "a//b",
            "a/",
            "a\\..\\b",
            "a b",
            "a;b",
            "a\0b",
            "a\nb",
            "$document_root",
            "-rf",
            "a/-rf",
        ] {
            assert!(RelativePath::parse(input).is_err(), "accepted {input:?}");
        }
    }

    #[test]
    fn site_id_must_be_positive() {
        assert!(SiteId::new(0).is_err());
        assert!(SiteId::new(-1).is_err());
        assert!(SiteId::new(i64::from(u32::MAX) + 1).is_err());
        assert!(SiteId::new(7).is_ok());
    }

    #[test]
    fn site_user_accepts_valid_names_and_rejects_bad_ones() {
        for ok in ["cayci", "sl2", "my-site", "my_site"] {
            assert_eq!(SiteUser::parse(ok).unwrap().as_str(), ok, "rejected {ok}");
        }
        for bad in [
            "", "a", "Root", "1abc", "-abc", "root", "www-data", "nobody",
        ] {
            assert!(SiteUser::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn site_user_suggest_works() {
        let d = DomainName::parse("cayci.net").unwrap();
        assert_eq!(SiteUser::suggest(&d).as_str(), "cayci");
        let d2 = DomainName::parse("emlak.slw.net.tr").unwrap();
        assert_eq!(SiteUser::suggest(&d2).as_str(), "emlak");
    }

    #[test]
    fn user_names_are_short_lowercase_words() {
        for ok in ["ali", "admin", "j.doe", "ops-team_2"] {
            assert_eq!(Username::parse(ok).unwrap().as_str(), ok);
        }
        let long = "a".repeat(33);
        for bad in [
            "", "ab", "Ali", "1admin", "-admin", "a b", "a;b", "ali\n", "çömez", &long,
        ] {
            assert!(Username::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn labels_are_trimmed_single_lines() {
        assert_eq!(
            Label::parse("  Ali'nin dizüstü  ").unwrap().as_str(),
            "Ali'nin dizüstü"
        );
        let long = "a".repeat(65);
        for bad in ["", "   ", "a\nb", "a\0b", "a\u{7f}", &long] {
            assert!(Label::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn deserialization_cannot_bypass_validation() {
        assert!(serde_json::from_str::<DomainName>("\"a;b.com\"").is_err());
        assert!(serde_json::from_str::<RelativePath>("\"../x\"").is_err());
        assert!(serde_json::from_str::<SiteId>("0").is_err());
    }
}

#[cfg(test)]
mod db_name_tests {
    use super::*;

    #[test]
    fn database_names_carry_their_site() {
        let id = SiteId::new(7).unwrap();
        let name = DbName::new(id, "shop_2").unwrap();
        assert_eq!(name.as_str(), "s7_shop_2");
        assert_eq!(DbName::parse(id, "s7_shop_2").unwrap(), name);
        // A row naming another site's database, or a system one, is refused.
        for bad in ["s1_shop", "s77_shop", "mysql", "postgres", "s7_", "s7_1x"] {
            assert!(DbName::parse(id, bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn kept_database_names_stay_out_of_other_namespaces() {
        let id = SiteId::new(7).unwrap();
        for good in ["acpalis", "MegaCloud", "my-db", "shop_2"] {
            assert_eq!(DbName::parse(id, good).unwrap().as_str(), good);
        }
        for bad in [
            "ROOT",
            "s9_db",
            "acpm_1",
            "acpalius_admin",
            "-x",
            "a`b",
            "a b",
            "",
        ] {
            assert!(DbName::kept(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn database_suffixes_are_short_plain_words() {
        let id = SiteId::new(4_294_967_295).unwrap();
        // The longest name still fits the 32 characters both engines take.
        assert_eq!(DbName::new(id, &"a".repeat(20)).unwrap().as_str().len(), 32);
        let long = "a".repeat(21);
        for bad in [
            "", "A", "1a", "_a", "a-b", "a b", "a;b", "a`b", "a\"b", "a'b", "a\\b", "a\n", "ç",
            &long,
        ] {
            assert!(DbName::new(id, bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn networks_are_parsed_and_masked() {
        for (input, expected) in [
            ("203.0.113.7", "203.0.113.7"),
            ("10.1.2.3/8", "10.0.0.0/8"),
            ("0.0.0.0/0", "0.0.0.0/0"),
            (" 2001:db8::1/32 ", "2001:db8::/32"),
        ] {
            assert_eq!(IpNetwork::parse(input).unwrap().to_string(), expected);
        }
        for bad in [
            "",
            "example.com",
            "1.2.3.4/33",
            "::1/129",
            "1.2.3.4/+8",
            "all",
            "1.2.3.4;",
        ] {
            assert!(IpNetwork::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn cache_exclusions_and_auth_names_have_a_small_alphabet() {
        let parsed = CacheExclusions::parse("/admin\r\n\n /wp-login.php \n").unwrap();
        assert_eq!(parsed.prefixes(), ["/admin", "/wp-login.php"]);
        for bad in ["admin", "/a/../b", "/a\"", "/a b", "/(x)"] {
            assert!(CacheExclusions::parse(bad).is_err(), "accepted {bad:?}");
        }
        assert!(AuthName::parse("jane.doe@example.com").is_ok());
        for bad in ["", "a:b", "a b", "a\n"] {
            assert!(AuthName::parse(bad).is_err(), "accepted {bad:?}");
        }
    }
}

/// Where a reverse proxy site sends its requests: `http://host[:port]` or
/// `https://host[:port]`, nothing else (no user, path or query). The host is a
/// domain name or an address that is not the server itself: the proxy must not
/// be a way to the panel, which listens on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProxyUpstream(String);

impl ProxyUpstream {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = |reason| Err(ValidationError::Upstream(reason));
        let input = input.trim().trim_end_matches('/');
        let Some((scheme, rest)) = input.split_once("://") else {
            return fail("it must start with http:// or https://");
        };
        if scheme != "http" && scheme != "https" {
            return fail("it must start with http:// or https://");
        }
        if rest.is_empty() || rest.len() > 260 || rest.contains(['/', '?', '#', '@', ' ', '[']) {
            return fail("only a host and an optional port, no path or user");
        }
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (rest, None),
        };
        if let Some(port) = port {
            match port.parse::<u16>() {
                Ok(1..) => {}
                _ => return fail("the port must be 1-65535"),
            }
        }
        if let Ok(address) = host.parse::<std::net::IpAddr>() {
            let own = address.is_loopback() || address.is_unspecified() || address.is_multicast();
            let link_local = match address {
                std::net::IpAddr::V4(v4) => v4.is_link_local() || v4.is_broadcast(),
                std::net::IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
            };
            if own || link_local {
                return fail("that address is this server or not routable");
            }
        } else if host == "localhost" || host.ends_with(".localhost") {
            return fail("that name is this server");
        } else if DomainName::parse(host).is_err() {
            return fail("the host is not a valid domain name or address");
        }
        Ok(Self(format!("{scheme}://{rest}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ProxyUpstream {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, ValidationError> {
        Self::parse(&value)
    }
}

impl From<ProxyUpstream> for String {
    fn from(upstream: ProxyUpstream) -> String {
        upstream.0
    }
}

#[cfg(test)]
mod upstream_tests {
    use super::ProxyUpstream;

    #[test]
    fn a_proxy_address_is_a_host_and_a_port() {
        for good in [
            "http://app.example.com",
            "https://app.example.com:8443/",
            "http://203.0.113.9:3000",
        ] {
            assert!(ProxyUpstream::parse(good).is_ok(), "{good}");
        }
        assert_eq!(
            ProxyUpstream::parse("https://a.example.com/")
                .unwrap()
                .as_str(),
            "https://a.example.com"
        );
    }

    #[test]
    fn the_server_itself_and_odd_forms_are_refused() {
        for bad in [
            "",
            "ftp://a.example.com",
            "app.example.com",
            "http://",
            "http://127.0.0.1:8870",
            "http://0.0.0.0",
            "http://localhost:3000",
            "http://a.localhost",
            "http://[::1]:80",
            "http://169.254.169.254",
            "http://u:p@a.example.com",
            "http://a.example.com/x",
            "http://a.example.com:0",
            "http://a.example.com:99999",
            "http://a b.example.com",
            "http://backend",
        ] {
            assert!(ProxyUpstream::parse(bad).is_err(), "{bad}");
        }
    }
}
