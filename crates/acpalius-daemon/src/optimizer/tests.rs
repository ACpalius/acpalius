use std::fs;

use super::*;
use crate::testutil::{MockRunner, layout};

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
    apply(&runner, &layout, Profile::Balanced).await.unwrap();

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
    assert!(apply(&runner, &layout, Profile::LowRam).await.is_err());
    assert!(!layout.mariadb_conf.exists());
    assert!(!runner.calls().iter().any(|call| call.contains("restart")));
}

#[tokio::test]
async fn an_engine_that_does_not_come_back_gets_its_old_settings() {
    let (_dir, layout) = server();
    fs::create_dir_all(layout.mariadb_conf.parent().unwrap()).unwrap();
    fs::write(&layout.mariadb_conf, "old").unwrap();
    let runner = MockRunner::failing("restart mariadb");
    assert!(apply(&runner, &layout, Profile::HighTraffic).await.is_err());
    assert_eq!(fs::read_to_string(&layout.mariadb_conf).unwrap(), "old");
}
