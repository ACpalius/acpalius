use super::*;
use crate::testutil::{MockRunner, layout};

const BODY: &str = "MIIBszCCAVmgAwIBAgIUQ0lQZ2V0QW55dGhpbmdIZXJlMDEwDQYJKoZIhvcNAQEL";

fn chain() -> ChainPem {
    ChainPem::parse(&format!(
        "-----BEGIN CERTIFICATE-----\n{BODY}\n-----END CERTIFICATE-----\n"
    ))
    .unwrap()
}

fn key() -> PrivateKeyPem {
    PrivateKeyPem::parse(&format!(
        "-----BEGIN PRIVATE KEY-----\n{BODY}\n-----END PRIVATE KEY-----\n"
    ))
    .unwrap()
}

fn id() -> SiteId {
    SiteId::new(1).unwrap()
}

fn domain() -> DomainName {
    DomainName::parse("example.com").unwrap()
}

fn printed(not_before: &str, not_after: &str) -> String {
    format!(
        "notBefore={not_before}\nnotAfter={not_after}\nissuer=CN = Test CA\nsha256 Fingerprint={}\n",
        ["AB"; 32].join(":")
    )
}

/// 2026-02-01, inside the validity below.
const NOW: i64 = 1_769_904_000;

fn runner(host: &str, from_cert: &str, from_key: &str) -> MockRunner {
    MockRunner::answering(&[
        (
            "-startdate",
            &printed("Jan  1 00:00:00 2026 GMT", "Apr  1 00:00:00 2026 GMT"),
        ),
        ("-checkhost", host),
        ("-pubkey", from_cert),
        ("-pubout", from_key),
    ])
}

async fn check_with(runner: &MockRunner, dir: &Layout) -> Result<Leaf, CertError> {
    check(runner, dir, id(), &domain(), &chain(), &key(), NOW).await
}

fn problem(result: Result<Leaf, CertError>) -> Option<CertProblem> {
    match result {
        Err(CertError::Problem(problem)) => Some(problem),
        _ => None,
    }
}

#[tokio::test]
async fn a_matching_certificate_is_accepted_and_nothing_is_left_behind() {
    let (_dir, layout) = layout();
    let runner = runner(
        "Hostname example.com does match certificate",
        "KEY",
        "KEY\n",
    );
    let leaf = check_with(&runner, &layout).await.unwrap();
    assert_eq!(leaf.not_after, 1_775_001_600);
    assert!(
        !layout
            .ssl_dir
            .join(format!(".check-{}", id().file_stem()))
            .exists()
    );
    // Only argument lists went to openssl, never a shell line.
    assert!(
        runner
            .calls()
            .iter()
            .all(|call| call.starts_with("openssl "))
    );
}

#[tokio::test]
async fn a_certificate_for_another_name_is_refused() {
    let (_dir, layout) = layout();
    let runner = runner(
        "Hostname example.com does NOT match certificate",
        "KEY",
        "KEY",
    );
    assert_eq!(
        problem(check_with(&runner, &layout).await),
        Some(CertProblem::NameMismatch)
    );
}

#[tokio::test]
async fn a_key_of_another_certificate_is_refused() {
    let (_dir, layout) = layout();
    let runner = runner("Hostname example.com does match certificate", "ONE", "TWO");
    assert_eq!(
        problem(check_with(&runner, &layout).await),
        Some(CertProblem::KeyMismatch)
    );
}

#[tokio::test]
async fn an_expired_or_future_certificate_is_refused() {
    let (_dir, layout) = layout();
    let runner = runner("does match", "KEY", "KEY");
    let late = check(
        &runner,
        &layout,
        id(),
        &domain(),
        &chain(),
        &key(),
        1_800_000_000,
    )
    .await;
    assert_eq!(problem(late), Some(CertProblem::Expired));
    let early = check(
        &runner,
        &layout,
        id(),
        &domain(),
        &chain(),
        &key(),
        1_700_000_000,
    )
    .await;
    assert_eq!(problem(early), Some(CertProblem::NotYetValid));
}

#[tokio::test]
async fn text_openssl_cannot_read_is_a_format_problem() {
    let (_dir, layout) = layout();
    let broken = MockRunner::failing("x509");
    assert_eq!(
        problem(check_with(&broken, &layout).await),
        Some(CertProblem::Format)
    );
    let no_key = MockRunner::answering(&[
        (
            "-startdate",
            &printed("Jan  1 00:00:00 2026 GMT", "Apr  1 00:00:00 2026 GMT"),
        ),
        ("-checkhost", "does match"),
        ("-pubkey", "KEY"),
    ])
    .and_failing(&format!(
        "openssl pkey -in {}/.check-{}/key.pem -pubout",
        layout.ssl_dir.display(),
        id().file_stem()
    ));
    assert_eq!(
        problem(check_with(&no_key, &layout).await),
        Some(CertProblem::Format)
    );
}

#[cfg(unix)]
#[test]
fn the_files_are_private_and_come_back_as_they_were() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, layout) = layout();
    let before = snapshot(&layout, id());
    write(&layout, id(), "chain-one\n", "key-one\n").unwrap();
    let (chain_path, key_path) = layout.site_cert_files(id());
    for path in [&chain_path, &key_path] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(
        fs::metadata(chain_path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(is_current(&layout, id(), "chain-one\n", "key-one\n"));
    let one = snapshot(&layout, id());
    write(&layout, id(), "chain-two\n", "key-two\n").unwrap();
    assert!(!is_current(&layout, id(), "chain-one\n", "key-one\n"));
    restore(&layout, id(), &one).unwrap();
    assert!(is_current(&layout, id(), "chain-one\n", "key-one\n"));
    restore(&layout, id(), &before).unwrap();
    assert!(!chain_path.exists() && !key_path.exists());
}
