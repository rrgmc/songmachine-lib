//! The server half: a folder's manifest, and its files.

use std::path::PathBuf;

use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;

use crate::manifest::Manifest;
use crate::name::{is_valid_name, join};

/// Where [`router`] answers the manifest, relative to where it is nested. Its files are under
/// `files/` beside it.
pub const MANIFEST_PATH: &str = "manifest.json";

/// The two routes of a mirrored folder: `GET /manifest.json` and `GET /files/{*name}`.
///
/// Nest it where the folder belongs, `app.nest("/wallpapers", sm_mirror::router(dir))`, and the
/// manifest URL a client syncs from is `<that prefix>/manifest.json`. Neither route guards
/// anything: a caller that wants a password puts its own layer around the router.
pub fn router<S>(dir: impl Into<PathBuf>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    let dir = dir.into();
    let files = dir.clone();
    Router::new()
        .route(
            &format!("/{MANIFEST_PATH}"),
            get(move || {
                let dir = dir.clone();
                async move { serve_manifest(dir).await }
            }),
        )
        .route(
            "/files/{*name}",
            get(move |Path(name): Path<String>, headers: HeaderMap| {
                let dir = files.clone();
                async move { serve_entry(dir, &name, &headers).await }
            }),
        )
}

/// Answers the manifest of `dir` as JSON, hashing every file in it.
///
/// A folder that is not there is `404` and any other failure to read it `500`, never an empty
/// manifest: a client told the folder is empty would delete its whole copy.
pub async fn serve_manifest(dir: impl Into<PathBuf>) -> Response {
    let dir = dir.into();
    match tokio::task::spawn_blocking(move || Manifest::of_dir(&dir)).await {
        Ok(Ok(manifest)) => Json(manifest).into_response(),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            StatusCode::NOT_FOUND.into_response()
        }
        Ok(Err(error)) => {
            tracing::warn!("could not list a mirrored folder: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Answers the file `name` of `dir`, by range, through `sm_range::serve_file`.
///
/// A name [`crate::is_valid_name`] refuses is `404`, so no request reaches outside `dir`.
pub async fn serve_entry(dir: impl Into<PathBuf>, name: &str, headers: &HeaderMap) -> Response {
    if !is_valid_name(name) {
        return StatusCode::NOT_FOUND.into_response();
    }
    sm_range::serve_file(join(&dir.into(), name), headers).await
}
