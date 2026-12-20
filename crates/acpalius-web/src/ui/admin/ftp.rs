//! Service Settings → FTP: the same switches and limits as Settings → FTP,
//! kept beside the other services. The form is handled by `settings::ftp`.

use acpalius_core::db::config;
use acpalius_core::ftp::{FTP_LIMITS_SETTING, FTP_SETTING, FTP_TLS_SETTING, FtpLimits};
use axum::extract::{Query, State};
use axum::http::HeaderMap;

use super::{Frame, Outcome, page};
use crate::auth::session::CurrentUser;
use crate::state::AppState;
use crate::ui::{Page, render};

pub(super) const PAGE: &str = "/admin/instance/settings/ftp";

page!("web/admin/services/ftp.html" FtpTemplate {
    service: &'static str,
    on: bool,
    tls_required: bool,
    limits: FtpLimits
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let read = async |name: &str| config::setting(&state.pool, name).await;
    let on = read(FTP_SETTING).await?.as_deref() == Some("on");
    let tls_required = read(FTP_TLS_SETTING).await?.as_deref() != Some("off");
    let limits = read(FTP_LIMITS_SETTING)
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&FtpTemplate::of(
        frame,
        "instance",
        "ftp",
        on,
        tls_required,
        limits,
    ))
}
