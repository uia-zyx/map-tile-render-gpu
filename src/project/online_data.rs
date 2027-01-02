//! Explicit, bounded download of reviewed public geodata. No caller-supplied URLs,
//! credentials, arbitrary redirects, file names, or automatic database replacement.
use super::*;
use md5::Md5;
use sha2::{Digest,Sha256};
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::Duration;
use tokio::{io::AsyncWriteExt,sync::watch};
use crate::project_upload::{self,Format};

const PBF_LIMIT:u64=2*1024*1024*1024;
const MIB:u64=1024*1024;
fn reserve_bytes()->u64{
    // Do not permit a zero reserve. Operators may size it to local storage.
    std::env::var("MAP_ONLINE_DATA_RESERVE_MIB").ok().and_then(|v|v.parse::<u64>().ok())
        .filter(|v|(128..=65536).contains(v)).unwrap_or(1024)*MIB
}
#[cfg(unix)]
pub(super) fn available_bytes(path:&Path)->Result<u64>{
    use std::{ffi::CString,os::unix::ffi::OsStrExt};
    let p=CString::new(path.as_os_str().as_bytes())?;
    let mut stat=std::mem::MaybeUninit::<libc::statvfs>::uninit();
    ensure!(unsafe{libc::statvfs(p.as_ptr(),stat.as_mut_ptr())}==0,"cannot assess disk reserve limit");
    let stat=unsafe{stat.assume_init()};
    (stat.f_bavail as u64).checked_mul(stat.f_frsize as u64).context("disk reserve limit overflow")
}
#[cfg(windows)]
pub(super) fn available_bytes(path:&Path)->Result<u64>{
    use std::os::windows::ffi::OsStrExt;
    #[link(name="kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(directory:*const u16,available:*mut u64,total:*mut u64,free:*mut u64)->i32;
    }
    let p=path.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<_>>();
    let mut available=0u64;
    ensure!(unsafe{GetDiskFreeSpaceExW(p.as_ptr(),&mut available,std::ptr::null_mut(),std::ptr::null_mut())}!=0,"cannot assess disk reserve limit");
    Ok(available)
}
#[cfg(not(any(unix,windows)))]
pub(super) fn available_bytes(_path:&Path)->Result<u64>{anyhow::bail!("cannot assess disk reserve limit")}
fn free_budget(path:&Path)->Result<u64>{
    available_bytes(path)?.checked_sub(reserve_bytes()).context("disk reserve limit reached")
}
fn require_disk(path:&Path,bytes:u64)->Result<()>{
    ensure!(free_budget(path)? >= bytes,"disk reserve limit would be exceeded");Ok(())
}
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
const fn raster(id:&'static str,title_ru:&'static str,title_en:&'static str,url:&'static str,source_url:&'static str,sha256:&'static str)->Dataset{
    Dataset{id,title_ru,title_en,provider:"Natural Earth · 1:50m",kind:"raster_zip",url,source_url,
        license:"Public domain",license_url:"https://www.naturalearthdata.com/about/terms-of-use/",
        attribution:"Made with Natural Earth",limit_bytes:16*1024*1024,checksum:Some(sha256)}
}
const fn osm(id:&'static str,title_ru:&'static str,title_en:&'static str,url:&'static str,source_url:&'static str,checksum:&'static str)->Dataset{
    Dataset{id,title_ru,title_en,provider:"Geofabrik / OpenStreetMap",kind:"osm_pbf",url,source_url,
        license:"ODbL 1.0",license_url:"https://www.openstreetmap.org/copyright",
        attribution:"© OpenStreetMap contributors; extract by Geofabrik",limit_bytes:PBF_LIMIT,checksum:Some(checksum)}
}
const GIBS:Dataset=Dataset{id:"nasa-gibs-modis-terra",title_ru:"NASA MODIS Terra · цветной снимок",title_en:"NASA MODIS Terra · true color",provider:"NASA EOSDIS GIBS",kind:"regional_geotiff",
    url:"https://gibs.earthdata.nasa.gov/wms/epsg3857/best/wms.cgi",source_url:"https://nasa-gibs.github.io/gibs-api-docs/",license:"NASA Earth science data",license_url:"https://nasa-gibs.github.io/gibs-api-docs/",
    attribution:"Imagery provided by NASA Global Imagery Browse Services (GIBS), ESDIS; Terra MODIS true color",limit_bytes:8*MIB,checksum:None};
const DATASETS:&[Dataset]=&[
    earth("earth-coastline","Береговая линия мира","World coastlines","https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_coastline.geojson",Some("851f581ff5ffb844deed8ae1a9ce22e3c4bb3d74fa342cadb5d8e39b41ae7c3c")),
    earth("earth-countries","Границы стран мира","World countries","https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_admin_0_countries.geojson",None),
    earth("earth-lakes","Озёра мира","World lakes","https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_lakes.geojson",None),
    raster("earth-shaded-relief","Обзорная отмывка рельефа мира","World shaded relief overview","https://naturalearth.s3.amazonaws.com/50m_raster/SR_50M.zip","https://www.naturalearthdata.com/downloads/50m-raster-data/50m-shaded-relief/", "ff810f5f2747463fd8ffa612b23e5f5e5d593a345218976872b6749610976ab7"),
    raster("earth-gray-relief","Обзор серого рельефа и водоёмов мира","World Gray Earth overview","https://naturalearth.s3.amazonaws.com/50m_raster/GRAY_50M_SR_W.zip","https://www.naturalearthdata.com/downloads/50m-raster-data/50m-gray-earth/", "25230eaa5c82c9e913b9acede197e29e575817e36df9925231c1a1b92a101d8c"),
    osm("osm-monaco","Монако","Monaco","https://download.geofabrik.de/europe/monaco/monaco-latest.osm.pbf","https://download.geofabrik.de/europe/monaco/","https://download.geofabrik.de/europe/monaco/monaco-latest.osm.pbf.md5"),
    osm("osm-north-caucasus","Северо-Кавказский федеральный округ","North Caucasus Federal District","https://download.geofabrik.de/russia/north-caucasus-fed-district/north-caucasus-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/north-caucasus-fed-district/","https://download.geofabrik.de/russia/north-caucasus-fed-district/north-caucasus-fed-district-latest.osm.pbf.md5"),
    osm("osm-central-russia","Центральный федеральный округ","Central Federal District","https://download.geofabrik.de/russia/central-fed-district/central-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/central-fed-district/","https://download.geofabrik.de/russia/central-fed-district/central-fed-district-latest.osm.pbf.md5"),
    osm("osm-northwest-russia","Северо-Западный федеральный округ","Northwestern Federal District","https://download.geofabrik.de/russia/northwestern-fed-district/northwestern-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/northwestern-fed-district/","https://download.geofabrik.de/russia/northwestern-fed-district/northwestern-fed-district-latest.osm.pbf.md5"),
    osm("osm-south-russia","Южный федеральный округ","Southern Federal District","https://download.geofabrik.de/russia/south-fed-district/south-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/south-fed-district/","https://download.geofabrik.de/russia/south-fed-district/south-fed-district-latest.osm.pbf.md5"),
    osm("osm-volga-russia","Приволжский федеральный округ","Volga Federal District","https://download.geofabrik.de/russia/volga-fed-district/volga-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/volga-fed-district/","https://download.geofabrik.de/russia/volga-fed-district/volga-fed-district-latest.osm.pbf.md5"),
    osm("osm-ural-russia","Уральский федеральный округ","Ural Federal District","https://download.geofabrik.de/russia/ural-fed-district/ural-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/ural-fed-district/","https://download.geofabrik.de/russia/ural-fed-district/ural-fed-district-latest.osm.pbf.md5"),
    osm("osm-siberian-russia","Сибирский федеральный округ","Siberian Federal District","https://download.geofabrik.de/russia/siberian-fed-district/siberian-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/siberian-fed-district/","https://download.geofabrik.de/russia/siberian-fed-district/siberian-fed-district-latest.osm.pbf.md5"),
    osm("osm-far-east-russia","Дальневосточный федеральный округ","Far Eastern Federal District","https://download.geofabrik.de/russia/far-eastern-fed-district/far-eastern-fed-district-latest.osm.pbf","https://download.geofabrik.de/russia/far-eastern-fed-district/","https://download.geofabrik.de/russia/far-eastern-fed-district/far-eastern-fed-district-latest.osm.pbf.md5"),
    osm("osm-belarus","Беларусь","Belarus","https://download.geofabrik.de/europe/belarus/belarus-latest.osm.pbf","https://download.geofabrik.de/europe/belarus/","https://download.geofabrik.de/europe/belarus/belarus-latest.osm.pbf.md5"),
    osm("osm-lithuania","Литва","Lithuania","https://download.geofabrik.de/europe/lithuania/lithuania-latest.osm.pbf","https://download.geofabrik.de/europe/lithuania/","https://download.geofabrik.de/europe/lithuania/lithuania-latest.osm.pbf.md5"),
    osm("osm-latvia","Латвия","Latvia","https://download.geofabrik.de/europe/latvia/latvia-latest.osm.pbf","https://download.geofabrik.de/europe/latvia/","https://download.geofabrik.de/europe/latvia/latvia-latest.osm.pbf.md5"),
    osm("osm-estonia","Эстония","Estonia","https://download.geofabrik.de/europe/estonia/estonia-latest.osm.pbf","https://download.geofabrik.de/europe/estonia/","https://download.geofabrik.de/europe/estonia/estonia-latest.osm.pbf.md5"),
];

pub(super) struct OnlineJobs { jobs:Mutex<HashMap<(String,String),Arc<Job>>>, permit:Arc<Semaphore> }
impl Default for OnlineJobs {fn default()->Self {Self{jobs:Mutex::new(HashMap::new()),permit:Arc::new(Semaphore::new(1))}}}
struct Job { state:Mutex<Value>,cancel:watch::Sender<bool>,created:u64 }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
pub(super) struct Start {dataset_id:String,regional:Option<RegionalRequest>}
#[derive(Clone,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct RegionalRequest { date:String,bbox:[f64;4] }
const MERCATOR_HALF:f64=20_037_508.342789244;
fn regional_dimensions(r:&RegionalRequest)->Result<(u32,u32)>{
    let b=r.date.as_bytes();
    ensure!(b.len()==10&&b[4]==b'-'&&b[7]==b'-'&&b.iter().enumerate().all(|(i,c)|i==4||i==7||c.is_ascii_digit()),"invalid imagery date");
    let year:u32=r.date[0..4].parse()?;let month:u32=r.date[5..7].parse()?;let day:u32=r.date[8..10].parse()?;
    let leap=year%4==0&&(year%100!=0||year%400==0);
    let days=match month{1|3|5|7|8|10|12=>31,4|6|9|11=>30,2 if leap=>29,2=>28,_=>0};
    ensure!(year>=2000&&day>0&&day<=days,"invalid imagery date");
    let [x0,y0,x1,y1]=r.bbox;
    ensure!(r.bbox.iter().all(|v|v.is_finite()&&v.abs()<=MERCATOR_HALF)&&x1>x0&&y1>y0,"invalid regional image bounds");
    // MODIS nominal true color is 250 m at nadir. Avoid pointless resampling up to HD.
    let lat=((y0+y1)/2.0/6378137.0).sinh().atan();
    let ground=lat.cos();
    let raw_width=(x1-x0)*ground/250.0;let raw_height=(y1-y0)*ground/250.0;
    let scale=(raw_width.max(raw_height)/1024.0).max(1.0);
    let width=(raw_width/scale).ceil().clamp(1.0,1024.0) as u32;
    let height=(raw_height/scale).ceil().clamp(1.0,1024.0) as u32;
    Ok((width,height))
}
fn regional_url(r:&RegionalRequest)->Result<reqwest::Url>{
    let (width,height)=regional_dimensions(r)?;
    let mut url=reqwest::Url::parse(GIBS.url)?;
    let bbox=r.bbox.iter().map(|x|x.to_string()).collect::<Vec<_>>().join(",");
    let width=width.to_string();let height=height.to_string();
    url.query_pairs_mut().extend_pairs([("SERVICE","WMS"),("VERSION","1.3.0"),("REQUEST","GetMap"),("LAYERS","MODIS_Terra_CorrectedReflectance_TrueColor"),("STYLES",""),("CRS","EPSG:3857"),("FORMAT","image/tiff"),("TRANSPARENT","TRUE"),("TIME",r.date.as_str()),("BBOX",bbox.as_str()),("WIDTH",width.as_str()),("HEIGHT",height.as_str())]);
    Ok(url)
}
fn verify_regional_metadata(r:&RegionalRequest,meta:&project_upload::DatasetMetadata)->Result<()>{
    let (width,height)=regional_dimensions(r)?;
    let project_upload::DatasetMetadata::Raster{width:w,height:h,bounds_wgs84:b,..}=meta else{anyhow::bail!("regional image is not physical raster")};
    ensure!(*w==u64::from(width)&&*h==u64::from(height),"regional image dimensions differ");
    let lo=crate::tile::project(&[b[0],b[1]])?;let hi=crate::tile::project(&[b[2],b[3]])?;
    let actual=[lo[0],lo[1],hi[0],hi[1]];
    ensure!(actual.iter().zip(r.bbox.iter()).all(|(a,b)|(a-b).abs()<=2.0),"regional image georeference differs");
    Ok(())
}
fn find_dataset(id:&str)->Option<Dataset>{ if id==GIBS.id{Some(GIBS)}else{DATASETS.iter().copied().find(|d|d.id==id)} }
fn snapshot(j:&Job)->Value{j.state.lock().map(|s|s.clone()).unwrap_or_else(|_|json!({"state":"failed","error":"download state unavailable"}))}
fn terminal(v:&Value)->bool{matches!(v["state"].as_str(),Some("complete"|"failed"|"cancelled"))}
fn update(j:&Job,v:Value){if let Ok(mut s)=j.state.lock(){*s=v}}
fn lookup(s:&ProjectStore,key:&str,jid:&str)->std::result::Result<Arc<Job>,ApiError>{
    s.inner.online_jobs.jobs.lock().map_err(|_|invalid())?.get(&(key.to_owned(),jid.to_owned())).cloned().ok_or_else(missing)
}
pub(super) async fn catalog(State(s):State<ProjectStore>,AxPath(key):AxPath<String>)->Reply<Value>{
    require_active(&s,&key).await?;
    let latest={
        let jobs=s.inner.online_jobs.jobs.lock().map_err(|_|invalid())?;
        jobs.iter().filter(|((project,_),_)|project==&key).max_by_key(|(_,j)|j.created).map(|(_,j)|snapshot(j))
    };
    let staged=tokio::task::spawn_blocking(move||staged_extracts(&s,&key)).await.map_err(|e|failed(e.into()))?.map_err(failed)?;
    Ok(Json(json!({"datasets":DATASETS,"regional_imagery":GIBS,"latest":latest,"staged":staged})))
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
    // Automatic redirects stay disabled. The Geofabrik latest alias is
    // resolved explicitly to a same-origin dated path; no proxy or URL input.
    Ok(reqwest::Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none())
        .no_proxy().connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(45))
        .timeout(Duration::from_secs(3600)).user_agent("RustMap-Studio/0.1 (operator-requested geodata import)").build()?)
}
// Geofabrik redirects the latest alias to an immutable dated file.
// Admit exactly one same-host, same-region, six-digit date substitution.
fn geofabrik_dated_url(latest:&reqwest::Url,location:&str)->Result<reqwest::Url>{
    let target=latest.join(location).context("provider redirect rejected")?;
    ensure!(latest.scheme()=="https"&&latest.host_str()==Some("download.geofabrik.de")
        &&target.scheme()=="https"&&target.host_str()==latest.host_str()
        &&target.port_or_known_default()==Some(443)&&target.username().is_empty()
        &&target.password().is_none()&&target.query().is_none()&&target.fragment().is_none(),"provider redirect rejected");
    let prefix=latest.path().strip_suffix("latest.osm.pbf").context("provider redirect rejected")?;
    let date=target.path().strip_prefix(prefix).and_then(|v|v.strip_suffix(".osm.pbf")).context("provider redirect rejected")?;
    ensure!(date.len()==6&&date.bytes().all(|b|b.is_ascii_digit()),"provider redirect rejected");
    Ok(target)
}
async fn geofabrik_response(client:&reqwest::Client,d:Dataset)->Result<(reqwest::Response,String)>{
    let latest=reqwest::Url::parse(d.url)?;
    let response=client.get(latest.clone()).send().await?.error_for_status()?;
    if response.status().is_redirection(){
        let location=response.headers().get(reqwest::header::LOCATION).context("provider redirect rejected")?.to_str().context("provider redirect rejected")?;
        let target=geofabrik_dated_url(&latest,location)?;
        drop(response);
        // Verify the exact dated response, not the mutable latest checksum.
        let expected=checksum(client,&format!("{target}.md5")).await?;
        let response=client.get(target).send().await?.error_for_status()?;
        ensure!(response.status()==reqwest::StatusCode::OK,"provider redirect rejected");
        Ok((response,expected))
    }else{
        ensure!(response.status()==reqwest::StatusCode::OK,"unexpected download response");
        let expected=checksum(client,d.checksum.context("missing checksum address")?).await?;
        Ok((response,expected))
    }
}
async fn checksum(client:&reqwest::Client,url:&str)->Result<String>{
    let mut res=client.get(url).send().await?.error_for_status()?;
    ensure!(res.status()==reqwest::StatusCode::OK,"checksum HTTP response");
    let mut bytes=Vec::new();
    while let Some(chunk)=res.chunk().await?{
        ensure!(bytes.len()+chunk.len()<=1024,"checksum exceeds limit"); bytes.extend_from_slice(&chunk);
    }
    parse_checksum(&bytes)
}
fn parse_checksum(bytes:&[u8])->Result<String>{
    ensure!(bytes.len()<=1024,"checksum exceeds limit");
    let text=std::str::from_utf8(bytes)?;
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
fn parse_staged_name(name:&str)->Option<(Dataset,&str)>{
    let stem=name.strip_suffix(".osm.pbf")?;
    let (id,hash)=stem.rsplit_once('-')?;
    if hash.len()!=64||!hash.bytes().all(|v|v.is_ascii_digit()||matches!(v,b'a'..=b'f')){return None;}
    let d=find_dataset(id)?;
    (d.kind=="osm_pbf").then_some((d,hash))
}
/// Restore durable stage receipts after a server restart. The importer will
/// check SHA-256 against file contents, not assume a filename is proof.
fn staged_extracts(s:&ProjectStore,key:&str)->Result<Vec<Value>>{
    let project=s.project(key,false)?.context("missing project")?;
    let dir=project.join("online-downloads");
    if !exists(&dir)?{return Ok(Vec::new());}
    checked_dir(s.root()?,&dir)?;
    let mut result=Vec::new();
    for entry in fs::read_dir(&dir)?.take(32){
        let e=entry?;
        let name=e.file_name();
        let Some(name)=name.to_str() else{continue};
        let Some((dataset,sha))=parse_staged_name(name) else{continue};
        let md=checked_file(s.root()?,&e.path())?;
        if md.len()==0||md.len()>PBF_LIMIT{continue;}
        result.push(json!({"dataset_id":dataset.id,"path":format!("{key}/online-downloads/{name}"),"sha256":sha,"size_bytes":md.len()}));
    }
    result.sort_by(|a,b|a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(result)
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
async fn run(s:&ProjectStore,key:&str,d:Dataset,regional:Option<RegionalRequest>,jid:&str,j:&Job,rx:&mut watch::Receiver<bool>)->Result<Option<Value>>{
    let client=http_client()?;
    let pbf=d.kind=="osm_pbf";
    let dir=if pbf{Some(staging_dir(s,key)?)}else{None};
    let limit=if let Some(dir)=&dir{remaining(dir)?.min(d.limit_bytes).min(free_budget(dir)?)}else{d.limit_bytes};
    ensure!(limit>0,"disk reserve limit reached");
    let project_dir=s.project(key,false)?.context("missing project")?;
    if d.kind=="raster_zip"||regional.is_some() {
        // Simultaneous input, expanded TIFF, compressed output, independent
        // validation copy and final asset; protect both possible volumes.
        require_disk(&std::env::temp_dir(),192*MIB)?;
        require_disk(&project_dir,project_upload::RASTER_BYTES as u64)?;
    }
    let (mut res,expected)=if pbf{
        let (response,digest)=tokio::select!{_=rx.changed()=>return Ok(None),v=geofabrik_response(&client,d)=>v?};
        (response,Some(digest))
    }else{
        let url=if let Some(r)=regional.as_ref(){regional_url(r)?}else{reqwest::Url::parse(d.url)?};
        (tokio::select!{_=rx.changed()=>return Ok(None),r=client.get(url).send()=>r?}.error_for_status()?,None)
    };
    ensure!(res.status()==reqwest::StatusCode::OK,"unexpected download response");
    if regional.is_some(){ensure!(res.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v|v.to_str().ok()).is_some_and(|v|v.starts_with("image/tiff")),"provider did not return GeoTIFF");}
    let total=res.content_length();
    ensure!(total.is_none_or(|n|n>0&&n<=limit),"download exceeds limit");
    let tmp=if let Some(dir)=&dir{Some(tempfile::NamedTempFile::new_in(dir)?)}else{None};
    let mut writer=if let Some(tmp)=&tmp{Some(tokio::fs::File::from_std(tmp.reopen()?))}else{None};
    let mut bytes=Vec::new(); let mut count=0u64;let mut sha=Sha256::new();let mut md5=Md5::new();
    let mut next_disk_check=0u64;
    loop{
        let chunk=tokio::select!{_=rx.changed()=>return Ok(None),v=res.chunk()=>v?};
        let Some(chunk)=chunk else{break};
        count=count.checked_add(chunk.len() as u64).context("size overflow")?;
        ensure!(count<=limit,"download exceeds limit");
        sha.update(&chunk); if pbf{md5.update(&chunk);}
        if let Some(writer)=&mut writer{
            if count>=next_disk_check {
                require_disk(dir.as_deref().context("missing staging directory")?,chunk.len() as u64+8*MIB)?;
                next_disk_check=count.saturating_add(8*MIB);
            }
            writer.write_all(&chunk).await?;
        }else{bytes.extend_from_slice(&chunk);}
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
    let prepared=if pbf{None}else if let Some(r)=regional.as_ref(){
        update(j,json!({"id":jid,"state":"running","dataset_id":d.id,"stage":"convert","bytes":count,"total_bytes":total}));
        // WMS returns a physical EPSG:3857 GeoTIFF. Re-use the exact normal
        // ingestion validator and verify its dimensions/extent independently.
        let result=tokio::select!{_=rx.changed()=>return Ok(None),v=project_upload::validate(Format::Geotiff,bytes.into())=>v?};
        verify_regional_metadata(r,&result.1)?;
        Some((Format::Geotiff,result))
    }else if d.kind=="raster_zip"{
        ensure!(verified,"curated raster checksum must be verified before extraction");
        require_disk(&std::env::temp_dir(),192*MIB)?;
        let member=match d.id{"earth-shaded-relief"=>"SR_50M.tif","earth-gray-relief"=>"GRAY_50M_SR_W.tif",_=>anyhow::bail!("unknown curated raster")};
        update(j,json!({"id":jid,"state":"running","dataset_id":d.id,"stage":"convert","bytes":count,"total_bytes":total}));
        let result=tokio::select!{_=rx.changed()=>return Ok(None),v=project_upload::prepare_online_raster(&bytes,member)=>v?};
        Some((Format::Geotiff,result))
    }else{
        let normalized=normalize_earth(&bytes)?;
        let result=tokio::select!{_=rx.changed()=>return Ok(None),v=project_upload::validate(Format::Geojson,normalized.into())=>v?};
        Some((Format::Geojson,result))
    };
    {
        let mut state=j.state.lock().map_err(|_|anyhow!("download state lock poisoned"))?;
        if *rx.borrow(){return Ok(None);}
        *state=json!({"id":jid,"state":"publishing","dataset_id":d.id,"stage":"publish","bytes":count,"total_bytes":total});
    }
    let receipt=if let Some((format,(bytes,meta)))=prepared{
        let extension=if format==Format::Geotiff{"tif"}else{"geojson"};
        let name=if let Some(r)=regional.as_ref(){format!("{}-{}.{extension}",d.id,r.date)}else{format!("{}.{extension}",d.id)};
        let path=format.asset_path(&name,&bytes);
        let store=s.clone(); let key=key.to_owned();
        tokio::task::spawn_blocking(move||{
            let p=store.project(&key,false)?.context("missing project")?;
            require_disk(&p,bytes.len() as u64)?;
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
            require_disk(&dir,0)?;
            let target=dir.join(&file_name);
            // Never replace an existing extract (or accept an unverified one).
            tmp.persist_noclobber(&target).map_err(|_|anyhow!("staged extract already exists or could not be published"))?;
            Ok::<Value,anyhow::Error>(json!({"kind":"osm_pbf","path":format!("{key}/online-downloads/{file_name}"),"size_bytes":count}))
        }).await??
    };
    Ok(Some(json!({"dataset":d,"receipt":receipt,"sha256":actual_sha,"checksum_verified":verified,"regional":regional})))
}
pub(super) async fn start(State(s):State<ProjectStore>,AxPath(key):AxPath<String>,Json(req):Json<Start>)->Reply<Value>{
    require_active(&s,&key).await?;
    let d=find_dataset(&req.dataset_id).ok_or_else(invalid)?;
    let regional=req.regional;
    if (d.id==GIBS.id)!=regional.is_some()||regional.as_ref().is_some_and(|r|regional_dimensions(r).is_err()){return Err(invalid());}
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
        let result=run(&s,&key,d,regional,&jid,&job,&mut rx).await;
        let v=match result{
            Ok(Some(result))=>json!({"id":jid,"dataset_id":d.id,"state":"complete","result":result}),
            Ok(None)=>json!({"id":jid,"dataset_id":d.id,"state":"cancelled"}),
            Err(e)=>{
                // Do not expose local host paths or opaque upstream diagnostics.
                let msg=e.to_string();
                let code=if msg.contains("provider redirect rejected"){"provider_redirect_rejected"}else if msg.contains("checksum")||msg.contains("SHA-256"){"checksum_failed"}else if msg.contains("limit")||msg.contains("quota"){"resource_limit"}else if msg.contains("already exists"){"already_staged"}else if e.downcast_ref::<reqwest::Error>().is_some(){"provider_unavailable"}else{"invalid_dataset_or_storage"};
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
            assert!(d.url.starts_with("https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/")||d.url.starts_with("https://download.geofabrik.de/")||d.url.starts_with("https://naturalearth.s3.amazonaws.com/50m_raster/"));
            assert!(d.limit_bytes<=PBF_LIMIT);
            if d.kind=="osm_pbf"{assert_eq!(d.checksum.unwrap(),format!("{}.md5",d.url));}
            if d.kind=="raster_zip"{assert_eq!(d.checksum.unwrap().len(),64);assert!(d.limit_bytes<=16*1024*1024);}
        }
        assert!(serde_json::from_value::<Start>(json!({"dataset_id":"osm-monaco","url":"https://localhost"})).is_err());
    }
    #[test] fn regional_gibs_only_fixed_layer_and_valid_bounds(){
        let r=RegionalRequest{date:"2025-08-01".into(),bbox:[5_000_000.,5_300_000.,5_100_000.,5_400_000.]};
        let url=regional_url(&r).unwrap();
        assert_eq!(url.host_str(),Some("gibs.earthdata.nasa.gov"));
        let q=url.query_pairs().collect::<HashMap<_,_>>();
        assert_eq!(q["LAYERS"],"MODIS_Terra_CorrectedReflectance_TrueColor");assert_eq!(q["CRS"],"EPSG:3857");assert_eq!(q["FORMAT"],"image/tiff");
        assert!(regional_dimensions(&r).unwrap().0<=1024);
        for date in ["2025-02-29","2025-01-00","2025-13-01","2025-08-01&URL=http://localhost"]{
            assert!(regional_url(&RegionalRequest{date:date.into(),bbox:r.bbox}).is_err());
        }
        assert!(regional_url(&RegionalRequest{date:r.date.clone(),bbox:[0.,0.,-1.,1.]}).is_err());
        assert!(serde_json::from_value::<Start>(json!({"dataset_id":GIBS.id,"regional":{"date":"2025-08-01","bbox":r.bbox,"url":"https://localhost"}})).is_err());
    }
    #[test] fn only_exact_geofabrik_dated_redirect_is_allowed(){
        let url=reqwest::Url::parse(find_dataset("osm-monaco").unwrap().url).unwrap();
        let path="/europe/monaco/monaco-261229.osm.pbf";
        for valid in [path,"monaco-261229.osm.pbf","https://download.geofabrik.de/europe/monaco/monaco-261229.osm.pbf"]{
            assert_eq!(geofabrik_dated_url(&url,valid).unwrap().path(),path);
        }
        for bad in ["https://127.0.0.1/europe/monaco/monaco-261229.osm.pbf","http://download.geofabrik.de/europe/monaco/monaco-261229.osm.pbf","https://download.geofabrik.de:444/europe/monaco/monaco-261229.osm.pbf","https://a@download.geofabrik.de/europe/monaco/monaco-261229.osm.pbf","/europe/monaco/monaco-261229.osm.pbf?x=1","/europe/monaco/monaco-261229.osm.pbf#x","/europe/monaco/monaco-latest.osm.pbf","/europe/monaco/monaco-261229.osm.pbf.md5","/europe/france/france-261229.osm.pbf","/europe/monaco/monaco-26122.osm.pbf","/europe/monaco/monaco-26a229.osm.pbf","/europe/monaco/monaco-261229%2eosm.pbf"]{
            assert!(geofabrik_dated_url(&url,bad).is_err(),"{bad}");
        }
    }
    #[test] fn reserve_is_bounded_and_reports_free_bytes(){
        assert!((128*MIB..=65536*MIB).contains(&reserve_bytes()));
        let tmp=tempfile::tempdir().unwrap();
        #[cfg(any(unix,windows))]
        assert!(available_bytes(tmp.path()).is_ok());
        assert!(require_disk(tmp.path(),u64::MAX).is_err());
    }
    #[test] fn stage_receipt_and_digest_parser(){
        let sha="abcdef0123456789".repeat(4);
        let valid=format!("osm-monaco-{sha}.osm.pbf");
        assert_eq!(parse_staged_name(&valid).unwrap().1,sha);
        assert!(parse_staged_name(&format!("earth-lakes-{sha}.osm.pbf")).is_none());
        assert!(parse_staged_name(&format!("../osm-monaco-{sha}.osm.pbf")).is_none());
        assert!(parse_staged_name("osm-monaco-unsafe.osm.pbf").is_none());
        let md5="ABCDEF0123456789".repeat(2);
        assert_eq!(parse_checksum(format!("{md5}  monaco.osm.pbf\n").as_bytes()).unwrap(),md5.to_lowercase());
        for malformed in ["<!DOCTYPE html>", "1234", "https://127.0.0.1/"]{assert!(parse_checksum(malformed.as_bytes()).is_err());}
        assert!(parse_checksum(&vec![b'a';1025]).is_err());
    }
    #[test] fn unknown_provider_targets_are_not_resolved(){
        for value in ["https://127.0.0.1/", "http://169.254.169.254/", "../osm-monaco", "file:///etc/passwd","osm-monaco?url=http://localhost"]{
            assert!(find_dataset(value).is_none());
        }
    }
    #[tokio::test] async fn earth_geojson_flows_through_native_validator(){
        let doc=br#"{"type":"FeatureCollection","crs":{"type":"name","properties":{"name":"urn:ogc:def:crs:OGC:1.3:CRS84"}},"features":[{"type":"Feature","properties":{"name":"Coast"},"geometry":{"type":"LineString","coordinates":[[1,2],[3,4]]}}]}"#;
        let normalized=normalize_earth(doc).unwrap();
        let (bytes,meta)=project_upload::validate(Format::Geojson,normalized.into()).await.unwrap();
        let metadata=serde_json::to_value(meta).unwrap();
        assert_eq!(metadata["kind"],"vector");
        assert_eq!(metadata["feature_count"],1);
        assert!(Format::Geojson.asset_path("earth-coastline.geojson",&bytes).starts_with("data/uploads/earth-coastline-"));
    }
    #[test] fn only_explicit_crs84_is_removed(){
        let data=br#"{"type":"FeatureCollection","crs":{"type":"name","properties":{"name":"urn:ogc:def:crs:OGC:1.3:CRS84"}},"features":[]}"#;
        assert!(serde_json::from_slice::<Value>(&normalize_earth(data).unwrap()).unwrap().get("crs").is_none());
        assert!(normalize_earth(br#"{"crs":{"type":"name","properties":{"name":"EPSG:3857"}}}"#).is_err());
    }
}
