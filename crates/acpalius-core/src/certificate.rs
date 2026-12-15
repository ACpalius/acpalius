//! Certificates a person brings: PEM text is parsed strictly and written out
//! again from its decoded blocks, so nothing but base64 between the markers can
//! reach a file or a vhost. The private key never prints.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::admin::MAX_PEM_BYTES;

const CERT_LABEL: &str = "CERTIFICATE";
const KEY_LABELS: [&str; 3] = ["PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY"];
/// Leaf, intermediates and a cross-signed root, with room to spare.
const MAX_CERTIFICATES: usize = 6;

/// Why a certificate or key was not accepted. The codes travel between the
/// daemon and the panel and name the message the person sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CertProblem {
    #[error("the text is not a PEM certificate chain and key")]
    Format,
    #[error("the private key is protected by a passphrase")]
    Encrypted,
    #[error("the private key does not belong to the certificate")]
    KeyMismatch,
    #[error("the certificate is not valid for this domain")]
    NameMismatch,
    #[error("the certificate has expired")]
    Expired,
    #[error("the certificate is not valid yet")]
    NotYetValid,
}

impl CertProblem {
    pub const ALL: [Self; 6] = [
        Self::Format,
        Self::Encrypted,
        Self::KeyMismatch,
        Self::NameMismatch,
        Self::Expired,
        Self::NotYetValid,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Format => "ssl_format",
            Self::Encrypted => "ssl_encrypted",
            Self::KeyMismatch => "ssl_key",
            Self::NameMismatch => "ssl_name",
            Self::Expired => "ssl_expired",
            Self::NotYetValid => "ssl_early",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|problem| problem.code() == code)
    }
}

/// One `-----BEGIN x-----` block, decoded far enough to be trusted.
struct Block {
    label: String,
    body: String,
}

fn blocks(text: &str) -> Result<Vec<Block>, CertProblem> {
    if text.len() > MAX_PEM_BYTES {
        return Err(CertProblem::Format);
    }
    let mut found = Vec::new();
    let mut open: Option<(String, String)> = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(label) = line
            .strip_prefix("-----BEGIN ")
            .and_then(|rest| rest.strip_suffix("-----"))
        {
            if open.is_some() {
                return Err(CertProblem::Format);
            }
            open = Some((label.to_owned(), String::new()));
        } else if let Some(label) = line
            .strip_prefix("-----END ")
            .and_then(|rest| rest.strip_suffix("-----"))
        {
            match open.take() {
                Some((begun, body)) if begun == label && !body.is_empty() => {
                    found.push(Block { label: begun, body });
                }
                _ => return Err(CertProblem::Format),
            }
        } else if let Some((_, body)) = open.as_mut() {
            // Headers such as `Proc-Type: 4,ENCRYPTED` contain ':'.
            if line.contains(':') {
                return Err(if line.to_ascii_uppercase().contains("ENCRYPTED") {
                    CertProblem::Encrypted
                } else {
                    CertProblem::Format
                });
            }
            let base64 = line
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
            if !base64 || line.len() > 76 {
                return Err(CertProblem::Format);
            }
            body.push_str(line);
        }
        // Text between blocks (bag attributes, comments) is dropped.
    }
    if open.is_some() {
        return Err(CertProblem::Format);
    }
    Ok(found)
}

fn write_block(label: &str, body: &str, out: &mut String) {
    out.push_str("-----BEGIN ");
    out.push_str(label);
    out.push_str("-----\n");
    for chunk in body.as_bytes().chunks(64) {
        // Only ASCII base64 got this far.
        out.push_str(&String::from_utf8_lossy(chunk));
        out.push('\n');
    }
    out.push_str("-----END ");
    out.push_str(label);
    out.push_str("-----\n");
}

/// A certificate followed by its intermediates, leaf first.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ChainPem(String);

impl ChainPem {
    pub fn parse(text: &str) -> Result<Self, CertProblem> {
        let found = blocks(text)?;
        if found.is_empty()
            || found.len() > MAX_CERTIFICATES
            || found.iter().any(|block| block.label != CERT_LABEL)
        {
            return Err(CertProblem::Format);
        }
        let mut out = String::new();
        for block in &found {
            write_block(&block.label, &block.body, &mut out);
        }
        Ok(Self(out))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ChainPem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChainPem({} bytes)", self.0.len())
    }
}

impl TryFrom<String> for ChainPem {
    type Error = CertProblem;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text)
    }
}

impl From<ChainPem> for String {
    fn from(chain: ChainPem) -> Self {
        chain.0
    }
}

/// One private key without a passphrase. Debug prints no key material.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PrivateKeyPem(String);

impl PrivateKeyPem {
    pub fn parse(text: &str) -> Result<Self, CertProblem> {
        let found = match blocks(text) {
            Err(CertProblem::Format) if text.contains("ENCRYPTED") => {
                return Err(CertProblem::Encrypted);
            }
            other => other?,
        };
        if found
            .iter()
            .any(|block| block.label == "ENCRYPTED PRIVATE KEY")
        {
            return Err(CertProblem::Encrypted);
        }
        match found.as_slice() {
            [block] if KEY_LABELS.contains(&block.label.as_str()) => {
                let mut out = String::new();
                write_block(&block.label, &block.body, &mut out);
                Ok(Self(out))
            }
            _ => Err(CertProblem::Format),
        }
    }

    /// The text, for the one place that seals or writes it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PrivateKeyPem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PrivateKeyPem(..)")
    }
}

impl TryFrom<String> for PrivateKeyPem {
    type Error = CertProblem;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text)
    }
}

impl From<PrivateKeyPem> for String {
    fn from(key: PrivateKeyPem) -> Self {
        key.0
    }
}

/// What `openssl x509` printed about the leaf certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaf {
    pub issuer: String,
    pub fingerprint: String,
    pub not_before: i64,
    pub not_after: i64,
}

/// `Jan  1 00:00:00 2026 GMT` as seconds since the epoch.
pub fn parse_openssl_date(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let month = parts.next()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let clock = parts.next()?;
    let year: i64 = parts.next()?.parse().ok()?;
    if parts.next()? != "GMT" || parts.next().is_some() {
        return None;
    }
    let month = i64::try_from(
        [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ]
        .iter()
        .position(|name| *name == month)?,
    )
    .ok()?
        + 1;
    let mut clock = clock.split(':');
    let (h, m, s): (i64, i64, i64) = (
        clock.next()?.parse().ok()?,
        clock.next()?.parse().ok()?,
        clock.next()?.parse().ok()?,
    );
    if !(1..=31).contains(&day) || h > 23 || m > 59 || s > 60 || !(1970..=9999).contains(&year) {
        return None;
    }
    // Days from civil, after Howard Hinnant.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let shifted = (month + 9) % 12;
    let doy = (153 * shifted + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + m * 60 + s)
}

/// `2026-04-01` for a moment given as seconds since the epoch (UTC).
pub fn format_date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    // Civil from days, after Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Reads the output of `openssl x509 -noout -startdate -enddate -issuer
/// -fingerprint -sha256`.
pub fn parse_leaf(output: &str) -> Option<Leaf> {
    let field = |name: &str| {
        output
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .map(|value| value.trim().to_owned())
    };
    let issuer: String = field("issuer=")?
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    let fingerprint = output
        .lines()
        .find(|line| line.to_ascii_lowercase().contains("fingerprint="))?
        .split_once('=')?
        .1
        .trim()
        .to_ascii_uppercase();
    let valid = fingerprint.len() == 95
        && fingerprint
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b':');
    if !valid {
        return None;
    }
    Some(Leaf {
        issuer,
        fingerprint,
        not_before: parse_openssl_date(&field("notBefore=")?)?,
        not_after: parse_openssl_date(&field("notAfter=")?)?,
    })
}

#[cfg(test)]
mod tests;
