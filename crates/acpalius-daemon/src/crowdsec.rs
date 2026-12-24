//! CrowdSec, when the server has it: its bans and lifting one, through `cscli`.

use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use acpalius_core::admin::{Banned, CrowdsecStatus, Decision, MAX_DECISIONS};
use acpalius_core::crowdsec_policy::{CrowdsecSettings, ManualBan};
use serde_json::Value;

use crate::atomic::{Committed, StagedFile};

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
            duration: whole_seconds(&text(decision, "duration")),
        })
        .take(MAX_DECISIONS)
        .collect()
}

/// `3h59m59.04478526s` as `3h59m59s`: the fraction of a second says nothing.
fn whole_seconds(duration: &str) -> String {
    let mut out = String::with_capacity(duration.len());
    let mut skipping = false;
    for c in duration.chars() {
        match c {
            '.' => skipping = true,
            _ if skipping && c.is_ascii_digit() => {}
            _ => {
                skipping = false;
                out.push(c);
            }
        }
    }
    out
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
        settings: CrowdsecSettings::default(),
    })
}

pub fn installed(layout: &Layout) -> bool {
    layout.root.join("usr/bin/cscli").is_file()
}

/// Loopback is always on the whitelist: the panel and the sites talk over it.
const ALWAYS_SAFE: [&str; 2] = ["127.0.0.0/8", "::1/128"];

fn profiles(settings: &CrowdsecSettings) -> String {
    let hours = settings.ban_hours();
    let mut text = String::from("# Written by ACpalius; changes are overwritten.\n");
    for (name, scope) in [("ip", "Ip"), ("range", "Range")] {
        text.push_str(&format!(
            "---\nname: acpalius_{name}_remediation\nfilters:\n - Alert.Remediation == true && Alert.GetScope() == \"{scope}\"\ndecisions:\n - type: ban\n   duration: {hours}h\non_success: break\n"
        ));
    }
    text
}

/// `None` when CrowdSec has nothing to read.
fn acquisition(settings: &CrowdsecSettings, layout: &Layout) -> Option<String> {
    let mut parts = Vec::new();
    if settings.watch_ssh() {
        parts.push(
            "source: journalctl\njournalctl_filter:\n - \"_SYSTEMD_UNIT=ssh.service\"\n - \"_SYSTEMD_UNIT=sshd.service\"\nlabels:\n  type: syslog\n"
                .to_owned(),
        );
    }
    if settings.watch_web() {
        let root = &layout.log_root;
        parts.push(format!(
            "filenames:\n - {root}/site_*/access.log\n - {root}/site_*/error.log\nlabels:\n  type: nginx\n"
        ));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "# Written by ACpalius; changes are overwritten.\n{}",
        parts.join("---\n")
    ))
}

fn whitelist(settings: &CrowdsecSettings) -> String {
    let mut text = String::from(
        "name: acpalius/whitelist\ndescription: \"Networks the administrator never wants banned\"\nwhitelist:\n  reason: \"ACpalius whitelist\"\n  cidr:\n",
    );
    for network in ALWAYS_SAFE {
        text.push_str(&format!("    - \"{network}\"\n"));
    }
    for network in settings.whitelist() {
        text.push_str(&format!("    - \"{network}\"\n"));
    }
    text
}

/// How long an administrator's address stays safe after a sign-in.
const ADMIN_SECS: u64 = 7 * 24 * 60 * 60;
const ADMINS_KEPT: usize = 5;

/// The addresses in the administrators' whitelist with the time each ends.
fn admins(text: &str) -> Vec<(IpAddr, u64)> {
    text.lines()
        .filter_map(|line| {
            let (address, until) = line
                .trim()
                .strip_prefix("- \"")?
                .split_once("\" # until ")?;
            Some((address.parse().ok()?, until.parse().ok()?))
        })
        .collect()
}

/// Keeps the address an administrator just signed in from out of the bans, so
/// that a few wrong passwords elsewhere cannot lock them out of the server.
pub async fn trust<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    address: IpAddr,
    now: u64,
) -> Result<(), ApplyError> {
    if !installed(layout) || address.is_loopback() {
        return Ok(());
    }
    let mut known = admins(&fs::read_to_string(admins_file(layout)).unwrap_or_default());
    // Recent enough: leave CrowdSec alone rather than reload on every sign-in.
    if known
        .iter()
        .any(|(known, until)| *known == address && *until > now + ADMIN_SECS / 2)
    {
        return Ok(());
    }
    known.retain(|(known, until)| *known != address && *until > now);
    known.insert(0, (address, now + ADMIN_SECS));
    known.truncate(ADMINS_KEPT);
    write_admins(runner, layout, &known).await
}

/// Takes the addresses whose time is over out of the whitelist. CrowdSec does
/// not read the time, so nothing else would.
pub async fn expire_admins<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    now: u64,
) -> Result<(), ApplyError> {
    let mut known = admins(&fs::read_to_string(admins_file(layout)).unwrap_or_default());
    let held = known.len();
    known.retain(|(_, until)| *until > now);
    if known.len() == held || !installed(layout) {
        return Ok(());
    }
    write_admins(runner, layout, &known).await
}

/// Empties the whitelist, for when somebody stops being an administrator: the
/// next sign-in of each of the others puts theirs back.
pub async fn forget_admins<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
) -> Result<(), ApplyError> {
    if !installed(layout) || !admins_file(layout).is_file() {
        return Ok(());
    }
    write_admins(runner, layout, &[]).await
}

fn admins_file(layout: &Layout) -> PathBuf {
    layout
        .crowdsec_dir
        .join("parsers/s02-enrich/acpalius-admins.yaml")
}

/// Writes the whitelist, or removes it when nobody is on it.
async fn write_admins<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    known: &[(IpAddr, u64)],
) -> Result<(), ApplyError> {
    let text = (!known.is_empty()).then(|| {
        let mut text = String::from(
            "name: acpalius/admins\ndescription: \"Where an administrator signed in from lately\"\nwhitelist:\n  reason: \"ACpalius administrator\"\n  ip:\n",
        );
        for (address, until) in known {
            text.push_str(&format!("    - \"{address}\" # until {until}\n"));
        }
        text
    });
    let mut undo = Vec::new();
    let result = write_all(runner, &[(admins_file(layout), text)], &mut undo).await;
    if result.is_err() {
        for step in undo.into_iter().rev() {
            step.revert();
        }
    }
    result
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// What to undo when a later step fails.
enum Undo {
    Replaced(Committed),
    Moved { from: PathBuf, to: PathBuf },
}

impl Undo {
    fn revert(self) {
        let result = match self {
            Self::Replaced(committed) => committed.rollback(),
            Self::Moved { from, to } => fs::rename(to, from),
        };
        if let Err(error) = result {
            tracing::error!(%error, "a CrowdSec file could not be put back");
        }
    }
}

/// Writes the profile, log sources and whitelist, installs the collections,
/// tests the result with `crowdsec -t` and reloads. A failure puts every file
/// back as it was.
pub async fn apply<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    settings: &CrowdsecSettings,
) -> Result<(), ApplyError> {
    let dir = &layout.crowdsec_dir;
    let acquis = dir.join("acquis.d/acpalius.yaml");
    let files = [
        (dir.join("profiles.yaml"), Some(profiles(settings))),
        (acquis, acquisition(settings, layout)),
        (
            dir.join("parsers/s02-enrich/acpalius-whitelist.yaml"),
            Some(whitelist(settings)),
        ),
    ];
    // Hub packages first: a failure here has touched no file yet.
    for collection in &settings.collections().to_vec() {
        let install = ["collections", "install", collection.hub_name()];
        if check(runner, "cscli", &install).await.is_err() {
            if let Err(error) = check(runner, "cscli", &["hub", "update"]).await {
                tracing::warn!(%error, "the CrowdSec hub index was not refreshed");
            }
            check(runner, "cscli", &install).await?;
        }
    }
    for collection in acpalius_core::crowdsec_policy::Collection::ALL {
        if !settings.collections().contains(&collection) {
            // Another collection may still need it; then it stays.
            let removed = runner
                .run("cscli", &["collections", "remove", collection.hub_name()])
                .await;
            if !matches!(removed, Ok(ref output) if output.success) {
                tracing::debug!(collection = collection.as_str(), "collection not removed");
            }
        }
    }
    let mut undo = Vec::new();
    let result = write_all(runner, &files, &mut undo).await;
    if let Err(error) = result {
        for step in undo.into_iter().rev() {
            step.revert();
        }
        return Err(error);
    }
    Ok(())
}

async fn write_all<R: CommandRunner>(
    runner: &R,
    files: &[(PathBuf, Option<String>)],
    undo: &mut Vec<Undo>,
) -> Result<(), ApplyError> {
    for (target, text) in files {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        match text {
            Some(text) => {
                let staged = StagedFile::write(target.clone(), sibling(target, ".tmp"), text)?;
                undo.push(Undo::Replaced(staged.commit()?));
            }
            None if target.try_exists()? => {
                let to = sibling(target, ".bak");
                fs::rename(target, &to)?;
                undo.push(Undo::Moved {
                    from: target.clone(),
                    to,
                });
            }
            None => {}
        }
    }
    check(runner, "crowdsec", &["-t"]).await?;
    // Only acts when CrowdSec runs; a stopped one reads the files at start.
    check(runner, "systemctl", &["try-reload-or-restart", "crowdsec"]).await
}

/// The bans that cover an address or network: `cscli` does the matching, so a
/// ban of a whole range is found by one of its addresses.
pub async fn lookup<R: CommandRunner>(
    runner: &R,
    address: &Banned,
) -> Result<Vec<Decision>, ApplyError> {
    let value = address.to_string();
    let flag = if value.contains('/') {
        "--range"
    } else {
        "--ip"
    };
    let output = runner
        .run("cscli", &["decisions", "list", flag, &value, "-o", "json"])
        .await?;
    if !output.success {
        return Err(ApplyError::CommandFailed {
            tool: "cscli".into(),
            output: output.stderr,
        });
    }
    Ok(decisions(&output.stdout))
}

/// Turns CrowdSec on or off, now and at boot. The firewall bouncer, if there is
/// one, follows: left running it would keep enforcing the old bans.
pub async fn power<R: CommandRunner>(runner: &R, enabled: bool) -> Result<(), ApplyError> {
    let verb = if enabled { "enable" } else { "disable" };
    check(runner, "systemctl", &[verb, "--now", "crowdsec"]).await?;
    if let Err(error) = runner
        .run("systemctl", &[verb, "--now", "crowdsec-firewall-bouncer"])
        .await
    {
        tracing::debug!(%error, "no CrowdSec firewall bouncer");
    }
    Ok(())
}

pub async fn ban<R: CommandRunner>(runner: &R, ban: &ManualBan) -> Result<(), ApplyError> {
    let value = ban.source().to_string();
    let flag = if value.ends_with("/32") || value.ends_with("/128") {
        "--ip"
    } else {
        "--range"
    };
    let value = value
        .strip_suffix("/32")
        .or_else(|| value.strip_suffix("/128"))
        .unwrap_or(&value)
        .to_owned();
    let duration = format!("{}h", ban.hours());
    check(
        runner,
        "cscli",
        &[
            "decisions",
            "add",
            flag,
            &value,
            "--duration",
            &duration,
            "--type",
            "ban",
            "--reason",
            "ACpalius manual ban",
        ],
    )
    .await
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

    use acpalius_core::crowdsec_policy::Collection;
    use acpalius_core::firewall_policy::Source;

    fn settings(web: bool, ssh: bool, whitelist: &[&str]) -> CrowdsecSettings {
        CrowdsecSettings::new(
            6,
            ssh,
            web,
            vec![Collection::Sshd],
            whitelist
                .iter()
                .map(|s| Source::parse(s).unwrap())
                .collect(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn an_administrators_address_is_kept_out_of_the_bans() {
        let (_dir, layout) = crate::testutil::layout();
        let cscli = layout.root.join("usr/bin/cscli");
        fs::create_dir_all(cscli.parent().unwrap()).unwrap();
        fs::write(&cscli, "").unwrap();
        let runner = MockRunner::default();
        let file = layout
            .crowdsec_dir
            .join("parsers/s02-enrich/acpalius-admins.yaml");
        for n in 1..=7u8 {
            let address = IpAddr::from([203, 0, 113, n]);
            trust(&runner, &layout, address, 100).await.unwrap();
        }
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(admins(&text).len(), ADMINS_KEPT);
        assert!(text.contains("\"203.0.113.7\" # until"), "{text}");

        // Signing in again soon neither rewrites nor reloads.
        let calls = runner.calls().len();
        let again = IpAddr::from([203, 0, 113, 7]);
        trust(&runner, &layout, again, 200).await.unwrap();
        assert_eq!(runner.calls().len(), calls);
    }

    #[tokio::test]
    async fn the_files_are_written_tested_and_loaded() {
        let (_dir, layout) = crate::testutil::layout();
        let runner = MockRunner::default();
        apply(&runner, &layout, &settings(true, true, &["203.0.113.0/24"]))
            .await
            .unwrap();
        let read = |name: &str| fs::read_to_string(layout.crowdsec_dir.join(name)).unwrap();
        let profiles = read("profiles.yaml");
        assert!(profiles.contains("duration: 6h"), "{profiles}");
        assert!(profiles.contains("GetScope() == \"Range\""));
        let acquis = read("acquis.d/acpalius.yaml");
        assert!(acquis.contains("journalctl"), "{acquis}");
        assert!(acquis.contains("/site_*/access.log"), "{acquis}");
        let list = read("parsers/s02-enrich/acpalius-whitelist.yaml");
        assert!(list.contains("\"127.0.0.0/8\""));
        assert!(list.contains("\"203.0.113.0/24\""), "{list}");
        let calls = runner.calls();
        assert_eq!(calls[0], "cscli collections install crowdsecurity/sshd");
        assert!(calls.contains(&"cscli collections remove crowdsecurity/nginx".to_owned()));
        let test = calls.iter().position(|c| c == "crowdsec -t").unwrap();
        assert_eq!(calls[test + 1], "systemctl try-reload-or-restart crowdsec");
    }

    #[tokio::test]
    async fn a_rejected_test_puts_everything_back() {
        let (_dir, layout) = crate::testutil::layout();
        apply(&MockRunner::default(), &layout, &settings(true, true, &[]))
            .await
            .unwrap();
        let before = fs::read_to_string(layout.crowdsec_dir.join("profiles.yaml")).unwrap();
        let broken = CrowdsecSettings::new(48, false, false, vec![], vec![]).unwrap();
        let runner = MockRunner::failing("crowdsec -t");
        assert!(apply(&runner, &layout, &broken).await.is_err());
        let after = fs::read_to_string(layout.crowdsec_dir.join("profiles.yaml")).unwrap();
        assert_eq!(before, after);
        assert!(layout.crowdsec_dir.join("acquis.d/acpalius.yaml").exists());
        assert!(!runner.calls().iter().any(|c| c.contains("reload")));
    }

    #[tokio::test]
    async fn nothing_to_read_removes_the_log_sources() {
        let (_dir, layout) = crate::testutil::layout();
        apply(&MockRunner::default(), &layout, &settings(true, true, &[]))
            .await
            .unwrap();
        apply(
            &MockRunner::default(),
            &layout,
            &settings(false, false, &[]),
        )
        .await
        .unwrap();
        assert!(!layout.crowdsec_dir.join("acquis.d/acpalius.yaml").exists());
    }

    #[tokio::test]
    async fn a_failed_install_touches_no_file() {
        let (_dir, layout) = crate::testutil::layout();
        let runner = MockRunner::failing("collections install");
        assert!(
            apply(&runner, &layout, &settings(true, true, &[]))
                .await
                .is_err()
        );
        assert!(!layout.crowdsec_dir.join("profiles.yaml").exists());
    }

    #[tokio::test]
    async fn crowdsec_is_switched_on_and_off_for_good() {
        let runner = MockRunner::default();
        power(&runner, false).await.unwrap();
        power(&runner, true).await.unwrap();
        let calls = runner.calls();
        assert_eq!(calls[0], "systemctl disable --now crowdsec");
        assert!(calls.contains(&"systemctl enable --now crowdsec".to_owned()));
    }

    #[tokio::test]
    async fn a_manual_ban_names_its_duration_and_kind() {
        let runner = MockRunner::default();
        for (address, hours) in [("203.0.113.5", 24), ("198.51.100.0/24", 1)] {
            ban(
                &runner,
                &ManualBan::new(Source::parse(address).unwrap(), hours).unwrap(),
            )
            .await
            .unwrap();
        }
        let calls = runner.calls();
        assert!(calls[0].starts_with("cscli decisions add --ip 203.0.113.5 --duration 24h"));
        assert!(
            calls[1].contains("--range 198.51.100.0/24 --duration 1h"),
            "{calls:?}"
        );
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

#[cfg(test)]
mod duration_tests {
    #[test]
    fn a_duration_loses_its_fraction_of_a_second() {
        assert_eq!(super::whole_seconds("3h59m59.04478526s"), "3h59m59s");
        assert_eq!(super::whole_seconds("3h59m"), "3h59m");
    }
}
