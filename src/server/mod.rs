#[path = "project_services/drawings.rs"]
mod drawings;
#[path = "api/place_search.rs"]
mod place_search;
#[path = "api/oblique.rs"]
mod oblique;
#[path = "api/blender.rs"]
mod blender;
#[path = "api/oblique_imagery.rs"]
mod oblique_imagery;
#[path = "api/store_pbf.rs"]
mod store_pbf;
#[path = "api/store_mbtiles.rs"]
mod store_mbtiles;
#[path = "api/scene_gallery.rs"]
mod scene_gallery;
#[path = "render/admission.rs"]
mod admission;
#[path = "ai/ai.rs"]
mod ai;
#[path = "ai/ai_agent.rs"]
mod ai_agent;
#[path = "ai/ai_svg.rs"]
mod ai_svg;
#[path = "ai/ai_chat.rs"]
mod ai_chat;
#[path = "ai/ai_map_vision.rs"]
mod ai_map_vision;
#[path = "ai/ai_project.rs"]
mod ai_project;
#[path = "project_services/builtin.rs"]
mod builtin;
#[path = "render/composite.rs"]
mod composite;
#[path = "api/discovery.rs"]
mod discovery;
#[path = "api/export.rs"]
mod export;
#[path = "api/sheets.rs"]
mod sheets;
#[path = "project_services/live_projects.rs"]
mod live_projects;
#[path = "render/masks.rs"]
mod masks;
#[path = "render/metatile.rs"]
mod metatile;
#[path = "api/mvt.rs"]
mod mvt;
#[path = "api/tegola_live.rs"]
mod tegola_live;
#[path = "api/native_mvt.rs"]
mod native_mvt;
#[path = "ai/pdf_reference.rs"]
mod pdf_reference;
#[path = "security/request_guard.rs"]
mod request_guard;
#[path = "cache/source_cache.rs"]
mod source_cache;
#[path = "cache/scene_cache.rs"]
mod scene_cache;
#[path = "api/terrain.rs"]
mod terrain;
#[path = "cache/tile_cache.rs"]
mod tile_cache;
use map_tile_render_gpu::{scale_visibility, observability};
#[path = "api/web.rs"]
mod web;
#[path = "api/wms.rs"]
mod wms;
#[path = "api/wmts.rs"]
mod wmts;
#[path = "api/inspector.rs"]
mod inspector;
#[path = "api/diagnostics.rs"]
mod diagnostics;
#[path = "cache/disk_tile_cache.rs"]
mod disk_tile_cache;
#[path = "api/vector_mbtiles.rs"]
mod vector_mbtiles;
#[path = "api/raster_mbtiles_decode.rs"]
mod raster_mbtiles_decode;
#[path = "api/raster_mbtiles.rs"]
mod raster_mbtiles;
#[path = "api/external_mbtiles.rs"]
mod external_mbtiles;
#[path = "api/full_vector_snapshot.rs"]
mod full_vector_snapshot;
#[path = "api/mbtiles_export.rs"]
mod mbtiles_export;
#[path = "api/full_vector_native.rs"]
mod full_vector_native;
use anyhow::{bail, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Path as AxPath, Query, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use lru::LruCache;
use map_tile_render_gpu::{
    blend::BlendMode,
    geometry::{CpuGeometryOutput, Scene, Style},
    gpu::{cpu, cpu_masked, png, Gpu},
    hillshade::HillshadeSettings,
    labels,
    marker::MarkerLayout,
    pattern::{self, PatternStore},
    tile::{Tile, MAX_ZOOM, SIZE},
};
use map_tile_render_gpu::{
    catalog::{self, Catalog, CatalogConfig, LeafBinding},
    sources,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use tile_cache::{CacheBudget, TilePngCache};
use tokio::sync::Semaphore;
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Geojson,
    Vector,
    Postgis,
    Clickhouse,
    Geoparquet,
    Raster,
    Hillshade,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerConfig {
    id: String,
    title: String,
    kind: Kind,
    #[serde(default)]
    path: Option<PathBuf>,
    #[serde(default)]
    dsn_env: Option<String>,
    #[serde(default)]
    table: Option<String>,
    #[serde(default)]
    geometry_column: Option<String>,
    /// Trusted source-side overview approximation in EPSG:3857 metres.
    /// The indexed source geometry and filter stay unchanged.
    #[serde(default)]
    postgis_simplify_m: Option<f64>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    source_store: Option<map_tile_render_gpu::data::native_store::SourceStoreConfig>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    vector_mbtiles:Option<vector_mbtiles::Settings>,
    #[serde(skip)]
    raster_mbtiles:Option<vector_mbtiles::RasterMetadata>,
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default = "one")]
    opacity: f32,
    #[serde(default)]
    blend_mode: BlendMode,
    #[serde(default)]
    min_zoom: u8,
    #[serde(default = "max_zoom")]
    max_zoom: u8,
    #[serde(default)]
    min_scale_denominator: Option<f64>,
    #[serde(default)]
    max_scale_denominator: Option<f64>,
    #[serde(default)]
    style: Style,
    #[serde(default)]
    hillshade: Option<HillshadeSettings>,
    #[serde(default)]
    raster_display:Option<map_tile_render_gpu::raster_display::RasterDisplaySettings>,
}
impl LayerConfig {
    fn scale_range(&self) -> scale_visibility::ScaleRange {
        scale_visibility::ScaleRange::new(self.min_scale_denominator, self.max_scale_denominator)
    }
}
fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.
}
fn max_zoom() -> u8 {
    MAX_ZOOM
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default = "auto")]
    renderer: String,
    #[serde(default)]
    view: Option<View>,
    #[serde(default)]
    attribution: Option<String>,
    layers: Vec<LayerConfig>,
    #[serde(default)]
    builtin_preset: Option<builtin::Preset>,
    #[serde(default)]
    catalog: CatalogConfig,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
struct View {
    lon: f64,
    lat: f64,
    zoom: u8,
}
fn auto() -> String {
    "auto".into()
}
struct Layer {
    cfg: LayerConfig,
    scene: Option<Arc<Scene>>,
    overlay: Option<(Arc<Scene>, map_tile_render_gpu::project::DrawingGeometry)>,
    dsn: Option<String>,
    catalog_leaf: Option<LeafBinding>,
    query: Option<live_projects::saved_select_api::SavedQueryBinding>,
    cache_source_alias: String,
    query_group: Option<String>,
}
fn drawing_geometry_name(kind:map_tile_render_gpu::project::DrawingGeometry)->&'static str{use map_tile_render_gpu::project::DrawingGeometry::*;match kind{Point=>"Point",Line=>"LineString",Polygon=>"Polygon"}}
fn merge_drawing_scene(scene:Scene,overlay:Option<&(Arc<Scene>,map_tile_render_gpu::project::DrawingGeometry)>)->Result<Scene>{match overlay{Some((local,kind))=>scene.joined_drawing(local,drawing_geometry_name(*kind)),None=>Ok(scene)}}
enum RasterBackend {
    Wgpu(Gpu),
    Cuda(map_tile_render_gpu::cuda::CudaRaster),
}
impl RasterBackend {
    fn render_masked(&mut self, vertices: &[map_tile_render_gpu::geometry::Vertex], masks: &[map_tile_render_gpu::spatial_mask::Coverage], trace:map_tile_render_gpu::cuda::CudaTrace) -> Result<Vec<u8>> {
        match self { Self::Wgpu(g) => g.render_masked(vertices,masks), Self::Cuda(g) => g.render_traced(vertices,masks,trace) }
    }
}
struct App {
    project_slug: Option<String>,
    shared_store_files: Vec<map_tile_render_gpu::project::SharedFileIdentity>,
    shared_dem:Option<map_tile_render_gpu::project::SharedDem>,
    project_revision: Option<String>,
    direct_sql: bool,
    tegola:Option<Arc<tegola_live::Runtime>>,
    tegola_activation_error:bool,
    view: Option<View>,
    attribution: Option<String>,
    layers: Vec<Layer>,
    catalog: Arc<Catalog>,
    ids: HashMap<String, usize>,
    gpu: Option<Arc<Mutex<RasterBackend>>>,
    backend: String,
    adapter: Option<String>,
    software: bool,
    hardware_confirmed: bool,
    permits: Arc<Semaphore>,
    wms_permits: Arc<Semaphore>,
    ai: ai::AiService,
    patterns: PatternStore,
    export_permits: Arc<Semaphore>,
    disk_cache: Option<Arc<disk_tile_cache::DiskCache>>,
    disk_write_only: bool,
    disk_tiles: Option<disk_tile_cache::Binding>,
    oblique_disk_tiles: Option<disk_tile_cache::Binding>,
    cache: Mutex<TilePngCache>,
    source_cache: Arc<source_cache::SourceCache>,
    source_identities: Vec<Option<source_cache::SourceIdentity>>,
    diagnostics:diagnostics::DiagnosticStore,
}
type Shared = Arc<App>;
type ApiResult<T> = std::result::Result<T, ApiError>;
type ApiError = ApiErrorData;
struct ApiErrorData(StatusCode, String, Option<RenderErrorDetail>);
#[allow(non_snake_case)]
fn ApiError(status: StatusCode, message: String) -> ApiError { ApiErrorData(status,message,None) }

#[derive(Serialize)]
struct RenderErrorDetail {
    code: &'static str,
    retryable: bool,
    #[serde(skip_serializing_if="Option::is_none")]
    stage: Option<&'static str>,
    #[serde(skip_serializing_if="Option::is_none")]
    layer_id: Option<String>,
    #[serde(skip_serializing_if="Vec::is_empty")]
    omitted_sources: Vec<diagnostics::LayerIssue>,
}
fn status_code(status:StatusCode)->(&'static str,bool){
    match status {
        StatusCode::BAD_REQUEST|StatusCode::UNPROCESSABLE_ENTITY=>("invalid_request",false),
        StatusCode::GATEWAY_TIMEOUT=>("timeout",true),
        StatusCode::SERVICE_UNAVAILABLE|StatusCode::TOO_MANY_REQUESTS=>("unavailable",true),
        StatusCode::FORBIDDEN|StatusCode::UNAUTHORIZED=>("access_denied",false),
        StatusCode::NOT_FOUND=>("not_found",false),
        StatusCode::CONFLICT=>("conflict",false),
        StatusCode::PAYLOAD_TOO_LARGE=>("body_limit",false),
        _=>("internal_error",false),
    }
}
impl ApiErrorData {
    fn typed(status:StatusCode,message:&str,code:&'static str,retryable:bool)->Self{
        Self(status,message.into(),Some(RenderErrorDetail{code,retryable,stage:None,layer_id:None,omitted_sources:Vec::new()}))
    }
    fn detail(&mut self)->&mut RenderErrorDetail{
        let (code,retryable)=status_code(self.0);
        self.2.get_or_insert_with(||RenderErrorDetail{code,retryable,stage:None,layer_id:None,omitted_sources:Vec::new()})
    }
    fn at(mut self,stage:&'static str,layer:Option<&str>)->Self{
        let detail=self.detail();
        if detail.stage.is_none(){detail.stage=Some(stage);}
        if detail.layer_id.is_none(){detail.layer_id=layer.map(observability::safe_id).filter(|v|*v!="<redacted>").map(str::to_owned);}
        tracing::warn!(target:observability::TARGET,request_id=observability::request_id(),error_class=detail.code,
            stage=detail.stage.unwrap_or(stage),layer=detail.layer_id.as_deref().unwrap_or("none"),"render stage failed");
        self
    }
    fn with_omissions(mut self,issues:Vec<diagnostics::LayerIssue>)->Self{
        // Already filtered configured identifiers; never attach SQL or source paths.
        if !issues.is_empty() && issues.len()<=128 && issues.iter().all(|i|diagnostics::valid_id(&i.layer_id) && i.source_alias.as_ref().is_none_or(|v|diagnostics::valid_id(v)) && i.mask_source_id.as_ref().is_none_or(|v|diagnostics::valid_id(v))&&i.reason.as_ref().is_none_or(|v|diagnostics::valid_id(v))){self.detail().omitted_sources=issues;}
        self
    }
}
// Only exact, repository-authored messages enter server logs. Arbitrary
// HTTP/client/driver/DB text can contain paths, credentials or input data.
fn safe_api_error_reason(message:&str)->&'static str{
    match message {
        "3D triangle budget exceeded; zoom in"=>"3D triangle budget exceeded; zoom in",
        "3D triangle byte budget exceeded"=>"3D triangle byte budget exceeded",
        "3D triangle byte allocation failed"=>"3D triangle byte allocation failed",
        "Tegola project generation unavailable; rebuild or activate its saved revision"=>"Tegola project generation unavailable; rebuild or activate its saved revision",
        "render failed; check server logs"=>"render failed; check server logs",
        "Blender XYZ: device_unavailable"=>"Blender XYZ: device_unavailable",
        "Blender XYZ: denoiser_unavailable"=>"Blender XYZ: denoiser_unavailable",
        "Blender XYZ: forest_proxy_memory_exhausted"=>"Blender XYZ: forest_proxy_memory_exhausted",
        "Blender XYZ: device_memory_exhausted"=>"Blender XYZ: device_memory_exhausted",
        "Blender XYZ: graphics_context_unavailable"=>"Blender XYZ: graphics_context_unavailable",
        "Blender XYZ: blender_worker_crash"=>"Blender XYZ: blender_worker_crash",
        "Blender XYZ: render_timeout"=>"Blender XYZ: render_timeout",
        "Blender XYZ: blender_worker_failed"=>"Blender XYZ: blender_worker_failed",
        "Blender XYZ: blender_launch_failed"=>"Blender XYZ: blender_launch_failed",
        "Blender XYZ: cancelled"=>"Blender XYZ: cancelled",
        "Blender XYZ: invalid_blender_weather_metadata"=>"Blender XYZ: invalid_blender_weather_metadata",
        "Blender XYZ: invalid_blender_metadata"=>"Blender XYZ: invalid_blender_metadata",
        "Blender XYZ: invalid_blender_png"=>"Blender XYZ: invalid_blender_png",
        _=>"additional response detail redacted; use request ID and error class",
    }
}
#[cfg(test)]
#[test]
fn api_error_logs_only_owned_error_messages(){
    assert_eq!(safe_api_error_reason("3D triangle budget exceeded; zoom in"),"3D triangle budget exceeded; zoom in");
    for private in ["postgres://user:password@localhost", "3D triangle budget exceeded; zoom in SECRET", "invalid source /private/file.tif", "Blender XYZ: device_unavailable
encoded=private"]{
        assert_eq!(safe_api_error_reason(private),"additional response detail redacted; use request ID and error class");
    }
}
impl IntoResponse for ApiErrorData {
    fn into_response(self) -> Response {
        let (default_code,default_retryable)=status_code(self.0);
        let (code,stage,layer,retryable)=self.2.as_ref().map_or((default_code,"api_response","none",default_retryable),|d|(d.code,d.stage.unwrap_or("api_response"),d.layer_id.as_deref().map(observability::safe_id).unwrap_or("none"),d.retryable));
        tracing::warn!(target:observability::TARGET,request_id=observability::request_id(),http_status=self.0.as_u16(),error_class=code,stage,layer,retryable,
            reason=safe_api_error_reason(&self.1),error_fingerprint=observability::opaque_cache_key(&self.1),"api_error");
        let Some(detail)=self.2.as_ref() else {return (self.0,Json(serde_json::json!({"error":self.1}))).into_response();};
        let body=serde_json::json!({"error":self.1,"code":detail.code,"retryable":detail.retryable,
            "stage":detail.stage,"layer_id":detail.layer_id,"omitted_sources":detail.omitted_sources,
            "request_id":observability::request_id()});
        (self.0,[(header::CACHE_CONTROL,"no-store")],Json(body)).into_response()
    }
}
fn bad(msg: impl ToString) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.to_string())
}
fn fail(e: anyhow::Error) -> ApiError {
    use map_tile_render_gpu::{render_failure::{RenderWorkLimit,RenderStyleConflict,CudaDriverFailure},source_failure::{SourceFailure,SourceFailureKind::*}};
    let failure=if let Some(source)=e.downcast_ref::<SourceFailure>(){
        let status=match source.0{
            ConnectionUnavailable|RasterUnavailable=>StatusCode::SERVICE_UNAVAILABLE,
            QueryTimeout|RasterTimeout=>StatusCode::GATEWAY_TIMEOUT,
            MissingRelation|InvalidFilter|FeatureBudget|TegolaSourceInvalid|TegolaCoverage|TegolaStyle|TegolaPermissionDenied|RasterEmpty|RasterBandsUnavailable=>StatusCode::UNPROCESSABLE_ENTITY,
        };
        ApiErrorData::typed(status,&source.to_string(),observability::source_error(&e),matches!(status,StatusCode::SERVICE_UNAVAILABLE|StatusCode::GATEWAY_TIMEOUT))
    }else if let Some(limit)=e.downcast_ref::<RenderWorkLimit>(){
        ApiErrorData::typed(StatusCode::UNPROCESSABLE_ENTITY,limit.1,limit.0,false)
    }else if let Some(driver)=e.downcast_ref::<CudaDriverFailure>(){
        // OOM, not initialized/deinitialized, unavailable or lost device/context.
        let unavailable=matches!(driver.status,2|3|4|100|201|709);
        let status=if unavailable{StatusCode::SERVICE_UNAVAILABLE}else{StatusCode::INTERNAL_SERVER_ERROR};
        ApiErrorData::typed(status,&driver.to_string(),"cuda_driver_error",false)
    }else if let Some(conflict)=e.downcast_ref::<RenderStyleConflict>(){
        ApiErrorData::typed(StatusCode::UNPROCESSABLE_ENTITY,conflict.0,"style_conflict",false)
    }else{
        ApiErrorData::typed(StatusCode::INTERNAL_SERVER_ERROR,"render failed; check server logs","internal_error",false)
    };
    tracing::warn!(target: observability::TARGET, request_id=observability::request_id(), error_class=failure.2.as_ref().map(|d|d.code).unwrap_or("internal_error"), "render failed");
    failure
}
// Empty/off-zoom vector layers are common. Share one valid transparent PNG,
// avoiding GPU submission/readback and CPU allocation/encode for every empty tile.
fn transparent_tile() -> Arc<Vec<u8>> {
    static EMPTY: OnceLock<Arc<Vec<u8>>> = OnceLock::new();
    EMPTY
        .get_or_init(|| {
            Arc::new(
                png(&vec![0; SIZE as usize * SIZE as usize * 4])
                    .expect("fixed size transparent tile"),
            )
        })
        .clone()
}
impl App {
    async fn new(config_path: &Path) -> Result<Self> {
        let mut conf: Config = serde_json::from_slice(&std::fs::read(config_path)?)
            .context("invalid configuration")?;
        if !matches!(conf.renderer.as_str(), "auto" | "cpu" | "gpu" | "cuda") {
            bail!("renderer must be auto, cpu, gpu or cuda")
        }
        let renderer = std::env::var("MAP_RENDERER").unwrap_or(conf.renderer);
        if !matches!(renderer.as_str(), "auto" | "cpu" | "gpu" | "cuda") {
            bail!("MAP_RENDERER must be auto, cpu, gpu or cuda")
        }
        let require_hardware = map_tile_render_gpu::gpu::hardware_required()?;
        anyhow::ensure!(
            !require_hardware || renderer != "cpu",
            "MAP_REQUIRE_HARDWARE_GPU=1 conflicts with MAP_RENDERER=cpu"
        );
        let gpu = if renderer == "cuda" {
            Some(RasterBackend::Cuda(map_tile_render_gpu::cuda::CudaRaster::new()?))
        } else if renderer == "cpu" {
            None
        } else {
            match Gpu::new().await {
                Ok(g)
                    if renderer == "auto" && map_tile_render_gpu::gpu::is_software(&g.adapter) =>
                {
                    tracing::info!(target: "map_tile_render_gpu", "only a software GPU adapter is available; selecting independent CPU renderer");
                    None
                }
                Ok(g) => Some(RasterBackend::Wgpu(g)),
                Err(_e) if renderer == "auto" && !require_hardware => {
                    tracing::warn!(target: "map_tile_render_gpu", "GPU not available; explicit CPU fallback");
                    None
                }
                Err(e) => return Err(e),
            }
        };
        let (backend, adapter, software, hardware_confirmed) = match &gpu {
            Some(RasterBackend::Cuda(g)) => ("cuda", Some(format!("{} (CUDA)", g.name)), false, true),
            Some(RasterBackend::Wgpu(g)) => ("gpu", Some(format!("{} ({:?})", g.adapter.name, g.adapter.backend)),
                map_tile_render_gpu::gpu::is_software(&g.adapter), map_tile_render_gpu::gpu::is_hardware(&g.adapter)),
            None => ("cpu", None, false, false),
        };
        let backend=backend.to_owned();
        let catalog = Arc::new(Catalog::new(conf.catalog)?);
        let patterns = PatternStore::from_env()?;
        if conf.builtin_preset.is_some() {
            builtin::install(&patterns)?;
        }
        let mut ids = HashMap::new();
        let mut layers = Vec::new();
        // Keep only an exact identity of decoded geometry. Root demo caches
        // are opt-in and never bind dynamic SQL, raster or archive data.
        let static_oblique_enabled=std::env::var("MAP_DISK_TILE_CACHE_MODE").is_ok_and(|v|v=="read-write"||v=="write")&&!request_guard::public_viewer_enabled();
        let mut static_oblique_identities:Vec<[u8;32]>=Vec::new();
        if conf.view.as_ref().is_some_and(|v| {
            !v.lon.is_finite()
                || !v.lat.is_finite()
                || v.lon.abs() > 180.
                || v.lat.abs() > 85.051129
                || v.zoom > MAX_ZOOM
        }) {
            bail!("invalid map view")
        }
        if conf.attribution.as_ref().is_some_and(|text| {
            text.trim().is_empty()
                || text.chars().count() > 1000
                || text.chars().any(char::is_control)
        }) {
            bail!("invalid data attribution (1..1000 visible characters)");
        }
        anyhow::ensure!(!conf.layers.iter().any(|l|external_mbtiles::registered(&l.id)),"external MBTiles alias namespace reserved");
        conf.layers.extend(external_mbtiles::discover(conf.layers.len()).await?);
        if conf.layers.len() > 128 {
            bail!("too many layers")
        }
        for mut c in conf.layers {
            if c.id.is_empty()
                || c.id.len() > 80
                || !c
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || ids.contains_key(&c.id)
            {
                bail!("invalid/duplicate layer id")
            }
            if c.min_zoom > c.max_zoom
                || c.max_zoom > MAX_ZOOM
                || !c.opacity.is_finite()
                || !(0.0..=1.0).contains(&c.opacity)
            {
                bail!("invalid zoom or opacity")
            }
            if !c.scale_range().valid() {
                bail!("invalid layer scale denominator range");
            }
            if let Some(preset) = conf.builtin_preset {
                if !matches!(c.kind, Kind::Raster | Kind::Hillshade) {
                    builtin::style(preset, &c.id, &mut c.style)?;
                }
            }
            c.style.validate()?;
            if (c.style.symbol_passes.is_some() || c.style.polygon_fills.is_some()) && matches!(c.kind,Kind::Raster|Kind::Hillshade) {
                bail!("symbol passes and polygon fills require vector layers");
            }
            if let Some(display)=&c.raster_display{
                anyhow::ensure!(matches!(c.kind,Kind::Raster),"raster display settings require a raster layer");
                display.validate()?;
            }
            if let Some(settings) = &c.hillshade {
                if !matches!(c.kind, Kind::Hillshade) {
                    bail!("hillshade settings require a hillshade layer");
                }
                settings.validate()?;
            }
            if let Some(p) = &c.style.pattern {
                if matches!(c.kind, Kind::Raster | Kind::Hillshade) {
                    bail!("pattern style requires a vector layer");
                }
                patterns
                    .get(&p.asset_id)
                    .context("configured pattern asset is unavailable")?;
            }
            if c.style.civil_symbols && matches!(c.kind, Kind::Raster | Kind::Hillshade) {
                bail!("civil symbols require vector layers");
            }
            if let Some(m) = &c.style.point_asset {
                if matches!(c.kind, Kind::Raster | Kind::Hillshade) {
                    bail!("point image style requires vector layer");
                }
                patterns
                    .get(&m.asset_id)
                    .context("configured point image asset unavailable")?;
            }
            if let Some(p) = &c.path {
                if p.is_relative() {
                    c.path = Some(config_path.parent().unwrap_or(Path::new(".")).join(p));
                }
            }
            let mut scene = None;
            let mut dsn = None;
            let catalog_leaf = catalog.leaf(&c.id).cloned();
            if catalog_leaf.is_some() && !matches!(c.kind, Kind::Postgis) {
                bail!("catalog tree leaf must reference a PostGIS layer");
            }
            if let Some(tolerance) = c.postgis_simplify_m {
                anyhow::ensure!(
                    matches!(c.kind, Kind::Postgis) && catalog_leaf.is_some()
                        && tolerance.is_finite() && (0.1..=1000.).contains(&tolerance),
                    "postgis_simplify_m requires a configured catalog PostGIS layer and 0.1..1000 metres"
                );
            }
            if c.vector_mbtiles.is_some() && (!matches!(c.kind,Kind::Vector)||c.dsn_env.is_some()||c.table.is_some()||c.geometry_column.is_some()) {bail!("vector_mbtiles requires kind vector and a configured local path");}
            anyhow::ensure!(c.source_store.is_some()==matches!(c.kind,Kind::Clickhouse|Kind::Geoparquet),"source_store is required only for ClickHouse/GeoParquet sources");
            match c.kind {
                Kind::Geojson | Kind::Vector => {
                    let p = c.path.as_deref().context("vector path required")?;
                    if let Some(settings)=&mut c.vector_mbtiles{
                        settings.inspect(p).await?;
                        let meta=settings.metadata.as_ref().context("missing vector MBTiles metadata")?;
                        c.min_zoom=c.min_zoom.max(meta.min_zoom);c.max_zoom=c.max_zoom.min(meta.max_zoom);
                        anyhow::ensure!(c.min_zoom<=c.max_zoom,"configured vector MBTiles zoom range has no native coverage");
                    }else{
                        // A vector MBTiles must never fall back to whole-file OGR extraction.
                        anyhow::ensure!(!p.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("mbtiles")||v.eq_ignore_ascii_case("rmsvector")),"vector MBTiles requires explicit vector_mbtiles layer selection");
                        let j = sources::load_vector(p, None).await?;
                        if static_oblique_enabled&&matches!(c.kind,Kind::Geojson){
                            use sha2::{Sha256,Digest};
                            // Streaming serialization avoids a duplicate full GeoJSON buffer.
                            struct HashWriter(Sha256);
                            impl std::io::Write for HashWriter{
                                fn write(&mut self,buf:&[u8])->std::io::Result<usize>{self.0.update(buf);Ok(buf.len())}
                                fn flush(&mut self)->std::io::Result<()>{Ok(())}
                            }
                            let mut writer=HashWriter(Sha256::new());
                            serde_json::to_writer(&mut writer,&j)?;
                            static_oblique_identities.push(writer.0.finalize().into());
                        }
                        let parsed=Scene::new(j)?;
                        anyhow::ensure!(c.style.symbol_passes.is_none()||parsed.metadata().point_parts==0,
                            "symbol passes require line/polygon geometry without point parts");
                        scene = Some(Arc::new(parsed));
                    }
                }
                Kind::Postgis => {
                    if let Some(binding) = &catalog_leaf {
                        if c.dsn_env.is_some()
                            || c.table.is_some()
                            || c.geometry_column.is_some()
                            || c.path.is_some()
                        {
                            bail!("catalog PostGIS layer must not repeat legacy connection/table settings");
                        }
                        dsn = Some(catalog.leaf_dsn(binding)?);
                    } else {
                        dsn = Some(
                            std::env::var(c.dsn_env.as_ref().context("dsn_env required")?)
                                .context("missing database environment variable")?,
                        );
                        if c.table.is_none() || c.geometry_column.is_none() {
                            bail!("PostGIS table/geometry_column required")
                        }
                    }
                }
                Kind::Clickhouse | Kind::Geoparquet => {
                    use map_tile_render_gpu::data::native_store::StoreKind;
                    anyhow::ensure!(c.geometry_column.is_none()&&c.vector_mbtiles.is_none()&&c.raster_mbtiles.is_none(),"native source geometry schema is fixed");
                    let kind=if matches!(c.kind,Kind::Clickhouse){StoreKind::Clickhouse}else{StoreKind::Geoparquet};
                    c.source_store.as_mut().context("missing native source store")?.prepare(kind,c.path.as_deref(),c.table.as_deref(),c.dsn_env.as_deref())?;
                }
                Kind::Raster | Kind::Hillshade => {
                    if let Some(meta)=&c.raster_mbtiles{anyhow::ensure!(matches!(c.kind,Kind::Raster),"mounted raster MBTiles requires raster kind");vector_mbtiles::verify_raster_revision(c.path.as_deref().context("raster MBTiles path required")?,meta)?;}
                    sources::validate_configured_raster(c.path.as_deref().context("raster path required")?)?;
                }
            }
            ids.insert(c.id.clone(), layers.len());
            let cache_source_alias=catalog_leaf.as_ref().map(|b|b.source_id().to_owned()).or_else(||c.dsn_env.clone()).unwrap_or_else(||c.id.clone());
            layers.push(Layer {
                cfg: c,
                cache_source_alias,
                query_group: None,
                scene,
                overlay:None,
                dsn,
                catalog_leaf,
                query:None,
            });
        }
        if catalog.leaf_ids().any(|id| !ids.contains_key(id)) {
            bail!("catalog tree references unknown layer id");
        }
        masks::validate_layers(&layers, &ids)?;
        let source_identities = source_cache::source_identities(&layers)?;
        let public_viewer = request_guard::public_viewer_enabled();
        let disk_cache=disk_tile_cache::DiskCache::configured(config_path,public_viewer)?;
        let oblique_disk_tiles=if static_oblique_identities.len()==layers.len(){disk_cache.as_ref().and_then(|d|d.bind_static_oblique(&static_oblique_identities))}else{None};
        let disk_write_only=!public_viewer&&std::env::var("MAP_DISK_TILE_CACHE_MODE").is_ok_and(|v|v=="write");
        let cache_bytes = (if public_viewer { 16 } else { 64 }) * tile_cache::MIB;
        let source_cache=source_cache::SourceCache::configured()?;
        Ok(Self {
            disk_cache,
            disk_write_only,
            disk_tiles:None,
            oblique_disk_tiles,
            source_cache,
            source_identities,
            diagnostics:diagnostics::DiagnosticStore::default(),
            project_slug: None,
            shared_store_files:Vec::new(),
            shared_dem:None,
            project_revision: None,
            direct_sql:false,
            tegola:None,
            tegola_activation_error:false,
            view: conf.view,
            attribution: conf.attribution,
            catalog,
            layers,
            ids,
            gpu: gpu.map(|g| Arc::new(Mutex::new(g))),
            backend,
            adapter,
            software,
            hardware_confirmed,
            permits: Arc::new(Semaphore::new(if public_viewer { 2 } else { 8 })),
            wms_permits: Arc::new(Semaphore::new(admission::active_limit())),
            ai: ai::AiService::from_env(),
            patterns,
            export_permits: Arc::new(Semaphore::new(1)),
            cache: Mutex::new(TilePngCache::new(
                256,
                cache_bytes,
                CacheBudget::new(cache_bytes),
            )),
        })
    }
    async fn tile(
        self: &Arc<Self>,
        id: usize,
        tile: Tile,
        style: Option<Style>,
        gpu: bool,
    ) -> ApiResult<Arc<Vec<u8>>> {
        self.tile_admitted(
            id,
            tile,
            style,
            gpu,
            false,
            None,
            scale_visibility::xyz(tile.z),
            false,
        )
        .await.map_err(diagnostics::SourceRenderFailure::strict)
    }
    // WMS and shared tiles share the global tile budget.
    async fn tile_wait_scale(
        self: &Arc<Self>,
        id: usize,
        tile: Tile,
        gpu: bool,
        scale: f64,
    ) -> ApiResult<Arc<Vec<u8>>> {
        self.tile_admitted(id, tile, None, gpu, true, None, scale, false)
            .await.map_err(diagnostics::SourceRenderFailure::strict)
    }
    async fn tile_wait_scale_diagnostic(self:&Arc<Self>,id:usize,tile:Tile,gpu:bool,scale:f64,fresh:bool)
        -> std::result::Result<Arc<Vec<u8>>,diagnostics::SourceRenderFailure>{
        self.tile_admitted(id,tile,None,gpu,true,None,scale,fresh).await
    }
    async fn tile_admitted(
        self: &Arc<Self>,
        id: usize,
        tile: Tile,
        style: Option<Style>,
        gpu: bool,
        wait: bool,
        prepared_scene: Option<Arc<Scene>>,
        scale: f64,
        fresh:bool,
    ) -> std::result::Result<Arc<Vec<u8>>,diagnostics::SourceRenderFailure> {
        let l = &self.layers[id];
        // Eligibility is per request, so do not read/write the tile cache when hidden.
        if !l.cfg.scale_range().includes(scale) {
            return Ok(transparent_tile());
        }
        if (l.cfg.min_zoom..=l.cfg.max_zoom).contains(&tile.z){
            raster_mbtiles::revision(l).map_err(fail)?;
            if let Some(settings)=&l.cfg.vector_mbtiles{
                vector_mbtiles::verify_revision(l.cfg.path.as_ref().ok_or_else(||bad("missing vector MBTiles path"))?,settings).map_err(fail)?;
            }
        }
        // Linked spatial masks may depend on live/immutable PostGIS even
        // when this target itself is a static local vector. The old
        // unversioned layer PNG must never hide a missing/replaced source
        // generation, and all active mask dependencies join the read fence.
        let s=style.clone().unwrap_or_else(||l.cfg.style.clone());
        let mut dynamic_mask=false;
        let mut tegola_mask=false;
        if (l.cfg.min_zoom..=l.cfg.max_zoom).contains(&tile.z){
            if let Some(mask)=&s.spatial_mask{
                for source in mask.sources.iter().filter(|source|source.active(tile.z)){
                    if let Some(dependency)=self.ids.get(&source.layer_id).map(|&i|&self.layers[i]){
                        if dependency.dsn.is_some()||dependency.cfg.source_store.is_some(){
                            dynamic_mask=true;
                            tegola_mask|=tegola_live::required(self,dependency);
                        }
                    }
                }
            }
        }
        let tegola_source=tegola_mask||l.dsn.is_some()&&(tegola_live::required(self,l));
        if tegola_source{tegola_live::active(self)?.verify(self).map_err(|_|tegola_live::unavailable())?;}
        let key = tile_cache::Key::Layer(id, tile, gpu);
        let cache_started=std::time::Instant::now();
        // Each independent raw-source cache must bypass the older unversioned
        // layer PNG. A pure-vector project with neither cache still uses it.
        let source_cached=dynamic_mask||l.dsn.is_some()||l.cfg.source_store.is_some()
            || (matches!(l.cfg.kind,Kind::Raster|Kind::Hillshade)&&l.cfg.raster_mbtiles.is_none()&&map_tile_render_gpu::raster_cache::configured());
        if !self.direct_sql && style.is_none() && !source_cached {
            let mut cache=self.cache.lock().unwrap();
            // Explicit refresh must discard stale per-raster bytes, not just
            // bypass the final composite. Failed reads never write.
            if fresh{cache.remove(&key);}
            else if let Some(data)=cache.get_fresh(&key){
                observability::layer_stage("tile_cache",&l.cfg.id,id,cache_started.elapsed(),"hit");
                return Ok(data);
            }
        }
        observability::layer_stage("tile_cache",&l.cfg.id,id,cache_started.elapsed(),if !self.direct_sql&&style.is_none()&&!fresh&&!source_cached{"miss"}else{"bypass"});
        // A mask may read another source; resolve BEFORE taking the target
        // render permit to avoid recursive semaphore admission.
        let mut atlas = masks::MaskAtlas::default();
        let mask_id = if tile.z >= l.cfg.min_zoom && tile.z <= l.cfg.max_zoom {
            atlas
                .resolve(self, id, tile, s.spatial_mask.as_ref(), wait, fresh)
                .await?
        } else {
            0
        };
        let busy = || {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "renderer busy; retry".into(),
            )
        };
        let queue=observability::Stage::start("tile_queue");
        let permit = if wait {
            self.permits
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| busy())?
        } else {
            self.permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| busy())?
        };
        queue.finish("ok");
        let result = if tile.z < l.cfg.min_zoom || tile.z > l.cfg.max_zoom {
            transparent_tile()
        } else {
            if s.symbol_passes.is_some() &&
                (matches!(l.cfg.kind, Kind::Raster | Kind::Hillshade)
                    || l.scene.as_ref().is_some_and(|scene|scene.metadata().point_parts>0)) {
                return Err(bad("symbol passes require line/polygon geometry without point parts").into());
            }
            if (s.pattern.is_some() || s.point_asset.is_some() || s.civil_symbols || s.polygon_fills.is_some())
                && matches!(l.cfg.kind, Kind::Raster | Kind::Hillshade)
            {
                return Err(bad("image symbol requires vector layer").into());
            }
            match l.cfg.kind {
                Kind::Raster => {
                    let started=std::time::Instant::now();
                    let result=if l.cfg.raster_mbtiles.is_some(){raster_mbtiles::render(l,tile,false).await.map(|v|v.0)}else if self.direct_sql{sources::raster_tile_uncached(l.cfg.path.as_ref().unwrap(),tile.bounds(),SIZE,l.cfg.raster_display.as_ref()).await}else{sources::raster_tile_with_display(l.cfg.path.as_ref().unwrap(),tile.bounds(),SIZE,l.cfg.raster_display.as_ref(),fresh).await};
                    observability::layer_stage("raster_source",&l.cfg.id,id,started.elapsed(),if result.is_ok(){"ok"}else{"error"});
                    if let Err(ref error)=result{observability::source_failed(&l.cfg.id,id,observability::source_error(error));}
                    Arc::new(result.map_err(|e|diagnostics::SourceRenderFailure::from_source(e,id))?)
                },
                Kind::Hillshade => {
                    let started=std::time::Instant::now();
                    let settings=l.cfg.hillshade.clone().unwrap_or_default();let result=if self.direct_sql{sources::hillshade_tile_uncached(l.cfg.path.as_ref().unwrap(),tile.bounds(),SIZE,&settings).await}else{sources::hillshade_tile_fresh(l.cfg.path.as_ref().unwrap(),tile.bounds(),SIZE,&settings,fresh).await};
                    observability::layer_stage("hillshade_source",&l.cfg.id,id,started.elapsed(),if result.is_ok(){"ok"}else{"error"});
                    if let Err(ref error)=result{observability::source_failed(&l.cfg.id,id,observability::source_error(error));}
                    Arc::new(result.map_err(|e|diagnostics::SourceRenderFailure::from_source(e,id))?)
                },
                _ => {
                    let local = prepared_scene.or_else(|| l.scene.clone());
                    let overlay=l.overlay.clone();
                    let dynamic = if local.is_none() {
                        if let Some(settings)=&l.cfg.vector_mbtiles {
                            let path=l.cfg.path.as_ref().ok_or_else(||bad("missing vector MBTiles path"))?;
                            Some(scene_cache::FetchedVector::plain(vector_mbtiles::fetch(path,settings,tile,tile.lonlat_bounds(s.query_padding_for_zoom(tile.z)),s.feature_zoom.as_ref()).await.map_err(fail)?))
                        }else{
                        let bbox = tile.lonlat_bounds(s.query_padding_for_zoom(tile.z));
                        let j = source_cache::fetch_vector_diagnostic_with_tile(
                            self,
                            id,
                            bbox,
                            s.feature_zoom.as_ref().map(|r| (r, tile.z)),
                            None,fresh,None,Some(tile),None,Some(&s),true,
                        )
                        .await?;
                        Some(j)
                        }
                    } else {
                        None
                    };
                    let dev = self.gpu.clone();
                    let asset = if let Some(p) = &s.pattern {
                        let store = self.patterns.clone();
                        let id = p.asset_id.clone();
                        Some(
                            tokio::task::spawn_blocking(move || store.get(&id))
                                .await
                                .map_err(|e| fail(e.into()))?
                                .map_err(|_| bad("pattern asset missing or store disabled"))?,
                        )
                    } else {
                        None
                    };
                    let marker_asset = if let Some(m) = &s.point_asset {
                        let store = self.patterns.clone();
                        let id = m.asset_id.clone();
                        Some(
                            tokio::task::spawn_blocking(move || store.get(&id))
                                .await
                                .map_err(|e| fail(e.into()))?
                                .map_err(|_| bad("point image asset missing or store disabled"))?,
                        )
                    } else {
                        None
                    };
                    let render_id=observability::request_id();
                    let layer_id=l.cfg.id.clone();
                    let backend=if gpu{self.backend.clone()}else{"cpu".to_owned()};
                    let blocking_started=std::time::Instant::now();
                    let result=tokio::task::spawn_blocking(move || -> Result<Arc<Vec<u8>>> {
                        let _permit = permit;
                        let geometry_started=std::time::Instant::now();
                        let scene = match local {
                            Some(s) => s,
                            None => {
                                let payload=dynamic.context("missing dynamic vector source")?;
                                if overlay.is_some(){Arc::new(merge_drawing_scene(Scene::new(payload.into_json()?)?,overlay.as_ref())?)}
                                else{payload.prepare()?.0}
                            },
                        };
                        let (mut base, mut geometry_style) = (None, s.clone());
                        if let Some(p) = &s.pattern {
                            let asset = asset.as_ref().context("missing pattern asset")?;
                            let coverage = scene.polygon_coverage_with_style(tile, &s)?;
                            if !coverage.is_empty() {
                                base = Some(pattern::fill(tile, &cpu(&coverage), s.fill, p, asset));
                            }
                            geometry_style.fill[3] = 0.;
                        }
                        let (verts, ordered_raster)=if !gpu{
                            match scene.cpu_geometry_output(tile,&geometry_style,mask_id)?{
                                CpuGeometryOutput::Mesh(v)=>(v,None),
                                CpuGeometryOutput::Raster(r)=>(Vec::new(),Some(r)),
                            }
                        }else if backend=="cuda"{(scene.vertices_masked_dense_polygons(tile,&geometry_style,mask_id)?,None)}
                        else{(scene.vertices_masked(tile,&geometry_style,mask_id)?,None)};
                        let no_geometry=verts.is_empty()&&ordered_raster.is_none();
                        observability::blocking_stage(render_id,"geometry",&layer_id,id,&backend,geometry_started.elapsed());
                        let labels_active =
                            s.label.as_ref().is_some_and(|label| label.active(tile.z));
                        if no_geometry
                            && !labels_active
                            && base.is_none()
                            && marker_asset.is_none()
                            && !s.civil_symbols
                        {
                            return Ok(transparent_tile());
                        }
                        let raster_started=std::time::Instant::now();
                        let mut rgba = if let Some(raster)=ordered_raster { raster } else if verts.is_empty() {
                            vec![0; SIZE as usize * SIZE as usize * 4]
                        } else if gpu {
                            dev.context("GPU unavailable")?
                                .lock()
                                .map_err(|_| anyhow::anyhow!("GPU mutex poisoned"))?
                                .render_masked(&verts, &atlas.coverage,map_tile_render_gpu::cuda::CudaTrace{request_id:render_id,z:tile.z,x:tile.x,y:tile.y})?
                        } else {
                            cpu_masked(&verts, &atlas.coverage)
                        };
                        observability::blocking_stage(render_id,"rasterize",&layer_id,id,&backend,raster_started.elapsed());
                        let labels_started=std::time::Instant::now();
                        if let Some(ref mut fill) = base {
                            pattern::overlay(fill, &rgba);
                            std::mem::swap(fill, &mut rgba);
                        }
                        let marker_layout = match (&s.point_asset, &marker_asset) {
                            (Some(m), Some(a)) => Some(MarkerLayout::new(m, &a.pixels)?),
                            _ => None,
                        };
                        let marked = match (&marker_layout, &marker_asset) {
                            (Some(layout), Some(a)) => {
                                scene.paint_markers(tile, &s, layout, &a.pixels, &mut rgba)?
                            }
                            _ => 0,
                        };
                        let marked = marked + scene.paint_civil_symbols(tile, &s, &mut rgba)?;
                        let painted = scene.paint_labels_with_marker(
                            tile,
                            &s,
                            marker_layout.as_ref(),
                            &mut rgba,
                        )?;
                        observability::blocking_stage(render_id,"labels_symbols",&layer_id,id,&backend,labels_started.elapsed());
                        if no_geometry && painted == 0 && marked == 0 && base.is_none() {
                            return Ok(transparent_tile());
                        }
                        let encode_started=std::time::Instant::now();
                        let bytes=png(&rgba)?;
                        observability::blocking_stage(render_id,"png_encode",&layer_id,id,&backend,encode_started.elapsed());
                        Ok(Arc::new(bytes))
                    })
                    .await
                    .map_err(|e| fail(e.into()))?;
                    observability::layer_stage("tile_render",&l.cfg.id,id,blocking_started.elapsed(),if result.is_ok(){"ok"}else{"error"});
                    result.map_err(fail)?
                }
            }
        };
        let data = result;
        if tegola_source{tegola_live::active(self)?.verify(self).map_err(|_|tegola_live::unavailable())?;}
        if !self.direct_sql && style.is_none() && !source_cached {
            self.cache.lock().unwrap().put(key, data.clone());
        }
        Ok(data)
    }
    fn use_gpu(&self, p: Option<&str>) -> ApiResult<bool> {
        match p.unwrap_or("auto") {
            "auto" => Ok(self.gpu.is_some()),
            "cpu" => Ok(false),
            "gpu" if self.gpu.is_some() => Ok(true),
            "gpu" => Err(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "GPU unavailable".into(),
            )),
            _ => Err(bad("renderer must be cpu, gpu or auto")),
        }
    }
}
fn docs_content(language: Option<&str>) -> &'static str {
    match language {
        Some("en") => include_str!("../../web/docs.en.html"),
        _ => include_str!("../../web/docs.html"),
    }
}
async fn docs(Query(params): Query<HashMap<String, String>>) -> Html<&'static str> {
    Html(docs_content(params.get("lang").map(String::as_str)))
}

#[cfg(test)]
#[test]
fn docs_language_selects_only_supported_static_pages() {
    assert!(docs_content(None).contains("<html lang=\"ru\">"));
    assert!(docs_content(Some("en")).contains("<html lang=\"en\">"));
    assert!(docs_content(Some("en")).contains("From data to a finished map"));
    assert!(docs_content(Some("../unknown")).contains("<html lang=\"ru\">"));
}
async fn builtin_symbols(State(s): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    let store = s.patterns.clone();
    Ok(Json(
        tokio::task::spawn_blocking(move || builtin::list(&store))
            .await
            .map_err(|e| fail(e.into()))?
            .map_err(fail)?,
    ))
}
async fn health(State(s): State<Shared>) -> Json<serde_json::Value> {
    let style_features=serde_json::json!({"linked_styles":true,"project_palettes":true,"style_expressions":true,"raster_display":true,"symbol_passes":true,"polygon_fills":true,"labels":true,"curved_labels":true,"dash":true,"casing":true,"symbol":true,"hatch":true,"pattern":s.patterns.enabled(),"point_asset":s.patterns.enabled(),"point_outline":true,"feature_fill":true,"spatial_mask":true,"civil_symbols":true,"shared_overlap":true,"composite_batch":true,"composite_preview":true,"partial_composite":!request_guard::public_viewer_enabled(),"layer_blend":true,"blend_modes":map_tile_render_gpu::blend::BlendMode::ALL,"vector_mvt":mvt::enabled(),"aggregate_vector_mvt":mvt::aggregate_enabled(),"max_composite_layers":composite::MAX_COMPOSITE_LAYERS,"road_network":true,"line_grade":true,"line_options":true,"max_shared_layers":composite::MAX_SHARED_LAYERS});
    let mut health=serde_json::json!({"status":"ok","public_viewer":request_guard::public_viewer_enabled(),"project":s.project_slug,"project_revision":s.project_revision,"backend":s.backend,"gpu_available":s.gpu.is_some(),"adapter":s.adapter,"software":s.software,"hardware_confirmed":s.hardware_confirmed,"view":s.view,"attribution":s.attribution,"label_fonts":labels::available_fonts(),"postgis_source":s.source_cache.stats(),"tegola_cache":tegola_live::status(&s),"full_vector_archive":full_vector_native::stats(),"raster_source_cache":map_tile_render_gpu::raster_cache::stats(),"disk_tile_cache":s.disk_tiles.as_ref().map(|b|b.stats()).unwrap_or_else(||serde_json::json!({"enabled":false,"mode":"off"})),"partial_render_receipts":s.diagnostics.receipt_count(),"observability":observability::snapshot(),"style_features":style_features,"oblique3d":!request_guard::public_viewer_enabled(),"oblique_disk_tile_cache":s.disk_tiles.as_ref().or(s.oblique_disk_tiles.as_ref()).map(|b|b.stats()).unwrap_or_else(||serde_json::json!({"enabled":false,"mode":"off"}))});
    health["render_admission"] = admission::snapshot();
    health["postgis_pool"] = map_tile_render_gpu::postgis_pool_snapshot();
    Json(health)
}
async fn label_font_catalog() -> Json<Vec<labels::FontCatalogEntry>> {
    Json(labels::font_catalog())
}
async fn label_font_preview(Query(face): Query<labels::FontFace>) -> ApiResult<Response> {
    let data = tokio::task::spawn_blocking(move || labels::font_preview(face))
        .await
        .map_err(|e| fail(e.into()))?
        .map_err(bad)?;
    Ok(image_response(data))
}
async fn layers(State(s): State<Shared>) -> Json<Vec<serde_json::Value>> {
    Json(s.layers.iter().map(|l|{
        let c=&l.cfg;
        let mut val=serde_json::json!({"id":c.id,"title":c.title,"kind":c.kind,"visible":c.visible,"opacity":c.opacity,"blend_mode":c.blend_mode,"min_zoom":c.min_zoom,"max_zoom":c.max_zoom,"min_scale_denominator":c.min_scale_denominator,"max_scale_denominator":c.max_scale_denominator,"mvt_eligible":mvt::supported(l),"aggregate_mvt_eligible":mvt::aggregate_supported(l),"queryable":inspector::queryable(l),"attributes_queryable":inspector::attributes_queryable(l)});
        if let Some(store)=&c.source_store{val["source_revision"]=serde_json::json!(store.revision);val["source_access"]=serde_json::json!("direct-uncached");val["source_filter_profile"]=serde_json::json!("typed-json-properties");}
        if matches!(c.kind,Kind::Raster){val["raster_display"]=serde_json::to_value(c.raster_display.clone().unwrap_or_default()).unwrap();}
        if let Some(meta)=&c.raster_mbtiles{val["external_mbtiles"]=serde_json::json!(external_mbtiles::registered(&c.id));val["raster_tile_format"]=serde_json::json!(meta.format);val["raster_tile_native_size"]=serde_json::json!(meta.tile_size);val["raster_tile_native_zoom"]=serde_json::json!([meta.min_zoom,meta.max_zoom]);val["raster_tile_bounds"]=serde_json::json!(meta.bounds);}
        if matches!(c.kind,Kind::Hillshade){val["hillshade"]=serde_json::to_value(c.hillshade.clone().unwrap_or_default()).unwrap();}
        if !matches!(c.kind,Kind::Raster|Kind::Hillshade){val["style"]=serde_json::to_value(&c.style).unwrap();}
        if let Some(scene)=&l.scene {
            let metadata=scene.metadata();
            val["geometry_type"]=serde_json::json!(metadata.geometry_type);
            val["feature_count"]=serde_json::json!(metadata.feature_count);
            if !request_guard::public_viewer_enabled() { val["field_hints"]=scene.agent_file_profile()["fields"].clone(); }
            val["geometry_parts"]=serde_json::json!({"points":metadata.point_parts,"lines":metadata.line_parts,"polygons":metadata.polygon_parts});
        }
        if let Some(m)=&c.vector_mbtiles{val["vector_tile_layer"]=serde_json::json!(m.layer);val["vector_tile_fields"]=serde_json::json!(m.metadata.as_ref().map(|v|&v.fields));if !m.full_features{if let Some(meta)=&m.metadata{val["external_mbtiles"]=serde_json::json!(external_mbtiles::registered(&c.id));val["vector_tile_bounds"]=serde_json::json!(meta.bounds);val["vector_tile_native_zoom"]=serde_json::json!([meta.min_zoom,meta.max_zoom]);}}if m.full_features{val["vector_snapshot"]=serde_json::json!({"sealed":true,"source_filter_frozen":true,"scope":"all_available_filtered_source_rows","native_zoom":[0,22],"feature_count":m.metadata.as_ref().and_then(|v|v.feature_count),"bounds":m.metadata.as_ref().and_then(|v|v.bounds)});}}
        val["local_additions_eligible"]=serde_json::json!(l.overlay.is_none() && c.vector_mbtiles.is_none() && !matches!(c.kind,Kind::Raster|Kind::Hillshade) && c.style.spatial_mask.is_none() && (l.scene.is_some()||l.catalog_leaf.as_ref().is_some_and(|b|b.filter.is_none())) && !s.layers.iter().any(|other|other.cfg.style.spatial_mask.as_ref().is_some_and(|m|m.sources.iter().any(|src|src.layer_id==c.id))));
        if let Some((_,kind))=&l.overlay {val["geometry_type"]=serde_json::json!(drawing_geometry_name(*kind));val["local_additions"]=serde_json::json!(true);}
        if let Some(binding)=&l.catalog_leaf{
            val["source_id"]=serde_json::json!(binding.source_id());
            val["table_id"]=serde_json::json!(binding.table.id);
        }
        val
    }).collect())
}
#[derive(Deserialize)]
struct TileQuery {
    style: Option<String>,
    renderer: Option<String>,
}
fn image_response(data: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "private, max-age=30"),
        ],
        data,
    )
        .into_response()
}
async fn tile(
    State(s): State<Shared>,
    AxPath((id, z, x, y)): AxPath<(String, u8, u32, String)>,
    Query(q): Query<TileQuery>,
) -> ApiResult<Response> {
    let y = y
        .strip_suffix(".png")
        .ok_or_else(|| bad("tile must end with .png"))?
        .parse::<u32>()
        .map_err(bad)?;
    let t = Tile::new(z, x, y).map_err(bad)?;
    let idx = *s
        .ids
        .get(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "unknown layer".into()))?;
    let style = q
        .style
        .map(|v| -> ApiResult<Style> {
            if v.len() > 4096 {
                return Err(bad("style too large"));
            }
            let s: Style = serde_json::from_str(&v).map_err(bad)?;
            s.validate().map_err(bad)?;
            Ok(s)
        })
        .transpose()?;
    let gpu = s.use_gpu(q.renderer.as_deref())?;
    let data = s.tile(idx, t, style, gpu).await?;
    Ok(image_response((*data).clone()))
}
// Public images may include an already-normalized bundled library, but
// runtime must never populate or mutate it. Check the entire small tree
// before App::new can call builtin::install. Ordinary local mode is unchanged.
fn validate_public_storage() -> Result<()> {
    if !request_guard::public_viewer_enabled() {
        return Ok(());
    }
    if std::env::var_os("MAP_PROJECTS_DIR").is_some_and(|path| !path.is_empty()) {
        bail!("public viewer requires project storage to be disabled");
    }
    let Some(path) = std::env::var_os("MAP_PATTERNS_DIR").filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    let mut pending = vec![PathBuf::from(path)];
    let mut count = 0;
    while let Some(path) = pending.pop() {
        count += 1;
        if count > 512 {
            bail!("public viewer bundled pattern tree exceeds the read-only limit");
        }
        let metadata = std::fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() || !metadata.permissions().readonly() {
            bail!("public viewer pattern assets must be immutable and not symlinks");
        }
        if metadata.is_dir() {
            for entry in std::fs::read_dir(&path)? {
                pending.push(entry?.path());
                if pending.len() + count > 512 {
                    bail!("public viewer bundled pattern tree exceeds the read-only limit");
                }
            }
        } else if !metadata.is_file() {
            bail!("public viewer pattern tree must contain files or directories only");
        }
    }
    Ok(())
}

pub(crate) async fn run() -> Result<()> {
    observability::init()?;
    // Packaging step: normalize only server-bundled public assets once into
    // a build directory, without opening the HTTP listener or loading data.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--install-builtin-patterns")) {
        builtin::install(&PatternStore::from_env()?)?;
        println!("Installed bundled pattern library");
        return Ok(());
    }
    let diagnostic=std::env::args_os().nth(1);
    if diagnostic.as_deref() == Some(std::ffi::OsStr::new("--cuda-info"))
        || (diagnostic.as_deref() == Some(std::ffi::OsStr::new("--gpu-info"))
            && std::env::var("MAP_RENDERER").as_deref()==Ok("cuda")) {
        let gpu=map_tile_render_gpu::cuda::CudaRaster::new()?;
        println!("{}",gpu.info());
        return Ok(());
    }
    if diagnostic.as_deref() == Some(std::ffi::OsStr::new("--gpu-info")) {
        let gpu = Gpu::new().await?;
        println!(
            "{}",
            serde_json::json!({
                "adapter":gpu.adapter.name,
                "vendor":format!("0x{:04x}",gpu.adapter.vendor),
                "device":format!("0x{:04x}",gpu.adapter.device),
                "backend":format!("{:?}",gpu.adapter.backend),
                "device_type":format!("{:?}",gpu.adapter.device_type),
                "software":map_tile_render_gpu::gpu::is_software(&gpu.adapter),
                "hardware_confirmed":map_tile_render_gpu::gpu::is_hardware(&gpu.adapter)
            })
        );
        return Ok(());
    }
    let config = std::env::var("MAP_CONFIG").unwrap_or_else(|_| "config.json".into());
    validate_public_storage()?;
    wms::configure_workers()?;
    map_tile_render_gpu::configure_postgis_pool()?;
    admission::configure()?;
    let request_policy = request_guard::RequestPolicy::from_env()?;
    let app = Arc::new(App::new(Path::new(&config)).await?);
    // Probe the bounded installed face catalog before serving health. App::new
    // already prepares configured label faces; other outlines are lazy.
    let font_count = labels::available_fonts().len();
    tracing::info!(target: "map_tile_render_gpu", font_count, backend=%app.backend,adapter=?app.adapter,software=app.software,layers=app.layers.len(),"map renderer ready");
    tracing::info!(target:"map_tile_render_gpu", "Tegola is the only generated vector cache; direct external source stores are uncached");
    let catalog_router = catalog::router(app.catalog.clone());
    let pattern_router = pattern::router(app.patterns.clone());
    let project_store = map_tile_render_gpu::project::ProjectStore::from_env()?;
    if request_guard::public_viewer_enabled() && project_store.enabled() {
        bail!("public viewer requires project storage to be disabled");
    }
    if std::env::var("MAP_EXAMPLE_SEED_PRESETS").as_deref() == Ok("1") {
        live_projects::seed_example_presets(project_store.clone(), app.clone()).await?;
    }
    live_projects::refresh_existing_builtin_styles(project_store.clone(),app.clone()).await;
    let default_project=live_projects::seed_tegola_example(project_store.clone(),app.clone()).await;
    let project_router = live_projects::router_with_default(project_store.clone(), app.clone(),default_project);
    let router = Router::new()
        .route("/docs", get(docs))
        .route("/healthz", get(health))
        .route("/fonts", get(label_font_catalog))
        .route("/fonts/preview", get(label_font_preview))
        .route("/ai/style/status", get(ai::status))
        .route("/ai/agent/status", get(ai_agent::status))
        .route(
            "/ai/agent",
            post(ai_agent::run).layer(DefaultBodyLimit::max(ai_agent::BODY_BYTES)),
        )
        .route(
            "/ai/settings",
            get(ai_chat::settings)
                .post(ai_chat::change_settings)
                .layer(DefaultBodyLimit::max(ai::REQUEST_BYTES)),
        )
        .route(
            "/ai/chat",
            post(ai_chat::chat).layer(DefaultBodyLimit::max(ai_chat::chat_body_limit())),
        )
        .route(
            "/ai/project-style",
            post(ai_project::generate).layer(DefaultBodyLimit::max(ai_project::BODY_BYTES)),
        )
        .route(
            "/ai/reference/pdf",
            post(pdf_reference::parse_pdf).layer(DefaultBodyLimit::max(pdf_reference::PDF_BYTES)),
        )
        .route(
            "/ai/style/generate",
            post(ai::generate).layer(DefaultBodyLimit::max(ai::REQUEST_BYTES)),
        )
        .route("/layers", get(layers))
        .route("/tilejson/{id}", get(discovery::tilejson))
        .route("/legend", get(discovery::root_legend))
        .route("/builtin-symbols", get(builtin_symbols))
        .route("/wms", get(wms::wms))
        .route("/wmts", get(wmts::wmts))
        .route("/ogc", get(wmts::ogc_landing))
        .route("/ogc/{*path}", get(wmts::ogc_path))
        .route("/layers/{id}/attributes", get(inspector::root_page))
        .route("/diagnostics/{receipt}",get(diagnostics::root_receipt))
        .route("/wms/capabilities", get(wms::large_capabilities))
        .route("/wms/projections", get(wms::projections))
        .route("/wms/plan", post(wms::extent_plan).layer(DefaultBodyLimit::max(16 * 1024)))
        .route("/exports/sheets/capabilities", get(sheets::capabilities))
        .route("/exports/sheets/progress",get(sheets::progress))
        .route("/exports/sheets/cancel",post(sheets::cancel).layer(DefaultBodyLimit::max(1024)))
        .route("/exports/sheets/plan", post(sheets::plan).layer(DefaultBodyLimit::max(32 * 1024)))
        .route("/exports/sheets", post(sheets::download).layer(DefaultBodyLimit::max(32 * 1024)))
        .route("/exports/xyz/capabilities", get(export::capabilities))
        .route(
            "/exports/xyz",
            post(export::download_json).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/exports/xyz/download",
            post(export::download_form).layer(DefaultBodyLimit::max(96 * 1024)),
        )
        .route("/tiles/{id}/{z}/{x}/{y}", get(tile))
        .route("/mvt/{id}/{z}/{x}/{y}", get(mvt::tile))
        .route("/mvt-tilejson/{id}", get(mvt::vector_tilejson))
        .route("/raster-mbtiles/{id}/{z}/{x}/{y}", get(raster_mbtiles::tile))
        .route("/raster-mbtiles-tilejson/{id}", get(raster_mbtiles::tilejson))
        .route("/mvt-composite/{z}/{x}/{y}", get(mvt::aggregate))
        .route("/tiles3d/capabilities", get(oblique::capabilities))
        .route("/tiles3d/{z}/{x}/{y}", get(oblique::tile))
        .route("/viewport3d/{z}", get(oblique::viewport))
        .route("/scene3d/{z}/{x}/{y}/{file}", get(oblique::live))
        .route("/scene3d/gallery/{file}", get(scene_gallery::serve))
        .route("/api/store/pbf/resolve", get(store_pbf::resolve))
        .route("/api/store/mbtiles/inspect", get(store_mbtiles::inspect))
        .route("/metatiles/capabilities", get(metatile::capabilities))
        .route("/metatiles/{z}/{x}/{y}", get(metatile::render))
        .route(
            "/composite/{z}/{x}/{y}",
            get(composite::composite_xyz)
                .post(composite::composite_preview)
                .layer(DefaultBodyLimit::max(composite::PREVIEW_BODY_BYTES)),
        )
        .with_state(app)
        .merge(catalog_router)
        .merge(pattern_router)
        .merge(terrain::router()?)
        .merge(place_search::router().await)
        .merge(web::router()?)
        .merge(map_tile_render_gpu::project::active_storage_router(
            project_store.clone(),
        ))
        .merge(map_tile_render_gpu::project::router(project_store))
        .merge(project_router)
        .layer(axum::middleware::from_fn_with_state(admission::global(), admission::guard))
        .layer(axum::middleware::from_fn_with_state(
            request_policy,
            request_guard::guard,
        ))
        .layer(axum::middleware::from_fn(observability::request));
    // Dockerfile deliberately binds internally to 0.0.0.0 and Compose
    // publishes only the loopback host port. Native default is loopback.
    let addr = std::env::var("MAP_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    axum::serve(
        tokio::net::TcpListener::bind(&addr).await?,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tile_cache_tests {
    use super::*;
    #[tokio::test]
    async fn cuda_failure_http_contract(){
        use map_tile_render_gpu::render_failure::{RenderWorkLimit,CudaDriverFailure};
        let cases=[
            (anyhow::Error::new(RenderWorkLimit("cuda_raster_budget","CUDA raster work exceeds bounded spatial batches")),422,"cuda_raster_budget"),
            (anyhow::Error::new(RenderWorkLimit("cuda_vertex_budget","CUDA triangle vertex budget exceeded")),422,"cuda_vertex_budget"),
            (anyhow::Error::new(CudaDriverFailure{operation:"cuMemAlloc",status:2}),503,"cuda_driver_error"),
            (anyhow::Error::new(CudaDriverFailure{operation:"cuLaunchKernel",status:1}),500,"cuda_driver_error"),
        ];
        for (error,status,code) in cases{
            let response=fail(error.context("private path /secret/password")).at("base_raster",None).into_response();
            assert_eq!(response.status().as_u16(),status);
            assert_eq!(response.headers()[header::CACHE_CONTROL],"no-store");
            let body=axum::body::to_bytes(response.into_body(),8192).await.unwrap();
            let text=std::str::from_utf8(&body).unwrap();
            assert!(!text.contains("private")&&!text.contains("password"));
            let json:serde_json::Value=serde_json::from_slice(&body).unwrap();
            assert_eq!(json["code"],code);
            assert_eq!(json["stage"],"base_raster");
            assert_eq!(json["retryable"],false);
        }
    }

    #[tokio::test]
    async fn font_catalog_http_and_bounded_preview() {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;
        let routes = Router::new()
            .route("/fonts", get(label_font_catalog))
            .route("/fonts/preview", get(label_font_preview));
        let response = routes
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/fonts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let catalog: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert!(catalog
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["face"]["font_family"] == "dejavu_sans"));
        let uri = "/fonts/preview?font_family=dejavu_sans&font_weight=regular&font_slant=normal";
        let preview = routes
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        assert_eq!(preview.headers()[header::CONTENT_TYPE], "image/png");
        let body = to_bytes(preview.into_body(), 128 * 1024).await.unwrap();
        assert_eq!(
            image::load_from_memory(&body)
                .unwrap()
                .to_rgba8()
                .dimensions(),
            (384, 48)
        );
        for uri in [
            "/fonts/preview?font_family=../../etc/passwd&font_weight=regular&font_slant=normal",
            "/fonts/preview?font_family=dejavu_sans&font_weight=regular",
            "/fonts/preview?font_family=dejavu_sans&font_weight=regular&font_slant=normal&text=arbitrary"
        ] {
            let response=routes.clone().oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(response.status(),StatusCode::BAD_REQUEST);
        }
    }
    #[test]
    fn shared_transparent_png() {
        let a = transparent_tile();
        let b = transparent_tile();
        assert!(Arc::ptr_eq(&a, &b));
        let img = image::load_from_memory(a.as_ref()).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (SIZE, SIZE));
        assert!(img.as_raw().iter().all(|v| *v == 0));
    }
}
