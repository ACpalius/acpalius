//! A scheduled web request. Every part is validated, and the daemon turns it
//! into a `curl` config file, so none of it is ever a command line.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::fail;
use crate::validation::{DomainName, ValidationError};

const MAX_URL_BYTES: usize = 500;
const MAX_HEADERS: usize = 10;
const MAX_HEADER_BYTES: usize = 500;
const MAX_DATA_BYTES: usize = 2000;

#[derive(Clone, PartialEq, Eq)]
pub struct HttpCall {
    url: String,
    post: bool,
    headers: Vec<String>,
    data: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    post: bool,
    #[serde(default)]
    headers: Vec<String>,
    #[serde(default)]
    data: Option<String>,
}

impl HttpCall {
    pub fn new(
        url: &str,
        post: bool,
        headers: Vec<String>,
        data: Option<String>,
    ) -> Result<Self, ValidationError> {
        check_url(url)?;
        if headers.len() > MAX_HEADERS {
            return fail("at most 10 headers");
        }
        for header in &headers {
            // `@file` would make curl read the headers from a file.
            let named = header.split_once(':').is_some_and(|(name, _)| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            });
            if !named || header.len() > MAX_HEADER_BYTES || header.chars().any(char::is_control) {
                return fail("a header is written 'Name: value'");
            }
        }
        if data
            .as_ref()
            .is_some_and(|d| d.len() > MAX_DATA_BYTES || d.chars().any(char::is_control))
        {
            return fail("the request body is at most 2000 characters on one line");
        }
        Ok(Self {
            url: url.to_owned(),
            post,
            headers,
            data,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn is_post(&self) -> bool {
        self.post
    }

    pub fn headers(&self) -> &[String] {
        &self.headers
    }

    /// Method, address without its query, and the names of the headers.
    pub fn describe(&self) -> String {
        let method = if self.post { "POST" } else { "GET" };
        let address = match self.url.split_once('?') {
            Some((address, _)) => format!("{address}?…"),
            None => self.url.clone(),
        };
        let names: Vec<&str> = self
            .headers
            .iter()
            .filter_map(|h| h.split_once(':').map(|(name, _)| name))
            .collect();
        if names.is_empty() {
            format!("{method} {address}")
        } else {
            format!("{method} {address} ({}: …)", names.join(", "))
        }
    }

    /// What goes into the `args` column, beside the address.
    pub(super) fn stored(&self) -> String {
        serde_json::to_string(&Stored {
            post: self.post,
            headers: self.headers.clone(),
            data: self.data.clone(),
        })
        .unwrap_or_default()
    }

    pub(super) fn from_stored(url: &str, args: &str) -> Result<Self, ValidationError> {
        let Ok(stored) = serde_json::from_str::<Stored>(args) else {
            return fail("the stored request cannot be read");
        };
        Self::new(url, stored.post, stored.headers, stored.data)
    }

    /// The `curl --config` file.
    pub fn curl_config(&self) -> String {
        let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
        let mut lines = vec![
            "silent".to_owned(),
            "show-error".to_owned(),
            "fail".to_owned(),
            "location".to_owned(),
            "globoff".to_owned(),
            "max-redirs = 5".to_owned(),
            "max-time = 290".to_owned(),
            "proto = \"=http,https\"".to_owned(),
            format!("url = \"{}\"", quoted(&self.url)),
        ];
        lines.extend(
            self.headers
                .iter()
                .map(|h| format!("header = \"{}\"", quoted(h))),
        );
        match &self.data {
            Some(data) => lines.push(format!("data-raw = \"{}\"", quoted(data))),
            None if self.post => lines.push("request = \"POST\"".to_owned()),
            None => {}
        }
        lines.push(String::new());
        lines.join("\n")
    }
}

/// Header values and the body may be secrets: they stay out of logs.
impl fmt::Debug for HttpCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

/// `http` or `https` to a domain name: no address literal, no single-label
/// name such as `localhost`, no user name in the address.
fn check_url(url: &str) -> Result<(), ValidationError> {
    const BAD: &str = "the address must be http:// or https:// with a domain name";
    let printable = url.bytes().all(|b| b.is_ascii_graphic());
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .filter(|_| printable && url.len() <= MAX_URL_BYTES)
    else {
        return fail(BAD);
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
    let port_ok = port.is_empty() || port.parse::<u16>().is_ok_and(|p| p > 0);
    if !port_ok || DomainName::parse(host).is_err() {
        return fail(BAD);
    }
    Ok(())
}
