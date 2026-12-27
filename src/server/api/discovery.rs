//! Public discovery for raster XYZ clients; no source paths, DSNs or SQL.
use super::*;
use axum::http::{HeaderMap, Uri};
use serde_json::{json, Value};

pub(super) fn origin(headers: &HeaderMap) -> ApiResult<String> {
    // All HTTP requests pass RequestPolicy. TLS reverse proxies can declare an
    // explicit origin. Do not trust X-Forwarded-* headers.
    if let Some(value) = std::env::var("MAP_TILEJSON_ORIGIN")
        .ok()
        .filter(|v| !v.is_empty())
    {
        let uri: Uri = value.parse().map_err(|_| bad("invalid TileJSON origin"))?;
        if !matches!(uri.scheme_str(), Some("http" | "https"))
            || !uri.authority().is_some_and(|a| !a.as_str().contains('@'))
            || uri.path() != "/"
            || uri.query().is_some()
        {
            return Err(bad("MAP_TILEJSON_ORIGIN must be an HTTP(S) origin"));
        }
        return Ok(value.trim_end_matches('/').to_owned());
    }
    let h = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| bad("TileJSON requires Host"))?;
    let authority: axum::http::uri::Authority = h.parse().map_err(|_| bad("invalid Host"))?;
    if authority.as_str().contains('@') {
        return Err(bad("invalid Host"));
    }
    Ok(format!("http://{authority}"))
}

pub(crate) fn metadata(
    s: &Shared,
    id: &str,
    prefix: &str,
    headers: &HeaderMap,
) -> ApiResult<Json<Value>> {
    let c = &s.layers[*s
        .ids
        .get(id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "unknown layer".into()))?]
    .cfg;
    let base = origin(headers)?;
    let mut result = json!({
        "tilejson":"3.0.0", "name":c.title, "scheme":"xyz",
        "tiles":[format!("{base}{prefix}/tiles/{id}/{{z}}/{{x}}/{{y}}.png")],
        "minzoom":c.min_zoom, "maxzoom":c.max_zoom,
        "attribution":s.attribution.as_deref().unwrap_or(""),
        "format":"png", "tileSize":256,
    });
    if let Some(v) = s.view {
        result["center"] = json!([v.lon, v.lat, v.zoom.clamp(c.min_zoom, c.max_zoom)]);
    }
    // A project home is not a dataset bounding box. Do not claim data bounds.
    Ok(Json(result))
}

pub(crate) async fn legend(s: Shared) -> Json<Vec<Value>> {
    // Reuse effective style metadata including actual geometry hints.
    // This is a structured style legend, not the full domain symbol catalog.
    super::layers(State(s)).await
}

pub(crate) async fn tilejson(
    State(s): State<Shared>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    metadata(&s, &id, "", &headers)
}
pub(crate) async fn root_legend(State(s): State<Shared>) -> Json<Vec<Value>> {
    legend(s).await
}
