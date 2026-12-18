#![allow(clippy::unwrap_used)]

use super::*;

fn limits(tasks: u32, workers: u32) -> Result<Isolation, ValidationError> {
    Isolation::new(tasks, 100, 0, 0, 0, workers, 0, 0)
}

#[test]
fn the_default_is_what_every_cage_had_before() {
    let standard = Isolation::default();
    assert_eq!(standard.tasks_max(), 64);
    assert_eq!(standard.io_weight(), 100);
    assert!(!standard.limits_disk_speed());
    assert!(!standard.limits_database());
    assert_eq!(standard.inodes(), 0);
    assert_eq!(standard.php_workers(), 0);
}

#[test]
fn every_edge_of_every_range_is_in_and_one_step_outside_is_out() {
    let edges = [
        ("tasks_max", Isolation::TASKS, false),
        ("io_weight", Isolation::IO_WEIGHT, false),
        ("io_read_mbps", Isolation::IO_MBPS, true),
        ("io_write_mbps", Isolation::IO_MBPS, true),
        ("inodes", Isolation::INODES, true),
        ("php_workers", Isolation::PHP_WORKERS, true),
        ("db_connections", Isolation::DB_CONNECTIONS, true),
        ("db_queries_per_hour", Isolation::DB_QUERIES, true),
    ];
    let build = |field: &str, value: u32| {
        let mut v = [64, 100, 0, 0, 0, 0, 0, 0];
        let at = [
            "tasks_max",
            "io_weight",
            "io_read_mbps",
            "io_write_mbps",
            "inodes",
            "php_workers",
            "db_connections",
            "db_queries_per_hour",
        ]
        .iter()
        .position(|name| *name == field)
        .unwrap();
        v[at] = value;
        if field == "php_workers" {
            // Room for the workers, so the range is what is tested.
            v[0] = 4_096;
        }
        Isolation::new(v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7])
    };
    for (field, (min, max), zero_is_off) in edges {
        assert!(build(field, min).is_ok(), "{field} min");
        assert!(build(field, max).is_ok(), "{field} max");
        assert!(build(field, max + 1).is_err(), "{field} above max");
        let below = min - 1;
        assert_eq!(
            build(field, below).is_ok(),
            below == 0 && zero_is_off,
            "{field} below min"
        );
        assert!(build(field, u32::MAX).is_err(), "{field} u32::MAX");
    }
}

#[test]
fn the_workers_must_fit_in_the_processes() {
    assert!(limits(64, 56).is_ok());
    assert!(limits(64, 57).is_err());
    assert!(limits(16, 8).is_ok());
    assert!(limits(16, 9).is_err());
    // The range the error names is the one that fits.
    match limits(32, 100) {
        Err(ValidationError::OutOfRange { field, max, .. }) => {
            assert_eq!(field, "php_workers");
            assert_eq!(max, 24);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn workers_follow_the_memory_unless_chosen_and_never_outgrow_the_processes() {
    let automatic = Isolation::default();
    assert_eq!(automatic.workers(64), 2);
    assert_eq!(automatic.workers(512), 8);
    assert_eq!(automatic.workers(65_536), 48);
    // 48 workers need 56 processes; 64 leaves room.
    assert!(automatic.workers(65_536) + Isolation::TASKS_HEADROOM <= automatic.tasks_max());
    let small = limits(16, 0).unwrap();
    assert_eq!(small.workers(65_536), 8);
    let chosen = limits(128, 20).unwrap();
    assert_eq!(chosen.workers(64), 20);
}

#[test]
fn a_profile_name_is_plain_text() {
    assert_eq!(
        ProfileName::parse("  Business 2  ").unwrap().as_str(),
        "Business 2"
    );
    assert!(ProfileName::parse("a.b_c-d").is_ok());
    for bad in [
        "",
        "   ",
        "two  spaces",
        "<script>alert(1)</script>",
        "Robert'); DROP TABLE sites;--",
        "line\nbreak",
        "tab\tbed",
        "nul\0byte",
        "ünicode",
        "../../etc/passwd/",
        "semi;colon",
        "quote\"d",
        "back\\slash",
        "%s%n",
        "{{ 7*7 }}",
        "$(id)",
        "`id`",
    ] {
        assert!(ProfileName::parse(bad).is_err(), "{bad:?}");
    }
    assert!(ProfileName::parse(&"a".repeat(40)).is_ok());
    assert!(ProfileName::parse(&"a".repeat(41)).is_err());
}

#[test]
fn a_cage_that_ran_into_nothing_has_hit_no_limit() {
    let mut pressure = CagePressure::default();
    assert!(!pressure.hit_a_limit());
    pressure.memory_high = 90;
    assert!(!pressure.hit_a_limit(), "reclaim is not a wall");
    pressure.cpu_throttled = 1;
    assert!(pressure.hit_a_limit());
}
