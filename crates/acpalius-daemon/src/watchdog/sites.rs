//! What a site's owner should hear of before the site suffers: its disk, its
//! monthly transfer and its certificate. Each step is told once.

use std::collections::HashMap;

use acpalius_core::db::events::Severity;
use acpalius_core::db::{certificates, panel, traffic};
use acpalius_core::models::{Site, SiteStatus};

use super::Watchdog;
use crate::cage;
use crate::system::CommandRunner;

/// Percent of a limit from which the owner is warned.
const NEAR: u64 = 90;
/// A warning is over only below this, so a size that hovers is told once.
const CLEAR: u64 = 85;
/// Days before a certificate ends; an automatic renewal has failed for weeks then.
const EXPIRY_DAYS: i64 = 14;
const GIB: u64 = 1 << 30;

/// Used and hard limit, in KiB, of each user in `repquota -O csv`.
fn quota_usage(report: &str) -> HashMap<&str, (u64, u64)> {
    report
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(',').collect();
            let used = fields.get(3)?.parse().ok()?;
            let limit = fields.get(5)?.parse().ok()?;
            // A filesystem without a limit for this user says nothing.
            (limit > 0).then_some((fields[0], (used, limit)))
        })
        .collect()
}

fn percent(used: u64, limit: u64) -> u64 {
    used.saturating_mul(100).checked_div(limit).unwrap_or(0)
}

impl<R: CommandRunner> Watchdog<R> {
    pub(super) async fn check_sites(&self, now: u64) {
        let sites = match panel::list_sites(&self.pool).await {
            Ok(sites) => sites,
            Err(error) => {
                tracing::warn!(%error, "cannot look at the sites' limits");
                return;
            }
        };
        let report = if cage::quotas_active(&self.layout) && !sites.is_empty() {
            // Every filesystem with quotas: the sites' folder need not be a
            // mount point, which `repquota` would insist on.
            let args = ["-u", "-O", "csv", "-a"];
            match self.runner.run("repquota", &args).await {
                Ok(done) if done.success => done.stdout,
                _ => {
                    tracing::warn!("cannot read the disk quotas");
                    String::new()
                }
            }
        } else {
            String::new()
        };
        let disk = quota_usage(&report);
        let month = traffic::current_month(&self.pool).await.unwrap_or_default();
        for site in sites
            .iter()
            .filter(|site| site.status == SiteStatus::Active)
        {
            if let Some(&(used, limit)) = disk.get(site.site_user.as_str()) {
                self.check_disk_limit(site, percent(used, limit)).await;
            }
            self.check_transfer_limit(site, &month).await;
            self.check_certificate(site, i64::try_from(now).unwrap_or(i64::MAX))
                .await;
        }
    }

    async fn check_disk_limit(&self, site: &Site, pct: u64) {
        let key = format!("told_disk_{}", site.id);
        let stamp = match pct {
            100.. => "full",
            NEAR.. => "near",
            CLEAR.. => return,
            _ => "",
        };
        if !self.notifier.once(&key, stamp).await {
            return;
        }
        let gb = site.limits.disk_limit_gb();
        let (english, turkish) = if stamp == "full" {
            (
                format!("the disk limit of {gb} GB is reached; new files cannot be written"),
                format!("{gb} GB disk kotası doldu; yeni dosya yazılamıyor"),
            )
        } else {
            (
                format!("{pct}% of the {gb} GB disk limit is used"),
                format!("{gb} GB disk kotasının %{pct} kadarı dolu"),
            )
        };
        self.notifier
            .deliver_to_site(site.id, Severity::Warning, &english, &turkish)
            .await;
    }

    async fn check_transfer_limit(&self, site: &Site, month: &str) {
        let Ok(Some(state)) = traffic::usage_state(&self.pool, site.id).await else {
            return;
        };
        if state.month != month {
            return;
        }
        let gb = site.limits.monthly_transfer_gb();
        let pct = percent(
            u64::try_from(state.bytes_used).unwrap_or(0),
            u64::from(gb).saturating_mul(GIB),
        );
        let level = match pct {
            100.. => "full",
            NEAR.. => "near",
            _ => return,
        };
        let key = format!("told_transfer_{}", site.id);
        if !self.notifier.once(&key, &format!("{month}:{level}")).await {
            return;
        }
        let (english, turkish) = if level == "full" {
            (
                format!(
                    "the monthly transfer limit of {gb} GB is reached; the site is not served until next month or a higher limit"
                ),
                format!(
                    "aylık {gb} GB trafik kotası doldu; yeni aya ya da kota artırımına kadar site yayında değil"
                ),
            )
        } else {
            (
                format!("{pct}% of the monthly transfer limit of {gb} GB is used"),
                format!("aylık {gb} GB trafik kotasının %{pct} kadarı kullanıldı"),
            )
        };
        self.notifier
            .deliver_to_site(site.id, Severity::Warning, &english, &turkish)
            .await;
    }

    async fn check_certificate(&self, site: &Site, now: i64) {
        let Ok(Some(certificate)) = certificates::installed(&self.pool, site.id).await else {
            return;
        };
        let left = certificate.not_after.saturating_sub(now);
        let days = left.div_euclid(86_400);
        let stage = if left <= 0 {
            "expired"
        } else if days <= EXPIRY_DAYS {
            "soon"
        } else {
            return;
        };
        let key = format!("told_certificate_{}", site.id);
        let stamp = format!("{}:{stage}", certificate.fingerprint);
        if !self.notifier.once(&key, &stamp).await {
            return;
        }
        let (english, turkish) = if stage == "expired" {
            (
                "the SSL certificate has expired".to_owned(),
                "SSL sertifikasının süresi doldu".to_owned(),
            )
        } else {
            (
                format!("the SSL certificate expires in {days} day(s)"),
                format!("SSL sertifikasının bitmesine {days} gün kaldı"),
            )
        };
        self.notifier
            .deliver_to_site(site.id, Severity::Warning, &english, &turkish)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use acpalius_core::db::{self, events};

    use super::*;
    use crate::testutil::{MockRunner, layout};

    #[test]
    fn reads_the_quota_report() {
        let report = "User,BlockStatus,FileStatus,BlockUsed,BlockSoftLimit,BlockHardLimit\n\
                      site_1,ok,ok,950,1000,1000\n\
                      User,BlockStatus,FileStatus,BlockUsed,BlockSoftLimit,BlockHardLimit\n\
                      site_1,ok,ok,4,0,0\n";
        assert_eq!(quota_usage(report).get("site_1"), Some(&(950, 1000)));
        assert_eq!(quota_usage(report).len(), 1);
        assert_eq!(percent(950, 1000), 95);
        assert_eq!(percent(5, 0), 0);
    }

    #[tokio::test]
    async fn a_step_is_told_once_and_again_after_it_clears() {
        let (dir, layout) = layout();
        let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
        let watchdog = Watchdog::new(
            pool.clone(),
            Arc::new(layout),
            Arc::new(MockRunner::answering(&[])),
        );
        let site = crate::testutil::site(acpalius_core::models::Framework::Laravel);
        for pct in [95, 95, 87, 95, 100, 20, 95] {
            watchdog.check_disk_limit(&site, pct).await;
        }
        // near, full, near again after it cleared
        assert_eq!(events::latest(&pool, 10).await.unwrap().len(), 3);
    }
}
