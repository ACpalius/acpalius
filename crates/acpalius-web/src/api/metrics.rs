//! `/api/v1/metrics` in the Prometheus text format, behind an API key.

use std::fmt::Write;
use std::time::Duration;

use acpalius_core::db::{self, panel};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::metrics::{MetricRange, Metrics, Series};
use acpalius_core::models::SiteStatus;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};

use super::ApiError;
use crate::auth::api_key::ApiAuth;
use crate::ipc_client;
use crate::state::AppState;

const WAIT: Duration = Duration::from_secs(5);

pub(super) async fn show(_: ApiAuth, State(state): State<AppState>) -> Result<Response, ApiError> {
    let mut text = String::new();
    let sites = panel::list_sites(&state.pool).await?;
    for status in [
        SiteStatus::Pending,
        SiteStatus::Active,
        SiteStatus::Suspended,
        SiteStatus::Failed,
    ] {
        let count = sites.iter().filter(|site| site.status == status).count();
        let _ = writeln!(
            text,
            "acpalius_sites{{status=\"{}\"}} {count}",
            status.as_str()
        );
    }
    let jobs = db::active_jobs(&state.pool).await?;
    let _ = writeln!(text, "acpalius_jobs_active {jobs}");

    let request = DaemonRequest::SystemInfo;
    let info = match ipc_client::request(&state.daemon_socket, request, WAIT).await {
        Some(DaemonResponse::SystemInfo { info }) => Some(info),
        _ => None,
    };
    let _ = writeln!(text, "acpalius_daemon_up {}", u8::from(info.is_some()));
    if let Some(info) = info {
        let _ = writeln!(text, "acpalius_uptime_seconds {}", info.uptime_secs);
        let _ = writeln!(text, "acpalius_cpu_cores {}", info.cores);
        let _ = writeln!(text, "acpalius_memory_total_megabytes {}", info.ram_mb);
        let _ = writeln!(text, "acpalius_disk_total_megabytes {}", info.disk_total_mb);
        let _ = writeln!(text, "acpalius_disk_used_megabytes {}", info.disk_used_mb);
    }
    let request = DaemonRequest::Metrics {
        range: MetricRange::Quarter,
    };
    if let Some(DaemonResponse::Metrics { metrics }) =
        ipc_client::request(&state.daemon_socket, request, WAIT).await
    {
        latest(&mut text, &metrics);
    }
    let content_type = [(header::CONTENT_TYPE, "text/plain; version=0.0.4")];
    Ok((content_type, text).into_response())
}

/// The newest point of every chart line.
fn latest(text: &mut String, metrics: &Metrics) {
    let charts: [(&str, &[Series]); 3] = [
        ("acpalius_cpu_percent", &metrics.cpu),
        ("acpalius_memory_percent", &metrics.memory),
        ("acpalius_load", &metrics.load),
    ];
    for (name, lines) in charts {
        for line in lines {
            if let Some(value) = line.values.last() {
                // Series names are the daemon's own words; quotes would break the format.
                let label = line.name.replace(['"', '\\', '\n'], "");
                let _ = writeln!(text, "{name}{{series=\"{label}\"}} {value}");
            }
        }
    }
}
