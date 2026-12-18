//! Start-up checks. Until the panel is given a domain it listens on every
//! address, so a new server can be signed in to at `https://IP:8870`. With a
//! domain, the daemon moves it to loopback behind OpenResty and TLS.

use std::net::SocketAddr;

pub const DEFAULT_LISTEN: &str = "0.0.0.0:8870";

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("listen address must be IP:PORT")]
    Address,
    #[error("acpalius-web must not run as root")]
    Root,
}

pub fn parse_listen(value: &str) -> Result<SocketAddr, ConfigError> {
    value.parse().map_err(|_| ConfigError::Address)
}

/// Whether `/proc/self/status` shows any of the process's user ids as root.
pub fn runs_as_root(status: &str) -> bool {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .is_some_and(|ids| ids.split_whitespace().any(|id| id == "0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_and_public_addresses_are_both_accepted() {
        for ok in [
            "127.0.0.1:8870",
            "[::1]:8870",
            "0.0.0.0:8870",
            "[::]:8870",
            "192.168.1.5:8870",
        ] {
            assert!(parse_listen(ok).is_ok(), "{ok}");
        }
        assert_eq!(DEFAULT_LISTEN, "0.0.0.0:8870");
    }

    #[test]
    fn a_bad_address_is_refused() {
        for bad in ["localhost", "8870", "0.0.0.0", "1.2.3.4:99999"] {
            assert_eq!(parse_listen(bad), Err(ConfigError::Address), "{bad}");
        }
    }

    #[test]
    fn root_is_detected_from_any_user_id() {
        assert!(runs_as_root("Name:\tx\nUid:\t0\t0\t0\t0\n"));
        assert!(runs_as_root("Uid:\t998\t0\t998\t998\n"));
        assert!(!runs_as_root(
            "Uid:\t998\t998\t998\t998\nGid:\t0\t0\t0\t0\n"
        ));
    }
}
