//! The text formats of `/proc`. Pure; anything unreadable counts as zero.

use std::collections::HashMap;

/// The counters of the line for all cores together.
pub fn cpu(stat: &str) -> Vec<u64> {
    stat.lines()
        .find_map(|line| line.strip_prefix("cpu "))
        .map(|line| {
            line.split_ascii_whitespace()
                .map(|field| field.parse().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

/// Percent of the time between two readings spent in user, system and iowait.
pub fn cpu_shares(before: &[u64], now: &[u64]) -> [f32; 3] {
    let field = |values: &[u64], index: usize| values.get(index).copied().unwrap_or(0);
    let change = |index| field(now, index).saturating_sub(field(before, index));
    // user nice system idle iowait irq softirq steal; guest is inside user.
    let total: u64 = (0..8).map(change).sum();
    let share = |ticks: u64| {
        if total == 0 {
            0.0
        } else {
            (ticks as f64 * 1000.0 / total as f64).round() as f32 / 10.0
        }
    };
    [
        share(change(0) + change(1)),
        share(change(2) + change(5) + change(6)),
        share(change(4)),
    ]
}

#[derive(Debug, Default, Clone, Copy)]
pub struct MemInfo {
    pub total_kb: u64,
    pub available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
}

fn percent(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (used as f64 * 1000.0 / total as f64).round() as f32 / 10.0
    }
}

impl MemInfo {
    pub fn used_pct(self) -> f32 {
        percent(
            self.total_kb.saturating_sub(self.available_kb),
            self.total_kb,
        )
    }

    pub fn swap_used_pct(self) -> f32 {
        percent(
            self.swap_total_kb.saturating_sub(self.swap_free_kb),
            self.swap_total_kb,
        )
    }
}

/// `Name:  value kB` lines.
fn field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
}

fn number(text: &str, name: &str) -> u64 {
    field(text, name)
        .and_then(|value| value.split_ascii_whitespace().next())
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

pub fn meminfo(text: &str) -> MemInfo {
    MemInfo {
        total_kb: number(text, "MemTotal"),
        available_kb: number(text, "MemAvailable"),
        swap_total_kb: number(text, "SwapTotal"),
        swap_free_kb: number(text, "SwapFree"),
    }
}

pub fn loadavg(text: &str) -> [f32; 3] {
    let mut fields = text.split_ascii_whitespace();
    std::array::from_fn(|_| {
        fields
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.0)
    })
}

/// Sectors read and written on `disks`.
pub fn diskstats(text: &str, disks: &[String]) -> (u64, u64) {
    text.lines().fold((0, 0), |(read, written), line| {
        let fields: Vec<&str> = line.split_ascii_whitespace().collect();
        let number = |index: usize| {
            fields
                .get(index)
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0)
        };
        match fields.get(2) {
            Some(name) if disks.iter().any(|disk| disk == name) => {
                (read + number(5), written + number(9))
            }
            _ => (read, written),
        }
    })
}

/// Received and sent bytes of every interface but loopback.
pub fn net_dev(text: &str) -> HashMap<String, (u64, u64)> {
    text.lines()
        .filter_map(|line| {
            let (name, counters) = line.split_once(':')?;
            let name = name.trim();
            if name == "lo" {
                return None;
            }
            let fields: Vec<u64> = counters
                .split_ascii_whitespace()
                .map(|field| field.parse().unwrap_or(0))
                .collect();
            Some((name.to_owned(), (*fields.first()?, *fields.get(8)?)))
        })
        .collect()
}

pub fn users(passwd: &str) -> HashMap<u32, String> {
    passwd
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            let uid = fields.nth(1)?.parse().ok()?;
            Some((uid, name.to_owned()))
        })
        .collect()
}

pub struct Stat {
    pub name: String,
    pub state: String,
    /// User and system time.
    pub ticks: u64,
    /// Ticks after boot when it started.
    pub started: u64,
}

/// `/proc/<pid>/stat`. The name is in parentheses and may hold anything.
pub fn stat(text: &str) -> Option<Stat> {
    let (start, end) = (text.find('(')?, text.rfind(')')?);
    let name = text.get(start + 1..end)?.to_owned();
    let fields: Vec<&str> = text.get(end + 1..)?.split_ascii_whitespace().collect();
    let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
    Some(Stat {
        name,
        state: (*fields.first()?).to_owned(),
        ticks: number(11)? + number(12)?,
        started: number(19).unwrap_or(0),
    })
}

#[derive(Debug, Default)]
pub struct Status {
    pub uid: u32,
    pub rss_kb: u64,
}

pub fn status(text: &str) -> Status {
    Status {
        uid: u32::try_from(number(text, "Uid")).unwrap_or(0),
        rss_kb: number(text, "VmRSS"),
    }
}

/// The command line as one printable string of at most `limit` bytes.
pub fn command(cmdline: &[u8], name: &str, limit: usize) -> String {
    let text = if cmdline.is_empty() {
        format!("[{name}]")
    } else {
        String::from_utf8_lossy(cmdline).replace('\0', " ")
    };
    let mut shown = String::new();
    for c in text.trim().chars() {
        let c = if c.is_control() { ' ' } else { c };
        if shown.len() + c.len_utf8() > limit {
            break;
        }
        shown.push(c);
    }
    shown
}

pub fn usage_usec(cpu_stat: &str) -> u64 {
    cpu_stat
        .lines()
        .find_map(|line| line.strip_prefix("usage_usec "))
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0)
}

/// The value of `key` in a file of `key value` lines (`memory.events`,
/// `cpu.stat`, `pids.events`); zero when the line is not there.
pub fn keyed(text: &str, key: &str) -> u64 {
    text.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(' ')?;
            (name == key).then(|| value.trim().parse().ok()).flatten()
        })
        .unwrap_or(0)
}

/// One number alone in a file (`memory.current`, `pids.current`).
pub fn single(text: &str) -> u64 {
    text.trim().parse().unwrap_or(0)
}

/// Bytes read and written over all disks of an `io.stat`:
/// `8:0 rbytes=1 wbytes=2 rios=3 ...`, one line per disk.
pub fn io_bytes(io_stat: &str) -> (u64, u64) {
    let mut read = 0_u64;
    let mut written = 0_u64;
    for line in io_stat.lines() {
        for field in line.split_whitespace() {
            if let Some(value) = field.strip_prefix("rbytes=") {
                read = read.saturating_add(value.parse().unwrap_or(0));
            } else if let Some(value) = field.strip_prefix("wbytes=") {
                written = written.saturating_add(value.parse().unwrap_or(0));
            }
        }
    }
    (read, written)
}
