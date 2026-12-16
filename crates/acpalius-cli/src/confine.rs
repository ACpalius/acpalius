//! Runs a program that may write only where it is told to (Linux Landlock).
//! The daemon starts restic through this: a restic that turns against us, or
//! a repository that answers with a crafted name, cannot change the system.

use std::io;
use std::path::PathBuf;

/// Replaces this process with `command`; returns only when that failed.
#[cfg(target_os = "linux")]
pub fn run(write: &[PathBuf], command: &[String]) -> io::Error {
    use std::os::unix::process::CommandExt;

    use landlock::{
        ABI, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, path_beneath_rules,
    };

    let writes = AccessFs::from_write(ABI::V3);
    // A kernel without Landlock runs the program unconfined: a backup that
    // happens beats one that does not.
    let restricted = Ruleset::default()
        .handle_access(writes)
        .and_then(Ruleset::create)
        .and_then(|rules| rules.add_rules(path_beneath_rules(write, writes)))
        .and_then(|rules| rules.restrict_self());
    if let Err(error) = restricted {
        return io::Error::other(error);
    }
    let Some((program, args)) = command.split_first() else {
        return io::Error::other("no program named");
    };
    std::process::Command::new(program).args(args).exec()
}

#[cfg(not(target_os = "linux"))]
pub fn run(_write: &[PathBuf], _command: &[String]) -> io::Error {
    io::Error::other("only on Linux")
}
