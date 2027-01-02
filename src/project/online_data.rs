//! Explicit, bounded download of reviewed public geodata. No caller-supplied URLs,
//! credentials, arbitrary redirects, file names, or automatic database replacement.
use super::*;
use md5::Md5;
use sha2::{Digest,Sha256};
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::{Duration,Instant};
use std::sync::OnceLock;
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
const GIBS_AQUA:Dataset=Dataset{id:"nasa-gibs-modis-aqua",title_ru:"NASA MODIS Aqua · цветной снимок",title_en:"NASA MODIS Aqua · true color",attribution:"Imagery provided by NASA GIBS, ESDIS; Aqua MODIS true color",..GIBS};
const GIBS_NOAA20:Dataset=Dataset{id:"nasa-gibs-viirs-noaa20",title_ru:"NASA VIIRS NOAA-20 · цветной снимок",title_en:"NASA VIIRS NOAA-20 · true color",attribution:"Imagery provided by NASA GIBS, ESDIS; NOAA-20 VIIRS true color",..GIBS};
const GIBS_NOAA21:Dataset=Dataset{id:"nasa-gibs-viirs-noaa21",title_ru:"NASA VIIRS NOAA-21 · цветной снимок",title_en:"NASA VIIRS NOAA-21 · true color",attribution:"Imagery provided by NASA GIBS, ESDIS; NOAA-21 VIIRS true color",..GIBS};
const GIBS_LAYERS:&[(Dataset,&str,u32)]=&[
    (GIBS_AQUA,"MODIS_Aqua_CorrectedReflectance_TrueColor",250),
    (GIBS,"MODIS_Terra_CorrectedReflectance_TrueColor",250),
    (GIBS_NOAA20,"VIIRS_NOAA20_CorrectedReflectance_TrueColor",375),
    (GIBS_NOAA21,"VIIRS_NOAA21_CorrectedReflectance_TrueColor",375),
];
fn gibs_layer(id:&str)->Option<(Dataset,&'static str,u32)>{GIBS_LAYERS.iter().copied().find(|(d,_,_)|d.id==id)}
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
fn date_parts(date:&str)->Option<(u32,u32,u32)>{
    let b=date.as_bytes();if b.len()!=10||b[4]!=b'-'||b[7]!=b'-'||!b.iter().enumerate().all(|(i,c)|i==4||i==7||c.is_ascii_digit()){return None;}
    let y=date[0..4].parse().ok()?;let m=date[5..7].parse().ok()?;let d=date[8..10].parse().ok()?;
    (y>=2000&&d>0&&d<=days_in_month(y,m)).then_some((y,m,d))
}
fn days_in_month(y:u32,m:u32)->u32{match m{1|3|5|7|8|10|12=>31,4|6|9|11=>30,2 if y%4==0&&(y%100!=0||y%400==0)=>29,2=>28,_=>0}}
fn previous_day(date:&str)->Option<String>{let(y,m,d)=date_parts(date)?;let(y,m,d)=if d>1{(y,m,d-1)}else if m>1{(y,m-1,days_in_month(y,m-1))}else{(y.checked_sub(1)?,12,31)};(y>=2000).then(||format!("{y:04}-{m:02}-{d:02}"))}
const MAX_RECENT_DATES:usize=60;
const CAPABILITIES_BYTES:usize=8*1024*1024;
#[derive(Clone,Serialize,Debug)]
struct DateRange{start:String,end:String}
#[derive(Clone,Serialize)]
struct ImageryAvailability{dataset:Dataset,nominal_m:u32,latest:String,dates:Vec<String>,ranges:Vec<DateRange>}
fn parse_availability(xml:&str)->Result<Vec<ImageryAvailability>>{
    ensure!(xml.len()<=CAPABILITIES_BYTES,"imagery capabilities exceeds limit");
    let doc=roxmltree::Document::parse(xml).context("invalid NASA imagery capabilities")?;
    let mut results=Vec::new();
    for (dataset,layer,nominal_m) in GIBS_LAYERS.iter().copied(){
        let Some(node)=doc.descendants().find(|n|n.has_tag_name("Layer")&&n.children().any(|c|c.has_tag_name("Name")&&c.text()==Some(layer))) else{continue};
        let Some(dim)=node.children().find(|n|n.has_tag_name("Dimension")&&n.attribute("name")==Some("time")) else{continue};
        let mut ranges=Vec::new();
        for period in dim.text().unwrap_or("").split(',').map(str::trim).take(512){
            let fields=period.split('/').collect::<Vec<_>>();
            let (start,end)=match fields.as_slice(){[a,b,"P1D"] if date_parts(a).is_some()&&date_parts(b).is_some()&&a<=b=>(*a,*b),[a] if date_parts(a).is_some()=>(*a,*a),_=>continue};
            ranges.push(DateRange{start:start.to_owned(),end:end.to_owned()});
        }
        ranges.sort_by(|a,b|b.end.cmp(&a.end));
        let mut dates=std::collections::BTreeSet::new();
        for range in &ranges{
            let mut day=range.end.clone();
            // Collect only a bounded recent window per interval, never expand decades.
            for _ in 0..MAX_RECENT_DATES{if day<range.start{break;}dates.insert(day.clone());let Some(prev)=previous_day(&day) else{break};day=prev;}
        }
        let dates=dates.into_iter().rev().take(MAX_RECENT_DATES).collect::<Vec<_>>();
        if let Some(latest)=dates.first().cloned(){results.push(ImageryAvailability{dataset,nominal_m,latest,dates,ranges});}
    }
    ensure!(!results.is_empty(),"NASA daily imagery dates absent");
    // Newest actual advertised day, then finer native imagery, then catalog order.
    results.sort_by(|a,b|b.latest.cmp(&a.latest).then(a.nominal_m.cmp(&b.nominal_m)));
    Ok(results)
}
static IMAGERY_DATES:OnceLock<tokio::sync::Mutex<Option<(Instant,Vec<ImageryAvailability>)>>>=OnceLock::new();
async fn imagery_availability()->Result<Vec<ImageryAvailability>>{
    let mut cache=IMAGERY_DATES.get_or_init(||tokio::sync::Mutex::new(None)).lock().await;
    if let Some((at,data))=cache.as_ref(){if at.elapsed()<Duration::from_secs(600){return Ok(data.clone());}}
    let client=nasa_http_client()?;let mut url=reqwest::Url::parse(GIBS.url)?;
    url.query_pairs_mut().extend_pairs([("SERVICE","WMS"),("VERSION","1.3.0"),("REQUEST","GetCapabilities")]);
    let data=tokio::time::timeout(Duration::from_secs(40),async{
        let mut response=client.get(url).send().await?.error_for_status()?;
        ensure!(response.status()==reqwest::StatusCode::OK,"NASA capabilities response not OK");
        let mut bytes=Vec::new();while let Some(chunk)=response.chunk().await?{ensure!(bytes.len()+chunk.len()<=CAPABILITIES_BYTES,"imagery capabilities exceeds limit");bytes.extend_from_slice(&chunk);}
        parse_availability(std::str::from_utf8(&bytes)?)
    }).await??;
    *cache=Some((Instant::now(),data.clone()));Ok(data)
}
pub(super) async fn imagery_dates(State(s):State<ProjectStore>,AxPath(key):AxPath<String>)->Reply<Value>{
    require_active(&s,&key).await?;
    let sources=imagery_availability().await.map_err(|e|{let code=if let Some(http)=e.downcast_ref::<reqwest::Error>(){if http.is_timeout(){"timeout"}else if http.is_connect(){"connect_or_tls"}else if http.is_status(){"provider_http"}else{"provider_transport"}}else{"invalid_catalog_or_configuration"};tracing::warn!(error_code=code,"NASA imagery date catalog unavailable");ApiError(StatusCode::SERVICE_UNAVAILABLE,"NASA imagery dates unavailable")})?;
    Ok(Json(json!({"sources":sources})))
}
fn regional_grid(r:&RegionalRequest,nominal_m:u32)->Result<(u32,u32,[f64;4])>{
    ensure!(date_parts(&r.date).is_some(),"invalid imagery date");
    let [x0,y0,x1,y1]=r.bbox;
    ensure!(r.bbox.iter().all(|v|v.is_finite()&&v.abs()<=MERCATOR_HALF)&&x1>x0&&y1>y0,"invalid regional image bounds");
    let lat=((y0+y1)/2.0/6378137.0).sinh().atan();let ground=lat.cos();
    let raw_width=(x1-x0)*ground/f64::from(nominal_m);let raw_height=(y1-y0)*ground/f64::from(nominal_m);
    let scale=(raw_width.max(raw_height)/1024.0).max(1.0);
    let w=(raw_width/scale).ceil().clamp(1.0,1024.0) as u32;let h=(raw_height/scale).ceil().clamp(1.0,1024.0) as u32;
    // GIBS WMS enforces square projected pixels and silently pads a mismatched
    // aspect ratio. Compute that grid explicitly; keep the entire requested extent.
    let pixel=((x1-x0)/f64::from(w)).max((y1-y0)/f64::from(h));
    let axis=|lo:f64,hi:f64,n:u32|->Result<(f64,f64)>{let span=pixel*f64::from(n);ensure!(span<=2.0*MERCATOR_HALF+1e-6,"regional padded extent outside world");let min=((lo+hi-span)/2.0).clamp(-MERCATOR_HALF,(MERCATOR_HALF-span).max(-MERCATOR_HALF));Ok((min,min+span))};
    let (a,c)=axis(x0,x1,w)?;let (b,d)=axis(y0,y1,h)?;
    Ok((w,h,[a,b,c,d]))
}
fn regional_url(r:&RegionalRequest,dataset:Dataset)->Result<reqwest::Url>{
    let (_,layer,nominal)=gibs_layer(dataset.id).context("invalid NASA source")?;
    let (width,height,grid)=regional_grid(r,nominal)?;
    let mut url=reqwest::Url::parse(GIBS.url)?;
    let bbox=grid.iter().map(|x|x.to_string()).collect::<Vec<_>>().join(",");
    let width=width.to_string();let height=height.to_string();
    url.query_pairs_mut().extend_pairs([("SERVICE","WMS"),("VERSION","1.3.0"),("REQUEST","GetMap"),("LAYERS",layer),("STYLES",""),("CRS","EPSG:3857"),("FORMAT","image/tiff"),("TRANSPARENT","TRUE"),("TIME",r.date.as_str()),("BBOX",bbox.as_str()),("WIDTH",width.as_str()),("HEIGHT",height.as_str())]);
    Ok(url)
}
fn verify_regional_metadata(r:&RegionalRequest,dataset:Dataset,meta:&project_upload::DatasetMetadata)->Result<()>{
    let (_,_,nominal)=gibs_layer(dataset.id).context("invalid NASA source")?;let (width,height,expected)=regional_grid(r,nominal)?;
    let project_upload::DatasetMetadata::Raster{width:w,height:h,bounds_wgs84:b,..}=meta else{anyhow::bail!("regional image is not physical raster")};
    ensure!(*w==u64::from(width)&&*h==u64::from(height),"regional image dimensions differ");
    let lo=crate::tile::project(&[b[0],b[1]])?;let hi=crate::tile::project(&[b[2],b[3]])?;let actual=[lo[0],lo[1],hi[0],hi[1]];
    ensure!(actual.iter().zip(expected.iter()).all(|(a,b)|(a-b).abs()<=2.0),"regional image georeference differs");
    ensure!(actual[0]<=r.bbox[0]+2.0&&actual[1]<=r.bbox[1]+2.0&&actual[2]>=r.bbox[2]-2.0&&actual[3]>=r.bbox[3]-2.0,"regional image does not cover viewport");
    Ok(())
}
async fn verify_regional_content(bytes:&[u8],r:&RegionalRequest,dataset:Dataset)->Result<()>{
    let (_,_,nominal)=gibs_layer(dataset.id).context("invalid NASA source")?;let (_,_,grid)=regional_grid(r,nominal)?;
    let temp=tempfile::tempdir()?;let path=temp.path().join("imagery.tif");tokio::fs::write(&path,bytes).await?;
    let png=crate::sources::raster_tile_uncached(&path,grid,64,None).await?;
    let image=image::load_from_memory(&png)?.to_rgba8();
    ensure!(image.pixels().any(|p|p[3]>0&&(p[0]>0||p[1]>0||p[2]>0)),"NASA imagery empty for requested area/date");Ok(())
}
fn find_dataset(id:&str)->Option<Dataset>{gibs_layer(id).map(|(d,_,_)|d).or_else(||DATASETS.iter().copied().find(|d|d.id==id))}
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
// A deployment may explicitly configure an HTTPS proxy for the fixed NASA origin.
// This is operator environment configuration, never a request parameter, and
// all other curated data remain direct HTTPS with redirects disabled.
fn nasa_http_client()->Result<reqwest::Client>{
    let mut builder=reqwest::Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none()).no_proxy()
        .connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(45)).timeout(Duration::from_secs(90))
        .user_agent("RustMap-Studio/0.1 (operator-requested NASA imagery)");
    if let Ok(value)=std::env::var("MAP_NASA_HTTPS_PROXY"){if !value.is_empty(){let parsed=reqwest::Url::parse(&value).context("invalid NASA proxy configuration")?;ensure!(matches!(parsed.scheme(),"http"|"https")&&parsed.host_str().is_some()&&parsed.username().is_empty()&&parsed.password().is_none()&&parsed.query().is_none()&&parsed.fragment().is_none(),"invalid NASA proxy configuration");builder=builder.proxy(reqwest::Proxy::https(parsed)?);}}
    // Explicit operator CA for enterprise HTTPS proxies; TLS verification stays on.
    if let Ok(path)=std::env::var("MAP_NASA_CA_BUNDLE"){if !path.is_empty(){let meta=fs::metadata(&path).context("NASA CA bundle unavailable")?;ensure!(meta.is_file()&&meta.len()<=1024*1024,"NASA CA bundle exceeds limit");let bytes=fs::read(path).context("NASA CA bundle unavailable")?;for cert in reqwest::Certificate::from_pem_bundle(&bytes).context("invalid NASA CA bundle")?{builder=builder.add_root_certificate(cert);}}}
    Ok(builder.build()?)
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
    let client=if regional.is_some(){nasa_http_client()?}else{http_client()?};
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
        let url=if let Some(r)=regional.as_ref(){
            let availability=tokio::select!{_=rx.changed()=>return Ok(None),v=imagery_availability()=>v?};
            ensure!(availability.iter().any(|a|a.dataset.id==d.id&&a.ranges.iter().any(|range|range.start<=r.date&&r.date<=range.end)),"NASA imagery date unavailable");
            regional_url(r,d)?}else{reqwest::Url::parse(d.url)?};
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
        verify_regional_metadata(r,d,&result.1)?;
        tokio::select!{_=rx.changed()=>return Ok(None),v=verify_regional_content(&result.0,r,d)=>v?};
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
    if (d.kind=="regional_geotiff")!=regional.is_some()||regional.as_ref().is_some_and(|r|regional_url(r,d).is_err()){return Err(invalid());}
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
                let code=if msg.contains("NASA imagery date unavailable"){"imagery_date_unavailable"}else if msg.contains("NASA imagery empty"){"imagery_empty"}else if msg.contains("regional image georeference")||msg.contains("regional image dimensions")||msg.contains("regional image does not cover"){"imagery_georeference"}else if msg.contains("NASA imagery dates absent")||msg.contains("imagery capabilities"){"imagery_catalog_unavailable"}else if msg.contains("provider did not return GeoTIFF"){"imagery_format"}else if msg.contains("provider redirect rejected"){"provider_redirect_rejected"}else if msg.contains("checksum")||msg.contains("SHA-256"){"checksum_failed"}else if msg.contains("limit")||msg.contains("quota"){"resource_limit"}else if msg.contains("already exists"){"already_staged"}else if e.downcast_ref::<reqwest::Error>().is_some(){"provider_unavailable"}else{"invalid_dataset_or_storage"};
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
        let url=regional_url(&r,GIBS).unwrap();
        assert_eq!(url.host_str(),Some("gibs.earthdata.nasa.gov"));
        let q=url.query_pairs().collect::<HashMap<_,_>>();
        assert_eq!(q["LAYERS"],"MODIS_Terra_CorrectedReflectance_TrueColor");assert_eq!(q["CRS"],"EPSG:3857");assert_eq!(q["FORMAT"],"image/tiff");
        assert!(regional_grid(&r,250).unwrap().0<=1024);
        for date in ["2025-02-29","2025-01-00","2025-13-01","2025-08-01&URL=http://localhost"]{
            assert!(regional_url(&RegionalRequest{date:date.into(),bbox:r.bbox},GIBS).is_err());
        }
        assert!(regional_url(&RegionalRequest{date:r.date.clone(),bbox:[0.,0.,-1.,1.]},GIBS).is_err());
        assert!(serde_json::from_value::<Start>(json!({"dataset_id":GIBS.id,"regional":{"date":"2025-08-01","bbox":r.bbox,"url":"https://localhost"}})).is_err());
    }
    #[test] fn nasa_dates_exclude_gaps_and_choose_latest(){
        let xml=r#"<WMS_Capabilities xmlns="http://www.opengis.net/wms"><Layer>
          <Layer><Name>MODIS_Terra_CorrectedReflectance_TrueColor</Name><Dimension name="time" default="2026-12-02">2026-11-01/2026-11-28/P1D,2026-12-01/2026-12-02/P1D</Dimension></Layer>
          <Layer><Name>MODIS_Aqua_CorrectedReflectance_TrueColor</Name><Dimension name="time">2027-01-01/2027-01-02/P1D</Dimension></Layer>
          <Layer><Name>VIIRS_NOAA20_CorrectedReflectance_TrueColor</Name><Dimension name="time">2027-01-02</Dimension></Layer>
          <Layer><Name>untrusted</Name><Dimension name="time">2099-01-01</Dimension></Layer>
        </Layer></WMS_Capabilities>"#;
        let r=parse_availability(xml).unwrap();assert_eq!(r.len(),3);assert_eq!(r[0].dataset.id,GIBS_AQUA.id);assert_eq!(r[0].latest,"2027-01-02");
        let terra=r.iter().find(|a|a.dataset.id==GIBS.id).unwrap();assert_eq!(terra.dates[0],"2026-12-02");assert!(!terra.dates.contains(&"2026-11-30".to_owned()));
        assert_eq!(previous_day("2024-03-01").as_deref(),Some("2024-02-29"));assert_eq!(previous_day("2025-03-01").as_deref(),Some("2025-02-28"));
        assert!(parse_availability("<bad/>").is_err());
    }
    #[test] fn nasa_grid_covers_uneven_viewport_and_preserves_square_pixels(){
        let r=RegionalRequest{date:"2027-01-02".into(),bbox:[5285576.603888092,5306922.933928509,5291500.473580194,5311700.248196333]};
        for (d,layer,nominal) in GIBS_LAYERS.iter().copied(){let(w,h,b)=regional_grid(&r,nominal).unwrap();assert!(b[0]<=r.bbox[0]&&b[1]<=r.bbox[1]&&b[2]>=r.bbox[2]&&b[3]>=r.bbox[3]);assert!(((b[2]-b[0])/f64::from(w)-(b[3]-b[1])/f64::from(h)).abs()<1e-8);let url=regional_url(&r,d).unwrap();assert_eq!(url.query_pairs().find(|(k,_)|k=="LAYERS").unwrap().1,layer);}
        let small=RegionalRequest{date:r.date,bbox:[0.,0.,1.,0.1]};let(w,h,b)=regional_grid(&small,250).unwrap();assert_eq!((w,h),(1,1));assert!((b[3]-b[1]-1.).abs()<1e-8);
    }
    #[tokio::test] async fn nasa_real_recorded_response_roundtrip(){
        // Optional locally captured public NASA API response plus GeoTIFF.
        // Not required by offline tests; CI additionally exercises live HTTP.
        let Ok(dir)=std::env::var("RUSTMAP_NASA_TEST_FIXTURES") else {return};let dir=PathBuf::from(dir);
        let catalog=parse_availability(&fs::read_to_string(dir.join("capabilities.xml")).unwrap()).unwrap();assert!(!catalog.is_empty());
        let r:RegionalRequest=serde_json::from_slice(&fs::read(dir.join("request.json")).unwrap()).unwrap();let bytes=fs::read(dir.join("image.tif")).unwrap();
        let result=project_upload::validate(Format::Geotiff,bytes.into()).await.unwrap();verify_regional_metadata(&r,GIBS_AQUA,&result.1).unwrap();verify_regional_content(&result.0,&r,GIBS_AQUA).await.unwrap();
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
