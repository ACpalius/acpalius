use super::*;

fn this_binary() -> String {
    std::env::current_exe().unwrap().display().to_string()
}

#[tokio::test]
async fn reports_exit_status() {
    let runner = SystemRunner::default();
    let ok = runner.run(&this_binary(), &["--list"]).await.unwrap();
    assert!(ok.success);
    let bad = runner
        .run(&this_binary(), &["--no-such-flag"])
        .await
        .unwrap();
    assert!(!bad.success);
    assert!(!bad.stderr.is_empty());
}

#[tokio::test]
async fn a_missing_program_is_an_error() {
    let runner = SystemRunner::default();
    let error = runner.run("acpalius-no-such-program", &[]).await;
    assert_eq!(error.unwrap_err().kind(), io::ErrorKind::NotFound);
}
