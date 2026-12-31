//! Saved raster source selection and revision-bound warp for 3D terrain.
//! Only known local project raster IDs are accepted; no HTTP-supplied paths.
use super::*;
use map_tile_render_gpu::engine::oblique_imagery::{ImageryBlend,ImageryGrid,ImageryWindow};
use sha2::{Digest,Sha256};
use std::io::Read;

struct ImageSource{idx:usize,path:PathBuf,revision:Option<String>}
pub(super) struct Selection{sources:Vec<ImageSource>,opacity:u8,blend:ImageryBlend}
impl Selection {
 pub fn empty(&self)->bool{self.sources.is_empty()}
 pub fn versioned(&self)->bool{self.sources.iter().all(|s|s.revision.is_some())}
 pub fn current(&self)->bool{self.sources.iter().all(|s|s.revision.is_some()&&map_tile_render_gpu::raster_cache::revision(&s.path)==s.revision)}
 pub fn stamp(&self,app:&App)->anyhow::Result<[u8;32]>{
  let mut h=Sha256::new();h.update(b"terrain-imagery-v1");h.update([self.opacity,match self.blend{ImageryBlend::Normal=>0,ImageryBlend::Multiply=>1}]);
  for s in &self.sources{let c=&app.layers[s.idx].cfg;h.update((s.idx as u64).to_le_bytes());h.update(c.id.as_bytes());
   h.update(s.revision.as_deref().unwrap_or("unversioned").as_bytes());h.update(c.opacity.to_bits().to_le_bytes());
   h.update(serde_json::to_vec(&c.blend_mode)?);h.update(serde_json::to_vec(&c.raster_display)?);
  }Ok(h.finalize().into())
 }
 pub async fn warp(&self,app:&App,bounds:[f64;4],z:u8)->ApiResult<Option<ImageryGrid>>{
  if self.empty(){return Ok(None)}
  let window=ImageryWindow::new(bounds,z).map_err(bad)?;
  let mut rgba=vec![0;window.size as usize*window.size as usize*4];
  for s in &self.sources{
   let c=&app.layers[s.idx].cfg;
   let before=map_tile_render_gpu::raster_cache::revision(&s.path);
   if s.revision.is_some()&&before!=s.revision{return Err(ApiError(StatusCode::CONFLICT,"3D imagery source changed before sampling".into()))}
   // Reuse ordinary renderer's bounded physical GDAL warp, alpha and saved
   // band display range. Never ask GDAL to resolve arbitrary client URLs.
   let png=sources::raster_tile_uncached(&s.path,window.bounds,window.size,c.raster_display.as_ref()).await.map_err(|_|ApiError(StatusCode::UNPROCESSABLE_ENTITY,format!("3D imagery raster unavailable: {}",c.id)))?;
   let data=image::load_from_memory_with_format(&png,image::ImageFormat::Png).map_err(|_|bad("invalid 3D raster image"))?.into_rgba8();
   if data.dimensions()!=(window.size,window.size){return Err(bad("3D raster dimension mismatch"))}
   if s.revision.is_some()&&map_tile_render_gpu::raster_cache::revision(&s.path)!=s.revision{return Err(ApiError(StatusCode::CONFLICT,"3D imagery source revised during sampling".into()))}
   c.blend_mode.rgba(&mut rgba,data.as_raw(),c.opacity);
  }
  ImageryGrid::new(window,rgba,self.opacity,self.blend).map(Some).map_err(bad)
 }
}
pub(super) fn select(app:&App,raw:Option<&str>,opacity:u8,blend:&str,z:u8)->ApiResult<Selection>{
 let blend=match blend{"normal"=>ImageryBlend::Normal,"multiply"=>ImageryBlend::Multiply,_=>return Err(bad("invalid imagery blend"))};
 if opacity>100{return Err(bad("imagery opacity must be 0..100"))}
 let input=raw.unwrap_or("none");if input.len()>8192{return Err(bad("3D imagery selection too long"))}
 let mut selected=Vec::new();
 if opacity==0||input=="none"{return Ok(Selection{sources:selected,opacity,blend})}
 let ids=if input=="auto"{app.layers.iter().enumerate().filter(|(_,l)|l.cfg.visible&&matches!(l.cfg.kind,Kind::Raster)&&l.cfg.raster_mbtiles.is_none()&&l.cfg.path.as_ref().and_then(|p|p.extension()).and_then(|v|v.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("tif")||s.eq_ignore_ascii_case("tiff"))&&l.cfg.opacity>0.&&(l.cfg.min_zoom..=l.cfg.max_zoom).contains(&z)&&l.cfg.scale_range().includes(super::scale_visibility::xyz(z))).map(|(i,_)|i).collect::<Vec<_>>()}
 else{let mut result=Vec::new();for id in input.split(','){let idx=*app.ids.get(id).ok_or_else(||bad("unknown 3D imagery raster layer"))?;if result.contains(&idx){return Err(bad("duplicate 3D imagery raster layer"))}result.push(idx)}result};
 if ids.len()>4{return Err(bad("3D imagery supports at most four raster layers"))}
 for idx in ids{
  let c=&app.layers[idx].cfg;if !matches!(c.kind,Kind::Raster)||c.raster_mbtiles.is_some(){return Err(bad("3D imagery requires a saved local GeoTIFF/COG raster layer"))}
  let path=c.path.as_ref().ok_or_else(||bad("3D imagery raster path missing"))?.canonicalize().map_err(|_|bad("3D imagery raster not available"))?;
  // GeoTIFF/COG only: physical TIFF magic excludes arbitrary VRT/XML, online
  // connections and provider side effects even with a misleading extension.
  if !path.extension().and_then(|v|v.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("tif")||s.eq_ignore_ascii_case("tiff")){return Err(bad("3D imagery supports physical GeoTIFF/COG"))}
  let mut magic=[0u8;4];let mut f=std::fs::File::open(&path).map_err(|_|bad("3D imagery raster unavailable"))?;
  f.read_exact(&mut magic).map_err(|_|bad("3D imagery raster unavailable"))?;
  if ![b"II*\0",b"MM\0*",b"II+\0",b"MM\0+"].iter().any(|m|magic==**m)||!f.metadata().map_err(|_|bad("3D imagery raster unavailable"))?.is_file(){return Err(bad("3D imagery requires a physical GeoTIFF"))}
  let revision=map_tile_render_gpu::raster_cache::revision(&path);
  selected.push(ImageSource{idx,path,revision});
 }
 Ok(Selection{sources:selected,opacity,blend})
}
