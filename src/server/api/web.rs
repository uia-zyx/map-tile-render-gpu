//! Serve the Vite production build from the same Rust process as the API.
//! Pure Rust development/tests retain the previously working embedded UI.
use anyhow::{bail, Context, Result};
use axum::{
    extract::{Path as AxPath, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[derive(Clone)]
struct WebUi {
    distribution: Option<Arc<PathBuf>>,
}
pub fn router() -> Result<Router> {
    let explicit = std::env::var_os("MAP_WEB_DIST");
    let path = explicit
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("web/dist"));
    let distribution = if path.join("index.html").is_file() {
        Some(Arc::new(
            path.canonicalize().context("resolve React distribution")?,
        ))
    } else {
        if explicit.is_some() {
            bail!("MAP_WEB_DIST does not contain index.html");
        }
        tracing::info!(target: "map_tile_render_gpu::web", "React dist absent; embedded legacy UI for local Rust development");
        None
    };
    Ok(Router::new()
        .route("/", get(home))
        .route("/studio", get(home))
        .route("/assets/{*path}", get(asset))
        .with_state(WebUi { distribution }))
}
async fn home(State(ui): State<WebUi>) -> Response {
    if let Some(dir) = ui.distribution {
        return match tokio::fs::read_to_string(dir.join("index.html")).await {
            Ok(html) => ([(header::CACHE_CONTROL, "no-cache")], Html(html)).into_response(),
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "React entrypoint unavailable",
            )
                .into_response(),
        };
    }
    Html(include_str!("../../../web/legacy.html")).into_response()
}
fn safe_asset_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 240
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.starts_with('.')
                && segment
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        })
}
fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
    {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}
async fn asset(State(ui): State<WebUi>, AxPath(name): AxPath<String>) -> Response {
    let Some(dir) = ui.distribution else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !safe_asset_path(&name) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let root = dir.join("assets");
    let Ok(file) = tokio::fs::canonicalize(root.join(name)).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !file.starts_with(&root) || content_type(&file) == "application/octet-stream" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(meta) = tokio::fs::metadata(&file).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::fs::read(&file).await {
        Ok(data) => (
            [
                (header::CONTENT_TYPE, content_type(&file)),
                (header::CACHE_CONTROL, "public, max-age=3600"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            data,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_only_build_assets() {
        assert!(safe_asset_path("index-A_0.js"));
        assert!(safe_asset_path("fonts/deja.woff2"));
        for p in [
            "../config.json",
            "a/../secret",
            "/a",
            "a//b",
            "a\\b",
            "a?b",
            ".",
            "..",
        ] {
            assert!(!safe_asset_path(p), "{p}")
        }
        assert_eq!(
            content_type(Path::new("index.js")),
            "text/javascript; charset=utf-8"
        );
    }
}
