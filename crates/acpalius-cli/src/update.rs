//! `acpalius-cli update`: brings the server to the newest source and runs the
//! installer again with the options it was installed with.
//!
//! Nothing here goes through a shell: git and the installer are started with
//! argument lists, and the installer's options come from a file the installer
//! itself wrote, one argument per line.

use std::io;
use std::path::Path;
use std::process::Command;

/// Where the installer keeps what it was told, so an update repeats it.
pub const ARGS_FILE: &str = "/etc/acpalius/install.args";
pub const SOURCE: &str = "/opt/acpalius-src";
const DEFAULT_BRANCH: &str = "main";

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(
        "{0} is missing: ACpalius was not installed with the installer, run the install command instead"
    )]
    NoSource(String),
    #[error("{0} failed")]
    Step(&'static str),
    #[error("'{0}' is not a branch or tag name")]
    BadBranch(String),
}

/// What the installer wrote: one argument per line, blank lines ignored.
pub fn parse_args(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The branch the arguments name, or the default.
pub fn branch_of(args: &[String]) -> String {
    args.windows(2)
        .find(|pair| pair[0] == "--branch")
        .map_or_else(|| DEFAULT_BRANCH.to_owned(), |pair| pair[1].clone())
}

/// The arguments with the branch replaced.
pub fn with_branch(args: &[String], branch: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 2);
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
        } else if arg == "--branch" {
            skip = true;
        } else {
            out.push(arg.clone());
        }
    }
    out.push("--branch".to_owned());
    out.push(branch.to_owned());
    out
}

/// A branch or tag name: letters, digits and `._/-`, no leading dash and no `..`.
pub fn valid_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('-')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}

/// The first word of the first line `git ls-remote` prints.
pub fn remote_head(output: &str) -> Option<&str> {
    output
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().next())
        .filter(|hash| hash.len() >= 7 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn git(source: &Path, args: &[&str]) -> io::Result<std::process::Output> {
    Command::new("git")
        .arg("-C")
        .arg(source)
        .args(args)
        .output()
}

fn text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// What is installed and what is on offer.
pub struct State {
    pub installed: String,
    pub available: String,
}

impl State {
    pub fn current(&self) -> bool {
        self.installed == self.available
    }
}

pub fn look(source: &Path, branch: &str) -> Result<State, UpdateError> {
    if !source.join(".git").exists() {
        return Err(UpdateError::NoSource(source.display().to_string()));
    }
    let installed = text(&git(source, &["rev-parse", "HEAD"])?);
    let listing = git(source, &["ls-remote", "origin", branch])?;
    if !listing.status.success() {
        return Err(UpdateError::Step("asking GitHub for the newest version"));
    }
    let available = remote_head(&text(&listing))
        .ok_or(UpdateError::Step("finding that branch on GitHub"))?
        .to_owned();
    Ok(State {
        installed,
        available,
    })
}

fn short(hash: &str) -> &str {
    hash.get(..7).unwrap_or(hash)
}

pub fn run(check: bool, force: bool, branch: Option<String>) -> Result<(), UpdateError> {
    let saved = match std::fs::read_to_string(ARGS_FILE) {
        Ok(text) => parse_args(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let branch = branch.unwrap_or_else(|| branch_of(&saved));
    if !valid_branch(&branch) {
        return Err(UpdateError::BadBranch(branch));
    }
    let source = Path::new(SOURCE);
    let state = look(source, &branch)?;
    println!(
        "installed: {}    newest on '{branch}': {}",
        short(&state.installed),
        short(&state.available)
    );
    if state.current() && !force {
        println!("Already up to date.");
        return Ok(());
    }
    if check {
        println!("An update is available. Run: acpalius-cli update");
        return Ok(());
    }
    // The newest installer, not the one that is on disk.
    let fetched = git(source, &["fetch", "--depth", "1", "origin", &branch])?;
    if !fetched.status.success() {
        return Err(UpdateError::Step("downloading the new version"));
    }
    let moved = git(source, &["checkout", "-q", "-B", &branch, "FETCH_HEAD"])?;
    if !moved.status.success() {
        return Err(UpdateError::Step("switching to the new version"));
    }
    println!("Running the installer; building takes a few minutes.");
    let args = with_branch(&saved, &branch);
    let status = Command::new("bash")
        .arg(source.join("install-server.sh"))
        .args(&args)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(UpdateError::Step("the installer"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_saved_arguments_are_read_one_per_line() {
        assert_eq!(
            parse_args("--php\n8.4\n\n--without-ftp\n"),
            args(&["--php", "8.4", "--without-ftp"])
        );
        assert!(parse_args("").is_empty());
    }

    #[test]
    fn the_branch_is_read_and_replaced() {
        let saved = args(&["--php", "8.4", "--branch", "main", "--without-ftp"]);
        assert_eq!(branch_of(&saved), "main");
        assert_eq!(branch_of(&args(&["--php", "8.4"])), "main");
        assert_eq!(
            with_branch(&saved, "v1.0.8"),
            args(&["--php", "8.4", "--without-ftp", "--branch", "v1.0.8"])
        );
    }

    #[test]
    fn only_plain_branch_names_pass() {
        assert!(valid_branch("main"));
        assert!(valid_branch("v1.0.8"));
        assert!(valid_branch("feature/backups"));
        assert!(!valid_branch("-x"));
        assert!(!valid_branch("a..b"));
        assert!(!valid_branch("a b"));
        assert!(!valid_branch("a;b"));
        assert!(!valid_branch(""));
    }

    #[test]
    fn the_remote_head_is_the_first_hash() {
        assert_eq!(
            remote_head("3e44ba161021410f8907a17eb7c8309ae1208d3f\trefs/heads/main\n"),
            Some("3e44ba161021410f8907a17eb7c8309ae1208d3f")
        );
        assert_eq!(remote_head(""), None);
        assert_eq!(remote_head("not a hash\trefs/heads/main"), None);
    }

    #[test]
    fn a_missing_source_is_said_plainly() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            look(dir.path(), "main"),
            Err(UpdateError::NoSource(_))
        ));
    }
}
