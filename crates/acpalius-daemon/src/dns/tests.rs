use acpalius_core::dns::DnsType;

use super::*;
use crate::testutil::Script;

fn id(n: char) -> String {
    n.to_string().repeat(32)
}

fn ok(result: Value) -> (u16, Value) {
    (200, json!({ "success": true, "result": result }))
}

fn domain() -> DomainName {
    DomainName::parse("shop.example.com").unwrap()
}

fn zone() -> Zone {
    Zone {
        id: CfId::parse(&id('a')).unwrap(),
        name: "example.com".into(),
    }
}

#[tokio::test]
async fn the_zone_is_the_nearest_one_the_account_holds() {
    let script = Script::new(vec![ok(json!([])), ok(json!([{ "id": id('a') }]))]);
    let api = Api {
        transport: &script,
        token: "secret-token",
    };
    let found = api.find_zone(&domain()).await.unwrap();
    assert_eq!(found.name, "example.com");
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[0].1, "/zones?name=shop.example.com&per_page=1");
    assert_eq!(asked[1].1, "/zones?name=example.com&per_page=1");
    assert_eq!(asked[0].3, "secret-token");
}

#[tokio::test]
async fn a_domain_outside_the_account_has_no_zone() {
    let script = Script::new(vec![ok(json!([])), ok(json!([]))]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    assert_eq!(api.find_zone(&domain()).await, Err(DnsProblem::NoZone));
}

#[tokio::test]
async fn a_refused_token_and_an_api_error_are_told_apart() {
    for (status, expected) in [
        (403, DnsProblem::Permission),
        (401, DnsProblem::Token),
        (500, DnsProblem::Api),
    ] {
        let script = Script::new(vec![(status, json!({ "success": false, "errors": [] }))]);
        let api = Api {
            transport: &script,
            token: "t",
        };
        assert_eq!(api.find_zone(&domain()).await, Err(expected), "{status}");
    }
    let script = Script::new(vec![(
        200,
        json!({ "success": false, "errors": [{ "code": 81058 }] }),
    )]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    assert_eq!(api.find_zone(&domain()).await, Err(DnsProblem::Api));
}

#[tokio::test]
async fn only_the_records_of_the_site_are_listed() {
    let record = |n: char, name: &str, kind: &str| json!({ "id": id(n), "type": kind, "name": name, "content": "203.0.113.7", "ttl": 1, "proxied": true });
    let script = Script::new(vec![ok(json!([
        record('b', "www.shop.example.com", "A"),
        record('c', "evilshop.example.com", "A"),
        record('d', "shop.example.com", "A"),
        record('e', "example.com", "A"),
        { "id": "not-an-id", "type": "A", "name": "shop.example.com", "content": "1.1.1.1", "ttl": 1 },
    ]))]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    let view = api.records(&zone(), &domain()).await.unwrap();
    let names: Vec<&str> = view.records.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["shop.example.com", "www.shop.example.com"]);
    assert!(view.records.iter().all(|r| r.proxied));
    let asked = script.asked.lock().unwrap();
    assert!(asked[0].1.ends_with("name.endswith=shop.example.com"));
}

#[tokio::test]
async fn a_record_is_sent_as_cloudflare_expects_it() {
    let script = Script::new(vec![
        ok(json!({})),
        ok(json!({})),
        ok(json!({})),
        ok(json!({})),
    ]);
    let api = Api {
        transport: &script,
        token: "t",
    };
    let d = domain();
    let a = DnsRecordInput::new(&d, DnsType::A, "www", "203.0.113.7", 1, true, None).unwrap();
    let mx = DnsRecordInput::new(
        &d,
        DnsType::Mx,
        "@",
        "mail.example.org",
        300,
        false,
        Some(10),
    )
    .unwrap();
    let record_id = CfId::parse(&id('b')).unwrap();
    api.create(&zone(), &a).await.unwrap();
    api.replace(&zone(), &record_id, &mx).await.unwrap();
    api.proxy(&zone(), &record_id, true).await.unwrap();
    api.delete(&zone(), &record_id).await.unwrap();
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[0].0, Method::Post);
    assert_eq!(
        asked[0].2,
        Some(
            json!({ "type": "A", "name": "www.shop.example.com", "content": "203.0.113.7", "ttl": 1, "proxied": true })
        )
    );
    assert_eq!(asked[1].0, Method::Put);
    assert_eq!(
        asked[1].1,
        format!("/zones/{}/dns_records/{}", id('a'), id('b'))
    );
    assert_eq!(
        asked[1].2,
        Some(
            json!({ "type": "MX", "name": "shop.example.com", "content": "mail.example.org", "ttl": 300, "priority": 10 })
        )
    );
    assert_eq!(asked[2].2, Some(json!({ "proxied": true, "ttl": 1 })));
    assert_eq!(asked[3].0, Method::Delete);
}
