use acpalius_core::db::services::Database;
use acpalius_core::dbauth::DbVerifier;
use acpalius_core::isolation::Isolation;
use acpalius_core::models::{DatabaseStatus, DbEngine};
use acpalius_core::validation::{DbName, SiteId};

use super::*;
use crate::testutil::MockRunner;

const HASH: &str = "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E19";
const SCRAM: &str = "SCRAM-SHA-256$4096:c2FsdA==$c3RvcmVk:c2VydmVy";

fn database(engine: DbEngine, verifier: &str) -> Database {
    let site = SiteId::new(3).unwrap();
    Database {
        id: 1,
        site_id: site,
        name: DbName::new(site, "my_app").unwrap(),
        user: DbName::new(site, "my_app").unwrap(),
        verifier: DbVerifier::parse(engine, verifier).unwrap(),
        status: DatabaseStatus::Pending,
        created_at: String::new(),
        read_only: false,
        others: Vec::new(),
    }
}

#[tokio::test]
async fn mariadb_gets_a_database_and_a_user_limited_to_it() {
    let runner = MockRunner::default();
    apply(&runner, &database(DbEngine::Mariadb, HASH))
        .await
        .unwrap();

    assert_eq!(runner.calls(), ["mariadb --protocol=socket --batch"]);
    let sql = &runner.inputs()[0];
    assert!(sql.contains("CREATE DATABASE IF NOT EXISTS `s3_my_app`"));
    assert!(sql.contains(&format!(
        "CREATE OR REPLACE USER `s3_my_app`@`localhost` IDENTIFIED BY PASSWORD '{HASH}';"
    )));
    // `_` is a wildcard in GRANT, so it is escaped.
    assert!(sql.contains("GRANT ALL PRIVILEGES ON `s3\\_my\\_app`.* TO `s3_my_app`@`localhost`;"));
    assert!(!sql.contains("*.*"));
}

#[tokio::test]
async fn postgresql_gets_an_unprivileged_role_and_a_closed_database() {
    let runner = MockRunner::default();
    apply(&runner, &database(DbEngine::Postgresql, SCRAM))
        .await
        .unwrap();

    assert_eq!(
        runner.calls(),
        ["runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 -d postgres"]
    );
    let sql = &runner.inputs()[0];
    for part in [
        "CREATE ROLE \"s3_my_app\"",
        "NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION",
        &format!("PASSWORD '{SCRAM}'"),
        "CREATE DATABASE \"s3_my_app\" OWNER \"s3_my_app\"",
        "REVOKE CONNECT, TEMPORARY ON DATABASE \"s3_my_app\" FROM PUBLIC;",
    ] {
        assert!(sql.contains(part), "{part}\n{sql}");
    }
}

#[tokio::test]
async fn hashes_never_appear_in_the_process_list() {
    let runner = MockRunner::default();
    for (engine, verifier) in [(DbEngine::Mariadb, HASH), (DbEngine::Postgresql, SCRAM)] {
        apply(&runner, &database(engine, verifier)).await.unwrap();
    }
    assert!(
        !runner
            .calls()
            .iter()
            .any(|call| call.contains(HASH) || call.contains("SCRAM"))
    );
}

#[tokio::test]
async fn removal_drops_the_database_and_its_user() {
    let runner = MockRunner::default();
    remove(&runner, &database(DbEngine::Mariadb, HASH))
        .await
        .unwrap();
    remove(&runner, &database(DbEngine::Postgresql, SCRAM))
        .await
        .unwrap();

    let inputs = runner.inputs();
    assert!(inputs[0].contains("DROP DATABASE IF EXISTS `s3_my_app`;"));
    assert!(inputs[0].contains("DROP USER IF EXISTS `s3_my_app`@`localhost`;"));
    assert!(inputs[1].contains("DROP DATABASE IF EXISTS \"s3_my_app\" WITH (FORCE);"));
    assert!(inputs[1].contains("DROP ROLE IF EXISTS \"s3_my_app\";"));
}

#[tokio::test]
async fn a_client_error_is_reported() {
    let runner = MockRunner::failing("mariadb");
    assert!(matches!(
        apply(&runner, &database(DbEngine::Mariadb, HASH)).await,
        Err(ApplyError::CommandFailed { .. })
    ));
}

fn ceilings(connections: u32, queries: u32) -> Isolation {
    Isolation::new(64, 100, 0, 0, 0, 0, connections, queries).unwrap()
}

#[tokio::test]
async fn a_mariadb_user_gets_the_ceilings_of_its_site() {
    let runner = MockRunner::default();
    set_limits(
        &runner,
        &database(DbEngine::Mariadb, HASH),
        ceilings(12, 3_000),
    )
    .await
    .unwrap();
    assert_eq!(
        runner.inputs(),
        [
            "ALTER USER `s3_my_app`@`localhost` WITH MAX_USER_CONNECTIONS 12 MAX_QUERIES_PER_HOUR 3000;\n"
        ]
    );
}

#[tokio::test]
async fn no_ceiling_is_a_zero_so_that_an_old_ceiling_goes() {
    let runner = MockRunner::default();
    set_limits(&runner, &database(DbEngine::Mariadb, HASH), ceilings(0, 0))
        .await
        .unwrap();
    assert!(runner.inputs()[0].contains("MAX_USER_CONNECTIONS 0 MAX_QUERIES_PER_HOUR 0;"));
    let runner = MockRunner::default();
    set_limits(
        &runner,
        &database(DbEngine::Postgresql, SCRAM),
        ceilings(0, 0),
    )
    .await
    .unwrap();
    assert_eq!(
        runner.inputs(),
        ["ALTER ROLE \"s3_my_app\" CONNECTION LIMIT -1;\n"]
    );
}

#[tokio::test]
async fn postgresql_counts_connections_only() {
    let runner = MockRunner::default();
    set_limits(
        &runner,
        &database(DbEngine::Postgresql, SCRAM),
        ceilings(7, 9_999),
    )
    .await
    .unwrap();
    let sql = &runner.inputs()[0];
    assert_eq!(sql, "ALTER ROLE \"s3_my_app\" CONNECTION LIMIT 7;\n");
    assert!(!sql.contains("9999"));
}

#[tokio::test]
async fn a_user_made_new_is_limited_in_the_same_batch() {
    let runner = MockRunner::default();
    apply_limited(&runner, &database(DbEngine::Mariadb, HASH), ceilings(5, 0))
        .await
        .unwrap();
    assert_eq!(runner.calls().len(), 1, "one trip to the engine");
    let sql = &runner.inputs()[0];
    let created = sql.find("CREATE OR REPLACE USER").unwrap();
    let limited = sql.find("ALTER USER").unwrap();
    assert!(
        created < limited,
        "limits come after the user exists:\n{sql}"
    );
    assert!(sql.contains("MAX_USER_CONNECTIONS 5"));
}

#[tokio::test]
async fn nothing_but_digits_follows_the_limit_keywords() {
    let runner = MockRunner::default();
    set_limits(
        &runner,
        &database(DbEngine::Mariadb, HASH),
        ceilings(10_000, 100_000_000),
    )
    .await
    .unwrap();
    let sql = &runner.inputs()[0];
    let tail = sql.split("WITH ").nth(1).unwrap();
    assert!(
        tail.chars().all(|c| c.is_ascii_uppercase()
            || c.is_ascii_digit()
            || matches!(c, ' ' | '_' | ';' | '\n')),
        "{tail:?}"
    );
}

#[test]
fn further_users_are_granted_what_they_may_do_and_go_with_the_database() {
    use acpalius_core::db::services::DbUser;

    let hash = "*0123456789012345678901234567890123456789";
    let mut database = database(DbEngine::Mariadb, hash);
    let user = |name: &str, read_only, deleting| DbUser {
        id: 1,
        user: DbName::kept(name).expect("name"),
        verifier: database.verifier.clone(),
        read_only,
        deleting,
    };
    database.others = vec![user("reader", true, false), user("gone", false, true)];
    let sql = apply_sql(&database);
    assert!(sql.contains("GRANT SELECT, SHOW VIEW ON") && sql.contains("TO `reader`@`localhost`"));
    assert!(sql.contains("DROP USER IF EXISTS `gone`@`localhost`"));
    assert!(!sql.contains("TO `gone`"));
    assert!(remove_sql(&database).contains("DROP USER IF EXISTS `reader`@`localhost`"));
}
