//! REST API routes under `/api/v1`.

mod auth;
mod setup;
#[cfg(test)]
mod tests;

use axum::{
    extract::FromRequest,
    middleware::{from_fn, from_fn_with_state},
    routing::{get, post},
    Json, Router,
};
use axum_login::AuthManagerLayerBuilder;
use serde_json::{json, Value};

use crate::{
    auth::{
        backend::Backend,
        middleware::{check_origin, require_auth},
        store::{session_layer, HashedStore},
    },
    error::ApiError,
    state::SharedState,
};

/// JSON extractor whose rejections use the API error format.
#[derive(FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct ApiJson<T>(pub T);

pub fn router(state: SharedState, store: HashedStore) -> Router {
    // Everything except health, setup and login requires a session.
    let protected = Router::new()
        .route("/api/v1/auth/me", get(auth::me))
        .route("/api/v1/auth/logout", post(auth::logout))
        .route_layer(from_fn(require_auth));

    let public = Router::new()
        .route("/api/v1/health", get(health))
        .route(
            "/api/v1/setup",
            get(setup::status).post(setup::create_admin),
        )
        .route("/api/v1/auth/login", post(auth::login));

    let backend = Backend::new(state.db.clone(), state.passwords.clone());
    let auth_layer =
        AuthManagerLayerBuilder::new(backend, session_layer(store, state.secure_cookies)).build();

    public
        .merge(protected)
        .layer(auth_layer)
        // Outermost: reject cross-origin writes before touching the session.
        .layer(from_fn_with_state(state.clone(), check_origin))
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}
