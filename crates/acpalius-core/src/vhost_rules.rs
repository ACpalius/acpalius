//! What a person can do to a site's vhost without touching the file: ready-made
//! settings, and simple rules about one folder or file. The daemon turns them
//! into vhost lines; nothing typed here is ever written as text of its own.

use crate::validation::{AuthName, IpNetwork, ValidationError};

/// Largest number of rules of one site.
pub const MAX_RULES: i64 = 100;

/// The ready-made settings of a site, by the key stored for each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VhostOptions {
    /// Text answers are compressed.
    pub gzip: bool,
    /// Images, styles and scripts may be kept by the browser for a month.
    pub asset_cache: bool,
    /// Other sites cannot show this site's images.
    pub hotlink: bool,
    /// Crawlers that only cost traffic are refused.
    pub block_bots: bool,
    /// Only the usual request methods are answered.
    pub limit_methods: bool,
    /// Camera, microphone and location are switched off for the page.
    pub permissions_policy: bool,
    /// Plain PHP: an address with no file answers 404 instead of the home page.
    pub strict_404: bool,
}

impl VhostOptions {
    pub const KEYS: [&'static str; 7] = [
        "gzip",
        "asset_cache",
        "hotlink",
        "block_bots",
        "limit_methods",
        "permissions_policy",
        "strict_404",
    ];

    pub fn parse(text: &str) -> Self {
        let on = |key: &str| text.split(',').any(|word| word.trim() == key);
        Self {
            gzip: on("gzip"),
            asset_cache: on("asset_cache"),
            hotlink: on("hotlink"),
            block_bots: on("block_bots"),
            limit_methods: on("limit_methods"),
            permissions_policy: on("permissions_policy"),
            strict_404: on("strict_404"),
        }
    }

    pub fn is_on(self, key: &str) -> bool {
        match key {
            "gzip" => self.gzip,
            "asset_cache" => self.asset_cache,
            "hotlink" => self.hotlink,
            "block_bots" => self.block_bots,
            "limit_methods" => self.limit_methods,
            "permissions_policy" => self.permissions_policy,
            "strict_404" => self.strict_404,
            _ => false,
        }
    }

    /// Whether the places that serve images and styles are added: not where
    /// the vhost has no files of its own (a proxy, Varnish).
    pub fn assets_apply(self, unsupported: bool) -> bool {
        !unsupported && (self.asset_cache || self.hotlink)
    }

    pub fn to_text(self) -> String {
        Self::KEYS
            .into_iter()
            .filter(|key| self.is_on(key))
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// A place on the site: `/uploads/private`, `/backup.zip`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulePath(String);

impl RulePath {
    /// A folder loses a closing slash; a file may not end in one.
    pub fn parse(input: &str, folder: bool) -> Result<Self, ValidationError> {
        let mut text = input.trim().to_owned();
        if !text.starts_with('/') {
            text.insert(0, '/');
        }
        if folder {
            while text.len() > 1 && text.ends_with('/') {
                text.pop();
            }
        }
        let plain = text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'~'));
        let steps = text.split('/').any(|part| part == "." || part == "..");
        if text.len() > 200
            || !plain
            || steps
            || text.contains("//")
            || text == "/"
            || (!folder && text.ends_with('/'))
        {
            return Err(ValidationError::Path("a folder or file of the site"));
        }
        Ok(Self(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    /// A folder answers 404, as if it were not there.
    Hide,
    /// A file answers 403.
    Deny,
    /// A folder asks for a user name and a password.
    Protect,
    /// A folder opens only from one address or network.
    IpOnly,
    /// A file sends the visitor somewhere else.
    Redirect,
}

impl RuleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hide => "hide",
            Self::Deny => "deny",
            Self::Protect => "protect",
            Self::IpOnly => "ip_only",
            Self::Redirect => "redirect",
        }
    }

    pub fn parse(text: &str) -> Result<Self, ValidationError> {
        [
            Self::Hide,
            Self::Deny,
            Self::Protect,
            Self::IpOnly,
            Self::Redirect,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text)
        .ok_or(ValidationError::Unsupported("rule"))
    }

    fn is_folder(self) -> bool {
        matches!(self, Self::Hide | Self::Protect | Self::IpOnly)
    }
}

/// A rule that was checked; the same checks run again when it is read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRule {
    pub kind: RuleKind,
    pub path: RulePath,
    /// Nothing for Hide and Deny; `name:hash` for Protect; a network for
    /// IpOnly; `301 /new` for Redirect.
    pub value: String,
}

fn safe_hash(hash: &str) -> bool {
    hash.starts_with('$')
        && hash.len() <= 200
        && hash
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'$' | b'.' | b'/'))
}

fn safe_target(target: &str) -> bool {
    (target.starts_with('/') || target.starts_with("https://") || target.starts_with("http://"))
        && target.len() <= 500
        && target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#@!&()*+,=%".contains(&b))
}

impl NewRule {
    pub fn from_parts(kind: RuleKind, path: &str, value: &str) -> Result<Self, ValidationError> {
        let path = RulePath::parse(path, kind.is_folder())?;
        let value = match kind {
            RuleKind::Hide | RuleKind::Deny if value.is_empty() => String::new(),
            RuleKind::Protect => {
                let (name, hash) = value
                    .split_once(':')
                    .ok_or(ValidationError::Unsupported("password"))?;
                AuthName::parse(name)?;
                if !safe_hash(hash) {
                    return Err(ValidationError::Unsupported("password"));
                }
                value.to_owned()
            }
            RuleKind::IpOnly => IpNetwork::parse(value)?.to_string(),
            RuleKind::Redirect => {
                let (code, target) = value
                    .split_once(' ')
                    .ok_or(ValidationError::Unsupported("redirect"))?;
                if !matches!(code, "301" | "302") || !safe_target(target) {
                    return Err(ValidationError::Unsupported("redirect"));
                }
                value.to_owned()
            }
            _ => return Err(ValidationError::Unsupported("rule")),
        };
        Ok(Self { kind, path, value })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: i64,
    pub kind: RuleKind,
    pub path: RulePath,
    pub value: String,
}

impl Rule {
    pub fn from_row(id: i64, kind: &str, path: &str, value: &str) -> Result<Self, ValidationError> {
        let new = NewRule::from_parts(RuleKind::parse(kind)?, path, value)?;
        Ok(Self {
            id,
            kind: new.kind,
            path: new.path,
            value: new.value,
        })
    }

    /// The user name and the stored hash of a Protect rule.
    pub fn login(&self) -> (&str, &str) {
        self.value.split_once(':').unwrap_or((&self.value, ""))
    }

    /// The status code and the address of a Redirect rule.
    pub fn redirect(&self) -> (&str, &str) {
        self.value.split_once(' ').unwrap_or(("301", &self.value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_site() {
        assert_eq!(
            RulePath::parse("uploads/x/", true).unwrap().as_str(),
            "/uploads/x"
        );
        assert!(RulePath::parse("/a/../b", true).is_err());
        assert!(RulePath::parse("/a b", true).is_err());
        assert!(RulePath::parse("/", true).is_err());
        assert!(RulePath::parse("/dir/", false).is_err());
        assert!(RulePath::parse("/a;b", false).is_err());
    }

    #[test]
    fn rules_are_checked_by_kind() {
        assert!(NewRule::from_parts(RuleKind::Hide, "/private", "").is_ok());
        assert!(NewRule::from_parts(RuleKind::Hide, "/private", "x").is_err());
        assert!(NewRule::from_parts(RuleKind::Protect, "/admin", "ann:$6$salt$abc.D/").is_ok());
        assert!(NewRule::from_parts(RuleKind::Protect, "/admin", "ann:plain").is_err());
        assert!(NewRule::from_parts(RuleKind::IpOnly, "/admin", "203.0.113.7").is_ok());
        assert!(NewRule::from_parts(RuleKind::IpOnly, "/admin", "nowhere").is_err());
        assert!(NewRule::from_parts(RuleKind::Redirect, "/old", "301 /new").is_ok());
        assert!(
            NewRule::from_parts(RuleKind::Redirect, "/old", "301 https://a.example/x?y=1").is_ok()
        );
        assert!(NewRule::from_parts(RuleKind::Redirect, "/old", "301 /x; return 200").is_err());
        assert!(NewRule::from_parts(RuleKind::Redirect, "/old", "200 /new").is_err());
    }

    #[test]
    fn options_round_trip() {
        let options = VhostOptions::parse("gzip, hotlink,bogus");
        assert!(options.gzip && options.hotlink && !options.block_bots);
        assert_eq!(options.to_text(), "gzip,hotlink");
    }
}
