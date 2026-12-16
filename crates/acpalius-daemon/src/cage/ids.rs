//! The numbers of site accounts. A number is given out once: were it used
//! again, the files a removed site left behind would belong to the next one.
//! The highest number given out is kept in `state.db`, in a range of its own
//! that `useradd` never picks from.

use std::fs;

use acpalius_core::db::config;
use sqlx::sqlite::SqlitePool;

use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::ApplyError;

/// Above the ranges of ordinary accounts, below the one systemd gives to
/// containers (524288).
const FIRST_ID: u32 = 400_000;
const LAST_ID: u32 = 524_287;
const SETTING: &str = "last_site_uid";

/// The highest number that owns something under the sites' root, so that
/// files of a removed site keep their number to themselves even if
/// `state.db` was restored from an older copy.
fn highest_owner(sites_root: &str) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(entries) = fs::read_dir(sites_root) else {
            return 0;
        };
        // A home belongs to root; what is in it belongs to the site.
        entries
            .filter_map(Result::ok)
            .filter_map(|home| fs::read_dir(home.path()).ok())
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.uid().max(meta.gid()))
            .filter(|id| (FIRST_ID..=LAST_ID).contains(id))
            .max()
            .unwrap_or(0)
    }
    #[cfg(not(unix))]
    {
        let _ = (sites_root, fs::read_dir::<&str>);
        0
    }
}

async fn taken<R: CommandRunner>(runner: &R, id: &str) -> Result<bool, ApplyError> {
    for database in ["passwd", "group"] {
        let output = runner.run("getent", &[database, id]).await?;
        if !output.stdout.trim().is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Sets the next free number aside, for the account and its group alike.
pub(crate) async fn reserve<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    pool: &SqlitePool,
) -> Result<u32, ApplyError> {
    let last = config::setting(pool, SETTING)
        .await?
        .and_then(|text| text.parse::<u32>().ok())
        .unwrap_or(0);
    let mut id = FIRST_ID
        .max(last.saturating_add(1))
        .max(highest_owner(&layout.sites_root).saturating_add(1));
    while id <= LAST_ID {
        if !taken(runner, &id.to_string()).await? {
            config::set_setting(pool, SETTING, &id.to_string()).await?;
            return Ok(id);
        }
        id += 1;
    }
    Err(ApplyError::CommandFailed {
        tool: "useradd".into(),
        output: "no number is left for another site account".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MockRunner, layout, pool};

    #[tokio::test]
    async fn a_number_is_never_given_out_twice() {
        let (dir, layout) = layout();
        let pool = pool(&dir).await;
        let runner = MockRunner::default();
        assert_eq!(reserve(&runner, &layout, &pool).await.unwrap(), 400_000);
        // Even though no account came of the first one.
        assert_eq!(reserve(&runner, &layout, &pool).await.unwrap(), 400_001);
    }

    #[tokio::test]
    async fn a_number_an_account_or_group_holds_is_passed_over() {
        let (dir, layout) = layout();
        let pool = pool(&dir).await;
        let runner = MockRunner::answering(&[
            ("getent passwd 400000", "a:x:400000:400000::/:/bin/false\n"),
            ("getent group 400001", "b:x:400001:\n"),
        ]);
        assert_eq!(reserve(&runner, &layout, &pool).await.unwrap(), 400_002);
    }

    #[tokio::test]
    async fn the_range_does_not_run_over() {
        let (dir, layout) = layout();
        let pool = pool(&dir).await;
        config::set_setting(&pool, SETTING, &LAST_ID.to_string())
            .await
            .unwrap();
        let runner = MockRunner::default();
        assert!(reserve(&runner, &layout, &pool).await.is_err());
    }
}
