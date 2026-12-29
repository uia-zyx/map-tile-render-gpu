//! Native configured raster MBTiles response. Local indexed archives only.
//! Direct endpoint preserves native 256/512 tile resolution and distinguishes
//! stored transparent images from missing and declared uncovered tiles.
use super::*;
pub(super) fn revision(l:&Layer)->anyhow::Result<()>{
 if let Some(meta)=&l.cfg.raster_mbtiles{
  vector_mbtiles::verify_raster_revision(l.cfg.path.as_ref().context("missing raster MBTiles path")?,meta)?;
 }
 Ok(())
}
pub(super) async fn render(l:&Layer,tile:Tile,native_size:bool)->anyhow::Result<(Vec<u8>,[u16;4])>{
 let meta=l.cfg.raster_mbtiles.as_ref().context("missing mounted raster MBTiles metadata")?;
 let path=l.cfg.path.as_ref().context("missing mounted raster MBTiles path")?;
 let (data,counts)=vector_mbtiles::raster_tiles(path,meta,tile,native_size,l.cfg.raster_display.as_ref()).await?;
 revision(l)?;
 tracing::debug!(target:observability::TARGET,request_id=observability::request_id(),tile_z=tile.z,tile_x=tile.x,tile_y=tile.y,stored=counts[0],stored_transparent=counts[1],missing=counts[2],uncovered=counts[3],"mounted_raster_mbtiles");
 Ok((data,counts))
}
fn selected<'a>(s:&'a Shared,id:&str)->ApiResult<&'a Layer>{
 let idx=*s.ids.get(id).ok_or_else(||ApiError(StatusCode::NOT_FOUND,"unknown layer".into()))?;
 let l=&s.layers[idx];if l.cfg.raster_mbtiles.is_none()||!l.cfg.visible||l.cfg.opacity<=0.{return Err(bad("mounted raster MBTiles layer unavailable"));}
 Ok(l)
}
pub(super) fn metadata(s:&Shared,id:&str,prefix:&str,headers:&axum::http::HeaderMap)->ApiResult<Response>{
 let l=selected(s,id)?;revision(l).map_err(fail)?;let m=l.cfg.raster_mbtiles.as_ref().expect("checked raster archive");
 let origin=discovery::origin(headers)?;
 let mut doc=serde_json::json!({"tilejson":"3.0.0","scheme":"xyz","format":"png","name":l.cfg.title,"tiles":[format!("{origin}{prefix}/raster-mbtiles/{id}/{{z}}/{{x}}/{{y}}.png")],"tileSize":m.tile_size,"minzoom":l.cfg.min_zoom,"maxzoom":l.cfg.max_zoom,"attribution":s.attribution.as_deref().unwrap_or("")});
 if let Some(b)=m.bounds{doc["bounds"]=serde_json::json!(b);}
 Ok(([(header::CACHE_CONTROL,"no-store")],Json(doc)).into_response())
}
pub(super) async fn tilejson(State(s):State<Shared>,AxPath(id):AxPath<String>,headers:axum::http::HeaderMap)->ApiResult<Response>{metadata(&s,&id,"",&headers)}
fn uncovered()->Response{(StatusCode::NOT_FOUND,[(header::CACHE_CONTROL,"no-store"),(header::HeaderName::from_static("x-map-source-coverage"),"uncovered")],"").into_response()}
pub(super) async fn tile(State(s):State<Shared>,AxPath((id,z,x,y)):AxPath<(String,u8,u32,String)>)->ApiResult<Response>{
 let y=y.strip_suffix(".png").ok_or_else(||bad("raster MBTiles tile must end with .png"))?.parse::<u32>().map_err(bad)?;
 let t=Tile::new(z,x,y).map_err(bad)?;let l=selected(&s,&id)?;
 if !(l.cfg.min_zoom..=l.cfg.max_zoom).contains(&z)||!l.cfg.scale_range().includes(super::scale_visibility::xyz(z)){return Ok(uncovered());}
 let _permit=s.permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"renderer busy; retry".into()))?;
 let (bytes,counts)=render(l,t,true).await.map_err(fail)?;revision(l).map_err(fail)?;
 if counts[3]>0{return Ok(uncovered());}
 if counts[2]>0{return Ok((StatusCode::NOT_FOUND,[(header::CACHE_CONTROL,"no-store"),(header::HeaderName::from_static("x-map-source-coverage"),"missing")],"").into_response());}
 let coverage=if counts[1]>0{"stored-transparent"}else{"stored"};
 Ok(([(header::CACHE_CONTROL,"no-store"),(header::CONTENT_TYPE,"image/png"),(header::HeaderName::from_static("x-map-source-coverage"),coverage)],bytes).into_response())
}
