//! Reads an account's crontab into the panel's typed tasks. The panel runs no
//! free command, so a line is taken only when it is plainly one of them:
//! nothing is guessed.

use crate::cron::{ConsoleCommand, Schedule, ScriptPath, Task, TaskArgs};

#[derive(Debug, Default)]
pub struct Crontab {
    /// Which of the given sites, what it runs and when.
    pub tasks: Vec<(usize, Task, Schedule)>,
    /// Lines that are none of the panel's tasks. They may hold secrets.
    pub left: Vec<String>,
}

/// One site of the account: its domain, and its folder on the old server.
pub struct Home<'a> {
    pub domain: &'a str,
    pub folder: &'a str,
}

pub fn convert(text: &str, home: &str, sites: &[Home<'_>]) -> Crontab {
    let mut found = Crontab::default();
    for line in text.lines().map(str::trim) {
        let first = line.split_whitespace().next().unwrap_or_default();
        // Blank, comment, or a setting such as `MAILTO=""`.
        if first.is_empty() || first.starts_with('#') || first.contains('=') {
            continue;
        }
        match task(line, home, sites) {
            Some(task) => found.tasks.push(task),
            None => found.left.push(line.to_owned()),
        }
    }
    found
}

fn task(line: &str, home: &str, sites: &[Home<'_>]) -> Option<(usize, Task, Schedule)> {
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let when = if let Some(name) = first.strip_prefix('@') {
        match name {
            "hourly" => "0 * * * *",
            "daily" | "midnight" => "0 0 * * *",
            "weekly" => "0 0 * * 0",
            "monthly" => "0 0 1 * *",
            "yearly" | "annually" => "0 0 1 1 *",
            _ => return None,
        }
        .to_owned()
    } else {
        let mut fields = vec![first];
        fields.extend(words.by_ref().take(4));
        fields.join(" ")
    };
    let schedule = Schedule::parse(&when).ok()?;

    // Plesk quotes every word; where the output goes is the panel's business.
    let mut command: Vec<&str> = Vec::new();
    let mut skip_target = false;
    for word in words {
        let word = word.trim_matches(['\'', '"']);
        if std::mem::take(&mut skip_target) {
            continue;
        }
        if matches!(word, ">" | ">>" | "1>" | "2>" | "&>") {
            skip_target = true;
        } else if !(word.starts_with('>')
            || ["1>", "2>", "&>"].iter().any(|to| word.starts_with(to)))
        {
            command.push(word);
        }
    }

    let mut folder = home.to_owned();
    if let ["cd", to, "&&" | ";", ..] = command.as_slice() {
        folder = resolve(&folder, to, home);
        command.drain(..3);
    }
    let (program, rest) = command.split_first()?;
    let name = program.rsplit('/').next()?;

    if matches!(name, "wget" | "curl") {
        let (site, script) = called_url(rest, sites)?;
        return Some((site, script, schedule));
    }
    let is_php = name == "php"
        || name == "lsphp"
        || name.strip_prefix("ea-php").is_some_and(digits)
        || name.strip_prefix("php").is_some_and(digits);
    if !is_php {
        return None;
    }
    let mut rest = rest.iter().skip_while(|word| matches!(**word, "-q" | "-f"));
    let script = resolve(&folder, rest.next()?, home);
    let args: Vec<&str> = rest.copied().collect();
    let (site, inside) = sites
        .iter()
        .enumerate()
        .filter_map(|(number, site)| {
            let inside = script.strip_prefix(site.folder)?.strip_prefix('/')?;
            Some((number, inside))
        })
        .min_by_key(|(_, inside)| inside.len())?;
    let task = match (inside, args.as_slice()) {
        ("artisan", ["schedule:run"]) => Task::LaravelSchedule,
        ("bin/console", [command, args @ ..]) => Task::SymfonyConsole {
            command: ConsoleCommand::parse(command).ok()?,
            args: TaskArgs::parse(&args.join(" ")).ok()?,
        },
        _ => Task::PhpScript {
            script: ScriptPath::parse(inside).ok()?,
            args: TaskArgs::parse(&args.join(" ")).ok()?,
        },
    };
    Some((site, task, schedule))
}

fn digits(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn resolve(folder: &str, path: &str, home: &str) -> String {
    let path = path.trim_end_matches('/');
    if let Some(rest) = path
        .strip_prefix("~/")
        .or_else(|| path.strip_prefix("$HOME/"))
    {
        format!("{home}/{rest}")
    } else if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{folder}/{}", path.trim_start_matches("./"))
    }
}

/// `wget`/`curl` calling a site's own script, as WordPress's cron is often run.
/// Only options that change nothing about the request are accepted.
fn called_url(words: &[&str], sites: &[Home<'_>]) -> Option<(usize, Task)> {
    let mut url = None;
    let mut output = false;
    for word in words {
        if std::mem::take(&mut output) {
            continue;
        }
        if matches!(
            *word,
            "-O" | "-o" | "-qO" | "--output-document" | "--output"
        ) {
            output = true;
        } else if word.starts_with("http://") || word.starts_with("https://") {
            if url.replace(*word).is_some() {
                return None;
            }
        } else if !matches!(
            *word,
            "-q" | "-s"
                | "-S"
                | "-sS"
                | "-L"
                | "-k"
                | "--quiet"
                | "--silent"
                | "--spider"
                | "--no-check-certificate"
                | "-qO-"
                | "-O-"
                | "--delete-after"
        ) {
            return None;
        }
    }
    let (host, path) = url?.split_once("://")?.1.split_once('/')?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    if !(query.is_empty() || query == "doing_wp_cron") {
        return None;
    }
    let site = sites.iter().position(|site| site.domain == host)?;
    let task = Task::PhpScript {
        script: ScriptPath::parse(path).ok()?,
        args: TaskArgs::default(),
    };
    Some((site, task))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITES: [Home<'static>; 2] = [
        Home {
            domain: "main.com",
            folder: "/home/ann/public_html",
        },
        Home {
            domain: "shop.com",
            folder: "/home/ann/public_html/shop.com",
        },
    ];

    fn read(line: &str) -> Crontab {
        convert(line, "/home/ann", &SITES)
    }

    #[test]
    fn plain_php_lines_become_tasks_of_their_site() {
        for (line, site, target, args) in [
            (
                "*/5 * * * * /usr/local/bin/php /home/ann/public_html/shop.com/cron.php a=1 >/dev/null 2>&1",
                1,
                "cron.php",
                "a=1",
            ),
            (
                "@daily cd public_html && php -q jobs/run.php >> /home/ann/log",
                0,
                "jobs/run.php",
                "",
            ),
            (
                "0 1 * * * '/opt/plesk/php/8.1/bin/php' -f '/home/ann/public_html/x.php'",
                0,
                "x.php",
                "",
            ),
            (
                "*/15 * * * * wget -q -O - https://www.shop.com/wp-cron.php?doing_wp_cron >/dev/null",
                1,
                "wp-cron.php",
                "",
            ),
        ] {
            let found = read(line);
            let (number, task, _) = found.tasks.first().unwrap_or_else(|| panic!("{line}"));
            assert_eq!(
                (*number, task.target(), task.args_text().as_str()),
                (site, target, args),
                "{line}"
            );
        }
        let laravel = read("* * * * * cd ~/public_html/shop.com && php artisan schedule:run");
        assert_eq!(laravel.tasks[0].1, Task::LaravelSchedule);
    }

    #[test]
    fn anything_else_is_left_for_a_person() {
        for line in [
            "0 0 * * * /home/ann/backup.sh",
            "0 0 * * * php /home/ann/outside.php",
            "0 0 * * * php public_html/a.php; rm -rf /",
            "0 0 * * * php public_html/a.php | mail a@b.c",
            "0 0 * * * curl https://other.com/cron.php",
            "0 0 * * * curl -d key=1 https://main.com/cron.php",
            "0 0 * * * wget https://main.com/cron.php?key=secret",
            "0 0 1 * 1 php public_html/a.php",
            "@reboot php public_html/a.php",
        ] {
            let found = read(line);
            assert!(found.tasks.is_empty(), "{line}");
            assert_eq!(found.left.len(), 1, "{line}");
        }
        let settings = read("MAILTO=\"\"\n# note\nSHELL=/bin/bash\n");
        assert!(settings.tasks.is_empty() && settings.left.is_empty());
    }
}
