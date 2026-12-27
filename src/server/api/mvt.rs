//! Read-only, opt-in geometry-only Mapbox Vector Tile endpoint. Basic saved
//! styles only; server-side masks/symbol selection are not silently bypassed.
use super::*;

pub(super) fn enabled() -> bool {
    std::env::var("MAP_MVT_ENABLE").as_deref() == Ok("1")
}
pub(super) fn supported(l: &Layer) -> bool {
    if l.overlay.is_some(){return false;}
    enabled()
        && !matches!(l.cfg.kind, Kind::Raster | Kind::Hillshade) && l.cfg.vector_mbtiles.is_none()
        && l.cfg.visible
        && l.cfg.opacity > 0.
        && l.cfg.blend_mode.is_normal()
        && l.cfg.style.mvt_supported(l.cfg.min_zoom)
}

fn response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/vnd.mapbox-vector-tile"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response()
}

pub(super) async fn tile(
    State(app): State<Shared>,
    AxPath((id, z, x, y)): AxPath<(String, u8, u32, String)>,
) -> ApiResult<Response> {
    if !enabled() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "geometry-only MVT disabled by operator".into(),
        ));
    }
    let y = y
        .strip_suffix(".pbf")
        .ok_or_else(|| bad("MVT tile must end with .pbf"))?
        .parse::<u32>()
        .map_err(bad)?;
    let t = Tile::new(z, x, y).map_err(bad)?;
    let idx = *app
        .ids
        .get(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "unknown layer".into()))?;
    let layer = &app.layers[idx];
    if !supported(layer) {
        return Err(bad("layer is not supported by the geometry-only MVT profile; use PNG or a compatible saved style"));
    }
    if z < layer.cfg.min_zoom
        || z > layer.cfg.max_zoom
        || !layer
            .cfg
            .scale_range()
            .includes(super::scale_visibility::xyz(z))
    {
        return Ok(response(Vec::new()));
    }
    // Share existing global render admission; keep the permit across source,
    // parsing and encoder work. In-flight blocking parsing owns its permit
    // even if the request is canceled.
    let permit = app.permits.clone().try_acquire_owned().map_err(|_| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "renderer busy; retry".into(),
        )
    })?;
    let local = layer.scene.clone();
    let dynamic = if local.is_none() {
        let bbox = t.lonlat_bounds(sources::MVT_BUFFER_PX);
        Some(
            source_cache::fetch_with_tile(
                &app,
                idx,
                bbox,
                layer.cfg.style.feature_zoom.as_ref().map(|r| (r, z)),
                None,t,
            )
            .await?,
        )
    } else {
        None
    };
    let style = layer.cfg.style.clone();
    let (geojson, _permit) = tokio::task::spawn_blocking(move || -> Result<_> {
        let scene = match local {
            Some(scene) => scene,
            None => Arc::new(Scene::new(dynamic.context("missing dynamic MVT source")?)?),
        };
        let geometry = scene.mvt_geometry(t, &style)?;
        Ok((geometry, permit))
    })
    .await
    .map_err(|e| fail(e.into()))?
    .map_err(fail)?;
    let bytes = sources::encode_mvt(t, &geojson).await.map_err(fail)?;
    Ok(response(bytes))
}
