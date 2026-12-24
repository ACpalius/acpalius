//! Counts per-site HTTP transfer from OpenResty's root-owned access logs.

use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use acpalius_core::db::{self, DbError, panel, traffic as usage};
use acpalius_core::models::Site;

use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, VhostWriter};

const GIB: u64 = 1_073_741_824;
const MAX_LOG_BYTES_PER_SITE_PER_ROUND: u64 = 1_048_576;
/// Chunks of that size read in one round, so a busy site is not counted late.
const MAX_CHUNKS_PER_ROUND: u32 = 64;

#[derive(Debug, thiserror::Error)]
pub enum TrafficError {
    #[error(transparent)]
    Database(#[from] DbError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    OpenResty(#[from] ApplyError),
    #[error("the stored site transfer counter is invalid")]
    InvalidCounter,
}

struct Increment {
    bytes: u64,
    next_offset: u64,
    identity: String,
}

fn file_identity(metadata: &Metadata) -> Result<String, io::Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        Ok(format!("{}:{:?}", metadata.len(), metadata.modified()?))
    }
}

fn parse_chunk(chunk: &[u8], month: &str) -> (u64, usize) {
    let complete = chunk
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    let mut bytes = 0_u64;
    for raw in chunk[..complete].split(|byte| *byte == b'\n') {
        if raw.is_empty() {
            continue;
        }
        // A line that cannot be read is skipped: stopping at it would stop the
        // counting of this site for good.
        let Some((timestamp, received, sent)) = record(raw) else {
            tracing::warn!("an access-log record did not match the transfer format");
            continue;
        };
        if timestamp.starts_with(month) {
            bytes = bytes.saturating_add(received).saturating_add(sent);
        }
    }
    (bytes, complete)
}

/// Time, bytes received and bytes sent.
fn record(raw: &[u8]) -> Option<(&str, u64, u64)> {
    let mut fields = std::str::from_utf8(raw).ok()?.split_whitespace();
    let timestamp = fields.next()?;
    let received = fields.next()?.parse().ok()?;
    let sent = fields.next()?.parse().ok()?;
    Some((timestamp, received, sent))
}

fn read_increment(
    path: &Path,
    month: &str,
    previous_offset: i64,
    previous_identity: &str,
) -> Result<Increment, TrafficError> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Increment {
                bytes: 0,
                next_offset: 0,
                identity: String::new(),
            });
        }
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    let identity = file_identity(&metadata)?;
    let offset = if previous_identity == identity
        && previous_offset >= 0
        && u64::try_from(previous_offset).is_ok_and(|value| value <= metadata.len())
    {
        u64::try_from(previous_offset).map_err(|_| TrafficError::InvalidCounter)?
    } else {
        0
    };
    file.seek(SeekFrom::Start(offset))?;
    let mut chunk = Vec::new();
    file.take(MAX_LOG_BYTES_PER_SITE_PER_ROUND)
        .read_to_end(&mut chunk)?;
    let (bytes, complete) = parse_chunk(&chunk, month);
    let next_offset = offset
        .checked_add(u64::try_from(complete).map_err(|_| TrafficError::InvalidCounter)?)
        .ok_or(TrafficError::InvalidCounter)?;
    Ok(Increment {
        bytes,
        next_offset,
        identity,
    })
}

/// The next records after what was counted. When logrotate has renamed the log
/// that was being read, its remaining lines come first; `delaycompress` keeps
/// that file readable until the next rotation.
fn read_next(
    path: &Path,
    month: &str,
    offset: i64,
    identity: &str,
) -> Result<Increment, TrafficError> {
    let mut rotated = path.as_os_str().to_owned();
    rotated.push(".1");
    let rotated = Path::new(&rotated);
    let renamed = !identity.is_empty()
        && match rotated.metadata() {
            Ok(metadata) => file_identity(&metadata)? == identity,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        };
    if renamed {
        let rest = read_increment(rotated, month, offset, identity)?;
        if u64::try_from(offset).is_ok_and(|read| rest.next_offset > read) {
            return Ok(rest);
        }
    }
    read_increment(path, month, offset, identity)
}

async fn update_site(
    pool: &db::SqlitePool,
    layout: &Layout,
    site: &Site,
    month: &str,
) -> Result<bool, TrafficError> {
    let previous = usage::usage_state(pool, site.id).await?;
    let old_month_bytes = match &previous {
        Some(state) if state.month == month => {
            u64::try_from(state.bytes_used).map_err(|_| TrafficError::InvalidCounter)?
        }
        _ => 0,
    };
    let path = Path::new(&layout.web_log_dir(site.id)).join("quota.log");
    let (previous_offset, previous_identity) = previous.as_ref().map_or((0, ""), |state| {
        (state.log_offset, state.log_identity.as_str())
    });
    let mut increment = read_next(&path, month, previous_offset, previous_identity)?;
    for _ in 1..MAX_CHUNKS_PER_ROUND {
        let read =
            i64::try_from(increment.next_offset).map_err(|_| TrafficError::InvalidCounter)?;
        let more = read_next(&path, month, read, &increment.identity)?;
        if more.identity == increment.identity && more.next_offset <= increment.next_offset {
            break;
        }
        increment = Increment {
            bytes: increment.bytes.saturating_add(more.bytes),
            ..more
        };
    }
    let total = old_month_bytes.saturating_add(increment.bytes);
    let bytes_used =
        i64::try_from(total.min(i64::MAX as u64)).map_err(|_| TrafficError::InvalidCounter)?;
    let log_offset =
        i64::try_from(increment.next_offset).map_err(|_| TrafficError::InvalidCounter)?;
    let updated = usage::TrafficUsageState {
        month: month.to_owned(),
        bytes_used,
        log_offset,
        log_identity: increment.identity,
    };
    if previous.as_ref() != Some(&updated) {
        usage::set_usage_state(pool, site.id, &updated).await?;
    }
    let limit_bytes = u64::from(site.limits.monthly_transfer_gb()) * GIB;
    Ok(total >= limit_bytes)
}
pub async fn enforce<R: CommandRunner>(
    pool: &db::SqlitePool,
    layout: &Layout,
    vhosts: &VhostWriter<R>,
) -> Result<(), TrafficError> {
    let month = usage::current_month(pool).await?;
    let sites = panel::list_sites(pool).await?;
    let mut blocked = Vec::new();
    for site in &sites {
        // One site's broken log must not lift or delay another's limit.
        let over = match update_site(pool, layout, site, &month).await {
            Ok(over) => over,
            Err(error) => {
                tracing::warn!(site_id = %site.id, %error, "transfer not counted");
                usage::usage_state(pool, site.id)
                    .await?
                    .is_some_and(|state| {
                        state.month == month
                            && u64::try_from(state.bytes_used).is_ok_and(|used| {
                                used >= u64::from(site.limits.monthly_transfer_gb()) * GIB
                            })
                    })
            }
        };
        if over {
            blocked.push(site.domain.as_str().to_owned());
        }
    }
    blocked.sort_unstable();
    let map = blocked
        .iter()
        .map(|domain| format!("{domain} 1;\n"))
        .collect::<String>();
    vhosts.apply_site_limits_map(&map).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use acpalius_core::models::{
        CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind,
    };
    use acpalius_core::validation::{DomainName, SiteUser};

    use crate::testutil::{MockRunner, layout};
    use crate::webserver::VhostWriter;

    #[test]
    fn counts_only_complete_records_from_the_current_month() {
        let chunk = b"2026-03-01T00:00:00+00:00 10 90\n\
                      2026-02-28T23:59:59+00:00 20 80\n\
                      2026-03-01T00:00:01+00:00 5 45";
        let (bytes, complete) = parse_chunk(chunk, "2026-03");
        assert_eq!(bytes, 100);
        assert_eq!(
            complete,
            chunk.len() - b"2026-03-01T00:00:01+00:00 5 45".len()
        );
    }

    #[test]
    fn skips_unexpected_log_records() {
        let chunk = b"bad log row\n2026-03-01T00:00:00+00:00 1 2\n";
        assert_eq!(parse_chunk(chunk, "2026-03"), (3, chunk.len()));
    }

    // Unix only: elsewhere a file has no identity that survives a rename.
    #[cfg(unix)]
    #[test]
    fn lines_written_before_a_rotation_are_still_counted() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("quota.log");
        let line = |bytes: u64| format!("2026-03-01T00:00:00+00:00 {bytes} 0\n");
        std::fs::write(&log, line(1)).unwrap();
        let first = read_next(&log, "2026-03", 0, "").unwrap();
        assert_eq!(first.bytes, 1);

        // Written after the last round, then rotated away.
        std::fs::write(&log, line(1) + &line(20)).unwrap();
        std::fs::rename(&log, dir.path().join("quota.log.1")).unwrap();
        std::fs::write(&log, line(300)).unwrap();

        let rest = read_next(&log, "2026-03", first.next_offset as i64, &first.identity).unwrap();
        assert_eq!(rest.bytes, 20);
        let new = read_next(&log, "2026-03", rest.next_offset as i64, &rest.identity).unwrap();
        assert_eq!(new.bytes, 300);
        let idle = read_next(&log, "2026-03", new.next_offset as i64, &new.identity).unwrap();
        assert_eq!(idle.bytes, 0);
    }

    #[tokio::test]
    async fn monthly_limit_blocks_a_host_and_does_not_count_the_same_log_twice() {
        let database_dir = tempfile::tempdir().unwrap();
        let pool = db::connect(&database_dir.path().join("state.db"))
            .await
            .unwrap();
        let site = NewSite {
            domain: DomainName::parse("app.example.com").unwrap(),
            site_user: SiteUser::parse("app").unwrap(),
            framework: Framework::Generic,
            kind: SiteKind::Php,
            php_version: PhpVersion::Php83,
            runtime_mode: RuntimeMode::Fpm,
            limits: CageLimits::with_quotas(512, 100, 10, 1).unwrap(),
            redis_enabled: false,
            varnish_enabled: false,
        };
        let (site_id, _) = panel::create_site(&pool, &site).await.unwrap();
        let month = usage::current_month(&pool).await.unwrap();
        let (_dir, layout) = layout();
        let log_dir = layout.web_log_dir(site_id);
        std::fs::create_dir_all(&log_dir).unwrap();
        std::fs::write(
            Path::new(&log_dir).join("quota.log"),
            format!("{month}-01T00:00:00+00:00 1073741824 0\n"),
        )
        .unwrap();
        let runner = Arc::new(MockRunner::default());
        let vhosts = VhostWriter::new(Arc::new(layout.clone()), runner.clone());

        enforce(&pool, &layout, &vhosts).await.unwrap();

        let state = usage::usage_state(&pool, site_id).await.unwrap().unwrap();
        assert_eq!(state.bytes_used, i64::try_from(GIB).unwrap());
        assert_eq!(
            std::fs::read_to_string(&layout.site_limits_map).unwrap(),
            "app.example.com 1;\n"
        );
        enforce(&pool, &layout, &vhosts).await.unwrap();
        assert_eq!(runner.calls().len(), 2);
    }
}
