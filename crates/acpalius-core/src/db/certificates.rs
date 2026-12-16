//! The certificate each site is served with. The web process reads what a page
//! shows; the daemon alone reads and writes the sealed key.

use sqlx::sqlite::SqlitePool;

use super::DbError;
use crate::validation::SiteId;

/// What a page may show of an installed certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub source: String,
    pub issuer: String,
    pub fingerprint: String,
    pub not_before: i64,
    pub not_after: i64,
    pub force_https: bool,
    pub installed_at: String,
}

/// What the daemon stores after it has checked a certificate.
pub struct NewCertificate<'a> {
    pub source: &'a str,
    pub chain_pem: &'a str,
    pub sealed_key: &'a str,
    pub issuer: &'a str,
    pub fingerprint: &'a str,
    pub not_before: i64,
    pub not_after: i64,
}

/// The files a vhost is served from, as stored.
pub struct Material {
    pub chain_pem: String,
    pub sealed_key: String,
}

pub async fn installed(pool: &SqlitePool, site: SiteId) -> Result<Option<Installed>, DbError> {
    let id = site.get();
    Ok(sqlx::query_as!(
        Installed,
        r#"SELECT source, issuer, fingerprint, not_before, not_after,
                  force_https AS "force_https!: bool", installed_at
           FROM site_certificates WHERE site_id = ?"#,
        id
    )
    .fetch_optional(pool)
    .await?)
}

/// For the daemon, to write the files again.
pub async fn material(pool: &SqlitePool, site: SiteId) -> Result<Option<Material>, DbError> {
    let id = site.get();
    Ok(sqlx::query_as!(
        Material,
        "SELECT chain_pem, key_enc AS sealed_key FROM site_certificates WHERE site_id = ?",
        id
    )
    .fetch_optional(pool)
    .await?)
}

/// Replaces the certificate; whether HTTPS is forced stays as it was.
pub async fn save(
    pool: &SqlitePool,
    site: SiteId,
    new: &NewCertificate<'_>,
) -> Result<(), DbError> {
    let id = site.get();
    sqlx::query!(
        "INSERT INTO site_certificates
             (site_id, source, chain_pem, key_enc, issuer, fingerprint, not_before, not_after)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (site_id) DO UPDATE SET
             source = excluded.source,
             chain_pem = excluded.chain_pem,
             key_enc = excluded.key_enc,
             issuer = excluded.issuer,
             fingerprint = excluded.fingerprint,
             not_before = excluded.not_before,
             not_after = excluded.not_after,
             installed_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
        id,
        new.source,
        new.chain_pem,
        new.sealed_key,
        new.issuer,
        new.fingerprint,
        new.not_before,
        new.not_after
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove(pool: &SqlitePool, site: SiteId) -> Result<(), DbError> {
    let id = site.get();
    sqlx::query!("DELETE FROM site_certificates WHERE site_id = ?", id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Whether a certificate was there to change.
pub async fn set_force_https(
    pool: &SqlitePool,
    site: SiteId,
    forced: bool,
) -> Result<bool, DbError> {
    let id = site.get();
    let result = sqlx::query!(
        "UPDATE site_certificates SET force_https = ? WHERE site_id = ?",
        forced,
        id
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{connect, insert_site};
    use crate::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind};
    use crate::validation::{DomainName, SiteUser};

    async fn open() -> (tempfile::TempDir, SqlitePool, SiteId) {
        let dir = tempfile::tempdir().unwrap();
        let pool = connect(&dir.path().join("state.db")).await.unwrap();
        let id = insert_site(
            &pool,
            &NewSite {
                domain: DomainName::parse("example.com").unwrap(),
                site_user: SiteUser::parse("site_1").unwrap(),
                framework: Framework::Generic,
                kind: SiteKind::Php,
                php_version: PhpVersion::Php83,
                runtime_mode: RuntimeMode::Fpm,
                limits: CageLimits::new(256, 50).unwrap(),
                redis_enabled: false,
                varnish_enabled: false,
            },
        )
        .await
        .unwrap();
        (dir, pool, id)
    }

    fn new(chain: &str) -> NewCertificate<'_> {
        NewCertificate {
            source: "manual",
            chain_pem: chain,
            sealed_key: "sealed",
            issuer: "CN = Test",
            fingerprint: "AA",
            not_before: 10,
            not_after: 20,
        }
    }

    #[tokio::test]
    async fn a_certificate_is_stored_replaced_and_removed() {
        let (_dir, pool, id) = open().await;
        assert_eq!(installed(&pool, id).await.unwrap(), None);
        assert!(!set_force_https(&pool, id, true).await.unwrap());
        save(&pool, id, &new("one")).await.unwrap();
        assert!(set_force_https(&pool, id, true).await.unwrap());
        // A new certificate keeps the choice about HTTPS.
        save(&pool, id, &new("two")).await.unwrap();
        let found = installed(&pool, id).await.unwrap().unwrap();
        assert!(found.force_https);
        assert_eq!((found.not_before, found.not_after), (10, 20));
        assert_eq!(material(&pool, id).await.unwrap().unwrap().chain_pem, "two");
        remove(&pool, id).await.unwrap();
        assert!(material(&pool, id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_site_takes_its_certificate_with_it() {
        let (_dir, pool, id) = open().await;
        save(&pool, id, &new("one")).await.unwrap();
        let key = id.get();
        sqlx::query!("DELETE FROM sites WHERE id = ?", key)
            .execute(&pool)
            .await
            .unwrap();
        assert!(material(&pool, id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn the_config_of_a_site_knows_about_its_certificate() {
        let (_dir, pool, id) = open().await;
        assert!(
            crate::db::config::site_config(&pool, id)
                .await
                .unwrap()
                .tls
                .is_none()
        );
        save(&pool, id, &new("one")).await.unwrap();
        set_force_https(&pool, id, true).await.unwrap();
        let tls = crate::db::config::site_config(&pool, id).await.unwrap().tls;
        assert_eq!(tls.map(|tls| tls.force_https), Some(true));
    }
}
