//! Where a domain's DNS records lead, compared with this server's addresses.

use std::net::IpAddr;

use crate::cloudflare_ips::RANGES;
use crate::validation::IpNetwork;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointing {
    /// Every address is this server's.
    Here,
    /// Some are, some are not: visitors reach two different places.
    Partly,
    /// None is.
    Elsewhere,
    /// Cloudflare answers for the name; where it forwards cannot be seen.
    Cloudflare,
    /// The name has no address: not set up, or the domain is gone.
    Missing,
    /// DNS did not answer in time.
    Unknown,
}

fn behind_cloudflare(address: IpAddr) -> bool {
    RANGES
        .iter()
        .filter_map(|range| IpNetwork::parse(range).ok())
        .any(|network| network.contains(address))
}

/// What the addresses a lookup found mean for a server that has `ours`.
pub fn classify(found: &[IpAddr], ours: &[IpAddr]) -> Pointing {
    if found.is_empty() {
        return Pointing::Missing;
    }
    let here = found
        .iter()
        .filter(|address| ours.contains(address))
        .count();
    if here == found.len() {
        Pointing::Here
    } else if here > 0 {
        Pointing::Partly
    } else if found.iter().all(|address| behind_cloudflare(*address)) {
        Pointing::Cloudflare
    } else {
        Pointing::Elsewhere
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(addresses: &[&str]) -> Vec<IpAddr> {
        addresses.iter().filter_map(|a| a.parse().ok()).collect()
    }

    #[test]
    fn each_case_is_told_apart() {
        let ours = list(&["203.0.113.7", "2001:db8::7"]);
        let says = |found: &[&str]| classify(&list(found), &ours);
        assert_eq!(says(&["203.0.113.7", "2001:db8::7"]), Pointing::Here);
        assert_eq!(says(&["203.0.113.7", "2001:db8::9"]), Pointing::Partly);
        assert_eq!(says(&["198.51.100.1"]), Pointing::Elsewhere);
        assert_eq!(says(&["104.16.1.1", "2606:4700::1"]), Pointing::Cloudflare);
        assert_eq!(says(&[]), Pointing::Missing);
    }
}
