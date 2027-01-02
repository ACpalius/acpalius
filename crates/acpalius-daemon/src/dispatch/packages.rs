//! System packages from the panel. Looking is done here; the upgrade itself
//! runs as `acpalius-cli upgrade-packages` in a unit of its own, so that a
//! restart of the daemon does not cut it off.

use std::time::Duration;

use super::migrate::tail;
use acpalius_core::admin::RunKind;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::packages::{PackageAction, PackageReport, report};

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

const CLI: &str = "/usr/local/sbin/acpalius-cli";
const UNIT: &str = "acpalius-packages";
const PLAIN: &[(&str, &str)] = &[("LC_ALL", "C"), ("DEBIAN_FRONTEND", "noninteractive")];
const REFRESH: Duration = Duration::from_secs(4 * 60);
const LOOK: Duration = Duration::from_secs(60);

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn packages(&self, action: PackageAction) -> Outcome {
        let failed = internal("system packages");
        match action {
            PackageAction::Status => {}
            PackageAction::Refresh => {
                let args = ["-o", "DPkg::Lock::Timeout=60", "update"];
                let output = self
                    .runner
                    .run_with("apt-get", &args, PLAIN, REFRESH)
                    .await
                    .map_err(|e| failed(&e))?;
                if !output.success {
                    return Err((
                        ErrorCode::Rejected,
                        "the package lists cannot be refreshed".to_owned(),
                    ));
                }
            }
            PackageAction::Upgrade(component) | PackageAction::Install(component) => {
                let command = match action {
                    PackageAction::Install(_) if !component.is_optional() => {
                        return Err((
                            ErrorCode::Rejected,
                            "that component cannot be installed from the panel".to_owned(),
                        ));
                    }
                    PackageAction::Install(_) => "install-component",
                    _ => "upgrade-packages",
                };
                // The panel's own update runs apt too.
                if self.unit_active("acpalius-update").await? {
                    return Err((ErrorCode::Conflict, "an update is running".to_owned()));
                }
                let (log, [out, err]) = self.new_run(RunKind::Packages).map_err(|e| failed(&e))?;
                let args = [
                    "--quiet",
                    "--collect",
                    "--unit",
                    UNIT,
                    "--setenv=HOME=/root",
                    "--property=RuntimeMaxSec=3600",
                    &out,
                    &err,
                    CLI,
                    command,
                    component.name(),
                ];
                // A second start fails here: the unit's name is taken.
                let output = self
                    .runner
                    .run("systemd-run", &args)
                    .await
                    .map_err(|e| failed(&e))?;
                if !output.success {
                    let _ = std::fs::remove_file(log);
                    return Err((ErrorCode::Conflict, "an update is running".to_owned()));
                }
            }
        }
        let dpkg = self
            .runner
            .run_with(
                "dpkg-query",
                &["-W", "-f=${Package}\t${Version}\t${db:Status-Status}\n"],
                PLAIN,
                LOOK,
            )
            .await
            .map_err(|e| failed(&e))?;
        let list = self
            .runner
            .run_with("apt", &["list", "--upgradable"], PLAIN, LOOK)
            .await
            .map_err(|e| failed(&e))?;
        Ok(DaemonResponse::Packages {
            report: PackageReport {
                components: report(&dpkg.stdout, &list.stdout),
                running: self.unit_active(UNIT).await?,
                log: tail(self.latest_log(RunKind::Packages)),
                reboot_required: self.layout.root.join("var/run/reboot-required").exists(),
            },
        })
    }

    pub(super) async fn unit_active(&self, unit: &str) -> Result<bool, (ErrorCode, String)> {
        let output = self
            .runner
            .run("systemctl", &["is-active", unit])
            .await
            .map_err(|e| internal("system packages")(&e))?;
        Ok(matches!(output.stdout.trim(), "active" | "activating"))
    }
}

#[cfg(test)]
mod tests {
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::models::RuntimeMode;
    use acpalius_core::packages::Component;

    use super::super::tests::dispatcher_for_tests;
    use super::*;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;

    #[tokio::test]
    async fn only_an_optional_component_is_installed() {
        let install = |component| DaemonRequest::Packages {
            action: PackageAction::Install(component),
        };
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let reply = dispatcher.handle(install(Component::Ssh)).await;
        assert!(matches!(reply, DaemonResponse::Error { .. }), "{reply:?}");
        dispatcher.handle(install(Component::Varnish)).await;
        let calls = dispatcher.runner.calls();
        let started: Vec<_> = calls
            .iter()
            .filter(|call| call.starts_with("systemd-run"))
            .collect();
        assert_eq!(started.len(), 1);
        assert!(started[0].ends_with("install-component varnish"));
    }

    #[tokio::test]
    async fn an_upgrade_runs_in_a_unit_of_its_own_and_waits_for_the_panel_update() {
        let order = || DaemonRequest::Packages {
            action: PackageAction::Upgrade(Component::Php),
        };
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let reply = dispatcher.handle(order()).await;
        assert!(
            matches!(reply, DaemonResponse::Packages { .. }),
            "{reply:?}"
        );
        assert!(dispatcher.runner.calls().iter().any(|call| {
            call.starts_with("systemd-run") && call.ends_with("upgrade-packages php")
        }));

        let busy = MockRunner::answering(&[("is-active acpalius-update", "active\n")]);
        let (_dir, dispatcher, _) = dispatcher_for_tests(busy, RuntimeMode::Fpm).await;
        let reply = dispatcher.handle(order()).await;
        assert!(matches!(reply, DaemonResponse::Error { .. }), "{reply:?}");
        assert!(
            dispatcher
                .runner
                .calls()
                .iter()
                .all(|call| !call.starts_with("systemd-run"))
        );
    }
}
