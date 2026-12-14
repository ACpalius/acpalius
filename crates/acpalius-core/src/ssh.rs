//! OpenSSH public keys. The daemon writes these into `authorized_keys` files,
//! so only one plain `type base64` line is ever accepted: no options, no
//! second line, and the key blob must really be of the declared type.

use data_encoding::{BASE64, BASE64_NOPAD};
use sha2::{Digest, Sha256};

use crate::validation::ValidationError;

const MAX_LINE: usize = 8 * 1024;
const RSA_MODULUS_BYTES: std::ops::RangeInclusive<usize> = 256..=1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshPublicKey {
    line: String,
    fingerprint: String,
}

impl SshPublicKey {
    /// Parses a `.pub` line. The trailing comment is dropped.
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let input = input.trim();
        if input.len() > MAX_LINE || input.chars().any(char::is_control) {
            return Err(ValidationError::SshKey("expected a single key line"));
        }
        let mut words = input.split_ascii_whitespace();
        let (Some(kind), Some(body)) = (words.next(), words.next()) else {
            return Err(ValidationError::SshKey("expected 'type base64'"));
        };
        let blob = BASE64
            .decode(body.as_bytes())
            .map_err(|_| ValidationError::SshKey("key data is not base64"))?;
        check_blob(kind, &blob).ok_or(ValidationError::SshKey(
            "unsupported, weak or malformed key",
        ))?;
        Ok(Self {
            line: format!("{kind} {body}"),
            fingerprint: format!("SHA256:{}", BASE64_NOPAD.encode(&Sha256::digest(&blob))),
        })
    }

    /// The normalized `type base64` line.
    pub fn as_str(&self) -> &str {
        &self.line
    }

    /// `SHA256:…`, spelled as `ssh-keygen -l` prints it.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

/// Takes one length-prefixed string off the front of an SSH wire blob.
fn take<'a>(blob: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, rest) = blob.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
    let (field, rest) = rest.split_at_checked(length)?;
    *blob = rest;
    Some(field)
}

/// `Some` only if `blob` is exactly one well formed key of type `kind`.
fn check_blob(kind: &str, mut blob: &[u8]) -> Option<()> {
    let blob = &mut blob;
    if take(blob)? != kind.as_bytes() {
        return None;
    }
    match kind {
        "ssh-ed25519" => (take(blob)?.len() == 32).then_some(())?,
        "ssh-rsa" => {
            let exponent = take(blob)?;
            let modulus = take(blob)?;
            let leading_zeros = modulus.iter().take_while(|byte| **byte == 0).count();
            let size = modulus.len() - leading_zeros;
            (!exponent.is_empty() && RSA_MODULUS_BYTES.contains(&size)).then_some(())?;
        }
        "ecdsa-sha2-nistp256" => ecdsa(blob, b"nistp256")?,
        "ecdsa-sha2-nistp384" => ecdsa(blob, b"nistp384")?,
        "ecdsa-sha2-nistp521" => ecdsa(blob, b"nistp521")?,
        "sk-ssh-ed25519@openssh.com" => {
            (take(blob)?.len() == 32).then_some(())?;
            take(blob)?;
        }
        "sk-ecdsa-sha2-nistp256@openssh.com" => {
            ecdsa(blob, b"nistp256")?;
            take(blob)?;
        }
        _ => return None,
    }
    blob.is_empty().then_some(())
}

fn ecdsa(blob: &mut &[u8], curve: &[u8]) -> Option<()> {
    (take(blob)? == curve && !take(blob)?.is_empty()).then_some(())
}

#[cfg(test)]
mod tests;
