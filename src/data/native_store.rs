//! Optional native source stores. These are immutable source feature rows,
//! not generated vector tiles, and never masquerade as Tegola providers.
use anyhow::{anyhow,ensure,Context,Result};
use crate::{catalog::FilterExpr,geometry::FeatureZoom,source_failure::{SourceFailure,SourceFailureKind}};
use geojson::{Feature,FeatureCollection,GeoJson,feature::Id};
use serde::{Deserialize,Serialize};
use serde_json::{Value,json};
use std::{path::{Path,PathBuf},sync::{Arc,OnceLock,atomic::{AtomicUsize,Ordering}},time::{Duration,SystemTime},collections::HashSet,process::Stdio};
use tokio::{io::{AsyncBufReadExt,AsyncWriteExt,BufReader},process::{Child,ChildStdin,ChildStdout,Command},sync::Mutex,time::timeout};
use futures_util::TryStreamExt;
use sha2::{Sha256,Digest};

const MAX_FEATURES:usize=20_000;
const MAX_WIRE:usize=32*1024*1024;
const MAX_VERTICES:usize=250_000;
const MAX_SHARDS:usize=200_000;
const MAX_QUERY_SHARDS:usize=1024;
const DEADLINE:Duration=Duration::from_secs(15);
fn budget()->anyhow::Error{SourceFailure(SourceFailureKind::FeatureBudget).into()}
fn unavailable()->anyhow::Error{SourceFailure(SourceFailureKind::ConnectionUnavailable).into()}
fn timed_out()->anyhow::Error{SourceFailure(SourceFailureKind::QueryTimeout).into()}

/// Sanitized operator-facing native-source errors. No raw driver text,
/// paths, SQL parameters or credentials leave this module.
#[derive(Debug)]pub struct NativeStoreError{pub code:&'static str,pub message:&'static str}
impl std::fmt::Display for NativeStoreError{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str(self.message)}}
impl std::error::Error for NativeStoreError{}
fn native_error(code:&'static str,message:&'static str)->anyhow::Error{NativeStoreError{code,message}.into()}
fn revision_changed()->anyhow::Error{native_error("native_source_revision_changed","Configured source generation changed; activate a new immutable revision")}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum StoreKind{Clickhouse,Geoparquet}
#[derive(Clone,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceStoreConfig{
 pub revision:String,
 #[serde(default,skip_serializing_if="Option::is_none")]pub filter:Option<FilterExpr>,
 #[serde(default,skip_serializing_if="Option::is_none")]pub user_env:Option<String>,
 #[serde(default,skip_serializing_if="Option::is_none")]pub password_env:Option<String>,
 #[serde(skip)]runtime:Option<Arc<Runtime>>,
}
struct FileStamp{len:u64,modified:SystemTime}
impl FileStamp{fn read(path:&Path)->Result<Self>{let m=std::fs::symlink_metadata(path).map_err(|_|anyhow!("source generation unavailable"))?;ensure!(m.is_file()&&!m.file_type().is_symlink(),"source shard is not an immutable regular file");Ok(Self{len:m.len(),modified:m.modified().map_err(|_|anyhow!("source generation metadata unavailable"))?})}
 fn verify(&self,path:&Path)->Result<()>{let other=Self::read(path)?;if self.len!=other.len||self.modified!=other.modified{return Err(revision_changed())}Ok(())}}
struct Shard{path:PathBuf,stamp:FileStamp,bounds:Option<[f64;4]>}
#[derive(Clone,Copy)]enum ClickReadMode{RequestReadOnly,ReaderWithMutableLimits,ReaderWithFixedLimits}
enum Runtime{
 Clickhouse{url:reqwest::Url,table:String,user:Option<String>,password:Option<String>,client:reqwest::Client,mode:tokio::sync::OnceCell<ClickReadMode>},
 Geoparquet{root:PathBuf,directory_time:Option<SystemTime>,shards:Vec<Shard>},
 SharedFgb{path:PathBuf,identity:crate::project::SharedFileIdentity},
}
fn ident(s:&str)->bool{!s.is_empty()&&s.len()<=63&&s.bytes().next().is_some_and(|b|b.is_ascii_alphabetic()||b==b'_')&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_')}
fn env(name:Option<&str>)->Result<Option<String>>{name.map(|n|{ensure!(ident(n),"invalid source environment alias");std::env::var(n).map_err(|_|anyhow!("configured source environment variable missing"))}).transpose()}
fn table(s:&str)->Result<String>{let (db,name)=s.split_once('.').context("source table must be database.table")?;ensure!(ident(db)&&ident(name),"invalid ClickHouse table");Ok(format!("\"{db}\".\"{name}\""))}
fn valid_bounds(b:[f64;4])->bool{b.iter().all(|v|v.is_finite())&&b[0]>=-180.&&b[2]<=180.&&b[1]>=-90.&&b[3]<=90.&&b[0]<b[2]&&b[1]<b[3]}
fn overlaps(a:[f64;4],b:[f64;4])->bool{a[0]<=b[2]&&a[2]>=b[0]&&a[1]<=b[3]&&a[3]>=b[1]}
fn shard_bounds(name:&str)->Option<[f64;4]>{
 let s=name.strip_prefix("part-z")?.strip_suffix(".parquet")?;
 let (z,s)=s.split_once("-x")?;let (x,s)=s.split_once("-y")?;let (y,seq)=s.split_once('-')?;
 if !seq.bytes().all(|b|b.is_ascii_digit())||seq.is_empty(){return None}
 let z=z.parse::<u8>().ok()?;let x=x.parse::<u32>().ok()?;let y=y.parse::<u32>().ok()?;
 if z>22{return None}let n=1u32<<z;if x>=n||y>=n{return None}
 // Equirectangular northward home cells from the import contract; all
 // intersecting ancestors/shards participate, with no geometry clipping.
 let n=f64::from(n);let x=f64::from(x);let y=f64::from(y);
 Some([-180.+x*360./n,-90.+y*180./n,-180.+(x+1.)*360./n,-90.+(y+1.)*180./n])
}
async fn click_read_mode(client:&reqwest::Client,url:&reqwest::Url,user:Option<&String>,password:Option<&String>)->Result<ClickReadMode>{
 let sql="SELECT toString(getSetting('readonly')),toString(getSetting('max_execution_time')),toString(getSetting('max_result_rows')),toString(getSetting('max_result_bytes')),toString(getSetting('max_rows_to_read')),toString(getSetting('max_bytes_to_read')),toString(getSetting('max_memory_usage')),toString(getSetting('result_overflow_mode')),toString(getSetting('read_overflow_mode')),toString(getSetting('timeout_overflow_mode')) FORMAT TabSeparatedRaw";
 let mut query=client.post(url.clone()).body(sql);if let Some(user)=user{query=query.basic_auth(user,password);}
 let resp=query.send().await.map_err(|e|if e.is_timeout(){timed_out()}else if e.is_connect(){unavailable()}else{native_error("native_source_query","ClickHouse reader capability check failed")})?;
 if !resp.status().is_success(){return Err(native_error("native_source_permission","Configured ClickHouse read-only role or endpoint denied access"))}
 let mut stream=resp.bytes_stream();let mut body=Vec::new();
 while let Some(bytes)=stream.try_next().await.map_err(|_|unavailable())?{ensure!(body.len().saturating_add(bytes.len())<=4096,"invalid ClickHouse reader capability response");body.extend_from_slice(&bytes);}
 let text=std::str::from_utf8(&body).map_err(|_|anyhow!("invalid ClickHouse reader capability response"))?;
 let fields=text.trim_end_matches(['\r','\n']).split('\t').collect::<Vec<_>>();
 ensure!(fields.len()==10,"invalid ClickHouse reader capability response");
 match fields[0]{
  "0" if user.is_none()=>Ok(ClickReadMode::RequestReadOnly),
  "0"=>Err(native_error("native_source_permission","Configured ClickHouse account must be a dedicated SELECT-only reader")),
  "2"=>Ok(ClickReadMode::ReaderWithMutableLimits),
  "1"=>{
   // Strict readonly=1 rejects even per-query LIMIT settings. Require
   // safe immutable server-profile budgets instead of retrying as admin.
   let expected=[12.,(MAX_FEATURES+1)as f64,MAX_WIRE as f64,20_000_000.,2.*1024.*1024.*1024.,536_870_912.];
   let compatible=fields[1..7].iter().zip(expected).all(|(value,max)|value.parse::<f64>().is_ok_and(|v|v>0.&&v<=max))&&fields[7..10].iter().all(|v|*v=="throw");
   if compatible{Ok(ClickReadMode::ReaderWithFixedLimits)}else{Err(native_error("native_source_reader_limits","ClickHouse readonly=1 reader needs fixed query, row, byte and memory limits; use the documented reader profile"))}
  }
  _=>Err(native_error("native_source_permission","Unsupported ClickHouse reader mode"))
 }
}
// Shared FlatGeobuf uses the same bounded original-WKB decoder as native
// source stores. The private GDAL worker opens only this physical driver.
fn fgb_args(temp:&Path,mode:&str)->std::process::Command{
 let mut c=std::process::Command::new("/usr/bin/python3");
 c.args(["-I","-c",include_str!("shared_fgb_worker.py"),mode]).env_clear()
  .env("PATH","/usr/bin:/bin").env("HOME",temp).env("TMPDIR",temp).env("CPL_TMPDIR",temp)
  .env("GDAL_CONFIG_FILE",temp.join("disabled.conf")).env("GDAL_DRIVER_PATH","disable")
  .env("GDAL_PAM_ENABLED","NO").env("GDAL_DISABLE_READDIR_ON_OPEN","EMPTY_DIR")
  .env("GDAL_CACHEMAX","64").env("GDAL_NUM_THREADS","1").env("PROJ_NETWORK","OFF")
  .env("OPENBLAS_NUM_THREADS","1").env("OMP_NUM_THREADS","1").env("MKL_NUM_THREADS","1")
  .env("CPL_VSIL_CURL_ALLOWED_EXTENSIONS",".unsupported").stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::null());c
}
fn fgb_probe(path:&Path)->Result<()>{
 let temp=tempfile::tempdir()?;let mut child=fgb_args(temp.path(),"probe").arg(path).spawn().map_err(|_|native_error("shared_fgb_unavailable","GDAL FlatGeobuf reader unavailable"))?;
 let start=std::time::Instant::now();loop{
  match child.try_wait(){Ok(Some(status))=>{ensure!(status.success(),"indexed physical FlatGeobuf with 2D geometry and EPSG:4326 or EPSG:3857 required");return Ok(())},Ok(None) if start.elapsed()<DEADLINE=>std::thread::sleep(Duration::from_millis(10)),_=>{let _=child.kill();let _=child.wait();return Err(timed_out())}}
 }
}
// Two reusable, isolated workers amortize GDAL startup without sharing
// dataset handles or retaining a previous request after cancellation.
struct FgbWorker{
 _child:Child,input:ChildStdin,output:BufReader<ChildStdout>,
 _temp:tempfile::TempDir,
}
impl FgbWorker{
 fn spawn()->Result<Self>{
  let temp=tempfile::tempdir()?;
  let mut c=fgb_args(temp.path(),"serve");c.stdin(Stdio::piped()).stdout(Stdio::piped());
  let mut c=Command::from(c);c.kill_on_drop(true);
  let mut child=c.spawn().map_err(|_|unavailable())?;
  let input=child.stdin.take().context("missing FlatGeobuf input")?;
  let output=BufReader::new(child.stdout.take().context("missing FlatGeobuf output")?);
  Ok(Self{_child:child,input,output,_temp:temp})
 }
 async fn request(&mut self,value:Value)->Result<()>{
  let request=serde_json::to_vec(&value)?;
  if request.len()>=16384{return Err(budget())}
  self.input.write_all(&request).await.map_err(|_|unavailable())?;
  self.input.write_all(b"\n").await.map_err(|_|unavailable())?;
  self.input.flush().await.map_err(|_|unavailable())?;
  Ok(())
 }
 async fn line(&mut self,limit:usize)->Result<Vec<u8>>{
  let mut output=Vec::new();
  loop{
   let buf=self.output.fill_buf().await.map_err(|_|unavailable())?;
   if buf.is_empty(){return Err(native_error("shared_fgb_read","FlatGeobuf window read failed"))}
   let end=buf.iter().position(|v|*v==b'\n');let n=end.unwrap_or(buf.len());
   if output.len().saturating_add(n)>limit{return Err(budget())}
   output.extend_from_slice(&buf[..n]);self.output.consume(n+usize::from(end.is_some()));
   if end.is_some(){break}
  }
  Ok(output)
 }
 async fn query(&mut self,path:&Path,bbox:[f64;4])->Result<(Vec<NativeRow>,bool)>{
  self.request(json!({"path":path.to_str().context("FlatGeobuf path must be UTF-8")?,"bbox":bbox})).await?;
  let output=self.line(MAX_WIRE).await?;
  #[derive(Deserialize)]struct Response{ok:bool,rows:Option<Vec<[String;3]>>,code:Option<String>,#[serde(default)]retire:bool}
  let r:Response=serde_json::from_slice(&output).map_err(|_|native_error("shared_fgb_read","FlatGeobuf window read failed"))?;
  if !r.ok{return Err(if r.code.as_deref()==Some("budget"){budget()}else{native_error("shared_fgb_read","FlatGeobuf window read failed")})}
  let rows=r.rows.context("missing FlatGeobuf rows")?.into_iter().map(|[id,hex,properties]|Ok(NativeRow{id,wkb:unhex(&hex)?,properties})).collect::<Result<Vec<_>>>()?;
  Ok((rows,r.retire))
 }
 /// Retain the complete original geometry under the same process-wide
 /// physical RAM admission as original-detail PostGIS. Python emits one
 /// bounded row at a time; it never materializes the entire window.
 async fn detail(&mut self,path:&Path,bbox:[f64;4],filter:Option<&FilterExpr>,zoom:Option<(&FeatureZoom,u8)>,cancelled:&(dyn Fn()->bool+Send+Sync))->Result<(GeoJson,Arc<crate::sources::LargeTileBudget>)>{
  use crate::sources::{detail_pool,detail_reserve,LargeTileBudget};
  const MIB:usize=1024*1024;
  let (pool,capacity)=detail_pool();
  let scratch_mib=(capacity/16).max(1);
  let scratch=detail_reserve(&pool,scratch_mib)?;
  let limit=(scratch_mib.saturating_mul(MIB)/32).min(MAX_WIRE);
  if limit<256{return Err(budget())}
  let mut retained=detail_reserve(&pool,0)?;
  self.request(json!({"path":path.to_str().context("FlatGeobuf path must be UTF-8")?,"bbox":bbox,"stream_max":limit})).await?;
  #[derive(Deserialize)]#[serde(deny_unknown_fields)]
  struct Packet{row:Option<[String;3]>,ok:Option<bool>,count:Option<usize>,retire:Option<bool>,code:Option<String>}
  let mut scanned=0usize;let mut points=0usize;let mut charge=0usize;let mut seen=HashSet::new();let mut features=Vec::new();
  loop{
   if cancelled(){return Err(timed_out())}
   let raw=self.line(limit).await?;
   let p:Packet=serde_json::from_slice(&raw).map_err(|_|native_error("shared_fgb_read","FlatGeobuf window read failed"))?;
   if p.ok==Some(false){return Err(if p.code.as_deref()==Some("budget"){budget()}else{native_error("shared_fgb_read","FlatGeobuf window read failed")})}
   let Some([id,hex,raw_props])=p.row else{
    ensure!(p.ok==Some(true)&&p.count==Some(scanned)&&p.retire==Some(true)&&p.code.is_none(),"incomplete FlatGeobuf window receipt");
    break
   };
   ensure!(p.ok.is_none()&&p.count.is_none()&&p.retire.is_none()&&p.code.is_none(),"invalid FlatGeobuf row packet");
   scanned=scanned.checked_add(1).ok_or_else(budget)?;
   ensure!(!id.is_empty()&&id.len()<=256&&!id.chars().any(char::is_control),"invalid native source feature identity");
   ensure!(raw_props.len()<=64*1024,"native source properties exceed per-feature budget");
   // IDs are tracked even for filtered-out features. Charge this index
   // too, rather than allowing unlimited scanned IDs outside admission.
   charge=charge.checked_add(128+id.len()).ok_or_else(budget)?;
   retained.merge(detail_reserve(&pool,charge.div_ceil(MIB).saturating_sub(retained.num_permits()))?);
   seen.try_reserve(1).map_err(|_|budget())?;
   ensure!(seen.insert(id.clone()),"duplicate native source feature identity");
   let props:serde_json::Map<String,Value>=serde_json::from_str(&raw_props).map_err(|_|anyhow!("native source properties must be a JSON object"))?;
   if !filter.is_none_or(|f|matches_filter(f,&props))||!matches_zoom(&props,zoom){continue}
   let row_charge=raw.len().checked_mul(16).and_then(|v|v.checked_add(1024)).ok_or_else(budget)?;
   // Protocol line and transient decoded row are covered by scratch.
   let wkb=unhex(&hex)?;
   let (geometry,n,_)=crate::postgis_wkb::decode_exact(&wkb).map_err(|_|anyhow!("invalid or unsupported native WGS84 geometry"))?;
   if !geometry_intersects(&geometry,bbox){continue}
   points=points.checked_add(n).ok_or_else(budget)?;
   charge=charge.checked_add(row_charge).ok_or_else(budget)?;
   retained.merge(detail_reserve(&pool,charge.div_ceil(MIB).saturating_sub(retained.num_permits()))?);
   features.try_reserve(1).map_err(|_|budget())?;
   features.push(Feature{id:Some(Id::String(id)),geometry:Some(geometry),properties:Some(props),..Default::default()});
  }
  if cancelled(){return Err(timed_out())}
  features.sort_by(|a,b|match (&a.id,&b.id){(Some(Id::String(a)),Some(Id::String(b)))=>a.cmp(b),_=>std::cmp::Ordering::Equal});
  tracing::info!(target:"map_tile_render_gpu::native_store",features=features.len(),scanned_features=scanned,vertices=points,retained_mib=retained.num_permits(),"FlatGeobuf original detail stream");
  drop(seen);drop(scratch);
  Ok((collection(features),LargeTileBudget::from_detail(retained)))
 }

}
fn fgb_slot()->&'static Mutex<Option<FgbWorker>>{
 static POOL:OnceLock<[Mutex<Option<FgbWorker>>;2]>=OnceLock::new();
 static NEXT:AtomicUsize=AtomicUsize::new(0);
 let pool=POOL.get_or_init(||[Mutex::new(None),Mutex::new(None)]);
 &pool[NEXT.fetch_add(1,Ordering::Relaxed)%pool.len()]
}
async fn fgb_query(path:&Path,bbox:[f64;4])->Result<Vec<NativeRow>>{
 let slot=fgb_slot();
 timeout(DEADLINE,async{
  let mut guard=slot.lock().await;
  let mut worker=match guard.take(){Some(w)=>w,None=>FgbWorker::spawn()?};
  // Worker is owned by this future, so timeout/cancellation/error kills
  // it; a partial line can never be reused by an unrelated request.
  let (rows,retire)=worker.query(path,bbox).await?;
  if !retire{*guard=Some(worker)}
  Ok(rows)
 }).await.map_err(|_|timed_out())?
}

impl SourceStoreConfig{
 pub fn shared_fgb(token:&str)->Result<Self>{
  let identity=crate::project::SharedFileIdentity::from_token(token)?;let path=crate::project::resolve_shared_store_layer(token)?;
  ensure!(path.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("fgb")),"expected shared FlatGeobuf");
  fgb_probe(&path)?;ensure!(identity.unchanged(),"shared FlatGeobuf changed during inspection");
  Ok(Self{revision:identity.fingerprint.clone(),filter:None,user_env:None,password_env:None,runtime:Some(Arc::new(Runtime::SharedFgb{path,identity}))})
 }
 pub fn is_shared_fgb(&self)->bool{matches!(self.runtime.as_deref(),Some(Runtime::SharedFgb{..}))}

 /// Whole-feature render stream. JSON inspection remains bounded. A 2D
 /// render supplies its authored feature-zoom predicate; original 3D
 /// detail deliberately supplies None. The native scene owns the lease.
 pub async fn fetch_fgb_detail(&self,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,cancelled:&(dyn Fn()->bool+Send+Sync))->Result<(GeoJson,Arc<crate::sources::LargeTileBudget>)>{
  ensure!(valid_bounds(bbox),"invalid source bounding box");
  let Some(Runtime::SharedFgb{path,identity})=self.runtime.as_deref() else{anyhow::bail!("expected shared FlatGeobuf")};
  if !identity.unchanged(){return Err(revision_changed())}
  let slot=fgb_slot();
  let result=timeout(Duration::from_secs(300),async{
   let mut guard=slot.lock().await;
   if cancelled(){return Err(timed_out())}
   let mut worker=match guard.take(){Some(w)=>w,None=>FgbWorker::spawn()?};
   // Retire streaming workers on success as well as failure. No large
   // window leaves a retained GDAL process or partial packet in the pool.
   worker.detail(path,bbox,self.filter.as_ref(),zoom,cancelled).await
  }).await.map_err(|_|timed_out())??;
  if !identity.unchanged(){return Err(revision_changed())}
  Ok(result)
 }

 pub fn prepare(&mut self,kind:StoreKind,path:Option<&Path>,table_name:Option<&str>,dsn_env:Option<&str>)->Result<()>{
  ensure!(!self.revision.is_empty()&&self.revision.len()<=128&&self.revision.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.')),"invalid immutable source revision");
  if let Some(f)=&self.filter{f.validate()?;}
  self.runtime=Some(Arc::new(match kind{
   StoreKind::Clickhouse=>{
    ensure!(path.is_none(),"ClickHouse source cannot include a local path");
    let raw=env(dsn_env)?.context("ClickHouse dsn_env required")?;
    let url=reqwest::Url::parse(&raw).map_err(|_|anyhow!("invalid ClickHouse HTTP endpoint"))?;
    ensure!(matches!(url.scheme(),"http"|"https")&&url.host_str().is_some()&&url.username().is_empty()&&url.password().is_none()&&url.query().is_none()&&url.fragment().is_none()&&(url.path()=="/"||url.path().is_empty()),"ClickHouse endpoint requires plain HTTP(S) origin without credentials or URL parameters");
    let user=env(self.user_env.as_deref())?;let password=env(self.password_env.as_deref())?;
    ensure!(password.is_none()||user.is_some(),"ClickHouse user_env required with password_env");
    let client=reqwest::Client::builder().connect_timeout(Duration::from_secs(3)).timeout(DEADLINE).redirect(reqwest::redirect::Policy::none()).build().map_err(|_|anyhow!("ClickHouse HTTP client unavailable"))?;
    Runtime::Clickhouse{url,table:table(table_name.context("ClickHouse table required")?)?,user,password,client,mode:Default::default()}
   },
   StoreKind::Geoparquet=>{
    ensure!(table_name.is_none()&&dsn_env.is_none()&&self.user_env.is_none()&&self.password_env.is_none(),"GeoParquet source requires only local path and revision");
    let raw=path.context("GeoParquet source path required")?;
    let m=std::fs::symlink_metadata(raw).map_err(|_|anyhow!("GeoParquet source unavailable"))?;
    ensure!(!m.file_type().is_symlink(),"GeoParquet source symlink not supported");
    let root=raw.canonicalize().map_err(|_|anyhow!("GeoParquet source unavailable"))?;
    let mut shards=Vec::new();let directory_time=if m.is_dir(){
     for row in std::fs::read_dir(&root).map_err(|_|anyhow!("GeoParquet source directory unavailable"))?{
      let row=row.map_err(|_|anyhow!("GeoParquet source directory unavailable"))?;
      let p=row.path();let Some(name)=row.file_name().to_str().map(str::to_owned)else{continue};
      if !name.ends_with(".parquet"){continue}
      ensure!(shards.len()<MAX_SHARDS,"GeoParquet shard inventory exceeds limit");
      let bounds=shard_bounds(&name).context("GeoParquet partition filename must identify its complete home cell")?;
      shards.push(Shard{stamp:FileStamp::read(&p)?,path:p,bounds:Some(bounds)});
     }
     Some(m.modified().map_err(|_|anyhow!("GeoParquet directory metadata unavailable"))?)
    }else{
     ensure!(root.extension().and_then(|v|v.to_str())==Some("parquet"),"configured GeoParquet source must be a .parquet file");
     shards.push(Shard{stamp:FileStamp::read(&root)?,path:root.clone(),bounds:None});None
    };
    ensure!(!shards.is_empty(),"GeoParquet source has no shards");
    shards.sort_by(|a,b|a.path.cmp(&b.path));
    Runtime::Geoparquet{root,directory_time,shards}
   }
  }));Ok(())
 }
 /// Cache identities are hashes of configured authority and immutable revision,
 /// not credentials. The current direct paths intentionally bypass final caches.
 pub fn identity(&self)->Result<[u8;32]>{
  let mut h=Sha256::new();h.update(b"native-store-v1");h.update(self.revision.as_bytes());
  match self.runtime.as_deref().context("native source not prepared")?{
   Runtime::Clickhouse{url,table,user,..}=>h.update(serde_json::to_vec(&(url.as_str(),table,user))?),
   Runtime::Geoparquet{root,..}=>h.update(serde_json::to_vec(root)?),
   Runtime::SharedFgb{identity,..}=>h.update(identity.fingerprint.as_bytes()),
  }h.update(serde_json::to_vec(&(&self.user_env,&self.password_env,&self.filter))?);Ok(h.finalize().into())
 }
 pub async fn fetch(&self,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>)->Result<GeoJson>{
  ensure!(valid_bounds(bbox),"invalid source bounding box");
  let runtime=self.runtime.as_deref().context("native source not prepared")?;
  let rows=match runtime{
   Runtime::SharedFgb{path,identity}=>{if !identity.unchanged(){return Err(revision_changed())}let rows=fgb_query(path,bbox).await?;if !identity.unchanged(){return Err(revision_changed())}rows},
   Runtime::Clickhouse{url,table,user,password,client,mode}=>{
    let mode=*mode.get_or_try_init(||click_read_mode(client,url,user.as_ref(),password.as_ref())).await?;
    let mut p=Predicate::new(Dialect::Clickhouse);
    let where_clause=p.build(self.filter.as_ref(),zoom)?;
    let sql=format!("SELECT feature_id,geometry_wkb,properties_json FROM {table} WHERE xmin <= {{xmax:Float64}} AND xmax >= {{xmin:Float64}} AND ymin <= {{ymax:Float64}} AND ymax >= {{ymin:Float64}} AND ({where_clause}) LIMIT {} FORMAT RowBinary",MAX_FEATURES+1);
    let mut params=vec![("param_xmin".into(),bbox[0].to_string()),("param_ymin".into(),bbox[1].to_string()),("param_xmax".into(),bbox[2].to_string()),("param_ymax".into(),bbox[3].to_string())];
    if matches!(mode,ClickReadMode::RequestReadOnly){params.push(("readonly".into(),"1".into()));}
    if !matches!(mode,ClickReadMode::ReaderWithFixedLimits){params.extend([("max_execution_time".into(),"12".into()),("max_result_rows".into(),(MAX_FEATURES+1).to_string()),("max_result_bytes".into(),MAX_WIRE.to_string()),("result_overflow_mode".into(),"throw".into()),("read_overflow_mode".into(),"throw".into()),("timeout_overflow_mode".into(),"throw".into()),("max_bytes_to_read".into(),(2_u64*1024*1024*1024).to_string()),("max_rows_to_read".into(),"20000000".into()),("max_memory_usage".into(),"536870912".into())]);}
    params.extend(p.params.into_iter().enumerate().map(|(i,v)|(format!("param_p{i}"),v.as_str().map(str::to_owned).unwrap_or_else(||v.to_string()))));
    let mut q=client.post(url.clone()).query(&params).body(sql);
    if let Some(user)=user{q=q.basic_auth(user,password.as_ref());}
    let resp=q.send().await.map_err(|e|if e.is_timeout(){timed_out()}else if e.is_connect(){unavailable()}else{anyhow!("ClickHouse source request failed")})?;
    if !resp.status().is_success(){
     let code=resp.headers().get("x-clickhouse-exception-code").and_then(|v|v.to_str().ok()).and_then(|v|v.parse::<u32>().ok());
     return Err(match code{Some(60|47)=>SourceFailure(SourceFailureKind::MissingRelation).into(),Some(159)=>timed_out(),Some(158|241|396)=>budget(),_ if matches!(resp.status().as_u16(),401|403)=>native_error("native_source_permission","Configured ClickHouse read-only role or endpoint denied access"),_=>native_error("native_source_query","ClickHouse rejected the source query; verify source schema and reader permissions")});
    }
    let mut stream=resp.bytes_stream();let mut body=Vec::new();
    while let Some(bytes)=stream.try_next().await.map_err(|e|if e.is_timeout(){timed_out()}else{anyhow!("ClickHouse source response failed")})?{
     if body.len().saturating_add(bytes.len())>MAX_WIRE{return Err(budget())}body.extend_from_slice(&bytes);
    }
    parse_row_binary(&body)?
   },
   Runtime::Geoparquet{root,directory_time,shards}=>{
    let verify_dir=||->Result<()>{
     if let Some(expected)=directory_time{let m=std::fs::metadata(root).map_err(|_|anyhow!("GeoParquet source unavailable"))?;if m.modified().ok().as_ref()!=Some(expected){return Err(revision_changed())}}Ok(())
    };
    verify_dir()?;
    let selected=shards.iter().filter(|s|s.bounds.is_none_or(|b|overlaps(b,bbox))).collect::<Vec<_>>();
    if selected.is_empty(){return Ok(collection(vec![]))}
    if selected.len()>MAX_QUERY_SHARDS{return Err(budget())}
    for s in &selected{s.stamp.verify(&s.path)?;}
    let mut p=Predicate::new(Dialect::Duckdb);let predicate=p.build(self.filter.as_ref(),zoom)?;
    let paths=selected.iter().map(|s|s.path.to_str().context("GeoParquet path must be UTF-8")).collect::<Result<Vec<_>>>()?;
    let rows=duck_query(json!({"paths":paths,"bbox":bbox,"predicate":predicate,"params":p.params})).await?;
    verify_dir()?;for s in &selected{s.stamp.verify(&s.path)?;}rows.into_iter().map(|[id,hex,properties]|Ok(NativeRow{id,wkb:unhex(&hex)?,properties})).collect::<Result<Vec<_>>>()?
   }
  };
  decode_rows(rows,self.filter.as_ref(),zoom,bbox)
 }
}
fn collection(features:Vec<Feature>)->GeoJson{GeoJson::FeatureCollection(FeatureCollection{bbox:None,features,foreign_members:None})}
fn unhex(s:&str)->Result<Vec<u8>>{
 ensure!(!s.is_empty()&&s.len()%2==0&&s.len()<=MAX_WIRE,"invalid native source WKB");
 let nibble=|x:u8|match x{b'0'..=b'9'=>Some(x-b'0'),b'a'..=b'f'=>Some(x-b'a'+10),b'A'..=b'F'=>Some(x-b'A'+10),_=>None};
 s.as_bytes().chunks_exact(2).map(|p|Ok(nibble(p[0]).context("invalid native source WKB")?*16+nibble(p[1]).context("invalid native source WKB")?)).collect()
}
#[derive(Clone,Debug)]struct NativeRow{id:String,wkb:Vec<u8>,properties:String}
// ClickHouse RowBinary three non-null String fields: feature_id,
// complete WKB, JSON object. VarUInt framing is validated before any
// allocation; malformed/overlong/truncated records fail the entire query.
fn row_field<'a>(body:&'a [u8],at:&mut usize,max:usize)->Result<&'a [u8]>{
 let mut value=0u64;let mut ended=false;
 for i in 0..10{
  let b=*body.get(*at).context("truncated ClickHouse RowBinary length")?;*at+=1;
  let part=u64::from(b&0x7f);
  ensure!(i<9||part<=1,"invalid ClickHouse RowBinary length");
  value|=part<<(7*i);
  if b&0x80==0{ensure!(i==0||part!=0,"noncanonical ClickHouse RowBinary length");ended=true;break;}
 }
 ensure!(ended,"invalid ClickHouse RowBinary length");
 let n=usize::try_from(value).map_err(|_|budget())?;if n>max{return Err(budget())}
 let end=at.checked_add(n).context("ClickHouse RowBinary length overflow")?;
 let bytes=body.get(*at..end).context("truncated ClickHouse RowBinary field")?;*at=end;Ok(bytes)
}
fn parse_row_binary(body:&[u8])->Result<Vec<NativeRow>>{
 if body.len()>MAX_WIRE{return Err(budget())}
 let mut at=0;let mut rows=Vec::new();
 while at<body.len(){
  if rows.len()>=MAX_FEATURES{return Err(budget())}
  let id=std::str::from_utf8(row_field(body,&mut at,256)?).map_err(|_|anyhow!("invalid ClickHouse feature identity UTF-8"))?.to_owned();
  let wkb=row_field(body,&mut at,MAX_WIRE)?.to_vec();
  let properties=std::str::from_utf8(row_field(body,&mut at,64*1024)?).map_err(|_|anyhow!("invalid ClickHouse properties UTF-8"))?.to_owned();
  rows.push(NativeRow{id,wkb,properties});
 }
 Ok(rows)
}
fn property<'a>(props:&'a serde_json::Map<String,Value>,field:&str)->Option<&'a Value>{
 if let Some(v)=props.get(field){return Some(v)}let mut p=field.split('.');let mut v=props.get(p.next()?)?;for(i,k)in p.enumerate(){if i>=3||k.is_empty(){return None}v=v.as_object()?.get(k)?;}Some(v)
}
fn matches_zoom(props:&serde_json::Map<String,Value>,zoom:Option<(&FeatureZoom,u8)>)->bool{
 let Some((r,z))=zoom else{return true};let range=property(props,&r.field).and_then(Value::as_str).and_then(|s|r.categories.get(s)).copied().unwrap_or(r.default_range);(range[0]..=range[1]).contains(&z)
}
fn matches_filter(f:&FilterExpr,props:&serde_json::Map<String,Value>)->bool{
 use FilterExpr::*;
 match f{
  And{children}=>children.iter().all(|v|matches_filter(v,props)),Or{children}=>children.iter().any(|v|matches_filter(v,props)),
  IsNull{column}=>props.get(column).is_none_or(Value::is_null),IsNotNull{column}=>props.get(column).is_some_and(|v|!v.is_null()),
  Eq{column,value}|Ne{column,value}|Lt{column,value}|Lte{column,value}|Gt{column,value}|Gte{column,value}=>{
   let Some(a)=props.get(column)else{return false};let ordering=match (a,value){(Value::String(a),Value::String(b))=>Some(a.cmp(b)),(Value::Bool(a),Value::Bool(b))=>Some(a.cmp(b)),(Value::Number(a),Value::Number(b))=>a.as_f64().zip(b.as_f64()).and_then(|(a,b)|a.partial_cmp(&b)),_=>None};
   ordering.is_some_and(|o|match f{Eq{..}=>o.is_eq(),Ne{..}=>o.is_ne(),Lt{..}=>o.is_lt(),Lte{..}=>o.is_le(),Gt{..}=>o.is_gt(),Gte{..}=>o.is_ge(),_=>false})
  }
 }
}
// Exact planar WGS84 geometry/rectangle intersection after conservative
// ClickHouse bbox pruning. Complete original WKB and polygon holes remain
// intact; this is a selection predicate, not a geometry clipping operation.
fn inside(p:&[f64],b:[f64;4])->bool{p.len()>=2&&p[0]>=b[0]&&p[0]<=b[2]&&p[1]>=b[1]&&p[1]<=b[3]}
fn segment_intersects(a:&[f64],c:&[f64],b:[f64;4])->bool{
 if inside(a,b)||inside(c,b){return true}
 if a.len()<2||c.len()<2{return false}
 let dx=c[0]-a[0];let dy=c[1]-a[1];
 for x in [b[0],b[2]]{if dx!=0.{let t=(x-a[0])/dx;if (0.0..=1.0).contains(&t){let y=a[1]+dy*t;if y>=b[1]&&y<=b[3]{return true}}}else if a[0]==x&&a[1].min(c[1])<=b[3]&&a[1].max(c[1])>=b[1]{return true}}
 for y in [b[1],b[3]]{if dy!=0.{let t=(y-a[1])/dy;if (0.0..=1.0).contains(&t){let x=a[0]+dx*t;if x>=b[0]&&x<=b[2]{return true}}}else if a[1]==y&&a[0].min(c[0])<=b[2]&&a[0].max(c[0])>=b[0]{return true}}
 false
}
fn line_intersects(line:&[Vec<f64>],b:[f64;4])->bool{line.iter().any(|p|inside(p,b))||line.windows(2).any(|p|segment_intersects(&p[0],&p[1],b))}
fn ring_contains(r:&[Vec<f64>],p:[f64;2])->bool{
 if r.len()<3{return false}
 let mut inside=false;let mut prev=&r[r.len()-1];
 for curr in r{
  if (curr[1]>p[1])!=(prev[1]>p[1])&&p[0]<(prev[0]-curr[0])*(p[1]-curr[1])/(prev[1]-curr[1])+curr[0]{inside=!inside;}
  prev=curr;
 }inside
}
fn polygon_intersects(rings:&[Vec<Vec<f64>>],b:[f64;4])->bool{
 let Some(outer)=rings.first()else{return false};
 if rings.iter().any(|r|line_intersects(r,b)||r.first().zip(r.last()).is_some_and(|(a,c)|segment_intersects(a,c,b))){return true}
 [[b[0],b[1]],[b[0],b[3]],[b[2],b[1]],[b[2],b[3]]].into_iter().any(|p|ring_contains(outer,p)&&!rings[1..].iter().any(|r|ring_contains(r,p)))
}
fn geometry_intersects(g:&geojson::Geometry,b:[f64;4])->bool{
 use geojson::Value::*;
 match &g.value{
  Point(p)=>inside(p,b),MultiPoint(p)=>p.iter().any(|p|inside(p,b)),
  LineString(l)=>line_intersects(l,b),MultiLineString(ls)=>ls.iter().any(|l|line_intersects(l,b)),
  Polygon(p)=>polygon_intersects(p,b),MultiPolygon(ps)=>ps.iter().any(|p|polygon_intersects(p,b)),
  GeometryCollection(gs)=>gs.iter().any(|g|geometry_intersects(g,b)),
 }
}
fn decode_rows(rows:Vec<NativeRow>,filter:Option<&FilterExpr>,zoom:Option<(&FeatureZoom,u8)>,bbox:[f64;4])->Result<GeoJson>{
 if rows.len()>MAX_FEATURES{return Err(budget())}
 let mut vertices=0usize;let mut estimate=0usize;let mut seen=HashSet::new();let mut features=Vec::new();
 for NativeRow{id,wkb,properties:raw} in rows{
  ensure!(!id.is_empty()&&id.len()<=256&&!id.chars().any(char::is_control),"invalid native source feature identity");
  ensure!(seen.insert(id.clone()),"duplicate native source feature identity");
  ensure!(raw.len()<=64*1024,"native source properties exceed per-feature budget");
  let props:serde_json::Map<String,Value>=serde_json::from_str(&raw).map_err(|_|anyhow!("native source properties must be a JSON object"))?;
  if !filter.is_none_or(|f|matches_filter(f,&props))||!matches_zoom(&props,zoom){continue}
  estimate=estimate.saturating_add(wkb.len().saturating_mul(8)).saturating_add(raw.len().saturating_mul(3)).saturating_add(1024);
  if estimate>MAX_WIRE{return Err(budget())}
  let (geometry,n,_)=crate::postgis_wkb::decode_exact(&wkb).map_err(|_|anyhow!("invalid or unsupported native WGS84 geometry"))?;
  vertices=vertices.saturating_add(n);if vertices>MAX_VERTICES{return Err(budget())}
  if !geometry_intersects(&geometry,bbox){continue}
  features.push(Feature{id:Some(Id::String(id)),geometry:Some(geometry),properties:Some(props),..Default::default()});
 }
 features.sort_by(|a,b|match (&a.id,&b.id){(Some(Id::String(a)),Some(Id::String(b)))=>a.cmp(b),_=>std::cmp::Ordering::Equal});Ok(collection(features))
}
#[derive(Clone,Copy)]enum Dialect{Clickhouse,Duckdb}
struct Predicate{dialect:Dialect,params:Vec<Value>}
impl Predicate{
 fn new(dialect:Dialect)->Self{Self{dialect,params:vec![]}}
 fn value(&mut self,value:Value,kind:&str)->String{let i=self.params.len();self.params.push(value);match self.dialect{Dialect::Clickhouse=>format!("{{p{i}:{kind}}}"),Dialect::Duckdb=>"?".to_owned()}}
 fn build(&mut self,filter:Option<&FilterExpr>,zoom:Option<(&FeatureZoom,u8)>)->Result<String>{
  let mut terms=vec![];if let Some(f)=filter{f.validate()?;terms.push(self.filter(f)?);}
  // Push down simple exact textual categories; dotted property paths
  // are evaluated in the renderer with the same literal-key precedence.
  if let Some(sel)=crate::sources::zoom_selection(zoom){if ident(&sel.field){
   if sel.exceptions.is_empty(){if !sel.default{terms.push("1=0".into())}}
   else{let exprs=sel.exceptions.iter().map(|s|self.compare(&sel.field,"=",Value::String(s.clone()))).collect::<Result<Vec<_>>>()?;
    let group=format!("({})",exprs.join(" OR "));
    terms.push(if sel.default{format!("NOT coalesce({group},false)")}else{format!("coalesce({group},false)")});
   }
  }}
  Ok(if terms.is_empty(){"1=1".to_owned()}else{terms.join(" AND ")})
 }
 fn filter(&mut self,f:&FilterExpr)->Result<String>{
  use FilterExpr::*;Ok(match f{
   And{children}|Or{children}=>format!("({})",children.iter().map(|v|self.filter(v)).collect::<Result<Vec<_>>>()?.join(if matches!(f,And{..}){" AND "}else{" OR "})),
   IsNull{column}|IsNotNull{column}=>{ensure!(ident(column),"invalid source property identifier");let expr=match self.dialect{Dialect::Clickhouse=>format!("(NOT JSONHas(properties_json,'{column}') OR JSONType(properties_json,'{column}')='Null')"),Dialect::Duckdb=>format!("(json_type(properties_json,'$.{column}') IS NULL OR json_type(properties_json,'$.{column}')='NULL')")};if matches!(f,IsNull{..}){expr}else{format!("NOT {expr}")}},
   Eq{column,value}|Ne{column,value}|Lt{column,value}|Lte{column,value}|Gt{column,value}|Gte{column,value}=>self.compare(column,match f{Eq{..}=>"=",Ne{..}=>"!=",Lt{..}=>"<",Lte{..}=>"<=",Gt{..}=>">",_=>">="},value.clone())?,
  })
 }
 fn compare(&mut self,column:&str,operator:&str,value:Value)->Result<String>{
  ensure!(ident(column),"invalid source property identifier");
  let (kind,guard,expr)=match (self.dialect,&value){
   (Dialect::Clickhouse,Value::String(_))=>("String",format!("JSONType(properties_json,'{column}')='String'"),format!("JSONExtractString(properties_json,'{column}')")),
   (Dialect::Clickhouse,Value::Bool(_))=>("Bool",format!("JSONType(properties_json,'{column}')='Bool'"),format!("JSONExtractBool(properties_json,'{column}')")),
   (Dialect::Clickhouse,Value::Number(_))=>("Float64",format!("JSONType(properties_json,'{column}') IN ('Int64','UInt64','Float64')"),format!("JSONExtractFloat(properties_json,'{column}')")),
   (Dialect::Duckdb,Value::String(_))=>("String",format!("json_type(properties_json,'$.{column}')='VARCHAR'"),format!("json_extract_string(properties_json,'$.{column}')")),
   (Dialect::Duckdb,Value::Bool(_))=>("Bool",format!("json_type(properties_json,'$.{column}')='BOOLEAN'"),format!("TRY_CAST(json_extract(properties_json,'$.{column}') AS BOOLEAN)")),
   (Dialect::Duckdb,Value::Number(_))=>("Float64",format!("json_type(properties_json,'$.{column}') IN ('BIGINT','UBIGINT','DOUBLE')"),format!("TRY_CAST(json_extract(properties_json,'$.{column}') AS DOUBLE)")),
   _=>return Err(anyhow!("invalid native source filter value"))
  };
  if let Some(n)=value.as_f64(){ensure!(n.abs()<=9_007_199_254_740_991.,"source numeric filter exceeds exact range");}
  let param=self.value(value,kind);
  Ok(format!("coalesce(({guard} AND {expr} {operator} {param}),false)"))
 }
}
struct Worker{_child:Child,input:ChildStdin,output:BufReader<ChildStdout>}
impl Worker{
 fn spawn()->Result<Self>{
  let python=std::env::var_os("MAP_DUCKDB_PYTHON").unwrap_or_else(||"python3".into());let mut cmd=Command::new(python);cmd.args(["-I","-u","-c",include_str!("native_store_worker.py")]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
  let mut child=cmd.spawn().map_err(|_|native_error("duckdb_spatial_unavailable","DuckDB Spatial worker unavailable; install the pinned DuckDB runtime and signed Spatial extension"))?;let input=child.stdin.take().context("DuckDB worker input unavailable")?;let output=BufReader::new(child.stdout.take().context("DuckDB worker output unavailable")?);Ok(Self{_child:child,input,output})
 }
 async fn query(&mut self,request:Value)->Result<Vec<[String;3]>>{
  let bytes=serde_json::to_vec(&request)?;if bytes.len()>4*1024*1024{return Err(budget())}
  self.input.write_all(&bytes).await.map_err(|_|unavailable())?;self.input.write_all(b"\n").await.map_err(|_|unavailable())?;self.input.flush().await.map_err(|_|unavailable())?;
  let mut response=Vec::new();loop{
   let buf=self.output.fill_buf().await.map_err(|_|unavailable())?;if buf.is_empty(){return Err(unavailable())}
   let end=buf.iter().position(|v|*v==b'\n');let n=end.unwrap_or(buf.len());
   if response.len().saturating_add(n)>MAX_WIRE{return Err(budget())}response.extend_from_slice(&buf[..n]);self.output.consume(n+usize::from(end.is_some()));if end.is_some(){break}
  }
  #[derive(Deserialize)]struct Response{ok:bool,rows:Option<Vec<[String;3]>>,code:Option<String>}
  let result:Response=serde_json::from_slice(&response).map_err(|_|anyhow!("invalid DuckDB worker response"))?;
  if !result.ok{return Err(match result.code.as_deref(){Some("budget")=>budget(),Some("schema")=>SourceFailure(SourceFailureKind::MissingRelation).into(),Some("unavailable")=>native_error("duckdb_spatial_unavailable","DuckDB Spatial worker unavailable; install the pinned DuckDB runtime and signed Spatial extension"),_=>native_error("native_source_query","DuckDB rejected the source query; verify GeoParquet source schema and geometry")})}
  result.rows.context("missing DuckDB source rows")
 }
}
async fn duck_query(request:Value)->Result<Vec<[String;3]>>{
 static POOL:OnceLock<[Mutex<Option<Worker>>;2]>=OnceLock::new();static NEXT:AtomicUsize=AtomicUsize::new(0);
 let pool=POOL.get_or_init(||[Mutex::new(None),Mutex::new(None)]);
 let slot=NEXT.fetch_add(1,Ordering::Relaxed)%pool.len();
 timeout(DEADLINE,async{
  let mut guard=pool[slot].lock().await;let mut worker=match guard.take(){Some(w)=>w,None=>Worker::spawn()?};
  let result=worker.query(request).await;
  // A cancelled or failed query drops this process, ensuring no partial
  // response can contaminate a later request. Ready workers are reused.
  if result.is_ok(){*guard=Some(worker)}result
 }).await.map_err(|_|timed_out())?
}

#[cfg(test)]mod tests{
 use super::*;
 #[tokio::test]async fn selected_shard_revision_change_fails_before_driver(){
  let dir=tempfile::tempdir().unwrap();
  let path=dir.path().join("part-z01-x00001-y00001-000000.parquet");
  std::fs::write(&path,b"test revision").unwrap();
  let mut store:SourceStoreConfig=serde_json::from_value(json!({"revision":"fixture"})).unwrap();
  store.prepare(StoreKind::Geoparquet,Some(dir.path()),None,None).unwrap();
  // Southern/western request cannot touch the north/east home cell.
  let empty=store.fetch([-170.,-80.,-160.,-70.],None).await.unwrap();
  assert!(matches!(empty,GeoJson::FeatureCollection(c) if c.features.is_empty()));
  std::fs::write(&path,b"changed immutable revision").unwrap();
  let error=store.fetch([1.,1.,2.,2.],None).await.unwrap_err();
  assert_eq!(error.downcast_ref::<NativeStoreError>().map(|e|e.code),Some("native_source_revision_changed"));
 }
 #[test]fn source_identity_separates_reader_authority_without_serializing_secret(){
  std::env::set_var("RMS_NATIVE_TEST_ENDPOINT","http://127.0.0.1:8123/");
  std::env::set_var("RMS_NATIVE_TEST_USER","reader");
  std::env::set_var("RMS_NATIVE_TEST_PASSWORD_A","test-secret-alpha");
  std::env::set_var("RMS_NATIVE_TEST_PASSWORD_B","test-secret-beta");
  let mut a:SourceStoreConfig=serde_json::from_value(json!({"revision":"fixture","user_env":"RMS_NATIVE_TEST_USER","password_env":"RMS_NATIVE_TEST_PASSWORD_A"})).unwrap();
  let mut b:SourceStoreConfig=serde_json::from_value(json!({"revision":"fixture","user_env":"RMS_NATIVE_TEST_USER","password_env":"RMS_NATIVE_TEST_PASSWORD_B"})).unwrap();
  for v in [&mut a,&mut b]{v.prepare(StoreKind::Clickhouse,None,Some("fixture.point"),Some("RMS_NATIVE_TEST_ENDPOINT")).unwrap();}
  assert_ne!(a.identity().unwrap(),b.identity().unwrap());
  assert!(!serde_json::to_string(&a).unwrap().contains("test-secret-alpha"));
 }
 #[test]fn safe_predicate_parameters_and_home_cell_overlap(){
  let f=FilterExpr::Eq{column:"name".into(),value:json!("x' OR 1=1")};let mut p=Predicate::new(Dialect::Clickhouse);let s=p.build(Some(&f),None).unwrap();assert!(!s.contains("OR 1=1"));assert_eq!(p.params,vec![json!("x' OR 1=1")]);
  assert!(table("x.table;DROP").is_err());assert!(shard_bounds("part-z4-x8-y8-0001.parquet").is_some());
  let world=shard_bounds("part-z0-x0-y0-0.parquet").unwrap();assert!(overlaps(world,[0.,0.,1.,1.]));
 }
 #[test]fn row_binary_checked_lengths_preserve_raw_wkb(){
  let wkb=unhex("0101000000000000000000F03F0000000000000040").unwrap();
  let mut raw=vec![2,b'n',b'1',wkb.len()as u8];raw.extend(&wkb);raw.extend([2,b'{',b'}']);
  let rows=parse_row_binary(&raw).unwrap();assert_eq!(rows.len(),1);assert_eq!(rows[0].wkb,wkb);
  assert_eq!(rows[0].id,"n1");assert_eq!(rows[0].properties,"{}");
  assert!(parse_row_binary(&raw[..raw.len()-1]).is_err());
  assert!(parse_row_binary(&[0x80,0x00]).is_err());assert!(parse_row_binary(&[0xff;10]).is_err());
  assert!(parse_row_binary(&[0x81,0x02]).is_err()); // 257-byte ID capped before allocation
  let mut invalid_id=raw.clone();invalid_id[1]=0xff;assert!(parse_row_binary(&invalid_id).is_err());
  let mut invalid_props=raw.clone();let last=invalid_props.len()-1;invalid_props[last]=0xff;assert!(parse_row_binary(&invalid_props).is_err());
 }
 #[test]fn exact_intersection_excludes_bbox_false_positives_and_holes(){
  use geojson::{Geometry,Value};
  let l=Geometry::new(Value::LineString(vec![vec![0.,0.],vec![2.,2.]]));
  assert!(!geometry_intersects(&l,[0.,1.5,0.2,2.]));assert!(geometry_intersects(&l,[1.,1.,1.5,1.5]));
  let rect=|a:f64,b:f64|vec![vec![a,a],vec![b,a],vec![b,b],vec![a,b],vec![a,a]];
  let p=Geometry::new(Value::Polygon(vec![rect(0.,10.),rect(3.,7.)]));
  assert!(!geometry_intersects(&p,[4.,4.,6.,6.]));
  assert!(geometry_intersects(&p,[2.,2.,4.,4.]));assert!(geometry_intersects(&p,[3.,3.,4.,4.]));
 }
 #[test]fn shared_wkb_identity_and_filters(){
  let rows=vec![NativeRow{id:"n1".into(),wkb:unhex("0101000000000000000000F03F0000000000000040").unwrap(),properties:r#"{"name":"a","foo":2}"#.into()}];
  let geo=decode_rows(rows.clone(),Some(&FilterExpr::Eq{column:"name".into(),value:json!("a")}),None,[0.,0.,3.,3.]).unwrap();
  let GeoJson::FeatureCollection(c)=geo else{panic!()};assert_eq!(c.features.len(),1);assert_eq!(c.features[0].id,Some(Id::String("n1".into())));
  let mut dupe=rows.clone();dupe.extend(rows);assert!(decode_rows(dupe,None,None,[0.,0.,3.,3.]).is_err());
 }
}
