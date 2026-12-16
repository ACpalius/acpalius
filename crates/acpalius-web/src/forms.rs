//! Input shared by the panel and the API, checked by the core validators.

use std::net::IpAddr;

use acpalius_core::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind};
use acpalius_core::validation::{DomainName, SiteUser, ValidationError};

/// Redis and Varnish arrive in a later phase, so they are always off.
pub fn new_site(
    domain: &str,
    framework: &str,
    php_version: &str,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
) -> Result<NewSite, ValidationError> {
    new_site_with_limits(
        domain,
        framework,
        php_version,
        memory_limit_mb,
        cpu_quota_pct,
        CageLimits::DEFAULT_DISK_GB,
        CageLimits::DEFAULT_MONTHLY_TRANSFER_GB,
    )
}

pub fn new_site_with_limits(
    domain: &str,
    framework: &str,
    php_version: &str,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
    disk_limit_gb: u32,
    monthly_transfer_gb: u32,
) -> Result<NewSite, ValidationError> {
    let domain = DomainName::parse(domain)?;
    Ok(NewSite {
        site_user: SiteUser::suggest(&domain),
        domain,
        framework: Framework::parse(framework)?,
        kind: SiteKind::Php,
        php_version: PhpVersion::parse(php_version)?,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::with_quotas(
            memory_limit_mb,
            cpu_quota_pct,
            disk_limit_gb,
            monthly_transfer_gb,
        )?,
        redis_enabled: false,
        varnish_enabled: false,
    })
}

/// Addresses separated by commas or white space.
pub fn address_list(input: &str) -> Result<Vec<IpAddr>, ValidationError> {
    input
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse()
                .map_err(|_| ValidationError::Unsupported("allowed_ips"))
        })
        .collect()
}
