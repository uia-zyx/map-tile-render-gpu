//! Operator-managed common datasets. References are identifiers, never client
//! filesystem paths. Project-owned assets/cache/generations are out of scope.
use super::*;

const ROOTS: [&str;3] = ["vector","raster","data"];
pub(super) const GEOJSON_BYTES:u64=8*1024*1024;
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicBool,Ordering};
static SCANS:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(2);

pub(crate) fn root()->Result<PathBuf>{
    ensure!(std::env::var("MAP_PUBLIC_VIEWER").as_deref()!=Ok("1"),"shared store is operator-only");
    let root=std::env::var_os("MAP_SHARED_STORE_ROOT").map(PathBuf::from).unwrap_or_else(||PathBuf::from("/app/store"));
    ensure!(root.is_absolute(),"shared store root must be absolute");
    // Do not create a directory as a side effect of listing, and do not accept
    // symlinks in any root component (bind-mounted real directories are valid).
    ensure!(root.symlink_metadata()?.is_dir()&&root.canonicalize()?==root,"invalid shared store root");
    Ok(root)
}
fn component(s:&str)->bool{
    !s.is_empty()&&!s.starts_with('.')&&s.len()<=255&&!s.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|':'|'%'|'?'|'#'))
}
fn parts(token:&str)->Result<Vec<&str>>{
    let tail=token.strip_prefix("store:").context("invalid shared store token")?;
    ensure!(tail.len()<=1024,"shared store path too long");
    let parts:Vec<_>=tail.split('/').collect();
    ensure!((2..=17).contains(&parts.len())&&ROOTS.contains(&parts[0])&&parts[1..].iter().all(|p|component(p)),"invalid shared store path");
    ensure!(kind(parts.last().unwrap()).is_some(),"unsupported shared store format");
    Ok(parts)
}
pub(super) fn validate(token:&str)->Result<()>{parts(token).map(|_|())}
fn kind(name:&str)->Option<&'static str>{
    let n=name.to_ascii_lowercase();
    if n.ends_with(".osm.pbf")||n.ends_with(".pbf"){return Some("osm_pbf")}
    match n.rsplit_once('.')?.1{
        "geojson"=>Some("geojson"),"tif"|"tiff"=>Some("geotiff"),"mbtiles"=>Some("mbtiles"),
        "fgb"=>Some("flatgeobuf"),"gpkg"|"shp"|"kml"|"kmz"|"zip"|"gml"|"osm"=>Some("other_vector"),_=>None,
    }
}
/// Validate each ancestor, and the final regular file. Do not rely solely on
/// a path-prefix test, which would accept links pointing elsewhere in store.
fn resolve_in(root:&Path,token:&str)->Result<PathBuf>{
    let pieces=parts(token)?;
    let mut path=root.to_path_buf();
    for (i,p) in pieces.iter().enumerate(){
        path.push(p);
        let meta=path.symlink_metadata()?;
        let last=i+1==pieces.len();
        ensure!(!meta.file_type().is_symlink()&&if last{meta.is_file()}else{meta.is_dir()},"invalid shared store entry");
        ensure!(path.canonicalize()?==path,"unsafe shared store entry");
    }
    Ok(path)
}
pub(crate) fn resolve(token:&str)->Result<PathBuf>{resolve_in(&root()?,token)}
pub(crate) fn physical_input(path:&Path)->bool{root().is_ok_and(|root|ROOTS.iter().any(|name|path.starts_with(root.join(name))))&&path.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("tif")||v.eq_ignore_ascii_case("tiff"))}
/// Only canonical, authorized physical MBTiles in shared namespaces opt in
/// to uncapped archive length; SQLite's bounded indexed reader owns I/O.
pub fn physical_mbtiles(path:&Path)->bool{root().is_ok_and(|root|ROOTS.iter().any(|name|path.starts_with(root.join(name))))&&path.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("mbtiles"))&&path.canonicalize().is_ok_and(|p|p==path)}


#[derive(Debug,Serialize)]
pub(crate) struct StoreFile{
    pub(crate) id:String,
    pub(crate) name:String,
    pub(crate) path:String,
    pub(crate) kind:&'static str,
    pub(crate) size_bytes:u64,
    pub(crate) ready:bool,
    pub(crate) import_required:bool,
    pub(crate) unsupported_reason:Option<&'static str>,
}
/// Formats admissible directly are exactly the formats consumed by the saved
/// project engine. Readiness is an inexpensive preflight; complete geometry or
/// GDAL decoding remains the runtime validator. Raw OSM cannot be a tile layer.
pub(crate) fn describe(token:&str,file:&Path)->Result<StoreFile>{
    let parts=parts(token)?;
    let name=parts.last().context("missing file name")?.to_string();
    let kind=kind(&name).context("unknown dataset format")?;
    let meta=file.symlink_metadata()?;
    ensure!(meta.is_file()&&!meta.file_type().is_symlink(),"not a regular shared dataset");
    let size=meta.len();
    let reason=if size==0{Some("empty_file")}else{match kind{
        "geojson" if size>GEOJSON_BYTES=>Some("geojson_in_memory_limit"),
        "geojson"=>None,
        "geotiff"=>{
            let mut magic=[0u8;4];
            if File::open(file)?.read_exact(&mut magic).is_err()||![b"II*\0",b"MM\0*",b"II+\0",b"MM\0+"].iter().any(|m|magic==**m){Some("not_a_physical_tiff")}else{None}
        },
        "osm_pbf"=>Some("regional_osmium_import_required"),
        "mbtiles"=>{
            let mut magic=[0u8;16];
            // Header-only readiness; the native SQLite reader validates
            // immutable physical tables, indexes, metadata and raster sample
            // at activation. Never route an untrusted archive through GDAL.
            if size<100||File::open(file)?.read_exact(&mut magic).is_err()||&magic!=b"SQLite format 3\0"{Some("not_a_physical_mbtiles")}else{None}
        },
        "flatgeobuf"=>{let mut magic=[0u8;8];if File::open(file)?.read_exact(&mut magic).is_err()||&magic!=b"fgb\x03fgb\x01"{Some("not_a_physical_fgb")}else{None}},
        "other_vector"=>Some("validated_dataset_import_required"),
        _=>Some("unsupported_format"),
    }};
    Ok(StoreFile{id:token.into(),name,path:token.into(),kind,size_bytes:size,ready:reason.is_none(),import_required:matches!(kind,"osm_pbf"|"other_vector"),unsupported_reason:reason})
}
pub(crate) fn resolve_ready(token:&str)->Result<PathBuf>{
    let p=resolve(token)?;
    ensure!(describe(token,&p)?.ready,"shared dataset is unavailable or needs import");
    Ok(p)
}
// A folder is an identifier within one of the three allowed namespaces,
// never an OS-provided path, and does not have to contain a dataset yet.
fn folder_parts(folder:&str)->Result<Vec<&str>>{
    if folder.is_empty(){return Ok(vec![])}
    ensure!(folder.len()<=1024,"shared folder path too long");
    let pieces:Vec<_>=folder.split('/').collect();
    ensure!(pieces.len()<=16&&ROOTS.contains(&pieces[0])&&pieces[1..].iter().all(|p|component(p)),"invalid shared folder");
    Ok(pieces)
}
fn folder_in(root:&Path,folder:&str)->Result<PathBuf>{
    let mut path=root.to_path_buf();
    for p in folder_parts(folder)?{
        path.push(p);
        let meta=path.symlink_metadata()?;
        ensure!(meta.file_type().is_dir()&&path.canonicalize()?==path,"unsafe shared folder");
    }
    Ok(path)
}
#[derive(Debug,Eq,PartialEq,Ord,PartialOrd)]
struct Candidate{key:String,relative:String,is_dir:bool}
struct Page<'a>{limit:usize,after:Option<&'a str>,total:usize,remaining:usize,heap:BinaryHeap<Candidate>}
impl<'a> Page<'a>{
    fn new(limit:usize,after:Option<&'a str>)->Self{Self{limit,after,total:0,remaining:0,heap:BinaryHeap::new()}}
    fn insert(&mut self,candidate:Candidate){
        self.total+=1;
        if self.after.is_some_and(|s|candidate.key.as_str()<=s){return}
        self.remaining+=1;
        if self.heap.len()<self.limit{self.heap.push(candidate)}
        else if self.heap.peek().is_some_and(|last|last.key>candidate.key){self.heap.pop();self.heap.push(candidate);}
    }
    fn finish(self)->(Vec<Candidate>,usize,Option<String>){
        let more=self.remaining>self.heap.len();let rows=self.heap.into_sorted_vec();
        let next=if more{rows.last().map(|c|c.key.clone())}else{None};
        (rows,self.total,next)
    }
}
struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop{fn drop(&mut self){self.0.store(true,Ordering::Relaxed);}}
fn scan_checkpoint(cancel:&AtomicBool)->Result<()>{ensure!(!cancel.load(Ordering::Relaxed),"shared catalog cancelled");Ok(())}
/// Visit direct children or recurse depth-first. The maximum retained state
/// is one read_dir iterator per path component and a heap of ONE page.
/// No full-tree list, no full TIFF opens, no fixed global entry-count ceiling.
fn scan_folder(root:&Path,folder:&str,recursive:bool,search:&str,legacy:bool,page:&mut Page<'_>,cancel:&AtomicBool)->Result<()>{
    scan_checkpoint(cancel)?;
    if folder.is_empty(){
        for name in ROOTS{
            let path=root.join(name);
            match path.symlink_metadata(){
                Ok(m) if m.file_type().is_dir()&&path.canonicalize()?==path=>{
                    if recursive{scan_folder(root,name,true,search,legacy,page,cancel)?}
                    else{page.insert(Candidate{key:format!("d:{name}"),relative:name.into(),is_dir:true})}
                },
                Ok(_)=>{},Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},Err(e)=>return Err(e.into()),
            }
        }
        return Ok(())
    }
    let depth=folder_parts(folder)?.len();let dir=folder_in(root,folder)?;
    for entry in fs::read_dir(&dir)?{
        scan_checkpoint(cancel)?;
        let e=entry?;let Some(name)=e.file_name().to_str().map(str::to_owned) else{continue};
        if !component(&name){continue}
        let rel=format!("{folder}/{name}");if rel.len()>1024{continue}
        let typ=e.file_type()?;if typ.is_symlink(){continue}
        if typ.is_dir()&&depth<16{
            if recursive{scan_folder(root,&rel,true,search,legacy,page,cancel)?}
            else if folder_in(root,&rel).is_ok(){page.insert(Candidate{key:format!("d:{rel}"),relative:rel,is_dir:true});}
        }else if typ.is_file()&&kind(&name).is_some()&&(search.is_empty()||rel.to_lowercase().contains(search)){
            let token=format!("store:{rel}");
            // File content/metadata preflight belongs to the selected page.
            let key=if legacy{token}else{format!("f:{token}")};
            page.insert(Candidate{key,relative:rel,is_dir:false});
        }
    }
    Ok(())
}
fn page_rows(root:&Path,folder:&str,search:&str,legacy:bool,limit:usize,after:Option<&str>,cancel:&AtomicBool)->Result<(Vec<Value>,usize,Option<String>)>{
    let mut page=Page::new(limit,after);
    scan_folder(root,if legacy||!search.is_empty(){""}else{folder},legacy||!search.is_empty(),search,legacy,&mut page,cancel)?;
    let (candidates,total,next)=page.finish();let mut result=Vec::with_capacity(candidates.len());
    for row in candidates{
        scan_checkpoint(cancel)?;
        if row.is_dir{
            folder_in(root,&row.relative)?;
            result.push(json!({"kind":"folder","name":row.relative.rsplit('/').next().unwrap(),"path":row.relative}));
        }else{
            let token=format!("store:{}",row.relative);let path=resolve_in(root,&token)?;let file=describe(&token,&path)?;
            result.push(if legacy{serde_json::to_value(file)?}else{json!({"kind":"file","file":file})});
        }
    }
    Ok((result,total,next))
}
fn cursor_valid(v:&str,legacy:bool)->bool{
    if legacy{return validate(v).is_ok()}
    if let Some(v)=v.strip_prefix("d:"){return !v.is_empty()&&folder_parts(v).is_ok()}
    v.strip_prefix("f:").is_some_and(|v|validate(v).is_ok())
}
async fn scan_page(folder:String,search:String,legacy:bool,limit:usize,after:Option<String>)->Result<(Vec<Value>,usize,Option<String>),ApiError>{
    if std::env::var("MAP_PUBLIC_VIEWER").as_deref()==Ok("1"){return Err(ApiError(StatusCode::FORBIDDEN,"shared datasets are operator-only"))}
    let permit=SCANS.try_acquire().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"shared store is busy; retry listing"))?;
    let cancel=Arc::new(AtomicBool::new(false));let _guard=CancelOnDrop(cancel.clone());
    // The permit must remain alive in the blocking worker if the client
    // disconnects. Acquire from the static semaphore, not request state.
    tokio::task::spawn_blocking(move||->Result<_>{
        let _permit=permit;
        match root(){Ok(p)=>{if !legacy&&search.is_empty()&&folder_in(&p,&folder).is_err(){anyhow::bail!("shared folder unavailable")}page_rows(&p,&folder,&search,legacy,limit,after.as_deref(),&cancel)},Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e|e.kind()==std::io::ErrorKind::NotFound)=>Ok((vec![],0,None)),Err(e)=>Err(e)}
    }).await.map_err(|e|failed(e.into()))?.map_err(|e|if e.to_string()=="shared folder unavailable"{ApiError(StatusCode::NOT_FOUND,"shared folder unavailable")}else{failed(e)})
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListQuery{limit:Option<usize>,after:Option<String>}
pub(super) async fn list(Query(q):Query<ListQuery>)->Reply<Value>{
    let limit=q.limit.unwrap_or(2048);if !(1..=4096).contains(&limit)||q.after.as_ref().is_some_and(|v|!cursor_valid(v,true)){return Err(invalid())}
    let (files,total,next_cursor)=scan_page(String::new(),String::new(),true,limit,q.after).await?;
    Ok(Json(json!({"files":files,"total":total,"next_cursor":next_cursor})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BrowseQuery{folder:Option<String>,q:Option<String>,limit:Option<usize>,after:Option<String>}
pub(super) async fn browse(Query(q):Query<BrowseQuery>)->Reply<Value>{
    let limit=q.limit.unwrap_or(12);let folder=q.folder.unwrap_or_default();let search=q.q.unwrap_or_default().trim().to_lowercase();
    if !(1..=128).contains(&limit)||folder_parts(&folder).is_err()||search.len()>1024||search.chars().any(|c|c.is_control())||q.after.as_ref().is_some_and(|v|!cursor_valid(v,false)){return Err(invalid())}
    let (entries,total,next_cursor)=scan_page(folder,search,false,limit,q.after).await?;
    Ok(Json(json!({"entries":entries,"total":total,"next_cursor":next_cursor})))
}
/// Fingerprint a resolved file without hashing terabyte inputs on every tile.
/// Store uploads are immutable; external operator-controlled files are fenced
/// on inode, size, mtime and ctime so replacement invalidates project snapshots.
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct SharedFileIdentity{pub token:String,pub fingerprint:String}
impl SharedFileIdentity{
    pub fn from_token(token:&str)->Result<Self>{
        use sha2::{Digest,Sha256};
        let path=resolve_ready(token)?;
        let meta=path.symlink_metadata()?;
        let mut h=Sha256::new();
        h.update(token.as_bytes());h.update(meta.len().to_le_bytes());
        h.update(format!("{:?}",meta.modified()?).as_bytes());
        #[cfg(unix)] {use std::os::unix::fs::MetadataExt;for value in [meta.dev(),meta.ino(),meta.ctime() as u64,meta.ctime_nsec() as u64]{h.update(value.to_le_bytes());}}
        Ok(Self{token:token.to_owned(),fingerprint:h.finalize().iter().map(|b|format!("{b:02x}")).collect::<String>()})
    }
    pub fn unchanged(&self)->bool{Self::from_token(&self.token).is_ok_and(|value|value==*self)}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn page_bounds_heap_and_counts_every_candidate(){
        let mut page=Page::new(12,Some("store:vector/050000.geojson"));
        for n in (0..100_005).rev(){let token=format!("store:vector/{n:06}.geojson");page.insert(Candidate{key:token,relative:format!("vector/{n:06}.geojson"),is_dir:false});assert!(page.heap.len()<=12);}
        let (rows,total,next)=page.finish();assert_eq!(total,100_005);assert_eq!(rows.len(),12);assert_eq!(rows[0].key,"store:vector/050001.geojson");assert_eq!(next.as_deref(),Some("store:vector/050012.geojson"));
        let flag=AtomicBool::new(true);assert!(scan_checkpoint(&flag).is_err());
    }
    #[test]
    fn directory_pages_and_global_unicode_search(){
        let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
        for dir in ["vector","raster","data","projects","vector/empty","vector/big"]{fs::create_dir(root.join(dir)).unwrap();}
        for n in 0..31{fs::write(root.join(format!("vector/big/{n:02}.geojson")),b"{}").unwrap();}
        fs::write(root.join("raster/КАВКАЗ.tif"),b"II*\0x").unwrap();fs::write(root.join("projects/КАВКАЗ.tif"),b"II*\0secret").unwrap();
        let flag=AtomicBool::new(false);
        let (rows,total,next)=page_rows(&root,"","",false,12,None,&flag).unwrap();assert_eq!(total,3);assert_eq!(rows.len(),3);assert!(next.is_none());
        let (rows,total,_)=page_rows(&root,"vector","",false,12,None,&flag).unwrap();assert_eq!(total,2);assert_eq!(rows[1]["name"],"empty");
        let (a,total,next)=page_rows(&root,"vector/big","",false,12,None,&flag).unwrap();assert_eq!(total,31);assert_eq!(a[0]["file"]["name"],"00.geojson");
        let (b,_,next)=page_rows(&root,"vector/big","",false,12,next.as_deref(),&flag).unwrap();assert_eq!(b[0]["file"]["name"],"12.geojson");
        let (c,_,next)=page_rows(&root,"vector/big","",false,12,next.as_deref(),&flag).unwrap();assert_eq!(c.len(),7);assert!(next.is_none());
        let (search,total,_)=page_rows(&root,"vector","кавказ",false,12,None,&flag).unwrap();assert_eq!(total,1);assert_eq!(search[0]["file"]["name"],"КАВКАЗ.tif");
    }
    #[test]
    fn catalog_never_crosses_namespaces_or_links(){
        let dir=tempfile::tempdir().unwrap();let root=dir.path().canonicalize().unwrap();
        for name in ["vector","raster","data","projects","cache","generations"]{fs::create_dir(root.join(name)).unwrap();}
        fs::create_dir(root.join("vector/sub")).unwrap();
        fs::write(root.join("vector/sub/Карта test.geojson"),b"{}").unwrap();
        fs::write(root.join("vector/world.osm.pbf"),b"pbf").unwrap();
        fs::write(root.join("raster/image.tif"),b"II*\0payload").unwrap();
        fs::write(root.join("raster/disguised.tif"),b"<VRTDataset>").unwrap();
        fs::write(root.join("projects/private.geojson"),b"private").unwrap();
        fs::write(root.join("cache/tile.geojson"),b"cache").unwrap();
        fs::write(root.join("generations/data.geojson"),b"generation").unwrap();
        fs::write(root.join("data/.upload-foo.geojson"),b"unfinished").unwrap();
        fs::write(root.join("data/.env"),b"secret").unwrap();
        #[cfg(unix)]{
            std::os::unix::fs::symlink(root.join("projects"),root.join("vector/leak")).unwrap();
            std::os::unix::fs::symlink(root.join("projects/private.geojson"),root.join("data/alias.geojson")).unwrap();
        }
        let (files,total,next)=page_rows(&root,"","",true,4096,None,&AtomicBool::new(false)).unwrap();assert_eq!(total,4);assert_eq!(files.len(),4);assert!(next.is_none());
        assert_eq!(files.iter().filter(|f|f["ready"]==true).count(),2);
        assert!(files.iter().any(|f|f["kind"]=="osm_pbf"&&f["import_required"]==true&&f["ready"]==false));
        assert!(!files.iter().any(|f|["private","leak","alias"].iter().any(|term|f["path"].as_str().unwrap().contains(term))));
        for token in ["store:projects/private.geojson","store:vector/../projects/private.geojson","store:vector//x.geojson","store:vector/.hidden.geojson","store:vector/leak/private.geojson","store:data/alias.geojson","store:/etc/passwd","store:vector/%2e%2e/x.geojson"]{assert!(resolve_in(&root,token).is_err(),"{token}");}
    }
}
