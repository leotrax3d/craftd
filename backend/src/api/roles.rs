use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::AdminUser,
        permissions::{Permission, Permissions},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
    },
    error::ApiError,
    state::SharedState,
};

#[derive(Serialize, TS)]
#[ts(export)]
pub struct CustomRole {
    id: i64,
    name: String,
    permissions: Vec<Permission>,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct RoleDefinition {
    name: String,
    permissions: Vec<Permission>,
}

pub async fn list(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
) -> Result<Json<Vec<CustomRole>>, ApiError> {
    let rows = sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT id, name, permissions FROM custom_roles ORDER BY name",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, bits)| CustomRole {
                id,
                name,
                permissions: Permissions::from_bits(bits).list(),
            })
            .collect(),
    ))
}

fn validate(req: RoleDefinition) -> Result<(String, Permissions), ApiError> {
    let name = req.name.trim();
    if !(1..=48).contains(&name.chars().count())
        || name.chars().any(char::is_control)
        || ["admin", "moderator", "viewer"]
            .iter()
            .any(|r| name.eq_ignore_ascii_case(r))
    {
        return Err(ApiError::bad_request(
            "role_invalid",
            "invalid or reserved role name",
        ));
    }
    Ok((
        name.into(),
        Permissions::from_list(&req.permissions).with(Permission::View),
    ))
}

fn write_error(e: sqlx::Error) -> ApiError {
    if e.as_database_error()
        .is_some_and(|db| db.is_unique_violation())
    {
        ApiError::new(
            StatusCode::CONFLICT,
            "role_exists",
            "a role with this name exists",
        )
    } else {
        e.into()
    }
}

pub(super) fn missing() -> ApiError {
    ApiError::not_found("role_not_found", "custom role not found")
}

pub async fn create(
    State(state): State<SharedState>,
    AdminUser(user): AdminUser,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<RoleDefinition>,
) -> Result<(StatusCode, Json<CustomRole>), ApiError> {
    let (name, permissions) = validate(req)?;
    let mut tx = db::begin_write(&state.db).await?;
    let id = sqlx::query_scalar(
        "INSERT INTO custom_roles (name, permissions) VALUES (?, ?) RETURNING id",
    )
    .bind(&name)
    .bind(permissions.bits())
    .fetch_one(&mut *tx)
    .await
    .map_err(write_error)?;
    let entry = NewEntry::new(Action::CustomRoleCreate, ip)
        .actor(&user)
        .details(format!("{name}: {:?}", permissions.list()));
    audit::record(&mut *tx, entry, db::now()).await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(CustomRole {
            id,
            name,
            permissions: permissions.list(),
        }),
    ))
}

pub async fn update(
    State(state): State<SharedState>,
    AdminUser(user): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<i64>,
    ApiJson(req): ApiJson<RoleDefinition>,
) -> Result<Json<CustomRole>, ApiError> {
    let (name, permissions) = validate(req)?;
    let mut tx = db::begin_write(&state.db).await?;
    let found = sqlx::query("UPDATE custom_roles SET name=?, permissions=? WHERE id=?")
        .bind(&name)
        .bind(permissions.bits())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(write_error)?;
    if found.rows_affected() == 0 {
        return Err(missing());
    }
    let entry = NewEntry::new(Action::CustomRoleUpdate, ip)
        .actor(&user)
        .details(format!("{id}: {name} {:?}", permissions.list()));
    audit::record(&mut *tx, entry, db::now()).await?;
    tx.commit().await?;
    Ok(Json(CustomRole {
        id,
        name,
        permissions: permissions.list(),
    }))
}

pub async fn remove(
    State(state): State<SharedState>,
    AdminUser(user): AdminUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<i64>,
) -> Result<StatusCode, ApiError> {
    let mut tx = db::begin_write(&state.db).await?;
    let name: String = sqlx::query_scalar("DELETE FROM custom_roles WHERE id=? RETURNING name")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(missing)?;
    let entry = NewEntry::new(Action::CustomRoleDelete, ip)
        .actor(&user)
        .details(name);
    audit::record(&mut *tx, entry, db::now()).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[test]
fn reserves_builtin_names_and_always_allows_view() {
    assert!(validate(RoleDefinition {
        name: " ADMIN ".into(),
        permissions: vec![]
    })
    .is_err());
    let (_, permissions) = validate(RoleDefinition {
        name: "Builders".into(),
        permissions: vec![Permission::Players],
    })
    .expect("role");
    assert_eq!(permissions.list(), [Permission::View, Permission::Players]);
}
