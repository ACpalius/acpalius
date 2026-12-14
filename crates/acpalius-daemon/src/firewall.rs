//! The server's inbound firewall: one nftables table that drops everything
//! but SSH, the web and the ports the administrator opened. SSH and the web
//! cannot be closed here, so nobody is locked out.

use std::fmt::Write as _;
use std::fs;

use acpalius_core::admin::{PortRule, Protocol};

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
    let tcp = |port| PortRule {
        port,
        protocol: Protocol::Tcp,
    };
    let mut rules: Vec<PortRule> = ssh_ports(runner).await.into_iter().map(tcp).collect();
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

fn render(open: &[PortRule]) -> String {
    let mut text = format!(
        "# Managed by ACpalius. Generated from state.db; manual changes are overwritten.\n\
         {CLEAR}table inet acpalius {{\n\
         \tchain input {{\n\
         \t\ttype filter hook input priority filter; policy drop;\n\
         \t\tct state established,related accept\n\
         \t\tct state invalid drop\n\
         \t\tiif \"lo\" accept\n\
         \t\tmeta l4proto {{ icmp, ipv6-icmp }} accept\n\
         \t\t# DHCP answers.\n\
         \t\tudp dport {{ 68, 546 }} accept\n"
    );
    for protocol in [Protocol::Tcp, Protocol::Udp] {
        let ports: Vec<String> = open
            .iter()
            .filter(|rule| rule.protocol == protocol)
            .map(|rule| rule.port.to_string())
            .collect();
        if !ports.is_empty() {
            // Writing to a String cannot fail.
            let _ = writeln!(
                text,
                "\t\t{} dport {{ {} }} accept",
                protocol.as_str(),
                ports.join(", ")
            );
        }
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
) -> Result<(), ApplyError> {
    let mut open = fixed(runner).await;
    open.extend_from_slice(rules);
    open.sort();
    open.dedup();
    load(runner, layout, &render(&open)).await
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
        enable(&runner, &layout, &[extra]).await.unwrap();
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
        assert!(enable(&runner, &layout, &[]).await.is_err());
        assert!(!layout.nft_conf.exists());
        disable(&MockRunner::default(), &layout).await.unwrap();
        assert_eq!(fs::read_to_string(&layout.nft_conf).unwrap(), CLEAR);
    }
}
