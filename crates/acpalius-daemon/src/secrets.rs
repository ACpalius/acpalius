//! Tokens kept in `state.db`, encrypted with a key only root can read, so the
//! web process and a copy of the database learn nothing from them.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use data_encoding::BASE64;

const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 12;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("the secret key cannot be used: {0}")]
    Key(#[from] io::Error),
    #[error("no random numbers available")]
    Random,
    #[error("a stored secret cannot be decrypted")]
    Sealed,
}

fn random<const N: usize>() -> Result<[u8; N], SecretError> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| SecretError::Random)?;
    Ok(bytes)
}

/// The key at `path`, made on first use.
fn cipher(path: &Path) -> Result<ChaCha20Poly1305, SecretError> {
    let stored = match fs::read(path) {
        Ok(stored) => stored,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let key = random::<KEY_BYTES>()?;
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(path)?;
            file.write_all(&key)?;
            file.sync_all()?;
            key.to_vec()
        }
        Err(error) => return Err(error.into()),
    };
    let key: [u8; KEY_BYTES] = stored.try_into().map_err(|_| SecretError::Sealed)?;
    Ok(ChaCha20Poly1305::new(&Key::from(key)))
}

/// The key itself, for what is worked out from it and never stored. The key is
/// made first if there is none.
pub fn key_material(key: &Path) -> Result<Vec<u8>, SecretError> {
    cipher(key)?;
    Ok(fs::read(key)?)
}

/// Base64 of a fresh nonce and the sealed text.
pub fn seal(key: &Path, text: &str) -> Result<String, SecretError> {
    let nonce = random::<NONCE_BYTES>()?;
    let sealed = cipher(key)?
        .encrypt(&Nonce::from(nonce), text.as_bytes())
        .map_err(|_| SecretError::Sealed)?;
    Ok(BASE64.encode(&[nonce.as_slice(), &sealed].concat()))
}

pub fn open(key: &Path, stored: &str) -> Result<String, SecretError> {
    let bytes = BASE64
        .decode(stored.as_bytes())
        .map_err(|_| SecretError::Sealed)?;
    let (nonce, sealed) = bytes
        .split_at_checked(NONCE_BYTES)
        .ok_or(SecretError::Sealed)?;
    let nonce: [u8; NONCE_BYTES] = nonce.try_into().map_err(|_| SecretError::Sealed)?;
    let text = cipher(key)?
        .decrypt(&Nonce::from(nonce), sealed)
        .map_err(|_| SecretError::Sealed)?;
    String::from_utf8(text).map_err(|_| SecretError::Sealed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_sealed_opens_only_with_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("secret.key");
        let sealed = seal(&key, "token-123456").unwrap();
        assert!(!sealed.contains("token"));
        assert_ne!(sealed, seal(&key, "token-123456").unwrap());
        assert_eq!(open(&key, &sealed).unwrap(), "token-123456");
        assert!(open(&dir.path().join("other.key"), &sealed).is_err());
        assert!(open(&key, "AAAA").is_err());
    }
}
