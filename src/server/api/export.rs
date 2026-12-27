//! Bounded streaming XYZ export. Each ZIP member is one real PNG rendered by
//! App::tile; individual layers retain their configured/override styles.
//! Optional shared mode archives just the composited PNG, never independent layers.
use super::{bad, composite, ApiError, ApiResult, Kind, Shared};
use axum::{
    body::{Body, Bytes},
    extract::{Form, State},
    http::{header, StatusCode},
    response::Response,
    Json,
};
use futures_util::stream;
use map_tile_render_gpu::{
    geometry::Style,
    tile::{Tile, MAX_ZOOM, ORIGIN},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, convert::Infallible, time::Duration};
use tokio::{
    sync::mpsc::{self, Sender},
    time::{sleep, timeout_at, Instant},
};

const MAX_TILES: u64 = 4096;
const MAX_LAYERS: usize = 16;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAX_SECONDS: u64 = 300;
const MAX_REQUEST_BYTES: usize = 32 * 1024;
const ZIP_RESERVE: u64 = 1024 * 1024;
const FINALIZE_SECONDS: u64 = 15;
const MAX_FAILURE_DETAILS: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct TileRange {
    x_min: u32,
    x_max: u32,
    y_min: u32,
    y_max: u32,
}
impl TileRange {
    fn validate(self, z: u8) -> ApiResult<u64> {
        if self.x_min > self.x_max || self.y_min > self.y_max {
            return Err(bad("tile range must be ordered"));
        }
        Tile::new(z, self.x_min, self.y_min).map_err(bad)?;
        Tile::new(z, self.x_max, self.y_max).map_err(bad)?;
        Ok((u64::from(self.x_max) - u64::from(self.x_min) + 1)
            * (u64::from(self.y_max) - u64::from(self.y_min) + 1))
    }
    fn bounds(self, z: u8) -> [f64; 4] {
        let span = 2. * ORIGIN / (1u32 << z) as f64;
        [
            -ORIGIN + self.x_min as f64 * span,
            ORIGIN - (self.y_max + 1) as f64 * span,
            -ORIGIN + (self.x_max + 1) as f64 * span,
            ORIGIN - self.y_min as f64 * span,
        ]
    }
    fn from_bbox(z: u8, bbox: [f64; 4]) -> ApiResult<Self> {
        if z > MAX_ZOOM {
            return Err(bad("unsupported zoom"));
        }
        let [w, s, e, n] = bbox;
        if !bbox
            .iter()
            .all(|v| v.is_finite() && v.abs() <= ORIGIN + 0.001)
            || w >= e
            || s >= n
        {
            return Err(bad("bbox must be ordered and inside EPSG:3857"));
        }
        let count = 1u32 << z;
        let span = 2. * ORIGIN / f64::from(count);
        let index = |v: f64| v.clamp(0., f64::from(count - 1)) as u32;
        let x_min = index(((w + ORIGIN) / span).floor());
        let y_min = index(((ORIGIN - n) / span).floor());
        Ok(Self {
            x_min,
            x_max: index((((e + ORIGIN) / span).ceil() - 1.).max(f64::from(x_min))),
            y_min,
            y_max: index((((ORIGIN - s) / span).ceil() - 1.).max(f64::from(y_min))),
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LayerRequest {
    id: String,
    #[serde(default)]
    style: Option<Style>,
    #[serde(default)]
    opacity: Option<f32>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    zoom: u8,
    tile_range: TileRange,
    #[serde(default)]
    bbox: Option<[f64; 4]>,
    layers: Vec<LayerRequest>,
    #[serde(default)]
    renderer: Option<String>,
    #[serde(default)]
    shared_declutter: Option<SharedExport>,
}
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SharedExport {
    buffer: f64,
    priorities: Option<Vec<i32>>,
}
impl Default for SharedExport {
    fn default() -> Self {
        Self {
            buffer: 4.,
            priorities: None,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportForm {
    request: String,
}

struct Plan {
    zoom: u8,
    range: TileRange,
    bbox: Option<[f64; 4]>,
    layers: Vec<(usize, LayerRequest)>,
    gpu: bool,
    expected: u64,
    shared: Option<composite::SharedOptions>,
}
fn plan(app: &Shared, req: ExportRequest) -> ApiResult<Plan> {
    let count = req.tile_range.validate(req.zoom)?;
    if let Some(bbox) = req.bbox {
        // Exact bbox and index range must describe the same tiles. A tolerance
        // only applies to the Earth's numerical outer boundary.
        if TileRange::from_bbox(req.zoom, bbox)? != req.tile_range {
            return Err(bad("tile_range does not match bbox at requested zoom"));
        }
    }
    let max_layers = if req.shared_declutter.is_some() {
        composite::MAX_SHARED_LAYERS
    } else {
        MAX_LAYERS
    };
    if req.layers.is_empty() || req.layers.len() > max_layers {
        return Err(bad(format!(
            "export requires 1..{max_layers} configured layers"
        )));
    }
    let work_expected = count
        .checked_mul(req.layers.len() as u64)
        .ok_or_else(|| bad("tile count overflow"))?;
    if work_expected > MAX_TILES {
        return Err(bad(format!(
            "export exceeds {MAX_TILES} layer-tiles; split the region or reduce zoom"
        )));
    }
    let shared = if let Some(opt) = req.shared_declutter {
        let priorities = opt
            .priorities
            .map(|v| v.iter().map(i32::to_string).collect::<Vec<_>>().join(","));
        Some(
            composite::SharedOptions::parse(
                req.layers.len(),
                Some(&opt.buffer.to_string()),
                priorities.as_deref(),
            )
            .map_err(bad)?,
        )
    } else {
        None
    };
    let mut ids = HashSet::new();
    let mut layers = Vec::new();
    for layer in req.layers {
        // The configured catalogue also validates IDs, but enforce archive
        // member naming here independently so no path can be injected.
        if layer.id.is_empty()
            || layer.id.len() > 80
            || !layer
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !ids.insert(layer.id.clone())
        {
            return Err(bad("invalid or duplicate layer id"));
        }
        let idx = *app.ids.get(&layer.id).ok_or_else(|| bad("unknown layer"))?;
        let cfg = &app.layers[idx].cfg;
        if shared.is_none()
            && (req.zoom < cfg.min_zoom
                || req.zoom > cfg.max_zoom
                || !cfg
                    .scale_range()
                    .includes(super::scale_visibility::xyz(req.zoom)))
        {
            return Err(bad(
                "layer unavailable at requested zoom or scale denominator",
            ));
        }
        if layer
            .opacity
            .is_some_and(|v| !v.is_finite() || !(0. ..=1.).contains(&v))
        {
            return Err(bad("layer opacity must be 0..1"));
        }
        if shared.is_some() && (layer.style.is_some() || layer.opacity.is_some()) {
            return Err(bad(
                "shared export uses configured styles and opacity; remove per-layer overrides",
            ));
        }
        if let Some(style) = &layer.style {
            if matches!(cfg.kind, Kind::Raster | Kind::Hillshade) {
                return Err(bad("style overrides apply only to vector layers"));
            }
            style.validate().map_err(bad)?;
        }
        layers.push((idx, layer));
    }
    Ok(Plan {
        zoom: req.zoom,
        range: req.tile_range,
        bbox: req.bbox,
        layers,
        gpu: app.use_gpu(req.renderer.as_deref())?,
        expected: if shared.is_some() {
            count
        } else {
            work_expected
        },
        shared,
    })
}

pub async fn capabilities() -> Json<Value> {
    Json(json!({
        "format":"zip",
        "max_tiles":MAX_TILES,
        "max_layers":MAX_LAYERS,
        "max_bytes":MAX_BYTES,
        "max_seconds":MAX_SECONDS,
        "max_concurrent":1,
        "partial_manifest":true,
        "shared_composite":true,
        "max_shared_layers":composite::MAX_SHARED_LAYERS
    }))
}
pub async fn download_json(
    State(app): State<Shared>,
    Json(req): Json<ExportRequest>,
) -> ApiResult<Response<Body>> {
    download(app, req)
}
pub async fn download_form(
    State(app): State<Shared>,
    Form(form): Form<ExportForm>,
) -> ApiResult<Response<Body>> {
    if form.request.len() > MAX_REQUEST_BYTES {
        return Err(bad("export request too large"));
    }
    let req = serde_json::from_str(&form.request).map_err(bad)?;
    download(app, req)
}
fn download(app: Shared, req: ExportRequest) -> ApiResult<Response<Body>> {
    let plan = plan(&app, req)?;
    let permit = app
        .export_permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "another tile export is active; retry".into(),
            )
        })?;
    let (tx, rx) = mpsc::channel::<Bytes>(2);
    let z = plan.zoom;
    let prefix = if plan.shared.is_some() {
        "xyz-composite"
    } else {
        "xyz"
    };
    let admission = super::admission::retain();
    tokio::spawn(super::observability::inherited(async move {
        let _admission = admission;
        let _permit = permit;
        let stage=super::observability::Stage::start("xyz_export");
        run_export(app, plan, tx).await;
        stage.finish("finished");
    }));
    let body = Body::from_stream(stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|bytes| (Ok::<Bytes, Infallible>(bytes), rx))
    }));
    Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{prefix}-z{z}.zip\""),
        )
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Export-Manifest", "manifest.json")
        .body(body)
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not start export".into(),
            )
        })
}

// ZIP32 STORE entries: PNG is already compressed. Each complete member is
// queued as one chunk; central-directory metadata is the only retained state.
#[derive(Debug)]
struct Entry {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}
#[derive(Default)]
struct Zip {
    offset: u32,
    entries: Vec<Entry>,
}
fn u16le(out: &mut Vec<u8>, value: u16) {
    out.extend(value.to_le_bytes());
}
fn u32le(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}
impl Zip {
    fn member(&self, name: String, data: &[u8]) -> (Entry, Bytes) {
        let crc = crc32fast::hash(data);
        let size = u32::try_from(data.len()).expect("bounded archive member");
        let entry = Entry {
            name,
            crc,
            size,
            offset: self.offset,
        };
        let mut bytes = Vec::with_capacity(30 + entry.name.len() + data.len());
        u32le(&mut bytes, 0x04034b50);
        u16le(&mut bytes, 20); // ZIP 2.0
        u16le(&mut bytes, 0x0800); // UTF-8 names
        u16le(&mut bytes, 0); // STORE
        u16le(&mut bytes, 0); // DOS time
        u16le(&mut bytes, 0x21); // 1980-01-01
        u32le(&mut bytes, crc);
        u32le(&mut bytes, size);
        u32le(&mut bytes, size);
        u16le(&mut bytes, entry.name.len() as u16);
        u16le(&mut bytes, 0);
        bytes.extend(entry.name.as_bytes());
        bytes.extend(data);
        (entry, Bytes::from(bytes))
    }
    fn commit(&mut self, entry: Entry) {
        self.offset += 30 + entry.name.len() as u32 + entry.size;
        self.entries.push(entry);
    }
    fn finish(&self) -> Bytes {
        let mut directory = Vec::new();
        for entry in &self.entries {
            u32le(&mut directory, 0x02014b50);
            u16le(&mut directory, 20);
            u16le(&mut directory, 20);
            u16le(&mut directory, 0x0800);
            u16le(&mut directory, 0);
            u16le(&mut directory, 0);
            u16le(&mut directory, 0x21);
            u32le(&mut directory, entry.crc);
            u32le(&mut directory, entry.size);
            u32le(&mut directory, entry.size);
            u16le(&mut directory, entry.name.len() as u16);
            u16le(&mut directory, 0);
            u16le(&mut directory, 0);
            u16le(&mut directory, 0);
            u16le(&mut directory, 0);
            u32le(&mut directory, 0);
            u32le(&mut directory, entry.offset);
            directory.extend(entry.name.as_bytes());
        }
        let size = directory.len() as u32;
        let count = self.entries.len() as u16;
        u32le(&mut directory, 0x06054b50);
        u16le(&mut directory, 0);
        u16le(&mut directory, 0);
        u16le(&mut directory, count);
        u16le(&mut directory, count);
        u32le(&mut directory, size);
        u32le(&mut directory, self.offset);
        u16le(&mut directory, 0);
        Bytes::from(directory)
    }
}
enum Render {
    Data(std::sync::Arc<Vec<u8>>, Option<bool>),
    Failed(String),
    Deadline,
    Disconnected,
}
async fn render(
    app: &Shared,
    idx: usize,
    tile: Tile,
    style: Option<Style>,
    gpu: bool,
    tx: &Sender<Bytes>,
    deadline: Instant,
) -> Render {
    // A busy renderer is retried briefly; ordinary map requests still share
    // App::tile's bounded permit pool. Disconnect cancels awaiting work;
    // a running spawn_blocking render owns its existing permit until finished.
    for attempt in 0..6 {
        let result = tokio::select! {
            biased;
            _ = tx.closed() => return Render::Disconnected,
            value = timeout_at(deadline, app.tile(idx, tile, style.clone(), gpu)) => value,
        };
        match result {
            Err(_) => return Render::Deadline,
            Ok(Ok(data)) => return Render::Data(data, None),
            Ok(Err(err)) if err.0 == StatusCode::SERVICE_UNAVAILABLE && err.2.is_none() && attempt < 5 => {
                tokio::select! {
                    _ = tx.closed() => return Render::Disconnected,
                    result = timeout_at(deadline, sleep(Duration::from_millis(30 << attempt))) => {
                        if result.is_err() { return Render::Deadline; }
                    }
                }
            }
            Ok(Err(err)) => return Render::Failed(err.1),
        }
    }
    Render::Failed("renderer busy".into())
}

async fn render_composite(
    app: &Shared,
    tile: Tile,
    ids: &[String],
    opt: &composite::SharedOptions,
    gpu: bool,
    tx: &Sender<Bytes>,
    deadline: Instant,
) -> Render {
    // Composite work uses the same bounded admission as shared XYZ/WMS.
    let result = tokio::select! {
        biased;
        _ = tx.closed() => return Render::Disconnected,
        value = timeout_at(deadline, composite::saved_composite_png(app, tile, ids, opt, gpu)) => value,
    };
    match result {
        Err(_) => Render::Deadline,
        Ok(Ok((data, hit))) => Render::Data(data, Some(hit)),
        Ok(Err(err)) => Render::Failed(err.1),
    }
}

async fn run_export(app: Shared, plan: Plan, tx: Sender<Bytes>) {
    let deadline = Instant::now() + Duration::from_secs(MAX_SECONDS);
    let mut zip = Zip::default();
    let mut written = 0u64;
    let mut failed = 0u64;
    let mut composite_cache_hits = 0u64;
    let mut composite_cache_rendered = 0u64;
    let mut failures = Vec::new();
    let mut stop: Option<&str> = None;
    let shared_ids: Vec<String> = plan.layers.iter().map(|(_, l)| l.id.clone()).collect();
    let targets: Vec<Option<&(usize, LayerRequest)>> = if plan.shared.is_some() {
        vec![None]
    } else {
        plan.layers.iter().map(Some).collect()
    };
    'layers: for target in targets {
        for x in plan.range.x_min..=plan.range.x_max {
            for y in plan.range.y_min..=plan.range.y_max {
                if Instant::now() >= deadline {
                    stop = Some("duration_limit");
                    break 'layers;
                }
                let tile = Tile::new(plan.zoom, x, y).expect("validated tile");
                let part = target.map_or("composite", |(_, layer)| layer.id.as_str());
                let path = format!("{}/{}/{}/{}.png", part, plan.zoom, x, y);
                let result = if let Some((idx, layer)) = target {
                    render(
                        &app,
                        *idx,
                        tile,
                        layer.style.clone(),
                        plan.gpu,
                        &tx,
                        deadline,
                    )
                    .await
                } else {
                    render_composite(
                        &app,
                        tile,
                        &shared_ids,
                        plan.shared.as_ref().expect("validated shared plan"),
                        plan.gpu,
                        &tx,
                        deadline,
                    )
                    .await
                };
                match result {
                    Render::Disconnected => return,
                    Render::Deadline => {
                        stop = Some("duration_limit");
                        break 'layers;
                    }
                    Render::Failed(message) => {
                        failed += 1;
                        if failures.len() < MAX_FAILURE_DETAILS {
                            failures.push(json!({"path":path,"error":message.chars().take(200).collect::<String>()}));
                        }
                    }
                    Render::Data(data, shared_cache_hit) => {
                        if u64::from(zip.offset) + data.len() as u64 + 30 + path.len() as u64
                            > MAX_BYTES - ZIP_RESERVE
                        {
                            stop = Some("archive_size_limit");
                            break 'layers;
                        }
                        let (entry, bytes) = zip.member(path, &data);
                        match timeout_at(deadline, tx.send(bytes)).await {
                            Ok(Ok(())) => {
                                zip.commit(entry);
                                written += 1;
                                match shared_cache_hit {
                                    Some(true) => composite_cache_hits += 1,
                                    Some(false) => composite_cache_rendered += 1,
                                    None => {}
                                }
                            }
                            Ok(Err(_)) => return,
                            Err(_) => {
                                stop = Some("duration_limit");
                                break 'layers;
                            }
                        }
                    }
                }
            }
        }
    }
    let complete = written == plan.expected && failed == 0 && stop.is_none();
    let skipped = plan.expected.saturating_sub(written + failed);
    let layers: Vec<Value> = plan
        .layers
        .iter()
        .map(|(idx, l)| {
            let cfg = &app.layers[*idx].cfg;
            json!({
                "id": l.id,
                "title": cfg.title.chars().take(200).collect::<String>(),
                "style": if matches!(cfg.kind, Kind::Raster | Kind::Hillshade) { None }
                    else { Some(l.style.clone().unwrap_or_else(|| cfg.style.clone())) },
                "opacity": l.opacity.unwrap_or(cfg.opacity),
                "blend_mode": cfg.blend_mode
            })
        })
        .collect();
    let mut manifest = json!({
        "format": if plan.shared.is_some() { "xyz-composite-archive-v1" } else { "xyz-tile-archive-v1" },
        "project": app.project_slug,
        "attribution": app.attribution,
        "crs": "EPSG:3857",
        "zoom": plan.zoom,
        "tile_size": 256,
        "tile_range": plan.range,
        "requested_bbox": plan.bbox,
        "tile_bounds": plan.range.bounds(plan.zoom),
        "layers": layers,
        "renderer": if plan.gpu {"gpu"} else {"cpu"},
        "expected_tiles": plan.expected,
        "written_tiles": written,
        "failed_tiles": failed,
        "skipped_tiles": skipped,
        "complete": complete,
        "stop_reason": stop.or(if failed > 0 { Some("render_errors") } else { None }),
        "failure_details": failures,
        "failure_details_truncated": failed as usize > MAX_FAILURE_DETAILS,
        "tile_path": if plan.shared.is_some() { "composite/{z}/{x}/{y}.png" } else { "{layer}/{z}/{x}/{y}.png" },
        "layer_opacity": if plan.shared.is_some() { "composited configured opacity" } else { "metadata only; archive contains individual uncomposited PNG tiles" },
        "layer_blend_mode": if plan.shared.is_some() { "composited configured blend mode" } else { "metadata only; independent PNGs have no backdrop" },
        "shared_declutter": plan.shared.as_ref().map(|v| json!({"buffer":v.buffer,"priorities":v.priorities}))
    });
    if plan.shared.is_none() {
        manifest.as_object_mut().unwrap().remove("shared_declutter");
    } else {
        // Count only successfully archived composite PNG members.
        manifest["composite_cache"] = json!({
            "hits": composite_cache_hits,
            "rendered": composite_cache_rendered
        });
    }
    let data = serde_json::to_vec_pretty(&manifest).expect("serializable manifest");
    let (entry, bytes) = zip.member("manifest.json".into(), &data);
    // A small grace period closes a well-formed partial ZIP after the render
    // budget expires. A stalled/disconnected client cannot retain the permit.
    let finish_deadline = Instant::now() + Duration::from_secs(FINALIZE_SECONDS);
    match timeout_at(finish_deadline, tx.send(bytes)).await {
        Ok(Ok(())) => zip.commit(entry),
        _ => return,
    }
    let _ = timeout_at(finish_deadline, tx.send(zip.finish())).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zip_offsets_and_crc() {
        let mut zip = Zip::default();
        let (entry, chunk) = zip.member("layer/0/0/0.png".into(), b"test");
        assert_eq!(&chunk[..4], &[0x50, 0x4b, 3, 4]);
        assert_eq!(entry.crc, crc32fast::hash(b"test"));
        zip.commit(entry);
        let (entry, second) = zip.member("manifest.json".into(), b"{}");
        assert_eq!(entry.offset as usize, chunk.len());
        zip.commit(entry);
        assert_eq!(zip.offset as usize, chunk.len() + second.len());
        let directory = zip.finish();
        assert_eq!(&directory[..4], &[0x50, 0x4b, 1, 2]);
        assert_eq!(
            &directory[directory.len() - 22..directory.len() - 18],
            &[0x50, 0x4b, 5, 6]
        );
    }
    #[test]
    fn invalid_ranges_and_bbox() {
        assert!(TileRange {
            x_min: 1,
            x_max: 0,
            y_min: 0,
            y_max: 0
        }
        .validate(1)
        .is_err());
        assert!(TileRange {
            x_min: 0,
            x_max: 2,
            y_min: 0,
            y_max: 0
        }
        .validate(1)
        .is_err());
        assert!(TileRange::from_bbox(1, [0., 0., 0., 1.]).is_err());
        assert!(TileRange::from_bbox(1, [-ORIGIN, -ORIGIN, ORIGIN, ORIGIN]).is_ok());
        let range = TileRange::from_bbox(1, [-ORIGIN, 0., 0., ORIGIN])
            .ok()
            .unwrap();
        assert_eq!(
            range,
            TileRange {
                x_min: 0,
                x_max: 0,
                y_min: 0,
                y_max: 0
            }
        );
    }
}
