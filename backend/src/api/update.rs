//! One-click panel update (admin only). See [`crate::update`].

use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use ts_rs::TS;

use super::{ApiJson, ClientIp};
use crate::{
    auth::extract::AdminUser,
    db::{
        self,
        audit::{self, Action, NewEntry},
    },
    error::ApiError,
    state::SharedState,
    update::{RequestError, UpdateInfo},
};

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct UpdateRequestBody {
    /// `X.Y.Z` of the latest stable release.
    pub version: String,
}

impl From<RequestError> for ApiError {
    fn from(e: RequestError) -> Self {
        let message = e.to_string();
        match e {
            RequestError::InvalidVersion => ApiError::bad_request("invalid_release", message),
            RequestError::Unavailable => {
                ApiError::new(StatusCode::CONFLICT, "update_unavailable", message)
            }
            RequestError::Pending => ApiError::new(StatusCode::CONFLICT, "update_pending", message),
            RequestError::Running => ApiError::new(StatusCode::CONFLICT, "update_running", message),
            RequestError::NotNewer => ApiError::new(StatusCode::CONFLICT, "not_newer", message),
            RequestError::NotLatest => ApiError::new(StatusCode::CONFLICT, "not_latest", message),
            RequestError::Release(_) => {
                ApiError::new(StatusCode::BAD_GATEWAY, "release_unavailable", message)
            }
            RequestError::Io(e) => ApiError::Internal(e),
        }
    }
}

pub async fn get(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
) -> Result<Json<UpdateInfo>, ApiError> {
    Ok(Json(state.updater.info(&state.paths.data_dir, db::now())))
}

pub async fn request(
    State(state): State<SharedState>,
    AdminUser(actor): AdminUser,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<UpdateRequestBody>,
) -> Result<Json<UpdateInfo>, ApiError> {
    let now = db::now();
    let request = state
        .updater
        .request(&state.paths.data_dir, &body.version, &actor.username, now)
        .await?;
    let entry = NewEntry::new(Action::PanelUpdateRequest, ip)
        .actor(&actor)
        .details(request.version);
    audit::record(&state.db, entry, now).await?;
    Ok(Json(state.updater.info(&state.paths.data_dir, now)))
}
