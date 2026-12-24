//! The logs a site's page may show: four named files, read-only, newest
//! lines last. Which file is a typed choice; nobody names a path.

use serde::{Deserialize, Serialize};

use crate::files::SearchQuery;
use crate::validation::ValidationError;

/// The most one answer carries, and what a download holds.
pub const MAX_LOG_BYTES: usize = 512 * 1024;
/// Longer lines are cut, so one runaway line cannot fill the window.
pub const MAX_LINE_BYTES: usize = 8 * 1024;
/// How far back from the end of a file a request looks.
pub const SCAN_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogSource {
    OpenrestyAccess,
    OpenrestyError,
    PhpFpm,
    PhpError,
}

impl LogSource {
    pub const ALL: [Self; 4] = [
        Self::OpenrestyAccess,
        Self::OpenrestyError,
        Self::PhpFpm,
        Self::PhpError,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::OpenrestyAccess => "access",
            Self::OpenrestyError => "error",
            Self::PhpFpm => "php-fpm",
            Self::PhpError => "php-error",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.key() == key)
    }

    pub fn file_name(self) -> &'static str {
        match self {
            Self::OpenrestyAccess => "access.log",
            Self::OpenrestyError => "error.log",
            Self::PhpFpm => "php-fpm.log",
            Self::PhpError => "php-error.log",
        }
    }

    /// Written by OpenResty as root, below the log root; the PHP logs are the
    /// site user's own, below the site's `logs` folder.
    pub fn is_web_server(self) -> bool {
        matches!(self, Self::OpenrestyAccess | Self::OpenrestyError)
    }
}

/// How many lines a page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct LogLines(u16);

impl LogLines {
    pub const CHOICES: [u16; 3] = [100, 250, 500];
    pub const DEFAULT: Self = Self(100);

    pub fn new(count: u16) -> Result<Self, ValidationError> {
        if Self::CHOICES.contains(&count) {
            Ok(Self(count))
        } else {
            Err(ValidationError::Log("100, 250 or 500 lines"))
        }
    }

    pub fn get(self) -> u16 {
        self.0
    }
}

impl TryFrom<u16> for LogLines {
    type Error = ValidationError;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<LogLines> for u16 {
    fn from(value: LogLines) -> Self {
        value.0
    }
}

/// What to read: the last `lines` lines that contain `filter`, or with no
/// count as much of the end as fits one answer (for a download).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRequest {
    pub source: LogSource,
    pub lines: Option<LogLines>,
    pub filter: Option<SearchQuery>,
}

/// Text from the end of a log. `from_start` says the bytes begin at the
/// file's first byte; otherwise the first line is a fragment and is dropped.
///
/// Control characters other than the tab are replaced, so a log cannot move
/// the cursor of a terminal or hide text in a page. The filter is plain text
/// and ignores case.
pub fn select(bytes: &[u8], from_start: bool, request: &LogRequest) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The text ends with a newline, which leaves an empty piece.
    if lines.last() == Some(&"") {
        lines.pop();
    }
    if !from_start && !lines.is_empty() {
        lines.remove(0);
    }
    let needle = request
        .filter
        .as_ref()
        .map(|query| query.as_str().to_lowercase());
    let wanted = request.lines.map(|lines| usize::from(lines.get()));

    let mut kept: Vec<String> = Vec::new();
    let mut size = 0;
    for line in lines.iter().rev() {
        if let Some(needle) = &needle
            && !line.to_lowercase().contains(needle.as_str())
        {
            continue;
        }
        let line = clean(line.trim_end_matches('\r'));
        if size + line.len() + 1 > MAX_LOG_BYTES {
            break;
        }
        size += line.len() + 1;
        kept.push(line);
        if wanted.is_some_and(|count| kept.len() >= count) {
            break;
        }
    }
    let any = !kept.is_empty();
    kept.reverse();
    let mut out = kept.join("\n");
    if any {
        out.push('\n');
    }
    out
}

fn clean(line: &str) -> String {
    let mut out = String::with_capacity(line.len().min(MAX_LINE_BYTES));
    for ch in line.chars() {
        if out.len() + ch.len_utf8() > MAX_LINE_BYTES {
            out.push('…');
            break;
        }
        // Direction marks and separators can reorder or hide the line.
        let hidden = matches!(ch, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        out.push(if hidden || (ch.is_control() && ch != '\t') {
            '\u{fffd}'
        } else {
            ch
        });
    }
    out
}

#[cfg(test)]
mod tests;
