//! ACME accounts and how each site's certificate is renewed. Only the daemon
//! writes here; the sealed account key never reaches a page.

use sqlx::sqlite::SqlitePool;

use super::DbError;
use crate::acme::{AcmeMethod, AcmePlan};
use crate::validation::SiteId;

pub struct Account {
    pub email: String,
    pub key_enc: String,
    pub kid: String,
}

pub async fn account(
    pool: &SqlitePool,
    user_id: i64,
    server: &str,
) -> Result<Option<Account>, DbError> {
    Ok(sqlx::query_as!(
        Account,
        "SELECT email, key_enc, kid FROM acme_accounts WHERE user_id = ? AND server = ?",
        user_id,
        server
    )
    .fetch_optional(pool)
    .await?)
}

pub async fn save_account(
    pool: &SqlitePool,
    user_id: i64,
    server: &str,
    account: &Account,
) -> Result<(), DbError> {
    sqlx::query!(
        "INSERT INTO acme_accounts (user_id, server, email, key_enc, kid) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (user_id, server) DO UPDATE SET
             email = excluded.email, key_enc = excluded.key_enc, kid = excluded.kid",
        user_id,
        server,
        account.email,
        account.key_enc,
        account.kid
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// What a site is renewed with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renewal {
    pub user_id: i64,
    pub plan: AcmePlan,
    pub last_attempt: i64,
    pub last_error: String,
}

struct Row {
    user_id: i64,
    method: String,
    include_www: bool,
    wildcard: bool,
    last_attempt: i64,
    last_error: String,
}

fn renewal(row: Row) -> Option<Renewal> {
    Some(Renewal {
        user_id: row.user_id,
        plan: AcmePlan::new(
            AcmeMethod::parse(&row.method)?,
            row.include_www,
            row.wildcard,
        )?,
        last_attempt: row.last_attempt,
        last_error: row.last_error,
    })
}

pub async fn renewal_of(pool: &SqlitePool, site: SiteId) -> Result<Option<Renewal>, DbError> {
    let id = site.get();
    let row = sqlx::query_as!(
        Row,
        r#"SELECT user_id, method, include_www AS "include_www!: bool",
                  wildcard AS "wildcard!: bool", last_attempt, last_error
           FROM site_acme WHERE site_id = ?"#,
        id
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(renewal))
}

pub async fn set_renewal(
    pool: &SqlitePool,
    site: SiteId,
    user_id: i64,
    plan: AcmePlan,
) -> Result<(), DbError> {
    let (id, method) = (site.get(), plan.method.as_str());
    sqlx::query!(
        "INSERT INTO site_acme (site_id, user_id, method, include_www, wildcard)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (site_id) DO UPDATE SET
             user_id = excluded.user_id, method = excluded.method,
             include_www = excluded.include_www, wildcard = excluded.wildcard,
             last_error = ''",
        id,
        user_id,
        method,
        plan.include_www,
        plan.wildcard
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn clear_renewal(pool: &SqlitePool, site: SiteId) -> Result<(), DbError> {
    let id = site.get();
    sqlx::query!("DELETE FROM site_acme WHERE site_id = ?", id)
        .execute(pool)
        .await?;
    Ok(())
}

/// What came of the last try; an empty `error` means it worked.
pub async fn note_attempt(
    pool: &SqlitePool,
    site: SiteId,
    at: i64,
    error: &str,
) -> Result<(), DbError> {
    let id = site.get();
    sqlx::query!(
        "UPDATE site_acme SET last_attempt = ?, last_error = ? WHERE site_id = ?",
        at,
        error,
        id
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Sites whose Let's Encrypt certificate ends before `before` and that are
/// kept renewed, and have not been tried since `not_tried_since`.
pub async fn due(
    pool: &SqlitePool,
    before: i64,
    not_tried_since: i64,
) -> Result<Vec<SiteId>, DbError> {
    let ids = sqlx::query_scalar!(
        r#"SELECT c.site_id AS "id!: i64"
           FROM site_certificates c JOIN site_acme a ON a.site_id = c.site_id
           WHERE c.source = 'letsencrypt' AND c.not_after < ? AND a.last_attempt < ?
           ORDER BY c.not_after"#,
        before,
        not_tried_since
    )
    .fetch_all(pool)
    .await?;
    Ok(ids
        .into_iter()
        .filter_map(|id| SiteId::new(id).ok())
        .collect())
}

/// The panel's own certificate: how it was asked for and what came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelRenewal {
    pub user_id: i64,
    pub method: AcmeMethod,
    pub domain: String,
    pub chain_pem: String,
    /// Sealed by the daemon.
    pub key_enc: String,
    pub not_after: i64,
    pub last_attempt: i64,
    pub last_error: String,
}

struct PanelRow {
    user_id: i64,
    method: String,
    domain: String,
    chain_pem: String,
    key_enc: String,
    not_after: i64,
    last_attempt: i64,
    last_error: String,
}

pub async fn panel_renewal(pool: &SqlitePool) -> Result<Option<PanelRenewal>, DbError> {
    let row = sqlx::query_as!(
        PanelRow,
        "SELECT user_id, method, domain, chain_pem, key_enc, not_after, last_attempt, last_error
         FROM panel_acme WHERE id = 1"
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|row| {
        Some(PanelRenewal {
            user_id: row.user_id,
            method: AcmeMethod::parse(&row.method)?,
            domain: row.domain,
            chain_pem: row.chain_pem,
            key_enc: row.key_enc,
            not_after: row.not_after,
            last_attempt: row.last_attempt,
            last_error: row.last_error,
        })
    }))
}

/// Keeps the certificate just obtained and how it was asked for.
pub async fn set_panel_renewal(pool: &SqlitePool, renewal: &PanelRenewal) -> Result<(), DbError> {
    let method = renewal.method.as_str();
    sqlx::query!(
        "INSERT INTO panel_acme (id, user_id, method, domain, chain_pem, key_enc, not_after)
         VALUES (1, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET
             user_id = excluded.user_id, method = excluded.method,
             domain = excluded.domain, chain_pem = excluded.chain_pem,
             key_enc = excluded.key_enc, not_after = excluded.not_after,
             last_error = ''",
        renewal.user_id,
        method,
        renewal.domain,
        renewal.chain_pem,
        renewal.key_enc,
        renewal.not_after
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn clear_panel_renewal(pool: &SqlitePool) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM panel_acme WHERE id = 1")
        .execute(pool)
        .await?;
    Ok(())
}

/// What came of the last try; an empty `error` means it worked.
pub async fn note_panel_attempt(pool: &SqlitePool, at: i64, error: &str) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE panel_acme SET last_attempt = ?, last_error = ? WHERE id = 1",
        at,
        error
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::certificates::{self, NewCertificate};
    use crate::db::{accounts, connect, insert_site};
    use crate::models::{CageLimits, Framework, NewSite, PhpVersion, RuntimeMode, SiteKind};
    use crate::validation::{DomainName, SiteUser, Username};

    async fn open() -> (tempfile::TempDir, SqlitePool, SiteId, i64) {
        let dir = tempfile::tempdir().unwrap();
        let pool = connect(&dir.path().join("state.db")).await.unwrap();
        let site = insert_site(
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
        let user = accounts::create_user(&pool, &Username::parse("alice").unwrap(), "h")
            .await
            .unwrap();
        (dir, pool, site, user)
    }

    #[tokio::test]
    async fn accounts_are_kept_per_person_and_per_directory() {
        let (_dir, pool, _, user) = open().await;
        let made = Account {
            email: "a@example.com".into(),
            key_enc: "sealed".into(),
            kid: "https://acme/acct/1".into(),
        };
        save_account(&pool, user, "production", &made)
            .await
            .unwrap();
        assert!(account(&pool, user, "production").await.unwrap().is_some());
        assert!(account(&pool, user, "staging").await.unwrap().is_none());
        assert!(
            account(&pool, user + 1, "production")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_renewal_plan_is_kept_and_notes_its_attempts() {
        let (_dir, pool, site, user) = open().await;
        assert_eq!(renewal_of(&pool, site).await.unwrap(), None);
        let plan = AcmePlan::new(AcmeMethod::Dns, false, true).unwrap();
        set_renewal(&pool, site, user, plan).await.unwrap();
        note_attempt(&pool, site, 100, "boom").await.unwrap();
        let found = renewal_of(&pool, site).await.unwrap().unwrap();
        assert_eq!(
            (found.user_id, found.plan, found.last_attempt),
            (user, plan, 100)
        );
        assert_eq!(found.last_error, "boom");
        // Asking again starts clean.
        set_renewal(&pool, site, user, plan).await.unwrap();
        assert_eq!(
            renewal_of(&pool, site).await.unwrap().unwrap().last_error,
            ""
        );
        clear_renewal(&pool, site).await.unwrap();
        assert_eq!(renewal_of(&pool, site).await.unwrap(), None);
    }

    #[tokio::test]
    async fn only_kept_lets_encrypt_certificates_come_due() {
        let (_dir, pool, site, user) = open().await;
        let cert = |source| NewCertificate {
            source,
            chain_pem: "c",
            sealed_key: "k",
            issuer: "",
            fingerprint: "AA",
            not_before: 0,
            not_after: 1000,
        };
        certificates::save(&pool, site, &cert("manual"))
            .await
            .unwrap();
        let plan = AcmePlan::new(AcmeMethod::Http, true, false).unwrap();
        set_renewal(&pool, site, user, plan).await.unwrap();
        assert!(due(&pool, 2000, 10).await.unwrap().is_empty());
        certificates::save(&pool, site, &cert("letsencrypt"))
            .await
            .unwrap();
        assert_eq!(due(&pool, 2000, 10).await.unwrap(), [site]);
        // Not yet in its window, or tried a moment ago.
        assert!(due(&pool, 500, 10).await.unwrap().is_empty());
        note_attempt(&pool, site, 50, "").await.unwrap();
        assert!(due(&pool, 2000, 10).await.unwrap().is_empty());
        assert_eq!(due(&pool, 2000, 100).await.unwrap(), [site]);
    }

    #[tokio::test]
    async fn a_removed_site_or_person_takes_the_plan_with_it() {
        let (_dir, pool, site, user) = open().await;
        let plan = AcmePlan::new(AcmeMethod::Http, true, false).unwrap();
        set_renewal(&pool, site, user, plan).await.unwrap();
        let key = site.get();
        sqlx::query!("DELETE FROM sites WHERE id = ?", key)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(renewal_of(&pool, site).await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_panel_certificate_is_kept_once_and_notes_its_attempts() {
        let (_dir, pool, _, user) = open().await;
        assert_eq!(panel_renewal(&pool).await.unwrap(), None);
        let made = PanelRenewal {
            user_id: user,
            method: AcmeMethod::Dns,
            domain: "panel.example.com".into(),
            chain_pem: "chain".into(),
            key_enc: "sealed".into(),
            not_after: 5000,
            last_attempt: 0,
            last_error: String::new(),
        };
        set_panel_renewal(&pool, &made).await.unwrap();
        note_panel_attempt(&pool, 100, "boom").await.unwrap();
        let found = panel_renewal(&pool).await.unwrap().unwrap();
        assert_eq!(
            (found.last_attempt, found.last_error.as_str()),
            (100, "boom")
        );
        // A new certificate replaces the row and starts clean.
        let newer = PanelRenewal {
            not_after: 9000,
            ..made
        };
        set_panel_renewal(&pool, &newer).await.unwrap();
        let found = panel_renewal(&pool).await.unwrap().unwrap();
        assert_eq!((found.not_after, found.last_error.as_str()), (9000, ""));
        clear_panel_renewal(&pool).await.unwrap();
        assert_eq!(panel_renewal(&pool).await.unwrap(), None);
    }
}
