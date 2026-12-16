//! Where Cloudflare's edge is. A site that takes only Cloudflare's traffic
//! lets these addresses through and refuses the rest, and reads the visitor's
//! address from the header Cloudflare puts on the request, which only these
//! addresses may set.
//!
//! The list is Cloudflare's own (<https://www.cloudflare.com/ips/>). It
//! changes rarely; a change comes with a new release.

/// IPv4 then IPv6, each a network in CIDR form.
pub const RANGES: [&str; 22] = [
    "173.245.48.0/20",
    "103.21.244.0/22",
    "103.22.200.0/22",
    "103.31.4.0/22",
    "141.101.64.0/18",
    "108.162.192.0/18",
    "190.93.240.0/20",
    "188.114.96.0/20",
    "197.234.240.0/22",
    "198.41.128.0/17",
    "162.158.0.0/15",
    "104.16.0.0/13",
    "104.24.0.0/14",
    "172.64.0.0/13",
    "131.0.72.0/22",
    "2400:cb00::/32",
    "2606:4700::/32",
    "2803:f800::/32",
    "2405:b500::/32",
    "2405:8100::/32",
    "2a06:98c0::/29",
    "2c0f:f248::/32",
];

#[cfg(test)]
mod tests {
    use super::RANGES;
    use crate::validation::IpNetwork;

    #[test]
    fn every_range_is_a_network_and_none_is_this_server_or_private() {
        for range in RANGES {
            let network = IpNetwork::parse(range).unwrap_or_else(|_| panic!("{range}"));
            assert_eq!(network.to_string(), range);
            assert!(
                !range.starts_with("10.")
                    && !range.starts_with("127.")
                    && !range.starts_with("192.168.")
            );
        }
    }

    #[test]
    fn there_are_no_repeats() {
        let mut sorted = RANGES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), RANGES.len());
    }
}
