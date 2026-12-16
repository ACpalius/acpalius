//! Server-wide PHP configuration, isolated by installed PHP version.

use acpalius_core::admin::{PhpConfiguration, PhpExtension};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::PhpVersion;
use acpalius_core::php::{DirectiveInput, PhpIni, PhpPreset, SERVER_DIRECTIVES, directive_input};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use std::collections::HashMap;

use super::php_versions::{self, Versions};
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
    custom_active: bool,
    cards: Vec<Card>,
    manage: Versions
});

/// One directive of the fine settings form.
pub(super) struct Row {
    pub name: String,
    pub key: &'static str,
    /// `number`, `size`, `switch`, `choice` or `text`.
    pub kind: &'static str,
    pub min: u64,
    pub max: u64,
    pub words: Vec<&'static str>,
    /// What is set; empty when the directive is left to PHP.
    pub value: String,
}

pub(super) struct Card {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

fn field_name(key: &str) -> String {
    format!("p_{key}")
}

fn cards(ini: Option<&PhpIni>, t: &crate::i18n::Texts) -> Vec<Card> {
    let row = |key: &'static str| {
        let (kind, min, max, words) = match directive_input(key) {
            DirectiveInput::Switch => ("switch", 0, 0, Vec::new()),
            DirectiveInput::Number(min, max) => {
                ("number", u64::from(min), u64::from(max), Vec::new())
            }
            DirectiveInput::Size(min, max) => ("size", min, max, Vec::new()),
            DirectiveInput::Choice(words) => ("choice", 0, 0, words.to_vec()),
            DirectiveInput::Text => ("text", 0, 0, Vec::new()),
        };
        let stored = ini.and_then(|ini| ini.get(key)).unwrap_or_default();
        let value = if kind == "switch" && !stored.is_empty() {
            let on = matches!(
                stored.to_ascii_lowercase().as_str(),
                "on" | "true" | "yes" | "1"
            );
            if on { "on" } else { "off" }.to_owned()
        } else {
            stored.to_owned()
        };
        Row {
            name: field_name(key),
            key,
            kind,
            min,
            max,
            words,
            value,
        }
    };
    let group = |title: &'static str, keep: &dyn Fn(&str) -> bool| Card {
        title,
        rows: SERVER_DIRECTIVES
            .iter()
            .copied()
            .filter(|key| keep(key))
            .map(row)
            .collect(),
    };
    vec![
        group(t.php_group_general, &|key| {
            !key.starts_with("opcache.") && !key.starts_with("session.")
        }),
        group(t.php_group_opcache, &|key| key.starts_with("opcache.")),
        group(t.php_group_session, &|key| key.starts_with("session.")),
    ]
}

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
    let versions = state.php_installed().await;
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
    let cards = cards(
        configuration
            .as_ref()
            .and_then(|configuration| configuration.custom_ini.as_ref()),
        frame.t,
    );
    render(&PhpTemplate::of(
        frame,
        "instance",
        "php",
        versions,
        selected_version,
        configuration,
        custom_ini,
        custom_active,
        cards,
        php_versions::load(&state).await?,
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
    if !state.php_installed().await.contains(&version) {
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
    if !state.php_installed().await.contains(&version) {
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
    if !state.php_installed().await.contains(&version) {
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

/// The table of fine settings: each field sets or clears one directive and
/// leaves the others of the version's overrides as they are.
pub(super) async fn save_fields(
    State(state): State<AppState>,
    request: Protected<HashMap<String, String>>,
) -> Page {
    let installed = state.php_installed().await;
    let version = request
        .form
        .get("version")
        .and_then(|text| PhpVersion::parse(text).ok())
        .filter(|version| installed.contains(version));
    let Some(version) = version else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let back = format!("{PAGE}?version={}", version.as_str());
    let current = match ask(&state, DaemonRequest::PhpConfiguration { version }).await {
        Some(DaemonResponse::PhpConfiguration { configuration })
            if configuration.version == version =>
        {
            configuration.custom_ini.unwrap_or_default()
        }
        _ => return redirect(&format!("{back}&error=daemon")),
    };
    let mut ini = current;
    for key in SERVER_DIRECTIVES {
        let Some(text) = request.form.get(&field_name(key)) else {
            continue;
        };
        let text = text.trim();
        let value = (!text.is_empty()).then_some(text);
        let Ok(next) = ini.with(key, value) else {
            return redirect(&format!("{back}&error=invalid"));
        };
        ini = next;
    }
    let custom_ini = (!ini.text().is_empty()).then_some(ini);
    order(
        &state,
        &request.user,
        &back,
        "php.custom_ini.fields",
        version.as_str(),
        DaemonRequest::SetPhpCustomIni {
            version,
            custom_ini,
        },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct PresetForm {
    version: String,
    preset: String,
}

/// Writes a ready-made profile over the version's overrides.
pub(super) async fn apply_preset(
    State(state): State<AppState>,
    request: Protected<PresetForm>,
) -> Page {
    let installed = state.php_installed().await;
    let version = PhpVersion::parse(&request.form.version)
        .ok()
        .filter(|version| installed.contains(version));
    let (Some(version), Ok(preset)) = (version, PhpPreset::parse(&request.form.preset)) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let back = format!("{PAGE}?version={}", version.as_str());
    let current = match ask(&state, DaemonRequest::PhpConfiguration { version }).await {
        Some(DaemonResponse::PhpConfiguration { configuration })
            if configuration.version == version =>
        {
            configuration.custom_ini.unwrap_or_default()
        }
        _ => return redirect(&format!("{back}&error=daemon")),
    };
    let Ok(next) = preset.apply(&current) else {
        return redirect(&format!("{back}&error=invalid"));
    };
    order(
        &state,
        &request.user,
        &back,
        "php.preset",
        &format!("{} {}", version.as_str(), request.form.preset),
        DaemonRequest::SetPhpCustomIni {
            version,
            custom_ini: Some(next),
        },
    )
    .await
}
