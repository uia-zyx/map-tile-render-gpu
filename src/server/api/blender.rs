//! Opt-in local operator Blender preview job. Native authorized GLB first;
//! fixed embedded Blender script, no request-controlled executable/URL/path.
use super::{admission, bad, oblique, observability, request_guard, ApiError, ApiResult, Shared};
use axum::{body::to_bytes, extract::{Path as AxPath, Query, State}, http::{header, HeaderMap, StatusCode}, response::{IntoResponse, Response}, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest,Sha256};
use std::{net::{Ipv4Addr,SocketAddr},path::PathBuf,process::Stdio,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};
use tokio::{io::{AsyncRead,AsyncReadExt},process::Command,sync::Notify};
use map_tile_render_gpu::engine::{oblique_raster::TileRect,oblique_sensor::{self,Sensor},oblique_weather::{self,WeatherOptions,CloudType},oblique_lighting::LightingOptions};

const SCRIPT:&str=include_str!("../../../examples/scene3d/blender/render_glb.py");
const FOREST_SCRIPT:&str=include_str!("../../../examples/scene3d/blender/forest_proxies.py");
const FOREST_MODELS:[(&str,&[u8]);3]=[
 ("forest-oak.json",include_bytes!("../../engine/scene_assets/oak.json")),
 ("forest-pine.json",include_bytes!("../../engine/scene_assets/pine.json")),
 ("forest-broadleaf.json",include_bytes!("../../engine/scene_assets/broadleaf.json")),
];
const WATER_SCRIPT:&str=include_str!("../../../examples/scene3d/blender/water_material.py");
const WEATHER_VOLUME_SCRIPT:&str=include_str!("../../../examples/scene3d/blender/weather_volume.py");
const NIGHT_LIGHT_SCRIPT:&str=include_str!("../../../examples/scene3d/blender/night_lighting.py");
fn cloud_name(cloud:CloudType)->&'static str{match cloud{CloudType::Auto=>"auto",CloudType::Cumulus=>"cumulus",CloudType::Stratus=>"stratus",CloudType::Cirrus=>"cirrus",CloudType::Cumulonimbus=>"cumulonimbus"}}
fn weather_name(weather:WeatherOptions)->&'static str{match weather.weather{1=>"cloudy",2=>"fog",3=>"rain",4=>"snow",_=>"clear"}}
fn volumetric_weather_active(weather:WeatherOptions)->bool{weather.weather!=0&&weather.intensity!=0}

// Fixed CC0 derivatives already bundled with native PBR materials; no
// request-supplied paths. Stage them alongside the isolated worker script.
const GROUND_ASSETS:[(&str,&[u8]);2]=[
 ("grass-rock.jpg",include_bytes!("../../engine/material_assets/aerial_grass_rock-diff.jpg")),
 ("forest-ground.jpg",include_bytes!("../../engine/material_assets/forest_ground_04-diff.jpg")),
];
const MAX_GLB:usize=128*1024*1024;
const MAX_PNG:u64=128*1024*1024;
const MAX_META:u64=32*1024;
const LOG_TAIL:usize=8192;
static PROCESS:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
static ACTIVE:Mutex<Option<Arc<Job>>>=Mutex::new(None);

#[derive(Clone)]
struct Config { executable:PathBuf, trusted_gateway:Option<Ipv4Addr>, max_size:u16, timeout:Duration }
fn disabled()->ApiError{ApiError(StatusCode::SERVICE_UNAVAILABLE,"Blender operator preview is not configured".into())}
pub(super) fn configured()->bool{std::env::var("MAP_BLENDER_ENABLE").as_deref()==Ok("1")}
fn config()->Option<Config>{
 if request_guard::public_viewer_enabled()||std::env::var("MAP_BLENDER_ENABLE").as_deref()!=Ok("1"){return None}
 let trusted_gateway=trusted_gateway().ok()?;
 let executable=std::env::var_os("MAP_BLENDER_EXECUTABLE").map(PathBuf::from).unwrap_or_else(||PathBuf::from("/usr/bin/blender"));
 if !executable.is_absolute()||!executable.is_file(){return None}
 let max_size=std::env::var("MAP_BLENDER_MAX_SIZE").ok().map_or(Some(2048),|v|v.parse::<u16>().ok())?;
 let seconds=std::env::var("MAP_BLENDER_TIMEOUT_SECS").ok().map_or(Some(3600),|v|v.parse::<u64>().ok())?;
 if !(64..=8192).contains(&max_size)||!(1..=86400).contains(&seconds){return None}
 Some(Config{executable,trusted_gateway,max_size,timeout:Duration::from_secs(seconds)})
}
fn parse_gateway(raw:&str)->Result<Ipv4Addr,()>{
 let ip=raw.parse::<Ipv4Addr>().map_err(|_|())?;
 if !ip.is_private()||ip.to_string()!=raw{return Err(())};Ok(ip)
}
fn trusted_gateway()->Result<Option<Ipv4Addr>,()>{match std::env::var("MAP_BLENDER_TRUSTED_PEER"){
 Ok(raw)=>parse_gateway(&raw).map(Some),Err(std::env::VarError::NotPresent)=>Ok(None),Err(_)=>Err(())
}}
fn authorize(headers:&HeaderMap,peer:SocketAddr,mutation:bool)->ApiResult<Config>{
 let cfg=config().ok_or_else(disabled)?;
 if !request_guard::blender_local_operator(headers,peer,cfg.trusted_gateway,mutation){return Err(ApiError(StatusCode::FORBIDDEN,"Blender requires a local HTTP operator, canonical loopback Host, trusted peer and same-origin requests; proxies are not supported".into()))}
 Ok(cfg)
}
pub(super) fn check_operator(headers:&HeaderMap,peer:SocketAddr,mutation:bool)->ApiResult<()>{authorize(headers,peer,mutation).map(|_|())}
pub(super) fn capabilities(headers:&HeaderMap,peer:SocketAddr)->Response{
 let value=match config(){
  Some(c)=>{if !request_guard::blender_local_operator(headers,peer,c.trusted_gateway,false){return no_store((StatusCode::FORBIDDEN,Json(json!({"available":false,"reason":"local_operator_only"}))).into_response())}
   json!({"available":true,"local_operator_only":true,"engines":["cycles","eevee"],"cycles_devices":["cpu","cuda","optix","hip","oneapi","metal"],"max_size":c.max_size,"timeout_secs":c.timeout.as_secs(),"scope":"ground_registered_xyz_tiles","physical_gpu_verified":false,"native_default_unchanged":false,"xyz":true,"default_device":default_device(),"default_engine":"cycles","water_styles":super::oblique::WATER_STYLES,"sky_environment":{"models":["uniform","nishita"],"nishita_engines":["cycles"],"strength":[0,200],"air":[0,200],"dust":[0,1000],"sun_disc":false,"night":"uniform","synthetic":true},"volumetric_weather":{"fog_height_m":[5,1000],"fog_visibility_m":[20,5000],"weather_anisotropy":[0,85],"fog_grounding":"source_dem_facets_or_explicit_flat_reference","cloud_altitude_reference":"source_vertical_datum_zero","synthetic":true}})},
  None=>json!({"available":false,"reason":if request_guard::public_viewer_enabled(){"public_viewer"}else if std::env::var("MAP_BLENDER_ENABLE").as_deref()!=Ok("1"){"operator_opt_in_required"}else if trusted_gateway().is_err(){"invalid_trusted_peer"}else{"worker_not_configured"}})};
 no_store(Json(value).into_response())
}
fn no_store(mut response:Response)->Response{response.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));response}

#[derive(Clone,Copy,Debug,Deserialize)]#[serde(rename_all="lowercase")]
enum Engine{Cycles,Eevee}
impl Engine{fn name(self)->&'static str{match self{Self::Cycles=>"cycles",Self::Eevee=>"eevee"}}}
#[derive(Clone,Copy,Debug,Deserialize)]#[serde(rename_all="lowercase")]
enum Device{Cpu,Cuda,Optix,Hip,Oneapi,Metal}
impl Device{fn name(self)->&'static str{match self{Self::Cpu=>"cpu",Self::Cuda=>"cuda",Self::Optix=>"optix",Self::Hip=>"hip",Self::Oneapi=>"oneapi",Self::Metal=>"metal"}}}
// Only fixed render settings; no Blender expressions, Python or paths.
#[derive(Clone,Copy,Debug,Default,PartialEq,Deserialize,serde::Serialize)]
#[serde(default,deny_unknown_fields)]
struct AdvancedRender {
 #[serde(skip_serializing_if="Option::is_none")] bounces:Option<Bounces>,
 #[serde(skip_serializing_if="Option::is_none")] adaptive:Option<AdaptiveSampling>,
 #[serde(skip_serializing_if="Option::is_none")] denoiser:Option<Denoiser>,
 #[serde(skip_serializing_if="Option::is_none")] eevee_raytracing:Option<bool>,
 #[serde(skip_serializing_if="Option::is_none")] focus:Option<FocusSettings>,
}
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Bounces{max:u8,diffuse:u8,glossy:u8,transmission:u8,transparent:u8,volume:u8}
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,serde::Serialize)]
#[serde(deny_unknown_fields)]
struct AdaptiveSampling{enabled:bool,#[serde(skip_serializing_if="Option::is_none")]threshold_milli:Option<u16>,#[serde(skip_serializing_if="Option::is_none")]min_samples:Option<u16>}
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,serde::Serialize)]
#[serde(rename_all="snake_case")]
enum Denoiser{OidnCpu,Optix}
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,serde::Serialize)]
#[serde(deny_unknown_fields)]
struct FocusSettings{mode:FocusMode,#[serde(skip_serializing_if="Option::is_none")]height_m:Option<i32>,aperture_cm:u32}
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,serde::Serialize)]
#[serde(rename_all="snake_case")]
enum FocusMode{Ground,Cloud,Height}
impl AdvancedRender{
 fn parse(raw:Option<&str>,engine:Engine,device:Device,samples:u16,denoise:bool)->ApiResult<Self>{
  let Some(raw)=raw else{return Ok(Self::default())};
  if raw.len()>1024{return Err(bad("Blender advanced settings exceed 1024 bytes"))}
  let v:Self=serde_json::from_str(raw).map_err(|_|bad("invalid Blender advanced settings"))?;
  if matches!(engine,Engine::Eevee)&&(v.bounces.is_some()||v.adaptive.is_some()||v.denoiser.is_some()||v.focus.is_some()){return Err(bad("Cycles advanced settings not supported by Eevee"))}
  if matches!(engine,Engine::Cycles)&&v.eevee_raytracing.is_some(){return Err(bad("Eevee ray tracing not supported by Cycles"))}
  if let Some(b)=v.bounces{if b.max>64||[b.diffuse,b.glossy,b.transmission,b.transparent,b.volume].into_iter().any(|n|n>b.max){return Err(bad("Blender bounce counts must be 0..64 and not exceed total bounces"))}}
  if let Some(a)=v.adaptive{if (!a.enabled&&(a.threshold_milli.is_some()||a.min_samples.is_some()))||a.threshold_milli.is_some_and(|x|x>1000)||a.min_samples.is_some_and(|x|x>samples){return Err(bad("invalid Cycles adaptive threshold or minimum samples"))}}
  if let Some(d)=v.denoiser{if !denoise||d==Denoiser::Optix&&!matches!(device,Device::Optix){return Err(bad("explicit denoiser requires denoising enabled; OptiX requires OptiX render device"))}}
  if let Some(f)=v.focus{if !(1..=200000).contains(&f.aperture_cm)||(f.mode==FocusMode::Height)!=f.height_m.is_some()||f.height_m.is_some_and(|h|!(-1000..=20000).contains(&h)){return Err(bad("invalid Cycles focus height or virtual aperture"))}}
  Ok(v)
 }
 fn json(self)->String{serde_json::to_string(&self).expect("fixed advanced settings JSON")}
}
#[test]
fn advanced_render_validation(){
 let cycles=|raw:&str|AdvancedRender::parse(Some(raw),Engine::Cycles,Device::Cpu,64,false);
 assert_eq!(AdvancedRender::parse(None,Engine::Cycles,Device::Cpu,64,false).ok().unwrap(),AdvancedRender::default());
 assert!(cycles(r#"{"bounces":{"max":4,"diffuse":2,"glossy":3,"transmission":4,"transparent":4,"volume":0},"adaptive":{"enabled":true,"threshold_milli":10,"min_samples":16}}"#).is_ok());
 assert!(cycles(r#"{"bounces":{"max":1,"diffuse":2,"glossy":0,"transmission":0,"transparent":0,"volume":0}}"#).is_err());
 assert!(cycles(r#"{"adaptive":{"enabled":false,"threshold_milli":10}}"#).is_err());
 assert!(cycles(r#"{"adaptive":{"enabled":true,"min_samples":65}}"#).is_err());
 assert!(cycles(r#"{"eevee_raytracing":true}"#).is_err());
 assert!(cycles(r#"{"denoiser":"oidn_cpu"}"#).is_err());
 assert!(cycles(r#"{"script":"x"}"#).is_err());
 assert!(cycles(r#"{"focus":{"mode":"height","height_m":1200,"aperture_cm":10000}}"#).is_ok());
 assert!(cycles(r#"{"focus":{"mode":"ground","height_m":1200,"aperture_cm":1}}"#).is_err());
 assert!(AdvancedRender::parse(Some(r#"{"denoiser":"optix"}"#),Engine::Cycles,Device::Cpu,64,true).is_err());
 assert!(AdvancedRender::parse(Some(r#"{"eevee_raytracing":true}"#),Engine::Eevee,Device::Cpu,64,false).is_ok());
 assert!(AdvancedRender::parse(Some(r#"{"adaptive":{"enabled":true}}"#),Engine::Eevee,Device::Cpu,64,false).is_err());
}
#[derive(Clone,Copy,Debug,Deserialize)]#[serde(rename_all="lowercase")]
enum View{Nadir,Oblique}
impl View{fn name(self)->&'static str{match self{Self::Nadir=>"nadir",Self::Oblique=>"oblique"}}}
#[derive(Clone,Debug,Deserialize)]#[serde(deny_unknown_fields)]
pub(super) struct Request{
 id:String,z:u8,x:u32,y:u32,layers:Vec<String>,#[serde(default)]revision:Option<String>,
 engine:Engine,device:Device,denoise:bool,view:View,size:u16,samples:u16,fallback_height:u16,
}
fn valid_id(id:&str)->bool{id.len()==32&&id.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))}
fn valid_layers(layers:&[String])->bool{
 !layers.is_empty()&&layers.len()<=128&&layers.iter().all(|id|!id.is_empty()&&id.len()<=256&&!id.contains(',')&&!id.chars().any(char::is_control))&&layers.iter().collect::<std::collections::HashSet<_>>().len()==layers.len()
}
impl Request{
 fn validate(&self,app:&Shared,cfg:&Config)->ApiResult<()> {
  if !valid_id(&self.id)||!(11..=22).contains(&self.z)||!(64..=cfg.max_size).contains(&self.size)||!(1..=4096).contains(&self.samples)||!(1..=300).contains(&self.fallback_height)||!valid_layers(&self.layers){return Err(bad("invalid Blender job settings"))}
  map_tile_render_gpu::tile::Tile::new(self.z,self.x,self.y).map_err(bad)?;
  if self.layers.iter().any(|id|!app.ids.contains_key(id)){return Err(bad("unknown saved project layer"))}
  if let (Some(expected),Some(active))=(&self.revision,&app.project_revision){if expected!=active{return Err(ApiError(StatusCode::CONFLICT,"saved project revised; reload before Blender preview".into()))}}
  Ok(())
 }
}
#[derive(Clone)]
struct JobState{stage:&'static str,error:Option<&'static str>,metadata:Option<Value>}
struct Job{scope:String,revision:Option<String>,id:String,req:Request,dir:tempfile::TempDir,state:Mutex<JobState>,cancel:AtomicBool,notify:Notify}
impl Job{
 fn new(scope:&str,revision:Option<String>,req:Request)->ApiResult<Arc<Self>>{
  let dir=tempfile::Builder::new().prefix("rustmap-blender-").tempdir().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"could not allocate private Blender job storage".into()))?;
  Ok(Arc::new(Self{scope:scope.into(),revision,id:req.id.clone(),req,dir,state:Mutex::new(JobState{stage:"preparing",error:None,metadata:None}),cancel:AtomicBool::new(false),notify:Notify::new()}))
 }
 fn state(&self)->JobState{self.state.lock().unwrap_or_else(|p|p.into_inner()).clone()}
 fn terminal(&self)->bool{matches!(self.state().stage,"rendered"|"failed"|"cancelled")}
 fn set(&self,stage:&'static str,error:Option<&'static str>,metadata:Option<Value>){*self.state.lock().unwrap_or_else(|p|p.into_inner())=JobState{stage,error,metadata};}
 fn cancelled(&self)->bool{self.cancel.load(Ordering::Acquire)}
 async fn wait_cancelled(&self){while !self.cancelled(){self.notify.notified().await;}}
 fn status(&self)->Value{let s=self.state();json!({"id":self.id,"state":s.stage,"error":s.error,"metadata":s.metadata,"project":self.scope,"revision":self.revision,"xyz":[self.req.z as u32,self.req.x,self.req.y],"engine":self.req.engine.name()})}
}
struct PreparingGuard{job:Arc<Job>,handed_off:bool}
impl Drop for PreparingGuard{fn drop(&mut self){if !self.handed_off&&!self.job.terminal(){if self.job.cancelled()||admission::client_cancelled(){self.job.set("cancelled",None,None)}else{self.job.set("failed",Some("native_glb_preparation_failed"),None)}}}}
fn reserve(job:Arc<Job>)->ApiResult<PreparingGuard>{
 let mut current=ACTIVE.lock().unwrap_or_else(|p|p.into_inner());
 if current.as_ref().is_some_and(|x|!x.terminal()){return Err(ApiError(StatusCode::CONFLICT,"one Blender operator job is already active".into()))}
 *current=Some(job.clone());Ok(PreparingGuard{job,handed_off:false})
}
fn lookup(scope:&str,id:&str)->ApiResult<Arc<Job>>{
 if !valid_id(id){return Err(bad("invalid Blender job identifier"))}
 ACTIVE.lock().unwrap_or_else(|p|p.into_inner()).as_ref().filter(|j|j.scope==scope&&j.id==id).cloned().ok_or_else(||ApiError(StatusCode::NOT_FOUND,"Blender project job not found".into()))
}

pub(super) async fn start(scope:&str,headers:&HeaderMap,peer:SocketAddr,app:Shared,req:Request)->ApiResult<Response>{
 let cfg=authorize(headers,peer,true)?;if app.project_slug.as_deref()!=Some(scope){return Err(ApiError(StatusCode::FORBIDDEN,"Blender requires a saved project scope".into()))}
 req.validate(&app,&cfg)?;let mut guard=reserve(Job::new(scope,app.project_revision.clone(),req.clone())?)?;
 let job=guard.job.clone();
 // This call stays inside the admitted HTTP native render task. Never drop a
 // running terrain/SQL/native export future just to release an external job.
 let params:oblique::Params=serde_json::from_value(json!({"layers":req.layers.join(","),"fallback_height":req.fallback_height})).map_err(|_|bad("invalid Blender scene selector"))?;
 let response=oblique::live(State(app),AxPath((req.z,req.x,req.y,"model.glb".into())),Query(params)).await?;
 let terrain=response.headers().get("x-map-3d-terrain-surface").and_then(|v|v.to_str().ok()).map(str::to_owned);
 let grounding=response.headers().get("x-map-3d-terrain-grounding").and_then(|v|v.to_str().ok()).map(str::to_owned);
 let bytes=to_bytes(response.into_body(),MAX_GLB).await.map_err(|_|ApiError(StatusCode::PAYLOAD_TOO_LARGE,"native Blender GLB exceeds transfer capacity; no geometry trimmed".into()))?;
 if bytes.len()<20||&bytes[..4]!=b"glTF"||u32::from_le_bytes(bytes[8..12].try_into().unwrap())as usize!=bytes.len(){return Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR,"invalid native GLB response".into()))}
 if job.cancelled()||admission::client_cancelled(){job.set("cancelled",None,None);return Ok(no_store((StatusCode::ACCEPTED,Json(job.status())).into_response()))}
 let source_hash=Sha256::digest(&bytes).iter().map(|b|format!("{b:02x}")).collect::<String>();
 tokio::fs::write(job.dir.path().join("scene.glb"),&bytes).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"could not stage native Blender GLB".into()))?;
 tokio::fs::write(job.dir.path().join("render.py"),SCRIPT).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"could not stage fixed Blender worker".into()))?;
 tokio::fs::write(job.dir.path().join("water_material.py"),WATER_SCRIPT).await.map_err(|_|disabled())?;
 if job.cancelled()||admission::client_cancelled(){job.set("cancelled",None,None);return Ok(no_store((StatusCode::ACCEPTED,Json(job.status())).into_response()))}
 job.set("rendering",None,None);guard.handed_off=true;
 let task=job.clone();tokio::spawn(async move{
  let result=tokio::select!{biased;_=task.wait_cancelled()=>Err("cancelled"),guard=tokio::time::timeout(cfg.timeout,PROCESS.lock())=>match guard{Ok(_guard)=>run_blender(&task,&cfg,None).await,Err(_)=>Err("render_timeout")}};
  match result{Ok(meta) if !task.cancelled()=>task.set("rendered",None,Some(json!({"source_sha256":source_hash,"terrain_surface":terrain,"terrain_grounding":grounding,"render":meta,"synthetic_scene_not_satellite":true}))),Ok(_)=>task.set("cancelled",None,None),Err("cancelled")=>task.set("cancelled",None,None),Err(code)=>task.set("failed",Some(code),None)}
 });
 Ok(no_store((StatusCode::ACCEPTED,Json(job.status())).into_response()))
}

async fn drain(mut input:impl AsyncRead+Unpin)->Vec<u8>{let mut tail=Vec::new();let mut buf=[0u8;4096];while let Ok(n)=input.read(&mut buf).await{if n==0{break}let extra=tail.len().saturating_add(n).saturating_sub(LOG_TAIL);if extra>0{tail.drain(..extra.min(tail.len()));}tail.extend_from_slice(&buf[..n]);}tail}
fn worker_failure(log:&str)->&'static str{
 let lower=log.to_ascii_lowercase();
 if lower.contains("physical forest memory capacity exceeded"){"forest_proxy_memory_exhausted"}
 else if lower.contains("failed to denoise")||lower.contains("openimagedenoise support")||lower.contains("requested denoiser unavailable"){"denoiser_unavailable"}
 else if lower.contains("requested advanced setting unavailable"){ "advanced_renderer_option_unavailable" }
 else if lower.contains("out of memory")||lower.contains("cuda_error_out_of_memory")||lower.contains("gl_out_of_memory"){"device_memory_exhausted"}
 else if lower.contains("no matching device")||lower.contains("unsupported device backend")||lower.contains("no compatible gpus"){"device_unavailable"}
 else if lower.contains("egl_bad")||lower.contains("failed to create opengl context")||lower.contains("could not create gl context")||lower.contains("failed to initialize egl")||lower.contains("unable to open a display"){"graphics_context_unavailable"}
 else if lower.contains("segmentation fault")||lower.contains("segfault"){"blender_worker_crash"}
 else{"blender_worker_failed"}
}
#[cfg(test)]
#[test]
fn blender_worker_error_classifies_safe_signatures(){
 for (text,code) in [("physical forest memory capacity exceeded: private filename","forest_proxy_memory_exhausted"),("CUDA_ERROR_OUT_OF_MEMORY: private filename","device_memory_exhausted"),("EGL_BAD_ALLOC: private path","graphics_context_unavailable"),("No matching device (driver details)","device_unavailable"),("Failed to denoise","denoiser_unavailable"),("Segmentation fault","blender_worker_crash"),("unknown password=SECRET","blender_worker_failed")]{assert_eq!(worker_failure(text),code);}
}
async fn run_blender(job:&Job,cfg:&Config,xyz:Option<&XyzSettings>)->Result<Value,&'static str>{
 if job.cancelled(){return Err("cancelled")}
 let dir=job.dir.path();
 if xyz.is_some(){tokio::fs::write(dir.join("weather_volume.py"),WEATHER_VOLUME_SCRIPT).await.map_err(|_|"weather_script_staging_failed")?;}
 if xyz.is_some(){tokio::fs::write(dir.join("night_lighting.py"),NIGHT_LIGHT_SCRIPT).await.map_err(|_|"night_light_staging_failed")?;}
 for (name,data) in GROUND_ASSETS.into_iter().chain(FOREST_MODELS){tokio::fs::write(dir.join(name),data).await.map_err(|_|"ground_asset_staging_failed")?;}
 tokio::fs::write(dir.join("forest_proxies.py"),FOREST_SCRIPT).await.map_err(|_|"forest_proxy_staging_failed")?;
 let source=dir.join("scene.glb");let script=dir.join("render.py");let output=dir.join("preview.png");let req=&job.req;
 let mut cmd=Command::new(&cfg.executable);cmd.current_dir(dir).kill_on_drop(true).env_clear().stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
 // Preserve only normal OS/graphics loader settings. Database/API
 // credentials must never be inherited by the render subprocess.
 for key in ["PATH","SystemRoot","WINDIR","TEMP","TMP","TMPDIR","LD_LIBRARY_PATH","DISPLAY","WAYLAND_DISPLAY","XDG_RUNTIME_DIR","CUDA_VISIBLE_DEVICES","NVIDIA_VISIBLE_DEVICES","NVIDIA_DRIVER_CAPABILITIES","VK_ICD_FILENAMES","VK_DRIVER_FILES","LIBGL_ALWAYS_SOFTWARE","MESA_LOADER_DRIVER_OVERRIDE"]{if let Some(value)=std::env::var_os(key){cmd.env(key,value);}}
 cmd.env("HOME",dir).env("USERPROFILE",dir).env("XDG_CONFIG_HOME",dir.join("config")).env("XDG_CACHE_HOME",dir.join("cache")).env("BLENDER_USER_CONFIG",dir.join("blender-config"));
 cmd.args(["--background","--factory-startup","--disable-autoexec","--python-exit-code","1","--threads","4","--python"]).arg(script).args(["--","--source"]).arg(source).arg("--output").arg(&output)
 .arg("--engine").arg(req.engine.name()).arg("--device").arg(if matches!(req.engine,Engine::Eevee){"auto"}else{req.device.name()}).arg("--size").arg(req.size.to_string()).arg("--samples").arg(req.samples.to_string()).arg("--view").arg(req.view.name());
 if !req.denoise{cmd.arg("--no-denoise");}
 if let Some(xyz)=xyz{
  cmd.arg("--xyz-span").arg(xyz.span.to_string()).arg("--xyz-tilt").arg(xyz.camera.tilt.to_string()).arg("--xyz-azimuth").arg(xyz.camera.azimuth.to_string());
  cmd.arg("--xyz-weather").arg(weather_name(xyz.weather)).arg("--xyz-weather-intensity").arg(xyz.weather.intensity.to_string())
   .arg("--xyz-weather-seed").arg(xyz.weather.seed.to_string()).arg("--xyz-cloud-type").arg(cloud_name(xyz.cloud))
   .arg("--xyz-fog-height-m").arg(xyz.fog_height_m.to_string()).arg("--xyz-fog-visibility-m").arg(xyz.fog_visibility_m.to_string()).arg("--xyz-weather-anisotropy").arg(xyz.weather_anisotropy.to_string());
  let solar=xyz.illumination;
  cmd.arg("--xyz-sun").args(solar.shadow_direction().map(|v|v.to_string())).arg("--xyz-sun-color").args(solar.direct_rgb.map(|v|v.to_string()))
   .arg("--xyz-energy").arg((solar.energy*(0.5+f32::from(xyz.lighting.shadow)/100.)).to_string())
   .arg("--xyz-ambient-color").args(solar.ambient_rgb.map(|v|v.to_string()))
   .arg("--xyz-ambient").arg((solar.ambient_power*f32::from(xyz.lighting.ambient)/50.).to_string())
   .arg("--xyz-sun-angle").arg((0.005+f32::from(xyz.lighting.softness)*0.02).to_string())
   .arg("--xyz-artificial-light").arg(solar.artificial.to_string())
   .arg("--xyz-sky-model").arg(xyz.sky.model).arg("--xyz-sky-strength").arg(xyz.sky.strength.to_string())
   .arg("--xyz-sky-air").arg(xyz.sky.air.to_string()).arg("--xyz-sky-dust").arg(xyz.sky.dust.to_string())
   .arg("--xyz-sky-direction").args(solar.direction.map(|v|v.to_string()));
  if solar.night{cmd.arg("--xyz-night");}
  if xyz.empty{cmd.arg("--xyz-empty");}
  if xyz.advanced!=AdvancedRender::default(){cmd.arg("--advanced-json").arg(xyz.advanced.json());}
 }
 let request_id=observability::request_id();let started=Instant::now();
 tracing::debug!(target:observability::TARGET,request_id,stage="blender_worker",engine=req.engine.name(),device=req.device.name(),tile_z=req.z,tile_x=req.x,tile_y=req.y,samples=req.samples,size=req.size,mode=if xyz.is_some(){"xyz"}else{"preview"},"blender_worker_start");
 let mut child=cmd.spawn().map_err(|e|{tracing::warn!(target:observability::TARGET,request_id,stage="blender_launch",engine=req.engine.name(),device=req.device.name(),error_class="blender_launch_failed",io_kind=?e.kind(),"blender_worker_failure");"blender_launch_failed"})?;
 let stdout=tokio::spawn(drain(child.stdout.take().ok_or("blender_output_pipe_failed")?));let stderr=tokio::spawn(drain(child.stderr.take().ok_or("blender_output_pipe_failed")?));
 let client_wait=async{if xyz.is_some(){let _=admission::client_wait(std::future::pending::<()>()).await;}else{std::future::pending::<()>().await}};
 let outcome=tokio::select!{biased;_=client_wait=>Err("cancelled"),_=job.wait_cancelled()=>Err("cancelled"),_=tokio::time::sleep(cfg.timeout)=>Err("render_timeout"),status=child.wait()=>status.map_err(|_|"blender_wait_failed")};
 if outcome.is_err(){let _=child.kill().await;}
 // The fixed script never spawns external commands. Avoid retaining pipe
 // readers indefinitely if a driver itself keeps a descriptor open.
 async fn joined(mut task:tokio::task::JoinHandle<Vec<u8>>)->Vec<u8>{match tokio::time::timeout(Duration::from_secs(2),&mut task).await{Ok(Ok(v))=>v,_=>{task.abort();Vec::new()}}}
 let out=joined(stdout).await;let err=joined(stderr).await;
 // Device status is written by the fixed script before GPU render, so a
 // cancelled or failed render still reports actual device configuration.
 let device_path=dir.join("preview.png.device.json");
 if let Ok(stat)=tokio::fs::metadata(&device_path).await{if stat.len()<=MAX_META{if let Ok(bytes)=tokio::fs::read(&device_path).await{if let Ok(v)=serde_json::from_slice::<Value>(&bytes){
  let selected=v["selection"].as_str().unwrap_or("unknown");let count=v["devices"].as_array().map_or(0,Vec::len);
  let names=v["devices"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|n|!n.is_empty()&&n.len()<=96&&n.bytes().all(|b|b.is_ascii_alphanumeric()||b" ._()-+[]".contains(&b))).take(16).collect::<Vec<_>>();
  tracing::info!(target:observability::TARGET,request_id,stage="blender_device_configured",engine=req.engine.name(),requested_device=req.device.name(),selected_device=%selected,matching_devices=count,device_names=?names,"Blender device selected before rendering");
 }}}}
 // Never print the raw Blender/Python/driver output: it may contain local
 // paths and model/source names. Log the verified signature, exit status,
 // signal, bounds, and the request/tile instead.
 let status=outcome.map_err(|reason|{tracing::warn!(target:observability::TARGET,request_id,stage="blender_worker",engine=req.engine.name(),device=req.device.name(),tile_z=req.z,tile_x=req.x,tile_y=req.y,error_class=reason,elapsed_ms=started.elapsed().as_secs_f64()*1000.,stdout_tail_bytes=out.len(),stderr_tail_bytes=err.len(),"blender_worker_failure");reason})?;
 if !status.success(){let log=format!("{}\n{}",String::from_utf8_lossy(&out),String::from_utf8_lossy(&err));let reason=worker_failure(&log);
  #[cfg(unix)] let signal={use std::os::unix::process::ExitStatusExt;status.signal().unwrap_or(0)};
  #[cfg(not(unix))] let signal=0;
  tracing::warn!(target:observability::TARGET,request_id,stage="blender_worker",engine=req.engine.name(),device=req.device.name(),tile_z=req.z,tile_x=req.x,tile_y=req.y,error_class=reason,exit_code=status.code().unwrap_or(-1),signal,elapsed_ms=started.elapsed().as_secs_f64()*1000.,stdout_tail_bytes=out.len(),stderr_tail_bytes=err.len(),"blender_worker_failure");return Err(reason)
 }
 let meta_path=dir.join("preview.png.json");if tokio::fs::metadata(&meta_path).await.map_err(|_|"missing_blender_metadata")?.len()>MAX_META{return Err("invalid_blender_metadata")}
 let meta:Value=serde_json::from_slice(&tokio::fs::read(meta_path).await.map_err(|_|"missing_blender_metadata")?).map_err(|_|"invalid_blender_metadata")?;
 if meta.get("engine").and_then(Value::as_str)!=Some(req.engine.name())||meta.get("size").and_then(Value::as_u64)!=Some(req.size as u64)||meta.get("samples").and_then(Value::as_u64)!=Some(req.samples as u64)||meta.get("denoise").and_then(Value::as_bool)!=Some(matches!(req.engine,Engine::Cycles)&&req.denoise)||meta.get("source_faces").and_then(Value::as_u64).is_none(){return Err("invalid_blender_metadata")}
 if let Some(xyz)=xyz{
  let expected=serde_json::to_value(xyz.advanced).map_err(|_|"invalid_blender_advanced_metadata")?;
  if meta["advanced"]!=expected{return Err("invalid_blender_advanced_metadata")}
  if let Some(f)=xyz.advanced.focus{
   let focus=&meta["focus_effective"];
   if focus["model"].as_str()!=Some("native_cycles_orthographic_dof")||
    !focus["focus_distance_projected_m"].as_f64().is_some_and(|v|v.is_finite()&&v>0.)||
    !focus["virtual_aperture_m"].as_f64().is_some_and(|v|(v-f64::from(f.aperture_cm)/100.).abs()<0.0001)||
    !focus["focus_height_source_relative_m"].as_f64().is_some_and(|v|v.is_finite()&&f.height_m.is_none_or(|h|(v-f64::from(h)).abs()<0.01))||
    !focus["ortho_scale"].as_f64().is_some_and(|v|(v-xyz.span).abs()<=xyz.span*1e-6+0.001){return Err("invalid_blender_focus_metadata")}
  }
  tracing::info!(target:observability::TARGET,request_id,stage="blender_advanced_settings",engine=req.engine.name(),settings=%expected,"Blender renderer settings verified");
  let weather=&meta["weather_volume"];
  if volumetric_weather_active(xyz.weather){
   if weather["mode"].as_str()!=Some("blender-participating-media-synthetic")
    ||weather["weather"].as_str()!=Some(weather_name(xyz.weather))
    ||weather["seed"].as_u64()!=Some(u64::from(xyz.weather.seed))
    ||weather["intensity"].as_u64()!=Some(u64::from(xyz.weather.intensity))
    ||weather["fog"]["height_agl_m"].as_u64()!=Some(u64::from(xyz.fog_height_m))
    ||weather["fog"]["visibility_m"].as_u64()!=Some(u64::from(xyz.fog_visibility_m))
    ||weather["volume_objects"].as_u64().unwrap_or(0)==0{return Err("invalid_blender_weather_metadata")}
  }else if weather["volume_objects"].as_u64()!=Some(0){return Err("invalid_blender_weather_metadata")}
 }
 check_png(&output,req.size).await?;
 let ground=&meta["ground_material_detail"];
 let raw_ground_count=ground["profiles"].as_object().into_iter().flat_map(|m|m.values()).filter(|p|p["albedo_base"]=="raw_vertex_paint").map(|p|p["materials"].as_u64().unwrap_or(0)).sum::<u64>();
 tracing::debug!(target:observability::TARGET,request_id,stage="blender_ground_material",tile_z=req.z,projected_footprint_m=ground["projected_footprint_m"].as_f64().unwrap_or(0.),raw_vertex_paint_materials=raw_ground_count,backdrop_contrast_fraction=ground["profiles"]["unclassified backdrop"]["optical_contrast_fraction"].as_f64().unwrap_or(0.),"blender_ground_optics");
 tracing::debug!(target:observability::TARGET,request_id,stage="blender_worker",engine=req.engine.name(),device=req.device.name(),tile_z=req.z,tile_x=req.x,tile_y=req.y,samples=req.samples,source_faces=meta["source_faces"].as_u64().unwrap_or(0),classified_ground_materials=meta["ground_material_detail"]["classified_materials"].as_u64().unwrap_or(0),physical_forest_instances=meta["physical_forest"]["instances"].as_u64().unwrap_or(0),forest_shared_meshes=meta["physical_forest"]["shared_meshes"].as_u64().unwrap_or(0),forest_shared_model_faces=meta["physical_forest"]["shared_model_faces"].as_u64().unwrap_or(0),forest_unshared_equivalent_faces=meta["physical_forest"]["unshared_equivalent_faces"].as_u64().unwrap_or(0),forest_conflicting_roots=meta["physical_forest"]["source_conflict_roots_excluded"].as_u64().unwrap_or(0),sky_model=meta["sky"]["model"].as_str().unwrap_or("uniform"),night_window_faces=meta["night_lighting"]["window_faces"].as_u64().unwrap_or(0),night_entrance_faces=meta["night_lighting"]["entrance_faces"].as_u64().unwrap_or(0),night_street_lamps=meta["night_lighting"]["street_lamps"].as_u64().unwrap_or(0),night_vehicle_headlights=meta["night_lighting"]["vehicle_headlights"].as_u64().unwrap_or(0),night_vehicle_taillight_faces=meta["night_lighting"]["vehicle_taillight_faces"].as_u64().unwrap_or(0),weather_volume_objects=meta["weather_volume"]["volume_objects"].as_u64().unwrap_or(0),weather_mode=meta["weather_volume"]["mode"].as_str().unwrap_or("unknown"),fog_grounding=meta["weather_volume"]["fog"]["grounding"].as_str().unwrap_or("none"),fog_height_m=meta["weather_volume"]["fog"]["height_agl_m"].as_f64().unwrap_or(0.),fog_visibility_m=meta["weather_volume"]["fog"]["visibility_m"].as_u64().unwrap_or(0),water_materials=meta["water"]["water_materials"].as_u64().unwrap_or(0),shore_mode=meta["water"]["shore_mode"].as_str().unwrap_or("unknown"),elapsed_ms=started.elapsed().as_secs_f64()*1000.,"blender_worker_complete");Ok(meta)
}
async fn check_png(path:&std::path::Path,size:u16)->Result<(),&'static str>{
 let mut f=tokio::fs::File::open(path).await.map_err(|_|"missing_blender_png")?;let len=f.metadata().await.map_err(|_|"invalid_blender_png")?.len();if !(24..=MAX_PNG).contains(&len){return Err("invalid_blender_png")}
 let mut header=[0u8;24];f.read_exact(&mut header).await.map_err(|_|"invalid_blender_png")?;
 if &header[..8]!=b"\x89PNG\r\n\x1a\n"||&header[12..16]!=b"IHDR"||u32::from_be_bytes(header[16..20].try_into().unwrap())!=size as u32||u32::from_be_bytes(header[20..24].try_into().unwrap())!=size as u32{return Err("invalid_blender_png")};Ok(())
}
/// Server-configured default only. Strict hardware mode never silently
/// falls back to CPU; an unrecognized device fails explicitly.
fn default_device()->String{
 if let Ok(v)=std::env::var("MAP_BLENDER_DEVICE"){return v}
 if !map_tile_render_gpu::gpu::hardware_required().unwrap_or(true){return "cpu".into()}
 match std::env::var("MAP_GPU_VENDOR").as_deref(){Ok("nvidia")=>"cuda",Ok("amd")=>"hip",Ok("intel")=>"oneapi",_=>"unconfigured"}.into()
}
/// Independent Blender light controls. The native/Live renderer's legacy
/// solar enum remains unchanged. Percentages scale the selected preset;
/// angles override only direction, not inferred time or weather.
#[derive(Clone,Copy,Debug)]
pub(super) struct BlenderIllumination{
 profile:&'static str, direction:[f64;3], direct_rgb:[f32;3], energy:f32,
 ambient_rgb:[f32;3], ambient_power:f32, artificial:f32, night:bool,
}
impl BlenderIllumination{
 pub(super) fn validated(light:map_tile_render_gpu::engine::oblique_raster::Lighting,profile:&str,azimuth:Option<u16>,elevation:Option<u8>,strength:u16,artificial:u16)->ApiResult<Self>{
  use map_tile_render_gpu::engine::oblique_raster::Lighting;
  if azimuth.is_some_and(|v|v>359)||elevation.is_some_and(|v|v>90)||strength>200||artificial>200||azimuth.is_some()!=elevation.is_some(){return Err(bad("Blender sun angles require azimuth 0..359 and elevation 0..90, light strengths 0..200"))}
  let night=light==Lighting::Night;
  let solar=light.solar();let mut result=Self{profile:"preset",direction:solar.direction,direct_rgb:solar.direct_rgb,energy:solar.intensity,ambient_rgb:solar.ambient_rgb,ambient_power:1.,artificial:f32::from(artificial)/100.,night};
  // Truly dark moonless night: no hidden sunlight, very weak sky fill.
  match profile{
   "preset" if night=>{result.energy=0.;result.ambient_rgb=[0.018,0.026,0.065];result.ambient_power=0.025;},
   "preset"=>{},
   "moonlight" if night=>{result.profile="moonlight";result.direction=[0.60,0.35,0.7193747285];result.direct_rgb=[0.65,0.79,1.];result.energy=0.035;result.ambient_rgb=[0.05,0.08,0.18];result.ambient_power=0.045;},
   "blue_hour" if night=>{result.profile="blue_hour";result.direction=[-0.77,-0.52,0.368];result.direct_rgb=[0.55,0.72,1.];result.energy=0.045;result.ambient_rgb=[0.21,0.30,0.58];result.ambient_power=0.22;},
   "overcast" if !night=>{result.profile="overcast";result.direct_rgb=[0.92,0.96,1.];result.energy=0.12;result.ambient_rgb=[0.52,0.57,0.66];result.ambient_power=1.15;},
   _=>return Err(bad("invalid Blender illumination profile for selected day/night mode")),
  }
  if let (Some(a),Some(e))=(azimuth,elevation){let a=f64::from(a).to_radians();let h=f64::from(e).to_radians();result.direction=[a.sin()*h.cos(),a.cos()*h.cos(),h.sin()];if e==0{result.energy=0.;}}
  // Stable unit vector; a horizon source with zero energy has no shadow.
  let norm=result.direction[0].hypot(result.direction[1]).hypot(result.direction[2]);result.direction=result.direction.map(|v|v/norm);
  result.energy*=f32::from(strength)/100.;
  Ok(result)
 }
 pub(super) fn shadow_direction(self)->[f64;3]{if self.energy>0.&&self.direction[2]>0.{self.direction}else{[0.,0.,1.]}}
 pub(super) fn fixtures(self)->bool{self.night&&self.artificial>0.}
 fn paper(self)->[u8;3]{if !self.night{[229,231,211]}else if self.profile=="blue_hour"{[10,16,30]}else if self.profile=="moonlight"{[4,6,12]}else{[1,2,4]}}
}
#[derive(Clone,Copy,Debug)]
struct SkyEnvironment{model:&'static str,strength:u16,air:u16,dust:u16}
impl SkyEnvironment{
 fn validated(model:&str,strength:u16,air:u16,dust:u16,engine:Engine,night:bool)->ApiResult<Self>{
  if strength>200||air>200||dust>1000{return Err(bad("Blender sky strength and air 0..200, dust 0..1000 required"))}
  let model=match model{"uniform"=>"uniform","nishita" if night=>"uniform","nishita" if matches!(engine,Engine::Cycles)=>"nishita","nishita"=>return Err(bad("Nishita sky requires Blender Cycles")),_=>return Err(bad("invalid Blender sky model"))};
  Ok(Self{model,strength,air,dust})
 }
}
pub(super) struct XyzSettings{cfg:Config,engine:Engine,device:Device,samples:u16,denoise:bool,advanced:AdvancedRender,camera:map_tile_render_gpu::engine::oblique_raster::Camera,light:map_tile_render_gpu::engine::oblique_raster::Lighting,span:f64,rect:TileRect,sensor:Sensor,weather:WeatherOptions,cloud:CloudType,lighting:LightingOptions,fog_height_m:u16,fog_visibility_m:u16,weather_anisotropy:u8,illumination:BlenderIllumination,sky:SkyEnvironment,empty:bool}
pub(super) fn xyz_settings(headers:&HeaderMap,peer:SocketAddr,engine:&str,device:Option<&str>,samples:Option<u16>,denoise:bool,quality:&str,camera:map_tile_render_gpu::engine::oblique_raster::Camera,light:map_tile_render_gpu::engine::oblique_raster::Lighting,rect:TileRect,sensor:Sensor,weather:WeatherOptions,cloud:CloudType,lighting:LightingOptions,fog_height_m:u16,fog_visibility_m:u16,weather_anisotropy:u8,illumination:BlenderIllumination,advanced:Option<&str>,sky_model:&str,sky_strength:u16,sky_air:u16,sky_dust:u16)->ApiResult<XyzSettings>{
 let cfg=authorize(headers,peer,false)?;
 if !(5..=1000).contains(&fog_height_m)||!(20..=5000).contains(&fog_visibility_m)||weather_anisotropy>85{return Err(bad("Blender fog_height_m 5..1000, fog_visibility_m 20..5000, weather_anisotropy 0..85 required"))}
 let engine=match engine{"cycles"=>Engine::Cycles,"eevee"=>Engine::Eevee,_=>return Err(bad("invalid Blender renderer"))};
 let sky=SkyEnvironment::validated(sky_model,sky_strength,sky_air,sky_dust,engine,illumination.night)?;
 let default=default_device();
 let device=match device.unwrap_or(&default){ "cpu"=>Device::Cpu,"cuda"=>Device::Cuda,"optix"=>Device::Optix,"hip"=>Device::Hip,"oneapi"=>Device::Oneapi,"metal"=>Device::Metal,_ if matches!(engine,Engine::Eevee)=>Device::Cpu,_=>return Err(bad("Blender GPU device not configured; select explicit supported device"))};
 if matches!(engine,Engine::Cycles)&&matches!(device,Device::Cpu)&&map_tile_render_gpu::gpu::hardware_required().map_err(super::fail)?{return Err(bad("Blender CPU forbidden by strict hardware policy"))}
 if matches!(engine,Engine::Eevee)&&denoise{return Err(bad("Cycles denoising not supported by Eevee"))}
 let default_samples=match quality{"auto"=>16,"performance"=>4,"high"=>64,_=>return Err(bad("invalid 3D quality"))};
 let samples=samples.unwrap_or(default_samples);
 if !(1..=4096).contains(&samples)||usize::from(cfg.max_size)<rect.size(){return Err(bad("invalid Blender XYZ samples or render capacity; reduce viewport size or raise configured Blender maximum"))}
 let advanced=AdvancedRender::parse(advanced,engine,device,samples,denoise)?;
 if let Some(f)=advanced.focus{
  if camera.tilt!=0{return Err(bad("Cycles focus requires nadir orthographic XYZ projection"))}
  if f.mode==FocusMode::Cloud&&(!matches!(weather.weather,1|3|4)||weather.intensity==0){return Err(bad("Cycles cloud focus requires an active cloud volume"))}
 }
 Ok(XyzSettings{cfg,engine,device,samples,denoise,advanced,camera,light,span:0.,rect,sensor,weather,cloud,lighting,fog_height_m,fog_visibility_m,weather_anisotropy,illumination,sky,empty:false})
}
pub(super) async fn xyz_slot(s:&XyzSettings)->ApiResult<tokio::sync::MutexGuard<'static,()>>{
 admission::client_wait(tokio::time::timeout(s.cfg.timeout,PROCESS.lock())).await.ok_or_else(||ApiError(StatusCode::SERVICE_UNAVAILABLE,"Blender tile cancelled".into()))?.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"Blender tile queue timeout".into()))
}
pub(super) async fn xyz_render(app:&Shared,t:map_tile_render_gpu::tile::Tile,ids:Vec<usize>,response:Response,s:&XyzSettings)->ApiResult<Response>{
 let surface=response.headers().get("x-map-3d-terrain-surface").cloned();
 let grounding=response.headers().get("x-map-3d-terrain-grounding").cloned();
 let reference_method=response.headers().get("x-map-3d-reference-method").cloned();
 let reference_m=response.headers().get("x-map-3d-reference-m").cloned();
 let faces=response.headers().get("x-map-3d-source-faces").cloned();
 let imagery=response.headers().get("x-map-imagery").cloned();
 let empty=faces.as_ref().and_then(|v|v.to_str().ok())==Some("0");
 // Only the internal projected native exporter can produce this Response.
 // It has already admitted and serialized exact GLB bytes under its RAM
 // budget, so a second stale fixed 128MiB cap must not reject valid geometry.
 let expected=response.headers().get("x-map-3d-projected-glb-bytes").and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<usize>().ok()).filter(|n|(20..=u32::MAX as usize).contains(n)).ok_or_else(||ApiError(StatusCode::INTERNAL_SERVER_ERROR,"missing projected GLB size".into()))?;
 let bytes=to_bytes(response.into_body(),expected).await.map_err(|_|ApiError(StatusCode::PAYLOAD_TOO_LARGE,"Blender projected GLB exceeds admitted byte length; no geometry trimmed".into()))?;
 if bytes.len()!=expected{return Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR,"projected GLB length mismatch".into()))}
 if bytes.len()<20||&bytes[..4]!=b"glTF"||u32::from_le_bytes(bytes[8..12].try_into().unwrap())as usize!=bytes.len(){return Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR,"invalid projected native GLB".into()))}
 let b=t.bounds();
 let s=XyzSettings{cfg:s.cfg.clone(),engine:s.engine,device:s.device,samples:s.samples,denoise:s.denoise,advanced:s.advanced,camera:s.camera,light:s.light,span:(b[2]-b[0])*s.rect.size() as f64/f64::from(t.size()),rect:s.rect,sensor:s.sensor,weather:s.weather,cloud:s.cloud,lighting:s.lighting,fog_height_m:s.fog_height_m,fog_visibility_m:s.fog_visibility_m,weather_anisotropy:s.weather_anisotropy,illumination:s.illumination,sky:s.sky,empty};
 // Cache exact generated source bytes plus renderer script, selected settings
 // and installed executable identity. This is process-local L1 only; no
 // durable cross-machine GPU reuse without actual adapter/driver attestation.
 let mut h=Sha256::new();h.update(b"blender-xyz-affine-v4-lighting-fog");h.update(&bytes);if let Some(v)=reference_method.as_ref(){h.update(v.as_bytes());}h.update(SCRIPT);h.update(WATER_SCRIPT);h.update(FOREST_SCRIPT);h.update(WEATHER_VOLUME_SCRIPT);h.update(NIGHT_LIGHT_SCRIPT);for(_,data)in GROUND_ASSETS.into_iter().chain(FOREST_MODELS){h.update(data);}h.update(s.cfg.executable.to_string_lossy().as_bytes());
 let exec=std::fs::metadata(&s.cfg.executable).map_err(|_|disabled())?;h.update(exec.len().to_le_bytes());
 if let Ok(modified)=exec.modified().and_then(|v|v.duration_since(std::time::UNIX_EPOCH).map_err(std::io::Error::other)){h.update(modified.as_nanos().to_le_bytes());}
 h.update(s.engine.name());h.update(s.device.name());h.update(s.samples.to_le_bytes());h.update([s.denoise as u8]);h.update(s.advanced.json());h.update(s.span.to_le_bytes());h.update(format!("{:?}",s.light));h.update([s.camera.tilt]);h.update(s.camera.azimuth.to_le_bytes());h.update(s.sensor.bytes());h.update(s.weather.bytes());h.update([s.cloud as u8]);h.update(s.lighting.bytes());h.update(s.fog_height_m.to_le_bytes());h.update(s.fog_visibility_m.to_le_bytes());h.update([s.weather_anisotropy]);h.update(format!("{:?}",s.illumination));h.update(format!("{:?}",s.sky));
 let key=super::tile_cache::Key::Oblique{version:18,tile:t,layers:ids,tilt:s.camera.tilt,azimuth:s.camera.azimuth,night:!s.light.is_daylight(),fallback:0,render_stamp:h.finalize().into(),source_stamp:None};
 let cacheable=true;
 let reply=|data:Vec<u8>,hit:bool|{let mut r=no_store(([(header::CONTENT_TYPE,"image/png")],data).into_response());let headers=r.headers_mut();headers.insert("x-map-3d-backend",format!("blender-{}",s.engine.name()).parse().unwrap());headers.insert("x-map-3d-blender-settings",s.advanced.json().parse().expect("fixed settings header"));headers.insert("x-map-3d-cache",if hit{"hit"}else{"rendered"}.parse().unwrap());headers.insert("x-map-3d-projection","EPSG:3857-ground-registered-affine".parse().unwrap());headers.insert("x-map-3d-device",if matches!(s.engine,Engine::Eevee){"graphics-auto"}else{s.device.name()}.parse().unwrap());headers.insert("x-map-imagery",imagery.clone().unwrap_or_else(||"synthetic-scene-not-satellite".parse().unwrap()));headers.insert("x-map-3d-lighting","blender-sun-ambient-approximate;native-ao-inactive;nadir-local-shadow-horizon".parse().unwrap());headers.insert("x-map-3d-sky",s.sky.model.parse().unwrap());headers.insert("x-map-3d-illumination",s.illumination.profile.parse().unwrap());headers.insert("x-map-3d-artificial-light",if s.illumination.fixtures(){"source-apertures-and-illustrative-building-entrances"}else{"off"}.parse().unwrap());headers.insert("x-map-3d-cloud-type",cloud_name(s.cloud).parse().unwrap());headers.insert("x-map-3d-atmosphere",if volumetric_weather_active(s.weather){"blender-participating-media-synthetic"}else{"clear"}.parse().unwrap());if let Some(v)=faces.clone(){headers.insert("x-map-3d-source-faces",v);}if matches!(s.sensor.mode,1|2|3){let g=s.sensor.sampling(t.z,s.rect.halo);for(key,value)in[("x-map-3d-gsd-requested-m",g.requested_ground_m),("x-map-3d-gsd-effective-ground-m",g.effective_ground_m),("x-map-3d-gsd-effective-projected-m",g.effective_projected_m),("x-map-3d-gsd-source-ground-m",g.source_ground_m)]{headers.insert(key,format!("{value:.4}").parse().unwrap());}headers.insert("x-map-3d-gsd-limit",g.limited.parse().unwrap());}if let Some(v)=surface.clone(){headers.insert("x-map-3d-terrain-surface",v);}if let Some(v)=grounding.clone(){headers.insert("x-map-3d-terrain-grounding",v);}if let Some(v)=reference_method.clone(){headers.insert("x-map-3d-reference-method",v);}if let Some(v)=reference_m.clone(){headers.insert("x-map-3d-reference-m",v);}r};
 if cacheable{if let Some(hit)=app.cache.lock().unwrap().get_fresh(&key){return Ok(reply((*hit).clone(),true))}}
 let req=Request{id:"0".repeat(32),z:t.z,x:t.x,y:t.y,layers:Vec::new(),revision:None,engine:s.engine,device:s.device,denoise:s.denoise,view:View::Nadir,size:s.rect.size() as u16,samples:s.samples,fallback_height:10};
 let job=Job::new(app.project_slug.as_deref().unwrap_or("configured"),app.project_revision.clone(),req)?;
 tokio::fs::write(job.dir.path().join("scene.glb"),bytes).await.map_err(|_|disabled())?;
 tokio::fs::write(job.dir.path().join("render.py"),SCRIPT).await.map_err(|_|disabled())?;
 tokio::fs::write(job.dir.path().join("water_material.py"),WATER_SCRIPT).await.map_err(|_|disabled())?;
 let meta=run_blender(&job,&s.cfg,Some(&s)).await.map_err(|code|if code=="forest_proxy_memory_exhausted"{
  ApiError::typed(StatusCode::SERVICE_UNAVAILABLE,"Blender XYZ: forest_proxy_memory_exhausted","forest_proxy_memory_exhausted",false).at("forest_instances",None)
 }else{ApiError(StatusCode::SERVICE_UNAVAILABLE,format!("Blender XYZ: {code}").into())})?;
 if meta["sky"]["model"].as_str()!=Some(s.sky.model){return Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR,"Blender did not attest requested sky model".into()))}
 if meta.get("xyz_projection").and_then(|x|x.get("crs")).and_then(Value::as_str)!=Some("EPSG:3857"){return Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR,"Blender did not attest XYZ projection".into()))}
 let raw=tokio::fs::read(job.dir.path().join("preview.png")).await.map_err(|_|disabled())?;
 let (rect,sensor,weather,light)=(s.rect,s.sensor,s.weather,s.light);let paper=s.illumination.paper();
 let data=tokio::task::spawn_blocking(move||->anyhow::Result<Vec<u8>>{
  let image=image::load_from_memory_with_format(&raw,image::ImageFormat::Png)?.to_rgba8();
  if image.dimensions()!=(rect.size() as u32,rect.size() as u32){anyhow::bail!("invalid Blender overscan dimensions")}
  let mut rgba=image.into_raw();
  // Blender world is used for lighting, not a substitute for missing mapped
  // surface data. Blend transparent background on the existing paper colour.
  for p in rgba.chunks_exact_mut(4){let a=u32::from(p[3]);for i in 0..3{p[i]=((u32::from(p[i])*a+u32::from(paper[i])*(255-a)+127)/255)as u8;}p[3]=255;}
  // Volume scattering, cloud shadows and fog are already integrated by
  // Blender. Do not apply a second native atmosphere or seasonal grade.
  // Keep the existing resolvable falling-particle effect only.
  oblique_weather::apply_precipitation_only(rect,light,weather,&mut rgba)?;
  let core=if sensor.mode!=0{oblique_sensor::apply_with_night(&rgba,rect,sensor,!light.is_daylight())?}else if rect.halo!=0{
   let n=rect.size();let side=256*usize::from(rect.span);let halo=usize::from(rect.halo);let mut core=Vec::with_capacity(side*side*4);for y in 0..side{let start=((y+halo)*n+halo)*4;core.extend_from_slice(&rgba[start..start+side*4]);}core
  }else{rgba};
  use image::ImageEncoder;let mut png=Vec::new();image::codecs::png::PngEncoder::new(&mut png).write_image(&core,256*u32::from(rect.span),256*u32::from(rect.span),image::ExtendedColorType::Rgba8)?;Ok(png)
 }).await.map_err(|_|disabled())?.map_err(super::fail)?;

 if cacheable&&!admission::client_cancelled(){app.cache.lock().unwrap().put(key,Arc::new(data.clone()));}
 Ok(reply(data,false))
}

/// Exact rectangular EPSG:3857 crop from one larger native-scale Blender render.
/// No stitched XYZ tiles: the enclosing square is only the camera footprint.
pub(super) struct ViewportWindow{pub tile:map_tile_render_gpu::tile::Tile,bbox:[f64;4],width:u32,height:u32}
impl ViewportWindow{
 pub(super) fn new(z:u8,raw:&str,width:u32,height:u32)->ApiResult<Self>{
  use map_tile_render_gpu::tile::{ORIGIN,Tile};
  if !(10..=22).contains(&z)||!(1..=4096).contains(&width)||!(1..=4096).contains(&height)||u64::from(width)*u64::from(height)>16_777_216{return Err(bad("viewport dimensions/zoom exceed supported capacity"))}
  let values=raw.split(',').map(str::parse::<f64>).collect::<Result<Vec<_>,_>>().map_err(|_|bad("invalid EPSG:3857 viewport bbox"))?;
  let bbox:[f64;4]=values.try_into().map_err(|_|bad("viewport bbox requires four coordinates"))?;
  let [w,s,e,n]=bbox;
  if !bbox.iter().all(|v|v.is_finite()&&v.abs()<=ORIGIN)||!(w<e&&s<n){return Err(bad("viewport bbox outside EPSG:3857 world"))}
  let count=1u32<<z;let step=2.*ORIGIN/f64::from(count);
  let minx=((w+ORIGIN)/step).floor()as u32;
  let miny=((ORIGIN-n)/step).floor()as u32;
  let maxx=(((e+ORIGIN)/step).ceil()as u32).min(count);
  let maxy=(((ORIGIN-s)/step).ceil()as u32).min(count);
  let span=maxx.saturating_sub(minx).max(maxy.saturating_sub(miny)).max(1);
  if span>16{return Err(bad("viewport footprint exceeds 16 native cells; reduce viewport size"))}
  let tile=Tile::viewport(z,minx.min(count-span),miny.min(count-span),span as u8).map_err(bad)?;
  Ok(Self{tile,bbox,width,height})
 }
}
fn viewport_pixels(src:&image::RgbaImage,window:&ViewportWindow)->anyhow::Result<image::RgbaImage>{
 let [w,s,e,n]=window.bbox;
 let left=window.tile.pixel([w,n]);let right=window.tile.pixel([e,s]);
 let side=window.tile.size();
 if src.dimensions()!=(side,side){anyhow::bail!("invalid enclosing viewport PNG dimensions")}
 let mut dest=image::RgbaImage::new(window.width,window.height);
 // Pixel center in the output maps to the identical EPSG:3857 center in
 // the source square. Interpolate only if the viewport is subpixel shifted.
 for y in 0..window.height{let sy=(left[1]+(f64::from(y)+0.5)*(right[1]-left[1])/f64::from(window.height)-0.5).clamp(0.,f64::from(side-1));let y0=sy.floor()as u32;let y1=(y0+1).min(side-1);let ty=sy.fract();
  for x in 0..window.width{let sx=(left[0]+(f64::from(x)+0.5)*(right[0]-left[0])/f64::from(window.width)-0.5).clamp(0.,f64::from(side-1));let x0=sx.floor()as u32;let x1=(x0+1).min(side-1);let tx=sx.fract();
   let a=src.get_pixel(x0,y0);let b=src.get_pixel(x1,y0);let c=src.get_pixel(x0,y1);let d=src.get_pixel(x1,y1);
   dest.put_pixel(x,y,image::Rgba(std::array::from_fn(|i|((f64::from(a[i])*(1.-tx)+f64::from(b[i])*tx)*(1.-ty)+(f64::from(c[i])*(1.-tx)+f64::from(d[i])*tx)*ty).round()as u8)));
  }
 }
 Ok(dest)
}
pub(super) async fn crop_viewport(response:Response,window:ViewportWindow)->ApiResult<Response>{
 let (parts,body)=response.into_parts();
 let bytes=to_bytes(body,128*1024*1024).await.map_err(|_|bad("viewport render PNG exceeds capacity"))?;
 let bbox=window.bbox;let dimensions=[window.width,window.height];let source_size=window.tile.size();
 let data=tokio::task::spawn_blocking(move||->anyhow::Result<Vec<u8>>{
  let image=image::load_from_memory_with_format(&bytes,image::ImageFormat::Png)?.to_rgba8();
  let cropped=viewport_pixels(&image,&window)?;
  use image::ImageEncoder;let mut png=Vec::new();image::codecs::png::PngEncoder::new(&mut png).write_image(cropped.as_raw(),window.width,window.height,image::ExtendedColorType::Rgba8)?;Ok(png)
 }).await.map_err(|_|disabled())?.map_err(super::fail)?;
 let mut out=Response::from_parts(parts,axum::body::Body::from(data));
 let headers=out.headers_mut();headers.remove(header::CONTENT_LENGTH);
 headers.insert("x-map-3d-render-mode","viewport".parse().unwrap());
 headers.insert("x-map-3d-viewport-bbox",format!("{},{},{},{}",bbox[0],bbox[1],bbox[2],bbox[3]).parse().unwrap());
 headers.insert("x-map-3d-viewport-size",format!("{}x{}",dimensions[0],dimensions[1]).parse().unwrap());
 headers.insert("x-map-3d-source-size",source_size.to_string().parse().unwrap());
 Ok(out)
}

pub(super) fn status(scope:&str,id:&str,headers:&HeaderMap,peer:SocketAddr)->ApiResult<Response>{authorize(headers,peer,false)?;Ok(no_store(Json(lookup(scope,id)?.status()).into_response()))}
pub(super) fn cancel(scope:&str,id:&str,headers:&HeaderMap,peer:SocketAddr)->ApiResult<Response>{
 authorize(headers,peer,true)?;let job=lookup(scope,id)?;let mut s=job.state.lock().unwrap_or_else(|p|p.into_inner());if matches!(s.stage,"rendered"|"failed"|"cancelled"){return Err(ApiError(StatusCode::CONFLICT,"Blender job already finished".into()))}job.cancel.store(true,Ordering::Release);job.notify.notify_one();s.stage="cancelling";drop(s);Ok(no_store((StatusCode::ACCEPTED,Json(job.status())).into_response()))
}
pub(super) async fn image(scope:&str,id:&str,headers:&HeaderMap,peer:SocketAddr)->ApiResult<Response>{
 authorize(headers,peer,false)?;let job=lookup(scope,id)?;if job.state().stage!="rendered"{return Err(ApiError(StatusCode::NOT_FOUND,"Blender preview not ready".into()))}let path=job.dir.path().join("preview.png");check_png(&path,job.req.size).await.map_err(|_|ApiError(StatusCode::NOT_FOUND,"Blender preview unavailable".into()))?;let bytes=tokio::fs::read(path).await.map_err(|_|ApiError(StatusCode::NOT_FOUND,"Blender preview unavailable".into()))?;Ok(no_store(([(header::CONTENT_TYPE,"image/png"),(header::X_CONTENT_TYPE_OPTIONS,"nosniff")],bytes).into_response()))
}

#[cfg(test)]mod tests{
 use super::*;
 #[test]fn blender_custom_sun_and_dark_night_validate(){
  use map_tile_render_gpu::engine::oblique_raster::Lighting;
  assert_eq!(SkyEnvironment::validated("nishita",100,100,100,Engine::Cycles,false).ok().unwrap().model,"nishita");
  assert_eq!(SkyEnvironment::validated("nishita",100,100,100,Engine::Cycles,true).ok().unwrap().model,"uniform");
  assert!(SkyEnvironment::validated("nishita",100,100,100,Engine::Eevee,false).is_err());
  assert!(SkyEnvironment::validated("nishita",201,100,100,Engine::Cycles,false).is_err());
  let night=BlenderIllumination::validated(Lighting::Night,"preset",None,None,100,100).ok().unwrap();assert_eq!(night.energy,0.);assert!(night.fixtures());assert_eq!(night.shadow_direction(),[0.,0.,1.]);
  let moon=BlenderIllumination::validated(Lighting::Night,"moonlight",Some(90),Some(30),100,0).ok().unwrap();assert!(!moon.fixtures());assert!(moon.energy>0.);assert!((moon.direction[0]-0.86602540378).abs()<1e-8);assert!((moon.direction[2]-0.5).abs()<1e-8);
  let horizon=BlenderIllumination::validated(Lighting::Day,"preset",Some(0),Some(0),100,100).ok().unwrap();assert_eq!(horizon.energy,0.);
  assert!(BlenderIllumination::validated(Lighting::Day,"moonlight",None,None,100,100).is_err());
  assert!(BlenderIllumination::validated(Lighting::Day,"preset",Some(360),Some(30),100,100).is_err());
  assert!(BlenderIllumination::validated(Lighting::Day,"preset",Some(0),None,100,100).is_err());
  assert!(BlenderIllumination::validated(Lighting::Day,"preset",None,None,201,100).is_err());
 }
 #[test]fn viewport_crop_uses_exact_native_pixel_centers(){
  use map_tile_render_gpu::tile::{Tile,ORIGIN};
  let z=17u8;let t=Tile::viewport(z,12345,45678,3).unwrap();let [w,_,_,n]=t.bounds();let step=2.*ORIGIN/(256.*f64::from(1u32<<z));
  let bbox=format!("{},{},{},{}",w+13.*step,n-575.*step,w+613.*step,n-21.*step);
  let window=ViewportWindow::new(z,&bbox,600,554).ok().expect("valid viewport");
  assert_eq!(window.tile,t);
  let src=image::RgbaImage::from_fn(t.size(),t.size(),|x,y|image::Rgba([(x%251) as u8,(y%243)as u8,93,255]));
  let crop=viewport_pixels(&src,&window).unwrap();
  assert_eq!(crop.dimensions(),(600,554));
  for (x,y,p) in crop.enumerate_pixels(){assert_eq!(p,src.get_pixel(x+13,y+21));}
 }
 #[test]fn viewport_rejects_bad_bbox_and_accepts_rectangular_edge(){
  use map_tile_render_gpu::tile::ORIGIN;
  for bad in ["NaN,0,1,1","0,0,0,1","0,2,1,1","0,0,1","-30000000,0,0,1"]{assert!(ViewportWindow::new(17,bad,100,100).is_err());}
  assert!(ViewportWindow::new(9,"0,0,1,1",100,100).is_err());
  assert!(ViewportWindow::new(17,"0,0,1,1",4097,100).is_err());
  let raw=format!("{},{},{},{}",ORIGIN-30.,ORIGIN-800.,ORIGIN-10.,ORIGIN-10.);
  let v=ViewportWindow::new(17,&raw,20,790).ok().expect("valid tall viewport");
  let b=v.tile.bounds();assert!(b[0]<=v.bbox[0]&&b[1]<=v.bbox[1]&&b[2]>=v.bbox[2]&&b[3]>=v.bbox[3]);
 }

 #[test]fn gateway_is_one_canonical_private_ipv4_only(){assert_eq!(parse_gateway("172.18.0.1"),Ok(Ipv4Addr::new(172,18,0,1)));for bad in ["auto-docker-gateway","172.18.0.0/16","8.8.8.8","127.0.0.1","0.0.0.0","169.254.1.1","224.0.0.1","172.018.0.1","::1"]{assert!(parse_gateway(bad).is_err(),"{bad}");}}
 #[test]fn exact_selector_validation_and_bounded_worker_diagnostic(){assert!(valid_id("0123456789abcdef0123456789abcdef"));assert!(!valid_id("../preview.png"));assert!(!valid_layers(&["a,b".into()]));assert!(!valid_layers(&["a".into(),"a".into()]));assert_eq!(worker_failure("Failed to denoise, build has no OpenImageDenoise support"),"denoiser_unavailable");assert_eq!(worker_failure("unsupported device backend"),"device_unavailable");}
 #[test]fn request_cannot_provide_paths_or_commands(){let raw=json!({"id":"a".repeat(32),"z":17,"x":5,"y":6,"layers":["buildings"],"engine":"cycles","device":"cpu","denoise":false,"view":"nadir","size":512,"samples":16,"fallback_height":10});assert!(serde_json::from_value::<Request>(raw.clone()).is_ok());let mut bad=raw;bad["source_path"]=json!("../private");assert!(serde_json::from_value::<Request>(bad).is_err());}
}
