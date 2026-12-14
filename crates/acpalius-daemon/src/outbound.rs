//! The few requests the daemon makes to other services. Their addresses carry
//! tokens, so errors never include them.

use std::time::Duration;

use acpalius_core::admin::{NotifyTarget, Secret};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(10);
const CLOUDFLARE_VERIFY: &str = "https://api.cloudflare.com/client/v4/user/tokens/verify";

#[derive(Debug, thiserror::Error)]
pub enum OutboundError {
    /// The other side answered, and said no.
    #[error("the service answered with status {0}")]
    Refused(u16),
    #[error("the service could not be reached: {0}")]
    Unreachable(String),
}

impl From<reqwest::Error> for OutboundError {
    fn from(error: reqwest::Error) -> Self {
        Self::Unreachable(error.without_url().to_string())
    }
}

fn client() -> Result<reqwest::Client, OutboundError> {
    Ok(reqwest::Client::builder()
        .timeout(TIMEOUT)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// Asks Cloudflare whether `token` is a working API token.
pub async fn verify_cloudflare(token: &Secret) -> Result<(), OutboundError> {
    let reply = client()?
        .get(CLOUDFLARE_VERIFY)
        .bearer_auth(token.expose())
        .send()
        .await?;
    let status = reply.status();
    let body: Value = reply.json().await.unwrap_or(Value::Null);
    if status.is_success() && body["result"]["status"] == "active" {
        Ok(())
    } else {
        Err(OutboundError::Refused(status.as_u16()))
    }
}

/// The address and body of a message to `target`.
fn message(target: &NotifyTarget, text: &str) -> (String, Value) {
    match target {
        NotifyTarget::Telegram { token, chat } => (
            format!("https://api.telegram.org/bot{}/sendMessage", token.expose()),
            json!({ "chat_id": chat.expose(), "text": text }),
        ),
        NotifyTarget::Discord { url } => (url.expose().to_owned(), json!({ "content": text })),
        NotifyTarget::Webhook { url } => (
            url.expose().to_owned(),
            json!({ "source": "acpalius", "text": text }),
        ),
    }
}

pub async fn notify(target: &NotifyTarget, text: &str) -> Result<(), OutboundError> {
    let (url, body) = message(target, text);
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
        let telegram = NotifyTarget::Telegram {
            token: Secret::parse("123456:abcdef").unwrap(),
            chat: Secret::parse("-100123456").unwrap(),
        };
        let (url, body) = message(&telegram, "hi");
        assert_eq!(url, "https://api.telegram.org/bot123456:abcdef/sendMessage");
        assert_eq!(body["chat_id"], "-100123456");
        let url = HookUrl::parse("https://example.com/hook").unwrap();
        let (_, body) = message(&NotifyTarget::Discord { url }, "hi");
        assert_eq!(body["content"], "hi");
    }
}
