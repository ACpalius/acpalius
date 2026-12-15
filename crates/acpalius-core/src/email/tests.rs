use super::*;

fn domain() -> DomainName {
    DomainName::parse("example.com").unwrap()
}

fn target() -> Action {
    Action::Forward(EmailAddress::parse("me@example.org").unwrap())
}

#[test]
fn a_local_part_is_plain_and_lowercase() {
    assert_eq!(LocalPart::parse(" Info ").unwrap().as_str(), "info");
    assert_eq!(
        LocalPart::parse("a.b+tag-1_x").unwrap().as_str(),
        "a.b+tag-1_x"
    );
    for bad in [
        "",
        ".a",
        "a.",
        "a..b",
        "a b",
        "a@b",
        "a/b",
        "a;b",
        "*",
        "ünal",
        "a\nb",
        "a\"b",
        &"x".repeat(65),
    ] {
        assert!(LocalPart::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_matcher_is_made_from_the_local_part_and_the_sites_domain() {
    let part = LocalPart::parse("sales").unwrap();
    assert_eq!(part.address_in(&domain()), "sales@example.com");
    // Nothing a person types can name another domain.
    assert!(LocalPart::parse("sales@evil.org").is_err());
}

#[test]
fn a_rule_gets_its_address_as_a_name_when_none_is_given() {
    let rule = EmailRuleInput::new(" ", "Info", target(), true).unwrap();
    assert_eq!(rule.name, "info");
    let rule = EmailRuleInput::new("Support line", "help", Action::Drop, false).unwrap();
    assert_eq!((rule.name.as_str(), rule.enabled), ("Support line", false));
}

#[test]
fn a_rule_that_is_not_valid_is_refused() {
    assert!(EmailRuleInput::new("x\ny", "info", target(), true).is_err());
    assert!(EmailRuleInput::new(&"n".repeat(65), "info", target(), true).is_err());
    assert!(EmailRuleInput::new("ok", "in fo", target(), true).is_err());
    // What arrives from outside is checked again.
    let sneaky = EmailRuleInput {
        name: "ok".into(),
        local: serde_json::from_str("\"info\"").unwrap(),
        action: Action::Drop,
        enabled: true,
    };
    assert!(sneaky.check().is_ok());
    assert!(serde_json::from_str::<LocalPart>("\"a@b.c\"").is_err());
    assert!(serde_json::from_str::<EmailRuleInput>(
        r#"{"name":"n","local":"info","action":{"do":"drop"},"enabled":true,"domain":"evil.org"}"#
    )
    .is_err());
}

#[test]
fn only_addresses_of_the_domain_itself_belong_to_the_site() {
    let d = domain();
    assert_eq!(local_in("Info@Example.com", &d).as_deref(), Some("info"));
    for other in [
        "info@evil.org",
        "info@sub.example.com",
        "info@notexample.com",
        "info@example.com.evil.org",
        "@example.com",
        "a@b@example.com",
        "info",
    ] {
        assert_eq!(local_in(other, &d), None, "{other}");
    }
}

#[test]
fn actions_round_trip_and_unknown_ones_are_not_editable() {
    let forward = ActionView::Forward("me@example.org".into());
    assert_eq!(forward.editable(), Some(target()));
    assert_eq!(ActionView::Drop.editable(), Some(Action::Drop));
    assert_eq!(ActionView::Other.editable(), None);
    assert_eq!(
        ActionView::Forward("not an address".into()).editable(),
        None
    );
    let text = serde_json::to_string(&target()).unwrap();
    assert_eq!(serde_json::from_str::<Action>(&text).unwrap(), target());
}
