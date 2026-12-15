//! CrowdSec's fine configuration: how long a ban lasts, which logs it reads,
//! which hub collections it runs and which networks it never bans. Every
//! part is a typed value; the daemon writes the YAML itself, so no config
//! text travels from the web.

use serde::{Deserialize, Serialize};

use crate::firewall_policy::Source;
use crate::validation::ValidationError;

pub const CROWDSEC_SETTING: &str = "crowdsec_settings";

/// Longest automatic ban, in hours (30 days).
pub const MAX_BAN_HOURS: u32 = 720;
/// Longest manual ban, in hours (one year).
pub const MAX_MANUAL_HOURS: u32 = 8760;
/// Most networks on the whitelist.
pub const MAX_WHITELIST: usize = 50;

/// Hub collections the panel can install; nothing else is accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Collection {
    Linux,
    Sshd,
    Nginx,
    BaseHttp,
    HttpCve,
    GoodActors,
}

impl Collection {
    pub const ALL: [Self; 6] = [
        Self::Linux,
        Self::Sshd,
        Self::Nginx,
        Self::BaseHttp,
        Self::HttpCve,
        Self::GoodActors,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Sshd => "sshd",
            Self::Nginx => "nginx",
            Self::BaseHttp => "base_http",
            Self::HttpCve => "http_cve",
            Self::GoodActors => "good_actors",
        }
    }

    /// The name in the CrowdSec hub.
    pub fn hub_name(self) -> &'static str {
        match self {
            Self::Linux => "crowdsecurity/linux",
            Self::Sshd => "crowdsecurity/sshd",
            Self::Nginx => "crowdsecurity/nginx",
            Self::BaseHttp => "crowdsecurity/base-http-scenarios",
            Self::HttpCve => "crowdsecurity/http-cve",
            Self::GoodActors => "crowdsecurity/whitelist-good-actors",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        Self::ALL
            .into_iter()
            .find(|collection| collection.as_str() == input)
            .ok_or(ValidationError::Unsupported("collection"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawSettings", into = "RawSettings")]
pub struct CrowdsecSettings {
    ban_hours: u32,
    watch_ssh: bool,
    watch_web: bool,
    collections: Vec<Collection>,
    whitelist: Vec<Source>,
}

#[derive(Serialize, Deserialize)]
struct RawSettings {
    ban_hours: u32,
    watch_ssh: bool,
    watch_web: bool,
    collections: Vec<Collection>,
    whitelist: Vec<Source>,
}

impl TryFrom<RawSettings> for CrowdsecSettings {
    type Error = ValidationError;

    fn try_from(raw: RawSettings) -> Result<Self, Self::Error> {
        Self::new(
            raw.ban_hours,
            raw.watch_ssh,
            raw.watch_web,
            raw.collections,
            raw.whitelist,
        )
    }
}

impl From<CrowdsecSettings> for RawSettings {
    fn from(settings: CrowdsecSettings) -> Self {
        Self {
            ban_hours: settings.ban_hours,
            watch_ssh: settings.watch_ssh,
            watch_web: settings.watch_web,
            collections: settings.collections,
            whitelist: settings.whitelist,
        }
    }
}

impl Default for CrowdsecSettings {
    fn default() -> Self {
        Self {
            ban_hours: 4,
            watch_ssh: true,
            watch_web: true,
            collections: vec![
                Collection::Linux,
                Collection::Sshd,
                Collection::Nginx,
                Collection::BaseHttp,
            ],
            whitelist: Vec::new(),
        }
    }
}

impl CrowdsecSettings {
    pub fn new(
        ban_hours: u32,
        watch_ssh: bool,
        watch_web: bool,
        mut collections: Vec<Collection>,
        mut whitelist: Vec<Source>,
    ) -> Result<Self, ValidationError> {
        if !(1..=MAX_BAN_HOURS).contains(&ban_hours) {
            return Err(ValidationError::Unsupported("ban duration"));
        }
        collections.sort();
        collections.dedup();
        whitelist.sort_by_key(ToString::to_string);
        whitelist.dedup();
        if whitelist.len() > MAX_WHITELIST {
            return Err(ValidationError::Unsupported("whitelist"));
        }
        Ok(Self {
            ban_hours,
            watch_ssh,
            watch_web,
            collections,
            whitelist,
        })
    }

    pub fn ban_hours(&self) -> u32 {
        self.ban_hours
    }

    pub fn watch_ssh(&self) -> bool {
        self.watch_ssh
    }

    pub fn watch_web(&self) -> bool {
        self.watch_web
    }

    pub fn collections(&self) -> &[Collection] {
        &self.collections
    }

    pub fn whitelist(&self) -> &[Source] {
        &self.whitelist
    }
}

/// A ban the administrator sets by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawBan", into = "RawBan")]
pub struct ManualBan {
    source: Source,
    hours: u32,
}

#[derive(Serialize, Deserialize)]
struct RawBan {
    source: Source,
    hours: u32,
}

impl TryFrom<RawBan> for ManualBan {
    type Error = ValidationError;

    fn try_from(raw: RawBan) -> Result<Self, Self::Error> {
        Self::new(raw.source, raw.hours)
    }
}

impl From<ManualBan> for RawBan {
    fn from(ban: ManualBan) -> Self {
        Self {
            source: ban.source,
            hours: ban.hours,
        }
    }
}

impl ManualBan {
    pub fn new(source: Source, hours: u32) -> Result<Self, ValidationError> {
        if !(1..=MAX_MANUAL_HOURS).contains(&hours) {
            return Err(ValidationError::Unsupported("ban duration"));
        }
        let addr = source.addr();
        if addr.is_loopback() || addr.is_unspecified() {
            return Err(ValidationError::Unsupported("ban address"));
        }
        Ok(Self { source, hours })
    }

    pub fn source(self) -> Source {
        self.source
    }

    pub fn hours(self) -> u32 {
        self.hours
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(text: &str) -> Source {
        Source::parse(text).unwrap()
    }

    #[test]
    fn the_defaults_are_valid_and_survive_a_round_trip() {
        let settings = CrowdsecSettings::default();
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<CrowdsecSettings>(&json).unwrap(),
            settings
        );
        assert_eq!(settings.ban_hours(), 4);
    }

    #[test]
    fn the_ban_duration_has_a_range() {
        for hours in [0, MAX_BAN_HOURS + 1] {
            assert!(CrowdsecSettings::new(hours, true, true, vec![], vec![]).is_err());
        }
        assert!(CrowdsecSettings::new(MAX_BAN_HOURS, true, true, vec![], vec![]).is_ok());
    }

    #[test]
    fn collections_and_whitelist_are_sorted_and_unique() {
        let settings = CrowdsecSettings::new(
            4,
            true,
            true,
            vec![Collection::Sshd, Collection::Linux, Collection::Sshd],
            vec![source("203.0.113.9"), source("203.0.113.9/32")],
        )
        .unwrap();
        assert_eq!(
            settings.collections(),
            [Collection::Linux, Collection::Sshd]
        );
        assert_eq!(settings.whitelist().len(), 1);
    }

    #[test]
    fn the_whitelist_has_a_limit() {
        let many: Vec<Source> = (0..=MAX_WHITELIST)
            .map(|i| source(&format!("10.{}.0.0/16", i)))
            .collect();
        assert!(CrowdsecSettings::new(4, true, true, vec![], many).is_err());
    }

    #[test]
    fn stored_text_is_validated_on_the_way_in() {
        let json =
            r#"{"ban_hours":0,"watch_ssh":true,"watch_web":true,"collections":[],"whitelist":[]}"#;
        assert!(serde_json::from_str::<CrowdsecSettings>(json).is_err());
        let json = r#"{"ban_hours":4,"watch_ssh":true,"watch_web":true,"collections":["rm"],"whitelist":[]}"#;
        assert!(serde_json::from_str::<CrowdsecSettings>(json).is_err());
    }

    #[test]
    fn collection_names_come_from_a_fixed_list() {
        for collection in Collection::ALL {
            assert_eq!(Collection::parse(collection.as_str()), Ok(collection));
            assert!(collection.hub_name().starts_with("crowdsecurity/"));
        }
        assert!(Collection::parse("../x").is_err());
    }

    #[test]
    fn a_manual_ban_has_a_range_and_never_covers_loopback() {
        assert!(ManualBan::new(source("203.0.113.5"), 24).is_ok());
        assert!(ManualBan::new(source("203.0.113.5"), 0).is_err());
        assert!(ManualBan::new(source("203.0.113.5"), MAX_MANUAL_HOURS + 1).is_err());
        assert!(ManualBan::new(source("127.0.0.1"), 24).is_err());
        assert!(ManualBan::new(source("::1"), 24).is_err());
    }
}
