//! Bounded operational telemetry. Never record request URIs, headers, bodies,
//! driver error text, SQL, file paths or data values. Detailed stages are
//! DEBUG by default. Numeric XYZ tile coordinates are recorded only for validated tile routes.
//! Request IDs are assigned by this process, not clients.
use std::{
    fmt,
    future::Future,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use axum::{
    extract::{MatchedPath, Request},
    http::{HeaderValue, Method, StatusCode},
    middleware::Next,
    response::Response,
};
use serde_json::{json, Map, Value};
use tracing::{field::{Field, Visit}, Event, Subscriber};
use tracing_subscriber::{
    fmt::{format::{FormatEvent, FormatFields, Writer}, FmtContext},
    registry::LookupSpan,
    EnvFilter,
};

pub const TARGET: &str = "map_observability";
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static STARTED: AtomicU64 = AtomicU64::new(0);
static COMPLETED: AtomicU64 = AtomicU64::new(0);
static CANCELLED: AtomicU64 = AtomicU64::new(0);
static CLIENT_ERRORS: AtomicU64 = AtomicU64::new(0);
static SERVER_ERRORS: AtomicU64 = AtomicU64::new(0);
static PARTIAL: AtomicU64 = AtomicU64::new(0);
static TOTAL_MS: AtomicU64 = AtomicU64::new(0);
static ACTIVE: AtomicU64 = AtomicU64::new(0);
tokio::task_local! { static REQUEST_ID: u64; }

/// Process-local opaque correlation, salted independently on startup. Never
/// log a Debug representation of cache keys (source identities may derive
/// from credentials), nor a stable unsalted digest of those identities.
pub fn opaque_cache_key<T:std::hash::Hash + ?Sized>(key:&T)->u64 {
    use std::{hash::BuildHasher,collections::hash_map::RandomState};
    static STATE:std::sync::OnceLock<RandomState>=std::sync::OnceLock::new();
    STATE.get_or_init(RandomState::new).hash_one(key)
}
pub fn request_id() -> u64 { REQUEST_ID.try_with(|v| *v).unwrap_or(0) }
/// Tokio spawned futures do not inherit task-local values. Call this inside
/// the parent before spawning; no task-local value is retained after completion.
pub fn inherited<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let id = request_id();
    REQUEST_ID.scope(id, future)
}
pub fn milliseconds(d: Duration) -> f64 { d.as_secs_f64() * 1000.0 }
/// Only validated config identifiers, never request-selected raw strings.
pub fn safe_id(s: &str) -> &str {
    if !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'_'|b'-'|b'.')) { s } else { "<redacted>" }
}
pub fn source_error(e: &anyhow::Error) -> &'static str {
    use crate::source_failure::{SourceFailure, SourceFailureKind::*};
    match e.downcast_ref::<SourceFailure>().map(|v|v.0) {
        Some(ConnectionUnavailable) => "connection_unavailable",
        Some(QueryTimeout) => "query_timeout",
        Some(MissingRelation) => "missing_relation",
        Some(InvalidFilter) => "invalid_filter",
        Some(FeatureBudget) => "feature_budget",
        Some(TegolaSourceInvalid) => "tegola_source_invalid",
        Some(TegolaCoverage) => "tegola_coverage",
        Some(TegolaStyle) => "tegola_style",
        Some(TegolaPermissionDenied) => "tegola_permission_denied",
        Some(RasterUnavailable) => "raster_unavailable",
        Some(RasterEmpty) => "raster_empty",
        Some(RasterTimeout) => "raster_timeout",
        Some(RasterBandsUnavailable) => "raster_bands_unavailable",
        // An unknown error MUST NOT be converted to a source failure.
        _ => "internal_error",
    }
}
/// Fixed operation buckets; the MatchedPath is a route template, not the
/// concrete request path. Reject arbitrary route/message text.
fn operation(path: Option<&str>, method: &Method) -> &'static str {
    let p = path.unwrap_or("");
    let p = p.strip_prefix("/api/projects/").and_then(|r| r.split_once('/')).map(|(_,p)|p).unwrap_or(p.trim_start_matches('/'));
    let first = p.split('/').next().unwrap_or("");
    match first {
        "tiles" => "tile",
        "tiles3d" => "tile_3d",
        "viewport3d" => "viewport_3d",
        "composite" if method == &Method::POST => "composite_preview",
        "composite" => "composite",
        "metatiles" => "metatile",
        "mvt" => "mvt",
        "wms" => "wms",
        "wmts" => "wmts",
        "ogc" => "ogc",
        "exports" => "export",
        "ai" => "ai",
        "catalog" | "layers" | "diagnostics" | "tilejson" | "legend" => "catalog",
        "terrain" => "terrain",
        "search" => "place_search",
        "healthz" => "health",
        "api" => "project",
        _ => "other",
    }
}
// Recognize only the fixed tile URL grammar; never log raw paths, project IDs,
// query values or malformed coordinates. Explicit engine names are enums.
fn tile_request_fields(path:&str,query:Option<&str>)->Option<(u8,u32,u32,&'static str)>{
    let mut parts=path.trim_start_matches('/').split('/');
    let mut route=parts.next()?;
    if route=="api"{if parts.next()? != "projects" {return None};parts.next()?;route=parts.next()?;}
    if !matches!(route,"tiles3d"|"tiles"|"composite"){return None};
    let z=parts.next()?.parse::<u8>().ok()?;
    let x=parts.next()?.parse::<u32>().ok()?;
    let y=parts.next()?.strip_suffix(".png")?.parse::<u32>().ok()?;
    if parts.next().is_some()||z>22||x>=1u32<<z||y>=1u32<<z{return None};
    let engine=match query.unwrap_or("").split('&').find_map(|s|s.strip_prefix("renderer=")){
        Some("cycles")=>"cycles",Some("eevee")=>"eevee",Some("raster")=>"raster",Some("raytrace")=>"raytrace",
        Some("cpu")=>"cpu",Some("gpu")=>"gpu",Some("cuda")=>"cuda",Some("auto")|None=>"auto",Some(_)=>"invalid",
    };
    Some((z,x,y,engine))
}
fn status_class(status: StatusCode, partial: bool) -> &'static str {
    if partial { return "partial"; }
    match status.as_u16() {
        400 | 422 => "invalid_request",
        401 | 403 => "access_denied",
        404 => "not_found",
        409 => "conflict",
        413 => "body_limit",
        429 | 503 => "unavailable",
        504 => "timeout",
        500..=599 => "internal_error",
        400..=499 => "client_error",
        _ => "ok",
    }
}
struct RequestLifetime {
    id: u64,
    operation: &'static str,
    start: Instant,
    completed: bool,
}
impl Drop for RequestLifetime {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Relaxed);
        if !self.completed {
            CANCELLED.fetch_add(1, Relaxed);
            tracing::debug!(target: TARGET, request_id=self.id, operation=self.operation,
                duration_ms=milliseconds(self.start.elapsed()), outcome="cancelled", "request_cancelled");
        }
    }
}
pub async fn request(req: Request, next: Next) -> Response {
    let id = NEXT_ID.fetch_add(1, Relaxed);
    let operation = operation(req.extensions().get::<MatchedPath>().map(MatchedPath::as_str), req.method());
    let method=match req.method().as_str(){"GET"=>"GET","POST"=>"POST","PUT"=>"PUT","PATCH"=>"PATCH","DELETE"=>"DELETE","HEAD"=>"HEAD","OPTIONS"=>"OPTIONS",_=>"OTHER"};
    let mut lifetime = RequestLifetime { id, operation, start: Instant::now(), completed: false };
    STARTED.fetch_add(1, Relaxed);
    ACTIVE.fetch_add(1, Relaxed);
    if let Some((z,x,y,engine))=tile_request_fields(req.uri().path(),req.uri().query()){
        tracing::debug!(target:TARGET,request_id=id,operation,tile_z=z,tile_x=x,tile_y=y,renderer_requested=engine,"tile_request");
    }
    let mut res = REQUEST_ID.scope(id, next.run(req)).await;
    let status = res.status();
    let partial = res.headers().get("x-map-partial").and_then(|v|v.to_str().ok())==Some("true");
    let cache = match res.headers().get("x-map-cache").or_else(||res.headers().get("x-map-3d-cache")).and_then(|h|h.to_str().ok()) {
        Some("HIT"|"hit") => "hit",
        Some("MISS"|"rendered") => "miss",
        _ => "not_reported",
    };
    let elapsed = lifetime.start.elapsed();
    let outcome = status_class(status, partial);
    COMPLETED.fetch_add(1, Relaxed);
    TOTAL_MS.fetch_add(elapsed.as_millis().min(u128::from(u64::MAX)) as u64, Relaxed);
    if status.is_client_error() { CLIENT_ERRORS.fetch_add(1, Relaxed); }
    if status.is_server_error() { SERVER_ERRORS.fetch_add(1, Relaxed); }
    if partial { PARTIAL.fetch_add(1, Relaxed); }
    lifetime.completed = true;
    if status.is_client_error() || status.is_server_error() || partial {
        tracing::warn!(target: TARGET, request_id=id, operation, method, status=status.as_u16(),
            duration_ms=milliseconds(elapsed), outcome, cache, "request_complete");
    } else {
        tracing::info!(target: TARGET, request_id=id, operation, method, status=status.as_u16(),
            duration_ms=milliseconds(elapsed), outcome, cache, "request_complete");
    }
    res.headers_mut().insert("x-map-request-id",HeaderValue::from_str(&id.to_string()).expect("numeric request identifier"));
    res
}
pub fn snapshot() -> Value {
    json!({"requests_started":STARTED.load(Relaxed),"requests_completed":COMPLETED.load(Relaxed),
        "requests_active":ACTIVE.load(Relaxed),"requests_cancelled":CANCELLED.load(Relaxed),
        "client_errors":CLIENT_ERRORS.load(Relaxed),"server_errors":SERVER_ERRORS.load(Relaxed),
        "partial_responses":PARTIAL.load(Relaxed),"response_ready_total_ms":TOTAL_MS.load(Relaxed)})
}
/// Stage durations are emitted only at DEBUG. Labels are fixed operation names
/// and bounded config IDs. On early return/drop, distinguish incomplete work.
pub struct Stage {
    start: Option<Instant>,
    name: &'static str,
    id: u64,
}
impl Stage {
    pub fn start(name: &'static str) -> Self {
        Self {start:tracing::enabled!(target: TARGET, tracing::Level::DEBUG).then(Instant::now),name,id:request_id()}
    }
    pub fn finish(mut self, outcome: &'static str) {
        if let Some(start)=self.start.take(){
            tracing::debug!(target: TARGET, request_id=self.id, stage=self.name, duration_ms=milliseconds(start.elapsed()), outcome, "stage");
        }
    }
}
impl Drop for Stage {
    fn drop(&mut self){
        if let Some(start)=self.start.take(){
            tracing::debug!(target: TARGET, request_id=self.id, stage=self.name, duration_ms=milliseconds(start.elapsed()), outcome="incomplete", "stage");
        }
    }
}
pub fn layer_stage(name: &'static str, layer: &str, index: usize, elapsed: Duration, outcome: &'static str) {
    tracing::debug!(target: TARGET, request_id=request_id(), stage=name, layer=safe_id(layer), layer_index=index, duration_ms=milliseconds(elapsed), outcome,"layer_stage");
}
pub fn blocking_stage(id: u64, name: &'static str, layer: &str, index: usize, backend: &str, elapsed: Duration) {
    // Backend is an internal enum resolved by App, never the request input.
    let backend=match backend{"cpu"=>"cpu","gpu"=>"wgpu","cuda"=>"cuda",_=>"unknown"};
    tracing::debug!(target: TARGET, request_id=id, stage=name, layer=safe_id(layer), layer_index=index, backend,
        duration_ms=milliseconds(elapsed), outcome="ok","layer_stage");
}
pub fn source_failed(layer: &str, index: usize, kind: &'static str) {
    tracing::warn!(target: TARGET, request_id=request_id(), layer=safe_id(layer), layer_index=index, error_class=kind,"source_failed");
}

/// JSON formatter uses the already-installed serde_json dependency. Newline
/// escaping is automatic; primitive numeric/bool values stay typed.
struct JsonFields(Map<String, Value>);
impl Visit for JsonFields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) { self.0.insert(field.name().into(),json!(format!("{value:?}"))); }
    fn record_str(&mut self, field: &Field, value: &str) { self.0.insert(field.name().into(),json!(value)); }
    fn record_u64(&mut self, field: &Field, value: u64) { self.0.insert(field.name().into(),json!(value)); }
    fn record_i64(&mut self, field: &Field, value: i64) { self.0.insert(field.name().into(),json!(value)); }
    fn record_f64(&mut self, field: &Field, value: f64) { self.0.insert(field.name().into(),json!(value)); }
    fn record_bool(&mut self, field: &Field, value: bool) { self.0.insert(field.name().into(),json!(value)); }
}
struct JsonEvent;
impl<S,N> FormatEvent<S,N> for JsonEvent
where S: Subscriber + for<'a> LookupSpan<'a>, N: for<'a> FormatFields<'a> + 'static {
    fn format_event(&self, _ctx: &FmtContext<'_,S,N>, mut w: Writer<'_>, event: &Event<'_>) -> fmt::Result {
        let mut fields=JsonFields(Map::new());
        event.record(&mut fields);
        let time_ms=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        writeln!(w,"{}",json!({"timestamp_unix_ms":time_ms,"level":event.metadata().level().as_str(),
            "target":event.metadata().target(),"fields":fields.0}))
    }
}
pub fn init() -> anyhow::Result<()> {
    let level=std::env::var("MAP_LOG_LEVEL").unwrap_or_else(|_|"debug".into());
    anyhow::ensure!(matches!(level.as_str(),"off"|"error"|"warn"|"info"|"debug"|"trace"),
        "MAP_LOG_LEVEL must be off, error, warn, info, debug or trace");
    // Restrict detailed third-party logging by default, since driver/AI
    // dependency trace output is not part of this redaction contract.
    let filter=match std::env::var("RUST_LOG"){
        Ok(value) if !value.trim().is_empty()=>EnvFilter::try_new(value).map_err(|_|anyhow::anyhow!("invalid RUST_LOG filter"))?,
        _=>EnvFilter::try_new(format!("warn,map_tile_render_gpu={level},map_observability={level}"))?,
    };
    // Geocoder query parameters are private. Disable dependency wire tracing
    // (including overrides in RUST_LOG) whenever address search is configured.
    let filter=if ["MAP_NOMINATIM_ENDPOINT","MAP_PHOTON_ENDPOINT"].iter().any(|key|std::env::var(key).is_ok_and(|s|!s.trim().is_empty()))||["MAP_NOMINATIM_PUBLIC","MAP_PHOTON_PUBLIC"].iter().any(|key|std::env::var(key).is_ok_and(|v|v=="1")) {
        // A more specific operator RUST_LOG target could override a broad
        // dependency filter; use the bounded application log level instead.
        EnvFilter::try_new(format!("off,map_tile_render_gpu={level},map_observability={level}"))?
    } else {filter};
    match std::env::var("MAP_LOG_FORMAT").unwrap_or_else(|_|"json".into()).as_str(){
        "text"=>tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).with_ansi(false).try_init().map_err(|_|anyhow::anyhow!("initialize logging"))?,
        "json"=>tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).event_format(JsonEvent).try_init().map_err(|_|anyhow::anyhow!("initialize logging"))?,
        _=>anyhow::bail!("MAP_LOG_FORMAT must be text or json"),
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn fixed_route_and_safe_ids(){
        assert_eq!(operation(Some("/api/projects/{key}/composite/{z}/{x}/{y}"),&Method::POST),"composite_preview");
        assert_eq!(operation(Some("/wms"),&Method::GET),"wms");
        assert_eq!(operation(Some("/secret/path"),&Method::GET),"other");
        assert_eq!(safe_id("roads-1"),"roads-1");
        assert_eq!(safe_id("password=secret"),"<redacted>");
        assert_eq!(status_class(StatusCode::GATEWAY_TIMEOUT,false),"timeout");
        assert_eq!(status_class(StatusCode::OK,true),"partial");
    }
    #[test] fn numeric_xyz_log_fields_never_expose_query_values_or_project_paths(){
        assert_eq!(tile_request_fields("/api/projects/secret-name/tiles3d/13/5136/3002.png",Some("renderer=cycles&private=SECRET")),Some((13,5136,3002,"cycles")));
        assert_eq!(tile_request_fields("/tiles3d/13/5136/3002.png",Some("renderer=SECRET")),Some((13,5136,3002,"invalid")));
        assert!(tile_request_fields("/tiles3d/13/5136/SECRET.png",None).is_none());
        assert!(tile_request_fields("/tiles3d/23/1/1.png",None).is_none());
        assert!(tile_request_fields("/tiles3d/1/3/1.png",None).is_none());
        assert!(tile_request_fields("/api/projects/SECRET/other/13/5136/3002.png",None).is_none());
    }
    #[test] fn typed_raster_error_classes_do_not_log_paths(){
        use crate::source_failure::{SourceFailure,SourceFailureKind::*};
        for (kind,code) in [(RasterUnavailable,"raster_unavailable"),(RasterEmpty,"raster_empty"),(RasterTimeout,"raster_timeout")] {
            let error=anyhow::Error::new(SourceFailure(kind)).context("private-path-should-not-be-emitted");
            assert_eq!(source_error(&error),code);
        }
        assert_eq!(source_error(&anyhow::anyhow!("unknown private path")),"internal_error");
    }
    #[tokio::test] async fn inherited_task_context_is_bounded(){
        assert_eq!(request_id(),0);
        REQUEST_ID.scope(42,async{
            assert_eq!(tokio::spawn(inherited(async{request_id()})).await.unwrap(),42);
        }).await;
        assert_eq!(request_id(),0);
    }
}
