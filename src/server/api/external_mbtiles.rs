//! Operator-mounted read-only MBTiles discovery, never accepts HTTP paths.
use super::*;
use sha2::{Digest,Sha256};
const MAX_FILES:usize=64;
const MAX_ENTRIES:usize=1024;
const PREFIX:&str="external-mbtiles-";
pub(super) fn registered(id:&str)->bool{id.starts_with(PREFIX)&&id.len()==PREFIX.len()+48&&id[PREFIX.len()..].bytes().all(|b|b.is_ascii_hexdigit())}

fn stable_id(name:&str,layer:&str)->String{
 let mut h=Sha256::new();h.update(b"external-mbtiles-alias-v1");h.update((name.len() as u64).to_le_bytes());h.update(name.as_bytes());h.update(layer.as_bytes());
 let digest=h.finalize().iter().map(|b|format!("{b:02x}")).collect::<String>();format!("{PREFIX}{}",&digest[..48])
}
pub(super) async fn discover(existing:usize)->Result<Vec<LayerConfig>>{
 let Some(root)=std::env::var_os("MAP_EXTERNAL_MBTILES_DIR").filter(|v|!v.is_empty()) else{return Ok(vec![]);};
 anyhow::ensure!(!request_guard::public_viewer_enabled(),"external MBTiles directory disabled in public viewer");
 let root=PathBuf::from(root);anyhow::ensure!(root.is_absolute(),"external MBTiles directory must be absolute");
 let m=std::fs::symlink_metadata(&root)?;anyhow::ensure!(m.is_dir()&&!m.file_type().is_symlink(),"external MBTiles directory must be a physical directory");
 let root=root.canonicalize()?;
 let mut files=Vec::new();
 for (i,item) in std::fs::read_dir(&root)?.enumerate(){
  anyhow::ensure!(i<MAX_ENTRIES,"external MBTiles directory entry limit");let item=item?;
  if !item.file_type()?.is_file()||!item.path().extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("mbtiles")){continue;}
  anyhow::ensure!(files.len()<MAX_FILES,"external MBTiles file limit");
  let name=item.file_name().into_string().map_err(|_|anyhow::anyhow!("external MBTiles filename must be UTF-8"))?;
  anyhow::ensure!(name.len()<=256&&!name.chars().any(char::is_control),"invalid external MBTiles name");
  let path=item.path().canonicalize()?;anyhow::ensure!(path.parent()==Some(root.as_path()),"external MBTiles path outside root");files.push((name,path));
 }
 files.sort_by(|a,b|a.0.cmp(&b.0));
 let mut out=Vec::new();
 for (name,path) in files{
  match vector_mbtiles::discover(&path).await{
   Ok(vector_mbtiles::ArchiveDiscovery::Vector{title,layers})=>{
    for settings in layers{
     let meta=settings.metadata.as_ref().context("missing external MBTiles metadata")?;
     let lo=meta.min_zoom;let hi=meta.max_zoom;let id=stable_id(&name,&settings.layer);
     let mut title:String=format!("{} · {}",title.as_deref().unwrap_or(&name),settings.layer).chars().take(100).collect();while title.len()>256{title.pop();}
     let mut entry:LayerConfig=serde_json::from_value(serde_json::json!({"id":id,"title":title,"kind":"vector","path":path,"visible":false,"min_zoom":lo,"max_zoom":hi,"style":{"generalize":false}}))?;
     entry.vector_mbtiles=Some(settings);out.push(entry);
    }
   },
   Ok(vector_mbtiles::ArchiveDiscovery::Raster{title,metadata})=>{
    let id=stable_id(&name,"\0raster");
    let mut title:String=title.as_deref().unwrap_or(&name).chars().take(100).collect();while title.len()>256{title.pop();}
    let mut entry:LayerConfig=serde_json::from_value(serde_json::json!({"id":id,"title":title,"kind":"raster","path":path,"visible":false,"min_zoom":metadata.min_zoom,"max_zoom":metadata.max_zoom}))?;
    entry.raster_mbtiles=Some(metadata);out.push(entry);
   },
   Err(_)=>tracing::warn!("external MBTiles archive rejected: unsupported or invalid archive"),
  }
  anyhow::ensure!(existing+out.len()<=128,"external MBTiles catalog layer limit");
 }
 Ok(out)
}
