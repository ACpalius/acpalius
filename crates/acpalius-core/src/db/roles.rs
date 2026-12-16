//! Roles made by the administrator, and who holds them. They only widen what
//! a site manager sees of sites; the server's own pages stay with
//! administrators, and so does everything that holds a secret.

use sqlx::sqlite::SqlitePool;

use super::{DbError, conflict_on_duplicate};
use crate::models::Permissions;
use crate::validation::Label;

/// A role as the Roles page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomRole {
    pub id: i64,
    pub name: Label,
    pub permissions: Permissions,
    /// Accounts that hold it.
    pub members: Vec<i64>,
}

pub async fn create(
    pool: &SqlitePool,
    name: &Label,
    permissions: Permissions,
) -> Result<i64, DbError> {
    let name = name.as_str();
    let (view, edit) = (permissions.sites_view, permissions.sites_edit);
    let result = sqlx::query!(
        "INSERT INTO roles (name, sites_view, sites_edit) VALUES (?, ?, ?)",
        name,
        view,
        edit
    )
    .execute(pool)
    .await
    .map_err(conflict_on_duplicate)?;
    Ok(result.last_insert_rowid())
}

pub async fn update(
    pool: &SqlitePool,
    id: i64,
    name: &Label,
    permissions: Permissions,
) -> Result<(), DbError> {
    let name = name.as_str();
    let (view, edit) = (permissions.sites_view, permissions.sites_edit);
    let result = sqlx::query!(
        "UPDATE roles SET name = ?, sites_view = ?, sites_edit = ? WHERE id = ?",
        name,
        view,
        edit,
        id
    )
    .execute(pool)
    .await
    .map_err(conflict_on_duplicate)?;
    if result.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

pub async fn delete(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    let result = sqlx::query!("DELETE FROM roles WHERE id = ?", id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

pub async fn list(pool: &SqlitePool) -> Result<Vec<CustomRole>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!", name, sites_view AS "sites_view!: bool",
                  sites_edit AS "sites_edit!: bool"
           FROM roles ORDER BY name"#
    )
    .fetch_all(pool)
    .await?;
    let mut roles = Vec::with_capacity(rows.len());
    for row in rows {
        let members = sqlx::query_scalar!(
            r#"SELECT user_id AS "user_id!" FROM user_roles WHERE role_id = ? ORDER BY user_id"#,
            row.id
        )
        .fetch_all(pool)
        .await?;
        roles.push(CustomRole {
            id: row.id,
            name: Label::parse(&row.name)?,
            permissions: Permissions {
                sites_view: row.sites_view,
                sites_edit: row.sites_edit,
            },
            members,
        });
    }
    Ok(roles)
}

/// Replaces who holds a role. Only site managers can: an administrator
/// already has everything, and an id that is no account is skipped.
pub async fn set_members(pool: &SqlitePool, role_id: i64, users: &[i64]) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let found = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM roles WHERE id = ?"#,
        role_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if found == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!("DELETE FROM user_roles WHERE role_id = ?", role_id)
        .execute(&mut *tx)
        .await?;
    for user in users {
        sqlx::query!(
            "INSERT OR IGNORE INTO user_roles (user_id, role_id)
             SELECT id, ? FROM users WHERE id = ? AND role = 'site_manager'",
            role_id,
            user
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// What all the roles of an account allow, added up.
pub async fn permissions_of(pool: &SqlitePool, user_id: i64) -> Result<Permissions, DbError> {
    let row = sqlx::query!(
        r#"SELECT COALESCE(MAX(r.sites_view), 0) AS "view!: bool",
                  COALESCE(MAX(r.sites_edit), 0) AS "edit!: bool"
           FROM user_roles u JOIN roles r ON r.id = u.role_id
           WHERE u.user_id = ?"#,
        user_id
    )
    .fetch_one(pool)
    .await?;
    Ok(Permissions {
        sites_view: row.view,
        sites_edit: row.edit,
    })
}

/// The names of the roles an account holds.
pub async fn names_of(pool: &SqlitePool, user_id: i64) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT r.name AS "name!" FROM user_roles u JOIN roles r ON r.id = u.role_id
           WHERE u.user_id = ? ORDER BY r.name"#,
        user_id
    )
    .fetch_all(pool)
    .await?)
}

#[cfg(test)]
mod tests;
