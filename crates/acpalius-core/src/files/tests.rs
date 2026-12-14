use super::*;

#[test]
fn ordinary_paths_are_accepted() {
    for input in [
        "",
        "current",
        "current/public/index.php",
        "shared/.env",
        "a b/ç – d.txt",
    ] {
        assert_eq!(FilePath::parse(input).unwrap().as_str(), input);
    }
}

#[test]
fn paths_cannot_name_anything_above_the_site() {
    let long = "a".repeat(256);
    let deep = "a/".repeat(2100);
    for input in [
        "..",
        "../x",
        "a/..",
        "a/../../b",
        "./a",
        "a/.",
        "/etc/passwd",
        "a//b",
        "a/",
        "a\0b",
        "a\nb",
        long.as_str(),
        deep.as_str(),
    ] {
        assert!(FilePath::parse(input).is_err(), "accepted {input:?}");
    }
}

#[test]
fn a_path_is_checked_again_when_it_arrives() {
    let action: Result<FileAction, _> =
        serde_json::from_str(r#"{"kind":"list","path":"../site_2"}"#);
    assert!(action.is_err());
    let action: FileAction =
        serde_json::from_str(r#"{"kind":"chmod","path":"current/a","mode":420}"#).unwrap();
    assert_eq!(
        action,
        FileAction::Chmod {
            path: FilePath::parse("current/a").unwrap(),
            mode: 0o644
        }
    );
    // setuid, setgid and sticky are never set from the panel.
    assert!(
        serde_json::from_str::<FileAction>(r#"{"kind":"chmod","path":"a","mode":2541}"#).is_err()
    );
}
