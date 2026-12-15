#![allow(clippy::unwrap_used)]

use super::*;

fn calendar(expression: &str) -> String {
    Schedule::parse(expression)
        .unwrap()
        .on_calendar()
        .to_owned()
}

#[test]
fn presets_become_systemd_calendars() {
    let expected = [
        (Preset::EveryMinute, "*-*-* *:*:00"),
        (
            Preset::EveryFiveMinutes,
            "*-*-* *:0,5,10,15,20,25,30,35,40,45,50,55:00",
        ),
        (Preset::Hourly, "*-*-* *:0:00"),
        (Preset::Daily, "*-*-* 0:0:00"),
        (Preset::Weekly, "Sun *-*-* 0:0:00"),
    ];
    for (preset, calendar) in expected {
        let schedule = Schedule::from_preset(preset).unwrap();
        assert_eq!(schedule.on_calendar(), calendar, "{preset:?}");
        assert_eq!(Preset::from_key(preset.key()), Some(preset));
    }
}

#[test]
fn fields_support_lists_ranges_and_steps() {
    assert_eq!(calendar("30 2 * * *"), "*-*-* 2:30:00");
    assert_eq!(calendar("0,30 8-10 * * *"), "*-*-* 8,9,10:0,30:00");
    assert_eq!(calendar("10-20/5 */12 * * *"), "*-*-* 0,12:10,15,20:00");
    assert_eq!(calendar("0 0 1,15 * *"), "*-*-1,15 0:0:00");
    assert_eq!(calendar("0 0 1 6 *"), "*-6-1 0:0:00");
    // Spacing is not kept.
    assert_eq!(
        Schedule::parse("  0   3 *  * * ").unwrap().as_str(),
        "0 3 * * *"
    );
}

#[test]
fn weekdays_are_named_monday_first_and_seven_is_sunday() {
    assert_eq!(calendar("0 6 * * 1-5"), "Mon,Tue,Wed,Thu,Fri *-*-* 6:0:00");
    assert_eq!(calendar("0 6 * * 0,6"), "Sat,Sun *-*-* 6:0:00");
    assert_eq!(calendar("0 6 * * 7"), "Sun *-*-* 6:0:00");
    assert_eq!(calendar("0 6 * * 0-6"), "*-*-* 6:0:00");
    assert_eq!(calendar("0 6 * * */2"), "Tue,Thu,Sat,Sun *-*-* 6:0:00");
}

#[test]
fn schedules_that_are_not_plain_cron_are_refused() {
    for bad in [
        "",
        "* * * *",
        "* * * * * *",
        "60 * * * *",
        "* 24 * * *",
        "* * 0 * *",
        "* * 32 * *",
        "* * * 13 *",
        "* * * * 8",
        "*/0 * * * *",
        "5-1 * * * *",
        "5/10 * * * *",
        "@daily",
        "a b c d e",
        "* * * jan *",
        "* * * * mon",
        "-1 * * * *",
        "1,,2 * * * *",
        "0 0 1 * 1",
        "$(id) * * * *",
        "0 0 * * *; id",
    ] {
        assert!(Schedule::parse(bad).is_err(), "{bad:?}");
    }
    assert!(Schedule::parse(&format!("0 0 * * {}", "1,".repeat(60))).is_err());
}

#[test]
fn script_paths_stay_inside_the_project() {
    for good in ["cron.php", "bin/run-task.php", "a/b/c_d.e.php"] {
        assert_eq!(ScriptPath::parse(good).unwrap().as_str(), good);
    }
    for bad in [
        "",
        "/etc/x.php",
        "../x.php",
        "a/../x.php",
        "a/./x.php",
        "a//x.php",
        "x.sh",
        "x.php.txt",
        "-x.php",
        "a b.php",
        "a;b.php",
        "a\nb.php",
        "a%20b.php",
        "a$b.php",
        "a\\b.php",
        "a..b.php",
        "ü.php",
    ] {
        assert!(ScriptPath::parse(bad).is_err(), "{bad:?}");
    }
    assert!(ScriptPath::parse(&format!("{}.php", "a".repeat(200))).is_err());
}

#[test]
fn arguments_are_plain_words() {
    let args = TaskArgs::parse("--env=prod  --limit=10 a/b:c,d@e+f").unwrap();
    assert_eq!(args.text(), "--env=prod --limit=10 a/b:c,d@e+f");
    assert!(TaskArgs::parse("").unwrap().is_empty());
    for bad in [
        "a;b", "a|b", "a&b", "$HOME", "`id`", "$(id)", "a\"b", "a'b", "a%n", "a\\b", "..",
        "a/../b", "a>b", "a<b", "a*b", "a?b", "a#b", "a~b", "a{b}", "a(b)", "ü",
    ] {
        assert!(TaskArgs::parse(bad).is_err(), "{bad:?}");
    }
    // Control characters other than blanks.
    assert!(TaskArgs::parse("a\u{0}b").is_err());
    assert!(TaskArgs::parse("a\u{7f}").is_err());
    assert!(TaskArgs::parse(&"a ".repeat(17)).is_err());
    assert!(TaskArgs::parse(&"a".repeat(101)).is_err());
    assert!(TaskArgs::parse(&"a ".repeat(16)).is_ok());
}

#[test]
fn console_commands_are_allowed_by_name() {
    for good in [
        "cache:clear",
        "messenger:consume",
        "app:send-mail",
        "app:a:b_c",
    ] {
        assert!(ConsoleCommand::parse(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "app:",
        "app:-x",
        "about",
        "debug:container",
        "doctrine:schema:drop",
        "app:X",
        "app:a b",
        "app:a;id",
        "cache:clear;id",
        "make:controller",
    ] {
        assert!(ConsoleCommand::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn tasks_round_trip_through_their_stored_parts() {
    let tasks = [
        Task::PhpScript {
            script: ScriptPath::parse("jobs/run.php").unwrap(),
            args: TaskArgs::parse("--fast x=1").unwrap(),
        },
        Task::LaravelSchedule,
        Task::SymfonyConsole {
            command: ConsoleCommand::parse("app:report").unwrap(),
            args: TaskArgs::parse("--daily").unwrap(),
        },
    ];
    for task in tasks {
        let back = Task::from_parts(task.kind(), task.target(), &task.args_text()).unwrap();
        assert_eq!(back, task);
    }
    assert!(Task::from_parts("shell", "id", "").is_err());
    assert!(Task::from_parts("php_script", "../x.php", "").is_err());
    assert!(Task::from_parts("symfony_console", "about", "").is_err());
}

#[test]
fn command_lines_hold_only_validated_words() {
    let php = "/usr/bin/php8.4";
    let script = Task::PhpScript {
        script: ScriptPath::parse("jobs/run.php").unwrap(),
        args: TaskArgs::parse("--fast").unwrap(),
    };
    assert_eq!(script.argv(php), [php, "jobs/run.php", "--fast"]);
    assert_eq!(
        Task::LaravelSchedule.argv(php),
        [php, "artisan", "schedule:run"]
    );
    let console = Task::SymfonyConsole {
        command: ConsoleCommand::parse("cache:clear").unwrap(),
        args: TaskArgs::default(),
    };
    assert_eq!(console.argv(php), [php, "bin/console", "cache:clear"]);
}

#[test]
fn times_are_written_in_utc() {
    assert_eq!(format_time(0), "1970-01-01 00:00 UTC");
    assert_eq!(format_time(1_700_000_100), "2023-11-14 22:15 UTC");
}

#[test]
fn tasks_fit_their_framework() {
    assert!(Task::LaravelSchedule.fits(Framework::Laravel));
    assert!(!Task::LaravelSchedule.fits(Framework::Symfony));
    assert!(!Task::LaravelSchedule.fits(Framework::Generic));
    let console = Task::SymfonyConsole {
        command: ConsoleCommand::parse("cache:clear").unwrap(),
        args: TaskArgs::default(),
    };
    assert!(console.fits(Framework::Symfony) && !console.fits(Framework::Laravel));
    let script = Task::PhpScript {
        script: ScriptPath::parse("a.php").unwrap(),
        args: TaskArgs::default(),
    };
    assert!(
        Framework::ALL
            .iter()
            .all(|framework| script.fits(*framework))
    );
}
