//! Strict validators. Every value that can reach a config file or a command
//! line is a type that can only be constructed through these checks,
//! including when it is deserialized from IPC or read back from the database.

use std::fmt;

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
}

/// A lowercase, fully qualified host name such as `app.example.com`.
/// Internationalized names must already be in punycode.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DomainName(String);

impl DomainName {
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

    /// Accepts a full name only if it belongs to `site`.
    pub fn parse(site: SiteId, name: &str) -> Result<Self, ValidationError> {
        let suffix = name
            .strip_prefix(&format!("s{site}_"))
            .ok_or(ValidationError::Unsupported("database name"))?;
        Self::new(site, suffix)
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

/// Database id of a site. Linux user, directory and socket names derive from it.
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

    pub fn user_name(self) -> String {
        format!("site_{}", self.0)
    }

    /// The socket of the site's Redis; its directory is the unit's
    /// `RuntimeDirectory` under `/run`.
    pub fn redis_socket(self) -> String {
        format!("/run/acpalius-redis/{}/redis.sock", self.user_name())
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let path = RelativePath::parse("current/public").unwrap();
        assert_eq!(
            path.under("/srv/sites/site_1"),
            "/srv/sites/site_1/current/public"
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
    fn site_id_must_be_positive_and_names_the_user() {
        assert!(SiteId::new(0).is_err());
        assert!(SiteId::new(-1).is_err());
        assert!(SiteId::new(i64::from(u32::MAX) + 1).is_err());
        assert_eq!(SiteId::new(7).unwrap().user_name(), "site_7");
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
}
