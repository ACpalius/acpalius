use std::sync::Mutex;

use super::*;

/// A scripted Let's Encrypt: answers by URL and remembers what it was sent.
struct Script {
    sent: Mutex<Vec<(Verb, String, Option<String>)>>,
    bad_nonce_once: Mutex<bool>,
}

impl Script {
    fn new() -> Self {
        Self {
            sent: Mutex::new(Vec::new()),
            bad_nonce_once: Mutex::new(false),
        }
    }
}

fn reply(status: u16, body: Value, location: Option<&str>) -> Reply {
    Reply {
        status,
        nonce: Some("nonce-1".to_owned()),
        location: location.map(str::to_owned),
        body: body.to_string().into_bytes(),
    }
}

impl Http for Script {
    fn send<'a>(&'a self, verb: Verb, url: &'a str, body: Option<String>) -> Sent<'a> {
        Box::pin(async move {
            if let Ok(mut sent) = self.sent.lock() {
                sent.push((verb, url.to_owned(), body.clone()));
            }
            let answer = match url {
                "https://ca.test/directory" => reply(
                    200,
                    json!({
                        "newNonce": "https://ca.test/nonce",
                        "newAccount": "https://ca.test/account",
                        "newOrder": "https://ca.test/order",
                    }),
                    None,
                ),
                "https://ca.test/nonce" => reply(200, Value::Null, None),
                "https://ca.test/account" => reply(201, json!({}), Some("https://ca.test/acct/1")),
                "https://ca.test/order" => {
                    let flip = self
                        .bad_nonce_once
                        .lock()
                        .map(|mut f| std::mem::replace(&mut *f, false))
                        .unwrap_or(false);
                    if flip {
                        return Ok(reply(
                            400,
                            json!({ "type": "urn:ietf:params:acme:error:badNonce" }),
                            None,
                        ));
                    }
                    reply(
                        201,
                        json!({
                            "authorizations": ["https://ca.test/authz/1"],
                            "finalize": "https://ca.test/finalize",
                        }),
                        Some("https://ca.test/order/1"),
                    )
                }
                "https://ca.test/authz/1" => reply(
                    200,
                    json!({
                        "identifier": { "type": "dns", "value": "example.com" },
                        "status": "valid",
                        "challenges": [
                            { "type": "http-01", "url": "https://ca.test/chall/1", "token": "tok" },
                            { "type": "dns-01", "url": "https://ca.test/chall/2", "token": "tok2" },
                        ],
                    }),
                    None,
                ),
                "https://ca.test/chall/1" | "https://ca.test/finalize" => {
                    reply(200, json!({}), None)
                }
                "https://ca.test/order/1" => reply(
                    200,
                    json!({ "status": "valid", "certificate": "https://ca.test/cert/1" }),
                    None,
                ),
                "https://ca.test/cert/1" => Reply {
                    status: 200,
                    nonce: Some("n".to_owned()),
                    location: None,
                    body: b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"
                        .to_vec(),
                },
                _ => reply(404, json!({}), None),
            };
            Ok(answer)
        })
    }
}

fn payload_of(body: &str) -> Value {
    let envelope: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let text = envelope["payload"].as_str().unwrap_or_default();
    let bytes = BASE64URL_NOPAD.decode(text.as_bytes()).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

fn protected_of(body: &str) -> Value {
    let envelope: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let text = envelope["protected"].as_str().unwrap_or_default();
    let bytes = BASE64URL_NOPAD.decode(text.as_bytes()).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

async fn client(http: &Script) -> Result<Client<'_>, AcmeProblem> {
    Client::connect(
        http,
        "https://ca.test/directory",
        new_key()?,
        None,
        Duration::ZERO,
    )
    .await
}

#[tokio::test]
async fn the_whole_exchange_gets_a_certificate() {
    let http = Script::new();
    let mut client = client(&http).await.expect("connect");
    let kid = client
        .register("owner@example.org")
        .await
        .expect("register");
    assert_eq!(kid, "https://ca.test/acct/1");

    let names = vec!["example.com".to_owned(), "www.example.com".to_owned()];
    let order = client.order(&names).await.expect("order");
    let authz = client
        .authorization(&order.authorizations[0])
        .await
        .expect("authz");
    assert_eq!(authz.name, "example.com");
    assert!(authz.challenge("http-01").is_some());
    client
        .respond(authz.challenge("http-01").expect("http"))
        .await
        .expect("respond");
    client
        .wait_valid(&order.authorizations[0])
        .await
        .expect("valid");
    let url = client.finalize(&order, b"der").await.expect("finalize");
    let chain = client.certificate(&url).await.expect("certificate");
    assert!(chain.starts_with("-----BEGIN CERTIFICATE-----"));

    let sent = http.sent.lock().expect("lock");
    // The account request carries the key itself and the contact address.
    let account = sent
        .iter()
        .find(|s| s.1.ends_with("/account"))
        .expect("account");
    let body = account.2.as_deref().expect("body");
    assert!(protected_of(body)["jwk"].is_object());
    assert_eq!(payload_of(body)["contact"][0], "mailto:owner@example.org");
    // Later requests name the account instead.
    let order_sent = sent
        .iter()
        .find(|s| s.1.ends_with("/order"))
        .expect("order");
    let protected = protected_of(order_sent.2.as_deref().expect("body"));
    assert_eq!(protected["kid"], "https://ca.test/acct/1");
    assert!(protected.get("jwk").is_none());
    let identifiers = &payload_of(order_sent.2.as_deref().expect("body"))["identifiers"];
    assert_eq!(identifiers[1]["value"], "www.example.com");
}

#[tokio::test]
async fn wildcards_order_the_bare_name() {
    let http = Script::new();
    let mut client = client(&http).await.expect("connect");
    client.register("a@example.org").await.expect("register");
    client
        .order(&["example.com".to_owned(), "*.example.com".to_owned()])
        .await
        .expect("order");
    let sent = http.sent.lock().expect("lock");
    let order = sent
        .iter()
        .find(|s| s.1.ends_with("/order"))
        .expect("order");
    let identifiers = &payload_of(order.2.as_deref().expect("body"))["identifiers"];
    assert_eq!(identifiers[1]["value"], "example.com");
}

#[tokio::test]
async fn a_stale_nonce_is_retried_once() {
    let http = Script::new();
    let mut client = client(&http).await.expect("connect");
    client.register("a@example.org").await.expect("register");
    if let Ok(mut flag) = http.bad_nonce_once.lock() {
        *flag = true;
    }
    assert!(client.order(&["example.com".to_owned()]).await.is_ok());
}

#[tokio::test]
async fn a_refusal_is_a_server_problem() {
    let http = Script::new();
    let mut client = client(&http).await.expect("connect");
    assert_eq!(
        client
            .respond(&Challenge {
                kind: "x".into(),
                url: "https://ca.test/nowhere".into(),
                token: "t".into()
            })
            .await,
        Err(AcmeProblem::Server)
    );
}

#[tokio::test]
async fn the_dns_value_follows_the_key_authorization() {
    let http = Script::new();
    let client = client(&http).await.expect("connect");
    let authorization = client.key_authorization("tok");
    assert!(authorization.starts_with("tok."));
    let expected = BASE64URL_NOPAD.encode(&Sha256::digest(authorization.as_bytes()));
    assert_eq!(client.dns_value("tok"), expected);
    // The thumbprint is a SHA-256 digest: 43 base64url characters.
    assert_eq!(client.thumbprint().len(), 43);
}

#[test]
fn csr_pem_becomes_der() {
    let pem = "-----BEGIN CERTIFICATE REQUEST-----\nAQID\n-----END CERTIFICATE REQUEST-----\n";
    assert_eq!(csr_der(pem), Some(vec![1, 2, 3]));
    assert_eq!(csr_der("-----BEGIN X-----\n!!!\n-----END X-----"), None);
}

#[test]
fn keys_survive_a_round_trip() {
    let key = new_key().expect("key");
    let again = key_from_bytes(&key.to_bytes()).expect("again");
    assert_eq!(key.verifying_key(), again.verifying_key());
    assert!(key_from_bytes(&[0; 3]).is_err());
}

#[test]
fn a_refusal_carries_what_lets_encrypt_saw() {
    let found = serde_json::json!({"status": "invalid", "challenges": [
        {"type": "dns-01"},
        {"type": "http-01", "error": {"detail": "1.2.3.4: Invalid response: 526\n"}},
    ]});
    assert_eq!(
        super::refusal_detail(&found),
        "1.2.3.4: Invalid response: 526"
    );
}
