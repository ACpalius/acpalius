//! Checking the server's `root` password for the panel's optional root sign-in.
//!
//! Off unless the administrator turned it on. The password goes to the
//! system's own checker on stdin, never on a command line, and is neither
//! stored nor logged. Wrong guesses are limited here too, so a panel process
//! that has been taken over cannot try passwords at full speed.

use std::time::{Duration, Instant};

use acpalius_core::admin::{ROOT_LOGIN_SETTING, RootPassword};
use acpalius_core::ipc::DaemonResponse;

use super::Dispatcher;
use super::admin::{Outcome, internal};
use crate::system::CommandRunner;

/// PAM's helper: reads one NUL-ended password from stdin and answers with its
/// exit status. Run as root it may check any account.
const CHECKER: &str = "/usr/sbin/unix_chkpwd";

/// Wrong guesses allowed in one window, for everyone together.
const MAX_FAILURES: usize = 5;
const WINDOW: Duration = Duration::from_secs(60);

impl<R: CommandRunner> Dispatcher<R> {
    /// Takes one of the window's guesses, or says there is none left. Looked at
    /// and taken in one step, so guesses made at once are all counted.
    fn claim_root_guess(&self, now: Instant) -> bool {
        let mut failures = self
            .root_failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while failures
            .front()
            .is_some_and(|first| now.duration_since(*first) >= WINDOW)
        {
            failures.pop_front();
        }
        if failures.len() >= MAX_FAILURES {
            return false;
        }
        failures.push_back(now);
        true
    }

    /// Gives a guess back: it was right, or was never checked.
    fn return_root_guess(&self, now: Instant) {
        let mut failures = self
            .root_failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = failures.iter().rposition(|taken| *taken == now) {
            failures.remove(at);
        }
    }

    pub(super) async fn verify_root_login(&self, password: &RootPassword) -> Outcome {
        let fail = internal("root sign-in check");
        let allowed = self
            .setting(ROOT_LOGIN_SETTING)
            .await
            .map_err(|e| fail(&e))?
            .as_deref()
            == Some("on");
        if !allowed {
            return Ok(DaemonResponse::RootLogin { valid: false });
        }
        let now = Instant::now();
        if !self.claim_root_guess(now) {
            tracing::warn!("root sign-in refused: too many wrong passwords lately");
            return Ok(DaemonResponse::RootLogin { valid: false });
        }
        let input = format!("{}\0", password.expose());
        let output = self
            .runner
            .run_input(CHECKER, &["root"], &input)
            .await
            .inspect_err(|_| self.return_root_guess(now))
            .map_err(|e| fail(&e))?;
        if output.success {
            self.return_root_guess(now);
            tracing::info!("root sign-in to the panel accepted");
        } else {
            tracing::warn!("root sign-in to the panel: wrong password");
        }
        Ok(DaemonResponse::RootLogin {
            valid: output.success,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::dispatcher_for_tests;
    use super::*;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::models::RuntimeMode;

    fn ask(password: &str) -> DaemonRequest {
        DaemonRequest::VerifyRootLogin {
            password: RootPassword::parse(password).unwrap(),
        }
    }

    async fn allow(dispatcher: &Dispatcher<MockRunner>) {
        dispatcher.store(ROOT_LOGIN_SETTING, "on").await.unwrap();
    }

    #[tokio::test]
    async fn it_is_off_until_the_administrator_turns_it_on() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        let reply = dispatcher.handle(ask("hunter2 hunter2")).await;
        assert_eq!(reply, DaemonResponse::RootLogin { valid: false });
        assert!(dispatcher.runner.calls().is_empty(), "nothing was checked");
    }

    #[tokio::test]
    async fn the_password_goes_to_the_checker_on_stdin_and_never_on_a_command_line() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::default(), RuntimeMode::Fpm).await;
        allow(&dispatcher).await;
        let reply = dispatcher.handle(ask("correct horse battery")).await;
        assert_eq!(reply, DaemonResponse::RootLogin { valid: true });
        let calls = dispatcher.runner.calls();
        assert_eq!(calls, vec!["/usr/sbin/unix_chkpwd root".to_owned()]);
        assert!(!calls[0].contains("horse"));
        assert_eq!(dispatcher.runner.inputs(), vec!["correct horse battery\0"]);
    }

    #[tokio::test]
    async fn a_wrong_password_is_refused_and_too_many_stop_the_guessing() {
        let (_dir, dispatcher, _) =
            dispatcher_for_tests(MockRunner::failing("unix_chkpwd"), RuntimeMode::Fpm).await;
        allow(&dispatcher).await;
        for _ in 0..MAX_FAILURES {
            let reply = dispatcher.handle(ask("not the password")).await;
            assert_eq!(reply, DaemonResponse::RootLogin { valid: false });
        }
        assert_eq!(dispatcher.runner.calls().len(), MAX_FAILURES);
        // The next try is not even passed on, right or wrong.
        let reply = dispatcher.handle(ask("not the password")).await;
        assert_eq!(reply, DaemonResponse::RootLogin { valid: false });
        assert_eq!(dispatcher.runner.calls().len(), MAX_FAILURES);
    }

    #[test]
    fn the_password_type_refuses_what_could_not_be_one() {
        for bad in ["", "a\0b", "line\nbreak", &"x".repeat(257)] {
            assert!(RootPassword::parse(bad).is_err(), "{bad:?}");
        }
        assert!(RootPassword::parse("p@ss w0rd! ünï").is_ok());
        let shown = format!("{:?}", RootPassword::parse("secret value").unwrap());
        assert!(!shown.contains("secret"), "{shown}");
    }
}
