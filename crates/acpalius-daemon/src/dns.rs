//! Cloudflare's DNS API for one person's token. The transport is a trait so
//! the logic around it can be tested without the network; errors never carry
//! the token.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use acpalius_core::cfssl::{CfSslMode, ChosenMode, OriginValidity};
use acpalius_core::dns::{
    CfId, DnsProblem, DnsRecord, DnsRecordInput, DnsView, Zone, within, zone_candidates,
};
use acpalius_core::validation::DomainName;
use serde_json::{Value, json};

const BASE: &str = "https://api.cloudflare.com/client/v4";
const TIMEOUT: Duration = Duration::from_secs(15);
/// More records than this under one site are not shown.
const MAX_RECORDS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

pub struct ApiRequest {
    pub method: Method,
    /// Below `/client/v4`, query included.
    pub path: String,
    pub body: Option<Value>,
}

pub struct ApiReply {
    pub status: u16,
    pub body: Value,
}

pub type Sent<'a> = Pin<Box<dyn Future<Output = Result<ApiReply, DnsProblem>> + Send + 'a>>;

pub trait Transport: Send + Sync {
    fn send<'a>(&'a self, token: &'a str, request: ApiRequest) -> Sent<'a>;
}

/// The real thing: HTTPS only, no redirects.
pub struct Http;

impl Transport for Http {
    fn send<'a>(&'a self, token: &'a str, request: ApiRequest) -> Sent<'a> {
        Box::pin(async move {
            let client = reqwest::Client::builder()
                .timeout(TIMEOUT)
                // A token may be limited to IPv4 addresses; Cloudflare sees the
                // address of the connection, so the connection is IPv4.
                .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| DnsProblem::Api)?;
            let url = format!("{BASE}{}", request.path);
            let builder = match request.method {
                Method::Get => client.get(url),
                Method::Post => client.post(url),
                Method::Put => client.put(url),
                Method::Patch => client.patch(url),
                Method::Delete => client.delete(url),
            };
            let builder = builder.bearer_auth(token);
            let builder = match request.body {
                Some(body) => builder.json(&body),
                None => builder,
            };
            let reply = builder.send().await.map_err(|error| {
                tracing::warn!(error = %error.without_url(), "Cloudflare could not be reached");
                DnsProblem::Api
            })?;
            let status = reply.status().as_u16();
            let body = reply.json().await.unwrap_or(Value::Null);
            Ok(ApiReply { status, body })
        })
    }
}

/// One person's view of Cloudflare.
pub struct Api<'a> {
    pub transport: &'a dyn Transport,
    pub token: &'a str,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// A record as Cloudflare prints it; anything odd is left out.
pub fn parse_record(value: &Value) -> Option<DnsRecord> {
    Some(DnsRecord {
        id: CfId::parse(value.get("id")?.as_str()?).ok()?,
        kind: text(value.get("type")?),
        name: text(value.get("name")?).to_ascii_lowercase(),
        content: text(value.get("content")?),
        ttl: u32::try_from(value.get("ttl")?.as_u64()?).ok()?,
        proxied: value
            .get("proxied")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        priority: value
            .get("priority")
            .and_then(Value::as_u64)
            .and_then(|priority| u16::try_from(priority).ok()),
    })
}

fn payload(record: &DnsRecordInput) -> Value {
    let mut body = json!({
        "type": record.kind.as_str(),
        "name": record.name,
        "content": record.content,
        "ttl": record.ttl,
    });
    if record.kind.can_proxy() {
        body["proxied"] = json!(record.proxied);
    }
    if let Some(priority) = record.priority {
        body["priority"] = json!(priority);
    }
    body
}

impl Api<'_> {
    pub(crate) async fn call(
        &self,
        method: Method,
        path: String,
        body: Option<Value>,
    ) -> Result<Value, DnsProblem> {
        let reply = self
            .transport
            .send(self.token, ApiRequest { method, path, body })
            .await?;
        // 401 is a token Cloudflare does not know; 403 is one it knows and
        // will not let do this: a permission it lacks, or an address it is
        // limited to.
        match reply.status {
            401 => return Err(DnsProblem::Token),
            403 => {
                tracing::warn!(errors = %reply.body["errors"], "Cloudflare refused the token for this");
                return Err(DnsProblem::Permission);
            }
            _ => {}
        }
        if (200..300).contains(&reply.status) && reply.body["success"] == true {
            return Ok(reply.body);
        }
        // What Cloudflare said goes to the log, not to the page.
        tracing::warn!(status = reply.status, errors = %reply.body["errors"], "Cloudflare refused");
        Err(DnsProblem::Api)
    }

    /// The zone that holds `domain`: its own, or the nearest one above.
    pub async fn find_zone(&self, domain: &DomainName) -> Result<Zone, DnsProblem> {
        for name in zone_candidates(domain) {
            let body = self
                .call(Method::Get, format!("/zones?name={name}&per_page=1"), None)
                .await?;
            let found = body["result"].as_array().and_then(|zones| zones.first());
            if let Some(zone) = found
                && let Ok(id) = CfId::parse(zone["id"].as_str().unwrap_or_default())
            {
                return Ok(Zone { id, name });
            }
        }
        Err(DnsProblem::NoZone)
    }

    pub async fn records(&self, zone: &Zone, domain: &DomainName) -> Result<DnsView, DnsProblem> {
        let path = format!(
            "/zones/{}/dns_records?per_page=100&name.endswith={}",
            zone.id,
            domain.as_str()
        );
        let body = self.call(Method::Get, path, None).await?;
        let mut records: Vec<DnsRecord> = body["result"]
            .as_array()
            .map(|found| found.iter().filter_map(parse_record).collect())
            .unwrap_or_default();
        // `endswith` also matches `evilshop.example.com`.
        records.retain(|record| within(&record.name, domain));
        records.truncate(MAX_RECORDS);
        records.sort_by(|a, b| (&a.name, &a.kind).cmp(&(&b.name, &b.kind)));
        Ok(DnsView {
            zone: zone.clone(),
            records,
        })
    }

    pub async fn record(&self, zone: &Zone, id: &CfId) -> Result<DnsRecord, DnsProblem> {
        let body = self
            .call(
                Method::Get,
                format!("/zones/{}/dns_records/{id}", zone.id),
                None,
            )
            .await?;
        parse_record(&body["result"]).ok_or(DnsProblem::Api)
    }

    pub async fn create(&self, zone: &Zone, record: &DnsRecordInput) -> Result<(), DnsProblem> {
        self.call(
            Method::Post,
            format!("/zones/{}/dns_records", zone.id),
            Some(payload(record)),
        )
        .await
        .map(drop)
    }

    pub async fn replace(
        &self,
        zone: &Zone,
        id: &CfId,
        record: &DnsRecordInput,
    ) -> Result<(), DnsProblem> {
        self.call(
            Method::Put,
            format!("/zones/{}/dns_records/{id}", zone.id),
            Some(payload(record)),
        )
        .await
        .map(drop)
    }

    pub async fn proxy(&self, zone: &Zone, id: &CfId, proxied: bool) -> Result<(), DnsProblem> {
        let mut body = json!({ "proxied": proxied });
        if proxied {
            body["ttl"] = json!(1);
        }
        self.call(
            Method::Patch,
            format!("/zones/{}/dns_records/{id}", zone.id),
            Some(body),
        )
        .await
        .map(drop)
    }

    /// The zone's encryption mode.
    pub async fn ssl_mode(&self, zone: &Zone) -> Result<CfSslMode, DnsProblem> {
        let body = self
            .call(
                Method::Get,
                format!("/zones/{}/settings/ssl", zone.id),
                None,
            )
            .await?;
        body["result"]["value"]
            .as_str()
            .and_then(CfSslMode::parse)
            .ok_or(DnsProblem::Api)
    }

    pub async fn set_ssl_mode(&self, zone: &Zone, mode: ChosenMode) -> Result<(), DnsProblem> {
        self.call(
            Method::Patch,
            format!("/zones/{}/settings/ssl", zone.id),
            Some(json!({ "value": mode.as_str() })),
        )
        .await
        .map(drop)
    }

    /// Asks the Origin CA to sign `csr` for `hostnames`; returns the PEM.
    pub async fn origin_certificate(
        &self,
        csr: &str,
        hostnames: &[String],
        validity: OriginValidity,
    ) -> Result<String, DnsProblem> {
        let body = self
            .call(
                Method::Post,
                "/certificates".to_owned(),
                Some(json!({
                    "hostnames": hostnames,
                    "requested_validity": validity.days(),
                    "request_type": "origin-ecc",
                    "csr": csr,
                })),
            )
            .await?;
        body["result"]["certificate"]
            .as_str()
            .map(str::to_owned)
            .ok_or(DnsProblem::Api)
    }

    pub async fn delete(&self, zone: &Zone, id: &CfId) -> Result<(), DnsProblem> {
        self.call(
            Method::Delete,
            format!("/zones/{}/dns_records/{id}", zone.id),
            None,
        )
        .await
        .map(drop)
    }
}

#[cfg(test)]
mod tests;
