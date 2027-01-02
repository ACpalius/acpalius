//! Reads a pasted command line, as other panels and guides write it, into one
//! of the typed tasks. Nothing of the line is ever run as text: what is not
//! understood is refused.

use super::{ConsoleCommand, HttpCall, Schedule, ScriptPath, Task, TaskArgs, fail};
use crate::models::Framework;
use crate::validation::{DomainName, ValidationError};

const MAX_LINE_BYTES: usize = 4096;
const OUTSIDE: &str = "that path is outside this site's project folder";
const ONE_COMMAND: &str = "only one command per line: no pipes, ';' or '&&'";
const VARIABLE: &str = "variables and command substitution are not supported";

/// Where a command of one site may point.
pub struct Project<'a> {
    pub domain: &'a DomainName,
    /// Absolute, such as `/home/ann/htdocs/example.com`.
    pub folder: &'a str,
    pub framework: Framework,
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    /// `;`, `|`, `&&` and the like.
    Operator(String),
}

/// Words as a shell would split them. Output redirections are dropped: where
/// the output goes is the panel's business.
fn tokens(line: &str) -> Result<Vec<Token>, ValidationError> {
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    // The next word is the target of a redirection.
    let mut skip = false;
    let mut chars = line.chars().peekable();
    let push = |out: &mut Vec<Token>, word: &mut Option<String>, skip: &mut bool| {
        if let Some(text) = word.take()
            && !std::mem::take(skip)
        {
            out.push(Token::Word(text));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => push(&mut out, &mut word, &mut skip),
            '\'' => {
                let text = word.get_or_insert_default();
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => text.push(c),
                        None => return fail("a quote is not closed"),
                    }
                }
            }
            '"' => {
                let text = word.get_or_insert_default();
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('$' | '`') => return fail(VARIABLE),
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\' | '$' | '`')) => text.push(c),
                            Some(c) => text.extend(['\\', c]),
                            None => return fail("a quote is not closed"),
                        },
                        Some(c) => text.push(c),
                        None => return fail("a quote is not closed"),
                    }
                }
            }
            '\\' => match chars.next() {
                Some(c) => word.get_or_insert_default().push(c),
                None => break,
            },
            '$' | '`' => return fail(VARIABLE),
            '<' => return fail("input redirection is not supported"),
            '>' => {
                // `2>` names a stream, not a word of the command.
                if word
                    .as_deref()
                    .is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit()))
                {
                    word = None;
                }
                push(&mut out, &mut word, &mut skip);
                let _ = chars.next_if_eq(&'>');
                if chars.next_if_eq(&'&').is_some() {
                    // `2>&1`: the stream number is all there is to skip.
                    while chars.next_if(|c| c.is_ascii_digit() || *c == '-').is_some() {}
                } else {
                    skip = true;
                }
            }
            '&' if chars.peek() == Some(&'>') => push(&mut out, &mut word, &mut skip),
            ';' | '|' | '&' => {
                push(&mut out, &mut word, &mut skip);
                let mut operator = c.to_string();
                if let Some(next) = chars.next_if_eq(&c) {
                    operator.push(next);
                }
                out.push(Token::Operator(operator));
            }
            c if c.is_control() => return fail("the command holds a control character"),
            c => word.get_or_insert_default().push(c),
        }
    }
    push(&mut out, &mut word, &mut skip);
    Ok(out)
}

/// Takes the schedule off the front of a crontab line, if it has one.
fn take_schedule(words: &mut Vec<String>) -> Result<Option<Schedule>, ValidationError> {
    let Some(first) = words.first() else {
        return Ok(None);
    };
    if let Some(name) = first.strip_prefix('@') {
        let expression = match name {
            "hourly" => "0 * * * *",
            "daily" | "midnight" => "0 0 * * *",
            "weekly" => "0 0 * * 0",
            "monthly" => "0 0 1 * *",
            "yearly" | "annually" => "0 0 1 1 *",
            _ => return fail("@reboot and other special times are not supported"),
        };
        words.remove(0);
        return Schedule::parse(expression).map(Some);
    }
    let field = |w: &String| {
        !w.is_empty()
            && w.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'*' | b'/' | b',' | b'-'))
    };
    if !field(first) {
        return Ok(None);
    }
    if words.len() < 6 || !words[..5].iter().all(field) {
        return fail("a schedule has five fields: minute hour day month weekday");
    }
    let expression = words.drain(..5).collect::<Vec<_>>().join(" ");
    Schedule::parse(&expression).map(Some)
}

/// `path` relative to the project folder, from the folder `from` (relative to
/// the project folder too).
fn inside(project: &Project<'_>, from: &str, path: &str) -> Result<String, ValidationError> {
    let relative = if path.starts_with('/') {
        let domain = project.domain.as_str();
        let bare = domain.strip_prefix("www.").unwrap_or(domain);
        // The same folder, as this panel or another one writes it:
        // `/home/<account>/htdocs/[www.]<domain>`.
        let foreign = path
            .strip_prefix("/home/")
            .and_then(|rest| rest.split_once("/htdocs/"))
            .filter(|(account, _)| !account.contains('/'))
            .and_then(|(_, rest)| {
                let (folder, rest) = rest.split_once('/').unwrap_or((rest, ""));
                (folder.strip_prefix("www.").unwrap_or(folder) == bare).then_some(rest)
            });
        let own = path
            .strip_prefix(project.folder)
            .and_then(|rest| match rest {
                "" => Some(""),
                rest => rest.strip_prefix('/'),
            });
        match own.or(foreign) {
            Some(rest) => rest.to_owned(),
            None => return fail(OUTSIDE),
        }
    } else if path.starts_with('~') {
        return fail(OUTSIDE);
    } else if from.is_empty() {
        path.to_owned()
    } else {
        format!("{from}/{path}")
    };
    let parts: Vec<&str> = relative
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect();
    if parts.contains(&"..") {
        return fail("'..' is not allowed in a script path");
    }
    Ok(parts.join("/"))
}

fn is_php(name: &str) -> bool {
    let version = |v: &str| v.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    name == "lsphp"
        || name.strip_prefix("ea-php").is_some_and(version)
        || name.strip_prefix("php").is_some_and(version)
}

fn php_task(project: &Project<'_>, from: &str, words: &[String]) -> Result<Task, ValidationError> {
    let mut words = words
        .iter()
        .skip_while(|word| matches!(word.as_str(), "-q" | "-f"));
    let Some(script) = words.next() else {
        return fail("the command names no script");
    };
    if script.starts_with('-') {
        return fail("options of PHP itself (such as -d or -r) are not supported");
    }
    let script = inside(project, from, script)?;
    let args: Vec<&str> = words.map(String::as_str).collect();
    // Joining must not turn one quoted argument into several.
    if args
        .iter()
        .any(|a| a.is_empty() || a.contains(char::is_whitespace))
    {
        return fail("arguments cannot contain blanks");
    }
    Ok(
        match (script.as_str(), args.as_slice(), project.framework) {
            ("artisan", ["schedule:run"], Framework::Laravel) => Task::LaravelSchedule,
            ("bin/console", [command, rest @ ..], Framework::Symfony)
                if ConsoleCommand::parse(command).is_ok() =>
            {
                Task::SymfonyConsole {
                    command: ConsoleCommand::parse(command)?,
                    args: TaskArgs::parse(&rest.join(" "))?,
                }
            }
            _ => Task::PhpScript {
                script: ScriptPath::parse(&script)?,
                args: TaskArgs::parse(&args.join(" "))?,
            },
        },
    )
}

/// `curl` or `wget` calling an address. Only options that are understood are
/// taken; one that reads or writes files, or turns certificate checks off, is
/// refused.
fn http_task(program: &str, words: &[String]) -> Result<Task, ValidationError> {
    const OPTION: &str = "that curl or wget option is not supported";
    let wget = program == "wget";
    let mut url = None;
    let mut method = None;
    let mut headers = Vec::new();
    let mut data: Option<String> = None;
    let mut words = words.iter().map(String::as_str);
    while let Some(word) = words.next() {
        if !word.starts_with('-') || word == "-" {
            if url.replace(word).is_some() {
                return fail("one address per line");
            }
            continue;
        }
        // `--header=x` and `--header x` are the same.
        let (name, mut joined) = match word.split_once('=') {
            Some((name, value)) if word.starts_with("--") => (name, Some(value)),
            _ => (word, None),
        };
        // A bundle such as `-fsS`, possibly ending in an option with a value.
        let flags = if wget { "qS" } else { "fsSLgv" };
        let takes: &str = if wget { "O" } else { "XHdomAe" };
        let name = if !name.starts_with("--") && name.len() > 2 {
            let mut rest = &name[1..];
            while rest.starts_with(|c| flags.contains(c)) {
                rest = &rest[1..];
            }
            match rest.chars().next() {
                None => continue,
                Some(c) if takes.contains(c) => {
                    joined = Some(&rest[1..]).filter(|v| !v.is_empty());
                    &format!("-{c}")
                }
                Some(_) => return fail(OPTION),
            }
        } else {
            name
        };
        let mut value = || {
            joined
                .or_else(|| words.next())
                .ok_or(ValidationError::Cron("an option is missing its value"))
        };
        match (wget, name) {
            (false, "-f" | "-s" | "-S" | "-L" | "-g" | "-v")
            | (false, "--fail" | "--silent" | "--show-error" | "--location" | "--compressed")
            | (false, "--globoff" | "--no-progress-meter" | "--fail-with-body")
            | (true, "-q" | "-S" | "--quiet" | "--spider" | "--delete-after") => {}
            // Where the answer goes, and how long to wait: the panel's business.
            (false, "-o" | "--output" | "-m" | "--max-time" | "--connect-timeout")
            | (false, "--retry")
            | (true, "-O" | "--output-document" | "--timeout" | "--tries" | "-T" | "-t") => {
                value()?;
            }
            (false, "-X" | "--request") => method = Some(value()?.to_ascii_uppercase()),
            (false, "-H" | "--header") | (true, "--header") => headers.push(value()?.to_owned()),
            (false, "-A" | "--user-agent") | (true, "-U" | "--user-agent") => {
                headers.push(format!("User-Agent: {}", value()?));
            }
            (false, "-e" | "--referer") => headers.push(format!("Referer: {}", value()?)),
            (false, "-d" | "--data" | "--data-raw" | "--data-ascii") | (true, "--post-data") => {
                let part = value()?;
                if part.starts_with('@') && name != "--data-raw" {
                    return fail("reading the body from a file is not supported");
                }
                data = Some(match data {
                    Some(before) => format!("{before}&{part}"),
                    None => part.to_owned(),
                });
            }
            (false, "--url") => {
                if url.replace(value()?).is_some() {
                    return fail("one address per line");
                }
            }
            (false, "-k" | "--insecure") | (true, "--no-check-certificate") => {
                return fail("certificate checks cannot be turned off; remove that option");
            }
            _ => return fail(OPTION),
        }
    }
    let Some(url) = url else {
        return fail("the command names no address");
    };
    let post = match method.as_deref() {
        None => data.is_some(),
        Some("POST") => true,
        Some("GET") if data.is_none() => false,
        _ => return fail("only GET and POST requests are supported"),
    };
    Ok(Task::Http(HttpCall::new(url, post, headers, data)?))
}

/// One line: the task, and its schedule if the line starts with one.
pub fn parse_line(
    line: &str,
    project: &Project<'_>,
) -> Result<(Task, Option<Schedule>), ValidationError> {
    if line.len() > MAX_LINE_BYTES {
        return fail("the command is too long");
    }
    let mut parts = tokens(line.trim())?;
    // `cd folder && command`.
    let mut cd = None;
    if let [Token::Word(w), Token::Word(_), Token::Operator(op), ..] = parts.as_slice()
        && w == "cd"
        && matches!(op.as_str(), "&&" | ";")
        && let Some(Token::Word(folder)) = parts.drain(..3).nth(1)
    {
        cd = Some(folder);
    }
    let mut words = Vec::new();
    let mut schedule = None;
    let mut rest = parts.into_iter();
    for token in rest.by_ref() {
        match token {
            Token::Word(word) => words.push(word),
            Token::Operator(op) => {
                // `<schedule> cd folder && command`.
                schedule = take_schedule(&mut words)?;
                match (words.as_slice(), op.as_str(), &cd) {
                    ([w, folder], "&&" | ";", None) if w == "cd" => {
                        cd = Some(folder.clone());
                        words.clear();
                    }
                    _ => return fail(ONE_COMMAND),
                }
            }
        }
    }
    if schedule.is_none() {
        schedule = take_schedule(&mut words)?;
    }
    let from = match &cd {
        Some(folder) => inside(project, "", folder)?,
        None => String::new(),
    };
    let Some((program, args)) = words.split_first() else {
        return fail("the command is empty");
    };
    let name = program.rsplit('/').next().unwrap_or_default();
    let task = if matches!(name, "curl" | "wget") {
        http_task(name, args)?
    } else if is_php(name) {
        php_task(project, &from, args)?
    } else if program.starts_with("http://") || program.starts_with("https://") {
        http_task("curl", &words)?
    } else if name.ends_with(".php") || matches!(name, "artisan" | "console") {
        php_task(project, &from, &words)?
    } else {
        return fail("only PHP scripts and curl or wget requests can be scheduled");
    };
    if !task.fits(project.framework) {
        return fail("that kind of task is not for this kind of site");
    }
    Ok((task, schedule))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const FOLDER: &str = "/home/shopuser/htdocs/shopuser.com";

    fn read(line: &str) -> Result<(Task, Option<String>), ValidationError> {
        let domain = DomainName::parse("shopuser.com").unwrap();
        let project = Project {
            domain: &domain,
            folder: FOLDER,
            framework: Framework::Generic,
        };
        parse_line(line, &project).map(|(task, s)| (task, s.map(|s| s.as_str().to_owned())))
    }

    #[test]
    fn pasted_php_lines_are_understood() {
        for (line, argv) in [
            (
                "/usr/bin/php8.4 /home/shopuser/htdocs/www.shopuser.com/cp-core/bin/console cp:cron:run --env=prod >/dev/null 2>&1",
                "php cp-core/bin/console cp:cron:run --env=prod",
            ),
            (
                "/usr/bin/php8.4 /home/shopuser/htdocs/www.shopuser.com/cron.php > /dev/null 2>&1",
                "php cron.php",
            ),
            (
                "cd /home/shopuser/htdocs/shopuser.com/jobs && php -q ./run.php >> /tmp/x.log",
                "php jobs/run.php",
            ),
            ("cron.php", "php cron.php"),
        ] {
            let (task, schedule) = read(line).unwrap();
            assert_eq!(task.argv("php").join(" "), argv, "{line}");
            assert_eq!(schedule, None, "{line}");
        }
        let (_, schedule) =
            read("*/10 * * * * cd ~ ; php a.php").map_or((None, None), |r| (Some(r.0), r.1));
        assert_eq!(schedule, None);
        let (_, schedule) = read("@daily php a.php &> /dev/null").unwrap();
        assert_eq!(schedule.as_deref(), Some("0 0 * * *"));
    }

    #[test]
    fn a_curl_line_becomes_a_request() {
        let (task, schedule) = read(
            "*/5 * * * * curl -fsS -X POST -H 'Authorization: Bearer abc123' 'https://www.shopuser.com/cron/execute' > /dev/null 2>&1",
        )
        .unwrap();
        assert_eq!(schedule.as_deref(), Some("*/5 * * * *"));
        let Task::Http(call) = &task else {
            panic!("{task:?}")
        };
        assert_eq!(call.url(), "https://www.shopuser.com/cron/execute");
        assert!(call.is_post());
        assert_eq!(call.headers(), ["Authorization: Bearer abc123"]);
        // Nothing secret where it would be shown or logged.
        assert!(!format!("{task:?}").contains("abc123"));
        assert!(!task.describe().contains("abc123"));
        // What is stored reads back the same.
        let again = Task::from_parts(task.kind(), task.target(), &task.args_text()).unwrap();
        assert_eq!(again, task);
        assert!(read("wget -q -O - https://shopuser.com/wp-cron.php?doing_wp_cron").is_ok());
        assert!(read("https://shopuser.com/cron").is_ok());
    }

    #[test]
    fn dangerous_or_unknown_lines_are_refused() {
        for line in [
            "php a.php; rm -rf /",
            "php a.php | mail a@b.c",
            "php a.php && php b.php",
            "php a.php $(id)",
            "php a.php `id`",
            "php /etc/passwd",
            "php /home/other/htdocs/other.com/a.php",
            "php ../a.php",
            "php -r 'system(1);'",
            "php -d auto_prepend_file=x a.php",
            "rm -rf /",
            "curl -k https://shopuser.com/x",
            "curl -o /etc/x -T /etc/passwd https://shopuser.com/x",
            "curl -d @/etc/passwd https://shopuser.com/x",
            "curl -H @/etc/passwd https://shopuser.com/x",
            "curl file:///etc/passwd",
            "curl http://127.0.0.1:8870/",
            "curl http://localhost/",
            "curl https://user:pw@shopuser.com/",
            "curl -K /etc/x https://shopuser.com/",
            "@reboot php a.php",
            "php 'a.php",
            "",
        ] {
            assert!(read(line).is_err(), "{line}");
        }
    }
}
