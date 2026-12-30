//! Intentional portable MBTiles materialization from the authorized Tegola
//! generation. Not a second live cache or an exact native geometry snapshot.
use super::*;
use anyhow::ensure;
use map_tile_render_gpu::project::ProjectStore;
use serde_json::{json,Value};
use std::{collections::BTreeSet,sync::atomic::{AtomicBool,AtomicU64,Ordering},time::{Duration,SystemTime,UNIX_EPOCH},process::Stdio};
use tokio::{io::{AsyncReadExt,AsyncWriteExt},process::Command};

const GIB:u64=1024*1024*1024;
const MAX_ARCHIVE_BYTES:u64=8*GIB; // The existing mounted native reader's file limit.
const LAT:f64=85.0511287798066;
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request{
    pub revision:String,bounds:[f64;4],minzoom:u8,maxzoom:u8,max_bytes:u64,
    #[serde(default)] allow_portable_subset:bool,
}
fn tile_limit()->u64{std::env::var("MAP_MBTILES_EXPORT_MAX_TILES").ok().and_then(|v|v.parse().ok()).filter(|v|*v>0&&*v<=10_000_000).unwrap_or(500_000)}
fn reserve()->u64{std::env::var("MAP_MBTILES_EXPORT_RESERVE_BYTES").ok().and_then(|v|v.parse().ok()).filter(|v|*v>=64*1024*1024).unwrap_or(5*GIB)}
fn deadline()->Duration{Duration::from_secs(std::env::var("MAP_MBTILES_EXPORT_MAX_SECONDS").ok().and_then(|v|v.parse().ok()).filter(|v|(60..=604800).contains(v)).unwrap_or(21600))}
fn root(project:&str)->Result<PathBuf>{
    ensure!(!request_guard::public_viewer_enabled(),"MBTiles export disabled in public viewer");
    ensure!(!project.is_empty()&&project.len()<=80&&project.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_')),"invalid project");
    let base=if let Some(root)=std::env::var_os("MAP_MBTILES_EXPORT_DIR").filter(|v|!v.is_empty()){PathBuf::from(root)}else{PathBuf::from(std::env::var_os("MAP_PROJECTS_DIR").context("project storage required")?).canonicalize()?.join(".mbtiles-exports")};
    ensure!(base.is_absolute(),"MBTiles export storage must be absolute");
    if !base.exists(){match std::fs::create_dir(&base){Ok(())=>(),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>(),Err(e)=>return Err(e.into())}}
    ensure!(base.symlink_metadata()?.is_dir()&&base.canonicalize()?==base,"MBTiles export path must be a physical directory");
    let dir=base.join(project);
    if !dir.exists(){match std::fs::create_dir(&dir){Ok(())=>(),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>(),Err(e)=>return Err(e.into())}}
    ensure!(dir.symlink_metadata()?.is_dir()&&dir.canonicalize()?==dir,"MBTiles project directory must be physical");
    Ok(dir)
}
#[derive(Clone,Copy,Debug)]struct Range{z:u8,x0:u32,x1:u32,y0:u32,y1:u32}
fn ranges(request:&Request)->Result<(Vec<Range>,u64)>{
    let [w,s,e,n]=request.bounds;
    ensure!(request.bounds.iter().all(|v|v.is_finite())&&-180.<=w&&w<e&&e<=180.&&-LAT<=s&&s<n&&n<=LAT,"invalid non-wrapping WGS84 bounds");
    ensure!(request.minzoom<=request.maxzoom&&request.maxzoom<=22,"invalid physical zoom range");
    ensure!((1024*1024..=MAX_ARCHIVE_BYTES).contains(&request.max_bytes),"MBTiles archive limit is 1 MiB–8 GiB");
    let a=map_tile_render_gpu::tile::project(&[w,n])?;
    let b=map_tile_render_gpu::tile::project(&[e,s])?;
    let origin=map_tile_render_gpu::tile::ORIGIN;
    let mut ranges=Vec::new();let mut total=0u64;
    for z in request.minzoom..=request.maxzoom{
        let side=f64::from(1u32<<z);
        let x=|p:f64|(p+origin)/(2.*origin)*side;
        let y=|p:f64|(origin-p)/(2.*origin)*side;
        let snap=|v:f64|{let nearest=v.round();if (v-nearest).abs()<side*f64::EPSILON*8.{nearest}else{v}};
        let start=|v:f64|snap(v).floor().clamp(0.,side-1.) as u32;
        // Exact east/south tile boundary belongs to the preceding tile.
        let end=|v:f64|(snap(v).ceil()-1.).clamp(0.,side-1.) as u32;
        let x0=start(x(a[0]));let y0=start(y(a[1]));
        let x1=end(x(b[0])).max(x0);let y1=end(y(b[1])).max(y0);
        total=total.checked_add(u64::from(x1-x0+1)*u64::from(y1-y0+1)).context("tile count overflow")?;
        ranges.push(Range{z,x0,x1,y0,y1});
    }
    ensure!(total<=tile_limit(),"MBTiles tile count exceeds operator budget; select smaller area or lower zoom");
    Ok((ranges,total))
}
#[derive(Clone)]struct Job{project:String,id:String,total:u64,done:Arc<AtomicU64>,bytes:Arc<AtomicU64>,cancel:Arc<AtomicBool>,cancel_signal:Arc<tokio::sync::Notify>,state:Arc<Mutex<&'static str>>,phase:Arc<Mutex<(&'static str,Option<[u32;3]>)>>,profile:Value}
static JOB:OnceLock<Mutex<Option<Job>>>=OnceLock::new();
fn jobs()->&'static Mutex<Option<Job>>{JOB.get_or_init(||Mutex::new(None))}
fn job_json(job:&Job)->Value{let state=*job.state.lock().unwrap();let (phase,tile)=*job.phase.lock().unwrap();json!({"id":job.id,"state":state,"total":job.total,"done":job.done.load(Ordering::Acquire),"bytes":job.bytes.load(Ordering::Acquire),"profile":job.profile,"phase":phase,"current_tile":tile,"file":(state=="complete").then(||format!("{}/map.mbtiles",job.id))})}
fn phase(job:&Job,name:&'static str,tile:Option<Tile>){*job.phase.lock().unwrap()=(name,tile.map(|t|[u32::from(t.z),t.x,t.y]));}
fn save_latest(dir:&Path,value:&Value)->Result<()>{
    use std::io::Write;
    let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&serde_json::to_vec(value)?)?;tmp.as_file().sync_all()?;tmp.persist(dir.join("latest.json"))?;Ok(())
}
pub(super) fn status(app:&Shared,project:&str)->Result<Value>{
    let guard=jobs().lock().unwrap();
    let mut value=if let Some(job)=guard.as_ref().filter(|j|j.project==project){job_json(job)}else{
        let dir=root(project)?;let path=dir.join("latest.json");
        match path.symlink_metadata(){Ok(m) if m.is_file()&&m.len()<256*1024=>serde_json::from_slice(&std::fs::read(path)?)?,_=>json!({"state":"idle"})}
    };drop(guard);
    value["tile_limit"]=json!(tile_limit());value["max_bytes"]=json!(MAX_ARCHIVE_BYTES);
    value["tegola"]=tegola_live::status(app);
    Ok(value)
}
pub(super) fn plan(app:&Shared,request:&Request)->Result<Value>{
    let (_,total)=ranges(request)?;
    let (profile,_)=tegola_live::mbtiles_profile(app,&request.revision,request.minzoom,request.maxzoom,request.allow_portable_subset)?;
    Ok(json!({"total":total,"tile_limit":tile_limit(),"profile":profile}))
}
pub(super) fn cancel(project:&str)->Result<Value>{
    let guard=jobs().lock().unwrap();let job=guard.as_ref().filter(|j|j.project==project).context("no archive export job")?;
    let state=job.state.lock().unwrap();ensure!(*state=="running","export is not running");job.cancel.store(true,Ordering::Release);job.cancel_signal.notify_one();drop(state);Ok(job_json(job))
}
fn fence(store:&ProjectStore,key:&str,app:&Shared,request:&Request,job:&Job)->Result<()>{
    ensure!(!job.cancel.load(Ordering::Acquire),"export cancelled");
    ensure!(store.active_revision(key)?.as_deref()==Some(request.revision.as_str()),"saved project revision changed");
    app.tegola.as_ref().context("Tegola generation unavailable")?.verify(app)
}
pub(super) fn start(app:Shared,store:ProjectStore,key:String,request:Request)->Result<Value>{
    let (ranges,total)=ranges(&request)?;
    let (profile,groups)=tegola_live::mbtiles_profile(&app,&request.revision,request.minzoom,request.maxzoom,request.allow_portable_subset)?;
    let dir=root(&key)?;
    ensure!(store.active_revision(&key)?.as_deref()==Some(request.revision.as_str()),"saved project revision changed");
    let mut guard=jobs().lock().unwrap();ensure!(guard.as_ref().is_none_or(|j|!matches!(*j.state.lock().unwrap(),"running"|"publishing")),"another MBTiles export is running");
    let id=format!("mbtiles-{:x}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos());
    let job=Job{project:key.clone(),id,total,done:Arc::new(0.into()),bytes:Arc::new(0.into()),cancel:Arc::new(false.into()),cancel_signal:Arc::new(tokio::sync::Notify::new()),state:Arc::new(Mutex::new("running")),phase:Arc::new(Mutex::new(("prepare",None))),profile};
    let status=job_json(&job);*guard=Some(job.clone());drop(guard);
    tokio::spawn(async move{
        let terminal=tokio::select!{
            result=tokio::time::timeout(deadline(),generate(&app,&store,&key,&request,&job,&dir,ranges,groups))=>match result{Ok(Ok(()))=>"complete",_ if job.cancel.load(Ordering::Acquire)=>"cancelled",_=>"failed"},
            _=job.cancel_signal.notified()=>"cancelled",
        };
        *job.state.lock().unwrap()=terminal;
        if terminal=="failed"{tracing::warn!("portable MBTiles export failed closed");}
        if save_latest(&dir,&job_json(&job)).is_err(){tracing::warn!("MBTiles export status could not be persisted");}
    });Ok(status)
}
async fn generate(app:&Shared,store:&ProjectStore,key:&str,request:&Request,job:&Job,dir:&Path,ranges:Vec<Range>,groups:BTreeSet<String>)->Result<()>{
    fence(store,key,app,request,job)?;
    let temp=tempfile::Builder::new().prefix(".mbtiles-staging-").tempdir_in(dir)?;
    let archive=temp.path().join("map.mbtiles");
    let final_dir=dir.join(&job.id);ensure!(!final_dir.exists(),"export target already exists");
    let metadata=json!({
        "name":key,"type":"baselayer","version":"1.3","format":"pbf","scheme":"tms",
        "bounds":request.bounds.iter().map(|n|n.to_string()).collect::<Vec<_>>().join(","),
        "minzoom":request.minzoom.to_string(),"maxzoom":request.maxzoom.to_string(),
        "attribution":app.attribution.as_deref().unwrap_or(""),
        "description":"Portable quantized MVT from the saved Tegola cache; no live source connection",
        "json":serde_json::to_string(&json!({"vector_layers":job.profile["vector_layers"]}))?,
        "rustmap_map":job.profile["map"].as_str().context("map identity")?,
        "rustmap_data_revision":job.profile["data_revision"].as_str().context("data revision")?,
        "rustmap_style_revision":request.revision,
        "rustmap_native_lossless":"false",
        "rustmap_omitted_layers":serde_json::to_string(&job.profile["omitted_layers"])?,
    });
    let config=serde_json::to_vec(&json!({"metadata":metadata,"total":job.total,"max_bytes":request.max_bytes,"reserve":reserve()}))?;
    ensure!(config.len()<256*1024,"export metadata budget");
    let mut child=Command::new("python3").arg("-I").arg("-c").arg(include_str!("mbtiles_export_writer.py")).arg(&archive).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    let mut writer=child.stdin.take().context("MBTiles writer unavailable")?;
    writer.write_all(&config).await?;writer.write_all(b"\n").await?;
    for range in ranges{for x in range.x0..=range.x1{for y in range.y0..=range.y1{
        fence(store,key,app,request,job)?;
        let tile=Tile::new(range.z,x,y)?;phase(job,"source",Some(tile));
        let bytes=tegola_live::mbtiles_bytes(app,tile,&groups).await?;
        ensure!(bytes.len()<=map_tile_render_gpu::mvt_decode::MAX_COMPRESSED_BYTES,"export tile byte budget");
        fence(store,key,app,request,job)?;phase(job,"write",Some(tile));
        for n in [u32::from(range.z),x,y,u32::try_from(bytes.len())?]{writer.write_all(&n.to_be_bytes()).await?;}
        writer.write_all(&bytes).await?;
        job.done.fetch_add(1,Ordering::Release);job.bytes.fetch_add(bytes.len() as u64,Ordering::Release);
        // Only one export worker; give ready interactive requests a turn.
        tokio::task::yield_now().await;
    }}}
    phase(job,"validate",None);writer.shutdown().await?;drop(writer);
    ensure!(child.wait().await?.success(),"MBTiles writer failed or exceeded storage budget");
    let size=archive.metadata()?.len();ensure!(size<=request.max_bytes,"archive byte budget");
    job.bytes.store(size,Ordering::Release);
    // Reopen with our existing bounded external MBTiles reader before publish.
    let vector_mbtiles::ArchiveDiscovery::Vector{layers,..}=vector_mbtiles::discover(&archive).await? else{bail!("unexpected archive format")};
    ensure!(layers.len()==groups.len()&&layers.iter().all(|l|groups.contains(&l.layer)),"archive layer manifest differs");
    fence(store,key,app,request,job)?;
    let mut permissions=archive.metadata()?.permissions();permissions.set_readonly(true);std::fs::set_permissions(&archive,permissions)?;
    std::fs::File::open(&archive)?.sync_all()?;
    {let mut state=job.state.lock().unwrap();ensure!(!job.cancel.load(Ordering::Acquire),"export cancelled");*state="publishing";}
    phase(job,"publish",None);std::fs::File::open(temp.path())?.sync_all()?;std::fs::rename(temp.path(),&final_dir)?;std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}
pub(super) async fn download(project:&str,id:&str)->ApiResult<Response>{
    if !id.strip_prefix("mbtiles-").is_some_and(|s|!s.is_empty()&&s.len()<64&&s.bytes().all(|b|b.is_ascii_hexdigit())){return Err(bad("invalid MBTiles archive ID"))}
    let dir=root(project).map_err(|_|bad("export storage unavailable"))?.join(id);
    let path=dir.join("map.mbtiles");
    let missing=||ApiError(StatusCode::NOT_FOUND,"completed MBTiles archive not found".into());
    let d=dir.symlink_metadata().map_err(|_|missing())?;
    let p=path.symlink_metadata().map_err(|_|missing())?;
    if !d.is_dir()||!p.is_file()||p.len()>MAX_ARCHIVE_BYTES{return Err(missing())}
    let file=tokio::fs::File::open(path).await.map_err(|_|missing())?;
    let stream=futures_util::stream::try_unfold(file,|mut file|async move{
        let mut bytes=vec![0u8;64*1024];let n=file.read(&mut bytes).await?;
        if n==0{Ok::<_,std::io::Error>(None)}else{bytes.truncate(n);Ok(Some((bytes,file)))}
    });
    let mut res=Response::new(axum::body::Body::from_stream(stream));
    res.headers_mut().insert(header::CONTENT_TYPE,header::HeaderValue::from_static("application/octet-stream"));
    res.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));
    res.headers_mut().insert(header::CONTENT_DISPOSITION,header::HeaderValue::from_static("attachment; filename=map.mbtiles"));
    res.headers_mut().insert(header::CONTENT_LENGTH,header::HeaderValue::from_str(&p.len().to_string()).map_err(|_|missing())?);
    Ok(res)
}

#[cfg(test)]mod tests{
    use super::*;
    fn request(bounds:[f64;4],lo:u8,hi:u8)->Request{Request{revision:"saved".into(),bounds,minzoom:lo,maxzoom:hi,max_bytes:GIB,allow_portable_subset:false}}
    #[test]fn world_and_quadrant_tile_counts(){
        assert_eq!(ranges(&request([-180.,-LAT,180.,LAT],0,2)).unwrap().1,21);
        let (r,count)=ranges(&request([-180.,0.,0.,LAT],1,1)).unwrap();assert_eq!(count,1);assert_eq!((r[0].x0,r[0].x1,r[0].y0,r[0].y1),(0,0,0,0));
    }
    #[test]fn reject_invalid_and_unbounded_ranges(){
        assert!(ranges(&request([1.,0.,-1.,1.],0,1)).is_err());
        assert!(ranges(&request([-180.,-LAT,180.,LAT],0,22)).is_err());
        assert!(ranges(&request([0.,0.,1.,1.],20,19)).is_err());
    }
}
