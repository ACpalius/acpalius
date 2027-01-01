//! The Admin Area against a stand-in daemon: every form sends one typed
//! request, the answer decides what the page says, and both are noted.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::admin::{
    Channel, FirewallChange, PortRule, ServiceAction, ServiceRef, Timezone,
};
use acpalius_core::db::audit;
use acpalius_core::db::config;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::models::Profile;
use acpalius_core::service_settings::{
    MariadbSettings, OpenrestySettings, PostgresqlSettings, RedisPolicy, RedisSettings,
};
use acpalius_daemon::ipc_server::{Handler, serve_connection};
use acpalius_web::installed::{Installed, PhpSet};
use acpalius_web::peer::Proxied;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{App, Login, encode};
use tokio::net::UnixListener;

/// Remembers the changes it was asked for and accepts them, except for
/// signalling processes, which it refuses.
#[derive(Default)]
struct Recorder(Mutex<Vec<DaemonRequest>>);

impl Handler for Recorder {
    async fn handle(&self, request: DaemonRequest) -> DaemonResponse {
        let refused = matches!(request, DaemonRequest::SignalProcess { .. });
        let reads = matches!(
            request,
            DaemonRequest::Ping
                | DaemonRequest::SystemInfo
                | DaemonRequest::Services
                | DaemonRequest::Processes
                | DaemonRequest::FirewallStatus
                | DaemonRequest::CrowdsecStatus
        );
        // The PHP page's reads: this version has one override already.
        if let DaemonRequest::PhpConfiguration { version } = request {
            return DaemonResponse::PhpConfiguration {
                configuration: acpalius_core::admin::PhpConfiguration {
                    version,
                    custom_ini: acpalius_core::php::PhpIni::parse("memory_limit = 512M").ok(),
                    extensions: Vec::new(),
                },
            };
        }
        if !reads {
            self.0.lock().unwrap().push(request);
        }
        if refused || reads {
            DaemonResponse::Error {
                code: ErrorCode::Refused,
                message: "not here".into(),
            }
        } else {
            DaemonResponse::Done
        }
    }
}

struct Panel {
    app: App,
    login: Login,
    daemon: Arc<Recorder>,
}

impl Panel {
    async fn new() -> Self {
        Self::on(App::new().await).await
    }

    async fn on(app: App) -> Self {
        let login = app.login().await;
        let listener = UnixListener::bind(&app.socket).unwrap();
        let daemon = Arc::new(Recorder::default());
        let handler = daemon.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let handler = handler.clone();
                tokio::spawn(async move {
                    serve_connection(stream, handler.as_ref(), Duration::from_secs(10))
                        .await
                        .unwrap();
                });
            }
        });
        Self { app, login, daemon }
    }

    /// Submits a form and returns where the panel sends the browser.
    async fn submit(&self, uri: &str, fields: &[(&str, &str)]) -> String {
        let reply = self.app.submit(uri, &self.login, fields).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{uri}: {}", reply.body);
        reply.header("location").to_owned()
    }

    fn asked(&self) -> Vec<DaemonRequest> {
        std::mem::take(&mut *self.daemon.0.lock().unwrap())
    }
}

#[tokio::test]
async fn a_saved_php_setting_comes_back_to_its_version_as_done() {
    let panel = Panel::new().await;
    let back = "/admin/instance/settings/php?version=8.3&done=1";
    let forms: [(&str, &[(&str, &str)]); 3] = [
        (
            "custom",
            &[("version", "8.3"), ("custom_ini", "memory_limit = 256M")],
        ),
        ("reset", &[("version", "8.3")]),
        (
            "extension",
            &[
                ("version", "8.3"),
                ("extension", "zip"),
                ("enabled", "true"),
            ],
        ),
    ];
    for (form, fields) in forms {
        let to = panel
            .submit(&format!("/admin/instance/settings/php/{form}"), fields)
            .await;
        assert_eq!(to, back, "{form}");
    }
    assert_eq!(panel.asked().len(), 3);
}

#[tokio::test]
async fn service_settings_send_typed_requests_and_come_back_as_done() {
    let installed = Installed {
        mariadb: true,
        ..Installed::default()
    };
    let panel = Panel::on(App::with_installed(installed).await).await;

    let to = panel
        .submit(
            "/admin/instance/settings/mariadb/save",
            &[
                ("max_connections", "300"),
                ("innodb_buffer_pool_mb", ""),
                ("max_allowed_packet_mb", "64"),
                ("slow_query_log", "on"),
                ("long_query_time_s", "3"),
            ],
        )
        .await;
    assert_eq!(to, "/admin/instance/settings/mariadb?done=1");
    let to = panel
        .submit(
            "/admin/instance/settings/openresty/save",
            &[
                ("client_max_body_mb", "128"),
                ("keepalive_timeout_s", "30"),
                ("worker_connections", "2048"),
                ("gzip", "on"),
            ],
        )
        .await;
    assert_eq!(to, "/admin/instance/settings/openresty?done=1");
    let to = panel
        .submit("/admin/instance/settings/mariadb/reset", &[])
        .await;
    assert_eq!(to, "/admin/instance/settings/mariadb?done=1");
    let to = panel
        .submit("/admin/instance/settings/openresty/reset", &[])
        .await;
    assert_eq!(to, "/admin/instance/settings/openresty?done=1");

    assert_eq!(
        panel.asked(),
        vec![
            DaemonRequest::SetMariadbSettings {
                settings: MariadbSettings::new(Some(300), None, Some(64), true, 3).unwrap()
            },
            DaemonRequest::SetOpenrestySettings {
                settings: OpenrestySettings::new(128, true, 30, 2048).unwrap()
            },
            DaemonRequest::SetMariadbSettings {
                settings: MariadbSettings::default()
            },
            DaemonRequest::SetOpenrestySettings {
                settings: OpenrestySettings::default()
            },
        ]
    );
}

#[tokio::test]
async fn service_settings_outside_their_range_never_reach_the_daemon() {
    let installed = Installed {
        mariadb: true,
        ..Installed::default()
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    for (uri, fields) in [
        (
            "/admin/instance/settings/mariadb/save",
            vec![
                ("max_connections", "9"),
                ("innodb_buffer_pool_mb", ""),
                ("max_allowed_packet_mb", ""),
                ("long_query_time_s", "2"),
            ],
        ),
        (
            "/admin/instance/settings/mariadb/save",
            vec![
                ("max_connections", "abc"),
                ("innodb_buffer_pool_mb", ""),
                ("max_allowed_packet_mb", ""),
                ("long_query_time_s", "2"),
            ],
        ),
        (
            "/admin/instance/settings/openresty/save",
            vec![
                ("client_max_body_mb", "0"),
                ("keepalive_timeout_s", "65"),
                ("worker_connections", "1024"),
            ],
        ),
        (
            "/admin/instance/settings/openresty/save",
            vec![
                ("client_max_body_mb", "64; include /etc/passwd"),
                ("keepalive_timeout_s", "65"),
                ("worker_connections", "1024"),
            ],
        ),
    ] {
        let to = panel.submit(uri, &fields).await;
        assert!(to.ends_with("?error=invalid"), "{uri}: {to}");
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn postgresql_settings_send_typed_requests_and_refuse_bad_numbers() {
    let installed = Installed {
        postgresql: true,
        ..Installed::default()
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    let page = "/admin/instance/settings/postgresql";
    let to = panel
        .submit(
            &format!("{page}/save"),
            &[
                ("max_connections", "250"),
                ("shared_buffers_mb", ""),
                ("work_mem_mb", "16"),
                ("log_min_duration_ms", "500"),
            ],
        )
        .await;
    assert_eq!(to, format!("{page}?done=1"));
    let to = panel.submit(&format!("{page}/reset"), &[]).await;
    assert_eq!(to, format!("{page}?done=1"));
    assert_eq!(
        panel.asked(),
        vec![
            DaemonRequest::SetPostgresqlSettings {
                settings: PostgresqlSettings::new(Some(250), None, Some(16), Some(500)).unwrap()
            },
            DaemonRequest::SetPostgresqlSettings {
                settings: PostgresqlSettings::default()
            },
        ]
    );

    for fields in [
        [
            ("max_connections", "9"),
            ("shared_buffers_mb", ""),
            ("work_mem_mb", ""),
            ("log_min_duration_ms", ""),
        ],
        [
            ("max_connections", ""),
            ("shared_buffers_mb", ""),
            ("work_mem_mb", ""),
            ("log_min_duration_ms", "50; DROP"),
        ],
    ] {
        let to = panel.submit(&format!("{page}/save"), &fields).await;
        assert!(to.ends_with("?error=invalid"), "{to}");
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn redis_settings_send_typed_requests_and_refuse_anything_else() {
    let installed = Installed {
        redis: true,
        memcached: true,
        ..Installed::default()
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    let page = "/admin/instance/settings/redis";
    let to = panel
        .submit(
            &format!("{page}/save"),
            &[
                ("policy", "allkeys-lru"),
                ("idle_timeout_s", "300"),
                ("max_clients", "500"),
            ],
        )
        .await;
    assert_eq!(to, format!("{page}?done=1"));
    let to = panel.submit(&format!("{page}/reset"), &[]).await;
    assert_eq!(to, format!("{page}?done=1"));
    assert_eq!(
        panel.asked(),
        vec![
            DaemonRequest::SetRedisSettings {
                settings: RedisSettings::new(RedisPolicy::AllkeysLru, 300, Some(500)).unwrap()
            },
            DaemonRequest::SetRedisSettings {
                settings: RedisSettings::default()
            },
        ]
    );
    for fields in [
        [
            ("policy", "allkeys-random"),
            ("idle_timeout_s", "0"),
            ("max_clients", ""),
        ],
        [
            ("policy", "noeviction\nmodule-load /x"),
            ("idle_timeout_s", "0"),
            ("max_clients", ""),
        ],
        [
            ("policy", "noeviction"),
            ("idle_timeout_s", "86401"),
            ("max_clients", ""),
        ],
        [
            ("policy", "noeviction"),
            ("idle_timeout_s", "0"),
            ("max_clients", "5"),
        ],
    ] {
        let to = panel.submit(&format!("{page}/save"), &fields).await;
        assert!(to.ends_with("?error=invalid"), "{to}");
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn redis_settings_are_refused_where_redis_is_not_installed() {
    let panel = Panel::new().await;
    let to = panel
        .submit("/admin/instance/settings/redis/reset", &[])
        .await;
    assert_eq!(to, "/admin/instance/settings/redis?error=unsupported");
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn postgresql_settings_are_refused_where_postgresql_is_not_installed() {
    let panel = Panel::new().await;
    let to = panel
        .submit("/admin/instance/settings/postgresql/reset", &[])
        .await;
    assert_eq!(to, "/admin/instance/settings/postgresql?error=unsupported");
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn mariadb_settings_are_refused_where_mariadb_is_not_installed() {
    let panel = Panel::new().await;
    let to = panel
        .submit("/admin/instance/settings/mariadb/reset", &[])
        .await;
    assert_eq!(to, "/admin/instance/settings/mariadb?error=unsupported");
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn each_form_of_the_area_sends_its_own_request() {
    let panel = Panel::new().await;

    let to = panel
        .submit(
            "/admin/instance/service",
            &[("service", "openresty"), ("action", "restart")],
        )
        .await;
    assert_eq!(to, "/admin/instance?done=1");
    let to = panel
        .submit(
            "/admin/databases/service",
            &[("service", "mariadb"), ("action", "reload")],
        )
        .await;
    assert_eq!(to, "/admin/databases?done=1");
    panel
        .submit("/admin/databases/profile", &[("profile", "low_ram")])
        .await;
    panel
        .submit(
            "/admin/settings/hostname",
            &[("hostname", "Web-1.example.com")],
        )
        .await;
    panel
        .submit(
            "/admin/settings/timezone",
            &[("timezone", "Europe/Istanbul")],
        )
        .await;
    panel
        .submit(
            "/admin/security/firewall",
            &[("change", "open"), ("port", "2222"), ("protocol", "tcp")],
        )
        .await;
    panel
        .submit("/admin/security/unban", &[("address", "203.0.113.9")])
        .await;
    panel
        .submit("/admin/settings/notify/test", &[("channel", "discord")])
        .await;

    let asked = panel.asked();
    assert_eq!(asked.len(), 8, "{asked:?}");
    assert_eq!(
        asked[..2],
        [
            DaemonRequest::ControlService {
                service: ServiceRef::Openresty,
                action: ServiceAction::Restart,
            },
            DaemonRequest::ControlService {
                service: ServiceRef::Mariadb,
                action: ServiceAction::Reload,
            },
        ]
    );
    assert_eq!(
        asked[2],
        DaemonRequest::ApplyDbProfile {
            profile: Profile::LowRam
        }
    );
    assert!(matches!(&asked[3], DaemonRequest::SetHostname { hostname }
            if hostname.to_string() == "web-1.example.com"));
    assert_eq!(
        asked[4],
        DaemonRequest::SetTimezone {
            timezone: Timezone::parse("Europe/Istanbul").unwrap()
        }
    );
    assert_eq!(
        asked[5],
        DaemonRequest::ManageFirewall {
            change: FirewallChange::Open {
                rule: PortRule::parse("2222", "tcp").unwrap()
            }
        }
    );
    assert!(matches!(asked[6], DaemonRequest::Unban { .. }));
    assert_eq!(
        asked[7],
        DaemonRequest::TestNotification {
            channel: Channel::Discord
        }
    );

    let entries = audit::latest(&panel.app.pool, 100).await.unwrap();
    let done: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.success && entry.actor == "admin")
        .map(|entry| entry.action.as_str())
        .collect();
    assert!(done.contains(&"server.hostname") && done.contains(&"server.timezone"));
    let page = panel
        .app
        .get("/admin/events?tab=audit", Some(&panel.login))
        .await
        .body;
    assert!(page.contains("server.hostname") && page.contains("web-1.example.com"));
}

#[tokio::test]
async fn a_refusal_is_shown_and_noted_as_a_failure() {
    let panel = Panel::new().await;
    let to = panel
        .submit(
            "/admin/instance/signal",
            &[("pid", "4242"), ("started", "7")],
        )
        .await;
    assert_eq!(to, "/admin/instance?error=refused");
    assert_eq!(
        panel.asked(),
        [DaemonRequest::SignalProcess {
            pid: 4242,
            started: 7
        }]
    );
    let entries = audit::latest(&panel.app.pool, 1).await.unwrap();
    assert!(!entries[0].success);
}

#[tokio::test]
async fn what_does_not_validate_never_reaches_the_daemon() {
    let panel = Panel::new().await;
    for (uri, fields) in [
        (
            "/admin/instance/service",
            vec![("service", "sshd"), ("action", "stop")],
        ),
        (
            "/admin/settings/hostname",
            vec![("hostname", "a b; reboot")],
        ),
        (
            "/admin/settings/timezone",
            vec![("timezone", "../../etc/passwd")],
        ),
        (
            "/admin/settings/panel",
            vec![("port", "80"), ("domain", "panel.example.com")],
        ),
        (
            "/admin/settings/notify",
            vec![("channel", "webhook"), ("url", "http://127.0.0.1/")],
        ),
    ] {
        let to = panel.submit(uri, &fields).await;
        assert!(to.ends_with("?error=invalid"), "{uri}: {to}");
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn a_form_without_the_token_changes_nothing() {
    let panel = Panel::new().await;
    let fields = [("hostname", "web-1")];
    let reply = panel
        .app
        .post("/admin/settings/hostname", Some(&panel.login), &fields)
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn a_name_the_panel_was_not_given_is_refused_without_the_proxy() {
    let panel = Panel::new().await;
    let request = Request::post("/login")
        .header(header::HOST, "panel.example.com")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("x-real-ip", "203.0.113.5")
        .body(Body::from(encode(&[("username", "admin")])))
        .unwrap();
    let reply = panel.app.send(request).await;
    assert_eq!(reply.status, StatusCode::MISDIRECTED_REQUEST);
}

#[tokio::test]
async fn through_the_proxy_only_the_configured_name_over_tls_is_answered() {
    let panel = Panel::new().await;
    config::set_setting(&panel.app.pool, "panel_domain", "panel.example.com")
        .await
        .unwrap();
    let through = |host: &str, visitor: Option<&str>, origin: &str| {
        let mut request = Request::post("/login")
            .header(header::HOST, host)
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(visitor) = visitor {
            request = request.header("x-real-ip", visitor);
        }
        let code = acpalius_core::auth::totp_code(&panel.app.secret, common::now() + 30).unwrap();
        let fields = [
            ("username", "admin"),
            ("password", common::PASSWORD),
            ("code", code.as_str()),
        ];
        let mut request = request.body(Body::from(encode(&fields))).unwrap();
        request.extensions_mut().insert(Proxied);
        request
    };
    let name = "panel.example.com";
    let secure = "https://panel.example.com";
    let visitor = Some("203.0.113.5");

    for (request, status) in [
        (
            through("other.example.com", visitor, secure),
            StatusCode::MISDIRECTED_REQUEST,
        ),
        (through(name, None, secure), StatusCode::FORBIDDEN),
        (
            through(name, visitor, "http://panel.example.com"),
            StatusCode::FORBIDDEN,
        ),
    ] {
        assert_eq!(panel.app.send(request).await.status, status);
    }
    let reply = panel.app.send(through(name, visitor, secure)).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert!(reply.header("set-cookie").ends_with("; Secure"));
    let entries = audit::latest(&panel.app.pool, 1).await.unwrap();
    assert!(entries[0].detail.contains("203.0.113.5"), "{entries:?}");
}

#[tokio::test]
async fn fine_settings_send_typed_requests_and_keep_the_basic_ones() {
    use acpalius_core::tweaks::{Service, Tweaks, Value};
    let installed = Installed {
        mariadb: true,
        redis: true,
        memcached: true,
        ..Installed::default()
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    let to = panel
        .submit(
            "/admin/instance/settings/mariadb/tweaks",
            &[
                ("t_wait_timeout", "600"),
                ("t_skip_name_resolve", "on"),
                ("t_innodb_flush_method", ""),
            ],
        )
        .await;
    assert_eq!(to, "/admin/instance/settings/mariadb?done=1");
    let to = panel
        .submit(
            "/admin/instance/settings/redis/tweaks",
            &[("t_hz", "20"), ("t_loglevel", "warning")],
        )
        .await;
    assert_eq!(to, "/admin/instance/settings/redis?done=1");
    let to = panel
        .submit("/admin/instance/settings/mariadb/tweaks/reset", &[])
        .await;
    assert_eq!(to, "/admin/instance/settings/mariadb?done=1");

    let mariadb = Tweaks::new(
        Service::Mariadb,
        [
            ("wait_timeout".to_owned(), Value::Int(600)),
            ("skip_name_resolve".to_owned(), Value::Bool(true)),
        ]
        .into(),
    )
    .unwrap();
    let redis = Tweaks::new(
        Service::Redis,
        [
            ("hz".to_owned(), Value::Int(20)),
            ("loglevel".to_owned(), Value::Word("warning".into())),
        ]
        .into(),
    )
    .unwrap();
    assert_eq!(
        panel.asked(),
        vec![
            DaemonRequest::SetMariadbSettings {
                settings: MariadbSettings::default().with_tweaks(mariadb)
            },
            DaemonRequest::SetRedisSettings {
                settings: RedisSettings::default().with_tweaks(redis)
            },
            DaemonRequest::SetMariadbSettings {
                settings: MariadbSettings::default()
            },
        ]
    );
}

#[tokio::test]
async fn fine_settings_that_do_not_fit_never_reach_the_daemon() {
    let installed = Installed {
        mariadb: true,
        postgresql: true,
        ..Installed::default()
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    for (uri, field) in [
        ("mariadb", ("t_wait_timeout", "99999999")),
        ("mariadb", ("t_wait_timeout", "10; drop")),
        ("mariadb", ("t_skip_name_resolve", "maybe")),
        ("mariadb", ("t_innodb_flush_method", "x\nplugin-load=evil")),
        ("postgresql", ("t_jit", "1")),
        ("openresty", ("t_worker_rlimit_nofile", "-5")),
    ] {
        let to = panel
            .submit(&format!("/admin/instance/settings/{uri}/tweaks"), &[field])
            .await;
        assert!(to.ends_with("?error=invalid"), "{uri} {field:?}: {to}");
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn php_fine_settings_change_one_directive_and_keep_the_others() {
    use acpalius_core::php::PhpIni;
    let panel = Panel::new().await;
    let to = panel
        .submit(
            "/admin/instance/settings/php/fields",
            &[
                ("version", "8.3"),
                ("p_realpath_cache_ttl", "600"),
                ("p_expose_php", "off"),
                ("p_opcache.enable", ""),
            ],
        )
        .await;
    assert_eq!(to, "/admin/instance/settings/php?version=8.3&done=1");
    let ini =
        PhpIni::parse("memory_limit = 512M\nrealpath_cache_ttl = 600\nexpose_php = off").unwrap();
    let asked = panel.asked();
    assert_eq!(asked.len(), 1);
    match &asked[0] {
        DaemonRequest::SetPhpCustomIni {
            custom_ini: Some(sent),
            ..
        } => {
            for name in ["memory_limit", "realpath_cache_ttl", "expose_php"] {
                assert_eq!(sent.get(name), ini.get(name), "{name}");
            }
            assert_eq!(sent.get("opcache.enable"), None);
        }
        other => panic!("{other:?}"),
    }
    // Clearing the only override sends no overrides at all.
    let to = panel
        .submit(
            "/admin/instance/settings/php/fields",
            &[("version", "8.3"), ("p_memory_limit", "")],
        )
        .await;
    assert_eq!(to, "/admin/instance/settings/php?version=8.3&done=1");
    assert!(matches!(
        panel.asked().as_slice(),
        [DaemonRequest::SetPhpCustomIni {
            custom_ini: None,
            ..
        }]
    ));
}

#[tokio::test]
async fn php_fine_settings_that_do_not_fit_never_reach_the_daemon() {
    let panel = Panel::new().await;
    for field in [
        ("p_realpath_cache_ttl", "999999"),
        ("p_session.cookie_samesite", "Sometimes"),
        ("p_short_open_tag", "perhaps"),
        ("p_memory_limit", "lots"),
    ] {
        let to = panel
            .submit(
                "/admin/instance/settings/php/fields",
                &[("version", "8.3"), field],
            )
            .await;
        assert!(to.ends_with("&error=invalid"), "{field:?}: {to}");
    }
    let to = panel
        .submit(
            "/admin/instance/settings/php/fields",
            &[("version", "7.4"), ("p_expose_php", "off")],
        )
        .await;
    assert!(to.ends_with("?error=invalid"), "{to}");
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn the_firewall_level_and_rules_send_typed_policies_and_keep_each_other() {
    use acpalius_core::admin::Protocol;
    use acpalius_core::firewall_policy::{
        Action, FIREWALL_POLICY_SETTING, FirewallPolicy, PortSpan, Preset, Rule, Source,
    };
    let panel = Panel::new().await;
    let to = panel
        .submit(
            "/admin/security/firewall/policy",
            &[("mode", "preset"), ("preset", "maximum")],
        )
        .await;
    assert_eq!(to, "/admin/security/firewall?done=1");

    // A rule is added to what is stored; the level keeps its switches.
    let kept = FirewallPolicy::preset(Preset::Medium, Vec::new());
    config::set_setting(
        &panel.app.pool,
        FIREWALL_POLICY_SETTING,
        &serde_json::to_string(&kept).unwrap(),
    )
    .await
    .unwrap();
    panel
        .submit(
            "/admin/security/firewall/rule",
            &[
                ("action", "deny"),
                ("protocol", "tcp"),
                ("ports", "22"),
                ("source", "203.0.113.9"),
                ("note", "scanner"),
            ],
        )
        .await;
    let rule = Rule {
        action: Action::Deny,
        protocol: Protocol::Tcp,
        ports: Some(PortSpan::parse("22").unwrap()),
        source: Some(Source::parse("203.0.113.9").unwrap()),
        rate_per_minute: None,
        note: "scanner".into(),
    };
    let with_rule = kept.with_rules(vec![rule.clone()]).unwrap();
    assert_eq!(with_rule.current_preset(), Some(Preset::Medium));

    // A rule is deleted by its place in the stored table.
    config::set_setting(
        &panel.app.pool,
        FIREWALL_POLICY_SETTING,
        &serde_json::to_string(&with_rule).unwrap(),
    )
    .await
    .unwrap();
    panel
        .submit("/admin/security/firewall/rule/delete", &[("index", "0")])
        .await;
    panel
        .submit(
            "/admin/security/firewall/policy",
            &[
                ("mode", "custom"),
                ("icmp", "limit"),
                ("icmp_rate_per_s", "20"),
                ("syn_protection", "on"),
                ("syn_rate_per_s", "5000"),
                ("ssh_per_minute", "12"),
            ],
        )
        .await;

    let asked = panel.asked();
    assert_eq!(asked.len(), 4);
    assert_eq!(
        asked[0],
        DaemonRequest::SetFirewallPolicy {
            policy: FirewallPolicy::preset(Preset::Maximum, Vec::new())
        }
    );
    assert_eq!(
        asked[1],
        DaemonRequest::SetFirewallPolicy {
            policy: with_rule.clone()
        }
    );
    assert_eq!(
        asked[2],
        DaemonRequest::SetFirewallPolicy {
            policy: kept.clone()
        }
    );
    match &asked[3] {
        DaemonRequest::SetFirewallPolicy { policy } => {
            assert_eq!(policy.current_preset(), None);
            assert_eq!(policy.switches().syn_rate_per_s, 5000);
            assert!(!policy.switches().log_drops);
            // The stand-in stores nothing, so the table is still the stored one.
            assert_eq!(policy.rules(), [rule].as_slice());
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn firewall_input_that_does_not_fit_never_reaches_the_daemon() {
    let panel = Panel::new().await;
    for (uri, fields) in [
        ("policy", vec![("mode", "preset"), ("preset", "paranoid")]),
        ("policy", vec![("mode", "other")]),
        (
            "policy",
            vec![
                ("mode", "custom"),
                ("icmp", "allow"),
                ("icmp_rate_per_s", "10"),
                ("syn_rate_per_s", "50"),
                ("ssh_per_minute", "20"),
            ],
        ),
        (
            "policy",
            vec![
                ("mode", "custom"),
                ("icmp", "flush ruleset"),
                ("icmp_rate_per_s", "10"),
                ("syn_rate_per_s", "2000"),
                ("ssh_per_minute", "20"),
            ],
        ),
        // A deny needs a source; an allow needs ports.
        ("rule", vec![("action", "deny"), ("ports", "22")]),
        ("rule", vec![("action", "allow"), ("source", "10.0.0.1")]),
        ("rule", vec![("action", "deny"), ("source", "0.0.0.0/0")]),
        (
            "rule",
            vec![("action", "deny"), ("source", "1.2.3.4; flush ruleset")],
        ),
        ("rule", vec![("action", "allow"), ("ports", "80,443")]),
        (
            "rule",
            vec![
                ("action", "allow"),
                ("ports", "8080"),
                ("rate_per_minute", "0"),
            ],
        ),
        ("rule/delete", vec![("index", "7")]),
    ] {
        let to = panel
            .submit(&format!("/admin/security/firewall/{uri}"), &fields)
            .await;
        assert!(
            to.starts_with("/admin/security/firewall?error=invalid"),
            "{uri} {fields:?}: {to}"
        );
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn crowdsec_settings_and_bans_are_typed_and_bounded() {
    use acpalius_core::crowdsec_policy::{Collection, CrowdsecSettings};

    let panel = Panel::new().await;
    panel
        .submit(
            "/admin/security/crowdsec/settings",
            &[
                ("ban_hours", "12"),
                ("watch_ssh", "on"),
                ("col_sshd", "on"),
                ("col_http_cve", "on"),
                ("whitelist", "203.0.113.0/24\n198.51.100.7"),
            ],
        )
        .await;
    panel
        .submit(
            "/admin/security/crowdsec/ban",
            &[("address", "192.0.2.9"), ("hours", "48")],
        )
        .await;
    let asked = panel.asked();
    assert_eq!(asked.len(), 2);
    match &asked[0] {
        DaemonRequest::SetCrowdsecSettings { settings } => {
            assert_eq!(settings.ban_hours(), 12);
            assert!(settings.watch_ssh() && !settings.watch_web());
            assert_eq!(
                settings.collections(),
                [Collection::Sshd, Collection::HttpCve]
            );
            assert_eq!(settings.whitelist().len(), 2);
            assert_ne!(*settings, CrowdsecSettings::default());
        }
        other => panic!("{other:?}"),
    }
    match &asked[1] {
        DaemonRequest::BanAddress { ban } => assert_eq!(ban.hours(), 48),
        other => panic!("{other:?}"),
    }

    for (uri, fields) in [
        ("settings", vec![("ban_hours", "0")]),
        ("settings", vec![("ban_hours", "99999")]),
        (
            "settings",
            vec![("ban_hours", "4"), ("whitelist", "0.0.0.0/0")],
        ),
        (
            "settings",
            vec![("ban_hours", "4"), ("whitelist", "1.2.3.4; reboot")],
        ),
        ("ban", vec![("address", "127.0.0.1"), ("hours", "1")]),
        ("ban", vec![("address", "192.0.2.9"), ("hours", "0")]),
        ("ban", vec![("address", "not an ip"), ("hours", "1")]),
    ] {
        let to = panel
            .submit(&format!("/admin/security/crowdsec/{uri}"), &fields)
            .await;
        assert!(
            to.starts_with("/admin/security/crowdsec?error=invalid"),
            "{uri} {fields:?}: {to}"
        );
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn a_cloudflare_token_belongs_to_the_account_that_sends_it() {
    use acpalius_core::admin::Secret;
    use acpalius_core::db::accounts;
    let panel = Panel::new().await;
    let own = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    let back = panel
        .submit("/account/cloudflare", &[("token", "  abcdEFGH1234  ")])
        .await;
    assert_eq!(back, "/account?done=1");
    assert_eq!(
        panel.asked(),
        [DaemonRequest::SetCloudflareToken {
            user_id: own,
            token: Some(Secret::parse("abcdEFGH1234").unwrap())
        }]
    );
    // A body that names another account changes nothing about whose it is.
    panel
        .submit(
            "/account/cloudflare",
            &[("token", "zzzzYYYY9999"), ("user_id", "99")],
        )
        .await;
    assert!(matches!(
        panel.asked()[..],
        [DaemonRequest::SetCloudflareToken { user_id, .. }] if user_id == own
    ));
    let back = panel
        .submit("/account/cloudflare", &[("token", "has space")])
        .await;
    assert_eq!(back, "/account?error=invalid");
    assert!(panel.asked().is_empty());
    panel
        .submit("/account/cloudflare", &[("remove", "1")])
        .await;
    assert_eq!(
        panel.asked(),
        [DaemonRequest::SetCloudflareToken {
            user_id: own,
            token: None
        }]
    );
}

#[tokio::test]
async fn the_old_server_wide_cloudflare_form_is_gone() {
    let panel = Panel::new().await;
    let reply = panel
        .app
        .submit(
            "/admin/settings/cloudflare",
            &panel.login,
            &[("token", "abcd1234")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn an_account_page_shows_only_its_own_cloudflare_link() {
    use acpalius_core::db::{accounts, cloudflare};
    let panel = Panel::new().await;
    let other = accounts::create_user(
        &panel.app.pool,
        &acpalius_core::validation::Username::parse("someone").unwrap(),
        "hash",
    )
    .await
    .unwrap();
    cloudflare::save(&panel.app.pool, other, "sealed", "QQQQ")
        .await
        .unwrap();
    let page = panel.app.get("/account", Some(&panel.login)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.body.contains("QQQQ"));
    let own = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    cloudflare::save(&panel.app.pool, own, "sealed", "WXYZ")
        .await
        .unwrap();
    let page = panel.app.get("/account", Some(&panel.login)).await;
    assert!(page.body.contains("WXYZ") && !page.body.contains("QQQQ"));
    assert!(!page.body.contains("sealed"));
}

#[tokio::test]
async fn the_ssl_forms_send_one_typed_request_for_their_site() {
    use acpalius_core::certificate::{ChainPem, PrivateKeyPem};
    use acpalius_core::validation::SiteId;
    let installed = Installed {
        php: PhpSet::supported(true, true, false),
        mariadb: true,
        postgresql: true,
        redis: true,
        memcached: true,
        varnish: true,
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    let fields = [
        ("domain", "mine.example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    panel.submit("/sites", &fields).await;
    let site_id = SiteId::new(1).unwrap();
    let cert = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    let key = "-----BEGIN PRIVATE KEY-----\nBBBB\n-----END PRIVATE KEY-----\n";
    let back = panel
        .submit("/sites/1/ssl/install", &[("chain", cert), ("key", key)])
        .await;
    assert_eq!(back, "/sites/1/ssl");
    assert_eq!(
        panel.asked(),
        [DaemonRequest::InstallCertificate {
            site_id,
            chain: ChainPem::parse(cert).unwrap(),
            key: PrivateKeyPem::parse(key).unwrap(),
        }]
    );
    panel
        .submit("/sites/1/ssl/force", &[("enabled", "yes")])
        .await;
    panel.submit("/sites/1/ssl/force", &[]).await;
    panel.submit("/sites/1/ssl/remove", &[]).await;
    assert_eq!(
        panel.asked(),
        [
            DaemonRequest::SetForceHttps {
                site_id,
                enabled: true
            },
            DaemonRequest::SetForceHttps {
                site_id,
                enabled: false
            },
            DaemonRequest::RemoveCertificate { site_id },
        ]
    );
    // The key is not in the audit trail.
    let entries = audit::latest(&panel.app.pool, 20).await.unwrap();
    assert!(entries.iter().any(|entry| entry.action == "ssl.install"));
    assert!(entries.iter().all(|entry| !entry.detail.contains("BBBB")));
}

#[tokio::test]
async fn the_dns_forms_send_typed_records_of_their_own_site_and_account() {
    use acpalius_core::db::accounts;
    use acpalius_core::dns::{CfId, DnsRecordInput, DnsType};
    use acpalius_core::validation::{DomainName, SiteId};
    let installed = Installed {
        php: PhpSet::supported(true, true, false),
        mariadb: true,
        postgresql: true,
        redis: true,
        memcached: true,
        varnish: true,
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    let fields = [
        ("domain", "mine.example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    panel.submit("/sites", &fields).await;
    let site_id = SiteId::new(1).unwrap();
    let user_id = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    let domain = DomainName::parse("mine.example.com").unwrap();

    // The tab asks for the caller's own account.
    let page = panel.app.get("/sites/1/dns", Some(&panel.login)).await;
    assert_eq!(page.status, StatusCode::OK);
    // The page also asks for the site's usage; only the DNS read matters here.
    let lists: Vec<_> = panel
        .asked()
        .into_iter()
        .filter(|request| matches!(request, DaemonRequest::DnsList { .. }))
        .collect();
    assert_eq!(lists, [DaemonRequest::DnsList { user_id, site_id }]);

    let back = panel
        .submit(
            "/sites/1/dns/save",
            &[
                ("kind", "A"),
                ("name", "www"),
                ("content", "203.0.113.7"),
                ("ttl", "300"),
                ("user_id", "99"),
            ],
        )
        .await;
    assert_eq!(back, "/sites/1/dns");
    let expected =
        DnsRecordInput::new(&domain, DnsType::A, "www", "203.0.113.7", 300, false, None).unwrap();
    assert_eq!(
        panel.asked(),
        [DaemonRequest::DnsSave {
            user_id,
            site_id,
            record_id: None,
            record: expected
        }]
    );

    // Names outside the domain, wrong content and odd ids never leave the panel.
    for fields in [
        vec![
            ("kind", "A"),
            ("name", "victim..example.org"),
            ("content", "1.2.3.4"),
        ],
        vec![("kind", "A"), ("name", "www"), ("content", "not-an-ip")],
        vec![("kind", "SRV"), ("name", "www"), ("content", "x")],
        vec![
            ("kind", "A"),
            ("name", "www"),
            ("content", "1.2.3.4"),
            ("id", "../zones"),
        ],
    ] {
        let back = panel.submit("/sites/1/dns/save", &fields).await;
        assert_eq!(back, "/sites/1/dns?error=dns_invalid", "{fields:?}");
    }
    let back = panel
        .submit("/sites/1/dns/delete", &[("record_id", "nope")])
        .await;
    assert_eq!(back, "/sites/1/dns?error=dns_invalid");
    assert!(panel.asked().is_empty());

    let record_id = "ab".repeat(16);
    panel
        .submit("/sites/1/dns/delete", &[("record_id", &record_id)])
        .await;
    panel
        .submit(
            "/sites/1/dns/proxy",
            &[("record_id", &record_id), ("proxied", "yes")],
        )
        .await;
    let id = CfId::parse(&record_id).unwrap();
    assert_eq!(
        panel.asked(),
        [
            DaemonRequest::DnsDelete {
                user_id,
                site_id,
                record_id: id.clone()
            },
            DaemonRequest::DnsProxy {
                user_id,
                site_id,
                record_id: id,
                proxied: true
            },
        ]
    );
    let entries = audit::latest(&panel.app.pool, 20).await.unwrap();
    for action in ["dns.save", "dns.delete", "dns.proxy"] {
        assert!(
            entries.iter().any(|entry| entry.action == action),
            "{action}"
        );
    }
}

#[tokio::test]
async fn the_cloudflare_encryption_forms_send_typed_requests() {
    use acpalius_core::cfssl::{ChosenMode, OriginValidity};
    use acpalius_core::db::accounts;
    use acpalius_core::validation::SiteId;
    let installed = Installed {
        php: PhpSet::supported(true, true, false),
        mariadb: true,
        postgresql: true,
        redis: true,
        memcached: true,
        varnish: true,
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    let fields = [
        ("domain", "mine.example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    panel.submit("/sites", &fields).await;
    let site_id = SiteId::new(1).unwrap();
    let user_id = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    panel
        .submit("/sites/1/ssl/cf-mode", &[("mode", "strict")])
        .await;
    panel
        .submit("/sites/1/ssl/origin", &[("validity", "365")])
        .await;
    assert_eq!(
        panel.asked(),
        [
            DaemonRequest::CfSslSet {
                user_id,
                site_id,
                mode: ChosenMode::Strict
            },
            DaemonRequest::IssueOriginCertificate {
                user_id,
                site_id,
                validity: OriginValidity::Year1
            },
        ]
    );
    // Modes that send traffic unencrypted are not on offer.
    for mode in ["flexible", "off", ""] {
        let back = panel
            .submit("/sites/1/ssl/cf-mode", &[("mode", mode)])
            .await;
        assert_eq!(back, "/sites/1/ssl?error=invalid");
    }
    let back = panel
        .submit("/sites/1/ssl/origin", &[("validity", "30")])
        .await;
    assert_eq!(back, "/sites/1/ssl?error=invalid");
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn the_letsencrypt_form_sends_the_plan_of_the_person_asking() {
    use acpalius_core::acme::{AcmeMethod, AcmePlan};
    use acpalius_core::db::accounts;
    use acpalius_core::validation::SiteId;
    let installed = Installed {
        php: PhpSet::supported(true, true, false),
        mariadb: true,
        postgresql: true,
        redis: true,
        memcached: true,
        varnish: true,
    };
    let panel = Panel::on(App::with_installed(installed).await).await;
    let fields = [
        ("domain", "mine.example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    panel.submit("/sites", &fields).await;
    let user_id = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    panel
        .submit(
            "/sites/1/ssl/letsencrypt",
            &[("method", "http"), ("www", "yes"), ("user_id", "99")],
        )
        .await;
    panel
        .submit(
            "/sites/1/ssl/letsencrypt",
            &[("method", "dns"), ("wildcard", "yes"), ("www", "yes")],
        )
        .await;
    let site_id = SiteId::new(1).unwrap();
    // The page also asks how an earlier order is going; that is not an order.
    let orders: Vec<_> = panel
        .asked()
        .into_iter()
        .filter(|request| !matches!(request, DaemonRequest::LetsEncryptProgress { .. }))
        .collect();
    assert_eq!(
        orders,
        [
            DaemonRequest::IssueLetsEncrypt {
                user_id,
                site_id,
                plan: AcmePlan::new(AcmeMethod::Http, true, false).unwrap(),
            },
            DaemonRequest::IssueLetsEncrypt {
                user_id,
                site_id,
                plan: AcmePlan::new(AcmeMethod::Dns, false, true).unwrap(),
            },
        ]
    );
    // A wildcard cannot be proven with a file; nothing is sent.
    let back = panel
        .submit(
            "/sites/1/ssl/letsencrypt",
            &[("method", "http"), ("wildcard", "yes")],
        )
        .await;
    assert_eq!(back, "/sites/1/ssl?error=acme_method");
    let back = panel
        .submit("/sites/1/ssl/letsencrypt", &[("method", "ftp")])
        .await;
    assert_eq!(back, "/sites/1/ssl?error=invalid");
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn the_panels_certificate_is_asked_for_by_the_administrator_with_their_own_account() {
    use acpalius_core::acme::AcmeMethod;
    use acpalius_core::db::{accounts, audit};
    let panel = Panel::new().await;
    let admin = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    // A user id in the form is not listened to.
    panel
        .submit(
            "/admin/settings/panel/letsencrypt",
            &[("method", "dns"), ("user_id", "99")],
        )
        .await;
    panel
        .submit("/admin/settings/panel/letsencrypt", &[("method", "http")])
        .await;
    let back = panel
        .submit("/admin/settings/panel/letsencrypt", &[("method", "ftp")])
        .await;
    assert_eq!(back, "/admin/settings?error=invalid");
    assert_eq!(
        panel.asked(),
        [
            DaemonRequest::IssuePanelLetsEncrypt {
                user_id: admin,
                method: AcmeMethod::Dns,
            },
            DaemonRequest::IssuePanelLetsEncrypt {
                user_id: admin,
                method: AcmeMethod::Http,
            },
        ]
    );
    let entries = audit::latest(&panel.app.pool, 10).await.unwrap();
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.action == "panel.letsencrypt" && entry.success)
            .count(),
        2
    );
}

#[tokio::test]
async fn the_test_servers_are_switched_by_the_administrator() {
    let panel = Panel::new().await;
    panel
        .submit("/admin/settings/acme", &[("staging", "yes")])
        .await;
    panel.submit("/admin/settings/acme", &[]).await;
    assert_eq!(
        panel.asked(),
        [
            DaemonRequest::SetAcmeStaging { enabled: true },
            DaemonRequest::SetAcmeStaging { enabled: false },
        ]
    );
}

#[tokio::test]
async fn a_person_changes_only_their_own_address() {
    use acpalius_core::db::accounts;
    let panel = Panel::new().await;
    let own = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    let back = panel
        .submit(
            "/account/email",
            &[("email", " me@example.org "), ("user_id", "99")],
        )
        .await;
    assert_eq!(back, "/account?done=1");
    assert_eq!(
        accounts::email(&panel.app.pool, own)
            .await
            .unwrap()
            .as_deref(),
        Some("me@example.org")
    );
    let back = panel.submit("/account/email", &[("email", "nope")]).await;
    assert_eq!(back, "/account?error=invalid");
    assert!(panel.asked().is_empty());
}
