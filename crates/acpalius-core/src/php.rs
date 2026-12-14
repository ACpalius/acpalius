//! Per-site PHP settings and web root. Everything here ends up in a config
//! file, so each value is checked when it is built.

use crate::models::Framework;
use crate::validation::{RelativePath, ValidationError};

const MAX_DIRECTIVES: usize = 50;
const MAX_VALUE_BYTES: usize = 200;

/// Set by the panel's own fields, or able to load code into PHP or move its
/// files out of the site.
const RESERVED: &[&str] = &[
    "error_log",
    "extension",
    "extension_dir",
    "max_execution_time",
    "max_input_time",
    "max_input_vars",
    "memory_limit",
    "open_basedir",
    "post_max_size",
    "sys_temp_dir",
    "upload_max_filesize",
    "upload_tmp_dir",
    "zend_extension",
];

/// The numbers of the PHP settings card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhpValues {
    pub memory_limit_mb: u32,
    pub max_execution_time: u32,
    pub max_input_time: u32,
    pub max_input_vars: u32,
    pub post_max_size_mb: u32,
    pub upload_max_filesize_mb: u32,
}

impl Default for PhpValues {
    fn default() -> Self {
        Self {
            memory_limit_mb: 256,
            max_execution_time: 60,
            max_input_time: 60,
            max_input_vars: 1000,
            post_max_size_mb: 64,
            upload_max_filesize_mb: 64,
        }
    }
}

/// `name = value` lines an administrator adds to the site's pool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhpDirectives {
    text: String,
    pairs: Vec<(String, String)>,
}

fn is_directive_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('.').all(|part| {
            part.starts_with(|c: char| c.is_ascii_lowercase())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// Printable ASCII without what an INI parser reads as anything but text:
/// quotes, comments, sections, `$` expansion and escapes.
fn is_directive_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_VALUE_BYTES
        && value.bytes().all(|b| {
            (b == b' ' || b.is_ascii_graphic())
                && !matches!(
                    b,
                    b'"' | b'\'' | b';' | b'#' | b'$' | b'\\' | b'[' | b']' | b'='
                )
        })
}

impl PhpDirectives {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = Err(ValidationError::Unsupported("PHP directive"));
        let mut pairs = Vec::new();
        let mut lines = Vec::new();
        // Textareas send CRLF.
        for line in input.lines().map(str::trim) {
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                if line.chars().any(char::is_control) || line.len() > MAX_VALUE_BYTES {
                    return fail;
                }
                lines.push(line);
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                return fail;
            };
            let (name, value) = (name.trim(), value.trim());
            if !is_directive_name(name)
                || !is_directive_value(value)
                || RESERVED.contains(&name)
                || pairs.len() == MAX_DIRECTIVES
            {
                return fail;
            }
            pairs.push((name.to_owned(), value.to_owned()));
            lines.push(line);
        }
        Ok(Self {
            text: lines.join("\n").trim().to_owned(),
            pairs,
        })
    }

    /// As typed, for the form and the database.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn pairs(&self) -> &[(String, String)] {
        &self.pairs
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhpSettings {
    values: PhpValues,
    directives: PhpDirectives,
}

impl PhpSettings {
    pub const MEMORY_MB: (u32, u32) = (32, 8192);
    pub const SECONDS: (u32, u32) = (1, 3600);
    pub const INPUT_VARS: (u32, u32) = (100, 100_000);
    pub const SIZE_MB: (u32, u32) = (1, 4096);

    pub fn new(values: PhpValues, directives: &str) -> Result<Self, ValidationError> {
        let check = |field, value, (min, max): (u32, u32)| {
            if (min..=max).contains(&value) {
                Ok(())
            } else {
                Err(ValidationError::OutOfRange { field, min, max })
            }
        };
        check("memory_limit", values.memory_limit_mb, Self::MEMORY_MB)?;
        check(
            "max_execution_time",
            values.max_execution_time,
            Self::SECONDS,
        )?;
        check("max_input_time", values.max_input_time, Self::SECONDS)?;
        check("max_input_vars", values.max_input_vars, Self::INPUT_VARS)?;
        check("post_max_size", values.post_max_size_mb, Self::SIZE_MB)?;
        check(
            "upload_max_filesize",
            values.upload_max_filesize_mb,
            (Self::SIZE_MB.0, values.post_max_size_mb),
        )?;
        Ok(Self {
            values,
            directives: PhpDirectives::parse(directives)?,
        })
    }

    pub fn values(&self) -> PhpValues {
        self.values
    }

    pub fn directives(&self) -> &PhpDirectives {
        &self.directives
    }
}

/// The directory below `current` that the web server serves; empty serves
/// `current` itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebRoot(String);

impl WebRoot {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let path = input.trim().trim_matches('/');
        if path.is_empty() {
            return Ok(Self::default());
        }
        Ok(Self(RelativePath::parse(path)?.as_str().to_owned()))
    }

    pub fn default_for(framework: Framework) -> Self {
        match framework {
            Framework::Generic => Self::default(),
            Framework::Laravel | Framework::Symfony => Self("public".into()),
        }
    }

    /// Where a site created now keeps its files. Plain PHP sites get their own
    /// folder; the other frameworks serve `public` anyway.
    pub fn for_new_site(framework: Framework) -> Option<Self> {
        match framework {
            Framework::Generic => Some(Self("htdocs".into())),
            Framework::Laravel | Framework::Symfony => None,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn below(&self, base: &str) -> String {
        if self.0.is_empty() {
            base.to_owned()
        } else {
            format!("{base}/{}", self.0)
        }
    }
}

#[cfg(test)]
mod tests;
