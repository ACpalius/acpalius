//! Database settings from the size of the server. Pure, so the panel can show
//! exactly what the daemon will write.

use crate::models::Profile;

/// What the settings are computed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hardware {
    pub ram_mb: u64,
    pub ssd: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DbTuning {
    pub max_connections: u32,
    pub innodb_buffer_pool_mb: u64,
    pub innodb_log_file_mb: u64,
    pub innodb_io_capacity: u32,
    pub shared_buffers_mb: u64,
    pub effective_cache_mb: u64,
    pub work_mem_mb: u64,
    pub maintenance_work_mem_mb: u64,
    pub random_page_cost: &'static str,
    pub effective_io_concurrency: u32,
}

/// With both engines installed they share the server, so each gets half.
pub fn tune(profile: Profile, hardware: Hardware, both_engines: bool) -> DbTuning {
    let ram = hardware.ram_mb;
    let engines = if both_engines { 2 } else { 1 };
    let share = |percent: u64, least: u64| (ram * percent / 100 / engines).max(least);
    let (pool, shared, cache, connections) = match profile {
        Profile::LowRam => (25, 15, 40, 60),
        Profile::Balanced => (30, 25, 50, 150),
        Profile::HighTraffic => (35, 25, 60, 300),
    };
    let innodb_buffer_pool_mb = share(pool, 128);
    let shared_buffers_mb = share(shared, 64);
    DbTuning {
        max_connections: connections,
        innodb_buffer_pool_mb,
        innodb_log_file_mb: (innodb_buffer_pool_mb / 4).clamp(48, 1024),
        innodb_io_capacity: if hardware.ssd { 2000 } else { 200 },
        shared_buffers_mb,
        effective_cache_mb: share(cache, shared_buffers_mb),
        // Each sort of each connection may take this much.
        work_mem_mb: (ram / engines / u64::from(connections) / 8).clamp(2, 64),
        maintenance_work_mem_mb: (ram / engines / 16).clamp(32, 1024),
        random_page_cost: if hardware.ssd { "1.1" } else { "4" },
        effective_io_concurrency: if hardware.ssd { 200 } else { 2 },
    }
}

/// The profile suggested for a server of this size.
pub fn recommended(hardware: Hardware, cores: u32) -> Profile {
    if hardware.ram_mb < 3000 {
        Profile::LowRam
    } else if hardware.ram_mb >= 15_000 && cores >= 8 {
        Profile::HighTraffic
    } else {
        Profile::Balanced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: Hardware = Hardware {
        ram_mb: 8000,
        ssd: true,
    };

    #[test]
    fn the_buffer_pool_stays_between_a_quarter_and_35_percent() {
        for &profile in Profile::ALL {
            let pool = tune(profile, SERVER, false).innodb_buffer_pool_mb;
            assert!((2000..=2800).contains(&pool), "{pool}");
            assert_eq!(tune(profile, SERVER, true).innodb_buffer_pool_mb, pool / 2);
        }
    }

    #[test]
    fn a_tiny_server_keeps_working_minimums() {
        let tiny = Hardware {
            ram_mb: 256,
            ssd: false,
        };
        let tuned = tune(Profile::LowRam, tiny, true);
        assert_eq!(
            (tuned.innodb_buffer_pool_mb, tuned.shared_buffers_mb),
            (128, 64)
        );
        assert_eq!((tuned.work_mem_mb, tuned.innodb_io_capacity), (2, 200));
    }

    #[test]
    fn the_suggestion_follows_the_size() {
        let of = |ram_mb, cores| recommended(Hardware { ram_mb, ssd: true }, cores);
        assert_eq!(of(2000, 2), Profile::LowRam);
        assert_eq!(of(8000, 4), Profile::Balanced);
        assert_eq!(of(32_000, 16), Profile::HighTraffic);
    }
}
