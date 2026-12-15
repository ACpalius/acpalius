//! Cloudflare Email Routing for a site, as typed values. A rule can only be
//! about an address in the site's own domain: the panel and the daemon build
//! the matcher themselves from a checked local part and the site's domain, and
//! a rule is only ever touched by an id the zone itself handed out, after its
//! matcher has been seen to lie in that domain.

use serde::{Deserialize, Serialize};

use crate::admin::EmailAddress;
use crate::dns::{CfId, DnsProblem, Zone};
use crate::validation::DomainName;

/// Most rules shown or kept per site (Cloudflare's own limit is 200).
pub const MAX_RULES: usize = 200;
const MAX_NAME: usize = 64;

/// The part before the `@` of an address in the site's domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LocalPart(String);

impl LocalPart {
    pub fn parse(text: &str) -> Result<Self, DnsProblem> {
        let text = text.trim().to_ascii_lowercase();
        let ok = (1..=64).contains(&text.len())
            && text
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._+-".contains(&b))
            && !text.starts_with('.')
            && !text.ends_with('.')
            && !text.contains("..");
        if ok {
            Ok(Self(text))
        } else {
            Err(DnsProblem::Invalid)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The whole address in `domain`.
    pub fn address_in(&self, domain: &DomainName) -> String {
        format!("{}@{domain}", self.0)
    }
}

impl TryFrom<String> for LocalPart {
    type Error = DnsProblem;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text)
    }
}

impl From<LocalPart> for String {
    fn from(part: LocalPart) -> Self {
        part.0
    }
}

/// What a rule does with the mail it matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", content = "to", rename_all = "snake_case")]
pub enum Action {
    /// Send it on to one verified destination address.
    Forward(EmailAddress),
    /// Throw it away.
    Drop,
}

/// A name for a rule: printable, short.
fn name_ok(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.chars().count()) && !name.chars().any(char::is_control)
}

/// A rule to create or change. The matcher is not part of it: it is always
/// `local@domain` of the site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmailRuleInput {
    pub name: String,
    pub local: LocalPart,
    pub action: Action,
    pub enabled: bool,
}

impl EmailRuleInput {
    /// What a form said. An empty name becomes the address.
    pub fn new(name: &str, local: &str, action: Action, enabled: bool) -> Result<Self, DnsProblem> {
        let local = LocalPart::parse(local)?;
        let name = name.trim();
        let name = if name.is_empty() {
            local.as_str().to_owned()
        } else {
            name.to_owned()
        };
        let rule = Self {
            name,
            local,
            action,
            enabled,
        };
        rule.check()?;
        Ok(rule)
    }

    /// The daemon runs this again on what it receives.
    pub fn check(&self) -> Result<(), DnsProblem> {
        if name_ok(&self.name) && LocalPart::parse(self.local.as_str()).is_ok() {
            Ok(())
        } else {
            Err(DnsProblem::Invalid)
        }
    }
}

/// What happens to mail no rule matched, anywhere in the site's domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatchAllInput {
    pub action: Action,
    pub enabled: bool,
}

/// What a rule does, as the zone has it. Other actions (a Worker, say) are
/// shown but not changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionView {
    Forward(String),
    Drop,
    Other,
}

impl ActionView {
    /// The action the panel could write back, if it is one of its own.
    pub fn editable(&self) -> Option<Action> {
        match self {
            Self::Forward(to) => EmailAddress::parse(to).ok().map(Action::Forward),
            Self::Drop => Some(Action::Drop),
            Self::Other => None,
        }
    }
}

/// A rule of the site as the zone holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailRule {
    pub id: CfId,
    pub name: String,
    pub enabled: bool,
    /// The part before the `@`.
    pub local: String,
    pub action: ActionView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatchAllView {
    pub enabled: bool,
    pub action: ActionView,
}

/// A destination address of the Cloudflare account. These belong to the
/// account, not to one domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    pub id: CfId,
    pub email: String,
    pub verified: bool,
}

/// Email Routing of a site's domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailView {
    pub zone: Zone,
    /// Cloudflare's own word for how far the setup is.
    pub status: String,
    pub enabled: bool,
    pub rules: Vec<EmailRule>,
    pub catch_all: Option<CatchAllView>,
    pub destinations: Vec<Destination>,
}

/// The local part of `address` when it lies in `domain` (its apex, not a
/// subdomain of it).
pub fn local_in(address: &str, domain: &DomainName) -> Option<String> {
    let address = address.to_ascii_lowercase();
    let local = address.strip_suffix(&format!("@{domain}"))?;
    LocalPart::parse(local).ok().map(|part| part.0)
}

#[cfg(test)]
mod tests;
