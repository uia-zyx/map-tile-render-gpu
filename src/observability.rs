//! Bounded operational telemetry. Never record request URIs, headers, bodies,
//! driver error text, SQL, file paths or data values. Detailed stages are
//! opt-in DEBUG. Request IDs are assigned by this process, not clients.
use std::{
    fmt,
    future::Future,
    sync::{Arc,Mutex,atomic::{AtomicU64, Ordering::Relaxed}},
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
tokio::task_local! { static REQUEST_ID: u64; static METRICS: Option<Arc<RequestTelemetry>>; static SOURCE_CONTEXT: (String,usize); }

#[derive(Default)]
struct Identity {
    tile:Option<map_tile_render_gpu::tile::Tile>,
    multiple_tiles:bool,
    mixed_zoom:bool,
    backend:Option<&'static str>,
    cache_reason:Option<&'static str>,
    error:Option<&'static str>,
}
/// Fixed-size request totals only; no unbounded event list. Work durations
/// may overlap across parallel layers/WMS workers and are NOT critical path.
#[derive(Default)]
pub(crate) struct RequestTelemetry {
    operation:&'static str,
    identity:Mutex<Identity>,
    render_units:AtomicU64,layers_requested:AtomicU64,layers_eligible:AtomicU64,layers_rendered:AtomicU64,layers_omitted:AtomicU64,draft_overrides:AtomicU64,
    queue:AtomicU64,pool_wait:AtomicU64,cache_wait:AtomicU64,connect:AtomicU64,metadata:AtomicU64,
    query:AtomicU64,decode:AtomicU64,source:AtomicU64,scene:AtomicU64,geometry:AtomicU64,raster:AtomicU64,overlay:AtomicU64,encode:AtomicU64,
    ordered_wait:AtomicU64,isolated:AtomicU64,blend:AtomicU64,blocking_wait:AtomicU64,
    png_hit:AtomicU64,png_miss:AtomicU64,png_bypass:AtomicU64,layer_png_hit:AtomicU64,layer_png_miss:AtomicU64,layer_png_bypass:AtomicU64,raw_hit:AtomicU64,raw_miss:AtomicU64,parent_hit:AtomicU64,batch_member:AtomicU64,scene_hit:AtomicU64,scene_miss:AtomicU64,
    queries_started:AtomicU64,queries_incomplete:AtomicU64,query_results:AtomicU64,query_rows:AtomicU64,query_bytes:AtomicU64,query_bytes_unmeasured:AtomicU64,query_budget:AtomicU64,direct_queries:AtomicU64,parent_queries:AtomicU64,group_queries:AtomicU64,
    geometry_vertices:AtomicU64,source_failures:AtomicU64,output_bytes:AtomicU64,
}
fn duration_us(d:Duration)->u64{d.as_micros().min(u128::from(u64::MAX)) as u64}
fn add_duration(value:&AtomicU64,d:Duration){value.fetch_add(duration_us(d),Relaxed);}
fn total_ms(value:&AtomicU64)->f64{value.load(Relaxed) as f64/1000.}
fn counter(value:&AtomicU64)->u64{value.load(Relaxed)}
fn metric(f:impl FnOnce(&RequestTelemetry)) {let _=METRICS.try_with(|m|{if let Some(m)=m{f(m);}});}
pub(crate) fn context()->Option<Arc<RequestTelemetry>>{METRICS.try_with(Clone::clone).ok().flatten()}
fn backend_name(raw:&str)->&'static str{match raw{"cpu"=>"cpu","gpu"|"wgpu"=>"wgpu","cuda"=>"cuda",_=>"unknown"}}
fn safe_error(raw:&'static str)->&'static str{
    match raw{"connection_unavailable"|"query_timeout"|"missing_relation"|"invalid_filter"|"feature_budget"|"raster_unavailable"|"raster_empty"|"raster_timeout"|"raster_bands_unavailable"|"internal_error"|"renderer_busy"|"render_timeout"|"render_queue_timeout"|"render_queue_full"=>raw,_=>"internal_error"}
}
fn telemetry_operation(op:&str)->bool{matches!(op,"tile"|"composite"|"composite_preview"|"metatile"|"mvt"|"wms"|"wmts"|"ogc"|"export"|"terrain")}
impl RequestTelemetry {
    fn stage_time(&self,name:&'static str,d:Duration,outcome:&'static str){
        let target=match name{
            "composite_queue"|"tile_queue"|"wms_admission"|"render_permit"|"render_http_queue"=>&self.queue,
            "postgis_pool_wait"=>&self.pool_wait,"postgis_cache_wait"=>&self.cache_wait,
            "postgis_connect"=>&self.connect,"postgis_metadata"=>&self.metadata,
            "postgis_query"=>{if outcome!="ok"{self.queries_incomplete.fetch_add(1,Relaxed);}&self.query},
            "postgis_decode"=>&self.decode,"postgis_source"|"raster_source"|"hillshade_source"|"expanded_raster_source"|"vector_mbtiles_source"=>&self.source,
            "scene_decode"=>&self.scene,"geometry"=>&self.geometry,"rasterize"=>&self.raster,
            "labels_symbols"=>&self.overlay,"png_encode"|"composite_png"|"wms_resample_png"|"large_wms_warp_png"=>&self.encode,
            "blocking_wait"=>&self.blocking_wait,_=>return,
        };add_duration(target,d);
    }
    fn error(&self,kind:&'static str){
        let mut identity=self.identity.lock().unwrap_or_else(|e|e.into_inner());
        if identity.error.is_none(){identity.error=Some(safe_error(kind));}
    }
}
/// Call only after native XYZ validation. A multi-tile WMS/export summary
/// intentionally does not choose an arbitrary tile's x/y. DEBUG records each
/// render unit, with no geographic bbox or URL.
pub fn tile_context(tile:map_tile_render_gpu::tile::Tile){
    metric(|m|{let mut i=m.identity.lock().unwrap_or_else(|e|e.into_inner());if let Some(first)=i.tile{if (first.z,first.x,first.y)!=(tile.z,tile.x,tile.y){i.multiple_tiles=true;if first.z!=tile.z{i.mixed_zoom=true;}}else{i.tile=Some(tile);}}else{i.tile=Some(tile);}});
}
pub fn render_unit(tile:map_tile_render_gpu::tile::Tile,backend:&str,requested:usize,draft:usize){
    let backend=backend_name(backend);
    metric(|m|{
        m.render_units.fetch_add(1,Relaxed);
        m.layers_requested.fetch_add(requested as u64,Relaxed);
        m.draft_overrides.fetch_add(draft as u64,Relaxed);
        let mut i=m.identity.lock().unwrap_or_else(|e|e.into_inner());
        if let Some(first)=i.tile{if (first.z,first.x,first.y)!=(tile.z,tile.x,tile.y){i.multiple_tiles=true;if first.z!=tile.z{i.mixed_zoom=true;}}else{i.tile=Some(tile);}}else{i.tile=Some(tile);}
        if let Some(previous)=i.backend{if previous!=backend{i.backend=Some("mixed");}}else{i.backend=Some(backend);}
    });
    let [minx,miny,maxx,maxy]=tile.bounds();
    tracing::debug!(target:TARGET,request_id=request_id(),tile_z=tile.z,tile_x=tile.x,tile_y=tile.y,tile_span=tile.span(),backend,layers=requested,draft_overrides=draft,
        bbox_min_x_m=minx,bbox_min_y_m=miny,bbox_max_x_m=maxx,bbox_max_y_m=maxy,"render_unit");
}
pub fn source_query_bounds(layer:&str,index:usize,tile:map_tile_render_gpu::tile::Tile,bbox:[f64;4]){
    tracing::debug!(target:TARGET,request_id=request_id(),layer=safe_id(layer),layer_index=index,
        tile_z=tile.z,tile_x=tile.x,tile_y=tile.y,requested_west=bbox[0],requested_south=bbox[1],requested_east=bbox[2],requested_north=bbox[3],"source_query_bounds");
}
pub fn layer_is_primary()->bool{METRICS.try_with(|m|m.as_deref().is_none_or(|m|!matches!(m.operation,"composite"|"composite_preview"|"metatile"))).unwrap_or(true)}
pub fn eligible_layers(count:usize){metric(|m|{m.layers_eligible.fetch_add(count as u64,Relaxed);});}
pub fn rendered_layer(){metric(|m|{m.layers_rendered.fetch_add(1,Relaxed);});}
pub fn output_size(bytes:usize){metric(|m|{m.output_bytes.store(bytes as u64,Relaxed);});}
pub fn omitted_layer(layer:&str,index:usize,kind:&'static str){
    metric(|m|{m.layers_omitted.fetch_add(1,Relaxed);m.error(kind);});
    tracing::debug!(target:TARGET,request_id=request_id(),layer=safe_id(layer),layer_index=index,error_class=safe_error(kind),"layer_omitted");
}
pub fn record_error(kind:&'static str){metric(|m|m.error(kind));}
pub fn cache_event(level:&'static str,outcome:&'static str,reason:&'static str){
    // Strict fixed vocabularies; never log arbitrary caller or source text.
    let level=match level{"png"|"layer_png"|"scene"|"raw"|"parent"=>level,_=>"other"};
    let outcome=match outcome{"hit"|"miss"|"bypass"|"rejected"|"pending"=>outcome,_=>"other"};
    let reason=match reason{"draft_override"|"parent_source_cache"|"raster_source_cache"|"fresh"|"disk_write_only"|"ram"|"disk"|"local_scene"|"prepared_scene"|"dynamic_decode"|"group_batch"|"budget"|"timeout"|"unsupported"|"not_configured"=>reason,_=>"other"};
    metric(|m|{
        let target=match(level,outcome){("png","hit")=>Some(&m.png_hit),("png","miss")=>Some(&m.png_miss),("png","bypass")=>Some(&m.png_bypass),
            ("layer_png","hit")=>Some(&m.layer_png_hit),("layer_png","miss")=>Some(&m.layer_png_miss),("layer_png","bypass")=>Some(&m.layer_png_bypass),("scene","hit")=>Some(&m.scene_hit),("scene","miss")=>Some(&m.scene_miss),_=>None};
        if let Some(t)=target{t.fetch_add(1,Relaxed);}
        if level=="png"&&outcome=="bypass"{let mut i=m.identity.lock().unwrap_or_else(|e|e.into_inner());i.cache_reason=Some(match i.cache_reason{Some(p)if p!=reason=>"mixed",_=>reason});}
    });
    tracing::debug!(target:TARGET,request_id=request_id(),cache_level=level,cache_result=outcome,cache_reason=reason,"cache_event");
}
/// Successful SQL protocol result, including bounded budget-rejection rows.
/// Counts are observations, not estimates of complete database cardinality.
pub fn source_scope<F:Future>(layer:&str,index:usize,future:F)->impl Future<Output=F::Output>{
    SOURCE_CONTEXT.scope((safe_id(layer).to_owned(),index),future)
}
pub fn postgis_result(operation:&'static str,rows:u64,bytes:u64,bytes_measured:bool,elapsed:Duration,outcome:&'static str){
    let operation=match operation{"parent_probe"|"group_batch"|"direct_tile"=>operation,_=>"other"};
    let outcome=match outcome{"ok"|"budget"=>outcome,_=>"other"};
    metric(|m|{
        m.query_results.fetch_add(1,Relaxed);m.query_rows.fetch_add(rows,Relaxed);
        if bytes_measured{m.query_bytes.fetch_add(bytes,Relaxed);}else{m.query_bytes_unmeasured.fetch_add(1,Relaxed);}
        if outcome=="budget"{m.query_budget.fetch_add(1,Relaxed);}
        let mode=match operation{"parent_probe"=>Some(&m.parent_queries),"group_batch"=>Some(&m.group_queries),"direct_tile"=>Some(&m.direct_queries),_=>None};if let Some(t)=mode{t.fetch_add(1,Relaxed);}
    });
    let emit=|layer:&str,index:i64|tracing::debug!(target:TARGET,request_id=request_id(),initiator_layer=layer,layer_index=index,query_mode=operation,selected_features=rows,
        selected_bytes=if bytes_measured{bytes}else{0},bytes_measured,duration_ms=milliseconds(elapsed),outcome,"postgis_result");
    if SOURCE_CONTEXT.try_with(|(layer,index)|emit(layer,*index as i64)).is_err(){emit("<unscoped>",-1);}
}
/// Tile scene numbers are counts only. No raw geometry/properties.
pub fn geometry_work(context:Option<&RequestTelemetry>,id:u64,layer:&str,index:usize,
    features:usize,points:usize,lines:usize,polygons:usize,vertices:usize,backend:&str,elapsed:Duration){
    if let Some(m)=context{m.geometry_vertices.fetch_add(vertices as u64,Relaxed);}
    tracing::debug!(target:TARGET,request_id=id,layer=safe_id(layer),layer_index=index,features,point_parts=points,line_parts=lines,
        polygon_parts=polygons,vertices,backend=backend_name(backend),duration_ms=milliseconds(elapsed),"geometry_work");
}
pub struct CompositeTiming{
    pub source_wait:Duration,pub geometry:Duration,pub raster:Duration,pub isolated:Duration,pub blend:Duration,pub overlay:Duration,
}
pub fn composite_timing(t:CompositeTiming){
    metric(|m|{add_duration(&m.ordered_wait,t.source_wait);add_duration(&m.geometry,t.geometry);add_duration(&m.raster,t.raster);
        add_duration(&m.isolated,t.isolated);add_duration(&m.blend,t.blend);add_duration(&m.overlay,t.overlay);});
}


pub fn request_id() -> u64 { REQUEST_ID.try_with(|v| *v).unwrap_or(0) }
/// Tokio spawned futures do not inherit task-local values. Call this inside
/// the parent before spawning; no task-local value is retained after completion.
pub fn inherited<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let id = request_id();
    REQUEST_ID.scope(id, METRICS.scope(context(), future))
}
pub fn milliseconds(d: Duration) -> f64 { d.as_secs_f64() * 1000.0 }
/// Only validated config identifiers, never request-selected raw strings.
pub fn safe_id(s: &str) -> &str {
    if !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'_'|b'-'|b'.')) { s } else { "<redacted>" }
}
pub fn source_kind(kind:map_tile_render_gpu::source_failure::SourceFailureKind)->&'static str {
    use map_tile_render_gpu::source_failure::SourceFailureKind::*;
    match kind {
        ConnectionUnavailable=>"connection_unavailable", QueryTimeout=>"query_timeout", MissingRelation=>"missing_relation",
        InvalidFilter=>"invalid_filter", FeatureBudget=>"feature_budget", RasterUnavailable=>"raster_unavailable",
        RasterEmpty=>"raster_empty", RasterTimeout=>"raster_timeout", RasterBandsUnavailable=>"raster_bands_unavailable",
    }
}
pub fn source_error(e:&anyhow::Error)->&'static str{
    e.downcast_ref::<map_tile_render_gpu::source_failure::SourceFailure>().map_or("internal_error",|v|source_kind(v.0))
}
/// More useful internal failures without emitting a raw driver, file, SQL
/// or feature message. Fixed typed classes or exact owned diagnostic text.
pub fn error_detail(e:&anyhow::Error)->&'static str{
    if source_error(e)!="internal_error"{return "typed_source_failure";}
    for cause in e.chain().take(6){
        if let Some(io)=cause.downcast_ref::<std::io::Error>(){return match io.kind(){std::io::ErrorKind::NotFound=>"io_not_found",std::io::ErrorKind::PermissionDenied=>"io_permission_denied",std::io::ErrorKind::TimedOut=>"io_timeout",_=>"io_error"};}
        if cause.downcast_ref::<serde_json::Error>().is_some(){return "json_error";}
        if cause.downcast_ref::<image::ImageError>().is_some(){return "image_error";}
        if let Some(task)=cause.downcast_ref::<tokio::task::JoinError>(){return if task.is_cancelled(){"task_cancelled"}else{"task_panicked"};}
        return match cause.to_string().as_str(){
            "PostGIS tile query failed or timed out"=>"postgis_driver_query",
            "PostGIS read-only transaction failed"=>"postgis_driver_transaction",
            "PostGIS geometry metadata unavailable"=>"postgis_metadata",
            "PostGIS transaction completion failed"=>"postgis_driver_commit",
            "GPU unavailable"=>"gpu_unavailable","GPU mutex poisoned"=>"gpu_lock",
            "tile exceeds vertex budget"=>"geometry_vertex_budget",
            _=>continue,
        };
    }
    "unknown_internal"
}
/// Fixed operation buckets; the MatchedPath is a route template, not the
/// concrete request path. Reject arbitrary route/message text.
fn operation(path: Option<&str>, method: &Method) -> &'static str {
    let p = path.unwrap_or("");
    let p = p.strip_prefix("/api/projects/").and_then(|r| r.split_once('/')).map(|(_,p)|p).unwrap_or(p.trim_start_matches('/'));
    let first = p.split('/').next().unwrap_or("");
    match first {
        "tiles" => "tile",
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
        "healthz" => "health",
        "api" => "project",
        _ => "other",
    }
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
    let mut lifetime = RequestLifetime { id, operation, start: Instant::now(), completed: false };
    STARTED.fetch_add(1, Relaxed);
    ACTIVE.fetch_add(1, Relaxed);
    let metrics=(telemetry_operation(operation)&&(tracing::enabled!(target:TARGET,tracing::Level::INFO)||tracing::enabled!(target:TARGET,tracing::Level::WARN)||tracing::enabled!(target:TARGET,tracing::Level::DEBUG))).then(||Arc::new(RequestTelemetry{operation,..Default::default()}));
    let mut res = REQUEST_ID.scope(id, METRICS.scope(metrics.clone(),next.run(req))).await;
    let status = res.status();
    let partial = res.headers().get("x-map-partial").and_then(|v|v.to_str().ok())==Some("true");
    let cache = match res.headers().get("x-map-cache").and_then(|h|h.to_str().ok()) {
        Some("HIT") => "hit",
        Some("MISS") => "miss",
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
    if let Some(m)=metrics.as_deref(){
        // Snapshot fixed scalar/categorical fields. HTTP MISS can mean either
        // a real lookup miss or an intentionally uncached draft/source read.
        let i=m.identity.lock().unwrap_or_else(|e|e.into_inner());
        let tile_z=i.tile.filter(|_|!i.mixed_zoom).map_or(-1,|t|i64::from(t.z));
        let tile_x=i.tile.filter(|_|!i.multiple_tiles).map_or(-1,|t|i64::from(t.x));
        let tile_y=i.tile.filter(|_|!i.multiple_tiles).map_or(-1,|t|i64::from(t.y));
        let tile_span=i.tile.filter(|_|!i.multiple_tiles).map_or(0,|t|t.span());
        let png_cache=if cache=="hit"{"hit"}else if m.png_bypass.load(Relaxed)>0&&m.png_miss.load(Relaxed)==0&&m.png_hit.load(Relaxed)==0{"bypass"}
            else if m.png_hit.load(Relaxed)>0&&m.png_miss.load(Relaxed)==0&&m.png_bypass.load(Relaxed)==0{"hit"}
            else if m.png_miss.load(Relaxed)>0&&m.png_bypass.load(Relaxed)==0&&m.png_hit.load(Relaxed)==0{"miss"}
            else if m.png_miss.load(Relaxed)+m.png_hit.load(Relaxed)+m.png_bypass.load(Relaxed)>0{"mixed"}else{"not_reported"};
        let error_class=if partial||status.is_server_error(){i.error.unwrap_or(if status==StatusCode::SERVICE_UNAVAILABLE{"unavailable"}else if status==StatusCode::GATEWAY_TIMEOUT{"render_timeout"}else{"internal_error"})}else if status.is_client_error(){i.error.unwrap_or(outcome)}else{"none"};
        let output_bytes=res.headers().get(axum::http::header::CONTENT_LENGTH).and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).unwrap_or_else(||counter(&m.output_bytes));
        // Compact INFO/WARN; additional worker sums stay DEBUG.
        macro_rules! summary {($level:expr)=>{tracing::event!(target:TARGET,$level,
            request_id=id,operation,status=status.as_u16(),duration_ms=milliseconds(elapsed),outcome,error_class,cache,png_cache,png_bypass_reason=i.cache_reason.unwrap_or("none"),
            tile_z,tile_x,tile_y,backend=i.backend.unwrap_or("unknown"),layers_requested=counter(&m.layers_requested),layers_rendered=counter(&m.layers_rendered),layers_omitted=counter(&m.layers_omitted),draft_overrides=counter(&m.draft_overrides),
            queue_wait_ms=total_ms(&m.queue),ordered_source_wait_ms=total_ms(&m.ordered_wait),geometry_ms=total_ms(&m.geometry),rasterize_ms=total_ms(&m.raster),png_encode_ms=total_ms(&m.encode),
            postgis_query_ms=total_ms(&m.query),postgis_queries=counter(&m.queries_started),postgis_rows=counter(&m.query_rows),postgis_bytes=counter(&m.query_bytes),postgis_budget_rejected=counter(&m.query_budget),
            raw_hits=counter(&m.raw_hit),parent_hits=counter(&m.parent_hit),"request_complete");}}
        tracing::debug!(target:TARGET,request_id=id,operation,tile_z,tile_span,multiple_tiles=i.multiple_tiles,render_units=counter(&m.render_units),layers_eligible=counter(&m.layers_eligible),output_bytes,
            source_ms=total_ms(&m.source),pool_wait_ms=total_ms(&m.pool_wait),cache_wait_ms=total_ms(&m.cache_wait),postgis_connect_ms=total_ms(&m.connect),postgis_metadata_ms=total_ms(&m.metadata),postgis_decode_ms=total_ms(&m.decode),scene_ms=total_ms(&m.scene),
            geometry_ms=total_ms(&m.geometry),rasterize_ms=total_ms(&m.raster),labels_symbols_ms=total_ms(&m.overlay),isolated_ms=total_ms(&m.isolated),blend_ms=total_ms(&m.blend),png_encode_ms=total_ms(&m.encode),blocking_wait_ms=total_ms(&m.blocking_wait),geometry_vertices=counter(&m.geometry_vertices),source_failures=counter(&m.source_failures),"request_stage_totals");
        tracing::debug!(target:TARGET,request_id=id,operation,png_hits=counter(&m.png_hit),png_misses=counter(&m.png_miss),png_bypasses=counter(&m.png_bypass),layer_png_hits=counter(&m.layer_png_hit),layer_png_misses=counter(&m.layer_png_miss),layer_png_bypasses=counter(&m.layer_png_bypass),raw_hits=counter(&m.raw_hit),raw_misses=counter(&m.raw_miss),parent_hits=counter(&m.parent_hit),group_members=counter(&m.batch_member),scene_hits=counter(&m.scene_hit),scene_misses=counter(&m.scene_miss),
            postgis_queries=counter(&m.queries_started),postgis_incomplete=counter(&m.queries_incomplete),postgis_results=counter(&m.query_results),postgis_rows=counter(&m.query_rows),postgis_bytes=counter(&m.query_bytes),postgis_bytes_unmeasured=counter(&m.query_bytes_unmeasured),postgis_budget_rejected=counter(&m.query_budget),
            postgis_direct_results=counter(&m.direct_queries),postgis_parent_results=counter(&m.parent_queries),postgis_group_results=counter(&m.group_queries),"request_cache_totals");
        if status.is_server_error()||partial{summary!(tracing::Level::WARN);}else{summary!(tracing::Level::INFO);}
    }else if status.is_server_error() || partial {
        tracing::warn!(target: TARGET, request_id=id, operation, status=status.as_u16(),
            duration_ms=milliseconds(elapsed), outcome, cache, "request_complete");
    } else {
        tracing::info!(target: TARGET, request_id=id, operation, status=status.as_u16(),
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
    metrics:Option<Arc<RequestTelemetry>>,
}
impl Stage {
    pub fn start(name: &'static str) -> Self {
        let metrics=context();
        if name=="postgis_query"{if let Some(m)=&metrics{m.queries_started.fetch_add(1,Relaxed);}}
        Self {start:(metrics.is_some()||tracing::enabled!(target: TARGET, tracing::Level::DEBUG)).then(Instant::now),name,id:request_id(),metrics}
    }
    pub fn finish(mut self, outcome: &'static str) {
        if let Some(start)=self.start.take(){
            let elapsed=start.elapsed();if let Some(m)=&self.metrics{m.stage_time(self.name,elapsed,outcome);}
            tracing::debug!(target: TARGET, request_id=self.id, stage=self.name, duration_ms=milliseconds(elapsed), outcome, "stage");
        }
    }
}
impl Drop for Stage {
    fn drop(&mut self){
        if let Some(start)=self.start.take(){
            let elapsed=start.elapsed();if let Some(m)=&self.metrics{m.stage_time(self.name,elapsed,"incomplete");}
            tracing::debug!(target: TARGET, request_id=self.id, stage=self.name, duration_ms=milliseconds(elapsed), outcome="incomplete", "stage");
        }
    }
}
pub fn layer_stage(name: &'static str, layer: &str, index: usize, elapsed: Duration, outcome: &'static str) {
    metric(|m|{
        m.stage_time(name,elapsed,outcome);
        if name=="postgis_source"{
            let target=match outcome{"cache_hit"=>Some(&m.raw_hit),"parent_cache_hit"=>Some(&m.parent_hit),"group_query_member"=>Some(&m.batch_member),"cache_miss"|"fresh"=>Some(&m.raw_miss),_=>None};
            if let Some(t)=target{t.fetch_add(1,Relaxed);}
        }
    });
    tracing::debug!(target: TARGET, request_id=request_id(), stage=name, layer=safe_id(layer), layer_index=index, duration_ms=milliseconds(elapsed), outcome,"layer_stage");
}
pub fn blocking_stage(context:Option<&RequestTelemetry>,id: u64, name: &'static str, layer: &str, index: usize, backend: &str, elapsed: Duration) {
    if let Some(m)=context{m.stage_time(name,elapsed,"ok");}
    // Backend is an internal enum resolved by App, never the request input.
    let backend=match backend{"cpu"=>"cpu","gpu"=>"wgpu","cuda"=>"cuda",_=>"unknown"};
    tracing::debug!(target: TARGET, request_id=id, stage=name, layer=safe_id(layer), layer_index=index, backend,
        duration_ms=milliseconds(elapsed), outcome="ok","layer_stage");
}
pub fn source_failed(layer: &str, index: usize, kind: &'static str) {
    metric(|m|{m.source_failures.fetch_add(1,Relaxed);m.error(kind);});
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
    let level=std::env::var("MAP_LOG_LEVEL").unwrap_or_else(|_|"info".into());
    anyhow::ensure!(matches!(level.as_str(),"off"|"error"|"warn"|"info"|"debug"|"trace"),
        "MAP_LOG_LEVEL must be off, error, warn, info, debug or trace");
    // Restrict detailed third-party logging by default, since driver/AI
    // dependency trace output is not part of this redaction contract.
    let filter=match std::env::var("RUST_LOG"){
        Ok(value) if !value.trim().is_empty()=>EnvFilter::try_new(value).map_err(|_|anyhow::anyhow!("invalid RUST_LOG filter"))?,
        _=>EnvFilter::try_new(format!("warn,map_tile_render_gpu={level},map_observability={level}"))?,
    };
    match std::env::var("MAP_LOG_FORMAT").unwrap_or_else(|_|"text".into()).as_str(){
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
