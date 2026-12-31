//! Manual place search through Nominatim and Photon. No client-controlled upstream URLs.
use axum::{extract::{DefaultBodyLimit,State},http::{header,StatusCode},response::{IntoResponse,Response},routing::{get,post},Json,Router};
use lru::LruCache;
use reqwest::{Client,Url};
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::{fs::{File,OpenOptions},path::Path,net::{IpAddr,SocketAddr},num::NonZeroUsize,sync::Arc,time::{Duration,Instant}};
use tokio::sync::Mutex;

const LIMIT:usize=8;
const MAX_RESPONSE:usize=128*1024;
const TTL:Duration=Duration::from_secs(3600);
const GAP:Duration=Duration::from_secs(1);
const PUBLIC_GAP:Duration=Duration::from_millis(1100);
const PUBLIC_TTL:Duration=Duration::from_secs(86400);
const PUBLIC_ENDPOINT:&str="https://nominatim.openstreetmap.org/search";
const PHOTON_ENDPOINT:&str="https://photon.komoot.io/api/";
const PHOTON_GAP:Duration=Duration::from_secs(60);
const PUBLIC_POLICY:&str="https://operations.osmfoundation.org/policies/nominatim/";
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Mode{Custom,Public,PhotonDemo}
impl Mode{
    fn name(self)->&'static str{match self{Self::Custom=>"custom",Self::Public|Self::PhotonDemo=>"public"}}
    fn gap(self)->Duration{match self{Self::Custom=>GAP,Self::Public=>PUBLIC_GAP,Self::PhotonDemo=>PHOTON_GAP}}
    fn ttl(self)->Duration{match self{Self::Custom=>TTL,Self::Public|Self::PhotonDemo=>PUBLIC_TTL}}
    fn cache_capacity(self)->usize{match self{Self::Custom=>256,Self::Public|Self::PhotonDemo=>1024}}
}
struct LookupError{status:StatusCode,retry_after:Option<u64>}
impl From<StatusCode> for LookupError{fn from(status:StatusCode)->Self{Self{status,retry_after:None}}}
fn throttled(wait:Duration)->LookupError{
    LookupError{status:StatusCode::TOO_MANY_REQUESTS,retry_after:Some(wait.as_secs().saturating_add(u64::from(wait.subsec_nanos()!=0)).max(1))}
}
/// Exclusive, lifetime-held local lease for all renderer processes sharing one
/// project store. No raw search text is written to it. Never remove the lock
/// file while a renderer is alive. Different machines/stores are not a shared
/// limiter; the operator must run only one public instance for the application.
struct PublicLease(File);
impl Drop for PublicLease{fn drop(&mut self){let _=self.0.unlock();}}
impl PublicLease{
    fn acquire(root:&Path)->Option<Self>{Self::acquire_named(root,".nominatim-public.lock")}
    fn acquire_named(root:&Path,name:&str)->Option<Self>{
        if !root.is_absolute()||!std::fs::symlink_metadata(root).ok()?.is_dir(){return None}
        let path=root.join(name);
        if let Ok(meta)=std::fs::symlink_metadata(&path){if !meta.is_file()||meta.file_type().is_symlink(){return None}}
        let mut options=OpenOptions::new();options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;options.mode(0o600).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK);}
        let lock=options.open(path).ok()?;
        if !lock.metadata().ok()?.is_file(){return None}
        lock.try_lock().ok()?;
        Some(Self(lock))
    }
    fn photon_quota(&self)->Result<(),LookupError> {
        use std::time::{SystemTime,UNIX_EPOCH};
        let now=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.as_secs();
        self.photon_quota_at(now).unwrap_or_else(||Err(StatusCode::SERVICE_UNAVAILABLE.into()))
    }
    fn photon_quota_at(&self,now:u64)->Option<Result<(),LookupError>> {
        use std::io::{Read,Seek,SeekFrom,Write};
        let mut file=&self.0;
        file.seek(SeekFrom::Start(0)).ok()?;
        let mut raw=String::new();
        (&mut file).take(128).read_to_string(&mut raw).ok()?;
        let (start,count)=if raw.is_empty(){(now,0u32)}else{
            let parts:Vec<&str>=raw.split_whitespace().collect();
            if parts.len()!=3{return None}
            let start:u64=parts[0].parse().ok()?;let count:u32=parts[1].parse().ok()?;let last:u64=parts[2].parse().ok()?;
            if start>last||last>now||count>10{return None}
            if now-last<60{return Some(Err(throttled(Duration::from_secs(60-(now-last)))))}
            if now-start>=86400{(now,0)}else{(start,count)}
        };
        if count>=10{return Some(Err(throttled(Duration::from_secs(86400-(now-start)))))}
        file.seek(SeekFrom::Start(0)).ok()?;
        write!(file,"{} {} {}",start,count+1,now).ok()?;
        let len=file.stream_position().ok()?;file.set_len(len).ok()?;file.sync_data().ok()?;
        Some(Ok(()))
    }
}


#[derive(Clone,Debug,Serialize,PartialEq)]
struct Place {name:String,lat:f64,lon:f64,bbox:Option<[f64;4]>}
#[derive(Deserialize)]
struct Upstream {display_name:String,lat:String,lon:String,boundingbox:Option<[String;4]>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {query:String,language:String,provider:Option<Provider>}
#[derive(Serialize)]
struct Results {results:Vec<Place>,attribution:&'static str}
type CacheKey=[u8;32];
struct Gate {last:Option<Instant>,backoff:Option<Instant>,cache:LruCache<CacheKey,(Instant,Vec<Place>)>}
struct Service {endpoint:Url,mode:Mode,provider:Provider,client:Client,gate:Mutex<Gate>,_public_lease:Option<PublicLease>}
#[derive(Clone)]
struct Shared{service:Option<Arc<Service>>,photon:Option<Arc<Service>>,reason:&'static str}


fn acceptable_ip(ip:IpAddr)->bool{
    match ip {
        IpAddr::V4(v)=>!v.is_unspecified()&&!v.is_link_local()&&!v.is_multicast()&&!v.is_broadcast()&&v.octets()!=[100,100,100,200]&&v.octets()[0]!=0,
        IpAddr::V6(v)=>v.to_ipv4_mapped().map_or_else(||!v.is_unspecified()&&!v.is_unicast_link_local()&&!v.is_multicast()&&v.segments()!=[0xfd00,0x0ec2,0,0,0,0,0,0x0254],|v|acceptable_ip(IpAddr::V4(v))),
    }
}
fn local(ip:IpAddr)->bool{match ip{IpAddr::V4(v)=>v.is_loopback()||v.is_private(),IpAddr::V6(v)=>v.to_ipv4_mapped().map_or(v.is_loopback()||v.is_unique_local(),|v|local(IpAddr::V4(v)))}}
#[derive(Clone,Copy,Debug,Eq,PartialEq,Deserialize)]
#[serde(rename_all="lowercase")]
enum Provider{Nominatim,Photon}
fn endpoint(raw:&str)->Option<Url>{custom_endpoint(raw,Provider::Nominatim)}
fn custom_endpoint(raw:&str,provider:Provider)->Option<Url>{
    if raw.len()>1024||raw.chars().any(|c|c.is_control()||c.is_whitespace())||raw.split("://").nth(1)?.split('/').next()?.contains('@'){return None}
    let u=Url::parse(raw).ok()?;
    let host=u.host_str()?.to_ascii_lowercase();
    if host.ends_with('.') {return None}
    // Public OSMF service is intentionally not an option of this generic product.
    if host=="nominatim.openstreetmap.org"||host.ends_with(".nominatim.openstreetmap.org")||host=="nominatim.osm.org"||host.ends_with(".nominatim.osm.org"){return None}
    if host=="photon.komoot.io"||host.ends_with(".photon.komoot.io")||host=="photon.komoot.de"||host.ends_with(".photon.komoot.de"){return None}
    let path_ok=match provider{Provider::Nominatim=>u.path().ends_with("/search"),Provider::Photon=>u.path().trim_end_matches('/').ends_with("/api")};
    if !matches!(u.scheme(),"https"|"http")||!u.username().is_empty()||u.password().is_some()||u.query().is_some()||u.fragment().is_some()||!path_ok||u.port_or_known_default()==Some(0){return None}
    Some(u)
}
/// Configuration only: no DNS or HTTP requests. An explicit custom endpoint
/// takes priority; the official endpoint is selected only by an exact opt-in.
fn select_endpoint(raw:&str,allow_public:bool)->Option<(Url,Mode)>{
    if raw.trim().is_empty()||raw==PUBLIC_ENDPOINT{
        return allow_public.then(||(Url::parse(PUBLIC_ENDPOINT).expect("fixed HTTPS URL"),Mode::Public))
    }
    endpoint(raw).map(|u|(u,Mode::Custom))
}
impl Service {
    #[cfg(test)]
    async fn new(raw:&str)->Option<Self>{Self::configured(endpoint(raw)?,Mode::Custom,None).await}
    async fn configured(endpoint:Url,mode:Mode,lease:Option<PublicLease>)->Option<Self>{
        // Public mode is deliberately not available through an arbitrary
        // host/path or without local exclusive ownership.
        if mode==Mode::Public&&(endpoint.as_str()!=PUBLIC_ENDPOINT||lease.is_none()){return None}
        if mode==Mode::PhotonDemo&&(endpoint.as_str()!=PHOTON_ENDPOINT||lease.is_none()){return None}

        let host=endpoint.host_str()?.trim_matches(['[',']']);
        let port=endpoint.port_or_known_default()?;
        // Resolve once, pin exact startup addresses, never let a user control the
        // destination, proxy environment or redirects. Explicit local service
        // configurations are permitted; cloud link-local metadata never is.
        let mut addrs:Vec<SocketAddr>=tokio::time::timeout(Duration::from_secs(3),tokio::net::lookup_host((host,port))).await.ok()?.ok()?.take(17).collect();
        if addrs.is_empty()||addrs.len()>16||addrs.iter().any(|v|!acceptable_ip(v.ip())||(endpoint.scheme()=="http"&&!local(v.ip()))||(mode!=Mode::Custom&&local(v.ip()))){return None}
        addrs.sort_unstable();addrs.dedup();
        let client=Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never()).user_agent(concat!("RustMap-Studio/",env!("CARGO_PKG_VERSION")," (+https://github.com/uia-zyx/rust-map-studio; operator-controlled interactive search)"))
            .connect_timeout(Duration::from_secs(3)).timeout(Duration::from_secs(8))
            .resolve_to_addrs(host,&addrs).build().ok()?;
        Self::with_client(endpoint,mode,lease,client)
    }
    fn with_client(endpoint:Url,mode:Mode,lease:Option<PublicLease>,client:Client)->Option<Self>{
        let provider=if endpoint.path().trim_end_matches('/').ends_with("/api"){Provider::Photon}else{Provider::Nominatim};
        Some(Self {endpoint,mode,provider,client,gate:Mutex::new(Gate{last:(mode==Mode::Public).then(Instant::now),backoff:None,cache:LruCache::new(NonZeroUsize::new(mode.cache_capacity())? )}),_public_lease:lease})
    }
    async fn lookup(&self,query:&str,language:&str)->Result<Vec<Place>,LookupError>{
        let mut sha=Sha256::new();sha.update(language.as_bytes());sha.update([0]);sha.update(query.as_bytes());let key:CacheKey=sha.finalize().into();
        // One request globally, no unbounded waiting queue. Cancellation cannot
        // reset the minimum spacing or allow a cancelled request to be retried.
        let mut gate=self.gate.try_lock().map_err(|_|throttled(self.mode.gap()))?;
        let now=Instant::now();
        if let Some((then,places))=gate.cache.get(&key){if now.duration_since(*then)<self.mode.ttl(){return Ok(places.clone())}}
        if let Some(until)=gate.backoff{if until>now{return Err(throttled(until-now))}}
        if let Some(then)=gate.last{if let Some(left)=self.mode.gap().checked_sub(now.duration_since(then)){if !left.is_zero(){return Err(throttled(left))}}}
        if self.mode==Mode::PhotonDemo{self._public_lease.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?.photon_quota()?;}
        gate.last=Some(now);
        let invalid=StatusCode::BAD_GATEWAY;
        let req=self.client.get(self.endpoint.clone());
        let req=match self.provider{
            Provider::Nominatim=>req.query(&[("q",query),("format","jsonv2"),("limit","8"),("accept-language",language)]),
            Provider::Photon=>req.query(&[("q",query),("limit","8"),("lang",language)]),
        };
        let mut response=req.send().await.map_err(|_|invalid)?;
        if self.mode!=Mode::Custom&&matches!(response.status(),StatusCode::TOO_MANY_REQUESTS|StatusCode::SERVICE_UNAVAILABLE){
            // Upstream overload: no retry, stop misses for at least 60 seconds
            // (or a bounded numeric Retry-After). Cached results remain usable.
            let secs=response.headers().get(header::RETRY_AFTER).and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u64>().ok()).unwrap_or(60).clamp(60,300);
            let delay=Duration::from_secs(secs);gate.backoff=Some(Instant::now()+delay);return Err(throttled(delay))
        }
        if !response.status().is_success()||response.content_length().is_some_and(|n|n>MAX_RESPONSE as u64){return Err(invalid.into())}
        let mut bytes=Vec::new();
        while let Some(chunk)=response.chunk().await.map_err(|_|invalid)?{
            if bytes.len().saturating_add(chunk.len())>MAX_RESPONSE{return Err(invalid.into())}
            bytes.extend_from_slice(&chunk);
        }
        let places=match self.provider{
            Provider::Nominatim=>{
                let rows:Vec<Upstream>=serde_json::from_slice(&bytes).map_err(|_|invalid)?;
                if rows.len()>LIMIT{return Err(invalid.into())}
                rows.into_iter().filter_map(place).collect::<Vec<_>>()
            }
            Provider::Photon=>photon_places(&bytes).ok_or(invalid)?,
        };
        gate.cache.put(key,(Instant::now(),places.clone()));
        Ok(places)
    }
}
fn coord(value:&str,bound:f64)->Option<f64>{let n:f64=value.parse().ok()?;(n.is_finite()&&n.abs()<=bound).then_some(n)}
fn place(r:Upstream)->Option<Place>{
    let lat=coord(&r.lat,90.)?;let lon=coord(&r.lon,180.)?;
    let name=r.display_name.trim().to_owned();
    if name.is_empty()||name.chars().count()>300||name.chars().any(char::is_control){return None}
    let bbox=r.boundingbox.and_then(|b|{let s=coord(&b[0],90.)?;let n=coord(&b[1],90.)?;let w=coord(&b[2],180.)?;let e=coord(&b[3],180.)?;(s<n&&w<e&&s<=lat&&lat<=n&&w<=lon&&lon<=e).then_some([w,s,e,n])});
    Some(Place{name,lat,lon,bbox})
}
fn photon_places(bytes:&[u8])->Option<Vec<Place>>{
    let value:serde_json::Value=serde_json::from_slice(bytes).ok()?;
    if value["type"]!="FeatureCollection"{return None}
    let rows=value["features"].as_array()?;
    if rows.len()>LIMIT{return None}
    Some(rows.iter().filter_map(|row|{
        if row["geometry"]["type"]!="Point"{return None}
        let c=row["geometry"]["coordinates"].as_array()?;
        if c.len()!=2{return None}
        let lon=c[0].as_f64()?;let lat=c[1].as_f64()?;
        if !lon.is_finite()||!lat.is_finite()||lon.abs()>180.||lat.abs()>90.{return None}
        let p=&row["properties"];
        let mut parts:Vec<String>=Vec::new();
        for key in ["name","housenumber","street","city","district","county","state","country"]{
            if let Some(v)=p[key].as_str().map(str::trim).filter(|v|!v.is_empty()&&!v.chars().any(char::is_control)){
                if !parts.iter().any(|part|part==v){parts.push(v.to_owned())}
            }
        }
        let name=parts.join(", ");
        if name.is_empty()||name.chars().count()>300{return None}
        let bbox=p["extent"].as_array().and_then(|b|{
            if b.len()!=4{return None}
            let w=b[0].as_f64()?;let n=b[1].as_f64()?;let e=b[2].as_f64()?;let s=b[3].as_f64()?;
            (w>=-180.&&e<=180.&&s>=-90.&&n<=90.&&w<e&&s<n&&w<=lon&&lon<=e&&s<=lat&&lat<=n).then_some([w,s,e,n])
        });
        Some(Place{name,lat,lon,bbox})
    }).collect())
}
fn valid(q:&str,lang:&str)->bool{q.len()<=512&&(2..=200).contains(&q.chars().count())&&!q.chars().any(char::is_control)&&matches!(lang,"ru"|"en")}
async fn status(State(s):State<Shared>)->Response{
    let mode=s.service.as_ref().map(|v|v.mode.name()).unwrap_or("disabled");
    let mut result=serde_json::json!({"enabled":s.service.is_some()||s.photon.is_some(),"mode":mode,"reason":s.reason});
    if let Some(photon)=s.photon.as_ref(){
        result["providers"]=serde_json::json!({"nominatim":s.service.as_ref().map(|v|v.mode.name()),"photon":photon.mode.name()});
        result["default_provider"]=serde_json::json!(if s.service.is_some(){"nominatim"}else{"photon"});
        if s.service.is_none(){result["mode"]=serde_json::json!(photon.mode.name());result["reason"]=serde_json::json!("ready")}
    }
    ([(header::CACHE_CONTROL,"no-store")],Json(result)).into_response()
}
async fn search(State(s):State<Shared>,Json(input):Json<Search>)->Response{
    let selected=match input.provider {
        Some(Provider::Nominatim)=>s.service,
        Some(Provider::Photon)=>s.photon,
        None=>s.service.or(s.photon),
    };
    let Some(s)=selected else{return StatusCode::SERVICE_UNAVAILABLE.into_response()};
    let q=input.query.trim();
    if input.query.chars().any(char::is_control)||!valid(q,&input.language){return StatusCode::BAD_REQUEST.into_response()}
    let (mut res,retry_after)=match s.lookup(q,&input.language).await{
        Ok(results)=>(Json(Results{results,attribution:"© OpenStreetMap contributors"}).into_response(),None),
        Err(error)=>(error.status.into_response(),error.retry_after),
    };
    res.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));
    if let Some(secs)=retry_after{if let Ok(v)=header::HeaderValue::from_str(&secs.to_string()){res.headers_mut().insert(header::RETRY_AFTER,v);}}
    res
}
async fn nominatim()->(Option<Arc<Service>>,&'static str){
    let raw=std::env::var("MAP_NOMINATIM_ENDPOINT").unwrap_or_default();
    let allow_public=std::env::var("MAP_NOMINATIM_PUBLIC").is_ok_and(|v|v=="1");
    let Some((endpoint,mode))=select_endpoint(&raw,allow_public) else {
        let reason=if raw.trim().is_empty(){"not_configured"}else{"invalid_endpoint"};
        if reason=="invalid_endpoint"{tracing::warn!(target: "map_tile_render_gpu::place_search", "Address search disabled: invalid operator endpoint or public opt-in missing");}
        return (None,reason)
    };
    let lease=if mode==Mode::Public {
        let lease=std::env::var_os("MAP_PROJECTS_DIR").and_then(|root|PublicLease::acquire(Path::new(&root)));
        if lease.is_none(){
            tracing::warn!(target: "map_tile_render_gpu::place_search", "Public Nominatim disabled: exclusive local project-store lock unavailable; use one renderer with writable MAP_PROJECTS_DIR");
            return (None,"public_lock")
        }
        tracing::info!(target: "map_tile_render_gpu::place_search", policy=PUBLIC_POLICY,"Operator enabled public Nominatim for manual local interactive search; aggregate limit one request per second");
        lease
    }else{None};
    let service=Service::configured(endpoint,mode,lease).await.map(Arc::new);
    let reason=if service.is_some(){"ready"}else{"unavailable"};
    if service.is_none(){tracing::warn!(target: "map_tile_render_gpu::place_search", "Address search disabled: configured endpoint unavailable");}
    (service,reason)
}
async fn photon()->Option<Arc<Service>>{
    let raw=std::env::var("MAP_PHOTON_ENDPOINT").unwrap_or_default();
    let demo=std::env::var("MAP_PHOTON_PUBLIC").is_ok_and(|v|v=="1");
    let (endpoint,mode,lease)=if raw.trim().is_empty()||raw==PHOTON_ENDPOINT{
        if !demo{return None}
        let lease=std::env::var_os("MAP_PROJECTS_DIR").and_then(|root|PublicLease::acquire_named(Path::new(&root),".photon-public.lock"))?;
        (Url::parse(PHOTON_ENDPOINT).ok()?,Mode::PhotonDemo,Some(lease))
    }else{(custom_endpoint(&raw,Provider::Photon)?,Mode::Custom,None)};
    Service::configured(endpoint,mode,lease).await.map(Arc::new)
}
pub async fn router()->Router{
    if super::request_guard::public_viewer_enabled(){return routes_state(Shared{service:None,photon:None,reason:"public_viewer"})}
    let ((service,reason),photon)=tokio::join!(nominatim(),photon());
    routes_state(Shared{service,photon,reason})
}
#[cfg(test)]
fn routes(s:Option<Arc<Service>>)->Router{routes_state(Shared{service:s,photon:None,reason:"test"})}
fn routes_state(s:Shared)->Router{Router::new().route("/search/places/status",get(status)).route("/search/places",post(search).layer(DefaultBodyLimit::max(2048))).with_state(s)}

#[cfg(test)]
mod tests{
    use super::*;
    use axum::{extract::Query,body::Body,http::Request};
    use tower::ServiceExt;
    use std::{collections::HashMap,sync::atomic::{AtomicUsize,Ordering}};
    #[test]fn validates_endpoint_and_fields(){
        for value in ["https://nominatim.openstreetmap.org/search","https://nominatim.openstreetmap.org./search","file:///search","https://user:pass@foo/search","https://foo/search?x=1","https://foo/other","https://foo/search#x"]{assert!(endpoint(value).is_none(),"{value}")}
        assert!(endpoint("http://127.0.0.1:8000/search").is_some());assert!(!acceptable_ip("169.254.169.254".parse().unwrap()));assert!(!acceptable_ip("::ffff:169.254.169.254".parse().unwrap()));assert!(!acceptable_ip("100.100.100.200".parse().unwrap()));
        assert!(valid("Тула","ru"));assert!(!valid("a","ru"));assert!(!valid("hello\nworld","en"));assert!(!valid("there","unknown"));assert!(!valid(&"a".repeat(201),"en"));
        let p=place(Upstream{display_name:"Тула".into(),lat:"54.2".into(),lon:"37.6".into(),boundingbox:Some(["54.1".into(),"54.3".into(),"37.5".into(),"37.7".into()])}).unwrap();assert_eq!(p.bbox,Some([37.5,54.1,37.7,54.3]));
    }
    #[test]fn photon_geojson_and_durable_demo_quota(){
        let bytes=br#"{"type":"FeatureCollection","features":[{"geometry":{"type":"Point","coordinates":[37.6,54.2]},"properties":{"name":"Tula","city":"Tula","country":"Russia","extent":[37.5,54.3,37.7,54.1]}}]}"#;
        let p=photon_places(bytes).unwrap();assert_eq!(p[0].name,"Tula, Russia");assert_eq!(p[0].bbox,Some([37.5,54.1,37.7,54.3]));
        assert!(custom_endpoint(PHOTON_ENDPOINT,Provider::Photon).is_none());
        assert!(custom_endpoint("http://127.0.0.1:2322/api",Provider::Photon).is_some());
        let tmp=tempfile::tempdir().unwrap();
        let lease=PublicLease::acquire_named(tmp.path(),".photon-public.lock").unwrap();
        for i in 0..10{assert!(lease.photon_quota_at(1000+i*60).unwrap().is_ok())}drop(lease);
        let lease=PublicLease::acquire_named(tmp.path(),".photon-public.lock").unwrap();assert!(lease.photon_quota_at(1600).unwrap().is_err());assert!(lease.photon_quota_at(87400).unwrap().is_ok());
    }
    #[tokio::test]async fn photon_loopback_selects_explicit_provider(){
        let upstream=Router::new().route("/api/",get(|Query(q):Query<HashMap<String,String>>|async move{
            assert_eq!(q["q"],"Tula");assert_eq!(q["lang"],"en");assert_eq!(q["limit"],"8");
            Json(serde_json::json!({"type":"FeatureCollection","features":[{"geometry":{"type":"Point","coordinates":[37.6,54.2]},"properties":{"name":"Tula","country":"Russia"}}]}))
        }));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();
        let server=tokio::spawn(async move{axum::serve(listener,upstream).await.unwrap()});
        let endpoint=custom_endpoint(&format!("http://{addr}/api/"),Provider::Photon).unwrap();
        let service=Service::configured(endpoint,Mode::Custom,None).await.unwrap();
        let app=routes_state(Shared{service:None,photon:Some(Arc::new(service)),reason:"not_configured"});
        let status=app.clone().oneshot(Request::builder().uri("/search/places/status").body(Body::empty()).unwrap()).await.unwrap();
        let value:serde_json::Value=serde_json::from_slice(&axum::body::to_bytes(status.into_body(),1024).await.unwrap()).unwrap();
        assert_eq!(value["default_provider"],"photon");assert_eq!(value["providers"]["photon"],"custom");
        let body=r#"{"query":"Tula","language":"en","provider":"photon"}"#;
        let res=app.clone().oneshot(request(body)).await.unwrap();assert_eq!(res.status(),StatusCode::OK);
        let value:serde_json::Value=serde_json::from_slice(&axum::body::to_bytes(res.into_body(),2048).await.unwrap()).unwrap();
        assert_eq!(value["results"][0]["name"],"Tula, Russia");
        assert_eq!(app.oneshot(request(r#"{"query":"Tula","language":"en","provider":"nominatim"}"#)).await.unwrap().status(),StatusCode::SERVICE_UNAVAILABLE);
        server.abort();
    }
    #[test]fn explicit_public_selection_and_shared_store_lease(){
        assert_eq!(select_endpoint("",false),None);
        assert_eq!(select_endpoint(PUBLIC_ENDPOINT,false),None);
        assert_eq!(select_endpoint("",true),Some((Url::parse(PUBLIC_ENDPOINT).unwrap(),Mode::Public)));
        assert_eq!(select_endpoint(PUBLIC_ENDPOINT,true).unwrap().1,Mode::Public);
        assert_eq!(select_endpoint("http://127.0.0.1:8000/search",true).unwrap().1,Mode::Custom);
        for raw in ["http://nominatim.openstreetmap.org/search","https://nominatim.openstreetmap.org.evil.invalid/other","https://nominatim.openstreetmap.org/search?x=1","https://nominatim.osm.org/search","https://nominatim.openstreetmap.org./search"]{
            assert!(select_endpoint(raw,true).is_none(),"{raw}");
        }
        let tmp=tempfile::tempdir().unwrap();
        let lease=PublicLease::acquire(tmp.path()).unwrap();
        assert!(PublicLease::acquire(tmp.path()).is_none(),"second process/store owner must fail closed");
        assert_eq!(std::fs::metadata(tmp.path().join(".nominatim-public.lock")).unwrap().len(),0,"lease does not write query data");
        drop(lease);assert!(PublicLease::acquire(tmp.path()).is_some());
        #[cfg(unix)]{
            let tmp=tempfile::tempdir().unwrap();let target=tmp.path().join("unrelated");
            std::fs::write(&target,b"keep").unwrap();
            std::os::unix::fs::symlink(&target,tmp.path().join(".nominatim-public.lock")).unwrap();
            assert!(PublicLease::acquire(tmp.path()).is_none());assert_eq!(std::fs::read(target).unwrap(),b"keep");
        }
    }
    #[tokio::test]async fn public_policy_on_loopback_mock_only(){
        // Intentionally construct private service internals to exercise the exact
        // public policy against loopback. Production configured() still insists
        // on the fixed HTTPS endpoint and exclusive lease. No external DNS/HTTP.
        let tmp=tempfile::tempdir().unwrap();
        let lease=PublicLease::acquire(tmp.path()).unwrap();
        let hits=Arc::new(std::sync::Mutex::new(Vec::<(Instant,String)>::new()));let h=hits.clone();
        let upstream=Router::new().route("/search",get(move |Query(q):Query<HashMap<String,String>>,headers:axum::http::HeaderMap|{let h=h.clone();async move{
            assert_eq!(q.len(),4);assert_eq!(q["format"],"jsonv2");assert_eq!(q["limit"],"8");
            assert!(headers.get("cookie").is_none());assert!(headers.get("authorization").is_none());
            h.lock().unwrap().push((Instant::now(),q["q"].clone()));
            if q["q"]=="overloaded"{return (StatusCode::TOO_MANY_REQUESTS,[(header::RETRY_AFTER,"120")]).into_response()}
            tokio::time::sleep(Duration::from_millis(100)).await;
            Json(serde_json::json!([{"display_name":"Mock public landmark","lat":"54.2","lon":"37.6"}])).into_response()
        }}));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();
        let server=tokio::spawn(async move{axum::serve(listener,upstream).await.unwrap()});
        let client=Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never()).timeout(Duration::from_secs(8)).build().unwrap();
        let service=Service::with_client(Url::parse(&format!("http://{addr}/search")).unwrap(),Mode::Public,Some(lease),client).unwrap();
        assert_eq!(service.gate.lock().await.cache.cap().get(),1024);
        let app=routes(Some(Arc::new(service)));
        let status=app.clone().oneshot(Request::builder().uri("/search/places/status").body(Body::empty()).unwrap()).await.unwrap();
        let status:serde_json::Value=serde_json::from_slice(&axum::body::to_bytes(status.into_body(),1024).await.unwrap()).unwrap();
        assert_eq!(status["mode"],"public");
        let first=r#"{"query":"landmark","language":"en"}"#;
        let second=r#"{"query":"other landmark","language":"en"}"#;
        let overload=r#"{"query":"overloaded","language":"en"}"#;
        assert_eq!(app.clone().oneshot(request(first)).await.unwrap().status(),StatusCode::TOO_MANY_REQUESTS,"startup gap protects renderer restarts");
        tokio::time::sleep(PUBLIC_GAP).await;
        let active=app.clone();let call=tokio::spawn(async move{active.oneshot(request(first)).await.unwrap()});
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(app.clone().oneshot(request(second)).await.unwrap().status(),StatusCode::TOO_MANY_REQUESTS,"other user cannot start concurrent outbound request");
        assert_eq!(call.await.unwrap().status(),StatusCode::OK);
        assert_eq!(app.clone().oneshot(request(first)).await.unwrap().status(),StatusCode::OK,"same query uses cache");
        assert_eq!(app.clone().oneshot(request(second)).await.unwrap().status(),StatusCode::TOO_MANY_REQUESTS);
        tokio::time::sleep(PUBLIC_GAP).await;
        let res=app.clone().oneshot(request(overload)).await.unwrap();
        assert_eq!(res.status(),StatusCode::TOO_MANY_REQUESTS);assert_eq!(res.headers()[header::RETRY_AFTER],"120");
        let res=app.clone().oneshot(request(second)).await.unwrap();
        assert_eq!(res.status(),StatusCode::TOO_MANY_REQUESTS);assert!(res.headers()[header::RETRY_AFTER].to_str().unwrap().parse::<u64>().unwrap()>=119);
        assert_eq!(app.oneshot(request(first)).await.unwrap().status(),StatusCode::OK,"cached result survives provider overload");
        let h=hits.lock().unwrap();assert_eq!(h.len(),2);assert!(h[1].0.duration_since(h[0].0)>=PUBLIC_GAP);
        server.abort();
    }
    fn request(body:&str)->Request<Body>{Request::builder().method("POST").uri("/search/places").header("content-type","application/json").body(Body::from(body.to_owned())).unwrap()}
    #[tokio::test]async fn local_mock_cache_rate_and_redirect(){
        let counter=Arc::new(AtomicUsize::new(0));let c=counter.clone();let redirected=counter.clone();
        let upstream=Router::new().route("/search",get(move |Query(q):Query<HashMap<String,String>>,headers:axum::http::HeaderMap|{let c=c.clone();async move{
            c.fetch_add(1,Ordering::Relaxed);assert_eq!(q["format"],"jsonv2");assert_eq!(q["limit"],"8");assert_eq!(q["accept-language"],"ru");assert!(headers["user-agent"].to_str().unwrap().contains("RustMap-Studio"));
            match q["q"].as_str(){
                "redirect"=>axum::response::Redirect::temporary("/else").into_response(),
                "oversized"=>("x".repeat(MAX_RESPONSE+1)).into_response(),
                _=>Json(serde_json::json!([{"display_name":"Тула","lat":"54.2","lon":"37.6","boundingbox":["54.1","54.3","37.5","37.7"]}])).into_response()
            }
        }})).route("/else",get(move ||{let redirected=redirected.clone();async move{redirected.fetch_add(100,Ordering::Relaxed);StatusCode::OK}}));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();let server=tokio::spawn(async move{axum::serve(listener,upstream).await.unwrap()});
        let s=Service::new(&format!("http://{addr}/search")).await.unwrap();let app=routes(Some(Arc::new(s)));
        let query=r#"{"query":"Тула","language":"ru"}"#;
        let res=app.clone().oneshot(request(query)).await.unwrap();assert_eq!(res.status(),StatusCode::OK);assert_eq!(res.headers()["cache-control"],"no-store");
        let body=axum::body::to_bytes(res.into_body(),2048).await.unwrap();assert!(std::str::from_utf8(&body).unwrap().contains("Тула"));
        assert_eq!(app.clone().oneshot(request(query)).await.unwrap().status(),StatusCode::OK);
        assert_eq!(app.clone().oneshot(request(r#"{"query":"other","language":"ru"}"#)).await.unwrap().status(),StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(counter.load(Ordering::Relaxed),1);
        assert_eq!(app.clone().oneshot(request(r#"{"query":"ok","language":"ru","url":"https://evil.example/search"}"#)).await.unwrap().status(),StatusCode::UNPROCESSABLE_ENTITY);
        tokio::time::sleep(GAP).await;assert_eq!(app.clone().oneshot(request(r#"{"query":"redirect","language":"ru"}"#)).await.unwrap().status(),StatusCode::BAD_GATEWAY);
        tokio::time::sleep(GAP).await;assert_eq!(app.oneshot(request(r#"{"query":"oversized","language":"ru"}"#)).await.unwrap().status(),StatusCode::BAD_GATEWAY);
        assert_eq!(counter.load(Ordering::Relaxed),3);
        assert_eq!(routes(None).oneshot(request(query)).await.unwrap().status(),StatusCode::SERVICE_UNAVAILABLE);
        server.abort();
    }
}
