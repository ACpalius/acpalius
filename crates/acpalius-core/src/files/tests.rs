use super::*;

#[test]
fn the_project_folder_is_told_apart() {
    assert!(
        FilePath::parse("htdocs/example.com")
            .unwrap()
            .is_project_folder()
    );
    for input in [
        "",
        "htdocs",
        "htdocs/example.com/public",
        "tmp/x",
        "logs/x",
        "other/a",
    ] {
        assert!(
            !FilePath::parse(input).unwrap().is_project_folder(),
            "{input}"
        );
    }
}

#[test]
fn the_main_folders_are_protected() {
    for input in ["", "htdocs", "tmp", "logs"] {
        assert!(FilePath::parse(input).unwrap().is_protected(), "{input}");
    }
    for input in ["htdocs/site", "tmp/x", "other", "logs.txt"] {
        assert!(!FilePath::parse(input).unwrap().is_protected(), "{input}");
    }
    assert_eq!(FilePath::parse("htdocs/a/b").unwrap().top(), "htdocs");
}

#[test]
fn a_single_item_names_its_archive_after_itself() {
    use ArchiveFormat::{TarGz, Zip};
    assert_eq!(
        default_archive_name(&["cayci.net"], "htdocs", 0, Zip),
        "cayci.net.zip"
    );
    assert_eq!(
        default_archive_name(&["config.php"], "", 0, Zip),
        "config.php.zip"
    );
    assert_eq!(default_archive_name(&["a"], "htdocs", 0, TarGz), "a.tar.gz");
}

#[test]
fn several_items_are_named_after_the_folder_and_the_time() {
    // 2024-02-29 13:07 UTC.
    let time = 1_709_212_020;
    assert_eq!(stamp(time), "20240229-1307");
    assert_eq!(
        default_archive_name(&["a", "b"], "htdocs/site", time, ArchiveFormat::Zip),
        "site-20240229-1307.zip"
    );
    assert_eq!(
        default_archive_name(&["a", "b"], "", time, ArchiveFormat::TarGz),
        "archive-20240229-1307.tar.gz"
    );
    assert_eq!(stamp(0), "19700101-0000");
    assert_eq!(stamp(951_782_399), "20000228-2359");
    assert_eq!(stamp(951_782_400 + 86_400), "20000301-0000");
}

#[test]
fn extract_names_follow_the_archive() {
    assert_eq!(extract_folder_name("backup.zip"), "backup");
    assert_eq!(extract_folder_name("Site.TAR.GZ"), "Site");
    assert_eq!(extract_folder_name("a.b.tgz"), "a.b");
    assert_eq!(extract_folder_name("x.tar"), "x");
    for name in ["a.zip", "a.tgz", "a.tar.gz", "A.TAR"] {
        assert!(is_archive_name(name));
    }
    assert!(!is_archive_name("a.php"));
}

#[test]
fn upload_names_are_made_safe() {
    assert_eq!(sanitize_name("photo.jpg").as_deref(), Some("photo.jpg"));
    assert_eq!(
        sanitize_name("../../etc/passwd").as_deref(),
        Some(".._.._etc_passwd")
    );
    assert_eq!(sanitize_name("a\\b\0c\n.txt").as_deref(), Some("a_bc.txt"));
    assert_eq!(sanitize_name(".htaccess").as_deref(), Some(".htaccess"));
    assert_eq!(
        sanitize_name("  spaced name  ").as_deref(),
        Some("spaced name")
    );
    for bad in ["", "   ", ".", "..", "\n"] {
        assert_eq!(sanitize_name(bad), None, "{bad:?}");
    }
    let long = "ç".repeat(200);
    let clean = sanitize_name(&long).unwrap();
    assert!(clean.len() <= 255 && FilePath::parse(&clean).is_ok());
}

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
            mode: 0o644,
            recursive: false,
            scope: ChmodScope::Both,
        }
    );
    // setuid, setgid and sticky are never set from the panel.
    assert!(
        serde_json::from_str::<FileAction>(r#"{"kind":"chmod","path":"a","mode":2541}"#).is_err()
    );
}
