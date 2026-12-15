//! Server-wide PHP configuration, isolated by installed PHP version.

use acpalius_core::admin::{PhpConfiguration, PhpExtension};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::PhpVersion;
use acpalius_core::php::PhpIni;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, ask, order, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

pub(super) const PAGE: &str = "/admin/instance/settings/php";

page!("web/admin/services/php.html" PhpTemplate {
    service: &'static str,
    versions: Vec<PhpVersion>,
    selected_version: PhpVersion,
    configuration: Option<PhpConfiguration>,
    custom_ini: String,
    custom_active: bool
});

#[derive(Default, Deserialize)]
pub(super) struct View {
    #[serde(default)]
    version: String,
    #[serde(flatten)]
    outcome: Outcome,
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(view): Query<View>,
) -> Page {
    let versions = state.installed.php_versions();
    let selected_version = if view.version.is_empty() {
        versions.first().copied().unwrap_or(PhpVersion::Php83)
    } else {
        let Ok(version) = PhpVersion::parse(&view.version) else {
            return redirect(&format!("{PAGE}?error=invalid"));
        };
        if !versions.contains(&version) {
            return redirect(&format!("{PAGE}?error=invalid"));
        }
        version
    };
    let frame = Frame::new(&state, &headers, user, &view.outcome).await;
    let configuration = match ask(
        &state,
        DaemonRequest::PhpConfiguration {
            version: selected_version,
        },
    )
    .await
    {
        Some(DaemonResponse::PhpConfiguration { configuration })
            if configuration.version == selected_version =>
        {
            Some(configuration)
        }
        Some(DaemonResponse::Error { code, .. }) => {
            tracing::warn!(
                ?code,
                php_version = selected_version.as_str(),
                "cannot read PHP configuration"
            );
            None
        }
        Some(_) => {
            tracing::warn!(
                php_version = selected_version.as_str(),
                "daemon returned an unexpected PHP configuration response"
            );
            None
        }
        None => {
            tracing::warn!(
                php_version = selected_version.as_str(),
                "daemon did not answer the PHP configuration request"
            );
            None
        }
    };
    let custom_ini = configuration
        .as_ref()
        .and_then(|configuration| configuration.custom_ini.as_ref())
        .map_or_else(String::new, PhpIni::text);
    let custom_active = configuration
        .as_ref()
        .is_some_and(|configuration| configuration.custom_ini.is_some());
    render(&PhpTemplate::of(
        frame,
        "instance",
        "php",
        versions,
        selected_version,
        configuration,
        custom_ini,
        custom_active,
    ))
}

#[derive(Deserialize)]
pub(super) struct CustomIniForm {
    version: String,
    custom_ini: String,
}

pub(super) async fn save_custom(
    State(state): State<AppState>,
    request: Protected<CustomIniForm>,
) -> Page {
    let Ok(version) = PhpVersion::parse(&request.form.version) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    if !state.installed.php_versions().contains(&version) {
        return redirect(&format!("{PAGE}?error=invalid"));
    }
    let Ok(custom_ini) = PhpIni::parse(&request.form.custom_ini) else {
        return redirect(&format!(
            "{PAGE}?version={}&error=invalid",
            version.as_str()
        ));
    };
    order(
        &state,
        &request.user,
        &format!("{PAGE}?version={}", version.as_str()),
        "php.custom_ini",
        version.as_str(),
        DaemonRequest::SetPhpCustomIni {
            version,
            custom_ini: Some(custom_ini),
        },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct VersionForm {
    version: String,
}

pub(super) async fn reset_custom(
    State(state): State<AppState>,
    request: Protected<VersionForm>,
) -> Page {
    let Ok(version) = PhpVersion::parse(&request.form.version) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    if !state.installed.php_versions().contains(&version) {
        return redirect(&format!("{PAGE}?error=invalid"));
    }
    order(
        &state,
        &request.user,
        &format!("{PAGE}?version={}", version.as_str()),
        "php.custom_ini.reset",
        version.as_str(),
        DaemonRequest::SetPhpCustomIni {
            version,
            custom_ini: None,
        },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct ExtensionForm {
    version: String,
    extension: String,
    enabled: bool,
}

pub(super) async fn set_extension(
    State(state): State<AppState>,
    request: Protected<ExtensionForm>,
) -> Page {
    let Ok(version) = PhpVersion::parse(&request.form.version) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let Ok(extension) = PhpExtension::parse(&request.form.extension) else {
        return redirect(&format!(
            "{PAGE}?version={}&error=invalid",
            version.as_str()
        ));
    };
    if !state.installed.php_versions().contains(&version) {
        return redirect(&format!("{PAGE}?error=invalid"));
    }
    order(
        &state,
        &request.user,
        &format!("{PAGE}?version={}", version.as_str()),
        "php.extension",
        &format!("{} {}", version.as_str(), extension.as_str()),
        DaemonRequest::SetPhpExtension {
            version,
            extension,
            enabled: request.form.enabled,
        },
    )
    .await
}
