//! Start-up checks. Until TLS arrives the panel is reachable only from the
//! server itself, typically through an SSH tunnel.

use std::net::SocketAddr;

pub const DEFAULT_LISTEN: &str = "127.0.0.1:8870";

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("listen address must be IP:PORT")]
    Address,
    #[error("the panel has no TLS yet and only listens on loopback addresses")]
    NotLoopback,
    #[error("acpalius-web must not run as root")]
    Root,
}

pub fn parse_listen(value: &str) -> Result<SocketAddr, ConfigError> {
    let address: SocketAddr = value.parse().map_err(|_| ConfigError::Address)?;
    if address.ip().is_loopback() {
        Ok(address)
    } else {
        Err(ConfigError::NotLoopback)
    }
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
    fn only_loopback_addresses_are_accepted() {
        for ok in ["127.0.0.1:8870", "[::1]:8870", "127.0.0.2:1"] {
            assert!(parse_listen(ok).is_ok(), "{ok}");
        }
        for bad in [
            "0.0.0.0:8870",
            "[::]:8870",
            "192.168.1.5:8870",
            "203.0.113.9:80",
        ] {
            assert_eq!(parse_listen(bad), Err(ConfigError::NotLoopback), "{bad}");
        }
        assert_eq!(parse_listen("localhost"), Err(ConfigError::Address));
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
