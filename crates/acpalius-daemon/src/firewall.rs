//! The server's inbound firewall: one nftables table that drops everything
//! but SSH, the web and the ports the administrator opened. SSH and the web
//! cannot be closed here, so nobody is locked out.

use std::fmt::Write as _;
use std::fs;

use acpalius_core::admin::{PortRule, Protocol};
use acpalius_core::firewall_policy::{Action, FirewallPolicy, IcmpMode, Rule};

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, check};

/// The ports `sshd` listens on; 22 if it cannot say.
async fn ssh_ports<R: CommandRunner>(runner: &R) -> Vec<u16> {
    let printed = match runner.run("sshd", &["-T"]).await {
        Ok(output) if output.success => output.stdout,
        _ => String::new(),
    };
    let mut ports: Vec<u16> = printed
        .lines()
        .filter_map(|line| line.strip_prefix("port ")?.trim().parse().ok())
        .collect();
    if ports.is_empty() {
        ports.push(22);
    }
    ports
}

/// What is open whatever the administrator does.
pub async fn fixed<R: CommandRunner>(runner: &R) -> Vec<PortRule> {
    fixed_with(&ssh_ports(runner).await)
}

fn fixed_with(ssh: &[u16]) -> Vec<PortRule> {
    let tcp = |port| PortRule {
        port,
        protocol: Protocol::Tcp,
    };
    let mut rules: Vec<PortRule> = ssh.iter().copied().map(tcp).collect();
    rules.extend([tcp(80), tcp(443)]);
    // HTTP/3.
    rules.push(PortRule {
        port: 443,
        protocol: Protocol::Udp,
    });
    rules.sort();
    rules.dedup();
    rules
}

/// Declaring and deleting first makes the file replace the table whole.
const CLEAR: &str = "table inet acpalius\ndelete table inet acpalius\n";

fn ports_of(open: &[PortRule], protocol: Protocol) -> Vec<String> {
    open.iter()
        .filter(|rule| rule.protocol == protocol)
        .map(|rule| rule.port.to_string())
        .collect()
}

/// The match part of a user rule: who, which protocol and ports, how often.
fn rule_line(rule: &Rule) -> String {
    let mut line = String::new();
    if let Some(source) = rule.source {
        let family = if source.is_v6() { "ip6" } else { "ip" };
        let _ = write!(line, "{family} saddr {source} ");
    }
    if let Some(ports) = rule.ports {
        let _ = write!(line, "{} dport {ports} ", rule.protocol.as_str());
    }
    if let Some(rate) = rule.rate_per_minute {
        let _ = write!(line, "limit rate {rate}/minute ");
    }
    line.push_str(match rule.action {
        Action::Allow => "accept",
        Action::Deny => "drop",
    });
    line
}

fn render(open: &[PortRule], fixed_ssh: &[u16], policy: &FirewallPolicy) -> String {
    let switches = policy.switches();
    let mut text = format!(
        "# Managed by ACpalius. Generated from state.db; manual changes are overwritten.\n\
         {CLEAR}table inet acpalius {{\n\
         \tchain input {{\n\
         \t\ttype filter hook input priority filter; policy drop;\n\
         \t\tct state invalid drop\n\
         \t\tiif \"lo\" accept\n"
    );
    // Writing to a String cannot fail.
    let mut put = |line: &str| {
        let _ = writeln!(text, "\t\t{line}");
    };
    // A banned source loses its open connections too.
    for rule in policy
        .rules()
        .iter()
        .filter(|rule| rule.action == Action::Deny)
    {
        put(&rule_line(rule));
    }
    put("ct state established,related accept");
    if switches.syn_protection {
        put(&format!(
            "tcp flags & (fin|syn|rst|ack) == syn limit rate over {}/second burst {} packets drop",
            switches.syn_rate_per_s,
            switches.syn_rate_per_s.saturating_mul(2)
        ));
    }
    match switches.icmp {
        IcmpMode::Allow => {}
        IcmpMode::Limit => {
            let rate = switches.icmp_rate_per_s;
            put(&format!(
                "icmp type echo-request limit rate over {rate}/second drop"
            ));
            put(&format!(
                "icmpv6 type echo-request limit rate over {rate}/second drop"
            ));
        }
        IcmpMode::Block => {
            put("icmp type echo-request drop");
            put("icmpv6 type echo-request drop");
        }
    }
    put("meta l4proto { icmp, ipv6-icmp } accept");
    put("# DHCP answers.");
    put("udp dport { 68, 546 } accept");
    if switches.ssh_limit && !fixed_ssh.is_empty() {
        let ports: Vec<String> = fixed_ssh.iter().map(u16::to_string).collect();
        let ports = ports.join(", ");
        let rate = switches.ssh_per_minute;
        for (family, meter) in [("ip", "acp_ssh4"), ("ip6", "acp_ssh6")] {
            put(&format!(
                "tcp dport {{ {ports} }} ct state new meter {meter} {{ {family} saddr timeout 1m limit rate over {rate}/minute }} drop"
            ));
        }
    }
    for protocol in [Protocol::Tcp, Protocol::Udp] {
        let ports = ports_of(open, protocol);
        if !ports.is_empty() {
            put(&format!(
                "{} dport {{ {} }} accept",
                protocol.as_str(),
                ports.join(", ")
            ));
        }
    }
    for rule in policy
        .rules()
        .iter()
        .filter(|rule| rule.action == Action::Allow)
    {
        put(&rule_line(rule));
    }
    if switches.log_drops {
        put("limit rate 5/minute log prefix \"acpalius-drop: \"");
    }
    text.push_str("\t}\n}\n");
    text
}

/// Tests `text`, stores it and loads it.
async fn load<R: CommandRunner>(runner: &R, layout: &Layout, text: &str) -> Result<(), ApplyError> {
    let target = layout.nft_conf.clone();
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let staged = StagedFile::write(target.clone(), target.with_extension("conf.tmp"), text)?;
    let path = staged.path().display().to_string();
    check(runner, "nft", &["-c", "-f", &path]).await?;
    let committed = staged.commit()?;
    let path = target.display().to_string();
    // `nft -f` is one transaction: it loads whole or not at all.
    if let Err(error) = check(runner, "nft", &["-f", &path]).await {
        committed.rollback()?;
        return Err(error);
    }
    Ok(())
}

pub async fn enable<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    rules: &[PortRule],
    policy: &FirewallPolicy,
) -> Result<(), ApplyError> {
    let ssh = ssh_ports(runner).await;
    let mut open = fixed_with(&ssh);
    open.extend_from_slice(rules);
    open.sort();
    open.dedup();
    load(runner, layout, &render(&open, &ssh, policy)).await
}

pub async fn disable<R: CommandRunner>(runner: &R, layout: &Layout) -> Result<(), ApplyError> {
    load(runner, layout, CLEAR).await
}

pub fn available(layout: &Layout) -> bool {
    layout.root.join("usr/sbin/nft").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MockRunner, layout};

    #[tokio::test]
    async fn ssh_and_the_web_stay_open_and_the_file_is_tested_first() {
        let (_dir, layout) = layout();
        let runner = MockRunner::answering(&[("sshd -T", "port 2222\nport 22\n")]);
        let extra = PortRule::parse("8443", "udp").unwrap();
        enable(&runner, &layout, &[extra], &FirewallPolicy::default())
            .await
            .unwrap();
        let text = fs::read_to_string(&layout.nft_conf).unwrap();
        assert!(text.contains("policy drop;"));
        assert!(
            text.contains("tcp dport { 22, 80, 443, 2222 } accept"),
            "{text}"
        );
        assert!(text.contains("udp dport { 443, 8443 } accept"), "{text}");
        let calls = runner.calls();
        assert!(calls[1].starts_with("nft -c -f "));
        assert!(calls[2].starts_with("nft -f "));
    }

    #[tokio::test]
    async fn a_rejected_ruleset_is_not_kept() {
        let (_dir, layout) = layout();
        let runner = MockRunner::failing("nft -c");
        assert!(
            enable(&runner, &layout, &[], &FirewallPolicy::default())
                .await
                .is_err()
        );
        assert!(!layout.nft_conf.exists());
        disable(&MockRunner::default(), &layout).await.unwrap();
        assert_eq!(fs::read_to_string(&layout.nft_conf).unwrap(), CLEAR);
    }

    use acpalius_core::admin::Protocol as P;
    use acpalius_core::firewall_policy::{PortSpan, Preset, Source};

    fn user_rule(
        action: Action,
        source: Option<&str>,
        ports: Option<&str>,
        rate: Option<u32>,
    ) -> Rule {
        Rule {
            action,
            protocol: P::Tcp,
            ports: ports.map(|ports| PortSpan::parse(ports).unwrap()),
            source: source.map(|source| Source::parse(source).unwrap()),
            rate_per_minute: rate,
            note: "note".into(),
        }
    }

    async fn loaded(policy: &FirewallPolicy) -> String {
        let (_dir, layout) = layout();
        let runner = MockRunner::answering(&[("sshd -T", "port 22\n")]);
        enable(&runner, &layout, &[], policy).await.unwrap();
        fs::read_to_string(&layout.nft_conf).unwrap()
    }

    #[tokio::test]
    async fn the_basic_preset_writes_what_the_firewall_always_did() {
        let text = loaded(&FirewallPolicy::default()).await;
        for absent in ["meter", "limit rate", "echo-request", "log prefix"] {
            assert!(!text.contains(absent), "{absent}\n{text}");
        }
        assert!(text.contains("tcp dport { 22, 80, 443 } accept"));
    }

    #[tokio::test]
    async fn the_maximum_preset_limits_pings_syn_and_ssh_and_logs() {
        let text = loaded(&FirewallPolicy::preset(Preset::Maximum, Vec::new())).await;
        for line in [
            "icmp type echo-request drop",
            "icmpv6 type echo-request drop",
            "tcp flags & (fin|syn|rst|ack) == syn limit rate over 1000/second burst 2000 packets drop",
            "tcp dport { 22 } ct state new meter acp_ssh4 { ip saddr timeout 1m limit rate over 6/minute } drop",
            "tcp dport { 22 } ct state new meter acp_ssh6 { ip6 saddr timeout 1m limit rate over 6/minute } drop",
            "limit rate 5/minute log prefix \"acpalius-drop: \"",
        ] {
            assert!(text.lines().any(|l| l.trim() == line), "{line}\n{text}");
        }
        // Other ICMP, which IPv6 needs, stays accepted.
        assert!(text.contains("meta l4proto { icmp, ipv6-icmp } accept"));
    }

    #[tokio::test]
    async fn the_medium_preset_limits_pings_instead_of_blocking_them() {
        let text = loaded(&FirewallPolicy::preset(Preset::Medium, Vec::new())).await;
        assert!(text.contains("icmp type echo-request limit rate over 10/second drop"));
        assert!(!text.contains("echo-request drop"));
        assert!(!text.contains("log prefix"));
    }

    #[tokio::test]
    async fn rules_are_written_in_order_and_a_deny_comes_before_the_established_accept() {
        let policy = FirewallPolicy::default()
            .with_rules(vec![
                user_rule(
                    Action::Allow,
                    Some("198.51.100.0/24"),
                    Some("8000-8100"),
                    Some(60),
                ),
                user_rule(Action::Deny, Some("203.0.113.9"), Some("22"), None),
                user_rule(Action::Deny, Some("2001:db8::/32"), None, None),
            ])
            .unwrap();
        let text = loaded(&policy).await;
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{needle}\n{text}"))
        };
        assert!(at("ip saddr 203.0.113.9/32 tcp dport 22 drop") < at("ct state established"));
        assert!(at("ip6 saddr 2001:db8::/32 drop") < at("ct state established"));
        assert!(at("ct state established") < at("tcp dport { 22, 80, 443 } accept"));
        assert!(
            at("tcp dport { 22, 80, 443 } accept")
                < at("ip saddr 198.51.100.0/24 tcp dport 8000-8100 limit rate 60/minute accept")
        );
        // SSH and the web are accepted for everybody, whatever the table says.
        assert!(!text.contains("dport 22 drop\n\t\ttcp"));
    }
}
