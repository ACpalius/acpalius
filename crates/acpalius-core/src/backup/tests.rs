use super::*;

fn clock(epoch: i64, weekday: u8, day: u8) -> Clock {
    Clock {
        epoch,
        hour: 3,
        weekday,
        day,
    }
}

const DAY: i64 = 86_400;

#[test]
fn local_folders_stay_clear_of_the_system_and_the_sites() {
    for good in [
        "/var/backups/acpalius",
        "/mnt/backup",
        "/srv/backups",
        "/backup/acp",
    ] {
        assert!(LocalDir::parse(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "/",
        "/var",
        "backups",
        "/etc/x",
        "/home/site_1",
        "/home",
        "/root/b",
        "/run/x",
        "/var/lib/acpalius",
        "/var/backups/../etc",
        "/var/backups//x",
        "/var/backups/",
        "/var/backups/a b",
        "/var/backups/;x",
        "/var/backups/.hidden",
        "/proc/1",
        "/tmp/b",
        "/usr/local/b",
        "/srv/sites/x",
    ] {
        assert!(LocalDir::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn bucket_region_prefix_and_ids_are_checked() {
    assert!(Bucket::parse("my-backups.2026").is_ok());
    for bad in ["ab", "My-Bucket", "-abc", "abc-", "a..b", "a_b", "a b"] {
        assert!(Bucket::parse(bad).is_err(), "{bad}");
    }
    assert!(Region::parse("eu-central-1").is_ok());
    assert!(Region::parse("auto").is_err());
    assert!(Region::parse("EU-1").is_err());
    assert!(KeyPrefix::parse("").is_ok());
    assert!(KeyPrefix::parse("servers/main").is_ok());
    for bad in ["/x", "x/", "a//b", "../x", "a/../b", "a b", "a;b"] {
        assert!(KeyPrefix::parse(bad).is_err(), "{bad}");
    }
    assert!(AccountId::parse("0123456789abcdef0123456789abcdef").is_ok());
    assert!(AccountId::parse("xyz").is_err());
    assert!(AccessKeyId::parse("AKIAIOSFODNN7EXAMPLE").is_ok());
    assert!(AccessKeyId::parse("short").is_err());
    assert!(AccessKeyId::parse("AKIA IOSFODNN7EXAMPLE").is_err());
}

#[test]
fn a_secret_key_may_hold_slashes_but_no_quotes_or_spaces_and_never_prints() {
    let key = SecretKey::parse("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY").unwrap();
    assert_eq!(format!("{key:?}"), "SecretKey(..)");
    for bad in [
        "short",
        "has space 1234567890123",
        "quo\"te12345678901234",
        "new\nline12345678901",
    ] {
        assert!(SecretKey::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_window_wraps_past_midnight() {
    let mut settings = BackupSettings::default();
    assert!(settings.in_window(2) && settings.in_window(5));
    assert!(!settings.in_window(6) && !settings.in_window(1));
    settings.window_start = 22;
    settings.window_end = 4;
    assert!(settings.in_window(23) && settings.in_window(0) && settings.in_window(3));
    assert!(!settings.in_window(4) && !settings.in_window(12));
    settings.window_end = 22;
    assert!((0..24).all(|hour| settings.in_window(hour)));
}

#[test]
fn settings_and_policies_are_range_checked() {
    let mut settings = BackupSettings::default();
    assert!(settings.check().is_ok());
    settings.max_keep = 0;
    assert!(settings.check().is_err());
    settings.max_keep = 31;
    assert!(settings.check().is_err());
    settings.max_keep = 5;
    settings.window_end = 24;
    assert!(settings.check().is_err());

    let settings = BackupSettings::default();
    let mut policy = Policy::default();
    assert!(policy.check(&settings).is_ok());
    policy.keep = 6;
    assert!(
        policy.check(&settings).is_err(),
        "more than the administrator allows"
    );
    policy.keep = 5;
    policy.weekday = 7;
    assert!(policy.check(&settings).is_err());
    policy.weekday = 0;
    policy.targets.clear();
    assert!(policy.check(&settings).is_err());
}

#[test]
fn targets_are_stored_as_text_and_read_back_without_repeats() {
    let policy = Policy {
        targets: vec![BackupTarget::Local, BackupTarget::R2],
        ..Policy::default()
    };
    assert_eq!(policy.targets_text(), "local,r2");
    assert_eq!(
        Policy::parse_targets("local, r2,local,nonsense"),
        vec![BackupTarget::Local, BackupTarget::R2]
    );
}

#[test]
fn a_daily_backup_is_due_after_about_a_day() {
    let policy = Policy {
        enabled: true,
        ..Policy::default()
    };
    assert!(policy.due(None, &clock(1_000_000, 0, 1)));
    assert!(!policy.due(Some(1_000_000 - 10 * 3600), &clock(1_000_000, 0, 1)));
    assert!(policy.due(Some(1_000_000 - 21 * 3600), &clock(1_000_000, 0, 1)));
    let off = Policy::default();
    assert!(!off.due(None, &clock(1_000_000, 0, 1)));
}

#[test]
fn a_weekly_backup_waits_for_its_day_but_is_never_skipped() {
    let policy = Policy {
        enabled: true,
        frequency: BackupFrequency::Weekly,
        weekday: 6,
        ..Policy::default()
    };
    let now = 100 * DAY;
    // Yesterday's backup, on the right day: not yet.
    assert!(!policy.due(Some(now - DAY), &clock(now, 6, 10)));
    // Seven days ago, on the right day: due.
    assert!(policy.due(Some(now - 7 * DAY), &clock(now, 6, 10)));
    // Seven days ago on the wrong day: waits for Sunday.
    assert!(!policy.due(Some(now - 7 * DAY), &clock(now, 2, 10)));
    // Missed a whole week: made at the next chance.
    assert!(policy.due(Some(now - 9 * DAY), &clock(now, 2, 10)));
}

#[test]
fn a_monthly_backup_is_made_on_the_first() {
    let policy = Policy {
        enabled: true,
        frequency: BackupFrequency::Monthly,
        ..Policy::default()
    };
    let now = 200 * DAY;
    assert!(!policy.due(Some(now - 29 * DAY), &clock(now, 0, 15)));
    assert!(policy.due(Some(now - 29 * DAY), &clock(now, 0, 1)));
    assert!(policy.due(Some(now - 34 * DAY), &clock(now, 0, 15)));
}

#[test]
fn the_clock_reads_what_date_prints() {
    let clock = Clock::parse(5, "03 7 15\n").unwrap();
    assert_eq!((clock.hour, clock.weekday, clock.day), (3, 6, 15));
    assert!(Clock::parse(5, "25 1 1").is_none());
    assert!(Clock::parse(5, "03 8 1").is_none());
    assert!(Clock::parse(5, "garbage").is_none());
}

#[test]
fn items_are_named_by_what_they_hold() {
    let files = RunItem {
        name: "files".into(),
        snapshot: "0123abcd".into(),
        bytes: 1,
    };
    assert!(files.check().is_ok());
    assert_eq!(files.stored_name(), "/files.tar");
    let db = RunItem {
        name: "db_site1_shop".into(),
        snapshot: "0123abcd".into(),
        bytes: 1,
    };
    assert!(db.check().is_ok());
    assert_eq!(db.file_name(), "db_site1_shop.sql");
    for bad in ["db_", "db_a-b", "../files", "files.tar", "db_a;b"] {
        let item = RunItem {
            name: bad.into(),
            snapshot: "0123abcd".into(),
            bytes: 1,
        };
        assert!(item.check().is_err(), "{bad}");
    }
    let odd = RunItem {
        snapshot: "zz".into(),
        ..files
    };
    assert!(odd.check().is_err());
}

#[test]
fn every_site_has_its_own_repository_password() {
    let key = [7u8; 32];
    let one = repository_password(&key, SiteId::new(1).unwrap());
    let two = repository_password(&key, SiteId::new(2).unwrap());
    assert_eq!(one.len(), 64);
    assert_ne!(one, two);
    assert_eq!(one, repository_password(&key, SiteId::new(1).unwrap()));
    assert_ne!(
        one,
        repository_password(&[8u8; 32], SiteId::new(1).unwrap())
    );
}
