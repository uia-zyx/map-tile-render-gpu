//! Explicit, bounded download of reviewed public geodata. No caller-supplied URLs,
//! credentials, redirects, file names, or automatic database replacement.
use super::*;
use md5::Md5;
use sha2::{Digest,Sha256};
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::Duration;
use tokio::{io::AsyncWriteExt,sync::watch};
use crate::project_upload::{self,Format};

const PBF_LIMIT:u64=2*1024*1024*1024;
static NEXT:AtomicU64=AtomicU64::new(1);

#[derive(Clone,Copy,Serialize)]
struct Dataset {
    id:&'static str, title_ru:&'static str, title_en:&'static str, provider:&'static str,
    kind:&'static str, url:&'static str, source_url:&'static str, license:&'static str,
    license_url:&'static str, attribution:&'static str, limit_bytes:u64,
    checksum:Option<&'static str>,
}
const fn earth(id:&'static str,title_ru:&'static str,title_en:&'static str,url:&'static str,checksum:Option<&'static str>)->Dataset{
    Dataset{id,title_ru,title_en,provider:"Natural Earth · 1:110m",kind:"geojson",url,
        source_url:"https://github.com/nvkelso/natural-earth-vector/tree/v5.1.2/geojson",
        license:"Public domain",license_url:"https://www.naturalearthdata.com/about/terms-of-use/",
        attribution:"Made with Natural Earth",limit_bytes:project_upload::VECTOR_BYTES as u64,checksum}
}
const fn osm(id:&'static str,title_ru:&'static str,title_en:&'static str,url:&'static str,source_url:&'static str,checksum:&'static str)->Dataset{
    Dataset{id,title_ru,title_en,provider:"Geofabrik / OpenStreetMap",kind:"osm_pbf",url,source_url,
        license:"ODbL 1.0",license_url:"https://www.openstreetmap.org/copyright",
        attribution:"© OpenStreetMap contributors; extract by Geofabrik",limit_bytes:PBF_LIMIT,checksum:Some(checksum)}
}
const DATASETS:&[Dataset]=&[
    earth("earth-coastline","Береговая линия мира","World coastlines","https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_coastline.geojson",Some("851f581ff5ffb844deed8ae1a9ce22e3c4bb3d74fa342cadb5d8e39b41ae7c3c")),
    earth("earth-countries","Границы стран мира","World countries","https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_admin_0_countries.geojson",None),
    earth("earth-lakes","Озёра мира","World lakes","https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_lakes.geojson",None),
    osm("osm-monaco","Монако","Monaco","https://download.geofabrik.de/europe/monaco/monaco-latest.osm.pbf","https://download.geofabrik.de/europe/monaco/","https://download.geofabrik.de/europe/monaco/monaco-latest.osm.pbf.md5"),
    osm("osm-north-caucasus","Северо-Кавказский федеральный округ","North Caucasus Federal District","https://download.geofabrik.de/russia/north-caucasus-fed-district/north-caucasus-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/north-caucasus-fed-district/","https://download.geofabrik.de/russia/north-caucasus-fed-district/north-caucasus-fed-district-latest.osm.pbf.md5"),
    osm("osm-central-russia","Центральный федеральный округ","Central Federal District","https://download.geofabrik.de/russia/central-fed-district/central-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/central-fed-district/","https://download.geofabrik.de/russia/central-fed-district/central-fed-district-latest.osm.pbf.md5"),
];

pub(super) struct OnlineJobs { jobs:Mutex<HashMap<(String,String),Arc<Job>>>, permit:Arc<Semaphore> }
impl Default for OnlineJobs {fn default()->Self {Self{jobs:Mutex::new(HashMap::new()),permit:Arc::new(Semaphore::new(1))}}}
struct Job { state:Mutex<Value>,cancel:watch::Sender<bool>,created:u64 }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
pub(super) struct Start {dataset_id:String}
fn snapshot(j:&Job)->Value{j.state.lock().map(|s|s.clone()).unwrap_or_else(|_|json!({"state":"failed","error":"download state unavailable"}))}
fn terminal(v:&Value)->bool{matches!(v["state"].as_str(),Some("complete"|"failed"|"cancelled"))}
fn update(j:&Job,v:Value){if let Ok(mut s)=j.state.lock(){*s=v}}
fn lookup(s:&ProjectStore,key:&str,jid:&str)->std::result::Result<Arc<Job>,ApiError>{
    s.inner.online_jobs.jobs.lock().map_err(|_|invalid())?.get(&(key.to_owned(),jid.to_owned())).cloned().ok_or_else(missing)
}
pub(super) async fn catalog(State(s):State<ProjectStore>,AxPath(key):AxPath<String>)->Reply<Value>{
    require_active(&s,&key).await?;
    let jobs=s.inner.online_jobs.jobs.lock().map_err(|_|invalid())?;
    let latest=jobs.iter().filter(|((project,_),_)|project==&key).max_by_key(|(_,j)|j.created).map(|(_,j)|snapshot(j));
    Ok(Json(json!({"datasets":DATASETS,"latest":latest})))
}
pub(super) async fn status(State(s):State<ProjectStore>,AxPath((key,jid)):AxPath<(String,String)>)->Reply<Value>{
    require_active(&s,&key).await?; let job=lookup(&s,&key,&jid)?; Ok(Json(snapshot(&job)))
}
pub(super) async fn cancel(State(s):State<ProjectStore>,AxPath((key,jid)):AxPath<(String,String)>)->Reply<Value>{
    require_active(&s,&key).await?; let job=lookup(&s,&key,&jid)?;
    let v=job.state.lock().map_err(|_|invalid())?;
    if v["state"]=="running"{let _=job.cancel.send(true);}
    Ok(Json(v.clone()))
}
fn http_client()->Result<reqwest::Client>{
    // Exact catalog URLs only. Do not follow even provider redirects to
    // unexpected locations, or inherit system proxy configuration.
    Ok(reqwest::Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none())
        .no_proxy().connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(45))
        .timeout(Duration::from_secs(3600)).user_agent("RustMap-Studio/0.1 (operator-requested geodata import)").build()?)
}
async fn checksum(client:&reqwest::Client,url:&str)->Result<String>{
    let mut res=client.get(url).send().await?.error_for_status()?;
    ensure!(res.status()==reqwest::StatusCode::OK,"checksum HTTP response");
    let mut bytes=Vec::new();
    while let Some(chunk)=res.chunk().await?{
        ensure!(bytes.len()+chunk.len()<=1024,"checksum exceeds limit"); bytes.extend_from_slice(&chunk);
    }
    let text=std::str::from_utf8(&bytes)?;
    let digest=text.split_whitespace().next().context("missing checksum")?;
    ensure!(digest.len()==32&&digest.bytes().all(|v|v.is_ascii_hexdigit()),"invalid publisher checksum");
    Ok(digest.to_ascii_lowercase())
}
fn staging_dir(s:&ProjectStore,key:&str)->Result<PathBuf>{
    let _guard=s.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
    ensure!(s.read_active(key)?.is_some(),"missing active project");
    let project=s.project(key,false)?.context("missing project")?;
    let dir=project.join("online-downloads");
    if !exists(&dir)?{fs::create_dir(&dir)?;}
    checked_dir(s.root()?,&dir)?;
    Ok(dir)
}
fn remaining(dir:&Path)->Result<u64>{
    let mut used=0u64;let mut files=0usize;
    for entry in fs::read_dir(dir)?{
        let entry=entry?;let md=entry.file_type()?;
        ensure!(md.is_file(),"unexpected staging entry");
        used=used.checked_add(entry.metadata()?.len()).context("size overflow")?;
        files+=1;
        ensure!(files<8,"staged extract file limit");
    }
    ensure!(used<PBF_LIMIT,"staged extract quota");
    Ok(PBF_LIMIT-used)
}
fn hex_digest<T:AsRef<[u8]>>(digest:T)->String{digest.as_ref().iter().map(|b|format!("{b:02x}")).collect()}
fn normalize_earth(bytes:&[u8])->Result<Vec<u8>>{
    // Natural Earth's official GeoJSON explicitly declares geographic
    // CRS84 longitude/latitude. RFC7946 requires the same coordinates
    // without the legacy CRS member. Never strip any other CRS.
    let mut doc:Value=serde_json::from_slice(bytes)?;
    if let Some(crs)=doc.get("crs"){
        ensure!(crs==&json!({"type":"name","properties":{"name":"urn:ogc:def:crs:OGC:1.3:CRS84"}}),"unsupported CRS");
        doc.as_object_mut().context("invalid GeoJSON")?.remove("crs");
    }
    Ok(serde_json::to_vec(&doc)?)
}
async fn run(s:&ProjectStore,key:&str,d:Dataset,jid:&str,j:&Job,rx:&mut watch::Receiver<bool>)->Result<Option<Value>>{
    let client=http_client()?;
    let pbf=d.kind=="osm_pbf";
    let dir=if pbf{Some(staging_dir(s,key)?)}else{None};
    let limit=if let Some(dir)=&dir{remaining(dir)?.min(d.limit_bytes)}else{d.limit_bytes};
    let expected=if pbf{Some(tokio::select!{_=rx.changed()=>return Ok(None),v=checksum(&client,d.checksum.context("missing checksum address")?)=>v?})}else{None};
    let mut res=tokio::select!{_=rx.changed()=>return Ok(None),r=client.get(d.url).send()=>r?}.error_for_status()?;
    ensure!(res.status()==reqwest::StatusCode::OK,"unexpected download response");
    let total=res.content_length();
    ensure!(total.is_none_or(|n|n>0&&n<=limit),"download exceeds limit");
    let tmp=if let Some(dir)=&dir{Some(tempfile::NamedTempFile::new_in(dir)?)}else{None};
    let mut writer=if let Some(tmp)=&tmp{Some(tokio::fs::File::from_std(tmp.reopen()?))}else{None};
    let mut bytes=Vec::new(); let mut count=0u64;let mut sha=Sha256::new();let mut md5=Md5::new();
    loop{
        let chunk=tokio::select!{_=rx.changed()=>return Ok(None),v=res.chunk()=>v?};
        let Some(chunk)=chunk else{break};
        count=count.checked_add(chunk.len() as u64).context("size overflow")?;
        ensure!(count<=limit,"download exceeds limit");
        sha.update(&chunk); if pbf{md5.update(&chunk);}
        if let Some(writer)=&mut writer{writer.write_all(&chunk).await?;}else{bytes.extend_from_slice(&chunk);}
        update(j,json!({"id":jid,"state":"running","dataset_id":d.id,"stage":"download","bytes":count,"total_bytes":total}));
    }
    ensure!(count>0&&total.is_none_or(|n|n==count),"incomplete download");
    let actual_sha=hex_digest(sha.finalize());
    let verified=if let Some(expected)=expected{
        ensure!(hex_digest(md5.finalize())==expected,"publisher checksum mismatch"); true
    }else if let Some(expected)=d.checksum{
        ensure!(actual_sha==expected,"pinned SHA-256 mismatch"); true
    }else{false};
    if let Some(mut writer)=writer.take(){writer.flush().await?;writer.sync_all().await?;}
    let prepared=if pbf{None}else{
        let normalized=normalize_earth(&bytes)?;
        Some(tokio::select!{_=rx.changed()=>return Ok(None),v=project_upload::validate(Format::Geojson,normalized.into())=>v?})
    };
    {
        let mut state=j.state.lock().map_err(|_|anyhow!("download state lock poisoned"))?;
        if *rx.borrow(){return Ok(None);}
        *state=json!({"id":jid,"state":"publishing","dataset_id":d.id,"stage":"publish","bytes":count,"total_bytes":total});
    }
    let receipt=if let Some((bytes,meta))=prepared{
        let path=Format::Geojson.asset_path(&format!("{}.geojson",d.id),&bytes);
        let store=s.clone(); let key=key.to_owned();
        tokio::task::spawn_blocking(move||{
            let created=store.persist_upload(&key,&path,&bytes)?;
            Ok::<Value,anyhow::Error>(json!({"kind":"asset","asset":{"path":path,"size_bytes":bytes.len(),"created":created,"metadata":meta}}))
        }).await??
    }else{
        let file_name=format!("{}-{}.osm.pbf",d.id,actual_sha);
        let dir=dir.context("missing staging directory")?;
        let tmp=tmp.context("missing download file")?;
        let store=s.clone();let key=key.to_owned();
        tokio::task::spawn_blocking(move||{
            let _guard=store.inner.writer.lock().map_err(|_|anyhow!("storage lock poisoned"))?;
            ensure!(store.read_active(&key)?.is_some(),"project no longer active");
            checked_dir(store.root()?,&dir)?;
            let target=dir.join(&file_name);
            // Never replace an existing extract (or accept an unverified one).
            tmp.persist_noclobber(&target).map_err(|_|anyhow!("staged extract already exists or could not be published"))?;
            Ok::<Value,anyhow::Error>(json!({"kind":"osm_pbf","path":format!("{key}/online-downloads/{file_name}"),"size_bytes":count}))
        }).await??
    };
    Ok(Some(json!({"dataset":d,"receipt":receipt,"sha256":actual_sha,"checksum_verified":verified})))
}
pub(super) async fn start(State(s):State<ProjectStore>,AxPath(key):AxPath<String>,Json(req):Json<Start>)->Reply<Value>{
    require_active(&s,&key).await?;
    let d=*DATASETS.iter().find(|d|d.id==req.dataset_id).ok_or_else(invalid)?;
    let permit=s.inner.online_jobs.permit.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::TOO_MANY_REQUESTS,"another online dataset download is running"))?;
    let n=NEXT.fetch_add(1,Ordering::Relaxed);let jid=format!("online-{n:016x}");
    let (tx,mut rx)=watch::channel(false);
    let job=Arc::new(Job{state:Mutex::new(json!({"id":jid,"state":"running","stage":"connect","dataset_id":d.id,"bytes":0})),cancel:tx,created:n});
    {
        let mut jobs=s.inner.online_jobs.jobs.lock().map_err(|_|invalid())?;
        while jobs.len()>=32 {
            let oldest=jobs.iter().filter(|(_,j)|terminal(&snapshot(j))).min_by_key(|(_,j)|j.created).map(|(k,_)|k.clone());
            if let Some(k)=oldest{jobs.remove(&k);}else{return Err(ApiError(StatusCode::TOO_MANY_REQUESTS,"online download queue full"));}
        }
        jobs.insert((key.clone(),jid.clone()),job.clone());
    }
    let initial=snapshot(&job);
    tokio::spawn(async move{
        let _permit=permit;
        let result=run(&s,&key,d,&jid,&job,&mut rx).await;
        let v=match result{
            Ok(Some(result))=>json!({"id":jid,"dataset_id":d.id,"state":"complete","result":result}),
            Ok(None)=>json!({"id":jid,"dataset_id":d.id,"state":"cancelled"}),
            Err(e)=>{
                // Do not expose local host paths or opaque upstream diagnostics.
                let msg=e.to_string();
                let code=if msg.contains("checksum")||msg.contains("SHA-256"){"checksum_failed"}else if msg.contains("limit")||msg.contains("quota"){"resource_limit"}else if msg.contains("already exists"){"already_staged"}else if e.downcast_ref::<reqwest::Error>().is_some(){"provider_unavailable"}else{"invalid_dataset_or_storage"};
                tracing::warn!(dataset=d.id,error_code=code,"online geodata download failed");
                json!({"id":jid,"dataset_id":d.id,"state":"failed","error_code":code})
            }
        };
        update(&job,v);
    });
    Ok(Json(initial))
}

#[cfg(test)] mod tests{
    use super::*;
    #[test] fn only_curated_https_datasets(){
        let mut ids=HashSet::new();
        for d in DATASETS{
            assert!(ids.insert(d.id));
            assert!(d.url.starts_with("https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/")||d.url.starts_with("https://download.geofabrik.de/"));
            assert!(d.limit_bytes<=PBF_LIMIT);
            if d.kind=="osm_pbf"{assert_eq!(d.checksum.unwrap(),format!("{}.md5",d.url));}
        }
        assert!(serde_json::from_value::<Start>(json!({"dataset_id":"osm-monaco","url":"https://localhost"})).is_err());
    }
    #[test] fn only_explicit_crs84_is_removed(){
        let data=br#"{"type":"FeatureCollection","crs":{"type":"name","properties":{"name":"urn:ogc:def:crs:OGC:1.3:CRS84"}},"features":[]}"#;
        assert!(serde_json::from_slice::<Value>(&normalize_earth(data).unwrap()).unwrap().get("crs").is_none());
        assert!(normalize_earth(br#"{"crs":{"type":"name","properties":{"name":"EPSG:3857"}}}"#).is_err());
    }
}
