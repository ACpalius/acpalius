//! Asks DNS where a name leads and compares it with this server.
//!
//! The answer comes from a public resolver, not from this machine's own: on the
//! server the panel's own name is often in `/etc/hosts` as `127.0.1.1`, which
//! says nothing about where visitors are sent. The server's own public address
//! is found the same way, by asking OpenDNS who is asking, so it works behind
//! NAT without an HTTP lookup.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use acpalius_core::pointing::{Pointing, classify};
use tokio::net::UdpSocket;

const WAIT: Duration = Duration::from_secs(6);
const ONE_TRY: Duration = Duration::from_secs(2);
/// Cloudflare, then Google.
const RESOLVERS: [Ipv4Addr; 2] = [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(8, 8, 8, 8)];
/// Answers `myip.opendns.com` with the address the question came from.
const OPENDNS: Ipv4Addr = Ipv4Addr::new(208, 67, 222, 222);

pub struct Checked {
    pub pointing: Pointing,
    /// Each address found and whether it is this server's.
    pub addresses: Vec<(IpAddr, bool)>,
}

/// The wire form of a question for the A (1) or AAAA (28) records of `name`.
fn question(id: u16, name: &str, kind: u16) -> Option<Vec<u8>> {
    let mut packet = Vec::with_capacity(32 + name.len());
    packet.extend_from_slice(&id.to_be_bytes());
    // Recursion wanted, one question.
    packet.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 || !label.is_ascii() {
            return None;
        }
        packet.push(u8::try_from(label.len()).ok()?);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&kind.to_be_bytes());
    packet.extend_from_slice(&1_u16.to_be_bytes());
    Some(packet)
}

/// Steps over a name in a packet: labels, or a pointer that ends it.
fn skip_name(packet: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = *packet.get(at)?;
        if length == 0 {
            return Some(at + 1);
        }
        if length & 0xC0 == 0xC0 {
            return Some(at + 2);
        }
        at += 1 + usize::from(length);
    }
}

/// The addresses of an answer to [`question`], when it is the answer to this one.
fn answers(packet: &[u8], id: u16) -> Option<Vec<IpAddr>> {
    if packet.len() < 12 || packet[..2] != id.to_be_bytes() {
        return None;
    }
    // A response, and no error.
    if packet[2] & 0x80 == 0 || packet[3] & 0x0F != 0 {
        return None;
    }
    let count = |at: usize| usize::from(u16::from_be_bytes([packet[at], packet[at + 1]]));
    let (questions, replies) = (count(4), count(6));
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(packet, at)? + 4;
    }
    let mut found = Vec::new();
    for _ in 0..replies {
        at = skip_name(packet, at)?;
        let head = packet.get(at..at + 10)?;
        let kind = u16::from_be_bytes([head[0], head[1]]);
        let length = usize::from(u16::from_be_bytes([head[8], head[9]]));
        let data = packet.get(at + 10..at + 10 + length)?;
        match (kind, length) {
            (1, 4) => found.push(IpAddr::from([data[0], data[1], data[2], data[3]])),
            (28, 16) => found.push(IpAddr::from(<[u8; 16]>::try_from(data).ok()?)),
            _ => {}
        }
        at += 10 + length;
    }
    Some(found)
}

async fn ask(server: Ipv4Addr, name: &str, kind: u16) -> Option<Vec<IpAddr>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    socket.connect(SocketAddr::from((server, 53))).await.ok()?;
    let id = u16::from_str_radix(acpalius_core::auth::random_token().ok()?.get(..4)?, 16).ok()?;
    socket.send(&question(id, name, kind)?).await.ok()?;
    let mut buffer = [0_u8; 1500];
    let read = tokio::time::timeout(ONE_TRY, socket.recv(&mut buffer))
        .await
        .ok()?
        .ok()?;
    answers(&buffer[..read], id)
}

/// A and AAAA of `name` from a public resolver; `None` when none answered.
async fn public_lookup(name: &str) -> Option<Vec<IpAddr>> {
    for server in RESOLVERS {
        let (a, aaaa) = tokio::join!(ask(server, name, 1), ask(server, name, 28));
        // An A answer is the sign that this resolver was reached at all.
        if let Some(mut found) = a {
            found.extend(aaaa.unwrap_or_default());
            return Some(found);
        }
    }
    None
}

/// The address this server is seen from outside, behind NAT or not.
pub async fn public_ip() -> Option<IpAddr> {
    ask(OPENDNS, "myip.opendns.com", 1)
        .await?
        .into_iter()
        .find(IpAddr::is_ipv4)
}

/// Where `domain` leads, asked of a public resolver and, if none answers, of
/// the system resolver, A and AAAA together.
pub async fn check(domain: &str, ours: &[IpAddr]) -> Checked {
    let found = match tokio::time::timeout(WAIT, public_lookup(domain)).await {
        Ok(Some(found)) => found,
        _ => match tokio::time::timeout(WAIT, tokio::net::lookup_host((domain, 80))).await {
            Ok(Ok(addresses)) => addresses.map(|a| a.ip().to_canonical()).collect(),
            Ok(Err(_)) => Vec::new(),
            Err(_) => {
                return Checked {
                    pointing: Pointing::Unknown,
                    addresses: Vec::new(),
                };
            }
        },
    };
    let mut found = found;
    found.sort();
    found.dedup();
    Checked {
        pointing: classify(&found, ours),
        addresses: found.iter().map(|a| (*a, ours.contains(a))).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_made_of_labels() {
        let packet = question(0x1234, "a.example.com", 1).unwrap();
        assert_eq!(&packet[..2], &[0x12, 0x34]);
        assert_eq!(
            &packet[12..],
            b"\x01a\x07example\x03com\x00\x00\x01\x00\x01"
        );
        assert!(question(1, "bad..name", 1).is_none());
    }

    #[test]
    fn an_answer_gives_its_addresses_and_only_for_its_own_question() {
        let mut packet = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, 2, 0, 0, 0, 0];
        packet.extend_from_slice(b"\x01a\x03com\x00\x00\x01\x00\x01");
        // Two answers; the name is a pointer to the question's.
        for address in [[203, 0, 113, 7], [198, 51, 100, 1]] {
            packet.extend_from_slice(&[0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
            packet.extend_from_slice(&address);
        }
        assert_eq!(
            answers(&packet, 0x1234).unwrap(),
            [
                "203.0.113.7".parse::<IpAddr>().unwrap(),
                "198.51.100.1".parse().unwrap()
            ]
        );
        assert!(answers(&packet, 0x9999).is_none());
        packet[3] = 0x83;
        assert!(answers(&packet, 0x1234).is_none());
        assert!(answers(&[0; 5], 0).is_none());
    }
}
