//! Explicit composite XYZ/WMS mode; independent per-layer routes unchanged.
use super::*;
use super::diagnostics::{self,SourceRenderFailure};
use map_tile_render_gpu::source_failure::{SourceFailure,SourceFailureKind};
use futures_util::{stream, StreamExt};
use map_tile_render_gpu::{
    geometry::{RoadNetworkMesh, Vertex},
    gpu::{cpu_viewport, png_viewport},
    marker::MarkerLayout,
    pattern::Asset,
    shared_overlay::{
        self, CollectedFeatures, OverlayPaint, MAX_SHARED_FEATURES, MAX_SHARED_OVERLAY_LAYERS,
    },
    spatial_mask::Coverage,
};
use serde::Deserialize;
use std::collections::BTreeSet;

// Independent base layers need no shared collision state. Keep the existing
// WMS total-layer limit and a separate strict eight participating-layer cap.
pub(super) const MAX_SHARED_LAYERS: usize = 32;
// The configured map supports up to 128 leaves. Preview requests use bounded
// JSON rather than an arbitrarily long query string; WMS/ZIP retain their
// existing independent 32-layer work limits.
pub(super) const MAX_COMPOSITE_LAYERS: usize = 128;
pub(super) const PREVIEW_BODY_BYTES: usize = 512 * 1024;
const MAX_PREVIEW_STYLE_BYTES: usize = 16 * 1024;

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
        Self::parse_limit(layer_count, buffer, priorities, MAX_SHARED_LAYERS)
    }
    fn parse_limit(
        layer_count: usize,
        buffer: Option<&str>,
        priorities: Option<&str>,
        limit: usize,
    ) -> Result<Self, &'static str> {
        if !(1..=limit).contains(&layer_count) {
            return Err("shared layer count exceeds supported limit");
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
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CompositePreview {
    layers: Vec<PreviewLayer>,
    renderer: Option<String>,
    buffer: Option<f64>,
    priorities: Option<Vec<i32>>,
    #[serde(default)] recover_sources:bool,
    #[serde(default)] fresh:bool,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewLayer {
    id: String,
    opacity: Option<f32>,
    blend_mode: Option<BlendMode>,
    style: Option<Style>,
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
async fn prepare_scene(s: &Shared, idx: usize, tile: Tile, style: &Style, meta_guard: Option<super::metatile::MetaGuard>,fresh:bool,memo:Option<&source_cache::FailureMemo>,group:Option<&source_cache::GroupBatch>) -> Result<(Arc<Scene>,Option<Arc<Scene>>),SourceRenderFailure> {
    let l = &s.layers[idx];
    if let Some(local) = &l.scene {
        return Ok((local.clone(),None));
    }
    // Keep an owned render permit across dynamic source fetch/scene decoding.
    // Dropping an HTTP request cannot release a still-running blocking parse.
    let source_permit = s
        .permits
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| bad("shared source renderer closed"))?;
    let bbox=source_cache::saved_composite_bbox(style,tile);
    let source_started=Instant::now();
    if l.dsn.is_some()&&super::tegola_live::selected(s)&&!fresh&&l.overlay.is_none(){
        let runtime=super::tegola_live::active(s).map_err(SourceRenderFailure::Fatal)?;
        let split=runtime.split_scene(s,idx,tile,bbox,style,memo.map(|m|m.tegola_memo())).await.map_err(|error|{
            let reason=error.to_string();
            let (status,code,message,retryable)=if reason.contains("does not cover this style search buffer")||reason.contains("no MVT source ancestor"){
                (StatusCode::UNPROCESSABLE_ENTITY,"tegola_coverage","Tegola geometry or label halo coverage is insufficient for this viewport",false)
            }else if reason.contains("physical anchor budget"){
                (StatusCode::UNPROCESSABLE_ENTITY,"tegola_feature_budget","Tegola request exceeded its bounded source key budget",false)
            }else if reason.contains("profile changed"){
                (StatusCode::UNPROCESSABLE_ENTITY,"tegola_style","Tegola split overlay style changed; recompile the saved binding",false)
            }else{
                (StatusCode::SERVICE_UNAVAILABLE,"tegola_source_unavailable","Tegola detail or overlay cache unavailable; retry or rebuild the saved generation",true)
            };
            SourceRenderFailure::Fatal(ApiErrorData::typed(status,message,code,retryable).at("tegola_source",Some(&l.cfg.id)))
        })?;
        if let Some(pair)=split{
            if let Some(m)=memo{let at=Instant::now();m.record_oldest_hit(at);m.record_deadline(at,Duration::from_secs(86400));}
            observability::layer_stage("vector_source",&l.cfg.id,idx,source_started.elapsed(),"tegola_split_overlay");
            return Ok(pair);
        }
    }
    let j = if let Some(settings)=&l.cfg.vector_mbtiles{
        let path=l.cfg.path.as_ref().ok_or_else(||bad("missing vector MBTiles path"))?;
        super::scene_cache::FetchedVector::plain(super::vector_mbtiles::fetch(path,settings,tile,bbox,style.feature_zoom.as_ref()).await.map_err(fail)?)
    }else{source_cache::fetch_vector_diagnostic_with_tile(s,idx,bbox,style.feature_zoom.as_ref().map(|r| (r, tile.z)),None,fresh,memo,Some(tile),group,Some(style)).await?};
    observability::layer_stage("vector_source",&l.cfg.id,idx,source_started.elapsed(),"ok");
    let decode=Instant::now();
    let overlay=l.overlay.clone();let cache=s.source_cache.clone();
    let result=tokio::task::spawn_blocking(move || -> Result<(Arc<Scene>,&'static str)> {
        let _permit = source_permit;
        let _meta_guard = meta_guard;
        if overlay.is_some(){Ok((Arc::new(super::merge_drawing_scene(Scene::new(j.into_json()?)?,overlay.as_ref())?),"bypass"))}
        else{cache.scenes.prepare(j,!fresh)}
    })
    .await
    .map_err(|e| fail(e.into()).at("scene_decode",Some(&l.cfg.id)))?;
    observability::layer_stage("scene_decode",&l.cfg.id,idx,decode.elapsed(),result.as_ref().map(|(_,status)|*status).unwrap_or("error"));
    result.map(|(scene,_)|(scene,None)).map_err(|e|{let kind=e.downcast_ref::<SourceFailure>().map(|f|f.0);let strict=fail(e).at("scene_decode",Some(&l.cfg.id));match kind{Some(kind)=>SourceRenderFailure::Recoverable{kind,source_idx:idx,strict},None=>SourceRenderFailure::Fatal(strict)}})
}
#[derive(Clone,Copy,Default)]
struct RecoveryMode{enabled:bool,fresh:bool,fresh_raster:bool,track_source_age:bool}
struct RenderOutcome{image:image::RgbaImage,report:Option<diagnostics::Report>,oldest_query_hit:Option<Instant>,source_deadline:Option<Instant>}
enum PendingSource{
    Ready(usize,i32,Option<(Arc<Scene>,Option<Arc<Scene>>)>,Option<(Arc<Vec<u8>>,Duration)>,Style,f32,BlendMode),
    Omitted{idx:usize,kind:SourceFailureKind,source_idx:usize},
}
fn layer_issue(s:&Shared,idx:usize,source_idx:usize,kind:SourceFailureKind)->diagnostics::LayerIssue{
    diagnostics::LayerIssue{layer_id:s.layers[idx].cfg.id.clone(),source_alias:s.layers[source_idx].catalog_leaf.as_ref().map(|b|b.source_id().to_owned()),code:kind,mask_source_id:(source_idx!=idx).then(||s.layers[source_idx].cfg.id.clone())}
}
struct Prepared {
    id: String,
    priority: i32,
    opacity: f32,
    blend_mode: BlendMode,
    style: Style,
    features: CollectedFeatures,
    marker: Option<(MarkerLayout, Arc<Asset>)>,
}
// Keep one ordered mesh up to the existing per-render vertex budget. Group
// opacity and raster/pattern coverage are separate compositing boundaries.
const BATCH_VERTICES: usize = 4_000_000;

// Optional bounded timing diagnostics for the CPU benchmark. Logs only
// timings/counts, never project/layer names, source paths or coordinates.
// No background profiling and no extra source reads.
use std::time::{Duration, Instant};
fn profile_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("MAP_CPU_PROFILE").as_deref() == Ok("1"))
}
fn ms(d: Duration) -> f64 { d.as_secs_f64() * 1000. }
#[derive(Default)]
struct Stages {
    cuda_trace:map_tile_render_gpu::cuda::CudaTrace,
    // Every expanded blocking job retains this shared slot even if an HTTP
    // deadline/cancellation drops the async request before the job returns.
    meta_guard: Option<super::metatile::MetaGuard>,
    source_wait: Duration,
    raster_source: Duration,
    raster_wait: Duration,
    prefetched_rasters: usize,
    candidate_collect: Duration,
    geometry: Duration,
    base_raster: Duration,
    isolated: Duration,
    decode_blend: Duration,
    overlay: Duration,
}
impl Stages {
    fn report(&self, total: Duration, painted: usize) {
        tracing::info!(target: "map_tile_render_gpu::composite",
            source_wait_ms=ms(self.source_wait), raster_source_ms=ms(self.raster_source),
            raster_wait_ms=ms(self.raster_wait), prefetched_rasters=self.prefetched_rasters,
            candidate_ms=ms(self.candidate_collect), geometry_ms=ms(self.geometry),
            base_raster_ms=ms(self.base_raster), isolated_ms=ms(self.isolated),
            decode_blend_ms=ms(self.decode_blend), overlay_ms=ms(self.overlay),
            total_ms=ms(total), painted, "CPU_COMPOSITE_PROFILE"
        );
    }
    fn detailed_report(&self, total: Duration, painted: usize, backend: &str, omitted: usize, requested: usize) {
        tracing::debug!(target: observability::TARGET, request_id=observability::request_id(),
            backend, source_wait_ms=ms(self.source_wait), raster_source_ms=ms(self.raster_source),
            raster_wait_ms=ms(self.raster_wait), prefetched_rasters=self.prefetched_rasters,
            candidate_ms=ms(self.candidate_collect),geometry_ms=ms(self.geometry),
            rasterize_ms=ms(self.base_raster),isolated_ms=ms(self.isolated),
            blend_ms=ms(self.decode_blend),labels_symbols_ms=ms(self.overlay),
            duration_ms=ms(total),painted,omitted,requested,"composite_stages");
    }
}


async fn flush_vertices(
    s: &Shared,
    batch: &mut Vec<Vertex>,
    rgba: &mut [u8],
    gpu: bool,
    masks: &[Coverage],
    stages: &mut Stages,
    size: u32,
) -> ApiResult<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let started = Instant::now();
    let permit = s
        .permits
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| bad("composite renderer closed"))?;
    let vertices = std::mem::take(batch);
    let cuda_trace=stages.cuda_trace;
    let dev = s.gpu.clone();
    let masks = masks.to_vec();
    let meta_guard = stages.meta_guard.clone();
    let buf = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let _permit = permit;
        let _meta_guard = meta_guard;
        if gpu {
            dev.context("GPU unavailable")?
                .lock()
                .map_err(|_| anyhow::anyhow!("GPU mutex poisoned"))?
                .render_masked(&vertices, &masks,cuda_trace)
        } else if size == SIZE {
            Ok(cpu_masked(&vertices, &masks))
        } else {
            anyhow::ensure!(masks.is_empty(), "expanded CPU masks are unsupported");
            Ok(cpu_viewport(&vertices, size)?)
        }
    })
    .await
    .map_err(|e| fail(e.into()).at("base_raster",None))?
    .map_err(|e|fail(e).at("base_raster",None))?;
    shared_overlay::composite_rgba(rgba, &buf, 1.);
    stages.base_raster += started.elapsed();
    Ok(())
}

async fn append_vertices(
    s: &Shared,
    batch: &mut Vec<Vertex>,
    vertices: Vec<Vertex>,
    rgba: &mut [u8],
    gpu: bool,
    masks: &[Coverage],
    stages: &mut Stages,
    size: u32,
) -> ApiResult<()> {
    if batch.len().saturating_add(vertices.len()) > BATCH_VERTICES {
        flush_vertices(s, batch, rgba, gpu, masks, stages, size).await?;
    }
    if batch.is_empty() {
        *batch = vertices;
    } else {
        batch.extend(vertices);
    }
    Ok(())
}

async fn append_roads(
    s: &Shared,
    roads: &mut RoadNetworkMesh,
    batch: &mut Vec<Vertex>,
    rgba: &mut [u8],
    gpu: bool,
    masks: &[Coverage],
    stages: &mut Stages,
    size: u32,
) -> ApiResult<()> {
    if !roads.is_empty() {
        let started = Instant::now();
        let network = std::mem::take(roads);
        let permit = s
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| bad("road renderer closed"))?;
        let meta_guard=stages.meta_guard.clone();
        let vertices = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _meta_guard=meta_guard;
            network.finish()
        })
        .await
        .map_err(|e| fail(e.into()).at("road_finalize",None))?;
        stages.geometry += started.elapsed();
        append_vertices(s, batch, vertices, rgba, gpu, masks, stages, size).await?;
    }
    Ok(())
}

/// Group opacity and polygon patterns need isolated blending, but no
/// intermediate PNG encoding/decoding. Keep the same coverage algorithm.
async fn isolated_vector(
    s: &Shared,
    scene: Arc<Scene>,
    tile: Tile,
    mut style: Style,
    gpu: bool,
    mask_id: u32,
    masks: &[Coverage],
    meta_guard: Option<super::metatile::MetaGuard>,
) -> ApiResult<Vec<u8>> {
    let permit = s
        .permits
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| bad("composite renderer closed"))?;
    let dev = s.gpu.clone();
    let store = s.patterns.clone();
    let cuda_trace=map_tile_render_gpu::cuda::CudaTrace{request_id:observability::request_id(),z:tile.z,x:tile.x,y:tile.y};
    let masks = masks.to_vec();
    let dense_polygons=!gpu||s.backend=="cuda";
    tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let _permit = permit;
        let _meta_guard=meta_guard;
        let mut fill = None;
        if let Some(p) = &style.pattern {
            let asset = store.get(&p.asset_id)?;
            let coverage = scene.polygon_coverage_with_style(tile, &style)?;
            if !coverage.is_empty() {
                fill = Some(pattern::fill(tile, &cpu(&coverage), style.fill, p, &asset));
            }
            style.fill[3] = 0.;
        }
        let vertices = if dense_polygons{scene.vertices_masked_dense_polygons(tile,&style,mask_id)?}
                       else{scene.vertices_masked(tile,&style,mask_id)?};
        let rgba = if vertices.is_empty() {
            vec![0; tile.size() as usize * tile.size() as usize * 4]
        } else if gpu {
            dev.context("GPU unavailable")?
                .lock()
                .map_err(|_| anyhow::anyhow!("GPU mutex poisoned"))?
                .render_masked(&vertices, &masks,cuda_trace)?
        } else if tile.is_metatile() {
            anyhow::ensure!(masks.is_empty(), "expanded CPU masks are unsupported");
            cpu_viewport(&vertices, tile.size())?
        } else {
            cpu_masked(&vertices, &masks)
        };
        if let Some(mut fill) = fill {
            pattern::overlay(&mut fill, &rgba);
            Ok(fill)
        } else {
            Ok(rgba)
        }
    })
    .await
    .map_err(|e| fail(e.into()))?
    .map_err(fail)
}
// A prefetched source must progress independently while the previous mesh
// waits for its render permit. Pausing an in-flight future that owns a permit
// could deadlock concurrent WMS jobs. Abort on drop (including HTTP timeout).
struct SourceTask<T>(tokio::task::JoinHandle<ApiResult<T>>);
impl<T> SourceTask<T> {
    async fn join(mut self) -> ApiResult<T> {
        (&mut self.0).await.map_err(|e| fail(e.into()))?
    }
}
impl<T> Drop for SourceTask<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// Raster work already has the project-wide semaphore and time/temp budgets.
// On a CPU machine with at least four available workers, start it in the
// existing two-item ordered source buffer instead of waiting until paint.
// No new queue, cache policy, source path or GDAL option. Keep constrained
// public/demo and small CPU machines on the original serial path.
fn raster_prefetch_policy(gpu: bool, public_viewer: bool, cpus: usize, disabled: bool) -> bool {
    !gpu && !public_viewer && cpus >= 4 && !disabled
}
fn raster_prefetch_enabled(gpu: bool) -> bool {
    let available = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    // Respect an explicitly smaller CPU worker budget, too.
    let cpus = std::env::var("MAP_CPU_THREADS").ok().and_then(|v|v.parse::<usize>().ok())
        .filter(|n|*n>0).map_or(available, |n|n.min(available));
    raster_prefetch_policy(gpu, request_guard::public_viewer_enabled(), cpus,
        std::env::var("MAP_CPU_RASTER_PREFETCH").as_deref() == Ok("0"))
}

// The first expanded viewport supports physical raster/hillshade and
// native vector geometry/labels. Never silently substitute separate tiles
// for features whose buffer implementation is still native-size only.
fn validate_metatile_style(style: &Style, zoom:u8) -> ApiResult<()> {
    if style.spatial_mask.is_some() || style.pattern.is_some() || style.point_asset.is_some()
        || style.civil_symbols || (style.generalize && style.building_aggregation.as_ref().is_some_and(|r|r.active(zoom))) {
        return Err(bad("expanded CPU metatiles do not yet support spatial masks, image patterns, image/civil symbols or building aggregation"));
    }
    Ok(())
}
async fn raster_source(s: &Shared, idx: usize, tile: Tile, gpu: bool, scale: f64, fresh:bool) -> Result<Arc<Vec<u8>>,SourceRenderFailure> {
    if !tile.is_metatile() { return s.tile_wait_scale_diagnostic(idx,tile,gpu,scale,fresh).await; }
    // A native expanded GDAL warp at exactly the same world pixel scale,
    // including the existing hillshade halo. Never stitch per-tile PNGs.
    let layer=&s.layers[idx];
    let path=layer.cfg.path.as_ref().ok_or_else(||bad("missing raster source"))?;
    let _permit=s.permits.clone().acquire_owned().await.map_err(|_|bad("shared raster renderer closed"))?;
    let started=Instant::now();
    let data=match layer.cfg.kind {
        Kind::Raster=>if layer.cfg.raster_mbtiles.is_some(){raster_mbtiles::render(layer,tile,false).await.map(|v|v.0)}else{sources::raster_tile_with_display(path,tile.bounds(),tile.size(),layer.cfg.raster_display.as_ref(),fresh).await},
        Kind::Hillshade=>sources::hillshade_tile_fresh(path,tile.bounds(),tile.size(),
            &layer.cfg.hillshade.clone().unwrap_or_default(),fresh).await,
        _=>return Err(bad("not a raster source").into()),
    };
    observability::layer_stage("expanded_raster_source",&layer.cfg.id,idx,started.elapsed(),if data.is_ok(){"ok"}else{"error"});
    if let Err(ref error)=data {observability::source_failed(&layer.cfg.id,idx,observability::source_error(error));}
    Ok(Arc::new(data.map_err(|e|SourceRenderFailure::from_source(e,idx))?))
}

/// WMS caller owns a bounded admission slot. Its requested scale can differ
/// from XYZ, so this path intentionally does not use the saved composite PNG cache.
pub(super) async fn shared_tile_at_scale(
    s: &Shared,
    tile: Tile,
    ids: &[String],
    opt: &SharedOptions,
    gpu: bool,
    scale: f64,
) -> ApiResult<image::RgbaImage> {
    shared_tile_preview(s, tile, ids, opt, gpu, &HashMap::new(), scale, None).await
}

async fn shared_tile_preview(
    s: &Shared,
    tile: Tile,
    ids: &[String],
    opt: &SharedOptions,
    gpu: bool,
    overrides: &HashMap<usize, PreviewLayer>,
    scale: f64,
    meta_guard: Option<super::metatile::MetaGuard>,
) -> ApiResult<image::RgbaImage> {
    Ok(shared_tile_preview_outcome(s,tile,ids,opt,gpu,overrides,scale,meta_guard,RecoveryMode::default()).await?.image)
}
async fn shared_tile_preview_outcome(s:&Shared,tile:Tile,ids:&[String],opt:&SharedOptions,gpu:bool,
    overrides:&HashMap<usize,PreviewLayer>,scale:f64,meta_guard:Option<super::metatile::MetaGuard>,recovery:RecoveryMode)->ApiResult<RenderOutcome>{
    if recovery.enabled&&tile.is_metatile(){return Err(bad("partial preview is only supported for ordinary XYZ tiles"));}
    let indices = indices(s, ids)?;
    if indices.len() != opt.priorities.len() {
        return Err(bad("invalid shared layer count"));
    }
    if tile.is_metatile() && (gpu || meta_guard.is_none()) { return Err(bad("expanded viewport requires CPU and bounded admission")); }
    let profile_started = Instant::now();
    let mut stages = Stages {meta_guard:meta_guard.clone(),cuda_trace:map_tile_render_gpu::cuda::CudaTrace{request_id:observability::request_id(),z:tile.z,x:tile.x,y:tile.y}, ..Default::default()};
    let size = tile.size();
    let mut rgba = vec![0; size as usize * size as usize * 4];
    let mut prepared = Vec::new();
    let mut roads = RoadNetworkMesh::default();
    let mut batch = Vec::<Vertex>::new();
    let mut atlas = masks::MaskAtlas::default();
    let mut remaining = MAX_SHARED_FEATURES;
    let prefetch_rasters = raster_prefetch_enabled(gpu);
    // Preserve ordered compositing while allowing selective ordinary PostGIS
    // previews to use the available bounded source capacity. Other paths keep
    // their previous two-source window (WMS, rasters, masks, overlays, MBTiles).
    let requests = indices
        .into_iter()
        .zip(opt.priorities.iter().copied())
        .filter(|(idx, _)| {
            let cfg = &s.layers[*idx].cfg;
            overrides
                .get(idx)
                .and_then(|v| v.opacity)
                .unwrap_or(cfg.opacity)
                > 0.
                && tile.z >= cfg.min_zoom
                && tile.z <= cfg.max_zoom
                && cfg.scale_range().includes(scale)
        }).collect::<Vec<_>>();
    if tile.is_metatile(){
        // Validate the entire expanded request before any source can start a
        // query, raster warp or producer write. Tegola must use exactly one
        // natural physical key across this viewport and its style halo.
        for (idx,_) in &requests{
            let layer=&s.layers[*idx];
            let style=overrides.get(idx).and_then(|v|v.style.as_ref()).unwrap_or(&layer.cfg.style);
            if layer.cfg.vector_mbtiles.is_some(){return Err(bad("vector MBTiles requires native XYZ tiles; expanded metatiles are unsupported"));}
            validate_metatile_style(style,tile.z)?;
            if layer.dsn.is_some()&&super::tegola_live::selected(s){
                let runtime=super::tegola_live::active(s)?;
                runtime.preflight_metatile(s,*idx,tile,source_cache::saved_composite_bbox(style,tile),style)?;
            }
        }
    }
    if !super::tegola_live::selected(s) && !recovery.fresh && !super::admission::is_prefetch() && s.source_cache.parent.affects_render(s) && !s.source_cache.parent.background() {let _=tokio::time::timeout(std::time::Duration::from_secs(9),s.source_cache.parent.prefetch(s,tile,&requests)).await;}
    let requested=requests.len();let mut issues=Vec::new();
    let eligible=recovery.enabled&&!tile.is_metatile()&&!super::request_guard::public_viewer_enabled()
        && requests.iter().all(|(idx,_)|{
            let layer=&s.layers[*idx];
            let style=overrides.get(idx).and_then(|v|v.style.as_ref()).unwrap_or(&layer.cfg.style);
            layer.dsn.is_some()&&layer.overlay.is_none()&&layer.cfg.vector_mbtiles.is_none()&&style.spatial_mask.is_none()
        });
    let source_fanout=super::admission::source_fanout(tile.z,eligible).min(requested.max(1));
    tracing::debug!(target:observability::TARGET,request_id=observability::request_id(),source_fanout,requested,"composite_source_fanout");
    let memo=(recovery.enabled||recovery.track_source_age||super::tegola_live::selected(s)).then(||Arc::new(source_cache::FailureMemo::default()));
    // Compatible catalog-bound visible layers can share a native spatial
    // SELECT even without an authored group. Exact bbox, effective zoom
    // predicate, simplification and operator authority are part of the key.
    // Prefer authored groups, then largest savings. Cap retained unions to
    // three * 6 MiB of SQL payload; all other sources stay independent.
    let mut group_batches=HashMap::<usize,Arc<source_cache::GroupBatch>>::new();
    if !recovery.fresh&&!super::tegola_live::selected(s){
        let mut eligible=HashMap::<source_cache::GroupKey,Vec<usize>>::new();
        for (idx,_) in &requests{
            let l=&s.layers[*idx];
            let style=overrides.get(idx).and_then(|v|v.style.as_ref()).unwrap_or(&l.cfg.style);
            if style.spatial_mask.is_some()||source_cache::overview_bbox_threshold(style,tile.z,l.cfg.postgis_simplify_m).is_some(){continue;}
            let bounds=source_cache::saved_composite_bbox(style,tile);
            let zoom=style.feature_zoom.as_ref().map(|r|(r,tile.z));
            if let Some(key)=source_cache::GroupKey::for_layer(l,bounds,if s.source_cache.tight_bounds_enabled(){source_cache::tight_polygon_bounds(style,tile,bounds,l.cfg.postgis_simplify_m)}else{None},zoom,s.source_cache.auto_batch()){
                eligible.entry(key).or_default().push(*idx);
            }
        }
        let mut groups=Vec::new();
        for (key,members) in eligible{
            for chunk in members.chunks(8).filter(|v|v.len()>=2){groups.push((key.clone(),chunk.to_vec()));}
        }
        groups.sort_by_key(|(key,members)|(!key.explicit(),std::cmp::Reverse(members.len()),members[0]));
        for (key,members) in groups.into_iter().take(3){
            let batch=Arc::new(source_cache::GroupBatch::new(members,key));
            for idx in &batch.members{group_batches.insert(*idx,batch.clone());}
        }
    }
    let pending = stream::iter(requests)
        .map(|(idx, priority)| {
            let meta_guard=meta_guard.clone();let memo=memo.clone();let group=group_batches.get(&idx).cloned();
            async move {
            let layer = &s.layers[idx];
            let draft = overrides.get(&idx);
            let style = draft
                .and_then(|v| v.style.clone())
                .unwrap_or_else(|| layer.cfg.style.clone());
            let opacity = draft.and_then(|v| v.opacity).unwrap_or(layer.cfg.opacity);
            let blend_mode = draft
                .and_then(|v| v.blend_mode)
                .unwrap_or(layer.cfg.blend_mode);
            let (scene, prefetched_raster) = if matches!(layer.cfg.kind, Kind::Raster | Kind::Hillshade) {
                if prefetch_rasters {
                    // A detached-in-progress source must complete independently
                    // of buffered polling, or a later permit wait could deadlock.
                    // SourceTask aborts on drop; GDAL kill_on_drop and the
                    // existing tile_wait_scale permit lifetime remain in force.
                    let source = s.clone();
                    let raster = SourceTask(tokio::spawn(observability::inherited(async move {
                        let _meta_guard=meta_guard;
                        let started = Instant::now();
                        let result=raster_source(&source,idx,tile,gpu,scale,recovery.fresh||recovery.fresh_raster).await.map(|bytes|(bytes,started.elapsed()));
                        Ok::<_,ApiError>(result)
                    }))).join().await.map_err(|e|e.at("raster_source",Some(&layer.cfg.id)))?;
                    match raster {
                        Ok(bytes)=>(None,Some(bytes)),
                        Err(error)=>{if recovery.enabled{if let Some((kind,source_idx))=error.recoverable(){return Ok(PendingSource::Omitted{idx,kind,source_idx});}}return Err(error.strict().at("raster_source",Some(&layer.cfg.id)));}
                    }
                } else {(None, None)}
            } else if let Some(local) = &layer.scene {
                (Some((local.clone(),None)), None)
            } else {
                let source = s.clone();
                let query_style = style.clone();
                // Keep source failure identity through the ordered buffer;
                // strict callers never omit, and unknown renderer failures
                // remain fatal. Only the explicit preview policy may continue.
                let result = SourceTask(tokio::spawn(observability::inherited(super::admission::inherited_prefetch(async move {
                    Ok::<_,ApiError>(prepare_scene(&source,idx,tile,&query_style,meta_guard,recovery.fresh,memo.as_deref(),group.as_deref()).await)
                })))).join().await.map_err(|e|e.at("vector_source",Some(&layer.cfg.id)))?;
                let scene=match result{
                    Ok(scene)=>scene,
                    Err(error)=>{if recovery.enabled{if let Some((kind,source_idx))=error.recoverable(){return Ok(PendingSource::Omitted{idx,kind,source_idx});}}return Err(error.strict().at("source",Some(&layer.cfg.id)));}
                };
                (Some(scene), None)
            };
            Ok::<_, ApiError>(PendingSource::Ready(idx, priority, scene, prefetched_raster, style, opacity, blend_mode))
            }
        })
        .buffered(source_fanout);
    futures_util::pin_mut!(pending);
    let paint:ApiResult<(image::RgbaImage,usize)>=async {
    loop {
        let started = Instant::now();
        let next = pending.next().await;
        stages.source_wait += started.elapsed();
        let Some(prepared_source) = next else { break; };
        let (idx, priority, scene, prefetched_raster, style, opacity, blend_mode) = match prepared_source?{
            PendingSource::Ready(idx,priority,scene,raster,style,opacity,blend)=>(idx,priority,scene,raster,style,opacity,blend),
            PendingSource::Omitted{idx,kind,source_idx}=>{issues.push(layer_issue(s,idx,source_idx,kind));continue;}
        };
        let cfg = &s.layers[idx].cfg;
        let raster_bytes = if matches!(cfg.kind, Kind::Raster | Kind::Hillshade) {
            let bytes=if let Some((bytes, elapsed)) = prefetched_raster {
                // Source_wait is the exclusive wait on the ordered buffer;
                // sum of individual raster-source durations may overlap.
                stages.raster_source += elapsed;
                stages.prefetched_rasters += 1;
                Some(bytes)
            } else {
                let started = Instant::now();
                let bytes = match raster_source(s,idx,tile,gpu,scale,recovery.fresh||recovery.fresh_raster).await{
                    Ok(bytes)=>bytes,
                    Err(error)=>{if recovery.enabled{if let Some((kind,source_idx))=error.recoverable(){issues.push(layer_issue(s,idx,source_idx,kind));continue;}}return Err(error.strict().at("raster_source",Some(&cfg.id)));}
                };
                let elapsed = started.elapsed();
                stages.raster_source += elapsed;
                stages.raster_wait += elapsed;
                Some(bytes)
            };
            // A failed raster is not a compositing boundary. In serial mode
            // retain the prior batch/network so the remaining healthy layers
            // render exactly as if the failed layer had never been selected.
            append_roads(s, &mut roads, &mut batch, &mut rgba, gpu, &atlas.coverage, &mut stages, size).await?;
            flush_vertices(s, &mut batch, &mut rgba, gpu, &atlas.coverage, &mut stages, size).await?;
            bytes
        } else {
            let started = Instant::now();
            let mask_id=match atlas.resolve_diagnostic(s,idx,tile,style.spatial_mask.as_ref(),true,recovery.fresh,memo.as_deref()).await{
                Ok(id)=>id,
                Err(error)=>{if recovery.enabled{if let Some((kind,source_idx))=error.recoverable(){
                    // A missing include/exclude/inverted mask must never draw
                    // the target's unmasked geometry or collision candidates.
                    issues.push(layer_issue(s,idx,source_idx,kind));continue;
                }}return Err(error.strict().at("mask_source",Some(&cfg.id)));}
            };
            let (scene,overlay_scene) = scene.ok_or_else(|| bad("missing prepared vector source"))?;
            let marker = if let Some(m) = &style.point_asset {
                let store = s.patterns.clone();
                let id = m.asset_id.clone();
                let a = tokio::task::spawn_blocking(move || store.get(&id))
                    .await
                    .map_err(|e| fail(e.into()).at("marker_asset",Some(&cfg.id)))?
                    .map_err(|_| bad("shared point image asset missing or store disabled").at("marker_asset",Some(&cfg.id)))?;
                Some((MarkerLayout::new(m, &a.pixels).map_err(|e|fail(e).at("marker_layout",Some(&cfg.id)))?, a))
            } else {
                None
            };
            stages.geometry += started.elapsed();
            let started = Instant::now();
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
            let candidate_scene = overlay_scene.unwrap_or_else(||scene.clone());
            let candidate_style = style.clone();
            let candidate_marker = marker.as_ref().map(|(layout, _)| layout.clone());
            let guard=stages.meta_guard.clone();
            let features = tokio::task::spawn_blocking(move || {
                let _permit = candidate_permit;
                let _meta_guard=guard;
                CollectedFeatures::collect(
                    &candidate_scene,
                    tile,
                    &candidate_style,
                    candidate_marker.as_ref(),
                    remaining,
                )
            })
            .await
            .map_err(|e| fail(e.into()).at("candidate_collect",Some(&cfg.id)))?
            .map_err(|e| fail(e).at("candidate_collect",Some(&cfg.id)))?;
            stages.candidate_collect += started.elapsed();
            // Prepare once, reuse same complete source for both geometry and
            // overlay. No duplicate dynamic SQL; independent tile cache stays untouched.
            let base = map_tile_render_gpu::sdk::mvt_native_shared_base_style(&style);
            if !features.is_empty() {
                if prepared.len() >= MAX_SHARED_OVERLAY_LAYERS {
                    return Err(ApiErrorData::typed(StatusCode::UNPROCESSABLE_ENTITY,"shared tile exceeds 16 layers with symbol/label candidates","overlay_budget",false).at("candidate_collect",Some(&cfg.id)));
                }
                remaining -= features.len();
                prepared.push(Prepared {
                    id: cfg.id.clone(),
                    priority,
                    opacity,
                    blend_mode,
                    style,
                    features,
                    marker,
                });
            }
            if opacity == 1. && blend_mode.is_normal() && RoadNetworkMesh::can_group(&scene, &base)
            {
                let started = Instant::now();
                let permit = s
                    .permits
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| bad("road renderer closed"))?;
                let mut network = std::mem::take(&mut roads);
                let guard=stages.meta_guard.clone();
                roads = tokio::task::spawn_blocking(move || -> Result<RoadNetworkMesh> {
                    let _permit = permit;
                    let _meta_guard=guard;
                    network.append_scene_masked(&scene, tile, &base, mask_id)?;
                    Ok(network)
                })
                .await
                .map_err(|e| fail(e.into()).at("road_geometry",Some(&cfg.id)))?
                .map_err(|e| fail(e).at("road_geometry",Some(&cfg.id)))?;
                stages.geometry += started.elapsed();
                None
            } else {
                append_roads(s, &mut roads, &mut batch, &mut rgba, gpu, &atlas.coverage, &mut stages, size).await?;
                if opacity == 1. && blend_mode.is_normal() && base.pattern.is_none() {
                    let started = Instant::now();
                    let permit = s
                        .permits
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| bad("composite renderer closed"))?;
                    let guard=stages.meta_guard.clone();
                    let dense_polygons=!gpu||s.backend=="cuda";
                    let vertices = tokio::task::spawn_blocking(move || {
                        let _permit = permit;
                        let _meta_guard=guard;
                        if dense_polygons{scene.vertices_masked_dense_polygons(tile,&base,mask_id)}
                        else{scene.vertices_masked(tile,&base,mask_id)}
                    })
                    .await
                    .map_err(|e| fail(e.into()).at("geometry",Some(&cfg.id)))?
                    .map_err(|e| fail(e).at("geometry",Some(&cfg.id)))?;
                    stages.geometry += started.elapsed();
                    append_vertices(s, &mut batch, vertices, &mut rgba, gpu, &atlas.coverage, &mut stages, size)
                        .await?;
                } else {
                    flush_vertices(s, &mut batch, &mut rgba, gpu, &atlas.coverage, &mut stages, size).await?;
                    let started = Instant::now();
                    let layer =
                        isolated_vector(s, scene, tile, base, gpu, mask_id, &atlas.coverage, stages.meta_guard.clone())
                            .await.map_err(|e|e.at("isolated_vector",Some(&cfg.id)))?;
                    blend_mode.rgba(&mut rgba, &layer, opacity);
                    stages.isolated += started.elapsed();
                }
                None
            }
        };
        let Some(bytes) = raster_bytes else {
            continue;
        };
        let started = Instant::now();
        let layer = image::load_from_memory(bytes.as_ref())
            .map_err(|e| fail(e.into()).at("raster_decode",Some(&cfg.id)))?
            .to_rgba8();
        if layer.dimensions() != (size, size) {
            return Err(ApiErrorData::typed(StatusCode::INTERNAL_SERVER_ERROR,"source tile has wrong dimensions","internal_error",false).at("raster_decode",Some(&cfg.id)));
        }
        blend_mode.rgba(&mut rgba, layer.as_raw(), opacity);
        stages.decode_blend += started.elapsed();
    }
    append_roads(s, &mut roads, &mut batch, &mut rgba, gpu, &atlas.coverage, &mut stages, size).await?;
    flush_vertices(s, &mut batch, &mut rgba, gpu, &atlas.coverage, &mut stages, size).await?;
    let buffer = opt.buffer;
    let started = Instant::now();
    let overlay_permit = s
        .permits
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| bad("shared overlay renderer closed"))?;
    let guard=stages.meta_guard.clone();
    let (image, painted) = tokio::task::spawn_blocking(move || -> Result<(image::RgbaImage, usize)> {
        let _permit = overlay_permit;
        let _meta_guard=guard;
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
                blend_mode: p.blend_mode,
                style: &p.style,
                marker: p
                    .marker
                    .as_ref()
                    .map(|(layout, asset)| (layout, &asset.pixels)),
            })
            .collect();
        let painted = shared_overlay::paint_collected(&layers, collected, tile, buffer, &mut rgba)?;
        Ok((image::RgbaImage::from_raw(size, size, rgba).context("shared viewport dimensions")?, painted))
    })
    .await
    .map_err(|e| fail(e.into()).at("shared_overlay",None))?
    .map_err(|e| fail(e).at("shared_overlay",None))?;
    stages.overlay += started.elapsed();
    Ok((image,painted))
    }.await;
    let (image,painted)=paint.map_err(|e|if recovery.enabled{e.with_omissions(std::mem::take(&mut issues))}else{e})?;
    if !gpu && profile_enabled() { stages.report(profile_started.elapsed(), painted); }
    let backend=if gpu{s.backend.as_str()}else{"cpu"};
    stages.detailed_report(profile_started.elapsed(),painted,backend,issues.len(),requested);
    let report=if issues.is_empty(){None}else{Some(diagnostics::Report::new(diagnostics::DiagnosticTile{z:tile.z,x:tile.x,y:tile.y},requested,requested.checked_sub(issues.len()).ok_or_else(||bad("invalid partial render count"))?,issues).ok_or_else(||bad("invalid partial render report"))?)};
    Ok(RenderOutcome{image,report,oldest_query_hit:memo.as_ref().and_then(|m|m.oldest_hit()),source_deadline:memo.as_ref().and_then(|m|m.deadline())})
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
    let gpu = s.use_gpu(q.renderer.as_deref())?;
    render_composite(&s, tile, &ids, &opts, gpu, HashMap::new()).await
}

/// Draft preview never persists or mutates a project. Only configured layer
/// IDs, vector styles, layer opacity, blend mode and collision priority are accepted.
pub(super) async fn composite_preview(
    State(s): State<Shared>,
    AxPath((z, x, y)): AxPath<(u8, u32, String)>,
    req: Result<Json<CompositePreview>,axum::extract::rejection::JsonRejection>,
) -> ApiResult<Response> {
    let Json(req)=req.map_err(|e|ApiErrorData::typed(e.status(),"invalid composite preview body","invalid_request",false).at("validate_request",None))?;
    let y = y
        .strip_suffix(".png")
        .ok_or_else(|| bad("tile must end with .png"))?
        .parse::<u32>()
        .map_err(bad)?;
    let tile = Tile::new(z, x, y).map_err(bad)?;
    let ids = req.layers.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
    let priorities = req
        .priorities
        .map(|v| v.iter().map(i32::to_string).collect::<Vec<_>>().join(","));
    let buffer = req.buffer.map(|n| n.to_string());
    let opts = SharedOptions::parse_limit(
        ids.len(),
        buffer.as_deref(),
        priorities.as_deref(),
        MAX_COMPOSITE_LAYERS,
    )
    .map_err(|e|bad(e).at("validate_request",None))?;
    let layer_indices = indices(&s, &ids).map_err(|e|e.at("validate_request",None))?;
    let mut overrides = HashMap::new();
    for (idx, layer) in layer_indices.into_iter().zip(req.layers) {
        if layer
            .opacity
            .is_some_and(|v| !v.is_finite() || !(0. ..=1.).contains(&v))
        {
            return Err(bad("layer opacity must be 0..1").at("validate_style",Some(&s.layers[idx].cfg.id)));
        }
        if let Some(style) = &layer.style {
            if matches!(s.layers[idx].cfg.kind, Kind::Raster | Kind::Hillshade) {
                return Err(bad("style overrides apply only to vector layers").at("validate_style",Some(&s.layers[idx].cfg.id)));
            }
            if serde_json::to_vec(style).map_err(bad)?.len() > MAX_PREVIEW_STYLE_BYTES {
                return Err(bad("preview style exceeds 16 KiB").at("validate_style",Some(&s.layers[idx].cfg.id)));
            }
            style.validate().map_err(|e|bad(e).at("validate_style",Some(&s.layers[idx].cfg.id)))?;
        }
        if layer.style.is_some() || layer.opacity.is_some() || layer.blend_mode.is_some() {
            overrides.insert(idx, layer);
        }
    }
    let gpu = s.use_gpu(req.renderer.as_deref()).map_err(|e|e.at("validate_renderer",None))?;
    if req.fresh&&!req.recover_sources{return Err(bad("fresh requires recover_sources").at("validate_request",None));}
    if req.recover_sources{
        if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"partial preview disabled in public viewer".into()));}
        let (bytes,hit,receipt)=render_png_outcome(&s,tile,&ids,&opts,gpu,overrides,false,None,RecoveryMode{enabled:true,fresh:req.fresh,..Default::default()}).await?;
        let mut response=composite_response(bytes.as_ref().clone(),hit);
        if let Some(id)=receipt{response.headers_mut().insert("x-map-partial",header::HeaderValue::from_static("true"));response.headers_mut().insert("x-map-diagnostic",header::HeaderValue::from_str(&id).map_err(bad)?);}
        return Ok(response);
    }
    render_composite(&s, tile, &ids, &opts, gpu, overrides).await
}

async fn render_composite(
    s: &Shared,
    tile: Tile,
    ids: &[String],
    opts: &SharedOptions,
    gpu: bool,
    overrides: HashMap<usize, PreviewLayer>,
) -> ApiResult<Response> {
    let (bytes, hit) = render_png(s, tile, ids, opts, gpu, overrides, false, None).await?;
    Ok(composite_response(bytes.as_ref().clone(), hit))
}

/// ZIP uses only saved styles and the same exact XYZ scale/key as saved
/// composite GET/POST. The streaming export caller retains its deadline and
/// cancellation; never call this from WMS or any path with draft overrides.
pub(super) async fn saved_composite_png(
    s: &Shared,
    tile: Tile,
    ids: &[String],
    opts: &SharedOptions,
    gpu: bool,
) -> ApiResult<(Arc<Vec<u8>>, bool)> {
    render_png(s, tile, ids, opts, gpu, HashMap::new(), true, None).await
}

/// Native aligned meta viewport on the existing saved-composite cache. Its
/// Tile hash includes span, so 256/512/1024 never share a PNG cache key.
pub(super) async fn saved_metatile_png(
    s: &Shared, tile: Tile, ids: &[String], opts: &SharedOptions, guard: super::metatile::MetaGuard,
) -> ApiResult<(Arc<Vec<u8>>, bool)> {
    render_png(s, tile, ids, opts, false, HashMap::new(), false, Some(guard)).await
}

async fn fresh_png(s: &Shared, key: Option<&tile_cache::Key>) -> (Option<Arc<Vec<u8>>>,&'static str) {
    let Some(k)=key else{return (None,"no_key")};
    if let Some(disk)=&s.disk_tiles{return disk.lookup_diagnostic(k).await;}
    let (value,reason)=s.cache.lock().unwrap().get_fresh_diagnostic(k);
    (value.map(|(bytes,_)|bytes),reason)
}

async fn render_png(
    s: &Shared,
    tile: Tile,
    ids: &[String],
    opts: &SharedOptions,
    gpu: bool,
    overrides: HashMap<usize, PreviewLayer>,
    wait: bool,
    meta_guard: Option<super::metatile::MetaGuard>,
) -> ApiResult<(Arc<Vec<u8>>, bool)> {
    let (bytes,hit,receipt)=render_png_outcome(s,tile,ids,opts,gpu,overrides,wait,meta_guard,RecoveryMode::default()).await?;
    debug_assert!(receipt.is_none());Ok((bytes,hit))
}
/// Saved active dependencies only. A complete immutable generation or a
/// standalone local TIFF whose revision is checked at lookup and admission
/// may keep the finished image independently of raw-query/warp cache age.
/// Mixed mutable PostGIS keeps its oldest actual source deadline.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct FinalLineage{stamp:Option<[u8;32]>,immutable:bool,raster:bool}
fn final_source_stamp(s:&Shared,tile:Tile,layers:&[usize])->Result<FinalLineage,&'static str>{
    use sha2::{Digest,Sha256};
    let lineage_started=Instant::now();
    let mut dependencies=BTreeSet::new();
    let scale=super::scale_visibility::xyz(tile.z);
    for &idx in layers{
        let l=&s.layers[idx];let cfg=&l.cfg;
        if cfg.opacity<=0.||tile.z<cfg.min_zoom||tile.z>cfg.max_zoom||!cfg.scale_range().includes(scale){continue;}
        dependencies.insert(idx);
        if let Some(mask)=&cfg.style.spatial_mask{
            for source in mask.sources.iter().filter(|source|source.active(tile.z)){
                dependencies.insert(*s.ids.get(&source.layer_id).ok_or("mask_dependency_missing")?);
            }
        }
    }
    // Ordinary external MBTiles are mounted immutable for the server session.
    // Fence every eligible cached image before lookup, including legacy PNGs
    // whose raw-source caches are disabled. The native source also checks again.

    for &idx in &dependencies{
        let l=&s.layers[idx];
        raster_mbtiles::revision(l).map_err(|_|"raster_mbtiles_revision_unavailable")?;
        if let Some(settings)=l.cfg.vector_mbtiles.as_ref().filter(|v|!v.full_features){
            vector_mbtiles::verify_revision(l.cfg.path.as_ref().ok_or("mbtiles_revision_unavailable")?,settings).map_err(|_|"mbtiles_revision_unavailable")?;

        }
    }
    let raster=dependencies.iter().any(|&i|matches!(s.layers[i].cfg.kind,Kind::Raster|Kind::Hillshade)&&s.layers[i].cfg.raster_mbtiles.is_none());
    let raster_cached=raster&&map_tile_render_gpu::raster_cache::configured();
    if raster_cached&&s.disk_tiles.is_none(){return Err("raster_source_cache");}
    let raster_versioned=raster_cached;
    let postgis=dependencies.iter().any(|&i|s.layers[i].dsn.is_some());
    let tegola=if postgis&&super::tegola_live::selected(s){
        let rt=super::tegola_live::active(s).map_err(|_|"tegola_generation_unavailable")?;
        rt.verify_stamp(s).map_err(|_|"tegola_generation_changed")?;
        Some(rt)
    }else{None};
    let parent=tegola.is_none()&&s.source_cache.parent.enabled();
    let exact=tegola.is_none()&&s.source_cache.parent.exact_enabled();
    // Managed exact results have their own persistent revision even when
    // speculative parent coverage is OFF. An attestation mismatch must
    // never fall through to an unversioned legacy PNG.
    // The launcher pointer attests one exact immutable generation, not
    // individual paint leaves. Take one coherent attestation per stamp
    // calculation and retain each leaf's original generation in the hash.
    // The caller independently recomputes the complete stamp before using
    // a cached result and after rendering; this is never a TTL cache.
    let mut managed_generations=HashMap::<usize,String>::new();
    let mut verified_generation:Option<String>=None;
    let mut attestation_probes=0usize;
    for &idx in &dependencies{
        let l=&s.layers[idx];
        if tegola.is_some(){continue;}
        if let Some(expected)=source_cache::managed_regional_source(l){
            if verified_generation.as_ref()!=Some(&expected){
                attestation_probes+=1;
                if source_cache::managed_regional_generation(l).as_ref()!=Some(&expected){return Err("managed_attestation_missing");}
                verified_generation=Some(expected.clone());
            }
            managed_generations.insert(idx,expected);
        }
    }
    let exact_managed=exact&&!managed_generations.is_empty();
    let versioned_postgis=tegola.is_some()||parent||exact_managed;
    let legacy=FinalLineage{stamp:None,immutable:false,raster:false};
    if !versioned_postgis&&!raster_versioned{return Ok(legacy);}
    if !postgis&&!raster_versioned{
        // Keep latent-source prefetch alive when this request paints no PostGIS leaf.
        return if layers.iter().any(|&i|s.layers[i].dsn.is_some()){Err("latent_source_prefetch")}else{Ok(legacy)};
    }
    // A raster with no source revision contract must not extend parent PNGs.
    if raster&&!raster_versioned{return Err("mixed_raster_lineage");}
    if postgis&&(!versioned_postgis||(tegola.is_none()&&!s.source_cache.final_cache_readable())){return Err("raw_cache_not_readable");}
    if dependencies.iter().any(|&i|s.layers[i].cfg.vector_mbtiles.is_some()||s.layers[i].cfg.raster_mbtiles.is_some()){return Err("mbtiles_lineage");}
    let mut h=Sha256::new();
    if let Some(rt)=tegola{h.update(b"composite-tegola-lineage-v1");h.update(rt.map().as_bytes());if rt.split_overlay_enabled(){h.update(b"measured-split-overlay-v1");}if rt.exact_point_overlay_enabled(){h.update(b"exact-point-overlay-v1");}}else{h.update(b"composite-source-lineage-v4");}
    h.update(s.source_cache.source_epoch());
    // The persistent source revision fences cache identity across restart.
    // The process-local generation is checked separately during a request.
    if tegola.is_none(){h.update(s.source_cache.ttl().as_secs().to_le_bytes());}
    if postgis&&tegola.is_none(){
        h.update([u8::from(parent),u8::from(exact)]);
        if parent{let policy=s.source_cache.parent.final_policy().ok_or("parent_policy_unavailable")?;
            h.update(serde_json::to_vec(&policy).map_err(|_|"stamp_encoding")?);}
        if exact{h.update(s.source_cache.parent.exact_ttl().as_secs().to_le_bytes());}
    }
    h.update(s.disk_tiles.as_ref().map_or(0,|disk|disk.ttl().as_secs()).to_le_bytes());
    if raster_versioned{
        h.update(std::env::var("MAP_RASTER_SOURCE_CACHE_EPOCH").unwrap_or_default().as_bytes());
    }
    let mut immutable=true;
    // Revision counters are keyed by physical source hash, not filter or
    // paint leaf. Sharing only within this synchronous stamp computation
    // removes repeated direct-file probes while preserving all per-layer
    // indices, filters and revisions in the exact existing SHA256 sequence.
    let mut parent_revisions=HashMap::<[u8;32],u64>::new();
    let mut exact_revisions=HashMap::<[u8;32],u64>::new();
    let dependency_count=dependencies.len();
    let mut postgis_dependencies=0usize;
    for idx in dependencies{
        let l=&s.layers[idx];
        if matches!(l.cfg.kind,Kind::Raster|Kind::Hillshade){
            // Exact raw/derived raster reads already fence this same TIFF
            // revision. Sidecars, remote/unsupported files fail closed.
            let path=l.cfg.path.as_ref().ok_or("raster_revision_unavailable")?
                .canonicalize().map_err(|_|"raster_revision_unavailable")?;
            if !std::fs::metadata(&path).is_ok_and(|meta|meta.is_file()&&meta.len()>0){return Err("raster_revision_unavailable");}
            let revision=map_tile_render_gpu::raster_cache::revision(&path).ok_or("raster_revision_unavailable")?;
            h.update((idx as u64).to_le_bytes());
            h.update(revision.as_bytes());
        }
        if l.dsn.is_none(){continue;}
        let identity=s.source_identities[idx].ok_or("source_identity_missing")?;
        h.update((idx as u64).to_le_bytes());h.update(identity.source);h.update(identity.filter);
        postgis_dependencies+=1;
        if let Some(rt)=tegola{h.update(rt.binding_name(idx).ok_or("tegola_binding_unavailable")?.as_bytes());continue;}
        let parent_revision=match parent_revisions.get(&identity.source){
            Some(&revision)=>revision,
            None=>{let revision=s.source_cache.parent.final_source_revision(s,identity).ok_or("parent_revision_unavailable")?;parent_revisions.insert(identity.source,revision);revision}
        };
        h.update(parent_revision.to_le_bytes());
        if exact{
            let revision=match exact_revisions.get(&identity.source){
                Some(&revision)=>revision,
                None=>{let revision=s.source_cache.parent.final_exact_revision(s,identity).ok_or("exact_revision_unavailable")?;exact_revisions.insert(identity.source,revision);revision}
            };
            h.update(revision.to_le_bytes());
        }
        let managed=managed_generations.get(&idx);
        immutable &= managed.is_some();
        h.update(serde_json::to_vec(&managed).map_err(|_|"stamp_encoding")?);
    }
    tracing::debug!(target:observability::TARGET,request_id=observability::request_id(),duration_ms=ms(lineage_started.elapsed()),dependencies=dependency_count,postgis_dependencies,attestation_probes,parent_revision_probes=parent_revisions.len(),exact_revision_probes=exact_revisions.len(),"composite_lineage");
    Ok(FinalLineage{stamp:Some(h.finalize().into()),immutable,raster:raster_versioned})
}

/// Encode a deadline in the existing age-based bounded memory/disk cache.
/// This remains restart-safe for persisted mtime and does not re-age raw data.
fn cache_time_for_deadline(deadline:Instant,ttl:std::time::Duration)->Option<Instant>{
    let now=Instant::now();
    let remaining=deadline.checked_duration_since(now)?;
    if remaining.is_zero(){return None;}
    now.checked_sub(ttl.saturating_sub(remaining))
}

async fn render_png_outcome(s:&Shared,tile:Tile,ids:&[String],opts:&SharedOptions,gpu:bool,
    overrides:HashMap<usize,PreviewLayer>,wait:bool,meta_guard:Option<super::metatile::MetaGuard>,mut recovery:RecoveryMode)->ApiResult<(Arc<Vec<u8>>,bool,Option<String>)>{
    let layers = indices(s, ids)?;
    let tegola_source=super::tegola_live::selected(s)&&layers.iter().any(|&i|s.layers[i].dsn.is_some());
    // A frozen Tegola generation cannot refresh SQL. Reject before touching
    // its complete PNG, rather than evicting valid bytes then failing later.
    if tegola_source&&recovery.fresh{return Err(ApiErrorData::typed(StatusCode::UNPROCESSABLE_ENTITY,
        "Tegola source is frozen; recompile the saved generation instead of forcing SQL", "tegola_frozen_source",false).at("tegola_source",None));}
    let policy=if overrides.is_empty(){final_source_stamp(s,tile,&layers)}else{Err("draft_override")};
    let policy_reason=policy.err().unwrap_or("eligible");
    let lineage_policy=policy.ok();
    let stamp=lineage_policy.and_then(|p|p.stamp);
    let key=lineage_policy.map(|p|tile_cache::Key::Composite{
        tile,gpu,layers:layers.clone(),priorities:opts.priorities.clone(),
        buffer_bits:opts.buffer.to_bits(),source_stamp:p.stamp,
    });
    let request_generation=s.source_cache.final_cache_generation();
    let external=layers.iter().any(|&i|s.layers[i].cfg.raster_mbtiles.is_some()||s.layers[i].cfg.vector_mbtiles.as_ref().is_some_and(|v|!v.full_features));
    let current_stamp=||(!external&&!tegola_source&&stamp.is_none())||(s.source_cache.final_cache_generation()==request_generation&&final_source_stamp(s,tile,&layers).ok()==lineage_policy);
    let debug=tracing::enabled!(target:observability::TARGET,tracing::Level::DEBUG);
    let key_id=if debug{key.as_ref().map_or(0,|k|s.disk_tiles.as_ref().map_or_else(||observability::opaque_cache_key(&(Arc::as_ptr(s) as usize,k)),|disk|disk.diagnostic_key(k)))}else{0};
    // The full cache key deliberately includes more than XYZ and layer count.
    // Separate process-salted components distinguish changes in saved project
    // scope, draw order, collision controls and source lineage without exposing
    // any project names, credentials or stable disk file names.
    let project_id=if debug{observability::opaque_cache_key(&s.project_slug.as_deref())}else{0};
    let scope_id=if debug{s.disk_tiles.as_ref().map_or_else(||observability::opaque_cache_key(&(Arc::as_ptr(s) as usize)),|disk|disk.diagnostic_scope())}else{0};
    let selection_id=if debug{observability::opaque_cache_key(&layers)}else{0};
    let options_id=if debug{observability::opaque_cache_key(&(opts.priorities.as_slice(),opts.buffer.to_bits()))}else{0};
    let source_stamp_id=if debug{stamp.as_ref().map_or(0,observability::opaque_cache_key)}else{0};
    let source_generation=s.source_cache.final_cache_generation();
    let layer_count=layers.len();let draft_count=overrides.len();
    let lineage=if lineage_policy.is_some_and(|p|p.immutable&&p.raster){"immutable_raster"}else if lineage_policy.is_some_and(|p|p.immutable){"immutable_generation"}else if stamp.is_some(){"parent"}else if key.is_some(){"legacy"}else{"none"};
    let cache_level=if s.disk_tiles.is_some(){"disk"}else{"ram"};
    let cache_ttl=if let Some(disk)=&s.disk_tiles{disk.ttl().as_secs()}else{s.cache.lock().unwrap().ttl().as_secs()};
    let raw_ttl=s.source_cache.ttl().as_secs();
    let trace_lookup=|outcome:&'static str,reason:&'static str,phase:&'static str|{
        tracing::debug!(target:observability::TARGET,request_id=observability::request_id(),tile_z=tile.z,tile_x=tile.x,tile_y=tile.y,tile_span=tile.span(),backend=if gpu{s.backend.as_str()}else{"cpu"},key_id,project_id,scope_id,selection_id,options_id,source_stamp_id,source_generation,layer_count,draft_count,lineage,cache_level,cache_ttl,raw_ttl,outcome,reason,phase,"composite_cache_lookup");
    };
    let trace_admission=|outcome:&'static str,reason:&'static str,bytes:usize,remaining_ms:i64|{
        tracing::debug!(target:observability::TARGET,request_id=observability::request_id(),tile_z=tile.z,tile_x=tile.x,tile_y=tile.y,tile_span=tile.span(),key_id,project_id,scope_id,selection_id,options_id,source_stamp_id,source_generation,cache_level,lineage,cache_ttl,bytes,source_remaining_ms=remaining_ms,outcome,reason,"composite_cache_admission");
    };
    if stamp.is_some(){recovery.track_source_age=true;}
    let persistent=key.as_ref().and_then(|k|s.disk_tiles.as_ref().map(|disk|(disk,k)));
    // A long PNG TTL must never grant mutable legacy PostGIS a long data
    // lifetime simply because the operator disabled the parent cache.
    let scale=super::scale_visibility::xyz(tile.z);
    let legacy_mutable=stamp.is_none()&&persistent.is_some()&&layers.iter().any(|&i|{
        let l=&s.layers[i];let c=&l.cfg;
        c.opacity>0.&&(c.min_zoom..=c.max_zoom).contains(&tile.z)&&c.scale_range().includes(scale)&&
            (l.dsn.is_some()||c.style.spatial_mask.as_ref().is_some_and(|mask|mask.sources.iter().any(|source|
                source.active(tile.z)&&s.ids.get(&source.layer_id).is_some_and(|&idx|s.layers[idx].dsn.is_some()))))
    });
    if legacy_mutable{recovery.track_source_age=true;}
    let write_only=(key.is_some() && s.project_slug.is_some() && s.disk_write_only)||persistent.is_some_and(|(disk,_)|disk.write_only());
    if write_only&&!tegola_source{recovery.fresh=true;}
    let speculative=super::admission::is_prefetch();
    // Only ordinary saved cacheable tiles are useful speculation. Do not
    // warm drafts, refresh requests, low-zoom broad scans or sources whose
    // final PNG provenance cannot be fenced by the existing cache policy.
    if speculative&&(tile.z<8||tile.is_metatile()||recovery.fresh||key.is_none()
        ||layers.iter().any(|&i|{let c=&s.layers[i].cfg;c.opacity>0.&&(c.min_zoom..=c.max_zoom).contains(&tile.z)&&c.scale_range().includes(super::scale_visibility::xyz(tile.z))&&matches!(c.kind,Kind::Raster|Kind::Hillshade)})
        ||(stamp.is_none()&&layers.iter().any(|&i|s.layers[i].dsn.is_some()))){
        tracing::debug!(target:observability::TARGET,request_id=observability::request_id(),tile_z=tile.z,outcome="ineligible_lineage","prefetch_skipped");
        return Err(ApiError(StatusCode::CONFLICT,"Speculative tile is not eligible for saved cache".into()));
    }
    let cache_started=Instant::now();
    if !recovery.fresh {
        let (data,reason)=fresh_png(s,key.as_ref()).await;
        if let Some(data)=data{
            if current_stamp(){
                trace_lookup("hit","hit","initial");
                tracing::debug!(target: observability::TARGET,request_id=observability::request_id(),stage="composite_cache",outcome="hit",duration_ms=ms(cache_started.elapsed()),"stage");
                if !speculative&&!super::tegola_live::selected(s){super::parent_vector_cache::ParentCache::schedule_background(s,tile);}
                return Ok((data,true,None));
            }
            trace_lookup("miss","source_revision_changed","initial");
        }else if key.is_none(){trace_lookup("bypass",policy_reason,"initial");}
        else{trace_lookup("miss",reason,"initial");}
    }else{trace_lookup("bypass",if write_only{"write_only"}else{"fresh"},"initial");}
    tracing::debug!(target: observability::TARGET,request_id=observability::request_id(),stage="composite_cache",outcome=if recovery.fresh||key.is_none(){"bypass"}else{"miss"},duration_ms=ms(cache_started.elapsed()),"stage");
    // Bound duplicate complete-PNG work across render + atomic disk
    // admission. Foreground joins an existing same-key flight, rather than
    // reopening SQL while the first renderer is writing. Speculation never
    // waits for a foreground flight: it yields immediately.
    let flight=persistent.map(|(disk,k)|disk.join(k));
    let _flight_guard=if let Some(flight)=flight.as_ref(){
        Some(if speculative{
            flight.try_lock().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"shared renderer busy; retry".into()))?
        }else{
            tokio::time::timeout(std::time::Duration::from_secs(60),flight.lock()).await
                .map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"shared renderer busy; retry".into()))?
        })
    }else{None};
    if !recovery.fresh{
        if let Some(data)=fresh_png(s,key.as_ref()).await.0.filter(|_|current_stamp()){
            trace_lookup("hit","hit","after_key_flight");if !speculative&&!super::tegola_live::selected(s){super::parent_vector_cache::ParentCache::schedule_background(s,tile);}return Ok((data,true,None));
        }
    }
    // Saved composite ZIP already waits for the bounded shared work slot;
    // interactive requests retain immediate busy rejection and 60s timeout.
    let queue=observability::Stage::start("composite_queue");
    let admission = if wait {
        s.wms_permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| bad("shared renderer closed"))?
    } else {
        s.wms_permits.clone().try_acquire_owned().map_err(|_| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "shared renderer busy; retry".into(),
            )
        })?
    };
    queue.finish("ok");
    // A previous request may have populated the cache while we waited.
    if !recovery.fresh {if let Some(data)=fresh_png(s,key.as_ref()).await.0.filter(|_|current_stamp()){
        trace_lookup("hit","hit","after_queue");if !speculative&&!super::tegola_live::selected(s){super::parent_vector_cache::ParentCache::schedule_background(s,tile);}return Ok((data,true,None));
    }}
    if recovery.fresh {if let Some(k)=key.as_ref(){s.cache.lock().unwrap().remove(k);}
        if let Some((disk,k))=persistent{disk.forget(k).await;}
    }
    let ticket=persistent.map(|(disk,_)|disk.generation());
    // Default remains conservative: a disk miss fetches all source data.
    // Opt-in query reuse keeps raster reads fresh and caps the persistent
    // PNG's age at the oldest actual cached query result used in this render.
    if persistent.is_some()&&stamp.is_none(){
        if !recovery.fresh && s.source_cache.disk_miss_reuse(){
            recovery.fresh_raster=true;recovery.track_source_age=true;
        }else{recovery.fresh=true;}
    }
    let render = shared_tile_preview_outcome(s,tile,ids,opts,gpu,&overrides,super::scale_visibility::xyz(tile.z),meta_guard.clone(),recovery);
    let outcome = if wait {
        render.await?
    } else {
        tokio::time::timeout(std::time::Duration::from_secs(60), render)
            .await
            .map_err(|_| {
                ApiError(
                    StatusCode::GATEWAY_TIMEOUT,
                    "shared rendering time limit".into(),
                ).at("composite_deadline",None)
            })??
    };
    let RenderOutcome{image:img,report,oldest_query_hit,source_deadline}=outcome;
    if tegola_source{super::tegola_live::active(s)?.verify(s).map_err(|_|super::tegola_live::unavailable())?;}
    let png_stage=observability::Stage::start("composite_png");
    let bytes = tokio::task::spawn_blocking(move || {
        // Cancellation must not release a still-running PNG encoder's slot.
        let _admission = admission;
        let _meta_guard=meta_guard;
        let started = Instant::now();
        let result = png_viewport(img.as_raw(), img.width()).map(Arc::new);
        if !gpu && profile_enabled() {
            tracing::info!(target: "map_tile_render_gpu::composite", png_ms=ms(started.elapsed()), "CPU_PNG_PROFILE");
        }
        result
    })
    .await
    .map_err(|e| fail(e.into()).at("png_encode",None))?
    .map_err(|e|fail(e).at("png_encode",None))?;
    png_stage.finish("ok");
    let receipt=if let Some(report)=report{
        // A partial PNG is never a full-tile cache entry, even with no style
        // overrides. Discard any prior exact complete entry on observed failure.
        if let Some(k)=key.as_ref(){s.cache.lock().unwrap().remove(k);}
        if let Some((disk,k))=persistent{disk.forget(k).await;}
        trace_admission("skipped","partial",bytes.len(),-1);
        Some(s.diagnostics.record(report))
    }else{
        let remaining_ms=source_deadline.map_or(-1,|d|d.saturating_duration_since(Instant::now()).as_millis().min(i64::MAX as u128) as i64);
        let reason;
        if stamp.is_some(){
            // A refresh while rendering may rotate the parent revision. Do
            // not admit an old image into the new generation.
            reason=if recovery.fresh{"fresh_source"}
            else if !current_stamp(){"source_revision_changed"}
            // Source data is immutable for the verified revision. The
            // finished PNG's own lifetime is independent of RAM/query/warp
            // expiry; do not extend any mutable source's earliest deadline.
            else if lineage_policy.is_some_and(|p|p.immutable){
                if let (Some((disk,k)),Some(ticket))=(persistent,ticket){
                    disk.store_with_age_diagnostic(k,ticket,bytes.clone(),None).await
                }else if let Some(key)=key{
                    s.cache.lock().unwrap().put_at_diagnostic(key,bytes.clone(),Instant::now())
                }else{"no_key"}
            }
            else if let Some(deadline)=source_deadline{
                if let (Some((disk,k)),Some(ticket))=(persistent,ticket){
                    if let Some(at)=cache_time_for_deadline(deadline,disk.ttl()){
                        disk.store_with_age_diagnostic(k,ticket,bytes.clone(),Some(at)).await
                    }else{"source_deadline_expired"}
                }else if let Some(key)=key{
                    let mut cache=s.cache.lock().unwrap();
                    if let Some(at)=cache_time_for_deadline(deadline,cache.ttl()){cache.put_at_diagnostic(key,bytes.clone(),at)}
                    else{"source_deadline_expired"}
                }else{"no_key"}
            }else{"source_deadline_missing"};
        }else if let (Some((disk,k)),Some(ticket))=(persistent,ticket){
            reason=if legacy_mutable{
                if let Some(deadline)=source_deadline{
                    if let Some(at)=cache_time_for_deadline(deadline,disk.ttl()){
                        // Preserve the original query-age contract as well as
                        // capping longer disk TTLs at the mutable deadline.
                        let at=oldest_query_hit.map_or(at,|oldest|oldest.min(at));
                        disk.store_with_age_diagnostic(k,ticket,bytes.clone(),Some(at)).await
                    }else{"source_deadline_expired"}
                }else{"source_deadline_missing"}
            }else{disk.store_with_age_diagnostic(k,ticket,bytes.clone(),oldest_query_hit).await};
        }
        else if let Some(key)=key{reason=s.cache.lock().unwrap().put_at_diagnostic(key,bytes.clone(),Instant::now());}
        else{reason=policy_reason;}
        trace_admission(if reason=="stored"{"stored"}else{"skipped"},reason,bytes.len(),remaining_ms);
        None};
    if receipt.is_none()&&!recovery.fresh&&!speculative&&!super::tegola_live::selected(s){super::parent_vector_cache::ParentCache::schedule_background(s,tile);}
    Ok((bytes,false,receipt))
}

fn composite_response(bytes: Vec<u8>, hit: bool) -> Response {
    let mut resp = image_response(bytes);
    resp.headers_mut().insert(
        "x-map-cache",
        header::HeaderValue::from_static(if hit { "HIT" } else { "MISS" }),
    );
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_cache_deadline_is_not_extended_by_larger_png_ttl(){
        let now=Instant::now();
        let ttl=std::time::Duration::from_secs(60);
        let deadline=now+std::time::Duration::from_secs(3);
        let stored=cache_time_for_deadline(deadline,ttl).unwrap();
        assert!(stored+ttl<=deadline);
        assert!(cache_time_for_deadline(now-std::time::Duration::from_millis(1),ttl).is_none());
        let long=now+std::time::Duration::from_secs(90);
        let at=cache_time_for_deadline(long,ttl).unwrap();assert!(at>=now&&at+ttl<=long);
    }

    #[test]
    fn raster_prefetch_policy_keeps_small_cpu_public_and_gpu_serial() {
        assert!(raster_prefetch_policy(false, false, 4, false));
        assert!(raster_prefetch_policy(false, false, 8, false));
        assert!(!raster_prefetch_policy(false, false, 2, false));
        assert!(!raster_prefetch_policy(false, true, 8, false));
        assert!(!raster_prefetch_policy(true, false, 8, false));
        assert!(!raster_prefetch_policy(false, false, 8, true));
    }
    #[test]
    fn limits_validate() {
        assert!(SharedOptions::parse(32, None, None).is_ok());
        assert!(SharedOptions::parse(33, None, None).is_err());
        assert!(SharedOptions::parse_limit(128, None, None, MAX_COMPOSITE_LAYERS).is_ok());
        assert!(SharedOptions::parse_limit(129, None, None, MAX_COMPOSITE_LAYERS).is_err());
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
