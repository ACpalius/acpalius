//! What the file manager asks the daemon to do inside one site.
//!
//! The daemon carries these out as the site's own user, so the kernel already
//! confines them to what that user can reach. [`FilePath`] keeps requests
//! below the site directory on top of that.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::validation::ValidationError;

const MAX_PATH_BYTES: usize = 4096;
const MAX_NAME_BYTES: usize = 255;
/// Items one request may name.
pub const MAX_ITEMS: usize = 200;

/// A path below the site directory; empty means the directory itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FilePath(String);

impl FilePath {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = |reason| Err(ValidationError::Path(reason));
        if input.len() > MAX_PATH_BYTES {
            return fail("the path is too long");
        }
        if input.chars().any(char::is_control) {
            return fail("control characters are not allowed");
        }
        if !input.is_empty() {
            for part in input.split('/') {
                if part.is_empty() || part == "." || part == ".." {
                    return fail("absolute paths, '.', '..' and empty names are not allowed");
                }
                if part.len() > MAX_NAME_BYTES {
                    return fail("a name is too long");
                }
            }
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The site folder or one of its main folders: kept in place.
    pub fn is_protected(&self) -> bool {
        self.is_root() || PROTECTED_TOP.contains(&self.0.as_str())
    }

    /// The project folder, `htdocs/<domain>`: what the site serves. It stays
    /// in place like the main folders; what is inside it can change freely.
    pub fn is_project_folder(&self) -> bool {
        let mut parts = self.0.split('/');
        parts.next() == Some("htdocs") && parts.next().is_some() && parts.next().is_none()
    }

    /// The first part, which says which main folder the path is in.
    pub fn top(&self) -> &str {
        self.0.split('/').next().unwrap_or_default()
    }
}

impl TryFrom<String> for FilePath {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<FilePath> for String {
    fn from(value: FilePath) -> Self {
        value.0
    }
}

impl fmt::Display for FilePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Permission bits without setuid, setgid and sticky.
fn plain_mode<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u32, D::Error> {
    let mode = u32::deserialize(input)?;
    if mode <= 0o777 {
        Ok(mode)
    } else {
        Err(serde::de::Error::custom("mode must be at most 0777"))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChmodScope {
    #[default]
    Both,
    Files,
    Dirs,
}

/// The folders every site has; they and the site folder itself cannot be
/// removed, moved or renamed from the file manager.
pub const PROTECTED_TOP: [&str; 3] = ["htdocs", "tmp", "logs"];

/// A file name made safe for an upload: no separators or control characters,
/// not `.` or `..`, at most 255 bytes. `None` when nothing is left.
pub fn sanitize_name(name: &str) -> Option<String> {
    let mut clean: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '/' | '\\') { '_' } else { c })
        .collect();
    clean = clean.trim().to_owned();
    while clean.len() > MAX_NAME_BYTES {
        clean.pop();
    }
    (!matches!(clean.as_str(), "" | "." | "..")).then_some(clean)
}

/// What is looked for: one to a hundred characters of plain text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SearchQuery(String);

impl SearchQuery {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let input = input.trim();
        if input.is_empty() || input.chars().count() > 100 || input.chars().any(char::is_control) {
            return Err(ValidationError::Path(
                "a search is 1 to 100 characters of text",
            ));
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SearchQuery {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<SearchQuery> for String {
    fn from(value: SearchQuery) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub path: String,
    pub kind: EntryKind,
    /// The first line that matched, for a content search.
    pub line: Option<u32>,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    /// The search stopped at a limit before it was through.
    pub truncated: bool,
}

/// Most hits a search returns.
pub const MAX_SEARCH_HITS: usize = 200;

/// Largest text the editor opens or checks.
pub const MAX_EDIT_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxIssue {
    /// From 1.
    pub line: u32,
    /// From 1; 0 when the parser gives only a line.
    pub column: u32,
    pub message: String,
}

/// What a syntax check found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxReport {
    /// False when the daemon has no check for this kind of file.
    pub checked: bool,
    /// The parser used, for the editor's status line.
    pub tool: String,
    pub issues: Vec<SyntaxIssue>,
}

/// What an extraction did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractReport {
    pub files: u64,
    pub bytes: u64,
    /// Existing files left as they were.
    pub skipped: u64,
}

/// What a repair did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairReport {
    pub changed: u64,
    /// Links, shared hard links and other mounts are left alone.
    pub skipped: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArchiveFormat {
    #[serde(rename = "zip")]
    Zip,
    #[serde(rename = "tar.gz")]
    TarGz,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FileAction {
    List {
        path: FilePath,
    },
    Read {
        path: FilePath,
    },
    /// Replaces or creates a file with the bytes that follow the request.
    Write {
        path: FilePath,
    },
    Mkdir {
        path: FilePath,
    },
    CreateFile {
        path: FilePath,
    },
    Rename {
        from: FilePath,
        to: FilePath,
    },
    Delete {
        paths: Vec<FilePath>,
    },
    /// Sets the permission bits; below a folder only when `recursive`.
    Chmod {
        path: FilePath,
        #[serde(deserialize_with = "plain_mode")]
        mode: u32,
        #[serde(default)]
        recursive: bool,
        /// Which of the entries below a folder a recursive change reaches.
        #[serde(default)]
        scope: ChmodScope,
    },
    /// A copy that never follows links; the target must not exist.
    Copy {
        from: FilePath,
        to: FilePath,
    },
    /// Gives files back to the site's own account. Carried out by the daemon,
    /// below `htdocs`, `tmp` and `logs` only; there is no way to name an owner.
    Repair {
        paths: Vec<FilePath>,
        #[serde(default)]
        recursive: bool,
    },
    /// With `overwrite`, an archive of that name is replaced.
    Compress {
        paths: Vec<FilePath>,
        to: FilePath,
        format: ArchiveFormat,
        #[serde(default)]
        overwrite: bool,
    },
    /// Checks the bytes that follow the request as if they were the file at
    /// `path`, for syntax only: nothing is run and nothing is saved. The
    /// answer is a [`SyntaxReport`].
    Check {
        path: FilePath,
    },
    /// Names, and with `content` the text of small files, below a folder.
    /// Bounded in entries, time and result size; the answer is a
    /// [`SearchResult`].
    Search {
        path: FilePath,
        query: SearchQuery,
        #[serde(default)]
        content: bool,
    },
    /// The end of one of the site's logs as text, filtered and limited by the
    /// request. Read-only. The daemon reads the web server's logs itself and
    /// the PHP logs as the site's user; the answer is plain text.
    Log {
        request: crate::logs::LogRequest,
    },
    /// Empties one of the site's logs and removes its rotated copies.
    LogClear {
        source: crate::logs::LogSource,
    },
    /// Unpacks a `.zip`, `.tar.gz`, `.tgz` or `.tar` into a directory; the
    /// answer is an [`ExtractReport`]. Files that already exist are skipped
    /// unless `overwrite`.
    Extract {
        path: FilePath,
        to: FilePath,
        #[serde(default)]
        overwrite: bool,
    },
}

impl ArchiveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => ".zip",
            Self::TarGz => ".tar.gz",
        }
    }
}

const ARCHIVE_EXTENSIONS: [&str; 4] = [".tar.gz", ".tgz", ".zip", ".tar"];

/// Whether a name is something "extract" can open.
pub fn is_archive_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ARCHIVE_EXTENSIONS.iter().any(|ext| name.ends_with(ext))
}

/// `backup.zip` unpacks into `backup`.
pub fn extract_folder_name(archive: &str) -> String {
    let lower = archive.to_ascii_lowercase();
    for ext in ARCHIVE_EXTENSIONS {
        if lower.ends_with(ext) && archive.len() > ext.len() {
            return archive[..archive.len() - ext.len()].to_owned();
        }
    }
    format!("{archive}-extracted")
}

/// `YYYYMMDD-HHMM` of a Unix time, in UTC.
pub fn stamp(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let rest = unix_seconds.rem_euclid(86_400);
    // Days since 1970 to a calendar date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// The name an archive of `names` gets by default: one item gives
/// `<item>.zip`; several give `<folder>-<date>-<time>.zip`.
pub fn default_archive_name(
    names: &[&str],
    folder: &str,
    unix_seconds: i64,
    format: ArchiveFormat,
) -> String {
    let base = match names {
        [one] => (*one).to_owned(),
        _ => {
            let folder = folder.rsplit('/').next().unwrap_or_default();
            let folder = if folder.is_empty() { "archive" } else { folder };
            format!("{folder}-{}", stamp(unix_seconds))
        }
    };
    format!("{base}{}", format.extension())
}

impl FileAction {
    /// Whether the site's files stay as they are.
    pub fn reads_only(&self) -> bool {
        matches!(
            self,
            Self::List { .. }
                | Self::Read { .. }
                | Self::Check { .. }
                | Self::Search { .. }
                | Self::Log { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Directory,
    File,
    Link,
    Other,
}

/// One line of a directory listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub kind: EntryKind,
    /// A link that leads to a directory inside the site can be opened.
    pub opens: bool,
    pub size: u64,
    pub mode: u32,
    /// Account and group names, or their numbers when `/etc` has no name.
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub group: String,
    /// Seconds since 1970.
    pub modified: i64,
}

#[cfg(test)]
mod tests;
