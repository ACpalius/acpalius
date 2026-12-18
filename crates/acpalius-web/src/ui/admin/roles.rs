//! Roles made by the administrator: a name, what it allows over sites, and
//! who holds it. A user can hold several and what they allow is added up.
//! Everything here asks for the administrator's own password again, since a
//! role is a way to give someone more.

use std::collections::HashMap;

use acpalius_core::db::DbError;
use acpalius_core::db::accounts::{self, Account};
use acpalius_core::db::roles::{self, CustomRole};
use acpalius_core::models::{Permissions, Role};
use acpalius_core::validation::Label;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::users::denied;
use super::{Frame, Outcome, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected, reauthenticate};
use crate::state::AppState;
use crate::ui::{Page, not_found, redirect, render};

page!("web/admin/roles.html" RolesTemplate {
    roles: Vec<CustomRole>,
    managers: Vec<Account>
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let roles = roles::list(&state.pool).await?;
    let managers = accounts::list_users(&state.pool)
        .await?
        .into_iter()
        .filter(|account| account.role == Role::SiteManager)
        .collect();
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&RolesTemplate::of(frame, "users", roles, managers))
}

#[derive(Deserialize)]
pub(super) struct RoleForm {
    name: String,
    /// The administrator's own.
    password: String,
    #[serde(default)]
    code: String,
    /// The ticked boxes: `sites_view`, `sites_edit` and `user_<id>`.
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

impl RoleForm {
    fn permissions(&self) -> Permissions {
        Permissions {
            sites_view: self.rest.contains_key("sites_view"),
            sites_edit: self.rest.contains_key("sites_edit"),
        }
    }

    fn members(&self) -> Vec<i64> {
        self.rest
            .keys()
            .filter_map(|key| key.strip_prefix("user_")?.parse().ok())
            .collect()
    }
}

pub(super) async fn create(State(state): State<AppState>, request: Protected<RoleForm>) -> Page {
    let (user, form) = (request.user, request.form);
    let Ok(name) = Label::parse(&form.name) else {
        return redirect("/admin/roles?error=invalid");
    };
    if let Err(reason) =
        reauthenticate(&state, &user, form.password.clone(), Some(&form.code)).await?
    {
        return denied("/admin/roles", &reason);
    }
    match roles::create(&state.pool, &name, form.permissions()).await {
        Ok(id) => {
            let detail = format!("#{id} {}", name.as_str());
            audit::record(&state, user.username.as_str(), "role.create", &detail, true).await;
            redirect("/admin/roles?done=1")
        }
        Err(DbError::Conflict) => redirect("/admin/roles?error=exists"),
        Err(error) => Err(error.into()),
    }
}

pub(super) async fn save(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<RoleForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let Ok(name) = Label::parse(&form.name) else {
        return redirect("/admin/roles?error=invalid");
    };
    if let Err(reason) =
        reauthenticate(&state, &user, form.password.clone(), Some(&form.code)).await?
    {
        return denied("/admin/roles", &reason);
    }
    match roles::update(&state.pool, id, &name, form.permissions()).await {
        Ok(()) => {}
        Err(DbError::NotFound) => return not_found(),
        Err(DbError::Conflict) => return redirect("/admin/roles?error=exists"),
        Err(error) => return Err(error.into()),
    }
    let members = form.members();
    match roles::set_members(&state.pool, id, &members).await {
        Ok(()) => {}
        Err(DbError::NotFound) => return not_found(),
        Err(error) => return Err(error.into()),
    }
    let detail = format!("#{id} {}, {} member(s)", name.as_str(), members.len());
    audit::record(&state, user.username.as_str(), "role.save", &detail, true).await;
    redirect("/admin/roles?done=1")
}

#[derive(Deserialize)]
pub(super) struct ProofForm {
    password: String,
    #[serde(default)]
    code: String,
}

pub(super) async fn delete(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<ProofForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    if let Err(reason) = reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        return denied("/admin/roles", &reason);
    }
    match roles::delete(&state.pool, id).await {
        Ok(()) => {
            let detail = format!("#{id}");
            audit::record(&state, user.username.as_str(), "role.delete", &detail, true).await;
            redirect("/admin/roles?done=1")
        }
        Err(DbError::NotFound) => not_found(),
        Err(error) => Err(error.into()),
    }
}
