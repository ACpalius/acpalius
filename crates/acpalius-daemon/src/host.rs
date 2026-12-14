//! The server's own identity: its name and time zone.

use std::fs;

use acpalius_core::admin::{Hostname, Timezone};

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, check};

/// The line Debian and Ubuntu keep for the server's own name.
const OWN_ADDRESS: &str = "127.0.1.1";

/// `/etc/hosts` with the server's line naming `hostname`.
fn hosts_with(current: &str, hostname: &Hostname) -> String {
    let mut names = hostname.as_str().to_owned();
    if hostname.short() != hostname.as_str() {
        names = format!("{names} {}", hostname.short());
    }
    let line = format!("{OWN_ADDRESS}\t{names}");
    let mut replaced = false;
    let mut lines: Vec<&str> = current
        .lines()
        .filter_map(|old| {
            if old.split_ascii_whitespace().next() != Some(OWN_ADDRESS) {
                Some(old)
            } else if replaced {
                None
            } else {
                replaced = true;
                Some(line.as_str())
            }
        })
        .collect();
    if !replaced {
        let after_localhost = lines
            .iter()
            .position(|old| old.starts_with("127.0.0.1"))
            .map_or(0, |index| index + 1);
        lines.insert(after_localhost, &line);
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

pub async fn set_hostname<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    hostname: &Hostname,
) -> Result<(), ApplyError> {
    let path = layout.root.join("etc/hosts");
    let current = fs::read_to_string(&path).unwrap_or_default();
    let staged = StagedFile::write(
        path.clone(),
        path.with_extension("acpalius-tmp"),
        &hosts_with(&current, hostname),
    )?;
    // The name first resolves, then becomes the name, so sudo never waits.
    let committed = staged.commit()?;
    let args = ["set-hostname", hostname.as_str()];
    if let Err(error) = check(runner, "hostnamectl", &args).await {
        committed.rollback()?;
        return Err(error);
    }
    Ok(())
}

pub async fn set_timezone<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    zone: &Timezone,
) -> Result<(), ApplyError> {
    let known = layout.root.join("usr/share/zoneinfo").join(zone.as_str());
    if !known.is_file() {
        return Err(ApplyError::Unsupported("that time zone on this server"));
    }
    check(runner, "timedatectl", &["set-timezone", zone.as_str()]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MockRunner, layout};

    #[test]
    fn only_the_own_line_of_hosts_changes() {
        let name = Hostname::parse("web1.example.com").unwrap();
        let before = "127.0.0.1\tlocalhost\n127.0.1.1\told\n::1 ip6-localhost\n";
        assert_eq!(
            hosts_with(before, &name),
            "127.0.0.1\tlocalhost\n127.0.1.1\tweb1.example.com web1\n::1 ip6-localhost\n"
        );
        assert_eq!(
            hosts_with("127.0.0.1 localhost\n", &Hostname::parse("box").unwrap()),
            "127.0.0.1 localhost\n127.0.1.1\tbox\n"
        );
    }

    #[tokio::test]
    async fn a_refused_name_leaves_hosts_as_it_was() {
        let (_dir, layout) = layout();
        let hosts = layout.root.join("etc/hosts");
        fs::create_dir_all(hosts.parent().unwrap()).unwrap();
        fs::write(&hosts, "127.0.1.1 old\n").unwrap();
        let name = Hostname::parse("new").unwrap();
        let runner = MockRunner::failing("hostnamectl");
        assert!(set_hostname(&runner, &layout, &name).await.is_err());
        assert_eq!(fs::read_to_string(&hosts).unwrap(), "127.0.1.1 old\n");
        set_hostname(&MockRunner::default(), &layout, &name)
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&hosts).unwrap(), "127.0.1.1\tnew\n");
    }

    #[tokio::test]
    async fn an_unknown_zone_is_not_passed_on() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        let zone = Timezone::parse("Europe/Istanbul").unwrap();
        assert!(set_timezone(&runner, &layout, &zone).await.is_err());
        let file = layout.root.join("usr/share/zoneinfo/Europe/Istanbul");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "TZif").unwrap();
        set_timezone(&runner, &layout, &zone).await.unwrap();
        assert_eq!(runner.calls(), ["timedatectl set-timezone Europe/Istanbul"]);
    }
}
