//! The applications the panel can put on an empty PHP site. Each one ends as
//! a site that is ready to use: no installation wizard is left open.

use serde::{Deserialize, Serialize};

use crate::admin::EmailAddress;
use crate::models::PhpVersion;
use crate::wordpress::{WpPassword, WpTitle, WpUser};

/// Joomla refuses a shorter administrator password; the others get the same
/// rule, so that the form has one.
pub const MIN_PASSWORD: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum App {
    Joomla,
    Drupal,
    Laravel,
    Symfony,
}

impl App {
    pub const ALL: [Self; 4] = [Self::Joomla, Self::Drupal, Self::Laravel, Self::Symfony];

    pub fn name(self) -> &'static str {
        match self {
            Self::Joomla => "joomla",
            Self::Drupal => "drupal",
            Self::Laravel => "laravel",
            Self::Symfony => "symfony",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Joomla => "Joomla",
            Self::Drupal => "Drupal",
            Self::Laravel => "Laravel",
            Self::Symfony => "Symfony",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|app| app.name() == name)
    }

    /// Whether the application has accounts to sign in with. The frameworks
    /// come as an empty project without any.
    pub fn has_login(self) -> bool {
        matches!(self, Self::Joomla | Self::Drupal)
    }

    pub fn has_database(self) -> bool {
        self != Self::Symfony
    }

    /// The folder of the project the web server shows.
    pub fn web_root(self) -> &'static str {
        match self {
            Self::Joomla => "",
            Self::Drupal => "web",
            Self::Laravel | Self::Symfony => "public",
        }
    }

    /// The current releases of all four need PHP 8.3 or newer.
    pub fn runs_on(php: PhpVersion) -> bool {
        matches!(
            php,
            PhpVersion::Php83 | PhpVersion::Php84 | PhpVersion::Php85
        )
    }
}

/// What the installation needs from the person. The frameworks use only `app`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInstall {
    pub app: App,
    pub title: WpTitle,
    pub admin_user: WpUser,
    pub admin_email: EmailAddress,
    pub password: WpPassword,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for app in App::ALL {
            assert_eq!(App::parse(app.name()), Some(app));
        }
        assert_eq!(App::parse("../etc"), None);
    }
}
