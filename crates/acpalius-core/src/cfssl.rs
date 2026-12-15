//! What a person may ask of Cloudflare about encryption: the mode of the zone
//! and an Origin CA certificate for the server behind it.

use serde::{Deserialize, Serialize};

/// How Cloudflare talks to the server behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CfSslMode {
    Off,
    Flexible,
    Full,
    Strict,
}

impl CfSslMode {
    /// As Cloudflare names it.
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "off" => Self::Off,
            "flexible" => Self::Flexible,
            "full" => Self::Full,
            "strict" => Self::Strict,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Flexible => "flexible",
            Self::Full => "full",
            Self::Strict => "strict",
        }
    }
}

/// The only modes the panel sets. Off and Flexible send traffic to the server
/// unencrypted and are left to Cloudflare's own dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChosenMode {
    Full,
    Strict,
}

impl ChosenMode {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "full" => Some(Self::Full),
            "strict" => Some(Self::Strict),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Strict => "strict",
        }
    }

    pub fn mode(self) -> CfSslMode {
        match self {
            Self::Full => CfSslMode::Full,
            Self::Strict => CfSslMode::Strict,
        }
    }
}

/// How long an Origin CA certificate lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginValidity {
    Days90,
    Year1,
    Years15,
}

impl OriginValidity {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "90" => Some(Self::Days90),
            "365" => Some(Self::Year1),
            "5475" => Some(Self::Years15),
            _ => None,
        }
    }

    pub fn days(self) -> u32 {
        match self {
            Self::Days90 => 90,
            Self::Year1 => 365,
            Self::Years15 => 5475,
        }
    }
}

/// The zone's mode, and whether the domain goes through Cloudflare's proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CfSslState {
    pub mode: CfSslMode,
    pub proxied: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_full_modes_can_be_chosen() {
        assert_eq!(ChosenMode::parse("strict"), Some(ChosenMode::Strict));
        assert_eq!(ChosenMode::parse("full"), Some(ChosenMode::Full));
        for other in ["off", "flexible", "", "Full", "origin_pull"] {
            assert_eq!(ChosenMode::parse(other), None, "{other}");
        }
        assert_eq!(ChosenMode::Strict.mode().as_str(), "strict");
    }

    #[test]
    fn cloudflare_names_round_trip() {
        for mode in [
            CfSslMode::Off,
            CfSslMode::Flexible,
            CfSslMode::Full,
            CfSslMode::Strict,
        ] {
            assert_eq!(CfSslMode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(CfSslMode::parse("origin_pull"), None);
    }

    #[test]
    fn validities_are_the_ones_on_offer() {
        assert_eq!(
            OriginValidity::parse("5475").map(OriginValidity::days),
            Some(5475)
        );
        assert_eq!(
            OriginValidity::parse("90").map(OriginValidity::days),
            Some(90)
        );
        assert_eq!(OriginValidity::parse("1"), None);
        assert_eq!(OriginValidity::parse("30"), None);
    }
}
