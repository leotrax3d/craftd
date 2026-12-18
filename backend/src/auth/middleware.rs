//! Authentication and CSRF middleware.

use axum::{
    extract::{Request, State},
    http::{header, Method, StatusCode},
    middleware::Next,
    response::Response,
};

use super::backend::AuthSession;
use crate::{error::ApiError, state::SharedState};

/// Rejects requests without a logged-in session (axum-login resolves the
/// session cookie to a user before this runs).
pub async fn require_auth(
    auth: AuthSession,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if auth.user().await.is_none() {
        return Err(ApiError::unauthorized());
    }
    Ok(next.run(req).await)
}

/// CSRF protection: every state-changing request must carry an `Origin`
/// header that matches the panel's own origin.
///
/// Browsers always send `Origin` on cross-origin and same-origin POST/PUT/
/// PATCH/DELETE requests and scripts cannot forge it, so a strict check stops
/// cross-site request forgery without keeping token state, and it also covers
/// the pre-session endpoints (login, setup). `SameSite=Strict` cookies are a
/// second, independent layer.
pub async fn check_origin(
    State(state): State<SharedState>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(next.run(req).await);
    }
    let headers = req.headers();
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_ascii_lowercase);
    let allowed = match (&origin, &state.public_origin) {
        (Some(origin), Some(expected)) => origin == expected,
        (Some(origin), None) => {
            let host = headers
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .map(str::to_ascii_lowercase);
            let origin_host = origin
                .strip_prefix("https://")
                .or_else(|| origin.strip_prefix("http://"));
            matches!((origin_host, host), (Some(o), Some(h)) if o == h)
        }
        (None, _) => false,
    };
    if allowed {
        Ok(next.run(req).await)
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "origin_mismatch",
            "request origin not allowed",
        ))
    }
}
