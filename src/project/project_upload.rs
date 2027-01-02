//! Bounded local ingestion: RFC 7946, selected GeoPackage vector and physical GeoTIFF.
//! Only explicitly validated flat raster MBTiles; no URL resolution, external sidecars or user-specified GDAL options.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub(crate) const VECTOR_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const RASTER_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const PROJECT_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const PROJECT_FILES: usize = 64;
const MAX_POSITIONS: usize = 250_000;
const MAX_FEATURES: usize = 100_000;
const MAX_RING: usize = 10_000;
const MAX_CELLS: u64 = 16_777_216;
const INFO_BYTES: usize = 512 * 1024;
/// Fixed, trusted validation reasons used by the redacted upload log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DatasetLimit {
    Features,
    ConvertedBytes,
    RasterNumericBand,
    RasterBands,
    RasterDimensions,
    RasterCrs,
    RasterTransform,
    RasterExtent,
    RasterPhysical,
    RasterDecode,
}
impl DatasetLimit {
    pub(crate) fn code(self) -> &'static str {
        match self { Self::Features => "feature_budget", Self::ConvertedBytes => "converted_byte_budget",
            Self::RasterNumericBand => "raster_numeric_band",Self::RasterBands => "raster_bands",Self::RasterDimensions => "raster_dimensions",Self::RasterCrs => "raster_crs",Self::RasterTransform => "raster_transform",Self::RasterExtent => "raster_extent",Self::RasterPhysical => "raster_physical",Self::RasterDecode => "raster_decode" }
    }
    pub(crate) fn message(self) -> &'static str {
        match self { Self::Features => "too many features", Self::ConvertedBytes => "GeoPackage command output exceeds limit",
            Self::RasterNumericBand => "single numeric elevation band: use explicit DEM import and confirm metres",
            Self::RasterBands => "GeoTIFF imagery requires 1 to 4 Byte bands",
            Self::RasterDimensions => "GeoTIFF imagery exceeds 16777216 cells",
            Self::RasterCrs => "GeoTIFF has no embedded coordinate reference system",
            Self::RasterTransform => "GeoTIFF has missing or invalid geotransform",
            Self::RasterExtent => "GeoTIFF extent cannot be mapped to WGS84",
            Self::RasterPhysical => "not a readable physical GeoTIFF",
            Self::RasterDecode => "GeoTIFF cannot be decoded and reprojected" }
    }
}
impl std::fmt::Display for DatasetLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.message()) }
}
impl std::error::Error for DatasetLimit {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Format {
    Geojson,
    Geotiff,
    Geopackage,
    ShapefileZip,
    FlatGeobuf,
    Mbtiles,
}
impl Format {
    pub(crate) fn from_name(name: &str) -> Result<Self> {
        ensure!(
            name.len() <= 240
                && !name.is_empty()
                && !name.starts_with('.')
                && !name
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')),
            "invalid filename"
        );
        match name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref()
        {
            Some("geojson") => Ok(Self::Geojson),
            Some("gpkg") => Ok(Self::Geopackage),
            Some("zip") => Ok(Self::ShapefileZip),
            Some("fgb") => Ok(Self::FlatGeobuf),
            Some("mbtiles") => Ok(Self::Mbtiles),
            Some("tif" | "tiff") => Ok(Self::Geotiff),
            _ => anyhow::bail!("only GeoJSON, vector GeoPackage, zipped Shapefile, FlatGeobuf, GeoTIFF and raster MBTiles supported"),
        }
    }
    pub(crate) fn limit(self) -> usize {
        match self {
            Self::Geojson => VECTOR_BYTES,
            Self::Geotiff | Self::Geopackage | Self::ShapefileZip | Self::FlatGeobuf | Self::Mbtiles => RASTER_BYTES,
        }
    }
    pub(crate) fn requires_vector_layer(self) -> bool {
        matches!(self, Self::Geopackage | Self::ShapefileZip | Self::FlatGeobuf)
    }
    fn vector_file_kind(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::ShapefileZip => Some(("shapefile_zip", "source.zip")),
            Self::FlatGeobuf => Some(("flatgeobuf", "source.fgb")),
            _ => None,
        }
    }
    /// Raw elevations have a distinct, server-generated namespace. Normal
    /// image imports can never produce this type of project asset.
    pub(crate) fn dem_asset_path(name: &str, data: &[u8]) -> Result<String> {
        ensure!(Self::from_name(name)? == Self::Geotiff, "DEM requires a GeoTIFF filename");
        ensure!(!data.is_empty() && data.len() <= RASTER_BYTES, "invalid DEM size");
        ensure!(
            [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"]
                .iter()
                .any(|magic| data.starts_with(*magic)),
            "not a TIFF dataset"
        );
        Ok(Self::Geotiff
            .asset_path(name, data)
            .replacen("images/uploads/", "images/dem/", 1))
    }

    pub(crate) fn asset_path(self, name: &str, data: &[u8]) -> String {
        let hash: String = Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let stem: String = name
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or_default()
            .chars()
            .take(32)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let stem = stem.trim_matches('_');
        let stem = if stem.is_empty() { "dataset" } else { stem };
        match self {
            Self::Geojson | Self::Geopackage | Self::ShapefileZip | Self::FlatGeobuf => {
                format!("data/uploads/{stem}-{}.geojson", &hash[..16])
            }
            Self::Geotiff => format!("images/uploads/{stem}-{}.tif", &hash[..16]),
            Self::Mbtiles => format!("images/uploads/{stem}-{}.mbtiles", &hash[..16]),
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum DatasetMetadata {
    Vector {
        feature_count: usize,
        geometry_type: &'static str,
        crs: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        imported_from: Option<GeoPackageProvenance>,
    },
    RasterTiles {
        tile_count: u32,
        min_zoom: u8,
        max_zoom: u8,
        format: String,
        bounds_wgs84: [f64; 4],
    },
    Raster {
        width: u64,
        height: u64,
        bands: usize,
        bounds_wgs84: [f64; 4],
    },
}
fn position(v: &Value, n: &mut usize) -> Result<()> {
    let v = v.as_array().context("position must be an array")?;
    ensure!((2..=3).contains(&v.len()), "position dimension");
    let values = v
        .iter()
        .map(|x| {
            x.as_f64()
                .filter(|n| n.is_finite())
                .context("invalid coordinate")
        })
        .collect::<Result<Vec<_>>>()?;
    crate::tile::project(&values)?;
    *n += 1;
    ensure!(*n <= MAX_POSITIONS, "too many positions");
    Ok(())
}
fn line(v: &Value, n: &mut usize, ring: bool) -> Result<()> {
    let v = v
        .as_array()
        .context("geometry coordinates must be an array")?;
    ensure!(v.len() >= if ring { 4 } else { 2 }, "geometry is too short");
    if ring {
        ensure!(
            v.len() <= MAX_RING && v.first() == v.last(),
            "invalid or oversized polygon ring"
        );
    }
    for p in v {
        position(p, n)?;
    }
    Ok(())
}
fn polygon(v: &Value, n: &mut usize) -> Result<()> {
    let rings = v.as_array().context("polygon rings missing")?;
    ensure!(!rings.is_empty(), "polygon rings missing");
    // Bounded total size per polygon, even with many interior rings.
    let before = *n;
    for r in rings {
        line(r, n, true)?;
    }
    ensure!(*n - before <= MAX_RING, "polygon exceeds position limit");
    Ok(())
}
fn geometry(v: &Value, n: &mut usize, depth: usize) -> Result<()> {
    ensure!(
        depth <= 8 && v.get("crs").is_none_or(Value::is_null),
        "unsupported geometry nesting or CRS"
    );
    let coords = &v["coordinates"];
    let array = || coords.as_array().context("coordinate array missing");
    match v["type"].as_str() {
        Some("Point") => position(coords, n)?,
        Some("MultiPoint") => {
            for p in array()? {
                position(p, n)?;
            }
        }
        Some("LineString") => line(coords, n, false)?,
        Some("MultiLineString") => {
            for l in array()? {
                line(l, n, false)?;
            }
        }
        Some("Polygon") => polygon(coords, n)?,
        Some("MultiPolygon") => {
            for p in array()? {
                polygon(p, n)?;
            }
        }
        Some("GeometryCollection") => {
            for g in v["geometries"].as_array().context("geometries missing")? {
                geometry(g, n, depth + 1)?;
            }
        }
        _ => anyhow::bail!("unsupported GeoJSON geometry"),
    }
    Ok(())
}
fn feature(v: &Value, n: &mut usize) -> Result<()> {
    ensure!(
        v["type"].as_str() == Some("Feature") && v.get("crs").is_none_or(Value::is_null),
        "invalid feature or CRS"
    );
    let g = v.get("geometry").context("feature geometry missing")?;
    if !g.is_null() {
        geometry(g, n, 0)?;
    }
    Ok(())
}
fn vector_metadata(data: &[u8]) -> Result<DatasetMetadata> {
    let doc: Value = serde_json::from_slice(data)?;
    ensure!(
        doc.get("crs").is_none_or(Value::is_null),
        "use RFC 7946 WGS84 GeoJSON; custom CRS not supported"
    );
    let mut n = 0;
    match doc["type"].as_str() {
        Some("FeatureCollection") => {
            let features = doc["features"].as_array().context("features missing")?;
            if features.len() > MAX_FEATURES { return Err(DatasetLimit::Features.into()); }
            for f in features {
                feature(f, &mut n)?;
            }
        }
        Some("Feature") => feature(&doc, &mut n)?,
        _ => geometry(&doc, &mut n, 0)?,
    }
    ensure!(n > 0, "dataset contains no positions");
    let geo = serde_json::from_value::<geojson::GeoJson>(doc)?;
    let scene = crate::geometry::Scene::new(geo)?;
    let m = scene.metadata();
    Ok(DatasetMetadata::Vector {
        feature_count: m.feature_count,
        geometry_type: m.geometry_type,
        crs: "EPSG:4326",
        imported_from: None,
    })
}

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct GeoPackageLayer {
    name: String,
    geometry_type: String,
    source_epsg: u32,
    #[serde(default, skip_serializing_if="Vec::is_empty")]
    fields: Vec<VectorField>,
}
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct VectorField {
    name: String,
    kind: String,
    native_type: String,
    nullable: bool,
}
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct GeoPackageCatalog {
    layers: Vec<GeoPackageLayer>,
    unsupported_layers: usize,
}
#[derive(Debug, Serialize)]
pub(crate) struct GeoPackageProvenance {
    format: &'static str,
    layer: String,
    source_crs: String,
    source_sha256: String,
}

/// Own the entire input in a private local temporary directory. Never pass a
/// user filename/URL to a format driver. GDAL's dynamic plugins and network
/// projection downloads are disabled; this is a restricted adapter, not an OS
/// sandbox for native GDAL/SQLite.
async fn gpkg_temp(data: &[u8]) -> Result<(tempfile::TempDir, std::path::PathBuf)> {
    ensure!(
        data.len() >= 100
            && data.len() <= RASTER_BYTES
            && data.starts_with(b"SQLite format 3\0")
            && &data[68..72] == b"GPKG",
        "not a physical GeoPackage"
    );
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("source.gpkg");
    tokio::fs::write(&path, data).await?;
    let mut permissions = tokio::fs::metadata(&path).await?.permissions();
    permissions.set_readonly(true);
    tokio::fs::set_permissions(&path, permissions).await?;
    Ok((temp, path))
}

fn gpkg_command(temp: &std::path::Path, gdal_bindings: bool) -> Command {
    // Limit both CPU time and process address space before importing anything.
    // Python and GDAL are already part of the Linux renderer image.
    let mut command = Command::new("/usr/bin/python3");
    command.arg("-I");
    if !gdal_bindings { command.arg("-S"); }
    command
        .arg("-c")
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into()),
        )
        .env("HOME", temp)
        .env("TMPDIR", temp)
        .env("CPL_TMPDIR", temp)
        .env("GDAL_CONFIG_FILE", temp.join("disabled.conf"))
        .env("GDAL_DRIVER_PATH", "disable")
        .env("GDAL_CACHEMAX", "64")
        .env("GDAL_NUM_THREADS", "1")
        .env("OPENBLAS_NUM_THREADS","1")
        .env("OMP_NUM_THREADS","1")
        .env("MKL_NUM_THREADS","1")
        .env("GDAL_PAM_ENABLED", "NO")
        .env("GDAL_DISABLE_READDIR_ON_OPEN", "EMPTY_DIR")
        .env("OGR_SQLITE_LOAD_EXTENSIONS", "")
        .env("OGR_SQLITE_CACHE", "8")
        // GDAL 3.8+ Arrow fast path can fail reprojection of batches with
        // null geometries. Use the classic, checked feature iterator; older
        // GDAL versions already use it.
        .env("OGR2OGR_USE_ARROW_API", "NO")
        .env("PROJ_NETWORK", "OFF")
        .env("CPL_VSIL_CURL_ALLOWED_EXTENSIONS", ".unsupported")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    command
}

const PROCESS_LIMITS: &str = "import resource\nresource.setrlimit(resource.RLIMIT_AS, (768*1024*1024, 768*1024*1024))\nresource.setrlimit(resource.RLIMIT_CPU, (15, 15))\n";

async fn gpkg_output(command: &mut Command, max: usize) -> Result<Vec<u8>> {
    let mut child = command.spawn()?;
    let stdout = child
        .stdout
        .take()
        .context("GeoPackage command stdout unavailable")?;
    let mut buf = Vec::new();
    let status = timeout(Duration::from_secs(20), async {
        stdout.take(max as u64 + 1).read_to_end(&mut buf).await?;
        if buf.len() > max { return Err(DatasetLimit::ConvertedBytes.into()); }
        Ok::<_, anyhow::Error>(child.wait().await?)
    })
    .await??;
    ensure!(
        status.success(),
        "GeoPackage inspection or conversion failed"
    );
    Ok(buf)
}

async fn inspect_gpkg_path(
    temp: &std::path::Path,
    path: &std::path::Path,
) -> Result<GeoPackageCatalog> {
    let mut command = gpkg_command(temp,false);
    command
        .arg(format!(
            "{PROCESS_LIMITS}{}",
            include_str!("gpkg_inspect.py")
        ))
        .arg(path);
    let output = gpkg_output(&mut command, INFO_BYTES).await?;
    let catalog: GeoPackageCatalog = serde_json::from_slice(&output)?;
    ensure!(
        !catalog.layers.is_empty() && catalog.layers.len() <= 64,
        "invalid GeoPackage layer catalog"
    );
    Ok(catalog)
}

async fn file_vector_temp(format: Format, data: &[u8]) -> Result<(tempfile::TempDir, std::path::PathBuf)> {
    let (_, filename) = format.vector_file_kind().context("unknown local vector format")?;
    ensure!(!data.is_empty() && data.len() <= RASTER_BYTES, "invalid vector upload size");
    let temp = tempfile::tempdir()?;
    let path = temp.path().join(filename);
    tokio::fs::write(&path, data).await?;
    let mut permissions = tokio::fs::metadata(&path).await?.permissions();
    permissions.set_readonly(true);
    tokio::fs::set_permissions(&path, permissions).await?;
    Ok((temp, path))
}
async fn inspect_file_vector(format: Format, data: &[u8]) -> Result<GeoPackageCatalog> {
    let (temp, path) = file_vector_temp(format, data).await?;
    let (kind, _) = format.vector_file_kind().context("unknown local vector format")?;
    let mut command = gpkg_command(temp.path(), true);
    command.arg(format!("{PROCESS_LIMITS}{}", include_str!("vector_file.py")))
        .arg("inspect").arg(kind).arg(&path);
    let output = gpkg_output(&mut command, INFO_BYTES).await?;
    let catalog: GeoPackageCatalog = serde_json::from_slice(&output)?;
    ensure!(!catalog.layers.is_empty() && catalog.layers.len() <= 64, "invalid vector layer catalog");
    Ok(catalog)
}
pub(crate) async fn inspect_vector(format: Format, data: &[u8]) -> Result<GeoPackageCatalog> {
    if format == Format::Geopackage {
        let (temp, path) = gpkg_temp(data).await?;
        inspect_gpkg_path(temp.path(), &path).await
    } else {
        inspect_file_vector(format, data).await
    }
}

/// RFC7946 export may split a geometry at the date line; permit the same
/// geometry family, but never silently accept an unrelated declared type.
fn declared_geometry_matches(doc: &Value, declared: &str) -> Result<()> {
    ensure!(
        doc["type"] == "FeatureCollection",
        "invalid converted feature collection"
    );
    let features = doc["features"]
        .as_array()
        .context("missing converted features")?;
    for f in features {
        let geometry = f.get("geometry").context("missing converted geometry")?;
        if geometry.is_null() || declared == "GEOMETRY" {
            continue;
        }
        let kind = geometry["type"]
            .as_str()
            .context("missing converted geometry type")?;
        let same_family = match declared {
            "POINT" | "MULTIPOINT" => matches!(kind, "Point" | "MultiPoint"),
            "LINESTRING" | "MULTILINESTRING" => matches!(kind, "LineString" | "MultiLineString"),
            "POLYGON" | "MULTIPOLYGON" => matches!(kind, "Polygon" | "MultiPolygon"),
            "GEOMETRYCOLLECTION" => kind == "GeometryCollection",
            _ => false,
        };
        ensure!(
            same_family,
            "converted geometry conflicts with declared GeoPackage geometry type"
        );
    }
    Ok(())
}

async fn normalize_selected_vector(
    format: Format,
    data: axum::body::Bytes,
    layer: &str,
) -> Result<(axum::body::Bytes, DatasetMetadata)> {
    // Inspect in an independent temporary directory; never reuse an extracted
    // archive or trust caller-provided metadata during conversion.
    let catalog = inspect_vector(format, &data).await?;
    let selected = catalog
        .layers
        .into_iter()
        .find(|item| item.name == layer)
        .context("select an eligible GeoPackage layer")?;
    let source_crs = format!("EPSG:{}", selected.source_epsg);
    let (temp, path) = if format == Format::Geopackage {gpkg_temp(&data).await?} else {file_vector_temp(format, &data).await?};
    let mut command = gpkg_command(temp.path(), true);
    let source_format = if format == Format::Geopackage {
        command.arg(format!("{PROCESS_LIMITS}{}", include_str!("gpkg_convert.py")))
            .arg(&path).arg(&selected.name).arg(&source_crs);
        "geopackage"
    } else {
        let (kind, _) = format.vector_file_kind().context("unknown local vector format")?;
        command.arg(format!("{PROCESS_LIMITS}{}", include_str!("vector_file.py")))
            .arg("convert").arg(kind).arg(&path).arg(&selected.name);
        kind
    };
    let output = gpkg_output(&mut command, VECTOR_BYTES).await?;
    let source_sha256 = Sha256::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    tokio::task::spawn_blocking(move || {
        let mut doc: Value = serde_json::from_slice(&output)?;
        declared_geometry_matches(&doc, &selected.geometry_type)?;
        let provenance = GeoPackageProvenance {
            format: source_format,
            layer: selected.name,
            source_crs,
            source_sha256,
        };
        // A non-geometry foreign member records the original selected table,
        // declared source CRS and container checksum in the immutable asset.
        doc.as_object_mut()
            .context("GeoPackage output is not an object")?
            .insert("map_tile_import".into(), serde_json::to_value(&provenance)?);
        let normalized = serde_json::to_vec(&doc)?;
        ensure!(
            normalized.len() <= VECTOR_BYTES,
            "normalized vector exceeds limit"
        );
        let mut meta = vector_metadata(&normalized)?;
        if let DatasetMetadata::Vector { imported_from, .. } = &mut meta {
            *imported_from = Some(provenance);
        }
        Ok((axum::body::Bytes::from(normalized), meta))
    })
    .await?
}
async fn raster_metadata(data: &[u8]) -> Result<DatasetMetadata> {
    if ![b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"].iter().any(|magic| data.starts_with(*magic)) { return Err(DatasetLimit::RasterPhysical.into()); }
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("source.tif");
    tokio::fs::write(&path, data).await?;
    let mut child = Command::new("gdalinfo")
        .args([
            "-json", "-nomd", "-norat", "-noct", "-nogcp", "-if", "GTiff",
        ])
        .arg(&path)
        .env("GDAL_CACHEMAX", "64")
        .env("GDAL_NUM_THREADS", "1")
        .env("GDAL_PAM_ENABLED", "NO")
        .env("GDAL_DISABLE_READDIR_ON_OPEN", "EMPTY_DIR")
        .env("PROJ_NETWORK", "OFF")
        .env("CPL_TMPDIR", temp.path())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().context("GDAL stdout unavailable")?;
    let mut buf = Vec::new();
    let status = timeout(Duration::from_secs(15), async {
        stdout
            .take(INFO_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .await?;
        ensure!(buf.len() <= INFO_BYTES, "GDAL metadata exceeded limit");
        Ok::<_, anyhow::Error>(child.wait().await?)
    })
    .await??;
    if !status.success() {return Err(DatasetLimit::RasterPhysical.into());}
    let value: Value = serde_json::from_slice(&buf).map_err(|_|DatasetLimit::RasterPhysical)?;
    if value["driverShortName"] != "GTiff" {return Err(DatasetLimit::RasterPhysical.into());}
    let w = value["size"][0].as_u64().unwrap_or(0);
    let h = value["size"][1].as_u64().unwrap_or(0);
    let bands = value["bands"].as_array().ok_or(DatasetLimit::RasterBands)?;
    if !value["coordinateSystem"]["wkt"].as_str().is_some_and(|s| !s.is_empty()) {
        return Err(DatasetLimit::RasterCrs.into());
    }
    let t: [f64; 6] = serde_json::from_value(value["geoTransform"].clone()).map_err(|_|DatasetLimit::RasterTransform)?;
    let det=t[1]*t[5]-t[2]*t[4];
    if !t.iter().all(|v|v.is_finite())||!det.is_finite()||det==0.0 {return Err(DatasetLimit::RasterTransform.into());}
    // The sample type alone does NOT prove elevations. Provide an explicit
    // DEM path, where the operator declares metre units and native validation
    // checks the original numeric samples, nodata and CRS before publication.
    if bands.len()==1 && bands[0]["type"].as_str().is_some_and(|v|matches!(v,"UInt16"|"Int16"|"UInt32"|"Int32"|"Float32"|"Float64"))
        && bands[0]["colorInterpretation"].as_str().is_some_and(|v|matches!(v,"Gray"|"Undefined")) {
        return Err(DatasetLimit::RasterNumericBand.into());
    }
    if w==0||h==0||w.saturating_mul(h)>MAX_CELLS {return Err(DatasetLimit::RasterDimensions.into());}
    if !(1..=4).contains(&bands.len())||bands.iter().any(|b|b["type"]!="Byte") { return Err(DatasetLimit::RasterBands.into()); }
    let ring = value["wgs84Extent"]["coordinates"][0].as_array().ok_or(DatasetLimit::RasterExtent)?;
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in ring {
        let x = p[0].as_f64().ok_or(DatasetLimit::RasterExtent)?;
        let y = p[1].as_f64().ok_or(DatasetLimit::RasterExtent)?;
        crate::tile::project(&[x, y]).map_err(|_|DatasetLimit::RasterExtent)?;
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
    }
    if !(bounds[0]<bounds[2]&&bounds[1]<bounds[3]) {return Err(DatasetLimit::RasterExtent.into());}
    // A real warp of the center tile confirms that the image can be decoded,
    // reprojected and encoded by the same adapter used by the renderer.
    let lo = crate::tile::project(&[bounds[0], bounds[1]])?;
    let hi = crate::tile::project(&[bounds[2], bounds[3]])?;
    crate::sources::raster_tile(&path, [lo[0], lo[1], hi[0], hi[1]], 64).await.map_err(|_|DatasetLimit::RasterDecode)?;
    Ok(DatasetMetadata::Raster {
        width: w,
        height: h,
        bands: bands.len(),
        bounds_wgs84: bounds,
    })
}
/// Uploaded SQLite is never handed to GDAL. Rebuild only checked flat
/// raster tiles into a fresh, physical MBTiles archive with fixed metadata.
async fn normalize_mbtiles(data: axum::body::Bytes) -> Result<(axum::body::Bytes, DatasetMetadata)> {
    ensure!(data.starts_with(b"SQLite format 3\0"), "not an MBTiles archive");
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input.mbtiles");
    let output = temp.path().join("normalized.mbtiles");
    tokio::fs::write(&input, &data).await?;
    let mut command = gpkg_command(temp.path(), true);
    command.arg(format!("{PROCESS_LIMITS}{}", include_str!("mbtiles_normalize.py")))
        .arg(&input).arg(&output);
    let meta: Value = serde_json::from_slice(&gpkg_output(&mut command, 4096).await.context("MBTiles normalization failed")?)?;
    let bounds: [f64; 4] = serde_json::from_value(meta["bounds_wgs84"].clone())?;
    let count = meta["tile_count"].as_u64().context("missing tile count")?;
    let min = meta["min_zoom"].as_u64().context("missing min zoom")?;
    let max = meta["max_zoom"].as_u64().context("missing max zoom")?;
    let format = meta["format"].as_str().context("missing raster format")?;
    ensure!(count > 0 && count <= 4096 && min <= max && max <= 22
        && matches!(format, "png" | "jpg") && bounds.iter().all(|n| n.is_finite())
        && bounds[0] < bounds[2] && bounds[1] < bounds[3], "invalid MBTiles metadata");
    ensure!(tokio::fs::metadata(&output).await?.len() <= RASTER_BYTES as u64,
        "normalized archive exceeds size limit");
    // Make GDAL actually open and warp the normalized output before publishing.
    let sample: [u32; 3] = serde_json::from_value(meta["sample_xyz"].clone())?;
    ensure!(sample[0] <= 22, "invalid sample zoom");
    let tile = crate::tile::Tile::new(sample[0] as u8, sample[1], sample[2])?;
    crate::sources::raster_tile(&output, tile.bounds(), 64).await?;
    let bytes = tokio::fs::read(&output).await?;
    Ok((bytes.into(), DatasetMetadata::RasterTiles {
        tile_count: count as u32, min_zoom: min as u8, max_zoom: max as u8,
        format: format.into(), bounds_wgs84: bounds,
    }))
}
/// Convert a provider SHA-256-verified Natural Earth archive, not arbitrary
/// user ZIP files. Output still passes the ordinary GeoTIFF validator.
pub(super) async fn prepare_online_raster(archive: &[u8], member: &str) -> Result<(axum::body::Bytes,DatasetMetadata)> {
    ensure!(matches!(member,"SR_50M.tif"|"GRAY_50M_SR_W.tif"),"unknown curated raster");
    ensure!(!archive.is_empty()&&archive.len()<=16*1024*1024,"raster archive exceeds limit");
    let temp=tempfile::tempdir()?;
    let input=temp.path().join("download.zip");
    let output=temp.path().join("overview.tif");
    tokio::fs::write(&input,archive).await?;
    let mut command=gpkg_command(temp.path(),true);
    command.arg(format!("{PROCESS_LIMITS}{}",include_str!("online_raster.py")))
        .arg(&input).arg(member).arg(&output);
    gpkg_output(&mut command,1024).await?;
    let meta=tokio::fs::symlink_metadata(&output).await?;
    ensure!(meta.is_file()&&meta.len()>0&&meta.len()<=RASTER_BYTES as u64,"raster output exceeds native limit");
    let bytes=tokio::fs::read(&output).await?;
    validate(Format::Geotiff,bytes.into()).await
}
pub(crate) async fn validate(format:Format,data:axum::body::Bytes)->Result<(axum::body::Bytes,DatasetMetadata)>{
    validate_selected(format,data,None).await
}
pub(crate) async fn validate_selected(
    format: Format,
    data: axum::body::Bytes,
    layer: Option<&str>,
) -> Result<(axum::body::Bytes, DatasetMetadata)> {
    ensure!(
        !data.is_empty() && data.len() <= format.limit(),
        "invalid upload size"
    );
    ensure!(
        layer.is_none() || format.requires_vector_layer(),
        "layer applies only to an inspected vector container"
    );
    match format {
        Format::Geopackage | Format::ShapefileZip | Format::FlatGeobuf => {
            normalize_selected_vector(format, data, layer.context("select an eligible vector layer")?).await
        }
        Format::Geojson => {
            tokio::task::spawn_blocking(move || {
                let meta = vector_metadata(&data)?;
                Ok((data, meta))
            })
            .await?
        }
        Format::Mbtiles => normalize_mbtiles(data).await,
        Format::Geotiff => {
            let meta = raster_metadata(&data).await?;
            Ok((data, meta))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_formats_paths_and_bounded_vector() {
        for name in [
            "../a.geojson",
            "a/b.geojson",
            "a\\b.geojson",
            "https:a.tif",
            ".hidden.tif",
            "a.shp",
            "a.png",
            "a.vrt",
        ] {
            assert!(Format::from_name(name).is_err(), "{name}");
        }
        for name in ["Survey.ZIP", "Survey.FGB"] {
            let vector=Format::from_name(name).unwrap();
            assert!(vector.requires_vector_layer() && vector.limit()==RASTER_BYTES);
            assert!(vector.asset_path(name,b"normalized").ends_with(".geojson"));
        }
        let mbtiles = Format::from_name("tiles.MBTILES").unwrap();
        assert_eq!(mbtiles, Format::Mbtiles);
        assert_eq!(mbtiles.limit(), RASTER_BYTES);
        assert!(mbtiles.asset_path("tiles.mbtiles", b"normalized").ends_with(".mbtiles"));
        let gpkg = Format::from_name("Survey.GPKG").unwrap();
        assert_eq!(gpkg, Format::Geopackage);
        assert_eq!(gpkg.limit(), RASTER_BYTES);
        assert!(gpkg
            .asset_path("Survey.gpkg", b"normalized")
            .ends_with(".geojson"));
        let bytes = b"{\"type\":\"Point\",\"coordinates\":[30,45]}";
        let f = Format::from_name("Точки.GEOJSON").unwrap();
        let path = f.asset_path("Точки.GEOJSON", bytes);
        assert!(path.starts_with("data/uploads/dataset-") && path.ends_with(".geojson"));
        assert_ne!(path, f.asset_path("Точки.GEOJSON", b"other"));
        assert!(matches!(
            vector_metadata(bytes).unwrap(),
            DatasetMetadata::Vector {
                feature_count: 1,
                ..
            }
        ));
        for invalid in [
            r#"{"type":"Point","coordinates":[100000,500000]}"#,
            r#"{"type":"Point","coordinates":[0,91]}"#,
            r#"{"type":"Point","crs":{"type":"name","properties":{"name":"EPSG:3857"}},"coordinates":[0,0]}"#,
            r#"{"type":"LineString","coordinates":[[0,0]]}"#,
            r#"{"type":"Polygon","coordinates":[[[0,0],[1,1],[0,1],[1,0]]]}"#,
            r#"{"type":"FeatureCollection","features":[]}"#,
            r#"{"type":"FeatureCollection","features":[{"type":"NotFeature","geometry":{"type":"Point","coordinates":[0,0]}}]}"#,
        ] {
            assert!(vector_metadata(invalid.as_bytes()).is_err(), "{invalid}");
        }
    }
    #[test]
    fn gpkg_converted_geometry_family_is_checked() {
        let doc = serde_json::json!({"type":"FeatureCollection","features":[
            {"geometry":{"type":"MultiPolygon"}},{"geometry":null}
        ]});
        assert!(declared_geometry_matches(&doc, "POLYGON").is_ok());
        assert!(declared_geometry_matches(&doc, "GEOMETRY").is_ok());
        assert!(declared_geometry_matches(&doc, "POINT").is_err());
        assert!(declared_geometry_matches(&doc, "GEOMETRYCOLLECTION").is_err());
    }
    #[tokio::test]
    async fn raster_validation_requires_georeferencing() {
        if std::process::Command::new("gdalinfo")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.tif");
        let status = std::process::Command::new("gdal_create")
            .args([
                "-of",
                "GTiff",
                "-ot",
                "Byte",
                "-outsize",
                "8",
                "8",
                "-burn",
                "90",
                "-a_srs",
                "EPSG:4326",
                "-a_ullr",
                "-1",
                "1",
                "1",
                "-1",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(matches!(
            raster_metadata(&std::fs::read(&path).unwrap())
                .await
                .unwrap(),
            DatasetMetadata::Raster {
                width: 8,
                height: 8,
                bands: 1,
                ..
            }
        ));
        let unreferenced = temp.path().join("blank.tif");
        assert!(std::process::Command::new("gdal_create")
            .args(["-of", "GTiff", "-outsize", "8", "8", "-burn", "90"])
            .arg(&unreferenced)
            .status()
            .unwrap()
            .success());
        assert!(raster_metadata(&std::fs::read(unreferenced).unwrap())
            .await
            .is_err());
        assert!(raster_metadata(b"<VRTDataset/>").await.is_err());
    }
}
