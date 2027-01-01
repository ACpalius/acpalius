use super::*;
use crate::db::{claim_next_job, connect, finish_job, get_site};
use crate::models::{CageLimits, Framework, PhpVersion, RuntimeMode, SiteKind};
use crate::validation::{DomainName, SiteUser};

const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAQtLgrE26OJTz5p6hC/Ysl9wfyWuNOA+ti4leqDfu5v";

async fn open() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    (dir, pool)
}

fn new_site(domain: &str) -> NewSite {
    NewSite {
        domain: DomainName::parse(domain).unwrap(),
        site_user: SiteUser::suggest(&DomainName::parse(domain).unwrap()),
        framework: Framework::Generic,
        kind: SiteKind::Php,
        php_version: PhpVersion::Php83,
        runtime_mode: RuntimeMode::Fpm,
        limits: CageLimits::new(256, 50).unwrap(),
        redis_enabled: false,
        varnish_enabled: false,
    }
}

fn key() -> (Label, SshPublicKey) {
    (
        Label::parse("laptop").unwrap(),
        SshPublicKey::parse(KEY).unwrap(),
    )
}

async fn drain(pool: &SqlitePool) -> Vec<(String, String)> {
    let mut jobs = Vec::new();
    while let Some(job) = claim_next_job(pool).await.unwrap() {
        finish_job(pool, job.id, true, "").await.unwrap();
        jobs.push((job.job_type, job.payload_json));
    }
    jobs
}

#[tokio::test]
async fn only_an_installed_site_can_be_suspended_and_resumed() {
    let (_dir, pool) = open().await;
    let (id, _) = create_site(&pool, &new_site("example.com")).await.unwrap();
    drain(&pool).await;
    let early = set_suspended(&pool, id, true).await;
    assert!(matches!(early, Err(DbError::Conflict)));

    set_site_status(&pool, id, SiteStatus::Active)
        .await
        .unwrap();
    for (suspended, expected) in [(true, SiteStatus::Suspended), (false, SiteStatus::Active)] {
        set_suspended(&pool, id, suspended).await.unwrap();
        assert_eq!(get_site(&pool, id).await.unwrap().status, expected);
        assert_eq!(drain(&pool).await[0].0, "apply_site");
    }
}

#[tokio::test]
async fn creating_a_site_queues_its_provisioning() {
    let (_dir, pool) = open().await;
    let (id, job) = create_site(&pool, &new_site("example.com")).await.unwrap();

    let queued = latest_job_for_site(&pool, id).await.unwrap().unwrap();
    assert_eq!(
        (queued.id, queued.job_type.as_str()),
        (job, "provision_site")
    );
    assert_eq!(queued.payload_json, format!("{{\"site_id\":{id}}}"));
    assert_eq!(list_sites(&pool).await.unwrap()[0].id, id);
    assert!(matches!(
        create_site(&pool, &new_site("example.com")).await,
        Err(DbError::Conflict)
    ));
}

#[tokio::test]
async fn changing_site_limits_persists_values_and_queues_application() {
    let (_dir, pool) = open().await;
    let (id, _) = create_site(&pool, &new_site("example.com")).await.unwrap();
    drain(&pool).await;
    let limits = CageLimits::with_quotas(768, 150, 25, 300).unwrap();

    let job = set_site_limits(&pool, id, limits).await.unwrap();

    let saved = get_site(&pool, id).await.unwrap();
    assert_eq!(saved.limits, limits);
    let queued = latest_job_for_site(&pool, id).await.unwrap().unwrap();
    assert_eq!((queued.id, queued.job_type.as_str()), (job, "apply_site"));
}

#[tokio::test]
async fn repeated_requests_share_one_pending_job() {
    let (_dir, pool) = open().await;
    let (id, first) = create_site(&pool, &new_site("example.com")).await.unwrap();
    let again = request_site_job(&pool, id, JobKind::ProvisionSite)
        .await
        .unwrap();
    assert_eq!(again, first);
    assert_eq!(drain(&pool).await.len(), 1);
}

#[tokio::test]
async fn nothing_else_is_queued_for_a_site_being_deleted() {
    let (_dir, pool) = open().await;
    let (id, _) = create_site(&pool, &new_site("example.com")).await.unwrap();
    request_site_job(&pool, id, JobKind::DeleteSite)
        .await
        .unwrap();

    let (label, key) = key();
    assert!(matches!(
        add_ssh_key(&pool, id, &label, &key).await,
        Err(DbError::Conflict)
    ));
    assert!(matches!(
        request_site_job(&pool, id, JobKind::ProvisionSite).await,
        Err(DbError::Conflict)
    ));
    assert!(list_ssh_keys(&pool, id).await.unwrap().is_empty());
}

#[tokio::test]
async fn retrying_a_failed_site_marks_it_pending() {
    let (_dir, pool) = open().await;
    let (id, _) = create_site(&pool, &new_site("example.com")).await.unwrap();
    drain(&pool).await;
    set_site_status(&pool, id, SiteStatus::Failed)
        .await
        .unwrap();

    request_site_job(&pool, id, JobKind::ProvisionSite)
        .await
        .unwrap();

    assert_eq!(
        get_site(&pool, id).await.unwrap().status,
        SiteStatus::Pending
    );
}

#[tokio::test]
async fn jobs_for_unknown_sites_are_refused() {
    let (_dir, pool) = open().await;
    let missing = SiteId::new(9).unwrap();
    assert!(matches!(
        request_site_job(&pool, missing, JobKind::DeleteSite).await,
        Err(DbError::NotFound)
    ));
}

#[tokio::test]
async fn ssh_key_changes_queue_a_sync() {
    let (_dir, pool) = open().await;
    let (id, _) = create_site(&pool, &new_site("example.com")).await.unwrap();
    drain(&pool).await;
    let (label, key) = key();

    let (key_id, _) = add_ssh_key(&pool, id, &label, &key).await.unwrap();
    let stored = list_ssh_keys(&pool, id).await.unwrap();
    assert_eq!(
        (stored[0].id, &stored[0].name, &stored[0].key),
        (key_id, &label, &key)
    );
    assert!(matches!(
        add_ssh_key(&pool, id, &label, &key).await,
        Err(DbError::Conflict)
    ));
    assert_eq!(drain(&pool).await[0].0, "sync_ssh_keys");

    delete_ssh_key(&pool, id, key_id).await.unwrap();
    assert_eq!(drain(&pool).await[0].0, "sync_ssh_keys");
    assert!(matches!(
        delete_ssh_key(&pool, id, key_id).await,
        Err(DbError::NotFound)
    ));
}

#[tokio::test]
async fn a_key_can_only_be_removed_through_its_own_site() {
    let (_dir, pool) = open().await;
    let (first, _) = create_site(&pool, &new_site("a.example.com"))
        .await
        .unwrap();
    let (second, _) = create_site(&pool, &new_site("b.example.com"))
        .await
        .unwrap();
    let (label, key) = key();
    let (key_id, _) = add_ssh_key(&pool, first, &label, &key).await.unwrap();

    assert!(matches!(
        delete_ssh_key(&pool, second, key_id).await,
        Err(DbError::NotFound)
    ));
    assert_eq!(list_ssh_keys(&pool, first).await.unwrap().len(), 1);
}

#[tokio::test]
async fn deleting_a_site_row_drops_its_keys() {
    let (_dir, pool) = open().await;
    let (id, _) = create_site(&pool, &new_site("example.com")).await.unwrap();
    let (label, key) = key();
    add_ssh_key(&pool, id, &label, &key).await.unwrap();

    delete_site_row(&pool, id).await.unwrap();

    assert!(list_sites(&pool).await.unwrap().is_empty());
    let keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ssh_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(keys, 0);
}

#[tokio::test]
async fn interrupted_jobs_are_queued_again() {
    let (_dir, pool) = open().await;
    create_site(&pool, &new_site("example.com")).await.unwrap();
    claim_next_job(&pool).await.unwrap().unwrap();

    assert_eq!(requeue_running_jobs(&pool).await.unwrap(), 1);
    assert!(claim_next_job(&pool).await.unwrap().is_some());
}

#[tokio::test]
async fn two_domains_with_one_first_label_get_different_users() {
    let (_dir, pool) = open().await;
    create_site(&pool, &new_site("shop.example.com"))
        .await
        .unwrap();
    let domain = DomainName::parse("shop.example.net").unwrap();

    let user = free_site_user(&pool, &domain).await.unwrap();

    assert_eq!(user.as_str(), "shop2");
}

#[tokio::test]
async fn a_search_finds_domains_by_a_part_of_the_name_and_lists_few() {
    let (_dir, pool) = open().await;
    for domain in ["shop.example.com", "blog.example.com", "other.org"] {
        create_site(&pool, &new_site(domain)).await.unwrap();
    }
    let found = search_sites(&pool, "  EXAMPLE ").await.unwrap();
    let names: Vec<_> = found.iter().map(|(_, d)| d.as_str().to_owned()).collect();
    assert_eq!(names, ["blog.example.com", "shop.example.com"]);
    assert!(search_sites(&pool, "").await.unwrap().is_empty());
    assert!(search_sites(&pool, "nothing").await.unwrap().is_empty());
    // Wildcards of the pattern language are plain characters.
    assert!(search_sites(&pool, "%").await.unwrap().is_empty());
    assert!(search_sites(&pool, "_").await.unwrap().is_empty());

    for number in 0..30 {
        create_site(&pool, &new_site(&format!("many{number}.test.dev")))
            .await
            .unwrap();
    }
    let many = search_sites(&pool, "test.dev").await.unwrap();
    assert_eq!(i64::try_from(many.len()).unwrap(), SEARCH_LIMIT);
}

#[tokio::test]
async fn a_name_belongs_to_one_site_only() {
    use crate::db::access::{Addresses, WwwRedirect, set_addresses};

    let (_dir, pool) = open().await;
    let (first, _) = create_site(&pool, &new_site("example.com")).await.unwrap();
    create_site(&pool, &new_site("other.com")).await.unwrap();
    let redirects = |name: &str| Addresses {
        redirects: vec![DomainName::parse(name).unwrap()],
        ..Addresses::default()
    };
    for taken in ["other.com", "example.com", "www.example.com"] {
        let refused = set_addresses(&pool, first, &redirects(taken)).await;
        assert!(matches!(refused, Err(DbError::Conflict)), "{taken}");
    }
    let mut wanted = redirects("example.net");
    wanted.www = WwwRedirect::ToApex;
    set_addresses(&pool, first, &wanted).await.unwrap();
    let saved = crate::db::access::access(&pool, first).await.unwrap();
    assert_eq!(saved.addresses, wanted);
    // Nor can a new site take a name that already leads elsewhere.
    let late = create_site(&pool, &new_site("example.net")).await;
    assert!(matches!(late, Err(DbError::Conflict)));
}

#[tokio::test]
async fn a_new_php_site_runs_memcached_unless_its_account_has_a_ceiling() {
    use crate::db::services::memcached_mb;
    let (_dir, pool) = open().await;
    let (php, _) = create_site(&pool, &new_site("a.example.com"))
        .await
        .unwrap();
    assert_eq!(memcached_mb(&pool, php).await.unwrap(), 64);

    let mut plain = new_site("b.example.com");
    plain.kind = SiteKind::Static;
    let (plain, _) = create_site(&pool, &plain).await.unwrap();
    assert_eq!(memcached_mb(&pool, plain).await.unwrap(), 0);

    // An account with a memory ceiling.
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, password_hash, totp_secret, role, max_sites, budget_memory_mb)
         VALUES ('manager', 'x', '', 'site_manager', 5, 4096) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let (tight, _) = create_site_for_user(&pool, &new_site("c.example.com"), user)
        .await
        .unwrap();
    assert_eq!(memcached_mb(&pool, tight).await.unwrap(), 0);
}
