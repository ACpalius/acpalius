//! Rotates the PHP logs inside the sites' `logs/` directories.
//!
//! Those directories belong to the site users, who could put a link where a
//! log should be. So root never opens anything in them: `logrotate` runs as
//! the site's own user, with a config only root can write, and its state file
//! sits in the same directory.

use std::collections::BTreeSet;
use std::fs;
use std::io;

use acpalius_core::models::{Site, SiteStatus};

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;

/// A log that grows past this is rotated before the day is over.
const MAX_SIZE: &str = "100M";
const KEEP: u32 = 7;
const STATE_FILE: &str = ".logrotate.state";

/// The files FPM and PHP write; the config names them one by one.
fn config(logs: &str) -> String {
    format!(
        "# Managed by ACpalius. Generated from state.db; manual changes are overwritten.\n\
         {logs}/php-fpm.log {logs}/php-error.log {{\n\
         \x20   daily\n\
         \x20   maxsize {MAX_SIZE}\n\
         \x20   rotate {KEEP}\n\
         \x20   missingok\n\
         \x20   notifempty\n\
         \x20   compress\n\
         \x20   delaycompress\n\
         \x20   dateext\n\
         \x20   # FPM keeps the file open; the copy is emptied instead of moved.\n\
         \x20   copytruncate\n\
         }}\n"
    )
}

/// Writes the config of every set up site and runs `logrotate` as its user.
/// Safe to call often: `logrotate` rotates only what is due.
pub async fn rotate<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    sites: &[Site],
) -> io::Result<()> {
    fs::create_dir_all(&layout.logrotate_dir)?;
    // A site that was never set up may carry somebody else's name.
    let set_up: Vec<&Site> = sites
        .iter()
        .filter(|site| matches!(site.status, SiteStatus::Active | SiteStatus::Suspended))
        .collect();
    let users: BTreeSet<String> = set_up
        .iter()
        .map(|site| format!("{}.conf", site.site_user.as_str()))
        .collect();
    for entry in fs::read_dir(&layout.logrotate_dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".conf") && !users.contains(&name) {
            fs::remove_file(entry.path())?;
        }
    }
    for site in set_up {
        let user = site.site_user.as_str();
        let logs = format!("{}/logs", layout.site_dir(&site.site_user));
        let path = layout.logrotate_dir.join(format!("{user}.conf"));
        let text = config(&logs);
        if fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            let staged = StagedFile::write(
                path.clone(),
                layout.logrotate_dir.join(format!("{user}.conf.tmp")),
                &text,
            )?;
            staged.commit()?.discard()?;
        }
        let state = format!("{logs}/{STATE_FILE}");
        let conf = path.display().to_string();
        match runner
            .run(
                "runuser",
                &["-u", user, "--", "logrotate", "-s", &state, &conf],
            )
            .await
        {
            Ok(output) if output.success => {}
            Ok(output) => {
                tracing::warn!(site_id = %site.id, error = output.stderr, "PHP log rotation failed");
            }
            Err(error) => {
                tracing::warn!(site_id = %site.id, %error, "PHP log rotation could not run")
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use acpalius_core::models::Framework;

    use super::*;
    use crate::testutil::{MockRunner, layout, site};

    fn active() -> Site {
        Site {
            status: SiteStatus::Active,
            ..site(Framework::Generic)
        }
    }

    #[tokio::test]
    async fn logrotate_runs_as_the_site_user_with_a_config_only_root_wrote() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        rotate(&runner, &layout, &[active()]).await.unwrap();

        let conf = layout.logrotate_dir.join("site_1.conf");
        let text = fs::read_to_string(&conf).unwrap();
        let logs = format!("{}/site_1/logs", layout.sites_root);
        for line in [
            format!("{logs}/php-fpm.log {logs}/php-error.log {{"),
            "    copytruncate".into(),
            "    rotate 7".into(),
            "    maxsize 100M".into(),
        ] {
            assert!(text.lines().any(|l| l == line), "{line}\n{text}");
        }
        assert_eq!(
            runner.calls(),
            vec![format!(
                "runuser -u site_1 -- logrotate -s {logs}/.logrotate.state {}",
                conf.display()
            )]
        );
    }

    #[tokio::test]
    async fn a_site_that_was_never_set_up_is_left_alone() {
        let (_dir, layout) = layout();
        let runner = MockRunner::default();
        let pending = site(Framework::Generic);
        rotate(&runner, &layout, &[pending]).await.unwrap();
        assert!(runner.calls().is_empty());
        assert!(!layout.logrotate_dir.join("site_1.conf").exists());
    }

    #[tokio::test]
    async fn the_config_of_a_removed_site_goes() {
        let (_dir, layout) = layout();
        fs::create_dir_all(&layout.logrotate_dir).unwrap();
        fs::write(layout.logrotate_dir.join("gone.conf"), "old").unwrap();
        let runner = MockRunner::default();
        rotate(&runner, &layout, &[active()]).await.unwrap();
        assert!(!layout.logrotate_dir.join("gone.conf").exists());
        assert!(layout.logrotate_dir.join("site_1.conf").exists());
    }

    #[tokio::test]
    async fn a_failing_logrotate_does_not_stop_the_rest() {
        let (_dir, layout) = layout();
        let runner = MockRunner::failing("logrotate");
        rotate(&runner, &layout, &[active()]).await.unwrap();
        assert_eq!(runner.calls().len(), 1);
    }
}
