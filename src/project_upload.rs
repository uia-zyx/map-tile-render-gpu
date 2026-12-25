//! Strict first-slice ingestion: single-file RFC 7946 and physical GeoTIFF only.
//! No archives, URL resolution, external sidecars or user-specified GDAL options.
use anyhow::{ensure, Context, Result};
use serde::Serialize;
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Format {
    Geojson,
    Geotiff,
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
            Some("tif" | "tiff") => Ok(Self::Geotiff),
            _ => anyhow::bail!("only GeoJSON and GeoTIFF supported"),
        }
    }
    pub(crate) fn limit(self) -> usize {
        match self {
            Self::Geojson => VECTOR_BYTES,
            Self::Geotiff => RASTER_BYTES,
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
            Self::Geojson => format!("data/uploads/{stem}-{}.geojson", &hash[..16]),
            Self::Geotiff => format!("images/uploads/{stem}-{}.tif", &hash[..16]),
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
            ensure!(features.len() <= MAX_FEATURES, "too many features");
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
    })
}
async fn raster_metadata(data: &[u8]) -> Result<DatasetMetadata> {
    ensure!(
        [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"]
            .iter()
            .any(|magic| data.starts_with(*magic)),
        "not a TIFF dataset"
    );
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
    ensure!(status.success(), "GeoTIFF cannot be opened");
    let value: Value = serde_json::from_slice(&buf)?;
    ensure!(value["driverShortName"] == "GTiff", "not physical GeoTIFF");
    let w = value["size"][0].as_u64().unwrap_or(0);
    let h = value["size"][1].as_u64().unwrap_or(0);
    ensure!(
        w > 0 && h > 0 && w.saturating_mul(h) <= MAX_CELLS,
        "image dimensions exceed limit"
    );
    let bands = value["bands"].as_array().context("missing bands")?;
    ensure!(
        (1..=4).contains(&bands.len()) && bands.iter().all(|b| b["type"] == "Byte"),
        "only 1–4 byte image bands supported"
    );
    ensure!(
        value["coordinateSystem"]["wkt"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "GeoTIFF has no CRS"
    );
    let t: [f64; 6] = serde_json::from_value(value["geoTransform"].clone())?;
    ensure!(
        t.iter().all(|v| v.is_finite())
            && (t[1] * t[5] - t[2] * t[4]).abs() > 0.0
            && (t[1] * t[5] - t[2] * t[4]).is_finite(),
        "missing or invalid geotransform"
    );
    let ring = value["wgs84Extent"]["coordinates"][0]
        .as_array()
        .context("GeoTIFF cannot transform to WGS84")?;
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in ring {
        let x = p[0].as_f64().context("invalid raster extent")?;
        let y = p[1].as_f64().context("invalid raster extent")?;
        crate::tile::project(&[x, y])?;
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
    }
    ensure!(
        bounds[0] < bounds[2] && bounds[1] < bounds[3],
        "empty raster extent"
    );
    // A real warp of the center tile confirms that the image can be decoded,
    // reprojected and encoded by the same adapter used by the renderer.
    let lo = crate::tile::project(&[bounds[0], bounds[1]])?;
    let hi = crate::tile::project(&[bounds[2], bounds[3]])?;
    crate::sources::raster_tile(&path, [lo[0], lo[1], hi[0], hi[1]], 64).await?;
    Ok(DatasetMetadata::Raster {
        width: w,
        height: h,
        bands: bands.len(),
        bounds_wgs84: bounds,
    })
}
pub(crate) async fn validate(
    format: Format,
    data: axum::body::Bytes,
) -> Result<(axum::body::Bytes, DatasetMetadata)> {
    ensure!(
        !data.is_empty() && data.len() <= format.limit(),
        "invalid upload size"
    );
    match format {
        Format::Geojson => {
            tokio::task::spawn_blocking(move || {
                let meta = vector_metadata(&data)?;
                Ok((data, meta))
            })
            .await?
        }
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
            "a.zip",
            "a.png",
            "a.vrt",
            "a.gpkg",
        ] {
            assert!(Format::from_name(name).is_err(), "{name}");
        }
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
