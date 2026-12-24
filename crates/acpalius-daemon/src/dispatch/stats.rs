//! What a site's dashboard shows that costs a little to find out: the size of
//! its files and of its databases. Read only; nothing here takes the gate.

use std::time::{Duration, Instant};

use acpalius_core::db::{self, services};
use acpalius_core::ipc::DaemonResponse;
use acpalius_core::metrics::{DatabaseSize, SiteStats};
use acpalius_core::models::DbEngine;
use acpalius_core::validation::SiteId;

use super::{Dispatcher, Failure};
use crate::system::CommandRunner;

/// Counting a big site's files takes a while; a fresh reading is not needed
/// every time the page is opened.
const KEEP: Duration = Duration::from_secs(120);
/// Asked to measure again, a reading younger than this is still the answer.
const FRESH_GAP: Duration = Duration::from_secs(10);
/// How many sites may be counted at once.
pub(super) const AT_ONCE: usize = 2;

/// The size a `du -sb` line starts with.
fn du_bytes(output: &str) -> Option<u64> {
    output.split_whitespace().next()?.parse().ok()
}

/// The one number a size query printed, in bytes.
fn first_number(output: &str) -> Option<u64> {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .parse()
        .ok()
}

fn megabytes(bytes: u64) -> f32 {
    (bytes as f64 / 1_048_576.0) as f32
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn site_stats(
        &self,
        id: SiteId,
        fresh: bool,
    ) -> Result<DaemonResponse, Failure> {
        let keep = if fresh { FRESH_GAP } else { KEEP };
        if let Ok(cache) = self.stats_cache.lock()
            && let Some((at, stats)) = cache.get(&id)
            && at.elapsed() < keep
        {
            return Ok(DaemonResponse::SiteStats {
                stats: stats.clone(),
            });
        }
        let site = db::get_site(&self.pool, id).await?;
        // Inside the site's own directory, so it is read as the site user.
        let home = self.layout.site_dir(&site.site_user);
        // A walk over a big site must not slow the others down, and a request
        // that waited would hold one of the daemon's connections meanwhile.
        let Ok(permit) = self.counting.try_acquire() else {
            let stats = self
                .stats_cache
                .lock()
                .ok()
                .and_then(|cache| cache.get(&id).map(|(_, stats)| stats.clone()))
                .unwrap_or_else(|| SiteStats {
                    disk_mb: None,
                    databases: Vec::new(),
                });
            return Ok(DaemonResponse::SiteStats { stats });
        };
        let user = site.site_user.as_str();
        let du = [
            "-u", user, "--", "nice", "-n", "19", "ionice", "-c", "3", "du", "-sb", &home,
        ];
        let disk = match self.runner.run("runuser", &du).await {
            Ok(output) if output.success => du_bytes(&output.stdout).map(|bytes| bytes >> 20),
            _ => None,
        };
        drop(permit);

        let mut databases = Vec::new();
        for database in services::list_databases(&self.pool, id).await? {
            let name = database.name.as_str();
            // The names are checked types whose alphabet cannot close a string.
            let bytes = match database.engine() {
                DbEngine::Mariadb => {
                    let sql = format!(
                        "SELECT COALESCE(SUM(data_length + index_length), 0) \
                         FROM information_schema.tables WHERE table_schema = '{name}';\n"
                    );
                    self.runner
                        .run_input("mariadb", &["--protocol=socket", "--batch", "-N"], &sql)
                        .await
                }
                DbEngine::Postgresql => {
                    let sql = format!("SELECT pg_database_size('{name}');\n");
                    self.runner
                        .run_input(
                            "runuser",
                            &[
                                "-u", "postgres", "--", "psql", "-X", "-q", "-A", "-t", "-d",
                                "postgres",
                            ],
                            &sql,
                        )
                        .await
                }
            };
            let bytes = match bytes {
                Ok(output) if output.success => first_number(&output.stdout),
                _ => None,
            };
            databases.push(DatabaseSize {
                name: name.to_owned(),
                engine: database.engine(),
                size_mb: bytes.map(megabytes),
            });
        }

        let stats = SiteStats {
            disk_mb: disk,
            databases,
        };
        if let Ok(mut cache) = self.stats_cache.lock() {
            cache.insert(id, (Instant::now(), stats.clone()));
        }
        Ok(DaemonResponse::SiteStats { stats })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_are_read_from_the_tools_output() {
        assert_eq!(du_bytes("52428800\t/home/site_1\n"), Some(52_428_800));
        assert_eq!(du_bytes("du: cannot read\n"), None);
        assert_eq!(first_number("\n2097152\n"), Some(2_097_152));
        assert_eq!(first_number("ERROR 1045\n"), None);
        assert_eq!(megabytes(5 * 1_048_576), 5.0);
    }
}
