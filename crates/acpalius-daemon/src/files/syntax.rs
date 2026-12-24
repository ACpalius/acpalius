//! Syntax checks that never run the code being checked.
//!
//! Data formats are parsed in this process. PHP is checked with the site's own
//! `php -l`, started with an empty environment, no `php.ini`, the text on its
//! standard input and three seconds to answer; `-l` only parses. The helper
//! already runs as the site's user, so even that process has no more reach
//! than the site's PHP has.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use acpalius_core::files::{SyntaxIssue, SyntaxReport};

const PHP_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_ISSUES: usize = 20;

fn issue(line: usize, column: usize, message: impl Into<String>) -> SyntaxIssue {
    SyntaxIssue {
        line: u32::try_from(line.max(1)).unwrap_or(u32::MAX),
        column: u32::try_from(column).unwrap_or(0),
        message: message.into().chars().take(300).collect(),
    }
}

fn report(tool: &str, issues: Vec<SyntaxIssue>) -> SyntaxReport {
    SyntaxReport {
        checked: true,
        tool: tool.to_owned(),
        issues,
    }
}

/// Line and column (both from 1) of a byte offset.
fn position(text: &str, offset: usize) -> (usize, usize) {
    let end = offset.min(text.len());
    let before = text.get(..end).unwrap_or_default();
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    (line, column)
}

/// The extension that decides how a file is checked.
fn extension(name: &str) -> String {
    let file = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    if file == ".env" || file.starts_with(".env.") || file.ends_with(".env") {
        return "env".into();
    }
    file.rsplit_once('.')
        .map_or_else(String::new, |(_, ext)| ext.to_owned())
}

/// Checks `bytes` as the file called `name`. `php` is the site's CLI binary.
pub fn check(name: &str, bytes: &[u8], php: Option<&Path>) -> SyntaxReport {
    let ext = extension(name);
    let supported = matches!(
        ext.as_str(),
        "php" | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "env" | "cnf" | "conf"
    );
    if !supported {
        return SyntaxReport::default();
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let (line, column) = position(&String::from_utf8_lossy(bytes), error.valid_up_to());
            return report(
                "utf-8",
                vec![issue(line, column, "the file is not valid UTF-8 text")],
            );
        }
    };
    match ext.as_str() {
        "php" => match php {
            Some(binary) => php_lint(binary, text),
            None => SyntaxReport::default(),
        },
        "json" => json(text),
        "toml" => toml(text),
        "yaml" | "yml" => yaml(text),
        "xml" => xml(text),
        "ini" | "cnf" | "conf" => ini(text),
        _ => env(text),
    }
}

fn json(text: &str) -> SyntaxReport {
    let issues = match serde_json::from_str::<serde::de::IgnoredAny>(text) {
        Ok(_) => Vec::new(),
        Err(error) => vec![issue(error.line(), error.column(), error.to_string())],
    };
    report("json", issues)
}

fn toml(text: &str) -> SyntaxReport {
    let issues = match text.parse::<toml::Table>() {
        Ok(_) => Vec::new(),
        Err(error) => {
            let (line, column) = error
                .span()
                .map_or((1, 0), |span| position(text, span.start));
            vec![issue(line, column, error.message())]
        }
    };
    report("toml", issues)
}

fn yaml(text: &str) -> SyntaxReport {
    // Event by event: building the tree would copy what every alias names, and
    // a few lines of aliases of aliases fill any memory.
    let mut parser = yaml_rust2::parser::Parser::new_from_str(text);
    let issues = loop {
        match parser.next_token() {
            Ok((yaml_rust2::parser::Event::StreamEnd, _)) => break Vec::new(),
            Ok(_) => {}
            Err(error) => {
                let marker = error.marker();
                break vec![issue(marker.line(), marker.col() + 1, error.info())];
            }
        }
    };
    report("yaml", issues)
}

fn xml(text: &str) -> SyntaxReport {
    let options = roxmltree::ParsingOptions {
        // Entity expansion is where XML parsers blow up; none is needed here.
        allow_dtd: false,
        ..roxmltree::ParsingOptions::default()
    };
    let issues = match roxmltree::Document::parse_with_options(text, options) {
        Ok(_) => Vec::new(),
        Err(error) => {
            let at = error.pos();
            vec![issue(at.row as usize, at.col as usize, error.to_string())]
        }
    };
    report("xml", issues)
}

/// `[section]`, `key = value`, comments with `;` or `#`; quotes must close.
fn ini(text: &str) -> SyntaxReport {
    let mut issues = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        if issues.len() >= MAX_ISSUES {
            break;
        }
        let line = raw.trim();
        let number = index + 1;
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if !rest.contains(']') {
                issues.push(issue(number, raw.len(), "the section is not closed with ]"));
            }
            continue;
        }
        match line.split_once('=') {
            Some((key, value)) => {
                if key.trim().is_empty() {
                    issues.push(issue(number, 1, "a value without a name"));
                }
                if unbalanced_quote(value) {
                    issues.push(issue(number, raw.len(), "a quote is not closed"));
                }
            }
            None => {
                let bare = line
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '[' | ']'));
                if !bare {
                    issues.push(issue(number, 1, "expected name = value"));
                }
            }
        }
    }
    report("ini", issues)
}

/// Whether a value opens a quote it does not close. A trailing comment is
/// not looked at; a backslash escapes in double quotes.
fn unbalanced_quote(value: &str) -> bool {
    let mut open: Option<char> = None;
    let mut escaped = false;
    for c in value.trim().chars() {
        match open {
            Some(quote) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' && quote == '"' {
                    escaped = true;
                } else if c == quote {
                    open = None;
                }
            }
            None if c == '"' || c == '\'' => open = Some(c),
            None if c == ';' || c == '#' => break,
            None => {}
        }
    }
    open.is_some()
}

/// `KEY=value` lines; a quoted value may run over several lines.
fn env(text: &str) -> SyntaxReport {
    let mut issues = Vec::new();
    let mut quote: Option<(char, usize)> = None;
    for (index, raw) in text.lines().enumerate() {
        if issues.len() >= MAX_ISSUES {
            break;
        }
        let number = index + 1;
        if let Some((mark, _)) = quote {
            if raw.contains(mark) {
                quote = None;
            }
            continue;
        }
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((key, value)) = line.split_once('=') else {
            issues.push(issue(number, 1, "expected KEY=value"));
            continue;
        };
        let key = key.trim_end();
        let valid_key = key
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        if !valid_key {
            issues.push(issue(number, 1, format!("\"{key}\" is not a valid name")));
        }
        let value = value.trim_start();
        if let Some(mark) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let rest = &value[1..];
            let closed = rest
                .char_indices()
                .any(|(at, c)| c == mark && !(mark == '"' && rest[..at].ends_with('\\')));
            if !closed {
                quote = Some((mark, number));
            }
        }
    }
    if let Some((mark, line)) = quote {
        issues.push(issue(
            line,
            1,
            format!("a value opens {mark} and never closes it"),
        ));
    }
    report("env", issues)
}

/// `php -l` over the text, with a deadline.
fn php_lint(binary: &Path, text: &str) -> SyntaxReport {
    let spawned = Command::new(binary)
        .env_clear()
        .args([
            "-n",
            "-d",
            "display_errors=1",
            "-d",
            "html_errors=0",
            "-d",
            "log_errors=0",
            "-l",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir("/")
        .spawn();
    let Ok(mut child) = spawned else {
        // No PHP of that version here: nothing was checked.
        return SyntaxReport::default();
    };
    if let Some(mut input) = child.stdin.take() {
        // A parser that stops early closes its input; that is not an error.
        let _ = input.write_all(text.as_bytes());
    }
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < PHP_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                // Out of time: stop it and say so.
                let _ = child.kill();
                let _ = child.wait();
                return report("php", vec![issue(1, 0, "the PHP check took too long")]);
            }
        }
    };
    let mut output = String::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = stdout.take(64 * 1024).read_to_string(&mut output);
    }
    if status.is_some_and(|status| status.success()) {
        return report("php", Vec::new());
    }
    report("php", php_issues(&output))
}

/// `PHP Parse error:  syntax error, unexpected token "}" in Standard input
/// code on line 3`, possibly several.
fn php_issues(output: &str) -> Vec<SyntaxIssue> {
    let mut issues = Vec::new();
    for line in output.lines() {
        let Some((message, number)) = line.rsplit_once(" on line ") else {
            continue;
        };
        let Ok(number) = number.trim().parse::<usize>() else {
            continue;
        };
        let message = message
            .trim_start_matches("PHP ")
            .trim_start_matches("Parse error:")
            .trim_start_matches("Fatal error:")
            .trim();
        let message = message
            .strip_suffix(" in Standard input code")
            .unwrap_or(message);
        issues.push(issue(number, 0, message));
        if issues.len() >= MAX_ISSUES {
            break;
        }
    }
    if issues.is_empty() {
        issues.push(issue(1, 0, "PHP reported a syntax error"));
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(name: &str, text: &str) -> Option<(u32, u32)> {
        let report = check(name, text.as_bytes(), None);
        assert!(report.checked, "{name} was not checked");
        report.issues.first().map(|i| (i.line, i.column))
    }

    #[test]
    fn json_errors_have_a_line_and_a_column() {
        assert_eq!(first("a.json", r#"{"a": 1}"#), None);
        assert_eq!(
            first("a.json", "{\n  \"a\": 1,\n  \"b\": \n}").map(|(line, _)| line),
            Some(4)
        );
        assert!(first("a.json", "").is_some());
    }

    #[test]
    fn toml_errors_name_the_line() {
        assert_eq!(first("c.toml", "a = 1\n[t]\nb = \"x\"\n"), None);
        let (line, _) = first("c.toml", "a = 1\nb = = 2\n").unwrap();
        assert_eq!(line, 2);
    }

    #[test]
    fn yaml_errors_name_the_line() {
        assert_eq!(first("c.yml", "a: 1\nb:\n  - x\n"), None);
        let (line, _) = first("c.yaml", "a: 1\nb: [1, 2\nc: 3\n").unwrap();
        assert!(line >= 2);
    }

    #[test]
    fn xml_errors_name_the_line_and_dtds_are_refused() {
        assert_eq!(first("a.xml", "<a><b/></a>"), None);
        assert_eq!(
            first("a.xml", "<a>\n<b></a>").map(|(line, _)| line),
            Some(2)
        );
        // Entity bombs need a DTD.
        let bomb = "<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>";
        assert!(first("a.xml", bomb).is_some());
    }

    #[test]
    fn ini_sections_and_quotes_are_checked() {
        assert_eq!(first("php.ini", "[PHP]\nmemory_limit = 128M\n; c\n"), None);
        assert_eq!(first("a.ini", "[PHP\nx=1"), Some((1, 4)));
        assert_eq!(first("a.cnf", "ok=1\nname = \"open\n"), Some((2, 12)));
        assert_eq!(first("a.cnf", "ok=1\nskip-networking\n"), None);
        assert_eq!(first("a.ini", "x=1\n=2\n"), Some((2, 1)));
    }

    #[test]
    fn env_files_flag_quotes_and_names() {
        assert_eq!(first(".env", "A=1\n# c\nexport B=\"two\"\nC='x y'\n"), None);
        assert_eq!(first("shared/.env", "A=1\nNOEQUALS\n"), Some((2, 1)));
        assert_eq!(first(".env.local", "9A=1\n"), Some((1, 1)));
        assert_eq!(first("prod.env", "A=\"never closed\nB=1\n"), Some((1, 1)));
        // A quoted value may run on.
        assert_eq!(first(".env", "KEY=\"line one\nline two\"\nB=1\n"), None);
    }

    #[test]
    fn text_that_is_not_utf8_is_reported() {
        let report = check("a.json", b"{\"a\": \"\xff\"}", None);
        assert_eq!(report.tool, "utf-8");
        assert_eq!(report.issues.len(), 1);
    }

    #[test]
    fn other_files_are_left_to_the_editor() {
        for name in ["a.js", "a.css", "a.html", "a.txt", "Makefile"] {
            assert_eq!(check(name, b"x", None), SyntaxReport::default(), "{name}");
        }
        // PHP without a binary is not checked either.
        assert!(!check("a.php", b"<?php", None).checked);
    }

    #[test]
    fn php_messages_become_issues() {
        let issues = php_issues(
            "PHP Parse error:  syntax error, unexpected token \"}\" in Standard input code on line 3\n",
        );
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 3);
        assert_eq!(issues[0].message, "syntax error, unexpected token \"}\"");
        assert_eq!(php_issues("garbage")[0].line, 1);
    }

    #[cfg(unix)]
    mod php {
        use std::io::Write;
        use std::process::{Command, Stdio};

        use super::*;

        /// A stand-in `php` that fails on the word BROKEN, so the tests do
        /// not need PHP installed. It never runs the input either.
        fn fake(dir: &Path, body: &str) -> std::path::PathBuf {
            let path = dir.join("php");
            // Written by another process: a file this one holds open for
            // writing, or that a test running beside it inherited, cannot be
            // run ("text file busy").
            let mut writer = Command::new("install")
                .args(["-m", "755", "/dev/stdin"])
                .arg(&path)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            writer
                .stdin
                .take()
                .unwrap()
                .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
                .unwrap();
            assert!(writer.wait().unwrap().success());
            path
        }

        #[test]
        fn a_clean_file_and_a_broken_one() {
            let dir = tempfile::tempdir().unwrap();
            let binary = fake(
                dir.path(),
                "if grep -q BROKEN; then echo 'PHP Parse error:  syntax error, unexpected end of file in Standard input code on line 2'; exit 255; fi",
            );
            let ok = check("a.php", b"<?php echo 1;", Some(&binary));
            assert!(ok.checked && ok.issues.is_empty());
            let bad = check("a.php", b"<?php\nBROKEN", Some(&binary));
            assert_eq!(bad.issues.len(), 1);
            assert_eq!(bad.issues[0].line, 2);
        }

        #[test]
        fn a_check_that_hangs_is_stopped_after_three_seconds() {
            let dir = tempfile::tempdir().unwrap();
            let binary = fake(dir.path(), "sleep 30");
            let started = Instant::now();
            let report = check("a.php", b"<?php", Some(&binary));
            assert!(started.elapsed() < Duration::from_secs(10));
            assert_eq!(report.issues.len(), 1);
        }

        #[test]
        fn the_home_directory_is_not_passed_on() {
            let dir = tempfile::tempdir().unwrap();
            let binary = fake(
                dir.path(),
                "if [ -n \"$HOME$SECRET\" ]; then echo 'PHP Parse error: leaked on line 1'; exit 255; fi",
            );
            let report = check("a.php", b"<?php", Some(&binary));
            assert!(report.issues.is_empty());
        }
    }
}
