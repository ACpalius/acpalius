//! Refuses connections opened by site users. The panel listens on loopback,
//! which the code of every hosted site can reach too; without this a hostile
//! site could guess passwords or lock the administrator out.

use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

const SITE_USER_PREFIX: &str = "site_";

/// An address as `/proc/net/tcp*` prints it: each 32 bit word of the address
/// in host (little endian) order, then the port.
fn encode(address: IpAddr, port: u16) -> String {
    let octets = match address {
        IpAddr::V4(ip) => ip.octets().to_vec(),
        IpAddr::V6(ip) => ip.octets().to_vec(),
    };
    let mut text = String::new();
    for word in octets.chunks(4) {
        for byte in word.iter().rev() {
            // Writing to a String cannot fail.
            let _ = write!(text, "{byte:02X}");
        }
    }
    let _ = write!(text, ":{port:04X}");
    text
}

/// The user id owning the client end of a connection to `server`. `None` when
/// no live socket matches.
pub fn owner_uid(tables: &[&str], client: SocketAddr, server: SocketAddr) -> Option<u32> {
    let ends = |address: SocketAddr| {
        let plain = encode(address.ip(), address.port());
        // An IPv6 socket talking to IPv4 is listed with a mapped address.
        let mapped = match address.ip() {
            IpAddr::V4(ip) => Some(encode(ip.to_ipv6_mapped().into(), address.port())),
            IpAddr::V6(_) => None,
        };
        [Some(plain), mapped]
    };
    let (locals, remotes) = (ends(client), ends(server));

    tables
        .iter()
        .flat_map(|table| table.lines())
        .find_map(|line| {
            let fields: Vec<&str> = line.split_ascii_whitespace().collect();
            let (local, remote) = (*fields.get(1)?, *fields.get(2)?);
            let matches = locals.iter().flatten().any(|end| end == local)
                && remotes.iter().flatten().any(|end| end == remote);
            // Inode 0: the owner closed it and the uid column no longer means it.
            if !matches || *fields.get(9)? == "0" {
                return None;
            }
            fields.get(7)?.parse().ok()
        })
}

/// Whether `/etc/passwd` names `uid` as a site account.
pub fn is_site_user(passwd: &str, uid: u32) -> bool {
    passwd.lines().any(|line| {
        let mut fields = line.split(':');
        let name = fields.next().unwrap_or_default();
        name.starts_with(SITE_USER_PREFIX)
            && fields.nth(1).and_then(|id| id.parse().ok()) == Some(uid)
    })
}

fn allowed(client: SocketAddr, server: SocketAddr) -> std::io::Result<bool> {
    let tcp = std::fs::read_to_string("/proc/net/tcp")?;
    // Missing when IPv6 is switched off.
    let tcp6 = std::fs::read_to_string("/proc/net/tcp6").unwrap_or_default();
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    // Unknown owner is refused.
    Ok(owner_uid(&[&tcp, &tcp6], client, server).is_some_and(|uid| !is_site_user(&passwd, uid)))
}

/// Middleware for the listening socket at `server`.
pub async fn refuse_site_users(
    State(server): State<SocketAddr>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    match allowed(client, server) {
        Ok(true) => next.run(request).await,
        Ok(false) => StatusCode::FORBIDDEN.into_response(),
        Err(error) => {
            tracing::error!(%error, "cannot tell who connected");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

#[cfg(test)]
mod tests;
