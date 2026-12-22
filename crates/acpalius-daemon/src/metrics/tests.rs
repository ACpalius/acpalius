use std::fs;
use std::path::Path;

use super::*;

fn put(root: &Path, file: &str, text: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A server with one disk, one interface, one site and two processes.
/// `step` advances every counter.
fn server(root: &Path, step: u64) {
    let (user, system, idle) = (100 + 30 * step, 100 + 10 * step, 100 + 60 * step);
    put(
        root,
        "proc/stat",
        &format!("cpu  {user} 0 {system} {idle} 0 0 0 0 0 0\ncpu0 1 1 1 1\n"),
    );
    put(
        root,
        "proc/meminfo",
        "MemTotal: 1000 kB\nMemAvailable: 250 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
    );
    put(root, "proc/loadavg", "0.50 0.25 0.10 1/100 42\n");
    fs::create_dir_all(root.join("sys/block/sda")).unwrap();
    fs::create_dir_all(root.join("sys/block/loop0")).unwrap();
    let sectors = 10_240 * step;
    put(
        root,
        "proc/diskstats",
        &format!(
            "8 0 sda 1 0 {sectors} 0 1 0 {sectors} 0\n8 1 sda1 1 0 {sectors} 0 1 0 9 0\n\
             7 0 loop0 1 0 999999 0 1 0 999999 0\n"
        ),
    );
    let bytes = 5 * 1_048_576 * step;
    put(
        root,
        "proc/net/dev",
        &format!("header\n  lo: 9 0 0 0 0 0 0 0 9 0\n  eth0: {bytes} 0 0 0 0 0 0 0 {bytes} 0 0\n"),
    );
    put(
        root,
        "etc/passwd",
        "root:x:0:0::/root:/bin/sh\nsite_1:x:999:999::/s:/n\n",
    );
    for (pid, uid, rss, command) in [(10, 999, 2048, "php-fpm: pool\0site_1\0"), (2, 0, 0, "")] {
        let ticks = 50 * step;
        put(
            root,
            &format!("proc/{pid}/stat"),
            &format!("{pid} (a ) name) S 1 1 1 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0"),
        );
        put(
            root,
            &format!("proc/{pid}/status"),
            &format!("Uid:\t{uid}\t{uid}\nVmRSS:\t{rss} kB\n"),
        );
        put(root, &format!("proc/{pid}/cmdline"), command);
    }
    let cgroup = "sys/fs/cgroup/system.slice/acpalius-fpm-site_1.service";
    put(
        root,
        &format!("{cgroup}/cpu.stat"),
        &format!("usage_usec {}\n", 1_000_000 * step),
    );
    put(root, &format!("{cgroup}/memory.current"), "3145728\n");
}

fn two_samples() -> (tempfile::TempDir, Sampler) {
    let dir = tempfile::tempdir().unwrap();
    let mut sampler = Sampler::new(dir.path().to_path_buf());
    let site = [(SiteId::new(1).unwrap(), SiteUser::parse("site_1").unwrap())];
    server(dir.path(), 0);
    sampler.sample(1000, 0, &site);
    server(dir.path(), 1);
    sampler.sample(1005, 5000, &site);
    (dir, sampler)
}

#[test]
fn rates_come_from_the_difference_of_two_samples() {
    let (_dir, sampler) = two_samples();
    let metrics = sampler.metrics(MetricRange::Quarter, 1005);
    assert_eq!(metrics.times, [1005]);
    let last = |series: &[Series]| -> Vec<f32> { series.iter().map(|s| s.values[0]).collect() };
    assert_eq!(last(&metrics.cpu), [30.0, 10.0, 0.0]);
    assert_eq!(last(&metrics.memory), [75.0, 0.0]);
    // 10240 sectors of the whole disk in five seconds.
    assert_eq!(last(&metrics.disk_io), [1.0, 1.0]);
    assert_eq!(metrics.network[0].name, "eth0 rx");
    assert_eq!(last(&metrics.network), [1.0, 1.0]);
    assert_eq!(last(&metrics.load), [0.5, 0.25, 0.1]);
    assert_eq!(metrics.sites.len(), 1);
    assert_eq!(metrics.sites[0].user, "site_1");
    assert_eq!(
        (metrics.sites[0].cpu_pct, metrics.sites[0].memory_mb),
        (20.0, 3.0)
    );
}

#[test]
fn one_site_can_be_asked_for_by_its_id() {
    let (_dir, sampler) = two_samples();
    let usage = sampler.site_usage(SiteId::new(1).unwrap()).unwrap();
    assert_eq!((usage.cpu_pct, usage.memory_mb), (20.0, 3.0));
    assert_eq!(sampler.site_usage(SiteId::new(2).unwrap()), None);
}

#[test]
fn one_site_has_a_history_of_its_own() {
    let (_dir, sampler) = two_samples();
    let metrics = sampler.site_metrics(SiteId::new(1).unwrap(), MetricRange::Quarter, 1005);
    assert_eq!(metrics.times, [1005]);
    assert_eq!(metrics.cpu[0].values, [20.0]);
    assert_eq!(metrics.memory[0].values, [3.0]);
    // A site nobody knows has none.
    let none = sampler.site_metrics(SiteId::new(2).unwrap(), MetricRange::Quarter, 1005);
    assert!(none.times.is_empty() && none.cpu.is_empty());
}

#[test]
fn a_deleted_sites_history_is_dropped() {
    let (dir, mut sampler) = two_samples();
    server(dir.path(), 2);
    sampler.sample(1010, 10_000, &[]);
    assert!(
        sampler
            .site_metrics(SiteId::new(1).unwrap(), MetricRange::Quarter, 1010)
            .times
            .is_empty()
    );
}

#[test]
fn processes_show_their_user_and_load_without_kernel_threads() {
    let (_dir, sampler) = two_samples();
    let processes = sampler.processes();
    assert_eq!(processes.len(), 1, "{processes:?}");
    let process = &processes[0];
    assert_eq!((process.pid, process.user.as_str()), (10, "site_1"));
    assert_eq!(process.command, "php-fpm: pool site_1");
    assert_eq!((process.cpu_pct, process.memory_mb), (10.0, 2.0));
    assert_eq!(process.state, "S");
}

#[test]
fn a_long_history_is_thinned_and_old_samples_fall_out_of_a_range() {
    let dir = tempfile::tempdir().unwrap();
    server(dir.path(), 0);
    let mut sampler = Sampler::new(dir.path().to_path_buf());
    for step in 0..2000 {
        sampler.sample(step * 5, step * 5000, &[]);
    }
    let now = 1999 * 5;
    let hour = sampler.metrics(MetricRange::Hour, now);
    assert!(hour.times.len() <= MAX_POINTS && hour.times.len() > 100);
    assert_eq!(hour.times.last(), Some(&now));
    assert!(hour.times[0] > now - 3600);
    assert_eq!(hour.cpu[0].values.len(), hour.times.len());
}

#[test]
fn a_command_is_printable_and_bounded() {
    assert_eq!(parse::command(b"a\0b\n\x1bc\0", "x", 100), "a b  c");
    assert_eq!(parse::command(b"", "kworker", 100), "[kworker]");
    assert_eq!(parse::command("ğğğ".as_bytes(), "x", 5), "ğğ");
}

const SLICE: &str = "sys/fs/cgroup/acpalius.slice/acpalius-cage.slice/acpalius-cage-1.slice";

fn cage(root: &std::path::Path, step: u64) {
    put(
        root,
        &format!("{SLICE}/cpu.stat"),
        &format!(
            "usage_usec {}\nnr_periods 90\nnr_throttled 7\nthrottled_usec 5\n",
            2_000_000 * step
        ),
    );
    put(root, &format!("{SLICE}/memory.current"), "10485760\n");
    put(
        root,
        &format!("{SLICE}/memory.events"),
        "low 0\nhigh 12\nmax 3\noom 2\noom_kill 1\n",
    );
    put(root, &format!("{SLICE}/pids.current"), "21\n");
    put(root, &format!("{SLICE}/pids.events"), "max 4\n");
    put(
        root,
        &format!("{SLICE}/io.stat"),
        "8:0 rbytes=1000 wbytes=2000 rios=1 wios=1 dbytes=0 dios=0\n259:0 rbytes=24 wbytes=76 rios=1 wios=1\n",
    );
}

#[test]
fn the_usage_of_a_site_is_read_from_its_slice_when_it_has_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut sampler = Sampler::new(dir.path().to_path_buf());
    let site = [(SiteId::new(1).unwrap(), SiteUser::parse("site_1").unwrap())];
    server(dir.path(), 0);
    cage(dir.path(), 0);
    sampler.sample(1000, 0, &site);
    server(dir.path(), 1);
    cage(dir.path(), 1);
    sampler.sample(1005, 5000, &site);
    let usage = sampler.site_usage(SiteId::new(1).unwrap()).unwrap();
    // The slice is the whole site: 10 MB there, not the 3 MB of the PHP service alone.
    assert_eq!(usage.memory_mb, 10.0);
    // Two seconds of CPU in five.
    assert_eq!(usage.cpu_pct, 40.0);
}

#[test]
fn what_the_kernel_counted_is_reported_per_cage() {
    let dir = tempfile::tempdir().unwrap();
    let mut sampler = Sampler::new(dir.path().to_path_buf());
    let site = [(SiteId::new(1).unwrap(), SiteUser::parse("site_1").unwrap())];
    server(dir.path(), 0);
    cage(dir.path(), 0);
    sampler.sample(1000, 0, &site);
    let all = sampler.pressures();
    assert_eq!(all.len(), 1);
    let pressure = all[0].1;
    assert_eq!(pressure.memory_bytes, 10_485_760);
    assert_eq!(
        (
            pressure.memory_high,
            pressure.memory_max,
            pressure.oom_kills
        ),
        (12, 3, 1)
    );
    assert_eq!(pressure.cpu_throttled, 7);
    assert_eq!((pressure.tasks, pressure.tasks_denied), (21, 4));
    assert_eq!(
        (pressure.io_read_bytes, pressure.io_write_bytes),
        (1024, 2076)
    );
    assert!(pressure.hit_a_limit());
}

#[test]
fn a_refusal_counted_at_a_service_of_the_cage_is_not_lost() {
    let dir = tempfile::tempdir().unwrap();
    let mut sampler = Sampler::new(dir.path().to_path_buf());
    let site = [(SiteId::new(1).unwrap(), SiteUser::parse("site_1").unwrap())];
    server(dir.path(), 0);
    cage(dir.path(), 0);
    // The service reached its own limit first: the slice counted none of it.
    put(dir.path(), &format!("{SLICE}/pids.events"), "max 0\n");
    put(dir.path(), &format!("{SLICE}/cpu.stat"), "nr_throttled 0\n");
    let service = format!("{SLICE}/acpalius-fpm-site_1.service");
    put(dir.path(), &format!("{service}/pids.events"), "max 9\n");
    put(
        dir.path(),
        &format!("{service}/cpu.stat"),
        "nr_throttled 5\n",
    );
    // A scheduled task of the site adds its own; other names are not read.
    let cron = format!("{SLICE}/acpalius-cron-site_1-3.service");
    put(dir.path(), &format!("{cron}/pids.events"), "max 2\n");
    put(
        dir.path(),
        &format!("{SLICE}/other.service/pids.events"),
        "max 99\n",
    );
    sampler.sample(1000, 0, &site);
    let pressure = sampler.pressures()[0].1;
    assert_eq!(pressure.tasks_denied, 11);
    assert_eq!(pressure.cpu_throttled, 5);
    // A larger count at the slice itself is not added to the services' count.
    put(dir.path(), &format!("{SLICE}/pids.events"), "max 30\n");
    assert_eq!(sampler.pressures()[0].1.tasks_denied, 30);
}

#[test]
fn a_cage_the_kernel_knows_nothing_of_reads_as_calm() {
    let dir = tempfile::tempdir().unwrap();
    let mut sampler = Sampler::new(dir.path().to_path_buf());
    let site = [(SiteId::new(1).unwrap(), SiteUser::parse("site_1").unwrap())];
    server(dir.path(), 0);
    sampler.sample(1000, 0, &site);
    // Only the PHP service of the old layout has files, and no counters in it.
    let pressure = sampler.pressures()[0].1;
    assert!(!pressure.hit_a_limit());
    assert_eq!(pressure.tasks, 0);
}

#[test]
fn garbage_in_a_cgroup_file_is_zero_and_never_a_panic() {
    use super::parse::{io_bytes, keyed, single};
    assert_eq!(keyed("max notanumber\n", "max"), 0);
    assert_eq!(keyed("max 99999999999999999999999999\n", "max"), 0);
    assert_eq!(keyed("", "max"), 0);
    assert_eq!(keyed("maxx 5\n", "max"), 0, "a key is matched whole");
    assert_eq!(single("\n\x00junk"), 0);
    assert_eq!(single("-4"), 0);
    assert_eq!(io_bytes("8:0 rbytes=x wbytes=\n"), (0, 0));
    let huge = format!(
        "8:0 rbytes={} wbytes=1\n9:0 rbytes={} wbytes=1\n",
        u64::MAX,
        u64::MAX
    );
    assert_eq!(io_bytes(&huge).0, u64::MAX, "added without overflow");
}

/// Not a test of its own: the Linux job of CI runs it while a real cage is
/// busy, and compares what the daemon's parser read with what the kernel says.
#[test]
#[ignore = "reads the cgroup of a real cage that the isolation job of CI has made"]
fn prints_the_pressure_of_a_real_cage() {
    let sampler = Sampler::new(std::path::PathBuf::from("/"));
    let id = acpalius_core::validation::SiteId::new(1).unwrap();
    let seen = sampler.pressure(id, "acpsite1");
    println!(
        "PRESSURE oom_kills={} cpu_throttled={} tasks_denied={} tasks={} memory_bytes={}",
        seen.oom_kills, seen.cpu_throttled, seen.tasks_denied, seen.tasks, seen.memory_bytes
    );
}

#[test]
fn throttling_is_counted_over_the_time_the_daemon_has_watched() {
    use std::collections::VecDeque;
    let marks: VecDeque<(u64, u64)> = [(1000, 10), (1300, 40), (1600, 100)].into();
    assert_eq!(super::grown(&marks, 130, 1700), (120, 700));
    // The service restarted: the counter went down and counts as new.
    assert_eq!(super::grown(&marks, 5, 1700), (95, 700));
    assert_eq!(super::grown(&VecDeque::new(), 5, 1700), (0, 0));
}
