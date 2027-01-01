//! Bringing a file from another server straight into a site, without it going
//! through the person's own computer.

use serde::{Deserialize, Serialize};

use crate::files::{FilePath, sanitize_name};
use crate::validation::SiteId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum FetchAction {
    Start { site_id: SiteId, order: FetchOrder },
    Status { site_id: SiteId },
    Cancel { site_id: SiteId },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchOrder {
    /// May carry a user name and password, so it is never logged.
    pub url: String,
    pub folder: FilePath,
    pub name: String,
    #[serde(default)]
    pub overwrite: bool,
    /// Unpack the archive into the folder afterwards.
    #[serde(default)]
    pub extract: bool,
    /// Ask the malware scanner to look at the folder afterwards.
    #[serde(default)]
    pub scan: bool,
}

impl std::fmt::Debug for FetchOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchOrder")
            .field("folder", &self.folder)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchState {
    pub running: bool,
    pub name: String,
    pub bytes: u64,
    /// As the other server announced it.
    pub total: Option<u64>,
    /// Why it stopped without the file.
    pub error: Option<String>,
    /// What else was done, or could not be.
    pub notes: Vec<FetchNote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchNote {
    Extracted,
    ExtractFailed,
    ScanQueued,
    ScanNotPossible,
}

/// A web or FTP address that can be written into a curl configuration line.
pub fn fetch_url(input: &str) -> Option<&str> {
    let input = input.trim();
    let (scheme, rest) = input.split_once("://")?;
    let known = ["http", "https", "ftp", "ftps"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known));
    let plain = input.len() <= 2000
        && !input
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\\');
    (known && plain && !rest.is_empty() && !rest.starts_with('/')).then_some(input)
}

/// The last part of the address's path, as a file name.
pub fn name_from_url(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let path = rest.split(['?', '#']).next()?;
    let (_, path) = path.split_once('/')?;
    sanitize_name(path.rsplit('/').next()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_and_ftp_addresses_are_taken() {
        assert!(fetch_url(" https://example.com/a.zip ").is_some());
        assert!(fetch_url("ftp://user:p%40ss@example.com/a.zip").is_some());
        for bad in [
            "file:///etc/passwd",
            "gopher://x/1",
            "https:///a",
            "https://a.com/a\"\noutput = \"/etc/x",
            "a.com/b",
        ] {
            assert!(fetch_url(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_name_comes_from_the_path() {
        let name = |url| name_from_url(url);
        assert_eq!(
            name("https://a.com/x/b.zip?token=1").as_deref(),
            Some("b.zip")
        );
        assert_eq!(name("https://a.com/"), None);
        assert_eq!(name("https://a.com"), None);
        assert_eq!(name("https://a.com/x/.."), None);
    }
}
