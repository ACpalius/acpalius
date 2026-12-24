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

#[test]
fn a_sites_php_runs_inside_its_cage_and_nothing_else_does() {
    let wp = ["-u", "site_1", "--", "/usr/bin/php8.3", "wp"];
    let (user, php) = site_php("runuser", &wp).unwrap();
    let args = caged(user, "acpalius-cage-1.slice", 60, php);
    assert!(args.contains(&"--slice=acpalius-cage-1.slice".to_owned()));
    assert!(args.contains(&"BindPaths=/home/site_1".to_owned()));
    assert!(args.ends_with(&["--", "/usr/bin/php8.3", "wp"].map(str::to_owned)));
    assert!(site_php("runuser", &["-u", "site_1", "--", "rm", "x"]).is_none());
    assert!(site_php("systemctl", &wp).is_none());
}

#[test]
fn what_runs_as_a_site_user_can_be_killed_for_memory() {
    let built = command("runuser");
    assert_eq!(built.as_std().get_program(), "choom");
    let args: Vec<_> = built.as_std().get_args().collect();
    assert_eq!(args, ["-n", "0", "--", "runuser"]);
    assert_eq!(command("systemctl").as_std().get_program(), "systemctl");
}
