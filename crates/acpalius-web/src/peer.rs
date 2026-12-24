//! Refuses connections opened by site users. The code of every hosted site can
//! reach the panel, on loopback or through the server's own address; without
//! this a hostile site could guess passwords or lock the administrator out.
//! A client that is not on this server is not looked up: it has no socket here.

use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;

use acpalius_core::validation::SiteUser;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// Accounts of sites made before they carried a comment.
const OLD_SITE_PREFIX: &str = "site_";
/// The account of the OpenResty workers, which proxy the panel's public name.
const PROXY_USER: &str = "www-data";

/// Marks a request that came through that proxy.
#[derive(Debug, Clone, Copy)]
pub struct Proxied;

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
    // A listener on every address does not know which one was dialled.
    let any_address = server.ip().is_unspecified();
    let port_suffix = format!(":{:04X}", server.port());

    tables
        .iter()
        .flat_map(|table| table.lines())
        .find_map(|line| {
            let fields: Vec<&str> = line.split_ascii_whitespace().collect();
            let (local, remote) = (*fields.get(1)?, *fields.get(2)?);
            let matches = locals.iter().flatten().any(|end| end == local)
                && (remotes.iter().flatten().any(|end| end == remote)
                    || (any_address && remote.ends_with(&port_suffix)));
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
        let id = fields.nth(1).and_then(|id| id.parse().ok());
        // `gid` comes between the id and the comment.
        let comment = fields.nth(1).unwrap_or_default();
        id == Some(uid)
            && (comment == SiteUser::ACCOUNT_COMMENT || name.starts_with(OLD_SITE_PREFIX))
    })
}

/// Whether `/etc/passwd` names `uid` as the proxy.
pub fn is_proxy_user(passwd: &str, uid: u32) -> bool {
    passwd.lines().any(|line| {
        let mut fields = line.split(':');
        fields.next() == Some(PROXY_USER)
            && fields.nth(1).and_then(|id| id.parse().ok()) == Some(uid)
    })
}

/// Whether `address` belongs to this server. Binding to an address that is not
/// one of its own fails, which tells without reading any table.
pub fn is_local_address(client: SocketAddr) -> bool {
    let address = client.ip().to_canonical();
    if address.is_loopback() {
        return true;
    }
    let mut own = SocketAddr::new(address, 0);
    // A link-local address binds only with the interface it belongs to.
    if let (SocketAddr::V6(own), SocketAddr::V6(client)) = (&mut own, client) {
        own.set_scope_id(client.scope_id());
    }
    UdpSocket::bind(own).is_ok()
}

/// What the check needs to know about this server.
#[derive(Debug, Clone)]
pub struct Guard {
    /// The listening socket.
    pub server: SocketAddr,
    /// Public addresses of the server that no interface carries (NAT). A
    /// connection from one may be a local one that was rewritten.
    pub public: Arc<[IpAddr]>,
}

impl Guard {
    /// Whether a connection from `client` is served at all.
    pub fn admits(&self, client: SocketAddr) -> bool {
        matches!(allowed(client, self), Ok(Some(_)))
    }
}

/// `None` refuses; otherwise whether the proxy opened the connection.
fn allowed(client: SocketAddr, guard: &Guard) -> std::io::Result<Option<bool>> {
    let server = guard.server;
    // Somebody on the network: the site users are all on this server.
    if !is_local_address(client) && !guard.public.contains(&client.ip().to_canonical()) {
        return Ok(Some(false));
    }
    let tcp = std::fs::read_to_string("/proc/net/tcp")?;
    // Missing when IPv6 is switched off.
    let tcp6 = std::fs::read_to_string("/proc/net/tcp6").unwrap_or_default();
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    // Unknown owner is refused.
    Ok(owner_uid(&[&tcp, &tcp6], client, server)
        .filter(|uid| !is_site_user(&passwd, *uid))
        .map(|uid| is_proxy_user(&passwd, uid)))
}

/// Middleware for the listening socket at `server`.
pub async fn refuse_site_users(
    State(guard): State<Guard>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    match allowed(client, &guard) {
        Ok(Some(proxied)) => {
            if proxied {
                request.extensions_mut().insert(Proxied);
            }
            next.run(request).await
        }
        Ok(None) => StatusCode::FORBIDDEN.into_response(),
        Err(error) => {
            tracing::error!(%error, "cannot tell who connected");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

#[cfg(test)]
mod tests;
