//! What the server is: the summary card of the dashboard.

use std::fs;
use std::net::{IpAddr, UdpSocket};
use std::path::Path;

use acpalius_core::metrics::SystemInfo;

use super::parse;

/// Total and used bytes of the filesystem holding `path`.
#[cfg(unix)]
pub fn disk_space(path: &Path) -> (u64, u64) {
    match rustix::fs::statvfs(path) {
        Ok(found) => {
            let size = found.f_frsize;
            let total = found.f_blocks.saturating_mul(size);
            let free = found.f_bfree.saturating_mul(size);
            (total, total.saturating_sub(free))
        }
        Err(_) => (0, 0),
    }
}

#[cfg(not(unix))]
pub fn disk_space(_path: &Path) -> (u64, u64) {
    (0, 0)
}

/// The address the server would reach the internet from. Connecting a UDP
/// socket sends nothing.
fn source_address(bind: &str, target: &str) -> Option<String> {
    let socket = UdpSocket::bind(bind).ok()?;
    socket.connect(target).ok()?;
    let address: IpAddr = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then(|| address.to_string())
}

/// The zone `/etc/localtime` points at.
pub fn timezone(root: &Path) -> String {
    fs::read_link(root.join("etc/localtime"))
        .ok()
        .and_then(|target| {
            let target = target.to_string_lossy().replace('\\', "/");
            Some(target.split_once("zoneinfo/")?.1.to_owned())
        })
        .unwrap_or_else(|| "UTC".to_owned())
}

/// No disk says it rotates.
pub fn solid_state(root: &Path) -> bool {
    !fs::read_dir(root.join("sys/block"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            ["sd", "vd", "xvd", "nvme", "hd"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
        .any(|entry| {
            fs::read_to_string(entry.path().join("queue/rotational"))
                .is_ok_and(|flag| flag.trim() == "1")
        })
}

pub fn info(root: &Path) -> SystemInfo {
    let read = |path: &str| fs::read_to_string(root.join(path)).unwrap_or_default();
    let cpuinfo = read("proc/cpuinfo");
    let value = |name: &str| {
        cpuinfo.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == name).then(|| value.trim().to_owned())
        })
    };
    let cores = cpuinfo
        .lines()
        .filter(|line| line.starts_with("processor"))
        .count();
    let meminfo = parse::meminfo(&read("proc/meminfo"));
    let os = read("etc/os-release")
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map_or_else(String::new, |name| name.trim_matches('"').to_owned());
    let (total, used) = disk_space(root);
    SystemInfo {
        os,
        kernel: read("proc/sys/kernel/osrelease").trim().to_owned(),
        hostname: read("proc/sys/kernel/hostname").trim().to_owned(),
        uptime_secs: read("proc/uptime")
            .split(['.', ' '])
            .next()
            .and_then(|seconds| seconds.parse().ok())
            .unwrap_or(0),
        // Documentation addresses: nothing is ever sent to them.
        ipv4: source_address("0.0.0.0:0", "192.0.2.1:9"),
        ipv6: source_address("[::]:0", "[2001:db8::1]:9"),
        cpu_model: value("model name")
            .or_else(|| value("Hardware"))
            .unwrap_or_default(),
        cores: u32::try_from(cores).unwrap_or(0),
        ram_mb: meminfo.total_kb / 1024,
        swap_mb: meminfo.swap_total_kb / 1024,
        disk_total_mb: total / 1_048_576,
        disk_used_mb: used / 1_048_576,
        ssd: solid_state(root),
        timezone: timezone(root),
        arch: std::env::consts::ARCH.to_owned(),
        nameservers: read("etc/resolv.conf")
            .lines()
            .filter_map(|line| line.strip_prefix("nameserver"))
            .map(|address| address.trim().to_owned())
            .collect(),
        load: read("proc/loadavg")
            .split_whitespace()
            .take(3)
            .collect::<Vec<_>>()
            .join(", "),
        cpu_vendor: value("vendor_id").unwrap_or_default(),
        cpu_mhz: value("cpu MHz")
            .and_then(|mhz| mhz.split('.').next()?.parse().ok())
            .unwrap_or(0),
        cpu_cache: value("cache size").unwrap_or_default(),
        ram_free_mb: meminfo.available_kb / 1024,
    }
}
