//! "Do these next" on the dashboard: the few things that make a server safe to
//! leave running, each with the page that does it. An item disappears once it
//! is done, and with all done there is no card.

use acpalius_core::admin::{FIREWALL_SETTING, PANEL_DOMAIN_SETTING};
use acpalius_core::db::accounts::Account;
use acpalius_core::db::{DbError, SqlitePool, backup, config};
use acpalius_core::models::Site;

use crate::i18n::Texts;

pub(super) struct Advice {
    pub text: &'static str,
    pub href: &'static str,
}

pub(super) async fn advice(
    pool: &SqlitePool,
    t: &'static Texts,
    me: &str,
    accounts: &[Account],
    sites: &[Site],
) -> Result<Vec<Advice>, DbError> {
    let mut list = Vec::new();
    let mut add = |wanted: bool, text: &'static str, href: &'static str| {
        if wanted {
            list.push(Advice { text, href });
        }
    };
    let without_two_factor = accounts
        .iter()
        .any(|account| account.username.as_str() == me && !account.two_factor);
    add(
        without_two_factor,
        t.advice_two_factor,
        "/admin/security/two-factor",
    );
    add(
        config::setting(pool, PANEL_DOMAIN_SETTING)
            .await?
            .unwrap_or_default()
            .is_empty(),
        t.advice_panel_domain,
        "/admin/settings",
    );
    add(
        config::setting(pool, FIREWALL_SETTING).await?.as_deref() != Some("1"),
        t.advice_firewall,
        "/admin/security/firewall",
    );
    add(sites.is_empty(), t.advice_first_site, "/sites");
    if !sites.is_empty() {
        let scheduled = backup::scheduled(pool).await?.len();
        add(scheduled < sites.len(), t.advice_backups, "/admin/backups");
        let settings = backup::settings(pool).await?;
        add(
            settings.s3.is_none() && settings.r2.is_none(),
            t.advice_offsite,
            "/admin/backups",
        );
    }
    let mut notified = false;
    for channel in acpalius_core::admin::Channel::ALL {
        notified |= config::setting(pool, channel.setting()).await?.is_some();
    }
    add(!notified, t.advice_notify, "/admin/settings");
    Ok(list)
}
