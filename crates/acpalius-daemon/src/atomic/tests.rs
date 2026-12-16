use super::*;

fn paths() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("a.conf");
    let staged = dir.path().join("a.conf.tmp");
    (dir, target, staged)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn staging_leaves_the_target_alone_and_cleans_up() {
    let (_dir, target, staged) = paths();
    std::fs::write(&target, "old").unwrap();
    let file = StagedFile::write(target.clone(), staged.clone(), "new").unwrap();
    assert_eq!(read(file.path()), "new");
    assert_eq!(read(&target), "old");
    drop(file);
    assert!(!staged.exists());
    assert_eq!(read(&target), "old");
}

#[test]
fn commit_replaces_and_keeps_a_backup() {
    let (dir, target, staged) = paths();
    std::fs::write(&target, "old").unwrap();
    StagedFile::write(target.clone(), staged.clone(), "new")
        .unwrap()
        .commit()
        .unwrap();
    assert_eq!(read(&target), "new");
    assert_eq!(read(&dir.path().join("a.conf.bak")), "old");
    assert!(!staged.exists());
}

#[test]
fn rollback_restores_the_previous_version() {
    let (_dir, target, staged) = paths();
    std::fs::write(&target, "old").unwrap();
    let committed = StagedFile::write(target.clone(), staged, "new")
        .unwrap()
        .commit()
        .unwrap();
    committed.rollback().unwrap();
    assert_eq!(read(&target), "old");
}

#[test]
fn rollback_of_a_first_version_removes_it() {
    let (_dir, target, staged) = paths();
    let committed = StagedFile::write(target.clone(), staged, "new")
        .unwrap()
        .commit()
        .unwrap();
    assert_eq!(read(&target), "new");
    committed.rollback().unwrap();
    assert!(!target.exists());
}

#[test]
fn a_leftover_staged_file_is_overwritten() {
    let (_dir, target, staged) = paths();
    std::fs::write(&staged, "garbage from a crash").unwrap();
    let file = StagedFile::write(target, staged, "new").unwrap();
    assert_eq!(read(file.path()), "new");
}

#[test]
fn what_was_written_is_recorded_and_forgotten_with_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("a.conf");
    let manifest = dir.path().join("generated");
    fs::write(&target, "text").unwrap();
    note(&manifest, &target);
    assert_eq!(fs::read_dir(&manifest).unwrap().count(), 1);
    fs::remove_file(&target).unwrap();
    note(&manifest, &target);
    assert_eq!(fs::read_dir(&manifest).unwrap().count(), 0);
}
