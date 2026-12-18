//! The `server.properties` editor.
//!
//! Every handler first calls [`require_server_permission`] with
//! [`Permission::Settings`]. The file is edited directly (see
//! [`crate::properties`]); the server picks the changes up on its next
//! start. Managed keys (ports, RCON) are never returned or accepted. The
//! audit log gets the names of the changed keys, never values.

use std::{collections::BTreeMap, net::IpAddr};

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use super::{servers::find, ApiJson, ApiPath, ClientIp};
use crate::{
    auth::{
        extract::CurrentUser,
        permissions::{require_server_permission, Permission},
    },
    db::{
        self,
        audit::{self, Action, NewEntry},
        users::User,
    },
    error::ApiError,
    properties::{
        self,
        fields::{self, Kind},
        Document, FileError, Update, UpdateError,
    },
    safefile::SafeFileError,
    state::SharedState,
};

#[derive(Debug, Serialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum FieldKind {
    Bool,
    Int { min: i64, max: i64 },
    Enum { options: Vec<String> },
    Text { max_len: u32, multiline: bool },
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FieldView {
    pub key: String,
    pub kind: FieldKind,
    pub default: String,
    /// Value in the file; `None` if the file does not set the key.
    pub value: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExtraEntry {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PropertiesView {
    /// Whether `server.properties` exists yet (it is created by the first start).
    pub exists: bool,
    pub fields: Vec<FieldView>,
    /// Entries craftd does not know, in file order.
    pub extra: Vec<ExtraEntry>,
    /// Keys craftd controls; names only, never values.
    pub managed: Vec<String>,
    pub max_extra: u32,
    pub max_key_len: u32,
    pub max_value_len: u32,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PropertiesUpdate {
    /// Known fields to set (only the ones that changed need to be sent).
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    /// The complete list of free-form entries; missing ones are removed.
    #[serde(default)]
    pub extra: Vec<ExtraEntry>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PropertiesSaved {
    /// Keys that changed (added, changed or removed).
    pub changed: Vec<String>,
}

fn kind_view(kind: Kind) -> FieldKind {
    let len = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    match kind {
        Kind::Bool => FieldKind::Bool,
        Kind::Int(min, max) => FieldKind::Int { min, max },
        Kind::Enum(o) => FieldKind::Enum {
            options: o.iter().map(|s| s.to_string()).collect(),
        },
        Kind::Text {
            max_len, multiline, ..
        } => FieldKind::Text {
            max_len: len(max_len),
            multiline,
        },
        Kind::LevelName => FieldKind::Text {
            max_len: 64,
            multiline: false,
        },
    }
}

fn view(doc: Option<&Document>) -> PropertiesView {
    let empty = Document::default();
    let d = doc.unwrap_or(&empty);
    PropertiesView {
        exists: doc.is_some(),
        fields: fields::SPECS
            .iter()
            .map(|s| FieldView {
                key: s.key.to_string(),
                kind: kind_view(s.kind),
                default: s.default.to_string(),
                value: d.get(s.key).map(str::to_string),
            })
            .collect(),
        extra: d
            .pairs()
            .into_iter()
            .filter(|(k, v)| properties::is_editable_extra(k, v))
            .map(|(k, v)| ExtraEntry {
                key: k.to_string(),
                value: v.to_string(),
            })
            .collect(),
        managed: fields::MANAGED.iter().map(|s| s.to_string()).collect(),
        max_extra: u32::try_from(fields::MAX_EXTRA).unwrap_or(u32::MAX),
        max_key_len: u32::try_from(fields::MAX_KEY_LEN).unwrap_or(u32::MAX),
        max_value_len: u32::try_from(fields::MAX_VALUE_LEN).unwrap_or(u32::MAX),
    }
}

fn file_error(e: FileError) -> ApiError {
    match e {
        FileError::Safe(SafeFileError::Io(e)) => ApiError::Internal(e.into()),
        e => {
            tracing::warn!("server.properties refused: {e}");
            ApiError::new(
                StatusCode::CONFLICT,
                "properties_file_invalid",
                "server.properties cannot be used (symlink, too large or not UTF-8)",
            )
        }
    }
}

fn update_error(e: UpdateError) -> ApiError {
    match e {
        UpdateError::Managed(key) => ApiError::bad_request(
            "managed_property",
            format!("`{key}` is managed by craftd and cannot be changed here"),
        ),
        UpdateError::UnknownField(key) | UpdateError::InvalidKey(key) => ApiError::bad_request(
            "invalid_property_key",
            format!("`{key}` is not a valid property key"),
        ),
        UpdateError::Invalid { key, reason } => {
            ApiError::bad_request("invalid_property", format!("`{key}`: {reason}"))
        }
        UpdateError::TooMany => {
            ApiError::bad_request("invalid_property", "too many additional entries")
        }
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, FileError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .map_err(file_error)
}

/// `GET /api/v1/servers/{id}/properties`
pub async fn get(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PropertiesView>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    find(&state, id).await?;
    let dir = state.paths.server_dir(id);
    let doc = blocking(move || properties::read(&dir)).await?;
    Ok(Json(view(doc.as_ref())))
}

/// `PUT /api/v1/servers/{id}/properties`
pub async fn put(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PropertiesUpdate>,
) -> Result<Json<PropertiesSaved>, ApiError> {
    require_server_permission(&state.db, &user, id, Permission::Settings).await?;
    let rec = find(&state, id).await?;
    let update = Update {
        fields: req.fields,
        extra: req.extra.into_iter().map(|e| (e.key, e.value)).collect(),
    };
    update.validate().map_err(update_error)?;

    // Dry run first, so the audit entry exists before the file changes.
    let dir = state.paths.server_dir(id);
    let planned = {
        let (dir, update) = (dir.clone(), update.clone());
        blocking(move || Ok(properties::read(&dir)?.map(|mut d| update.apply(&mut d)))).await?
    };
    // A missing file counts as empty: everything set is a change.
    let planned = planned.unwrap_or_else(|| update.apply(&mut Document::default()));
    if planned.is_empty() {
        return Ok(Json(PropertiesSaved { changed: planned }));
    }
    audit_change(&state, &user, ip, id, &rec.name, &planned).await?;
    let changed = blocking(move || properties::edit(&dir, |d| (update.apply(d), true))).await?;
    Ok(Json(PropertiesSaved { changed }))
}

async fn audit_change(
    state: &SharedState,
    user: &User,
    ip: Option<IpAddr>,
    id: Uuid,
    server_name: &str,
    changed: &[String],
) -> Result<(), ApiError> {
    let mut details = format!("server.properties: {}", changed.join(", "));
    if details.len() > 500 {
        details = details.chars().take(497).collect::<String>() + "...";
    }
    let entry = NewEntry::new(Action::ServerPropertiesUpdate, ip)
        .actor(user)
        .target_server(id, server_name)
        .details(details);
    audit::record(&state.db, entry, db::now()).await?;
    Ok(())
}
