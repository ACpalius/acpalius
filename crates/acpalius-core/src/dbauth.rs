//! Database passwords. Only the verifier each server understands is stored,
//! so users can be recreated from `state.db` without knowing any password.

use data_encoding::{BASE64, HEXUPPER};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::auth::{AuthError, random_bytes, random_token};
use crate::models::DbEngine;
use crate::validation::ValidationError;

const SCRAM_PREFIX: &str = "SCRAM-SHA-256$";
const SCRAM_ITERATIONS: u32 = 4096;
const PASSWORD_LENGTH: usize = 32;

/// A checked verifier. It is safe between single quotes in SQL: nothing but
/// its own alphabet can get in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbVerifier {
    engine: DbEngine,
    text: String,
}

fn is_base64(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

fn is_scram(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(SCRAM_PREFIX) else {
        return false;
    };
    let Some(((iterations, salt), (stored, server))) = rest
        .split_once('$')
        .and_then(|(head, keys)| Some((head.split_once(':')?, keys.split_once(':')?)))
    else {
        return false;
    };
    !iterations.is_empty()
        && iterations.bytes().all(|b| b.is_ascii_digit())
        && [salt, stored, server].into_iter().all(is_base64)
}

impl DbVerifier {
    pub fn parse(engine: DbEngine, text: &str) -> Result<Self, ValidationError> {
        let valid = match engine {
            DbEngine::Mariadb => text.strip_prefix('*').is_some_and(|hex| {
                hex.len() == 40 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F'))
            }),
            DbEngine::Postgresql => is_scram(text),
        };
        if !valid {
            return Err(ValidationError::Unsupported("password verifier"));
        }
        Ok(Self {
            engine,
            text: text.to_owned(),
        })
    }

    pub fn engine(&self) -> DbEngine {
        self.engine
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

/// A password to show once, and what to store instead of it.
pub struct Credential {
    pub password: String,
    pub verifier: DbVerifier,
}

/// What MariaDB's `PASSWORD()` returns, for `mysql_native_password`.
fn mariadb_verifier(password: &str) -> String {
    let once = Sha1::digest(password.as_bytes());
    format!("*{}", HEXUPPER.encode(&Sha1::digest(once)))
}

fn hmac(key: &[u8], data: &[u8]) -> Result<[u8; 32], AuthError> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).map_err(|_| AuthError::Hashing)?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().into())
}

/// RFC 5802 keys in PostgreSQL's storage format.
fn scram_verifier(password: &str, salt: &[u8], iterations: u32) -> Result<String, AuthError> {
    // PBKDF2 with a single 32 byte block.
    let mut block = salt.to_vec();
    block.extend_from_slice(&1u32.to_be_bytes());
    let mut step = hmac(password.as_bytes(), &block)?;
    let mut salted = step;
    for _ in 1..iterations {
        step = hmac(password.as_bytes(), &step)?;
        for (total, byte) in salted.iter_mut().zip(step) {
            *total ^= byte;
        }
    }
    let stored = Sha256::digest(hmac(&salted, b"Client Key")?);
    let server = hmac(&salted, b"Server Key")?;
    Ok(format!(
        "{SCRAM_PREFIX}{iterations}:{}${}:{}",
        BASE64.encode(salt),
        BASE64.encode(&stored),
        BASE64.encode(&server)
    ))
}

/// Length of a password somebody typed in. There is no strength rule: the page
/// only shows how strong it is, and the person decides.
pub const CHOSEN_LENGTH: std::ops::RangeInclusive<usize> = 1..=128;

/// A random password, or the one the person chose. `None` when a chosen one
/// is too short, too long or has control characters in it.
pub fn credential_for(
    engine: DbEngine,
    chosen: Option<&str>,
) -> Result<Option<Credential>, AuthError> {
    let Some(chosen) = chosen.filter(|text| !text.is_empty()) else {
        return new_credential(engine).map(Some);
    };
    if !CHOSEN_LENGTH.contains(&chosen.chars().count()) || chosen.chars().any(char::is_control) {
        return Ok(None);
    }
    credential_of(engine, chosen.to_owned()).map(Some)
}

pub fn new_credential(engine: DbEngine) -> Result<Credential, AuthError> {
    let mut password = random_token()?;
    password.truncate(PASSWORD_LENGTH);
    credential_of(engine, password)
}

fn credential_of(engine: DbEngine, password: String) -> Result<Credential, AuthError> {
    let text = match engine {
        DbEngine::Mariadb => mariadb_verifier(&password),
        DbEngine::Postgresql => {
            scram_verifier(&password, &random_bytes::<16>()?, SCRAM_ITERATIONS)?
        }
    };
    Ok(Credential {
        password,
        verifier: DbVerifier { engine, text },
    })
}

#[cfg(test)]
mod tests;
