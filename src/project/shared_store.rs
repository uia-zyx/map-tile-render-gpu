//! Operator-managed common datasets. References are identifiers, never client
//! filesystem paths. Project-owned assets/cache/generations are out of scope.
use super::*;

const ROOTS: [&str;3] = ["vector","raster","data"];
pub(super) const GEOJSON_BYTES:u64=8*1024*1024;
const MAX_ENTRIES:usize=100_000;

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
        "gpkg"|"fgb"|"shp"|"kml"|"kmz"|"zip"|"gml"|"osm"=>Some("other_vector"),_=>None,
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
        "mbtiles"|"other_vector"=>Some("validated_dataset_import_required"),
        _=>Some("unsupported_format"),
    }};
    Ok(StoreFile{id:token.into(),name,path:token.into(),kind,size_bytes:size,ready:reason.is_none(),import_required:matches!(kind,"osm_pbf"|"mbtiles"|"other_vector"),unsupported_reason:reason})
}
pub(crate) fn resolve_ready(token:&str)->Result<PathBuf>{
    let p=resolve(token)?;
    ensure!(describe(token,&p)?.ready,"shared dataset is unavailable or needs import");
    Ok(p)
}
fn catalog(root:&Path)->Result<Vec<StoreFile>>{
    let mut todo=Vec::new();
    for name in ROOTS{
        let path=root.join(name);
        match path.symlink_metadata(){
            Ok(m) if m.is_dir()&&!m.file_type().is_symlink()&&path.canonicalize()?==path=>todo.push((path,name.to_owned(),1usize)),
            Ok(_)=>{},Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},Err(e)=>return Err(e.into()),
        }
    }
    let mut result=Vec::new();let mut scanned=0usize;
    while let Some((dir,relative,depth))=todo.pop(){
        for entry in fs::read_dir(&dir)?{
            let e=entry?;scanned+=1;
            ensure!(scanned<=MAX_ENTRIES,"shared catalog exceeds listing safety limit");
            let Some(name)=e.file_name().to_str().map(str::to_owned) else{continue};
            if !component(&name){continue}
            let rel=format!("{relative}/{name}");
            if rel.len()>1024{continue}
            let typ=e.file_type()?;
            if typ.is_symlink(){continue}
            if typ.is_dir()&&depth<16{todo.push((e.path(),rel,depth+1));continue}
            if !typ.is_file()||kind(&name).is_none(){continue}
            let token=format!("store:{rel}");
            // Revalidate all ancestors, including a directory replaced while
            // scanning. Never list or resolve an escaped pathname.
            if let Ok(path)=resolve_in(root,&token){
                if let Ok(file)=describe(&token,&path){result.push(file)}
            }
        }
    }
    result.sort_unstable_by(|a,b|a.path.cmp(&b.path));
    Ok(result)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListQuery{limit:Option<usize>,after:Option<String>}
pub(super) async fn list(Query(q):Query<ListQuery>)->Reply<Value>{
    if std::env::var("MAP_PUBLIC_VIEWER").as_deref()==Ok("1"){return Err(ApiError(StatusCode::FORBIDDEN,"shared datasets are operator-only"))}
    let limit=q.limit.unwrap_or(2048);if !(1..=4096).contains(&limit)||q.after.as_ref().is_some_and(|v|validate(v).is_err()){return Err(invalid())}
    let files=tokio::task::spawn_blocking(||->Result<Vec<StoreFile>>{
        match root(){Ok(p)=>catalog(&p),Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e|e.kind()==std::io::ErrorKind::NotFound)=>Ok(vec![]),Err(e)=>Err(e)}
    }).await.map_err(|e|failed(e.into()))?.map_err(|e|if e.to_string()=="shared catalog exceeds listing safety limit"{ApiError(StatusCode::UNPROCESSABLE_ENTITY,"shared catalog exceeds listing safety limit; organize datasets in separate stores")}else{failed(e)})?;
    let total=files.len();
    let start=q.after.as_ref().map_or(0,|after|files.partition_point(|f|f.path.as_str()<=after.as_str()));
    let end=start.saturating_add(limit).min(total);
    let next_cursor=(end<total).then(||files[end-1].path.clone());
    Ok(Json(json!({"files":&files[start..end],"total":total,"next_cursor":next_cursor})))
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
        let files=catalog(&root).unwrap();assert_eq!(files.len(),4);
        assert_eq!(files.iter().filter(|f|f.ready).count(),2);
        assert!(files.iter().any(|f|f.kind=="osm_pbf"&&f.import_required&&!f.ready));
        assert!(!files.iter().any(|f|f.path.contains("private")||f.path.contains("leak")||f.path.contains("alias")));
        for token in ["store:projects/private.geojson","store:vector/../projects/private.geojson","store:vector//x.geojson","store:vector/.hidden.geojson","store:vector/leak/private.geojson","store:data/alias.geojson","store:/etc/passwd","store:vector/%2e%2e/x.geojson"]{assert!(resolve_in(&root,token).is_err(),"{token}");}
    }
}
