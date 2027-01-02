//! Opt-in local operator Blender preview job. Native authorized GLB first;
//! fixed embedded Blender script, no request-controlled executable/URL/path.
use super::{admission, bad, oblique, request_guard, ApiError, ApiResult, Shared};
use axum::{body::to_bytes, extract::{Path as AxPath, Query, State}, http::{header, HeaderMap, StatusCode}, response::{IntoResponse, Response}, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest,Sha256};
use std::{path::PathBuf,process::Stdio,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::Duration};
use tokio::{io::{AsyncRead,AsyncReadExt},process::Command,sync::Notify};

const SCRIPT:&str=include_str!("../../../examples/scene3d/blender/render_glb.py");
const MAX_GLB:usize=128*1024*1024;
const MAX_PNG:u64=128*1024*1024;
const MAX_META:u64=32*1024;
const LOG_TAIL:usize=8192;
static ACTIVE:Mutex<Option<Arc<Job>>>=Mutex::new(None);

#[derive(Clone)]
struct Config { executable:PathBuf, token_hash:[u8;32], max_size:u16, timeout:Duration }
fn disabled()->ApiError{ApiError(StatusCode::SERVICE_UNAVAILABLE,"Blender operator preview is not configured".into())}
fn config()->Option<Config>{
 if request_guard::public_viewer_enabled()||std::env::var("MAP_BLENDER_ENABLE").as_deref()!=Ok("1"){return None}
 let token=std::env::var("MAP_BLENDER_TOKEN").ok()?;if !valid_token(&token){return None}
 let executable=std::env::var_os("MAP_BLENDER_EXECUTABLE").map(PathBuf::from).unwrap_or_else(||PathBuf::from("/usr/bin/blender"));
 if !executable.is_absolute()||!executable.is_file(){return None}
 let max_size=std::env::var("MAP_BLENDER_MAX_SIZE").ok().map_or(Some(2048),|v|v.parse::<u16>().ok())?;
 let seconds=std::env::var("MAP_BLENDER_TIMEOUT_SECS").ok().map_or(Some(3600),|v|v.parse::<u64>().ok())?;
 if !(64..=8192).contains(&max_size)||!(1..=86400).contains(&seconds){return None}
 Some(Config{executable,token_hash:Sha256::digest(token.as_bytes()).into(),max_size,timeout:Duration::from_secs(seconds)})
}
fn valid_token(token:&str)->bool{(32..=256).contains(&token.len())&&token.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'))}
fn token_matches(headers:&HeaderMap,expected:&[u8;32])->bool{
 let values=headers.get_all(header::AUTHORIZATION);let mut all=values.iter();let Some(value)=all.next()else{return false};if all.next().is_some(){return false}
 let Some(token)=value.to_str().ok().and_then(|v|v.strip_prefix("Bearer "))else{return false};if !valid_token(token){return false}
 let actual:[u8;32]=Sha256::digest(token.as_bytes()).into();actual.iter().zip(expected).fold(0u8,|d,(a,b)|d|(a^b))==0
}
fn authorize(headers:&HeaderMap,mutation:bool)->ApiResult<Config>{
 let cfg=config().ok_or_else(disabled)?;
 if !request_guard::same_origin(headers)||(mutation&&!headers.contains_key(header::ORIGIN)){return Err(ApiError(StatusCode::FORBIDDEN,"Blender requires same-origin operator requests".into()))}
 if !token_matches(headers,&cfg.token_hash){return Err(ApiError(StatusCode::UNAUTHORIZED,"Blender operator token required".into()))}
 Ok(cfg)
}
pub(super) fn check_operator(headers:&HeaderMap,mutation:bool)->ApiResult<()>{authorize(headers,mutation).map(|_|())}
pub(super) fn capabilities()->Response{
 let value=match config(){Some(c)=>json!({"available":true,"operator_token_required":true,"engines":["cycles","eevee"],"cycles_devices":["cpu","cuda","optix","hip","oneapi","metal"],"max_size":c.max_size,"timeout_secs":c.timeout.as_secs(),"scope":"saved_project_center_xyz_preview","physical_gpu_verified":false,"native_default_unchanged":true}),None=>json!({"available":false,"reason":if request_guard::public_viewer_enabled(){"public_viewer"}else if std::env::var("MAP_BLENDER_ENABLE").as_deref()!=Ok("1"){"operator_opt_in_required"}else{"worker_or_token_not_configured"}})};
 no_store(Json(value).into_response())
}
fn no_store(mut response:Response)->Response{response.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));response}

#[derive(Clone,Copy,Debug,Deserialize)]#[serde(rename_all="lowercase")]
enum Engine{Cycles,Eevee}
impl Engine{fn name(self)->&'static str{match self{Self::Cycles=>"cycles",Self::Eevee=>"eevee"}}}
#[derive(Clone,Copy,Debug,Deserialize)]#[serde(rename_all="lowercase")]
enum Device{Cpu,Cuda,Optix,Hip,Oneapi,Metal}
impl Device{fn name(self)->&'static str{match self{Self::Cpu=>"cpu",Self::Cuda=>"cuda",Self::Optix=>"optix",Self::Hip=>"hip",Self::Oneapi=>"oneapi",Self::Metal=>"metal"}}}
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

pub(super) async fn start(scope:&str,headers:&HeaderMap,app:Shared,req:Request)->ApiResult<Response>{
 let cfg=authorize(headers,true)?;if app.project_slug.as_deref()!=Some(scope){return Err(ApiError(StatusCode::FORBIDDEN,"Blender requires a saved project scope".into()))}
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
 if job.cancelled()||admission::client_cancelled(){job.set("cancelled",None,None);return Ok(no_store((StatusCode::ACCEPTED,Json(job.status())).into_response()))}
 job.set("rendering",None,None);guard.handed_off=true;
 let task=job.clone();tokio::spawn(async move{
  let result=run_blender(&task,&cfg).await;
  match result{Ok(meta) if !task.cancelled()=>task.set("rendered",None,Some(json!({"source_sha256":source_hash,"terrain_surface":terrain,"terrain_grounding":grounding,"render":meta,"synthetic_scene_not_satellite":true}))),Ok(_)=>task.set("cancelled",None,None),Err("cancelled")=>task.set("cancelled",None,None),Err(code)=>task.set("failed",Some(code),None)}
 });
 Ok(no_store((StatusCode::ACCEPTED,Json(job.status())).into_response()))
}

async fn drain(mut input:impl AsyncRead+Unpin)->Vec<u8>{let mut tail=Vec::new();let mut buf=[0u8;4096];while let Ok(n)=input.read(&mut buf).await{if n==0{break}let extra=tail.len().saturating_add(n).saturating_sub(LOG_TAIL);if extra>0{tail.drain(..extra.min(tail.len()));}tail.extend_from_slice(&buf[..n]);}tail}
fn worker_failure(log:&str)->&'static str{if log.contains("Failed to denoise")||log.contains("OpenImageDenoise support"){"denoiser_unavailable"}else if log.contains("no matching device")||log.contains("unsupported device backend"){"device_unavailable"}else{"blender_worker_failed"}}
async fn run_blender(job:&Job,cfg:&Config)->Result<Value,&'static str>{
 if job.cancelled(){return Err("cancelled")}
 let dir=job.dir.path();let source=dir.join("scene.glb");let script=dir.join("render.py");let output=dir.join("preview.png");let req=&job.req;
 let mut cmd=Command::new(&cfg.executable);cmd.current_dir(dir).kill_on_drop(true).env_clear().stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
 // Preserve only normal OS/graphics loader settings. Database/API/Blender
 // operator credentials must never be inherited by the render subprocess.
 for key in ["PATH","SystemRoot","WINDIR","TEMP","TMP","TMPDIR","LD_LIBRARY_PATH","DISPLAY","WAYLAND_DISPLAY","XDG_RUNTIME_DIR","CUDA_VISIBLE_DEVICES","NVIDIA_VISIBLE_DEVICES","NVIDIA_DRIVER_CAPABILITIES","VK_ICD_FILENAMES","VK_DRIVER_FILES","LIBGL_ALWAYS_SOFTWARE","MESA_LOADER_DRIVER_OVERRIDE"]{if let Some(value)=std::env::var_os(key){cmd.env(key,value);}}
 cmd.env("HOME",dir).env("USERPROFILE",dir).env("XDG_CONFIG_HOME",dir.join("config")).env("XDG_CACHE_HOME",dir.join("cache")).env("BLENDER_USER_CONFIG",dir.join("blender-config"));
 cmd.args(["--background","--factory-startup","--disable-autoexec","--python-exit-code","1","--threads","4","--python"]).arg(script).args(["--","--source"]).arg(source).arg("--output").arg(&output)
 .arg("--engine").arg(req.engine.name()).arg("--device").arg(if matches!(req.engine,Engine::Eevee){"auto"}else{req.device.name()}).arg("--size").arg(req.size.to_string()).arg("--samples").arg(req.samples.to_string()).arg("--view").arg(req.view.name());
 if !req.denoise{cmd.arg("--no-denoise");}
 let mut child=cmd.spawn().map_err(|_|"blender_launch_failed")?;
 let stdout=tokio::spawn(drain(child.stdout.take().ok_or("blender_output_pipe_failed")?));let stderr=tokio::spawn(drain(child.stderr.take().ok_or("blender_output_pipe_failed")?));
 let outcome=tokio::select!{biased;_=job.wait_cancelled()=>Err("cancelled"),_=tokio::time::sleep(cfg.timeout)=>Err("render_timeout"),status=child.wait()=>status.map_err(|_|"blender_wait_failed")};
 if outcome.is_err(){let _=child.kill().await;}
 // The fixed script never spawns external commands. Avoid retaining pipe
 // readers indefinitely if a driver itself keeps a descriptor open.
 async fn joined(mut task:tokio::task::JoinHandle<Vec<u8>>)->Vec<u8>{match tokio::time::timeout(Duration::from_secs(2),&mut task).await{Ok(Ok(v))=>v,_=>{task.abort();Vec::new()}}}
 let out=joined(stdout).await;let err=joined(stderr).await;let status=outcome?;
 if !status.success(){let log=format!("{}\n{}",String::from_utf8_lossy(&out),String::from_utf8_lossy(&err));return Err(worker_failure(&log))}
 let meta_path=dir.join("preview.png.json");if tokio::fs::metadata(&meta_path).await.map_err(|_|"missing_blender_metadata")?.len()>MAX_META{return Err("invalid_blender_metadata")}
 let meta:Value=serde_json::from_slice(&tokio::fs::read(meta_path).await.map_err(|_|"missing_blender_metadata")?).map_err(|_|"invalid_blender_metadata")?;
 if meta.get("engine").and_then(Value::as_str)!=Some(req.engine.name())||meta.get("size").and_then(Value::as_u64)!=Some(req.size as u64)||meta.get("samples").and_then(Value::as_u64)!=Some(req.samples as u64)||meta.get("source_faces").and_then(Value::as_u64).is_none(){return Err("invalid_blender_metadata")}
 check_png(&output,req.size).await?;Ok(meta)
}
async fn check_png(path:&std::path::Path,size:u16)->Result<(),&'static str>{
 let mut f=tokio::fs::File::open(path).await.map_err(|_|"missing_blender_png")?;let len=f.metadata().await.map_err(|_|"invalid_blender_png")?.len();if !(24..=MAX_PNG).contains(&len){return Err("invalid_blender_png")}
 let mut header=[0u8;24];f.read_exact(&mut header).await.map_err(|_|"invalid_blender_png")?;
 if &header[..8]!=b"\x89PNG\r\n\x1a\n"||&header[12..16]!=b"IHDR"||u32::from_be_bytes(header[16..20].try_into().unwrap())!=size as u32||u32::from_be_bytes(header[20..24].try_into().unwrap())!=size as u32{return Err("invalid_blender_png")};Ok(())
}
pub(super) fn status(scope:&str,id:&str,headers:&HeaderMap)->ApiResult<Response>{authorize(headers,false)?;Ok(no_store(Json(lookup(scope,id)?.status()).into_response()))}
pub(super) fn cancel(scope:&str,id:&str,headers:&HeaderMap)->ApiResult<Response>{
 authorize(headers,true)?;let job=lookup(scope,id)?;let mut s=job.state.lock().unwrap_or_else(|p|p.into_inner());if matches!(s.stage,"rendered"|"failed"|"cancelled"){return Err(ApiError(StatusCode::CONFLICT,"Blender job already finished".into()))}job.cancel.store(true,Ordering::Release);job.notify.notify_one();s.stage="cancelling";drop(s);Ok(no_store((StatusCode::ACCEPTED,Json(job.status())).into_response()))
}
pub(super) async fn image(scope:&str,id:&str,headers:&HeaderMap)->ApiResult<Response>{
 authorize(headers,false)?;let job=lookup(scope,id)?;if job.state().stage!="rendered"{return Err(ApiError(StatusCode::NOT_FOUND,"Blender preview not ready".into()))}let path=job.dir.path().join("preview.png");check_png(&path,job.req.size).await.map_err(|_|ApiError(StatusCode::NOT_FOUND,"Blender preview unavailable".into()))?;let bytes=tokio::fs::read(path).await.map_err(|_|ApiError(StatusCode::NOT_FOUND,"Blender preview unavailable".into()))?;Ok(no_store(([(header::CONTENT_TYPE,"image/png"),(header::X_CONTENT_TYPE_OPTIONS,"nosniff")],bytes).into_response()))
}

#[cfg(test)]mod tests{
 use super::*;
 #[test]fn token_is_explicit_and_duplicate_headers_are_denied(){let token="A".repeat(32);let expected=Sha256::digest(token.as_bytes()).into();let mut h=HeaderMap::new();assert!(!token_matches(&h,&expected));h.insert(header::AUTHORIZATION,format!("Bearer {token}").parse().unwrap());assert!(token_matches(&h,&expected));h.append(header::AUTHORIZATION,"Bearer other".parse().unwrap());assert!(!token_matches(&h,&expected));}
 #[test]fn exact_selector_validation_and_bounded_worker_diagnostic(){assert!(valid_id("0123456789abcdef0123456789abcdef"));assert!(!valid_id("../preview.png"));assert!(!valid_layers(&["a,b".into()]));assert!(!valid_layers(&["a".into(),"a".into()]));assert_eq!(worker_failure("Failed to denoise, build has no OpenImageDenoise support"),"denoiser_unavailable");assert_eq!(worker_failure("unsupported device backend"),"device_unavailable");}
 #[test]fn request_cannot_provide_paths_or_commands(){let raw=json!({"id":"a".repeat(32),"z":17,"x":5,"y":6,"layers":["buildings"],"engine":"cycles","device":"cpu","denoise":false,"view":"nadir","size":512,"samples":16,"fallback_height":10});assert!(serde_json::from_value::<Request>(raw.clone()).is_ok());let mut bad=raw;bad["source_path"]=json!("../private");assert!(serde_json::from_value::<Request>(bad).is_err());}
}
