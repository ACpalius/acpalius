//! Scheduled tasks of a site.
//!
//! Nobody writes a command line. A task is one of three typed kinds, each with
//! validated parts, and the schedule is a five field cron expression that is
//! turned into a systemd `OnCalendar=` value. The daemon runs every task as a
//! oneshot service inside the site's cage.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::models::Framework;
use crate::validation::{SiteId, SiteUser, ValidationError};

/// Tasks one site may have.
pub const MAX_JOBS_PER_SITE: i64 = 20;
mod command;
mod http;

pub use command::{Project, parse_line};
pub use http::HttpCall;

const MAX_SCRIPT_BYTES: usize = 200;
const MAX_ARG_BYTES: usize = 100;
const MAX_ARGS: usize = 16;
const MAX_SCHEDULE_BYTES: usize = 100;

fn fail<T>(reason: &'static str) -> Result<T, ValidationError> {
    Err(ValidationError::Cron(reason))
}

/// Ready made schedules for the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    EveryMinute,
    EveryFiveMinutes,
    Hourly,
    Daily,
    Weekly,
}

impl Preset {
    pub const ALL: [Self; 5] = [
        Self::EveryMinute,
        Self::EveryFiveMinutes,
        Self::Hourly,
        Self::Daily,
        Self::Weekly,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::EveryMinute => "every_minute",
            Self::EveryFiveMinutes => "every_5_minutes",
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
        }
    }

    pub fn expression(self) -> &'static str {
        match self {
            Self::EveryMinute => "* * * * *",
            Self::EveryFiveMinutes => "*/5 * * * *",
            Self::Hourly => "0 * * * *",
            Self::Daily => "0 0 * * *",
            Self::Weekly => "0 0 * * 0",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.key() == key)
    }
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// A validated cron expression: minute, hour, day of month, month, weekday.
///
/// Day of month and weekday cannot both be restricted. Cron would run on
/// either, systemd on both, and the difference is a classic surprise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    text: String,
    on_calendar: String,
}

/// Values of one field, `None` where it allows every value.
fn expand(
    field: &str,
    min: u32,
    max: u32,
    name: &'static str,
) -> Result<BTreeSet<u32>, ValidationError> {
    let number = |text: &str| -> Result<u32, ValidationError> {
        if text.is_empty() || text.len() > 3 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return fail(name);
        }
        text.parse().or_else(|_| fail(name))
    };
    let mut values = BTreeSet::new();
    for part in field.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, number(step)?),
            None => (part, 1),
        };
        if step == 0 {
            return fail(name);
        }
        let (first, last) = if range == "*" {
            (min, max)
        } else if let Some((from, to)) = range.split_once('-') {
            (number(from)?, number(to)?)
        } else if part.contains('/') {
            // `5/10` means different things to different crons.
            return fail(name);
        } else {
            let value = number(range)?;
            (value, value)
        };
        if first < min || last > max || first > last {
            return fail(name);
        }
        values.extend((first..=last).step_by(step as usize));
    }
    Ok(values)
}

fn render(values: &BTreeSet<u32>, min: u32, max: u32) -> String {
    if values.len() as u32 == max - min + 1 {
        return "*".to_owned();
    }
    values
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

impl Schedule {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if input.len() > MAX_SCHEDULE_BYTES {
            return fail("the schedule is too long");
        }
        let fields: Vec<&str> = input.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields.as_slice() else {
            return fail("a schedule has five fields: minute hour day month weekday");
        };
        let minutes = expand(minute, 0, 59, "minute must be 0-59")?;
        let hours = expand(hour, 0, 23, "hour must be 0-23")?;
        let days = expand(day, 1, 31, "day of month must be 1-31")?;
        let months = expand(month, 1, 12, "month must be 1-12")?;
        // 7 is a second spelling of Sunday.
        let weekdays: BTreeSet<u32> = expand(weekday, 0, 7, "weekday must be 0-7")?
            .into_iter()
            .map(|day| day % 7)
            .collect();

        let day_free = days.len() == 31;
        let weekday_free = weekdays.len() == 7;
        if !day_free && !weekday_free {
            return fail("day of month and weekday cannot both be set");
        }

        let weekday_part = if weekday_free {
            String::new()
        } else {
            // Monday first, as systemd counts.
            let names: Vec<&str> = (1..=7)
                .map(|day| day % 7)
                .filter(|day| weekdays.contains(day))
                .map(|day| WEEKDAYS[day as usize])
                .collect();
            format!("{} ", names.join(","))
        };
        let on_calendar = format!(
            "{weekday_part}*-{}-{} {}:{}:00",
            render(&months, 1, 12),
            render(&days, 1, 31),
            render(&hours, 0, 23),
            render(&minutes, 0, 59),
        );
        Ok(Self {
            text: fields.join(" "),
            on_calendar,
        })
    }

    pub fn from_preset(preset: Preset) -> Result<Self, ValidationError> {
        Self::parse(preset.expression())
    }

    /// The expression with single blanks, as it is stored.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The value for `OnCalendar=`.
    pub fn on_calendar(&self) -> &str {
        &self.on_calendar
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// A `.php` file below the project folder, written relative to it, or a
/// framework's `artisan` or `console` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ScriptPath(String);

impl ScriptPath {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if input.is_empty() || input.len() > MAX_SCRIPT_BYTES {
            return fail("the script path is 1 to 200 characters");
        }
        if input.contains("..") {
            return fail("'..' is not allowed in a script path");
        }
        let name = input.rsplit('/').next().unwrap_or_default();
        if !input.ends_with(".php") && !matches!(name, "artisan" | "console") {
            return fail("the script must be a .php file");
        }
        for part in input.split('/') {
            let plain = !part.is_empty()
                && part != "."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
            if !plain {
                return fail("script paths are relative, with letters, digits, '.', '_' and '-'");
            }
        }
        if input.starts_with('-') {
            // Would read as an option of PHP.
            return fail("a script path does not start with '-'");
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ScriptPath {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ScriptPath> for String {
    fn from(value: ScriptPath) -> Self {
        value.0
    }
}

/// Plain arguments, split at blanks: no quoting, no substitution, nothing
/// a shell or systemd would read as more than text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskArgs(Vec<String>);

impl TaskArgs {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let mut args = Vec::new();
        for word in input.split_whitespace() {
            let plain = word.len() <= MAX_ARG_BYTES
                && !word.contains("..")
                && word.bytes().all(|b| {
                    b.is_ascii_alphanumeric()
                        || matches!(
                            b,
                            b'.' | b'_' | b':' | b'/' | b'=' | b'@' | b',' | b'+' | b'-'
                        )
                });
            if !plain {
                return fail(
                    "arguments are up to 100 characters of letters, digits and . _ : / = @ , + -",
                );
            }
            args.push(word.to_owned());
        }
        if args.len() > MAX_ARGS {
            return fail("at most 16 arguments");
        }
        Ok(Self(args))
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// As stored, and as the form shows it.
    pub fn text(&self) -> String {
        self.0.join(" ")
    }
}

/// Commands of `bin/console` that may be scheduled: a fixed list of Symfony's
/// own, and the application's commands under the `app:` namespace.
const CONSOLE_COMMANDS: [&str; 8] = [
    "cache:clear",
    "cache:pool:prune",
    "doctrine:migrations:migrate",
    "messenger:consume",
    "messenger:failed:retry",
    "messenger:stop-workers",
    "messenger:setup-transports",
    "lock:store:clear",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleCommand(String);

impl ConsoleCommand {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if CONSOLE_COMMANDS.contains(&input) {
            return Ok(Self(input.to_owned()));
        }
        let own = input.strip_prefix("app:").is_some_and(|name| {
            !name.is_empty()
                && name.len() <= 60
                && name.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'-' | b'_')
                })
                && !name.starts_with([':', '-', '_'])
        });
        if own {
            Ok(Self(input.to_owned()))
        } else {
            fail("that console command is not allowed; use an app: command")
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a scheduled task runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// `php <script> <args>` in the project folder.
    PhpScript { script: ScriptPath, args: TaskArgs },
    /// `php artisan schedule:run`, for Laravel sites.
    LaravelSchedule,
    /// `php bin/console <command> <args>`, for Symfony sites.
    SymfonyConsole {
        command: ConsoleCommand,
        args: TaskArgs,
    },
    /// A GET or POST request to an address, made by `curl`.
    Http(HttpCall),
}

impl Task {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::PhpScript { .. } => "php_script",
            Self::LaravelSchedule => "laravel_schedule",
            Self::SymfonyConsole { .. } => "symfony_console",
            Self::Http(_) => "http",
        }
    }

    /// The script or command, as stored.
    pub fn target(&self) -> &str {
        match self {
            Self::PhpScript { script, .. } => script.as_str(),
            Self::LaravelSchedule => "",
            Self::SymfonyConsole { command, .. } => command.as_str(),
            Self::Http(call) => call.url(),
        }
    }

    pub fn args_text(&self) -> String {
        match self {
            Self::PhpScript { args, .. } | Self::SymfonyConsole { args, .. } => args.text(),
            Self::LaravelSchedule => String::new(),
            Self::Http(call) => call.stored(),
        }
    }

    /// Reads back what [`Self::kind`], [`Self::target`] and [`Self::args_text`]
    /// stored.
    pub fn from_parts(kind: &str, target: &str, args: &str) -> Result<Self, ValidationError> {
        match kind {
            "php_script" => Ok(Self::PhpScript {
                script: ScriptPath::parse(target)?,
                args: TaskArgs::parse(args)?,
            }),
            "laravel_schedule" => Ok(Self::LaravelSchedule),
            "symfony_console" => Ok(Self::SymfonyConsole {
                command: ConsoleCommand::parse(target)?,
                args: TaskArgs::parse(args)?,
            }),
            "http" => Ok(Self::Http(HttpCall::from_stored(target, args)?)),
            _ => Err(ValidationError::Unsupported("task kind")),
        }
    }

    /// Whether a site of this framework may run the task.
    pub fn fits(&self, framework: Framework) -> bool {
        match self {
            Self::PhpScript { .. } | Self::Http(_) => true,
            Self::LaravelSchedule => framework == Framework::Laravel,
            Self::SymfonyConsole { .. } => framework == Framework::Symfony,
        }
    }

    /// What the task does, as the panel shows it: no header value and no body.
    pub fn describe(&self) -> String {
        match self {
            Self::Http(call) => call.describe(),
            _ => self.argv("php").join(" "),
        }
    }

    /// The program and its arguments, for `ExecStart=`. Every word passed the
    /// validators above, so none holds a blank, quote, `%` or `$`.
    pub fn argv(&self, php: &str) -> Vec<String> {
        let mut words = vec![php.to_owned()];
        match self {
            Self::PhpScript { script, args } => {
                words.push(script.as_str().to_owned());
                words.extend(args.as_slice().iter().cloned());
            }
            // The address and headers are in a file only root reads: unit
            // files are readable by every account. `%d` is the folder systemd
            // puts the service's copy in.
            Self::Http(_) => {
                return ["/usr/bin/curl", "--config", "%d/request"]
                    .map(str::to_owned)
                    .to_vec();
            }
            Self::LaravelSchedule => {
                words.extend(["artisan".to_owned(), "schedule:run".to_owned()]);
            }
            Self::SymfonyConsole { command, args } => {
                words.extend(["bin/console".to_owned(), command.as_str().to_owned()]);
                words.extend(args.as_slice().iter().cloned());
            }
        }
        words
    }
}

/// One stored task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronJob {
    pub id: i64,
    pub site_id: SiteId,
    pub task: Task,
    pub schedule: Schedule,
    pub enabled: bool,
    pub run_requested: bool,
}

impl CronJob {
    /// `acpalius-cron-<site user>-<id>`, without the suffix.
    pub fn unit_stem(&self, user: &SiteUser) -> String {
        unit_stem(user, self.id)
    }
}

pub fn unit_stem(user: &SiteUser, id: i64) -> String {
    format!("acpalius-cron-{}-{id}", user.as_str())
}

/// `2026-12-15 10:05 UTC` for seconds since the epoch.
pub fn format_time(seconds: i64) -> String {
    let rest = seconds.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02} UTC",
        crate::certificate::format_date(seconds),
        rest / 3600,
        rest % 3600 / 60
    )
}

/// How the last run of a task ended, as the daemon reads it from systemd.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Not run since the system started or the task was made.
    Never,
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronRun {
    pub id: i64,
    pub state: RunState,
    /// Unix time the last run ended.
    pub last_run: Option<i64>,
    pub exit_code: Option<i32>,
    /// Unix time of the next run, for a task that is on.
    pub next_run: Option<i64>,
}

#[cfg(test)]
mod tests;
