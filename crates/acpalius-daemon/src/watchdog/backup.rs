//! A copy of `state.db` in a directory only root can reach, and putting it
//! back when the database is damaged.
//!
//! The copy is deliberately not next to the database: the panel's group may
//! write there, and `VACUUM INTO` run by root would follow a link planted in
//! its way.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sqlx::Connection;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};

pub const FILE: &str = "state.db.backup";

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error("state.db is damaged and there is no sound backup to replace it")]
    NothingToRestore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    /// The database is fine, or there is none yet.
    NotNeeded,
    /// The damaged file is kept at `aside`.
    Restored { aside: Option<PathBuf> },
}

/// `Ok(false)` only for a database SQLite itself calls damaged; a busy or
/// unreachable one is an error, never a reason to overwrite it.
pub async fn sound(path: &Path) -> Result<bool, BackupError> {
    let options = SqliteConnectOptions::new().filename(path);
    let checked = async {
        let mut connection = SqliteConnection::connect_with(&options).await?;
        let verdict: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&mut connection)
            .await?;
        connection.close().await?;
        Ok::<_, sqlx::Error>(verdict)
    };
    match checked.await {
        Ok(verdict) => Ok(verdict == "ok"),
        // SQLITE_CORRUPT and SQLITE_NOTADB.
        Err(error)
            if error
                .as_database_error()
                .and_then(|db| db.code())
                .is_some_and(|code| code == "11" || code == "26") =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

fn private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Replaces the backup with a fresh copy, atomically.
pub async fn take(pool: &sqlx::sqlite::SqlitePool, dir: &Path) -> Result<(), BackupError> {
    private_dir(dir)?;
    let staged = dir.join(format!("{FILE}.tmp"));
    remove_if_there(&staged)?;
    sqlx::query("VACUUM INTO ?")
        .bind(staged.display().to_string())
        .execute(pool)
        .await?;
    fs::File::open(&staged)?.sync_all()?;
    fs::rename(&staged, dir.join(FILE))?;
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Run before anything opens `database`. `now` names the file kept aside.
pub async fn recover(database: &Path, dir: &Path, now: u64) -> Result<Recovery, BackupError> {
    let backup = dir.join(FILE);
    let there = database.try_exists()?;
    // SQLite calls an empty file sound; it is what a half-done write leaves.
    let empty = there && database.metadata()?.len() == 0;
    if there && !empty && sound(database).await? {
        return Ok(Recovery::NotNeeded);
    }
    let usable = backup.try_exists()? && backup.metadata()?.len() > 0 && sound(&backup).await?;
    if (!there || empty) && !usable {
        return Ok(Recovery::NotNeeded);
    }
    if !usable {
        return Err(BackupError::NothingToRestore);
    }
    let aside = if there {
        let aside = with_suffix(database, &format!(".corrupt-{now}"));
        fs::rename(database, &aside)?;
        Some(aside)
    } else {
        None
    };
    // They belong to the file that is gone.
    remove_if_there(&with_suffix(database, "-wal"))?;
    remove_if_there(&with_suffix(database, "-shm"))?;
    // Copied beside and renamed: a stop halfway leaves no half database.
    let staged = with_suffix(database, ".restoring");
    remove_if_there(&staged)?;
    // Never through a link somebody put there in the meantime.
    let mut target = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)?;
    io::copy(&mut fs::File::open(&backup)?, &mut target)?;
    target.sync_all()?;
    fs::rename(&staged, database)?;
    Ok(Recovery::Restored { aside })
}

#[cfg(test)]
mod tests {
    use super::*;
    use acpalius_core::db;

    #[tokio::test]
    #[cfg_attr(
        not(unix),
        ignore = "Windows does not rename a file SQLite still holds open"
    )]
    async fn a_damaged_database_is_replaced_by_its_backup() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("state.db");
        let copies = dir.path().join("backup");
        assert_eq!(
            recover(&database, &copies, 1).await.unwrap(),
            Recovery::NotNeeded
        );
        let pool = db::connect(&database).await.unwrap();
        db::config::set_setting(&pool, "server_ip", "192.0.2.7")
            .await
            .unwrap();
        take(&pool, &copies).await.unwrap();
        // Again, over the copy that is there.
        take(&pool, &copies).await.unwrap();
        pool.close().await;
        assert_eq!(
            recover(&database, &copies, 1).await.unwrap(),
            Recovery::NotNeeded
        );

        fs::write(&database, "this is not a database at all, not even close").unwrap();
        let outcome = recover(&database, &copies, 7).await.unwrap();
        let aside = with_suffix(&database, ".corrupt-7");
        assert_eq!(
            outcome,
            Recovery::Restored {
                aside: Some(aside.clone())
            }
        );
        assert!(aside.exists());
        let pool = db::connect(&database).await.unwrap();
        let ip = db::config::setting(&pool, "server_ip").await.unwrap();
        assert_eq!(ip.as_deref(), Some("192.0.2.7"));
    }

    #[tokio::test]
    async fn without_a_backup_the_damaged_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("state.db");
        fs::write(&database, "this is not a database at all, not even close").unwrap();
        let outcome = recover(&database, &dir.path().join("backup"), 1).await;
        assert!(matches!(outcome, Err(BackupError::NothingToRestore)));
        assert!(database.exists());
    }
}
