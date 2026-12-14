//! The account commands, run as the real binary against a temporary database.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use acpalius_core::auth;
use acpalius_core::db::{self, accounts};

const PASSWORD: &str = "correct horse battery";

fn run(database: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_acpalius-cli"))
        .arg("--db")
        .arg(database)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that fails early may close the pipe first.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

async fn user(database: &Path, name: &str) -> Option<accounts::User> {
    let pool = db::connect(database).await.unwrap();
    accounts::find_user(&pool, name).await.unwrap()
}

fn create(database: &Path, password: &str) -> Output {
    run(
        database,
        &["create-admin", "admin", "--password-stdin"],
        &format!("{password}\n"),
    )
}

#[tokio::test]
async fn create_admin_stores_a_hash_and_leaves_two_factor_off() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");

    let output = create(&database, PASSWORD);
    assert!(output.status.success(), "{}", text(&output.stderr));

    let user = user(&database, "admin").await.unwrap();
    assert!(auth::verify_password(PASSWORD, &user.password_hash));
    assert_eq!(user.totp_secret, None);
    let printed = text(&output.stdout);
    assert!(printed.contains("Two-factor login is off"), "{printed}");
    assert!(!printed.contains("otpauth://") && !printed.contains(PASSWORD));
}

#[tokio::test]
async fn weak_passwords_bad_names_and_duplicates_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");

    let weak = create(&database, "short");
    assert!(!weak.status.success());
    assert!(text(&weak.stderr).contains("password must be"));
    let bad = run(
        &database,
        &["create-admin", "Admin!", "--password-stdin"],
        "x\n",
    );
    assert!(!bad.status.success());
    assert!(user(&database, "admin").await.is_none());

    assert!(create(&database, PASSWORD).status.success());
    let again = create(&database, PASSWORD);
    assert!(!again.status.success());
    assert!(text(&again.stderr).contains("already exists"));
}

#[tokio::test]
async fn a_password_cannot_be_passed_on_the_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");
    let output = run(&database, &["create-admin", "admin", PASSWORD], "");
    assert!(!output.status.success());
    assert!(user(&database, "admin").await.is_none());
}

#[tokio::test]
async fn reset_2fa_turns_two_factor_off_and_ends_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");
    assert!(create(&database, PASSWORD).status.success());
    let before = user(&database, "admin").await.unwrap();
    let pool = db::connect(&database).await.unwrap();
    accounts::set_pending_totp(&pool, before.id, "SECRET")
        .await
        .unwrap();
    accounts::enable_totp(&pool, before.id, 1, "none")
        .await
        .unwrap();
    accounts::create_session(&pool, before.id, "digest", "csrf", 0, i64::MAX)
        .await
        .unwrap();

    let output = run(&database, &["reset-2fa", "admin"], "");
    assert!(output.status.success(), "{}", text(&output.stderr));

    let after = user(&database, "admin").await.unwrap();
    assert_eq!(after.totp_secret, None);
    assert_eq!(after.password_hash, before.password_hash);
    assert!(
        accounts::find_session(&pool, "digest", 1)
            .await
            .unwrap()
            .is_none()
    );

    let unknown = run(&database, &["reset-2fa", "nobody"], "");
    assert!(!unknown.status.success());
    assert!(text(&unknown.stderr).contains("no such user"));
}

#[tokio::test]
async fn reset_2fa_does_not_create_a_database() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("state.db");
    assert!(!run(&database, &["reset-2fa", "admin"], "").status.success());
    assert!(!database.exists());
}
