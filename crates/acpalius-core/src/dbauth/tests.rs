use data_encoding::BASE64;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use super::*;

#[test]
fn mariadb_verifier_matches_the_server_function() {
    // SELECT PASSWORD('password') on any MariaDB server.
    assert_eq!(
        mariadb_verifier("password"),
        "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E19"
    );
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// The exchange of RFC 7677 must verify against the keys we derive.
#[test]
fn scram_verifier_passes_the_rfc_7677_exchange() {
    let salt = BASE64.decode(b"W22ZaJ0SNY7soEsUEjb6gQ==").unwrap();
    let verifier = scram_verifier("pencil", &salt, 4096).unwrap();
    let rest = verifier.strip_prefix("SCRAM-SHA-256$4096:").unwrap();
    let (salt_text, keys) = rest.split_once('$').unwrap();
    assert_eq!(salt_text, "W22ZaJ0SNY7soEsUEjb6gQ==");
    let (stored, server) = keys.split_once(':').unwrap();
    let stored = BASE64.decode(stored.as_bytes()).unwrap();
    let server = BASE64.decode(server.as_bytes()).unwrap();

    let message = "n=user,r=rOprNGfwEbeRWgbNEkqO,\
        r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,\
        s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096,\
        c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0";
    assert_eq!(
        BASE64.encode(&hmac(&server, message.as_bytes())),
        "6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4="
    );
    let proof = BASE64
        .decode(b"dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ=")
        .unwrap();
    let client_key: Vec<u8> = proof
        .iter()
        .zip(hmac(&stored, message.as_bytes()))
        .map(|(a, b)| a ^ b)
        .collect();
    assert_eq!(Sha256::digest(&client_key).to_vec(), stored);
}

#[test]
fn new_credentials_are_long_random_and_match_their_engine() {
    for engine in DbEngine::ALL {
        let first = new_credential(*engine).unwrap();
        let second = new_credential(*engine).unwrap();
        assert_eq!(first.password.len(), 32);
        assert!(first.password.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert_ne!(first.password, second.password);
        assert_eq!(
            DbVerifier::parse(*engine, first.verifier.as_str()).unwrap(),
            first.verifier
        );
    }
}

/// The verifier ends up inside SQL run as the database superuser.
#[test]
fn verifiers_that_could_break_out_of_a_quoted_string_are_refused() {
    let good_maria = "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E19";
    let good_scram = scram_verifier("x", b"0123456789abcdef", 4096).unwrap();
    assert!(DbVerifier::parse(DbEngine::Mariadb, good_maria).is_ok());
    assert!(DbVerifier::parse(DbEngine::Postgresql, &good_scram).is_ok());

    for bad in [
        "",
        "*2470",
        "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E1'",
        "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E19'; DROP DATABASE mysql; --",
        good_scram.as_str(),
    ] {
        assert!(DbVerifier::parse(DbEngine::Mariadb, bad).is_err(), "{bad}");
    }
    let broken = [
        "plain password".to_owned(),
        format!("{good_scram}'; DROP ROLE postgres; --"),
        "SCRAM-SHA-256$4096:a'b$cd:ef".to_owned(),
        "SCRAM-SHA-256$x:ab$cd:ef".to_owned(),
        good_maria.to_owned(),
    ];
    for bad in &broken {
        assert!(
            DbVerifier::parse(DbEngine::Postgresql, bad).is_err(),
            "{bad}"
        );
    }
}
