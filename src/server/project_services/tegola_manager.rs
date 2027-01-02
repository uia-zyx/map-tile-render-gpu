//! Explicit operator-only activation of the verified Tegola project compiler.
//! One bounded persistent process per immutable map, no process per tile or
//! HTTP Tegola service. No automatic/default migration before fidelity gates.
use super::*;
use std::process::Stdio;
use tokio::{io::{AsyncBufReadExt,AsyncReadExt,AsyncWriteExt},process::{Child,Command}};
use map_tile_render_gpu::{tegola_project_cache::{TegolaProjectCache,CacheFault,OriginalPageSelection},mvt_decode::ancestor_tile};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct ActivateRequest {
 pub revision:String, pub cache_maxzoom:u8,
 #[serde(default)] pub probe:Option<[u32;3]>,
 #[serde(default)] pub allow_quantized_preview:bool,
 #[serde(default)] pub offline_only:bool,
 #[serde(default)] pub operator_partial_preview:bool,
 #[serde(default)] pub automatic:bool,
}
fn env_root(name:&str)->Result<PathBuf>{
 let p=PathBuf::from(std::env::var_os(name).context("private Tegola path not configured")?);
 ensure!(p.is_absolute(),"Tegola path must be absolute");private_dir(&p)?;
 ensure!(p.canonicalize()?==p,"Tegola path must not traverse symlinks");Ok(p)
}
fn workers()->Result<u8>{
 let n=std::env::var("MAP_TEGOLA_HELPER_WORKERS").unwrap_or_else(|_|"4".into()).parse::<u8>()?;
 ensure!((1..=8).contains(&n),"invalid Tegola worker count");Ok(n)
}
fn worker_limit()->Result<usize>{
 let n=std::env::var("MAP_TEGOLA_MAX_WORKERS").unwrap_or_else(|_|"4".into()).parse::<usize>()?;
 ensure!((1..=8).contains(&n),"invalid Tegola generation worker limit");Ok(n)
}
fn uri(dsn:&str,workers:u8)->Result<String>{uri_profile(dsn,workers,false)}
fn uri_profile(dsn:&str,workers:u8,measured:bool)->Result<String>{
 use tokio_postgres::config::{Host,SslMode};
 let cfg:tokio_postgres::Config=dsn.parse().map_err(|_|anyhow::anyhow!("unsupported configured PostGIS connection profile"))?;
 let defaults=tokio_postgres::Config::new();
 ensure!(cfg.get_hosts().len()==1&&cfg.get_hostaddrs().is_empty()&&cfg.get_ports().len()<=1
    &&cfg.get_target_session_attrs()==defaults.get_target_session_attrs()&&cfg.get_channel_binding()==defaults.get_channel_binding()
    &&cfg.get_load_balance_hosts()==defaults.get_load_balance_hosts()&&cfg.get_ssl_negotiation()==defaults.get_ssl_negotiation()
    &&cfg.get_tcp_user_timeout()==defaults.get_tcp_user_timeout()&&cfg.get_keepalives()==defaults.get_keepalives()
    &&cfg.get_keepalives_idle()==defaults.get_keepalives_idle()&&cfg.get_keepalives_interval()==defaults.get_keepalives_interval()
    &&cfg.get_keepalives_retries()==defaults.get_keepalives_retries(),"unsupported configured PostGIS connection options");
 let Host::Tcp(host)=&cfg.get_hosts()[0] else{bail!("Tegola requires an explicitly configured TCP PostGIS source")};
 let user=cfg.get_user().context("configured DB user required")?;let db=cfg.get_dbname().context("configured DB name required")?;
 let pw=cfg.get_password().map(std::str::from_utf8).transpose().map_err(|_|anyhow::anyhow!("unsupported configured password encoding"))?;
 let mut u=reqwest::Url::parse("postgres://localhost/").expect("fixed URI");
 u.set_host(Some(host)).map_err(|_|anyhow::anyhow!("configured DB host invalid"))?;
 u.set_port(Some(cfg.get_ports().first().copied().unwrap_or(5432))).map_err(|_|anyhow::anyhow!("configured DB port invalid"))?;
 u.set_username(user).map_err(|_|anyhow::anyhow!("configured DB user invalid"))?;
 u.set_password(pw).map_err(|_|anyhow::anyhow!("configured DB password invalid"))?;
 u.path_segments_mut().map_err(|_|anyhow::anyhow!("configured DB name invalid"))?.clear().push(db);
 let ssl=match cfg.get_ssl_mode(){SslMode::Disable=>"disable",SslMode::Prefer=>"prefer",SslMode::Require=>"require",_=>bail!("unsupported configured TLS profile")};
 {let mut q=u.query_pairs_mut();q.append_pair("sslmode",ssl);q.append_pair("pool_max_conns",&workers.to_string());
  if measured{let options=cfg.get_options().map_or_else(||"-c jit=off".to_owned(),|v|format!("{v} -c jit=off"));q.append_pair("options",&options);}else if let Some(v)=cfg.get_options(){q.append_pair("options",v);}
  if let Some(v)=cfg.get_application_name(){q.append_pair("application_name",v);}
  if let Some(v)=cfg.get_connect_timeout(){ensure!(v.subsec_nanos()==0,"unsupported fractional connection timeout");q.append_pair("connect_timeout",&v.as_secs().to_string());}
 }
 Ok(u.into())
}
fn probe(app:&Shared,r:&ActivateRequest)->Result<Tile>{
 if let Some([z,x,y])=r.probe{let t=Tile::new(u8::try_from(z)?,x,y)?;return ancestor_tile(t,t.z.min(r.cache_maxzoom))}
 let v=app.view.as_ref().context("current map viewport required for a bounded readiness probe")?;
 let xy=map_tile_render_gpu::tile::project(&[v.lon,v.lat])?;let origin=map_tile_render_gpu::tile::ORIGIN;let z=r.cache_maxzoom;
 let n=(1u32<<z) as f64;
 Tile::new(z,(((xy[0]+origin)/(2.*origin)*n).floor().clamp(0.,n-1.)) as u32,(((origin-xy[1])/(2.*origin)*n).floor().clamp(0.,n-1.)) as u32)
}
#[cfg(target_os="linux")]
use std::sync::atomic::{AtomicU64,AtomicUsize,Ordering};
#[cfg(target_os="linux")]
static WORKER_CLOCK:AtomicU64=AtomicU64::new(1);
#[cfg(target_os="linux")]
#[derive(Default)]
struct LeaseState{active:AtomicUsize,last_used:AtomicU64}
#[cfg(target_os="linux")]
impl LeaseState{
 fn acquire(self:&Arc<Self>,started:bool)->WorkerLease{
  self.active.fetch_add(1,Ordering::AcqRel);self.last_used.store(WORKER_CLOCK.fetch_add(1,Ordering::Relaxed),Ordering::Release);
  WorkerLease{state:Some(self.clone()),started}
 }
 fn idle_tick(&self)->Option<u64>{(self.active.load(Ordering::Acquire)==0).then(||self.last_used.load(Ordering::Acquire))}
}
#[cfg(target_os="linux")]
pub(in crate::server) struct WorkerLease{state:Option<Arc<LeaseState>>,started:bool}
#[cfg(target_os="linux")]
impl Drop for WorkerLease{
 fn drop(&mut self){if let Some(state)=&self.state{
  state.last_used.store(WORKER_CLOCK.fetch_add(1,Ordering::Relaxed),Ordering::Release);state.active.fetch_sub(1,Ordering::AcqRel);
 }}
}
#[cfg(target_os="linux")]
fn oldest_idle<'a>(states:impl Iterator<Item=(&'a String,&'a Arc<LeaseState>)>)->Option<String>{
 states.filter_map(|(name,state)|state.idle_tick().map(|tick|(tick,name))).min().map(|(_,name)|name.clone())
}
#[cfg(target_os="linux")]
struct Worker{child:Child,project:String,lease:Arc<LeaseState>}
#[cfg(target_os="linux")]
static WORKERS:OnceLock<AsyncMutex<BTreeMap<String,Worker>>>=OnceLock::new();
#[cfg(target_os="linux")]
fn registry()->&'static AsyncMutex<BTreeMap<String,Worker>>{WORKERS.get_or_init(||AsyncMutex::new(BTreeMap::new()))}
#[cfg(target_os="linux")]
async fn handshake(socket:&Path,map:&str,cap:u8)->Result<()>{
 use std::os::unix::fs::FileTypeExt;
 ensure!(socket.symlink_metadata()?.file_type().is_socket(),"Tegola socket invalid");
 tokio::time::timeout(Duration::from_secs(2),async{
  let mut c=tokio::net::UnixStream::connect(socket).await?;
  c.write_all(b"{\"op\":\"status\"}\n").await?;
  let mut read=tokio::io::BufReader::new(c).take(4097);let mut line=Vec::new();read.read_until(b'\n',&mut line).await?;
  ensure!(line.len()<=4096&&line.last()==Some(&b'\n'),"invalid Tegola worker status");
  let value:Value=serde_json::from_slice(&line)?;
  ensure!(value["ok"]==true&&value["map"]==map&&value["cache_maxzoom"]==cap&&value["validation_profile"]=="rust-native-mvt-v1","Tegola worker manifest differs");
  Ok::<_,anyhow::Error>(())
 }).await.context("Tegola worker status timed out")??;
 Ok(())
}
#[cfg(target_os="linux")]
async fn stop_owned(worker:&mut Worker){
 if worker.child.try_wait().ok().flatten().is_some(){return}
 if let Some(pid)=worker.child.id(){unsafe{libc::kill(pid as i32,libc::SIGTERM);}}
 if tokio::time::timeout(Duration::from_secs(15),worker.child.wait()).await.is_err(){let _=worker.child.kill().await;}
}
#[cfg(target_os="linux")]
async fn ensure_worker(project:&str,map:&str,cap:u8,export:&Path,cache:&Path,socket:&Path,dsn:&str)->Result<WorkerLease>{
 let mut slots=registry().lock().await;
 slots.retain(|_,w|w.child.try_wait().ok().flatten().is_none());
 if handshake(socket,map,cap).await.is_ok(){return Ok(slots.get(map).map_or(WorkerLease{state:None,started:false},|w|w.lease.acquire(false)))}
 ensure!(!slots.contains_key(map),"existing Tegola worker unavailable; restart after it exits");
 let binary=PathBuf::from(std::env::var_os("MAP_TEGOLA_IPC_BINARY").context("Tegola helper not installed")?);
 ensure!(binary.is_absolute()&&binary.canonicalize()?==binary&&binary.symlink_metadata()?.is_file(),"Tegola helper must be an absolute regular executable");
 use std::os::unix::fs::PermissionsExt;ensure!(binary.metadata()?.permissions().mode()&0o111!=0,"Tegola helper not executable");
 let manifest_path=export.join("export.json");let metadata=manifest_path.symlink_metadata()?;ensure!(metadata.is_file()&&metadata.len()<=256*1024,"invalid private Tegola manifest");
 let mut bytes=Vec::new();std::fs::File::open(&manifest_path)?.take(256*1024+1).read_to_end(&mut bytes)?;ensure!(bytes.len()<=256*1024,"Tegola manifest too large");
 let manifest:Value=serde_json::from_slice(&bytes)?;ensure!(manifest["map"]==map,"Tegola worker manifest generation differs");
 let measured=manifest["source_manifest"]["layers"].as_array().context("missing Tegola source layers")?.iter().any(|v|v["native_line_measures"]==true);
 let n=workers()?;let url=uri_profile(dsn,n,measured)?;let limit=worker_limit()?;
 // A project may remain active while its idle owned process is evicted;
 // verified disk bytes remain immutable and the next cold miss restarts it.
 // Under registry lock no new lease can race this idle selection.
 while slots.len()>=limit{
  let victim=oldest_idle(slots.iter().map(|(key,w)|(key,&w.lease))).context("all Tegola generation workers busy")?;
  if let Some(mut idle)=slots.remove(&victim){stop_owned(&mut idle).await;}
 }
 let mut command=Command::new(binary);command.arg("--export").arg(export).arg("--socket").arg(socket).arg("--workers").arg(n.to_string())
    .env_clear().env("TEGOLA_PG_URI",url).env("TEGOLA_CACHE_PATH",cache)
    .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
 // Linux parent-death signal prevents orphaned helper after server crash.
 let parent=std::process::id() as i32;
 unsafe{command.pre_exec(move||{if libc::prctl(libc::PR_SET_PDEATHSIG,libc::SIGTERM)!=0||libc::getppid()!=parent{return Err(std::io::Error::other("Tegola parent lifetime unavailable"))}Ok(())});}
 let child=command.spawn()?;
 let mut w=Worker{child,project:project.into(),lease:Arc::new(LeaseState::default())};
 let alive=tokio::time::timeout(Duration::from_secs(25),async{
  loop{if w.child.try_wait()?.is_some(){bail!("Tegola helper exited during initialization")}
   if handshake(socket,map,cap).await.is_ok(){return Ok(())}
   tokio::time::sleep(Duration::from_millis(150)).await;
  }
 }).await;
 match alive{Ok(Ok(()))=>{let lease=w.lease.acquire(true);slots.insert(map.into(),w);Ok(lease)},_=>{stop_owned(&mut w).await;bail!("Tegola helper failed readiness; existing active generation untouched")}}
}
#[cfg(target_os="linux")]
pub(in crate::server) async fn ensure_active_worker(project:&str,map:&str,cap:u8,dsn:&str,style_revision:&str,data_revision:&str,preview_binding:Option<&str>)->Result<WorkerLease> {
 ensure!(std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()==Ok("1"),"managed Tegola worker activation disabled");
 let parent=private_root()?.join(project);
 let active:Value=serde_json::from_slice(&read_pointer(&parent.join(if preview_binding.is_some(){"preview.json"}else{"active.json"}))?.context("generation no longer active")?)?;
 ensure!(active["project"]==project&&active["map"]==map&&active["style_revision"]==style_revision&&active["data_revision"]==data_revision&&active["offline_only"]!=true&&active["preview_binding"].as_str()==preview_binding,"generation changed or offline while waiting for cold admission");
 let export=parent.join(map);private_dir(&export)?;
 let cache=env_root("MAP_TEGOLA_CACHE_ROOT")?;let ipc=env_root("MAP_TEGOLA_IPC_ROOT")?;
 let socket=ipc.join(format!("{map}.sock"));
 ensure_worker(project,map,cap,&export,&cache,&socket,dsn).await
}
#[cfg(target_os="linux")]
async fn retire(project:String,map:String,pointer:PathBuf){
 tokio::time::sleep(Duration::from_secs(30)).await;
 for _ in 0..4{
  let same=read_pointer(&pointer).ok().flatten().and_then(|b|serde_json::from_slice::<Value>(&b).ok()).is_some_and(|v|v["map"]==map);
  if same{return}
  let mut slots=registry().lock().await;
  let Some(w)=slots.get(&map)else{return};if w.project!=project{return}
  if w.lease.idle_tick().is_some(){if let Some(mut w)=slots.remove(&map){stop_owned(&mut w).await;}return}
  drop(slots);tokio::time::sleep(Duration::from_secs(10)).await;
 }
 // An unusually long in-flight build is never killed here. Its process
 // becomes an ordinary idle LRU candidate when its final lease drops.
}
fn read_pointer(path:&Path)->Result<Option<Vec<u8>>>{
 match path.symlink_metadata(){Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),Err(e)=>Err(e.into()),Ok(m)=>{ensure!(m.is_file()&&m.len()<=4096,"invalid active Tegola pointer");let mut bytes=Vec::new();std::fs::File::open(path)?.take(4097).read_to_end(&mut bytes)?;let after=path.symlink_metadata()?;ensure!(after.is_file()&&bytes.len() as u64==m.len()&&after.len()==m.len()&&after.modified()?==m.modified()?,"active pointer changed during read");Ok(Some(bytes))}}
}
/// Rebuild the generated stock example only from a currently attested
/// regional input. A missing pointer after a cache cleanup or a valid old
/// online pointer are recoverable; never auto-replace an offline or partial
/// preview pointer, a malformed pointer, or a foreign source.
fn namespace_pointer(parent:&Path,project:&str)->Result<Option<Vec<u8>>>{
 let dir=parent.join(project);
 match dir.symlink_metadata(){
  Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),
  Err(e)=>Err(e.into()),
  Ok(m)=>{ensure!(m.is_dir()&&!m.file_type().is_symlink()&&dir.canonicalize()?==dir,"invalid regional export project");read_pointer(&dir.join("active.json"))}
 }
}
fn example_online_pointer(active:&Value,project:&str)->bool{
 let regional=|g:&str|g.len()==16&&g.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'));
 active["format"]=="rms-tegola-active-v1"&&active["project"]==project&&
   active["offline_only"].as_bool()==Some(false)&&active["preview_binding"].is_null()&&
   active["style_revision"].as_str().is_some_and(|s|!s.is_empty())&&
   active["map"].as_str().is_some_and(|s|s.strip_prefix("rms_").is_some_and(|v|v.len()==24&&v.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'))))&&
   active["data_revision"].as_str().is_some_and(regional)
}
pub(in super::super) fn example_online_recovery(app:&Shared)->Result<bool>{
 let Some(project)=app.project_slug.as_deref() else{return Ok(false)};
 let generation=std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION").unwrap_or_default();
 let regional=|g:&str|g.len()==16&&g.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'));
 if !regional(&generation)||app.direct_sql||app.layers.is_empty()||
    app.layers.iter().any(|l|source_cache::managed_regional_generation(l).as_deref()!=Some(generation.as_str())){return Ok(false)}
 let root=private_root()?;
 if let Some(bytes)=namespace_pointer(&root,project)?{
    // Same-region bindings can become obsolete after a release changes the
    // compiler or source-coverage contract. The ordinary activation path
    // revalidates the new generation before atomically replacing the pointer.
    return Ok(example_online_pointer(&serde_json::from_slice(&bytes)?,project));
 }
 // An isolated regional namespace may have had a previously chosen shared
 // pointer. Respect an explicit offline/preview policy even when local cache
 // files disappeared; never touch that other root.
 let scope=std::env::var("MAP_TEGOLA_REGIONAL_EXPORT_SCOPE").unwrap_or_default();
 if scope==generation&&root.file_name().and_then(|v|v.to_str())==Some(scope.as_str()){
    if let Some(parent)=root.parent().filter(|p|p.file_name().and_then(|v|v.to_str())==Some(".regions")).and_then(Path::parent){
       if let Some(bytes)=namespace_pointer(parent,project)?{return Ok(example_online_pointer(&serde_json::from_slice(&bytes)?,project));}
    }
 }
 // No pointer at all: a stock saved project can be activated again without
 // mutating its saved draft or re-importing its PBF.
 Ok(true)
}
#[cfg(test)]
#[test]
fn regional_online_recovery_accepts_old_and_same_region_but_not_unsafe_pointers(){
 let project="example-tegola-base";
 let old=json!({"format":"rms-tegola-active-v1","project":project,"data_revision":"bbbbbbbbbbbbbbbb","style_revision":"1-stamp","map":"rms_123456789012345678901234","offline_only":false});
 assert!(example_online_pointer(&old,project));
 let mut same=old.clone();same["data_revision"]=json!("aaaaaaaaaaaaaaaa");assert!(example_online_pointer(&same,project));
 for (k,v) in [("offline_only",json!(true)),("offline_only",Value::Null),("project",json!("foreign")),("data_revision",json!("bad")),("map",json!("bad")),("preview_binding",json!("private"))]{
  let mut bad=old.clone();bad[k]=v;assert!(!example_online_pointer(&bad,project));
 }
}
/// Rebind paint edits and deletions against the verified immutable source
/// manifest. Unbound managed groups remain private, never public PBF.
/// No DB metadata query, no cache refill and no worker restart.
pub(in super::super) fn rebind_paint(app:&Shared,revision:Option<&str>)->Result<bool>{
 let Some(rev)=revision else{return Ok(false)};
 if app.direct_sql||std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()!=Ok("1"){return Ok(false)}
 let project=app.project_slug.as_deref().context("missing project")?;
 let root=private_root()?;let pointer=root.join(project).join("active.json");
 let Some(raw)=read_pointer(&pointer)? else{return Ok(false)};
 let mut active:Value=serde_json::from_slice(&raw)?;
 let map=active["map"].as_str().context("missing active map")?.to_owned();
 let old=active["style_revision"].as_str().context("missing saved revision")?.to_owned();
 ensure!(map.starts_with("rms_")&&map.len()==28&&map[4..].bytes().all(|v|v.is_ascii_hexdigit())&&valid_revision(&old)&&valid_revision(rev),"invalid active identity");
 if old==rev{return Ok(false)}
 let dir=root.join(project).join(&map);private_dir(&dir)?;
 fn doc(p:&Path)->Result<Value>{use std::io::Read;let m=p.symlink_metadata()?;ensure!(m.is_file()&&m.len()<=MAX_OUTPUT as u64,"invalid binding file");let mut b=Vec::new();std::fs::File::open(p)?.take(MAX_OUTPUT as u64+1).read_to_end(&mut b)?;ensure!(b.len()==m.len() as usize,"binding changed");Ok(serde_json::from_slice(&b)?)}
 let manifest=doc(&dir.join("export.json"))?;let bindings=doc(&dir.join("bindings").join(format!("{old}.json")))?;
 let source=&manifest["source_manifest"];let cap=source["cap"].as_u64().context("missing anchor cap")? as u8;
 let mask_profile=source["native_mask_profile"]=="zero_buffer_managed_v1";
 let data=source["data_revision"].as_str().context("missing data revision")?;
 ensure!(active["project"]==project&&active["data_revision"]==data&&bindings["map"]==map&&bindings["style_revision"]==old&&manifest["map"]==map,"binding identity mismatch");
 let mut groups=BTreeMap::new();for v in source["layers"].as_array().context("missing source layers")?{
 let g=Group{id:v["id"].as_str().context("id")?.into(),name:v["name"].as_str().context("name")?.into(),sql:v["sql"].as_str().context("sql")?.into(),geometry_type:v["geometry_type"].as_str().context("geometry type")?.into(),fields:serde_json::from_value(v["fields"].clone())?,filter:serde_json::from_value(v["filter_expr"].clone())?,projection:v.get("native_projection").map(|p|serde_json::from_value(p.clone())).transpose()?,source_zoom_policy:v.get("source_zoom_policy").map(|p|serde_json::from_value(p.clone())).transpose()?,members:v.get("members").map(|p|serde_json::from_value(p.clone())).transpose()?.unwrap_or_default(),measured:v["native_line_measures"]==true,exact_points:v["native_point_coordinates"]==NATIVE_POINT_COORDINATE_ENCODING,point_domain:v.get("native_point_domain").map(|p|serde_json::from_value(p.clone())).transpose()?,visibility:v.get("source_visibility").map(|p|serde_json::from_value(p.clone())).transpose()?.unwrap_or_default(),original_geometry_type:v.get("original_geometry_type").and_then(Value::as_str).map(str::to_owned),original_geometry_max_bytes:rebind_original_geometry_max_bytes(v)?,original_page_sql:rebind_original_page_sql(v)?};groups.insert(g.id.clone(),g);
 }
 let mut leaves=BTreeMap::new();let mut paint=vec![];let mut unsupported=vec![];let mut fidelity=vec![];let policy=public_fields()?;let mut all_managed=true;
 for (idx,l) in app.layers.iter().enumerate(){
 if l.dsn.is_none(){if l.cfg.visible&&l.cfg.opacity>0.{unsupported.push(Issue{id:l.cfg.id.clone(),reason:"non_tegola_source"})}continue;}
 if (l.catalog_leaf.is_none()&&l.query.is_none())||l.overlay.is_some(){return Ok(false)}
 if source_cache::managed_regional_candidate(l){if source_cache::managed_regional_generation(l).as_deref()!=Some(data){return Ok(false)}}else{all_managed=false;let source=if let Some(q)=&l.query{if !q.verify_saved_revision(){return Ok(false)}q.source_id()}else{l.catalog_leaf.as_ref().unwrap().source_id()};if external_revisions()?.get(source).map(String::as_str)!=Some(data){return Ok(false)}}
 let v=&bindings["leaves"][&l.cfg.id];let Some(identity)=app.source_identities[idx] else{return Ok(false)};
 if v["source_identity"]!=hex(&identity.source)||v["filter_identity"]!=hex(&identity.filter){return Ok(false)}
 let Some(g)=groups.values().find(|g|v["source_layer"]==g.name) else{return Ok(false)};
 let member=v.get("member").and_then(Value::as_str).map(str::to_owned);
 if g.members.is_empty(){if member.is_some(){return Ok(false)}}else{
  if source_cache::managed_regional_generation(l).is_none(){return Ok(false)}
  let expected=member_for_filter(l.catalog_leaf.as_ref().unwrap().filter.as_ref())?;
  if member.as_deref()!=Some(expected.as_str())||!g.members.contains_key(&expected){return Ok(false)}
 }
 if !g.visibility.is_empty(){
  let token=member.clone().unwrap_or(membership_token(&g.filter)?);
  let required=project_source_visibility_mask(app,idx,cap,mask_profile);
  if !g.visibility.get(&token).is_some_and(|mask|mask&required==required){return Ok(false)}
 }
 let kind=native_kind(g.original_geometry_type.as_deref().unwrap_or(&g.geometry_type));
 if g.original_geometry_type.is_some()&&(!source_cache::managed_regional_candidate(l)||source["cache_layout"]!="group_shards_v1"){return Ok(false)}
 let Ok(zoom_policy)=source_zoom_policy(l,&l.cfg.style,kind,cap)else{return Ok(false)};if zoom_policy!=g.source_zoom_policy{return Ok(false)}
 if !source_cache::managed_regional_candidate(l)&&!g.fields.is_empty()&&!policy.get(&format!("project/{project}/{}",l.cfg.id)).is_some_and(|a|g.fields.keys().all(|f|a.contains(f))){return Ok(false)}
 let Ok(plain_style)=server_mask_paint_style(app,idx,&l.cfg.style,mask_profile)else{return Ok(false)};
 if mask_source_fields(app,idx,mask_profile).iter().any(|f|!g.fields.contains_key(f)){return Ok(false)}
 let mut spec=MvtLayerSpec{name:g.name.clone(),fields:g.fields.clone(),filter:None};spec.fields.remove(MEMBER_FIELD);spec.fields.remove(NATIVE_MEASURE_FIELD);spec.fields.remove(NATIVE_POINT_COORDINATE_FIELD);spec.fields.remove(ORIGINAL_FIELD);
 if let Some(p)=&g.projection{if p.supports(&spec,&plain_style).is_err(){return Ok(false)}}else{let Ok(required)=mvt_required_fields(&plain_style)else{return Ok(false)};if required.iter().any(|f|!spec.fields.contains_key(f)){return Ok(false)}}
 if g.measured&&validate_native_measured_style(&l.cfg.style).is_err(){return Ok(false)}
 let reasons=if g.original_geometry_type.is_some(){vec![]}else if g.measured{mvt_native_measured_geometry_issues(&l.cfg.style)}else{mvt_native_geometry_issues(&l.cfg.style,native_kind(&g.geometry_type))};
 for reason in reasons{fidelity.push(Issue{id:l.cfg.id.clone(),reason});}
 let coverage=if g.original_geometry_type.is_some(){if g.source_zoom_policy.is_some(){scheduled_original_coverage_contract(l,&plain_style,cap).map(|_|None)}else{original_coverage_contract(l,&plain_style).map(|_|None)}}else if g.exact_points{
  let Some(generation)=source_cache::managed_regional_generation(l)else{return Ok(false)};
  if std::env::var("MAP_TEGOLA_EXACT_POINT_PREVIEW").as_deref()!=Ok("1"){return Ok(false)}
  if g.point_domain.is_some()&&managed_point_domain(&generation)!=g.point_domain{return Ok(false)}
  point_coverage_contract(l,&l.cfg.style,native_kind(&g.geometry_type),g.source_zoom_policy.is_some(),cap,g.point_domain.as_ref()).map(Some)
 }else{coverage_contract(l,&l.cfg.style,native_kind(&g.geometry_type),g.measured,g.source_zoom_policy.is_some(),cap,std::env::var("MAP_TEGOLA_SPLIT_OVERLAY_PREVIEW").as_deref()==Ok("1"))};
 let Ok(overlay_profile)=coverage else{return Ok(false)};
 if g.original_geometry_type.is_some(){fidelity.push(Issue{id:l.cfg.id.clone(),reason:"native_complete_geometry_bounded_preview"});}
 if let Some(profile)=overlay_profile{fidelity.push(Issue{id:l.cfg.id.clone(),reason:if profile==NativeOverlayProfile::ExactPoint{"exact_point_coordinate_preview"}else{"coarser_overlay_quantization"}});}
 if l.cfg.style.spatial_mask.is_some(){fidelity.push(Issue{id:l.cfg.id.clone(),reason:"managed_zero_buffer_mask_quantized_preview"});}
 if g.original_geometry_type.is_none()&&shared_extent_requires_covered_viewport(l,&plain_style,kind,cap,overlay_profile){fidelity.push(Issue{id:l.cfg.id.clone(),reason:"shared_extent_requires_covered_viewport"});}
 leaves.insert(l.cfg.id.clone(),Leaf{source_layer:g.name.clone(),source_identity:hex(&identity.source),filter_identity:hex(&identity.filter),member:member.clone(),overlay_profile});
 if group_compatible(l,g){paint.extend(paint_for(l,g,member.as_deref()));}else if l.cfg.visible&&l.cfg.opacity>0.{unsupported.push(Issue{id:l.cfg.id.clone(),reason:if g.original_geometry_type.is_some(){"native_original_geometry_private"}else{"native_style_not_maplibre_basic"}});}
 }
 let old_leaves=bindings["leaves"].as_object().context("missing old bindings")?;
 if leaves.is_empty()||leaves.len()>old_leaves.len(){return Ok(false)}
 let used=leaves.values().map(|l|l.source_layer.as_str()).collect::<BTreeSet<_>>();
 let retained_subset=groups.values().any(|g|!used.contains(g.name.as_str())||g.members.keys().any(|member|!leaves.values().any(|l|l.source_layer==g.name&&l.member.as_ref()==Some(member))));
 // External field permissions can change independently of the source.
 // Only retain unreferenced raw data in an attested managed generation.
 if retained_subset&&!all_managed{return Ok(false)}
 // Retained source/member packets remain private on disk. Compatible
 // browser responses are projected against current saved bindings; native
 // rich styles still retain their independent MapLibre compatibility gate.
 let req=Request{revision:rev.into(),cache_maxzoom:cap};
 let Some(allowance)=rebind_decoded_layer_allowance(source,all_managed)else{return Ok(false)};
 let mut bundle=generate(project,&req,source["source_id"].as_str().context("missing scope")?,data,&groups,&leaves,paint,&unsupported,&fidelity,source["cache_layout"]=="group_shards_v1",mask_profile,allowance)?;
 if bundle.map!=map||bundle.manifest!=manifest{return Ok(false)}
 if retained_subset{bundle.bindings["retained_native_subset"]=json!(true);}
 publish(project,&req,&bundle)?;
 ensure!(read_pointer(&pointer)?.as_deref()==Some(raw.as_slice()),"active pointer changed during paint rebind");
 active["style_revision"]=json!(rev);replace_pointer(&pointer,&serde_json::to_vec(&active)?)?;Ok(true)
}
// Old immutable manifests omit the field; preserve omission during repaint.
// Preserve both previous 1 MiB and new managed 2 MiB source profiles.
fn rebind_original_page_sql(layer:&Value)->Result<Option<String>>{
 match (layer.get("native_original_page_profile"),layer.get("native_original_page_sql")){
  (None,None)=>Ok(None),
  (Some(p),Some(v)) if p=="rms-pages-v1"&&layer["native_original_wkb_encoding"]=="rmsw1"=>{
   let sql=v.as_str().context("original page SQL missing")?;
   ensure!(!sql.is_empty()&&sql.len()<=256*1024,"original page SQL exceeds profile");Ok(Some(sql.to_owned()))
  },_=>bail!("invalid original page generation contract")
 }
}
fn rebind_original_geometry_max_bytes(layer:&Value)->Result<Option<usize>>{
 match layer.get("native_original_wkb_max_bytes"){
  None=>Ok(None),
  Some(v) if layer["native_original_wkb_encoding"]=="rmsw1"&&layer["original_geometry_type"].is_string()&&v.as_u64()==Some(PREVIOUS_ORIGINAL_WKB_MAX_BYTES as u64)=>Ok(Some(PREVIOUS_ORIGINAL_WKB_MAX_BYTES)),
  Some(v) if layer["native_original_wkb_encoding"]=="rmsw1"&&layer["original_geometry_type"].is_string()&&v.as_u64()==Some(ORIGINAL_WKB_MAX_BYTES as u64)=>Ok(Some(ORIGINAL_WKB_MAX_BYTES)),
  _=>bail!("invalid original geometry maximum feature admission"),
 }
}
#[cfg(test)]
#[test]
fn original_geometry_feature_admission_is_immutable_on_rebind(){
 let mut layer=json!({"native_original_wkb_encoding":"rmsw1","original_geometry_type":"MultiPolygon"});
 assert_eq!(rebind_original_geometry_max_bytes(&layer).unwrap(),None);
 layer["native_original_wkb_max_bytes"]=json!(PREVIOUS_ORIGINAL_WKB_MAX_BYTES);
 assert_eq!(rebind_original_geometry_max_bytes(&layer).unwrap(),Some(1048576));
 layer["native_original_wkb_max_bytes"]=json!(ORIGINAL_WKB_MAX_BYTES);
 assert_eq!(rebind_original_geometry_max_bytes(&layer).unwrap(),Some(2097152));
 layer["native_original_wkb_max_bytes"]=json!(2097153);
 assert!(rebind_original_geometry_max_bytes(&layer).is_err());
 assert!(rebind_original_geometry_max_bytes(&json!({"native_original_wkb_max_bytes":1048576})).is_err());
}
fn rebind_decoded_layer_allowance(source:&Value,all_managed:bool)->Option<usize>{
 let previous=source["consumer_limits"]["decoded_layer_bytes"].as_u64()?;
 if previous==LEGACY_DECODED_LAYER_BYTES as u64{Some(LEGACY_DECODED_LAYER_BYTES)}
 else if all_managed&&previous==MANAGED_DECODED_LAYER_BYTES as u64{Some(MANAGED_DECODED_LAYER_BYTES)}
 else{None}
}
#[cfg(test)]
#[test]
fn paint_rebind_preserves_immutable_dense_admission_and_authorization(){
 let limits=|bytes|json!({"consumer_limits":{"decoded_layer_bytes":bytes}});
 for managed in [false,true]{
  assert_eq!(rebind_decoded_layer_allowance(&limits(LEGACY_DECODED_LAYER_BYTES),managed),Some(LEGACY_DECODED_LAYER_BYTES));
 }
 assert_eq!(rebind_decoded_layer_allowance(&limits(MANAGED_DECODED_LAYER_BYTES),true),Some(MANAGED_DECODED_LAYER_BYTES));
 assert_eq!(rebind_decoded_layer_allowance(&limits(MANAGED_DECODED_LAYER_BYTES),false),None);
 assert_eq!(rebind_decoded_layer_allowance(&limits(16*1024*1024),true),None);
 assert_eq!(rebind_decoded_layer_allowance(&json!({}),true),None);
}
pub(super) fn replace_pointer(path:&Path,bytes:&[u8])->Result<()>{
 use std::io::Write;
 let parent=path.parent().context("missing active pointer parent")?;let mut f=tempfile::NamedTempFile::new_in(parent)?;
 f.write_all(bytes)?;f.as_file().sync_all()?;f.persist(path).map_err(|e|e.error)?;
 #[cfg(target_os="linux")]{std::fs::File::open(parent)?.sync_all()?;}Ok(())
}
#[cfg(target_os="linux")]
static ACTIVATE:AsyncMutex<()>=AsyncMutex::const_new(());
#[cfg(target_os="linux")]
pub(in super::super) async fn activate(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<ActivateRequest>)->ApiResult<Response>{
 if std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()!=Ok("1")||!r.allow_quantized_preview||request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"explicit quantized Tegola preview activation not enabled".into()))}
 let _slot=ACTIVATE.try_lock().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"another Tegola activation is preparing".into()))?;
 let req=Request{revision:r.revision.clone(),cache_maxzoom:r.cache_maxzoom};
 let app=saved(&s,&k,&req).await?;
 let p=tokio::time::timeout(Duration::from_secs(30),compile(&app,&k,&req)).await.map_err(|_|bad("Tegola compilation timed out"))?.map_err(|_|bad("Tegola compilation unavailable"))?;
 let preview=r.operator_partial_preview;
 let summary=p.summary();
 if r.automatic&&!preview&&!p.native_automatic_ready(){return Ok(no_store((StatusCode::UNPROCESSABLE_ENTITY,Json(summary)).into_response()))}
let selected=if preview{p.preview_bundle.or(p.bundle)}else{p.bundle};
 let Some(b)=selected else{return Ok(no_store((StatusCode::UNPROCESSABLE_ENTITY,Json(summary)).into_response()))};
 let tile=probe(&app,&r).map_err(|_|bad("readiness probe must identify a valid current map tile"))?;
 // Private generation files can be prepared without changing active pointer.
 let preview_binding=if preview{Some(publish_preview(&k,&req,&b).map_err(|_|bad("private Tegola preview compilation storage unavailable"))?)}else{publish(&k,&req,&b).map_err(|_|bad("private Tegola compilation storage unavailable"))?;None};
 let export=private_root().map_err(|_|unavailable())?.join(&k).join(&b.map);
 let pointer=export.parent().ok_or_else(unavailable)?.join(if preview{"preview.json"}else{"active.json"});
 let original=read_pointer(&pointer).map_err(|_|bad("active generation pointer unavailable"))?;
 let cache=env_root("MAP_TEGOLA_CACHE_ROOT").map_err(|_|unavailable())?;
 let ipc=env_root("MAP_TEGOLA_IPC_ROOT").map_err(|_|unavailable())?;
 let socket=ipc.join(format!("{}.sock",b.map));
 let dsn=app.layers.iter().filter(|l|b.bindings["leaves"].get(&l.cfg.id).is_some()).find_map(|l|l.dsn.as_deref()).ok_or_else(||bad("saved PostGIS source unavailable"))?;
 let native=TegolaProjectCache::open(&export.join("export.json"),&cache,&socket).map_err(|_|bad("compiled manifest failed native validation"))?;
 let lease=if r.offline_only{None}else{Some(ensure_worker(&k,&b.map,r.cache_maxzoom,&export,&cache,&socket,dsn).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"Tegola worker readiness failed; previous generation unchanged".into()))?)};
 let started=lease.as_ref().is_some_and(|lease|lease.started);
 // The readiness probe validates the same original-purpose source
 // coverage used by native paint. Distinct groups sharing an anchor
 // remain a single producer batch. Ordinary old-layout probes are unchanged.
 let checked:Result<(usize,String)>=async{
  if native.group_shards_enabled(){
   let render_target=if let Some([z,x,y])=r.probe{Tile::new(u8::try_from(z)?,x,y)?}else{tile};
   let mut anchors=BTreeMap::<(u8,u32,u32),BTreeSet<String>>::new();
   let mut viewports=BTreeMap::<(u8,u32,u32,String),OriginalPageSelection>::new();
   let mask_profile=b.manifest["source_manifest"]["native_mask_profile"]=="zero_buffer_managed_v1";
   for (idx,l) in app.layers.iter().enumerate(){if project_source_visibility_mask(&app,idx,r.cache_maxzoom,mask_profile)&(1u32<<tile.z)!=0{
    if let Some(name)=b.bindings["leaves"][&l.cfg.id]["source_layer"].as_str(){
     let anchor=if native.original_geometry_source(name).is_some(){
      let bbox=super::super::super::source_cache::saved_composite_bbox(&l.cfg.style,render_target);
      let bbox=super::super::super::tegola_live::original_request_bbox(render_target,bbox,&l.cfg.style);
      let scheduled=b.manifest["source_manifest"]["layers"].as_array().and_then(|v|v.iter().find(|g|g["name"]==name)).is_some_and(|g|g.get("source_zoom_policy").is_some());
      let anchor=super::super::super::tegola_live::original_profile_anchor(render_target,r.cache_maxzoom,bbox,scheduled)?;
      let key=(anchor.z,anchor.x,anchor.y,name.to_owned());
      let member=b.bindings["leaves"][&l.cfg.id]["member"].as_str();
      viewports.entry(key).and_modify(|v|v.include(member,bbox)).or_insert_with(||OriginalPageSelection::one(member,bbox));
      anchor
     }else{tile};
     anchors.entry((anchor.z,anchor.x,anchor.y)).or_default().insert(name.to_owned());
    }
   }}
   ensure!(!anchors.is_empty()&&anchors.len()<=3,"readiness probe selects unsupported native coverage group count");
   tracing::debug!(target:"map_observability",message="tegola_readiness_anchors",map=%b.map,count=anchors.len(),groups=anchors.values().map(BTreeSet::len).sum::<usize>());
   let mut bytes=0usize;let mut digests=Vec::new();
   for ((z,x,y),groups) in anchors{
    let anchor=Tile::new(z,x,y)?;
    let mut ordinary=BTreeSet::new();
    let offline_only=r.offline_only;
    let page=|name:String|{let native=&native;let views=&viewports;async move{
      let selection=views.get(&(z,x,y,name.clone())).context("missing original page readiness viewport")?.clone();
      let _validated=if offline_only{native.read_ready_paged_group_selection_async(anchor,&name,selection).await?.context("offline paged readiness missing")?}
       else{native.acquire_paged_group_selection(anchor,&name,selection,||async{Ok(())}).await?};
      native.paged_parent_summary_async(anchor,&name).await?.context("missing validated original page receipt")
    }};
    let single_group=groups.len()==1;
    for name in groups{
      let prefer_page=if !native.original_paged_source(&name){false}
       else if native.has_ready_paged_parent_async(anchor,&name).await?{true}
       else if offline_only{false}
       else if anchor.z<14&&render_target.z>anchor.z{true}
       else if single_group&&anchor.z>=12&&native.original_adaptive_xyz_source(&name){!native.has_ordinary_group_proof_async(anchor,&name).await?}
       else{false};
      if prefer_page{
       match page(name.clone()).await{
        Ok((count,digest))=>{bytes=bytes.checked_add(count).context("readiness byte count overflow")?;digests.push(digest);}
        Err(e) if CacheFault::from_error(&e,"activation_readiness",Some(anchor)).cause=="ordinary_group_parent_ready"=>{ordinary.insert(name);},
        Err(e)=>return Err(e)
       }
      }else{ordinary.insert(name);}
    }
    let mut pending=std::collections::VecDeque::new();if !ordinary.is_empty(){pending.push_back(ordinary);}
    while let Some(groups)=pending.pop_front(){
     let ready=async{
       let checked=if r.offline_only{native.read_ready_groups_async(anchor,&groups).await?.context("offline readiness groups missing")?}
        else{native.acquire_groups_with(anchor,&groups,||async{Ok(())}).await.map_err(|e|CacheFault::at(e,"activation_readiness",Some(anchor),None))?};
       let count=checked.encoded().bytes.len();let digest=hex(&Sha256::digest(&checked.encoded().bytes));
       checked.into_validated(&native).map_err(|e|CacheFault::at(e,"activation_readiness",Some(anchor),None))?;
       Ok::<_,anyhow::Error>((count,digest))
     }.await;
     match ready{
      Ok((count,digest))=>{bytes=bytes.checked_add(count).context("readiness byte count overflow")?;digests.push(digest);}
      Err(e) if groups.len()>1&&(super::super::super::tegola_live::native_group_batch_budget(&e,anchor)||CacheFault::from_error(&e,"activation_readiness",Some(anchor)).cause=="original_page_parent_ready")=>{
       tracing::debug!(target:"map_observability",message="tegola_readiness_subgroups",source_z=z,source_x=x,source_y=y,groups=groups.len());
       pending.extend(groups.into_iter().map(|name|BTreeSet::from([name])));
      },
      Err(e) if groups.len()==1&&groups.first().is_some_and(|name|native.original_paged_source(name))&&(super::super::super::tegola_live::native_single_page_budget(&e,anchor)||CacheFault::from_error(&e,"activation_readiness",Some(anchor)).cause=="original_page_parent_ready")=>{
       let name=groups.into_iter().next().unwrap();let (count,digest)=page(name).await?;
       bytes=bytes.checked_add(count).context("readiness byte count overflow")?;digests.push(digest);
      },
      Err(e)=>{
       // Report only opaque physical IDs, known geometry/profile and
       // configured logical IDs; never SQL, source values or credentials.
       for name in &groups{
        let logical=b.bindings["leaves"].as_object().into_iter().flat_map(|v|v.iter()).filter(|(_,leaf)|leaf["source_layer"]==name.as_str()).map(|(id,_)|id.as_str()).collect::<Vec<_>>();
        let original=native.original_geometry_source(name);
        tracing::warn!(target:"map_observability",message="tegola_readiness_group_fault",source_z=z,source_x=x,source_y=y,group=%name,original_geometry=?original,logical_layers=?logical);
       }
       return Err(e)
      }
     }
    }
   }
   let digest=if digests.len()==1{digests.remove(0)}else{hex(&Sha256::digest(digests.join("|").as_bytes()))};
   Ok((bytes,digest))
  }else{
   let checked=if r.offline_only{native.read_ready_async(tile).await?.context("offline readiness tile missing")?}else{native.acquire(tile).await?};
   let bytes=checked.encoded().bytes.len();let digest=hex(&Sha256::digest(&checked.encoded().bytes));
   checked.into_validated(&native)?;Ok((bytes,digest))
  }
 }.await;
 let mut probe_fault=None;
 let (bytes,digest)=match checked{Ok(v)=>v,Err(error)=>{
  let fault=CacheFault::from_error(&error,"activation_readiness",Some(tile));
  let anchor=fault.anchor.unwrap_or(tile);
  tracing::warn!(target:"map_observability",message="tegola_activation_fault",map=%b.map,phase=fault.phase,cause=fault.cause,class=?fault.class,source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,encoded_bytes=?fault.encoded_bytes,expanded_bytes=?fault.expanded_bytes);
  let detail=format!("Tegola readiness failed; previous generation unchanged; {} / {}; source {}/{}/{}",fault.phase,fault.cause,anchor.z,anchor.x,anchor.y);
  if preview&&super::super::super::tegola_live::recoverable_tegola_fault(&fault).is_some(){
   // Explicit operator-only preview can diagnose the bad group on each
   // tile. No complete public binding is published on a failed probe.
   probe_fault=Some(json!({"phase":fault.phase,"cause":fault.cause,"source":[anchor.z as u32,anchor.x,anchor.y]}));
   (0,String::new())
  }else{
   drop(lease);if started&&!preview{tokio::spawn(retire(k.clone(),b.map.clone(),pointer.clone()));}
   return Err(ApiErrorData::typed(StatusCode::UNPROCESSABLE_ENTITY,&detail,"tegola_activation_readiness",false).at("tegola_source",None))
  }
 }};
 drop(lease);
 let mut lock=s.snapshots.lock().await;
 if s.store.active_revision(&k).map_err(fail)?.as_deref()!=Some(r.revision.as_str())||read_pointer(&pointer).map_err(|_|bad("active pointer unavailable"))?!=original{
  drop(lock);if started&&!preview{tokio::spawn(retire(k.clone(),b.map.clone(),pointer.clone()));}return Err(revision_conflict())
 }
 if app.layers.iter().any(|l|(!preview||b.bindings["leaves"].get(&l.cfg.id).is_some())&&source_cache::managed_regional_candidate(l)&&source_cache::managed_regional_generation(l).as_deref()!=Some(b.data_revision.as_str())){
  drop(lock);if started&&!preview{tokio::spawn(retire(k.clone(),b.map.clone(),pointer.clone()));}return Err(revision_conflict())
 }
 let old_map=original.as_ref().and_then(|v|serde_json::from_slice::<Value>(v).ok()).and_then(|v|v["map"].as_str().map(str::to_owned));
 let mut active=json!({"format":"rms-tegola-active-v1","project":k,"map":b.map,"style_revision":r.revision,"data_revision":b.data_revision,"offline_only":r.offline_only});
 if let Some(id)=&preview_binding{active["preview_binding"]=json!(id);}
 replace_pointer(&pointer,&serde_json::to_vec(&active).map_err(|_|bad("activation metadata unavailable"))?).map_err(|_|bad("atomic Tegola activation failed"))?;
 let snapshot_key=if preview{super::preview_snapshot_key(&k)}else{k.clone()};
 lock.pop(&snapshot_key);drop(lock);
 // Bind private previews only in their distinct request scope.
 let bound=if preview{s.get_partial_preview(&k,preview_binding.as_deref().unwrap_or_default()).await}else{s.get(&k).await};
 if !bound.as_ref().is_ok_and(|bound|super::super::super::tegola_live::status(bound)["available"].as_bool().unwrap_or(false)){
  let mut lock=s.snapshots.lock().await;
  if read_pointer(&pointer).ok().flatten().as_deref()==Some(serde_json::to_vec(&active).unwrap_or_default().as_slice()){
   if let Some(old)=original{let _=replace_pointer(&pointer,&old);}else{let _=std::fs::remove_file(&pointer);}
   lock.pop(&snapshot_key);
  }
  drop(lock);if started&&!preview{tokio::spawn(retire(k.clone(),b.map.clone(),pointer.clone()));}
  return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE,"Tegola generation binding failed; previous pointer restored".into()))
 }
 if !preview{if let Some(old)=old_map.filter(|m|m!=&b.map){tokio::spawn(retire(k.clone(),old,pointer));}}
 if preview{return Ok(no_store(Json(json!({"active":false,"preview_active":true,"preview_binding":preview_binding,"partial":true,"style_revision":r.revision,"data_revision":b.data_revision,"map":b.map,"issues":summary["issues"],"probe_fault":probe_fault,"maplibre_style_compatible":false})).into_response()))}
 Ok(no_store(Json(json!({"active":true,"quantized_preview":true,"map":b.map,"data_revision":b.data_revision,"style_revision":r.revision,
  "logical_region_zoom":14,"physical_maxzoom":r.cache_maxzoom,"readiness":{"anchor":[tile.z,tile.x,tile.y],"bytes":bytes,"sha256":digest},"offline_only":r.offline_only,
  "whole_region_cached":false,"maplibre_style_compatible":summary["maplibre_style_compatible"]})).into_response()))
}
#[cfg(not(target_os="linux"))]
pub(in super::super) async fn activate(State(_s):State<Service>,AxPath(_k):AxPath<String>,Json(_r):Json<ActivateRequest>)->ApiResult<Response>{Err(ApiError(StatusCode::SERVICE_UNAVAILABLE,"managed Tegola Unix IPC activation is not available on this platform".into()))}

#[cfg(test)]
mod tests{
 use super::*;
 #[cfg(target_os="linux")]
 #[test]
 fn idle_worker_lru_excludes_inflight_leases(){
  let a=Arc::new(LeaseState::default());let b=Arc::new(LeaseState::default());let c=Arc::new(LeaseState::default());
  let keys=BTreeMap::from([("a".into(),a.clone()),("b".into(),b.clone()),("c".into(),c.clone())]);
  drop(a.acquire(false));drop(b.acquire(false));let c1=c.acquire(false);let c2=c.acquire(false);
  assert_eq!(oldest_idle(keys.iter()),Some("a".into()));
  let a1=a.acquire(false);assert_eq!(oldest_idle(keys.iter()),Some("b".into()));let b1=b.acquire(false);assert_eq!(oldest_idle(keys.iter()),None);
  drop(c1);assert_eq!(oldest_idle(keys.iter()),None);drop(c2);assert_eq!(oldest_idle(keys.iter()),Some("c".into()));
  drop(a1);drop(b1);assert_eq!(oldest_idle(keys.iter()),Some("c".into()));
 }
 #[test]
 fn trusted_keyword_dsn_uri_preserves_identity_and_escapes_password(){
  let value=uri("host=127.0.0.1 port=55432 dbname='map test' user=map_reader password='a b%+/?' sslmode=disable",4).unwrap();
  let parsed:reqwest::Url=value.parse().unwrap();assert_eq!(parsed.host_str(),Some("127.0.0.1"));assert_eq!(parsed.port(),Some(55432));assert_eq!(parsed.username(),"map_reader");
  let parts=parsed.query_pairs().collect::<BTreeMap<_,_>>();assert_eq!(parts.get("sslmode").map(|v|v.as_ref()),Some("disable"));assert_eq!(parts.get("pool_max_conns").map(|v|v.as_ref()),Some("4"));
  assert!(!value.contains("a b%+/?"));assert!(uri("host=a,b user=x dbname=y",4).is_err());
 }
}
