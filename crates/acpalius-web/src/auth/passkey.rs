//! WebAuthn without a library: the browser hands over the public key
//! (`getPublicKey`), so no CBOR is read, and no attestation is asked for.
//! The user must be verified by the device (PIN or biometrics), which makes a
//! passkey both factors at once.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use acpalius_core::auth::{AuthError, random_token};
use axum::http::{HeaderMap, header};
use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use ring::{digest, signature};
use serde::Deserialize;

const CHALLENGE_LIFE: Duration = Duration::from_secs(5 * 60);
/// The login page is public: what it may make us remember is bounded.
const CHALLENGES_KEPT: usize = 1000;
/// Flags of the authenticator data: somebody was there, and was verified.
const PRESENT_AND_VERIFIED: u8 = 0b0000_0101;

/// And what one address may make us remember, so that it cannot push out the
/// challenges of everybody else.
const CHALLENGES_PER_OWNER: usize = 20;

/// The challenges handed out and not yet answered: when, and for whom.
#[derive(Default)]
pub(crate) struct Challenges(Mutex<HashMap<String, (Instant, String)>>);

impl Challenges {
    pub fn issue(&self, owner: &str) -> Result<String, AuthError> {
        let challenge = random_token()?;
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, (made, _)| made.elapsed() < CHALLENGE_LIFE);
        let own = open.values().filter(|(_, by)| by == owner).count();
        let full = own >= CHALLENGES_PER_OWNER;
        if (full || open.len() >= CHALLENGES_KEPT)
            && let Some(oldest) = open
                .iter()
                .filter(|(_, (_, by))| !full || by == owner)
                .min_by_key(|(_, (made, _))| *made)
                .map(|(challenge, _)| challenge.clone())
        {
            open.remove(&oldest);
        }
        open.insert(challenge.clone(), (Instant::now(), owner.to_owned()));
        Ok(challenge)
    }

    /// Each one is good for one answer.
    fn take(&self, challenge: &str) -> bool {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.remove(challenge)
            .is_some_and(|(made, _)| made.elapsed() < CHALLENGE_LIFE)
    }
}

/// The name the browser knows the panel by.
pub(crate) struct Relying {
    id: String,
    origin: String,
}

impl Relying {
    /// The middleware has already refused names that are not the panel's.
    pub fn of(headers: &HeaderMap) -> Option<Self> {
        let host = headers.get(header::HOST)?.to_str().ok()?;
        let id = host.rsplit_once(':').map_or(host, |(name, _)| name);
        // Browsers allow plain HTTP for this machine alone.
        let scheme = if id == "localhost" { "http" } else { "https" };
        Some(Self {
            id: id.to_owned(),
            origin: format!("{scheme}://{host}"),
        })
    }
}

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
}

/// Whether the browser answered our challenge, for this panel, with a verified
/// user. `kind` is what was asked for.
fn answered(
    relying: &Relying,
    challenges: &Challenges,
    kind: &str,
    client_data: &[u8],
    auth_data: &[u8],
) -> bool {
    let Ok(client) = serde_json::from_slice::<ClientData>(client_data) else {
        return false;
    };
    let Ok(challenge) = BASE64URL_NOPAD.decode(client.challenge.as_bytes()) else {
        return false;
    };
    let relying_hash = digest::digest(&digest::SHA256, relying.id.as_bytes());
    client.kind == kind
        && client.origin == relying.origin
        && auth_data.get(..32) == Some(relying_hash.as_ref())
        && auth_data
            .get(32)
            .is_some_and(|flags| flags & PRESENT_AND_VERIFIED == PRESENT_AND_VERIFIED)
        && challenges.take(&HEXLOWER.encode(&challenge))
}

/// The two kinds of key that are asked for, as their `SubjectPublicKeyInfo`
/// carries them.
fn key_of(spki: &[u8]) -> Option<(&'static dyn signature::VerificationAlgorithm, &[u8])> {
    const P256: &[u8] = &[
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    const RSA_ID: &[u8] = &[
        0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00,
    ];
    if spki.len() == 91 && spki.starts_with(P256) {
        return Some((&signature::ECDSA_P256_SHA256_ASN1, &spki[P256.len()..]));
    }
    if spki.get(4..19) == Some(RSA_ID) {
        return Some((&signature::RSA_PKCS1_2048_8192_SHA256, spki.get(24..)?));
    }
    None
}

/// Whether a new credential may be kept.
pub(crate) fn registration_ok(
    relying: &Relying,
    challenges: &Challenges,
    client_data: &[u8],
    auth_data: &[u8],
    public_key: &[u8],
) -> bool {
    key_of(public_key).is_some()
        && answered(
            relying,
            challenges,
            "webauthn.create",
            client_data,
            auth_data,
        )
}

/// Whether the owner of `public_key` signed our challenge.
pub(crate) fn assertion_ok(
    relying: &Relying,
    challenges: &Challenges,
    client_data: &[u8],
    auth_data: &[u8],
    signed: &[u8],
    public_key: &[u8],
) -> bool {
    let Some((algorithm, key)) = key_of(public_key) else {
        return false;
    };
    let mut message = auth_data.to_vec();
    message.extend_from_slice(digest::digest(&digest::SHA256, client_data).as_ref());
    signature::UnparsedPublicKey::new(algorithm, key)
        .verify(&message, signed)
        .is_ok()
        && answered(relying, challenges, "webauthn.get", client_data, auth_data)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

    use super::*;

    /// What an authenticator and a browser send for `challenge`.
    fn answer(challenge: &str, origin: &str, flags: u8) -> (Vec<u8>, Vec<u8>) {
        let raw = HEXLOWER.decode(challenge.as_bytes()).unwrap();
        let client = format!(
            r#"{{"type":"webauthn.get","challenge":"{}","origin":"{origin}"}}"#,
            BASE64URL_NOPAD.encode(&raw)
        );
        let mut auth = digest::digest(&digest::SHA256, b"panel.example.com")
            .as_ref()
            .to_vec();
        auth.extend([flags, 0, 0, 0, 1]);
        (client.into_bytes(), auth)
    }

    #[test]
    fn only_a_fresh_signed_and_verified_answer_from_this_panel_passes() {
        let random = SystemRandom::new();
        let algorithm = &ECDSA_P256_SHA256_ASN1_SIGNING;
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(algorithm, &random).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(algorithm, pkcs8.as_ref(), &random).unwrap();
        let mut spki = vec![
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        spki.extend_from_slice(pair.public_key().as_ref());

        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "panel.example.com".parse().unwrap());
        let relying = Relying::of(&headers).unwrap();
        let challenges = Challenges::default();
        let sign = |client: &[u8], auth: &[u8]| {
            let mut message = auth.to_vec();
            message.extend_from_slice(digest::digest(&digest::SHA256, client).as_ref());
            pair.sign(&random, &message).unwrap().as_ref().to_vec()
        };
        let check = |client: &[u8], auth: &[u8], signed: &[u8]| {
            assertion_ok(&relying, &challenges, client, auth, signed, &spki)
        };

        let origin = "https://panel.example.com";
        let (client, auth) = answer(&challenges.issue("t").unwrap(), origin, 0x05);
        let signed = sign(&client, &auth);
        assert!(check(&client, &auth, &signed));
        // The same answer again: its challenge is spent.
        assert!(!check(&client, &auth, &signed));

        // A page that only looks like the panel.
        let (client, auth) = answer(
            &challenges.issue("t").unwrap(),
            "https://evil.example",
            0x05,
        );
        assert!(!check(&client, &auth, &sign(&client, &auth)));
        // A device that did not ask for a PIN or a finger.
        let (client, auth) = answer(&challenges.issue("t").unwrap(), origin, 0x01);
        assert!(!check(&client, &auth, &sign(&client, &auth)));
        // Somebody else's signature.
        let (client, auth) = answer(&challenges.issue("t").unwrap(), origin, 0x05);
        assert!(!check(&client, &auth, &[0; 70]));
    }
}
