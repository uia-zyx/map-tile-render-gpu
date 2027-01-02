//! Explicit, read-only identification of a raw OSM input already represented
//! by the committed regional importer. No import, new tables, file copies,
//! credentials, arbitrary filesystem paths, or raw-PBF tile decoding.
use super::*;
use anyhow::ensure;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::fs::{File,Metadata,OpenOptions};
use std::io::Read;

const MAX_PBF_BYTES:u64=512*1024*1024*1024;
const MAX_MANIFEST:usize=16*1024*1024;
const FLEX:&str="osm2pgsql 2.1.1 Flex / PostGIS (direct three tables)";
const OSMIUM:&str="Osmium Tool 1.18.0 / PostGIS (thematic physical partitions)";
const PHYSICAL_TABLES:[(&str,&str);3]=[("planet_osm_polygon","polygon"),("planet_osm_line","line"),("planet_osm_point","point")];

#[derive(Clone,Debug,Serialize,PartialEq,Eq)]
struct ManagedTable{source_id:String,table_id:String,geometry_type:&'static str}
#[derive(Clone,Debug,Serialize,PartialEq,Eq)]
struct PreparedPbf{generation:String,match_kind:&'static str,tables:Vec<ManagedTable>}
#[derive(Clone,Debug,PartialEq,Eq)]
struct Snapshot{digest:String,bytes:u64}
#[derive(Clone,Debug,PartialEq,Eq)]
struct Attestation{
 generation:String,pointer:PathBuf,source:PathBuf,digest:String,
 snapshot:Snapshot,inputs:Vec<Snapshot>,manifest_sha:String,
}
fn lower_hex(s:&str,len:usize)->bool{s.len()==len&&s.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))}
fn hash(data:&[u8])->String{Sha256::digest(data).iter().map(|b|format!("{b:02x}")).collect()}
fn canonical_regular(path:&Path)->Result<Metadata>{
 let m=std::fs::symlink_metadata(path)?;
 ensure!(path.is_absolute()&&m.is_file()&&!m.file_type().is_symlink()&&path.canonicalize()?==path,"invalid managed regular file");
 Ok(m)
}
fn unchanged(a:&Metadata,b:&Metadata)->bool{
 if !a.is_file()||!b.is_file()||a.len()!=b.len()||a.modified().ok()!=b.modified().ok(){return false}
 #[cfg(unix)]{
  use std::os::unix::fs::MetadataExt;
  return a.dev()==b.dev()&&a.ino()==b.ino()&&a.ctime()==b.ctime()&&a.ctime_nsec()==b.ctime_nsec()
    &&a.mtime()==b.mtime()&&a.mtime_nsec()==b.mtime_nsec();
 }
 #[cfg(not(unix))]{a.created().ok()==b.created().ok()}
}
fn open_stable(path:&Path,before:&Metadata)->Result<File>{
 let mut options=OpenOptions::new();options.read(true);
 #[cfg(unix)]{
  use std::os::unix::fs::OpenOptionsExt;
  // A concurrent replacement by a pipe or final symlink must not block or
  // follow it. Identity checks also fence parent-directory substitution.
  options.custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK);
 }
 let f=options.open(path)?;
 ensure!(unchanged(before,&f.metadata()?),"dataset changed during open");
 Ok(f)
}
fn finished(path:&Path,f:&File,before:&Metadata)->Result<()>{
 ensure!(unchanged(before,&f.metadata()?)&&unchanged(before,&canonical_regular(path)?),"dataset changed during read");
 Ok(())
}
fn bounded(path:&Path,limit:usize)->Result<Vec<u8>>{
 let before=canonical_regular(path)?;
 ensure!(before.len()<=limit as u64,"managed metadata exceeds byte limit");
 let mut file=open_stable(path,&before)?;
 let mut data=Vec::with_capacity(before.len() as usize);
 (&mut file).take(limit as u64+1).read_to_end(&mut data)?;
 finished(path,&file,&before)?;
 ensure!(data.len() as u64==before.len(),"managed metadata changed length");
 Ok(data)
}
fn digest_record(value:&Value)->Result<Snapshot>{
 let digest=value["sha256"].as_str().filter(|v|lower_hex(v,64)).context("invalid snapshot SHA256")?;
 let bytes=value["pbf_bytes"].as_u64().filter(|n|(1..=MAX_PBF_BYTES).contains(n)).context("invalid snapshot size")?;
 Ok(Snapshot{digest:digest.into(),bytes})
}
fn valid_ledger_entry(manifest:&Value,key:&str,data:&[u8])->bool{
 // Older validated Flex layouts may lack an artifact ledger. If a ledger
 // exists it must attest the exact same bytes as the launcher provenance.
 if manifest.get("artifacts").is_none(){return true}
 let record=&manifest["artifacts"][key];
 record["bytes"].as_u64()==Some(data.len() as u64)&&record["sha256"].as_str()==Some(hash(data).as_str())
}
fn attestation(g:&str,digest:&str,pointer:&Path,source_path:&Path)->Result<Attestation>{
 ensure!(lower_hex(g,16)&&lower_hex(digest,64),"invalid immutable generation identity");
 let first=bounded(pointer,32)?;
 ensure!(std::str::from_utf8(&first)?.trim()==g,"active generation changed");
 let dir=pointer.parent().context("missing generation directory")?.join(g);
 ensure!(dir.canonicalize()?==dir&&source_path==dir.join("source.json"),"provenance path is outside exact active generation");
 let source_bytes=bounded(source_path,8192)?;
 let digest_bytes=bounded(&dir.join("source.sha256"),66)?;
 let manifest_bytes=bounded(&dir.join("manifest.json"),MAX_MANIFEST)?;
 let source:Value=serde_json::from_slice(&source_bytes)?;
 let manifest:Value=serde_json::from_slice(&manifest_bytes)?;
 ensure!(std::str::from_utf8(&digest_bytes)?.trim()==digest
   &&manifest["generation"]==g&&manifest["render_mode"]=="direct"
   &&manifest.get("storage").is_none_or(|v|v=="postgis")
   &&source["source_id"]=="regional"&&source["timestamp_basis"]=="PBF replication header",
   "not an attested managed PostGIS generation");
 let full=digest_record(&manifest["snapshot"])?;
 ensure!(full.digest==digest&&digest_record(&source)?==full,"active source digest or size mismatch");
 ensure!(valid_ledger_entry(&manifest,"source.json",&source_bytes)&&valid_ledger_entry(&manifest,"source.sha256",&digest_bytes),"managed source ledger differs");
 let profile=&manifest["settings"]["import_profile"];
 let relation_kind=match source["import_method"].as_str(){
  Some(FLEX) if profile.is_null()||profile=="flex"=>"r",
  Some(OSMIUM) if profile=="osmium"&&manifest["osmium"]["tool_version"]=="1.18.0"=>"p",
  _=>anyhow::bail!("unrecognized managed importer profile"),
 };
 let schema=format!("map_region_{g}");
 let relations=manifest["inventory"]["relations"].as_array().context("missing committed relation inventory")?;
 for (table,_) in PHYSICAL_TABLES{
  let entries=relations.iter().filter(|r|r.as_array().is_some_and(|v|v.len()==3&&v[0]==schema&&v[1]==table)).collect::<Vec<_>>();
  ensure!(entries.len()==1&&entries[0][2]==relation_kind,"managed source absent from committed inventory");
 }
 let mut inputs=Vec::new();
 if let Some(rows)=manifest.get("inputs"){
  let rows=rows.as_array().context("invalid committed input list")?;
  ensure!((1..=128).contains(&rows.len()),"invalid committed input count");
  for row in rows{inputs.push(digest_record(row)?);}
 }
 // With a single recorded input, a different snapshot digest is not proof
 // that it was merged. Only a genuinely multi-input generation can offer
 // the explicit "use full combined active region" alternative.
 if inputs.len()==1{ensure!(inputs[0]==full,"single importer input differs from active snapshot");}
 ensure!(bounded(pointer,32)?==first,"active pointer changed during provenance check");
 Ok(Attestation{generation:g.into(),pointer:pointer.into(),source:source_path.into(),digest:digest.into(),snapshot:full,inputs,manifest_sha:hash(&manifest_bytes)})
}
impl Attestation{
 fn from_env()->Result<Self>{
  let g=std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION")?;
  let digest=std::env::var("MAP_SHEET_PROVENANCE_SHA256")?;
  let pointer=PathBuf::from(std::env::var_os("MAP_POSTGIS_FINAL_STATIC_POINTER").context("no managed active pointer")?);
  let source=PathBuf::from(std::env::var_os("MAP_SHEET_SOURCE_PROVENANCE").context("no managed source provenance")?);
  attestation(&g,&digest,&pointer,&source)
 }
 fn still_current(&self)->Result<bool>{Ok(attestation(&self.generation,&self.digest,&self.pointer,&self.source)?==*self)}
 fn possible_size(&self,bytes:u64)->bool{
  self.snapshot.bytes==bytes||(self.inputs.len()>1&&self.inputs.iter().any(|i|i.bytes==bytes))
 }
 fn matching(&self,s:&Snapshot)->Option<&'static str>{
  if &self.snapshot==s{Some("snapshot")}
  else if self.inputs.len()>1&&self.inputs.contains(s){Some("merged_input")}
  else{None}
 }
 fn verify_file(&self,path:&Path)->Result<Option<&'static str>>{
  let before=canonical_regular(path)?;
  if !self.possible_size(before.len()){return Ok(None)}
  let mut file=open_stable(path,&before)?;
  let mut digest=Sha256::new();let mut size=0u64;let mut chunk=vec![0u8;1024*1024];
  loop{
   let n=file.read(&mut chunk)?;
   if n==0{break}
   size=size.checked_add(n as u64).context("PBF byte count overflow")?;
   ensure!(size<=before.len(),"PBF grew while verifying");
   digest.update(&chunk[..n]);
  }
  finished(path,&file,&before)?;
  ensure!(size==before.len(),"PBF changed size during verification");
  if !self.still_current()?{return Ok(None)}
  Ok(self.matching(&Snapshot{bytes:size,digest:digest.finalize().iter().map(|b|format!("{b:02x}")).collect()}))
 }
}
fn registered_tables(app:&Shared,g:&str)->Option<Vec<ManagedTable>>{
 // Use the actually loaded configured catalog + the same managed source
 // attestation used by Tegola. No arbitrary path/table/DSN from this API.
 let mut tables=Vec::new();
 for (physical,geometry_type) in PHYSICAL_TABLES{
  let layer=app.layers.iter().find(|l|l.catalog_leaf.as_ref().is_some_and(|b|
   b.source_id()=="regional"&&b.table.table==physical&&b.table.geometry_column=="way"
   &&source_cache::managed_regional_generation(l).as_deref()==Some(g)))?;
  let leaf=layer.catalog_leaf.as_ref()?;
  let bound=app.catalog.project_binding(leaf.source_id(),&leaf.table.id,None).ok()?;
  if bound.table!=leaf.table||app.catalog.leaf_dsn(&bound).ok().as_deref()!=layer.dsn.as_deref(){return None}
  tables.push(ManagedTable{source_id:leaf.source_id().into(),table_id:leaf.table.id.clone(),geometry_type});
 }
 Some(tables)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResolveQuery{path:String}
#[derive(Serialize)]
struct ResolveReply{prepared:Option<PreparedPbf>}
static PROBE:OnceLock<Arc<Semaphore>>=OnceLock::new();
pub(super) async fn resolve(State(app):State<Shared>,method:axum::http::Method,headers:axum::http::HeaderMap,Query(query):Query<ResolveQuery>)->ApiResult<Response>{
 if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"shared datasets are available only in the local operator studio".into()))}
 // Read-only, but an explicit verification can be disk intensive. Reject
 // cross-site browser probes and admit only one hashing operation at a time.
 if method!=axum::http::Method::GET{return Err(ApiError(StatusCode::METHOD_NOT_ALLOWED,"select a dataset before verification".into()))}
 if !request_guard::same_origin(&headers){return Err(ApiError(StatusCode::FORBIDDEN,"cross-site dataset verification refused".into()))}
 if query.path.len()>1030||!query.path.to_ascii_lowercase().ends_with(".pbf"){return Err(bad("select a shared OSM PBF file"))}
 let permit=PROBE.get_or_init(||Arc::new(Semaphore::new(1))).clone().try_acquire_owned()
  .map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"another dataset verification is in progress; retry".into()))?;
 let prepared=tokio::task::spawn_blocking(move||->ApiResult<Option<PreparedPbf>>{
  let _permit=permit;
  let path=map_tile_render_gpu::project::resolve_shared_store_file(&query.path).map_err(|_|bad("shared OSM PBF file unavailable"))?;
  let Ok(attest)=Attestation::from_env() else{return Ok(None)};
  let Some(tables)=registered_tables(&app,&attest.generation)else{return Ok(None)};
  let Some(match_kind)=attest.verify_file(&path).map_err(|_|bad("dataset or importer generation changed during verification; retry safely"))? else{return Ok(None)};
  // Source authorization may have changed while a large raw file was
  // being verified; don't return stale catalog handles to a project.
  if registered_tables(&app,&attest.generation).as_ref()!=Some(&tables){return Ok(None)}
  Ok(Some(PreparedPbf{generation:attest.generation,match_kind,tables}))
 }).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"dataset verification unavailable".into()))??;
 Ok(([(header::CACHE_CONTROL,"no-store")],Json(ResolveReply{prepared})).into_response())
}

#[cfg(test)]
mod tests{
 use super::*;
 const G:&str="0123456789abcdef";
 fn record(bytes:&[u8])->Value{json!({"sha256":hash(bytes),"pbf_bytes":bytes.len()})}
 struct Fixture{_temp:tempfile::TempDir,root:PathBuf,pointer:PathBuf,source:PathBuf,manifest:PathBuf,digest:String}
 impl Fixture{
  fn new(full:&[u8],inputs:&[&[u8]])->Self{
   let temp=tempfile::tempdir().unwrap();let root=temp.path().canonicalize().unwrap();let dir=root.join(G);std::fs::create_dir(&dir).unwrap();
   let source=dir.join("source.json");let pointer=root.join("active");let manifest=dir.join("manifest.json");let digest=hash(full);
   let payload=json!({"source_id":"regional","sha256":digest,"pbf_bytes":full.len(),"timestamp_basis":"PBF replication header","import_method":OSMIUM});
   let source_bytes=serde_json::to_vec(&payload).unwrap();let digest_bytes=format!("{digest}\n").into_bytes();
   std::fs::write(&source,&source_bytes).unwrap();std::fs::write(dir.join("source.sha256"),&digest_bytes).unwrap();std::fs::write(&pointer,format!("{G}\n")).unwrap();
   let relations=PHYSICAL_TABLES.iter().map(|(table,_)|json!([format!("map_region_{G}"),table,"p"])).collect::<Vec<_>>();
   let metadata=json!({"generation":G,"render_mode":"direct","inputs":inputs.iter().map(|x|record(x)).collect::<Vec<_>>(),
     "snapshot":record(full),"settings":{"import_profile":"osmium"},"osmium":{"tool_version":"1.18.0"},
     "inventory":{"relations":relations},"artifacts":{"source.json":{"sha256":hash(&source_bytes),"bytes":source_bytes.len()},
       "source.sha256":{"sha256":hash(&digest_bytes),"bytes":digest_bytes.len()}}});
   std::fs::write(&manifest,serde_json::to_vec(&metadata).unwrap()).unwrap();
   Self{_temp:temp,root,pointer,source,manifest,digest}
  }
  fn parse(&self)->Result<Attestation>{attestation(G,&self.digest,&self.pointer,&self.source)}
  fn pbf(&self,name:&str,bytes:&[u8])->PathBuf{let p=self.root.join(name);std::fs::write(&p,bytes).unwrap();p}
  fn edit_manifest(&self,f:impl FnOnce(&mut Value)){let mut m:Value=serde_json::from_slice(&std::fs::read(&self.manifest).unwrap()).unwrap();f(&mut m);std::fs::write(&self.manifest,serde_json::to_vec(&m).unwrap()).unwrap();}
 }
 #[test]
 fn shared_pbf_match_requires_full_digest_not_name_size_or_extension(){
  let data=b"exact active input PBF";let f=Fixture::new(data,&[data]);let active=f.parse().unwrap();
  let same=f.pbf("renamed.pbf",data);assert_eq!(active.verify_file(&same).unwrap(),Some("snapshot"));
  let wrong=f.pbf("matching-name.pbf",b"EXACT ACTIVE INPUT PBF");assert_eq!(std::fs::metadata(&wrong).unwrap().len(),data.len() as u64);
  assert_eq!(active.verify_file(&wrong).unwrap(),None);
  assert_eq!(active.verify_file(&f.pbf("different-size.pbf",b"nope")).unwrap(),None);
 }
 #[test]
 fn shared_pbf_merged_input_is_explicit_and_never_a_standalone_source(){
  let full=b"committed combined PBF";let a=b"raw A";let b=b"raw B";
  let f=Fixture::new(full,&[a,b]);let active=f.parse().unwrap();
  assert_eq!(active.verify_file(&f.pbf("a.pbf",a)).unwrap(),Some("merged_input"));
  assert_eq!(active.verify_file(&f.pbf("b.pbf",b)).unwrap(),Some("merged_input"));
  assert_eq!(active.verify_file(&f.pbf("aggregate.pbf",full)).unwrap(),Some("snapshot"));
  assert_eq!(active.verify_file(&f.pbf("forged.pbf",b"raw C")).unwrap(),None);
  let invalid=Fixture::new(full,&[a]);assert!(invalid.parse().is_err());
 }
 #[test]
 fn shared_pbf_refuses_stale_generation_metadata_and_unattested_tables(){
  let data=b"exact PBF";let f=Fixture::new(data,&[data]);let checked=f.parse().unwrap();let raw=f.pbf("raw.pbf",data);
  // A pointer changed after initial validation cannot make stale aliases
  // available even if the raw bytes still match.
  std::fs::write(&f.pointer,"aaaaaaaaaaaaaaaa\n").unwrap();assert!(checked.verify_file(&raw).is_err());
  std::fs::write(&f.pointer,format!("{G}\n")).unwrap();
  f.edit_manifest(|m|m["inventory"]["relations"][0][1]=json!("other_table"));assert!(f.parse().is_err());
  let f=Fixture::new(data,&[data]);f.edit_manifest(|m|m["storage"]=json!("geoparquet"));assert!(f.parse().is_err());
  let f=Fixture::new(data,&[data]);f.edit_manifest(|m|m["snapshot"]["pbf_bytes"]=json!(data.len()+1));assert!(f.parse().is_err());
  let f=Fixture::new(data,&[data]);f.edit_manifest(|m|m["artifacts"]["source.json"]["sha256"]=json!("a".repeat(64)));assert!(f.parse().is_err());
 }
 #[cfg(unix)]
 #[test]
 fn shared_pbf_refuses_symlinked_raw_file_and_provenance(){
  let data=b"exact PBF";let f=Fixture::new(data,&[data]);let checked=f.parse().unwrap();let raw=f.pbf("raw.pbf",data);
  let link=f.root.join("link.pbf");std::os::unix::fs::symlink(&raw,&link).unwrap();
  assert!(checked.verify_file(&link).is_err());
  let extra=f.root.join("elsewhere.json");std::fs::rename(&f.source,&extra).unwrap();std::os::unix::fs::symlink(&extra,&f.source).unwrap();assert!(f.parse().is_err());
 }
 #[tokio::test]
 async fn actual_shared_pbf_resolver_uses_existing_managed_catalog(){
  use axum::{body::{Body,to_bytes},http::Request};use tower::ServiceExt;
  if std::env::var("RUSTMAP_SHARED_PBF_LIVE").as_deref()!=Ok("1"){return}
  let source=std::env::var("RUSTMAP_SHARED_PBF_TOKEN").unwrap();
  let config=std::env::var("MAP_CONFIG").unwrap();
  let app=Arc::new(App::new(Path::new(&config)).await.unwrap());
  let router=Router::new().route("/api/store/pbf/resolve",get(resolve)).with_state(app);
  let mut url=reqwest::Url::parse("http://localhost/api/store/pbf/resolve").unwrap();url.query_pairs_mut().append_pair("path",&source);
  let uri=format!("{}?{}",url.path(),url.query().unwrap());
  let res=router.clone().oneshot(Request::builder().method("GET").uri(&uri).header("host","localhost")
   .header("sec-fetch-site","same-origin").body(Body::empty()).unwrap()).await.unwrap();
  assert_eq!(res.status(),StatusCode::OK);
  let data:Value=serde_json::from_slice(&to_bytes(res.into_body(),65536).await.unwrap()).unwrap();
  assert_eq!(data["prepared"]["generation"],std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION").unwrap());
  assert_eq!(data["prepared"]["match_kind"],"snapshot");
  let handles=data["prepared"]["tables"].as_array().unwrap();assert_eq!(handles.len(),3);
  assert!(handles.iter().all(|v|v["source_id"]=="regional"));
  let ids=handles.iter().map(|v|v["table_id"].as_str().unwrap()).collect::<std::collections::BTreeSet<_>>();
  assert_eq!(ids,std::collections::BTreeSet::from(["areas","lines","points"]));println!("ACTUAL_SHARED_PBF_RESOLVER_PASS {}",data);
  let res=router.clone().oneshot(Request::builder().method("GET").uri(&uri).header("host","localhost")
   .header("sec-fetch-site","cross-site").body(Body::empty()).unwrap()).await.unwrap();
  assert_eq!(res.status(),StatusCode::FORBIDDEN);
  let invalid=router.oneshot(Request::builder().method("GET").uri("/api/store/pbf/resolve?path=store%3Avector%2F..%2Ffoo.pbf").header("host","localhost")
   .body(Body::empty()).unwrap()).await.unwrap();assert_eq!(invalid.status(),StatusCode::BAD_REQUEST);
 }
}
