//! Explicit composite XYZ/WMS mode; independent per-layer routes unchanged.
use super::*;
use map_tile_render_gpu::{
    geometry::RoadNetworkMesh,
    marker::MarkerLayout,
    pattern::Asset,
    shared_overlay::{
        self, CollectedFeatures, OverlayPaint, MAX_SHARED_FEATURES, MAX_SHARED_OVERLAY_LAYERS,
        SHARED_QUERY_PADDING,
    },
};
use serde::Deserialize;
use std::collections::BTreeSet;

// Independent base layers need no shared collision state. Keep the existing
// WMS total-layer limit and a separate strict eight participating-layer cap.
pub(super) const MAX_SHARED_LAYERS: usize = 32;

#[derive(Clone, Debug)]
pub(super) struct SharedOptions {
    pub buffer: f64,
    pub priorities: Vec<i32>,
}
impl SharedOptions {
    pub fn parse(
        layer_count: usize,
        buffer: Option<&str>,
        priorities: Option<&str>,
    ) -> Result<Self, &'static str> {
        if !(1..=MAX_SHARED_LAYERS).contains(&layer_count) {
            return Err("shared mode requires 1..32 layers");
        }
        let buffer = match buffer {
            Some(v) => v
                .parse::<f64>()
                .map_err(|_| "invalid shared separation buffer")?,
            None => 4.,
        };
        if !buffer.is_finite() || !(0. ..=32.).contains(&buffer) {
            return Err("shared buffer must be 0..32 px");
        }
        let priorities = match priorities {
            Some(v) => v
                .split(',')
                .map(|s| {
                    s.trim()
                        .parse::<i32>()
                        .map_err(|_| "invalid layer priorities")
                })
                .collect::<Result<Vec<_>, _>>()?,
            None => (0..layer_count as i32).collect(),
        };
        if priorities.len() != layer_count || priorities.iter().any(|v| !(-1000..=1000).contains(v))
        {
            return Err("shared priorities require one integer -1000..1000 per layer");
        }
        Ok(Self { buffer, priorities })
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CompositeQuery {
    layers: String,
    renderer: Option<String>,
    buffer: Option<String>,
    priorities: Option<String>,
}
fn indices(s: &Shared, ids: &[String]) -> ApiResult<Vec<usize>> {
    let mut seen = BTreeSet::new();
    ids.iter()
        .map(|id| {
            if id.is_empty() || id.len() > 80 || !seen.insert(id) {
                return Err(bad("invalid or duplicate shared layer"));
            }
            s.ids
                .get(id)
                .copied()
                .ok_or_else(|| bad("unknown shared layer"))
        })
        .collect()
}
async fn prepare_scene(s: &Shared, idx: usize, tile: Tile, style: &Style) -> ApiResult<Arc<Scene>> {
    let l = &s.layers[idx];
    if let Some(local) = &l.scene {
        return Ok(local.clone());
    }
    // Keep an owned render permit across dynamic source fetch/scene decoding.
    // Dropping an HTTP request cannot release a still-running blocking parse.
    let source_permit = s
        .permits
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| bad("shared source renderer closed"))?;
    let bbox = tile.lonlat_bounds(
        style
            .query_padding_for_zoom(tile.z)
            .max(SHARED_QUERY_PADDING),
    );
    let dsn = l.dsn.as_ref().ok_or_else(|| bad("missing vector source"))?;
    let j = if let Some(binding) = &l.catalog_leaf {
        sources::postgis_geojson_filtered_zoom(
            dsn,
            &binding.table,
            bbox,
            binding.filter.as_ref(),
            style.feature_zoom.as_ref().map(|r| (r, tile.z)),
        )
        .await
    } else {
        sources::postgis_geojson(
            dsn,
            l.cfg
                .table
                .as_ref()
                .ok_or_else(|| bad("missing vector table"))?,
            l.cfg
                .geometry_column
                .as_ref()
                .ok_or_else(|| bad("missing vector geometry column"))?,
            bbox,
        )
        .await
    }
    .map_err(fail)?;
    tokio::task::spawn_blocking(move || {
        let _permit = source_permit;
        Ok(Arc::new(Scene::new(j)?))
    })
    .await
    .map_err(|e| fail(e.into()))?
    .map_err(fail)
}
struct Prepared {
    id: String,
    priority: i32,
    opacity: f32,
    style: Style,
    features: CollectedFeatures,
    marker: Option<(MarkerLayout, Arc<Asset>)>,
}
/// Flush before a visible non-road layer, so explicit layer order and
/// grade-separated roads are preserved. Opacity != 1 is kept independent.
async fn flush_roads(
    s: &Shared,
    network: &mut RoadNetworkMesh,
    rgba: &mut [u8],
    gpu: bool,
) -> ApiResult<()> {
    if network.is_empty() {
        return Ok(());
    }
    let permit = s
        .permits
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| bad("road renderer closed"))?;
    let network = std::mem::take(network);
    let dev = s.gpu.clone();
    let buf = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let _permit = permit;
        let vertices = network.finish();
        if gpu {
            dev.context("GPU unavailable")?
                .lock()
                .map_err(|_| anyhow::anyhow!("GPU mutex poisoned"))?
                .render(&vertices)
        } else {
            Ok(cpu(&vertices))
        }
    })
    .await
    .map_err(|e| fail(e.into()))?
    .map_err(fail)?;
    shared_overlay::composite_rgba(rgba, &buf, 1.);
    Ok(())
}
/// Caller owns one of the bounded WMS admission slots (direct XYZ or one WMS
/// request). Per-layer base work still goes through the normal render permits.
pub(super) async fn shared_tile(
    s: &Shared,
    tile: Tile,
    ids: &[String],
    opt: &SharedOptions,
    gpu: bool,
) -> ApiResult<image::RgbaImage> {
    let indices = indices(s, ids)?;
    if indices.len() != opt.priorities.len() {
        return Err(bad("invalid shared layer count"));
    }
    let mut rgba = vec![0; SIZE as usize * SIZE as usize * 4];
    let mut prepared = Vec::new();
    let mut roads = RoadNetworkMesh::default();
    let mut remaining = MAX_SHARED_FEATURES;
    for (idx, priority) in indices.into_iter().zip(&opt.priorities) {
        let l = &s.layers[idx];
        let cfg = &l.cfg;
        if cfg.opacity == 0. || tile.z < cfg.min_zoom || tile.z > cfg.max_zoom {
            continue;
        }
        let bytes = if matches!(cfg.kind, Kind::Raster | Kind::Hillshade) {
            flush_roads(s, &mut roads, &mut rgba, gpu).await?;
            Some(s.tile_wait(idx, tile, gpu).await?)
        } else {
            let style = cfg.style.clone();
            let scene = prepare_scene(s, idx, tile, &style).await?;
            let marker = if let Some(m) = &style.point_asset {
                let store = s.patterns.clone();
                let id = m.asset_id.clone();
                let a = tokio::task::spawn_blocking(move || store.get(&id))
                    .await
                    .map_err(|e| fail(e.into()))?
                    .map_err(|_| bad("shared point image asset missing or store disabled"))?;
                Some((MarkerLayout::new(m, &a.pixels).map_err(fail)?, a))
            } else {
                None
            };
            // Collect the bounded candidates while this one complete source is
            // available. The retained overlay state contains no Arc<Scene>, so
            // dynamic source geometry is released after each base pass. Keep
            // global semaphore admission and never acquire recursively.
            let candidate_permit = s
                .permits
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| bad("shared overlay renderer closed"))?;
            let candidate_scene = scene.clone();
            let candidate_style = style.clone();
            let candidate_marker = marker.as_ref().map(|(layout, _)| layout.clone());
            let features = tokio::task::spawn_blocking(move || {
                let _permit = candidate_permit;
                CollectedFeatures::collect(
                    &candidate_scene,
                    tile,
                    &candidate_style,
                    candidate_marker.as_ref(),
                    remaining,
                )
            })
            .await
            .map_err(|e| fail(e.into()))?
            .map_err(fail)?;
            // Prepare once, reuse same complete source for both geometry and
            // overlay. No duplicate dynamic SQL; independent tile cache stays untouched.
            let mut base = style.clone();
            base.label = None;
            base.point_asset = None;
            base.civil_symbols = false;
            base.point_declutter = None;
            base.point[3] = 0.;
            base.radius = 0.;
            if let Some(r) = &mut base.generalization {
                r.point_cell_px = 0.;
            }
            if !features.is_empty() {
                if prepared.len() >= MAX_SHARED_OVERLAY_LAYERS {
                    return Err(bad(
                        "shared tile exceeds 16 layers with symbol/label candidates",
                    ));
                }
                remaining -= features.len();
                prepared.push(Prepared {
                    id: cfg.id.clone(),
                    priority: *priority,
                    opacity: cfg.opacity,
                    style,
                    features,
                    marker,
                });
            }
            if cfg.opacity == 1. && RoadNetworkMesh::can_group(&scene, &base) {
                let permit = s
                    .permits
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| bad("road renderer closed"))?;
                let mut network = std::mem::take(&mut roads);
                roads = tokio::task::spawn_blocking(move || -> Result<RoadNetworkMesh> {
                    let _permit = permit;
                    network.append_scene(&scene, tile, &base)?;
                    Ok(network)
                })
                .await
                .map_err(|e| fail(e.into()))?
                .map_err(fail)?;
                None
            } else {
                flush_roads(s, &mut roads, &mut rgba, gpu).await?;
                Some(
                    s.tile_admitted(idx, tile, Some(base), gpu, true, Some(scene))
                        .await?,
                )
            }
        };
        let Some(bytes) = bytes else {
            continue;
        };
        let layer = image::load_from_memory(bytes.as_ref())
            .map_err(|e| fail(e.into()))?
            .to_rgba8();
        if layer.dimensions() != (SIZE, SIZE) {
            return Err(bad("source tile has wrong dimensions"));
        }
        shared_overlay::composite_rgba(&mut rgba, layer.as_raw(), cfg.opacity);
    }
    flush_roads(s, &mut roads, &mut rgba, gpu).await?;
    let buffer = opt.buffer;
    let overlay_permit = s
        .permits
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| bad("shared overlay renderer closed"))?;
    tokio::task::spawn_blocking(move || -> Result<image::RgbaImage> {
        let _permit = overlay_permit;
        let collected: Vec<_> = prepared
            .iter_mut()
            .map(|p| std::mem::take(&mut p.features))
            .collect();
        let layers: Vec<_> = prepared
            .iter()
            .map(|p| OverlayPaint {
                id: &p.id,
                priority: p.priority,
                opacity: p.opacity,
                style: &p.style,
                marker: p
                    .marker
                    .as_ref()
                    .map(|(layout, asset)| (layout, &asset.pixels)),
            })
            .collect();
        shared_overlay::paint_collected(&layers, collected, tile, buffer, &mut rgba)?;
        image::RgbaImage::from_raw(SIZE, SIZE, rgba).context("shared tile dimensions")
    })
    .await
    .map_err(|e| fail(e.into()))?
    .map_err(fail)
}

pub(super) async fn composite_xyz(
    State(s): State<Shared>,
    AxPath((z, x, y)): AxPath<(u8, u32, String)>,
    Query(q): Query<CompositeQuery>,
) -> ApiResult<Response> {
    let y = y
        .strip_suffix(".png")
        .ok_or_else(|| bad("tile must end with .png"))?
        .parse::<u32>()
        .map_err(bad)?;
    let tile = Tile::new(z, x, y).map_err(bad)?;
    let ids = q
        .layers
        .split(',')
        .map(|s| s.trim().to_owned())
        .collect::<Vec<_>>();
    let opts = SharedOptions::parse(ids.len(), q.buffer.as_deref(), q.priorities.as_deref())
        .map_err(bad)?;
    indices(&s, &ids)?;
    let gpu = s.use_gpu(q.renderer.as_deref())?;
    let _admission = s.wms_permits.clone().try_acquire_owned().map_err(|_| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "shared renderer busy; retry".into(),
        )
    })?;
    let img = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        shared_tile(&s, tile, &ids, &opts, gpu),
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::GATEWAY_TIMEOUT,
            "shared rendering time limit".into(),
        )
    })??;
    let bytes = tokio::task::spawn_blocking(move || png(img.as_raw()))
        .await
        .map_err(|e| fail(e.into()))?
        .map_err(fail)?;
    let mut resp = image_response(bytes);
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_validate() {
        assert!(SharedOptions::parse(32, None, None).is_ok());
        assert!(SharedOptions::parse(33, None, None).is_err());
        assert!(SharedOptions::parse(2, Some("nan"), None).is_err());
        assert!(SharedOptions::parse(2, None, Some("1")).is_err());
        assert_eq!(
            SharedOptions::parse(2, Some("5"), Some("0,10"))
                .unwrap()
                .priorities,
            [0, 10]
        );
    }
}
