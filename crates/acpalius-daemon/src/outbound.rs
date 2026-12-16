//! The few requests the daemon makes to other services. Their addresses carry
//! tokens, so errors never include them.

use std::time::Duration;

use acpalius_core::admin::{Credential, EmailAddress, NotifyTarget, Secret};
use acpalius_core::db::events::Severity;
use acpalius_core::validation::DomainName;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message as Mail, Tokio1Executor};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(10);
const CLOUDFLARE_ZONES: &str = "https://api.cloudflare.com/client/v4/zones?per_page=1";
const CLOUDFLARE_VERIFY: &str = "https://api.cloudflare.com/client/v4/user/tokens/verify";
const SLACK: &str = "https://hooks.slack.com/";
/// The port where TLS starts with the first byte; elsewhere it is asked for.
const SMTPS: u16 = 465;

#[derive(Debug, thiserror::Error)]
pub enum OutboundError {
    /// The other side answered, and said no.
    #[error("the service answered with status {0}")]
    Refused(u16),
    #[error("the service could not be reached: {0}")]
    Unreachable(String),
    #[error("the mail could not be sent: {0}")]
    Mail(String),
}

impl From<reqwest::Error> for OutboundError {
    fn from(error: reqwest::Error) -> Self {
        Self::Unreachable(error.without_url().to_string())
    }
}

/// What is said, and how urgent it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub severity: Severity,
    pub title: String,
    pub text: String,
}

/// Red for critical, amber for a warning, green for good news.
fn colour(severity: Severity) -> u32 {
    match severity {
        Severity::Critical => 0x00DC_2626,
        Severity::Warning => 0x00D9_7706,
        Severity::Info => 0x0016_A34A,
    }
}

fn client() -> Result<reqwest::Client, OutboundError> {
    Ok(reqwest::Client::builder()
        .timeout(TIMEOUT)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// A client for Cloudflare, over IPv4. A token that is limited to addresses
/// is checked against the address of the connection, and a list of IPv4
/// addresses never matches the IPv6 one a server may prefer.
fn cloudflare_client() -> Result<reqwest::Client, OutboundError> {
    Ok(reqwest::Client::builder()
        .timeout(TIMEOUT)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
        .build()?)
}

/// Asks Cloudflare whether `token` is a working API token.
pub async fn verify_cloudflare(token: &Secret) -> Result<(), OutboundError> {
    let reply = cloudflare_client()?
        .get(CLOUDFLARE_VERIFY)
        .bearer_auth(token.expose())
        .send()
        .await?;
    let status = reply.status();
    let body: Value = reply.json().await.unwrap_or(Value::Null);
    if !(status.is_success() && body["result"]["status"] == "active") {
        return Err(OutboundError::Refused(status.as_u16()));
    }
    // An active token that cannot list zones is of no use to the panel.
    let zones = cloudflare_client()?
        .get(CLOUDFLARE_ZONES)
        .bearer_auth(token.expose())
        .send()
        .await?;
    if zones.status().is_success() {
        Ok(())
    } else {
        Err(OutboundError::Refused(zones.status().as_u16()))
    }
}

fn subject(notice: &Notice) -> String {
    format!(
        "[{}] {}",
        notice.severity.as_str().to_ascii_uppercase(),
        notice.title
    )
}

/// The address and body of a message to a chat or webhook.
fn request(target: &NotifyTarget, notice: &Notice) -> Option<(String, Value)> {
    let plain = format!("{}\n{}", subject(notice), notice.text);
    Some(match target {
        NotifyTarget::Telegram { token, chat } => (
            format!("https://api.telegram.org/bot{}/sendMessage", token.expose()),
            json!({ "chat_id": chat.expose(), "text": plain }),
        ),
        NotifyTarget::Discord { url } => (
            url.expose().to_owned(),
            json!({ "embeds": [{
                "title": subject(notice),
                "description": notice.text,
                "color": colour(notice.severity),
            }] }),
        ),
        NotifyTarget::Webhook { url } if url.expose().starts_with(SLACK) => (
            url.expose().to_owned(),
            json!({ "attachments": [{
                "color": format!("#{:06x}", colour(notice.severity)),
                "title": subject(notice),
                "text": notice.text,
            }] }),
        ),
        NotifyTarget::Webhook { url } => (
            url.expose().to_owned(),
            json!({
                "source": "acpalius",
                "severity": notice.severity.as_str(),
                "title": notice.title,
                "text": notice.text,
            }),
        ),
        // Published as JSON to the server's root, so that a title and a priority
        // go along; the topic is the last part of the address.
        NotifyTarget::Ntfy { url } => {
            let (server, topic) = url.expose().trim_end_matches('/').rsplit_once('/')?;
            (
                server.to_owned(),
                json!({
                    "topic": topic,
                    "title": subject(notice),
                    "message": notice.text,
                }),
            )
        }
        NotifyTarget::Email { .. } => return None,
    })
}

/// Over TLS only: without it the password would cross the network readable.
#[allow(clippy::too_many_arguments)]
async fn mail(
    host: &DomainName,
    port: u16,
    username: &Credential,
    password: &Credential,
    from: &EmailAddress,
    to: &EmailAddress,
    notice: &Notice,
) -> Result<(), OutboundError> {
    let failed = |error: &dyn std::fmt::Display| OutboundError::Mail(error.to_string());
    let mailbox = |address: &EmailAddress| address.as_str().parse::<Mailbox>();
    let message = Mail::builder()
        .from(mailbox(from).map_err(|e| failed(&e))?)
        .to(mailbox(to).map_err(|e| failed(&e))?)
        .subject(subject(notice))
        .body(notice.text.clone())
        .map_err(|e| failed(&e))?;
    let builder = if port == SMTPS {
        AsyncSmtpTransport::<Tokio1Executor>::relay(host.as_str())
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host.as_str())
    };
    let transport = builder
        .map_err(|e| failed(&e))?
        .port(port)
        .credentials(Credentials::new(
            username.expose().to_owned(),
            password.expose().to_owned(),
        ))
        .timeout(Some(TIMEOUT))
        .build();
    transport.send(message).await.map_err(|e| failed(&e))?;
    Ok(())
}

pub async fn notify(target: &NotifyTarget, notice: &Notice) -> Result<(), OutboundError> {
    if let NotifyTarget::Email {
        host,
        port,
        username,
        password,
        from,
        to,
    } = target
    {
        return mail(host, *port, username, password, from, to, notice).await;
    }
    let Some((url, body)) = request(target, notice) else {
        return Ok(());
    };
    let reply = client()?.post(url).json(&body).send().await?;
    if reply.status().is_success() {
        Ok(())
    } else {
        Err(OutboundError::Refused(reply.status().as_u16()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use acpalius_core::admin::HookUrl;

    #[test]
    fn each_channel_gets_the_shape_it_expects() {
        let notice = Notice {
            severity: Severity::Critical,
            title: "openresty.service".into(),
            text: "down".into(),
        };
        let telegram = NotifyTarget::Telegram {
            token: Secret::parse("123456:abcdef").unwrap(),
            chat: Secret::parse("-100123456").unwrap(),
        };
        let (url, body) = request(&telegram, &notice).unwrap();
        assert_eq!(url, "https://api.telegram.org/bot123456:abcdef/sendMessage");
        assert_eq!(body["chat_id"], "-100123456");
        assert_eq!(body["text"], "[CRITICAL] openresty.service\ndown");

        let hook = |url: &str| HookUrl::parse(url).unwrap();
        let discord = NotifyTarget::Discord {
            url: hook("https://discord.com/api/webhooks/1/x"),
        };
        let (_, body) = request(&discord, &notice).unwrap();
        assert_eq!(body["embeds"][0]["color"], 0x00DC_2626);
        let slack = NotifyTarget::Webhook {
            url: hook("https://hooks.slack.com/services/T/B/x"),
        };
        let (_, body) = request(&slack, &notice).unwrap();
        assert_eq!(body["attachments"][0]["color"], "#dc2626");
        let other = NotifyTarget::Webhook {
            url: hook("https://example.com/hooks.slack.com/"),
        };
        let (_, body) = request(&other, &notice).unwrap();
        assert_eq!(body["severity"], "critical");
        assert!(body.get("attachments").is_none());
        let ntfy = NotifyTarget::Ntfy {
            url: hook("https://ntfy.sh/my-topic"),
        };
        let (url, body) = request(&ntfy, &notice).unwrap();
        assert_eq!(url, "https://ntfy.sh");
        assert_eq!(body["topic"], "my-topic");
        assert_eq!(body["message"], "down");
    }
}
