use std::net::SocketAddr;

use super::*;

const HEADER: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

fn row(local: &str, remote: &str, uid: u32, inode: u64) -> String {
    format!(
        "   1: {local} {remote} 01 00000000:00000000 00:00000000 00000000  {uid}        0 {inode} 1 x 20 4 30 10 -1\n"
    )
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// 127.0.0.1:40000 and 127.0.0.1:8870 as the kernel prints them.
const CLIENT: &str = "0100007F:9C40";
const SERVER: &str = "0100007F:22A6";
const MAPPED_CLIENT: &str = "0000000000000000FFFF00000100007F:9C40";
const MAPPED_SERVER: &str = "0000000000000000FFFF00000100007F:22A6";

fn owner(tcp: &str, tcp6: &str) -> Option<u32> {
    owner_uid(
        &[tcp, tcp6],
        address("127.0.0.1:40000"),
        address("127.0.0.1:8870"),
    )
}

#[test]
fn finds_the_user_holding_the_client_end() {
    // The server's own socket has the addresses the other way round.
    let tcp = format!(
        "{HEADER}{}{}",
        row(SERVER, CLIENT, 998, 11),
        row(CLIENT, SERVER, 1001, 12)
    );
    assert_eq!(owner(&tcp, HEADER), Some(1001));
}

#[test]
fn an_ipv6_socket_reaching_ipv4_is_found_too() {
    let tcp6 = format!("{HEADER}{}", row(MAPPED_CLIENT, MAPPED_SERVER, 1002, 13));
    assert_eq!(owner(HEADER, &tcp6), Some(1002));
}

#[test]
fn plain_ipv6_loopback_is_understood() {
    let one = "00000000000000000000000001000000";
    let tcp6 = format!(
        "{HEADER}{}",
        row(&format!("{one}:9C40"), &format!("{one}:22A6"), 0, 14)
    );
    let found = owner_uid(
        &[HEADER, &tcp6],
        address("[::1]:40000"),
        address("[::1]:8870"),
    );
    assert_eq!(found, Some(0));
}

#[test]
fn a_socket_its_owner_already_closed_counts_as_unknown() {
    // The kernel reports uid 0 and inode 0 for orphans.
    let tcp = format!("{HEADER}{}", row(CLIENT, SERVER, 0, 0));
    assert_eq!(owner(&tcp, HEADER), None);
    assert_eq!(owner(HEADER, HEADER), None);
}

#[test]
fn only_site_accounts_are_refused() {
    let passwd = "root:x:0:0::/root:/bin/bash\n\
                  ali:x:1000:1000::/home/ali:/bin/bash\n\
                  site_1:x:999:999::/srv/sites/site_1:/usr/sbin/nologin\n\
                  cayci:x:998:998:ACpalius site:/home/cayci:/usr/sbin/nologin\n";
    assert!(is_site_user(passwd, 999));
    assert!(is_site_user(passwd, 998), "any name, told by the comment");
    for uid in [0, 1000, 4242] {
        assert!(!is_site_user(passwd, uid), "{uid}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_kernel_table_names_our_own_user() {
    use std::net::{TcpListener, TcpStream};
    use std::os::unix::fs::MetadataExt;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = listener.local_addr().unwrap();
    let stream = TcpStream::connect(server).unwrap();
    let client = stream.local_addr().unwrap();
    let me = std::fs::metadata("/proc/self").unwrap().uid();

    let tcp = std::fs::read_to_string("/proc/net/tcp").unwrap();
    let tcp6 = std::fs::read_to_string("/proc/net/tcp6").unwrap();
    assert_eq!(owner_uid(&[&tcp, &tcp6], client, server), Some(me));
}

#[test]
fn a_listener_on_every_address_is_matched_by_its_port() {
    // The site dialled the server's own address; the table shows that address,
    // while the listener only knows it is on 0.0.0.0.
    let own = "0100007F:22A6";
    let tcp = format!("{HEADER}{}", row(CLIENT, own, 1001, 15));
    let found = owner_uid(
        &[&tcp, HEADER],
        address("127.0.0.1:40000"),
        address("0.0.0.0:8870"),
    );
    assert_eq!(found, Some(1001));
    // Another port is somebody else's connection.
    let other = owner_uid(
        &[&tcp, HEADER],
        address("127.0.0.1:40000"),
        address("0.0.0.0:9999"),
    );
    assert_eq!(other, None);
}

#[test]
fn only_this_servers_own_addresses_count_as_local() {
    assert!(is_local_address(address("127.0.0.1:1")));
    assert!(is_local_address(address("[::1]:1")));
    // Documentation addresses are nobody's.
    assert!(!is_local_address(address("203.0.113.9:1")));
    assert!(!is_local_address(address("198.51.100.1:1")));
}

#[test]
fn a_client_from_the_network_is_let_in_without_a_table_lookup() {
    let guard = Guard {
        server: address("0.0.0.0:8870"),
        public: Vec::new().into(),
    };
    let client = address("203.0.113.9:51000");
    assert_eq!(allowed(client, &guard).unwrap(), Some(false));
}
