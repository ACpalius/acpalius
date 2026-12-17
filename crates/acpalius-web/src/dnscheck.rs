//! Asks DNS where a name leads and compares it with this server.

use std::net::IpAddr;
use std::time::Duration;

use acpalius_core::pointing::{Pointing, classify};

const WAIT: Duration = Duration::from_secs(6);

pub struct Checked {
    pub pointing: Pointing,
    /// Each address found and whether it is this server's.
    pub addresses: Vec<(IpAddr, bool)>,
}

/// The system resolver's answer for `domain`, A and AAAA together.
pub async fn check(domain: &str, ours: &[IpAddr]) -> Checked {
    let found = tokio::time::timeout(WAIT, tokio::net::lookup_host((domain, 80))).await;
    let mut found: Vec<IpAddr> = match found {
        Ok(Ok(addresses)) => addresses.map(|a| a.ip().to_canonical()).collect(),
        Ok(Err(_)) => Vec::new(),
        Err(_) => {
            return Checked {
                pointing: Pointing::Unknown,
                addresses: Vec::new(),
            };
        }
    };
    found.sort();
    found.dedup();
    Checked {
        pointing: classify(&found, ours),
        addresses: found.iter().map(|a| (*a, ours.contains(a))).collect(),
    }
}
