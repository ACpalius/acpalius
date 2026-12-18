//! The DNS servers the server itself asks. The panel offers a few well known
//! ones and an own list; nothing here is a DNS server.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::validation::ValidationError;

/// Where the choice is kept.
pub const RESOLVER_SETTING: &str = "dns_resolver";
/// More than this is never asked, and the system takes no more.
const MAX_CUSTOM: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolver {
    /// What the provider's network hands out; the panel changes nothing.
    System,
    Cloudflare,
    Google,
    Quad9,
    Custom(Vec<IpAddr>),
}

impl Resolver {
    pub const NAMES: [&'static str; 5] = ["system", "cloudflare", "google", "quad9", "custom"];

    pub fn name(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Cloudflare => "cloudflare",
            Self::Google => "google",
            Self::Quad9 => "quad9",
            Self::Custom(_) => "custom",
        }
    }

    /// The addresses to ask, in order. Empty for the system's own.
    pub fn addresses(&self) -> Vec<IpAddr> {
        let list = |texts: &[&str]| texts.iter().filter_map(|text| text.parse().ok()).collect();
        match self {
            Self::System => Vec::new(),
            Self::Cloudflare => list(&[
                "1.1.1.1",
                "1.0.0.1",
                "2606:4700:4700::1111",
                "2606:4700:4700::1001",
            ]),
            Self::Google => list(&[
                "8.8.8.8",
                "8.8.4.4",
                "2001:4860:4860::8888",
                "2001:4860:4860::8844",
            ]),
            Self::Quad9 => list(&["9.9.9.9", "149.112.112.112", "2620:fe::fe", "2620:fe::9"]),
            Self::Custom(addresses) => addresses.clone(),
        }
    }

    /// From the form: the choice and, for `custom`, the typed list.
    pub fn parse(choice: &str, custom: &str) -> Result<Self, ValidationError> {
        match choice {
            "system" => Ok(Self::System),
            "cloudflare" => Ok(Self::Cloudflare),
            "google" => Ok(Self::Google),
            "quad9" => Ok(Self::Quad9),
            "custom" => Self::custom(custom),
            _ => Err(ValidationError::Unsupported("DNS servers")),
        }
    }

    fn custom(text: &str) -> Result<Self, ValidationError> {
        let mut addresses: Vec<IpAddr> = Vec::new();
        for word in text.split(|c: char| c.is_whitespace() || c == ',') {
            if word.is_empty() {
                continue;
            }
            let address: IpAddr = word
                .parse()
                .map_err(|_| ValidationError::Unsupported("DNS server address"))?;
            // Nothing that cannot be a server somebody else runs.
            let unusable = address.is_unspecified()
                || address.is_loopback()
                || address.is_multicast()
                || address == IpAddr::from([255, 255, 255, 255]);
            if unusable {
                return Err(ValidationError::Unsupported("DNS server address"));
            }
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        if addresses.is_empty() || addresses.len() > MAX_CUSTOM {
            return Err(ValidationError::Unsupported("DNS server list"));
        }
        Ok(Self::Custom(addresses))
    }

    /// The text kept in `state.db`.
    pub fn stored(&self) -> String {
        match self {
            Self::Custom(addresses) => {
                let list: Vec<String> = addresses.iter().map(ToString::to_string).collect();
                format!("custom:{}", list.join(","))
            }
            other => other.name().to_owned(),
        }
    }

    /// Back from `stored`; anything unreadable is the system's own.
    pub fn from_stored(text: &str) -> Self {
        match text.strip_prefix("custom:") {
            Some(list) => Self::custom(list).unwrap_or(Self::System),
            None => Self::parse(text, "").unwrap_or(Self::System),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_choices_have_addresses_and_the_system_none() {
        assert!(Resolver::System.addresses().is_empty());
        for resolver in [Resolver::Cloudflare, Resolver::Google, Resolver::Quad9] {
            assert_eq!(resolver.addresses().len(), 4, "{resolver:?}");
        }
        assert_eq!(
            Resolver::Cloudflare.addresses()[0],
            "1.1.1.1".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn a_custom_list_is_checked_and_kept_in_order() {
        let resolver = Resolver::parse("custom", "9.9.9.9, 1.1.1.1\n9.9.9.9 2606:4700:4700::1111");
        let Ok(Resolver::Custom(list)) = resolver else {
            panic!("{resolver:?}");
        };
        assert_eq!(list.len(), 3);
        assert_eq!(list[0], "9.9.9.9".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn what_cannot_be_a_server_is_refused() {
        for text in [
            "",
            "example.com",
            "0.0.0.0",
            "127.0.0.1",
            "::1",
            "224.0.0.1",
            "255.255.255.255",
            "1.1.1.1 1.0.0.1 8.8.8.8 8.8.4.4 9.9.9.9",
            "1.1.1.1; rm -rf /",
        ] {
            assert!(Resolver::parse("custom", text).is_err(), "{text}");
        }
        assert!(Resolver::parse("other", "").is_err());
    }

    #[test]
    fn a_choice_survives_being_stored() {
        for resolver in [
            Resolver::System,
            Resolver::Google,
            Resolver::Custom(vec!["10.0.0.2".parse().unwrap()]),
        ] {
            assert_eq!(Resolver::from_stored(&resolver.stored()), resolver);
        }
        assert_eq!(Resolver::from_stored("custom:nonsense"), Resolver::System);
    }
}
