//! The firewall's fine configuration: three presets, a few switches with
//! their rates, and a table of rules. Every part is a typed value; the daemon
//! writes the nft text itself, so no rule text travels from the web.

use std::fmt;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::admin::Protocol;
use crate::validation::ValidationError;

pub const FIREWALL_POLICY_SETTING: &str = "firewall_policy";

/// Most rules in the table.
pub const MAX_RULES: usize = 100;
const MAX_NOTE: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Basic,
    Medium,
    Maximum,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Basic, Self::Medium, Self::Maximum];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Medium => "medium",
            Self::Maximum => "maximum",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.as_str() == input)
            .ok_or(ValidationError::Unsupported("preset"))
    }
}

/// What happens to a ping. Other ICMP, which IPv6 and path discovery need,
/// is always accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IcmpMode {
    Allow,
    Limit,
    Block,
}

impl IcmpMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Limit => "limit",
            Self::Block => "block",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        [Self::Allow, Self::Limit, Self::Block]
            .into_iter()
            .find(|mode| mode.as_str() == input)
            .ok_or(ValidationError::Unsupported("ping mode"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Allow,
    Deny,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        match input {
            "allow" => Ok(Self::Allow),
            "deny" => Ok(Self::Deny),
            _ => Err(ValidationError::Unsupported("rule action")),
        }
    }
}

/// One port, or `from-to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PortSpan {
    from: u16,
    to: u16,
}

impl PortSpan {
    pub fn new(from: u16, to: u16) -> Result<Self, ValidationError> {
        if from == 0 || to < from {
            return Err(ValidationError::Unsupported("port range"));
        }
        Ok(Self { from, to })
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let bad = || ValidationError::Unsupported("port range");
        let input = input.trim();
        match input.split_once('-') {
            Some((from, to)) => Self::new(
                from.trim().parse().map_err(|_| bad())?,
                to.trim().parse().map_err(|_| bad())?,
            ),
            None => {
                let port = input.parse().map_err(|_| bad())?;
                Self::new(port, port)
            }
        }
    }

    pub fn from(self) -> u16 {
        self.from
    }

    pub fn to(self) -> u16 {
        self.to
    }
}

impl fmt::Display for PortSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.from == self.to {
            write!(f, "{}", self.from)
        } else {
            write!(f, "{}-{}", self.from, self.to)
        }
    }
}

impl TryFrom<String> for PortSpan {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<PortSpan> for String {
    fn from(value: PortSpan) -> Self {
        value.to_string()
    }
}

/// An address or a network. The host bits are cleared, so what is stored is
/// what nft takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Source {
    addr: IpAddr,
    prefix: u8,
}

impl Source {
    /// A deny of a network wider than this would close more than an attacker.
    const MIN_V4: u8 = 8;
    const MIN_V6: u8 = 16;

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let bad = || ValidationError::Unsupported("source address");
        let input = input.trim();
        let (text, prefix) = match input.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix.parse::<u8>().map_err(|_| bad())?)),
            None => (input, None),
        };
        let addr: IpAddr = text.parse().map_err(|_| bad())?;
        let (width, floor) = match addr {
            IpAddr::V4(_) => (32, Self::MIN_V4),
            IpAddr::V6(_) => (128, Self::MIN_V6),
        };
        let prefix = prefix.unwrap_or(width);
        if prefix > width || prefix < floor {
            return Err(bad());
        }
        let addr = match addr {
            IpAddr::V4(v4) => {
                let mask = u32::MAX.checked_shl(u32::from(32 - prefix)).unwrap_or(0);
                IpAddr::V4((u32::from(v4) & mask).into())
            }
            IpAddr::V6(v6) => {
                let mask = u128::MAX.checked_shl(u32::from(128 - prefix)).unwrap_or(0);
                IpAddr::V6((u128::from(v6) & mask).into())
            }
        };
        Ok(Self { addr, prefix })
    }

    /// Whether the two networks share an address.
    pub fn overlaps(self, other: Self) -> bool {
        let (wide, narrow) = if self.prefix <= other.prefix {
            (self, other)
        } else {
            (other, self)
        };
        if wide.is_v6() != narrow.is_v6() {
            return false;
        }
        // Both are already masked, so masking `narrow` to the wide prefix
        // gives the wide network again exactly when it lies inside.
        Self::parse(&format!("{}/{}", narrow.addr, wide.prefix))
            .is_ok_and(|inside| inside.addr == wide.addr)
    }

    pub fn addr(self) -> IpAddr {
        self.addr
    }

    pub fn is_v6(self) -> bool {
        self.addr.is_ipv6()
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

impl TryFrom<String> for Source {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<Source> for String {
    fn from(value: Source) -> Self {
        value.to_string()
    }
}

/// A line of the table. An allow names its ports; a deny names who is shut
/// out, and without ports shuts that source out entirely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub action: Action,
    pub protocol: Protocol,
    pub ports: Option<PortSpan>,
    pub source: Option<Source>,
    /// New connections per minute an allow takes; more are dropped.
    pub rate_per_minute: Option<u32>,
    pub note: String,
}

impl Rule {
    pub const RATE: (u32, u32) = (1, 100_000);

    fn check(&self) -> Result<(), ValidationError> {
        let unsupported = |what| Err(ValidationError::Unsupported(what));
        if self.note.chars().count() > MAX_NOTE || self.note.chars().any(char::is_control) {
            return unsupported("rule note");
        }
        if let Some(rate) = self.rate_per_minute
            && !(Self::RATE.0..=Self::RATE.1).contains(&rate)
        {
            return Err(ValidationError::OutOfRange {
                field: "rate",
                min: Self::RATE.0,
                max: Self::RATE.1,
            });
        }
        match self.action {
            Action::Allow if self.ports.is_none() => unsupported("allow rule without ports"),
            Action::Deny if self.source.is_none() => unsupported("deny rule without a source"),
            Action::Deny if self.rate_per_minute.is_some() => unsupported("rate on a deny rule"),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPolicy {
    preset: Option<Preset>,
    icmp: IcmpMode,
    icmp_rate_per_s: u32,
    syn_protection: bool,
    syn_rate_per_s: u32,
    ssh_limit: bool,
    ssh_per_minute: u32,
    log_drops: bool,
    #[serde(default)]
    rules: Vec<Rule>,
}

/// The whole configuration. Only [`FirewallPolicy::new`] and the presets build
/// one, and a message from the web is checked again when it is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawPolicy", into = "RawPolicy")]
pub struct FirewallPolicy {
    preset: Option<Preset>,
    icmp: IcmpMode,
    icmp_rate_per_s: u32,
    syn_protection: bool,
    syn_rate_per_s: u32,
    ssh_limit: bool,
    ssh_per_minute: u32,
    log_drops: bool,
    rules: Vec<Rule>,
}

impl Default for FirewallPolicy {
    fn default() -> Self {
        Self::preset(Preset::Basic, Vec::new())
    }
}

/// The switches of a configuration, without its rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switches {
    pub icmp: IcmpMode,
    pub icmp_rate_per_s: u32,
    pub syn_protection: bool,
    pub syn_rate_per_s: u32,
    pub ssh_limit: bool,
    pub ssh_per_minute: u32,
    pub log_drops: bool,
}

impl FirewallPolicy {
    pub const ICMP_RATE: (u32, u32) = (1, 1_000);
    pub const SYN_RATE: (u32, u32) = (100, 1_000_000);
    pub const SSH_PER_MINUTE: (u32, u32) = (3, 600);

    /// What each preset sets; the rules of the table stay.
    pub fn preset(preset: Preset, rules: Vec<Rule>) -> Self {
        let switches = match preset {
            Preset::Basic => Switches {
                icmp: IcmpMode::Allow,
                icmp_rate_per_s: 10,
                syn_protection: false,
                syn_rate_per_s: 2_000,
                ssh_limit: false,
                ssh_per_minute: 20,
                log_drops: false,
            },
            Preset::Medium => Switches {
                icmp: IcmpMode::Limit,
                icmp_rate_per_s: 10,
                syn_protection: true,
                syn_rate_per_s: 2_000,
                ssh_limit: true,
                ssh_per_minute: 20,
                log_drops: false,
            },
            Preset::Maximum => Switches {
                icmp: IcmpMode::Block,
                icmp_rate_per_s: 5,
                syn_protection: true,
                syn_rate_per_s: 1_000,
                ssh_limit: true,
                ssh_per_minute: 6,
                log_drops: true,
            },
        };
        Self {
            preset: Some(preset),
            icmp: switches.icmp,
            icmp_rate_per_s: switches.icmp_rate_per_s,
            syn_protection: switches.syn_protection,
            syn_rate_per_s: switches.syn_rate_per_s,
            ssh_limit: switches.ssh_limit,
            ssh_per_minute: switches.ssh_per_minute,
            log_drops: switches.log_drops,
            rules,
        }
    }

    /// Switches of the administrator's own; not one of the presets.
    pub fn custom(switches: Switches, rules: Vec<Rule>) -> Result<Self, ValidationError> {
        Self::try_from(RawPolicy {
            preset: None,
            icmp: switches.icmp,
            icmp_rate_per_s: switches.icmp_rate_per_s,
            syn_protection: switches.syn_protection,
            syn_rate_per_s: switches.syn_rate_per_s,
            ssh_limit: switches.ssh_limit,
            ssh_per_minute: switches.ssh_per_minute,
            log_drops: switches.log_drops,
            rules,
        })
    }

    pub fn switches(&self) -> Switches {
        Switches {
            icmp: self.icmp,
            icmp_rate_per_s: self.icmp_rate_per_s,
            syn_protection: self.syn_protection,
            syn_rate_per_s: self.syn_rate_per_s,
            ssh_limit: self.ssh_limit,
            ssh_per_minute: self.ssh_per_minute,
            log_drops: self.log_drops,
        }
    }

    /// The same configuration with another table of rules.
    pub fn with_rules(&self, rules: Vec<Rule>) -> Result<Self, ValidationError> {
        Self::try_from(RawPolicy {
            rules,
            ..self.clone().into()
        })
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn current_preset(&self) -> Option<Preset> {
        self.preset
    }
}

fn within(field: &'static str, value: u32, (min, max): (u32, u32)) -> Result<(), ValidationError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(ValidationError::OutOfRange { field, min, max })
    }
}

impl TryFrom<RawPolicy> for FirewallPolicy {
    type Error = ValidationError;

    fn try_from(raw: RawPolicy) -> Result<Self, Self::Error> {
        within("ping rate", raw.icmp_rate_per_s, Self::ICMP_RATE)?;
        within("SYN rate", raw.syn_rate_per_s, Self::SYN_RATE)?;
        within("SSH rate", raw.ssh_per_minute, Self::SSH_PER_MINUTE)?;
        if raw.rules.len() > MAX_RULES {
            return Err(ValidationError::Unsupported("too many rules"));
        }
        for rule in &raw.rules {
            rule.check()?;
        }
        // A preset that does not match its values is a custom setup.
        let preset = raw.preset.filter(|preset| {
            let table = Self::preset(*preset, Vec::new());
            RawPolicy::from(table).switches_equal(&raw)
        });
        Ok(Self {
            preset,
            icmp: raw.icmp,
            icmp_rate_per_s: raw.icmp_rate_per_s,
            syn_protection: raw.syn_protection,
            syn_rate_per_s: raw.syn_rate_per_s,
            ssh_limit: raw.ssh_limit,
            ssh_per_minute: raw.ssh_per_minute,
            log_drops: raw.log_drops,
            rules: raw.rules,
        })
    }
}

impl RawPolicy {
    fn switches_equal(&self, other: &Self) -> bool {
        self.icmp == other.icmp
            && self.icmp_rate_per_s == other.icmp_rate_per_s
            && self.syn_protection == other.syn_protection
            && self.syn_rate_per_s == other.syn_rate_per_s
            && self.ssh_limit == other.ssh_limit
            && self.ssh_per_minute == other.ssh_per_minute
            && self.log_drops == other.log_drops
    }
}

impl From<FirewallPolicy> for RawPolicy {
    fn from(policy: FirewallPolicy) -> Self {
        Self {
            preset: policy.preset,
            icmp: policy.icmp,
            icmp_rate_per_s: policy.icmp_rate_per_s,
            syn_protection: policy.syn_protection,
            syn_rate_per_s: policy.syn_rate_per_s,
            ssh_limit: policy.ssh_limit,
            ssh_per_minute: policy.ssh_per_minute,
            log_drops: policy.log_drops,
            rules: policy.rules,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_overlap_when_one_holds_the_other() {
        let s = |t: &str| Source::parse(t).unwrap();
        assert!(s("10.0.0.0/8").overlaps(s("10.1.2.3")));
        assert!(s("10.1.2.3").overlaps(s("10.0.0.0/8")));
        assert!(s("10.1.2.3").overlaps(s("10.1.2.3")));
        assert!(!s("10.0.0.0/16").overlaps(s("10.1.0.0/16")));
        assert!(!s("10.0.0.0/8").overlaps(s("2001:db8::1")));
        assert!(s("2001:db8::/32").overlaps(s("2001:db8:1::5")));
    }

    fn allow(ports: &str) -> Rule {
        Rule {
            action: Action::Allow,
            protocol: Protocol::Tcp,
            ports: Some(PortSpan::parse(ports).unwrap()),
            source: None,
            rate_per_minute: None,
            note: String::new(),
        }
    }

    #[test]
    fn ports_are_one_number_or_a_range() {
        assert_eq!(PortSpan::parse("8080").unwrap().to_string(), "8080");
        assert_eq!(
            PortSpan::parse("8000 - 8100").unwrap().to_string(),
            "8000-8100"
        );
        for bad in ["", "0", "70000", "9-8", "a-b", "1-2-3", "80;drop"] {
            assert!(PortSpan::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_source_is_normalised_and_cannot_be_too_wide() {
        assert_eq!(
            Source::parse("203.0.113.77").unwrap().to_string(),
            "203.0.113.77/32"
        );
        assert_eq!(
            Source::parse("10.1.2.3/8").unwrap().to_string(),
            "10.0.0.0/8"
        );
        assert_eq!(
            Source::parse("2001:db8::1/32").unwrap().to_string(),
            "2001:db8::/32"
        );
        assert!(Source::parse("2001:db8::1").unwrap().is_v6());
        for bad in [
            "0.0.0.0/0",
            "10.0.0.0/7",
            "::/0",
            "::/8",
            "1.2.3.4/33",
            "x",
            "1.2.3.4 drop",
            "",
        ] {
            assert!(Source::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_presets_differ_and_keep_the_rules() {
        let rules = vec![allow("8080")];
        let basic = FirewallPolicy::preset(Preset::Basic, rules.clone());
        let medium = FirewallPolicy::preset(Preset::Medium, rules.clone());
        let maximum = FirewallPolicy::preset(Preset::Maximum, rules.clone());
        assert_eq!(basic.switches().icmp, IcmpMode::Allow);
        assert_eq!(medium.switches().icmp, IcmpMode::Limit);
        assert_eq!(maximum.switches().icmp, IcmpMode::Block);
        assert!(!basic.switches().syn_protection && medium.switches().syn_protection);
        assert!(maximum.switches().log_drops && !medium.switches().log_drops);
        assert!(medium.switches().ssh_per_minute > maximum.switches().ssh_per_minute);
        for policy in [basic, medium, maximum] {
            assert_eq!(policy.rules(), rules.as_slice());
            assert!(policy.current_preset().is_some());
        }
    }

    #[test]
    fn changing_a_switch_of_a_preset_makes_it_custom() {
        let mut switches = FirewallPolicy::preset(Preset::Medium, Vec::new()).switches();
        let same = FirewallPolicy::custom(switches, Vec::new()).unwrap();
        assert_eq!(same.current_preset(), None);
        switches.log_drops = true;
        assert!(FirewallPolicy::custom(switches, Vec::new()).is_ok());
        // A stored preset name over other values is not believed.
        let json = serde_json::to_string(&FirewallPolicy::preset(Preset::Maximum, Vec::new()))
            .unwrap()
            .replace("\"log_drops\":true", "\"log_drops\":false");
        let read: FirewallPolicy = serde_json::from_str(&json).unwrap();
        assert_eq!(read.current_preset(), None);
    }

    #[test]
    fn rules_are_checked_by_their_action() {
        let base = FirewallPolicy::default();
        let deny = |source: Option<&str>, ports: Option<&str>| Rule {
            action: Action::Deny,
            protocol: Protocol::Tcp,
            ports: ports.map(|ports| PortSpan::parse(ports).unwrap()),
            source: source.map(|source| Source::parse(source).unwrap()),
            rate_per_minute: None,
            note: "attacker".into(),
        };
        assert!(
            base.with_rules(vec![deny(Some("203.0.113.0/24"), None)])
                .is_ok()
        );
        assert!(
            base.with_rules(vec![deny(Some("203.0.113.9"), Some("22"))])
                .is_ok()
        );
        // A deny with no source would close the port for everybody.
        assert!(base.with_rules(vec![deny(None, Some("22"))]).is_err());
        let mut no_ports = allow("80");
        no_ports.ports = None;
        assert!(base.with_rules(vec![no_ports]).is_err());
        let mut rated_deny = deny(Some("203.0.113.9"), None);
        rated_deny.rate_per_minute = Some(5);
        assert!(base.with_rules(vec![rated_deny]).is_err());
        let mut rate = allow("8080");
        rate.rate_per_minute = Some(0);
        assert!(base.with_rules(vec![rate.clone()]).is_err());
        rate.rate_per_minute = Some(600);
        assert!(base.with_rules(vec![rate]).is_ok());
        let mut note = allow("8080");
        note.note = "x".repeat(41);
        assert!(base.with_rules(vec![note]).is_err());
        assert!(base.with_rules(vec![allow("1"); MAX_RULES + 1]).is_err());
        assert!(base.with_rules(vec![allow("1"); MAX_RULES]).is_ok());
    }

    #[test]
    fn switches_outside_their_range_are_refused_when_read() {
        let json = serde_json::to_string(&FirewallPolicy::default()).unwrap();
        assert!(serde_json::from_str::<FirewallPolicy>(&json).is_ok());
        for (from, to) in [
            ("\"ssh_per_minute\":20", "\"ssh_per_minute\":1"),
            ("\"syn_rate_per_s\":2000", "\"syn_rate_per_s\":5"),
            ("\"icmp_rate_per_s\":10", "\"icmp_rate_per_s\":0"),
        ] {
            assert!(json.contains(from), "{json}");
            assert!(
                serde_json::from_str::<FirewallPolicy>(&json.replace(from, to)).is_err(),
                "{to}"
            );
        }
        let sent = r#"{"preset":null,"icmp":"allow","icmp_rate_per_s":10,"syn_protection":false,"syn_rate_per_s":2000,"ssh_limit":false,"ssh_per_minute":20,"log_drops":false,"rules":[],"raw":"flush ruleset"}"#;
        assert!(serde_json::from_str::<FirewallPolicy>(sent).is_err());
    }
}
