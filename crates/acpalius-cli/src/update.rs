//! `acpalius-cli update`: runs the installer again, with the options it was
//! installed with, for the newest release. The installer checks the release's
//! signature, refuses an older one and goes back if the new one does not
//! start. An install made with `--from-source` follows its branch instead.
//!
//! Nothing here goes through a shell: curl, git and the installer are started
//! with argument lists, and the installer's options come from a file the
//! installer itself wrote, one argument per line.

use std::io;
use std::path::Path;
use std::process::Command;

/// Where the installer keeps what it was told, so an update repeats it.
pub const ARGS_FILE: &str = "/etc/acpalius/install.args";
pub const SOURCE: &str = "/opt/acpalius-src";
const DEFAULT_BRANCH: &str = "main";
const DEFAULT_REPO: &str = "https://github.com/ACpalius/acpalius.git";
/// The version of this program, which the installer replaces with the others.
const INSTALLED: &str = env!("CARGO_PKG_VERSION");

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
    #[error("'{0}' is not a release (vX.Y.Z)")]
    NotARelease(String),
}

/// What the installer wrote: one argument per line, blank lines ignored.
pub fn parse_args(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The value of one of the saved options.
pub fn value_of<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| pair[1].as_str())
}

/// The branch the arguments name, or the default.
pub fn branch_of(args: &[String]) -> String {
    value_of(args, "--branch")
        .unwrap_or(DEFAULT_BRANCH)
        .to_owned()
}

/// `1.2.3` or `v1.2.3` as numbers that compare as versions do.
pub fn version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut next = || parts.next()?.parse::<u32>().ok();
    let found = (next()?, next()?, next()?);
    parts.next().is_none().then_some(found)
}

/// The tag at the end of where `releases/latest` leads.
pub fn tag_of(url: &str) -> Option<&str> {
    let tag = url.trim().rsplit('/').next()?;
    (tag.starts_with('v') && version(tag).is_some()).then_some(tag)
}

fn latest_release(repo: &str) -> Result<String, UpdateError> {
    let page = format!("{}/releases/latest", repo.trim_end_matches(".git"));
    let asked = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            &page,
        ])
        .output()?;
    if !asked.status.success() {
        return Err(UpdateError::Step("asking GitHub for the newest release"));
    }
    tag_of(&text(&asked))
        .map(str::to_owned)
        .ok_or(UpdateError::Step("finding a release"))
}

/// Runs the installer that is on disk with the saved options and `extra`.
fn install(source: &Path, args: &[String]) -> Result<(), UpdateError> {
    let status = Command::new("bash")
        .arg(source.join("install-server.sh"))
        .args(args)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(UpdateError::Step("the installer"))
    }
}

/// The saved options without the branch: the release is named each time.
pub fn without_branch(args: &[String]) -> Vec<String> {
    let mut out = with_branch(args, "");
    out.truncate(out.len() - 2);
    out
}

fn release(
    saved: &[String],
    check: bool,
    force: bool,
    wanted: Option<String>,
) -> Result<(), UpdateError> {
    // An install older than releases saved `--branch main`: it means "newest".
    let wanted = match wanted.filter(|tag| tag != DEFAULT_BRANCH) {
        Some(tag) => tag,
        None => latest_release(value_of(saved, "--repo").unwrap_or(DEFAULT_REPO))?,
    };
    let target = version(&wanted).ok_or_else(|| UpdateError::NotARelease(wanted.clone()))?;
    println!("installed: {INSTALLED}    release: {wanted}");
    let current = version(INSTALLED) >= Some(target);
    if current && !force {
        println!("Already up to date.");
        return Ok(());
    }
    if check {
        println!("An update is available. Run: acpalius-cli update");
        return Ok(());
    }
    let mut args = without_branch(saved);
    args.extend(["--branch".to_owned(), wanted]);
    install(Path::new(SOURCE), &args)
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
    if let Some(name) = &branch
        && !valid_branch(name)
    {
        return Err(UpdateError::BadBranch(name.clone()));
    }
    if !saved.iter().any(|arg| arg == "--from-source") {
        return release(&saved, check, force, branch);
    }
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
    install(source, &with_branch(&saved, &branch))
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
    fn versions_compare_as_numbers() {
        assert!(version("v1.10.0") > version("1.9.9"));
        assert_eq!(version("v1.0.8"), Some((1, 0, 8)));
        for bad in ["main", "v1.0", "v1.0.8.1", "v1.0.x", ""] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_newest_release_is_read_from_where_latest_leads() {
        assert_eq!(
            tag_of("https://github.com/ACpalius/acpalius/releases/tag/v1.1.0\n"),
            Some("v1.1.0")
        );
        assert_eq!(
            tag_of("https://github.com/ACpalius/acpalius/releases"),
            None
        );
    }

    #[test]
    fn a_release_update_drops_the_saved_branch() {
        let saved = args(&["--php", "8.4", "--branch", "main", "--without-ftp"]);
        assert_eq!(
            without_branch(&saved),
            args(&["--php", "8.4", "--without-ftp"])
        );
        assert_eq!(value_of(&saved, "--php"), Some("8.4"));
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
