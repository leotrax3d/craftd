//! Serves the embedded SPA with fallback to `index.html`.

use axum::{
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

// `frontend/dist` always exists in the repo (via .gitkeep), so this compiles
// even before the frontend has been built.
#[derive(RustEmbed)]
#[folder = "../frontend/dist"]
struct Assets;

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');

    // Unknown API paths must not fall back to the SPA.
    if path.starts_with("api/") {
        return StatusCode::NOT_FOUND.into_response();
    }

    let path = if path.is_empty() { "index.html" } else { path };
    if let Some(file) = Assets::get(path) {
        return asset(path, file);
    }
    match Assets::get("index.html") {
        Some(file) => asset("index.html", file),
        None => (StatusCode::NOT_FOUND, "frontend not built").into_response(),
    }
}

fn asset(path: &str, file: rust_embed::EmbeddedFile) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if matches!(path, "index.html" | "sw.js" | "manifest.webmanifest") {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };
    (
        [
            (header::CONTENT_TYPE, mime.as_ref().to_string()),
            (header::CACHE_CONTROL, cache.to_string()),
        ],
        axum::body::Body::from(file.data),
    )
        .into_response()
}
