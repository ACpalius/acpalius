use acpalius_core::email::LocalPart;

use super::*;
use crate::testutil::Script;

fn id(n: char) -> String {
    n.to_string().repeat(32)
}

fn ok(result: Value) -> (u16, Value) {
    (200, json!({ "success": true, "result": result }))
}

fn domain() -> DomainName {
    DomainName::parse("example.com").unwrap()
}

fn zone() -> Zone {
    Zone {
        id: CfId::parse(&id('a')).unwrap(),
        name: "example.com".into(),
    }
}

fn rule_json(n: char, address: &str) -> Value {
    json!({
        "id": id(n), "name": "r", "enabled": true, "priority": 0,
        "matchers": [{ "type": "literal", "field": "to", "value": address }],
        "actions": [{ "type": "forward", "value": ["me@example.org"] }],
    })
}

#[test]
fn only_a_literal_address_of_the_domain_is_a_rule_of_the_site() {
    let d = domain();
    let mine = parse_rule(&rule_json('b', "Info@example.com"), &d).unwrap();
    assert_eq!(mine.local, "info");
    assert_eq!(mine.action, ActionView::Forward("me@example.org".into()));
    // Another domain, a subdomain, a lookalike, a pattern, a catch-all.
    for address in [
        "info@evil.org",
        "info@sub.example.com",
        "info@notexample.com",
    ] {
        assert_eq!(parse_rule(&rule_json('c', address), &d), None, "{address}");
    }
    let mut pattern = rule_json('d', "info@example.com");
    pattern["matchers"] = json!([{ "type": "all" }]);
    assert_eq!(parse_rule(&pattern, &d), None);
    let mut two = rule_json('e', "info@example.com");
    two["matchers"] = json!([
        { "type": "literal", "field": "to", "value": "info@example.com" },
        { "type": "literal", "field": "to", "value": "x@evil.org" },
    ]);
    assert_eq!(parse_rule(&two, &d), None);
    let mut from = rule_json('f', "info@example.com");
    from["matchers"][0]["field"] = json!("from");
    assert_eq!(parse_rule(&from, &d), None);
}

#[test]
fn actions_are_read_the_way_they_are_written() {
    assert_eq!(action_view(&json!([{ "type": "drop" }])), ActionView::Drop);
    assert_eq!(
        action_view(&json!([{ "type": "worker", "value": ["w"] }])),
        ActionView::Other
    );
    assert_eq!(
        action_view(&json!([{ "type": "forward", "value": ["a@b.c", "d@e.f"] }])),
        ActionView::Other
    );
    assert_eq!(action_view(&json!([])), ActionView::Other);
    assert_eq!(action_view(&Value::Null), ActionView::Other);
}

#[tokio::test]
async fn a_rule_is_written_with_a_matcher_the_daemon_made_itself() {
    let script = Script::new(vec![ok(json!({})), ok(json!({}))]);
    let api = Api {
        transport: &script,
        token: "tok",
    };
    let rule = EmailRuleInput::new(
        "Sales",
        "sales",
        Action::Forward(EmailAddress::parse("me@example.org").unwrap()),
        true,
    )
    .unwrap();
    api.create_email_rule(&zone(), &rule, &domain())
        .await
        .unwrap();
    api.replace_email_rule(&zone(), &CfId::parse(&id('b')).unwrap(), &rule, &domain())
        .await
        .unwrap();
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[0].0, Method::Post);
    assert_eq!(
        asked[0].1,
        format!("/zones/{}/email/routing/rules", id('a'))
    );
    let body = asked[0].2.clone().unwrap();
    assert_eq!(body["matchers"][0]["value"], "sales@example.com");
    assert_eq!(body["matchers"][0]["type"], "literal");
    assert_eq!(body["actions"][0]["value"][0], "me@example.org");
    assert_eq!(asked[1].0, Method::Put);
    assert_eq!(
        asked[1].1,
        format!("/zones/{}/email/routing/rules/{}", id('a'), id('b'))
    );
    assert!(asked.iter().all(|call| call.3 == "tok"));
}

#[tokio::test]
async fn the_rules_of_other_domains_are_not_listed() {
    let mut all = rule_json('d', "x@example.com");
    all["matchers"] = json!([{ "type": "all" }]);
    let script = Script::new(vec![ok(Value::Array(vec![
        rule_json('b', "info@example.com"),
        rule_json('c', "info@evil.org"),
        all,
    ]))]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    let rules = api.email_rules(&zone(), &domain()).await.unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].id.as_str(), id('b'));
}

#[tokio::test]
async fn a_single_rule_of_another_domain_is_foreign() {
    let script = Script::new(vec![ok(rule_json('b', "info@evil.org"))]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    let wanted = CfId::parse(&id('b')).unwrap();
    assert_eq!(
        api.email_rule(&zone(), &wanted, &domain()).await,
        Err(DnsProblem::Foreign)
    );
}

#[tokio::test]
async fn destinations_and_the_account_are_read_from_cloudflare() {
    let script = Script::new(vec![
        ok(json!({ "id": id('a'), "account": { "id": id('9') } })),
        ok(json!([
            { "id": id('1'), "email": "Me@Example.org", "verified": "2024-01-01T00:00:00Z" },
            { "tag": id('2'), "email": "new@example.org", "verified": null },
            { "id": "zz", "email": "bad@example.org" },
        ])),
    ]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    let account = api.account_of(&zone()).await.unwrap();
    assert_eq!(account.as_str(), id('9'));
    let found = api.destinations(&account).await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].email, "me@example.org");
    assert!(found[0].verified && !found[1].verified);
    let asked = script.asked.lock().unwrap();
    assert!(
        asked[1]
            .1
            .starts_with(&format!("/accounts/{}/email/routing/addresses", id('9')))
    );
}

#[tokio::test]
async fn routing_is_switched_with_the_enable_and_disable_calls() {
    let script = Script::new(vec![
        ok(json!({})),
        ok(json!({})),
        ok(json!({ "enabled": true, "status": "ready" })),
    ]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    api.set_email_routing(&zone(), true).await.unwrap();
    api.set_email_routing(&zone(), false).await.unwrap();
    assert_eq!(
        api.email_status(&zone()).await.unwrap(),
        (true, "ready".to_owned())
    );
    let asked = script.asked.lock().unwrap();
    assert!(asked[0].1.ends_with("/email/routing/enable"));
    assert!(asked[1].1.ends_with("/email/routing/disable"));
}

#[tokio::test]
async fn the_catch_all_is_replaced_whole_and_stays_a_catch_all() {
    let script = Script::new(vec![ok(json!({}))]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    api.set_catch_all(
        &zone(),
        &CatchAllInput {
            action: Action::Drop,
            enabled: true,
        },
    )
    .await
    .unwrap();
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[0].0, Method::Put);
    assert!(asked[0].1.ends_with("/email/routing/rules/catch_all"));
    let body = asked[0].2.clone().unwrap();
    assert_eq!(body["matchers"], json!([{ "type": "all" }]));
    assert_eq!(body["actions"], json!([{ "type": "drop" }]));
    let _ = LocalPart::parse("x");
}
