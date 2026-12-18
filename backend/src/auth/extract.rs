//! Extractors for the logged-in user.

use axum::{extract::FromRequestParts, http::request::Parts};

use super::backend::AuthSession;
use crate::{
    db::users::{Role, User},
    error::ApiError,
};

/// The logged-in user; rejects with `401 unauthorized` without a session.
pub struct CurrentUser(pub User);

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let auth = AuthSession::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::unauthorized())?;
        let user = auth.user().await.ok_or_else(ApiError::unauthorized)?;
        Ok(Self(user.user))
    }
}

/// The logged-in user, who must be an admin; rejects with `403 forbidden`
/// otherwise. Use it for every admin-only endpoint.
pub struct AdminUser(pub User);

impl<S: Send + Sync> FromRequestParts<S> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let CurrentUser(user) = CurrentUser::from_request_parts(parts, state).await?;
        if user.role == Role::Admin {
            Ok(Self(user))
        } else {
            Err(ApiError::forbidden())
        }
    }
}
