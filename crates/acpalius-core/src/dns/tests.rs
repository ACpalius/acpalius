use super::*;

fn domain() -> DomainName {
    DomainName::parse("shop.example.com").unwrap()
}

fn make(kind: DnsType, name: &str, content: &str) -> Result<DnsRecordInput, DnsProblem> {
    let priority = (kind == DnsType::Mx).then_some(10);
    DnsRecordInput::new(&domain(), kind, name, content, 1, false, priority)
}

#[test]
fn names_stay_inside_the_domain() {
    let d = domain();
    assert_eq!(full_name(&d, "@").unwrap(), "shop.example.com");
    assert_eq!(full_name(&d, "").unwrap(), "shop.example.com");
    assert_eq!(full_name(&d, "WWW").unwrap(), "www.shop.example.com");
    assert_eq!(full_name(&d, "a.b").unwrap(), "a.b.shop.example.com");
    assert_eq!(full_name(&d, "*").unwrap(), "*.shop.example.com");
    assert_eq!(
        full_name(&d, "mail.shop.example.com").unwrap(),
        "mail.shop.example.com"
    );
    // Anything else is a name below the domain, never beside it.
    for typed in ["example.com", "other.example.org", "evilshop.example.com"] {
        let name = full_name(&d, typed).unwrap();
        assert_eq!(name, format!("{typed}.shop.example.com"));
        assert!(within(&name, &d));
    }
    for bad in ["a..b", "-a", "a b", "a/b", "x.*", "www.shop.example.com."] {
        assert_eq!(full_name(&d, bad), Err(DnsProblem::Invalid), "{bad}");
    }
    assert!(within("shop.example.com", &d) && within("x.SHOP.example.com", &d));
    assert!(!within("eshop.example.com", &d) && !within("example.com", &d));
}

#[test]
fn content_is_checked_for_its_type() {
    assert!(make(DnsType::A, "@", "203.0.113.7").is_ok());
    assert!(make(DnsType::A, "@", "2001:db8::1").is_err());
    assert!(make(DnsType::A, "@", "999.1.1.1").is_err());
    assert!(make(DnsType::Aaaa, "@", "2001:db8::1").is_ok());
    assert!(make(DnsType::Aaaa, "@", "203.0.113.7").is_err());
    assert!(make(DnsType::Cname, "www", "shop.example.com").is_ok());
    assert!(make(DnsType::Cname, "www", "not a host").is_err());
    assert!(make(DnsType::Cname, "www", "www.shop.example.com").is_err());
    // A CNAME cannot sit at the apex of the site.
    assert!(make(DnsType::Cname, "@", "other.example.org").is_err());
    assert!(make(DnsType::Mx, "@", "mail.example.org").is_ok());
    assert!(make(DnsType::Txt, "@", "v=spf1 -all").is_ok());
    assert!(make(DnsType::Txt, "@", "").is_err());
    assert!(make(DnsType::Txt, "@", "line\nbreak").is_err());
    assert!(make(DnsType::Txt, "@", &"x".repeat(451)).is_err());
}

#[test]
fn ttl_proxy_and_priority_follow_their_rules() {
    let d = domain();
    let build = |kind, ttl, proxied, priority| {
        DnsRecordInput::new(&d, kind, "@", "203.0.113.7", ttl, proxied, priority)
    };
    assert!(build(DnsType::A, 300, false, None).is_ok());
    assert!(build(DnsType::A, 59, false, None).is_err());
    assert!(build(DnsType::A, 86_401, false, None).is_err());
    // Proxied records use automatic TTL whatever was typed.
    assert_eq!(build(DnsType::A, 300, true, None).unwrap().ttl, 1);
    assert!(build(DnsType::A, 300, false, Some(5)).is_err());
    let txt = DnsRecordInput::new(&d, DnsType::Txt, "@", "x", 1, true, None);
    assert_eq!(txt, Err(DnsProblem::Invalid));
    let mx = DnsRecordInput::new(&d, DnsType::Mx, "@", "mail.example.org", 1, false, None);
    assert_eq!(mx, Err(DnsProblem::Invalid));
}

#[test]
fn a_record_that_left_the_domain_is_caught_again_by_the_daemon() {
    let mut record = make(DnsType::A, "www", "203.0.113.7").unwrap();
    record.name = "victim.example.org".into();
    assert_eq!(record.check(&domain()), Err(DnsProblem::Invalid));
    record.name = "other.example.com".into();
    assert_eq!(record.check(&domain()), Err(DnsProblem::Invalid));
}

#[test]
fn ids_are_32_hex_characters() {
    assert!(CfId::parse(&"a1".repeat(16)).is_ok());
    for bad in ["", "abc", &"A1".repeat(16), &"g1".repeat(16), "../zones"] {
        assert!(CfId::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn zones_are_tried_from_the_longest_name_and_never_a_bare_tld() {
    assert_eq!(
        zone_candidates(&domain()),
        ["shop.example.com", "example.com"]
    );
    assert_eq!(
        zone_candidates(&DomainName::parse("example.com").unwrap()),
        ["example.com"]
    );
}

#[test]
fn problems_round_trip_through_their_codes() {
    for problem in DnsProblem::ALL {
        assert_eq!(DnsProblem::from_code(problem.code()), Some(problem));
    }
    assert_eq!(DnsProblem::from_code("x"), None);
    assert!(DnsType::parse("aaaa").is_some() && DnsType::parse("SRV").is_none());
}
