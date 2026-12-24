//! What the server health page can put right: a swap file and the user quotas
//! that make the disk limits of the sites real. Every step is a command with
//! fixed arguments, and a failed step undoes the ones before it.

use std::path::Path;
use std::time::Duration;

use acpalius_core::db::config;
use acpalius_core::hostfix::HostFix;
use acpalius_core::ipc::{DaemonResponse, ErrorCode};

use super::Dispatcher;
use super::admin::Outcome;
use crate::atomic::StagedFile;
use crate::system::CommandRunner;

const SWAPFILE: &str = "swapfile";
const STEP: Duration = Duration::from_secs(120);
const INSTALL: Duration = Duration::from_secs(600);
/// Set by the watchdog when it told about the quotas; the health page reads it.
const QUOTA_TOLD: &str = "disk_quota_told";

fn fail(error: &dyn std::fmt::Display) -> (ErrorCode, String) {
    tracing::error!(%error, "host fix failed");
    (ErrorCode::Internal, "internal daemon error".to_owned())
}

fn refused(message: &str) -> (ErrorCode, String) {
    tracing::warn!(message, "host fix refused");
    (ErrorCode::Conflict, message.to_owned())
}

/// The disk of the sites cannot be found or edited: its own answer, so the
/// page can say what to look at.
fn no_such_disk(message: &str) -> (ErrorCode, String) {
    tracing::warn!(message, "host fix refused");
    (ErrorCode::NotFound, message.to_owned())
}

/// `opts` with `usrquota` among them.
fn with_usrquota(options: &str) -> String {
    format!("{options},usrquota")
}

/// The fstab text with `usrquota` added to the line of `point`, or why not.
fn fstab_with_quota(fstab: &str, point: &str) -> Result<String, (ErrorCode, String)> {
    let mut found = false;
    let mut lines = Vec::new();
    for line in fstab.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let is_comment = line.trim_start().starts_with('#');
        if !is_comment && fields.len() >= 4 && fields[1] == point {
            if fields[2] != "ext4" {
                return Err((
                    ErrorCode::Unsupported,
                    format!(
                        "{} needs the quota option when it is mounted, at boot",
                        fields[2]
                    ),
                ));
            }
            found = true;
            let has = fields[3]
                .split(',')
                .any(|o| matches!(o, "usrquota" | "uquota") || o.starts_with("usrjquota="));
            if has {
                lines.push(line.to_owned());
            } else {
                let mut changed = fields.clone();
                let options = with_usrquota(fields[3]);
                changed[3] = &options;
                lines.push(changed.join("\t"));
            }
        } else {
            lines.push(line.to_owned());
        }
    }
    if !found {
        return Err(no_such_disk("the disk of the sites is not in /etc/fstab"));
    }
    Ok(lines.join("\n") + "\n")
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn host_fix(&self, fix: HostFix) -> Outcome {
        let _gate = self.gate.lock().await;
        // apt holds its lock while the panel or a package is updated.
        for unit in ["acpalius-update", "acpalius-packages"] {
            if self.unit_active(unit).await? {
                return Err(refused("an update is running"));
            }
        }
        match fix {
            HostFix::Swap { mb } => self.make_swap(mb).await,
            HostFix::DiskQuota => self.turn_on_quotas().await,
        }
    }

    async fn step(&self, program: &str, args: &[&str], within: Duration) -> Result<(), String> {
        let env = [("DEBIAN_FRONTEND", "noninteractive"), ("LC_ALL", "C")];
        match self.runner.run_with(program, args, &env, within).await {
            Ok(done) if done.success => Ok(()),
            Ok(done) => Err(format!("{program}: {}", done.stderr.trim())),
            Err(error) => Err(format!("{program}: {error}")),
        }
    }

    async fn make_swap(&self, mb: u32) -> Outcome {
        HostFix::swap(mb).map_err(|_| (ErrorCode::BadRequest, "swap size".to_owned()))?;
        let root = &self.layout.root;
        let swaps = std::fs::read_to_string(root.join("proc/swaps")).unwrap_or_default();
        if swaps.lines().skip(1).any(|line| !line.trim().is_empty()) {
            return Err(refused("the server has swap already"));
        }
        let file = root.join(SWAPFILE);
        if std::fs::symlink_metadata(&file).is_ok() {
            return Err(refused("/swapfile exists already"));
        }
        let path = file.display().to_string();
        // Never more than half of what is free: the sites need the rest.
        let free = self
            .runner
            .run("df", &["--output=avail", "-B1M", &path_parent(&file)])
            .await;
        let free_mb = free
            .ok()
            .filter(|done| done.success)
            .and_then(|done| done.stdout.lines().last()?.trim().parse::<u64>().ok());
        match free_mb {
            Some(free_mb) if free_mb >= u64::from(mb) * 2 => {}
            Some(_) => return Err(refused("there is not enough free disk for that size")),
            None => return Err(fail(&"cannot read the free disk")),
        }
        let size = format!("{mb}M");
        let undo = |this: &Self, file: &Path, on: bool| {
            let runner = this.runner.clone();
            let path = file.display().to_string();
            let file = file.to_path_buf();
            async move {
                if on {
                    let _ = runner.run("swapoff", &[&path]).await;
                }
                let _ = std::fs::remove_file(&file);
            }
        };
        // Made private first, then filled: it is never readable by anyone.
        if let Err(error) = self
            .step("install", &["-m", "600", "/dev/null", &path], STEP)
            .await
        {
            undo(self, &file, false).await;
            return Err(fail(&error));
        }
        if let Err(error) = self.step("fallocate", &["-l", &size, &path], STEP).await {
            undo(self, &file, false).await;
            return Err(fail(&error));
        }
        if let Err(error) = self.step("mkswap", &[&path], STEP).await {
            undo(self, &file, false).await;
            return Err(fail(&error));
        }
        if let Err(error) = self.step("swapon", &[&path], STEP).await {
            undo(self, &file, false).await;
            return Err(fail(&error));
        }
        let fstab = root.join("etc/fstab");
        let text = std::fs::read_to_string(&fstab).unwrap_or_default();
        let line = format!("{path}\tnone\tswap\tsw\t0\t0\n");
        let next = if text.is_empty() || text.ends_with('\n') {
            format!("{text}{line}")
        } else {
            format!("{text}\n{line}")
        };
        let staged = root.join("etc/fstab.acpalius-new");
        let written = StagedFile::write(fstab, staged, &next).and_then(StagedFile::commit);
        if let Err(error) = written {
            undo(self, &file, true).await;
            return Err(fail(&error));
        }
        tracing::info!(mb, "swap file made");
        Ok(DaemonResponse::Done)
    }

    async fn turn_on_quotas(&self) -> Outcome {
        let root = &self.layout.root;
        let mounts = std::fs::read_to_string(root.join("proc/mounts")).unwrap_or_default();
        let sites = Path::new(&self.layout.sites_root);
        let point = mounts
            .lines()
            .filter_map(|line| line.split_whitespace().nth(1))
            .filter(|point| sites.starts_with(point))
            .max_by_key(|point| point.len())
            .map(str::to_owned)
            .ok_or_else(|| no_such_disk("cannot tell which disk holds the sites"))?;
        let mounted_with_quota = crate::cage::quotas_active(&self.layout);
        // The disk can carry the option while the kernel has the quotas off:
        // that is what an earlier, half-finished attempt leaves behind.
        if mounted_with_quota && self.quotas_are_on(&point).await {
            if let Err(error) = config::set_setting(&self.pool, QUOTA_TOLD, "").await {
                tracing::warn!(%error, "cannot clear the quota notice");
            }
            self.apply_all_quotas().await;
            return Ok(DaemonResponse::Done);
        }
        if let Err(error) = self
            .step(
                "apt-get",
                &["install", "-y", "--no-install-recommends", "quota"],
                INSTALL,
            )
            .await
        {
            return Err(fail(&error));
        }
        let mut committed = None;
        if !mounted_with_quota {
            let fstab_path = root.join("etc/fstab");
            let old = std::fs::read_to_string(&fstab_path).map_err(|e| fail(&e))?;
            let new = fstab_with_quota(&old, &point)?;
            let staged = root.join("etc/fstab.acpalius-new");
            let written = StagedFile::write(fstab_path, staged, &new)
                .and_then(StagedFile::commit)
                .map_err(|e| fail(&e))?;
            if let Err(error) = self
                .step("mount", &["-o", "remount,usrquota", &point], STEP)
                .await
            {
                // Nothing was mounted differently: the old fstab back.
                if let Err(rollback) = written.rollback() {
                    tracing::error!(%rollback, "cannot restore /etc/fstab");
                }
                return Err(fail(&error));
            }
            committed = Some(written);
        }
        // From here the disk carries the option, and the option cannot be taken
        // back by a remount, so the fstab keeps it whatever happens next.
        let result = async {
            self.ensure_quota_format().await?;
            // `-m`: the disk stays writable while it is counted.
            self.step("quotacheck", &["-cum", &point], INSTALL).await?;
            self.step("quotaon", &[&point], STEP).await
        }
        .await;
        if let Some(committed) = committed {
            let _ = committed.discard();
        }
        match result {
            Ok(()) => {
                if let Err(error) = config::set_setting(&self.pool, QUOTA_TOLD, "").await {
                    tracing::warn!(%error, "cannot clear the quota notice");
                }
                tracing::info!(%point, "user quotas turned on");
                self.apply_all_quotas().await;
                Ok(DaemonResponse::Done)
            }
            Err(error) => Err(fail(&error)),
        }
    }

    /// The sites made while quotas were off have none yet.
    async fn apply_all_quotas(&self) {
        let Ok(sites) = acpalius_core::db::panel::list_sites(&self.pool).await else {
            tracing::warn!("disk limits are not applied yet: the sites could not be read");
            return;
        };
        for site in sites {
            // A site still being set up gets its limit from that.
            if !matches!(
                site.status,
                acpalius_core::models::SiteStatus::Active
                    | acpalius_core::models::SiteStatus::Suspended
            ) {
                continue;
            }
            if let Err(error) = self.cages.apply_quota(&site).await {
                tracing::warn!(site_id = %site.id, %error, "disk limit not applied");
            }
        }
    }

    /// Whether the kernel has the user quotas of `point` switched on.
    async fn quotas_are_on(&self, point: &str) -> bool {
        match self.runner.run("quotaon", &["-p", "-u", point]).await {
            Ok(done) => {
                let text = format!("{}{}", done.stdout, done.stderr);
                text.lines()
                    .any(|line| line.contains("quota on") && line.contains("is on"))
            }
            Err(_) => false,
        }
    }

    /// The kernel must know the format of the quota files. Some kernels, the
    /// ones of virtual servers above all, keep it in a package of extra modules.
    async fn ensure_quota_format(&self) -> Result<(), String> {
        if self.step("modprobe", &["quota_v2"], STEP).await.is_err() {
            let release = self
                .runner
                .run("uname", &["-r"])
                .await
                .map_err(|error| format!("uname: {error}"))?
                .stdout
                .trim()
                .to_owned();
            let sane = !release.is_empty()
                && release.len() <= 64
                && release
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
            if !sane {
                return Err("the kernel release is not text a package name can hold".to_owned());
            }
            let package = format!("linux-modules-extra-{release}");
            self.step(
                "apt-get",
                &["install", "-y", "--no-install-recommends", &package],
                INSTALL,
            )
            .await?;
            self.step("modprobe", &["quota_v2"], STEP).await?;
        }
        // Loaded again after every restart.
        let dir = self.layout.root.join("etc/modules-load.d");
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        StagedFile::write(
            dir.join("acpalius-quota.conf"),
            dir.join("acpalius-quota.conf.new"),
            "quota_v2\n",
        )
        .and_then(StagedFile::commit)
        .and_then(crate::atomic::Committed::discard)
        .map_err(|error| error.to_string())
    }
}

fn path_parent(file: &Path) -> String {
    file.parent()
        .map_or_else(|| "/".to_owned(), |parent| parent.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usrquota_goes_on_the_line_of_the_disk_and_nowhere_else() {
        let fstab = "# /home was here\nUUID=1 / ext4 defaults 0 1\nUUID=2 /home ext4 defaults,noatime 0 2\n";
        let next = fstab_with_quota(fstab, "/home").unwrap();
        assert!(next.contains("UUID=2\t/home\text4\tdefaults,noatime,usrquota\t0\t2"));
        assert!(next.contains("UUID=1 / ext4 defaults 0 1"));
        assert!(next.starts_with("# /home was here\n"));
    }

    #[test]
    fn a_disk_that_has_it_is_left_as_it_is() {
        let fstab = "UUID=1 / ext4 defaults,usrquota 0 1\n";
        assert_eq!(fstab_with_quota(fstab, "/").unwrap(), fstab);
    }

    #[test]
    fn a_disk_that_is_not_listed_or_not_ext4_is_refused() {
        assert!(fstab_with_quota("UUID=1 / ext4 defaults 0 1\n", "/home").is_err());
        assert!(fstab_with_quota("UUID=1 / xfs defaults 0 1\n", "/").is_err());
        // A comment is not a line of the table.
        assert!(fstab_with_quota("# UUID=1 /home ext4 defaults 0 1\n", "/home").is_err());
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::super::tests::dispatcher_for_tests;
    use super::*;
    use crate::ipc_server::Handler;
    use crate::testutil::MockRunner;
    use acpalius_core::ipc::DaemonRequest;
    use acpalius_core::models::RuntimeMode;

    fn put(root: &Path, name: &str, text: &str) {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    async fn swap(
        runner: MockRunner,
        setup: impl FnOnce(&Path),
    ) -> (
        DaemonResponse,
        Vec<String>,
        std::path::PathBuf,
        tempfile::TempDir,
    ) {
        let (dir, dispatcher, _) = dispatcher_for_tests(runner, RuntimeMode::Fpm).await;
        let root = dispatcher.layout.root.clone();
        setup(&root);
        let reply = dispatcher
            .handle(DaemonRequest::Fix {
                fix: HostFix::swap(2048).unwrap(),
            })
            .await;
        let calls = dispatcher.runner.calls();
        (reply, calls, root, dir)
    }

    #[tokio::test]
    async fn swap_is_made_in_order_and_kept_in_fstab() {
        let runner = MockRunner::answering(&[("df ", "Avail\n100000\n")]);
        let (reply, calls, _, _dir) = swap(runner, |root| {
            put(root, "proc/swaps", "Filename Type Size Used Priority\n");
            put(root, "etc/fstab", "UUID=1 / ext4 defaults 0 1\n");
        })
        .await;
        assert_eq!(reply, DaemonResponse::Done, "{calls:?}");
        let order: Vec<&str> = ["install", "fallocate", "mkswap", "swapon"]
            .into_iter()
            .map(|name| calls.iter().find(|c| c.starts_with(name)).unwrap().as_str())
            .collect();
        assert!(order[1].contains("-l 2048M"), "{order:?}");
        let positions: Vec<usize> = ["install", "fallocate", "mkswap", "swapon"]
            .iter()
            .map(|name| calls.iter().position(|c| c.starts_with(name)).unwrap())
            .collect();
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{calls:?}"
        );
    }

    #[tokio::test]
    async fn swap_is_refused_when_there_is_some_or_no_room() {
        let (reply, calls, _, _dir) = swap(MockRunner::default(), |root| {
            put(
                root,
                "proc/swaps",
                "Filename Type Size Used Priority\n/dev/sda2 partition 1000 0 -2\n",
            );
        })
        .await;
        assert!(matches!(
            reply,
            DaemonResponse::Error {
                code: ErrorCode::Conflict,
                ..
            }
        ));
        assert!(!calls.iter().any(|c| c.starts_with("fallocate")));

        let runner = MockRunner::answering(&[("df ", "Avail\n3000\n")]);
        let (reply, calls, _, _dir) = swap(runner, |root| {
            put(root, "proc/swaps", "Filename Type Size Used Priority\n");
        })
        .await;
        assert!(matches!(
            reply,
            DaemonResponse::Error {
                code: ErrorCode::Conflict,
                ..
            }
        ));
        assert!(!calls.iter().any(|c| c.starts_with("fallocate")));

        let (reply, _, _, _dir) = swap(MockRunner::default(), |root| {
            put(root, "proc/swaps", "Filename Type Size Used Priority\n");
            put(root, "swapfile", "something");
        })
        .await;
        assert!(matches!(
            reply,
            DaemonResponse::Error {
                code: ErrorCode::Conflict,
                ..
            }
        ));
    }

    async fn quotas(
        runner: MockRunner,
        mounts: &str,
    ) -> (
        DaemonResponse,
        Vec<String>,
        std::path::PathBuf,
        tempfile::TempDir,
    ) {
        let (dir, dispatcher, _) = dispatcher_for_tests(runner, RuntimeMode::Fpm).await;
        let root = dispatcher.layout.root.clone();
        // The disk of the sites is the one that holds the test folder.
        let point = Path::new(&dispatcher.layout.sites_root)
            .parent()
            .unwrap()
            .display()
            .to_string();
        put(
            &root,
            "proc/mounts",
            &mounts.replace(" / ", &format!(" {point} ")),
        );
        put(
            &root,
            "etc/fstab",
            &format!("UUID=1 {point} ext4 defaults 0 1\n"),
        );
        let reply = dispatcher
            .handle(DaemonRequest::Fix {
                fix: HostFix::DiskQuota,
            })
            .await;
        let calls = dispatcher.runner.calls();
        (reply, calls, root, dir)
    }

    #[tokio::test]
    async fn quotas_that_are_on_already_are_left_alone() {
        let runner =
            MockRunner::answering(&[("quotaon -p", "user quota on / (/dev/sda1) is on\n")]);
        let (reply, calls, _, _dir) = quotas(runner, "/dev/sda1 / ext4 rw,usrquota 0 0\n").await;
        assert_eq!(reply, DaemonResponse::Done, "{calls:?}");
        assert!(
            !calls
                .iter()
                .any(|c| c.starts_with("apt-get") || c.starts_with("mount"))
        );
    }

    #[tokio::test]
    async fn a_disk_with_the_option_but_quotas_off_gets_the_rest_done() {
        let runner =
            MockRunner::answering(&[("quotaon -p", "user quota on / (/dev/sda1) is off\n")]);
        let (reply, calls, root, _dir) = quotas(runner, "/dev/sda1 / ext4 rw,usrquota 0 0\n").await;
        assert_eq!(reply, DaemonResponse::Done, "{calls:?}");
        let at = |name: &str| {
            calls
                .iter()
                .position(|c| c.starts_with(name))
                .unwrap_or_else(|| panic!("no {name} in {calls:?}"))
        };
        assert!(at("modprobe") < at("quotacheck"), "{calls:?}");
        let on = calls
            .iter()
            .position(|c| c.starts_with("quotaon ") && !c.starts_with("quotaon -p"))
            .unwrap();
        assert!(at("quotacheck") < on, "{calls:?}");
        // It was mounted with the option: no remount, no fstab edit.
        assert!(!calls.iter().any(|c| c.starts_with("mount")));
        let loaded = std::fs::read_to_string(root.join("etc/modules-load.d/acpalius-quota.conf"));
        assert!(loaded.unwrap().contains("quota_v2"));
    }

    #[tokio::test]
    async fn a_failed_remount_puts_the_fstab_back() {
        let runner = MockRunner::failing("remount");
        let (reply, _, root, _dir) = quotas(runner, "/dev/sda1 / ext4 rw 0 0\n").await;
        assert!(matches!(reply, DaemonResponse::Error { .. }));
        let fstab = std::fs::read_to_string(root.join("etc/fstab")).unwrap();
        assert!(!fstab.contains("usrquota"), "{fstab}");
    }

    #[tokio::test]
    async fn a_swap_that_cannot_be_switched_on_leaves_nothing_behind() {
        let runner = MockRunner::answering(&[("df ", "Avail\n100000\n")]).and_failing_on("swapon");
        let (reply, calls, root, _dir) = swap(runner, |root| {
            put(root, "proc/swaps", "Filename Type Size Used Priority\n");
            put(root, "etc/fstab", "UUID=1 / ext4 defaults 0 1\n");
        })
        .await;
        assert!(matches!(reply, DaemonResponse::Error { .. }), "{calls:?}");
        assert!(calls.iter().any(|c| c.starts_with("swapon")), "{calls:?}");
        assert!(!root.join("swapfile").exists());
        let fstab = std::fs::read_to_string(root.join("etc/fstab")).unwrap();
        assert!(!fstab.contains("swapfile"));
    }
}
