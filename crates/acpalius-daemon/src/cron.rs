//! Scheduled tasks of the sites: one systemd timer and one oneshot service
//! each, inside the same cage as the site's PHP-FPM service. There is no
//! crontab and no shell; the command line is the typed task's own words.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use acpalius_core::cron::{CronJob, CronRun, RunState, Task, unit_stem};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteUser;
use askama::Template;
use tokio::sync::Mutex;

use crate::atomic::{Committed, StagedFile, remove_if_exists};
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, check};

#[derive(Template)]
#[template(path = "systemd/cron-site.service", escape = "none")]
struct ServiceTemplate<'a> {
    id: i64,
    user: &'a str,
    site_dir: &'a str,
    project_dir: &'a str,
    exec_start: &'a str,
    /// The `curl` settings of a web request; empty for the other kinds.
    request_file: &'a str,
    php_scan_dir: &'a str,
    memory_high_mb: u32,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
    tasks_max: u32,
    slice: &'a str,
}

#[derive(Template)]
#[template(path = "systemd/cron-site.timer", escape = "none")]
struct TimerTemplate<'a> {
    id: i64,
    user: &'a str,
    expression: &'a str,
    on_calendar: &'a str,
    service: &'a str,
}

const MAX_LOG_CHARS: usize = 16 * 1024;

pub fn service_name(user: &SiteUser, id: i64) -> String {
    format!("{}.service", unit_stem(user, id))
}

pub fn timer_name(user: &SiteUser, id: i64) -> String {
    format!("{}.timer", unit_stem(user, id))
}

fn request_path(layout: &Layout, user: &SiteUser, id: i64) -> std::path::PathBuf {
    layout
        .cron_dir
        .join(format!("{}.curl", unit_stem(user, id)))
}

pub fn render_service(layout: &Layout, site: &Site, job: &CronJob) -> Result<String, ApplyError> {
    if !job.task.fits(site.framework) {
        return Err(ApplyError::Unsupported("that task for this kind of site"));
    }
    let php = format!("/usr/bin/php{}", site.php_version.as_str());
    let exec_start = job.task.argv(&php).join(" ");
    let request_file = match job.task {
        Task::Http(_) => request_path(layout, &site.site_user, job.id)
            .display()
            .to_string(),
        _ => String::new(),
    };
    Ok(ServiceTemplate {
        id: job.id,
        user: site.site_user.as_str(),
        site_dir: &layout.site_dir(&site.site_user),
        project_dir: &layout.site_project_dir(&site.site_user, &site.domain),
        exec_start: &exec_start,
        request_file: &request_file,
        // The default folder (the empty first entry) and the server's own ini.
        php_scan_dir: &format!(":/etc/php/{}/acpalius-cron", site.php_version.as_str()),
        memory_high_mb: crate::cage::memory_high(site.limits.memory_limit_mb()),
        memory_limit_mb: site.limits.memory_limit_mb(),
        cpu_quota_pct: site.limits.cpu_quota_pct(),
        tasks_max: site.limits.isolation().tasks_max(),
        slice: &crate::cage::slice_name(site.id),
    }
    .render()?)
}

pub fn render_timer(site: &Site, job: &CronJob) -> Result<String, ApplyError> {
    Ok(TimerTemplate {
        id: job.id,
        user: site.site_user.as_str(),
        expression: job.schedule.as_str(),
        on_calendar: job.schedule.on_calendar(),
        service: &service_name(&site.site_user, job.id),
    }
    .render()?)
}

/// The ids of the tasks `user` has units for, from the unit directory.
fn installed_ids(layout: &Layout, user: &SiteUser) -> Result<BTreeSet<i64>, ApplyError> {
    let prefix = format!("acpalius-cron-{}-", user.as_str());
    let mut ids = BTreeSet::new();
    let entries = match fs::read_dir(&layout.unit_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(ids),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let name = entry?.file_name();
        let Some(rest) = name.to_str().and_then(|name| name.strip_prefix(&prefix)) else {
            continue;
        };
        let number = rest
            .strip_suffix(".timer")
            .or_else(|| rest.strip_suffix(".service"));
        // Digits only: another account whose name starts the same way is not ours.
        if let Some(number) =
            number.filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            && let Ok(id) = number.parse()
        {
            ids.insert(id);
        }
    }
    Ok(ids)
}

async fn systemctl<R: CommandRunner>(runner: &R, args: &[&str]) -> Result<(), ApplyError> {
    check(runner, "systemctl", args)
        .await
        .map_err(|error| match error {
            ApplyError::Rejected { output, .. } => ApplyError::CommandFailed {
                tool: "systemctl".into(),
                output,
            },
            other => other,
        })
}

async fn best_effort<R: CommandRunner>(runner: &R, args: &[&str]) {
    if let Err(error) = systemctl(runner, args).await {
        tracing::debug!(?args, %error, "systemctl failed, continuing");
    }
}

pub struct CronManager<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    lock: Mutex<()>,
}

impl<R: CommandRunner> CronManager<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            layout,
            runner,
            lock: Mutex::new(()),
        }
    }

    /// Whether the installed units are what would be written now, and no
    /// others of this site are left over.
    pub fn is_current(&self, site: &Site, jobs: &[CronJob]) -> Result<bool, ApplyError> {
        let same = |name: String, text: String| {
            fs::read_to_string(self.layout.unit_dir.join(name)).is_ok_and(|found| found == text)
        };
        for job in jobs {
            let user = &site.site_user;
            if !same(
                service_name(user, job.id),
                render_service(&self.layout, site, job)?,
            ) || !same(timer_name(user, job.id), render_timer(site, job)?)
            {
                return Ok(false);
            }
            if let Task::Http(call) = &job.task
                && !fs::read_to_string(request_path(&self.layout, user, job.id))
                    .is_ok_and(|found| found == call.curl_config())
            {
                return Ok(false);
            }
        }
        let wanted: BTreeSet<i64> = jobs.iter().map(|job| job.id).collect();
        Ok(installed_ids(&self.layout, &site.site_user)? == wanted)
    }

    /// Writes the units of `jobs`, removes those of tasks that are gone, and
    /// turns each timer on or off. A unit that systemd rejects, or a reload
    /// that fails, leaves the previous files in place.
    pub async fn sync(&self, site: &Site, jobs: &[CronJob]) -> Result<(), ApplyError> {
        let user = &site.site_user;
        // Everything is rendered before anything is written.
        let mut texts = Vec::new();
        for job in jobs {
            texts.push((
                service_name(user, job.id),
                render_service(&self.layout, site, job)?,
            ));
            texts.push((timer_name(user, job.id), render_timer(site, job)?));
        }
        let _guard = self.lock.lock().await;

        for job in jobs {
            if let Task::Http(call) = &job.task {
                write_request(
                    &request_path(&self.layout, user, job.id),
                    &call.curl_config(),
                )?;
            }
        }

        // `systemd-analyze` insists on the real unit name, so units are staged
        // in a subdirectory, which systemd does not load units from.
        let stage_dir = self.layout.unit_dir.join(".acpalius-stage");
        fs::create_dir_all(&stage_dir)?;
        let mut changed = false;
        let mut staged = Vec::new();
        for (name, text) in &texts {
            let target = self.layout.unit_dir.join(name);
            if fs::read_to_string(&target).is_ok_and(|found| &found == text) {
                continue;
            }
            staged.push(StagedFile::write(target, stage_dir.join(name), text)?);
        }
        for file in &staged {
            if file.path().extension().is_some_and(|ext| ext == "service") {
                let path = file.path().display().to_string();
                check(
                    self.runner.as_ref(),
                    "systemd-analyze",
                    &["verify", "--recursive-errors=no", &path],
                )
                .await?;
            }
        }
        let mut committed: Vec<Committed> = Vec::new();
        for file in staged {
            changed = true;
            match file.commit() {
                Ok(done) => committed.push(done),
                Err(error) => {
                    rollback(committed)?;
                    return Err(error.into());
                }
            }
        }

        // Units of tasks that no longer exist.
        let wanted: BTreeSet<i64> = jobs.iter().map(|job| job.id).collect();
        for id in installed_ids(&self.layout, user)?.difference(&wanted) {
            changed = true;
            self.remove_task(user, *id).await?;
        }

        if changed && let Err(error) = systemctl(self.runner.as_ref(), &["daemon-reload"]).await {
            rollback(committed)?;
            best_effort(self.runner.as_ref(), &["daemon-reload"]).await;
            return Err(ApplyError::Activation(error.to_string()));
        }
        for done in committed {
            done.discard()?;
        }

        for job in jobs {
            let timer = timer_name(user, job.id);
            if job.enabled {
                systemctl(self.runner.as_ref(), &["enable", "--now", &timer]).await?;
            } else {
                best_effort(self.runner.as_ref(), &["disable", "--now", &timer]).await;
            }
        }
        Ok(())
    }

    /// Starts the service of one task now, without waiting for it to end.
    pub async fn start(&self, site: &Site, job: &CronJob) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let service = service_name(&site.site_user, job.id);
        // Allows another start straight after a failed one.
        best_effort(self.runner.as_ref(), &["reset-failed", &service]).await;
        systemctl(self.runner.as_ref(), &["start", "--no-block", &service]).await
    }

    /// Stops and removes every unit of the site. Safe to repeat.
    pub async fn remove_all(&self, user: &SiteUser) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let ids = installed_ids(&self.layout, user)?;
        for id in &ids {
            self.remove_task(user, *id).await?;
        }
        if !ids.is_empty() {
            systemctl(self.runner.as_ref(), &["daemon-reload"]).await?;
        }
        Ok(())
    }

    async fn remove_task(&self, user: &SiteUser, id: i64) -> Result<(), ApplyError> {
        let (timer, service) = (timer_name(user, id), service_name(user, id));
        // `disable` needs the unit file, so it goes before the removal.
        best_effort(self.runner.as_ref(), &["disable", "--now", &timer]).await;
        best_effort(self.runner.as_ref(), &["stop", &service]).await;
        for name in [&timer, &service] {
            let path = self.layout.unit_dir.join(name);
            remove_if_exists(&path)?;
            remove_if_exists(&backup_of(&path))?;
        }
        best_effort(self.runner.as_ref(), &["reset-failed", &service]).await;
        remove_if_exists(&request_path(&self.layout, user, id))?;
        Ok(())
    }

    /// The newest lines of one task's journal. Only lines written by the site's
    /// own account count, so nothing else can put words into them.
    pub async fn log(&self, user: &SiteUser, job: i64) -> Result<String, ApplyError> {
        let failed = |tool: &str, output: String| ApplyError::CommandFailed {
            tool: tool.into(),
            output,
        };
        let id = self.runner.run("id", &["-u", user.as_str()]).await?;
        let uid: u32 = match id.stdout.trim().parse() {
            Ok(uid) if id.success => uid,
            _ => return Err(failed("id", id.stderr)),
        };
        let unit = format!("_SYSTEMD_UNIT={}", service_name(user, job));
        let uid = format!("_UID={uid}");
        let args = [
            unit.as_str(),
            uid.as_str(),
            "-n",
            "200",
            "-o",
            "short-iso",
            "--no-pager",
            "-q",
        ];
        let shown = self.runner.run("journalctl", &args).await?;
        if !shown.success {
            return Err(failed("journalctl", shown.stderr));
        }
        // The answer has to fit in one frame: the end matters most.
        let skip = shown.stdout.chars().count().saturating_sub(MAX_LOG_CHARS);
        Ok(shown.stdout.chars().skip(skip).collect())
    }

    /// How each task last ran, from systemd.
    pub async fn status(&self, user: &SiteUser, jobs: &[CronJob]) -> Vec<CronRun> {
        if jobs.is_empty() {
            return Vec::new();
        }
        let mut units = Vec::new();
        for job in jobs {
            units.push(service_name(user, job.id));
            units.push(timer_name(user, job.id));
        }
        let mut args = vec![
            "show",
            "--timestamp=unix",
            "-p",
            "Id,ActiveState,Result,ExecMainStatus,ExecMainExitTimestamp,NextElapseUSecRealtime",
        ];
        args.extend(units.iter().map(String::as_str));
        let shown = match self.runner.run("systemctl", &args).await {
            Ok(output) if output.success => output.stdout,
            _ => String::new(),
        };
        let units = parse_show(&shown);
        jobs.iter()
            .map(|job| {
                let service = units.get(&service_name(user, job.id));
                let timer = units.get(&timer_name(user, job.id));
                run_of(job, service, timer)
            })
            .collect()
    }
}

/// Readable by root alone from the first byte: it may hold an access token.
fn write_request(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let fresh = path.with_extension("new");
    remove_if_exists(&fresh)?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&fresh)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(fresh, path)
}

fn backup_of(path: &Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".bak");
    name.into()
}

fn rollback(committed: Vec<Committed>) -> Result<(), ApplyError> {
    for file in committed {
        file.rollback()?;
    }
    Ok(())
}

type Properties = std::collections::HashMap<String, String>;

/// `systemctl show` for several units: blocks of `Key=Value` lines.
fn parse_show(text: &str) -> std::collections::HashMap<String, Properties> {
    let mut units = std::collections::HashMap::new();
    for block in text.split("\n\n") {
        let properties: Properties = block
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_owned(), value.trim().to_owned()))
            .collect();
        if let Some(id) = properties.get("Id").cloned() {
            units.insert(id, properties);
        }
    }
    units
}

/// `@1700000000` as `--timestamp=unix` prints it; empty or `n/a` when unset.
fn unix_time(value: Option<&String>) -> Option<i64> {
    value?
        .strip_prefix('@')?
        .parse()
        .ok()
        .filter(|time| *time > 0)
}

/// The next elapse of a timer, in Unix seconds. Depending on the systemd
/// version `systemctl show` prints it as `@1700000000`, or as a bare number of
/// microseconds, so both are read.
fn elapse_time(value: Option<&String>) -> Option<i64> {
    let text = value?.trim();
    if let Some(seconds) = unix_time(value) {
        return Some(seconds);
    }
    let micros: i64 = text.parse().ok()?;
    (micros > 0).then_some(micros / 1_000_000)
}

fn run_of(job: &CronJob, service: Option<&Properties>, timer: Option<&Properties>) -> CronRun {
    fn get<'a>(properties: Option<&'a Properties>, key: &str) -> Option<&'a String> {
        properties.and_then(|properties| properties.get(key))
    }
    let last_run = unix_time(get(service, "ExecMainExitTimestamp"));
    let running = matches!(
        get(service, "ActiveState").map(String::as_str),
        Some("activating" | "active" | "reloading")
    );
    let succeeded = get(service, "Result").is_none_or(|result| result == "success");
    let state = if running {
        RunState::Running
    } else if last_run.is_none() {
        RunState::Never
    } else if succeeded {
        RunState::Succeeded
    } else {
        RunState::Failed
    };
    CronRun {
        id: job.id,
        state,
        last_run,
        exit_code: last_run
            .and(get(service, "ExecMainStatus"))
            .and_then(|code| code.parse().ok()),
        next_run: if job.enabled {
            elapse_time(get(timer, "NextElapseUSecRealtime"))
        } else {
            None
        },
    }
}

#[cfg(test)]
mod tests;
