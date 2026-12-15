use std::fs;

use super::*;
use crate::testutil::{MockRunner, layout};
use acpalius_core::service_settings::MariadbSettings;

/// A server with 8 GB and both engines.
fn server() -> (tempfile::TempDir, Layout) {
    let (dir, layout) = layout();
    for (file, text) in [
        ("proc/meminfo", "MemTotal: 8388608 kB\n"),
        ("usr/sbin/mariadbd", ""),
        ("usr/lib/postgresql/16/bin/postgres", ""),
    ] {
        let path = layout.root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    (dir, layout)
}

#[tokio::test]
async fn both_engines_are_tested_then_restarted_with_half_the_server() {
    let (_dir, layout) = server();
    let runner = MockRunner::default();
    apply(
        &runner,
        &layout,
        Profile::Balanced,
        &EngineSettings::default(),
    )
    .await
    .unwrap();

    let mariadb = fs::read_to_string(&layout.mariadb_conf).unwrap();
    assert!(
        mariadb.contains("innodb_buffer_pool_size = 1228M"),
        "{mariadb}"
    );
    let pg = layout
        .postgresql_etc
        .join("16/main/conf.d/99-acpalius.conf");
    let pg = fs::read_to_string(pg).unwrap();
    assert!(pg.contains("shared_buffers = 1024MB"), "{pg}");

    let calls = runner.calls();
    let position = |needle: &str| calls.iter().position(|call| call.contains(needle)).unwrap();
    assert!(position("mariadbd --defaults-file=") < position("restart mariadb"));
    assert!(position("-C shared_buffers") < position("restart postgresql@16-main"));
}

#[tokio::test]
async fn a_rejected_file_is_never_put_in_place() {
    let (_dir, layout) = server();
    let runner = MockRunner::failing("mariadbd --defaults-file");
    assert!(
        apply(
            &runner,
            &layout,
            Profile::LowRam,
            &EngineSettings::default()
        )
        .await
        .is_err()
    );
    assert!(!layout.mariadb_conf.exists());
    assert!(!runner.calls().iter().any(|call| call.contains("restart")));
}

#[tokio::test]
async fn an_engine_that_does_not_come_back_gets_its_old_settings() {
    let (_dir, layout) = server();
    fs::create_dir_all(layout.mariadb_conf.parent().unwrap()).unwrap();
    fs::write(&layout.mariadb_conf, "old").unwrap();
    let runner = MockRunner::failing("restart mariadb");
    assert!(
        apply(
            &runner,
            &layout,
            Profile::HighTraffic,
            &EngineSettings::default()
        )
        .await
        .is_err()
    );
    assert_eq!(fs::read_to_string(&layout.mariadb_conf).unwrap(), "old");
}

#[tokio::test]
async fn the_administrators_numbers_replace_the_profile_in_the_same_file() {
    let (_dir, layout) = server();
    let runner = MockRunner::default();
    let settings = MariadbSettings::new(Some(400), Some(512), Some(64), true, 3).unwrap();
    apply_mariadb(&runner, &layout, Profile::Balanced, &settings)
        .await
        .unwrap();

    let text = fs::read_to_string(&layout.mariadb_conf).unwrap();
    for line in [
        "max_connections = 400",
        "innodb_buffer_pool_size = 512M",
        "max_allowed_packet = 64M",
        "slow_query_log = 1",
        "long_query_time = 3",
    ] {
        assert!(text.contains(line), "{line} missing in {text}");
    }
    // Only the engine that was asked for is touched.
    let calls = runner.calls();
    assert!(calls.iter().any(|call| call.contains("restart mariadb")));
    assert!(!calls.iter().any(|call| call.contains("postgres")));
}

#[tokio::test]
async fn settings_left_empty_keep_the_profile_and_write_no_extra_lines() {
    let (_dir, layout) = server();
    let runner = MockRunner::default();
    apply_mariadb(
        &runner,
        &layout,
        Profile::Balanced,
        &MariadbSettings::default(),
    )
    .await
    .unwrap();

    let text = fs::read_to_string(&layout.mariadb_conf).unwrap();
    assert!(text.contains("max_connections = 150"), "{text}");
    assert!(text.contains("innodb_buffer_pool_size = 1228M"), "{text}");
    assert!(!text.contains("max_allowed_packet"), "{text}");
    assert!(!text.contains("slow_query_log"), "{text}");
}

#[tokio::test]
async fn settings_the_engine_rejects_leave_the_old_file_alone() {
    let (_dir, layout) = server();
    fs::create_dir_all(layout.mariadb_conf.parent().unwrap()).unwrap();
    fs::write(&layout.mariadb_conf, "old").unwrap();
    let runner = MockRunner::failing("mariadbd --defaults-file");
    let settings = MariadbSettings::new(Some(400), None, None, false, 2).unwrap();
    assert!(
        apply_mariadb(&runner, &layout, Profile::Balanced, &settings)
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&layout.mariadb_conf).unwrap(), "old");
    assert!(!runner.calls().iter().any(|call| call.contains("restart")));
}

#[tokio::test]
async fn the_administrators_postgresql_numbers_replace_the_profile() {
    let (_dir, layout) = server();
    let runner = MockRunner::default();
    let settings = PostgresqlSettings::new(Some(250), Some(512), Some(16), Some(400)).unwrap();
    apply_postgresql(&runner, &layout, Profile::Balanced, &settings)
        .await
        .unwrap();

    let path = layout
        .postgresql_etc
        .join("16/main/conf.d/99-acpalius.conf");
    let text = fs::read_to_string(path).unwrap();
    for line in [
        "max_connections = 250",
        "shared_buffers = 512MB",
        "work_mem = 16MB",
        "log_min_duration_statement = 400",
    ] {
        assert!(text.contains(line), "{line} missing in {text}");
    }
    // Only PostgreSQL is touched.
    let calls = runner.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.contains("restart postgresql@16-main"))
    );
    assert!(!calls.iter().any(|c| c.contains("mariadb")));
    assert!(!layout.mariadb_conf.exists());
}

#[tokio::test]
async fn postgresql_left_empty_logs_no_statements() {
    let (_dir, layout) = server();
    let runner = MockRunner::default();
    apply_postgresql(
        &runner,
        &layout,
        Profile::Balanced,
        &PostgresqlSettings::default(),
    )
    .await
    .unwrap();
    let path = layout
        .postgresql_etc
        .join("16/main/conf.d/99-acpalius.conf");
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains("max_connections = 150"), "{text}");
    assert!(!text.contains("log_min_duration_statement"), "{text}");
}

fn tweaks(
    service: acpalius_core::tweaks::Service,
    values: &[(&str, acpalius_core::tweaks::Value)],
) -> acpalius_core::tweaks::Tweaks {
    acpalius_core::tweaks::Tweaks::new(
        service,
        values
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
    )
    .unwrap()
}

#[tokio::test]
async fn mariadb_fine_settings_are_written_after_the_basic_ones() {
    use acpalius_core::tweaks::{Service, Value};
    let (_dir, layout) = server();
    let runner = MockRunner::default();
    let settings = MariadbSettings::default().with_tweaks(tweaks(
        Service::Mariadb,
        &[
            ("wait_timeout", Value::Int(600)),
            ("skip_name_resolve", Value::Bool(true)),
            ("innodb_flush_method", Value::Word("O_DIRECT".into())),
        ],
    ));
    apply_mariadb(&runner, &layout, Profile::Balanced, &settings)
        .await
        .unwrap();
    let text = fs::read_to_string(&layout.mariadb_conf).unwrap();
    for line in [
        "wait_timeout = 600",
        "skip_name_resolve = ON",
        "innodb_flush_method = O_DIRECT",
    ] {
        assert!(text.lines().any(|l| l == line), "{line} missing in {text}");
    }
    // Checked by MariaDB itself before the file is put in place.
    assert!(
        runner
            .calls()
            .iter()
            .any(|call| call.starts_with("mariadbd --defaults-file="))
    );
}

#[tokio::test]
async fn postgresql_fine_settings_are_written_with_the_profile() {
    use acpalius_core::tweaks::{Service, Value};
    let (_dir, layout) = server();
    let runner = MockRunner::default();
    let settings = PostgresqlSettings::default().with_tweaks(tweaks(
        Service::Postgresql,
        &[
            ("statement_timeout", Value::Int(30_000)),
            ("jit", Value::Bool(false)),
            ("synchronous_commit", Value::Word("local".into())),
        ],
    ));
    apply_postgresql(&runner, &layout, Profile::Balanced, &settings)
        .await
        .unwrap();
    let path = layout
        .postgresql_etc
        .join("16/main/conf.d/99-acpalius.conf");
    let text = fs::read_to_string(path).unwrap();
    for line in [
        "statement_timeout = 30000ms",
        "jit = off",
        "synchronous_commit = local",
        "shared_buffers = 1024MB",
    ] {
        assert!(text.lines().any(|l| l == line), "{line} missing in {text}");
    }
}
