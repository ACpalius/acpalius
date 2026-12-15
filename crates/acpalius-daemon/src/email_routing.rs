//! Cloudflare's Email Routing API for one person's token. Like the DNS calls
//! it goes through the `Transport` trait, so the logic around it is tested
//! without the network, and errors never carry the token.
//!
//! A rule is only ever read back as a rule of the site when its matcher is
//! exactly one literal address of the site's own domain; anything else (the
//! catch-all, a rule for another domain, a rule with a pattern) is not parsed
//! into an [`EmailRule`], so nothing here can be asked to change it.

use acpalius_core::admin::EmailAddress;
use acpalius_core::dns::{CfId, DnsProblem, Zone};
use acpalius_core::email::{
    Action, ActionView, CatchAllInput, CatchAllView, Destination, EmailRule, EmailRuleInput,
    MAX_RULES, local_in,
};
use acpalius_core::validation::DomainName;
use serde_json::{Value, json};

use crate::dns::{Api, Method};

const PAGE: usize = 50;
/// More destination addresses than this are not shown.
const MAX_DESTINATIONS: usize = 200;

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// Cloudflare names a rule's or address's id `id` or `tag`.
fn id_of(value: &Value) -> Option<CfId> {
    value
        .get("id")
        .or_else(|| value.get("tag"))
        .and_then(Value::as_str)
        .and_then(|id| CfId::parse(id).ok())
}

fn action_view(actions: &Value) -> ActionView {
    let list = actions.as_array().map(Vec::as_slice).unwrap_or_default();
    let [only] = list else {
        return ActionView::Other;
    };
    match only["type"].as_str() {
        Some("drop") => ActionView::Drop,
        Some("forward") => match only["value"].as_array().map(Vec::as_slice) {
            Some([to]) => ActionView::Forward(text(to)),
            _ => ActionView::Other,
        },
        _ => ActionView::Other,
    }
}

fn action_json(action: &Action) -> Value {
    match action {
        Action::Forward(to) => json!([{ "type": "forward", "value": [to.as_str()] }]),
        Action::Drop => json!([{ "type": "drop" }]),
    }
}

/// A rule of the site, or `None` for anything that is not one.
pub fn parse_rule(value: &Value, domain: &DomainName) -> Option<EmailRule> {
    let matchers = value.get("matchers")?.as_array()?;
    let [only] = matchers.as_slice() else {
        return None;
    };
    if only["type"] != "literal" || only["field"] != "to" {
        return None;
    }
    let local = local_in(only["value"].as_str()?, domain)?;
    Some(EmailRule {
        id: id_of(value)?,
        name: text(&value["name"]),
        enabled: value["enabled"].as_bool().unwrap_or(false),
        local,
        action: action_view(&value["actions"]),
    })
}

fn rule_body(rule: &EmailRuleInput, domain: &DomainName) -> Value {
    json!({
        "name": rule.name,
        "enabled": rule.enabled,
        "matchers": [{
            "type": "literal",
            "field": "to",
            "value": rule.local.address_in(domain),
        }],
        "actions": action_json(&rule.action),
    })
}

impl Api<'_> {
    /// The Cloudflare account the zone belongs to.
    pub async fn account_of(&self, zone: &Zone) -> Result<CfId, DnsProblem> {
        let body = self
            .call(Method::Get, format!("/zones/{}", zone.id), None)
            .await?;
        body["result"]["account"]["id"]
            .as_str()
            .and_then(|id| CfId::parse(id).ok())
            .ok_or(DnsProblem::Api)
    }

    /// Whether Email Routing is on for the zone, and Cloudflare's word on it.
    pub async fn email_status(&self, zone: &Zone) -> Result<(bool, String), DnsProblem> {
        let body = self
            .call(
                Method::Get,
                format!("/zones/{}/email/routing", zone.id),
                None,
            )
            .await?;
        let result = &body["result"];
        Ok((
            result["enabled"].as_bool().unwrap_or(false),
            text(&result["status"]),
        ))
    }

    pub async fn set_email_routing(&self, zone: &Zone, enabled: bool) -> Result<(), DnsProblem> {
        let verb = if enabled { "enable" } else { "disable" };
        self.call(
            Method::Post,
            format!("/zones/{}/email/routing/{verb}", zone.id),
            Some(json!({})),
        )
        .await
        .map(drop)
    }

    /// The rules of the zone that are about an address of `domain`.
    pub async fn email_rules(
        &self,
        zone: &Zone,
        domain: &DomainName,
    ) -> Result<Vec<EmailRule>, DnsProblem> {
        let mut rules = Vec::new();
        for page in 1..=MAX_RULES.div_ceil(PAGE) {
            let body = self
                .call(
                    Method::Get,
                    format!(
                        "/zones/{}/email/routing/rules?per_page={PAGE}&page={page}",
                        zone.id
                    ),
                    None,
                )
                .await?;
            let found = body["result"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            rules.extend(found.iter().filter_map(|rule| parse_rule(rule, domain)));
            if found.len() < PAGE {
                break;
            }
        }
        rules.sort_by(|a, b| a.local.cmp(&b.local));
        Ok(rules)
    }

    /// One rule, if it is a rule of the site; any other is `Foreign`.
    pub async fn email_rule(
        &self,
        zone: &Zone,
        id: &CfId,
        domain: &DomainName,
    ) -> Result<EmailRule, DnsProblem> {
        let body = self
            .call(
                Method::Get,
                format!("/zones/{}/email/routing/rules/{id}", zone.id),
                None,
            )
            .await?;
        parse_rule(&body["result"], domain).ok_or(DnsProblem::Foreign)
    }

    pub async fn create_email_rule(
        &self,
        zone: &Zone,
        rule: &EmailRuleInput,
        domain: &DomainName,
    ) -> Result<(), DnsProblem> {
        self.call(
            Method::Post,
            format!("/zones/{}/email/routing/rules", zone.id),
            Some(rule_body(rule, domain)),
        )
        .await
        .map(drop)
    }

    pub async fn replace_email_rule(
        &self,
        zone: &Zone,
        id: &CfId,
        rule: &EmailRuleInput,
        domain: &DomainName,
    ) -> Result<(), DnsProblem> {
        self.call(
            Method::Put,
            format!("/zones/{}/email/routing/rules/{id}", zone.id),
            Some(rule_body(rule, domain)),
        )
        .await
        .map(drop)
    }

    pub async fn delete_email_rule(&self, zone: &Zone, id: &CfId) -> Result<(), DnsProblem> {
        self.call(
            Method::Delete,
            format!("/zones/{}/email/routing/rules/{id}", zone.id),
            None,
        )
        .await
        .map(drop)
    }

    pub async fn catch_all(&self, zone: &Zone) -> Result<Option<CatchAllView>, DnsProblem> {
        let body = self
            .call(
                Method::Get,
                format!("/zones/{}/email/routing/rules/catch_all", zone.id),
                None,
            )
            .await?;
        let result = &body["result"];
        if result.is_null() {
            return Ok(None);
        }
        Ok(Some(CatchAllView {
            enabled: result["enabled"].as_bool().unwrap_or(false),
            action: action_view(&result["actions"]),
        }))
    }

    pub async fn set_catch_all(
        &self,
        zone: &Zone,
        catch_all: &CatchAllInput,
    ) -> Result<(), DnsProblem> {
        self.call(
            Method::Put,
            format!("/zones/{}/email/routing/rules/catch_all", zone.id),
            Some(json!({
                "name": "Catch-all",
                "enabled": catch_all.enabled,
                "matchers": [{ "type": "all" }],
                "actions": action_json(&catch_all.action),
            })),
        )
        .await
        .map(drop)
    }

    pub async fn destinations(&self, account: &CfId) -> Result<Vec<Destination>, DnsProblem> {
        let body = self
            .call(
                Method::Get,
                format!("/accounts/{account}/email/routing/addresses?per_page={PAGE}"),
                None,
            )
            .await?;
        let mut found: Vec<Destination> = body["result"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|address| {
                Some(Destination {
                    id: id_of(address)?,
                    email: text(&address["email"]).to_ascii_lowercase(),
                    verified: address["verified"]
                        .as_str()
                        .is_some_and(|at| !at.is_empty()),
                })
            })
            .collect();
        found.truncate(MAX_DESTINATIONS);
        found.sort_by(|a, b| a.email.cmp(&b.email));
        Ok(found)
    }

    pub async fn add_destination(
        &self,
        account: &CfId,
        address: &EmailAddress,
    ) -> Result<(), DnsProblem> {
        self.call(
            Method::Post,
            format!("/accounts/{account}/email/routing/addresses"),
            Some(json!({ "email": address.as_str() })),
        )
        .await
        .map(drop)
    }

    pub async fn delete_destination(&self, account: &CfId, id: &CfId) -> Result<(), DnsProblem> {
        self.call(
            Method::Delete,
            format!("/accounts/{account}/email/routing/addresses/{id}"),
            None,
        )
        .await
        .map(drop)
    }
}

#[cfg(test)]
mod tests;
