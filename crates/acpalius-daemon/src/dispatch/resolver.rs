//! Which DNS servers the server asks, through a drop-in of `systemd-resolved`.
//! The change is tried: when a name no longer resolves, the old file comes
//! back before anything is kept.

use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::resolver::{RESOLVER_SETTING, Resolver};

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::atomic::{self, StagedFile};
use crate::system::CommandRunner;

const DROPIN: &str = "etc/systemd/resolved.conf.d/acpalius.conf";
/// A name that every working resolver answers.
const PROBE: &str = "example.com";

fn render(resolver: &Resolver) -> String {
    let list: Vec<String> = resolver
        .addresses()
        .iter()
        .map(ToString::to_string)
        .collect();
    format!(
        "# Written by ACpalius (Settings -> DNS servers). Remove this file to use the\n\
         # servers of the network again.\n[Resolve]\nDNS={}\nDomains=~.\n",
        list.join(" ")
    )
}

impl<R: CommandRunner> Dispatcher<R> {
    async fn resolved_restart(&self) -> bool {
        let done = self
            .runner
            .run("systemctl", &["restart", "systemd-resolved"])
            .await;
        done.is_ok_and(|output| output.success)
    }

    async fn resolves(&self) -> bool {
        let args = ["query", "--cache=no", PROBE];
        let done = self.runner.run("resolvectl", &args).await;
        done.is_ok_and(|output| output.success)
    }

    fn resolver_put(&self, text: Option<&str>) -> std::io::Result<()> {
        let path = self.layout.root.join(DROPIN);
        let Some(text) = text else {
            return atomic::remove_if_exists(&path);
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut staged = path.clone().into_os_string();
        staged.push(".tmp");
        StagedFile::write(path, staged.into(), text)?
            .commit()?
            .discard()
    }

    pub(super) async fn set_resolver(&self, resolver: Resolver) -> Outcome {
        let _gate = self.gate.lock().await;
        let failed = internal("DNS servers");
        let active = self
            .runner
            .run("systemctl", &["is-active", "--quiet", "systemd-resolved"])
            .await
            .map_err(|e| failed(&e))?;
        if !active.success {
            return Err((
                ErrorCode::Unsupported,
                "systemd-resolved is not running on this server".to_owned(),
            ));
        }
        let before = std::fs::read_to_string(self.layout.root.join(DROPIN)).ok();
        let text = (resolver != Resolver::System).then(|| render(&resolver));
        self.resolver_put(text.as_deref()).map_err(|e| failed(&e))?;
        let worked = self.resolved_restart().await && self.resolves().await;
        if !worked {
            self.resolver_put(before.as_deref())
                .map_err(|e| failed(&e))?;
            self.resolved_restart().await;
            return Err((
                ErrorCode::Rejected,
                "the servers did not answer; the old setting is back".to_owned(),
            ));
        }
        self.store(RESOLVER_SETTING, &resolver.stored())
            .await
            .map_err(|e| failed(&e))?;
        tracing::info!(resolver = resolver.name(), "DNS servers changed");
        Ok(DaemonResponse::Done)
    }
}

#[cfg(test)]
mod tests {
    use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
    use acpalius_core::resolver::Resolver;

    use crate::dispatch::tests::dispatcher_for_tests;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;
    use acpalius_core::models::RuntimeMode;

    #[tokio::test]
    async fn a_choice_is_written_tried_and_kept() {
        let (dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let reply = dispatcher
            .handle(DaemonRequest::SetResolver {
                resolver: Resolver::Cloudflare,
            })
            .await;
        assert!(matches!(reply, DaemonResponse::Done), "{reply:?}");
        let file = dir
            .path()
            .join("fs/etc/systemd/resolved.conf.d/acpalius.conf");
        let text = std::fs::read_to_string(file).unwrap();
        assert!(text.contains("DNS=1.1.1.1 1.0.0.1"), "{text}");
        let calls = dispatcher.runner.calls();
        assert!(calls.iter().any(|c| c.starts_with("resolvectl query")));

        let reply = dispatcher
            .handle(DaemonRequest::SetResolver {
                resolver: Resolver::System,
            })
            .await;
        assert!(matches!(reply, DaemonResponse::Done), "{reply:?}");
        assert!(
            !dir.path()
                .join("etc/systemd/resolved.conf.d/acpalius.conf")
                .exists()
        );
    }
}
