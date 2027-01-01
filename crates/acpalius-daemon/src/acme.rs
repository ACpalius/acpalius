//! A small ACME client (RFC 8555) for Let's Encrypt: ES256 account keys,
//! orders, challenges and certificates. The transport is a trait so the whole
//! exchange can be tested against a scripted server.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use acpalius_core::acme::AcmeProblem;
use data_encoding::{BASE64, BASE64URL_NOPAD};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const PRODUCTION: &str = "https://acme-v02.api.letsencrypt.org/directory";
pub const STAGING: &str = "https://acme-staging-v02.api.letsencrypt.org/directory";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Polls of an authorization or order before giving up.
const POLLS: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Head,
    Post,
}

pub struct Reply {
    pub status: u16,
    pub nonce: Option<String>,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

pub type Sent<'a> = Pin<Box<dyn Future<Output = Result<Reply, AcmeProblem>> + Send + 'a>>;

pub trait Http: Send + Sync {
    fn send<'a>(&'a self, verb: Verb, url: &'a str, body: Option<String>) -> Sent<'a>;
}

/// The real thing: HTTPS only, no redirects.
pub struct Network;

impl Http for Network {
    fn send<'a>(&'a self, verb: Verb, url: &'a str, body: Option<String>) -> Sent<'a> {
        Box::pin(async move {
            let client = reqwest::Client::builder()
                .timeout(TIMEOUT)
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| AcmeProblem::Server)?;
            let builder = match verb {
                Verb::Get => client.get(url),
                Verb::Head => client.head(url),
                Verb::Post => client
                    .post(url)
                    .header("content-type", "application/jose+json")
                    .header(
                        "accept",
                        "application/pem-certificate-chain, application/json",
                    )
                    .body(body.unwrap_or_default()),
            };
            let reply = builder.send().await.map_err(|error| {
                tracing::warn!(error = %error.without_url(), "Let's Encrypt could not be reached");
                AcmeProblem::Server
            })?;
            let header = |name: &str| {
                reply
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            };
            let (nonce, location) = (header("replay-nonce"), header("location"));
            let status = reply.status().as_u16();
            let body = reply
                .bytes()
                .await
                .map_err(|_| AcmeProblem::Server)?
                .to_vec();
            Ok(Reply {
                status,
                nonce,
                location,
                body,
            })
        })
    }
}

/// A new ES256 key from the system's random numbers.
pub fn new_key() -> Result<SigningKey, AcmeProblem> {
    for _ in 0..8 {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| AcmeProblem::Server)?;
        if let Ok(key) = SigningKey::from_slice(&bytes) {
            return Ok(key);
        }
    }
    Err(AcmeProblem::Server)
}

pub fn key_from_bytes(bytes: &[u8]) -> Result<SigningKey, AcmeProblem> {
    SigningKey::from_slice(bytes).map_err(|_| AcmeProblem::Server)
}

fn b64(bytes: &[u8]) -> String {
    BASE64URL_NOPAD.encode(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    pub kind: String,
    pub url: String,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authorization {
    pub name: String,
    pub wildcard: bool,
    pub status: String,
    pub challenges: Vec<Challenge>,
}

impl Authorization {
    pub fn challenge(&self, kind: &str) -> Option<&Challenge> {
        self.challenges
            .iter()
            .find(|challenge| challenge.kind == kind)
    }
}

pub struct Order {
    pub url: String,
    pub authorizations: Vec<String>,
    pub finalize: String,
}

/// One person's account at one directory.
pub struct Client<'a> {
    http: &'a dyn Http,
    key: SigningKey,
    kid: Option<String>,
    new_nonce: String,
    new_account: String,
    new_order: String,
    nonce: Option<String>,
    poll: Duration,
}

fn json_of(reply: &Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap_or(Value::Null)
}

impl<'a> Client<'a> {
    pub async fn connect(
        http: &'a dyn Http,
        directory: &str,
        key: SigningKey,
        kid: Option<String>,
        poll: Duration,
    ) -> Result<Client<'a>, AcmeProblem> {
        let reply = http.send(Verb::Get, directory, None).await?;
        let found = json_of(&reply);
        let url = |name: &str| {
            found[name]
                .as_str()
                .map(str::to_owned)
                .ok_or(AcmeProblem::Server)
        };
        Ok(Self {
            http,
            key,
            kid,
            new_nonce: url("newNonce")?,
            new_account: url("newAccount")?,
            new_order: url("newOrder")?,
            nonce: None,
            poll,
        })
    }

    fn jwk(&self) -> Value {
        let point = self.key.verifying_key().to_encoded_point(false);
        let (x, y) = match (point.x(), point.y()) {
            (Some(x), Some(y)) => (b64(x), b64(y)),
            _ => (String::new(), String::new()),
        };
        json!({ "crv": "P-256", "kty": "EC", "x": x, "y": y })
    }

    /// The account key's thumbprint, which ends every key authorization.
    pub fn thumbprint(&self) -> String {
        let jwk = self.jwk();
        // Members in alphabetical order, no spaces: RFC 7638.
        let canonical = format!(
            r#"{{"crv":"P-256","kty":"EC","x":{},"y":{}}}"#,
            jwk["x"], jwk["y"]
        );
        b64(&Sha256::digest(canonical.as_bytes()))
    }

    pub fn key_authorization(&self, token: &str) -> String {
        format!("{token}.{}", self.thumbprint())
    }

    /// What goes in the TXT record of a DNS challenge.
    pub fn dns_value(&self, token: &str) -> String {
        b64(&Sha256::digest(self.key_authorization(token).as_bytes()))
    }

    async fn fresh_nonce(&mut self) -> Result<String, AcmeProblem> {
        if let Some(nonce) = self.nonce.take() {
            return Ok(nonce);
        }
        let reply = self.http.send(Verb::Head, &self.new_nonce, None).await?;
        reply.nonce.ok_or(AcmeProblem::Server)
    }

    /// A signed request. `payload` of `None` is a POST-as-GET.
    async fn post(&mut self, url: &str, payload: Option<&Value>) -> Result<Reply, AcmeProblem> {
        for attempt in 0..2 {
            let nonce = self.fresh_nonce().await?;
            let mut protected = json!({ "alg": "ES256", "nonce": nonce, "url": url });
            match &self.kid {
                Some(kid) => protected["kid"] = json!(kid),
                None => protected["jwk"] = self.jwk(),
            }
            let protected = b64(protected.to_string().as_bytes());
            let payload =
                payload.map_or_else(String::new, |value| b64(value.to_string().as_bytes()));
            let signature: Signature = self.key.sign(format!("{protected}.{payload}").as_bytes());
            let body = json!({
                "protected": protected,
                "payload": payload,
                "signature": b64(&signature.to_bytes()),
            })
            .to_string();
            let reply = self.http.send(Verb::Post, url, Some(body)).await?;
            self.nonce.clone_from(&reply.nonce);
            let bad_nonce = reply.status == 400
                && json_of(&reply)["type"] == "urn:ietf:params:acme:error:badNonce";
            if bad_nonce && attempt == 0 {
                continue;
            }
            if !(200..300).contains(&reply.status) {
                tracing::warn!(status = reply.status, problem = %json_of(&reply), "Let's Encrypt refused");
                return Err(AcmeProblem::Server);
            }
            return Ok(reply);
        }
        Err(AcmeProblem::Server)
    }

    /// The address of the account, once it is registered or known.
    pub fn kid(&self) -> Option<String> {
        self.kid.clone()
    }

    /// Changes the address Let's Encrypt writes to.
    pub async fn update_contact(&mut self, email: &str) -> Result<(), AcmeProblem> {
        let kid = self.kid.clone().ok_or(AcmeProblem::Server)?;
        self.post(
            &kid,
            Some(&json!({ "contact": [format!("mailto:{email}")] })),
        )
        .await
        .map(drop)
    }

    /// Registers the key and returns the account's address.
    pub async fn register(&mut self, email: &str) -> Result<String, AcmeProblem> {
        self.kid = None;
        let url = self.new_account.clone();
        let reply = self
            .post(
                &url,
                Some(&json!({
                    "termsOfServiceAgreed": true,
                    "contact": [format!("mailto:{email}")],
                })),
            )
            .await?;
        let kid = reply.location.ok_or(AcmeProblem::Server)?;
        self.kid = Some(kid.clone());
        Ok(kid)
    }

    pub async fn order(&mut self, names: &[String]) -> Result<Order, AcmeProblem> {
        let identifiers: Vec<Value> = names
            .iter()
            .map(|name| json!({ "type": "dns", "value": name.trim_start_matches("*.") }))
            .collect();
        let url = self.new_order.clone();
        let reply = self
            .post(&url, Some(&json!({ "identifiers": identifiers })))
            .await?;
        let found = json_of(&reply);
        Ok(Order {
            url: reply.location.ok_or(AcmeProblem::Server)?,
            authorizations: found["authorizations"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|u| u.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            finalize: found["finalize"]
                .as_str()
                .ok_or(AcmeProblem::Server)?
                .to_owned(),
        })
    }

    pub async fn authorization(&mut self, url: &str) -> Result<Authorization, AcmeProblem> {
        let found = json_of(&self.post(url, None).await?);
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        Ok(Authorization {
            name: text(&found["identifier"]["value"]),
            wildcard: found["wildcard"].as_bool().unwrap_or(false),
            status: text(&found["status"]),
            challenges: found["challenges"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .map(|c| Challenge {
                            kind: text(&c["type"]),
                            url: text(&c["url"]),
                            token: text(&c["token"]),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    /// Tells Let's Encrypt the challenge is ready to be checked.
    pub async fn respond(&mut self, challenge: &Challenge) -> Result<(), AcmeProblem> {
        self.post(&challenge.url, Some(&json!({}))).await.map(drop)
    }

    /// Waits until the authorization is valid.
    pub async fn wait_valid(&mut self, url: &str) -> Result<(), (AcmeProblem, String)> {
        for _ in 0..POLLS {
            let reply = self.post(url, None).await.map_err(|p| (p, String::new()))?;
            let found = json_of(&reply);
            match found["status"].as_str() {
                Some("valid") => return Ok(()),
                Some("pending" | "processing") => tokio::time::sleep(self.poll).await,
                _ => {
                    tracing::warn!(detail = %found["challenges"], "the domain could not be proven");
                    return Err((AcmeProblem::Challenge, refusal_detail(&found)));
                }
            }
        }
        Err((AcmeProblem::Challenge, String::new()))
    }

    /// Sends the request and returns the address of the certificate.
    pub async fn finalize(&mut self, order: &Order, csr_der: &[u8]) -> Result<String, AcmeProblem> {
        self.post(&order.finalize, Some(&json!({ "csr": b64(csr_der) })))
            .await?;
        for _ in 0..POLLS {
            let found = json_of(&self.post(&order.url, None).await?);
            match found["status"].as_str() {
                Some("valid") => {
                    return found["certificate"]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or(AcmeProblem::Server);
                }
                Some("processing" | "pending" | "ready") => tokio::time::sleep(self.poll).await,
                _ => return Err(AcmeProblem::Server),
            }
        }
        Err(AcmeProblem::Server)
    }

    pub async fn certificate(&mut self, url: &str) -> Result<String, AcmeProblem> {
        let reply = self.post(url, None).await?;
        String::from_utf8(reply.body).map_err(|_| AcmeProblem::Server)
    }
}

/// The DER bytes inside the PEM of a certificate request.
pub fn csr_der(pem: &str) -> Option<Vec<u8>> {
    let body: String = pem
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("-----"))
        .collect();
    BASE64.decode(body.as_bytes()).ok()
}

/// What Let's Encrypt says it saw when it refused a name, e.g. the address it
/// asked and the status that came back.
fn refusal_detail(authorization: &serde_json::Value) -> String {
    let detail = authorization["challenges"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|challenge| challenge["error"]["detail"].as_str())
        .unwrap_or_default();
    detail
        .chars()
        .filter(|c| !c.is_control())
        .take(500)
        .collect()
}

#[cfg(test)]
mod tests;
