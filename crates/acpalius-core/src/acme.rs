//! What a person asks of Let's Encrypt for a site.

use serde::{Deserialize, Serialize};

/// How the domain is proven to be theirs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcmeMethod {
    /// A file under `/.well-known/acme-challenge/` on port 80.
    Http,
    /// A TXT record, made in the person's own Cloudflare account.
    Dns,
}

impl AcmeMethod {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "http" => Some(Self::Http),
            "dns" => Some(Self::Dns),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Dns => "dns",
        }
    }
}

/// The names on the certificate and how they are proven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcmePlan {
    pub method: AcmeMethod,
    /// `www.` in front of the domain, too.
    pub include_www: bool,
    /// `*.` in front of the domain, too.
    pub wildcard: bool,
}

impl AcmePlan {
    /// A wildcard can only be proven in DNS, and it already covers `www`.
    pub fn new(method: AcmeMethod, include_www: bool, wildcard: bool) -> Option<Self> {
        if wildcard && method != AcmeMethod::Dns {
            return None;
        }
        Some(Self {
            method,
            include_www: include_www && !wildcard,
            wildcard,
        })
    }

    /// The names, domain first.
    pub fn names(&self, domain: &str) -> Vec<String> {
        let mut names = vec![domain.to_owned()];
        if self.wildcard {
            names.push(format!("*.{domain}"));
        } else if self.include_www && !domain.starts_with("www.") {
            names.push(format!("www.{domain}"));
        }
        names
    }
}

/// Why asking Let's Encrypt did not work. Codes travel to the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AcmeProblem {
    #[error("the account has no e-mail address")]
    NoEmail,
    #[error("Let's Encrypt could not prove the domain")]
    Challenge,
    #[error("Let's Encrypt could not be reached or refused")]
    Server,
    #[error("a wildcard needs DNS and a connected Cloudflare account")]
    Method,
    #[error("the panel has no public name to get a certificate for")]
    NoPanelName,
    #[error("only an administrator can get the panel's certificate")]
    NotAdmin,
    #[error("an order for this site is running or has just failed")]
    Busy,
}

impl AcmeProblem {
    pub const ALL: [Self; 7] = [
        Self::NoEmail,
        Self::Challenge,
        Self::Server,
        Self::Method,
        Self::NoPanelName,
        Self::NotAdmin,
        Self::Busy,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::NoEmail => "acme_no_email",
            Self::Challenge => "acme_challenge",
            Self::Server => "acme_server",
            Self::Method => "acme_method",
            Self::NoPanelName => "acme_no_panel",
            Self::NotAdmin => "acme_not_admin",
            Self::Busy => "acme_busy",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|problem| problem.code() == code)
    }
}

/// Where an order stands, step by step. The percent is what the panel draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcmeStage {
    Preparing,
    Vhost,
    Account,
    Order,
    Proving,
    Issuing,
    Installing,
    Done,
}

impl AcmeStage {
    pub fn percent(self) -> u8 {
        match self {
            Self::Preparing => 5,
            Self::Vhost => 15,
            Self::Account => 30,
            Self::Order => 45,
            Self::Proving => 60,
            Self::Issuing => 80,
            Self::Installing => 92,
            Self::Done => 100,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Vhost => "vhost",
            Self::Account => "account",
            Self::Order => "order",
            Self::Proving => "proving",
            Self::Issuing => "issuing",
            Self::Installing => "installing",
            Self::Done => "done",
        }
    }
}

/// How the newest order of a site is going. `error` is a problem code once it failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcmeProgress {
    pub running: bool,
    pub stage: AcmeStage,
    pub error: String,
    /// What Let's Encrypt reported about a failed proof, in its own words.
    #[serde(default)]
    pub detail: String,
}

/// The settings row that says Let's Encrypt's test servers are used.
pub const ACME_STAGING_SETTING: &str = "acme_staging";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wildcard_needs_dns_and_covers_www() {
        assert_eq!(AcmePlan::new(AcmeMethod::Http, true, true), None);
        let plan = AcmePlan::new(AcmeMethod::Dns, true, true).unwrap();
        assert_eq!(plan.names("example.com"), ["example.com", "*.example.com"]);
    }

    #[test]
    fn www_is_the_default_second_name() {
        let plan = AcmePlan::new(AcmeMethod::Http, true, false).unwrap();
        assert_eq!(
            plan.names("example.com"),
            ["example.com", "www.example.com"]
        );
        assert_eq!(plan.names("www.example.com"), ["www.example.com"]);
        let bare = AcmePlan::new(AcmeMethod::Http, false, false).unwrap();
        assert_eq!(bare.names("example.com"), ["example.com"]);
    }

    #[test]
    fn methods_and_problems_round_trip() {
        assert_eq!(AcmeMethod::parse("dns"), Some(AcmeMethod::Dns));
        assert_eq!(AcmeMethod::parse("tls-alpn"), None);
        for problem in AcmeProblem::ALL {
            assert_eq!(AcmeProblem::from_code(problem.code()), Some(problem));
        }
    }
}
