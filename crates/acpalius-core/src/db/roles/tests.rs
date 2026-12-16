use super::*;
use crate::db::accounts::{self, create_user};
use crate::db::connect;
use crate::models::Role;
use crate::validation::Username;

async fn open() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("state.db")).await.unwrap();
    (dir, pool)
}

fn label(text: &str) -> Label {
    Label::parse(text).unwrap()
}

async fn account(pool: &SqlitePool, name: &str, role: Role) -> i64 {
    let id = create_user(pool, &Username::parse(name).unwrap(), "hash")
        .await
        .unwrap();
    if role == Role::Admin {
        return id;
    }
    // A second administrator keeps the first from being the last.
    accounts::set_access(
        pool,
        id,
        role,
        &[],
        crate::models::SiteCountLimit::new(1).unwrap(),
    )
    .await
    .unwrap();
    id
}

const VIEW: Permissions = Permissions {
    sites_view: true,
    sites_edit: false,
};
const EDIT: Permissions = Permissions {
    sites_view: false,
    sites_edit: true,
};

#[test]
fn editing_sites_includes_reading_them() {
    assert!(!Permissions::default().views_sites());
    assert!(VIEW.views_sites() && !VIEW.edits_sites());
    assert!(EDIT.views_sites() && EDIT.edits_sites());
}

#[tokio::test]
async fn names_are_unique_whatever_their_case() {
    let (_dir, pool) = open().await;
    create(&pool, &label("Staff"), VIEW).await.unwrap();
    assert!(matches!(
        create(&pool, &label("staff"), EDIT).await,
        Err(DbError::Conflict)
    ));
}

#[tokio::test]
async fn a_role_is_changed_and_removed() {
    let (_dir, pool) = open().await;
    let id = create(&pool, &label("Staff"), VIEW).await.unwrap();
    update(&pool, id, &label("Support"), EDIT).await.unwrap();
    let roles = list(&pool).await.unwrap();
    assert_eq!(roles.len(), 1);
    assert_eq!(roles[0].name.as_str(), "Support");
    assert_eq!(roles[0].permissions, EDIT);
    assert!(matches!(
        update(&pool, id + 1, &label("x"), VIEW).await,
        Err(DbError::NotFound)
    ));
    delete(&pool, id).await.unwrap();
    assert!(list(&pool).await.unwrap().is_empty());
    assert!(matches!(delete(&pool, id).await, Err(DbError::NotFound)));
}

#[tokio::test]
async fn several_roles_add_up_and_none_means_nothing() {
    let (_dir, pool) = open().await;
    let _admin = account(&pool, "boss", Role::Admin).await;
    let staff = account(&pool, "staff", Role::SiteManager).await;
    let view = create(&pool, &label("Viewer"), VIEW).await.unwrap();
    let edit = create(&pool, &label("Editor"), EDIT).await.unwrap();

    assert_eq!(
        permissions_of(&pool, staff).await.unwrap(),
        Permissions::default()
    );
    set_members(&pool, view, &[staff]).await.unwrap();
    assert_eq!(permissions_of(&pool, staff).await.unwrap(), VIEW);
    set_members(&pool, edit, &[staff]).await.unwrap();
    assert_eq!(
        permissions_of(&pool, staff).await.unwrap(),
        Permissions::ALL
    );
    assert_eq!(names_of(&pool, staff).await.unwrap(), ["Editor", "Viewer"]);

    // Taking a member out, or deleting a role, takes its permissions too.
    set_members(&pool, edit, &[]).await.unwrap();
    assert_eq!(permissions_of(&pool, staff).await.unwrap(), VIEW);
    delete(&pool, view).await.unwrap();
    assert_eq!(
        permissions_of(&pool, staff).await.unwrap(),
        Permissions::default()
    );
}

#[tokio::test]
async fn only_site_managers_can_hold_one() {
    let (_dir, pool) = open().await;
    let admin = account(&pool, "boss", Role::Admin).await;
    let role = create(&pool, &label("Viewer"), VIEW).await.unwrap();
    set_members(&pool, role, &[admin, 999]).await.unwrap();
    assert!(list(&pool).await.unwrap()[0].members.is_empty());
    assert!(matches!(
        set_members(&pool, role + 1, &[]).await,
        Err(DbError::NotFound)
    ));
}

#[tokio::test]
async fn removing_an_account_removes_its_roles() {
    let (_dir, pool) = open().await;
    let _admin = account(&pool, "boss", Role::Admin).await;
    let staff = account(&pool, "staff", Role::SiteManager).await;
    let role = create(&pool, &label("Viewer"), VIEW).await.unwrap();
    set_members(&pool, role, &[staff]).await.unwrap();
    accounts::delete_user(&pool, staff).await.unwrap();
    assert!(list(&pool).await.unwrap()[0].members.is_empty());
}
