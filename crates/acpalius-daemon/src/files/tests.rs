use std::fs;
use std::io::Read;
use std::path::PathBuf;

use acpalius_core::files::{ArchiveFormat, EntryKind, FileAction, FileEntry, FilePath};

use super::ops::{self, FileError, Output};

struct Site {
    _dir: tempfile::TempDir,
    root: PathBuf,
    #[cfg_attr(not(unix), allow(dead_code))]
    outside: PathBuf,
}

/// A site directory next to one that must stay out of reach.
fn site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let root = base.join("site_1");
    let outside = base.join("site_2");
    fs::create_dir_all(root.join("releases/initial")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "other site").unwrap();
    Site {
        _dir: dir,
        root,
        outside,
    }
}

fn path(text: &str) -> FilePath {
    FilePath::parse(text).unwrap()
}

impl Site {
    fn run(&self, action: FileAction) -> Result<Vec<u8>, FileError> {
        self.send(action, b"")
    }

    fn send(&self, action: FileAction, body: &[u8]) -> Result<Vec<u8>, FileError> {
        self.send_claiming(action, body, body.len() as u64)
    }

    fn send_claiming(
        &self,
        action: FileAction,
        mut body: &[u8],
        length: u64,
    ) -> Result<Vec<u8>, FileError> {
        Ok(
            match ops::perform(&self.root, &action, &mut body, length)? {
                Output::Empty => Vec::new(),
                Output::Bytes(bytes) => bytes,
                Output::File(mut file, _) => {
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes).unwrap();
                    bytes
                }
            },
        )
    }

    fn write(&self, at: &str, text: &str) {
        self.send(FileAction::Write { path: path(at) }, text.as_bytes())
            .unwrap();
    }

    fn read(&self, at: &str) -> String {
        String::from_utf8(self.run(FileAction::Read { path: path(at) }).unwrap()).unwrap()
    }

    fn list(&self, at: &str) -> Vec<FileEntry> {
        serde_json::from_slice(&self.run(FileAction::List { path: path(at) }).unwrap()).unwrap()
    }

    fn names(&self, at: &str) -> Vec<String> {
        self.list(at).into_iter().map(|entry| entry.name).collect()
    }
}

#[test]
fn files_and_folders_can_be_managed() {
    let site = site();
    site.run(FileAction::Mkdir { path: path("app") }).unwrap();
    site.run(FileAction::CreateFile {
        path: path("app/empty.txt"),
    })
    .unwrap();
    site.write("app/index.php", "<?php echo 1;");
    assert_eq!(site.read("app/index.php"), "<?php echo 1;");
    site.write("app/index.php", "<?php echo 2;");
    assert_eq!(site.read("app/index.php"), "<?php echo 2;");

    let listed = site.list("app");
    assert_eq!(site.names("app"), ["empty.txt", "index.php"]);
    assert_eq!(listed[1].size, 13);
    assert_eq!(listed[1].kind, EntryKind::File);
    // Folders come first.
    assert_eq!(site.names(""), ["app", "releases"]);

    site.run(FileAction::Rename {
        from: path("app/index.php"),
        to: path("app/main.php"),
    })
    .unwrap();
    assert_eq!(site.names("app"), ["empty.txt", "main.php"]);
    site.run(FileAction::Delete {
        paths: vec![path("app")],
    })
    .unwrap();
    assert_eq!(site.names(""), ["releases"]);
}

#[test]
fn existing_names_are_not_silently_replaced() {
    let site = site();
    site.write("a", "1");
    site.write("b", "2");
    for action in [
        FileAction::CreateFile { path: path("a") },
        FileAction::Mkdir { path: path("a") },
        FileAction::Rename {
            from: path("a"),
            to: path("b"),
        },
    ] {
        assert!(matches!(site.run(action), Err(FileError::Exists)));
    }
    assert_eq!(site.read("b"), "2");
}

#[test]
fn the_site_directory_itself_is_left_alone() {
    let site = site();
    let root = || path("");
    for action in [
        FileAction::Delete {
            paths: vec![root()],
        },
        FileAction::Rename {
            from: root(),
            to: path("x"),
        },
        FileAction::Chmod {
            path: root(),
            mode: 0o777,
        },
        FileAction::Write { path: root() },
    ] {
        assert!(site.run(action).is_err());
    }
}

#[test]
fn a_cut_off_upload_leaves_the_old_file() {
    let site = site();
    site.write("data", "old");
    let action = FileAction::Write { path: path("data") };
    assert!(site.send_claiming(action, b"ne", 100).is_err());
    assert_eq!(site.read("data"), "old");
    assert_eq!(site.names(""), ["releases", "data"]);
}

#[cfg(unix)]
#[test]
fn links_cannot_be_used_to_leave_the_site() {
    use std::os::unix::fs::symlink;

    let site = site();
    symlink(&site.outside, site.root.join("out")).unwrap();
    symlink(site.outside.join("secret.txt"), site.root.join("leak")).unwrap();
    for action in [
        FileAction::List { path: path("out") },
        FileAction::Read {
            path: path("out/secret.txt"),
        },
        FileAction::Read { path: path("leak") },
        FileAction::Write { path: path("leak") },
        FileAction::Write {
            path: path("out/new.txt"),
        },
        FileAction::Mkdir {
            path: path("out/dir"),
        },
        FileAction::Delete {
            paths: vec![path("out/secret.txt")],
        },
        FileAction::Rename {
            from: path("out/secret.txt"),
            to: path("mine"),
        },
        FileAction::Chmod {
            path: path("leak"),
            mode: 0o777,
        },
        FileAction::Compress {
            paths: vec![path("out/secret.txt")],
            to: path("a.zip"),
            format: ArchiveFormat::Zip,
        },
    ] {
        let result = site.send(action.clone(), b"");
        assert!(result.is_err(), "{action:?} went through");
    }
    // The link is shown as a link that opens nothing, and can be removed.
    let link = site.list("").into_iter().find(|e| e.name == "out").unwrap();
    assert_eq!((link.kind, link.opens), (EntryKind::Link, false));
    site.run(FileAction::Delete {
        paths: vec![path("out"), path("leak")],
    })
    .unwrap();
    assert_eq!(
        fs::read_to_string(site.outside.join("secret.txt")).unwrap(),
        "other site"
    );
}

#[cfg(unix)]
#[test]
fn links_inside_the_site_work_and_modes_change() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let site = site();
    symlink("releases/initial", site.root.join("current")).unwrap();
    site.write("current/.env", "A=1");
    assert_eq!(site.read("releases/initial/.env"), "A=1");
    let current = site
        .list("")
        .into_iter()
        .find(|e| e.name == "current")
        .unwrap();
    assert_eq!((current.kind, current.opens), (EntryKind::Link, true));

    site.run(FileAction::Chmod {
        path: path("current/.env"),
        mode: 0o600,
    })
    .unwrap();
    // Saving keeps the mode.
    site.write("current/.env", "A=2");
    let mode = fs::metadata(site.root.join("releases/initial/.env"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, 0o600);
}

#[test]
fn archives_round_trip() {
    for (format, name) in [
        (ArchiveFormat::Zip, "site.zip"),
        (ArchiveFormat::TarGz, "site.tar.gz"),
    ] {
        let site = site();
        site.run(FileAction::Mkdir { path: path("web") }).unwrap();
        site.run(FileAction::Mkdir {
            path: path("web/css"),
        })
        .unwrap();
        site.write("web/index.html", "<p>hi</p>");
        site.write("web/css/a.css", "p{}");
        site.run(FileAction::Compress {
            paths: vec![path("web")],
            to: path(name),
            format,
        })
        .unwrap();
        site.run(FileAction::Mkdir { path: path("copy") }).unwrap();
        site.run(FileAction::Extract {
            path: path(name),
            to: path("copy"),
        })
        .unwrap();
        assert_eq!(site.read("copy/web/index.html"), "<p>hi</p>");
        assert_eq!(site.read("copy/web/css/a.css"), "p{}");
    }
}

#[test]
fn a_hostile_zip_writes_nothing_outside_its_folder() {
    use std::io::Write;

    let site = site();
    let mut zip = zip::ZipWriter::new(fs::File::create(site.root.join("evil.zip")).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for name in ["../escaped.txt", "/abs.txt", "ok/../../up.txt", "fine.txt"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(b"x").unwrap();
    }
    zip.finish().unwrap();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    let result = site.run(FileAction::Extract {
        path: path("evil.zip"),
        to: path("out"),
    });
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(!site.root.join("escaped.txt").exists());
    assert!(!site.root.join("up.txt").exists());
}

#[cfg(unix)]
#[test]
fn archived_links_are_not_recreated_or_followed() {
    use std::os::unix::fs::symlink;

    let site = site();
    let mut builder = tar::Builder::new(fs::File::create(site.root.join("evil.tar")).unwrap());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    builder
        .append_link(&mut header, "jump", &site.outside)
        .unwrap();
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o4755);
    builder
        .append_data(&mut header, "jump/planted.txt", &b"x"[..])
        .unwrap();
    builder.finish().unwrap();
    drop(builder);
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    site.run(FileAction::Extract {
        path: path("evil.tar"),
        to: path("out"),
    })
    .unwrap();
    // "jump" became a plain folder, and setuid was dropped.
    assert!(!site.outside.join("planted.txt").exists());
    assert_eq!(site.read("out/jump/planted.txt"), "x");

    // A link already in the destination is not written through.
    fs::remove_dir_all(site.root.join("out/jump")).unwrap();
    symlink(&site.outside, site.root.join("out/jump")).unwrap();
    let again = site.run(FileAction::Extract {
        path: path("evil.tar"),
        to: path("out"),
    });
    assert!(again.is_err());
    assert!(!site.outside.join("planted.txt").exists());
}
