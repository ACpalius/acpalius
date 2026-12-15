use super::*;
use crate::testutil::{MockRunner, layout};
use acpalius_core::db;
use acpalius_core::ipc::ErrorCode;
use acpalius_core::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode};
use acpalius_core::validation::{DomainName, SiteId};

async fn dispatcher(
    runner: MockRunner,
    mode: RuntimeMode,
) -> (tempfile::TempDir, Dispatcher<MockRunner>, SiteId) {
    let (dir, layout) = layout();
    let pool = db::connect(&dir.path().join("state.db")).await.unwrap();
    let id = db::insert_site(
        &pool,
        &NewSite {
            domain: DomainName::parse("example.com").unwrap(),
            site_user: SiteUser::parse("site_1").unwrap(),
            framework: Framework::Laravel,
            php_version: PhpVersion::Php84,
            runtime_mode: mode,
            limits: CageLimits::new(256, 50).unwrap(),
            redis_enabled: false,
            varnish_enabled: false,
        },
    )
    .await
    .unwrap();
    (dir, Dispatcher::new(pool, layout, runner), id)
}

fn code(response: DaemonResponse) -> Option<ErrorCode> {
    match response {
        DaemonResponse::Error { code, .. } => Some(code),
        _ => None,
    }
}

#[tokio::test]
async fn ping_reports_the_version() {
    let (_dir, dispatcher, _) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    assert_eq!(
        dispatcher.handle(DaemonRequest::Ping).await,
        DaemonResponse::Pong {
            version: env!("CARGO_PKG_VERSION").into()
        }
    );
}

#[tokio::test]
async fn applies_vhost_and_cage_from_the_database() {
    let (dir, dispatcher, id) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    for request in [
        DaemonRequest::ApplyVhost { site_id: id },
        DaemonRequest::ApplyCage { site_id: id },
    ] {
        assert_eq!(
            dispatcher.handle(request).await,
            DaemonResponse::Applied { site_id: id }
        );
    }
    assert!(dir.path().join("sites/site_1.conf").exists());
    assert!(
        dir.path()
            .join("systemd/acpalius-fpm-site_1.service")
            .exists()
    );
}

#[tokio::test]
async fn failures_map_to_error_codes() {
    let (_dir, ok, id) = dispatcher(MockRunner::default(), RuntimeMode::Fpm).await;
    let site_id = SiteId::new(404).unwrap();
    let missing = ok.handle(DaemonRequest::ApplyVhost { site_id }).await;
    assert_eq!(code(missing), Some(ErrorCode::NotFound));

    let (_dir2, rejecting, _) =
        dispatcher(MockRunner::failing("openresty -t"), RuntimeMode::Fpm).await;
    let rejected = rejecting
        .handle(DaemonRequest::ApplyVhost { site_id: id })
        .await;
    assert_eq!(code(rejected), Some(ErrorCode::ConfigRejected));

    let (_dir3, franken, _) = dispatcher(MockRunner::default(), RuntimeMode::FrankenPhp).await;
    let unsupported = franken
        .handle(DaemonRequest::ApplyCage { site_id: id })
        .await;
    assert_eq!(code(unsupported), Some(ErrorCode::Unsupported));
}
