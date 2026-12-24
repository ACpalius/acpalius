//! Server-wide PHP configuration. The package-owned php.ini is never changed;
//! ACpalius manages one scanned override and Debian-style FPM module links.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use acpalius_core::admin::{PhpConfiguration, PhpExtension, PhpExtensionStatus, PhpServerSettings};
use acpalius_core::db::{DbError, config, panel};
use acpalius_core::models::{PhpVersion, RuntimeMode, Site, SiteStatus};
use acpalius_core::php::PhpIni;
use acpalius_core::validation::ValidationError;
use sqlx::sqlite::SqlitePool;

use crate::atomic::{Committed, StagedFile, remove_and_sync};
use crate::cage;
use crate::layout::Layout;
use crate::system::CommandRunner;

const RESTART_BATCH: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum PhpConfigError {
    #[error("PHP-FPM {0} is not installed")]
    NotInstalled(String),
    #[error("the selected PHP extension is not installed")]
    ExtensionNotInstalled,
    #[error("PHP rejected the configuration: {0}")]
    Rejected(String),
    #[error("stored PHP configuration is invalid")]
    InvalidState,
    #[error("could not restore the previous PHP configuration: {0}")]
    Rollback(String),
    #[error("PHP settings could not be restored: {0}")]
    RestoreFailures(String),
    #[error(transparent)]
    Validation(#[from] ValidationError),
    #[error(transparent)]
    Database(#[from] DbError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn settings_key(version: PhpVersion) -> String {
    format!("php_server_{}", version.as_str().replace('.', "_"))
}

fn fpm_binary(layout: &Layout, version: PhpVersion) -> Result<String, PhpConfigError> {
    let path = format!("/usr/sbin/php-fpm{}", version.as_str());
    if layout.root.join(path.trim_start_matches('/')).is_file() {
        Ok(path)
    } else {
        Err(PhpConfigError::NotInstalled(version.as_str().to_owned()))
    }
}

fn config_dir(layout: &Layout, version: PhpVersion) -> PathBuf {
    layout
        .root
        .join(format!("etc/php/{}/fpm/conf.d", version.as_str()))
}

fn custom_ini_path(layout: &Layout, version: PhpVersion) -> PathBuf {
    config_dir(layout, version).join("99-acpalius-custom.ini")
}

/// A copy of the server ini for the PHP that cron starts, which does not read
/// FPM's folder. The cron unit adds this folder to PHP's scan path; the command
/// line of root and of installers does not see it.
pub fn cron_ini_dir(layout: &Layout, version: PhpVersion) -> PathBuf {
    layout
        .root
        .join(format!("etc/php/{}/acpalius-cron", version.as_str()))
}

fn mirror_for_cron(layout: &Layout, version: PhpVersion, ini: Option<&str>) -> io::Result<()> {
    let dir = cron_ini_dir(layout, version);
    let target = dir.join("99-acpalius-custom.ini");
    match ini {
        Some(text) => {
            fs::create_dir_all(&dir)?;
            StagedFile::write(target.clone(), target.with_extension("ini.tmp"), text)?
                .commit()?
                .discard()
        }
        None => crate::atomic::remove_if_exists(&target),
    }
}

fn extension_filename(extension: &PhpExtension) -> String {
    format!("{}.ini", extension.as_str())
}

fn modules_available(layout: &Layout, version: PhpVersion) -> PathBuf {
    layout
        .root
        .join(format!("etc/php/{}/mods-available", version.as_str()))
}

/// Whether a module of this name is linked into the FPM configuration.
fn extension_enabled(
    layout: &Layout,
    version: PhpVersion,
    extension: &PhpExtension,
) -> Result<bool, PhpConfigError> {
    let dir = config_dir(layout, version);
    let expected = extension_filename(extension);
    let suffix = format!("-{expected}");
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.path().is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == expected || name.ends_with(suffix.as_str()) {
            return Ok(true);
        }
        if let Ok(target) = fs::read_link(entry.path())
            && target
                .file_name()
                .is_some_and(|file| file.to_string_lossy() == expected)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every module the branch has a `.ini` for, with whether FPM loads it.
fn extension_statuses(
    layout: &Layout,
    version: PhpVersion,
) -> Result<Vec<PhpExtensionStatus>, PhpConfigError> {
    let entries = match fs::read_dir(modules_available(layout, version)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut modules = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(stem) = name.strip_suffix(".ini") else {
            continue;
        };
        // A name that is not a plain word is not ours to switch.
        if let Ok(extension) = PhpExtension::parse(stem)
            && entry.path().is_file()
        {
            modules.push(extension);
        }
    }
    modules.sort();
    modules
        .into_iter()
        .map(|extension| {
            let enabled = extension_enabled(layout, version, &extension)?;
            Ok(PhpExtensionStatus { extension, enabled })
        })
        .collect()
}

async fn load_settings(
    pool: &SqlitePool,
    version: PhpVersion,
) -> Result<PhpServerSettings, PhpConfigError> {
    let Some(value) = config::setting(pool, &settings_key(version)).await? else {
        return Ok(PhpServerSettings::default());
    };
    decode_settings(&value)
}

fn decode_settings(value: &str) -> Result<PhpServerSettings, PhpConfigError> {
    let mut settings: PhpServerSettings =
        serde_json::from_str(value).map_err(|_| PhpConfigError::InvalidState)?;
    // An older version recorded only the modules that were on.
    for extension in std::mem::take(&mut settings.enabled_extensions) {
        settings.modules.entry(extension).or_insert(true);
    }
    Ok(settings)
}

async fn store_settings(
    pool: &SqlitePool,
    version: PhpVersion,
    settings: &PhpServerSettings,
) -> Result<(), PhpConfigError> {
    let value = serde_json::to_string(settings)?;
    config::set_setting(pool, &settings_key(version), &value).await?;
    Ok(())
}

fn current_modules(statuses: &[PhpExtensionStatus]) -> BTreeMap<PhpExtension, bool> {
    statuses
        .iter()
        .map(|status| (status.extension.clone(), status.enabled))
        .collect()
}

pub async fn configuration(
    pool: &SqlitePool,
    layout: &Layout,
    version: PhpVersion,
) -> Result<PhpConfiguration, PhpConfigError> {
    fpm_binary(layout, version)?;
    let settings = load_settings(pool, version).await?;
    Ok(PhpConfiguration {
        version,
        custom_ini: settings.custom_ini,
        extensions: extension_statuses(layout, version)?,
    })
}

fn safe_managed_file(path: &Path) -> Result<(), PhpConfigError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.file_type().is_file() => Err(PhpConfigError::Rollback(
            "managed PHP INI path is not a regular file".into(),
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn command_detail(stderr: &str, stdout: &str) -> String {
    stderr
        .lines()
        .chain(stdout.lines())
        .find(|line| !line.trim().is_empty())
        .map(|line| line.chars().take(300).collect())
        .unwrap_or_else(|| "command failed".into())
}

async fn run_checked<R: CommandRunner>(
    runner: &R,
    program: &str,
    args: &[&str],
) -> Result<(), PhpConfigError> {
    let output = runner.run(program, args).await?;
    if output.success {
        Ok(())
    } else {
        Err(PhpConfigError::Rejected(command_detail(
            &output.stderr,
            &output.stdout,
        )))
    }
}

async fn test_ini<R: CommandRunner>(
    runner: &R,
    binary: &str,
    path: &Path,
) -> Result<(), PhpConfigError> {
    let path = path.to_string_lossy();
    run_checked(runner, binary, &["-t", "-c", path.as_ref()]).await
}

fn affected_sites(sites: &[Site], version: PhpVersion) -> Vec<String> {
    sites
        .iter()
        .filter(|site| {
            site.kind.runs_php()
                && site.php_version == version
                && site.runtime_mode == RuntimeMode::Fpm
                && matches!(site.status, SiteStatus::Active | SiteStatus::Suspended)
        })
        .map(|site| cage::unit_name(&site.site_user))
        .collect()
}

async fn restart_sites<R: CommandRunner>(
    runner: &R,
    units: &[String],
) -> Result<(), PhpConfigError> {
    for batch in units.chunks(RESTART_BATCH) {
        let mut args = vec!["try-restart"];
        args.extend(batch.iter().map(String::as_str));
        run_checked(runner, "systemctl", &args).await?;
    }
    Ok(())
}

async fn rollback_file<R: CommandRunner>(
    committed: Committed,
    runner: &R,
    units: &[String],
) -> Result<(), PhpConfigError> {
    committed
        .rollback()
        .map_err(|error| PhpConfigError::Rollback(error.to_string()))?;
    restart_sites(runner, units)
        .await
        .map_err(|error| PhpConfigError::Rollback(error.to_string()))
}

async fn rollback_php<R: CommandRunner>(
    version: PhpVersion,
    changed_extensions: &[(PhpExtension, bool)],
    committed: Option<Committed>,
    runner: &R,
    units: &[String],
) -> Result<(), PhpConfigError> {
    let mut failures = Vec::new();
    for (extension, was_enabled) in changed_extensions.iter().rev() {
        if let Err(error) = apply_extension(runner, version, extension, *was_enabled).await {
            failures.push(error.to_string());
        }
    }
    if let Some(committed) = committed
        && let Err(error) = committed.rollback()
    {
        failures.push(error.to_string());
    }
    if let Err(error) = restart_sites(runner, units).await {
        failures.push(error.to_string());
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(PhpConfigError::Rollback(failures.join("; ")))
    }
}

/// Initializes package defaults once, then rebuilds the managed PHP config
/// from state.db before site jobs are allowed to run.
pub async fn restore<R: CommandRunner>(
    pool: &SqlitePool,
    layout: &Layout,
    runner: &R,
) -> Result<(), PhpConfigError> {
    let mut failures = Vec::new();
    for version in PhpVersion::ALL {
        if fpm_binary(layout, *version).is_err() {
            continue;
        }
        if let Err(error) = restore_version_from_state(pool, layout, runner, *version).await {
            failures.push(format!("PHP {}: {error}", version.as_str()));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(PhpConfigError::RestoreFailures(failures.join("; ")))
    }
}

async fn restore_version_from_state<R: CommandRunner>(
    pool: &SqlitePool,
    layout: &Layout,
    runner: &R,
    version: PhpVersion,
) -> Result<(), PhpConfigError> {
    let settings = match config::setting(pool, &settings_key(version)).await? {
        Some(value) => decode_settings(&value)?,
        None => {
            let settings = PhpServerSettings {
                custom_ini: None,
                modules: current_modules(&extension_statuses(layout, version)?),
                enabled_extensions: Vec::new(),
            };
            store_settings(pool, version, &settings).await?;
            settings
        }
    };
    restore_version(pool, layout, runner, version, settings).await
}

async fn restore_version<R: CommandRunner>(
    pool: &SqlitePool,
    layout: &Layout,
    runner: &R,
    version: PhpVersion,
    settings: PhpServerSettings,
) -> Result<(), PhpConfigError> {
    let binary = fpm_binary(layout, version)?;
    let statuses = extension_statuses(layout, version)?;
    let units = affected_sites(&panel::list_sites(pool).await?, version);
    let target = custom_ini_path(layout, version);
    safe_managed_file(&target)?;
    let current_ini = match fs::read_to_string(&target) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let desired_ini = settings.custom_ini.as_ref().map(PhpIni::text);
    let ini_changed = match desired_ini.as_deref() {
        Some(desired) => current_ini.as_deref() != Some(desired),
        None => current_ini.is_some(),
    };
    let mut committed = if ini_changed {
        let text = desired_ini.as_deref().unwrap_or_default();
        let staged = StagedFile::write(target.clone(), target.with_extension("ini.tmp"), text)?;
        test_ini(runner, &binary, staged.path()).await?;
        Some(staged.commit()?)
    } else {
        None
    };

    let mut changed_extensions = Vec::new();
    for status in &statuses {
        // A module nobody chose for is left as its package set it, and one
        // whose package is gone has nothing to switch.
        let Some(desired) = settings.modules.get(&status.extension).copied() else {
            continue;
        };
        if status.enabled == desired {
            continue;
        }
        changed_extensions.push((status.extension.clone(), status.enabled));
        if let Err(error) = apply_extension(runner, version, &status.extension, desired).await {
            rollback_php(version, &changed_extensions, committed, runner, &units).await?;
            return Err(error);
        }
    }

    if committed.is_some() || !changed_extensions.is_empty() {
        if let Err(error) = run_checked(runner, &binary, &["-t"]).await {
            rollback_php(version, &changed_extensions, committed, runner, &units).await?;
            return Err(error);
        }
        if let Err(error) = restart_sites(runner, &units).await {
            rollback_php(version, &changed_extensions, committed, runner, &units).await?;
            return Err(error);
        }
    }
    if desired_ini.is_none()
        && committed.is_some()
        && let Err(error) = remove_and_sync(&target)
    {
        rollback_php(version, &changed_extensions, committed, runner, &units).await?;
        return Err(error.into());
    }
    if let Some(committed) = committed.take() {
        committed.discard()?;
    }
    mirror_for_cron(layout, version, desired_ini.as_deref())?;
    Ok(())
}

pub async fn set_custom_ini<R: CommandRunner>(
    pool: &SqlitePool,
    layout: &Layout,
    runner: &R,
    version: PhpVersion,
    custom_ini: Option<PhpIni>,
) -> Result<(), PhpConfigError> {
    let binary = fpm_binary(layout, version)?;
    let _ = load_settings(pool, version).await?;
    let statuses = extension_statuses(layout, version)?;
    let units = affected_sites(&panel::list_sites(pool).await?, version);
    let target = custom_ini_path(layout, version);
    safe_managed_file(&target)?;
    let settings = PhpServerSettings {
        custom_ini: custom_ini.clone(),
        modules: current_modules(&statuses),
        enabled_extensions: Vec::new(),
    };

    let staged_path = target.with_extension("ini.tmp");
    let ini_text = custom_ini.as_ref().map_or_else(String::new, PhpIni::text);
    let staged = StagedFile::write(target.clone(), staged_path, &ini_text)?;
    test_ini(runner, &binary, staged.path()).await?;
    let committed = staged.commit()?;
    if let Err(error) = run_checked(runner, &binary, &["-t"]).await {
        rollback_file(committed, runner, &units).await?;
        return Err(error);
    }
    if let Err(error) = restart_sites(runner, &units).await {
        rollback_file(committed, runner, &units).await?;
        return Err(error);
    }
    if custom_ini.is_none()
        && let Err(error) = remove_and_sync(&target)
    {
        rollback_file(committed, runner, &units).await?;
        return Err(error.into());
    }
    if let Err(error) = store_settings(pool, version, &settings).await {
        rollback_file(committed, runner, &units).await?;
        return Err(error);
    }
    committed.discard()?;
    mirror_for_cron(
        layout,
        version,
        custom_ini.as_ref().map(PhpIni::text).as_deref(),
    )?;
    Ok(())
}

async fn apply_extension<R: CommandRunner>(
    runner: &R,
    version: PhpVersion,
    extension: &PhpExtension,
    enabled: bool,
) -> Result<(), PhpConfigError> {
    let program = if enabled {
        "/usr/sbin/phpenmod"
    } else {
        "/usr/sbin/phpdismod"
    };
    run_checked(
        runner,
        program,
        &["-v", version.as_str(), "-s", "fpm", extension.as_str()],
    )
    .await
}

async fn restore_extension<R: CommandRunner>(
    runner: &R,
    version: PhpVersion,
    extension: &PhpExtension,
    enabled: bool,
    units: &[String],
) -> Result<(), PhpConfigError> {
    apply_extension(runner, version, extension, enabled)
        .await
        .map_err(|error| PhpConfigError::Rollback(error.to_string()))?;
    restart_sites(runner, units)
        .await
        .map_err(|error| PhpConfigError::Rollback(error.to_string()))
}

pub async fn set_extension<R: CommandRunner>(
    pool: &SqlitePool,
    layout: &Layout,
    runner: &R,
    version: PhpVersion,
    extension: PhpExtension,
    enabled: bool,
) -> Result<(), PhpConfigError> {
    let binary = fpm_binary(layout, version)?;
    let old_settings = load_settings(pool, version).await?;
    let statuses = extension_statuses(layout, version)?;
    let status = statuses
        .iter()
        .find(|status| status.extension == extension)
        .ok_or(PhpConfigError::ExtensionNotInstalled)?;
    let units = affected_sites(&panel::list_sites(pool).await?, version);
    if status.enabled != enabled {
        if let Err(error) = apply_extension(runner, version, &extension, enabled).await {
            restore_extension(runner, version, &extension, status.enabled, &units).await?;
            return Err(error);
        }
        if let Err(error) = run_checked(runner, &binary, &["-t"]).await {
            restore_extension(runner, version, &extension, status.enabled, &units).await?;
            return Err(error);
        }
        if let Err(error) = restart_sites(runner, &units).await {
            restore_extension(runner, version, &extension, status.enabled, &units).await?;
            return Err(error);
        }
    }

    let next_statuses = match extension_statuses(layout, version) {
        Ok(statuses) => statuses,
        Err(error) if status.enabled != enabled => {
            restore_extension(runner, version, &extension, status.enabled, &units).await?;
            return Err(error);
        }
        Err(error) => return Err(error),
    };
    let mut modules = old_settings.modules;
    modules.extend(current_modules(&next_statuses));
    let settings = PhpServerSettings {
        custom_ini: old_settings.custom_ini,
        modules,
        enabled_extensions: Vec::new(),
    };
    if let Err(error) = store_settings(pool, version, &settings).await {
        if status.enabled != enabled {
            restore_extension(runner, version, &extension, status.enabled, &units).await?;
        }
        return Err(error);
    }
    Ok(())
}

/// Records what the packages of a branch switched on, after they were
/// installed.
pub async fn record_modules(
    pool: &SqlitePool,
    layout: &Layout,
    version: PhpVersion,
) -> Result<(), PhpConfigError> {
    let mut settings = load_settings(pool, version).await?;
    settings
        .modules
        .extend(current_modules(&extension_statuses(layout, version)?));
    store_settings(pool, version, &settings).await
}

/// Drops what was recorded for a branch that is gone.
pub async fn forget(pool: &SqlitePool, version: PhpVersion) -> Result<(), PhpConfigError> {
    config::set_setting(pool, &settings_key(version), "").await?;
    Ok(())
}
