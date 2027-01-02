//! Bounded offline DEM derivation for operator-registered and validated project assets.
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
#[cfg(test)]
use map_tile_render_gpu::hillshade::{neutral_shade, shade_pixel, HillshadeMode};
use map_tile_render_gpu::hillshade::{overlay_png, HillshadeSettings};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, process::Command, sync::Semaphore};

const MAX_CELLS: usize = 1_000_000;
const MAX_COMMAND_STDOUT: u64 = 1024 * 1024;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_INPUT_BYTES: u64 = 128 * 1024 * 1024;
const MAX_LOCAL_WINDOW_INPUT_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_LOCAL_SOURCE_DIMENSION: u64 = 262_144;
const MAX_LOCAL_SOURCE_CELLS: u64 = 16_000_000_000;
const PROJECT_DEM_BYTES: usize = 32 * 1024 * 1024;
// Operator DEM tools and project import/derivation share one processing slot.
static PROCESSOR: Semaphore = Semaphore::const_new(1);
const NODATA: f64 = -999_999.0;
const TIME_LIMIT: Duration = Duration::from_secs(60);
type Result<T> = std::result::Result<T, TerrainError>;

#[derive(Debug)]
pub(crate) struct TerrainError(StatusCode, &'static str);
impl From<TerrainError> for super::ApiError {
    fn from(value: TerrainError) -> Self {
        super::ApiError(value.0, value.1.into())
    }
}
impl IntoResponse for TerrainError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
fn bad(message: &'static str) -> TerrainError {
    TerrainError(StatusCode::UNPROCESSABLE_ENTITY, message)
}
fn failed() -> TerrainError {
    TerrainError(StatusCode::INTERNAL_SERVER_ERROR, "DEM processing failed")
}

use map_tile_render_gpu::engine::oblique_terrain::SurfaceKind;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dem {
    id: String,
    title: String,
    path: PathBuf,
    target_epsg: u32,
    // Explicit operator declaration; legacy small sources remain compatible.
    #[serde(default)]
    units: Option<String>,
    #[serde(default)]
    surface_kind: SurfaceKind,
    #[serde(default)]
    allow_approximate_grounding: bool,
    /// Operator-declared vertical provenance; the renderer never silently
    /// converts or combines vertical datums.
    #[serde(default)]
    vertical_datum: Option<String>,
}
struct Terrain {
    sources: HashMap<String, Dem>,
}
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn valid_utm(epsg: u32) -> bool {
    (32601..=32660).contains(&epsg) || (32701..=32760).contains(&epsg)
}
fn local_path(root: &Path, path: &Path, window_enabled: bool) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        !path.is_absolute()
            && path
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_))),
        "DEM path must be relative to registry directory"
    );
    let canonical = root.join(path).canonicalize()?;
    anyhow::ensure!(
        canonical.starts_with(root) && canonical.is_file(),
        "DEM path escapes registry"
    );
    anyhow::ensure!(
        canonical
            .extension()
            .and_then(|v| v.to_str())
            .map(|e| e.eq_ignore_ascii_case("tif") || e.eq_ignore_ascii_case("tiff"))
            .unwrap_or(false),
        "DEM must be GeoTIFF"
    );
    anyhow::ensure!(
        canonical.metadata()?.len() <= if window_enabled { MAX_LOCAL_WINDOW_INPUT_BYTES } else { MAX_INPUT_BYTES },
        "DEM file exceeds size limit"
    );
    let mut magic=[0u8;4];
    use std::io::Read;
    std::fs::File::open(&canonical)?.read_exact(&mut magic)?;
    anyhow::ensure!(physical_tiff(&magic),"DEM must be a physical GeoTIFF");
    Ok(canonical)
}
fn registry_sources() -> anyhow::Result<Vec<Dem>> {
    let mut list = Vec::new();
    if let Some(registry) = std::env::var_os("MAP_DEM_CONFIG") {
        let path = PathBuf::from(registry).canonicalize()?;
        anyhow::ensure!(
            path.metadata()?.len() <= 64 * 1024,
            "DEM registry too large"
        );
        list = serde_json::from_slice::<Vec<Dem>>(&std::fs::read(&path)?)?;
        anyhow::ensure!(list.len() <= 32, "too many DEM sources");
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("invalid registry path"))?;
        let mut ids = HashSet::new();
        for dem in &mut list {
            anyhow::ensure!(
                safe_id(&dem.id)
                    && ids.insert(dem.id.clone())
                    && !dem.title.is_empty()
                    && dem.title.len() <= 256
                    && valid_utm(dem.target_epsg)
                    && dem.units.as_deref().is_none_or(|u|u=="metres")
                    && (!dem.allow_approximate_grounding||dem.surface_kind==SurfaceKind::Dsm)
                    && dem.vertical_datum.as_ref().is_none_or(|s|!s.trim().is_empty()&&s.len()<=96&&s.chars().all(|c|!c.is_control())),
                "invalid DEM ID/title/UTM or duplicate source"
            );
            dem.path = local_path(parent, &dem.path, dem.units.as_deref()==Some("metres"))?;
        }
    }
    Ok(list)
}
pub fn router() -> anyhow::Result<Router> { Ok(router_with(registry_sources()?)) }
fn router_with(list: Vec<Dem>) -> Router {
    let state = Arc::new(Terrain {
        sources: list.into_iter().map(|d| (d.id.clone(), d)).collect(),
    });
    Router::new()
        .route("/terrain/status", get(status))
        .route(
            "/terrain/derive",
            post(derive).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/terrain/preview",
            post(preview).layer(DefaultBodyLimit::max(4096)),
        )
        .with_state(state)
}
async fn status(State(s): State<Arc<Terrain>>) -> Json<Value> {
    let mut sources: Vec<_> = s
        .sources
        .values()
        .map(|d| json!({"id":d.id,"title":d.title,"target_epsg":d.target_epsg,"window_enabled":d.units.as_deref()==Some("metres"),"surface_kind":d.surface_kind.as_str(),"grounding_mode":d.surface_kind.grounding_mode(d.allow_approximate_grounding),"allow_approximate_grounding":d.allow_approximate_grounding,"vertical_datum":d.vertical_datum}))
        .collect();
    sources.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Json(
        json!({"enabled": !sources.is_empty(), "sources": sources, "max_cells":MAX_CELLS,
        "max_bytes": MAX_BYTES, "max_seconds": TIME_LIMIT.as_secs(), "download_only":true,
        "tools":["contours","spots","hillshade","slope","aspect","color_relief","tri","subset"],
        "preview_tools":["hillshade","contours"], "window":{"supported":true,"max_source_bytes":MAX_LOCAL_WINDOW_INPUT_BYTES,"max_cells":MAX_CELLS,"resolution_m_min":1,"resolution_m_max":2000,"units":"metres","tool":"subset"}}),
    )
}
#[derive(Clone, Copy, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Tool {
    Contours,
    Spots,
    Hillshade,
    Slope,
    Aspect,
    ColorRelief,
    Tri,
    Subset,
}
impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Contours => "contours",
            Self::Spots => "spots",
            Self::Hillshade => "hillshade",
            Self::Slope => "slope",
            Self::Aspect => "aspect",
            Self::ColorRelief => "color_relief",
            Self::Tri => "tri",
            Self::Subset => "subset",
        }
    }
    fn vector(self) -> bool {
        matches!(self, Self::Contours | Self::Spots)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    dem_id: String,
    tool: Tool,
    interval_m: Option<f64>,
    offset_m: Option<f64>,
    index_every: Option<u32>,
    neighborhood: Option<usize>,
    prominence_m: Option<f64>,
    spacing_cells: Option<usize>,
    hillshade: Option<HillshadeSettings>,
    bounds_wgs84: Option<[f64;4]>,
    resolution_m: Option<f64>,
}
impl Request {
    fn validate(&self) -> Result<()> {
        if !safe_id(&self.dem_id) {
            return Err(bad("invalid DEM ID"));
        }
        match (self.bounds_wgs84,self.resolution_m) {
            (None,None) if self.tool!=Tool::Subset=>{},
            (Some([w,s,e,n]),Some(r)) if w.is_finite()&&s.is_finite()&&e.is_finite()&&n.is_finite()
                && (-180.0..=180.0).contains(&w)&&(-180.0..=180.0).contains(&e)&&w<e
                &&(-80.0..=84.0).contains(&s)&&(-80.0..=84.0).contains(&n)&&s<n
                &&(1.0..=2000.0).contains(&r)=>{},
            _=>return Err(bad("local DEM window requires ordered WGS84 bounds and resolution_m 1..2000")),
        }
        if self.tool == Tool::Contours {
            if !self.interval_m.is_some_and(|x| (1.0..=1000.0).contains(&x))
                || !(-1000.0..=1000.0).contains(&self.offset_m.unwrap_or(0.0))
                || !(2..=10).contains(&self.index_every.unwrap_or(5))
            {
                return Err(bad(
                    "contour interval must be 1..1000 m; offset -1000..1000 m; index_every 2..10",
                ));
            }
        } else if self.interval_m.is_some() || self.offset_m.is_some() || self.index_every.is_some()
        {
            return Err(bad("contour options require contours"));
        }
        if self.tool == Tool::Spots {
            if !(1..=5).contains(&self.neighborhood.unwrap_or(2))
                || !(0.1..=1000.0).contains(&self.prominence_m.unwrap_or(2.0))
                || !(1..=100).contains(&self.spacing_cells.unwrap_or(5))
            {
                return Err(bad("spot neighborhood 1..5 cells, local prominence 0.1..1000 m, spacing 1..100 cells"));
            }
        } else if self.neighborhood.is_some()
            || self.prominence_m.is_some()
            || self.spacing_cells.is_some()
        {
            return Err(bad("spot options require spots"));
        }
        if let Some(settings) = &self.hillshade {
            if self.tool != Tool::Hillshade {
                return Err(bad("hillshade options require hillshade"));
            }
            settings
                .validate()
                .map_err(|_| bad("invalid hillshade mode, angles, scale or z factor"))?;
        }
        Ok(())
    }
}
async fn derive(State(s): State<Arc<Terrain>>, Json(r): Json<Request>) -> Result<Response> {
    render(s, r, false).await
}
async fn preview(State(s): State<Arc<Terrain>>, Json(r): Json<Request>) -> Result<Response> {
    render(s, r, true).await
}
async fn render(s: Arc<Terrain>, r: Request, preview: bool) -> Result<Response> {
    r.validate()?;
    if preview && !matches!(r.tool, Tool::Hillshade | Tool::Contours) {
        return Err(bad("map preview supports hillshade and contours"));
    }
    let dem = s
        .sources
        .get(&r.dem_id)
        .ok_or(TerrainError(StatusCode::NOT_FOUND, "unknown DEM"))?
        .clone();
    if r.bounds_wgs84.is_some() && dem.units.as_deref()!=Some("metres") {
        return Err(bad("DEM window requires an operator source declared units=metres"));
    }
    let _permit = terrain_permit()?;
    let tool = r.tool;
    let id = dem.id.clone();
    let data = tokio::time::timeout(TIME_LIMIT, process(&dem, r, preview))
        .await
        .map_err(|_| TerrainError(StatusCode::GATEWAY_TIMEOUT, "terrain processing timed out"))??;
    if let Some(extent) = data.extent {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::CACHE_CONTROL, "no-store")
            .header(
                "x-map-extent",
                serde_json::to_string(&extent).map_err(|_| failed())?,
            )
            .header(header::CONTENT_LENGTH, data.bytes.len())
            .body(Body::from(data.bytes))
            .map_err(|_| failed());
    }
    if preview && tool == Tool::Contours {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/geo+json")
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::CONTENT_LENGTH, data.bytes.len())
            .body(Body::from(data.bytes))
            .map_err(|_| failed());
    }
    let (ext, mime) = if tool.vector() {
        ("geojson", "application/geo+json")
    } else {
        ("tif", "image/tiff")
    };
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}-{}.{}\"", id, tool.name(), ext),
        )
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_LENGTH, data.bytes.len())
        .body(Body::from(data.bytes))
        .map_err(|_| failed())?)
}
async fn command(program: &'static str, args: &[String]) -> Result<Vec<u8>> {
    // All executable names are static; arguments are server paths or bounded typed values.
    let mut child = Command::new(program)
        .args(args)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("GDAL_DISABLE_READDIR_ON_OPEN", "EMPTY_DIR")
        .env("GDAL_PAM_ENABLED", "NO")
        .env("GDAL_CACHEMAX", "64")
        .env("GDAL_NUM_THREADS", "1")
        .env("PROJ_NETWORK", "OFF")
        .spawn()
        .map_err(|_| failed())?;
    // Probe one byte past the limit without buffering unbounded stdout.
    // stderr goes directly to the null device; it never occupies a buffer.
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(failed)?
        .take(MAX_COMMAND_STDOUT + 1);
    let mut output = Vec::new();
    stdout
        .read_to_end(&mut output)
        .await
        .map_err(|_| failed())?;
    drop(stdout);
    if output.len() as u64 > MAX_COMMAND_STDOUT {
        // Stop and reap an overflowing child immediately. Cancellation/timeout
        // still drops the armed child handle and kills it.
        let _ = child.kill().await;
        return Err(bad("GDAL rejected DEM or operation"));
    }
    if !child.wait().await.map_err(|_| failed())?.success() {
        return Err(bad("GDAL rejected DEM or operation"));
    }
    Ok(output)
}
fn string_path(path: &Path) -> Result<String> {
    path.to_str().map(str::to_string).ok_or_else(failed)
}
async fn info(path: &Path) -> Result<Value> {
    let out = command(
        "gdalinfo",
        &[
            "-json".into(),
            "-nomd".into(),
            "-noct".into(),
            "-norat".into(),
            "-nogcp".into(),
            "-if".into(),
            "GTiff".into(),
            string_path(path)?,
        ],
    )
    .await?;
    serde_json::from_slice(&out).map_err(|_| bad("invalid GDAL metadata"))
}
fn dimensions(meta: &Value) -> Result<(usize, usize)> {
    let w = meta["size"][0].as_u64().unwrap_or(0);
    let h = meta["size"][1].as_u64().unwrap_or(0);
    if w < 3 || h < 3 || w.checked_mul(h).is_none_or(|n| n > MAX_CELLS as u64) {
        return Err(bad(
            "DEM must contain 3x3 to 1000000 cells; prepare smaller local raster",
        ));
    }
    Ok((w as usize, h as usize))
}
fn validate_source(meta: &Value, epsg: u32) -> Result<(usize, usize)> {
    let (w, h) = dimensions(meta)?;
    if meta["driverShortName"] != "GTiff"
        || meta["coordinateSystem"]["wkt"]
            .as_str()
            .is_none_or(str::is_empty)
        || meta["bands"].as_array().is_none_or(|b| b.len() != 1)
        || meta["geoTransform"].as_array().is_none_or(|g| {
            g.len() != 6 || g.iter().any(|v| v.as_f64().is_none_or(|x| !x.is_finite()))
        })
    {
        return Err(bad(
            "single-band georeferenced GeoTIFF with known CRS required",
        ));
    }
    let b = &meta["bands"][0];
    if b["type"].as_str().is_none_or(|t| {
        !matches!(
            t,
            "Byte" | "Int8" | "UInt16" | "Int16" | "UInt32" | "Int32" | "Float32" | "Float64"
        )
    }) || b["scale"].as_f64().is_some_and(|v| v != 1.0)
        || b["offset"].as_f64().is_some_and(|v| v != 0.0)
        || b["unit"].as_str().is_some_and(|u| {
            !matches!(
                u.to_ascii_lowercase().as_str(),
                "" | "m" | "metre" | "meter" | "metres" | "meters"
            )
        })
    {
        return Err(bad("DEM elevation must be unscaled numeric metres"));
    }
    let coords = meta["wgs84Extent"]["coordinates"][0]
        .as_array()
        .ok_or_else(|| bad("DEM geographic extent missing"))?;
    let zone = (epsg % 100) as f64;
    let center = -183.0 + zone * 6.0;
    let north = epsg < 32700;
    if coords.len() < 4
        || coords.iter().any(|p| {
            let lon = p[0].as_f64().unwrap_or(f64::INFINITY);
            let lat = p[1].as_f64().unwrap_or(f64::INFINITY);
            !lon.is_finite()
                || !lat.is_finite()
                || (lon - center).abs() > 6.0
                || if north {
                    !(0.0..=84.0).contains(&lat)
                } else {
                    !(-80.0..=0.0).contains(&lat)
                }
        })
    {
        return Err(bad("DEM extent outside configured local UTM neighborhood"));
    }
    Ok((w, h))
}

// Large sources are never decoded as one grid. The operator opt-in requires
// physical tiled GeoTIFF, known numeric units, and internal overviews down to
// <=1M cells; no external overviews/PAM/URLs or user-provided VRT are opened.
fn validate_window_metadata(meta:&Value)->Result<()> {
    let (w,h)=(meta["size"][0].as_u64().unwrap_or(0),meta["size"][1].as_u64().unwrap_or(0));
    if w<3||h<3||w>MAX_LOCAL_SOURCE_DIMENSION||h>MAX_LOCAL_SOURCE_DIMENSION
        ||w.checked_mul(h).is_none_or(|n|n>MAX_LOCAL_SOURCE_CELLS)
        ||meta["driverShortName"]!="GTiff"||meta["coordinateSystem"]["wkt"].as_str().is_none_or(str::is_empty)
        ||meta["bands"].as_array().is_none_or(|b|b.len()!=1) {
        return Err(bad("local DEM window requires bounded physical GeoTIFF with one band and known CRS"));
    }
    let gt:[f64;6]=serde_json::from_value(meta["geoTransform"].clone()).map_err(|_|bad("invalid DEM transform"))?;
    let det=gt[1]*gt[5]-gt[2]*gt[4];
    if gt.iter().any(|v|!v.is_finite())||!det.is_finite()||det==0.0 {
        return Err(bad("invalid DEM transform"));
    }
    let b=&meta["bands"][0];
    if !b["type"].as_str().is_some_and(|t|matches!(t,"UInt16"|"Int16"|"UInt32"|"Int32"|"Float32"|"Float64"))
        || !b["colorInterpretation"].as_str().is_some_and(|c|matches!(c,"Gray"|"Undefined"))
        || b.get("unit").is_some_and(|u|!u.as_str().is_some_and(|u|matches!(u.to_ascii_lowercase().as_str(),""|"m"|"metre"|"meter"|"metres"|"meters")))
        || b.get("scale").is_some_and(|v|v.as_f64()!=Some(1.0))
        || b.get("offset").is_some_and(|v|v.as_f64()!=Some(0.0))
        || b.get("mask").is_some_and(|m|m["flags"].as_array().is_none_or(|flags|flags.iter().any(|f|!matches!(f.as_str(),Some("NODATA"|"ALL_VALID")))))
        || b.get("noDataValue").is_some_and(|v|v.as_str()!=Some("NaN")&&v.as_f64().is_none_or(|x|!x.is_finite())) {
        return Err(bad("local DEM window requires unscaled numeric metres and explicit valid nodata, not imagery"));
    }
    if w*h>MAX_CELLS as u64 {
        let block=&b["block"];
        if (0..2).any(|i|block[i].as_u64().is_none_or(|x|!(16..=1024).contains(&x))){
            return Err(bad("large DEM requires internal tiles no larger than 1024 pixels"));
        }
        let overviews=b["overviews"].as_array().ok_or_else(||bad("large DEM requires internal overviews"))?;
        let mut previous=(w,h);
        let mut coarse=false;
        if overviews.len()>24 {return Err(bad("too many DEM overviews"));}
        for o in overviews {
            let (x,y)=(o["size"][0].as_u64().unwrap_or(0),o["size"][1].as_u64().unwrap_or(0));
            if x==0||y==0||x>previous.0||y>previous.1||(x,y)==previous {
                return Err(bad("invalid DEM overview pyramid"));
            }
            coarse|=x*y<=MAX_CELLS as u64;
            previous=(x,y);
        }
        if !coarse {return Err(bad("large DEM requires a coarse internal overview within 1000000 cells"));}
    }
    Ok(())
}
fn validate_window_source(meta:&Value,epsg:u32,bounds:[f64;4])->Result<()> {
    validate_window_metadata(meta)?;
    let [west,south,east,north]=bounds;
    let center=-183.0+(epsg%100)as f64*6.0;
    let northern=epsg<32700;
    let (lat_min,lat_max)=if northern{(0.0,84.0)}else{(-80.0,0.0)};
    // Keep the existing local UTM neighborhood rule; the entire source may
    // span several zones, but all requested corners must fit this one.
    if ![west,east].iter().all(|x|(*x-center).abs()<=6.0)
        || south<lat_min||north>lat_max {
        return Err(bad("DEM window outside configured local UTM neighborhood"));
    }
    Ok(())
}

async fn info_driver(path:&Path,driver:&str)->Result<Value>{
    let out=command("gdalinfo",&["-json".into(),"-nomd".into(),"-noct".into(),"-norat".into(),"-nogcp".into(),
        "-if".into(),driver.into(),string_path(path)?]).await?;
    serde_json::from_slice(&out).map_err(|_|bad("invalid GDAL metadata"))
}

// A VRT generated by our own process is used only as a plan. The output
// dimensions and requested spacing are checked before any numerical samples
// are read. GDAL then reads only the needed source tiles/overview blocks.
async fn metric_window(dem:&Dem,meta:&Value,bounds:[f64;4],res:f64,dir:&Path)->Result<(usize,usize)> {
    validate_window_source(meta,dem.target_epsg,bounds)?;
    let plan=dir.join("window.vrt");
    let metric=dir.join("metric.tif");
    let mut args=vec!["-q".into(),"-of".into(),"VRT".into(),"-if".into(),"GTiff".into(),
        "-t_srs".into(),format!("EPSG:{}",dem.target_epsg),"-novshift".into(),"-te_srs".into(),"EPSG:4326".into(),"-te".into()];
    args.extend(bounds.into_iter().map(|x|x.to_string()));
    args.extend(["-tr".into(),res.to_string(),res.to_string(),"-tap".into(),"-r".into(),"bilinear".into(),
        "-ovr".into(),"AUTO".into(),"-wm".into(),"64".into(),"-dstnodata".into(),NODATA.to_string(),"-ot".into(),"Float32".into(),
        string_path(&dem.path)?,string_path(&plan)?]);
    command("gdalwarp",&args).await?;
    if tokio::fs::metadata(&plan).await.map_err(|_|failed())?.len()>MAX_COMMAND_STDOUT {
        return Err(bad("DEM window plan exceeds metadata budget"));
    }
    let info=info_driver(&plan,"VRT").await?;
    let (w,h)=dimensions(&info).map_err(|_|bad("DEM window exceeds 1000000 output cells; reduce area or increase resolution"))?;
    let t:[f64;6]=serde_json::from_value(info["geoTransform"].clone()).map_err(|_|failed())?;
    if (t[1]-res).abs()>1e-8||(t[5]+res).abs()>1e-8||t[2]!=0.0||t[4]!=0.0 {
        return Err(bad("DEM plan changed requested metric resolution"));
    }
    command("gdal_translate",&["-q".into(),"-if".into(),"VRT".into(),"-of".into(),"GTiff".into(),
        "-co".into(),"TILED=YES".into(),"-co".into(),"COMPRESS=DEFLATE".into(),"-co".into(),"PREDICTOR=3".into(),
        string_path(&plan)?,string_path(&metric)?]).await?;
    if tokio::fs::metadata(&metric).await.map_err(|_|failed())?.len()>MAX_BYTES {
        return Err(bad("DEM window exceeds output byte limit"));
    }
    let result=info_driver(&metric,"GTiff").await?;
    if dimensions(&result)?!=(w,h)||result["bands"][0]["noDataValue"].as_f64()!=Some(NODATA){
        return Err(failed());
    }
    Ok((w,h))
}

/// A selected existing DEM, not a path supplied to GDAL by the browser.
/// Source revision participates in the separate 3D PNG cache key.
#[derive(Clone)]
pub(super) struct ObliqueDem {
    source: Dem,
    pub identity: [u8;32],
    project_asset: bool,
    shared_asset:Option<map_tile_render_gpu::project::SharedFileIdentity>,
}
#[derive(Clone,Copy,Debug)]
pub(super) struct ObliqueDemProfile {
    pub(super) reference_m:f64,
    pub(super) reference_method:&'static str,
    min_m:f64,
    max_m:f64,
    pub max_relative_projected_m:f64,
    pub max_structure_projected_m:f64,
}
fn dem_identity(dem:&Dem)->anyhow::Result<[u8;32]> {
    use sha2::{Digest,Sha256};
    let meta=std::fs::symlink_metadata(&dem.path)?;
    anyhow::ensure!(meta.is_file()&&!meta.file_type().is_symlink(),"DEM source changed");
    let mut h=Sha256::new();
    h.update(b"oblique-physical-dem-source-v2");
    h.update(dem.surface_kind.as_str().as_bytes());h.update([dem.allow_approximate_grounding as u8]);if let Some(v)=&dem.vertical_datum{h.update(v.as_bytes());}h.update([0]);
    h.update(dem.id.as_bytes());
    h.update(dem.path.to_string_lossy().as_bytes());
    h.update(dem.target_epsg.to_le_bytes());h.update(meta.len().to_le_bytes());
    h.update(format!("{:?}",meta.modified()?).as_bytes());
    #[cfg(unix)] {use std::os::unix::fs::MetadataExt;h.update(meta.dev().to_le_bytes());h.update(meta.ino().to_le_bytes());h.update(meta.ctime().to_le_bytes());h.update(meta.ctime_nsec().to_le_bytes());}
    Ok(h.finalize().into())
}
impl ObliqueDem {
    pub fn unchanged(&self)->bool {self.shared_asset.as_ref().is_none_or(|f|f.unchanged())&&dem_identity(&self.source).ok()==Some(self.identity)}
    pub fn surface_kind(&self)->&'static str{self.source.surface_kind.as_str()}
    pub fn grounding_mode(&self)->&'static str{self.source.surface_kind.grounding_mode(self.source.allow_approximate_grounding)}
}
/// Prefer a unique declared operator DTM over other operator DEMs. A
/// project DEM remains its own scope; legacy uploads have no stored kind,
/// so explicit project selectors can declare its semantics for 3D only.
fn pick_auto_registry(mut candidates:Vec<Dem>)->Option<Dem>{
    if candidates.len()==1{return candidates.pop()}
    let mut dtm=candidates.into_iter().filter(|d|d.surface_kind==SurfaceKind::Dtm);
    let first=dtm.next()?;if dtm.next().is_none(){Some(first)}else{None}
}
fn project_selector(choice:&str)->Option<(&str,SurfaceKind,bool)>{
    if let Some(asset)=choice.strip_prefix("project-dtm:"){Some((asset,SurfaceKind::Dtm,false))}
    else if let Some(asset)=choice.strip_prefix("project-dsm:"){Some((asset,SurfaceKind::Dsm,false))}
    else if let Some(asset)=choice.strip_prefix("project-dsm-approx:"){Some((asset,SurfaceKind::Dsm,true))}
    else{choice.strip_prefix("project:").map(|asset|(asset,SurfaceKind::Unknown,false))}
}
/// Auto uses a single project DEM first. Multiple project DEMs or multiple
/// equally suitable operator DTMs are never guessed.
pub(super) fn select_oblique_dem(project:Option<&str>,shared_dem:Option<&map_tile_render_gpu::project::SharedDem>,requested:Option<&str>)->anyhow::Result<Option<ObliqueDem>>{
    let choice=requested.unwrap_or("auto");
    if choice=="off"{return Ok(None)}
    anyhow::ensure!(choice.len()<=256,"invalid 3D DEM selector");
    // A project must explicitly save both units and surface semantics.
    // The operator-managed physical file stays in store with no project copy.
    if choice=="auto" {if let Some(dem)=shared_dem{return shared_oblique_dem(dem).map(Some)}}
    let explicit_project=project_selector(choice);
    if explicit_project.is_some()||choice=="auto"&&project.is_some(){
        if let Some(key)=project{
            let store=map_tile_render_gpu::project::ProjectStore::from_env()?;
            let candidates=store.dem_asset_ids(key)?;
            let selected=if let Some((asset,kind,allow))=explicit_project{
                anyhow::ensure!(candidates.iter().any(|a|a==asset),"unknown project DEM");Some((asset.to_owned(),kind,allow))
            }else if candidates.len()==1{Some((candidates[0].clone(),SurfaceKind::Unknown,false))}else{None};
            if let Some((asset,surface_kind,allow_approximate_grounding))=selected{
                let path=store.resolve_dem_asset(key,&asset)?;
                let source=Dem{id:asset,title:"Project elevation".into(),path,target_epsg:0,units:Some("metres".into()),surface_kind,allow_approximate_grounding,vertical_datum:None};
                return Ok(Some(ObliqueDem{identity:dem_identity(&source)?,source,project_asset:true,shared_asset:None}));
            }
            if !candidates.is_empty(){return Ok(None)}
        }else{anyhow::bail!("project DEM requires a project")}
    }
    let candidates:Vec<_>=registry_sources()?.into_iter().filter(|d|d.units.as_deref().is_none_or(|u|u=="metres")).collect();
    let source=if choice=="auto"{pick_auto_registry(candidates)}
        else if let Some(id)=choice.strip_prefix("registry:"){
            anyhow::ensure!(safe_id(id),"invalid DEM identifier");
            Some(candidates.into_iter().find(|d|d.id==id).ok_or_else(||anyhow::anyhow!("unknown registered DEM"))?)
        }else{anyhow::bail!("invalid 3D DEM selector")};
    source.map(|source|Ok(ObliqueDem{identity:dem_identity(&source)?,source,project_asset:false,shared_asset:None})).transpose()
}
fn shared_oblique_dem(selection:&map_tile_render_gpu::project::SharedDem)->anyhow::Result<ObliqueDem>{
    let path=selection.resolve()?;
    anyhow::ensure!(path.metadata()?.len()<=MAX_LOCAL_WINDOW_INPUT_BYTES,"shared DEM exceeds physical window source limit");
    let file=map_tile_render_gpu::project::SharedFileIdentity::from_token(&selection.path)?;
    let source=Dem{id:selection.path.clone(),title:"Shared measured elevation".into(),path,target_epsg:0,units:Some("metres".into()),surface_kind:selection.surface_kind,allow_approximate_grounding:selection.allow_approximate_grounding,vertical_datum:None};
    Ok(ObliqueDem{identity:dem_identity(&source)?,source,project_asset:false,shared_asset:Some(file)})
}
pub(super) async fn validate_shared_dem(selection:&map_tile_render_gpu::project::SharedDem)->Result<()> {
    let dem=shared_oblique_dem(selection).map_err(|_|bad("shared DEM unavailable or missing explicit metres/DTM/DSM declaration"))?;
    oblique_dem_profile(&dem).await.map(|_|())
}
/// Conservative coarse-DSM admission guard based on the geographic raster
/// corner footprint and dimensions, not a claim that the source is ground.
fn approximate_grounding_spacing(meta:&Value,w:u64,h:u64)->Option<f64>{
    if w==0||h==0{return None}
    let corners=meta["wgs84Extent"]["coordinates"][0].as_array()?;
    if corners.len()!=5||corners[0]!=corners[4]{return None}
    let p=|i:usize|->Option<[f64;2]>{Some([corners[i][0].as_f64()?.to_radians(),corners[i][1].as_f64()?.to_radians()])};
    let [a,b,c,d]=[p(0)?,p(1)?,p(2)?,p(3)?];
    let distance=|a:[f64;2],b:[f64;2]|{
        let q=((b[1]-a[1])*0.5).sin().powi(2)+a[1].cos()*b[1].cos()*((b[0]-a[0])*0.5).sin().powi(2);
        2.*6_371_008.8*q.clamp(0.,1.).sqrt().asin()
    };
    // GDAL WGS84 extent lists UL, LL, LR, UR. Take the smaller
    // opposite-side average pixel spacing in each dimension.
    let spacing=(distance(a,b).min(distance(c,d))/h as f64).min(distance(b,c).min(distance(d,a))/w as f64);
    (spacing.is_finite()&&spacing>0.).then_some(spacing)
}
/// Select the most detailed validated overview that fits the existing bounded
/// DEM operation budget. Large rasters are never scanned in full to choose a
/// camera projection origin. The 64x64 nearest sample is a representative
/// vertical reference, NOT a measured local ground altitude or extrema estimate.
fn bounded_reference_overview(meta:&Value)->Option<(usize,usize,usize)>{
    meta["bands"][0]["overviews"].as_array()?.iter().enumerate().find_map(|(i,o)|{
        let x=usize::try_from(o["size"][0].as_u64()?).ok()?;
        let y=usize::try_from(o["size"][1].as_u64()?).ok()?;
        (x>0&&y>0&&x.checked_mul(y).is_some_and(|n|n<=MAX_CELLS))
            .then_some((i,x.min(64),y.min(64)))
    })
}
fn representative_reference(values:impl Iterator<Item=f64>,nodata:Option<f64>)->Option<(f64,usize)>{
    let mut valid:Vec<_>=values.filter(|z|z.is_finite()&&(-12000.0..=10000.).contains(z)&&Some(*z)!=nodata).collect();
    valid.sort_by(f64::total_cmp);
    let n=valid.len();if n==0{return None}
    let mid=if n%2==0{(valid[n/2-1]+valid[n/2])*0.5}else{valid[n/2]};
    Some((mid,n))
}
async fn representative_dem_reference(path:&Path,meta:&Value)->Result<(f64,usize)>{
    let (overview,w,h)=bounded_reference_overview(meta).ok_or_else(||bad("3D DEM sample requires bounded internal overview"))?;
    let dir=tempfile::tempdir().map_err(|_|failed())?;
    let sample=dir.path().join("reference.tif");
    // Explicit index guarantees a bounded overview read, never AUTO fallback
    // to the full input. Nearest sampling preserves signed values and NoData.
    command("gdal_translate",&["-q".into(),"-if".into(),"GTiff".into(),"-of".into(),"GTiff".into(),
        "-ovr".into(),overview.to_string(),"-outsize".into(),w.to_string(),h.to_string(),
        "-r".into(),"nearest".into(),"-ot".into(),"Float64".into(),string_path(path)?,string_path(&sample)?]).await?;
    let sampled=info(&sample).await?;
    if sampled["size"][0].as_u64()!=Some(w as u64)||sampled["size"][1].as_u64()!=Some(h as u64)||sampled["bands"].as_array().is_none_or(|v|v.len()!=1){return Err(failed())}
    let samples=read_binary_samples(&sample,dir.path(),w,h).await?;
    representative_reference(samples.values(),meta["bands"][0]["noDataValue"].as_f64()).ok_or_else(||bad("3D DEM overview sample has no valid elevations"))
}

pub(super) async fn oblique_dem_profile(dem:&ObliqueDem)->Result<ObliqueDemProfile>{
    static PROFILES:std::sync::OnceLock<std::sync::Mutex<HashMap<[u8;32],ObliqueDemProfile>>>=std::sync::OnceLock::new();
    if !dem.unchanged(){return Err(bad("3D DEM changed"))}
    let profiles=PROFILES.get_or_init(||std::sync::Mutex::new(HashMap::new()));
    if let Some(v)=profiles.lock().map_err(|_|failed())?.get(&dem.identity).copied(){return Ok(v)}
    // Cold profile requests may precede the image cache lookup because the
    // measured projection origin is part of that cache identity. Wait for the
    // bounded terrain slot and re-check the source profile under that slot,
    // rather than racing concurrent first requests and repeatedly resampling.
    let _permit=tokio::time::timeout(TIME_LIMIT,PROCESSOR.acquire()).await
        .map_err(|_|TerrainError(StatusCode::GATEWAY_TIMEOUT,"3D DEM profiling queue timed out"))?
        .map_err(|_|failed())?;
    if !dem.unchanged(){return Err(bad("3D DEM changed"))}
    if let Some(v)=profiles.lock().map_err(|_|failed())?.get(&dem.identity).copied(){return Ok(v)}
    let profile=tokio::time::timeout(TIME_LIMIT,async{
        let meta=info(&dem.source.path).await?;
        let (w,h)=(meta["size"][0].as_u64().unwrap_or(0),meta["size"][1].as_u64().unwrap_or(0));
        if dem.source.allow_approximate_grounding&&!approximate_grounding_spacing(&meta,w,h).is_some_and(|m|m>=10.){
            return Err(bad("approximate DSM grounding requires a coarse source with nominal pixel spacing >=10 m; select DTM or strict DSM"));
        }
        if dem.shared_asset.is_some(){validate_window_metadata(&meta)?;}else if dem.project_asset{project_dem_metadata(&meta)?;}else{
            // The common source validator also enforces a safe internal
            // overview pyramid for large registered DEMs. 3D itself samples
            // EPSG:3857 and therefore never treats this UTM as the output CRS.
            let epsg=dem.source.target_epsg;
            let center=-183.0+f64::from(epsg%100)*6.;
            let lat=if epsg<32700{1.}else{-1.};
            validate_window_source(&meta,epsg,[center-0.01,lat-0.01,center+0.01,lat+0.01])?;
        }
        let coords=meta["wgs84Extent"]["coordinates"][0].as_array().ok_or_else(||bad("DEM geographic extent missing"))?;
        let mut max_lat:f64=0.;
        for p in coords{let v=p[1].as_f64().filter(|v|v.is_finite()&&v.abs()<=90.).ok_or_else(||bad("invalid DEM geographic extent"))?;max_lat=max_lat.max(v.abs());}
        // Compute exact physical extrema for bounded small assets once. Large
        // sources use a conservative terrestrial range; no expensive whole
        // raster scan and no trust in possibly stale metadata statistics.
        let (min_m,max_m,reference_m,reference_method)=if w.checked_mul(h).is_some_and(|n|n<=MAX_CELLS as u64){
            let out=command("gdalinfo",&["-json".into(),"-nomd".into(),"-noct".into(),"-norat".into(),"-nogcp".into(),"-mm".into(),"-if".into(),"GTiff".into(),string_path(&dem.source.path)?]).await?;
            let v:Value=serde_json::from_slice(&out).map_err(|_|failed())?;
            let band=&v["bands"][0];
            let min=band["computedMin"].as_f64().filter(|v|(-12000.0..=10000.).contains(v)).ok_or_else(||bad("DEM has no valid bounded minimum"))?;
            let max=band["computedMax"].as_f64().filter(|v|(*v>=min)&&(-12000.0..=10000.).contains(v)).ok_or_else(||bad("DEM has no valid bounded maximum"))?;
            (min,max,(min+max)*0.5,"exact_extrema_midpoint")
        }else{
            // Approximate a useful projection origin from a bounded source-wide
            // overview. This replaces the arbitrary -1000m midpoint of the
            // conservative terrestrial envelope, which pushed tilted views by
            // kilometres over lowland maps. The envelope itself stays conservative.
            let (reference,method)=match tokio::time::timeout(Duration::from_secs(12),representative_dem_reference(&dem.source.path,&meta)).await{
                Ok(Ok((reference,n)))=>{tracing::info!(target:"map_tile_render_gpu::terrain",reference_m=reference,valid_samples=n,reference_method="bounded_overview_median","3D DEM projection reference");(reference,"bounded_overview_median")},
                Ok(Err(_))|Err(_)=>{tracing::warn!(target:"map_tile_render_gpu::terrain",reference_m=0.,reference_method="vertical_datum_zero_fallback","3D DEM representative projection reference unavailable; using source datum zero (not local ground elevation)");(0.,"vertical_datum_zero_fallback")},
            };
            (-12000.,10000.,reference,method)
        };
        // Keep one deterministic reference per immutable source. The maximum
        // relative distance is no longer half the envelope around its midpoint;
        // calculate both signed sides so query/shadow overscan stays conservative.
        let latitude=max_lat.min(85.0511287798066).to_radians();
        let max_relative_projected_m=((min_m-reference_m).abs().max((max_m-reference_m).abs())+0.02)/latitude.cos();
        Ok::<_,TerrainError>(ObliqueDemProfile{reference_m,reference_method,min_m,max_m,max_relative_projected_m,max_structure_projected_m:300./latitude.cos()})
    }).await.map_err(|_|TerrainError(StatusCode::GATEWAY_TIMEOUT,"3D DEM profiling timed out"))??;
    if !dem.unchanged(){return Err(bad("3D DEM changed during profiling"))}
    let mut cache=profiles.lock().map_err(|_|failed())?;if cache.len()>=16{cache.clear()}cache.insert(dem.identity,profile);
    Ok(profile)
}
/// Fixed global metre grid at this zoom and DEM displacement budget. Bounds
/// are XYZ-derived, not client path/window commands. Adjacent independent
/// tiles use the same nodes, physical data and facet diagonal.
pub(super) async fn oblique_dem_grid(dem:&ObliqueDem,profile:ObliqueDemProfile,tile:map_tile_render_gpu::tile::Tile,pad_px:f64)->Result<map_tile_render_gpu::engine::oblique_terrain::TerrainGrid>{
    use map_tile_render_gpu::engine::{oblique_raster as r,oblique_terrain::TerrainGrid};
    let _permit=terrain_permit()?;
    let grid=tokio::time::timeout(TIME_LIMIT,async{
        let m=r::metres_per_pixel(tile.z);let mut step=m*8.;
        // Preserve existing native tile lattice; choose the measured grid step from the entire one-shot viewport footprint.
        while (f64::from(tile.size().max(512))+2.*pad_px)*m/step+3.>128.{step*=2.;}
        let [a,b,c,d]=tile.padded_bounds(pad_px);
        let snap=|v:f64,up:bool|{let v=(v+r::WORLD)/step;if up{v.ceil()}else{v.floor()}};
        let x0=snap(a,false);let y0=snap(b,false);let x1=snap(c,true);let y1=snap(d,true);
        let w=(x1-x0)as usize+1;let h=(y1-y0)as usize+1;
        if !(2..=160).contains(&w)||!(2..=160).contains(&h){return Err(bad("3D DEM sample grid exceeds working size"))}
        let xmin=-r::WORLD+x0*step;let ymin=-r::WORLD+y0*step;let xmax=-r::WORLD+x1*step;let ymax=-r::WORLD+y1*step;
        let dir=tempfile::tempdir().map_err(|_|failed())?;let warped=dir.path().join("dem.tif");
        // Cell centres coincide with global grid vertices (half-cell expanded
        // output extent). Fixed TS bounds decoding; output cells <=25,600.
        let mut args=vec!["-q".into(),"-of".into(),"GTiff".into(),"-if".into(),"GTiff".into(),"-t_srs".into(),"EPSG:3857".into(),"-novshift".into(),"-te".into()];
        args.extend([xmin-step*0.5,ymin-step*0.5,xmax+step*0.5,ymax+step*0.5].into_iter().map(|v|v.to_string()));
        args.extend(["-ts".into(),w.to_string(),h.to_string(),"-r".into(),"bilinear".into(),"-ovr".into(),"AUTO".into(),"-wm".into(),"64".into(),"-dstnodata".into(),NODATA.to_string(),"-ot".into(),"Float32".into(),string_path(&dem.source.path)?,string_path(&warped)?]);
        command("gdalwarp",&args).await?;
        let meta=info(&warped).await?;
        let gt:[f64;6]=serde_json::from_value(meta["geoTransform"].clone()).map_err(|_|failed())?;
        if meta["size"][0].as_u64()!=Some(w as u64)||meta["size"][1].as_u64()!=Some(h as u64)||meta["bands"][0]["noDataValue"].as_f64()!=Some(NODATA)
            ||(gt[1]-step).abs()>step*1e-8||(gt[5]+step).abs()>step*1e-8||(gt[0]-(xmin-step*0.5)).abs()>step*1e-6||(gt[3]-(ymax+step*0.5)).abs()>step*1e-6||gt[2]!=0.||gt[4]!=0.{return Err(bad("GDAL changed 3D DEM sample lattice"))}
        let samples=read_binary_samples(&warped,dir.path(),w,h).await?;
        let source:Vec<_>=samples.values().collect();
        let mut values=Vec::with_capacity(w*h);
        for y in (0..h).rev(){for z in &source[y*w..(y+1)*w]{
            if *z==NODATA||z.is_nan(){values.push(None)}
            else if !z.is_finite()||*z<profile.min_m-0.02||*z>profile.max_m+0.02||!(-12000.0..=10000.).contains(z){return Err(bad("3D DEM sample outside measured/terrestrial elevation range"))}
            else{values.push(Some(*z))}
        }}
        TerrainGrid::from_meters([xmin,ymin],step,w,h,values,profile.reference_m).and_then(|g|g.with_surface_kind(dem.source.surface_kind,dem.source.allow_approximate_grounding)).map_err(|_|bad("invalid 3D DEM sample lattice"))
    }).await.map_err(|_|TerrainError(StatusCode::GATEWAY_TIMEOUT,"3D DEM sampling timed out"))??;
    if !dem.unchanged(){return Err(bad("3D DEM changed during sampling"))}
    Ok(grid)
}

fn terrain_permit() -> Result<tokio::sync::SemaphorePermit<'static>> {
    PROCESSOR.try_acquire().map_err(|_| {
        TerrainError(StatusCode::TOO_MANY_REQUESTS, "terrain processor busy")
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectDemUpload {
    name: String,
    units: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectTerrainRequest {
    asset_path: String,
    tool: Tool,
    interval_m: Option<f64>,
    offset_m: Option<f64>,
    index_every: Option<u32>,
}
#[derive(Debug)]
struct ProjectDemMetadata {
    width: usize,
    height: usize,
    bounds: [f64; 4],
    epsg: u32,
    nodata: Option<f64>,
    min: f64,
    max: f64,
}

fn project_dem_metadata(meta: &Value) -> Result<ProjectDemMetadata> {
    let coords = meta["wgs84Extent"]["coordinates"][0]
        .as_array().ok_or_else(|| bad("DEM geographic extent missing"))?;
    if coords.len() < 4 { return Err(bad("DEM geographic extent missing")); }
    let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in coords {
        let lon = p[0].as_f64().filter(|x| (-180.0..=180.0).contains(x)).ok_or_else(|| bad("invalid DEM longitude"))?;
        let lat = p[1].as_f64().filter(|x| (-80.0..=84.0).contains(x)).ok_or_else(|| bad("DEM outside local UTM latitude range"))?;
        bounds[0] = bounds[0].min(lon);
        bounds[1] = bounds[1].min(lat);
        bounds[2] = bounds[2].max(lon);
        bounds[3] = bounds[3].max(lat);
    }
    if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] || bounds[2]-bounds[0] > 12.0 {
        return Err(bad("DEM must cover one bounded local UTM neighborhood"));
    }
    let lon = (bounds[0] + bounds[2]) / 2.0;
    let lat = (bounds[1] + bounds[3]) / 2.0;
    let zone = (((lon + 180.0) / 6.0).floor() as u32 + 1).clamp(1,60);
    let epsg = if lat >= 0.0 {32600+zone} else {32700+zone};
    let (width,height)=validate_source(meta,epsg)?;
    let t: [f64;6] = serde_json::from_value(meta["geoTransform"].clone()).map_err(|_| bad("invalid DEM geotransform"))?;
    let det=t[1]*t[5]-t[2]*t[4];
    if !det.is_finite() || det==0.0 { return Err(bad("invalid DEM geotransform")); }
    let band=&meta["bands"][0];
    // Ordinary byte/int8 images and palette/alpha rasters are ambiguous:
    // numeric elevation data are explicitly declared through this endpoint.
    if !band["type"].as_str().is_some_and(|t| matches!(t,"UInt16"|"Int16"|"UInt32"|"Int32"|"Float32"|"Float64"))
        || !band["colorInterpretation"].as_str().is_some_and(|c| matches!(c,"Gray"|"Undefined"))
        || band.get("unit").is_some_and(|v| !v.is_string())
        || band.get("scale").is_some_and(|v| v.as_f64()!=Some(1.0))
        || band.get("offset").is_some_and(|v| v.as_f64()!=Some(0.0)) {
        return Err(bad("DEM requires one numeric elevation band in unscaled metres, not ordinary imagery"));
    }
    // Explicit, physical nodata is the only supported source mask here.
    // Otherwise an image mask can disagree with the elevations read by GDAL.
    if band.get("mask").is_some_and(|m| m["flags"].as_array().is_none_or(|flags|
        flags.iter().any(|f| !matches!(f.as_str(),Some("NODATA"|"ALL_VALID"))))) {
        return Err(bad("unsupported DEM mask; use an explicit nodata value"));
    }
    let nodata=match band.get("noDataValue") {
        None => None,
        Some(v) if v.as_str()==Some("NaN") => Some(f64::NAN),
        Some(v) => Some(v.as_f64().filter(|v|v.is_finite()).ok_or_else(||bad("invalid DEM nodata value"))?),
    };
    Ok(ProjectDemMetadata{width,height,bounds,epsg,nodata,min:f64::INFINITY,max:f64::NEG_INFINITY})
}

fn physical_tiff(bytes: &[u8]) -> bool {
    [b"II*\0",b"MM\0*",b"II+\0",b"MM\0+"].iter().any(|m|bytes.starts_with(*m))
}

async fn validate_project_dem(path:&Path) -> Result<ProjectDemMetadata> {
    let mut file=tokio::fs::File::open(path).await.map_err(|_|failed())?;
    if file.metadata().await.map_err(|_|failed())?.len()>PROJECT_DEM_BYTES as u64 {
        return Err(bad("DEM exceeds 32 MiB upload limit"));
    }
    let mut magic=[0u8;4];
    file.read_exact(&mut magic).await.map_err(|_|bad("not a physical GeoTIFF"))?;
    if !physical_tiff(&magic){return Err(bad("not a physical GeoTIFF"));}
    // The ENVI writer requires access to its own generated .hdr. GDAL
    // EMPTY_DIR suppresses that reopening (and can return a two-byte "success").
    // Isolate a byte-bounded physical TIFF in a dedicated empty input folder
    // before allowing directory reads for this one multi-file output command.
    // No original source sidecars can be accessed by that conversion.
    let dir=tempfile::tempdir().map_err(|_|failed())?;
    let input_dir=dir.path().join("input");
    tokio::fs::create_dir(&input_dir).await.map_err(|_|failed())?;
    let source=input_dir.join("source.tif");
    let mut isolated=tokio::fs::File::create(&source).await.map_err(|_|failed())?;
    isolated.write_all(&magic).await.map_err(|_|failed())?;
    let copied=tokio::io::copy(&mut file.take(PROJECT_DEM_BYTES as u64-3),&mut isolated).await.map_err(|_|failed())?;
    if copied+4>PROJECT_DEM_BYTES as u64{return Err(bad("DEM exceeds 32 MiB upload limit"));}
    isolated.flush().await.map_err(|_|failed())?;
    drop(isolated);
    let meta=info(&source).await?;
    let mut checked=project_dem_metadata(&meta)?;
    // Read every physical sample, not a min/max approximation or GDAL stored
    // statistics. The shared, validated binary reader also handles rotated
    // and geographic source grids without changing their source transform.
    let samples=read_binary_samples(&source,dir.path(),checked.width,checked.height).await?;
    for z in samples.values(){
        if checked.nodata.is_some_and(|nodata|z==nodata || (z.is_nan()&&nodata.is_nan())) {continue;}
        if !(-12000.0..=10000.0).contains(&z){
            return Err(bad("DEM elevations outside supported terrestrial metre range or invalid nodata"));
        }
        checked.min=checked.min.min(z);
        checked.max=checked.max.max(z);
    }
    if !checked.min.is_finite() || !checked.max.is_finite() {
        return Err(bad("DEM contains no valid elevation samples"));
    }
    Ok(checked)
}

pub(crate) async fn import_project_dem(
    store: map_tile_render_gpu::project::ProjectStore,
    key: String,
    query: ProjectDemUpload,
    req: axum::extract::Request,
) -> Result<Json<Value>> {
    if query.units!="metres" || map_tile_render_gpu::project::ProjectStore::validate_dem_filename(&query.name).is_err(){
        return Err(bad("DEM import requires a GeoTIFF filename and explicit units=metres"));
    }
    if req.headers().get(header::CONTENT_TYPE).and_then(|v|v.to_str().ok())!=Some("application/octet-stream"){
        return Err(TerrainError(StatusCode::UNSUPPORTED_MEDIA_TYPE,"use application/octet-stream"));
    }
    let _permit=terrain_permit()?;
    let bytes=tokio::time::timeout(Duration::from_secs(30),axum::body::to_bytes(req.into_body(),PROJECT_DEM_BYTES))
        .await.map_err(|_|TerrainError(StatusCode::REQUEST_TIMEOUT,"DEM upload timeout"))?
        .map_err(|_|TerrainError(StatusCode::PAYLOAD_TOO_LARGE,"DEM exceeds 32 MiB upload limit"))?;
    if !physical_tiff(&bytes){return Err(bad("not a physical GeoTIFF"));}
    let dir=tempfile::tempdir().map_err(|_|failed())?;
    let input=dir.path().join("dem.tif");
    tokio::fs::write(&input,&bytes).await.map_err(|_|failed())?;
    let checked=tokio::time::timeout(TIME_LIMIT,validate_project_dem(&input)).await
        .map_err(|_|TerrainError(StatusCode::GATEWAY_TIMEOUT,"terrain processing timed out"))??;
    let size=bytes.len();
    let (path,created)=tokio::task::spawn_blocking(move||store.persist_dem_upload(&key,&query.name,&bytes))
        .await.map_err(|_|failed())?.map_err(|_e|{tracing::debug!(target: "map_tile_render_gpu::terrain", "DEM asset storage refused"); TerrainError(StatusCode::CONFLICT,"project data limit or asset conflict; no file was overwritten")})?;
    Ok(Json(json!({"path":path,"size_bytes":size,"created":created,"metadata":{
        "kind":"dem","width":checked.width,"height":checked.height,"bands":1,"bounds_wgs84":checked.bounds,
        "target_epsg":checked.epsg,"units":"metres","min_elevation":checked.min,"max_elevation":checked.max
    }})))
}

pub(crate) async fn derive_project_dem(
    store:map_tile_render_gpu::project::ProjectStore,
    key:String,
    request:ProjectTerrainRequest,
) -> Result<Json<Value>> {
    if !matches!(request.tool,Tool::ColorRelief|Tool::Contours) {
        return Err(bad("project terrain supports color_relief and contours"));
    }
    if !request.asset_path.starts_with("images/dem/") || request.asset_path.split('/').count()!=3 || !request.asset_path.ends_with(".tif"){
        return Err(bad("select a project DEM asset"));
    }
    let resolve_store=store.clone();
    let resolve_key=key.clone();
    let asset_path=request.asset_path.clone();
    let source=tokio::task::spawn_blocking(move||resolve_store.resolve_dem_asset(&resolve_key,&asset_path))
        .await.map_err(|_|failed())?.map_err(|_|TerrainError(StatusCode::NOT_FOUND,"unknown project DEM"))?;
    let r=Request{dem_id:"project-dem".into(),tool:request.tool,interval_m:if request.tool==Tool::Contours{Some(request.interval_m.unwrap_or(10.0))}else{request.interval_m},
        offset_m:request.offset_m,index_every:request.index_every,neighborhood:None,prominence_m:None,spacing_cells:None,hillshade:None,bounds_wgs84:None,resolution_m:None};
    r.validate()?;
    let _permit=terrain_permit()?;
    let asset=tokio::time::timeout(TIME_LIMIT,async {
        let checked=validate_project_dem(&source).await?;
        let dem=Dem{id:"project-dem".into(),title:"Project DEM".into(),path:source,target_epsg:checked.epsg,units:Some("metres".into()),surface_kind:SurfaceKind::Unknown,allow_approximate_grounding:false,vertical_datum:None};
        let name=if r.tool==Tool::Contours{"dem-contours.geojson"}else{"dem-color-relief.tif"};
        let output=process(&dem,r,false).await?;
        map_tile_render_gpu::project::ProjectStore::prepare_terrain_result(name,output.bytes).await
            .map_err(|_e|{tracing::debug!(target: "map_tile_render_gpu::terrain", "project terrain output rejected");bad("derived data exceeds project geometry or file limits, or is empty")})
    }).await.map_err(|_|TerrainError(StatusCode::GATEWAY_TIMEOUT,"terrain processing timed out"))??;
    let value=tokio::task::spawn_blocking(move||store.persist_terrain_result(&key,asset))
        .await.map_err(|_|failed())?.map_err(|_e|{tracing::debug!(target: "map_tile_render_gpu::terrain", "terrain result storage refused");TerrainError(StatusCode::CONFLICT,"project data limit or asset conflict; no file was overwritten")})?;
    Ok(Json(value))
}

struct Grid {
    w: usize,
    h: usize,
    values: Vec<f64>,
    transform: [f64; 6],
}
impl Grid {
    fn value(&self, x: usize, y: usize) -> f64 {
        self.values[y * self.w + x]
    }
    fn valid(v: f64) -> bool {
        v.is_finite() && v != NODATA
    }
    fn coord(&self, x: usize, y: usize) -> [f64; 2] {
        let a = x as f64 + 0.5;
        let b = y as f64 + 0.5;
        [
            self.transform[0] + a * self.transform[1] + b * self.transform[2],
            self.transform[3] + a * self.transform[4] + b * self.transform[5],
        ]
    }
}
// GDAL emits the numeric raster as one bounded, native row-major BSQ
// band. The header records the byte order and shape. Keep the original
// physical sample precision and metadata, not XYZ's textual coordinates or
// a second independent projection. The helper is private to trusted staging
// directories: caller either copied a physical upload to an isolated input
// folder or just generated the metric GeoTIFF itself.
struct BinarySamples {
    bytes: Vec<u8>,
    big_endian: bool,
}
impl BinarySamples {
    fn values(&self) -> impl Iterator<Item=f64> + '_ {
        self.bytes.chunks_exact(8).map(move |chunk|{
            let word:[u8;8]=chunk.try_into().expect("bounded Float64 sample");
            if self.big_endian { f64::from_be_bytes(word) } else { f64::from_le_bytes(word) }
        })
    }
}
fn envi_byte_order(header:&str,w:usize,h:usize)->Result<bool>{
    if header.lines().next().map(str::trim)!=Some("ENVI"){return Err(failed());}
    // Every required field must occur exactly once; reject unexpected shape,
    // offsets, layouts or sample encodings rather than guessing.
    let field=|key:&str|{
        let mut found=header.lines().filter_map(|line|{
            let (k,v)=line.split_once('=')?;
            (k.trim()==key).then_some(v.trim())
        });
        let value=found.next()?;
        if found.next().is_some(){None}else{Some(value)}
    };
    let big_endian=match field("byte order"){Some("0")=>false,Some("1")=>true,_=>return Err(failed())};
    if field("data type")!=Some("5")||field("header offset")!=Some("0")||field("bands")!=Some("1")
        ||field("interleave").is_none_or(|v|!v.eq_ignore_ascii_case("bsq"))
        ||field("samples").and_then(|v|v.parse::<usize>().ok())!=Some(w)
        ||field("lines").and_then(|v|v.parse::<usize>().ok())!=Some(h){
        return Err(failed());
    }
    Ok(big_endian)
}
async fn read_staged_limited(path:&Path,limit:usize,overflow:&'static str)->Result<Vec<u8>>{
    let input=tokio::fs::File::open(path).await.map_err(|_|failed())?;
    if input.metadata().await.map_err(|_|failed())?.len()>limit as u64{return Err(bad(overflow));}
    let mut data=Vec::new();
    input.take(limit as u64+1).read_to_end(&mut data).await.map_err(|_|failed())?;
    if data.len()>limit{return Err(bad(overflow));}
    Ok(data)
}
async fn read_binary_samples(path:&Path,dir:&Path,w:usize,h:usize)->Result<BinarySamples>{
    let cells=w.checked_mul(h).filter(|n|*n<=MAX_CELLS).ok_or_else(||bad("DEM grid exceeds working size limit"))?;
    let expected=cells.checked_mul(8).filter(|n|*n as u64<=MAX_BYTES).ok_or_else(||bad("DEM grid exceeds working size limit"))?;
    let data=dir.join("samples.bin");
    // ENVI needs its own generated .hdr on reopen. The source path is in a
    // private temporary directory and restricted to GTiff. Unlike input
    // inspection, this step may read generated sidecars only.
    command("gdal_translate",&[
        "--config".into(),"GDAL_DISABLE_READDIR_ON_OPEN".into(),"FALSE".into(),
        "-q".into(),"-if".into(),"GTiff".into(),"-of".into(),"ENVI".into(),
        "-ot".into(),"Float64".into(),"-co".into(),"INTERLEAVE=BSQ".into(),
        string_path(path)?,string_path(&data)?,
    ]).await?;
    let header=read_staged_limited(&dir.join("samples.hdr"),64*1024,"DEM sample metadata exceeds limit").await?;
    let header=std::str::from_utf8(&header).map_err(|_|failed())?;
    let big_endian=envi_byte_order(header,w,h)?;
    let bytes=read_staged_limited(&data,expected,"DEM grid exceeds working size limit").await?;
    if bytes.len()!=expected{return Err(failed());}
    Ok(BinarySamples{bytes,big_endian})
}
async fn read_grid(path: &Path, dir: &Path) -> Result<Grid> {
    let meta = info(path).await?;
    let (w,h)=dimensions(&meta)?;
    let transform:[f64;6]=serde_json::from_value(meta["geoTransform"].clone()).map_err(|_|failed())?;
    // The metric warp is generated by GDAL in a north-up grid. A rotated
    // input is rectified before this point. Validate the output orientation,
    // elevation band, sentinel and original affine metadata before reading
    // binary rows; the ENVI header additionally proves width/height/order.
    if meta["driverShortName"]!="GTiff"||meta["coordinateSystem"]["wkt"].as_str().is_none_or(str::is_empty)
        ||meta["bands"].as_array().is_none_or(|bands|bands.len()!=1)
        ||meta["bands"][0]["type"]!="Float32"||meta["bands"][0]["noDataValue"].as_f64()!=Some(NODATA)
        ||meta["bands"][0].get("mask").is_some_and(|m|m["flags"].as_array().is_none_or(|f|f.iter().any(|v|!matches!(v.as_str(),Some("NODATA"|"ALL_VALID")))))
        ||transform.iter().any(|v|!v.is_finite())||transform[1]<=0.0||transform[5]>=0.0
        ||transform[2]!=0.0||transform[4]!=0.0{
        return Err(bad("invalid metric DEM grid"));
    }
    let samples=read_binary_samples(path,dir,w,h).await?;
    let mut values=Vec::with_capacity(w*h);
    for z in samples.values(){
        if Grid::valid(z)&&!(-12000.0..=10000.0).contains(&z){
            return Err(bad("DEM elevations outside supported terrestrial metre range"));
        }
        values.push(z);
    }
    if values.len()!=w*h||!values.iter().any(|&v|Grid::valid(v)){
        return Err(bad("DEM contains no valid elevation samples"));
    }
    let grid=Grid{w,h,values,transform};
    if grid.coord(0,0).into_iter().chain(grid.coord(w-1,h-1)).any(|v|!v.is_finite()){
        return Err(bad("invalid metric DEM coordinates"));
    }
    Ok(grid)
}
// Conservative bound on adjacent level crossings before allocating contour output.
fn check_contours(grid: &Grid, interval: f64, offset: f64) -> Result<()> {
    let mut crossings = 0.0;
    for y in 0..grid.h {
        for x in 0..grid.w {
            let a = grid.value(x, y);
            if !Grid::valid(a) {
                continue;
            }
            for (u, v) in [(x + 1, y), (x, y + 1)] {
                if u >= grid.w || v >= grid.h {
                    continue;
                }
                let b = grid.value(u, v);
                if Grid::valid(b) {
                    crossings += (((a - offset) / interval).floor()
                        - ((b - offset) / interval).floor())
                    .abs();
                }
                if crossings > 200_000.0 {
                    return Err(bad(
                        "too many contour crossings; increase interval or use smaller DEM",
                    ));
                }
            }
        }
    }
    Ok(())
}
#[derive(Debug)]
struct Spot {
    x: usize,
    y: usize,
    z: f64,
    relief: f64,
    peak: bool,
}
fn spot_points(grid: &Grid, radius: usize, min_relief: f64, spacing: usize) -> Result<Vec<Spot>> {
    if grid.w <= 2 * radius || grid.h <= 2 * radius {
        return Ok(Vec::new());
    }
    let start = Instant::now();
    let mut possible = Vec::new();
    for y in radius..grid.h - radius {
        if start.elapsed() > Duration::from_secs(20) {
            return Err(bad("spot search exceeded processing time budget"));
        }
        for x in radius..grid.w - radius {
            let z = grid.value(x, y);
            if !Grid::valid(z) {
                continue;
            }
            let mut max_edge = f64::NEG_INFINITY;
            let mut min_edge = f64::INFINITY;
            let (mut high, mut low, mut valid) = (true, true, true);
            'window: for v in y - radius..=y + radius {
                for u in x - radius..=x + radius {
                    if u == x && v == y {
                        continue;
                    }
                    let a = grid.value(u, v);
                    if !Grid::valid(a) {
                        valid = false;
                        break 'window;
                    }
                    let earlier = (v, u) < (y, x);
                    if a > z || a == z && earlier {
                        high = false
                    }
                    if a < z || a == z && earlier {
                        low = false
                    }
                    if !high && !low {
                        break 'window;
                    }
                    if u.abs_diff(x) == radius || v.abs_diff(y) == radius {
                        max_edge = max_edge.max(a);
                        min_edge = min_edge.min(a);
                    }
                }
            }
            if valid && high && z - max_edge >= min_relief {
                possible.push(Spot {
                    x,
                    y,
                    z,
                    relief: z - max_edge,
                    peak: true,
                });
            }
            if valid && low && min_edge - z >= min_relief {
                possible.push(Spot {
                    x,
                    y,
                    z,
                    relief: min_edge - z,
                    peak: false,
                });
            }
        }
    }
    possible.sort_by(|a, b| {
        b.relief
            .total_cmp(&a.relief)
            .then(a.y.cmp(&b.y))
            .then(a.x.cmp(&b.x))
    });
    let mut buckets: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::new();
    let mut accepted = Vec::new();
    for p in possible {
        let bx = p.x / spacing;
        let by = p.y / spacing;
        let mut nearby = false;
        for v in by.saturating_sub(1)..=by + 1 {
            for u in bx.saturating_sub(1)..=bx + 1 {
                if buckets.get(&(u, v)).is_some_and(|list| {
                    list.iter().any(|&(x, y)| {
                        x.abs_diff(p.x).pow(2) + y.abs_diff(p.y).pow(2) < spacing.pow(2)
                    })
                }) {
                    nearby = true;
                }
            }
        }
        if !nearby {
            if accepted.len() >= 20_000 {
                return Err(bad("too many spot heights; increase spacing/prominence"));
            }
            buckets.entry((bx, by)).or_default().push((p.x, p.y));
            accepted.push(p);
        }
    }
    Ok(accepted)
}
async fn write_spots(grid: &Grid, r: &Request, path: &Path) -> Result<()> {
    let points = spot_points(
        grid,
        r.neighborhood.unwrap_or(2),
        r.prominence_m.unwrap_or(2.0),
        r.spacing_cells.unwrap_or(5),
    )?;
    let features:Vec<_>=points.into_iter().map(|s|json!({"type":"Feature","geometry":{"type":"Point","coordinates":grid.coord(s.x,s.y)},"properties":{"ELEV":s.z,"kind":if s.peak{"peak"}else{"pit"},"local_relief_m":s.relief,"source":"DEM approximation"}})).collect();
    let data = serde_json::to_vec(&json!({"type":"FeatureCollection","features":features}))
        .map_err(|_| failed())?;
    tokio::fs::write(path, data).await.map_err(|_| failed())
}
async fn reproject_vector(from: &Path, to: &Path, epsg: u32) -> Result<()> {
    command(
        "ogr2ogr",
        &[
            "-f".into(),
            "GeoJSON".into(),
            "-s_srs".into(),
            format!("EPSG:{epsg}"),
            "-t_srs".into(),
            "EPSG:4326".into(),
            "-lco".into(),
            "RFC7946=YES".into(),
            string_path(to)?,
            string_path(from)?,
        ],
    )
    .await?;
    Ok(())
}
struct TerrainOutput {
    bytes: Vec<u8>,
    extent: Option<[f64; 4]>,
}

async fn process(dem: &Dem, r: Request, preview: bool) -> Result<TerrainOutput> {
    let source = string_path(&dem.path)?;
    // No persistent DEM window cache. Fail if the operator file changes
    // while reading; do not silently mix versions or serve an old elevation.
    let canonical=tokio::fs::canonicalize(&dem.path).await.map_err(|_|bad("DEM source unavailable"))?;
    if canonical!=dem.path{return Err(bad("DEM source path changed; re-register source"));}
    let before=tokio::fs::metadata(&dem.path).await.map_err(|_|failed())?;
    let modified=before.modified().map_err(|_|bad("DEM source modification time unavailable"))?;
    let limit=if dem.units.as_deref()==Some("metres"){MAX_LOCAL_WINDOW_INPUT_BYTES}else{MAX_INPUT_BYTES};
    if !before.is_file()||before.len()>limit{return Err(bad("DEM source exceeds configured size limit"));}
    let meta = info(&dem.path).await?;
    let dir = tempfile::tempdir().map_err(|_| failed())?;
    let metric = dir.path().join("metric.tif");
    let (w,h)=if let (Some(bounds),Some(res))=(r.bounds_wgs84,r.resolution_m) {
        if dem.units.as_deref()!=Some("metres"){return Err(bad("DEM window requires units=metres"));}
        metric_window(dem,&meta,bounds,res,dir.path()).await?
    } else {
        let (w,h)=validate_source(&meta,dem.target_epsg)?;
        // Legacy full-grid export retains its exact bounded behavior.
        command(
            "gdalwarp",
            &[
                "-q".into(),"-of".into(),"GTiff".into(),
                "-t_srs".into(),format!("EPSG:{}", dem.target_epsg),"-novshift".into(),
                "-ts".into(),w.to_string(),h.to_string(),"-r".into(),"bilinear".into(),
                "-dstnodata".into(),NODATA.to_string(),"-ot".into(),"Float32".into(),
                source,string_path(&metric)?,
            ],
        ).await?;
        (w,h)
    };
    let after=tokio::fs::metadata(&dem.path).await.map_err(|_|failed())?;
    if before.len()!=after.len()||after.modified().ok()!=Some(modified)||tokio::fs::canonicalize(&dem.path).await.ok().as_ref()!=Some(&dem.path){
        return Err(bad("DEM source changed while reading; retry"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.ino()!=after.ino()||before.dev()!=after.dev(){
            return Err(bad("DEM source changed while reading; retry"));
        }
    }
    let grid = read_grid(&metric, dir.path()).await?;
    if r.tool==Tool::Subset {
        let bytes=tokio::fs::read(&metric).await.map_err(|_|failed())?;
        if bytes.len() as u64>MAX_BYTES{return Err(bad("DEM subset exceeds byte limit"));}
        return Ok(TerrainOutput{bytes,extent:None});
    }
    let out = if r.tool.vector() {
        dir.path().join("result.geojson")
    } else {
        dir.path().join("result.tif")
    };
    if r.tool.vector() {
        let raw = dir.path().join("raw.geojson");
        if r.tool == Tool::Contours {
            let interval = r.interval_m.unwrap_or(10.0);
            let offset = r.offset_m.unwrap_or(0.0);
            check_contours(&grid, interval, offset)?;
            command(
                "gdal_contour",
                &[
                    "-q".into(),
                    "-a".into(),
                    "ELEV".into(),
                    "-i".into(),
                    interval.to_string(),
                    "-off".into(),
                    offset.to_string(),
                    "-f".into(),
                    "GeoJSON".into(),
                    string_path(&metric)?,
                    string_path(&raw)?,
                ],
            )
            .await?;
        } else {
            write_spots(&grid, &r, &raw).await?;
        }
        if tokio::fs::metadata(&raw).await.map_err(|_| failed())?.len() > MAX_BYTES {
            return Err(bad("vector output exceeds 32 MiB; use smaller DEM"));
        }
        reproject_vector(&raw, &out, dem.target_epsg).await?;
    } else {
        let mode = match r.tool {
            Tool::ColorRelief => "color-relief",
            Tool::Tri => "TRI",
            _ => r.tool.name(),
        };
        let mut args = vec![mode.into(), string_path(&metric)?];
        if r.tool == Tool::ColorRelief {
            let palette = dir.path().join("relief.txt");
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for &v in &grid.values {
                if Grid::valid(v) {
                    lo = lo.min(v);
                    hi = hi.max(v)
                }
            }
            let palette_content = if hi > lo {
                format!("{lo} 55 110 75 255\n{} 145 171 100 255\n{} 206 177 126 255\n{hi} 245 244 236 255\nnv 0 0 0 0\n",lo+(hi-lo)*0.35,lo+(hi-lo)*0.68)
            } else {
                format!("{lo} 145 171 100 255\nnv 0 0 0 0\n")
            };
            tokio::fs::write(&palette, palette_content)
                .await
                .map_err(|_| failed())?;
            args.push(string_path(&palette)?);
        }
        args.extend([
            string_path(&out)?,
            "-q".into(),
            "-of".into(),
            "GTiff".into(),
            "-co".into(),
            "COMPRESS=DEFLATE".into(),
        ]);
        if r.tool == Tool::ColorRelief {
            args.push("-alpha".into());
        }
        if r.tool == Tool::Hillshade {
            args.extend(
                r.hillshade
                    .clone()
                    .unwrap_or_else(HillshadeSettings::derive_default)
                    .flags()
                    .map_err(|_| bad("invalid hillshade mode, angles, scale or z factor"))?,
            );
        } else if r.tool == Tool::Slope {
            args.extend(["-s".into(), "1".into()]);
        }
        command("gdaldem", &args).await?;
    }
    if tokio::fs::metadata(&out).await.map_err(|_| failed())?.len() > MAX_BYTES {
        return Err(bad("output exceeds 32 MiB; use smaller DEM"));
    }
    if preview && r.tool == Tool::Hillshade {
        let settings = r
            .hillshade
            .unwrap_or_else(HillshadeSettings::derive_default);
        return shaded_preview(&out, dir.path(), w, h, &settings).await;
    }
    let mut bytes = tokio::fs::read(out).await.map_err(|_| failed())?;
    if r.tool == Tool::Contours {
        // Classify every Nth isoline relative to the requested offset, using
        // a tolerance for non-integer intervals. No duplicate geometries.
        let mut collection: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| failed())?;
        let features = collection["features"].as_array_mut().ok_or_else(failed)?;
        let interval = r.interval_m.ok_or_else(failed)?;
        let offset = r.offset_m.unwrap_or(0.0);
        let every = r.index_every.unwrap_or(5);
        for f in features {
            let properties = f["properties"].as_object_mut().ok_or_else(failed)?;
            let elev = properties
                .get("ELEV")
                .and_then(|v| v.as_f64())
                .ok_or_else(failed)?;
            let phase = (elev - offset) / (interval * every as f64);
            properties.insert(
                "index".into(),
                serde_json::json!((phase - phase.round()).abs() < 1e-7),
            );
            properties.insert("interval_m".into(), serde_json::json!(interval));
        }
        bytes = serde_json::to_vec(&collection).map_err(|_| failed())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(bad("vector output exceeds 32 MiB; use smaller DEM"));
        }
    }
    Ok(TerrainOutput {
        bytes,
        extent: None,
    })
}

async fn shaded_preview(
    shade: &Path,
    root: &Path,
    w: usize,
    h: usize,
    settings: &HillshadeSettings,
) -> Result<TerrainOutput> {
    let mercator = root.join("preview-3857.tif");
    let png = root.join("preview-gray.png");
    // Illumination is computed on the metric DEM first; only the byte
    // hillshade is reprojected. Keep the existing cell/timeout budget.
    command(
        "gdalwarp",
        &[
            "-q".into(),
            "-of".into(),
            "GTiff".into(),
            "-t_srs".into(),
            "EPSG:3857".into(),
            "-ts".into(),
            w.to_string(),
            h.to_string(),
            "-r".into(),
            "bilinear".into(),
            "-dstalpha".into(),
            "-dstnodata".into(),
            "0".into(),
            "-ot".into(),
            "Byte".into(),
            string_path(shade)?,
            string_path(&mercator)?,
        ],
    )
    .await?;
    let meta = info(&mercator).await?;
    if dimensions(&meta)? != (w, h) {
        return Err(failed());
    }
    let t: [f64; 6] = serde_json::from_value(meta["geoTransform"].clone()).map_err(|_| failed())?;
    let extent = [t[0], t[3] + t[5] * h as f64, t[0] + t[1] * w as f64, t[3]];
    if t[1] <= 0.0
        || t[5] >= 0.0
        || t[2] != 0.0
        || t[4] != 0.0
        || extent
            .iter()
            .any(|v| !v.is_finite() || v.abs() > 20_037_508.343)
        || extent[0] >= extent[2]
        || extent[1] >= extent[3]
    {
        return Err(bad("hillshade preview is outside Web Mercator bounds"));
    }
    command(
        "gdal_translate",
        &[
            "-q".into(),
            "-of".into(),
            "PNG".into(),
            string_path(&mercator)?,
            string_path(&png)?,
        ],
    )
    .await?;
    if tokio::fs::metadata(&png).await.map_err(|_| failed())?.len() > MAX_BYTES {
        return Err(bad("preview exceeds 32 MiB"));
    }
    let raw = tokio::fs::read(png).await.map_err(|_| failed())?;
    let bytes = overlay_png(&raw, (w as u32, h as u32), settings).map_err(|_| failed())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(bad("preview exceeds 32 MiB"));
    }
    Ok(TerrainOutput {
        bytes,
        extent: Some(extent),
    })
}

#[cfg(all(test, unix))]
mod subprocess_tests {
    use super::*;

    #[test]
    fn transparent_shade_preserves_flat_area_and_distinguishes_light_and_shadow() {
        let neutral = neutral_shade(&HillshadeSettings::derive_default());
        assert_eq!(neutral, 181.0);
        assert_eq!(shade_pixel(181, 255, neutral).0, [0, 0, 0, 0]);
        assert_eq!(shade_pixel(0, 255, neutral).0, [0, 0, 0, 0]);
        assert_eq!(shade_pixel(250, 0, neutral).0, [0, 0, 0, 0]);
        assert_eq!(shade_pixel(1, 255, neutral).0[0], 0);
        assert!(shade_pixel(60, 128, neutral).0[3] < shade_pixel(60, 255, neutral).0[3]);
        assert_eq!(shade_pixel(255, 255, neutral).0, [255, 255, 255, 105]);
        let mut combined = HillshadeSettings::derive_default();
        combined.mode = HillshadeMode::Combined;
        assert_eq!(neutral_shade(&combined), 255.0);
        assert_eq!(shade_pixel(255, 255, neutral_shade(&combined)).0[3], 0);
    }

    #[test]
    fn envi_header_requires_exact_shape_offsets_type_interleave_and_endian(){
        let base="ENVI\nsamples = 3\nlines = 4\nbands = 1\nheader offset = 0\ndata type = 5\ninterleave = bsq\nbyte order = 0\n";
        assert!(!envi_byte_order(base,3,4).unwrap());
        assert!(envi_byte_order(&base.replace("byte order = 0","byte order = 1"),3,4).unwrap());
        for corrupt in [
            base.replace("data type = 5","data type = 4"),
            base.replace("header offset = 0","header offset = 8"),
            base.replace("interleave = bsq","interleave = bil"),
            base.replace("bands = 1","bands = 2"),
            base.replace("byte order = 0","byte order = 3"),
            base.replace("lines = 4","lines = 5"),
            format!("{base}samples = 3\n"),
        ]{assert!(envi_byte_order(&corrupt,3,4).is_err(),"{corrupt}");}
        for big_endian in [false,true]{
            let expected=[-999999.0,12.25,-0.0,4096.5];
            let bytes=expected.iter().flat_map(|x:&f64|if big_endian{x.to_be_bytes()}else{x.to_le_bytes()}).collect();
            let samples=BinarySamples{bytes,big_endian};
            assert_eq!(samples.values().map(f64::to_bits).collect::<Vec<_>>(),expected.map(f64::to_bits));
        }
    }

    #[tokio::test]
    async fn binary_reader_bounds_reject_before_unbounded_output(){
        let dir=tempfile::tempdir().unwrap();
        let data=dir.path().join("test.bin");
        std::fs::write(&data,[7u8;9]).unwrap();
        assert_eq!(read_staged_limited(&data,8,"bounded").await.unwrap_err().0,StatusCode::UNPROCESSABLE_ENTITY);
        let exact=read_staged_limited(&data,9,"bounded").await.unwrap();
        assert_eq!(exact,[7u8;9]);
        // The size contract is checked before invoking GDAL, even when the path is missing.
        assert!(matches!(read_binary_samples(&data,dir.path(),MAX_CELLS+1,1).await,Err(TerrainError(StatusCode::UNPROCESSABLE_ENTITY,_))));
    }

    #[tokio::test]
    async fn real_binary_metric_grid_matches_independent_xyz_at_cell_limit(){
        use std::io::{BufRead,BufReader,BufWriter,Write};
        let available=std::process::Command::new("gdal_translate").arg("--version").output().is_ok_and(|v|v.status.success());
        if !available {
            assert!(std::env::var("CI").ok().as_deref()!=Some("true"),"CI requires real GDAL");
            eprintln!("skipping real binary grid oracle: GDAL CLI unavailable");
            return;
        }
        for n in [256usize,512,1000] {
            let dir=tempfile::tempdir().unwrap();
            let asc=dir.path().join("source.asc");
            let metric=dir.path().join("metric.tif");
            let xyz=dir.path().join("independent.xyz");
            // North-up asymmetric values in exact Float32 quarter metres,
            // including NoData and negative nonzero values: a row/column
            // reversal, endian error or mask error fails the oracle.
            let expected=|x:usize,y:usize|if (x*29+y*17)%773==0{NODATA}else{((x*13+y*7)%400) as f64/4.0-20.0};
            {
                let mut out=BufWriter::new(std::fs::File::create(&asc).unwrap());
                writeln!(out,"ncols {n}\nnrows {n}\nxllcorner 370000.12345\nyllcorner 4840000.78901\ncellsize 12.5\nNODATA_value {NODATA}").unwrap();
                for y in 0..n{
                    for x in 0..n{write!(out,"{} ",expected(x,y)).unwrap();}
                    writeln!(out).unwrap();
                }
                out.flush().unwrap();
            }
            command("gdal_translate",&[
                "-q".into(),"-if".into(),"AAIGrid".into(),"-of".into(),"GTiff".into(),
                "-ot".into(),"Float32".into(),"-a_srs".into(),"EPSG:32632".into(),
                string_path(&asc).unwrap(),string_path(&metric).unwrap(),
            ]).await.unwrap();
            let start=Instant::now();
            let grid=read_grid(&metric,dir.path()).await.unwrap();
            let binary_ms=start.elapsed().as_secs_f64()*1000.0;
            assert_eq!((grid.w,grid.h),(n,n));
            assert_eq!(grid.values.len(),n*n);
            assert_eq!(std::fs::metadata(dir.path().join("samples.bin")).unwrap().len(),(n*n*8) as u64);
            // Independent historical GDAL XYZ format is only used by the
            // test oracle. Stream it: no production text expansion, and no
            // test allocation proportional to the textual file.
            let start=Instant::now();
            command("gdal_translate",&[
                "-q".into(),"-if".into(),"GTiff".into(),"-of".into(),"XYZ".into(),
                string_path(&metric).unwrap(),string_path(&xyz).unwrap(),
            ]).await.unwrap();
            let mut count=0usize;
            for line in BufReader::new(std::fs::File::open(&xyz).unwrap()).lines(){
                let line=line.unwrap();
                let mut fields=line.split_whitespace();
                let x=fields.next().unwrap().parse::<f64>().unwrap();
                let y=fields.next().unwrap().parse::<f64>().unwrap();
                let z=fields.next().unwrap().parse::<f64>().unwrap();
                assert!(fields.next().is_none()&&count<n*n);
                let (col,row)=(count%n,count/n);
                let point=grid.coord(col,row);
                assert!((x-point[0]).abs()<=0.01&&(y-point[1]).abs()<=0.01);
                assert_eq!(z.to_bits(),grid.value(col,row).to_bits(),"{n} {col} {row}");
                assert_eq!(expected(col,row).to_bits(),z.to_bits(),"{n} {col} {row}");
                count+=1;
            }
            assert_eq!(count,n*n);
            let xyz_bytes=std::fs::metadata(&xyz).unwrap().len();
            assert!(xyz_bytes>2*(n*n*8) as u64);
            println!("TERRAIN_BINARY_GRID_ORACLE_OK {n}x{n} cells={count} binary_bytes={} xyz_bytes={xyz_bytes} binary_ms={binary_ms:.2} xyz_ms={:.2}",n*n*8,start.elapsed().as_secs_f64()*1000.0);
        }
    }

    #[tokio::test]
    async fn overflowing_stdout_is_rejected_without_waiting_for_eof() {
        // yes is deliberately unbounded: the test also detects a regression to
        // Command::output(), which cannot complete for this producer.
        let err = tokio::time::timeout(Duration::from_secs(5), command("yes", &[]))
            .await
            .expect("overflow was not stopped")
            .unwrap_err();
        assert_eq!(err.0, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn exact_stdout_limit_and_nonzero_status_preserved() {
        let data = command(
            "head",
            &[
                "-c".into(),
                MAX_COMMAND_STDOUT.to_string(),
                "/dev/zero".into(),
            ],
        )
        .await
        .unwrap();
        assert_eq!(data.len() as u64, MAX_COMMAND_STDOUT);
        assert!(data.iter().all(|&b| b == 0));
        assert_eq!(
            command("false", &[]).await.unwrap_err().0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}


#[cfg(test)]
mod surface_semantics_tests {
 use super::*;
 fn source(id:&str,kind:&str)->Dem{serde_json::from_value(json!({"id":id,"title":"DEM","path":"local.tif","target_epsg":32632,"units":"metres","surface_kind":kind})).unwrap()}
 #[test]fn bounded_reference_sample_ignores_nodata_and_preserves_signed_values(){
  let meta=json!({"bands":[{"overviews":[{"size":[4000,4000]},{"size":[800,900]},{"size":[40,20]}]}]});
  assert_eq!(bounded_reference_overview(&meta),Some((1,64,64)));
  assert_eq!(bounded_reference_overview(&json!({"bands":[{"overviews":[{"size":[8,12]}]}]})),Some((0,8,12)));
  assert_eq!(bounded_reference_overview(&json!({"bands":[{"overviews":[{"size":[1001,1001]}]}]})),None);
  assert_eq!(representative_reference([f64::NAN,f64::INFINITY,-32768.,3000.,500.,-12.,10.,20_000.].into_iter(),Some(-32768.)),Some((255.,4)));
  assert_eq!(representative_reference([0.,-50.,10.].into_iter(),Some(0.)),Some((-20.,2)));
  assert_eq!(representative_reference([0.,f64::NAN].into_iter(),Some(0.)),None);
 }
 #[tokio::test]async fn real_large_overview_projection_reference_is_source_wide_and_seam_stable(){
  use std::io::{BufWriter,Write};
  use map_tile_render_gpu::tile::Tile;
  if !std::process::Command::new("gdal_translate").arg("--version").output().is_ok_and(|r|r.status.success()) {
   assert!(std::env::var("CI").ok().as_deref()!=Some("true"),"CI requires GDAL");return;
  }
  let dir=tempfile::tempdir().unwrap();let asc=dir.path().join("source.asc");let tif=dir.path().join("source.tif");
  // More than one million cells, deliberately skewed elevation distribution,
  // with explicit NoData. Neither terrestrial nor measured extrema midpoint
  // equals the representative source height 340m.
  {
   let mut w=BufWriter::new(std::fs::File::create(&asc).unwrap());
   writeln!(w,"ncols 1024\nnrows 1024\nxllcorner 44.8\nyllcorner 42.8\ncellsize 0.0004\nNODATA_value -32768").unwrap();
   let row=(0..1024).map(|x|if x<64{"-32768 "}else if x>=896{"2100 "}else{"340 "}).collect::<String>();
   for _ in 0..1024{writeln!(w,"{row}").unwrap()}
  }
  command("gdal_translate",&["-q".into(),"-if".into(),"AAIGrid".into(),"-of".into(),"GTiff".into(),"-ot".into(),"Int16".into(),"-co".into(),"TILED=YES".into(),"-a_srs".into(),"EPSG:4326".into(),string_path(&asc).unwrap(),string_path(&tif).unwrap()]).await.unwrap();
  command("gdaladdo",&["-q".into(),"-r".into(),"nearest".into(),string_path(&tif).unwrap(),"2".into(),"4".into(),"8".into(),"16".into()]).await.unwrap();
  let meta=info(&tif).await.unwrap();validate_window_metadata(&meta).unwrap();
  assert_eq!(representative_dem_reference(&tif,&meta).await.unwrap(),(340.,3840));
  let mut d=source("projection-reference-fixture","dtm");d.path=tif;d.target_epsg=32638;
  let dem=ObliqueDem{identity:dem_identity(&d).unwrap(),source:d,project_asset:false,shared_asset:None};
  let p=oblique_dem_profile(&dem).await.unwrap();
  let p2=oblique_dem_profile(&dem).await.unwrap();
  assert_eq!(p.reference_method,"bounded_overview_median");assert_eq!(p.reference_m,340.);assert_eq!(p.reference_m.to_bits(),p2.reference_m.to_bits());
  assert_eq!((p.min_m,p.max_m),(-12000.,10000.));
  assert!(p.max_relative_projected_m>=12340.02);
  let left=Tile::new(15,20479,12040).unwrap();let right=Tile::new(15,20480,12040).unwrap();
  let a=oblique_dem_grid(&dem,p,left,32.).await.unwrap();let b=oblique_dem_grid(&dem,p2,right,32.).await.unwrap();
  let bb=left.bounds();let x=bb[2];let y=(bb[1]+bb[3])*0.5;
  assert!(a.has_faces()&&b.has_faces());
  assert_eq!(a.sample(x,y),Some(0.));assert_eq!(a.sample(x,y),b.sample(x,y));
 }
 #[test]fn coarse_dsm_spacing_guard_rejects_high_resolution(){
  let footprint=json!({"wgs84Extent":{"coordinates":[[[7.419,43.746],[7.419,43.7298889],[7.4370556,43.7298889],[7.4370556,43.746],[7.419,43.746]]] }});
  assert!(approximate_grounding_spacing(&footprint,65,58).unwrap()>20.);
  assert!(approximate_grounding_spacing(&footprint,6500,5800).unwrap()<1.);
  assert!(approximate_grounding_spacing(&json!({}),65,58).is_none());
 }
 #[test]fn legacy_and_explicit_kind_validation_and_auto_selection(){
  let legacy:Dem=serde_json::from_value(json!({"id":"legacy","title":"elevation","path":"a.tif","target_epsg":32632})).unwrap();
  assert_eq!(legacy.surface_kind,SurfaceKind::Unknown);assert!(!legacy.allow_approximate_grounding);
  assert!(serde_json::from_value::<Dem>(json!({"id":"bad","title":"elevation","path":"a.tif","target_epsg":32632,"surface_kind":"heightmap"})).is_err());
  assert_eq!(pick_auto_registry(vec![source("surface","dsm"),source("ground","dtm")]).unwrap().id,"ground");
  assert!(pick_auto_registry(vec![source("ground1","dtm"),source("ground2","dtm")]).is_none());
  assert!(pick_auto_registry(vec![source("surface","dsm"),legacy]).is_none());
  assert_eq!(project_selector("project-dtm:images/dem/a.tif"),Some(("images/dem/a.tif",SurfaceKind::Dtm,false)));
  assert_eq!(project_selector("project-dsm-approx:images/dem/a.tif"),Some(("images/dem/a.tif",SurfaceKind::Dsm,true)));
 }
}
