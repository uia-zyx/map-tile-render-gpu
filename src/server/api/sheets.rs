//! Civil map sheets exported from a single saved project snapshot. Native
//! XYZ composition and global label placement happen before disk-backed
//! reprojection and print layout. No browser canvas or oversized WMS request.
use super::{bad, composite, fail, ApiError, ApiResult, Shared};
use axum::{body::{Body, Bytes},extract::State,http::{header,StatusCode},response::Response,Json};
use futures_util::{stream, StreamExt};
use map_tile_render_gpu::tile::Tile;
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::HashSet,io,process::Stdio,path::Path,sync::{Arc,OnceLock},time::Duration};
use tokio::{io::{AsyncReadExt,AsyncWriteExt},process::Command,sync::Semaphore,time::timeout};

const SCRIPT: &str = include_str!("sheet_layout.py");
const PYTHON: &str = "/usr/bin/python3";
const MAX_TILES: u64 = 4096;
const MAX_SELECTED: usize = 96;
const MAX_SECONDS: u64 = 1800;
const MAX_TILE_BYTES: u64 = 512*1024*1024;
const MAX_OUTPUT_BYTES: u64 = 350*1024*1024;
static JOB: OnceLock<Arc<Semaphore>> = OnceLock::new();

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
        "max_layers":MAX_SELECTED,"max_active_layers":composite::MAX_SHARED_LAYERS,"orders":[{"id":"saved","title":"Порядок проекта","description":"No reordering"},{"id":"civil","title":"Гражданский порядок","description":"Known civil source IDs: background and land tint, hydrography, remaining thematic objects, points/places; shared labels above"}],"max_seconds":MAX_SECONDS,"max_concurrent":1,"format":"png","formats":formats}))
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
    let prepared=prepare(&app,&req).await?;
    let _job=acquire_export_job()?;
    let _project=app.export_permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"another project export is active; retry".into()))?;
    let _wms=app.wms_permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"WMS renderer busy; retry".into()))?;
    let temp=tempfile::tempdir().map_err(|e|fail(e.into()))?;
    let (ext,mime)=if req.pdf(){("pdf","application/pdf")}else{("png","image/png")};
    let file=temp.path().join(format!("sheet.{ext}"));
    let result=timeout(Duration::from_secs(MAX_SECONDS),async{
        let [x0,y0,x1,y1]=prepared.native.tile_range;
        let z=prepared.native.source_zoom;
        let mut rendered=stream::iter((y0..=y1).flat_map(|y|(x0..=x1).map(move|x|(x,y))))
            .map(|(x,y)|{
                let app=&app;let ids=&prepared.active;let opts=&prepared.opts;let dir=temp.path();let gpu=prepared.gpu;let scale=f64::from(req.scale);
                async move {
                    let tile=Tile::new(z,x,y).map_err(bad)?;
                    let img=composite::shared_tile_at_scale(app,tile,ids,opts,gpu,scale).await?;
                    let data=tokio::task::spawn_blocking(move||super::png(img.as_raw())).await.map_err(|e|fail(e.into()))?.map_err(fail)?;
                    let len=data.len() as u64;
                    tokio::fs::write(dir.join(format!("tile-{x}-{y}.png")),data).await.map_err(|e|fail(e.into()))?;
                    Ok::<u64,ApiError>(len)
                }
            }).buffer_unordered(2);
        let mut bytes=0u64; let mut count=0u64;
        while let Some(res)=rendered.next().await {
            bytes=bytes.saturating_add(res?);count+=1;
            if bytes>MAX_TILE_BYTES{return Err(bad("sheet exceeds temporary tile byte budget"));}
            if count%100==0{tracing::info!(target: "map_tile_render_gpu::sheets", count,total=prepared.native.tile_count,"sheet rendered tiles");}
        }
        drop(rendered);
        if count!=prepared.native.tile_count{return Err(bad("incomplete sheet render"));}
        let manifest=json!({"plan":prepared.plan,"template":req.template,"title":req.title,
            "attribution":app.attribution,"legend":prepared.legend,"output_format":ext,"legend_page":req.legend_page,
            "source_provenance":source_provenance(&app,&prepared.active),"contours":contours(&app,&prepared.active)});
        invoke("render",&manifest,Some(temp.path()),Duration::from_secs(600)).await?;
        Ok::<(),ApiError>(())
    }).await;
    result.map_err(|_|ApiError(StatusCode::GATEWAY_TIMEOUT,"sheet export exceeded time budget".into()))??;
    let size=tokio::fs::metadata(&file).await.map_err(|e|fail(e.into()))?.len();
    if size==0 || size>MAX_OUTPUT_BYTES{return Err(bad("sheet file exceeds output byte budget"));}
    let reader=tokio::fs::File::open(&file).await.map_err(|e|fail(e.into()))?;
    // The tempdir and global job slot live through download/end-of-stream.
    let stream=stream::unfold(Some((reader,temp,_job,_project,_wms)),|state|async move{
        let (mut reader,temp,job,project,wms)=state?;
        let mut buf=vec![0u8;256*1024];
        match reader.read(&mut buf).await {
            Ok(0)=>None,
            Ok(n)=>{buf.truncate(n);Some((Ok::<Bytes,io::Error>(Bytes::from(buf)),Some((reader,temp,job,project,wms))))},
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
    #[test]fn request_limits(){
        let mut r:Request=serde_json::from_value(json!({"template":"american","center":[37.64,54.2],"pixels":10000,"scale":24000,"dpi":300,"layers":["roads"]})).unwrap();
        assert!(r.validate().is_ok());r.format=Some("pdf".into());r.legend_page=true;assert!(r.validate().is_ok());r.format=Some("png".into());assert!(r.validate().is_err());r.legend_page=false;r.format=Some("zip".into());assert!(r.validate().is_err());r.format=None;r.scale=50000;assert!(r.validate().is_ok());r.scale=12345;assert!(r.validate().is_err());r.scale=24000;r.pixels=10001;assert!(r.validate().is_err());r.pixels=10000;r.layers.push("roads".into());assert!(r.validate().is_err());
    }
}
