//! Where a site's processes may connect to. A hijacked PHP application that
//! can only reach the web and mail ports cannot mine, scan or call home on
//! others. An own nftables table, so the inbound firewall does not matter.

use std::fmt::Write as _;
use std::fs;

use acpalius_core::models::Egress;
use acpalius_core::validation::SiteUser;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, check};

/// Name lookups, the web and sending mail.
const PORTS: &str = "{ 53, 80, 443, 465, 587 }";

const CLEAR: &str = "table inet acpalius_egress\ndelete table inet acpalius_egress\n";

fn render(sites: &[(SiteUser, Egress)]) -> String {
    let mut text = format!(
        "# Managed by ACpalius. Generated from state.db; manual changes are overwritten.\n\
         {CLEAR}table inet acpalius_egress {{\n\
         \tchain output {{\n\
         \t\ttype filter hook output priority filter; policy accept;\n\
         \t\toif \"lo\" accept\n\
         \t\tct state established,related accept\n"
    );
    for (user, egress) in sites {
        let user = user.as_str();
        let other =
            format!("meta skuid \"{user}\" meta l4proto {{ tcp, udp }} th dport != {PORTS}");
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "\t\t{other} ct state new limit rate 6/minute log prefix \"acp-egress {user}: \""
        );
        if *egress == Egress::Block {
            // Everything else: not only other ports, other protocols too.
            let _ = writeln!(
                text,
                "\t\tmeta skuid \"{user}\" meta l4proto {{ tcp, udp }} th dport {PORTS} accept\n\
                 \t\tmeta skuid \"{user}\" counter drop"
            );
        }
    }
    text.push_str("\t}\n}\n");
    text
}

/// Loads the rules of `sites`; with none left, takes the table away.
pub async fn apply<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    sites: &[(SiteUser, Egress)],
) -> Result<(), ApplyError> {
    let target = layout.nft_conf.with_file_name("nftables-egress.conf");
    // Nothing is asked for and nothing was: servers without nftables stay out.
    if sites.is_empty() && !target.is_file() {
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = if sites.is_empty() {
        CLEAR.to_owned()
    } else {
        render(sites)
    };
    let staged = StagedFile::write(target.clone(), target.with_extension("conf.tmp"), &text)?;
    let path = staged.path().display().to_string();
    check(runner, "nft", &["-c", "-f", &path]).await?;
    staged.commit()?;
    let path = target.display().to_string();
    check(runner, "nft", &["-f", &path]).await?;
    if sites.is_empty() {
        fs::remove_file(target)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MockRunner, layout};

    fn user(name: &str) -> SiteUser {
        SiteUser::parse(name).expect("site user")
    }

    #[test]
    fn watching_logs_and_blocking_also_drops() {
        let text = render(&[
            (user("watched"), Egress::Watch),
            (user("closed"), Egress::Block),
        ]);
        assert!(text.contains("log prefix \"acp-egress watched: \""));
        assert!(!text.contains("skuid \"watched\" counter drop"));
        assert!(text.contains(
            "skuid \"closed\" meta l4proto { tcp, udp } th dport { 53, 80, 443, 465, 587 } accept\n\
             \t\tmeta skuid \"closed\" counter drop"
        ));
        assert!(text.contains("policy accept;"));
    }

    #[tokio::test]
    async fn nothing_runs_until_a_site_asks_and_the_table_goes_with_the_last() {
        let (_dir, layout) = layout();
        let mock = MockRunner::default();
        apply(&mock, &layout, &[]).await.expect("nothing to do");
        assert!(mock.calls().is_empty());
        apply(&mock, &layout, &[(user("closed"), Egress::Block)])
            .await
            .expect("load");
        assert_eq!(mock.calls().len(), 2);
        apply(&mock, &layout, &[]).await.expect("clear");
        assert!(
            !layout
                .nft_conf
                .with_file_name("nftables-egress.conf")
                .exists()
        );
    }
}
