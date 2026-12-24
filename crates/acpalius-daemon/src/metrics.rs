//! Reads what the server is doing from `/proc` and cgroup v2, keeps a day of
//! it in memory and answers the dashboard. No agent, no extra process; the
//! history starts again when the daemon does.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;

use acpalius_core::isolation::CagePressure;
use acpalius_core::metrics::{
    MAX_COMMAND_BYTES, MAX_POINTS, MAX_PROCESSES, MetricRange, Metrics, Process, Series,
    SiteMetrics, SiteUsage, SystemInfo,
};
use acpalius_core::validation::{SiteId, SiteUser};

pub(crate) mod parse;
pub mod system;

/// Seconds between two samples.
pub const INTERVAL_SECS: u64 = 5;
const HISTORY: usize = (24 * 60 * 60 / INTERVAL_SECS) as usize;
/// Interfaces drawn; more would not be told apart in one chart.
const MAX_INTERFACES: usize = 4;
/// Kernel clock ticks per second as `/proc` counts them.
const TICKS_PER_SEC: f64 = 100.0;
const SITES_SHOWN: usize = 10;

#[derive(Debug, Clone)]
struct Sample {
    time: u64,
    cpu: [f32; 3],
    memory: [f32; 2],
    disk_io: [f32; 2],
    network: Vec<(String, f32, f32)>,
    load: [f32; 3],
}

/// Counters that only grow; rates are the difference of two readings.
#[derive(Debug, Default)]
struct Counters {
    at_ms: u64,
    cpu: Vec<u64>,
    disk: (u64, u64),
    network: HashMap<String, (u64, u64)>,
    processes: HashMap<u32, u64>,
    sites: HashMap<String, u64>,
}

#[derive(Debug, Default)]
pub struct Sampler {
    root: PathBuf,
    history: VecDeque<Sample>,
    previous: Option<Counters>,
    processes: Vec<Process>,
    sites: Vec<SiteUsage>,
    site_users: HashMap<SiteId, String>,
    /// Per site user: time, CPU percent of one core, memory in MB.
    site_history: HashMap<String, VecDeque<(u64, f32, f32)>>,
    disk_used_pct: f32,
    /// Per site: now and then a reading of the throttle counter, a day's worth.
    throttle_marks: HashMap<SiteId, VecDeque<(u64, u64)>>,
    last_time: u64,
}

/// Seconds between two readings of the throttle counter.
const MARK_SECS: u64 = 300;
const MARK_SPAN_SECS: u64 = 24 * 60 * 60;

/// How much the counter grew over the marks and up to `current`, and over how
/// many seconds. A counter that went down was reset by a restart of the
/// service: what it shows now counts as new.
fn grown(marks: &VecDeque<(u64, u64)>, current: u64, now: u64) -> (u64, u64) {
    let Some(&(first, start)) = marks.front() else {
        return (0, 0);
    };
    let mut total = 0;
    let mut before = start;
    for &(_, count) in marks.iter().skip(1).chain(std::iter::once(&(now, current))) {
        total += if count >= before {
            count - before
        } else {
            count
        };
        before = count;
    }
    (total, now.saturating_sub(first))
}

/// Change per second of a counter that may have been reset.
fn rate(now: u64, before: u64, seconds: f64) -> f64 {
    now.saturating_sub(before) as f64 / seconds
}

/// One decimal, so a full answer stays small.
fn round(value: f64) -> f32 {
    ((value * 10.0).round() / 10.0) as f32
}

fn round2(value: f64) -> f32 {
    ((value * 100.0).round() / 100.0) as f32
}

impl Sampler {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            ..Self::default()
        }
    }

    /// Where the kernel keeps the cage of a site: the slice that holds the
    /// service of its PHP, its scheduled tasks and whatever they start.
    fn cage_dir(id: SiteId) -> String {
        format!(
            "sys/fs/cgroup/acpalius.slice/acpalius-cage.slice/{}",
            crate::cage::slice_name(id)
        )
    }

    /// What the kernel counted for the cage of a site, from the slice, or from
    /// the PHP service alone while the site has not been applied since slices
    /// were introduced.
    pub fn pressure(&self, id: SiteId, user: &str) -> CagePressure {
        let mut dir = Self::cage_dir(id);
        if self.read(&format!("{dir}/cpu.stat")).is_empty() {
            dir = format!("sys/fs/cgroup/system.slice/acpalius-fpm-{user}.service");
        }
        let file = |name: &str| self.read(&format!("{dir}/{name}"));
        let (io_read_bytes, io_write_bytes) = parse::io_bytes(&file("io.stat"));
        // The services in the slice carry limits of their own, and the kernel
        // counts a refusal at the cgroup whose limit was reached: that may be
        // the service and not the slice. Which one is not for us to guess, so
        // the larger of the slice's count and what its services counted is used.
        let services = self.services_in(&dir);
        let counted = |name: &str, key: &str| {
            let slice = parse::keyed(&file(name), key);
            let inside: u64 = services
                .iter()
                .map(|service| parse::keyed(&self.read(&format!("{dir}/{service}/{name}")), key))
                .sum();
            slice.max(inside)
        };
        CagePressure {
            memory_bytes: parse::single(&file("memory.current")),
            memory_high: counted("memory.events", "high"),
            memory_max: counted("memory.events", "max"),
            oom_kills: counted("memory.events", "oom_kill"),
            cpu_throttled: counted("cpu.stat", "nr_throttled"),
            cpu_throttled_recent: 0,
            recent_secs: 0,
            tasks: parse::single(&file("pids.current")),
            tasks_denied: counted("pids.events", "max"),
            io_read_bytes,
            io_write_bytes,
        }
    }

    /// The names of the services that run in a cgroup directory.
    fn services_in(&self, dir: &str) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.root.join(dir)) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with("acpalius-") && name.ends_with(".service"))
            .collect()
    }

    /// The pressure on every cage the last sample knew of, by site.
    pub fn pressures(&self) -> Vec<(SiteId, CagePressure)> {
        let mut all: Vec<_> = self
            .site_users
            .iter()
            .map(|(id, user)| {
                let mut seen = self.pressure(*id, user);
                if let Some(marks) = self.throttle_marks.get(id) {
                    (seen.cpu_throttled_recent, seen.recent_secs) =
                        grown(marks, seen.cpu_throttled, self.last_time);
                }
                (*id, seen)
            })
            .collect();
        all.sort_by_key(|(id, _)| id.get());
        all
    }

    fn read(&self, path: &str) -> String {
        // A missing file reads as nothing: the value shows as zero.
        fs::read_to_string(self.root.join(path)).unwrap_or_default()
    }

    /// Takes one sample. `now` is Unix seconds, `at_ms` a monotonic clock, and
    /// `sites` the sites whose cgroups are read.
    pub fn sample(&mut self, now: u64, at_ms: u64, sites: &[(SiteId, SiteUser)]) {
        let users = parse::users(&self.read("etc/passwd"));
        let disks = self.disks();
        let mut counters = Counters {
            at_ms,
            cpu: parse::cpu(&self.read("proc/stat")),
            disk: parse::diskstats(&self.read("proc/diskstats"), &disks),
            network: parse::net_dev(&self.read("proc/net/dev")),
            ..Counters::default()
        };
        let meminfo = parse::meminfo(&self.read("proc/meminfo"));
        let load = parse::loadavg(&self.read("proc/loadavg"));
        let processes = self.read_processes(&users);
        for process in &processes {
            counters.processes.insert(process.pid, process.ticks);
        }
        let mut site_memory = HashMap::new();
        self.site_users = sites
            .iter()
            .map(|(id, user)| (*id, user.as_str().to_owned()))
            .collect();
        for (id, site_user) in sites {
            let user = site_user.as_str().to_owned();
            let mut usage = 0;
            let mut memory = 0;
            // The slice holds PHP and the tasks; a site not applied since
            // slices exist still has them in the PHP service alone.
            let slice = Self::cage_dir(*id);
            let php = if self.read(&format!("{slice}/cpu.stat")).is_empty() {
                format!("sys/fs/cgroup/system.slice/acpalius-fpm-{user}.service")
            } else {
                slice
            };
            for dir in [
                php,
                format!("sys/fs/cgroup/system.slice/acpalius-redis-{user}.service"),
            ] {
                usage += parse::usage_usec(&self.read(&format!("{dir}/cpu.stat")));
                memory += self
                    .read(&format!("{dir}/memory.current"))
                    .trim()
                    .parse()
                    .unwrap_or(0_u64);
            }
            counters.sites.insert(user.clone(), usage);
            site_memory.insert(user, memory);
        }
        self.last_time = now;
        self.throttle_marks
            .retain(|id, _| self.site_users.contains_key(id));
        for (id, user) in sites {
            let due = self
                .throttle_marks
                .get(id)
                .and_then(|marks| marks.back())
                .is_none_or(|(at, _)| now.saturating_sub(*at) >= MARK_SECS);
            if due {
                let count = self.pressure(*id, user.as_str()).cpu_throttled;
                let marks = self.throttle_marks.entry(*id).or_default();
                marks.push_back((now, count));
                while marks
                    .front()
                    .is_some_and(|(at, _)| now.saturating_sub(*at) > MARK_SPAN_SECS)
                {
                    marks.pop_front();
                }
            }
        }

        let (total, used) = system::disk_space(&self.root);
        self.disk_used_pct = if total == 0 {
            0.0
        } else {
            round(used as f64 * 100.0 / total as f64)
        };

        let previous = self.previous.take();
        let seconds = previous
            .as_ref()
            .map(|before| at_ms.saturating_sub(before.at_ms) as f64 / 1000.0)
            .filter(|seconds| *seconds > 0.0);

        self.processes = processes
            .into_iter()
            .map(|found| {
                let cpu = match (&previous, seconds) {
                    (Some(before), Some(seconds)) => {
                        before.processes.get(&found.pid).map_or(0.0, |ticks| {
                            rate(found.ticks, *ticks, seconds) * 100.0 / TICKS_PER_SEC
                        })
                    }
                    _ => 0.0,
                };
                Process {
                    cpu_pct: round(cpu),
                    ..found.process
                }
            })
            .collect();
        self.processes.sort_by(|a, b| {
            b.cpu_pct
                .total_cmp(&a.cpu_pct)
                .then(b.memory_mb.total_cmp(&a.memory_mb))
        });
        self.processes.truncate(MAX_PROCESSES);

        if let (Some(before), Some(seconds)) = (&previous, seconds) {
            self.sites = counters
                .sites
                .iter()
                .map(|(user, usage)| {
                    let was = before.sites.get(user).copied().unwrap_or(*usage);
                    SiteUsage {
                        user: user.clone(),
                        // Microseconds of CPU per second, as percent of one core.
                        cpu_pct: round(rate(*usage, was, seconds) / 10_000.0),
                        memory_mb: round(
                            site_memory.get(user).copied().unwrap_or(0) as f64 / 1_048_576.0,
                        ),
                    }
                })
                .collect();
            self.sites.sort_by(|a, b| {
                b.memory_mb
                    .total_cmp(&a.memory_mb)
                    .then(b.cpu_pct.total_cmp(&a.cpu_pct))
            });
            // A deleted site's history goes with it.
            let known: Vec<&String> = self.site_users.values().collect();
            self.site_history.retain(|user, _| known.contains(&user));
            for usage in &self.sites {
                let line = self.site_history.entry(usage.user.clone()).or_default();
                line.push_back((now, usage.cpu_pct, usage.memory_mb));
                while line.len() > HISTORY {
                    line.pop_front();
                }
            }

            let sample = Sample {
                time: now,
                cpu: parse::cpu_shares(&before.cpu, &counters.cpu),
                memory: [meminfo.used_pct(), meminfo.swap_used_pct()],
                disk_io: [
                    // Sectors of 512 bytes.
                    round2(rate(counters.disk.0, before.disk.0, seconds) * 512.0 / 1_048_576.0),
                    round2(rate(counters.disk.1, before.disk.1, seconds) * 512.0 / 1_048_576.0),
                ],
                network: {
                    let mut names: Vec<_> = counters.network.keys().cloned().collect();
                    names.sort();
                    names
                        .into_iter()
                        .take(MAX_INTERFACES)
                        .map(|name| {
                            let now = counters.network[&name];
                            let was = before.network.get(&name).copied().unwrap_or(now);
                            let mb = |a, b| round2(rate(a, b, seconds) / 1_048_576.0);
                            (name, mb(now.0, was.0), mb(now.1, was.1))
                        })
                        .collect()
                },
                load,
            };
            self.history.push_back(sample);
            while self.history.len() > HISTORY {
                self.history.pop_front();
            }
        }
        self.previous = Some(counters);
    }

    /// Whole disks, without loop devices, RAM disks and layers over others.
    fn disks(&self) -> Vec<String> {
        let skip = ["loop", "ram", "zram", "dm-", "md", "nbd"];
        fs::read_dir(self.root.join("sys/block"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !skip.iter().any(|prefix| name.starts_with(prefix)))
            .collect()
    }

    fn read_processes(&self, users: &HashMap<u32, String>) -> Vec<Found> {
        fs::read_dir(self.root.join("proc"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
                let dir = format!("proc/{pid}");
                // Gone between listing and reading: left out.
                let stat = parse::stat(&self.read(&format!("{dir}/stat")))?;
                let status = parse::status(&self.read(&format!("{dir}/status")));
                // A process chooses how long its command line is: only the
                // start of it is read.
                let mut cmdline = Vec::new();
                if let Ok(file) = fs::File::open(self.root.join(&dir).join("cmdline")) {
                    let most = MAX_COMMAND_BYTES as u64 * 4;
                    let _ = std::io::Read::read_to_end(
                        &mut std::io::Read::take(file, most),
                        &mut cmdline,
                    );
                }
                // Kernel threads have no command line and no memory of their own.
                if cmdline.is_empty() && status.rss_kb == 0 {
                    return None;
                }
                Some(Found {
                    pid,
                    ticks: stat.ticks,
                    process: Process {
                        pid,
                        user: users
                            .get(&status.uid)
                            .cloned()
                            .unwrap_or_else(|| status.uid.to_string()),
                        command: parse::command(&cmdline, &stat.name, MAX_COMMAND_BYTES),
                        cpu_pct: 0.0,
                        memory_mb: round(status.rss_kb as f64 / 1024.0),
                        state: stat.state,
                        started: stat.started,
                        protected: crate::control::protected(
                            pid,
                            &self.read(&format!("{dir}/cgroup")),
                        ),
                    },
                })
            })
            .collect()
    }

    /// The history of `range` before `now`, at most [`MAX_POINTS`] points.
    pub fn metrics(&self, range: MetricRange, now: u64) -> Metrics {
        let from = now.saturating_sub(range.seconds());
        let samples: Vec<&Sample> = self
            .history
            .iter()
            .filter(|sample| sample.time > from)
            .collect();
        // Buckets of the range, not of what has been collected so far.
        let per_point = (range.seconds() / INTERVAL_SECS)
            .div_ceil(MAX_POINTS as u64)
            .max(1) as usize;
        let buckets: Vec<&[&Sample]> = samples.rchunks(per_point).rev().collect();

        let series = |name: &str, value: &dyn Fn(&Sample) -> f32| Series {
            name: name.to_owned(),
            values: buckets
                .iter()
                .map(|bucket| {
                    let sum: f32 = bucket.iter().map(|sample| value(sample)).sum();
                    round2(f64::from(sum) / bucket.len() as f64)
                })
                .collect(),
        };

        let interfaces: Vec<String> = samples
            .last()
            .map(|sample| sample.network.iter().map(|n| n.0.clone()).collect())
            .unwrap_or_default();
        let mut network = Vec::new();
        for name in &interfaces {
            for (suffix, pick) in [("rx", 0), ("tx", 1)] {
                network.push(series(&format!("{name} {suffix}"), &|sample| {
                    sample
                        .network
                        .iter()
                        .find(|entry| &entry.0 == name)
                        .map_or(0.0, |entry| if pick == 0 { entry.1 } else { entry.2 })
                }));
            }
        }

        Metrics {
            times: buckets
                .iter()
                .filter_map(|bucket| bucket.last().map(|sample| sample.time))
                .collect(),
            cpu: vec![
                series("user", &|s| s.cpu[0]),
                series("system", &|s| s.cpu[1]),
                series("iowait", &|s| s.cpu[2]),
            ],
            memory: vec![
                series("memory", &|s| s.memory[0]),
                series("swap", &|s| s.memory[1]),
            ],
            disk_io: vec![
                series("read", &|s| s.disk_io[0]),
                series("write", &|s| s.disk_io[1]),
            ],
            network,
            load: vec![
                series("1m", &|s| s.load[0]),
                series("5m", &|s| s.load[1]),
                series("15m", &|s| s.load[2]),
            ],
            disk_used_pct: self.disk_used_pct,
            sites: self.sites.iter().take(SITES_SHOWN).cloned().collect(),
        }
    }

    /// One site, whether or not it is among the busiest.
    pub fn site_usage(&self, id: SiteId) -> Option<SiteUsage> {
        let user = self.site_users.get(&id)?;
        self.sites.iter().find(|site| &site.user == user).cloned()
    }

    /// One site's history of `range` before `now`, at most [`MAX_POINTS`] points.
    pub fn site_metrics(&self, id: SiteId, range: MetricRange, now: u64) -> SiteMetrics {
        let Some(line) = self
            .site_users
            .get(&id)
            .and_then(|user| self.site_history.get(user))
        else {
            return SiteMetrics::default();
        };
        let from = now.saturating_sub(range.seconds());
        let samples: Vec<&(u64, f32, f32)> = line.iter().filter(|sample| sample.0 > from).collect();
        let per_point = (range.seconds() / INTERVAL_SECS)
            .div_ceil(MAX_POINTS as u64)
            .max(1) as usize;
        let buckets: Vec<&[&(u64, f32, f32)]> = samples.rchunks(per_point).rev().collect();
        let series = |name: &str, value: &dyn Fn(&(u64, f32, f32)) -> f32| Series {
            name: name.to_owned(),
            values: buckets
                .iter()
                .map(|bucket| {
                    let sum: f32 = bucket.iter().map(|sample| value(sample)).sum();
                    round2(f64::from(sum) / bucket.len() as f64)
                })
                .collect(),
        };
        SiteMetrics {
            times: buckets
                .iter()
                .filter_map(|bucket| bucket.last().map(|sample| sample.0))
                .collect(),
            cpu: vec![series("cpu", &|sample| sample.1)],
            memory: vec![series("memory", &|sample| sample.2)],
        }
    }

    pub fn processes(&self) -> Vec<Process> {
        self.processes.clone()
    }

    /// What does not change from sample to sample, plus uptime and disk use.
    pub fn system(&self) -> SystemInfo {
        system::info(&self.root)
    }
}

struct Found {
    pid: u32,
    ticks: u64,
    process: Process,
}

#[cfg(test)]
mod tests;
