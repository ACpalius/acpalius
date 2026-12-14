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
    Chmod {
        path: FilePath,
        #[serde(deserialize_with = "plain_mode")]
        mode: u32,
    },
    Compress {
        paths: Vec<FilePath>,
        to: FilePath,
        format: ArchiveFormat,
    },
    /// Unpacks a `.zip`, `.tar.gz`, `.tgz` or `.tar` into a directory.
    Extract {
        path: FilePath,
        to: FilePath,
    },
}

impl FileAction {
    /// Whether the site's files stay as they are.
    pub fn reads_only(&self) -> bool {
        matches!(self, Self::List { .. } | Self::Read { .. })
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
    /// Seconds since 1970.
    pub modified: i64,
}

#[cfg(test)]
mod tests;
