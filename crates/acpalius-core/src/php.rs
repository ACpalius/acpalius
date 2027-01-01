//! Per-site PHP settings and web root. Everything here ends up in a config
//! file, so each value is checked when it is built.

use crate::models::Framework;
use crate::validation::{RelativePath, ValidationError};

const MAX_DIRECTIVES: usize = 50;
const MAX_VALUE_BYTES: usize = 200;
const MAX_SERVER_INI_BYTES: usize = 16_384;
const MAX_SERVER_INI_LINES: usize = 150;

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

/// One of [`SERVER_DIRECTIVES`]. It is a typed key, not a line of
/// configuration text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PhpDirectiveName(String);

/// Every directive the server settings accept. Anything else is refused: PHP
/// and its extensions have too many that load code or move files to name them.
pub const SERVER_DIRECTIVES: &[&str] = &[
    "memory_limit",
    "max_execution_time",
    "max_input_time",
    "max_input_vars",
    "max_input_nesting_level",
    "post_max_size",
    "upload_max_filesize",
    "max_file_uploads",
    "default_socket_timeout",
    "date.timezone",
    "error_reporting",
    "display_errors",
    "display_startup_errors",
    "log_errors",
    "expose_php",
    "allow_url_fopen",
    "zlib.output_compression",
    "session.gc_maxlifetime",
    "session.cookie_secure",
    "session.cookie_httponly",
    "session.use_strict_mode",
    "opcache.enable",
    "opcache.enable_cli",
    "opcache.memory_consumption",
    "opcache.interned_strings_buffer",
    "opcache.max_accelerated_files",
    "opcache.validate_timestamps",
    "opcache.revalidate_freq",
    "opcache.jit",
    "opcache.jit_buffer_size",
    "opcache.save_comments",
    "opcache.max_wasted_percentage",
    "opcache.file_update_protection",
    "opcache.enable_file_override",
    "realpath_cache_size",
    "realpath_cache_ttl",
    "output_buffering",
    "short_open_tag",
    "html_errors",
    "ignore_repeated_errors",
    "log_errors_max_len",
    "file_uploads",
    "pcre.jit",
    "zend.exception_ignore_args",
    "session.cookie_lifetime",
    "session.cookie_samesite",
    "session.use_only_cookies",
    "session.gc_probability",
    "session.gc_divisor",
    "disable_functions",
];

/// What a server directive takes. The settings form and the check of a value
/// both come from here, so the form never offers what the check refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectiveInput {
    Switch,
    Number(u32, u32),
    /// A size such as `256M`, in bytes between the two.
    Size(u64, u64),
    Choice(&'static [&'static str]),
    Text,
}

pub fn directive_input(name: &str) -> DirectiveInput {
    match name {
        "display_errors"
        | "display_startup_errors"
        | "log_errors"
        | "expose_php"
        | "allow_url_fopen"
        | "zlib.output_compression"
        | "session.cookie_secure"
        | "session.cookie_httponly"
        | "session.use_strict_mode"
        | "session.use_only_cookies"
        | "opcache.enable"
        | "opcache.enable_cli"
        | "opcache.validate_timestamps"
        | "opcache.save_comments"
        | "opcache.enable_file_override"
        | "short_open_tag"
        | "html_errors"
        | "ignore_repeated_errors"
        | "file_uploads"
        | "pcre.jit"
        | "zend.exception_ignore_args" => DirectiveInput::Switch,
        "max_execution_time" | "max_input_time" | "default_socket_timeout" => {
            DirectiveInput::Number(0, 86_400)
        }
        "max_input_vars" => DirectiveInput::Number(1, 100_000),
        "max_input_nesting_level" => DirectiveInput::Number(1, 1_000),
        "max_file_uploads" => DirectiveInput::Number(0, 1_000),
        "session.gc_maxlifetime" | "session.cookie_lifetime" => {
            DirectiveInput::Number(0, 31_536_000)
        }
        "session.gc_probability" => DirectiveInput::Number(0, 100),
        "session.gc_divisor" => DirectiveInput::Number(1, 10_000),
        "opcache.memory_consumption" => DirectiveInput::Number(8, 4_096),
        "opcache.interned_strings_buffer" => DirectiveInput::Number(1, 64),
        "opcache.max_accelerated_files" => DirectiveInput::Number(200, 1_000_000),
        "opcache.revalidate_freq" => DirectiveInput::Number(0, 86_400),
        "opcache.max_wasted_percentage" => DirectiveInput::Number(1, 50),
        "opcache.file_update_protection" => DirectiveInput::Number(0, 3_600),
        "realpath_cache_ttl" => DirectiveInput::Number(0, 86_400),
        "output_buffering" => DirectiveInput::Number(0, 1_048_576),
        "log_errors_max_len" => DirectiveInput::Number(0, 1_048_576),
        "memory_limit" | "post_max_size" | "upload_max_filesize" => {
            DirectiveInput::Size(1_048_576, 8_589_934_592)
        }
        "opcache.jit_buffer_size" => DirectiveInput::Size(0, 17_179_869_184),
        "realpath_cache_size" => DirectiveInput::Size(0, 1_073_741_824),
        "session.cookie_samesite" => DirectiveInput::Choice(&["Lax", "Strict", "None"]),
        _ => DirectiveInput::Text,
    }
}

impl PhpDirectiveName {
    fn parse(input: &str) -> Result<Self, ValidationError> {
        let name = input.to_ascii_lowercase();
        if !SERVER_DIRECTIVES.contains(&name.as_str()) {
            return Err(ValidationError::Unsupported("PHP directive"));
        }
        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for PhpDirectiveName {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<PhpDirectiveName> for String {
    fn from(value: PhpDirectiveName) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PhpDirectiveValue(String);

impl PhpDirectiveValue {
    fn parse(input: &str) -> Result<Self, ValidationError> {
        if is_directive_value(input) {
            Ok(Self(input.to_owned()))
        } else {
            Err(ValidationError::Unsupported("PHP directive value"))
        }
    }

    fn valid_for(name: &PhpDirectiveName, input: &str) -> bool {
        let name = name.as_str();
        let valid = match directive_input(name) {
            DirectiveInput::Switch => matches!(
                input.to_ascii_lowercase().as_str(),
                "on" | "off" | "true" | "false" | "yes" | "no" | "1" | "0"
            ),
            DirectiveInput::Number(min, max) => input
                .parse::<u32>()
                .is_ok_and(|number| (min..=max).contains(&number)),
            DirectiveInput::Size(min, max) => {
                Self::parse_ini_size(input).is_some_and(|size| (min..=max).contains(&size))
                    || (name == "memory_limit" && input == "-1")
            }
            DirectiveInput::Choice(words) => words.contains(&input),
            DirectiveInput::Text => match name {
                "date.timezone" => Self::valid_timezone(input),
                "opcache.jit" => {
                    matches!(
                        input.to_ascii_lowercase().as_str(),
                        "disable" | "off" | "function" | "tracing"
                    ) || input.parse::<u32>().is_ok_and(|number| number <= 65_535)
                }
                // Function names only.
                "disable_functions" => input.split(',').all(|name| {
                    !name.is_empty()
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                }),
                _ => true,
            },
        };
        is_directive_value(input) && (!input.contains('/') || name == "date.timezone") && valid
    }

    fn parse_ini_size(input: &str) -> Option<u64> {
        let (number, multiplier) = if let Some(number) =
            input.strip_suffix('K').or_else(|| input.strip_suffix('k'))
        {
            (number, 1_024_u64)
        } else if let Some(number) = input.strip_suffix('M').or_else(|| input.strip_suffix('m')) {
            (number, 1_048_576_u64)
        } else if let Some(number) = input.strip_suffix('G').or_else(|| input.strip_suffix('g')) {
            (number, 1_073_741_824_u64)
        } else {
            (input, 1_u64)
        };
        number.parse::<u64>().ok()?.checked_mul(multiplier)
    }

    fn valid_timezone(input: &str) -> bool {
        !input.is_empty()
            && input.len() <= 64
            && input.split('/').all(|part| {
                !part.is_empty()
                    && part.starts_with(|c: char| c.is_ascii_alphabetic())
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
            })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for PhpDirectiveValue {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<PhpDirectiveValue> for String {
    fn from(value: PhpDirectiveValue) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhpDirective {
    name: PhpDirectiveName,
    value: PhpDirectiveValue,
}

/// Validated, typed PHP overrides. IPC serializes checked directive names and
/// scalar values, never the administrator's raw configuration text.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<PhpDirective>", into = "Vec<PhpDirective>")]
pub struct PhpIni(Vec<PhpDirective>);

impl PhpIni {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if input.len() > MAX_SERVER_INI_BYTES || input.lines().count() > MAX_SERVER_INI_LINES {
            return Err(ValidationError::Unsupported("PHP server configuration"));
        }
        let mut directives = Vec::new();
        for line in input.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let Some((name, value)) = line.split_once('=') else {
                return Err(ValidationError::Unsupported("PHP directive"));
            };
            let name = PhpDirectiveName::parse(name.trim())?;
            if directives
                .iter()
                .any(|directive: &PhpDirective| directive.name.eq(&name))
            {
                return Err(ValidationError::Unsupported("duplicate PHP directive"));
            }
            let value = PhpDirectiveValue::parse(value.trim())?;
            if !PhpDirectiveValue::valid_for(&name, value.as_str()) {
                return Err(ValidationError::Unsupported("PHP directive value"));
            }
            directives.push(PhpDirective { name, value });
        }
        Ok(Self(directives))
    }

    /// The value set for `name`, if any.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|directive| directive.name.as_str() == name)
            .map(|directive| directive.value.as_str())
    }

    /// The same overrides with `name` set to `value`, or removed when `value`
    /// is `None`. The result is checked like any other.
    pub fn with(&self, name: &str, value: Option<&str>) -> Result<Self, ValidationError> {
        let name = PhpDirectiveName::parse(name)?;
        let mut directives: Vec<PhpDirective> = self
            .0
            .iter()
            .filter(|directive| directive.name != name)
            .cloned()
            .collect();
        if let Some(value) = value {
            directives.push(PhpDirective {
                name,
                value: PhpDirectiveValue::parse(value)?,
            });
        }
        Self::try_from(directives)
    }

    pub fn text(&self) -> String {
        self.0
            .iter()
            .map(|directive| format!("{} = {}", directive.name.as_str(), directive.value.as_str()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl TryFrom<Vec<PhpDirective>> for PhpIni {
    type Error = ValidationError;

    fn try_from(directives: Vec<PhpDirective>) -> Result<Self, Self::Error> {
        if directives.len() > MAX_SERVER_INI_LINES {
            return Err(ValidationError::Unsupported("PHP server configuration"));
        }
        let mut names = Vec::new();
        for directive in &directives {
            if names.contains(&directive.name) {
                return Err(ValidationError::Unsupported("duplicate PHP directive"));
            }
            if !PhpDirectiveValue::valid_for(&directive.name, directive.value.as_str()) {
                return Err(ValidationError::Unsupported("PHP directive value"));
            }
            names.push(directive.name.clone());
        }
        let total = directives.iter().fold(0usize, |size, directive| {
            size.saturating_add(directive.name.as_str().len())
                .saturating_add(directive.value.as_str().len())
                .saturating_add(4)
        });
        if total > MAX_SERVER_INI_BYTES {
            return Err(ValidationError::Unsupported("PHP server configuration"));
        }
        Ok(Self(directives))
    }
}

impl From<PhpIni> for Vec<PhpDirective> {
    fn from(value: PhpIni) -> Self {
        value.0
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

/// The directory below a site's project root that the web server serves;
/// empty serves the project root itself.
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
            Framework::Generic | Framework::Whmcs | Framework::Opencart => Self::default(),
            Framework::Laravel | Framework::Symfony | Framework::Cpalius => Self("public".into()),
        }
    }

    /// The initial document root for a new site.
    pub fn for_new_site(framework: Framework) -> Option<Self> {
        match framework {
            Framework::Generic | Framework::Whmcs | Framework::Opencart => Some(Self::default()),
            Framework::Laravel | Framework::Symfony | Framework::Cpalius => None,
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

/// A ready-made set of server settings. Settings a site has of its own
/// (memory, upload size, run time) are not part of it: they would win anyway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhpPreset {
    Security,
    Balanced,
    Performance,
}

impl PhpPreset {
    pub fn parse(text: &str) -> Result<Self, ValidationError> {
        match text {
            "security" => Ok(Self::Security),
            "balanced" => Ok(Self::Balanced),
            "performance" => Ok(Self::Performance),
            _ => Err(ValidationError::Unsupported("PHP preset")),
        }
    }

    /// Each directive any preset touches, and its value in this one; `None`
    /// leaves it to PHP, so switching presets takes the stricter ones back.
    fn values(self) -> [(&'static str, Option<&'static str>); 22] {
        let strict = self == Self::Security;
        let fast = self == Self::Performance;
        let pick = |normal, performance| Some(if fast { performance } else { normal });
        [
            ("expose_php", Some("Off")),
            ("display_errors", Some("Off")),
            ("display_startup_errors", Some("Off")),
            ("log_errors", Some("On")),
            ("zend.exception_ignore_args", Some("On")),
            ("allow_url_fopen", Some(if strict { "Off" } else { "On" })),
            (
                "disable_functions",
                strict.then_some("exec,passthru,shell_exec,system,proc_open,popen"),
            ),
            ("session.use_strict_mode", Some("On")),
            ("session.use_only_cookies", Some("On")),
            ("session.cookie_httponly", Some("On")),
            ("session.cookie_secure", strict.then_some("On")),
            ("session.cookie_samesite", Some("Lax")),
            ("opcache.enable", Some("On")),
            ("opcache.memory_consumption", pick("128", "192")),
            (
                "opcache.interned_strings_buffer",
                Some(match self {
                    Self::Security => "8",
                    Self::Balanced => "16",
                    Self::Performance => "32",
                }),
            ),
            ("opcache.max_accelerated_files", pick("10000", "20000")),
            ("opcache.validate_timestamps", Some("On")),
            ("opcache.revalidate_freq", pick("2", "60")),
            ("opcache.jit", pick("disable", "tracing")),
            ("opcache.jit_buffer_size", pick("0", "64M")),
            ("realpath_cache_size", pick("4096K", "8192K")),
            ("realpath_cache_ttl", pick("120", "600")),
        ]
    }

    /// `ini` with this preset written into it.
    pub fn apply(self, ini: &PhpIni) -> Result<PhpIni, ValidationError> {
        self.values()
            .iter()
            .try_fold(ini.clone(), |ini, (name, value)| ini.with(name, *value))
    }
}

#[cfg(test)]
mod tests;
