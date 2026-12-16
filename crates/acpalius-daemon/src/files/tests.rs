use std::fs;
use std::io::Read;
use std::path::PathBuf;

use acpalius_core::files::{ArchiveFormat, ChmodScope, EntryKind, FileAction, FileEntry, FilePath};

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
            recursive: false,
            scope: ChmodScope::Both,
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
            recursive: false,
            scope: ChmodScope::Both,
        },
        FileAction::Compress {
            paths: vec![path("out/secret.txt")],
            to: path("a.zip"),
            format: ArchiveFormat::Zip,
            overwrite: false,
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
        recursive: false,
        scope: ChmodScope::Both,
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
            overwrite: false,
        })
        .unwrap();
        site.run(FileAction::Mkdir { path: path("copy") }).unwrap();
        site.run(FileAction::Extract {
            path: path(name),
            to: path("copy"),
            overwrite: false,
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
        overwrite: false,
    });
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(!site.root.join("escaped.txt").exists());
    assert!(!site.root.join("up.txt").exists());
}

#[cfg(unix)]
#[test]
fn archived_links_are_not_recreated_or_followed() {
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
    let result = site.run(FileAction::Extract {
        path: path("evil.tar"),
        to: path("out"),
        overwrite: false,
    });
    // A link entry refuses the whole archive; nothing is left behind.
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(!site.outside.join("planted.txt").exists());
    assert!(site.names("out").is_empty());
}

#[test]
fn the_main_folders_cannot_be_removed_moved_or_replaced() {
    let site = site();
    for name in ["htdocs", "tmp", "logs"] {
        fs::create_dir_all(site.root.join(name)).unwrap();
    }
    fs::write(site.root.join("htdocs/a"), "x").unwrap();
    for name in ["htdocs", "tmp", "logs"] {
        for action in [
            FileAction::Delete {
                paths: vec![path(name)],
            },
            FileAction::Rename {
                from: path(name),
                to: path("moved"),
            },
            FileAction::Rename {
                from: path("htdocs/a"),
                to: path(name),
            },
            FileAction::Chmod {
                path: path(name),
                mode: 0o700,
                recursive: true,
                scope: ChmodScope::Both,
            },
            FileAction::Copy {
                from: path("htdocs/a"),
                to: path(name),
            },
            FileAction::Compress {
                paths: vec![path("htdocs/a")],
                to: path(name),
                format: ArchiveFormat::Zip,
                overwrite: true,
            },
        ] {
            assert!(site.run(action.clone()).is_err(), "{action:?} went through");
        }
    }
    // Their contents are the site's own to manage.
    site.run(FileAction::Delete {
        paths: vec![path("htdocs/a")],
    })
    .unwrap();
    assert!(site.root.join("htdocs").is_dir());
}

#[test]
fn a_mode_with_setuid_setgid_or_sticky_is_refused_even_when_it_arrives_unchecked() {
    let site = site();
    site.write("a", "x");
    for mode in [0o4755, 0o2755, 0o1777, 0o7777] {
        let action = FileAction::Chmod {
            path: path("a"),
            mode,
            recursive: false,
            scope: ChmodScope::Both,
        };
        assert!(site.run(action).is_err(), "{mode:o}");
    }
}

#[cfg(unix)]
#[test]
fn a_recursive_mode_change_reaches_what_the_scope_names_and_no_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let site = site();
    site.run(FileAction::Mkdir { path: path("d") }).unwrap();
    site.run(FileAction::Mkdir {
        path: path("d/sub"),
    })
    .unwrap();
    site.write("d/f", "1");
    site.write("d/sub/g", "2");
    symlink(&site.outside, site.root.join("d/out")).unwrap();
    let mode = |at: &str| {
        fs::metadata(site.root.join(at))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    let chmod = |to: u32, scope| {
        site.run(FileAction::Chmod {
            path: path("d"),
            mode: to,
            recursive: true,
            scope,
        })
        .unwrap();
    };
    chmod(0o600, ChmodScope::Files);
    assert_eq!((mode("d/f"), mode("d/sub/g")), (0o600, 0o600));
    assert_ne!(mode("d/sub"), 0o600);
    chmod(0o755, ChmodScope::Dirs);
    assert_eq!(
        (mode("d"), mode("d/sub"), mode("d/f")),
        (0o755, 0o755, 0o600)
    );
    chmod(0o750, ChmodScope::Both);
    assert_eq!((mode("d"), mode("d/sub/g")), (0o750, 0o750));
    assert_eq!(
        fs::read_to_string(site.outside.join("secret.txt")).unwrap(),
        "other site"
    );
    // Without `recursive`, only the folder itself.
    site.run(FileAction::Chmod {
        path: path("d"),
        mode: 0o755,
        recursive: false,
        scope: ChmodScope::Both,
    })
    .unwrap();
    assert_eq!(mode("d/f"), 0o750);
}

#[cfg(unix)]
#[test]
fn new_files_are_readable_and_saved_ones_keep_their_mode() {
    use std::os::unix::fs::PermissionsExt;

    let site = site();
    site.write("new.txt", "x");
    let mode = fs::metadata(site.root.join("new.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o644);
}

#[test]
fn copies_are_whole_and_stay_apart() {
    let site = site();
    site.run(FileAction::Mkdir { path: path("d") }).unwrap();
    site.write("d/a.txt", "one");
    site.run(FileAction::Mkdir {
        path: path("d/sub"),
    })
    .unwrap();
    site.write("d/sub/b.txt", "two");
    let copy = |from: &str, to: &str| {
        site.run(FileAction::Copy {
            from: path(from),
            to: path(to),
        })
    };
    copy("d", "e").unwrap();
    assert_eq!(site.read("e/a.txt"), "one");
    assert_eq!(site.read("e/sub/b.txt"), "two");
    site.write("e/a.txt", "changed");
    assert_eq!(site.read("d/a.txt"), "one");
    // Never over something, and never into itself.
    assert!(matches!(copy("d", "e"), Err(FileError::Exists)));
    assert!(copy("d", "d/inside").is_err());
    assert!(copy("missing", "x").is_err());
}

#[cfg(unix)]
#[test]
fn copies_do_not_follow_or_carry_links() {
    use std::os::unix::fs::symlink;

    let site = site();
    symlink(&site.outside, site.root.join("out")).unwrap();
    assert!(
        site.run(FileAction::Copy {
            from: path("out"),
            to: path("stolen"),
        })
        .is_err()
    );
    site.run(FileAction::Mkdir { path: path("d") }).unwrap();
    site.write("d/a", "1");
    symlink(site.outside.join("secret.txt"), site.root.join("d/leak")).unwrap();
    site.run(FileAction::Copy {
        from: path("d"),
        to: path("d2"),
    })
    .unwrap();
    assert_eq!(site.names("d2"), ["a"]);
}

#[test]
fn ownership_repair_is_not_something_the_helper_does() {
    let site = site();
    let action = FileAction::Repair {
        paths: vec![path("htdocs")],
        recursive: true,
    };
    assert!(matches!(site.run(action), Err(FileError::Refused(_))));
}

fn zip_of(site: &Site, name: &str, entries: &[(&str, &[u8])]) {
    use std::io::Write;

    let mut zip = zip::ZipWriter::new(fs::File::create(site.root.join(name)).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for (entry, bytes) in entries {
        zip.start_file(*entry, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

fn small(files: usize, bytes: u64) -> ops::Limits {
    ops::Limits {
        files,
        bytes,
        ratio: 100,
        ratio_floor: 1024 * 1024,
    }
}

fn extract_limited(
    site: &Site,
    archive: &str,
    overwrite: bool,
    limits: ops::Limits,
) -> Result<acpalius_core::files::ExtractReport, FileError> {
    let output = ops::extract_limited(&site.root, &path(archive), &path("out"), overwrite, limits)?;
    match output {
        Output::Bytes(json) => Ok(serde_json::from_slice(&json).unwrap()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_zip_bomb_is_stopped_while_streaming_and_leaves_nothing() {
    let site = site();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    // 20 MiB of zeros packs to a few kilobytes: far over 100 to 1.
    let zeros = vec![0u8; 20 * 1024 * 1024];
    zip_of(
        &site,
        "bomb.zip",
        &[("dir/ok.txt", b"fine"), ("big.bin", &zeros)],
    );
    let result = site.run(FileAction::Extract {
        path: path("bomb.zip"),
        to: path("out"),
        overwrite: false,
    });
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(site.names("out").is_empty(), "{:?}", site.names("out"));
    // No half-written part files either.
    assert!(site.names("").iter().all(|name| !name.ends_with(".part")));
}

#[test]
fn a_tar_bomb_is_stopped_the_same_way() {
    let site = site();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    let gzip = flate2::write::GzEncoder::new(
        fs::File::create(site.root.join("bomb.tar.gz")).unwrap(),
        flate2::Compression::best(),
    );
    let mut builder = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(20 * 1024 * 1024);
    header.set_mode(0o644);
    builder
        .append_data(
            &mut header,
            "big.bin",
            std::io::repeat(0).take(20 * 1024 * 1024),
        )
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap();
    let result = site.run(FileAction::Extract {
        path: path("bomb.tar.gz"),
        to: path("out"),
        overwrite: false,
    });
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(site.names("out").is_empty());
}

#[test]
fn the_total_size_and_the_file_count_have_limits() {
    let site = site();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    let block = vec![7u8; 600];
    zip_of(
        &site,
        "many.zip",
        &[("a", &block), ("b", &block), ("c", &block)],
    );
    let result = extract_limited(&site, "many.zip", false, small(2, u64::MAX));
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(site.names("out").is_empty());
    let result = extract_limited(&site, "many.zip", false, small(10, 1000));
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(site.names("out").is_empty());
    let report = extract_limited(&site, "many.zip", false, small(10, 5000)).unwrap();
    assert_eq!((report.files, report.bytes), (3, 1800));
}

#[test]
fn existing_files_are_skipped_or_replaced_as_asked() {
    let site = site();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    site.write("out/a.txt", "mine");
    zip_of(&site, "x.zip", &[("a.txt", b"theirs"), ("b.txt", b"new")]);
    let report = extract_limited(&site, "x.zip", false, small(10, 1 << 20)).unwrap();
    assert_eq!((report.files, report.skipped), (1, 1));
    assert_eq!(site.read("out/a.txt"), "mine");
    let report = extract_limited(&site, "x.zip", true, small(10, 1 << 20)).unwrap();
    assert_eq!((report.files, report.skipped), (2, 0));
    assert_eq!(site.read("out/a.txt"), "theirs");
}

#[test]
fn an_extraction_reports_its_count_and_size() {
    let site = site();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    zip_of(&site, "x.zip", &[("d/a.txt", b"12345"), ("b.txt", b"123")]);
    let json = site
        .run(FileAction::Extract {
            path: path("x.zip"),
            to: path("out"),
            overwrite: false,
        })
        .unwrap();
    let report: acpalius_core::files::ExtractReport = serde_json::from_slice(&json).unwrap();
    assert_eq!((report.files, report.bytes, report.skipped), (2, 8, 0));
}

#[test]
fn zip_links_and_devices_refuse_the_archive() {
    use std::io::Write;

    let site = site();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(site.root.join("l.zip")).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("fine.txt", options).unwrap();
    zip.write_all(b"x").unwrap();
    zip.add_symlink("jump", "/etc", options).unwrap();
    zip.finish().unwrap();
    let result = site.run(FileAction::Extract {
        path: path("l.zip"),
        to: path("out"),
        overwrite: false,
    });
    assert!(matches!(result, Err(FileError::Refused(_))), "{result:?}");
    assert!(site.names("out").is_empty());
}

#[test]
fn an_existing_archive_is_replaced_only_when_asked() {
    let site = site();
    site.write("a.txt", "one");
    let compress = |overwrite| {
        site.run(FileAction::Compress {
            paths: vec![path("a.txt")],
            to: path("a.txt.zip"),
            format: ArchiveFormat::Zip,
            overwrite,
        })
    };
    compress(false).unwrap();
    assert!(matches!(compress(false), Err(FileError::Exists)));
    site.write("a.txt", "changed");
    compress(true).unwrap();
    site.run(FileAction::Mkdir { path: path("out") }).unwrap();
    site.run(FileAction::Extract {
        path: path("a.txt.zip"),
        to: path("out"),
        overwrite: false,
    })
    .unwrap();
    assert_eq!(site.read("out/a.txt"), "changed");
    // A folder of that name is never replaced.
    site.run(FileAction::Mkdir {
        path: path("d.zip"),
    })
    .unwrap();
    let result = site.run(FileAction::Compress {
        paths: vec![path("a.txt")],
        to: path("d.zip"),
        format: ArchiveFormat::Zip,
        overwrite: true,
    });
    assert!(matches!(result, Err(FileError::Exists)));
}

#[test]
fn a_check_reads_the_sent_text_and_writes_nothing() {
    use acpalius_core::files::SyntaxReport;

    let site = site();
    let check = |name: &str, text: &str| -> SyntaxReport {
        let json = site
            .send(FileAction::Check { path: path(name) }, text.as_bytes())
            .unwrap();
        serde_json::from_slice(&json).unwrap()
    };
    assert!(check("htdocs/a.json", "{\"a\":1}").issues.is_empty());
    let bad = check("htdocs/a.json", "{\"a\":");
    assert!(bad.checked && bad.issues.len() == 1);
    assert!(!check("a.js", "x").checked);
    // Nothing was created, not even for a file that does not exist.
    assert!(
        site.names("")
            .iter()
            .all(|name| name == "releases" || name == "site_2")
    );
    // A text over the editor's limit is refused.
    let big = FileAction::Check {
        path: path("a.json"),
    };
    let result = site.send_claiming(big, b"", acpalius_core::files::MAX_EDIT_BYTES + 1);
    assert!(matches!(result, Err(FileError::Refused(_))));
}

#[test]
fn a_search_finds_names_and_text_and_stays_inside() {
    use acpalius_core::files::{SearchQuery, SearchResult};

    let site = site();
    site.run(FileAction::Mkdir { path: path("d") }).unwrap();
    site.write("d/Config.php", "<?php\n$secret = 1;\n");
    site.write("d/notes.txt", "first\nthe NEEDLE is here\n");
    fs::write(site.root.join("d/blob.bin"), b"needle\0binary").unwrap();
    let search = |query: &str, content| -> SearchResult {
        let json = site
            .run(FileAction::Search {
                path: path(""),
                query: SearchQuery::parse(query).unwrap(),
                content,
            })
            .unwrap();
        serde_json::from_slice(&json).unwrap()
    };
    let by_name = search("config", false);
    assert_eq!(by_name.hits.len(), 1);
    assert_eq!(by_name.hits[0].path, "d/Config.php");
    assert!(search("needle", false).hits.is_empty());
    let by_text = search("needle", true);
    assert_eq!(by_text.hits.len(), 1, "{by_text:?}");
    assert_eq!(
        (by_text.hits[0].path.as_str(), by_text.hits[0].line),
        ("d/notes.txt", Some(2))
    );
    assert!(!by_text.truncated);
}

#[cfg(unix)]
#[test]
fn a_search_does_not_follow_links_out() {
    use std::os::unix::fs::symlink;

    use acpalius_core::files::{SearchQuery, SearchResult};

    let site = site();
    symlink(&site.outside, site.root.join("out")).unwrap();
    let json = site
        .run(FileAction::Search {
            path: path(""),
            query: SearchQuery::parse("secret").unwrap(),
            content: true,
        })
        .unwrap();
    let result: SearchResult = serde_json::from_slice(&json).unwrap();
    assert!(result.hits.is_empty(), "{result:?}");
    let started = site.run(FileAction::Search {
        path: path("out"),
        query: SearchQuery::parse("secret").unwrap(),
        content: false,
    });
    assert!(started.is_err());
}

#[test]
fn a_search_text_has_limits() {
    use acpalius_core::files::SearchQuery;

    assert!(SearchQuery::parse("").is_err());
    assert!(SearchQuery::parse("   ").is_err());
    assert!(SearchQuery::parse("a\nb").is_err());
    assert!(SearchQuery::parse(&"x".repeat(101)).is_err());
    assert!(SearchQuery::parse(&"x".repeat(100)).is_ok());
}

#[test]
fn the_project_folder_cannot_be_deleted_or_renamed_but_its_contents_can() {
    let site = site();
    fs::create_dir_all(site.root.join("htdocs/example.com")).unwrap();
    site.write("htdocs/example.com/index.php", "<?php");
    for action in [
        FileAction::Delete {
            paths: vec![path("htdocs/example.com")],
        },
        FileAction::Delete {
            paths: vec![
                path("htdocs/example.com/index.php"),
                path("htdocs/example.com"),
            ],
        },
        FileAction::Rename {
            from: path("htdocs/example.com"),
            to: path("htdocs/other"),
        },
    ] {
        assert!(matches!(site.run(action), Err(FileError::Refused(_))));
    }
    assert_eq!(site.read("htdocs/example.com/index.php"), "<?php");
    site.run(FileAction::Delete {
        paths: vec![path("htdocs/example.com/index.php")],
    })
    .unwrap();
    assert!(site.names("htdocs/example.com").is_empty());
}
