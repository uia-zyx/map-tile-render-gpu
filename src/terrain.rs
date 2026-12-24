//! Bounded offline DEM derivation. Only operator-registered local rasters are accepted.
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
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore};

const MAX_CELLS: usize = 1_000_000;
const MAX_COMMAND_STDOUT: u64 = 1024 * 1024;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_INPUT_BYTES: u64 = 128 * 1024 * 1024;
const NODATA: f64 = -999_999.0;
const TIME_LIMIT: Duration = Duration::from_secs(60);
type Result<T> = std::result::Result<T, TerrainError>;

#[derive(Debug)]
struct TerrainError(StatusCode, &'static str);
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

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dem {
    id: String,
    title: String,
    path: PathBuf,
    target_epsg: u32,
}
struct Terrain {
    sources: HashMap<String, Dem>,
    permit: Semaphore,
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
fn local_path(root: &Path, path: &Path) -> anyhow::Result<PathBuf> {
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
        canonical.metadata()?.len() <= MAX_INPUT_BYTES,
        "DEM file exceeds size limit"
    );
    Ok(canonical)
}
pub fn router() -> anyhow::Result<Router> {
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
                    && valid_utm(dem.target_epsg),
                "invalid DEM ID/title/UTM or duplicate source"
            );
            dem.path = local_path(parent, &dem.path)?;
        }
    }
    Ok(router_with(list))
}
fn router_with(list: Vec<Dem>) -> Router {
    let state = Arc::new(Terrain {
        sources: list.into_iter().map(|d| (d.id.clone(), d)).collect(),
        permit: Semaphore::new(1),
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
        .map(|d| json!({"id":d.id,"title":d.title,"target_epsg":d.target_epsg}))
        .collect();
    sources.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Json(
        json!({"enabled": !sources.is_empty(), "sources": sources, "max_cells":MAX_CELLS,
        "max_bytes": MAX_BYTES, "max_seconds": TIME_LIMIT.as_secs(), "download_only":true,
        "tools":["contours","spots","hillshade","slope","aspect","color_relief","tri"],
        "preview_tools":["hillshade","contours"]}),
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
}
impl Request {
    fn validate(&self) -> Result<()> {
        if !safe_id(&self.dem_id) {
            return Err(bad("invalid DEM ID"));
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
    let _permit = s
        .permit
        .try_acquire()
        .map_err(|_| TerrainError(StatusCode::TOO_MANY_REQUESTS, "terrain processor busy"))?;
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
async fn read_grid(path: &Path, xyz: &Path) -> Result<Grid> {
    let meta = info(path).await?;
    let (w, h) = dimensions(&meta)?;
    let transform: [f64; 6] =
        serde_json::from_value(meta["geoTransform"].clone()).map_err(|_| failed())?;
    command(
        "gdal_translate",
        &[
            "-q".into(),
            "-of".into(),
            "XYZ".into(),
            string_path(path)?,
            string_path(xyz)?,
        ],
    )
    .await?;
    if tokio::fs::metadata(xyz).await.map_err(|_| failed())?.len() > MAX_BYTES {
        return Err(bad("DEM grid exceeds working size limit"));
    }
    let content = tokio::fs::read_to_string(xyz).await.map_err(|_| failed())?;
    let mut values = Vec::with_capacity(w * h);
    for line in content.lines() {
        let mut fields = line.split_whitespace();
        let x = fields
            .next()
            .and_then(|x| x.parse::<f64>().ok())
            .ok_or_else(failed)?;
        let y = fields
            .next()
            .and_then(|x| x.parse::<f64>().ok())
            .ok_or_else(failed)?;
        let z = fields
            .next()
            .and_then(|x| x.parse::<f64>().ok())
            .ok_or_else(failed)?;
        if values.len() >= w * h || fields.next().is_some() {
            return Err(failed());
        }
        let grid = Grid {
            w,
            h,
            values: Vec::new(),
            transform,
        };
        let expected = grid.coord(values.len() % w, values.len() / w);
        if (x - expected[0]).abs() > 0.01
            || (y - expected[1]).abs() > 0.01
            || !x.is_finite()
            || !y.is_finite()
        {
            return Err(failed());
        }
        if Grid::valid(z) && !(-12000.0..=10000.0).contains(&z) {
            return Err(bad(
                "DEM elevations outside supported terrestrial metre range",
            ));
        }
        values.push(z);
    }
    if values.len() != w * h || !values.iter().any(|&v| Grid::valid(v)) {
        return Err(bad("DEM contains no valid elevation samples"));
    }
    Ok(Grid {
        w,
        h,
        values,
        transform,
    })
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
    let meta = info(&dem.path).await?;
    let (w, h) = validate_source(&meta, dem.target_epsg)?;
    let dir = tempfile::tempdir().map_err(|_| failed())?;
    let metric = dir.path().join("metric.tif");
    // Preserve cell budget; metric pixel spacing is calculated by GDAL. No client-supplied path or CRS.
    command(
        "gdalwarp",
        &[
            "-q".into(),
            "-of".into(),
            "GTiff".into(),
            "-t_srs".into(),
            format!("EPSG:{}", dem.target_epsg),
            "-novshift".into(),
            "-ts".into(),
            w.to_string(),
            h.to_string(),
            "-r".into(),
            "bilinear".into(),
            "-dstnodata".into(),
            NODATA.to_string(),
            "-ot".into(),
            "Float32".into(),
            source,
            string_path(&metric)?,
        ],
    )
    .await?;
    let xyz = dir.path().join("grid.xyz");
    let grid = read_grid(&metric, &xyz).await?;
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
