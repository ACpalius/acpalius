//! Server health: what the server is doing right now, what it is, and whether
//! its address is on a mail or abuse blocklist.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use acpalius_core::acme::ACME_STAGING_SETTING;
use acpalius_core::db::{config, panel};
use acpalius_core::metrics::MetricRange;
use axum::extract::{Query, State};
use axum::http::HeaderMap;

use super::instance::{Row, rows};
use super::{Frame, Outcome, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::i18n::Texts;
use crate::state::AppState;
use crate::ui::dashboard::{System, system as read_system};
use crate::ui::{Page, render};

page!("web/admin/server.html" ServerTemplate {
    system: Option<System>,
    rows: Option<Vec<Row>>,
    ranges: &'static [MetricRange],
    about: About,
    lists: Vec<Blocklist>
});

/// What the summary card does not already say.
pub(super) struct About {
    pub sites: usize,
    /// Certificates come from Let's Encrypt's test service.
    pub staging: bool,
    pub free: String,
    pub used_pct: u64,
    /// The address blocklists judge: a public IPv4.
    pub address: Option<Ipv4Addr>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Verdict {
    NotAsked,
    Clean,
    Listed,
    /// The list did not answer this server, so it says nothing.
    Unknown,
    /// The list no longer exists.
    Closed,
}

pub(super) struct Blocklist {
    pub name: &'static str,
    /// The DNS zone that can be asked; empty when there is none.
    zone: &'static str,
    pub url: String,
    pub verdict: Verdict,
}

impl Blocklist {
    /// The badge's colour; empty while nothing has been asked.
    fn tone(&self) -> &'static str {
        match self.verdict {
            Verdict::NotAsked => "",
            Verdict::Clean => "ok",
            Verdict::Listed => "err",
            Verdict::Unknown => "warn",
            Verdict::Closed => "off",
        }
    }

    fn label(&self, t: &'static Texts) -> &'static str {
        match self.verdict {
            Verdict::NotAsked => "",
            Verdict::Clean => t.reputation_clean,
            Verdict::Listed => t.reputation_listed,
            Verdict::Unknown => t.reputation_unknown,
            Verdict::Closed => t.reputation_closed,
        }
    }
}

fn lists(address: Option<Ipv4Addr>) -> Vec<Blocklist> {
    let ip = address.map(|a| a.to_string()).unwrap_or_default();
    [
        (
            "Spamhaus",
            "zen.spamhaus.org",
            "https://check.spamhaus.org/results?query=",
        ),
        (
            "SpamCop",
            "bl.spamcop.net",
            "https://www.spamcop.net/w3m?action=checkblock&ip=",
        ),
        (
            "Barracuda",
            "b.barracudacentral.org",
            "https://www.barracudacentral.org/lookups/lookup-reputation?lookup_entry=",
        ),
        ("SORBS", "", ""),
        (
            "JustSpam",
            "dnsbl.justspam.org",
            "https://www.justspam.org/check-an-ip?ip=",
        ),
        (
            "MXToolbox",
            "",
            "https://mxtoolbox.com/SuperTool.aspx?run=toolpage&action=blacklist%3a",
        ),
    ]
    .into_iter()
    .map(|(name, zone, link)| Blocklist {
        name,
        zone,
        url: if link.is_empty() {
            String::new()
        } else {
            format!("{link}{ip}")
        },
        verdict: if name == "SORBS" {
            Verdict::Closed
        } else {
            Verdict::NotAsked
        },
    })
    .collect()
}

/// A public address: a blocklist knows nothing of a private one.
fn public(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_unspecified()
        || (a == 100 && (64..128).contains(&b)))
}

fn question(address: Ipv4Addr, zone: &str) -> String {
    let [a, b, c, d] = address.octets();
    format!("{d}.{c}.{b}.{a}.{zone}.")
}

/// `127.0.0.x` means listed. `127.255.255.x` is how a list says it will not
/// answer this resolver.
fn listed(answers: &[IpAddr]) -> bool {
    answers.iter().any(|answer| match answer {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 127 && b == 0
        }
        IpAddr::V6(_) => false,
    })
}

async fn answers(name: String) -> Vec<IpAddr> {
    match tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((name, 0))).await {
        Ok(Ok(found)) => found.map(|socket| socket.ip()).collect(),
        _ => Vec::new(),
    }
}

async fn ask_list(address: Ipv4Addr, zone: &'static str) -> Verdict {
    // Every list holds 127.0.0.2 for testing: if that is not answered, a "no"
    // about our own address would mean nothing.
    let (test, own) = tokio::join!(
        answers(question(Ipv4Addr::new(127, 0, 0, 2), zone)),
        answers(question(address, zone)),
    );
    if listed(&own) {
        Verdict::Listed
    } else if listed(&test) && own.is_empty() {
        Verdict::Clean
    } else {
        Verdict::Unknown
    }
}

async fn about(state: &AppState, system: Option<&System>) -> Result<About, crate::error::AppError> {
    let info = system.map(|system| &system.info);
    Ok(About {
        sites: panel::list_sites(&state.pool).await?.len(),
        staging: config::setting(&state.pool, ACME_STAGING_SETTING)
            .await?
            .as_deref()
            == Some("1"),
        free: crate::ui::dashboard::size(info.map_or(0, |i| i.ram_free_mb)),
        used_pct: info
            .filter(|i| i.disk_total_mb > 0)
            .map_or(0, |i| i.disk_used_mb * 100 / i.disk_total_mb),
        address: info
            .and_then(|i| i.ipv4.as_deref()?.parse().ok())
            .filter(|address| public(*address)),
    })
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let t = crate::i18n::from_request(&headers);
    let system = read_system(&state, t).await;
    let rows = rows(&state, t).await?;
    let about = about(&state, system.as_ref()).await?;
    let lists = lists(about.address);
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&ServerTemplate::of(
        frame,
        "server",
        system,
        rows,
        &MetricRange::ALL,
        about,
        lists,
    ))
}

#[derive(serde::Deserialize)]
pub(super) struct Nothing {}

/// Asks the blocklists about the server's address and shows what they said.
pub(super) async fn reputation(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<Nothing>,
) -> Page {
    let t = crate::i18n::from_request(&headers);
    let system = read_system(&state, t).await;
    let rows = rows(&state, t).await?;
    let about = about(&state, system.as_ref()).await?;
    let mut lists = lists(about.address);
    if let Some(address) = about.address {
        let mut asked = tokio::task::JoinSet::new();
        for (number, list) in lists.iter().enumerate() {
            let zone = list.zone;
            if !zone.is_empty() {
                asked.spawn(async move { (number, ask_list(address, zone).await) });
            }
        }
        while let Some(done) = asked.join_next().await {
            if let Ok((number, verdict)) = done {
                lists[number].verdict = verdict;
            }
        }
        audit::record(
            &state,
            request.user.username.as_str(),
            "server.reputation",
            &address.to_string(),
            true,
        )
        .await;
    }
    let frame = Frame::new(&state, &headers, request.user, &Outcome::default()).await;
    render(&ServerTemplate::of(
        frame,
        "server",
        system,
        rows,
        &MetricRange::ALL,
        about,
        lists,
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_blocklist_is_asked_and_read_the_way_they_are_written() {
        let address: Ipv4Addr = "203.0.113.54".parse().unwrap();
        assert_eq!(
            question(address, "bl.spamcop.net"),
            "54.113.0.203.bl.spamcop.net."
        );
        assert!(listed(&["127.0.0.2".parse().unwrap()]));
        assert!(!listed(&["127.255.255.254".parse().unwrap()]));
        assert!(!listed(&[]));
        assert!(public(address));
        for private in ["10.0.0.1", "192.168.1.4", "100.64.0.1", "127.0.0.1"] {
            assert!(!public(private.parse().unwrap()), "{private}");
        }
    }
}
