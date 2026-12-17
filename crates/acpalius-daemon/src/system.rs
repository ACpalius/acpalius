//! The only place that starts processes: a program plus an argument array,
//! never a shell.

use std::future::Future;
use std::io;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub trait CommandRunner: Send + Sync + 'static {
    fn run(
        &self,
        program: &str,
        args: &[&str],
    ) -> impl Future<Output = io::Result<CommandOutput>> + Send;

    /// Same, with `input` on stdin. For values that must not show up in the
    /// process list.
    fn run_input(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
    ) -> impl Future<Output = io::Result<CommandOutput>> + Send;

    /// `run_input` with its own time limit, for an installer that is slow.
    fn run_input_within(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        timeout: Duration,
    ) -> impl Future<Output = io::Result<CommandOutput>> + Send {
        let _ = timeout;
        self.run_input(program, args, input)
    }

    /// Same, with environment variables only the child sees (a secret key must
    /// not show in the process list) and its own time limit. A runner that
    /// cannot do either just runs the command.
    fn run_with(
        &self,
        program: &str,
        args: &[&str],
        env: &[(&str, &str)],
        timeout: Duration,
    ) -> impl Future<Output = io::Result<CommandOutput>> + Send {
        let _ = (env, timeout);
        self.run(program, args)
    }
}

/// A `Command` for `program`. The kernel spares the daemon when memory runs
/// out; what it runs as a site user must not inherit that.
pub(crate) fn command(program: &str) -> Command {
    if program != "runuser" {
        return Command::new(program);
    }
    let mut command = Command::new("choom");
    command.args(["-n", "0", "--", program]);
    command
}

/// Runs real programs with a time limit.
#[derive(Debug, Clone, Copy)]
pub struct SystemRunner {
    pub timeout: Duration,
}

impl Default for SystemRunner {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
        }
    }
}

impl CommandRunner for SystemRunner {
    async fn run(&self, program: &str, args: &[&str]) -> io::Result<CommandOutput> {
        self.execute(program, args, None, &[], self.timeout).await
    }

    async fn run_input(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
    ) -> io::Result<CommandOutput> {
        self.execute(program, args, Some(input), &[], self.timeout)
            .await
    }

    async fn run_input_within(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        timeout: Duration,
    ) -> io::Result<CommandOutput> {
        self.execute(program, args, Some(input), &[], timeout).await
    }

    async fn run_with(
        &self,
        program: &str,
        args: &[&str],
        env: &[(&str, &str)],
        timeout: Duration,
    ) -> io::Result<CommandOutput> {
        self.execute(program, args, None, env, timeout).await
    }
}

impl SystemRunner {
    async fn execute(
        &self,
        program: &str,
        args: &[&str],
        input: Option<&str>,
        env: &[(&str, &str)],
        timeout: Duration,
    ) -> io::Result<CommandOutput> {
        let stdin = match input {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        };
        let mut child = command(program)
            .args(args)
            .envs(env.iter().copied())
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let work = async {
            if let (Some(mut pipe), Some(input)) = (child.stdin.take(), input) {
                // A program that exits early closes the pipe; its status says why.
                match pipe.write_all(input.as_bytes()).await {
                    Err(error) if error.kind() != io::ErrorKind::BrokenPipe => return Err(error),
                    _ => {}
                }
            }
            child.wait_with_output().await
        };
        let output = tokio::time::timeout(timeout, work).await.map_err(|_| {
            io::Error::new(io::ErrorKind::TimedOut, format!("{program} timed out"))
        })??;
        Ok(CommandOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[cfg(test)]
mod tests;
