//! Input shared by the panel and the API, checked by the core validators.

use std::net::IpAddr;

use acpalius_core::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode};
use acpalius_core::validation::{DomainName, ValidationError};

/// Redis and Varnish arrive in a later phase, so they are always off.
pub fn new_site(
    domain: &str,
    framework: &str,
    php_version: &str,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
) -> Result<NewSite, ValidationError> {
    Ok(NewSite {
        domain: DomainName::parse(domain)?,
        framework: Framework::parse(framework)?,
        php_version: PhpVersion::parse(php_version)?,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(memory_limit_mb, cpu_quota_pct)?,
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
