//! DNS records of a site, as typed values. The names are always inside the
//! site's own domain, the content is checked for its type, and a record is
//! only ever changed by an id that the zone itself handed out.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

use crate::validation::DomainName;

/// Why a DNS request was not carried out. The codes travel between the daemon
/// and the panel and name the text the person sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DnsProblem {
    #[error("no Cloudflare account is connected")]
    NotConnected,
    #[error("the domain is not in the connected Cloudflare account")]
    NoZone,
    #[error("the record is not valid")]
    Invalid,
    #[error("the record does not belong to this site")]
    Foreign,
    #[error("Cloudflare did not accept the token")]
    Token,
    /// The token is good, but not for this: a permission it lacks, or an
    /// address it is limited to.
    #[error("the token is not allowed to do this")]
    Permission,
    #[error("Cloudflare refused or could not be reached")]
    Api,
    #[error("Email Routing works on the whole zone, so only for a domain that is a zone itself")]
    NotApex,
    #[error("the destination address is not verified yet")]
    Unverified,
}

impl DnsProblem {
    pub const ALL: [Self; 9] = [
        Self::NotConnected,
        Self::NoZone,
        Self::Invalid,
        Self::Foreign,
        Self::Token,
        Self::Permission,
        Self::Api,
        Self::NotApex,
        Self::Unverified,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::NotConnected => "dns_no_token",
            Self::NoZone => "dns_no_zone",
            Self::Invalid => "dns_invalid",
            Self::Foreign => "dns_foreign",
            Self::Token => "dns_token",
            Self::Permission => "dns_permission",
            Self::Api => "dns_api",
            Self::NotApex => "email_apex",
            Self::Unverified => "email_unverified",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|problem| problem.code() == code)
    }
}

/// The record types a person may add or change. Others stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DnsType {
    A,
    #[serde(rename = "AAAA")]
    Aaaa,
    #[serde(rename = "CNAME")]
    Cname,
    #[serde(rename = "TXT")]
    Txt,
    #[serde(rename = "MX")]
    Mx,
}

impl DnsType {
    pub const ALL: [Self; 5] = [Self::A, Self::Aaaa, Self::Cname, Self::Txt, Self::Mx];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Aaaa => "AAAA",
            Self::Cname => "CNAME",
            Self::Txt => "TXT",
            Self::Mx => "MX",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str().eq_ignore_ascii_case(text))
    }

    /// Only these can go through Cloudflare's proxy.
    pub fn can_proxy(self) -> bool {
        matches!(self, Self::A | Self::Aaaa | Self::Cname)
    }
}

/// The id Cloudflare gives a record or a zone: 32 hex characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CfId(String);

impl CfId {
    pub fn parse(text: &str) -> Result<Self, DnsProblem> {
        if text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            Ok(Self(text.to_owned()))
        } else {
            Err(DnsProblem::Invalid)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CfId {
    type Error = DnsProblem;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text)
    }
}

impl From<CfId> for String {
    fn from(id: CfId) -> Self {
        id.0
    }
}

impl fmt::Display for CfId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether `name` is the domain or below it.
pub fn within(name: &str, domain: &DomainName) -> bool {
    let (name, domain) = (name.to_ascii_lowercase(), domain.as_str());
    name == domain
        || name
            .strip_suffix(domain)
            .is_some_and(|rest| rest.ends_with('.') && rest.len() > 1)
}

const MAX_TXT: usize = 450;

/// A record to create or change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DnsRecordInput {
    pub kind: DnsType,
    /// The whole name, inside the site's domain.
    pub name: String,
    pub content: String,
    /// `1` is Cloudflare's "automatic".
    pub ttl: u32,
    pub proxied: bool,
    /// Of an MX record only.
    pub priority: Option<u16>,
}

fn label_ok(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// `@`, `www` or `www.example.com` become a whole name inside `domain`.
pub fn full_name(domain: &DomainName, typed: &str) -> Result<String, DnsProblem> {
    let typed = typed.trim().to_ascii_lowercase();
    let name = if typed.is_empty() || typed == "@" {
        domain.as_str().to_owned()
    } else if within(&typed, domain) {
        typed
    } else {
        format!("{typed}.{}", domain.as_str())
    };
    let relative = name
        .strip_suffix(domain.as_str())
        .unwrap_or_default()
        .strip_suffix('.')
        .unwrap_or_default();
    // One `*` label is allowed, and only first. The apex has no labels.
    let labels_ok = relative.is_empty() && name == domain.as_str()
        || relative
            .split('.')
            .enumerate()
            .all(|(index, label)| label_ok(label) || (index == 0 && label == "*"));
    if name.len() <= 253 && within(&name, domain) && labels_ok {
        Ok(name)
    } else {
        Err(DnsProblem::Invalid)
    }
}

impl DnsRecordInput {
    /// What a form said, checked against the site's domain.
    pub fn new(
        domain: &DomainName,
        kind: DnsType,
        name: &str,
        content: &str,
        ttl: u32,
        proxied: bool,
        priority: Option<u16>,
    ) -> Result<Self, DnsProblem> {
        let mut content = content.trim().to_owned();
        if matches!(kind, DnsType::Cname | DnsType::Mx) {
            content.make_ascii_lowercase();
        }
        let record = Self {
            kind,
            name: full_name(domain, name)?,
            content,
            ttl: if proxied { 1 } else { ttl },
            proxied,
            priority,
        };
        record.check(domain)?;
        Ok(record)
    }

    /// The daemon runs this again on what it receives.
    pub fn check(&self, domain: &DomainName) -> Result<(), DnsProblem> {
        if !within(&self.name, domain) || full_name(domain, &self.name)? != self.name {
            return Err(DnsProblem::Invalid);
        }
        let content_ok = match self.kind {
            DnsType::A => self.content.parse::<Ipv4Addr>().is_ok(),
            DnsType::Aaaa => self.content.parse::<Ipv6Addr>().is_ok(),
            DnsType::Cname | DnsType::Mx => {
                DomainName::parse(&self.content).is_ok() && self.content != self.name
            }
            DnsType::Txt => {
                (1..=MAX_TXT).contains(&self.content.chars().count())
                    && !self.content.chars().any(char::is_control)
            }
        };
        let ttl_ok = self.ttl == 1 || (60..=86_400).contains(&self.ttl);
        let proxy_ok = !self.proxied || (self.kind.can_proxy() && self.ttl == 1);
        let priority_ok = (self.kind == DnsType::Mx) == self.priority.is_some();
        // A CNAME stands alone at its name; the apex cannot be one.
        let cname_ok = self.kind != DnsType::Cname || self.name != domain.as_str();
        if content_ok && ttl_ok && proxy_ok && priority_ok && cname_ok {
            Ok(())
        } else {
            Err(DnsProblem::Invalid)
        }
    }
}

/// A record as the zone holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsRecord {
    pub id: CfId,
    /// As Cloudflare names it; types the panel does not edit are shown only.
    pub kind: String,
    pub name: String,
    pub content: String,
    pub ttl: u32,
    pub proxied: bool,
    pub priority: Option<u16>,
}

impl DnsRecord {
    pub fn editable(&self) -> bool {
        DnsType::parse(&self.kind).is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    pub id: CfId,
    pub name: String,
}

/// The zone of a site's domain and the records of the site in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsView {
    pub zone: Zone,
    pub records: Vec<DnsRecord>,
}

/// The zone names to try for `domain`, longest first, never a bare TLD.
pub fn zone_candidates(domain: &DomainName) -> Vec<String> {
    let labels: Vec<&str> = domain.as_str().split('.').collect();
    (0..labels.len().saturating_sub(1))
        .map(|start| labels[start..].join("."))
        .collect()
}

#[cfg(test)]
mod tests;
