//! Reads the installer's output of the latest update run: which stage it is
//! in, how far that is, and how it ended.

/// The installer's stages in order: how each one's `==>` line starts, and how
/// much of the whole is behind when it begins.
const STAGES: [(&str, u8); 11] = [
    ("Tools", 10),
    ("Source code", 15),
    ("System packages", 20),
    ("Rust toolchain", 35),
    ("Temporary swap", 40),
    ("Building", 45),
    ("Installing the services", 75),
    ("WP-CLI", 85),
    ("phpMyAdmin", 90),
    ("Administrator", 93),
    ("Health check", 96),
];
/// What `acpalius-cli update` prints first: a run begins there.
const START: &str = "installed: ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Running,
    Done,
    UpToDate,
    /// The new version did not start; the old one is back.
    RolledBack,
    TimedOut,
    Failed,
    /// Nothing to say: no run is in the log.
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Progress {
    pub outcome: Outcome,
    pub percent: u8,
    /// The installer's own name of the stage.
    pub stage: String,
    /// The last run's lines, without terminal colours.
    pub log: String,
}

/// Without `ESC [ … m` colour sequences.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for end in chars.by_ref() {
                if end.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub(super) fn read(log: &str, running: bool) -> Progress {
    let lines: Vec<String> = log.lines().map(plain).collect();
    let from = lines
        .iter()
        .rposition(|line| line.starts_with(START))
        .unwrap_or(0);
    let run = &lines[from..];
    let has = |part: &str| run.iter().any(|line| line.contains(part));
    let (mut percent, mut stage) = (if run.is_empty() { 0 } else { 3 }, String::new());
    for line in run {
        if line.starts_with("downloading ACpalius") {
            (percent, stage) = (5, line.clone());
        }
        if let Some(name) = line.strip_prefix("==> ")
            && let Some((_, at)) = STAGES.iter().find(|(start, _)| name.starts_with(start))
        {
            (percent, stage) = (*at, name.to_owned());
        }
    }
    let outcome = if running {
        Outcome::Running
    } else if has("previous version is running again") {
        Outcome::RolledBack
    } else if has("runtime time limit") {
        Outcome::TimedOut
    } else if has("ACpalius is installed and ready") {
        Outcome::Done
    } else if has("Already up to date.") {
        Outcome::UpToDate
    } else if has("==> ") || run.iter().any(|line| line.starts_with("error: ")) {
        // A run that stopped without saying it finished.
        Outcome::Failed
    } else {
        Outcome::Idle
    };
    if matches!(outcome, Outcome::Done | Outcome::UpToDate) {
        percent = 100;
    }
    Progress {
        outcome,
        percent,
        stage,
        log: run.join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str =
        "installed: 1.2.0    release: v1.2.1\n\u{1b}[1m==> Building (about)\u{1b}[0m\n";

    #[test]
    fn the_stage_is_the_last_one_of_the_last_run() {
        let log = format!("installed: 1.1.0\nerror: old run\n{RUN}");
        let found = read(&log, true);
        assert_eq!((found.outcome, found.percent), (Outcome::Running, 45));
        assert_eq!(found.stage, "Building (about)");
        assert!(!found.log.contains("old run") && !found.log.contains('\u{1b}'));
    }

    #[test]
    fn each_end_is_told_apart() {
        let end = |tail: &str| read(&format!("{RUN}{tail}"), false).outcome;
        assert_eq!(end(" ACpalius is installed and ready.\n"), Outcome::Done);
        assert_eq!(
            end("error: the update failed and the previous version is running again\n"),
            Outcome::RolledBack
        );
        assert_eq!(
            end("Service reached runtime time limit.\n"),
            Outcome::TimedOut
        );
        assert_eq!(end("error: no disk\n"), Outcome::Failed);
        assert_eq!(end(""), Outcome::Failed);
        assert_eq!(read("", false).outcome, Outcome::Idle);
    }
}
