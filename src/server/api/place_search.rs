//! Explicit operator-configured address lookup. Never a public-service fallback.
use axum::{extract::{DefaultBodyLimit,State},http::{header,StatusCode},response::{IntoResponse,Response},routing::{get,post},Json,Router};
use lru::LruCache;
use reqwest::{Client,Url};
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::{net::{IpAddr,SocketAddr},num::NonZeroUsize,sync::Arc,time::{Duration,Instant}};
use tokio::sync::Mutex;

const LIMIT:usize=8;
const MAX_RESPONSE:usize=128*1024;
const TTL:Duration=Duration::from_secs(3600);
const GAP:Duration=Duration::from_secs(1);

#[derive(Clone,Debug,Serialize,PartialEq)]
struct Place {name:String,lat:f64,lon:f64,bbox:Option<[f64;4]>}
#[derive(Deserialize)]
struct Upstream {display_name:String,lat:String,lon:String,boundingbox:Option<[String;4]>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {query:String,language:String}
#[derive(Serialize)]
struct Results {results:Vec<Place>,attribution:&'static str}
type CacheKey=[u8;32];
struct Gate {last:Option<Instant>,cache:LruCache<CacheKey,(Instant,Vec<Place>)>}
struct Service {endpoint:Url,client:Client,gate:Mutex<Gate>}
type Shared=Option<Arc<Service>>;

fn acceptable_ip(ip:IpAddr)->bool{
    match ip {
        IpAddr::V4(v)=>!v.is_unspecified()&&!v.is_link_local()&&!v.is_multicast()&&!v.is_broadcast()&&v.octets()!=[100,100,100,200]&&v.octets()[0]!=0,
        IpAddr::V6(v)=>v.to_ipv4_mapped().map_or_else(||!v.is_unspecified()&&!v.is_unicast_link_local()&&!v.is_multicast()&&v.segments()!=[0xfd00,0x0ec2,0,0,0,0,0,0x0254],|v|acceptable_ip(IpAddr::V4(v))),
    }
}
fn local(ip:IpAddr)->bool{match ip{IpAddr::V4(v)=>v.is_loopback()||v.is_private(),IpAddr::V6(v)=>v.to_ipv4_mapped().map_or(v.is_loopback()||v.is_unique_local(),|v|local(IpAddr::V4(v)))}}
fn endpoint(raw:&str)->Option<Url>{
    if raw.len()>1024||raw.chars().any(|c|c.is_control()||c.is_whitespace())||raw.split("://").nth(1)?.split('/').next()?.contains('@'){return None}
    let u=Url::parse(raw).ok()?;
    let host=u.host_str()?.to_ascii_lowercase();
    if host.ends_with('.') {return None}
    // Public OSMF service is intentionally not an option of this generic product.
    if host=="nominatim.openstreetmap.org"||host.ends_with(".nominatim.openstreetmap.org")||host=="nominatim.osm.org"||host.ends_with(".nominatim.osm.org"){return None}
    if !matches!(u.scheme(),"https"|"http")||!u.username().is_empty()||u.password().is_some()||u.query().is_some()||u.fragment().is_some()||!u.path().ends_with("/search")||u.port_or_known_default()==Some(0){return None}
    Some(u)
}
impl Service {
    async fn new(raw:&str)->Option<Self>{
        let endpoint=endpoint(raw)?;
        let host=endpoint.host_str()?.trim_matches(['[',']']);
        let port=endpoint.port_or_known_default()?;
        // Resolve once, pin exact startup addresses, never let a user control the
        // destination, proxy environment or redirects. Explicit local service
        // configurations are permitted; cloud link-local metadata never is.
        let mut addrs:Vec<SocketAddr>=tokio::time::timeout(Duration::from_secs(3),tokio::net::lookup_host((host,port))).await.ok()?.ok()?.take(17).collect();
        if addrs.is_empty()||addrs.len()>16||addrs.iter().any(|v|!acceptable_ip(v.ip())||(endpoint.scheme()=="http"&&!local(v.ip()))){return None}
        addrs.sort_unstable();addrs.dedup();
        let client=Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never()).user_agent("RustMap-Studio/0.1 (operator-configured geocoder)")
            .connect_timeout(Duration::from_secs(3)).timeout(Duration::from_secs(8))
            .resolve_to_addrs(host,&addrs).build().ok()?;
        Some(Self {endpoint,client,gate:Mutex::new(Gate{last:None,cache:LruCache::new(NonZeroUsize::new(256)? )})})
    }
    async fn lookup(&self,query:&str,language:&str)->Result<Vec<Place>,StatusCode>{
        let mut sha=Sha256::new();sha.update(language.as_bytes());sha.update([0]);sha.update(query.as_bytes());let key:CacheKey=sha.finalize().into();
        // One request globally, no unbounded waiting queue. Cancellation cannot
        // reset the minimum spacing or allow a cancelled request to be retried.
        let mut gate=self.gate.try_lock().map_err(|_|StatusCode::TOO_MANY_REQUESTS)?;
        let now=Instant::now();
        if let Some((then,places))=gate.cache.get(&key){if now.duration_since(*then)<TTL{return Ok(places.clone())}}
        if gate.last.is_some_and(|then|now.duration_since(then)<GAP){return Err(StatusCode::TOO_MANY_REQUESTS)}
        gate.last=Some(now);
        let invalid=StatusCode::BAD_GATEWAY;
        let mut response=self.client.get(self.endpoint.clone()).query(&[("q",query),("format","jsonv2"),("limit","8"),("accept-language",language)]).send().await.map_err(|_|invalid)?;
        if !response.status().is_success()||response.content_length().is_some_and(|n|n>MAX_RESPONSE as u64){return Err(invalid)}
        let mut bytes=Vec::new();
        while let Some(chunk)=response.chunk().await.map_err(|_|invalid)?{
            if bytes.len().saturating_add(chunk.len())>MAX_RESPONSE{return Err(invalid)}
            bytes.extend_from_slice(&chunk);
        }
        let rows:Vec<Upstream>=serde_json::from_slice(&bytes).map_err(|_|invalid)?;
        if rows.len()>LIMIT{return Err(invalid)}
        let places=rows.into_iter().filter_map(place).collect::<Vec<_>>();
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
fn valid(q:&str,lang:&str)->bool{q.len()<=512&&(2..=200).contains(&q.chars().count())&&!q.chars().any(char::is_control)&&matches!(lang,"ru"|"en")}
async fn status(State(s):State<Shared>)->Response{([(header::CACHE_CONTROL,"no-store")],Json(serde_json::json!({"enabled":s.is_some()}))).into_response()}
async fn search(State(s):State<Shared>,Json(input):Json<Search>)->Response{
    let Some(s)=s else{return StatusCode::SERVICE_UNAVAILABLE.into_response()};
    let q=input.query.trim();
    if input.query.chars().any(char::is_control)||!valid(q,&input.language){return StatusCode::BAD_REQUEST.into_response()}
    let mut res=match s.lookup(q,&input.language).await{
        Ok(results)=>Json(Results{results,attribution:"© OpenStreetMap contributors"}).into_response(),
        Err(status)=>status.into_response(),
    };
    res.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));
    if res.status()==StatusCode::TOO_MANY_REQUESTS{res.headers_mut().insert(header::RETRY_AFTER,header::HeaderValue::from_static("1"));}
    res
}
pub async fn router()->Router{
    let service=if super::request_guard::public_viewer_enabled(){None}else if let Ok(raw)=std::env::var("MAP_NOMINATIM_ENDPOINT"){
        if raw.trim().is_empty(){None}else{let service=Service::new(&raw).await;if service.is_none(){tracing::warn!(target: "map_tile_render_gpu::place_search", "Address search disabled: invalid or unavailable operator endpoint");}service.map(Arc::new)}
    }else{None};
    routes(service)
}
fn routes(s:Shared)->Router{Router::new().route("/search/places/status",get(status)).route("/search/places",post(search).layer(DefaultBodyLimit::max(2048))).with_state(s)}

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
