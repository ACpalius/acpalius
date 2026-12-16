//! Where backups go and when scheduled ones may run. The three places (a folder
//! on this server, AWS S3, Cloudflare R2) are typed fields; the secret keys go
//! to the daemon, which stores them encrypted, and are never shown again.

use acpalius_core::backup::{
    AccessKeyId, AccountId, BackupSecrets, BackupSettings, BackupTarget, Bucket, KeyPrefix,
    LocalConfig, LocalDir, R2_SECRET_SETTING, R2Config, Region, S3_SECRET_SETTING, S3Config,
    SecretKey,
};
use acpalius_core::db::{backup as store, config};
use acpalius_core::ipc::DaemonRequest;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, order, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

const PAGE: &str = "/admin/backups";

page!("web/admin/backups.html" BackupsTemplate {
    settings: BackupSettings,
    s3_hint: &'static str,
    r2_hint: &'static str,
    kept: i64
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    let settings = store::settings(&state.pool).await?;
    let saved = async |name: &str| {
        config::setting(&state.pool, name)
            .await
            .map(|v| v.is_some())
    };
    let hint = |present: bool| {
        if present {
            frame.t.bk_secret_saved
        } else {
            frame.t.bk_secret_hint
        }
    };
    let s3_hint = hint(saved(S3_SECRET_SETTING).await?);
    let r2_hint = hint(saved(R2_SECRET_SETTING).await?);
    let kept = store::count_runs(&state.pool).await?;
    render(&BackupsTemplate::of(
        frame, "backups", settings, s3_hint, r2_hint, kept,
    ))
}

#[derive(Deserialize)]
pub(super) struct SettingsForm {
    window_start: String,
    window_end: String,
    max_keep: String,
    #[serde(default)]
    local_on: String,
    #[serde(default)]
    local_dir: String,
    #[serde(default)]
    s3_on: String,
    #[serde(default)]
    s3_region: String,
    #[serde(default)]
    s3_bucket: String,
    #[serde(default)]
    s3_prefix: String,
    #[serde(default)]
    s3_key_id: String,
    #[serde(default)]
    s3_secret: String,
    #[serde(default)]
    r2_on: String,
    #[serde(default)]
    r2_account: String,
    #[serde(default)]
    r2_bucket: String,
    #[serde(default)]
    r2_prefix: String,
    #[serde(default)]
    r2_key_id: String,
    #[serde(default)]
    r2_secret: String,
}

/// A secret key typed in, or none to keep the stored one.
fn secret(text: &str) -> Result<Option<SecretKey>, ()> {
    let text = text.trim();
    if text.is_empty() {
        Ok(None)
    } else {
        SecretKey::parse(text).map(Some).map_err(drop)
    }
}

fn parsed(form: &SettingsForm) -> Result<(BackupSettings, BackupSecrets), ()> {
    let number = |text: &str| text.trim().parse::<u8>().map_err(drop);
    let s3 = if form.s3_bucket.trim().is_empty() && form.s3_on != "yes" {
        None
    } else {
        Some(S3Config {
            enabled: form.s3_on == "yes",
            region: Region::parse(form.s3_region.trim()).map_err(drop)?,
            bucket: Bucket::parse(form.s3_bucket.trim()).map_err(drop)?,
            prefix: KeyPrefix::parse(form.s3_prefix.trim()).map_err(drop)?,
            access_key_id: AccessKeyId::parse(form.s3_key_id.trim()).map_err(drop)?,
        })
    };
    let r2 = if form.r2_bucket.trim().is_empty() && form.r2_on != "yes" {
        None
    } else {
        Some(R2Config {
            enabled: form.r2_on == "yes",
            account_id: AccountId::parse(form.r2_account.trim()).map_err(drop)?,
            bucket: Bucket::parse(form.r2_bucket.trim()).map_err(drop)?,
            prefix: KeyPrefix::parse(form.r2_prefix.trim()).map_err(drop)?,
            access_key_id: AccessKeyId::parse(form.r2_key_id.trim()).map_err(drop)?,
        })
    };
    let settings = BackupSettings {
        window_start: number(&form.window_start)?,
        window_end: number(&form.window_end)?,
        max_keep: number(&form.max_keep)?,
        local: LocalConfig {
            enabled: form.local_on == "yes",
            dir: LocalDir::parse(form.local_dir.trim()).map_err(drop)?,
        },
        s3,
        r2,
    };
    settings.check().map_err(drop)?;
    let keys = BackupSecrets {
        s3: secret(&form.s3_secret)?,
        r2: secret(&form.r2_secret)?,
    };
    Ok((settings, keys))
}

pub(super) async fn save(State(state): State<AppState>, request: Protected<SettingsForm>) -> Page {
    let Ok((settings, secrets)) = parsed(&request.form) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    // The secret keys are not part of what is written down.
    let detail = format!(
        "window {}-{} keep {} local {} s3 {} r2 {}",
        settings.window_start,
        settings.window_end,
        settings.max_keep,
        settings.enabled(BackupTarget::Local),
        settings.enabled(BackupTarget::S3),
        settings.enabled(BackupTarget::R2),
    );
    order(
        &state,
        &request.user,
        PAGE,
        "backup.settings",
        &detail,
        DaemonRequest::SetBackupSettings { settings, secrets },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct TestForm {
    target: String,
}

pub(super) async fn test(State(state): State<AppState>, request: Protected<TestForm>) -> Page {
    let Ok(target) = BackupTarget::parse(&request.form.target) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    order(
        &state,
        &request.user,
        PAGE,
        "backup.test",
        target.as_str(),
        DaemonRequest::TestBackupTarget { target },
    )
    .await
}
