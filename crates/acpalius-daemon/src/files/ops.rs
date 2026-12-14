//! The file operations, run inside the helper process.
//!
//! The helper already runs as the site user, so the kernel is what keeps it
//! out of other sites. The checks here keep the file manager inside the site
//! directory, links included, which that user could otherwise step out of to
//! read anything world readable. The site's own PHP can swap a folder for a
//! link between a check and its use; it gains nothing it could not do itself.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use acpalius_core::files::{ArchiveFormat, EntryKind, FileAction, FileEntry, FilePath, MAX_ITEMS};

const MAX_ENTRIES: usize = 10_000;
const MAX_ARCHIVE_ENTRIES: usize = 100_000;
const MAX_UNPACKED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_WALK_DEPTH: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("no such file or folder")]
    NotFound,
    #[error("something with that name already exists")]
    Exists,
    #[error("not allowed: {0}")]
    Refused(&'static str),
    #[error("{0}")]
    Io(io::Error),
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::AlreadyExists => Self::Exists,
            io::ErrorKind::PermissionDenied => Self::Refused("permission denied"),
            _ => Self::Io(error),
        }
    }
}

fn bad_archive<E: std::fmt::Display>(error: E) -> FileError {
    FileError::Io(io::Error::other(format!("archive: {error}")))
}

#[derive(Debug)]
pub enum Output {
    Empty,
    Bytes(Vec<u8>),
    /// Contents to send, with their length.
    File(File, u64),
}

/// The site directory, resolved once.
struct Jail {
    root: PathBuf,
}

impl Jail {
    fn inside(&self, path: PathBuf) -> Result<PathBuf, FileError> {
        if path.starts_with(&self.root) {
            Ok(path)
        } else {
            Err(FileError::Refused("the path leads out of the site"))
        }
    }

    /// An existing file or folder, links followed.
    fn resolve(&self, path: &FilePath) -> Result<PathBuf, FileError> {
        self.inside(fs::canonicalize(self.root.join(path.as_str()))?)
    }

    /// A name in an existing folder, for operations on the entry itself:
    /// its last part is not followed.
    fn entry(&self, path: &FilePath) -> Result<PathBuf, FileError> {
        let joined = self.root.join(path.as_str());
        let (Some(parent), Some(name)) = (joined.parent(), joined.file_name()) else {
            return Err(FileError::Refused("the site folder itself"));
        };
        if path.is_root() {
            return Err(FileError::Refused("the site folder itself"));
        }
        let parent = self.inside(fs::canonicalize(parent)?)?;
        Ok(parent.join(name))
    }
}

fn exists(path: &Path) -> Result<bool, FileError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn mode_of(_meta: &fs::Metadata) -> u32 {
    0
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))
}

/// Only Linux hosts sites.
#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// A new file next to `target`, moved over it once complete.
struct Part {
    path: PathBuf,
    file: File,
    armed: bool,
}

impl Part {
    fn beside(target: &Path) -> Result<Self, FileError> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let path = target.with_file_name(format!(".acp-{}-{nanos}.part", std::process::id()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            path,
            file,
            armed: true,
        })
    }

    fn finish(mut self, target: &Path) -> Result<(), FileError> {
        self.file.sync_all()?;
        fs::rename(&self.path, target)?;
        self.armed = false;
        Ok(())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if self.armed {
            // Nothing to report to: the operation is already failing.
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn list(jail: &Jail, path: &FilePath) -> Result<Output, FileError> {
    let folder = jail.resolve(path)?;
    let mut entries = Vec::new();
    for item in fs::read_dir(folder)? {
        let item = item?;
        let meta = item.metadata()?;
        let kind = if meta.is_symlink() {
            EntryKind::Link
        } else if meta.is_dir() {
            EntryKind::Directory
        } else if meta.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        let opens = match kind {
            EntryKind::Directory => true,
            EntryKind::Link => fs::canonicalize(item.path())
                .is_ok_and(|target| target.starts_with(&jail.root) && target.is_dir()),
            _ => false,
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
            .unwrap_or(0);
        entries.push(FileEntry {
            // Names that are not UTF-8 are shown, but cannot be named back.
            name: item.file_name().to_string_lossy().into_owned(),
            kind,
            opens,
            size: meta.len(),
            mode: mode_of(&meta),
            modified,
        });
        if entries.len() > MAX_ENTRIES {
            return Err(FileError::Refused("the folder has too many entries"));
        }
    }
    entries.sort_by(|a, b| (!a.opens, &a.name).cmp(&(!b.opens, &b.name)));
    let json = serde_json::to_vec(&entries).map_err(|error| FileError::Io(error.into()))?;
    Ok(Output::Bytes(json))
}

fn write(
    jail: &Jail,
    path: &FilePath,
    body: &mut dyn Read,
    body_len: u64,
) -> Result<Output, FileError> {
    let mut target = jail.entry(path)?;
    // Saving through a link, such as a shared `.env`, changes what it leads to.
    if fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_symlink()) {
        target = jail.resolve(path)?;
    }
    let previous = match fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_file() => Some(mode_of(&meta)),
        Ok(_) => return Err(FileError::Refused("that is not a file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let mut part = Part::beside(&target)?;
    let copied = io::copy(&mut body.take(body_len), &mut part.file)?;
    if copied != body_len {
        return Err(FileError::Refused("the upload was cut off"));
    }
    if let Some(mode) = previous {
        set_mode(&part.path, mode)?;
    }
    part.finish(&target)?;
    Ok(Output::Empty)
}

fn read(jail: &Jail, path: &FilePath) -> Result<Output, FileError> {
    let target = jail.resolve(path)?;
    let meta = fs::metadata(&target)?;
    // Not a pipe or a device, which could block or never end.
    if !meta.is_file() {
        return Err(FileError::Refused("that is not a file"));
    }
    Ok(Output::File(File::open(target)?, meta.len()))
}

fn delete(jail: &Jail, paths: &[FilePath]) -> Result<Output, FileError> {
    let targets = paths
        .iter()
        .map(|path| jail.entry(path))
        .collect::<Result<Vec<_>, _>>()?;
    for target in targets {
        // Does not follow links, here or below.
        if fs::symlink_metadata(&target)?.is_dir() {
            fs::remove_dir_all(&target)?;
        } else {
            fs::remove_file(&target)?;
        }
    }
    Ok(Output::Empty)
}

/// Everything below `from`, links left out, with names relative to its parent.
fn walk(
    from: &Path,
    name: String,
    skip: &Path,
    depth: usize,
    found: &mut Vec<(PathBuf, String, bool)>,
) -> Result<(), FileError> {
    let meta = fs::symlink_metadata(from)?;
    if from == skip || !(meta.is_dir() || meta.is_file()) {
        return Ok(());
    }
    if found.len() >= MAX_ARCHIVE_ENTRIES || depth > MAX_WALK_DEPTH {
        return Err(FileError::Refused("too many files to compress"));
    }
    found.push((from.to_path_buf(), name.clone(), meta.is_dir()));
    if meta.is_dir() {
        for item in fs::read_dir(from)? {
            let item = item?;
            let child = format!("{name}/{}", item.file_name().to_string_lossy());
            walk(&item.path(), child, skip, depth + 1, found)?;
        }
    }
    Ok(())
}

fn compress(
    jail: &Jail,
    paths: &[FilePath],
    to: &FilePath,
    format: ArchiveFormat,
) -> Result<Output, FileError> {
    let target = jail.entry(to)?;
    if exists(&target)? {
        return Err(FileError::Exists);
    }
    let part = Part::beside(&target)?;
    let mut found = Vec::new();
    for path in paths {
        let source = jail.entry(path)?;
        let name = source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or(FileError::Refused("nothing to compress"))?;
        walk(&source, name, &part.path, 0, &mut found)?;
    }
    let output = part.file.try_clone()?;
    match format {
        ArchiveFormat::Zip => {
            let mut zip = zip::ZipWriter::new(output);
            for (source, name, is_dir) in found {
                let options = zip::write::SimpleFileOptions::default()
                    .unix_permissions(mode_of(&fs::symlink_metadata(&source)?) & 0o777)
                    .large_file(true);
                if is_dir {
                    zip.add_directory(name, options).map_err(bad_archive)?;
                } else {
                    zip.start_file(name, options).map_err(bad_archive)?;
                    io::copy(&mut File::open(source)?, &mut zip)?;
                }
            }
            zip.finish().map_err(bad_archive)?.flush()?;
        }
        ArchiveFormat::TarGz => {
            let gzip = flate2::write::GzEncoder::new(output, flate2::Compression::default());
            let mut tar = tar::Builder::new(gzip);
            tar.follow_symlinks(false);
            for (source, name, is_dir) in found {
                if is_dir {
                    tar.append_dir(name, source)?;
                } else {
                    tar.append_file(name, &mut File::open(source)?)?;
                }
            }
            tar.into_inner()?.finish()?.flush()?;
        }
    }
    part.finish(&target)?;
    Ok(Output::Empty)
}

/// Unpacks into one folder, keeping count of what has been written.
struct Unpack<'a> {
    base: &'a Path,
    entries: usize,
    bytes: u64,
}

impl Unpack<'_> {
    /// Where an entry goes: plain names only, through real folders only.
    fn place(&mut self, name: &Path, is_dir: bool) -> Result<PathBuf, FileError> {
        self.entries += 1;
        if self.entries > MAX_ARCHIVE_ENTRIES {
            return Err(FileError::Refused("the archive has too many entries"));
        }
        let mut parts = Vec::new();
        for component in name.components() {
            match component {
                Component::Normal(part) => parts.push(part),
                Component::CurDir => {}
                _ => {
                    return Err(FileError::Refused(
                        "the archive names a path outside itself",
                    ));
                }
            }
        }
        if parts.len() > MAX_WALK_DEPTH {
            return Err(FileError::Refused("the archive is nested too deeply"));
        }
        let mut path = self.base.to_path_buf();
        for (index, part) in parts.iter().enumerate() {
            path.push(part);
            let folder = is_dir || index + 1 < parts.len();
            match fs::symlink_metadata(&path) {
                Ok(meta) if folder && !meta.is_dir() => {
                    return Err(FileError::Refused("a file or link is in the way"));
                }
                Ok(meta) if !folder && meta.is_dir() => return Err(FileError::Exists),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if folder {
                        fs::create_dir(&path)?;
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(path)
    }

    /// Replaces `target`; a link there is replaced, not written through.
    fn file(&mut self, target: &Path, from: &mut dyn Read, mode: u32) -> Result<(), FileError> {
        let mut part = Part::beside(target)?;
        let left = MAX_UNPACKED_BYTES - self.bytes;
        let copied = io::copy(&mut from.take(left + 1), &mut part.file)?;
        if copied > left {
            return Err(FileError::Refused("the archive unpacks to too much"));
        }
        self.bytes += copied;
        // Never setuid; always readable and writable by the owner.
        set_mode(&part.path, (mode & 0o755) | 0o600)?;
        part.finish(target)
    }
}

fn unzip<R: Read + Seek>(source: R, unpack: &mut Unpack<'_>) -> Result<(), FileError> {
    let mut zip = zip::ZipArchive::new(source).map_err(bad_archive)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(bad_archive)?;
        if entry.is_symlink() {
            continue;
        }
        let is_dir = entry.is_dir();
        let name = PathBuf::from(entry.name().map_err(bad_archive)?.into_owned());
        let target = unpack.place(&name, is_dir)?;
        if !is_dir {
            let mode = entry.unix_mode().unwrap_or(0o644);
            unpack.file(&target, &mut entry, mode)?;
        }
    }
    Ok(())
}

fn untar<R: Read>(source: R, unpack: &mut Unpack<'_>) -> Result<(), FileError> {
    let mut tar = tar::Archive::new(source);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        // Links and devices are left out.
        if !(kind.is_file() || kind.is_dir()) {
            continue;
        }
        let name = entry.path()?.into_owned();
        let target = unpack.place(&name, kind.is_dir())?;
        if kind.is_file() {
            let mode = entry.header().mode().unwrap_or(0o644);
            unpack.file(&target, &mut entry, mode)?;
        }
    }
    Ok(())
}

fn extract(jail: &Jail, path: &FilePath, to: &FilePath) -> Result<Output, FileError> {
    let source = jail.resolve(path)?;
    if !fs::metadata(&source)?.is_file() {
        return Err(FileError::Refused("that is not a file"));
    }
    let base = jail.resolve(to)?;
    if !base.is_dir() {
        return Err(FileError::Refused("the destination is not a folder"));
    }
    let mut unpack = Unpack {
        base: &base,
        entries: 0,
        bytes: 0,
    };
    let name = path.as_str().to_ascii_lowercase();
    let file = File::open(source)?;
    if name.ends_with(".zip") {
        unzip(file, &mut unpack)?;
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        untar(flate2::read::GzDecoder::new(file), &mut unpack)?;
    } else if name.ends_with(".tar") {
        untar(file, &mut unpack)?;
    } else {
        return Err(FileError::Refused(
            "only .zip, .tar.gz and .tar can be unpacked",
        ));
    }
    Ok(Output::Empty)
}

/// Carries out one action inside `root`. `body` holds `body_len` bytes for
/// [`FileAction::Write`].
pub fn perform(
    root: &Path,
    action: &FileAction,
    body: &mut dyn Read,
    body_len: u64,
) -> Result<Output, FileError> {
    let jail = Jail {
        root: fs::canonicalize(root)?,
    };
    let many = |paths: &[FilePath]| {
        if paths.is_empty() || paths.len() > MAX_ITEMS {
            Err(FileError::Refused("between 1 and 200 items"))
        } else {
            Ok(())
        }
    };
    match action {
        FileAction::List { path } => list(&jail, path),
        FileAction::Read { path } => read(&jail, path),
        FileAction::Write { path } => write(&jail, path, body, body_len),
        FileAction::Mkdir { path } => {
            fs::create_dir(jail.entry(path)?)?;
            Ok(Output::Empty)
        }
        FileAction::CreateFile { path } => {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(jail.entry(path)?)?;
            Ok(Output::Empty)
        }
        FileAction::Rename { from, to } => {
            let (from, to) = (jail.entry(from)?, jail.entry(to)?);
            if !exists(&from)? {
                return Err(FileError::NotFound);
            }
            if exists(&to)? {
                return Err(FileError::Exists);
            }
            fs::rename(from, to)?;
            Ok(Output::Empty)
        }
        FileAction::Delete { paths } => {
            many(paths)?;
            delete(&jail, paths)
        }
        FileAction::Chmod { path, mode } => {
            let target = jail.entry(path)?;
            if fs::symlink_metadata(&target)?.is_symlink() {
                return Err(FileError::Refused("a link has no mode of its own"));
            }
            set_mode(&target, *mode)?;
            Ok(Output::Empty)
        }
        FileAction::Compress { paths, to, format } => {
            many(paths)?;
            compress(&jail, paths, to, *format)
        }
        FileAction::Extract { path, to } => extract(&jail, path, to),
    }
}
