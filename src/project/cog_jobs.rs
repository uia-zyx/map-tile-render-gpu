//! Project-owned, bounded optimization job: only an active Asset source ID
//! resolves to a physical GeoTIFF. Original project and styles never change.
use super::*;
use crate::data::cog::{self,CogLimits,CogOptions,RasterKind,Stage};
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::Duration;
use tokio::sync::watch;

static NEXT:AtomicU64=AtomicU64::new(1);
#[derive(Default)] pub(super) struct CogJobs{jobs:Mutex<HashMap<(String,String),Arc<Job>>>}
struct Job { state:Mutex<Value>, cancel:watch::Sender<bool>, created:u64 }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
pub(super) struct Start { source_id:String, #[serde(default)] options:CogOptions }
impl CogJobs{
    fn lookup(&self,key:&str,id:&str)->std::result::Result<Arc<Job>,ApiError>{
        if !id.starts_with("cog-")||id.len()!=20||!id[4..].bytes().all(|b|b.is_ascii_hexdigit()){return Err(invalid())}
        self.jobs.lock().map_err(|_|invalid())?.get(&(key.to_owned(),id.to_owned())).cloned().ok_or_else(missing)
    }
}
fn set(job:&Job,state:Value){if let Ok(mut s)=job.state.lock(){*s=state}}
fn snapshot(job:&Job)->Value{job.state.lock().map(|s|s.clone()).unwrap_or_else(|_|json!({"state":"failed","error":"COG job state unavailable"}))}
fn terminal(status:&Value)->bool{matches!(status["state"].as_str(),Some("complete"|"failed"|"cancelled"))}
pub(super) async fn start(State(s):State<ProjectStore>,AxPath(key):AxPath<String>,Json(req):Json<Start>)->Reply<Value>{
    require_active(&s,&key).await?;
    id(&req.source_id).map_err(|_|invalid())?;req.options.validate().map_err(|_|invalid())?;
    let source_id=req.source_id.clone();let lookup_key=key.clone();
    let Json((path,dem))=blocking(s.clone(),move|s|{
        let project=s.read_active(&lookup_key).map_err(failed)?.ok_or_else(missing)?;
        let asset=project.sources.iter().find_map(|x|match x{ProjectSource::Asset{id,path,elevation,..} if id==&source_id=>Some((path,elevation.is_some())),_=>None}).ok_or_else(missing)?;
        let (asset,shared_elevation)=asset;
        let local_dem=asset.starts_with("images/dem/");
        let dem=local_dem||shared_elevation;
        // DEM namespaces retain strict content-addressed/raw elevation semantics.
        let path=if local_dem{s.resolve_dem_asset(&lookup_key,asset)}else{s.resolve_asset(&lookup_key,asset)}.map_err(|_|invalid())?;
        if !path.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("tif")||v.eq_ignore_ascii_case("tiff")){return Err(invalid())}
        Ok((path,dem))
    }).await?;
    if dem&&req.options.kind!=RasterKind::Dem{return Err(ApiError(StatusCode::BAD_REQUEST,"raw DEM must use DEM preparation"))}
    // Shares the project upload budget rather than spawning unrestricted GDAL.
    let permit=s.inner.upload_permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::TOO_MANY_REQUESTS,"raster preparation busy"))?;
    let n=NEXT.fetch_add(1,Ordering::Relaxed);let job_id=format!("cog-{n:016x}");
    let (tx,mut rx)=watch::channel(false);
    let job=Arc::new(Job{state:Mutex::new(json!({"id":job_id,"state":"running","stage":"inspect","source_id":req.source_id})),cancel:tx,created:n});
    {
        let mut jobs=s.inner.cog_jobs.jobs.lock().map_err(|_|invalid())?;
        while jobs.len()>=32 {
            let oldest=jobs.iter().filter(|(_,j)|terminal(&snapshot(j))).min_by_key(|(_,j)|j.created).map(|(k,_)|k.clone());
            if let Some(k)=oldest{jobs.remove(&k);}else{return Err(ApiError(StatusCode::TOO_MANY_REQUESTS,"raster preparation queue full"))}
        }
        jobs.insert((key.clone(),job_id.clone()),job.clone());
    }
    let result=snapshot(&job);
    let opts=req.options;let source_id=req.source_id;let handle=job.clone();let jid=job_id;
    tokio::spawn(async move{
        let _permit=permit;
        let result=async{
            let temporary=tempfile::tempdir()?;
            let out=temporary.path().join("prepared.tif");
            let limits=CogLimits{max_cells:16_777_216,max_input_bytes:crate::project_upload::RASTER_BYTES as u64,
                max_output_bytes:crate::project_upload::RASTER_BYTES as u64,max_decoded_bytes:256*1024*1024,
                timeout:Duration::from_secs(180),cache_mib:64,threads:2};
            let manifest=tokio::select!{
                _=rx.changed()=>return Ok::<Option<Value>,anyhow::Error>(None),
                result=cog::prepare_local(&path,&out,opts,limits,|stage|{
                    let name=match stage{Stage::Inspect=>"inspect",Stage::Convert=>"convert",Stage::Verify=>"verify",Stage::Publish=>"verify"};
                    set(&handle,json!({"id":jid,"state":"running","stage":name,"source_id":source_id}));
                })=>result?,
            };
            // Validation operates on the bounded file; no request body/path is used.
            let bytes=tokio::fs::read(&out).await?;
            ensure!(bytes.len() as u64==manifest.output_bytes,"unexpected prepared size");
            // Cancellation is accepted until the atomic publish starts. The
            // status explicitly marks that non-cancellable short commit.
            if *rx.borrow(){return Ok(None)}
            // The original DEM was admitted through the strict native DEM
            // endpoint and content-address verified by resolve_dem_asset.
            // COG preparation is lossless, no resampling at base resolution,
            // and verifies unchanged CRS, dimensions, numeric type, nodata
            // and masks. Do not send DEM through the unrelated Byte-only
            // imagery validator.
            let prepared=if dem{None}else{Some(tokio::select!{
                _=rx.changed()=>return Ok(None),
                result=ProjectStore::prepare_terrain_result("optimized-cog.tif",bytes.clone())=>result?,
            })};
            {
                let mut state=handle.state.lock().map_err(|_|anyhow!("job lock poisoned"))?;
                if *rx.borrow(){return Ok(None)}
                *state=json!({"id":jid,"state":"publishing","stage":"publish","source_id":source_id});
            }
            let dem_metadata=json!({"kind":"raster","width":manifest.width,"height":manifest.height,"bands":manifest.band_types.len()});
            let asset=tokio::task::spawn_blocking({let s=s.clone();let key=key.clone();move|| {
                if dem{
                    // Preserve raw DEM namespace, proven immutable and lossless above.
                    let (path,created)=s.persist_dem_upload(&key,"optimized-dem.tif",&bytes)?;
                    Ok::<Value,anyhow::Error>(json!({"path":path,"created":created,"size_bytes":bytes.len(),"metadata":dem_metadata}))
                }else{s.persist_terrain_result(&key,prepared.context("prepared imagery missing")?)}
            }}).await??;
            // Keep a structured manifest away from TIFF siblings, which would
            // otherwise disable conservative source-cache revision detection.
            let asset_path=asset["path"].as_str().context("asset path")?.to_owned();
            let saved=serde_json::to_value(&manifest)?;
            let m=tokio::task::spawn_blocking({let s=s.clone();let key=key.clone();let sha=manifest.result_sha256.clone();let saved=saved.clone();let asset_path=asset_path.clone();let source_id=source_id.clone();move||{
                let _guard=s.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
                let project=s.project(&key,false)?.context("missing project")?;
                let dir=project.join("cog-manifests");if !exists(&dir)?{fs::create_dir(&dir)?;}
                checked_dir(s.root()?,&dir)?;
                let target=dir.join(format!("{sha}.json"));
                if !exists(&target)?{write_json(s.root()?,&target,&json!({"source_id":source_id,"path":asset_path,"manifest":saved}))?;}
                Ok::<_,anyhow::Error>(())
            }}).await?;
            // A valid atomically published asset remains valid if writing its
            // separate optional audit record fails; report this truthfully.
            Ok(Some(json!({"asset":asset,"manifest":manifest,"manifest_saved":m.is_ok()})))
        }.await;
        let status=match result{
            Ok(Some(value))=>json!({"id":jid,"state":"complete","stage":"complete","source_id":source_id,"result":value}),
            Ok(None)=>json!({"id":jid,"state":"cancelled","stage":"cancelled","source_id":source_id}),
            Err(e)=>{
                // Only stable classes are sent; GDAL errors and local paths never leave server.
                let message=e.to_string();
                let code=if message.contains("timeout"){"timeout"}else if message.contains("sidecar"){"external_sidecars"}else if message.contains("quota")||message.contains("limit")||message.contains("reserve"){"resource_limit"}else if message.contains("changed")||message.contains("semantics"){"metadata_mismatch"}else if message.contains("unavailable"){"gdal_unavailable"}else{"invalid_or_unsupported"};
                json!({"id":jid,"state":"failed","stage":"failed","source_id":source_id,"error_code":code,"error":"COG preparation failed: raster, compression, metadata, disk or project quota not supported"})
            },
        };
        set(&handle,status);
    });
    Ok(Json(result))
}
pub(super) async fn status(State(s):State<ProjectStore>,AxPath((key,jid)):AxPath<(String,String)>)->Reply<Value>{
    require_active(&s,&key).await?;let j=s.inner.cog_jobs.lookup(&key,&jid)?;Ok(Json(snapshot(&j)))
}
pub(super) async fn cancel(State(s):State<ProjectStore>,AxPath((key,jid)):AxPath<(String,String)>)->Reply<Value>{
    require_active(&s,&key).await?;let j=s.inner.cog_jobs.lookup(&key,&jid)?;
    let state=j.state.lock().map_err(|_|invalid())?;
    if state["state"]=="running"{let _=j.cancel.send(true);}
    Ok(Json(state.clone()))
}
