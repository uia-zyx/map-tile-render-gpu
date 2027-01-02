//! Operator-configured, read-only demonstration gallery. Never a general local file server.
use super::*;
use std::path::{Path,PathBuf};
use sha2::{Digest,Sha256};
const MAX_CATALOG:u64=512*1024;
const MAX_PRESETS:u64=128*1024;
const MAX_PNG:u64=24*1024*1024;
fn missing()->ApiError{ApiError(StatusCode::NOT_FOUND,"3D example gallery unavailable".into())}
fn file_name(name:&str)->bool{
 !name.starts_with('.')&&!name.contains("..")&&name.len()<=128&&name.ends_with(".png")&&name.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'.'|b'-'|b'_'))
}
async fn bounded(root:&Path,name:&str,limit:u64)->ApiResult<Vec<u8>>{
 use tokio::io::AsyncReadExt;
 let p=tokio::fs::canonicalize(root.join(name)).await.map_err(|_|missing())?;
 if p.parent()!=Some(root){return Err(missing())}
 let meta=tokio::fs::metadata(&p).await.map_err(|_|missing())?;
 if !meta.is_file()||meta.len()>limit{return Err(missing())}
 let mut file=tokio::fs::File::open(p).await.map_err(|_|missing())?.take(limit+1);let mut bytes=Vec::new();
 file.read_to_end(&mut bytes).await.map_err(|_|missing())?;
 if bytes.len() as u64>limit{return Err(missing())}Ok(bytes)
}
fn catalog_valid(data:&serde_json::Value)->bool{
 if data["version"].as_u64()!=Some(1)||data["synthetic"].as_bool()!=Some(true){return false}
 let Some(items)=data["items"].as_array() else{return false};
 if items.len()>256{return false}
 let mut names=std::collections::HashSet::new();
 items.iter().all(|v|{
  let Some(name)=v["file"].as_str() else{return false};
  let Some(sha)=v["sha256"].as_str() else{return false};
  file_name(name)&&names.insert(name)&&sha.len()==64&&sha.bytes().all(|c|c.is_ascii_hexdigit())&&
   v["title"].as_str().is_some_and(|s|!s.is_empty()&&s.len()<512)&&
   [ "width", "height" ].iter().all(|k|v[*k].as_u64().is_some_and(|n|(1..=4096).contains(&n)))
 })
}
fn presets_valid(data:&serde_json::Value)->bool{
 if data["version"].as_u64()!=Some(1){return false}
 let Some(items)=data["items"].as_array() else{return false};
 if items.len()>96{return false}
 let mut ids=std::collections::HashSet::new();
 items.iter().all(|v|{
  let Some(id)=v["id"].as_str() else{return false};
  let Some(params)=v["params"].as_object() else{return false};
  !id.is_empty()&&id.len()<=100&&id.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'))&&ids.insert(id)&&
  ["title","title_ru","description","description_ru","project_style"].iter().all(|k|v[*k].as_str().is_some_and(|s|!s.is_empty()&&s.len()<=1024))&&
  matches!(v["mode"].as_str(),Some("png"|"live"|"both"))&&
  ["requires_imagery","experimental","available"].iter().all(|k|v[*k].is_boolean())&&
  (v.get("primary_photo").is_none()||v["primary_photo"].is_boolean())&&
  params.len()<=40&&params.values().all(|p|p.is_boolean()||p.is_number()||p.as_str().is_some_and(|s|s.len()<=128))
 })
}
// The camera recipes are source-independent and packaged from the existing
// canonical example. Only a genuinely configured gallery may advertise a
// real imagery binding; bundled recipes never claim a raster is imagery.
fn bundled_presets()->ApiResult<serde_json::Value>{
 let mut data:serde_json::Value=serde_json::from_str(include_str!("../../../examples/scene3d/scene_presets.json")).map_err(|_|missing())?;
 let items=data["items"].as_array_mut().ok_or_else(missing)?;
 for item in items{
  let needs=item["requires_imagery"].as_bool().ok_or_else(missing)?;
  item["available"]=(!needs).into();
  if needs{item["params"]["imagery"]="none".into();}
 }
 if !presets_valid(&data){return Err(missing())}
 let primary=data["items"].as_array().ok_or_else(missing)?.iter().filter(|v|v["primary_photo"]==true).cloned().collect::<Vec<_>>();
 if primary.len()!=6{return Err(missing())}
 data["primary_items"]=serde_json::Value::Array(primary);
 data["synthetic"]=true.into();
 Ok(data)
}
async fn gallery_root()->ApiResult<PathBuf>{
 if request_guard::public_viewer_enabled(){return Err(missing())}
 let root=std::env::var_os("MAP_SCENE_GALLERY_DIR").ok_or_else(missing)?;
 tokio::fs::canonicalize(root).await.map_err(|_|missing())
}
async fn root_and_catalog()->ApiResult<(PathBuf,serde_json::Value)>{
 let root=gallery_root().await?;
 let bytes=bounded(&root,"catalog.json",MAX_CATALOG).await?;
 let data:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_|missing())?;
 if !catalog_valid(&data){return Err(missing())}Ok((root,data))
}
pub(super) async fn serve(AxPath(name):AxPath<String>)->ApiResult<Response>{
 if name=="presets.json"{
  if request_guard::public_viewer_enabled(){return Err(missing())}
  let local=async{
   let root=gallery_root().await?;
   let bytes=bounded(&root,"presets.json",MAX_PRESETS).await?;
   let data:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_|missing())?;
   if !presets_valid(&data){return Err(missing())}
   Ok::<_,ApiError>(data)
  }.await;
  // Keep a configured/legacy gallery catalog intact, while the six current
  // primary controls are always supplied by this binary. Old archived PNGs
  // and explicit variant IDs remain available instead of being deleted.
  let bundled=bundled_presets()?;
  let data=match local{Ok(mut data)=>{data["primary_items"]=bundled["primary_items"].clone();data},Err(_)=>bundled};
  return Ok(([(header::CACHE_CONTROL,"no-store")],Json(data)).into_response())
 }
 let (root,data)=root_and_catalog().await?;
 if name=="catalog.json"{return Ok(([(header::CACHE_CONTROL,"no-store")],Json(data)).into_response())}
 if !file_name(&name){return Err(missing())}
 let item=data["items"].as_array().and_then(|v|v.iter().find(|i|i["file"].as_str()==Some(name.as_str()))).ok_or_else(missing)?;
 if item["available"].as_bool()==Some(false){return Err(missing())}
 let bytes=bounded(&root,&name,MAX_PNG).await?;
 if !bytes.starts_with(b"\x89PNG\r\n\x1a\n")||Sha256::digest(&bytes).iter().map(|b|format!("{b:02x}")).collect::<String>()!=item["sha256"].as_str().unwrap_or("").to_ascii_lowercase(){return Err(missing())}
 Ok(([(header::CONTENT_TYPE,"image/png"),(header::CACHE_CONTROL,"no-store")],bytes).into_response())
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn only_manifest_pngs(){
  assert!(file_name("01-clean.png"));for s in ["../secret.png","a/b.png",".hidden.png","x..png","x.svg","secret.txt"]{assert!(!file_name(s))}
  let mut v=serde_json::json!({"version":1,"synthetic":true,"items":[{"id":"one","file":"one.png","sha256":"a".repeat(64),"width":512,"height":512,"title":"Render"}]});
  assert!(catalog_valid(&v));v["items"][0]["file"]="../secret.png".into();assert!(!catalog_valid(&v));
 }
 #[test]fn presets_only_allow_bounded_typed_manifest(){
  let mut v=serde_json::json!({"version":1,"items":[{"id":"dawn","title":"Dawn","title_ru":"Рассвет","description":"Example","description_ru":"Пример","project_style":"example-natural","mode":"both","requires_imagery":false,"experimental":false,"available":true,"params":{"lighting":"dawn","tilt":45}}]});
  assert!(presets_valid(&v));v["items"][0]["params"]["lighting"]=serde_json::json!({"nested":true});assert!(!presets_valid(&v));v["items"][0]["params"]["lighting"]="dawn".into();v["items"][0]["id"]="../secret".into();assert!(!presets_valid(&v));
 }
 #[test]fn ordinary_server_has_camera_recipes_but_not_fake_imagery(){
  let data=bundled_presets().unwrap_or_else(|_|panic!("bundled camera presets must be valid"));assert!(presets_valid(&data));
  let rows=data["items"].as_array().unwrap();assert_eq!(rows.len(),87);
  let primary=data["primary_items"].as_array().unwrap();assert_eq!(primary.len(),6);
  assert!(primary.iter().all(|v|v["project_style"]=="scene-aerial"&&v["available"]==true&&v["params"]["tilt"]==0));
  assert_eq!(primary.last().unwrap()["params"]["lighting"],"night");
  assert!(rows.iter().any(|r|r["params"]["gsd_cm"]==10&&r["available"]==true));
  assert!(rows.iter().any(|r|r["params"]["gsd_cm"]==1000&&r["available"]==true));
  assert!(rows.iter().all(|r|r["requires_imagery"]!=true||r["available"]==false&&r["params"]["imagery"]=="none"));
 }
 #[tokio::test]async fn bounded_refuses_symlink_escape(){
  let dir=tempfile::tempdir().unwrap();let outside=tempfile::NamedTempFile::new().unwrap();
  #[cfg(unix)]{std::os::unix::fs::symlink(outside.path(),dir.path().join("escape.png")).unwrap();assert!(bounded(dir.path(),"escape.png",64).await.is_err());}
  tokio::fs::write(dir.path().join("large.png"),[0;65]).await.unwrap();assert!(bounded(dir.path(),"large.png",64).await.is_err());
 }
}
