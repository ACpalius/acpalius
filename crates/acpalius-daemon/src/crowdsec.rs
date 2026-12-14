//! CrowdSec, when the server has it: its bans and lifting one, through `cscli`.

use acpalius_core::admin::{Banned, CrowdsecStatus, Decision, MAX_DECISIONS};
use serde_json::Value;

use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, check};

/// `cscli` lists alerts, each with its decisions; `null` when there are none.
fn decisions(json: &str) -> Vec<Decision> {
    let alerts: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let text = |value: &Value, key: &str| {
        value[key]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect::<String>()
    };
    alerts
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|alert| alert["decisions"].as_array())
        .flatten()
        .map(|decision| Decision {
            value: text(decision, "value"),
            kind: text(decision, "type"),
            reason: text(decision, "scenario"),
            duration: text(decision, "duration"),
        })
        .take(MAX_DECISIONS)
        .collect()
}

pub async fn status<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
) -> Result<CrowdsecStatus, ApplyError> {
    if !layout.root.join("usr/bin/cscli").is_file() {
        return Ok(CrowdsecStatus::default());
    }
    let running = runner
        .run("systemctl", &["is-active", "--quiet", "crowdsec"])
        .await?
        .success;
    let mut found = Vec::new();
    if running {
        let output = runner
            .run("cscli", &["decisions", "list", "-o", "json"])
            .await?;
        if !output.success {
            return Err(ApplyError::CommandFailed {
                tool: "cscli".into(),
                output: output.stderr,
            });
        }
        found = decisions(&output.stdout);
    }
    Ok(CrowdsecStatus {
        installed: true,
        running,
        decisions: found,
    })
}

pub async fn unban<R: CommandRunner>(runner: &R, address: &Banned) -> Result<(), ApplyError> {
    let value = address.to_string();
    let flag = if value.contains('/') {
        "--range"
    } else {
        "--ip"
    };
    check(runner, "cscli", &["decisions", "delete", flag, &value]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::MockRunner;

    #[test]
    fn bans_are_read_from_the_alerts() {
        assert!(decisions("null").is_empty());
        let json = r#"[{"decisions":[{"value":"203.0.113.5","type":"ban",
            "scenario":"manual 'ban'","duration":"3h59m"}]},{"decisions":null}]"#;
        let found = decisions(json);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].value, "203.0.113.5");
        assert_eq!(found[0].kind, "ban");
    }

    #[tokio::test]
    async fn an_address_and_a_range_are_lifted_differently() {
        let runner = MockRunner::default();
        for address in ["203.0.113.5", "198.51.100.0/24"] {
            unban(&runner, &Banned::parse(address).unwrap())
                .await
                .unwrap();
        }
        assert_eq!(
            runner.calls(),
            [
                "cscli decisions delete --ip 203.0.113.5",
                "cscli decisions delete --range 198.51.100.0/24",
            ]
        );
    }
}
