//! Credentials shared by the web panel and the recovery CLI: Argon2id password
//! hashes, TOTP and random bearer tokens.

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use data_encoding::HEXLOWER;
use sha2::{Digest, Sha256};
use totp_rs::{Builder, Secret, Totp};

pub const PASSWORD_LENGTH: (usize, usize) = (12, 256);
pub const TOTP_ISSUER: &str = "ACpalius";

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("password must be {} to {} characters", PASSWORD_LENGTH.0, PASSWORD_LENGTH.1)]
    PasswordLength,
    #[error("password hashing failed")]
    Hashing,
    #[error("the system random generator failed")]
    Random,
    #[error("invalid TOTP secret")]
    Totp,
}

/// Argon2id hash in PHC string format.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    let (min, max) = PASSWORD_LENGTH;
    if !(min..=max).contains(&password.chars().count()) {
        return Err(AuthError::PasswordLength);
    }
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|_| AuthError::Hashing)
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    if is_crypt_hash(hash) {
        use sha_crypt::{PasswordVerifier as _, ShaCrypt};
        return ShaCrypt::default()
            .verify_password(password.as_bytes(), hash)
            .is_ok();
    }
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

/// A SHA-256 or SHA-512 crypt string, as another panel stored a password that
/// moved here with its account. The first password change makes it Argon2id.
pub fn is_crypt_hash(hash: &str) -> bool {
    let Some(rest) = hash
        .strip_prefix("$5$")
        .or_else(|| hash.strip_prefix("$6$"))
    else {
        return false;
    };
    // The hash came from another server: it may not ask for unbounded work.
    let rounds = rest
        .strip_prefix("rounds=")
        .and_then(|rest| rest.split('$').next());
    hash.len() <= 200 && rounds.is_none_or(|n| n.parse::<u32>().is_ok_and(|n| n <= 1_000_000))
}

/// Argon2id for a password that was already in use elsewhere, so the length
/// asked of a new one is not asked of it.
pub fn hash_imported_password(password: &str) -> Result<String, AuthError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|_| AuthError::Hashing)
}

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], AuthError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| AuthError::Random)?;
    Ok(bytes)
}

/// 256 random bits, hex encoded. Used for sessions, CSRF and API keys.
pub fn random_token() -> Result<String, AuthError> {
    Ok(HEXLOWER.encode(&random_bytes::<32>()?))
}

/// A SHA-512 crypt string for a web server password file, which OpenResty
/// checks through the system's `crypt()`.
pub fn crypt_password(password: &str) -> Result<String, AuthError> {
    use sha_crypt::{PasswordHasher as _, ShaCrypt};

    // Twelve bytes encode to 16 characters. `crypt()` cuts a longer salt off,
    // and the password would then never match.
    let salt = random_bytes::<12>()?;
    ShaCrypt::default()
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| AuthError::Hashing)
}

/// What the database stores instead of a token. Tokens carry 256 bits of
/// entropy, so a fast digest is enough.
pub fn token_digest(token: &str) -> String {
    HEXLOWER.encode(&Sha256::digest(token.as_bytes()))
}

/// Ten one-use codes of 64 bits each, as `xxxx-xxxx-xxxx-xxxx`.
pub fn new_recovery_codes() -> Result<Vec<String>, AuthError> {
    (0..10)
        .map(|_| {
            let text = HEXLOWER.encode(&random_bytes::<8>()?);
            let groups: Vec<&str> = [0, 4, 8, 12].iter().map(|at| &text[*at..*at + 4]).collect();
            Ok(groups.join("-"))
        })
        .collect()
}

/// What is stored for a recovery code, however it is typed. `None` when the
/// input is not shaped like one.
pub fn recovery_digest(input: &str) -> Option<String> {
    let code: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let shaped = code.len() == 16 && code.bytes().all(|b| b.is_ascii_hexdigit());
    shaped.then(|| token_digest(&code))
}

/// A new TOTP secret in base32, as authenticator apps expect it.
pub fn new_totp_secret() -> Result<String, AuthError> {
    Ok(Secret::from(random_bytes::<20>()?).to_base32())
}

fn totp(secret: &str, account: &str) -> Result<Totp, AuthError> {
    let secret = Secret::try_from_base32(secret).map_err(|_| AuthError::Totp)?;
    // Defaults: SHA-1, 6 digits, 30 second steps, one step of skew.
    Builder::new()
        .with_secret(secret)
        .with_issuer(Some(TOTP_ISSUER))
        .with_account_name(account)
        .build()
        .map_err(|_| AuthError::Totp)
}

pub fn totp_url(secret: &str, account: &str) -> Result<String, AuthError> {
    totp(secret, account)?.to_url().map_err(|_| AuthError::Totp)
}

pub fn totp_code(secret: &str, unix_time: u64) -> Result<String, AuthError> {
    Ok(totp(secret, "")?.generate(unix_time).to_string())
}

/// Returns the matched time step so the caller can refuse to accept it twice.
pub fn verify_totp(secret: &str, code: &str, unix_time: u64) -> Option<u64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    totp(secret, "").ok()?.check(&code, unix_time)
}

#[cfg(test)]
mod tests;
