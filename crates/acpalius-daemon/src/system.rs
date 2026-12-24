//! The only place that starts processes: a program plus an argument array,
//! never a shell.

use std::future::Future;
use std::io;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// Most of a command's output the daemon holds. A site's own code writes to
/// these pipes, and without a ceiling it decides how much memory root uses.
const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;

/// What a site's PHP may not do, whoever started it. The same walls as its
/// scheduled tasks have (`templates/systemd/cron-site.service`).
const CAGE: &[&str] = &[
    "NoNewPrivileges=yes",
    "PrivateTmp=yes",
    "PrivateDevices=yes",
    "ProtectSystem=strict",
    "TemporaryFileSystem=/home:ro,nosuid,nodev,noexec,mode=0555",
    "ProtectProc=invisible",
    "ProtectKernelTunables=yes",
    "ProtectKernelModules=yes",
    "ProtectKernelLogs=yes",
    "ProtectControlGroups=yes",
    "ProtectClock=yes",
    "ProtectHostname=yes",
    "RestrictNamespaces=yes",
    "RestrictRealtime=yes",
    "RestrictSUIDSGID=yes",
    "LockPersonality=yes",
    "SystemCallFilter=@system-service",
    "SystemCallArchitectures=native",
    "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6",
    "SocketBindDeny=any",
    "CapabilityBoundingSet=",
    "InaccessiblePaths=-/etc/acpalius/ssl -/root -/run/user -/etc/acpalius/ssh -/etc/acpalius/quotas -/var/lib/acpalius -/var/lib/acpalius-backup -/var/lib/acpalius-backup-work -/var/lib/acpalius-acme",
];

/// The site user and the command of a `runuser` call that runs the site's PHP.
fn site_php<'a>(program: &str, args: &'a [&'a str]) -> Option<(&'a str, &'a [&'a str])> {
    match args {
        ["-u", user, "--", command @ ..]
            if program == "runuser" && command.first()?.starts_with("/usr/bin/php") =>
        {
            Some((user, command))
        }
        _ => None,
    }
}

/// `systemd-run` arguments that start `command` as `user` inside the cage.
/// `slice` is the site's own, which carries its memory and processor limits.
fn caged(user: &str, slice: &str, seconds: u64, command: &[&str]) -> Vec<String> {
    let home = format!("/home/{user}");
    let mut args: Vec<String> = ["--quiet", "--pipe", "--wait", "--collect"]
        .map(str::to_owned)
        .into();
    args.push(format!("--uid={user}"));
    args.push(format!("--gid={user}"));
    args.push(format!("--working-directory={home}"));
    if !slice.is_empty() {
        args.push(format!("--slice={slice}"));
    }
    let own = [
        format!("RuntimeMaxSec={seconds}"),
        format!("BindPaths={home}"),
        format!("ReadWritePaths={home}"),
    ];
    for property in CAGE.iter().map(|p| (*p).to_owned()).chain(own) {
        args.push("-p".to_owned());
        args.push(property);
    }
    args.push("--".to_owned());
    args.extend(command.iter().map(|part| (*part).to_owned()));
    args
}

/// The slice of the site `user` belongs to, or nothing when it has none.
async fn slice_of(user: &str) -> String {
    let unit = format!("acpalius-fpm-{user}.service");
    let shown = Command::new("systemctl")
        .args(["show", "--property=Slice", "--value", &unit])
        .kill_on_drop(true)
        .output()
        .await;
    shown
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|slice| slice.starts_with("acpalius-cage-"))
        .unwrap_or_default()
}

/// Everything `pipe` writes, or an error once it passes [`OUTPUT_LIMIT`].
async fn read_capped(pipe: Option<impl AsyncRead + Unpin>) -> io::Result<Vec<u8>> {
    let mut read = Vec::new();
    if let Some(pipe) = pipe {
        pipe.take(OUTPUT_LIMIT as u64 + 1)
            .read_to_end(&mut read)
            .await?;
    }
    if read.len() > OUTPUT_LIMIT {
        return Err(io::Error::other("the command wrote too much"));
    }
    Ok(read)
}

/// A `runuser` call leads its own process group, so what it started can be
/// ended with it instead of running on outside any limit.
fn kill_group(id: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = id
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        // Gone already is as good as killed.
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = id;
}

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
        let mut built = match site_php(program, args) {
            Some((user, php)) => {
                let slice = slice_of(user).await;
                let mut built = Command::new("systemd-run");
                built.args(caged(user, &slice, timeout.as_secs(), php));
                built
            }
            None => {
                let mut built = command(program);
                built.args(args);
                built
            }
        };
        let grouped = program == "runuser";
        #[cfg(unix)]
        if grouped {
            built.process_group(0);
        }
        let mut child = built
            .envs(env.iter().copied())
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let id = child.id();
        let (pipe, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let write = async {
            if let (Some(mut pipe), Some(input)) = (pipe, input) {
                // A program that exits early closes the pipe; its status says why.
                match pipe.write_all(input.as_bytes()).await {
                    Err(error) if error.kind() != io::ErrorKind::BrokenPipe => return Err(error),
                    _ => {}
                }
            }
            Ok(())
        };
        let work = async {
            tokio::try_join!(
                write,
                read_capped(stdout),
                read_capped(stderr),
                child.wait()
            )
        };
        let done = tokio::time::timeout(timeout, work)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("{program} timed out")));
        match done.and_then(|done| done) {
            Ok(((), stdout, stderr, status)) => Ok(CommandOutput {
                success: status.success(),
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
            }),
            Err(error) => {
                if grouped {
                    kill_group(id);
                }
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests;
