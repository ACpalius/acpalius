use super::*;

const BODY: &str = "MIIBszCCAVmgAwIBAgIUQ0lQZ2V0QW55dGhpbmdIZXJlMDEwDQYJKoZIhvcNAQEL";

fn cert() -> String {
    format!("-----BEGIN CERTIFICATE-----\n{BODY}\n-----END CERTIFICATE-----\n")
}

fn key(label: &str) -> String {
    format!("-----BEGIN {label}-----\n{BODY}\n-----END {label}-----\n")
}

#[test]
fn a_chain_is_read_and_written_out_again_clean() {
    let messy = format!("Bag Attributes\n  junk\n\n{}\r\n  {}  \n", cert(), cert());
    let chain = ChainPem::parse(&messy).unwrap();
    assert_eq!(chain.as_str(), cert() + &cert());
    assert!(!chain.as_str().contains("junk"));
}

#[test]
fn a_chain_refuses_anything_but_certificates() {
    for text in [
        String::new(),
        "just words".to_owned(),
        key("PRIVATE KEY"),
        cert() + &key("PRIVATE KEY"),
        "-----BEGIN CERTIFICATE-----\nAAAA\n".to_owned(),
        "-----BEGIN CERTIFICATE-----\nAAAA\n-----END PRIVATE KEY-----\n".to_owned(),
        "-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----\n".to_owned(),
        "-----BEGIN CERTIFICATE-----\nAA AA;rm -rf /\n-----END CERTIFICATE-----\n".to_owned(),
        "-----BEGIN CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"
            .to_owned(),
        cert().repeat(7),
        "A".repeat(MAX_PEM_BYTES + 1),
    ] {
        assert_eq!(ChainPem::parse(&text), Err(CertProblem::Format), "{text}");
    }
}

#[test]
fn a_key_is_one_block_of_a_known_kind() {
    for label in KEY_LABELS {
        assert!(PrivateKeyPem::parse(&key(label)).is_ok(), "{label}");
    }
    assert_eq!(PrivateKeyPem::parse(&cert()), Err(CertProblem::Format));
    assert_eq!(
        PrivateKeyPem::parse(&(key("PRIVATE KEY") + &key("PRIVATE KEY"))),
        Err(CertProblem::Format)
    );
}

#[test]
fn a_key_with_a_passphrase_is_named_as_such() {
    assert_eq!(
        PrivateKeyPem::parse(&key("ENCRYPTED PRIVATE KEY")),
        Err(CertProblem::Encrypted)
    );
    let old = format!(
        "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,AB\n\n{BODY}\n-----END RSA PRIVATE KEY-----\n"
    );
    assert_eq!(PrivateKeyPem::parse(&old), Err(CertProblem::Encrypted));
}

#[test]
fn a_key_never_prints() {
    let parsed = PrivateKeyPem::parse(&key("PRIVATE KEY")).unwrap();
    assert!(!format!("{parsed:?}").contains(BODY));
}

#[test]
fn problems_round_trip_through_their_codes() {
    for problem in CertProblem::ALL {
        assert_eq!(CertProblem::from_code(problem.code()), Some(problem));
    }
    assert_eq!(CertProblem::from_code("anything else"), None);
}

#[test]
fn openssl_dates_become_epoch_seconds() {
    assert_eq!(parse_openssl_date("Jan  1 00:00:00 1970 GMT"), Some(0));
    assert_eq!(
        parse_openssl_date("Jan  1 00:00:00 2026 GMT"),
        Some(1_767_225_600)
    );
    assert_eq!(
        parse_openssl_date("Feb 29 12:30:15 2028 GMT"),
        Some(1_835_440_215)
    );
    for bad in [
        "",
        "Foo  1 00:00:00 2026 GMT",
        "Jan 1 00:00:00 2026",
        "Jan 40 00:00:00 2026 GMT",
        "Jan 1 25:00:00 2026 GMT",
    ] {
        assert_eq!(parse_openssl_date(bad), None, "{bad}");
    }
}

#[test]
fn the_leaf_is_read_from_openssl_output() {
    let printed = format!(
        "notBefore=Jan  1 00:00:00 2026 GMT\nnotAfter=Apr  1 00:00:00 2026 GMT\nissuer=C = US, O = Example, CN = Example CA\nsha256 Fingerprint={}\n",
        ["AB"; 32].join(":")
    );
    let leaf = parse_leaf(&printed).unwrap();
    assert_eq!(leaf.not_before, 1_767_225_600);
    assert_eq!(leaf.not_after, 1_775_001_600);
    assert!(leaf.issuer.contains("Example CA"));
    assert_eq!(leaf.fingerprint.len(), 95);
    assert_eq!(parse_leaf("nothing useful"), None);
}

#[test]
fn dates_are_shown_as_year_month_day() {
    assert_eq!(format_date(0), "1970-01-01");
    assert_eq!(format_date(1_775_001_600), "2026-04-01");
    assert_eq!(format_date(1_835_440_215), "2028-02-29");
    for text in ["Jan  1 00:00:00 2026 GMT", "Dec 31 23:59:59 2099 GMT"] {
        let seconds = parse_openssl_date(text).unwrap();
        assert_eq!(parse_openssl_date(text), Some(seconds));
    }
    assert_eq!(
        format_date(parse_openssl_date("Dec 31 23:59:59 2099 GMT").unwrap()),
        "2099-12-31"
    );
}
