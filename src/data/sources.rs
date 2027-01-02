//! Bounded, read-only adapters for *configured* local files and PostGIS.
//! Paths/connection strings must come from the server configuration, never a request.
//! All vector output uses WGS84 longitude/latitude; raster tile bounds use EPSG:3857.

#[path="raster_rgb_worker.rs"]
mod raster_rgb_worker;

use crate::catalog::{self, FilterExpr, TableRef};
use crate::source_failure::{SourceFailure,SourceFailureKind};
use anyhow::{anyhow, ensure, Context, Result};
use geojson::GeoJson;
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};
use tokio_postgres::types::ToSql;
use futures_util::TryStreamExt;
use std::sync::{Arc,OnceLock};
#[cfg(test)]
use tokio_postgres::NoTls;

const MAX_VECTOR_BYTES: usize = 32 * 1024 * 1024;
const MAX_FILE_FEATURES: usize = 100_000;
const MAX_TILE_FEATURES: i64 = 20_000;
const MAX_TILE_BYTES: usize = 32 * 1024 * 1024;
// Large ordinary renders use compact rows, not a larger GeoJSON cache.
// The limit is a conservative reservation for decoding, ordering, scene
// triangulation and drawing, in addition to the existing renderer permits.
const LARGE_MAX_FEATURES:i64=100_000;
const LARGE_MAX_WIRE:i64=64*1024*1024;
const LARGE_MAX_RESERVATION_MIB:usize=512;
const LARGE_TOTAL_RESERVATION_MIB:usize=1024;
const MIB:usize=1024*1024;
// Original detail streams every selected row through one read-only portal.
// The simultaneous retained data, not the total number of scanned features,
// is charged against a RAM-derived process-wide semaphore.
const DETAIL_PAGE_ROWS:i32=256;
const DETAIL_QUERY_TIMEOUT:Duration=Duration::from_secs(300);
pub struct LargeTileBudget{_header:tokio::sync::OwnedSemaphorePermit,_extra:Option<tokio::sync::OwnedSemaphorePermit>,original_detail:bool}
impl LargeTileBudget{
    pub(crate) fn from_detail(retained:tokio::sync::OwnedSemaphorePermit)->Arc<Self>{Arc::new(Self{_header:retained,_extra:None,original_detail:true})}
    pub(crate) fn detail_vertex_limit(&self)->Option<usize>{
        // Retained source reservation covers exact WKB, decoded coordinates,
        // sorting, triangulation, feature/part metadata and the spatial tree.
        // Leave the ordinary four-million vertex admission unchanged.
        self.original_detail.then(||self._header.num_permits().saturating_mul(MIB)/64)
    }
}
fn large_pool()->Arc<tokio::sync::Semaphore>{
    static POOL:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
    POOL.get_or_init(||Arc::new(tokio::sync::Semaphore::new(LARGE_TOTAL_RESERVATION_MIB))).clone()
}
fn large_reserve(mib:usize)->Result<tokio::sync::OwnedSemaphorePermit>{
    large_pool().try_acquire_many_owned(mib as u32).map_err(|_|anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget)).context("large ordinary source memory admission busy"))
}
fn large_budget(total:usize,n:usize,header:tokio::sync::OwnedSemaphorePermit)->Result<Arc<LargeTileBudget>>{
    let estimated=total.checked_mul(16).and_then(|v|v.checked_add(n.checked_mul(1024)?))
        .ok_or_else(||anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget)))?;
    let mib=estimated.div_ceil(MIB).max(1);
    if mib>LARGE_MAX_RESERVATION_MIB{return Err(anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget)).context("large ordinary source memory reservation exceeds per-source limit"));}
    // The full bounded wire response can be buffered by the network driver
    // before seeing its first row. Header reservation covers that interval.
    let extra=if mib>64{Some(large_reserve(mib-64)?)}else{None};
    Ok(Arc::new(LargeTileBudget{_header:header,_extra:extra,original_detail:false}))
}
fn detail_reject(message:impl Into<String>)->anyhow::Error{
    // All callers construct a local resource/overflow receipt, never SQL or
    // raw driver strings. Keep the actual resource cause in server logs.
    let message=message.into();
    tracing::warn!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),reason=%message,"original_detail_physical_budget");
    anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget)).context(message)
}
/// Effective host and cgroup memory, including ancestor limits. Unknown
/// measurements fall back to the existing shared bounded source pool.
pub(crate) fn detail_memory()->(Option<usize>,Option<usize>){
    use std::fs;
    let info=fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let group=fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    detail_memory_at(Path::new("/sys/fs/cgroup"),&group,&info)
}
fn detail_memory_at(root:&Path,group:&str,info:&str)->(Option<usize>,Option<usize>){
    use std::{fs,path::Component};
    let mem=|key:&str|info.lines().find_map(|l|l.strip_prefix(key)?.split_whitespace().next()?.parse::<usize>().ok().map(|k|k/1024));
    let mut total=mem("MemTotal:");let mut available=mem("MemAvailable:");
    let mut unknown_usage=false;
    let mut scan=|base:&Path,rel:&str|{
        let relative=Path::new(rel.trim_start_matches('/'));
        if relative.components().any(|c|!matches!(c,Component::Normal(_))){return;}
        let mut path=base.join(relative);
        loop{
            for (cap,used) in [("memory.max","memory.current"),("memory.high","memory.current"),("memory.limit_in_bytes","memory.usage_in_bytes")]{
                // Pair capacity and usage in the SAME cgroup. The usage of
                // an unlimited ancestor may include unrelated runner jobs.
                let Some(limit)=fs::read_to_string(path.join(cap)).ok().and_then(|v|v.trim().parse::<u64>().ok()).filter(|v|*v<(1u64<<50)) else{continue};
                let mib=(limit/1048576)as usize;total=Some(total.map_or(mib,|old|old.min(mib)));
                if let Some(usage)=fs::read_to_string(path.join(used)).ok().and_then(|v|v.trim().parse::<u64>().ok()){
                    let slack=(limit.saturating_sub(usage)/1048576)as usize;
                    available=Some(available.map_or(slack,|old|old.min(slack)));
                }else{unknown_usage=true;}
            }
            if path==base||!path.pop(){break;}
        }
    };
    scan(root,"");
    for l in group.lines(){let mut p=l.splitn(3,':');let _=p.next();let controllers=p.next().unwrap_or("");let rel=p.next().unwrap_or("");
        if controllers.is_empty(){scan(root,rel);}else if controllers.split(',').any(|v|v=="memory"){let base=root.join("memory");scan(&base,"");scan(&base,rel);}
    }
    (total,if unknown_usage{None}else{available})
}
#[cfg(test)]
#[test]
fn detail_memory_matches_capacity_and_usage_at_each_ancestor(){
    let root=tempfile::tempdir().unwrap();let p=root.path();
    let put=|dir:&Path,name:&str,value:&str|std::fs::write(dir.join(name),value).unwrap();
    let info="MemTotal: 16777216 kB\nMemAvailable: 12582912 kB\n";
    put(p,"memory.max","max");put(p,"memory.current","17179869184");
    let nested=p.join("runner");std::fs::create_dir(&nested).unwrap();
    put(&nested,"memory.max","8589934592");put(&nested,"memory.current","1073741824");
    assert_eq!(detail_memory_at(p,"0::/runner",info),(Some(8192),Some(7168)));
    put(&nested,"memory.high","4294967296");
    assert_eq!(detail_memory_at(p,"0::/runner",info),(Some(4096),Some(3072)));
    put(p,"memory.max","6442450944");put(p,"memory.current","5905580032");
    assert_eq!(detail_memory_at(p,"0::/runner",info),(Some(4096),Some(512)));
    std::fs::remove_file(nested.join("memory.current")).unwrap();
    assert_eq!(detail_memory_at(p,"0::/runner",info),(Some(4096),None));
    put(p,"memory.max","max");
    assert_eq!(detail_memory_at(p,"0::/",info),(Some(16384),Some(12288)));
}

pub(crate) fn detail_pool()->(Arc<tokio::sync::Semaphore>,usize){
    static POOL:OnceLock<(Arc<tokio::sync::Semaphore>,usize)>=OnceLock::new();
    POOL.get_or_init(||{
        let (total,available)=detail_memory();
        if let (Some(t),Some(_))=(total,available){
            // A quarter of effective RAM for retained original detail;
            // other source leases, CPU/GPU meshes, spool/driver and OS keep
            // the rest. Growth also checks current available memory below.
            let cap=(t/4).max(1).min(u32::MAX as usize).min(tokio::sync::Semaphore::MAX_PERMITS);
            (Arc::new(tokio::sync::Semaphore::new(cap)),cap)
        }else{(large_pool(),LARGE_TOTAL_RESERVATION_MIB)}
    }).clone()
}
pub(crate) fn detail_reserve(pool:&Arc<tokio::sync::Semaphore>,mib:usize)->Result<tokio::sync::OwnedSemaphorePermit>{
    if mib!=0{
        if let Some(available)=detail_memory().1{
            if mib>available/2{return Err(detail_reject(format!("original 3D source memory admission requires {mib} MiB; available physical/cgroup memory {available} MiB")));}
        }
    }
    let count=u32::try_from(mib).map_err(|_|detail_reject("original 3D source reservation overflow"))?;
    pool.clone().try_acquire_many_owned(count).map_err(|_|detail_reject(format!("original 3D source retained memory admission requires {mib} MiB; reserved pool has {} MiB available",pool.available_permits())))
}
type DetailPredicate<'a>=dyn Fn(&geojson::Feature)->bool+Send+Sync+'a;
type DetailCancelled<'a>=dyn Fn()->bool+Send+Sync+'a;
#[derive(Clone,Copy,Default)]
struct DetailSelection<'a>{retain:Option<&'a DetailPredicate<'a>>,cancelled:Option<&'a DetailCancelled<'a>>}
const MAX_RASTER_SIZE: u32 = 2048;
const MAX_RASTER_TEMP_BYTES: usize = 256 * 1024 * 1024;
const GDAL_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(test)]
use crate::pg_pool::AbortConnection;

const MAX_MERCATOR: f64 = 20_037_508.342_789_244;

fn local_file(path: &Path) -> Result<PathBuf> {
    let path = path
        .canonicalize()
        .map_err(|_| anyhow!("configured source file is unavailable"))?;
    ensure!(
        path.is_file(),
        "configured source must be a regular local file"
    );
    // A VRT can itself reference arbitrary remote sources. Do not accept it in
    // this local-file adapter; use a pre-built local GeoTIFF/COG instead.
    ensure!(
        path.extension()
            .and_then(OsStr::to_str)
            .map(str::to_ascii_lowercase)
            .as_deref()
            != Some("vrt"),
        "VRT sources are not supported; use a physical local dataset"
    );
    Ok(path)
}

fn read_limited(path: &Path, max: usize) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|_| anyhow!("could not open configured source"))?;
    ensure!(
        file.metadata()?.len() <= max as u64,
        "source exceeds size limit ({max} bytes)"
    );
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= max,
        "source exceeds size limit ({max} bytes)"
    );
    Ok(bytes)
}

fn parse_geojson(bytes: &[u8], max_features: usize) -> Result<GeoJson> {
    let source = std::str::from_utf8(bytes).context("GeoJSON must be UTF-8")?;
    let result: GeoJson = source.parse().map_err(|_| anyhow!("invalid GeoJSON"))?;
    if let GeoJson::FeatureCollection(collection) = &result {
        ensure!(
            collection.features.len() <= max_features,
            "vector source exceeds feature limit ({max_features})"
        );
    }
    Ok(result)
}

/// Read an RFC 7946 GeoJSON file, using WGS84 lon/lat coordinates.
pub fn load_geojson(path: &Path) -> Result<GeoJson> {
    let path = local_file(path)?;
    parse_geojson(&read_limited(&path, MAX_VECTOR_BYTES)?, MAX_FILE_FEATURES)
}

fn validate_bbox(bounds: [f64; 4], lonlat: bool) -> Result<()> {
    let [x0, y0, x1, y1] = bounds;
    ensure!(
        bounds.iter().all(|v| v.is_finite()) && x0 < x1 && y0 < y1,
        "invalid bounding box"
    );
    let (xmax, ymax) = if lonlat {
        (180., 90.)
    } else {
        (MAX_MERCATOR + 0.1, MAX_MERCATOR + 0.1)
    };
    ensure!(
        x0 >= -xmax && x1 <= xmax && y0 >= -ymax && y1 <= ymax,
        "bounding box outside supported CRS"
    );
    Ok(())
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
}

fn arg(value: impl ToString) -> OsString {
    value.to_string().into()
}

/// Spawn GDAL/OGR without a shell, with limited diagnostic output, low parallelism,
/// and cancellation on timeout. Errors intentionally don't leak configured paths.
async fn gdal(program: &str, args: Vec<OsString>, tmp: &Path, max_temp: usize) -> Result<()> {
    gdal_run(program, args, tmp, max_temp, false, false).await
}
async fn gdal_run(
    program: &str,
    args: Vec<OsString>,
    tmp: &Path,
    max_temp: usize,
    reject_diagnostic: bool,
    raster_deadline: bool,
) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("GDAL_CACHEMAX", "64")
        .env("GDAL_NUM_THREADS", "1")
        .env("GDAL_PAM_ENABLED", "NO")
        .env("CPL_TMPDIR", tmp)
        .env("PROJ_NETWORK", "OFF")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|_| anyhow!("{program} could not start; install GDAL CLI tools"))?;
    let mut stderr = child.stderr.take().context("missing GDAL diagnostics")?;
    let result = timeout(GDAL_TIMEOUT, async {
        // Drain (but don't retain) diagnostics so a noisy data source cannot make
        // the process block on a pipe or allocate unbounded memory.
        let drain = async {
            let mut chunk = [0u8; 4096];
            let mut diagnostic = false;
            while stderr.read(&mut chunk).await? != 0 {
                diagnostic = true;
            }
            Ok::<_, std::io::Error>(diagnostic)
        };
        let wait = async {
            let (status, diagnostic) = tokio::try_join!(child.wait(), drain)?;
            Ok::<_, std::io::Error>((status, diagnostic))
        };
        let monitor = async {
            // GDAL writes only private staging files here. Monitor their aggregate
            // size while processing to abort runaway conversions before reading.
            loop {
                tokio::time::sleep(Duration::from_millis(25)).await;
                let mut dirs = vec![tmp.to_path_buf()];
                let mut bytes = 0u64;
                let mut count = 0usize;
                while let Some(dir) = dirs.pop() {
                    let mut entries = match tokio::fs::read_dir(dir).await {
                        Ok(entries) => entries,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(e) => return Err(e),
                    };
                    while let Some(entry) = entries.next_entry().await? {
                        count += 1;
                        let ty = match entry.file_type().await {
                            Ok(ty) => ty,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                            Err(e) => return Err(e),
                        };
                        if ty.is_dir() {
                            dirs.push(entry.path());
                        } else {
                            match entry.metadata().await {
                                Ok(meta) => bytes = bytes.saturating_add(meta.len()),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                                Err(e) => return Err(e),
                            }
                        }
                        if bytes > max_temp as u64 || count > 512 {
                            return Err::<(std::process::ExitStatus, bool), std::io::Error>(
                                std::io::Error::other("temporary source budget exceeded"),
                            );
                        }
                    }
                }
            }
        };
        tokio::select! { result = wait => result, result = monitor => result }
    })
    .await
    .map_err(|_| if raster_deadline {SourceFailure(SourceFailureKind::RasterTimeout).into()} else {anyhow!("{program} exceeded time limit")})?
    .map_err(|_| anyhow!("{program} failed or exceeded temporary size budget"))?;
    ensure!(
        result.0.success() && !(reject_diagnostic && result.1),
        "{program} could not process configured dataset without diagnostics"
    );
    Ok(())
}

/// MVT extent 4096 => 16 integer units per 256px XYZ pixel. A 64px
/// buffer covers the supported basic maximum radius/width.
pub const MVT_BUFFER_PX: f64 = 64.;
const MAX_MVT_INPUT: usize = 16 * 1024 * 1024;
const MAX_MVT_OUTPUT: usize = 4 * 1024 * 1024;
const MAX_MVT_TEMP: usize = 128 * 1024 * 1024;

// A minimal fail-closed Protobuf scan verifies GDAL didn't inject a feature
// ID, attribute tag, key/value dictionary, another layer or foreign metadata.
// It is not a geometry decoder; GDAL owns clipping and command generation.
fn mvt_varint(bytes: &[u8], at: &mut usize) -> Result<u64> {
    let mut value = 0u64;
    for shift in (0..=63).step_by(7) {
        let b = *bytes.get(*at).context("truncated MVT varint")?;
        *at += 1;
        ensure!(shift != 63 || b <= 1, "MVT varint overflow");
        value |= u64::from(b & 127) << shift;
        if b & 128 == 0 {
            return Ok(value);
        }
    }
    anyhow::bail!("MVT varint overflow")
}
fn mvt_blob<'a>(bytes: &'a [u8], at: &mut usize) -> Result<&'a [u8]> {
    let len = usize::try_from(mvt_varint(bytes, at)?)?;
    let end = (*at).checked_add(len).context("MVT length overflow")?;
    let chunk = bytes.get(*at..end).context("truncated MVT message")?;
    *at = end;
    Ok(chunk)
}
fn validate_geometry_only_mvt(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut at = 0;
    ensure!(mvt_varint(bytes, &mut at)? == 26, "expected MVT layer");
    let layer = mvt_blob(bytes, &mut at)?;
    ensure!(
        at == bytes.len(),
        "unexpected additional MVT layer/metadata"
    );
    at = 0;
    let (mut name, mut extent, mut version, mut features) = (false, false, false, 0usize);
    while at < layer.len() {
        match mvt_varint(layer, &mut at)? {
            10 => {
                ensure!(
                    !name && mvt_blob(layer, &mut at)? == b"data",
                    "invalid MVT layer name"
                );
                name = true;
            }
            18 => {
                let feature = mvt_blob(layer, &mut at)?;
                features += 1;
                ensure!(features <= 20_000, "MVT output feature budget exceeded");
                let (mut i, mut kind, mut geometry) = (0, false, false);
                while i < feature.len() {
                    match mvt_varint(feature, &mut i)? {
                        24 => {
                            ensure!(
                                !kind && (1..=3).contains(&mvt_varint(feature, &mut i)?),
                                "invalid MVT geometry type"
                            );
                            kind = true;
                        }
                        34 => {
                            ensure!(
                                !geometry && !mvt_blob(feature, &mut i)?.is_empty(),
                                "invalid MVT geometry command stream"
                            );
                            geometry = true;
                        }
                        _ => anyhow::bail!("unexpected MVT feature attribute or id"),
                    }
                }
                ensure!(kind && geometry, "incomplete MVT feature");
            }
            40 => {
                ensure!(
                    !extent && mvt_varint(layer, &mut at)? == 4096,
                    "invalid MVT extent"
                );
                extent = true;
            }
            120 => {
                ensure!(
                    !version && mvt_varint(layer, &mut at)? == 2,
                    "invalid MVT version"
                );
                version = true;
            }
            _ => anyhow::bail!("unexpected MVT attribute dictionary or metadata"),
        }
    }
    ensure!(name && extent && version, "incomplete MVT layer");
    Ok(())
}

/// Encode already selected geometry-only GeoJSON with GDAL/GEOS. The
/// requested tile bounds define a private one-tile matrix, so no unrelated
/// tiles are generated even for long features spanning much of the world.
/// A strict GDAL diagnostic or byte budget failure is an error, not a
/// silently degraded/truncated tile. MVT quantization and clipping apply.
pub async fn encode_mvt(tile: crate::tile::Tile, geometry: &GeoJson) -> Result<Vec<u8>> {
    let GeoJson::FeatureCollection(fc) = geometry else {
        anyhow::bail!("MVT geometry must be a feature collection");
    };
    ensure!(fc.features.len() <= 20_000, "MVT feature budget exceeded");
    // Prevent accidental attribute/id exposure even if another caller uses
    // this low-level helper in the future.
    ensure!(
        fc.features.iter().all(|f| f.id.is_none()
            && f.properties.as_ref().is_none_or(|p| p.is_empty())
            && f.foreign_members.is_none()),
        "MVT requires geometry-only input"
    );
    if fc.features.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = serde_json::to_vec(geometry)?;
    ensure!(
        bytes.len() <= MAX_MVT_INPUT,
        "MVT input byte budget exceeded; zoom in"
    );
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("geometry.geojson");
    let output = temp.path().join("tiles");
    let db = temp.path().join("staging.sqlite");
    tokio::fs::write(&input, bytes).await?;
    let [x0, _, x1, y1] = tile.bounds();
    // GDAL 3.6 (Debian bookworm runtime) requires exactly four values.
    // The later optional matrix dimensions default to one tile; omit them
    // for portable identical 1x1 output, including modern GDAL.
    let scheme = format!("TILING_SCHEME=EPSG:3857,{x0},{y1},{}", x1 - x0);
    let args = vec![
        arg("-f"),
        arg("MVT"),
        output.as_os_str().to_owned(),
        input.as_os_str().to_owned(),
        arg("-nln"),
        arg("data"),
        arg("-dsco"),
        arg("FORMAT=DIRECTORY"),
        arg("-dsco"),
        arg("MINZOOM=0"),
        arg("-dsco"),
        arg("MAXZOOM=0"),
        arg("-dsco"),
        arg(scheme),
        arg("-dsco"),
        arg("EXTENT=4096"),
        arg("-dsco"),
        arg("BUFFER=1024"),
        arg("-dsco"),
        arg("COMPRESS=NO"),
        // Writer limit is deliberately much larger than the response cap,
        // preventing GDAL's automatic tile-size degradation inside the cap.
        arg("-dsco"),
        arg("MAX_SIZE=67108864"),
        arg("-dsco"),
        arg("MAX_FEATURES=200000"),
        arg("-dsco"),
        arg(format!("TEMPORARY_DB={}", db.display())),
    ];
    gdal_run("ogr2ogr", args, temp.path(), MAX_MVT_TEMP, true, false).await?;
    let tile_file = output.join("0/0/0.pbf");
    match tokio::fs::metadata(&tile_file).await {
        Ok(meta) => {
            ensure!(
                meta.is_file() && meta.len() <= MAX_MVT_OUTPUT as u64,
                "MVT output byte budget exceeded; zoom in"
            );
            let output = read_limited(&tile_file, MAX_MVT_OUTPUT)?;
            validate_geometry_only_mvt(&output)?;
            Ok(output)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => anyhow::bail!("MVT output unavailable"),
    }
}

/// Convert a configured local vector format to WGS84 GeoJSON using OGR.
/// Standard GeoJSON goes through the native bounded reader when bbox is omitted.
/// OGR's spatial filter uses WGS84 coordinates and selects intersecting features,
/// not an exact geometry clip. Multiple layers should be exported separately.
pub async fn load_vector(path: &Path, bbox: Option<[f64; 4]>) -> Result<GeoJson> {
    let path = local_file(path)?;
    if let Some(bounds) = bbox {
        validate_bbox(bounds, true)?;
    } else if extension(&path).as_deref() == Some("geojson") {
        return load_geojson(&path);
    }
    // A local dataset allowlist prevents OGR from interpreting configuration
    // files as connectors to external services. Shapefile sidecars are allowed.
    ensure!(
        matches!(
            extension(&path).as_deref(),
            Some(
                "geojson"
                    | "json"
                    | "shp"
                    | "gpkg"
                    | "kml"
                    | "gpx"
                    | "gml"
                    | "fgb"
                    | "sqlite"
                    | "tab"
                    | "mif"
                    | "dxf"
                    | "csv"
            )
        ),
        "unsupported local vector format"
    );
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("vector.geojson");
    let mut args = vec![
        arg("-f"),
        arg("GeoJSON"),
        arg("-t_srs"),
        arg("EPSG:4326"),
        arg("-lco"),
        arg("RFC7946=YES"),
        arg("-limit"),
        arg(MAX_FILE_FEATURES + 1),
    ];
    if let Some(bounds) = bbox {
        args.extend([arg("-spat_srs"), arg("EPSG:4326"), arg("-spat")]);
        args.extend(bounds.into_iter().map(arg));
    }
    args.push(output.as_os_str().to_owned());
    args.push(path.as_os_str().to_owned());
    gdal("ogr2ogr", args, temp.path(), MAX_VECTOR_BYTES).await?;
    parse_geojson(&read_limited(&output, MAX_VECTOR_BYTES)?, MAX_FILE_FEATURES)
}

fn identifier(name: &str) -> Result<&str> {
    let mut chars = name.chars();
    ensure!(
        name.len() <= 63
            && matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "invalid PostgreSQL identifier"
    );
    Ok(name)
}

fn table_parts(table: &str, geom: &str) -> Result<(String, String, String)> {
    let (schema, table) = table.split_once('.').unwrap_or(("public", table));
    Ok((
        identifier(schema)?.into(),
        identifier(table)?.into(),
        identifier(geom)?.into(),
    ))
}

/// Only validated identifiers are interpolated. The envelope and limits always
/// use bound SQL parameters. ST_Intersects confirms the indexed bbox match.
/// The WGS84 envelope is transformed once into the actual source CRS, so
/// GiST/SP-GiST indexes on the original geometry column remain usable.
/// WGS84 and Web Mercator are axis-aligned in this longitude/latitude box;
/// other projections keep the prior densification of curved boundaries.
fn spatial_query(schema: &str, table: &str, geom: &str) -> String {
    spatial_query_filtered(schema, table, geom, None)
}
fn spatial_query_filtered(
    schema: &str,
    table: &str,
    geom: &str,
    predicate: Option<&str>,
) -> String {
    spatial_query_filtered_with_simplification(schema, table, geom, predicate, None)
}
fn spatial_query_filtered_with_simplification(
    schema: &str,
    table: &str,
    geom: &str,
    predicate: Option<&str>,
    simplify_parameter: Option<usize>,
) -> String {
    // All identifiers and predicates originate from the trusted catalog;
    // the tolerance itself is a bound numeric SQL value. Only the returned
    // geometry is simplified; original indexed geometry remains in WHERE.
    spatial_query_projected(schema,table,geom,predicate,simplify_parameter,None,None,None)
}
fn spatial_query_projected(schema:&str,table:&str,geom:&str,predicate:Option<&str>,simplify_parameter:Option<usize>,members:Option<&str>,properties:Option<&[String]>,min_bbox_parameter:Option<(usize,bool)>)->String{
    spatial_query_transport(schema,table,geom,predicate,simplify_parameter,members,properties,min_bbox_parameter,false)
}
fn spatial_query_transport(schema:&str,table:&str,geom:&str,predicate:Option<&str>,simplify_parameter:Option<usize>,members:Option<&str>,properties:Option<&[String]>,min_bbox_parameter:Option<(usize,bool)>,binary:bool)->String{
    spatial_query_transport_mode(schema,table,geom,predicate,simplify_parameter,members,properties,min_bbox_parameter,binary,false,None)
}
fn projected_properties(geom:&str,properties:Option<&[String]>)->String{
    let properties=properties.map(|cols|{
        let columns=cols.iter().filter(|c|c.as_str()!=geom).map(|c|format!(r#"t."{}""#,c.replace('"',"\"\""))).collect::<Vec<_>>();
        if columns.is_empty(){"'{}'::jsonb".to_owned()}else{format!("(SELECT to_jsonb(props.*) FROM (SELECT {}) AS props)",columns.join(", "))}
    }).unwrap_or_else(||"to_jsonb(t)-$6::text".to_owned());
    // Keep $6 typed/bound even for a projected attribute row. Only the exact
    // configured name is excluded; aliases never enter untrusted SQL.
    format!("({properties}) - $6::text")
}
fn spatial_original_detail_stream(schema:&str,table:&str,geom:&str,predicate:Option<&str>,columns:Option<&[String]>)->String{
    let filter=predicate.map(|p|format!(" AND {p}")).unwrap_or_default();
    let properties=projected_properties(geom,columns);
    // No whole-result count, LIMIT or materialization. A single portal
    // sees one consistent read-only selection. LATERAL barriers keep the
    // payload calculation per row; the SQL-side guard returns a typed size
    // receipt (not a truncated geometry) for a physically oversized row.
    format!(r#"
WITH search AS NOT MATERIALIZED (
 SELECT ST_Transform(CASE WHEN $5::integer IN (4326,3857)
 THEN ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326)
 ELSE ST_Segmentize(ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),0.25)
 END,$5::integer) AS bounds
)
SELECT measured.n,
 CASE WHEN measured.n <= $8::bigint THEN payload.wkb ELSE NULL END,
 CASE WHEN measured.n <= $8::bigint THEN payload.props ELSE NULL END
FROM "{schema}"."{table}" AS t CROSS JOIN search AS s
CROSS JOIN LATERAL (
 SELECT CASE WHEN ST_NDims(t."{geom}")=2 AND GeometryType(t."{geom}") IN
 ('POINT','LINESTRING','POLYGON','MULTIPOINT','MULTILINESTRING','MULTIPOLYGON','GEOMETRYCOLLECTION')
 THEN ST_AsBinary(ST_Transform(t."{geom}",4326),'NDR') ELSE NULL END AS wkb,
 ({properties})::text AS props OFFSET 0
) AS payload
CROSS JOIN LATERAL (SELECT COALESCE(octet_length(payload.wkb),0)::bigint+octet_length(payload.props)+64 AS n OFFSET 0) AS measured
WHERE t."{geom}" && ST_Envelope(s.bounds) AND ST_Intersects(t."{geom}",s.bounds) AND $7::bigint=0{filter}
"#)
}
fn spatial_query_transport_mode(schema:&str,table:&str,geom:&str,predicate:Option<&str>,simplify_parameter:Option<usize>,members:Option<&str>,properties:Option<&[String]>,min_bbox_parameter:Option<(usize,bool)>,binary:bool,count_first:bool,exact_bounds_parameter:Option<usize>)->String{
    // Inline the one-row envelope CTE so a custom PostgreSQL plan sees the
    // actual bounds and can choose spatial or selective attribute indexes.
    // Keep native_rows/counted/matched materialized: the envelope alone is
    // safe to inline, never the existing count/byte admission gates.
    let membership=members.map(|v|format!(", '_query_members', jsonb_build_array({v})")).unwrap_or_default();
    let filter = predicate.map(|p| format!(" AND {p}")).unwrap_or_default();
    // Never call to_jsonb on the entire row when the catalog supplied
    // column metadata: that converts the full geometry to JSON before removing
    // it, even though a simplified geometry is already selected separately.
    let properties=projected_properties(geom,properties);
    let min_bbox=min_bbox_parameter.map(|(p,line)|{
        let w=format!(r#"(ST_XMax(Box3D(t."{geom}")) - ST_XMin(Box3D(t."{geom}")))"#);
        let h=format!(r#"(ST_YMax(Box3D(t."{geom}")) - ST_YMin(Box3D(t."{geom}")))"#);
        let extent=if line{format!("({w}*{w}+{h}*{h})")}else{format!("({w} * {h})")};
        format!(r#" AND ({extent} >= ${p}::float8 OR ST_XMin(Box3D(t."{geom}")) < -20037500 OR ST_XMax(Box3D(t."{geom}")) > 20037500)"#)
    }).unwrap_or_default();
    // Simplification may bridge a tight envelope even when the unsimplified
    // path/ring never intersects it. Keep the original broad intersection,
    // while the tighter native bbox is a safe upper bound of all vertices.
    let intersection=if let Some(p)=exact_bounds_parameter{
        format!(r#"ST_Intersects(t."{geom}",ST_Transform(ST_MakeEnvelope(${p}::float8,${}::float8,${}::float8,${}::float8,4326),$5::integer))"#,p+1,p+2,p+3)
    }else{format!(r#"ST_Intersects(t."{geom}",s.bounds)"#)};
    // Geometry crossing the canonical Web Mercator world edge can wrap or
    // clamp during 4326 conversion; conservatively retain it. These strips
    // are indexed bbox predicates too, not a row-by-row unbounded scan. The
    // original exact broad intersection still limits every selected row.
    let indexed_bounds=if exact_bounds_parameter.is_some(){format!(r#"(t."{geom}" && ST_Envelope(s.bounds)
        OR t."{geom}" && ST_MakeEnvelope(-1e15,-1e15,-20037500,1e15,3857)
        OR t."{geom}" && ST_MakeEnvelope(20037500,-1e15,1e15,1e15,3857)
        OR t."{geom}" && ST_MakeEnvelope(-1e15,-1e15,1e15,-20037500,3857)
        OR t."{geom}" && ST_MakeEnvelope(-1e15,20037500,1e15,1e15,3857))"#)}else{format!(r#"t."{geom}" && ST_Envelope(s.bounds)"#)};
    let geometry = match simplify_parameter {
        Some(i) => format!(r#"ST_SimplifyPreserveTopology(t."{geom}",${i}::float8)"#),
        None => format!(r#"t."{geom}""#),
    };
    if binary{
        let member_values=members.map(|v|format!("ARRAY[{v}]::bool[]")).unwrap_or_else(||"ARRAY[]::bool[]".into());
        // A speculative union that is already over the row cap must not
        // encode thousands of geometries even on the binary transport.
        if members.is_some()||count_first{return format!(r#"
WITH search AS NOT MATERIALIZED (
  SELECT ST_Transform(CASE WHEN $5::integer IN (4326,3857)
    THEN ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326)
    ELSE ST_Segmentize(ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),0.25)
  END,$5::integer) AS bounds
), native_rows AS MATERIALIZED (
  SELECT t.* FROM "{schema}"."{table}" AS t CROSS JOIN search AS s
  WHERE {indexed_bounds} AND {intersection}{filter}{min_bbox}
  LIMIT $7
), counted AS MATERIALIZED (SELECT count(*) AS n FROM native_rows),
matched AS MATERIALIZED (
  SELECT CASE WHEN ST_NDims(t."{geom}")=2 AND GeometryType(t."{geom}") IN ('POINT','LINESTRING','POLYGON','MULTIPOINT','MULTILINESTRING','MULTIPOLYGON','GEOMETRYCOLLECTION')
    THEN ST_AsBinary(ST_Transform({geometry},4326),'NDR') ELSE NULL END AS wkb,
    ({properties})::text AS props, {member_values} AS membership
  FROM native_rows AS t CROSS JOIN counted WHERE counted.n < $7
), stats AS (SELECT counted.n,(SELECT COALESCE(sum(COALESCE(octet_length(wkb),0)::bigint+octet_length(props)+cardinality(membership)+64),0)::bigint FROM matched) AS total FROM counted)
SELECT stats.n,stats.total,matched.wkb,matched.props,matched.membership FROM stats LEFT JOIN matched ON stats.n < $7 AND stats.total <= $8
"#);}
        return format!(r#"
WITH search AS NOT MATERIALIZED (
  SELECT ST_Transform(
    CASE WHEN $5::integer IN (4326,3857)
      THEN ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326)
      ELSE ST_Segmentize(ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),0.25)
    END,$5::integer) AS bounds
),
matched AS MATERIALIZED (
  SELECT CASE WHEN ST_NDims(t."{geom}")=2 AND GeometryType(t."{geom}") IN
    ('POINT','LINESTRING','POLYGON','MULTIPOINT','MULTILINESTRING','MULTIPOLYGON','GEOMETRYCOLLECTION')
    THEN ST_AsBinary(ST_Transform({geometry},4326),'NDR') ELSE NULL END AS wkb,
    ({properties})::text AS props, {member_values} AS membership
  FROM "{schema}"."{table}" AS t CROSS JOIN search AS s
  WHERE {indexed_bounds}
    AND {intersection}{filter}{min_bbox}
  LIMIT $7
),
stats AS (
  SELECT count(*) AS n,
    COALESCE(sum(COALESCE(octet_length(wkb),0)::bigint+octet_length(props)+cardinality(membership)+64),0)::bigint AS total
  FROM matched
)
SELECT stats.n,stats.total,matched.wkb,matched.props,matched.membership
FROM stats LEFT JOIN matched ON stats.n < $7 AND stats.total <= $8
"#);
    }
    // Reject over-count grouped reads before reprojecting or computing
    // GeoJSON payload bytes for thousands of rows.
    // Materialized native rows use the indexed exact spatial predicate once.
    if members.is_some(){return format!(r#"
WITH search AS NOT MATERIALIZED (
  SELECT ST_Transform(CASE WHEN $5::integer IN (4326,3857)
    THEN ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326)
    ELSE ST_Segmentize(ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),0.25)
  END,$5::integer) AS bounds
), native_rows AS MATERIALIZED (
  SELECT t.* FROM "{schema}"."{table}" AS t CROSS JOIN search AS s
  WHERE {indexed_bounds} AND {intersection}{filter}{min_bbox}
  LIMIT $7
), counted AS MATERIALIZED (SELECT count(*) AS n FROM native_rows),
matched AS MATERIALIZED (
  SELECT jsonb_build_object('type','Feature','geometry',ST_AsGeoJSON(ST_Transform({geometry},4326),9,0)::jsonb,'properties',{properties}{membership}) AS feature
  FROM native_rows AS t CROSS JOIN counted WHERE counted.n < $7
), stats AS (SELECT counted.n, (SELECT COALESCE(sum(octet_length(feature::text)),0)::bigint FROM matched) AS total FROM counted)
SELECT n,total,(SELECT jsonb_build_object('type','FeatureCollection','features',COALESCE(jsonb_agg(feature),'[]'::jsonb))::text FROM matched WHERE stats.n < $7 AND stats.total <= $8) AS collection FROM stats
"#);}

    format!(
        r#"
WITH search AS NOT MATERIALIZED (
  SELECT ST_Transform(
    CASE WHEN $5::integer IN (4326,3857)
      THEN ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326)
      ELSE ST_Segmentize(ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),0.25)
    END,$5::integer) AS bounds
),
matched AS MATERIALIZED (
  SELECT jsonb_build_object(
    'type','Feature',
    'geometry',ST_AsGeoJSON(ST_Transform({geometry},4326),9,0)::jsonb,
    'properties',{properties}{membership}
  ) AS feature
  FROM "{schema}"."{table}" AS t CROSS JOIN search AS s
  WHERE {indexed_bounds}
    AND {intersection}{filter}{min_bbox}
  LIMIT $7
),
stats AS (
  SELECT count(*) AS n, COALESCE(sum(octet_length(feature::text)),0)::bigint AS total FROM matched
)
SELECT n, total,
  (SELECT jsonb_build_object('type','FeatureCollection','features',COALESCE(jsonb_agg(feature),'[]'::jsonb))::text
    FROM matched WHERE stats.n < $7 AND stats.total <= $8) AS collection
FROM stats
"#
    )
}

/// Effective attribute predicate, shared by SQL and the source-cache key.
/// `default` means unlisted/missing/non-string values are visible. Exceptions
/// are exact strings whose zoom range has the opposite visibility.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ZoomSelection {
    pub field: String,
    pub default: bool,
    pub exceptions: Vec<String>,
}
pub fn zoom_selection(zoom: Option<(&crate::geometry::FeatureZoom,u8)>) -> Option<ZoomSelection> {
    let (rules,z)=zoom?;
    let active=|r:[u8;2]| (r[0]..=r[1]).contains(&z);
    let default=active(rules.default_range);
    Some(ZoomSelection{
        field:rules.field.clone(), default,
        exceptions:rules.categories.iter().filter(|(_,r)|active(**r)!=default).map(|(k,_)|k.clone()).collect()
    })
}
/// Resolve exactly as geometry::feature_property: a literal dotted column
/// takes precedence; otherwise traverse at most three object keys. Only
/// catalog-discovered column names can be quoted here. All keys/values are
/// bound; never serialize a whole row (and its potentially huge geometry).
fn zoom_property_sql(field:&str, columns:&[String], geom:&str, first_parameter:usize)->(String,Vec<String>) {
    let column=|name:&str| columns.iter().find(|c|c.as_str()==name && name!=geom)
        .map(|c|format!(r#"to_jsonb(t."{}")"#, c.replace('"',"\"\"")));
    if let Some(expr)=column(field) {return (expr,vec![]);}
    let mut keys=field.split('.');
    let Some(mut expr)=keys.next().and_then(column) else {return ("NULL::jsonb".into(),vec![]);};
    let nested:Vec<String>=keys.map(str::to_owned).collect();
    if nested.len()>3 || nested.iter().any(|k|k.is_empty()) {return ("NULL::jsonb".into(),vec![]);}
    for i in 0..nested.len() {
        let p=first_parameter+i;
        // -> with text keys extracts objects only (never numeric array indexes).
        expr=format!("({expr} -> ${p}::text)");
    }
    (expr,nested)
}

/// Fetch a bounded WGS84 tile from a configured PostGIS table. Uses no arbitrary SQL,
/// a read-only transaction and timeout. NoTls is intended only for a trusted private
/// network (e.g. a local Docker Compose database), not public/remote connections.
pub struct PostgisTileData {
    pub geojson: GeoJson,
    pub bytes: Vec<u8>,
    pub native_srid: i32,
    pub cacheable:bool,
    pub large_budget:Option<Arc<LargeTileBudget>>,
}

pub fn parse_postgis_tile(bytes: &[u8]) -> Result<GeoJson> {
    ensure!(
        bytes.len() <= MAX_TILE_BYTES,
        "PostGIS tile exceeds byte budget; zoom in"
    );
    parse_geojson(bytes, MAX_TILE_FEATURES as usize)
}

fn binary_geometry_enabled()->bool{std::env::var("MAP_POSTGIS_BINARY_GEOMETRY").map_or(true,|v|v=="1")}

pub async fn postgis_geojson(
    dsn: &str,
    table: &str,
    geometry_column: &str,
    bbox: [f64; 4],
) -> Result<GeoJson> {
    Ok(postgis_geojson_data(dsn, table, geometry_column, bbox)
        .await?
        .geojson)
}
pub async fn postgis_geojson_data(
    dsn: &str,
    table: &str,
    geometry_column: &str,
    bbox: [f64; 4],
) -> Result<PostgisTileData> {
    postgis_geojson_zoom_data(dsn, table, geometry_column, bbox, None).await
}
pub async fn postgis_geojson_zoom_data(
    dsn:&str, table:&str, geometry_column:&str, bbox:[f64;4],
    zoom:Option<(&crate::geometry::FeatureZoom,u8)>,
)->Result<PostgisTileData>{
    postgis_geojson_impl(dsn, table, geometry_column, bbox, None, zoom, None,None,None,None,false).await
}

/// Fetch a configured catalog table through the inherited, typed filter.
/// The stricter catalog metadata is rechecked in the same read-only transaction
/// as the feature query, including when a leaf has no filter expression.
pub async fn postgis_geojson_filtered(
    dsn: &str,
    table: &TableRef,
    bbox: [f64; 4],
    filter: Option<&FilterExpr>,
) -> Result<GeoJson> {
    Ok(
        postgis_geojson_filtered_zoom_data(dsn, table, bbox, filter, None)
            .await?
            .geojson,
    )
}
/// Catalog render query with exact attribute-scale selection before tile budgets.
/// The renderer retains the same check as a second line of defense.
pub async fn postgis_geojson_filtered_zoom(
    dsn: &str,
    table: &TableRef,
    bbox: [f64; 4],
    filter: Option<&FilterExpr>,
    zoom: Option<(&crate::geometry::FeatureZoom, u8)>,
) -> Result<GeoJson> {
    Ok(
        postgis_geojson_filtered_zoom_data(dsn, table, bbox, filter, zoom)
            .await?
            .geojson,
    )
}
pub async fn postgis_geojson_filtered_zoom_data(
    dsn: &str,
    table: &TableRef,
    bbox: [f64; 4],
    filter: Option<&FilterExpr>,
    zoom: Option<(&crate::geometry::FeatureZoom, u8)>,
) -> Result<PostgisTileData> {
    postgis_geojson_filtered_zoom_simplified_data(dsn, table, bbox, filter, zoom, None).await
}

/// Optional trusted overview geometry projection; never changes the table or
/// its spatial/filter selection. The caller must provide EPSG:3857 metres.
pub async fn postgis_geojson_filtered_zoom_simplified_data(
    dsn: &str,
    table: &TableRef,
    bbox: [f64; 4],
    filter: Option<&FilterExpr>,
    zoom: Option<(&crate::geometry::FeatureZoom, u8)>,
    simplify_m: Option<f64>,
) -> Result<PostgisTileData> {
    let relation = format!("{}.{}", table.schema, table.table);
    postgis_geojson_impl(
        dsn,
        &relation,
        &table.geometry_column,
        bbox,
        Some((table, filter)),
        zoom,
        simplify_m,None,None,None,false,
    )
    .await
}
/// World-projected conservative upper bounds on an individual rendered part.
/// Both values are zero when disabled; choose by verified homogeneous typmod.
#[derive(Clone,Copy,Debug)]
pub struct OverviewExtent {pub polygon_area_m2:f64,pub line_diagonal_sq_m2:f64}
impl OverviewExtent {pub fn bits(self)->[u64;2]{[self.polygon_area_m2.to_bits(),self.line_diagonal_sq_m2.to_bits()]}}
/// Render-only coarse polygon extent pushdown; the caller must derive the
/// threshold from the effective style. Native 3857 polygon metadata gates it.
pub async fn postgis_overview_data(dsn:&str,table:&TableRef,bbox:[f64;4],filter:Option<&FilterExpr>,zoom:Option<(&crate::geometry::FeatureZoom,u8)>,simplify_m:Option<f64>,min_bbox_area_m2:Option<f64>)->Result<PostgisTileData>{
    let relation=format!("{}.{}",table.schema,table.table);
    postgis_geojson_impl(dsn,&relation,&table.geometry_column,bbox,Some((table,filter)),zoom,simplify_m,None,min_bbox_area_m2.map(|polygon_area_m2|OverviewExtent{polygon_area_m2,line_diagonal_sq_m2:0.}),None,binary_geometry_enabled()).await
}
/// Read a bounded union of exact, typed child predicates in one native indexed
/// spatial SELECT. SQL, not JSON comparisons in Rust, computes membership
/// (including SQL NULL, text collation, UUID and numeric semantics). The
/// caller must remove the private feature member before public rendering.
pub async fn postgis_group_geojson(dsn:&str,table:&TableRef,bbox:[f64;4],filters:&[Option<FilterExpr>],
    zoom:Option<(&crate::geometry::FeatureZoom,u8)>,simplify_m:Option<f64>)->Result<PostgisTileData>{
    ensure!((2..=8).contains(&filters.len()),"invalid query group batch size");
    let relation=format!("{}.{}",table.schema,table.table);
    // Shared selection and tolerance are applied by the same SQL builder as
    // an ordinary exact layer read. The caller proves identical contracts and
    // excludes an effective coarse bbox threshold.
    postgis_geojson_impl(dsn,&relation,&table.geometry_column,bbox,Some((table,None)),zoom,simplify_m,Some(filters),None,None,binary_geometry_enabled()).await
}
/// Composite-only geometry paint bounds. Narrowing is applied in the same
/// read-only transaction only after verified homogeneous polygon metadata (or
/// homogeneous line metadata for explicitly simplified overview geometry);
/// point, mixed, untyped or other projections retain the full shared halo.
pub async fn postgis_composite_data(dsn:&str,table:&TableRef,bbox:[f64;4],tight_bbox:Option<[f64;4]>,filter:Option<&FilterExpr>,zoom:Option<(&crate::geometry::FeatureZoom,u8)>,simplify_m:Option<f64>,min_bbox_area_m2:Option<OverviewExtent>)->Result<PostgisTileData>{
    let relation=format!("{}.{}",table.schema,table.table);
    postgis_geojson_impl(dsn,&relation,&table.geometry_column,bbox,Some((table,filter)),zoom,simplify_m,None,min_bbox_area_m2,tight_bbox,binary_geometry_enabled()).await
}
/// Expanded transport is exclusive to an ordinary catalog-bound render selected by the caller.
pub async fn postgis_composite_render_data(dsn:&str,table:&TableRef,bbox:[f64;4],tight_bbox:Option<[f64;4]>,filter:Option<&FilterExpr>,zoom:Option<(&crate::geometry::FeatureZoom,u8)>,simplify_m:Option<f64>,min_bbox_area_m2:Option<OverviewExtent>)->Result<PostgisTileData>{
    let relation=format!("{}.{}",table.schema,table.table);
    let large=std::env::var("MAP_POSTGIS_LARGE_RENDER").map_or(true,|v|v=="1");
    postgis_geojson_impl_mode(dsn,&relation,&table.geometry_column,bbox,Some((table,filter)),zoom,simplify_m,None,min_bbox_area_m2,tight_bbox,binary_geometry_enabled(),large).await
}
/// Original 3D optical detail, restricted to an already authorized catalog
/// leaf. Preserve the full requested halo, filter and native coordinates;
/// only the existing hard resource admission can reject the complete result.
pub async fn postgis_oblique_detail_data(dsn:&str,table:&TableRef,bbox:[f64;4],filter:Option<&FilterExpr>)->Result<PostgisTileData>{
    postgis_oblique_detail_stream(dsn,table,bbox,filter,None,None).await
}
/// Complete original-source stream with an optional proven conservative
/// renderer contribution predicate. Ordinary source reads never use it.
pub async fn postgis_oblique_detail_stream<'a>(dsn:&str,table:&TableRef,bbox:[f64;4],filter:Option<&FilterExpr>,retain:Option<&'a DetailPredicate<'a>>,cancelled:Option<&'a DetailCancelled<'a>>)->Result<PostgisTileData>{
    let relation=format!("{}.{}",table.schema,table.table);
    postgis_geojson_impl_mode_snapshot(dsn,&relation,&table.geometry_column,bbox,Some((table,filter)),None,None,None,None,None,true,false,false,Some(DetailSelection{retain,cancelled})).await
}
pub async fn postgis_composite_configured_data(dsn:&str,table:&str,geom:&str,bbox:[f64;4],tight_bbox:Option<[f64;4]>,zoom:Option<(&crate::geometry::FeatureZoom,u8)>)->Result<PostgisTileData>{
    postgis_geojson_impl(dsn,table,geom,bbox,None,zoom,None,None,None,tight_bbox,false).await
}
pub async fn postgis_composite_group_data(dsn:&str,table:&TableRef,bbox:[f64;4],tight_bbox:Option<[f64;4]>,filters:&[Option<FilterExpr>],zoom:Option<(&crate::geometry::FeatureZoom,u8)>,simplify_m:Option<f64>)->Result<PostgisTileData>{
    ensure!((2..=8).contains(&filters.len()),"invalid query group batch size");let relation=format!("{}.{}",table.schema,table.table);
    postgis_geojson_impl(dsn,&relation,&table.geometry_column,bbox,Some((table,None)),zoom,simplify_m,Some(filters),None,tight_bbox,binary_geometry_enabled()).await

}
async fn postgis_geojson_impl(
    dsn: &str,
    table: &str,
    geometry_column: &str,
    bbox: [f64; 4],
    catalog_filter: Option<(&TableRef, Option<&FilterExpr>)>,
    zoom: Option<(&crate::geometry::FeatureZoom, u8)>,
    simplify_m: Option<f64>,
    group_filters:Option<&[Option<FilterExpr>]>,
    min_bbox_area_m2:Option<OverviewExtent>,
    tight_bbox:Option<[f64;4]>,
    binary_transport:bool,
) -> Result<PostgisTileData> {
    postgis_geojson_impl_mode(dsn,table,geometry_column,bbox,catalog_filter,zoom,simplify_m,group_filters,min_bbox_area_m2,tight_bbox,binary_transport,false).await
}
async fn postgis_geojson_impl_mode(
    dsn: &str,
    table: &str,
    geometry_column: &str,
    bbox: [f64; 4],
    catalog_filter: Option<(&TableRef, Option<&FilterExpr>)>,
    zoom: Option<(&crate::geometry::FeatureZoom, u8)>,
    simplify_m: Option<f64>,
    group_filters:Option<&[Option<FilterExpr>]>,
    min_bbox_area_m2:Option<OverviewExtent>,
    tight_bbox:Option<[f64;4]>,
    binary_transport:bool,
    large_transport:bool,
) -> Result<PostgisTileData> {
    postgis_geojson_impl_mode_snapshot(dsn,table,geometry_column,bbox,catalog_filter,zoom,simplify_m,group_filters,min_bbox_area_m2,tight_bbox,binary_transport,large_transport,false,None).await
}

#[derive(Debug)]
pub(crate) struct SnapshotSourceError(pub &'static str);
impl std::fmt::Display for SnapshotSourceError {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str(self.0)}
}
impl std::error::Error for SnapshotSourceError{}

/// Strict, bounded direct PostGIS snapshot for the embedded SDK. Unlike the
/// server's live source pipeline, this is a one-time AOI fetch. It uses its own
/// unpooled connection admission and rejects non-2D/unsupported native data
/// or transcode/coverage uncertainty instead of falling back to rounded JSON.
pub(crate) async fn postgis_snapshot_data(dsn:&str,table:&TableRef,bbox:[f64;4],filter:Option<&FilterExpr>)->Result<PostgisTileData>{
    validate_bbox(bbox,true)?;
    ensure!(bbox[2]-bbox[0]<=20.&&bbox[3]-bbox[1]<=20.,"embedded snapshot AOI exceeds 20 degrees on an axis");
    ensure!(!table.schema.starts_with("pg_")&&!matches!(table.schema.as_str(),"pg_catalog"|"information_schema"),"system schemas cannot be exposed");
    let relation=format!("{}.{}",table.schema,table.table);
    postgis_geojson_impl_mode_snapshot(dsn,&relation,&table.geometry_column,bbox,Some((table,filter)),None,None,None,None,None,true,false,true,None).await
}
async fn postgis_geojson_impl_mode_snapshot(
    dsn: &str,
    table: &str,
    geometry_column: &str,
    bbox: [f64; 4],
    catalog_filter: Option<(&TableRef, Option<&FilterExpr>)>,
    zoom: Option<(&crate::geometry::FeatureZoom, u8)>,
    simplify_m: Option<f64>,
    group_filters:Option<&[Option<FilterExpr>]>,
    min_bbox_area_m2:Option<OverviewExtent>,
    tight_bbox:Option<[f64;4]>,
    binary_transport:bool,
    large_transport:bool,
    sdk_snapshot:bool,
    detail_transport:Option<DetailSelection<'_>>,
) -> Result<PostgisTileData> {
    use crate::source_failure::{driver_failure,DriverPhase,SourceFailure,SourceFailureKind};
    validate_bbox(bbox, true)?;
    if let Some(b)=tight_bbox{validate_bbox(b,true)?;ensure!(b[0]>=bbox[0]&&b[1]>=bbox[1]&&b[2]<=bbox[2]&&b[3]<=bbox[3],"invalid tighter paint bounds");}
    if let Some(tolerance) = simplify_m {
        ensure!(catalog_filter.is_some() && tolerance.is_finite() && (0.1..=1000.).contains(&tolerance),
                "invalid configured PostGIS overview tolerance");
    }
    if let Some((_, Some(filter))) = catalog_filter {
        filter.validate()?;
    }
    let (schema, table, geom) = table_parts(table, geometry_column)?;
    // Bound the entire read path to the historical connect + query budgets.
    // Retry a stale reused socket only if BEGIN failed before any SELECT.
    ensure!(detail_transport.is_none()||(catalog_filter.is_some()&&group_filters.is_none()&&zoom.is_none()&&simplify_m.is_none()&&min_bbox_area_m2.is_none()&&tight_bbox.is_none()&&binary_transport&&!sdk_snapshot&&!large_transport),"invalid original 3D detail query");
    let query_budget=if detail_transport.is_some(){DETAIL_QUERY_TIMEOUT}else{crate::pg_pool::QUERY_TIMEOUT};
    let deadline=tokio::time::Instant::now()+if group_filters.is_some(){Duration::from_secs(3)}else{query_budget+crate::pg_pool::QUERY_TIMEOUT};
    for attempt in 0..2 {
    let connect_stage=crate::observability::Stage::start("postgis_connect");
    let mut lease=if sdk_snapshot{crate::pg_pool::acquire_unpooled_snapshot(dsn,deadline).await?}else{crate::pg_pool::acquire(dsn,deadline).await?};
    let reused=lease.reused();
    connect_stage.finish(if reused {"reused"} else {"ok"});
    let mut reconnect_begin=false;
    let query_deadline=deadline.min(tokio::time::Instant::now()+query_budget);
    let outcome=tokio::time::timeout_at(query_deadline,async{
        let metadata_stage=crate::observability::Stage::start("postgis_metadata");
        let builder=lease.client().build_transaction().read_only(true);
        let builder=if sdk_snapshot{builder.isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)}else{builder};
        let tx=match builder.start().await {
            Ok(tx)=>tx,
            Err(e)=>{
                reconnect_begin=reused&&crate::source_failure::classify_driver(&e,DriverPhase::Metadata)
                    ==Some(SourceFailureKind::ConnectionUnavailable);
                return Err(driver_failure(e,DriverPhase::Metadata,"PostGIS read-only transaction failed"));
            }
        };
        // A speculative union must not consume the full ordinary layer
        // deadline before falling back to exact reads. The same read-only
        // transaction and native predicates remain in force.
        // The catalog path pipelines SET LOCAL and its explicitly typed
        // metadata query. Legacy raw bindings keep the previous sequential
        // setup/search-path behavior and validation.
        if catalog_filter.is_none(){tx.batch_execute(catalog::render_metadata_setup(group_filters.is_some()))
            .await.map_err(|e| driver_failure(e,DriverPhase::Metadata,"PostGIS transaction configuration failed"))?;}
        let selection=zoom_selection(zoom);
        let (srid, compiled, columns, members, text_columns, polygon_native, line_native) = if let Some((metadata_ref,filter))=catalog_filter {
            let metadata=catalog::inspect_render_table(&tx,metadata_ref,group_filters.is_some()).await?;
            let compiled=filter.map(|f|catalog::compile_filter(f,&metadata,9)).transpose().map_err(|_|SourceFailure(SourceFailureKind::InvalidFilter))?;
            let mut first=9+compiled.as_ref().map_or(0,|c|c.parameters.len());
            let mut members=Vec::new();
            for member in group_filters.into_iter().flatten(){
                let c=member.as_ref().map(|f|catalog::compile_filter(f,&metadata,first)).transpose().map_err(|_|SourceFailure(SourceFailureKind::InvalidFilter))?;
                first+=c.as_ref().map_or(0,|v|v.parameters.len());
                members.push(c);
            }
            // Exact SQL text equality is equivalent to renderer JSON-string
            // equality for native TEXT/VARCHAR (not CHAR, domains or numbers).
            let text_columns=metadata.columns.iter().filter(|c|c.kind==catalog::ColumnKind::Text && (c.pg_type=="text"||c.pg_type.starts_with("character varying"))).map(|c|c.name.clone()).collect::<Vec<_>>();
            let polygon_native=metadata.srid==3857 && matches!(metadata.geometry_type.to_ascii_uppercase().as_str(),"POLYGON"|"MULTIPOLYGON");
            let line_native=metadata.srid==3857 && matches!(metadata.geometry_type.to_ascii_uppercase().as_str(),"LINESTRING"|"MULTILINESTRING");
            let columns=metadata.columns.into_iter().map(|c|c.name).collect::<Vec<_>>();
            (metadata.srid,compiled,columns,members,text_columns,polygon_native,line_native)
        }else{
            let row = match tx.query_opt("SELECT srid,type FROM public.geometry_columns WHERE f_table_schema=$1 AND f_table_name=$2 AND f_geometry_column=$3",
                &[&schema, &table, &geom]).await.map_err(|e|driver_failure(e,DriverPhase::Metadata,"PostGIS geometry metadata unavailable"))?{
                Some(row)=>row,None=>return Err(catalog::unavailable_geometry(&tx,&schema,&table,&geom).await),
            };
            let columns=if selection.is_some() {
                let rows=tx.query("SELECT a.attname::text FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid=a.attrelid JOIN pg_catalog.pg_namespace s ON s.oid=c.relnamespace WHERE s.nspname=$1 AND c.relname=$2 AND a.attnum>0 AND NOT a.attisdropped", &[&schema,&table]).await.map_err(|e|driver_failure(e,DriverPhase::Metadata,"PostGIS feature zoom columns unavailable"))?;
                ensure!(!rows.is_empty(),"PostGIS feature zoom columns unavailable");
                rows.iter().map(|r|r.try_get::<_,String>(0).map_err(|_|anyhow!("PostGIS invalid column metadata"))).collect::<Result<Vec<_>>>()?
            }else{Vec::new()};
            {let srid:i32=row.try_get(0).map_err(|_| anyhow!("PostGIS geometry SRID unavailable"))?;let kind:String=row.try_get(1).map_err(|_|anyhow!("PostGIS geometry type unavailable"))?;let polygon_native=srid==3857&&matches!(kind.to_ascii_uppercase().as_str(),"POLYGON"|"MULTIPOLYGON");(srid,None,columns,Vec::new(),Vec::new(),polygon_native,false)}
        };
        ensure!(srid > 0, "configured PostGIS geometry must declare a positive SRID");
        if sdk_snapshot&&!matches!(srid,4326|3857){return Err(SnapshotSourceError("embedded snapshot requires source EPSG:4326 or EPSG:3857").into());}
        ensure!(simplify_m.is_none() || srid == 3857, "PostGIS overview simplification requires EPSG:3857");
        let coarse_tight=simplify_m.is_some() && (polygon_native||line_native) && tight_bbox.is_some();
        let tightened=(polygon_native&&simplify_m.is_none()&&tight_bbox.is_some())||coarse_tight;
        let [x0,y0,x1,y1] = if tightened{tight_bbox.unwrap()}else{bbox};
        let feature_limit = if group_filters.is_some() {8001}else{MAX_TILE_FEATURES + 1};
        let size_limit = if group_filters.is_some() {6*1024*1024}else{(MAX_TILE_BYTES - 1024) as i64};
        let mut params:Vec<&(dyn ToSql+Sync)>=vec![&x0,&y0,&x1,&y1,&srid,&geom,&feature_limit,&size_limit];
        let mut predicates=Vec::new();
        if let Some(compiled)=&compiled {
            params.extend(compiled.parameters.iter().map(|v|v.as_sql()));
            predicates.push(format!("({})",compiled.predicate));
        }
        let membership:Vec<String>=members.iter().map(|c|{
            if let Some(c)=c {
                params.extend(c.parameters.iter().map(|v|v.as_sql()));
                format!("({}) IS TRUE",c.predicate)
            }else{"TRUE".into()}
        }).collect();
        if !membership.is_empty(){predicates.push(format!("({})",membership.join(" OR ")));}
        let membership_sql=membership.join(",");
        let (property,keys)=selection.as_ref().map(|s|zoom_property_sql(&s.field,&columns,&geom,params.len()+1)).unwrap_or_default();
        if let Some(selection)=&selection {
            if selection.exceptions.is_empty() {
                if !selection.default { predicates.push("FALSE".into()); }
            }else{
                params.extend(keys.iter().map(|k|k as &(dyn ToSql+Sync)));
                let at=params.len()+1;
                // The renderer only categorizes JSON strings, not numbers,
                // booleans, arrays, objects or null. C collation preserves
                // exact string equality even in nondeterministic DB locales.
                params.push(&selection.exceptions);
                if let Some(column)=text_columns.iter().find(|c|**c==selection.field && c.as_str()!=geom) {
                    let column=column.replace('"',"\"\"");
                    let matches=format!(r#"t."{column}"::text COLLATE "C" = ANY(${at}::text[])"#);
                    // A positive WHERE can use a matching btree expression;
                    // a negative default must retain NULL as visible.
                    predicates.push(if selection.default{format!("({matches}) IS NOT TRUE")}else{format!("({matches})")});
                }else{
                    predicates.push(format!(r#"(COALESCE((CASE WHEN jsonb_typeof({property})='string' THEN ({property} #>> '{{}}') END) COLLATE "C" = ANY(${at}::text[]),false) <> ${}::bool)"#,at+1));
                    params.push(&selection.default);
                }
            }
        }
        let predicate=predicates.join(" AND ");
        let simplify_parameter=simplify_m.as_ref().map(|tolerance| {
            let at=params.len()+1;
            params.push(tolerance);
            at
        });
        let min_extent=min_bbox_area_m2.as_ref().and_then(|v|if polygon_native {Some((&v.polygon_area_m2,false))}else if line_native {Some((&v.line_diagonal_sq_m2,true))}else{None});
        let min_bbox_parameter=min_extent.filter(|(v,_)|simplify_m.is_some() && v.is_finite() && **v>0.).map(|(min,line)|{
            let at=params.len()+1;params.push(min);(at,line)
        });
        let exact_bounds_parameter=coarse_tight.then(||{
            let at=params.len()+1;params.extend(bbox.iter().map(|v|v as &(dyn ToSql+Sync)));at
        });
        let properties=catalog_filter.is_some().then_some(columns.as_slice());
        let query=if coarse_tight{spatial_query_transport_mode(&schema,&table,&geom,(!predicate.is_empty()).then_some(predicate.as_str()),simplify_parameter,(!membership.is_empty()).then_some(membership_sql.as_str()),properties,min_bbox_parameter,false,false,exact_bounds_parameter)}else{spatial_query_projected(&schema,&table,&geom,(!predicate.is_empty()).then_some(predicate.as_str()),simplify_parameter,(!membership.is_empty()).then_some(membership_sql.as_str()),properties,min_bbox_parameter)};
        metadata_stage.finish("ok");
        // Parent payloads keep their full native EWKB and legacy JSON contract.
        // This fast path is strictly a render transport, never an inspector or
        // a catalog permission shortcut. Unsupported geometries/budgets retry
        // the unchanged SQL within the original read-only deadline.
        if let Some(selection)=detail_transport{
            tx.batch_execute("SET LOCAL statement_timeout = '55s';")
                .await.map_err(|e|driver_failure(e,DriverPhase::Metadata,"PostGIS detail transaction configuration failed"))?;
            let sql=spatial_original_detail_stream(&schema,&table,&geom,(!predicate.is_empty()).then_some(predicate.as_str()),properties);
            let data=read_detail_binary(&tx,&sql,&params,srid,selection).await?;
            tx.commit().await.map_err(|e|driver_failure(e,DriverPhase::Query,"PostGIS detail transaction completion failed"))?;
            return Ok(data);
        }else if binary_transport && large_transport && catalog_filter.is_some() && group_filters.is_none(){
            let binary_sql=spatial_query_transport_mode(&schema,&table,&geom,(!predicate.is_empty()).then_some(predicate.as_str()),simplify_parameter,None,properties,min_bbox_parameter,true,true,exact_bounds_parameter);
            let max_features=LARGE_MAX_FEATURES+1;
            let mut large_params=params.clone();large_params[6]=&max_features;large_params[7]=&LARGE_MAX_WIRE;
            let start=std::time::Instant::now();
            let result=read_large_binary(&tx,&binary_sql,&large_params,srid,tightened).await;
            match result{
                Ok(Some(data))=>{
                    if tightened{tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),"postgis_geometry_only_bounds");}
                    tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),transport="wkb_ordinary_stream",cacheable=data.cacheable,duration_ms=start.elapsed().as_secs_f64()*1000.,"postgis_transport");
                    tx.commit().await.map_err(|e|driver_failure(e,DriverPhase::Query,"PostGIS transaction completion failed"))?;
                    return Ok(data);
                },
                Ok(None)=>tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),transport="wkb_ordinary_fallback","postgis_transport"),
                Err(error)=>{
                    if error.downcast_ref::<SourceFailure>().is_some_and(|e|e.0==SourceFailureKind::FeatureBudget){
                        let _=tokio::time::timeout(std::time::Duration::from_millis(250),tx.rollback()).await;
                    }
                    return Err(error);
                }
            }
        }else if binary_transport && catalog_filter.is_some() {
            let binary_sql=spatial_query_transport_mode(&schema,&table,&geom,(!predicate.is_empty()).then_some(predicate.as_str()),simplify_parameter,(!membership.is_empty()).then_some(membership_sql.as_str()),properties,min_bbox_parameter,true,sdk_snapshot,exact_bounds_parameter);
            let start=std::time::Instant::now();
            let query_stage=crate::observability::Stage::start("postgis_query");
            let rows=tx.query(&binary_sql,&params).await.map_err(|e|driver_failure(e,DriverPhase::Query,"PostGIS binary tile query failed or timed out"))?;
            query_stage.finish("ok");
            let query_ms=start.elapsed().as_secs_f64()*1000.;
            if let Some(first)=rows.first(){
                let n:i64=first.try_get(0).map_err(|_|anyhow!("PostGIS invalid binary tile count"))?;
                let total:i64=first.try_get(1).map_err(|_|anyhow!("PostGIS invalid binary tile size"))?;
                if n>=feature_limit || ((group_filters.is_some()||sdk_snapshot) && total>size_limit){
                    tracing::warn!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),operation=if group_filters.is_some(){"group_batch"}else{"direct_tile"},transport="wkb",budget_measure="wire",tightened_bbox=tightened,bytes_measured=group_filters.is_none()||n<feature_limit,selected_features=n,selected_bytes=total,feature_limit=feature_limit-1,byte_limit=size_limit,error_class="feature_budget","postgis_budget");
                    let _=tokio::time::timeout(std::time::Duration::from_millis(250),tx.rollback()).await;
                    return Err(anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget)).context(format!("PostGIS tile exceeds feature/byte budget; zoom in (selected features: {n}, selected binary bytes: {total}; feature limit: {})",feature_limit-1)));
                }
            }
            let decode_start=std::time::Instant::now();
            let decode_stage=crate::observability::Stage::start("postgis_decode");
            let decoded=decode_binary_rows(&rows,feature_limit,size_limit,group_filters.map_or(0,|f|f.len()),srid);
            if let Some((data,wire_bytes))=decoded {
                decode_stage.finish("ok");
                if tightened{tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),"postgis_geometry_only_bounds");}
                tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),
                    transport="wkb",query_ms,decode_ms=decode_start.elapsed().as_secs_f64()*1000.,payload_bytes=wire_bytes,decoded_bytes=data.bytes.len(),"postgis_transport");
                tx.commit().await.map_err(|e|driver_failure(e,DriverPhase::Query,"PostGIS transaction completion failed"))?;
                return Ok(data);
            }
            if sdk_snapshot{
                decode_stage.finish("rejected");
                return Err(SnapshotSourceError("embedded snapshot contains unsupported non-2D geometry or exceeds conservative native geometry budget; shrink AOI or select supported data").into());
            }
            decode_stage.finish("fallback");
            tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),transport="wkb_fallback",query_ms,"postgis_transport");
        }
        let query_start=std::time::Instant::now();
        let query_stage=crate::observability::Stage::start("postgis_query");
        let row=tx.query_one(&query,&params)
            .await.map_err(|e| driver_failure(e,DriverPhase::Query,"PostGIS tile query failed or timed out"))?;
        query_stage.finish("ok");
        if tightened{tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),"postgis_geometry_only_bounds");}
        let query_ms=query_start.elapsed().as_secs_f64()*1000.;
        let n: i64 = row.try_get(0).map_err(|_| anyhow!("PostGIS invalid tile count"))?;
        let total: i64 = row.try_get(1).map_err(|_| anyhow!("PostGIS invalid tile size"))?;
        if n>=feature_limit || total>size_limit{
            tracing::warn!(target: crate::observability::TARGET,request_id=crate::observability::request_id(),
                operation=if group_filters.is_some(){"group_batch"}else{"direct_tile"},tightened_bbox=tightened,bytes_measured=!(group_filters.is_some())||n<feature_limit,selected_features=n,selected_bytes=total,feature_limit=feature_limit-1,byte_limit=size_limit,error_class="feature_budget","postgis_budget");
            // The SELECT itself completed and returned a bounded rejection
            // row. End its read-only transaction before dropping/aborting the
            // driver, so PostgreSQL can finish protocol/statistics bookkeeping
            // deterministically. Keep the existing typed budget failure, no
            // partial data, writes, or reuse of the rejected connection.
            let _=tokio::time::timeout(std::time::Duration::from_millis(250),tx.rollback()).await;
            return Err(anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget)).context(format!("PostGIS tile exceeds feature/byte budget; zoom in (selected features: {n}, selected bytes: {total}; limits: {}, {size_limit})",feature_limit-1)));}
        let collection: String = row.try_get(2).map_err(|_| anyhow!("PostGIS invalid GeoJSON response"))?;
        if collection.len()>MAX_TILE_BYTES{
            let _=tokio::time::timeout(std::time::Duration::from_millis(250),tx.rollback()).await;
            return Err(SourceFailure(SourceFailureKind::FeatureBudget).into());
        }
        let decode_start=std::time::Instant::now();
        let decode_stage=crate::observability::Stage::start("postgis_decode");
        let result = parse_postgis_tile(collection.as_bytes())?;
        decode_stage.finish("ok");
        tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),transport="geojson",query_ms,decode_ms=decode_start.elapsed().as_secs_f64()*1000.,payload_bytes=collection.len(),decoded_bytes=collection.len(),"postgis_transport");
        tx.commit().await.map_err(|e| driver_failure(e,DriverPhase::Query,"PostGIS transaction completion failed"))?;
        Ok::<PostgisTileData, anyhow::Error>(PostgisTileData { geojson: result, bytes: collection.into_bytes(), native_srid:srid,cacheable:true,large_budget:None })
    }).await;
    match outcome {
        Ok(Ok(data))=>{
            lease.recycle(deadline).await;
            return Ok(data);
        },
        Ok(Err(_)) if reconnect_begin&&attempt==0=>{
            crate::observability::Stage::start("postgis_pool_begin_retry").finish("retry");
            drop(lease);continue;
        },
        Ok(Err(error))=>return Err(error),
        Err(_)=>return Err(SourceFailure(SourceFailureKind::QueryTimeout).into()),
    }
    }
    unreachable!("bounded PostGIS attempt loop")
}

/// Bounds count and wire size in SQL before transferring any feature rows.
/// The conservative JSON upper bound makes near-budget cases use the previous
/// exact JSON byte oracle rather than silently relaxing its admission limit.
pub(crate) fn decode_binary_rows(rows:&[tokio_postgres::Row],feature_limit:i64,size_limit:i64,members:usize,srid:i32)->Option<(PostgisTileData,usize)>{
    let first=rows.first()?;
    let n:i64=first.try_get(0).ok()?;let total:i64=first.try_get(1).ok()?;
    if n<0||n>=feature_limit||total<0||total>size_limit{return None;}
    if rows.len()!=usize::try_from(n).ok()?.max(1){return None;}
    let mut features=Vec::with_capacity(n as usize);
    let mut vertices=0usize;let mut components=0usize;let mut upper=0usize;let mut wire=0usize;
    if n>0{
        for row in rows{
            let wkb:Vec<u8>=row.try_get(2).ok()?;
            let props:String=row.try_get(3).ok()?;
            let membership:Vec<bool>=row.try_get(4).ok()?;
            if membership.len()!=members{return None;}
            // Wire budget includes actual bytea and UTF-8 attribute text;
            // SQL preflight conservatively included fixed row framing too.
            wire=wire.checked_add(wkb.len())?.checked_add(props.len())?.checked_add(membership.len())?;
            if wire>size_limit as usize{return None;}
            upper=upper.checked_add(wkb.len().checked_mul(4)?)?.checked_add(props.len())?.checked_add(256+membership.len()*6)?;
            if upper>size_limit as usize{return None;}
            let (geometry,points,parts)=crate::postgis_wkb::decode(&wkb).ok()?;
            vertices=vertices.checked_add(points)?;components=components.checked_add(parts)?;
            if vertices>4_000_000||components>100_000{return None;}
            let properties:geojson::JsonObject=serde_json::from_str(&props).ok()?;
            let foreign_members=if membership.is_empty(){None}else{
                Some(serde_json::Map::from_iter([("_query_members".to_owned(),serde_json::json!(membership))]))
            };
            features.push(geojson::Feature{bbox:None,geometry:Some(geometry),id:None,properties:Some(properties),foreign_members});
        }
    }
    let geojson=GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features,foreign_members:None});
    let bytes=serde_json::to_vec(&geojson).ok()?;
    if bytes.len()>MAX_TILE_BYTES{return None;}
    Some((PostgisTileData{geojson,bytes,native_srid:srid,cacheable:true,large_budget:None},wire))
}

/// Stream one complete ordinary WKB result in the current read-only transaction.
/// SQL returns a bounded preflight row even for rejection. No independently
/// rendered pages, retained partial results, or oversized GeoJSON cache bytes.
async fn read_large_binary(tx:&tokio_postgres::Transaction<'_>,sql:&str,params:&[&(dyn ToSql+Sync)],srid:i32,tightened:bool)->Result<Option<PostgisTileData>>{
    use crate::source_failure::{driver_failure,DriverPhase};
    let header=large_reserve(64)?;
    let start=std::time::Instant::now();
    let query_stage=crate::observability::Stage::start("postgis_query");
    let stream=tx.query_raw(sql,params.iter().copied()).await
        .map_err(|e|driver_failure(e,DriverPhase::Query,"PostGIS ordinary stream failed"))?;
    tokio::pin!(stream);
    let first=stream.as_mut().try_next().await.map_err(|e|driver_failure(e,DriverPhase::Query,"PostGIS ordinary stream failed"))?
        .ok_or_else(||anyhow!("PostGIS ordinary stream missing statistics"))?;
    let count:i64=first.try_get(0)?;let total:i64=first.try_get(1)?;
    let reject=|message:&str|anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget)).context(message.to_owned());
    if count<0||total<0{return Err(anyhow!("invalid ordinary stream statistics"));}
    if count>LARGE_MAX_FEATURES||total>LARGE_MAX_WIRE{
        query_stage.finish("ok");
        tracing::warn!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),operation="direct_tile",transport="wkb_ordinary_stream",budget_measure="wire",tightened_bbox=tightened,bytes_measured=count<=LARGE_MAX_FEATURES,selected_features=count,selected_bytes=total,feature_limit=LARGE_MAX_FEATURES,byte_limit=LARGE_MAX_WIRE,error_class="feature_budget","postgis_budget");
        return Err(reject(&format!("ordinary source exceeds compact feature/byte budget ({count} rows, {total} bytes)")));
    }
    let guard=large_budget(total as usize,count as usize,header)?;
    let mut features=Vec::with_capacity(count as usize);
    let mut upper=0usize;let mut points=0usize;let mut parts=0usize;let mut payload=0usize;
    let mut row=Some(first);let mut unsupported=false;let mut decode_time=Duration::ZERO;
    while let Some(r)=row{
        if count>0&&!unsupported{
            let decode_start=std::time::Instant::now();
            let value=(||->Option<geojson::Feature>{
                let wkb:Vec<u8>=r.try_get(2).ok()?;let props:String=r.try_get(3).ok()?;
                let members:Vec<bool>=r.try_get(4).ok()?;if !members.is_empty(){return None;}
                payload=payload.checked_add(wkb.len())?.checked_add(props.len())?;
                upper=upper.checked_add(wkb.len().checked_mul(4)?)?.checked_add(props.len())?.checked_add(256)?;
                let (geometry,n,m)=crate::postgis_wkb::decode(&wkb).ok()?;
                points=points.checked_add(n)?;parts=parts.checked_add(m)?;
                let properties=serde_json::from_str::<geojson::JsonObject>(&props).ok()?;
                Some(geojson::Feature{bbox:None,geometry:Some(geometry),id:None,properties:Some(properties),foreign_members:None})
            })();
            if let Some(feature)=value{features.push(feature);}else{unsupported=true;features.clear();}
            decode_time+=decode_start.elapsed();
            if points>4_000_000||parts>100_000||payload>LARGE_MAX_WIRE as usize{return Err(reject("ordinary source exceeds vertex/component budget"));}
        }
        row=stream.as_mut().try_next().await.map_err(|e|driver_failure(e,DriverPhase::Query,"PostGIS ordinary stream failed"))?;
    }
    query_stage.finish("ok");
    if unsupported{return Ok(None);}
    if features.len()!=count as usize{return Err(anyhow!("ordinary source incomplete"));}
    let geojson=GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features,foreign_members:None});
    let cacheable=count<=MAX_TILE_FEATURES&&upper<=MAX_TILE_BYTES-1024;
    let encode_start=std::time::Instant::now();
    let bytes=if cacheable{serde_json::to_vec(&geojson)?}else{Vec::new()};
    decode_time+=encode_start.elapsed();
    if bytes.len()>MAX_TILE_BYTES{return Ok(None);}
    tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),transport=if cacheable{"wkb"}else{"wkb_large"},payload_bytes=payload,decoded_bytes=bytes.len(),features=count,vertices=points,cacheable,query_ms=start.elapsed().saturating_sub(decode_time).as_secs_f64()*1000.,decode_ms=decode_time.as_secs_f64()*1000.,"postgis_transport");
    Ok(Some(PostgisTileData{geojson,bytes,native_srid:srid,cacheable,large_budget:if cacheable{None}else{Some(guard)}}))
}

/// Read every row in one exact portal. No feature count, aggregate wire cap
/// or independent spatial partition can silently omit or duplicate geometry.
/// Reserve retained geometry before decoding, and return no partial scene
/// on physical allocation pressure, unsupported features or cancellation.
async fn read_detail_binary(tx:&tokio_postgres::Transaction<'_>,sql:&str,params:&[&(dyn ToSql+Sync)],srid:i32,selection:DetailSelection<'_>)->Result<PostgisTileData>{
    use crate::source_failure::{driver_failure,DriverPhase};
    let (pool,capacity)=detail_pool();
    // Raw bounded protocol buffering is separate from retained scene memory.
    // Backpressure in query_portal_raw ensures we don't collect a page Vec.
    let scratch_mib=(capacity/16).max(1);
    let scratch=detail_reserve(&pool,scratch_mib)?;
    let wire_limit=i64::try_from(scratch_mib.saturating_mul(MIB)/4).map_err(|_|detail_reject("original detail row wire capacity overflow"))?;
    let no_row_limit=0i64;let mut params=params.to_vec();params[6]=&no_row_limit;params[7]=&wire_limit;
    let mut retained=detail_reserve(&pool,0)?;
    let mut charge_bytes=0usize;
    let stage=crate::observability::Stage::start("postgis_detail_pages");
    let query_error=|e|driver_failure(e,DriverPhase::Query,"PostGIS original detail page failed");
    let statement=tx.prepare(sql).await.map_err(query_error)?;
    let portal=tx.bind(&statement,&params).await.map_err(query_error)?;
    let mut features=Vec::new();
    let(mut scanned,mut page_count,mut wire,mut points,mut parts)=(0usize,0usize,0usize,0usize,0usize);
    loop{
        if selection.cancelled.is_some_and(|f|f()){anyhow::bail!("original 3D client disconnected before next source page")}
        let stream=tx.query_portal_raw(&portal,DETAIL_PAGE_ROWS).await.map_err(query_error)?;
        futures_util::pin_mut!(stream);
        let mut rows=0usize;page_count+=1;
        while let Some(row)=stream.try_next().await.map_err(query_error)?{
            rows+=1;scanned=scanned.checked_add(1).ok_or_else(||detail_reject("original 3D scanned row count overflow"))?;
            let actual:i64=row.try_get(0).context("invalid original detail row size")?;
            if actual<0||actual>wire_limit{return Err(detail_reject(format!("original 3D individual row {actual} bytes exceeds physical protocol capacity {wire_limit} bytes")));}
            let wkb:&[u8]=row.try_get::<_,Option<&[u8]>>(1)?.context("source contains unsupported original non-2D or nonstandard geometry")?;
            let props:&str=row.try_get::<_,Option<&str>>(2)?.context("missing original detail properties")?;
            let actual=actual as usize;
            ensure!(wkb.len().checked_add(props.len()).and_then(|n|n.checked_add(64))==Some(actual),"inconsistent original detail row bytes");
            wire=wire.checked_add(actual).ok_or_else(||detail_reject("original 3D total wire accounting overflow"))?;
            let row_charge=actual.checked_mul(16).and_then(|v|v.checked_add(1024)).ok_or_else(||detail_reject("original 3D row memory estimate overflow"))?;
            let next=charge_bytes.checked_add(row_charge).ok_or_else(||detail_reject("original 3D retained memory estimate overflow"))?;
            // The scratch reservation also covers small transient decoded
            // rows. A million proven noncontributing features need not
            // acquire/release a whole MiB of retained admission each time.
            let transient=row_charge.saturating_sub(scratch_mib.saturating_mul(MIB)/2).div_ceil(MIB);
            let mut row_guard=detail_reserve(&pool,transient)?;
            let (geometry,vertices,components)=crate::postgis_wkb::decode_exact(wkb).context("invalid or unsupported original detail geometry")?;
            let properties:geojson::JsonObject=serde_json::from_str(props).context("invalid original detail properties")?;
            let feature=geojson::Feature{bbox:None,geometry:Some(geometry),id:None,properties:Some(properties),foreign_members:None};
            if selection.retain.is_some_and(|keep|!keep(&feature)){continue;}
            points=points.checked_add(vertices).ok_or_else(||detail_reject("original 3D vertex count overflow"))?;
            parts=parts.checked_add(components).ok_or_else(||detail_reject("original 3D component count overflow"))?;
            let additional=next.div_ceil(MIB).saturating_sub(retained.num_permits());
            let carry=additional.min(row_guard.num_permits());
            if carry!=0{retained.merge(row_guard.split(carry).context("invalid original detail transient reservation")?);}
            retained.merge(detail_reserve(&pool,additional-carry)?);
            features.try_reserve(1).map_err(|_|detail_reject("original 3D feature allocation failed"))?;
            features.push(feature);charge_bytes=next;
        }
        if rows<DETAIL_PAGE_ROWS as usize{break;}
    }
    drop(scratch);
    let count=features.len();
    let guard=Arc::new(LargeTileBudget{_header:retained,_extra:None,original_detail:true});
    let geojson=GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features,foreign_members:None});
    stage.finish("ok");
    tracing::debug!(target:crate::observability::TARGET,request_id=crate::observability::request_id(),transport="wkb_original_detail_portal",features=count,scanned_features=scanned,noncontributing_features=scanned-count,wire_bytes=wire,vertices=points,components=parts,pages=page_count,retained_mib=guard._header.num_permits(),pool_mib=capacity,"postgis_transport");
    Ok(PostgisTileData{geojson,bytes:Vec::new(),native_srid:srid,cacheable:false,large_budget:Some(guard)})
}

fn raster_args(
    path: &Path,
    output: &Path,
    bounds: [f64; 4],
    size: u32,
    dem: bool,
    smooth: bool,
) -> Vec<OsString> {
    let mut args = vec![
        arg("-overwrite"),
        arg("-of"),
        arg("GTiff"),
        arg("-t_srs"),
        arg("EPSG:3857"),
        arg("-te"),
    ];
    args.extend(bounds.into_iter().map(arg));
    args.extend([
        arg("-ts"),
        arg(size),
        arg(size),
        arg("-r"),
        arg(if smooth { "cubicspline" } else { "bilinear" }),
        arg("-wm"),
        arg("64"),
    ]);
    if dem {
        args.extend([arg("-ot"), arg("Float32"), arg("-dstnodata"), arg("-9999")]);
    } else {
        args.push(arg("-dstalpha"));
    }
    if crate::project::shared_store_physical_tiff(path){
        // Shared inputs are physical self-contained TIFF/COG files only;
        // ignore sibling PAM, external overviews, VRT and world files.
        args.splice(0..0,[arg("--config"),arg("GDAL_DISABLE_READDIR_ON_OPEN"),arg("EMPTY_DIR"),arg("-if"),arg("GTiff")]);
    }
    args.push(path.as_os_str().to_owned());
    args.push(output.as_os_str().to_owned());
    args
}

// These are physical local datasets only. A missing file with an unsupported
// path/scheme is not a recoverable data outage. Do not infer errors from GDAL
// stderr or redact arbitrary fatal errors into this typed classification.
fn is_local_raster_path(path:&Path)->bool {
    let name=path.to_string_lossy();
    !name.contains("://") && !name.starts_with("/vsi") && matches!(extension(path).as_deref(),
        Some("tif"|"tiff"|"img"|"jp2"|"asc"|"png"|"jpg"|"jpeg"|"webp"|"gpkg"|"mbtiles"))
}
fn raster_path(path:&Path)->Result<PathBuf>{
    let resolved=path.canonicalize().map_err(|e|{
        if e.kind()==std::io::ErrorKind::NotFound && is_local_raster_path(path) {
            SourceFailure(SourceFailureKind::RasterUnavailable).into()
        }else{anyhow!("configured raster source file is unavailable")}
    })?;
    ensure!(is_local_raster_path(&resolved),"unsupported configured raster format");
    let meta=std::fs::metadata(&resolved).map_err(|e|{
        if e.kind()==std::io::ErrorKind::NotFound {SourceFailure(SourceFailureKind::RasterUnavailable).into()}
        else{anyhow!("configured raster source metadata unavailable")}
    })?;
    ensure!(meta.is_file(),"configured raster source must be a regular local file");
    if meta.len()==0 {return Err(SourceFailure(SourceFailureKind::RasterEmpty).into());}
    Ok(resolved)
}
/// A configured raster may be temporarily absent at startup. Other path,
/// file-type and permission failures remain fatal. Project uploads keep their
/// separate strict validation and asset ownership checks.
pub fn validate_configured_raster(path:&Path)->Result<()>{
    match raster_path(path){
        Ok(_)=>Ok(()),
        Err(e) if matches!(e.downcast_ref::<SourceFailure>().map(|f|f.0),Some(SourceFailureKind::RasterUnavailable|SourceFailureKind::RasterEmpty))=>Ok(()),
        Err(e)=>Err(e),
    }
}
async fn raster_gdal(program:&str,args:Vec<OsString>,tmp:&Path)->Result<()>{
    gdal_run(program,args,tmp,MAX_RASTER_TEMP_BYTES,false,true).await
}

// Inspect only the bounded, already warped local dataset; avoid arbitrary paths,
// unbounded metadata and statistics. The alpha band produced by gdalwarp is not
// selectable as a data band; -b mask copies the actual dataset alpha.
async fn validate_display_bands(warped:&Path,bands:[u8;3])->Result<()> {
    let mut child=Command::new("gdalinfo").args(["-json","-nomd","-noct","-norat","-nogcp"])
        .arg(warped).env("PROJ_NETWORK","OFF").env("GDAL_PAM_ENABLED","NO")
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()
        .context("GDAL band metadata unavailable")?;
    let mut buf=Vec::new();
    let out=child.stdout.take().context("missing GDAL band metadata")?;
    let status=timeout(GDAL_TIMEOUT,async {
        out.take(1024*1024+1).read_to_end(&mut buf).await?;
        ensure!(buf.len()<=1024*1024,"GDAL band metadata exceeds budget");
        Ok::<_,anyhow::Error>(child.wait().await?)
    }).await.map_err(|_|SourceFailure(SourceFailureKind::RasterTimeout))??;
    ensure!(status.success(),"GDAL band metadata unavailable");
    let meta:serde_json::Value=serde_json::from_slice(&buf)?;
    let defined=meta["bands"].as_array().context("GDAL band metadata unavailable")?;
    if !(defined.len()<=65&&defined.last().is_some_and(|b|b["colorInterpretation"]=="Alpha")&&bands.iter().all(|n|defined.get(*n as usize-1).is_some_and(|b|b["colorInterpretation"]!="Alpha" && b["colorInterpretation"]!="Palette"))){return Err(SourceFailure(SourceFailureKind::RasterBandsUnavailable).into());}
    Ok(())
}
async fn raster_impl(
    path: &Path,
    bounds: [f64; 4],
    size: u32,
    hillshade: Option<&crate::hillshade::HillshadeSettings>,
    display: Option<&crate::raster_display::RasterDisplaySettings>,
    fresh:bool,
    cache_enabled:bool,
) -> Result<Vec<u8>> {
    // Validate before creating temporary files or calling GDAL.
    let shade_flags = hillshade.map(|settings| settings.flags()).transpose()?;
    let dem = shade_flags.is_some();
    ensure!(display.is_none()||!dem,"raster display settings require a raster source");
    if let Some(s)=display{s.validate()?;}
    let display=display.filter(|s|!s.identity());
    validate_bbox(bounds, false)?;
    ensure!(
        (1..=MAX_RASTER_SIZE).contains(&size),
        "tile dimension must be 1..={MAX_RASTER_SIZE}"
    );
    let path = raster_path(path)?;
    let temp = tempfile::tempdir()?;
    let warped = temp.path().join("warped.tif");
    // Render a one-pixel elevation halo for continuous hillshade gradients
    // at neighboring tile boundaries, then crop the halo after shading.
    let (warp_bounds, warp_size) = if dem {
        let [a, b, c, d] = bounds;
        let dx = (c - a) / size as f64;
        let dy = (d - b) / size as f64;
        ([a - dx, b - dy, c + dx, d + dy], size + 2)
    } else {
        (bounds, size)
    };
    let cache=if cache_enabled{crate::raster_cache::cache()}else{None};
    let revision=cache.and_then(|_|crate::raster_cache::revision(&path));
    let smooth=hillshade.is_some_and(|s|s.blend==crate::hillshade::HillshadeBlend::Overlay);
    let keys=cache.zip(revision.as_ref()).map(|(c,rev)|{
        let raw=c.key(rev,&serde_json::to_vec(&("EPSG:3857",warp_bounds.map(f64::to_bits),warp_size,dem,smooth)).unwrap());
        let derived=match display {Some(s)=>serde_json::to_vec(&("PNG/raster-display-v1",size,s)).unwrap(),None=>serde_json::to_vec(&("PNG",size,hillshade)).unwrap()};
        let final_key=c.key(&raw,&derived);
        (c,raw,final_key)
    });
    let lock=keys.as_ref().map(|(c,raw,_)|c.lock(raw));
    let _guard=match &lock{Some(lock)=>Some(lock.lock().await),None=>None};
    // Recheck identity after the wait; never cache a window under a stale revision.
    ensure!(revision.is_none()||crate::raster_cache::revision(&path)==revision,"raster source changed during cached read");
    if let Some((c,raw,output))=&keys{
        if fresh{c.forget(raw);c.forget(output);}
        else if let Some(png)=c.get(output){ensure!(crate::raster_cache::revision(&path)==revision,"raster source changed during cached read");return Ok((*png).clone());}
    }
    let raw_hit=if fresh{None}else{keys.as_ref().and_then(|(c,raw,_)|c.get(raw))};
    // Fast path is opt-in and limited to cold, ordinary RGB(A) imagery.
    // Keep the existing raw TIFF and derived PNG identities: a later channel
    // or gamma edit reuses exactly the same raw source window.
    if raw_hit.is_none()&&!dem&&display.is_none()&&!crate::project::shared_store_physical_tiff(&path){
        if let Some(output)=raster_rgb_worker::render(&path,bounds,size,keys.is_some(),||if let Some(c)=cache{c.warp()},||if let Some(c)=cache{c.derive()}).await?{
            if let Some((c,raw,final_key))=&keys{
                ensure!(crate::raster_cache::revision(&path)==revision,"raster source changed during cached render");
                if !output.raw.is_empty(){c.put(raw,&output.raw);}
                c.put(final_key,&output.png);
            }
            return Ok(output.png);
        }
    }
    if let Some(bytes)=&raw_hit{tokio::fs::write(&warped,bytes.as_slice()).await?;}else{
    if let Some(c)=cache{c.warp();}
    raster_gdal(
        "gdalwarp",
        raster_args(
            &path,
            &warped,
            warp_bounds,
            warp_size,
            dem,
            hillshade.is_some_and(|s| s.blend == crate::hillshade::HillshadeBlend::Overlay),
        ),
        temp.path(),
    )
    .await?;
    }
    if let Some(c)=cache{c.derive();}
    let source = if let Some(shade_flags) = shade_flags {
        let shade = temp.path().join("shade.tif");
        let mut args = vec![
            arg("hillshade"),
            warped.as_os_str().to_owned(),
            shade.as_os_str().to_owned(),
            arg("-of"),
            arg("GTiff"),
        ];
        args.extend(shade_flags.into_iter().map(arg));
        raster_gdal("gdaldem", args, temp.path()).await?;
        shade
    } else {
        warped.clone()
    };
    let png = temp.path().join("tile.png");
    let mut translate = vec![arg("-of"), arg("PNG")];
    if dem {
        translate.extend([arg("-srcwin"), arg(1), arg(1), arg(size), arg(size)]);
    }
    if let Some(settings)=display {
        if let Some(bands)=settings.bands {
            validate_display_bands(&warped,bands).await?;
            for band in bands{translate.extend([arg("-b"),arg(band)]);}
            translate.extend([arg("-b"),arg("mask"),arg("-colorinterp"),arg("red,green,blue,alpha"),arg("-ot"),arg("Byte")]);
            for band in 1..=3 {
                // Explicit fixed physical range; clamp, don't infer statistics from each tile.
                translate.extend([arg(format!("-scale_{band}")),arg(settings.black),arg(settings.white),arg(0),arg(255),arg(format!("-exponent_{band}")),arg(1)]);
            }
        }
    }
    translate.extend([source.as_os_str().to_owned(), png.as_os_str().to_owned()]);
    raster_gdal(
        "gdal_translate",
        translate,
        temp.path(),
    )
    .await?;
    let data = read_limited(&png, MAX_TILE_BYTES)?;
    ensure!(
        data.starts_with(b"\x89PNG\r\n\x1a\n") && data.len() >= 24,
        "GDAL did not produce a valid PNG tile"
    );
    let width = u32::from_be_bytes(data[16..20].try_into()?);
    let height = u32::from_be_bytes(data[20..24].try_into()?);
    ensure!(
        (width, height) == (size, size),
        "GDAL produced an unexpected tile dimension"
    );
    let data=if let Some(settings)=display{let bytes=settings.transform_png(&data,size)?;ensure!(bytes.len()<=MAX_TILE_BYTES,"raster display tile exceeds byte budget");bytes}else{data};
    if let Some(settings) = hillshade {
        if settings.blend == crate::hillshade::HillshadeBlend::Overlay {
            let overlay = crate::hillshade::overlay_png(&data, (size, size), settings)?;
            ensure!(
                overlay.len() <= MAX_TILE_BYTES as usize,
                "overlay tile exceeds byte budget"
            );
            if let Some((c,raw,output))=&keys {
                ensure!(crate::raster_cache::revision(&path)==revision,"raster source changed during cached render");
                if raw_hit.is_none(){if let Ok(bytes)=read_limited(&warped,MAX_TILE_BYTES){c.put(raw,&bytes);}}
                c.put(output,&overlay);
            }
            return Ok(overlay);
        }
    }
    if let Some((c,raw,output))=&keys {
        ensure!(crate::raster_cache::revision(&path)==revision,"raster source changed during cached render");
        if raw_hit.is_none(){if let Ok(bytes)=read_limited(&warped,MAX_TILE_BYTES){c.put(raw,&bytes);}}
        c.put(output,&data);
    }
    Ok(data)
}
pub async fn raster_tile_fresh(path:&Path,bounds:[f64;4],size:u32,fresh:bool)->Result<Vec<u8>>{raster_impl(path,bounds,size,None,None,fresh,true).await}
pub async fn raster_tile_with_display(path:&Path,bounds:[f64;4],size:u32,settings:Option<&crate::raster_display::RasterDisplaySettings>,fresh:bool)->Result<Vec<u8>>{raster_impl(path,bounds,size,None,settings,fresh,true).await}
pub async fn hillshade_tile_fresh(path:&Path,bounds:[f64;4],size:u32,settings:&crate::hillshade::HillshadeSettings,fresh:bool)->Result<Vec<u8>>{raster_impl(path,bounds,size,Some(settings),None,fresh,true).await}

/// Project-level explicit uncached rendering: neither read, invalidate nor
/// write the process-global persistent raster source cache.
pub async fn raster_tile_uncached(path:&Path,bounds:[f64;4],size:u32,settings:Option<&crate::raster_display::RasterDisplaySettings>)->Result<Vec<u8>>{raster_impl(path,bounds,size,None,settings,false,false).await}
pub async fn hillshade_tile_uncached(path:&Path,bounds:[f64;4],size:u32,settings:&crate::hillshade::HillshadeSettings)->Result<Vec<u8>>{raster_impl(path,bounds,size,Some(settings),None,false,false).await}

/// Reproject/resample a local raster to the exact Web Mercator tile and encode PNG.
/// Source must have usable georeferencing; no synthetic image is produced on failure.
pub async fn raster_tile(path: &Path, bounds: [f64; 4], size: u32) -> Result<Vec<u8>> {
    raster_impl(path, bounds, size, None,None,false,true).await
}

/// Generate the legacy multidirectional hillshade.
pub async fn hillshade_tile(path: &Path, bounds: [f64; 4], size: u32) -> Result<Vec<u8>> {
    hillshade_tile_with_settings(path, bounds, size, &Default::default()).await
}

/// Generate an operator-configured hillshade. Horizontal coordinates are
/// Web Mercator projected metres; explicit scale is a caller-declared
/// vertical-to-horizontal unit ratio, not an inferred ground-distance correction.
pub async fn hillshade_tile_with_settings(
    path: &Path,
    bounds: [f64; 4],
    size: u32,
    settings: &crate::hillshade::HillshadeSettings,
) -> Result<Vec<u8>> {
    raster_impl(path, bounds, size, Some(settings),None,false,true).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn geometry_only_mvt_validator_rejects_private_fields() {
        // data layer, one POINT feature with MoveTo (1,2), extent4096/version2.
        let feature = vec![24, 1, 34, 3, 9, 2, 4];
        let make = |feature: &[u8], extra: &[u8]| {
            let mut layer = vec![10, 4, b'd', b'a', b't', b'a', 18, feature.len() as u8];
            layer.extend_from_slice(feature);
            layer.extend_from_slice(&[40, 0x80, 0x20, 120, 2]);
            layer.extend_from_slice(extra);
            let mut out = vec![26, layer.len() as u8];
            out.extend_from_slice(&layer);
            out
        };
        assert!(super::validate_geometry_only_mvt(&make(&feature, &[])).is_ok());
        let mut with_id = vec![8, 1];
        with_id.extend_from_slice(&feature);
        assert!(super::validate_geometry_only_mvt(&make(&with_id, &[])).is_err());
        let mut with_tags = vec![18, 2, 0, 0];
        with_tags.extend_from_slice(&feature);
        assert!(super::validate_geometry_only_mvt(&make(&with_tags, &[])).is_err());
        assert!(super::validate_geometry_only_mvt(&make(&feature, &[26, 1, b'x'])).is_err());
        let mut duplicate = make(&feature, &[]);
        duplicate.extend_from_slice(&make(&feature, &[]));
        assert!(super::validate_geometry_only_mvt(&duplicate).is_err());
    }

    use super::*;
    use std::{fs, process::Command as SyncCommand};

    #[test]
    fn geojson_reader_and_limits() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.geojson");
        fs::write(&file, br#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"A"},"geometry":{"type":"Point","coordinates":[37.6,55.7]}}]}"#).unwrap();
        let json = load_geojson(&file).unwrap();
        assert!(matches!(json, GeoJson::FeatureCollection(c) if c.features.len()==1));
        assert!(read_limited(&file, 1).is_err());
        fs::write(&file, b"broken").unwrap();
        assert!(load_geojson(&file).is_err());
        assert!(load_geojson(Path::new("https://example.com/data.geojson")).is_err());
    }

    #[test]
    fn raster_unavailability_is_typed_but_security_and_invalid_paths_are_not(){
        let d=tempfile::tempdir().unwrap();
        let missing=d.path().join("missing.tif");
        let kind=|path:&Path|raster_path(path).unwrap_err().downcast_ref::<SourceFailure>().map(|f|f.0);
        assert_eq!(kind(&missing),Some(SourceFailureKind::RasterUnavailable));
        assert!(validate_configured_raster(&missing).is_ok());
        fs::write(&missing,[]).unwrap();
        assert_eq!(kind(&missing),Some(SourceFailureKind::RasterEmpty));
        assert!(validate_configured_raster(&missing).is_ok());
        let directory=d.path().join("directory.tif");fs::create_dir(&directory).unwrap();
        for path in [&directory,&d.path().join("unknown.vrt"),Path::new("/vsicurl/https://example.invalid/a.tif")]{
            assert_eq!(kind(path),None);assert!(validate_configured_raster(path).is_err());
        }
        fs::write(&missing,b"nonempty").unwrap();
        assert_eq!(raster_path(&missing).unwrap(),missing.canonicalize().unwrap());
    }
    #[tokio::test]
    async fn cancellation_aborts_owned_connection_task(){
        let (opened,ready)=tokio::sync::oneshot::channel();
        let (closed,done)=tokio::sync::oneshot::channel::<()>();
        let guard=AbortConnection(tokio::spawn(async move{
            let _marker=closed;opened.send(()).unwrap();std::future::pending::<()>().await;
        }));
        ready.await.unwrap();drop(guard);
        assert!(timeout(Duration::from_secs(1),done).await.unwrap().is_err());
    }

    #[test]
    fn bounds_and_sql_safety() {
        assert!(validate_bbox([37., 55., 38., 56.], true).is_ok());
        assert!(validate_bbox([f64::NAN, 0., 1., 1.], true).is_err());
        assert!(validate_bbox([0., 0., 0., 1.], true).is_err());
        assert!(validate_bbox([-181., 0., 0., 1.], true).is_err());
        assert!(table_parts("public.places", "geom").is_ok());
        for v in [
            "public.places;DROP TABLE x",
            "a.b.c",
            "a\"b",
            "-x",
            "a()",
            "a.",
        ] {
            assert!(table_parts(v, "geom").is_err(), "{v}");
        }
        assert!(table_parts("places", "geom;DROP").is_err());
        let sql = spatial_query("public", "places", "geom");
        assert!(sql.contains("t.\"geom\" && ST_Envelope(s.bounds)"));
        assert!(sql.contains("ST_Intersects(t.\"geom\",s.bounds)"));
        assert!(sql.contains("ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326)"));
        assert!(sql.contains("LIMIT $7"));
        let reduced=spatial_query_filtered_with_simplification("public","places","geom",Some(r#"t."kind"=$9::text"#),Some(10));
        assert!(reduced.contains(r#"ST_AsGeoJSON(ST_Transform(ST_SimplifyPreserveTopology(t."geom",$10::float8),4326)"#));
        assert!(reduced.contains(r#"t."geom" && ST_Envelope(s.bounds)"#));
        assert!(reduced.contains(r#"ST_Intersects(t."geom",s.bounds)"#));
        assert!(reduced.contains(r#"t."kind"=$9::text"#));
        assert!(!sql.contains("ST_SimplifyPreserveTopology"));
        let projected=spatial_query_projected("public","places","geom",None,Some(9),None,Some(&["id".into(),"props".into(),"geom".into()]),Some((10,false)));
        assert!(projected.contains(r#"SELECT to_jsonb(props.*) FROM (SELECT t."id", t."props") AS props"#));
        assert!(!projected.contains("to_jsonb(t)"));
        assert!(projected.contains(r#"ST_XMax(Box3D(t."geom"))"#));
        assert!(projected.contains(">= $10::float8"));
        let tight=spatial_query_transport_mode("public","places","geom",None,Some(9),None,Some(&["id".into(),"geom".into()]),Some((10,true)),true,true,Some(11));
        assert!(tight.contains(r#"t."geom" && ST_Envelope(s.bounds)"#));
        assert!(tight.contains(r#"ST_Intersects(t."geom",ST_Transform(ST_MakeEnvelope($11::float8,$12::float8,$13::float8,$14::float8,4326),$5::integer))"#));
        assert!(!tight.contains(r#"ST_Intersects(t."geom",s.bounds)"#));
        assert!(tight.contains("ST_MakeEnvelope(20037500,-1e15,1e15,1e15,3857)"));
        assert!(tight.contains(">= $10::float8")&&tight.contains("counted.n < $7"));

    }

    fn has_cli(program: &str) -> bool {
        SyncCommand::new(program)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok()
    }

    #[tokio::test]
    async fn ogr_vector_spatial_filter_and_reprojection() {
        if !has_cli("ogr2ogr") {
            eprintln!("skipping: ogr2ogr unavailable");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("points.geojson");
        let target = dir.path().join("points.gpkg");
        fs::write(&source, br#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"A"},"geometry":{"type":"Point","coordinates":[37.6,55.7]}},{"type":"Feature","properties":{"name":"B"},"geometry":{"type":"Point","coordinates":[12.4,41.9]}}]}"#).unwrap();
        let status = SyncCommand::new("ogr2ogr")
            .args(["-f", "GPKG", "-t_srs", "EPSG:3857"])
            .arg(&target)
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());
        let result = load_vector(&target, Some([37., 55., 38., 56.]))
            .await
            .unwrap();
        let GeoJson::FeatureCollection(collection) = result else {
            panic!("expected FeatureCollection")
        };
        assert_eq!(collection.features.len(), 1);
        let point = collection.features[0].geometry.as_ref().unwrap();
        let geojson::Value::Point(coords) = &point.value else {
            panic!("expected Point")
        };
        assert!((coords[0] - 37.6).abs() < 1e-6 && (coords[1] - 55.7).abs() < 1e-6);
    }

    #[tokio::test]
    async fn gdal_raster_and_hillshade_actual_png() {
        if !has_cli("gdal_translate") || !has_cli("gdalwarp") || !has_cli("gdaldem") {
            eprintln!("skipping: GDAL CLI unavailable");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.pgm");
        let target = dir.path().join("source.tif");
        let mut pixels = b"P5\n8 8\n255\n".to_vec();
        pixels.extend((0..64).map(|i| (i * 3) as u8));
        fs::write(&source, pixels).unwrap();
        let status = SyncCommand::new("gdal_translate")
            .args([
                "-of",
                "GTiff",
                "-a_srs",
                "EPSG:3857",
                "-a_ullr",
                "0",
                "1000",
                "1000",
                "0",
            ])
            .arg(&source)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        let png = raster_tile(&target, [0., 0., 1000., 1000.], 32)
            .await
            .unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (32, 32));
        assert!(image.get_pixel(6, 6)[0] < image.get_pixel(25, 25)[0]);
        assert_eq!(image.get_pixel(16, 16)[3], 255);
        let outside = raster_tile(&target, [2000., 2000., 3000., 3000.], 32)
            .await
            .unwrap();
        let image = image::load_from_memory(&outside).unwrap().to_rgba8();
        assert!(image.pixels().all(|p| p[3] == 0));
        let hill = hillshade_tile(&target, [0., 0., 1000., 1000.], 32)
            .await
            .unwrap();
        let hill = image::load_from_memory(&hill).unwrap().to_luma8();
        assert_eq!(hill.dimensions(), (32, 32));
        assert!(hill.pixels().any(|p| p[0] > 0));
        let settings = crate::hillshade::HillshadeSettings {
            blend: crate::hillshade::HillshadeBlend::Overlay,
            ..Default::default()
        };
        let overlay = hillshade_tile_with_settings(&target, [0., 0., 1000., 1000.], 32, &settings)
            .await
            .unwrap();
        let overlay = image::load_from_memory(&overlay).unwrap().to_rgba8();
        assert_eq!(overlay.dimensions(), (32, 32));
        assert!(overlay.pixels().any(|p| p[3] > 0));
        assert!(overlay.pixels().all(|p| p[3] <= 190));
        let outside =
            hillshade_tile_with_settings(&target, [2000., 2000., 3000., 3000.], 32, &settings)
                .await
                .unwrap();
        assert!(image::load_from_memory(&outside)
            .unwrap()
            .to_rgba8()
            .pixels()
            .all(|p| p[3] == 0));

        assert!(
            raster_tile(&target, [0., 0., 1000., 1000.], MAX_RASTER_SIZE + 1)
                .await
                .is_err()
        );
    }

    #[test]
    fn exact_zoom_sql_property_uses_only_metadata_and_bound_object_keys() {
        let cols=vec!["tags".into(), "tags.admin_level".into(), "weird\"name".into(), "geom".into()];
        assert_eq!(zoom_property_sql("tags.admin_level",&cols,"geom",9),(r#"to_jsonb(t."tags.admin_level")"#.into(),vec![]));
        assert_eq!(zoom_property_sql("tags.admin_level",&cols[..1],"geom",9),(r#"(to_jsonb(t."tags") -> $9::text)"#.into(),vec!["admin_level".into()]));
        assert_eq!(zoom_property_sql("weird\"name",&cols,"geom",9),(r#"to_jsonb(t."weird""name")"#.into(),vec![]));
        for field in ["geom","unknown","tags..a","tags.a.b.c.d"] {
            assert_eq!(zoom_property_sql(field,&cols,"geom",9),("NULL::jsonb".into(),vec![]));
        }
    }

    #[tokio::test]
    async fn postgis_zoom_budget_real_fixture_if_configured() {
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else {return;};
        let table=TableRef{id:"zoom_features".into(),schema:"map_tile_test".into(),table:"zoom_features".into(),geometry_column:"geom".into()};
        let bbox=[30.,48.,60.,52.];
        let rules:crate::geometry::FeatureZoom=serde_json::from_value(serde_json::json!({"field":"tags.admin_level","default_range":[7,22],"categories":{"2":[3,22]}})).unwrap();
        let err=postgis_geojson_filtered(&dsn,&table,bbox,None).await.err().unwrap();
        assert!(err.to_string().contains("20001"),"{err}");
        fn ids(data:GeoJson)->Vec<String>{
            let GeoJson::FeatureCollection(c)=data else{panic!("collection required")};
            let mut ids=c.features.iter().map(|f|f.property("id").unwrap().as_str().unwrap().to_owned()).collect::<Vec<_>>();
            ids.sort();ids
        }
        let filtered=postgis_geojson_filtered_zoom(&dsn,&table,bbox,None,Some((&rules,4))).await.unwrap();
        assert_eq!(ids(filtered),vec!["visible-east","visible-west"]);
        let raw=postgis_geojson_zoom_data(&dsn,"map_tile_test.zoom_features","geom",bbox,Some((&rules,4))).await.unwrap();
        assert_eq!(ids(raw.geojson),vec!["visible-east","visible-west"]);
        let filter=FilterExpr::Eq{column:"id".into(),value:serde_json::json!("visible-west")};
        let selected=postgis_geojson_filtered_zoom(&dsn,&table,bbox,Some(&filter),Some((&rules,4))).await.unwrap();
        assert_eq!(ids(selected),vec!["visible-west"]);
        let mut other=rules.clone();other.field="category".into();
        assert_eq!(ids(postgis_geojson_filtered_zoom(&dsn,&table,bbox,None,Some((&other,4))).await.unwrap()),vec!["other"]);
        let literal=TableRef{table:"zoom_literal".into(),..table.clone()};
        assert_eq!(ids(postgis_geojson_filtered_zoom(&dsn,&literal,bbox,None,Some((&rules,4))).await.unwrap()),vec!["numeric"]);
        let detail_bbox=[54.,49.,56.,51.];
        let unfiltered=postgis_geojson_filtered(&dsn,&table,detail_bbox,None).await.unwrap();
        let detail=postgis_geojson_filtered_zoom(&dsn,&table,detail_bbox,None,Some((&rules,7))).await.unwrap();
        assert_eq!(ids(detail),ids(unfiltered));
        let mut deny=rules.clone();deny.default_range=[0,22];deny.categories.clear();deny.categories.insert("2".into(),[7,22]);
        let literal_ids=ids(postgis_geojson_filtered_zoom(&dsn,&literal,bbox,None,Some((&deny,4))).await.unwrap());
        assert_eq!(literal_ids,vec!["array","missing","null","other","visible-east","visible-west"]);
        eprintln!("real indexed fixture: 20,001 hidden rows over budget without predicate; nested z4 selects exactly two; literal precedence, JSON types, raw & catalog, typed filter and detail proven");
    }

    #[tokio::test]
    async fn postgis_wkb_transport_real_fixture_if_configured(){
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{eprintln!("skipping: configured PostGIS required");return;};
        let (mut client,connection)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();
        let driver=tokio::spawn(async move{let _=connection.await;});
        let tx=client.build_transaction().read_only(true).start().await.unwrap();
        tx.batch_execute("SET LOCAL statement_timeout = '10s'; SET LOCAL search_path = pg_catalog, public;").await.unwrap();
        fn sorted(j:GeoJson)->Vec<String>{
            let GeoJson::FeatureCollection(c)=j else{panic!("collection required")};
            let mut rows=c.features.iter().map(|f|serde_json::to_string(f).unwrap()).collect::<Vec<_>>();rows.sort();rows
        }
        let bbox=[-179.,-85.,179.,85.];let [x0,y0,x1,y1]=bbox;
        let feature_limit=8001i64;let size_limit=6*1024*1024i64;let geom="geom".to_owned();
        for (table_name,srid) in [("places",3857i32),("overview_polygons",3857),("wkb_mixed",4326)] {
            let table=TableRef{id:table_name.into(),schema:"map_tile_test".into(),table:table_name.into(),geometry_column:geom.clone()};
            let metadata=catalog::inspect_table(&tx,&table).await.unwrap();
            let columns=metadata.columns.into_iter().map(|c|c.name).collect::<Vec<_>>();
            let params:Vec<&(dyn ToSql+Sync)>=vec![&x0,&y0,&x1,&y1,&srid,&geom,&feature_limit,&size_limit];
            let common=Some("TRUE,FALSE");
            let legacy=spatial_query_projected("map_tile_test",table_name,&geom,None,None,common,Some(&columns),None);
            let start=std::time::Instant::now();
            let row=tx.query_one(&legacy,&params).await.unwrap();
            let legacy_ms=start.elapsed().as_secs_f64()*1000.;
            let text:String=row.get(2);let old=parse_postgis_tile(text.as_bytes()).unwrap();
            let binary=spatial_query_transport("map_tile_test",table_name,&geom,None,None,common,Some(&columns),None,true);
            let start=std::time::Instant::now();
            let rows=tx.query(&binary,&params).await.unwrap();let wkb_ms=start.elapsed().as_secs_f64()*1000.;
            let start=std::time::Instant::now();
            let (new,payload)=decode_binary_rows(&rows,feature_limit,size_limit,2,srid).expect("native binary path must succeed, no fallback");
            let decode_ms=start.elapsed().as_secs_f64()*1000.;
            let expected=sorted(old);
            assert_eq!(sorted(new.geojson),expected,"{table_name} exact features, attributes and group membership");
            // Compare actual generated SQL (not merely a representative plan)
            // against the old materialized search across the four transport
            // shapes. Query order may change with the planner; features and
            // attributes must be equal, including raw native parent metadata.
            let previous=|sql:&str| {
                assert!(sql.contains("WITH search AS NOT MATERIALIZED ("));
                sql.replace("WITH search AS NOT MATERIALIZED (","WITH search AS MATERIALIZED (")
            };
            for membership in [Some("TRUE,FALSE"),None] {
                let json_sql=spatial_query_projected("map_tile_test",table_name,&geom,None,None,membership,Some(&columns),None);
                let a=tx.query_one(&json_sql,&params).await.unwrap();
                let b=tx.query_one(&previous(&json_sql),&params).await.unwrap();
                assert_eq!(a.get::<_,i64>(0),b.get::<_,i64>(0));
                assert_eq!(sorted(parse_postgis_tile(a.get::<_,String>(2).as_bytes()).unwrap()),
                           sorted(parse_postgis_tile(b.get::<_,String>(2).as_bytes()).unwrap()));
                let binary_sql=spatial_query_transport("map_tile_test",table_name,&geom,None,None,membership,Some(&columns),None,true);
                let a=tx.query(&binary_sql,&params).await.unwrap();
                let b=tx.query(&previous(&binary_sql),&params).await.unwrap();
                let members=if membership.is_some(){2}else{0};
                let (a,_)=decode_binary_rows(&a,feature_limit,size_limit,members,srid).unwrap();
                let (b,_)=decode_binary_rows(&b,feature_limit,size_limit,members,srid).unwrap();
                assert_eq!(sorted(a.geojson),sorted(b.geojson));
            }
            eprintln!("WKB actual PostgreSQL {table_name}: legacy payload {} bytes query {:.3}ms; WKB payload {payload} bytes query {wkb_ms:.3}ms decode {decode_ms:.3}ms",text.len(),legacy_ms);
        }
        let table=TableRef{id:"z".into(),schema:"map_tile_test".into(),table:"wkb_z".into(),geometry_column:geom.clone()};
        let srid=4326i32;
        let columns=catalog::inspect_table(&tx,&table).await.unwrap().columns.into_iter().map(|c|c.name).collect::<Vec<_>>();
        let params:Vec<&(dyn ToSql+Sync)>=vec![&x0,&y0,&x1,&y1,&srid,&geom,&feature_limit,&size_limit];
        let unsupported=spatial_query_transport("map_tile_test","wkb_z",&geom,None,None,None,Some(&columns),None,true);
        let rows=tx.query(&unsupported,&params).await.unwrap();
        assert!(decode_binary_rows(&rows,feature_limit,size_limit,0,srid).is_none(),"unsupported 3D source must not silently flatten");
        tx.commit().await.unwrap();driver.abort();
        let normal=postgis_geojson_impl(&dsn,"map_tile_test.wkb_z",&geom,[-1.,-1.,2.,2.],Some((&table,None)),None,None,None,None,None,false).await.unwrap();
        let fallback=postgis_geojson_impl(&dsn,"map_tile_test.wkb_z",&geom,[-1.,-1.,2.,2.],Some((&table,None)),None,None,None,None,None,true).await.unwrap();
        assert_eq!(sorted(normal.geojson),sorted(fallback.geojson));
        eprintln!("WKB NATIVE PARITY AND UNSUPPORTED FALLBACK PASS; INLINE BBOX SQL EXACT PARITY PASS");
    }

    #[tokio::test]
    async fn postgis_coarse_extent_real_fixture_if_configured(){
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{return;};
        let tile=crate::tile::Tile::new(8,128,128).unwrap();
        let full=tile.lonlat_bounds(1200.);let tight=tile.lonlat_bounds(64.);
        let m=crate::generalization::metres_per_px(tile.z);
        let threshold=OverviewExtent{polygon_area_m2:0.95*4.*m*m,line_diagonal_sq_m2:0.95*m*m};
        let filter=FilterExpr::Lte{column:"id".into(),value:serde_json::json!(12000)};
        let mut style=crate::geometry::Style::default();style.generalize=true;
        style.generalization=Some(crate::generalization::Generalization{max_zoom:12,min_polygon_bbox_px2:4.,min_line_extent_px:1.,aggregate_buildings:false,..Default::default()});
        style.fill=[0.1,0.6,0.2,1.];style.stroke=[0.3,0.1,0.1,1.];style.width=2.;
        for table_name in ["overview_perf_polygon","overview_perf_line"]{
            let table=TableRef{id:table_name.into(),schema:"map_tile_test".into(),table:table_name.into(),geometry_column:"geom".into()};
            let relation=format!("map_tile_test.{table_name}");
            macro_rules! run{($threshold:expr,$tight:expr,$filter:expr)=>{postgis_geojson_impl_mode(&dsn,&relation,"geom",full,Some((&table,$filter)),None,Some(60.),None,$threshold,$tight,true,true)};}
            let polygon=table_name.ends_with("polygon");
            let previous_extent=polygon.then_some(OverviewExtent{polygon_area_m2:threshold.polygon_area_m2,line_diagonal_sq_m2:0.});
            let before_rows=if polygon{12001}else{15001};
            let mut before_ms=Vec::new();let mut after_ms=Vec::new();let mut oracle=None;
            for _ in 0..3{
                let start=std::time::Instant::now();let a=run!(previous_extent,None,Some(&filter)).await.unwrap();before_ms.push(start.elapsed().as_secs_f64()*1000.);
                let start=std::time::Instant::now();let b=run!(Some(threshold),Some(tight),Some(&filter)).await.unwrap();after_ms.push(start.elapsed().as_secs_f64()*1000.);
                let a_bytes=a.bytes.len();let b_bytes=b.bytes.len();
                let a=crate::geometry::Scene::new_reserved(a.geojson,a.large_budget).unwrap();let b=crate::geometry::Scene::new_reserved(b.geojson,b.large_budget).unwrap();
                assert_eq!(a.metadata().feature_count,before_rows);assert_eq!(b.metadata().feature_count,1);
                let expected=crate::cpu_raster::cpu(&a.vertices(tile,&style).unwrap());let actual=crate::cpu_raster::cpu(&b.vertices(tile,&style).unwrap());
                assert!(expected.chunks_exact(4).any(|p|p[3]>0));assert_eq!(actual,expected,"coarse CPU exact pixel oracle");
                oracle=Some(expected);eprintln!("overview {table_name}: actual selected {before_rows}→1, cacheable payload {a_bytes}→{b_bytes}");
            }
            let exhaustive=run!(None,None,Some(&filter)).await.unwrap();let exhaustive=crate::geometry::Scene::new_reserved(exhaustive.geojson,exhaustive.large_budget).unwrap();
            assert_eq!(exhaustive.metadata().feature_count,15001);assert_eq!(crate::cpu_raster::cpu(&exhaustive.vertices(tile,&style).unwrap()),*oracle.as_ref().unwrap());
            // Same source, no authoring filter: the *old* broad path exceeds
            // 100k before WKB, while the optimized path returns a full visible
            // result with the same pixels as the independent oracle.
            let rejected=run!(previous_extent,None,None).await.err().expect("broad result exceeds count budget");
            assert!(rejected.downcast_ref::<crate::source_failure::SourceFailure>().is_some_and(|e|e.0==crate::source_failure::SourceFailureKind::FeatureBudget));
            let full=run!(Some(threshold),Some(tight),None).await.unwrap();let scene=crate::geometry::Scene::new_reserved(full.geojson,full.large_budget).unwrap();
            assert_eq!(scene.metadata().feature_count,1);assert_eq!(crate::cpu_raster::cpu(&scene.vertices(tile,&style).unwrap()),oracle.unwrap());
            before_ms.sort_by(f64::total_cmp);after_ms.sort_by(f64::total_cmp);
            eprintln!("OVERVIEW EXTENT NATIVE {table_name} query+transport+decode median {:.3}→{:.3}ms, actual full >100000 baseline rejected, optimized full CPU pixels exact",before_ms[1],after_ms[1]);
            let (mut client,connection)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();let driver=tokio::spawn(async move{let _=connection.await;});
            let tx=client.build_transaction().read_only(true).start().await.unwrap();
            let srid=3857i32;let geom="geom";let limit=LARGE_MAX_FEATURES+1;let tolerance=60.;let extent=if polygon{threshold.polygon_area_m2}else{threshold.line_diagonal_sq_m2};
            let columns=vec!["id".into(),"geom".into()];let bbox=tile.lonlat_bounds(1200.);
            let mut params:Vec<&(dyn ToSql+Sync)>=tight.iter().map(|v|v as &(dyn ToSql+Sync)).collect();params.extend([&srid as &(dyn ToSql+Sync),&geom,&limit,&LARGE_MAX_WIRE,&tolerance,&extent]);params.extend(bbox.iter().map(|v|v as &(dyn ToSql+Sync)));
            let query=spatial_query_transport_mode("map_tile_test",table_name,geom,None,Some(9),None,Some(&columns),Some((10,!polygon)),true,true,Some(11));
            let plan=tx.query(&format!("EXPLAIN (ANALYZE, BUFFERS) {query}"),&params).await.unwrap().into_iter().map(|r|r.get::<_,String>(0)).collect::<Vec<_>>().join("\n");
            assert!(plan.contains("Buffers:")&&plan.contains("Execution Time:"));eprintln!("OVERVIEW EXTENT NATIVE PLAN {table_name}:\n{plan}");
            tx.commit().await.unwrap();driver.abort();

        }
    }

    #[tokio::test]
    async fn postgis_large_ordinary_real_fixture_if_configured(){
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{eprintln!("skipping: configured PostGIS required");return;};
        let dense=TableRef{id:"dense".into(),schema:"map_tile_test".into(),table:"wkb_dense".into(),geometry_column:"geom".into()};
        let filter=FilterExpr::Lte{column:"id".into(),value:serde_json::json!(25001)};
        let bbox=[37.,55.,38.,56.];
        let mut data=postgis_geojson_impl_mode(&dsn,"map_tile_test.wkb_dense","geom",bbox,Some((&dense,Some(&filter))),None,None,None,None,None,true,true).await.unwrap();
        assert!(!data.cacheable&&data.bytes.is_empty()&&data.large_budget.is_some());
        let GeoJson::FeatureCollection(c)=&mut data.geojson else{panic!("collection required")};
        let mut ids=c.features.iter().map(|f|f.property("id").unwrap().as_i64().unwrap()).collect::<Vec<_>>();ids.sort_unstable();
        assert_eq!(ids,(1..=25001).collect::<Vec<_>>(),"no lost or duplicated rows");
        // Test-only expected result: two ordinary legacy queries below the
        // old feature cap. The production path never independently paints them.
        let first=FilterExpr::Lte{column:"id".into(),value:serde_json::json!(12500)};
        let second=FilterExpr::And{children:vec![FilterExpr::Gt{column:"id".into(),value:serde_json::json!(12500)},filter.clone()]};
        let GeoJson::FeatureCollection(mut expected)=postgis_geojson_filtered(&dsn,&dense,bbox,Some(&first)).await.unwrap() else{panic!("collection")};
        let GeoJson::FeatureCollection(tail)=postgis_geojson_filtered(&dsn,&dense,bbox,Some(&second)).await.unwrap() else{panic!("collection")};
        expected.features.extend(tail.features);
        c.features.sort_by_cached_key(|f|serde_json::to_vec(f).unwrap());
        expected.features.sort_by_cached_key(|f|serde_json::to_vec(f).unwrap());
        assert_eq!(c.features,expected.features,"dense stream exact legacy feature order/properties/geometry");
        let scene=crate::geometry::Scene::new_reserved(data.geojson,data.large_budget).unwrap();
        assert_eq!(scene.metadata().feature_count,25001);assert_eq!(scene.metadata().point_parts,25001);
        let reference=crate::geometry::Scene::new(GeoJson::FeatureCollection(expected)).unwrap();
        let tile_z=15u8;let n=2f64.powi(tile_z as i32);
        let x=((37.6+180.)/360.*n).floor() as u32;
        let y=((1.-55.7f64.to_radians().tan().asinh()/std::f64::consts::PI)/2.*n).floor() as u32;
        let tile=crate::tile::Tile::new(tile_z,x,y).unwrap();
        let mut style=crate::geometry::Style::default();style.generalize=false;style.radius=1.;
        let actual=crate::cpu_raster::cpu(&scene.vertices(tile,&style).unwrap());
        let oracle=crate::cpu_raster::cpu(&reference.vertices(tile,&style).unwrap());
        assert!(actual.chunks_exact(4).any(|p|p[3]>0),"dense render must draw real pixels");
        assert_eq!(actual,oracle,"dense source full native CPU pixel parity");
        drop(scene);drop(reference);
        let polygon=TableRef{id:"large-polygon".into(),schema:"map_tile_test".into(),table:"wkb_large_polygon".into(),geometry_column:"geom".into()};
        let (client,connection)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();let driver=tokio::spawn(async move{let _=connection.await;});
        let row=client.query_one("SELECT ST_NPoints(geom),ST_AsGeoJSON(geom,9,0) FROM map_tile_test.wkb_large_polygon",&[]).await.unwrap();
        let points:i32=row.get(0);let legacy:String=row.get(1);let legacy_size=legacy.len();
        assert!(legacy_size>MAX_TILE_BYTES,"fixture must exceed former JSON byte budget");
        let data=postgis_geojson_impl_mode(&dsn,"map_tile_test.wkb_large_polygon","geom",bbox,Some((&polygon,None)),None,None,None,None,None,true,true).await.unwrap();
        assert!(!data.cacheable&&data.bytes.is_empty()&&data.large_budget.is_some());
        let GeoJson::FeatureCollection(c)=&data.geojson else{panic!("collection required")};assert_eq!(c.features.len(),1);
        let geojson::Value::Polygon(rings)=&c.features[0].geometry.as_ref().unwrap().value else{panic!("polygon required")};
        assert_eq!(rings.len(),1);assert_eq!(rings[0].len(),points as usize);assert_eq!(rings[0].first(),rings[0].last());
        let expected:geojson::Geometry=serde_json::from_str(&legacy).unwrap();
        assert_eq!(c.features[0].geometry.as_ref().unwrap(),&expected,"all vertices of oversized polygon must match source oracle");
        eprintln!("LARGE ORDINARY NATIVE PASS dense=25001, uncut polygon vertices={points}, legacy geometry bytes={legacy_size}");
        drop(data);driver.abort();
        let err=postgis_geojson_impl_mode(&dsn,"map_tile_test.wkb_dense","geom",bbox,Some((&dense,None)),None,None,None,None,None,true,true).await.err().unwrap();
        assert_eq!(err.downcast_ref::<SourceFailure>().unwrap().0,SourceFailureKind::FeatureBudget);
        assert!(err.to_string().contains("compact feature/byte budget"),"{err}");
        eprintln!("LARGE ORDINARY PATHOLOGICAL COUNT REJECTED without partial data");
    }

    #[tokio::test]
    async fn postgis_oblique_detail_pages_real_fixture_if_configured(){
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{eprintln!("skipping: configured PostGIS required");return;};
        let table=|name:&str|TableRef{id:name.into(),schema:"map_tile_test".into(),table:name.into(),geometry_column:"geom".into()};
        let filter=FilterExpr::Lte{column:"id".into(),value:serde_json::json!(25001)};
        let line=table("wkb_dense_lines");
        let bbox=[37.59,55.69,37.61,55.71];
        let mut data=postgis_oblique_detail_data(&dsn,&line,bbox,Some(&filter)).await.unwrap();
        assert!(!data.cacheable&&data.bytes.is_empty()&&data.large_budget.is_some());
        let GeoJson::FeatureCollection(c)=&mut data.geojson else{panic!("collection required")};
        c.features.sort_by_key(|f|f.property("id").unwrap().as_i64().unwrap());
        assert_eq!(c.features.len(),25001);
        let (client,connection)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();
        let driver=tokio::spawn(async move{let _=connection.await;});
        let rows=client.query("SELECT id,ST_AsBinary(ST_Transform(geom,4326),'NDR') FROM map_tile_test.wkb_dense_lines WHERE id<=25001 ORDER BY id",&[]).await.unwrap();
        for (f,row) in c.features.iter().zip(&rows){
            let id:i64=row.get(0);let wkb:Vec<u8>=row.get(1);
            assert_eq!(f.property("id").and_then(serde_json::Value::as_i64),Some(id));
            assert_eq!(f.geometry.as_ref().unwrap(),&crate::postgis_wkb::decode_exact(&wkb).unwrap().0,"original coordinate bits retained across pages");
            let geojson::Value::LineString(points)=&f.geometry.as_ref().unwrap().value else{panic!("line required")};
            assert!(points.last().unwrap()[0]>bbox[2],"crossing geometry must not be clipped");
        }
        let scene=crate::geometry::Scene::new_reserved(data.geojson,data.large_budget).unwrap();
        assert_eq!(scene.metadata().feature_count,25001);assert_eq!(scene.metadata().line_parts,25001);
        drop(scene);drop(rows);
        // Existing 100k ordinary target is not a new artificial optical
        // source target. All small admitted points must survive.
        let dense=table("wkb_dense");
        let data=postgis_oblique_detail_data(&dsn,&dense,[37.,55.,38.,56.],None).await.unwrap();
        let GeoJson::FeatureCollection(c)=&data.geojson else{panic!("collection required")};
        assert_eq!(c.features.len(),100001);
        let mut ids=c.features.iter().map(|f|f.property("id").unwrap().as_i64().unwrap()).collect::<Vec<_>>();ids.sort_unstable();
        assert_eq!(ids,(1..=100001).collect::<Vec<_>>());
        drop(data);
        // The real projected polygon fixture exercises the building-like
        // payload rather than only Points. Positive filter is exact, and
        // all 25k native polygon geometries survive source preparation.
        let polygon=table("overview_perf_polygon");
        let range=FilterExpr::And{children:vec![FilterExpr::Gt{column:"id".into(),value:serde_json::json!(0)},filter]};
        let data=postgis_oblique_detail_data(&dsn,&polygon,[3.5,-1.,3.8,-0.8],Some(&range)).await.unwrap();
        let GeoJson::FeatureCollection(c)=&data.geojson else{panic!("collection required")};
        let mut ids=c.features.iter().map(|f|f.property("id").unwrap().as_i64().unwrap()).collect::<Vec<_>>();ids.sort_unstable();
        assert_eq!(ids,(1..=25001).collect::<Vec<_>>());
        let scene=crate::geometry::Scene::new_reserved(data.geojson,data.large_budget).unwrap();
        assert_eq!(scene.metadata().feature_count,25001);assert_eq!(scene.metadata().polygon_parts,25001);
        drop(scene);
        let data=postgis_oblique_detail_data(&dsn,&dense,[-1.,-1.,1.,1.],None).await.unwrap();
        assert!(matches!(data.geojson,GeoJson::FeatureCollection(ref c) if c.features.is_empty()));
        drop(data);
        let unsupported=table("wkb_z");
        assert!(postgis_oblique_detail_data(&dsn,&unsupported,[-1.,-1.,2.,2.],None).await.is_err(),"non-2D original detail must never flatten or disappear");
        driver.abort();
        eprintln!("ORIGINAL 3D DETAIL PORTAL PASS 25001 whole crossing lines, 100001 exact points, 25001 projected polygons, empty and unsupported source verified");
    }

    #[tokio::test]
    async fn postgis_oblique_stream_retains_over_64mib_real_fixture_if_configured(){
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{eprintln!("skipping: configured PostGIS required");return;};
        let (_,capacity)=detail_pool();
        if capacity<1500{eprintln!("skipping >64MiB retained source fixture: effective RAM admits only {capacity} MiB");return;}
        let table=TableRef{id:"detail-large-wire".into(),schema:"map_tile_test".into(),table:"detail_large_wire".into(),geometry_column:"geom".into()};
        let actual=postgis_oblique_detail_data(&dsn,&table,[-1.,-1.,1.,1.],None).await.unwrap();
        let GeoJson::FeatureCollection(c)=&actual.geojson else{panic!("collection required")};
        assert_eq!(c.features.len(),50_000);
        let mut ids=c.features.iter().map(|f|{
            assert_eq!(f.property("note").unwrap().as_str().unwrap().len(),1400);
            f.property("id").unwrap().as_i64().unwrap()
        }).collect::<Vec<_>>();ids.sort_unstable();
        assert_eq!(ids,(1..=50_000).collect::<Vec<_>>());
        let retained=actual.large_budget.as_ref().unwrap()._header.num_permits();
        assert!(retained>LARGE_MAX_RESERVATION_MIB);
        eprintln!("ORIGINAL DETAIL STREAM PASS all 50,000 retained exact rows, 70 MB original attributes alone, {retained} MiB physically admitted");
    }
    #[tokio::test]
    async fn postgis_oblique_stream_million_halo_real_fixture_if_configured(){
        use crate::engine::{geometry::{Scene,Style,oblique_building_may_contribute},oblique_terrain::TerrainGrid,oblique_raster as r,oblique_scene::{Role,SceneStyle,SceneStats}};
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{eprintln!("skipping: configured PostGIS required");return;};
        let table=TableRef{id:"detail-halo-million".into(),schema:"map_tile_test".into(),table:"detail_halo_million".into(),geometry_column:"geom".into()};
        let bbox=[-0.5,-0.5,0.5,0.5];
        let tile=crate::tile::Tile::new(17,1<<16,1<<16).unwrap();
        let rect=r::TileRect::new(17,1<<16,1<<16,1).unwrap();
        let camera=r::Camera::new(0,0).unwrap();
        let mut terrain=TerrainGrid::from_meters([-50_000.,-50_000.],1000.,101,101,vec![Some(0.);10201],0.).unwrap();
        terrain.set_visibility(rect,camera,0.);
        let keep=|f:&geojson::Feature|oblique_building_may_contribute(f,&terrain);
        let style=Style{fill:[0.6,0.2,0.1,1.],scene3d:Some(SceneStyle{role:Role::Building,source_detail:true,..Default::default()}),..Default::default()};
        let filter=FilterExpr::Or{children:vec![FilterExpr::Lte{column:"id".into(),value:serde_json::json!(1000)},FilterExpr::Gte{column:"id".into(),value:serde_json::json!(1000001)}]};
        let oracle=postgis_oblique_detail_data(&dsn,&table,bbox,Some(&filter)).await.unwrap();
        let reference=Scene::new_reserved(oracle.geojson,oracle.large_budget).unwrap();
        assert_eq!(reference.metadata().feature_count,1003);
        let actual=postgis_oblique_detail_stream(&dsn,&table,bbox,None,Some(&keep),None).await.unwrap();
        let GeoJson::FeatureCollection(c)=&actual.geojson else{panic!("collection required")};
        let mut ids=c.features.iter().map(|f|f.property("id").unwrap().as_i64().unwrap()).collect::<Vec<_>>();ids.sort_unstable();
        // Preserve the offscreen part as a possible compound helper.
        assert_eq!(ids,vec![1000001,1000002,1000003]);
        let actual=Scene::new_reserved(actual.geojson,actual.large_budget).unwrap();
        let render=|scene:&Scene|{
            let mut mesh=r::Mesh::default();terrain.append(&mut mesh,[130;3]).unwrap();
            let mut stats=SceneStats::default();
            scene.append_oblique_mesh_with_terrain(tile,100_000./r::metres_per_pixel(17),&style,true,10.,1,&mut mesh,&mut stats,Some(&terrain)).unwrap();
            (r::render(&mesh,rect,camera,[1;3]).unwrap(),stats)
        };
        let (before,before_stats)=render(&reference);let (after,after_stats)=render(&actual);
        assert!(after_stats.buildings>=2);
        assert_eq!(after_stats.buildings,before_stats.buildings);
        assert_eq!(after.triangles,before.triangles);
        assert_eq!(after.rgba,before.rgba,"early proven source culling must preserve the native pixels");
        // Actual physical EOF: the original portal is cancelled before a
        // new page, with no partially decoded scene returned.
        let cancelled=||true;
        assert!(postgis_oblique_detail_stream(&dsn,&table,bbox,None,Some(&keep),Some(&cancelled)).await.is_err());
        eprintln!("ORIGINAL DETAIL STREAM PASS 1,000,003 rows, three retained original features, exact native PNG parity, compound helper preserved");
    }

    #[tokio::test]
    async fn postgis_bbox_plan_real_fixture_if_configured() {
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else {
            eprintln!("skipping: configured PostGIS fixture required");
            return;
        };
        let (mut client,connection)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();
        let task=tokio::spawn(async move{let _=connection.await;});
        let tx=client.build_transaction().read_only(true).start().await.unwrap();
        tx.batch_execute("SET LOCAL statement_timeout = '10s'; SET LOCAL search_path = pg_catalog, public;").await.unwrap();
        // Densification is unnecessary only for these axis-aligned systems.
        // PROJ transformations into a different CRS still see the original
        // sampled outline. Use actual PostGIS to prove geometric equivalence.
        let row=tx.query_one(r#"
            WITH inputs(srid) AS (VALUES (4326),(3857),(32637)), boxes AS (
              SELECT srid,ST_MakeEnvelope(32,48,46,57,4326) AS box FROM inputs
            ), pairs AS (
              SELECT srid,ST_Transform(ST_Segmentize(box,0.25),srid) AS legacy,
              ST_Transform(CASE WHEN srid IN (4326,3857) THEN box
                   ELSE ST_Segmentize(box,0.25) END,srid) AS optimized FROM boxes
            )
            SELECT bool_and(ST_Equals(legacy,optimized)),
                bool_and(CASE WHEN srid IN (4326,3857) THEN ST_NPoints(optimized)=5
                     AND ST_NPoints(legacy)>5 ELSE ST_NPoints(optimized)=ST_NPoints(legacy) END)
            FROM pairs
        "#,&[]).await.unwrap();
        assert!(row.get::<_,bool>(0) && row.get::<_,bool>(1));
        let query=spatial_query("map_tile_test","zoom_features","geom");
        let legacy=query.replace(
            r#"ST_Transform(
    CASE WHEN $5::integer IN (4326,3857)
      THEN ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326)
      ELSE ST_Segmentize(ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),0.25)
    END,$5::integer)"#,
            "ST_Transform(ST_Segmentize(ST_MakeEnvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),0.25),$5::integer)"
        );
        assert_ne!(query,legacy);
        let point=crate::tile::project(&[55.,50.]).unwrap();
        let origin=crate::tile::ORIGIN;
        let size_limit=(MAX_TILE_BYTES-1024) as i64;
        let limit=MAX_TILE_FEATURES+1;
        let srid=3857i32;
        let geom="geom";
        for z in [9u8,12,16] {
            let count=f64::from(1u32<<z);
            let x=((point[0]+origin)/(2.*origin)*count).floor() as u32;
            let y=((origin-point[1])/(2.*origin)*count).floor() as u32;
            let tile=crate::tile::Tile::new(z,x,y).unwrap();
            // The broad shared symbol halo is deliberately retained. This
            // remains selective because 20,001 fixture rows are far away.
            let [w,s,e,n]=tile.lonlat_bounds(crate::shared_overlay::SHARED_QUERY_PADDING);
            let params: [&(dyn ToSql+Sync);8]=[&w,&s,&e,&n,&srid,&geom,&limit,&size_limit];
            let optimized=tx.query_one(&query,&params).await.unwrap();
            let previous=tx.query_one(&legacy,&params).await.unwrap();
            assert_eq!(optimized.get::<_,i64>(0),1);
            assert_eq!(optimized.get::<_,i64>(0),previous.get::<_,i64>(0));
            assert_eq!(optimized.get::<_,i64>(1),previous.get::<_,i64>(1));
            assert_eq!(optimized.get::<_,String>(2),previous.get::<_,String>(2));
            let explain=format!("EXPLAIN (ANALYZE, BUFFERS) {query}");
            let plan=tx.query(&explain,&params).await.unwrap().into_iter()
                .map(|r|r.get::<_,String>(0)).collect::<Vec<_>>().join("\n");
            let lowered=plan.to_ascii_lowercase();
            assert!(lowered.contains("index scan") && lowered.contains("zoom_features_geom_idx")
                && lowered.contains("index cond") && lowered.contains("buffers:"),"{plan}");
            assert!(!lowered.contains("seq scan on zoom_features"),"{plan}");
            eprintln!("actual full tile SQL z{z}, exact old/new GeoJSON, existing GiST:\n{plan}");
        }
        tx.commit().await.unwrap();
        drop(client);
        task.abort();
    }

    #[tokio::test]
    async fn postgis_integration_if_configured() {
        // Test a real disposable database only if its fixture is explicitly configured.
        // Expected: map_tile_test.places(geom geometry(Point,3857)) contains A at 37.6/55.7
        // and B at 12.4/41.9; the test does not write or create anything.
        let Ok(dsn) = std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else {
            eprintln!("skipping live PostGIS fixture: MAP_TILE_TEST_POSTGIS_DSN not configured");
            return;
        };
        let result = postgis_geojson(&dsn, "map_tile_test.places", "geom", [37., 55., 38., 56.])
            .await
            .unwrap();
        assert!(matches!(result, GeoJson::FeatureCollection(c) if c.features.len()==1));
        let table = TableRef {
            id: "places".into(),
            schema: "map_tile_test".into(),
            table: "places".into(),
            geometry_column: "geom".into(),
        };
        let filter = FilterExpr::Eq {
            column: "id".into(),
            value: serde_json::json!("A"),
        };
        let matched = postgis_geojson_filtered(&dsn, &table, [37., 55., 38., 56.], Some(&filter))
            .await
            .unwrap();
        assert!(matches!(matched, GeoJson::FeatureCollection(c) if c.features.len()==1));
        let injection = FilterExpr::Eq {
            column: "id".into(),
            value: serde_json::json!("' OR TRUE; DROP TABLE places; --"),
        };
        let rejected =
            postgis_geojson_filtered(&dsn, &table, [37., 55., 38., 56.], Some(&injection))
                .await
                .unwrap();
        assert!(matches!(rejected, GeoJson::FeatureCollection(c) if c.features.is_empty()));

        // Actual read-only database query: the indexed spatial predicate and
        // typed ID filter select the same polygon, only its overview geometry
        // loses insignificant vertices. Detail fetch after it is unchanged.
        let polygon = TableRef {
            id: "overview".into(),
            schema: "map_tile_test".into(),
            table: "overview_polygons".into(),
            geometry_column: "geom".into(),
        };
        let polygon_filter=FilterExpr::Eq {column:"id".into(),value:serde_json::json!("P")};
        let bbox=[37.,55.,38.,56.];
        let detail=postgis_geojson_filtered(&dsn,&polygon,bbox,Some(&polygon_filter)).await.unwrap();
        let overview=postgis_geojson_filtered_zoom_simplified_data(&dsn,&polygon,bbox,Some(&polygon_filter),None,Some(60.)).await.unwrap().geojson;
        fn vertices(data:&GeoJson)->usize {
            let GeoJson::FeatureCollection(c)=data else {panic!("expected collection")};
            assert_eq!(c.features.len(),1);
            assert_eq!(c.features[0].property("id"),Some(&serde_json::json!("P")));
            let geojson::Value::Polygon(rings)=&c.features[0].geometry.as_ref().unwrap().value else {panic!("expected polygon")};
            rings.iter().map(Vec::len).sum()
        }
        assert!(vertices(&overview)<vertices(&detail));
        let again=postgis_geojson_filtered(&dsn,&polygon,bbox,Some(&polygon_filter)).await.unwrap();
        assert_eq!(detail.to_string(),again.to_string());
        assert!(postgis_geojson_filtered_zoom_simplified_data(&dsn,&polygon,bbox,None,None,Some(f64::NAN)).await.is_err());
        // Fixture has one small polygon in the same source tile. A native
        // threshold must only omit it, not alter the retained geometry or
        // properties (including an actual column named like the SQL alias).
        let all=postgis_geojson_filtered_zoom_simplified_data(&dsn,&polygon,bbox,None,None,Some(60.)).await.unwrap().geojson;
        let retained=postgis_overview_data(&dsn,&polygon,bbox,None,None,Some(60.),Some(1_000_000.)).await.unwrap().geojson;
        let GeoJson::FeatureCollection(all)=all else{panic!("collection required")};
        let GeoJson::FeatureCollection(retained)=retained else{panic!("collection required")};
        assert_eq!(all.features.len(),2);
        assert_eq!(retained.features.len(),1);
        assert_eq!(retained.features[0],*all.features.iter().find(|f|f.property("id")==Some(&serde_json::json!("P"))).unwrap());
        assert_eq!(retained.features[0].property("props"),Some(&serde_json::json!("attribute")));
        let wgs84=TableRef{table:"overview_wgs84".into(),..polygon};
        let err=postgis_geojson_filtered_zoom_simplified_data(&dsn,&wgs84,bbox,None,None,Some(60.)).await.err().unwrap();
        assert!(err.to_string().contains("EPSG:3857"));
    }
}
