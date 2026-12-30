//! Civil map sheets exported from a single saved project snapshot. Native
//! Atlas shares the in-process WMS single-map rendering core, with bounded
//! native composition strips before one disk-backed reprojection and print layout.
//! No browser canvas, internal HTTP round trips or per-tile PNG intermediates.
use super::{bad, composite, fail, ApiError, ApiResult, Shared};
use axum::{body::{Body, Bytes},extract::{Query,State},http::{header,StatusCode},response::Response,Json};
use futures_util::stream;
use map_tile_render_gpu::tile::Tile;
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::HashSet,io,process::Stdio,path::Path,sync::{Arc,OnceLock,Mutex,atomic::{AtomicU8,AtomicU64,AtomicBool,Ordering}},time::Duration};
use tokio::{io::{AsyncReadExt,AsyncWriteExt},process::Command,sync::{Semaphore,Notify},time::timeout};

const SCRIPT: &str = include_str!("sheet_layout.py");
const PYTHON: &str = "/usr/bin/python3";
const MAX_TILES: u64 = 4096;
const MAX_SELECTED: usize = 96;
const MAX_SECONDS: u64 = 1800;
const MAX_OUTPUT_BYTES: u64 = 350*1024*1024;
static JOB: OnceLock<Arc<Semaphore>> = OnceLock::new();
static SHEET_PROGRESS: Mutex<Option<Arc<SheetJob>>> = Mutex::new(None);
const PREPARING:u8=0;
const NATIVE:u8=1;
const LAYOUT:u8=2;
const DOWNLOAD:u8=3;

// One operator job, one opaque token. The project scope is the same route
// scope that authorized the original export; a token alone cannot cancel
// another project's export. Progress stores counters only, never source data.
struct SheetJob {
    scope:String,
    id:String,
    stage:AtomicU8,
    completed:AtomicU64,
    total:AtomicU64,
    cancel:AtomicBool,
    notification:Notify,
}
impl SheetJob {
    fn new(scope:&str,id:&str)->Self{Self{scope:scope.into(),id:id.into(),stage:AtomicU8::new(PREPARING),
        completed:AtomicU64::new(0),total:AtomicU64::new(0),cancel:AtomicBool::new(false),notification:Notify::new()}}
    fn request_cancel(&self){self.cancel.store(true,Ordering::Release);self.notification.notify_one();}
    async fn cancelled(&self){while !self.cancel.load(Ordering::Acquire){self.notification.notified().await;}}
    fn progress(&self)->Value{
        let stage=match self.stage.load(Ordering::Acquire){NATIVE=>"native",LAYOUT=>"layout",DOWNLOAD=>"download",_=>"preparing"};
        json!({"stage":stage,"completed":self.completed.load(Ordering::Relaxed),"total":self.total.load(Ordering::Relaxed),
            "cancelled":self.cancel.load(Ordering::Acquire)})
    }
}
struct ProgressGuard(Arc<SheetJob>);
impl Drop for ProgressGuard {
    fn drop(&mut self){
        if let Ok(mut current)=SHEET_PROGRESS.lock(){
            if current.as_ref().is_some_and(|job|Arc::ptr_eq(job,&self.0)){*current=None;}
        }
    }
}
fn valid_job_id(id:&str)->bool{id.len()==32&&id.bytes().all(|v|v.is_ascii_digit()||matches!(v,b'a'..=b'f'))}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRequest {id:String}
fn lookup_job(scope:&str,id:&str)->ApiResult<Arc<SheetJob>>{
    if super::request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"sheet export is available in local operator mode".into()));}
    if !valid_job_id(id){return Err(bad("invalid sheet job token"));}
    SHEET_PROGRESS.lock().map_err(|_|fail(anyhow::anyhow!("sheet progress lock poisoned")))?
        .as_ref().filter(|job|job.scope==scope&&job.id==id).cloned()
        .ok_or_else(||ApiError(StatusCode::NOT_FOUND,"sheet job is not active".into()))
}
pub(super) fn progress_scoped(scope:&str,request:JobRequest)->ApiResult<Response>{
    let value=lookup_job(scope,&request.id)?.progress();
    use axum::response::IntoResponse;
    Ok(([(header::CACHE_CONTROL,"no-store")],Json(value)).into_response())
}
pub(super) fn cancel_scoped(scope:&str,request:JobRequest)->ApiResult<Json<Value>>{
    let job=lookup_job(scope,&request.id)?;
    job.request_cancel();
    Ok(Json(job.progress()))
}
pub async fn progress(Query(req):Query<JobRequest>)->ApiResult<Response>{progress_scoped("",req)}
pub async fn cancel(Json(req):Json<JobRequest>)->ApiResult<Json<Value>>{cancel_scoped("",req)}


#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    template:String,
    center:[f64;2],
    pixels:u32,
    scale:u32,
    dpi:u32,
    layers:Vec<String>,
    #[serde(default)]
    title:Option<String>,
    #[serde(default)]
    renderer:Option<String>,
    #[serde(default)]
    priorities:Option<Vec<i32>>,
    #[serde(default)]
    buffer:Option<f64>,
    #[serde(default)]
    order:Option<String>,
    #[serde(default)] crs:Option<String>,
    #[serde(default)] family:Option<String>,
    #[serde(default)] zone:Option<u8>,
    #[serde(default)] series:Option<String>,
    #[serde(default)] format:Option<String>,
    #[serde(default)] legend_page:bool,
    #[serde(default,skip_serializing_if="Option::is_none")] job_id:Option<String>,
}
impl Request {
    fn validate(&self)->ApiResult<()> {
        let scale_ok=match self.template.as_str(){
            "soviet"=>matches!(self.scale,25000|50000|100000|200000),
            "european"=>matches!(self.scale,25000|50000|100000|200000),
            "american"=>matches!(self.scale,24000|25000|50000|100000|200000),
            _=>false,
        };
        if !scale_ok || !(1000..=10000).contains(&self.pixels) || !(96..=600).contains(&self.dpi) {
            return Err(bad("unsupported sheet template, scale, pixels or DPI"));
        }
        let [lon,lat]=self.center;
        if !lon.is_finite() || !lat.is_finite() || !(-180. ..=180.).contains(&lon) || !(-79.9..=83.9).contains(&lat) {
            return Err(bad("centre must be geographic longitude/latitude"));
        }
        if self.title.as_ref().is_some_and(|s|s.chars().count()>120 || s.chars().any(char::is_control)) {
            return Err(bad("sheet title must be at most 120 visible characters"));
        }
        let mut ids=HashSet::new();
        if self.layers.is_empty() || self.layers.len()>MAX_SELECTED || self.layers.iter().any(|id|!ids.insert(id)) {
            return Err(bad("sheet requires 1..96 distinct saved layers"));
        }
        if self.order.as_deref().is_some_and(|o| !matches!(o,"saved"|"civil")) || self.priorities.as_ref().is_some_and(|v|v.len()!=self.layers.len()){return Err(bad("invalid sheet order or layer priorities"));}
        if self.series.as_deref().is_some_and(|x|!matches!(x,"auto"|"custom")) || self.crs.as_ref().is_some_and(|x|x.len()>16) || self.family.as_ref().is_some_and(|x|x.len()>32) {return Err(bad("invalid sheet projection or series selection"));}
        if self.format.as_deref().is_some_and(|x|!matches!(x,"png"|"pdf")) || self.legend_page && self.format.as_deref()!=Some("pdf") {
            return Err(bad("unsupported sheet output format or legend page"));
        }
        if self.job_id.as_ref().is_some_and(|id|!valid_job_id(id)){return Err(bad("invalid sheet job token"));}
        Ok(())
    }
    fn pdf(&self)->bool { self.format.as_deref()==Some("pdf") }
}
pub(super) async fn invoke(mode:&str,input:&Value,cwd:Option<&Path>,duration:Duration)->ApiResult<Vec<u8>> {
    let mut cmd=Command::new(PYTHON);
    cmd.arg("-c").arg(SCRIPT).arg(mode).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    if let Some(dir)=cwd {cmd.current_dir(dir);}
    let mut child=cmd.spawn().map_err(|_e|{tracing::warn!(target: "map_tile_render_gpu::sheets", "sheet helper unavailable");ApiError(StatusCode::SERVICE_UNAVAILABLE,"sheet export requires Python 3, GDAL and Pillow (Cairo for PDF)".into())})?;
    if let Some(mut stdin)=child.stdin.take(){
        stdin.write_all(&serde_json::to_vec(input).map_err(|e|fail(e.into()))?).await.map_err(|e|fail(e.into()))?;
    }
    let out=timeout(duration,child.wait_with_output()).await.map_err(|_|ApiError(StatusCode::GATEWAY_TIMEOUT,"sheet helper time limit".into()))?.map_err(|e|fail(e.into()))?;
    if !out.status.success(){
        let msg=String::from_utf8_lossy(&out.stderr);
        tracing::warn!(target: "map_tile_render_gpu::sheets", mode,exit_code=?out.status.code(),"sheet helper failed");
        if out.status.code()==Some(2) && matches!(mode,"plan"|"wms_plan"|"projected_plan") {
            return Err(bad(msg.lines().last().unwrap_or("invalid sheet extent").chars().take(500).collect::<String>()));
        }
        return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE,"sheet projection/layout failed; check server logs".into()));
    }
    if out.stdout.len()>256*1024{return Err(bad("sheet helper response too large"));}
    Ok(out.stdout)
}
pub(super) async fn helper_available()->bool {
    !super::request_guard::public_viewer_enabled() && invoke("check",&json!({}),None,Duration::from_secs(8)).await.is_ok()
}
async fn pdf_available()->bool {
    invoke("check_pdf",&json!({}),None,Duration::from_secs(8)).await.is_ok()
}
pub(super) fn acquire_export_job()->ApiResult<tokio::sync::OwnedSemaphorePermit>{
    JOB.get_or_init(||Arc::new(Semaphore::new(1))).clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"another large export is active; retry".into()))
}
pub async fn capabilities()->Json<Value>{
    let available=helper_available().await;
    let formats=if available && pdf_available().await {vec!["png","pdf"]}else{vec!["png"]};
    Json(json!({"available":available,"templates":[
        {"id":"soviet","title":"Советский (гражданский)","scales":[25000,50000,100000,200000],"description":"SK-42 or GSK-2011 indexed series in registered coverage; adapted WGS 84 / UTM elsewhere"},
        {"id":"european","title":"Европейский метрический","scales":[25000,50000,100000,200000],"description":"ETRS89/UTM where the EPSG area applies; otherwise WGS 84/UTM adaptation"},
        {"id":"american","title":"Американский 7,5′","scales":[24000,25000,50000,100000,200000],"description":"7.5-minute 24K/25K and 30×60-minute 100K; other scales custom metric; NAD83/UTM where applicable, WGS 84/UTM elsewhere"}],
        "min_pixels":1000,"max_pixels":10000,"min_dpi":96,"min_actual_dpi":36,"max_dpi":600,"series_modes":["auto","custom"],"max_tiles":MAX_TILES,
        "max_layers":MAX_SELECTED,"max_active_layers":composite::MAX_SHARED_LAYERS,"orders":[{"id":"saved","title":"Порядок проекта","description":"No reordering"},{"id":"civil","title":"Гражданский порядок","description":"Known civil source IDs: background and land tint, hydrography, remaining thematic objects, points/places; shared labels above"}],"max_seconds":MAX_SECONDS,"max_concurrent":1,"format":"png","formats":formats,"job_progress":true}))
}
#[derive(Deserialize)]
struct NativePlan { source_zoom:u8,tile_count:u64,tile_range:[u32;4] }
struct Prepared { plan:Value,native:NativePlan,gpu:bool,opts:composite::SharedOptions,legend:Vec<Value>,active:Vec<String> }
// Explicit opt-in; known civil preset IDs only. Natural/landcover areas are base
// tint under hydrography; thematic transport and points follow. Preserve order
// within each category and among unknown IDs. Saved order is always the default.
fn civil_order(id:&str)->u8{
    let id=id.strip_prefix("overview-").unwrap_or(id);
    match id {
        "paper-color"|"paper-background"|"paper"|"color-relief"|"hillshade"|"relief"|"terrain"=>0,
        "landuse"|"rural-settlement"|"green"|"forest"|"natural-areas"|"other-areas"=>1,
        "water"|"streams"|"coastline"|"rivers"|"waterways"=>2,
        "places"|"poi"|"local-poi"|"detail-points"|"trees"=>4,
        _=>3,
    }
}
async fn prepare(app:&Shared,req:&Request)->ApiResult<Prepared>{
    req.validate()?;
    if super::request_guard::public_viewer_enabled(){
        return Err(ApiError(StatusCode::FORBIDDEN,"sheet export is available in local operator mode".into()));
    }
    if req.pdf() && !pdf_available().await {return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE,"PDF sheet export requires Python Cairo PDF support".into()));}
    let gpu=app.use_gpu(req.renderer.as_deref())?;
    for id in &req.layers {if !app.ids.contains_key(id){return Err(bad("unknown project layer"));}}
    let wire=serde_json::to_value(req).map_err(|e|fail(e.into()))?;
    let out=invoke("plan",&wire,None,Duration::from_secs(15)).await?;
    let mut plan:Value=serde_json::from_slice(&out).map_err(|e|fail(e.into()))?;
    let native:NativePlan=serde_json::from_value(plan.clone()).map_err(|e|fail(e.into()))?;
    let [x0,y0,x1,y1]=native.tile_range;
    Tile::new(native.source_zoom,x0,y0).map_err(bad)?;
    Tile::new(native.source_zoom,x1,y1).map_err(bad)?;
    if x0>x1 || y0>y1 || native.tile_count!=(u64::from(x1-x0)+1)*(u64::from(y1-y0)+1) || native.tile_count>MAX_TILES {
        return Err(bad("invalid or over-budget sheet tile plan"));
    }
    let mut active=Vec::new();
    for (i,id) in req.layers.iter().enumerate(){
        let cfg=&app.layers[app.ids[id]].cfg;
        if native.source_zoom<cfg.min_zoom || native.source_zoom>cfg.max_zoom || cfg.opacity<=0. ||
           !cfg.scale_range().includes(f64::from(req.scale)){continue;}
        active.push((i,id.clone()));
    }
    if active.is_empty() || active.len()>composite::MAX_SHARED_LAYERS {return Err(bad("sheet needs 1..32 layers active at native source zoom"));}
    if req.order.as_deref()==Some("civil") {active.sort_by_key(|(_,id)|civil_order(id));}
    let priorities=req.priorities.as_ref().map(|p|active.iter().map(|(i,_)|p[*i].to_string()).collect::<Vec<_>>().join(","));
    let buffer=req.buffer.map(|n|n.to_string());
    let opts=composite::SharedOptions::parse(active.len(),buffer.as_deref(),priorities.as_deref()).map_err(bad)?;
    let active=active.into_iter().map(|(_,id)|id).collect::<Vec<_>>();
    let mut legend=Vec::new();
    for id in &active {
        let cfg=&app.layers[app.ids[id]].cfg;
        let mut color=cfg.style.fill;
        if color[3]==0. {color=cfg.style.stroke;}
        if color[3]==0. {color=cfg.style.point;}
        // Raster swatch is not a classification: metadata identifies kind.
        if matches!(cfg.kind,super::Kind::Raster|super::Kind::Hillshade){color=[0.6,0.6,0.6,1.];}
        color[3]*=cfg.opacity;
        legend.push(json!({"id":id,"title":cfg.title,"color":color,"fill":cfg.style.fill,
                           "stroke":cfg.style.stroke,"point":cfg.style.point,"opacity":cfg.opacity,
                           "line_width":cfg.style.width,"feature_fill":cfg.style.feature_fill}));
    }
    if legend.is_empty(){return Err(bad("no selected layers visible at required native source zoom"));}
    plan["legend_layers"]=json!(legend.iter().map(|v|v["title"].clone()).collect::<Vec<_>>());
    plan["render_layers"]=json!(&active);
    if req.pdf(){plan["output_format"]=json!("pdf");plan["legend_page"]=json!(req.legend_page);}
    Ok(Prepared{plan,native,gpu,opts,legend,active})
}
pub async fn plan(State(app):State<Shared>,Json(req):Json<Request>)->ApiResult<Json<Value>>{
    Ok(Json(prepare(&app,&req).await?.plan))
}

fn digest(s:&str)->bool{s.len()==64&&s.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'))}
fn provenance_matches(bytes:&[u8],expected:&str,aliases:&HashSet<&str>)->Option<Value>{
    if bytes.len()>8192||!digest(expected){return None;}
    let v:Value=serde_json::from_slice(bytes).ok()?;
    let source=v["source_id"].as_str()?;
    if !aliases.contains(source)||v["sha256"].as_str()?!=expected{return None;}
    let basis=v["timestamp_basis"].as_str()?;
    if basis!="PBF replication header"{return None;}
    let timestamp=v["replication_timestamp"].as_str().filter(|t|{
        let b=t.as_bytes();
        b.len()==20&&b.iter().enumerate().all(|(i,c)|match i{4|7=>*c==b'-',10=>*c==b'T',13|16=>*c==b':',19=>*c==b'Z',_=>c.is_ascii_digit()})
    });
    let method=v["import_method"].as_str().filter(|x|x.len()<=120&&!x.chars().any(char::is_control));
    Some(json!({"source_id":source,"sha256":expected,"pbf_bytes":v["pbf_bytes"].as_u64(),
                "replication_timestamp":timestamp,"timestamp_basis":basis,"import_method":method}))
}
fn source_provenance(app:&Shared,active:&[String])->Option<Value>{
    let aliases=active.iter().filter_map(|id|app.layers[app.ids[id]].catalog_leaf.as_ref().map(|leaf|leaf.source_id())).collect::<HashSet<_>>();
    let path=std::env::var("MAP_SHEET_SOURCE_PROVENANCE").ok()?;
    let expected=std::env::var("MAP_SHEET_PROVENANCE_SHA256").ok()?;
    let file=std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len()>8192{return None;}
    use std::io::Read;
    let mut bytes=Vec::new();file.take(8193).read_to_end(&mut bytes).ok()?;
    provenance_matches(&bytes,&expected,&aliases)
}
fn contours(app:&Shared,active:&[String])->Vec<Value>{
    active.iter().filter_map(|id|{
        let layer=&app.layers[app.ids[id]];
        let info=layer.scene.as_ref()?.declared_contour_metadata()?;
        Some(json!({"layer_id":id,"title":layer.cfg.title,"interval_m":info.interval_m,"vertical_datum":info.vertical_datum}))
    }).collect()
}

pub async fn download(State(app):State<Shared>,Json(req):Json<Request>)->ApiResult<Response>{
    download_scoped(app,req,"").await
}
pub(super) async fn download_scoped(app:Shared,req:Request,scope:&str)->ApiResult<Response>{
    req.validate()?;
    if super::request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"sheet export is available in local operator mode".into()));}
    let _job=acquire_export_job()?;
    let _project=app.export_permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"another project export is active; retry".into()))?;
    let _wms=app.wms_permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"WMS renderer busy; retry".into()))?;
    let progress=if let Some(id)=&req.job_id{
        let job=Arc::new(SheetJob::new(scope,id));
        *SHEET_PROGRESS.lock().map_err(|_|fail(anyhow::anyhow!("sheet progress lock poisoned")))?=Some(job.clone());
        Some(ProgressGuard(job))
    }else{None};
    let temp=tempfile::tempdir().map_err(|e|fail(e.into()))?;
    let (ext,mime)=if req.pdf(){("pdf","application/pdf")}else{("png","image/png")};
    let file=temp.path().join(format!("sheet.{ext}"));
    let state=progress.as_ref().map(|guard|&guard.0);
    let operation=async {
        let prepared=prepare(&app,&req).await?;
        if let Some(job)=state{
            job.total.store(prepared.native.tile_count,Ordering::Relaxed);
            job.stage.store(NATIVE,Ordering::Release);
        }
        let report=|count:usize|{if let Some(job)=state{job.completed.store(count as u64,Ordering::Relaxed);}};
        super::wms::render_saved_mosaic(&app,prepared.native.source_zoom,prepared.native.tile_range,&prepared.active,
            &prepared.opts,prepared.gpu,f64::from(req.scale),temp.path(),&report).await?;
        if let Some(job)=state{job.stage.store(LAYOUT,Ordering::Release);}
        let layout_stage=super::observability::Stage::start("atlas_layout_encode");
        let manifest=json!({"plan":prepared.plan,"template":req.template,"title":req.title,
            "attribution":app.attribution,"legend":prepared.legend,"output_format":ext,"legend_page":req.legend_page,
            "source_provenance":source_provenance(&app,&prepared.active),"contours":contours(&app,&prepared.active)});
        invoke("render",&manifest,Some(temp.path()),Duration::from_secs(600)).await?;
        layout_stage.finish("ok");
        Ok::<(),ApiError>(())
    };
    tokio::select!{
        result=timeout(Duration::from_secs(MAX_SECONDS),operation)=>{
            result.map_err(|_|ApiError(StatusCode::GATEWAY_TIMEOUT,"sheet export exceeded time budget".into()))??;
        },
        _=async{if let Some(job)=state{job.cancelled().await;}else{std::future::pending::<()>().await;}}=>{
            return Err(ApiError(StatusCode::REQUEST_TIMEOUT,"sheet export cancelled".into()));
        }
    }
    if let Some(job)=state{job.stage.store(DOWNLOAD,Ordering::Release);}
    let size=tokio::fs::metadata(&file).await.map_err(|e|fail(e.into()))?.len();
    if size==0 || size>MAX_OUTPUT_BYTES{return Err(bad("sheet file exceeds output byte budget"));}
    let reader=tokio::fs::File::open(&file).await.map_err(|e|fail(e.into()))?;
    // The tempdir and global job slot live through download/end-of-stream.
    let stream=stream::unfold(Some((reader,temp,_job,_project,_wms,progress)),|state|async move{
        let (mut reader,temp,job,project,wms,progress)=state?;
        if progress.as_ref().is_some_and(|guard|guard.0.cancel.load(Ordering::Acquire)){return None;}
        let mut buf=vec![0u8;256*1024];
        match reader.read(&mut buf).await {
            Ok(0)=>None,
            Ok(n)=>{buf.truncate(n);Some((Ok::<Bytes,io::Error>(Bytes::from(buf)),Some((reader,temp,job,project,wms,progress))))},
            Err(e)=>Some((Err(e),None)),
        }
    });
    Response::builder().header(header::CONTENT_TYPE,mime)
        .header(header::CONTENT_LENGTH,size.to_string())
        .header(header::CONTENT_DISPOSITION,format!("attachment; filename=\"sheet-{}-{}.{}\"",req.template,req.pixels,ext))
        .header(header::CACHE_CONTROL,"no-store").body(Body::from_stream(stream)).map_err(|e|fail(e.into()))
}
#[cfg(test)]
mod tests{
    use super::*;

    #[test]fn source_provenance_same_digest_and_alias_only(){
        let sha="a".repeat(64);let aliases=HashSet::from(["cfo"]);
        let v=json!({"source_id":"cfo","sha256":sha,"pbf_bytes":123,"replication_timestamp":"2026-12-25T00:16:21Z",
                     "timestamp_basis":"PBF replication header","import_method":"osm2pgsql"});
        let data=serde_json::to_vec(&v).unwrap();
        assert_eq!(provenance_matches(&data,&sha,&aliases).unwrap()["replication_timestamp"],"2026-12-25T00:16:21Z");
        assert!(provenance_matches(&data,&"b".repeat(64),&aliases).is_none());
        assert!(provenance_matches(&data,&sha,&HashSet::from(["other"])).is_none());
        let mut unknown=v;unknown["replication_timestamp"]=json!(null);
        assert!(provenance_matches(&serde_json::to_vec(&unknown).unwrap(),&sha,&aliases).unwrap()["replication_timestamp"].is_null());
    }
    #[tokio::test]async fn cancel_is_not_lost_before_wait(){
        let job=SheetJob::new("one","0123456789abcdef0123456789abcdef");
        assert_eq!(job.progress()["stage"],"preparing");
        job.request_cancel();
        timeout(Duration::from_millis(100),job.cancelled()).await.unwrap();
        assert_eq!(job.progress()["cancelled"],true);
        assert!(valid_job_id(&job.id));
        assert!(!valid_job_id("not-opaque"));
    }
    #[test]fn request_limits(){
        let mut r:Request=serde_json::from_value(json!({"template":"american","center":[37.64,54.2],"pixels":10000,"scale":24000,"dpi":300,"layers":["roads"]})).unwrap();
        assert!(r.validate().is_ok());r.format=Some("pdf".into());r.legend_page=true;assert!(r.validate().is_ok());r.format=Some("png".into());assert!(r.validate().is_err());r.legend_page=false;r.format=Some("zip".into());assert!(r.validate().is_err());r.format=None;r.scale=50000;assert!(r.validate().is_ok());r.scale=12345;assert!(r.validate().is_err());r.scale=24000;r.pixels=10001;assert!(r.validate().is_err());r.pixels=10000;r.layers.push("roads".into());assert!(r.validate().is_err());
    }
}
