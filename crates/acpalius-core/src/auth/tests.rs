use super::*;

/// RFC 6238 test secret, "12345678901234567890" in base32.
const RFC_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

#[test]
fn passwords_are_argon2id_hashed_with_a_random_salt() {
    let first = hash_password("correct horse battery").unwrap();
    let second = hash_password("correct horse battery").unwrap();
    assert!(first.starts_with("$argon2id$"), "{first}");
    assert_ne!(first, second);
    assert!(verify_password("correct horse battery", &first));
    assert!(!verify_password("correct horse battery!", &first));
    assert!(!verify_password("correct horse battery", "not a hash"));
}

#[test]
fn password_length_is_enforced() {
    assert!(matches!(
        hash_password("short"),
        Err(AuthError::PasswordLength)
    ));
    assert!(matches!(
        hash_password(&"a".repeat(257)),
        Err(AuthError::PasswordLength)
    ));
}

#[test]
fn tokens_are_random_and_stored_only_as_digests() {
    let token = random_token().unwrap();
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(token, random_token().unwrap());
    assert_eq!(
        token_digest("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn totp_matches_rfc_6238_and_reports_the_step() {
    assert_eq!(totp_code(RFC_SECRET, 59).unwrap(), "287082");
    assert_eq!(verify_totp(RFC_SECRET, "287082", 59), Some(1));
    assert_eq!(verify_totp(RFC_SECRET, "287 082", 59), Some(1));
    // One step of clock drift in either direction, not more.
    assert_eq!(verify_totp(RFC_SECRET, "287082", 89), Some(1));
    assert_eq!(verify_totp(RFC_SECRET, "287082", 29), Some(1));
    assert_eq!(verify_totp(RFC_SECRET, "287082", 120), None);
    assert_eq!(verify_totp(RFC_SECRET, "000000", 59), None);
    assert_eq!(verify_totp(RFC_SECRET, "", 59), None);
    assert_eq!(verify_totp("!!", "287082", 59), None);
}

#[test]
fn new_secrets_round_trip_into_an_otpauth_url() {
    let secret = new_totp_secret().unwrap();
    assert_eq!(secret.len(), 32);
    assert_ne!(secret, new_totp_secret().unwrap());
    let url = totp_url(&secret, "ali").unwrap();
    assert!(url.starts_with("otpauth://totp/ACpalius:ali?"), "{url}");
    assert!(url.contains(&format!("secret={secret}")));
    let code = totp_code(&secret, 1_000_000).unwrap();
    assert!(verify_totp(&secret, &code, 1_000_000).is_some());
}

#[test]
fn a_web_password_hash_is_one_the_system_can_check() {
    let hash = crypt_password("open sesame 42").unwrap();
    let fields: Vec<&str> = hash.split('$').collect();
    // "", "6", "rounds=…", salt, digest.
    assert_eq!(fields[1], "6", "{hash}");
    // `crypt()` reads at most 16 characters of salt.
    assert_eq!(fields[fields.len() - 2].len(), 16, "{hash}");
    assert_eq!(fields[fields.len() - 1].len(), 86, "{hash}");
    assert_ne!(hash, crypt_password("open sesame 42").unwrap());
}

#[test]
fn a_password_moved_as_a_crypt_hash_still_signs_in() {
    // As `openssl passwd -5 -salt saltstring 'Hello world!'` prints it.
    let hash = "$5$saltstring$5B8vYYiY.CVt1RlTTf8KbXBH3hsxY/GNooZaBBGWEc5";
    assert!(verify_password("Hello world!", hash));
    assert!(!verify_password("Hello world", hash));
    assert!(!super::is_crypt_hash("$1$salt$x"));
}
