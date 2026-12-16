//! What a WordPress installation asks: the title, the first administrator and
//! whether it is a network of sites. Each value is checked here, because WP-CLI
//! receives them as arguments of a command that runs as the site's user.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::admin::EmailAddress;
use crate::validation::ValidationError;

fn fail<T>(what: &'static str) -> Result<T, ValidationError> {
    Err(ValidationError::Unsupported(what))
}

/// The name of the site, as WordPress shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WpTitle(String);

impl WpTitle {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let text = input.trim();
        if text.is_empty() || text.chars().count() > 100 || text.chars().any(char::is_control) {
            return fail("site title");
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The administrator's login: letters, digits and `_ . -`, starting with a
/// letter or digit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WpUser(String);

impl WpUser {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let ok = (3..=60).contains(&input.len())
            && input.starts_with(|c: char| c.is_ascii_alphanumeric())
            && input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
        if !ok {
            return fail("WordPress user name");
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Any password the person likes, without control characters. It goes to WP-CLI
/// on its standard input and is never stored or logged here.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WpPassword(String);

impl WpPassword {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if input.is_empty() || input.chars().count() > 128 || input.chars().any(char::is_control) {
            return fail("WordPress password");
        }
        Ok(Self(input.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for WpPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WpPassword(hidden)")
    }
}

/// Everything the installation needs from the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WpInstall {
    pub title: WpTitle,
    pub admin_user: WpUser,
    pub admin_email: EmailAddress,
    pub password: WpPassword,
    /// A network of sites (in folders) instead of a single site.
    pub multisite: bool,
}

macro_rules! text_convert {
    ($($name:ident),+) => {$(
        impl TryFrom<String> for $name {
            type Error = ValidationError;
            fn try_from(value: String) -> Result<Self, ValidationError> {
                Self::parse(&value)
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.0
            }
        }
    )+};
}

text_convert!(WpTitle, WpUser, WpPassword);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_checked() {
        assert!(WpTitle::parse("My shop — ünïcode").is_ok());
        assert!(WpTitle::parse("two\nlines").is_err());
        assert!(WpTitle::parse("   ").is_err());
        assert!(WpUser::parse("admin.one").is_ok());
        assert!(WpUser::parse("a b").is_err());
        assert!(WpUser::parse("ab").is_err());
        assert!(WpUser::parse("-admin").is_err());
        assert!(WpPassword::parse("1").is_ok());
        assert!(WpPassword::parse("with\nnewline").is_err());
        assert!(WpPassword::parse(&"x".repeat(129)).is_err());
    }

    #[test]
    fn the_password_stays_out_of_debug_output() {
        let password = WpPassword::parse("hunter2hunter2").unwrap();
        assert!(!format!("{password:?}").contains("hunter2"));
    }
}
