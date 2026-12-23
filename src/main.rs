mod ai;
mod export;
mod web;
mod wms;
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
    catalog::{self, Catalog, CatalogConfig, LeafBinding},
    sources,
};
use map_tile_render_gpu::{
    geometry::{Scene, Style},
    gpu::{cpu, png, Gpu},
    tile::{Tile, MAX_ZOOM, SIZE},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Geojson,
    Vector,
    Postgis,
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
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default = "one")]
    opacity: f32,
    #[serde(default)]
    min_zoom: u8,
    #[serde(default = "max_zoom")]
    max_zoom: u8,
    #[serde(default)]
    style: Style,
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
    dsn: Option<String>,
    catalog_leaf: Option<LeafBinding>,
}
struct App {
    view: Option<View>,
    attribution: Option<String>,
    layers: Vec<Layer>,
    catalog: Arc<Catalog>,
    ids: HashMap<String, usize>,
    gpu: Option<Arc<Mutex<Gpu>>>,
    backend: String,
    adapter: Option<String>,
    software: bool,
    permits: Arc<Semaphore>,
    wms_permits: Arc<Semaphore>,
    ai: ai::AiService,
    export_permits: Arc<Semaphore>,
    cache: Mutex<LruCache<(usize, Tile, bool), (Instant, Arc<Vec<u8>>)>>,
}
type Shared = Arc<App>;
type ApiResult<T> = std::result::Result<T, ApiError>;
struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"error":self.1}))).into_response()
    }
}
fn bad(msg: impl ToString) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.to_string())
}
fn fail(e: anyhow::Error) -> ApiError {
    tracing::warn!(error=%e,"render failed");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "render failed; check server logs".into(),
    )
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
        let conf: Config = serde_json::from_slice(&std::fs::read(config_path)?)
            .context("invalid configuration")?;
        if !matches!(conf.renderer.as_str(), "auto" | "cpu" | "gpu") {
            bail!("renderer must be auto, cpu or gpu")
        }
        let renderer = std::env::var("MAP_RENDERER").unwrap_or(conf.renderer);
        if !matches!(renderer.as_str(), "auto" | "cpu" | "gpu") {
            bail!("MAP_RENDERER must be auto, cpu or gpu")
        }
        let gpu = if renderer == "cpu" {
            None
        } else {
            match Gpu::new().await {
                Ok(g) if renderer == "auto" && g.adapter.device_type == wgpu::DeviceType::Cpu => {
                    tracing::info!("only a software GPU adapter is available; selecting independent CPU renderer");
                    None
                }
                Ok(g) => Some(g),
                Err(e) if renderer == "auto" => {
                    tracing::warn!(%e,"GPU not available; explicit CPU fallback");
                    None
                }
                Err(e) => return Err(e),
            }
        };
        let adapter = gpu
            .as_ref()
            .map(|g| format!("{} ({:?})", g.adapter.name, g.adapter.backend));
        let software = gpu
            .as_ref()
            .is_some_and(|g| g.adapter.device_type == wgpu::DeviceType::Cpu);
        let backend = if gpu.is_some() { "gpu" } else { "cpu" }.to_owned();
        let catalog = Arc::new(Catalog::new(conf.catalog)?);
        let mut ids = HashMap::new();
        let mut layers = Vec::new();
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
            c.style.validate()?;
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
            match c.kind {
                Kind::Geojson | Kind::Vector => {
                    let p = c.path.as_deref().context("vector path required")?;
                    let j = sources::load_vector(p, None).await?;
                    scene = Some(Arc::new(Scene::new(j)?));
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
                Kind::Raster | Kind::Hillshade => {
                    if !c.path.as_deref().context("raster path required")?.is_file() {
                        bail!("raster source file missing")
                    }
                }
            }
            ids.insert(c.id.clone(), layers.len());
            layers.push(Layer {
                cfg: c,
                scene,
                dsn,
                catalog_leaf,
            });
        }
        if catalog.leaf_ids().any(|id| !ids.contains_key(id)) {
            bail!("catalog tree references unknown layer id");
        }
        Ok(Self {
            view: conf.view,
            attribution: conf.attribution,
            catalog,
            layers,
            ids,
            gpu: gpu.map(|g| Arc::new(Mutex::new(g))),
            backend,
            adapter,
            software,
            permits: Arc::new(Semaphore::new(8)),
            wms_permits: Arc::new(Semaphore::new(2)),
            ai: ai::AiService::from_env(),
            export_permits: Arc::new(Semaphore::new(1)),
            cache: Mutex::new(LruCache::new(NonZeroUsize::new(256).unwrap())),
        })
    }
    async fn tile(
        self: &Arc<Self>,
        id: usize,
        tile: Tile,
        style: Option<Style>,
        gpu: bool,
    ) -> ApiResult<Arc<Vec<u8>>> {
        self.tile_admitted(id, tile, style, gpu, false).await
    }
    // WMS has a bounded, timed work queue. Waiting here (rather than returning
    // a transient 503) allows it to share the same global tile budget with XYZ.
    async fn tile_wait(
        self: &Arc<Self>,
        id: usize,
        tile: Tile,
        gpu: bool,
    ) -> ApiResult<Arc<Vec<u8>>> {
        self.tile_admitted(id, tile, None, gpu, true).await
    }
    async fn tile_admitted(
        self: &Arc<Self>,
        id: usize,
        tile: Tile,
        style: Option<Style>,
        gpu: bool,
        wait: bool,
    ) -> ApiResult<Arc<Vec<u8>>> {
        let l = &self.layers[id];
        let key = (id, tile, gpu);
        if style.is_none() {
            if let Some((at, data)) = self.cache.lock().unwrap().get(&key) {
                if at.elapsed() < Duration::from_secs(30) {
                    return Ok(data.clone());
                }
            }
        }
        let busy = || {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "renderer busy; retry".into(),
            )
        };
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
        let result = if tile.z < l.cfg.min_zoom || tile.z > l.cfg.max_zoom {
            transparent_tile()
        } else {
            let s = style.clone().unwrap_or_else(|| l.cfg.style.clone());
            match l.cfg.kind {
                Kind::Raster => Arc::new(
                    sources::raster_tile(l.cfg.path.as_ref().unwrap(), tile.bounds(), SIZE)
                        .await
                        .map_err(fail)?,
                ),
                Kind::Hillshade => Arc::new(
                    sources::hillshade_tile(l.cfg.path.as_ref().unwrap(), tile.bounds(), SIZE)
                        .await
                        .map_err(fail)?,
                ),
                _ => {
                    let local = l.scene.clone();
                    let dynamic = if local.is_none() {
                        let bbox = tile.lonlat_bounds(s.query_padding_for_zoom(tile.z));
                        let dsn = l.dsn.as_ref().unwrap();
                        let j = if let Some(binding) = &l.catalog_leaf {
                            sources::postgis_geojson_filtered(
                                dsn,
                                &binding.table,
                                bbox,
                                binding.filter.as_ref(),
                            )
                            .await
                        } else {
                            sources::postgis_geojson(
                                dsn,
                                l.cfg.table.as_ref().unwrap(),
                                l.cfg.geometry_column.as_ref().unwrap(),
                                bbox,
                            )
                            .await
                        }
                        .map_err(fail)?;
                        Some(j)
                    } else {
                        None
                    };
                    let dev = self.gpu.clone();
                    tokio::task::spawn_blocking(move || -> Result<Arc<Vec<u8>>> {
                        let _permit = permit;
                        let scene = match local {
                            Some(s) => s,
                            None => Arc::new(Scene::new(
                                dynamic.context("missing dynamic vector source")?,
                            )?),
                        };
                        let verts = scene.vertices(tile, &s)?;
                        let labels_active =
                            s.label.as_ref().is_some_and(|label| label.active(tile.z));
                        if verts.is_empty() && !labels_active {
                            return Ok(transparent_tile());
                        }
                        let mut rgba = if verts.is_empty() {
                            vec![0; SIZE as usize * SIZE as usize * 4]
                        } else if gpu {
                            dev.context("GPU unavailable")?
                                .lock()
                                .map_err(|_| anyhow::anyhow!("GPU mutex poisoned"))?
                                .render(&verts)?
                        } else {
                            cpu(&verts)
                        };
                        let painted = scene.paint_labels(tile, &s, &mut rgba)?;
                        if verts.is_empty() && painted == 0 {
                            return Ok(transparent_tile());
                        }
                        Ok(Arc::new(png(&rgba)?))
                    })
                    .await
                    .map_err(|e| fail(e.into()))?
                    .map_err(fail)?
                }
            }
        };
        let data = result;
        if style.is_none() {
            self.cache
                .lock()
                .unwrap()
                .put(key, (Instant::now(), data.clone()));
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
async fn docs() -> Html<&'static str> {
    Html(include_str!("../web/docs.html"))
}
async fn health(State(s): State<Shared>) -> Json<serde_json::Value> {
    Json(
        serde_json::json!({"status":"ok","backend":s.backend,"gpu_available":s.gpu.is_some(),"adapter":s.adapter,"software":s.software,"view":s.view,"attribution":s.attribution,"style_features":{"labels":true,"dash":true,"casing":true,"symbol":true,"hatch":true}}),
    )
}
async fn layers(State(s): State<Shared>) -> Json<Vec<serde_json::Value>> {
    Json(s.layers.iter().map(|l|{
        let c=&l.cfg;
        let mut val=serde_json::json!({"id":c.id,"title":c.title,"kind":c.kind,"visible":c.visible,"opacity":c.opacity,"min_zoom":c.min_zoom,"max_zoom":c.max_zoom});
        if !matches!(c.kind,Kind::Raster|Kind::Hillshade){val["style"]=serde_json::to_value(&c.style).unwrap();}
        if let Some(scene)=&l.scene {
            let metadata=scene.metadata();
            val["geometry_type"]=serde_json::json!(metadata.geometry_type);
            val["feature_count"]=serde_json::json!(metadata.feature_count);
            val["geometry_parts"]=serde_json::json!({"points":metadata.point_parts,"lines":metadata.line_parts,"polygons":metadata.polygon_parts});
        }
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
            (header::CACHE_CONTROL, "public, max-age=30"),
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
            if v.len() > 2048 {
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
#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let config = std::env::var("MAP_CONFIG").unwrap_or_else(|_| "config.json".into());
    let app = Arc::new(App::new(Path::new(&config)).await?);
    tracing::info!(backend=%app.backend,adapter=?app.adapter,software=app.software,layers=app.layers.len(),"map renderer ready");
    let catalog_router = catalog::router(app.catalog.clone());
    let router = Router::new()
        .route("/docs", get(docs))
        .route("/healthz", get(health))
        .route("/ai/style/status", get(ai::status))
        .route(
            "/ai/style/generate",
            post(ai::generate).layer(DefaultBodyLimit::max(ai::REQUEST_BYTES)),
        )
        .route("/layers", get(layers))
        .route("/wms", get(wms::wms))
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
        .with_state(app)
        .merge(catalog_router)
        .merge(web::router()?)
        .merge(map_tile_render_gpu::project::router(
            map_tile_render_gpu::project::ProjectStore::from_env()?,
        ));
    let addr = std::env::var("MAP_BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    axum::serve(tokio::net::TcpListener::bind(&addr).await?, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tile_cache_tests {
    use super::*;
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
