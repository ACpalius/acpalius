//! Visits a site's pages through this server's own web server, so the static
//! cache holds them before the first visitor asks.

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;

use acpalius_core::db;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::validation::SiteId;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

const MOST_PAGES: usize = 2000;
const AT_ONCE: usize = 4;
/// A sitemap larger than this is the site's mistake, or an attempt to fill
/// the daemon's memory.
const MOST_BYTES: usize = 5 * 1024 * 1024;
/// The sites being warmed: a second press does not start a second round.
static WARMING: Mutex<Vec<SiteId>> = Mutex::new(Vec::new());
const SITEMAPS: [&str; 3] = ["/sitemap.xml", "/sitemap_index.xml", "/wp-sitemap.xml"];

/// The addresses a sitemap lists that belong to `domain`.
fn listed(xml: &str, domain: &str) -> Vec<String> {
    let www = format!("www.{domain}");
    xml.split("<loc>")
        .skip(1)
        .filter_map(|part| part.split_once("</loc>"))
        .map(|(url, _)| url.trim().replace("&amp;", "&"))
        .filter(|url| {
            reqwest::Url::parse(url).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.port().is_none()
                    && url
                        .host_str()
                        .is_some_and(|host| host == domain || host == www)
            })
        })
        .take(MOST_PAGES)
        .collect()
}

async fn text(client: &reqwest::Client, url: &str) -> Option<String> {
    let mut answer = client.get(url).send().await.ok()?;
    if !answer.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await.ok()? {
        if body.len() + chunk.len() > MOST_BYTES {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).ok()
}

async fn warm(domain: String) {
    let here = SocketAddr::from(([127, 0, 0, 1], 0));
    let client = reqwest::Client::builder()
        // It talks to this server only, whose certificate may be its own.
        .danger_accept_invalid_certs(true)
        .resolve(&domain, here)
        .resolve(&format!("www.{domain}"), here)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build();
    let Ok(client) = client else {
        return;
    };
    let secure = client
        .get(format!("https://{domain}/"))
        .send()
        .await
        .is_ok();
    let home = format!("{}://{domain}", if secure { "https" } else { "http" });

    let mut pages = vec![format!("{home}/")];
    for name in SITEMAPS {
        let Some(xml) = text(&client, &format!("{home}{name}")).await else {
            continue;
        };
        for url in listed(&xml, &domain) {
            // An index lists further sitemaps.
            if url.ends_with(".xml") {
                if let Some(inner) = text(&client, &url).await {
                    pages.extend(listed(&inner, &domain));
                }
            } else {
                pages.push(url);
            }
            if pages.len() >= MOST_PAGES {
                break;
            }
        }
        break;
    }
    pages.truncate(MOST_PAGES);
    let total = pages.len();

    let mut running = tokio::task::JoinSet::new();
    let mut failed = 0;
    let mut waiting = pages.into_iter();
    loop {
        while running.len() < AT_ONCE {
            let Some(url) = waiting.next() else { break };
            let client = client.clone();
            running.spawn(async move {
                client
                    .get(url)
                    .send()
                    .await
                    .is_ok_and(|answer| !answer.status().is_server_error())
            });
        }
        match running.join_next().await {
            Some(visited) => failed += usize::from(!visited.unwrap_or(false)),
            None => break,
        }
    }
    tracing::info!(%domain, total, failed, "page cache warmed");
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn warm_cache(&self, id: SiteId) -> Outcome {
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|e| internal("cache warming")(&e))?;
        let access = db::access::access(&self.pool, id)
            .await
            .map_err(|e| internal("cache warming")(&e))?;
        if access.page_cache_days == 0 {
            return Err((ErrorCode::Rejected, "the static cache is off".to_owned()));
        }
        let domain = site.domain.as_str().to_owned();
        let Ok(mut warming) = WARMING.lock() else {
            return Ok(DaemonResponse::Done);
        };
        if !warming.contains(&id) {
            warming.push(id);
            tokio::spawn(async move {
                warm(domain).await;
                if let Ok(mut warming) = WARMING.lock() {
                    warming.retain(|other| *other != id);
                }
            });
        }
        Ok(DaemonResponse::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::listed;

    #[test]
    fn only_the_sites_own_pages_are_visited() {
        let xml = "<url><loc> https://example.com/a?x=1&amp;y=2 </loc></url>\
                   <url><loc>https://www.example.com/b</loc></url>\
                   <url><loc>https://example.org/c</loc></url>\
                   <url><loc>https://example.com:6379/</loc></url>\
                   <url><loc>file:///etc/passwd</loc></url>";
        assert_eq!(
            listed(xml, "example.com"),
            ["https://example.com/a?x=1&y=2", "https://www.example.com/b"]
        );
    }
}
