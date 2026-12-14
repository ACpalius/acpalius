use std::error::Error;
use std::path::PathBuf;

use sqlx::Connection;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};

fn main() -> Result<(), Box<dyn Error>> {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let migrations = manifest.join("../../migrations");
    let db = PathBuf::from(std::env::var("OUT_DIR")?).join("compile-check.db");

    println!("cargo:rerun-if-changed={}", migrations.display());

    if db.exists() {
        std::fs::remove_file(&db)?;
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let options = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true);
        let mut conn = SqliteConnection::connect_with(&options).await?;
        Migrator::new(migrations.as_path())
            .await?
            .run(&mut conn)
            .await?;
        conn.close().await?;
        Ok::<(), Box<dyn Error>>(())
    })?;

    let url = db.display().to_string().replace('\\', "/");
    println!("cargo:rustc-env=DATABASE_URL=sqlite:{url}");
    Ok(())
}
