use super::*;

#[test]
fn finds_a_group_id() {
    let file = "root:x:0:\nacpalius-web:x:998:\nacpalius:x:997:acpalius-web\n";
    assert_eq!(group_id(file, "acpalius"), Some(997));
    assert_eq!(group_id(file, "acpal"), None);
}

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;

    fn mode(path: &std::path::Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn creates_a_group_writable_database_in_a_sticky_directory() {
        let root = tempfile::tempdir().unwrap();
        let gid = fs::metadata(root.path()).unwrap().gid();
        let db = root.path().join("state/state.db");

        prepare(&db, gid).unwrap();
        fs::write(&db, "data").unwrap();
        fs::set_permissions(&db, fs::Permissions::from_mode(0o600)).unwrap();
        prepare(&db, gid).unwrap();

        assert_eq!(mode(&db), 0o660);
        assert_eq!(mode(db.parent().unwrap()), 0o3770);
        assert_eq!(fs::read_to_string(&db).unwrap(), "data");
    }

    #[test]
    fn refuses_to_follow_a_planted_link() {
        let root = tempfile::tempdir().unwrap();
        let gid = fs::metadata(root.path()).unwrap().gid();
        let victim = root.path().join("victim");
        fs::write(&victim, "keep").unwrap();
        fs::set_permissions(&victim, fs::Permissions::from_mode(0o600)).unwrap();
        let db = root.path().join("state.db");
        symlink(&victim, &db).unwrap();

        assert!(prepare(&db, gid).is_err());
        assert_eq!(mode(&victim), 0o600);
    }
}
