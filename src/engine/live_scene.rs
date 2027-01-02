//! Bounded XYZ mesh export as glTF 2.0 and an OGC 3D Tiles 1.1 leaf. Geometry
//! is clipped in Web Mercator before conversion to WGS84 ECEF/ENU metres.
//! Elevation is the scene's existing relative height; orthometric DEM heights
//! are not independently corrected to ellipsoid heights by this exporter.
use super::oblique_raster::{Mesh,Point3};
use serde_json::{json,Value};
use anyhow::{bail,Result};
use std::collections::BTreeMap;
const R:f64=6_378_137.;
const E2:f64=0.0066943799901413165;
const MAX_VERTICES:usize=900_000;

fn to_lonlat(x:f64,y:f64)->(f64,f64){(x/R,(y/R).sinh().atan())}
fn ecef(lon:f64,lat:f64,h:f64)->Point3{
 let (s,c)=lat.sin_cos(); let (sl,cl)=lon.sin_cos();let n=R/(1.-E2*s*s).sqrt();
 [(n+h)*c*cl,(n+h)*c*sl,(n*(1.-E2)+h)*s]
}
fn dot(a:Point3,b:Point3)->f64{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
fn minus(a:Point3,b:Point3)->Point3{[a[0]-b[0],a[1]-b[1],a[2]-b[2]]}
struct Frame {origin:Point3,e:Point3,n:Point3,u:Point3}
impl Frame{
 fn new(b:[f64;4])->Self{
  let (lon,lat)=to_lonlat((b[0]+b[2])*0.5,(b[1]+b[3])*0.5); let (sl,cl)=lon.sin_cos();let(s,c)=lat.sin_cos();
  Self{origin:ecef(lon,lat,0.),e:[-sl,cl,0.],n:[-s*cl,-s*sl,c],u:[c*cl,c*sl,s]}
 }
 fn point(&self,p:Point3)->Point3{let(lon,lat)=to_lonlat(p[0],p[1]);let v=minus(ecef(lon,lat,p[2]*lat.cos()),self.origin);[dot(v,self.e),dot(v,self.u),-dot(v,self.n)]}
 fn transform(&self)->[f64;16]{let [a,b,c]=self.e;let [d,e,f]=self.n;let [g,h,i]=self.u;let[x,y,z]=self.origin;[a,b,c,0.,d,e,f,0.,g,h,i,0.,x,y,z,1.]}
}
fn clip(v:[Point3;3],b:[f64;4])->Vec<Point3>{
 let mut poly=v.to_vec();for(axis,edge,sign)in [(0,b[0],1.),(0,b[2],-1.),(1,b[1],1.),(1,b[3],-1.)]{
  let mut out=Vec::new();if poly.is_empty(){break}let mut a=*poly.last().unwrap();let mut ai=(a[axis]-edge)*sign>=0.;
  for p in poly{let pi=(p[axis]-edge)*sign>=0.;if ai!=pi{let f=(edge-a[axis])/(p[axis]-a[axis]);let mut q=[0.;3];for j in 0..3{q[j]=a[j]+(p[j]-a[j])*f}q[axis]=edge;out.push(q)}if pi{out.push(p)}a=p;ai=pi;}poly=out;
 }poly
}
/// Reconstruct UV after geographic XY clipping using barycentric weights
/// on the original 3D triangle (vertical cards may be degenerate in XY).
fn clipped_uv(p:Point3,v:[Point3;3],uv:[[f32;2];3])->[f32;2]{
 let a=minus(v[1],v[0]);let b=minus(v[2],v[0]);let q=minus(p,v[0]);
 let aa=dot(a,a);let ab=dot(a,b);let bb=dot(b,b);let aq=dot(a,q);let bq=dot(b,q);
 let d=aa*bb-ab*ab;if d.abs()<1e-20{return uv[0]}
 let w1=(bb*aq-ab*bq)/d;let w2=(aa*bq-ab*aq)/d;let w0=1.-w1-w2;
 std::array::from_fn(|i|(w0*f64::from(uv[0][i])+w1*f64::from(uv[1][i])+w2*f64::from(uv[2][i]))as f32)
}
fn normal(v:[Point3;3])->Option<Point3>{let a=minus(v[1],v[0]);let b=minus(v[2],v[0]);let n=[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];let l=dot(n,n).sqrt();(l>1e-10).then(||n.map(|x|x/l))}
fn linear(v:u8)->f32{let s=v as f32/255.;if s<=0.04045{s/12.92}else{((s+0.055)/1.055).powf(2.4)}}
fn align(b:&mut Vec<u8>,pad:u8){while b.len()%4!=0{b.push(pad)}}
fn push32(b:&mut Vec<u8>,n:u32){b.extend_from_slice(&n.to_le_bytes())}
fn append_buffer(buffer:&mut Vec<u8>,data:&[u8],limit:usize)->Result<()>{
 if buffer.len().checked_add(data.len()).is_none_or(|n|n>limit){bail!("projected GLB output byte budget exceeded; no geometry trimmed")}
 if limit!=usize::MAX&&buffer.capacity()-buffer.len()<data.len(){buffer.try_reserve_exact(data.len().max(1024*1024).min(limit-buffer.len())).map_err(|_|anyhow::anyhow!("projected GLB allocation failed"))?;}
 buffer.extend_from_slice(data);Ok(())
}
/// A conservative integral mask for shared normal/opaque roof textures.
/// With partial alpha, roof colors need the regular per-color baked texture;
/// never silently paint a NoData cell black. Include a small filter halo.
struct OpaqueCoverage{n:usize,bounds:[f64;4],prefix:Vec<u32>}
impl OpaqueCoverage{
 fn new(im:&super::oblique_imagery::ImageryGrid)->Self{
  let n=im.window.size as usize;let stride=n+1;let mut prefix=vec![0;stride*stride];
  for y in 0..n{let mut row=0;for x in 0..n{row+=u32::from(im.rgba()[(y*n+x)*4+3]!=255);prefix[(y+1)*stride+x+1]=prefix[y*stride+x+1]+row;}}
  Self{n,bounds:im.window.bounds,prefix}
 }
 fn covered(&self,t:&super::oblique_raster::Triangle)->bool{
  let [a,b,c,d]=self.bounds;let [mut lo,mut hi]=[[f64::INFINITY;2],[f64::NEG_INFINITY;2]];
  for p in t.vertices{let uv=[(p[0]-a)/(c-a),(d-p[1])/(d-b)];for i in 0..2{lo[i]=lo[i].min(uv[i]);hi[i]=hi[i].max(uv[i]);}}
  if lo.iter().any(|v|*v<0.)||hi.iter().any(|v|*v>1.){return false}
  let l=lo.map(|v|((v*self.n as f64).floor()as i64-4).max(0)as usize);
  let h=hi.map(|v|((v*self.n as f64).ceil()as usize+4).min(self.n));
  let stride=self.n+1;let at=|x:usize,y:usize|self.prefix[y*stride+x]as i64;
  at(h[0],h[1])-at(l[0],h[1])-at(h[0],l[1])+at(l[0],l[1])==0
 }
}
// Standard glTF has no analytic RustMap shaders or height parallax. Use a
// bounded family of source-backed PBR maps, preserving existing style tint.
type Profile=(u32,u8);
fn profile(s:&super::building_material::MaterialSurface)->Profile{
 (s.kind as u32,(s.strength.clamp(0.,1.)*4.).round() as u8)
}
fn source(kind:u32)->Option<(&'static str,[f32;3], [&'static [u8];4])>{
 macro_rules! maps{($name:literal,$mean:expr)=>{Some(($name,$mean,[
 include_bytes!(concat!("material_assets/",$name,"-diff.jpg")),
 include_bytes!(concat!("material_assets/",$name,"-normal.png")),
 include_bytes!(concat!("material_assets/",$name,"-rough.png")),
 include_bytes!(concat!("material_assets/",$name,"-height-ao.png"))]))}}
 match kind{
 1=>maps!("roof_tiles",[0.433306,0.277922,0.159368]),
 5=>maps!("aerial_asphalt_01",[0.136191,0.122689,0.138122]),
 7=>maps!("aerial_grass_rock",[0.169675,0.121652,0.025995]),
 4|6|8|9=>maps!("concrete_wall_005",[0.139068,0.117233,0.095116]),
 _=>None
 }
}
fn srgb(x:f32)->u8{let v=if x<=0.0031308{x*12.92}else{1.055*x.powf(1./2.4)-0.055};(v.clamp(0.,1.)*255.).round()as u8}
fn material_maps(kind:u32,level:u8)->Result<Option<(&'static str,[Vec<u8>;3])>>{
 let Some((name,mean,[diff,normal,rough,detail]))=source(kind)else{return Ok(None)};
 let strength=f32::from(level)/4.;
 let diffuse=image::load_from_memory(diff)?.to_rgb8();let rough=image::load_from_memory(rough)?.to_luma8();
 let ao=image::load_from_memory(detail)?.to_rgb8();
 if diffuse.dimensions()!=(256,256)||rough.dimensions()!=(256,256)||ao.dimensions()!=(256,256){bail!("invalid bundled live material maps")}
 // Encode neutral-to-normalized albedo modulation as sRGB. glTF vertex
 // color restores the fixed 1.315 headroom where its [0,1] range permits.
 let gain=1.+0.315*strength;
 let mut base=Vec::with_capacity(256*256*3);let mut orm=Vec::with_capacity(256*256*3);
 for ((d,r),a) in diffuse.pixels().zip(rough.pixels()).zip(ao.pixels()){
  for c in 0..3{base.push(srgb((1.+0.42*strength*((linear(d[c])/mean[c]).clamp(0.45,1.75)-1.))/gain));}
  // glTF occlusion R, roughness G, metallic B; dielectric textures.
  orm.extend([a[1],((0.9+(r[0]as f32/255.-0.9)*strength*0.45)*255.).round()as u8,0]);
 }
 use image::ImageEncoder;
 let mut encoded=[Vec::new(),normal.to_vec(),Vec::new()];
 image::codecs::png::PngEncoder::new(&mut encoded[0]).write_image(&base,256,256,image::ExtendedColorType::Rgb8)?;
 image::codecs::png::PngEncoder::new(&mut encoded[2]).write_image(&orm,256,256,image::ExtendedColorType::Rgb8)?;
 Ok(Some((name,encoded)))
}
// Tile-local 256-sample canopy texture with one texel of world-space gutter.
// Adjacent XYZ regions sample the same field on either side of their edge.
// The texture is a synthetic reflectance multiplier; geometry/holes come
// from native forest polygons, never from this raster.
const CANOPY_TEX_SIDE:u32=258;
const CANOPY_TEX_GAIN:f64=1.5;
fn canopy_uv(bounds:[f64;4],p:Point3)->[f32;2]{
 [((1.+(p[0]-bounds[0])*256./(bounds[2]-bounds[0]))/258.)as f32,((1.+(bounds[3]-p[1])*256./(bounds[3]-bounds[1]))/258.)as f32]
}
#[cfg(test)]
fn canopy_texture(bounds:[f64;4])->Result<Vec<u8>>{ground_texture(bounds,super::scene_assets::GroundProfile::Forest)}
fn ground_texture(bounds:[f64;4],profile:super::scene_assets::GroundProfile)->Result<Vec<u8>>{
 use image::ImageEncoder;
 let dx=(bounds[2]-bounds[0])/256.;let dy=(bounds[3]-bounds[1])/256.;let m=dx.max(dy);
 let mut pixels=Vec::with_capacity((CANOPY_TEX_SIDE*CANOPY_TEX_SIDE*3)as usize);
 for y in 0..CANOPY_TEX_SIDE{for x in 0..CANOPY_TEX_SIDE{
  let factors=super::scene_assets::ground_reflectance(profile,bounds[0]+(f64::from(x)-0.5)*dx,bounds[3]-(f64::from(y)-0.5)*dy,m);
  pixels.extend(factors.map(|f|(255.*f/CANOPY_TEX_GAIN).round().clamp(0.,255.)as u8));
 }}
 let mut encoded=Vec::new();image::codecs::png::PngEncoder::new(&mut encoded).write_image(&pixels,CANOPY_TEX_SIDE,CANOPY_TEX_SIDE,image::ExtendedColorType::Rgb8)?;Ok(encoded)
}
pub struct Export {pub glb:Vec<u8>,pub tileset:Value,pub triangles:usize}
pub fn export(mesh:&Mesh,bounds:[f64;4],content_uri:&str)->Result<Export>{export_with_reference(mesh,bounds,content_uri,0.)}
pub fn export_with_reference(mesh:&Mesh,bounds:[f64;4],content_uri:&str,reference_m:f64)->Result<Export>{
 export_mode(mesh,bounds,content_uri,reference_m,None,None)
}
/// Local projected mesh for a ground-registered Blender tile, with source halo.
/// Not an ECEF/3D Tiles resource; XYZ camera is fixed at the actual tile centre.
#[derive(Clone,Copy,Debug)]
pub struct ProjectedCapacity {pub mesh_bytes:usize,pub glb_bytes:usize}
/// Only one admitted Blender scene may use this measured storage allowance.
/// Leave headroom for source geometry, transient GLB buffers and Blender
/// importer/BVH/device allocation. Unknown RAM keeps the old conservative
/// contract; no unbounded growth or automatic detail loss.
pub fn projected_capacity()->ProjectedCapacity{
 let(total,available)=crate::sources::detail_memory();
 match(total,available){
  (Some(t),Some(a))=>ProjectedCapacity{mesh_bytes:(t/16).min(a/8).saturating_mul(1024*1024),glb_bytes:(t/16).min(a/12).saturating_mul(1024*1024).min((u32::MAX as usize)&!3)},
  _=>ProjectedCapacity{mesh_bytes:0,glb_bytes:128*1024*1024}
 }
}
pub fn export_mercator(mesh:&Mesh,bounds:[f64;4],source_bounds:[f64;4],reference_m:f64,capacity:ProjectedCapacity)->Result<Export>{
 export_mode(mesh,bounds,"model.glb",reference_m,Some((source_bounds,capacity.glb_bytes)),None)
}
/// Pass the explicitly authored, validated layer material palette through to
/// the same GLB used by Blender; keep legacy exporters and tests unchanged.
pub fn export_mercator_with_materials(mesh:&Mesh,bounds:[f64;4],source_bounds:[f64;4],reference_m:f64,capacity:ProjectedCapacity,palette:&super::oblique_pbr::MaterialPalette)->Result<Export>{
 export_mode(mesh,bounds,"model.glb",reference_m,Some((source_bounds,capacity.glb_bytes)),Some(palette))
}
pub fn export_with_reference_materials(mesh:&Mesh,bounds:[f64;4],content_uri:&str,reference_m:f64,palette:&super::oblique_pbr::MaterialPalette)->Result<Export>{
 export_mode(mesh,bounds,content_uri,reference_m,None,Some(palette))
}
fn export_mode(mesh:&Mesh,bounds:[f64;4],content_uri:&str,reference_m:f64,projected:Option<([f64;4],usize)>,palette:Option<&super::oblique_pbr::MaterialPalette>)->Result<Export>{
 if let Some(p)=palette{for m in p.values(){m.validate()?;}}
 if projected.is_none(){mesh.validate_standard_triangle_budget()?;}
 let max_bytes=projected.map(|(_,n)|n).unwrap_or(usize::MAX);
 let max_vertices=if projected.is_some(){max_bytes/44}else{MAX_VERTICES};
 if projected.is_some()&&max_bytes<1024*1024{bail!("projected GLB memory capacity unavailable; retry after freeing memory")}
 // The projected camera footprint can cover up to 16 native cells at z10
 // (about 626 km in Mercator); GLB memory remains independently admitted.
 // The legacy earth-fixed Live3D frame keeps its historical 50 km envelope.
 let max_span=if projected.is_some(){630_000.}else{50_000.};
 if bounds.iter().any(|v|!v.is_finite())||bounds[0]>=bounds[2]||bounds[1]>=bounds[3]||(bounds[2]-bounds[0])>max_span||(bounds[3]-bounds[1])>max_span{bail!("invalid or oversized live 3D region")}
 let frame=Frame::new(bounds);
 let clip_bounds=projected.map(|(b,_)|b).unwrap_or(bounds);
 if clip_bounds.iter().any(|v|!v.is_finite())||clip_bounds[0]>bounds[0]||clip_bounds[1]>bounds[1]||clip_bounds[2]<bounds[2]||clip_bounds[3]<bounds[3]{bail!("invalid 3D source halo")}
 let point=|p:Point3|if projected.is_some(){[p[0]-(bounds[0]+bounds[2])*0.5,p[2],-(p[1]-(bounds[1]+bounds[3])*0.5)]}else{frame.point(p)};
 if !reference_m.is_finite(){bail!("invalid scene reference elevation")}
 // Restore source-wide physical reference in the geospatial transform,
 // retaining local relative vertices and their precision. No geoid correction.
 let mut transform=frame.transform();for i in 0..3{transform[12+i]+=frame.u[i]*reference_m;}
 // Keep physical geometry in the ordinary primitive and explicitly separate
 // cartography ground layers. This avoids treating every lit primitive as a
 // physical object: DEM draping deliberately marks overlays lit for shading.
 // Standard glTF readers need no proprietary extension to retain layer order.
 use super::scene_assets::GroundProfile;
 let mut groups:BTreeMap<(Option<u32>,Option<[u8;3]>,bool,Option<Profile>,GroundProfile,Option<&'static str>,Option<u32>,bool,Option<&'static str>),Vec<_>>=BTreeMap::new();
 // Existing ground textures take precedence. Roof variants can have hundreds
 // of paint colors, so share a source texture only for genuinely opaque
 // normal imagery; otherwise preserve paint with bounded per-color textures.
 let mut texture_colors:std::collections::BTreeSet<[u8;3]>=mesh.triangles().iter().enumerate()
  .filter(|(index,t)|!t.shadow&&mesh.uses_imagery(*index)&&!mesh.is_roof(*index)).map(|(_,t)|t.color).collect();
 let coverage=mesh.imagery().filter(|im|mesh.imagery_roofs()&&im.opacity==100&&im.blend==super::oblique_imagery::ImageryBlend::Normal).map(OpaqueCoverage::new);
 let(mut roof_imagery_triangles,mut roof_budget_omitted)=(0usize,0usize);
 for (index,t) in mesh.triangles().iter().enumerate(){if !t.shadow{
  let draped=mesh.is_draped(index)||!t.lit;
  let mut image_color=mesh.uses_imagery(index).then_some(t.color);
  if mesh.is_roof(index)&&image_color.is_some(){
   // Shared normal/opaque texture is independent of fallback paint across
   // the covered roof. Masked/partial/multiply keeps its original color.
   let color=if coverage.as_ref().is_some_and(|c|c.covered(t)){[174,168,158]}else{t.color};
   if texture_colors.contains(&color)||texture_colors.len()<24{texture_colors.insert(color);image_color=Some(color);roof_imagery_triangles+=1;}
   else{image_color=None;roof_budget_omitted+=1;}
  }
  let leaf=mesh.foliage_uv(index).is_some();let ground=if image_color.is_none()&&!leaf{mesh.ground_profile(index)}else{GroundProfile::None};let skin=if leaf||image_color.is_some()||ground!=GroundProfile::None{None}else{mesh.material_surface(index).filter(|s|s.kind!=super::building_material::BuildingMaterial::Auto).map(profile)};
  // Split proven solid crown/blade and roof semantics without changing
  // any geometry, per-face color, texture, UV or normal. Imagery has
  // precedence, and glass/emissive roof faces are never seasonal paint.
  use super::{oblique_raster::FoliageFace,building_material::{BuildingMaterial,NightEmission}};
  let season_surface=if image_color.is_some()||leaf||ground!=GroundProfile::None{None}else{match mesh.foliage_face(index){
   FoliageFace::SolidBroadleaf=>Some("broadleaf"),
   FoliageFace::SolidEvergreen=>Some("evergreen"),
   FoliageFace::SolidMixed=>Some("mixed"),
   FoliageFace::SolidGrass=>Some("grass-blades"),
   _ if mesh.is_roof(index)&&!mesh.material_surface(index).is_some_and(|s|s.kind==BuildingMaterial::Glass||s.night_emission!=NightEmission::Off)=>Some("roof"),
   _=>None,
  }};
  let emission=if projected.is_some()&&image_color.is_none(){mesh.material_surface(index).and_then(|s|s.night_emission.blender_semantic())}else{None};
  groups.entry((draped.then_some(t.order.min(128)),image_color,leaf,skin,ground,season_surface,palette.and_then(|p|p.contains_key(&t.order).then_some(t.order)),mesh.dem_surface()&&t.order==0&&!mesh.is_draped(index),emission)).or_default().push((index,t));
 }}
 let mut buffer=Vec::new();let mut views=Vec::new();let mut accessors=Vec::new();let mut primitives=Vec::new();let mut materials=Vec::new();let mut images=Vec::new();let mut textures=Vec::new();let mut image_by_color:BTreeMap<[u8;3],usize>=BTreeMap::new();let mut image_bytes=0usize;let mut leaf_texture_index=None;let mut ground_texture_indices:BTreeMap<GroundProfile,usize>=BTreeMap::new();let mut material_textures:BTreeMap<(&str,u8),[usize;3]>=BTreeMap::new();
 let(mut lo,mut hi)=([f64::INFINITY;3],[f64::NEG_INFINITY;3]);let mut count=0usize;
 for ((order,image_color,foliage,skin,ground,season_surface,material_order,fog_terrain,emission),group) in groups{
  let canopy=ground!=GroundProfile::None;
  // Projected Blender materials use raw authored vertex albedo and a
  // world-aligned worker shader. Baking the optical ground noise here too
  // would multiply the same kind of synthetic texture twice and produce
  // cloud-like mottling at distant zooms. Legacy Live3D still needs its atlas.
  let projected_ground=canopy&&projected.is_some();
  let photo=skin.filter(|(k,l)|*l>0&&source(*k).is_some());
  let mut pos=Vec::new();let mut norms=Vec::new();let mut colors=Vec::new();let mut uv=Vec::new();let(mut group_lo,mut group_hi)=([f64::INFINITY;3],[f64::NEG_INFINITY;3]);
  // Stable per saved-layer rank, not per-tile compacted rank: adjacent tiles
  // receive the same centimetre-scale display separation on shared seams.
  // Base terrain, foundations, roofs and rigid models receive no offset.
  let bias=order.map_or(0.,|o|f64::from(o)*0.02);
  for (index,t) in group{let p=clip(t.vertices,clip_bounds);for i in 1..p.len().saturating_sub(1){
   let mut v=[point(p[0]),point(p[i]),point(p[i+1])];
   if bias!=0.{for q in &mut v{q[1]+=bias;}}
   let Some(n)=normal(v)else{continue};
   if count+3>max_vertices{if projected.is_some(){bail!("projected GLB geometry byte budget exceeded: {} vertices, capacity {} bytes; no geometry trimmed",count+3,max_bytes)}else{bail!("live 3D vertex budget exceeded; zoom in")}};count+=3;
   if projected.is_some(){
    // Reserve explicitly before extending, without geometric overgrowth of
    // each attribute vector. The aggregate 44-byte/vertex envelope includes UV.
    for (data,extra) in [(&mut pos,36),(&mut norms,36),(&mut colors,36),(&mut uv,24)]{
     if data.capacity()-data.len()<extra{let chunk=(1024*1024).min(max_bytes-data.len()).max(extra);data.try_reserve_exact(chunk).map_err(|_|anyhow::anyhow!("projected GLB allocation failed"))?;}
    }
   }
   for (vertex,xyz) in v.into_iter().enumerate(){if foliage{let q=[p[0],p[i],p[i+1]][vertex];for u in clipped_uv(q,t.vertices,mesh.foliage_uv(index).expect("leaf card group")){uv.extend(u.to_le_bytes());} }else if canopy{let q=[p[0],p[i],p[i+1]][vertex];for u in canopy_uv(clip_bounds,q){uv.extend(u.to_le_bytes());}}else if photo.is_some(){let q=[p[0],p[i],p[i+1]][vertex];for u in clipped_uv(q,t.vertices,mesh.material_surface(index).expect("PBR group").uv){uv.extend(u.to_le_bytes());}}else if image_color.is_some(){let q=[p[0],p[i],p[i+1]][vertex];for u in mesh.imagery().expect("group texture").uv(q[0],q[1]){uv.extend(u.to_le_bytes());}}for j in 0..3{let f=xyz[j] as f32;group_lo[j]=group_lo[j].min(f as f64);group_hi[j]=group_hi[j].max(f as f64);pos.extend(f.to_le_bytes());norms.extend((n[j]as f32).to_le_bytes());colors.extend(if image_color.is_some(){1f32}else{(linear(t.color[j])*(if canopy&&!projected_ground{CANOPY_TEX_GAIN.powf(2.2) as f32}else{1.+photo.map_or(0.,|(_,l)|0.315*f32::from(l)/4.)})).min(1.)}.to_le_bytes());}}
  }}
  let n=pos.len()/12;if n==0{continue}
  for j in 0..3{lo[j]=lo[j].min(group_lo[j]);hi[j]=hi[j].max(group_hi[j]);}
  let first=accessors.len();
  for (i,data) in [pos,norms,colors].into_iter().enumerate(){
   let view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":data.len(),"target":34962}));append_buffer(&mut buffer,&data,max_bytes)?;
   let mut accessor=json!({"bufferView":view,"componentType":5126,"count":n,"type":"VEC3"});
   if i==0{accessor["min"]=json!(group_lo);accessor["max"]=json!(group_hi)}accessors.push(accessor);
  }
  let mat=materials.len();let mut material=json!({"doubleSided":true,"pbrMetallicRoughness":{"baseColorFactor":[1,1,1,1],"metallicFactor":0,"roughnessFactor":0.9}});
  if let Some(o)=order{material["extras"]=json!({"rustmapDrapeOrder":o,"displayElevationBiasMetres":bias});}
  let mut attrs=json!({"POSITION":first,"NORMAL":first+1,"COLOR_0":first+2});
  if foliage||image_color.is_some()||photo.is_some()||canopy{
   let uv_view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":uv.len(),"target":34962}));append_buffer(&mut buffer,&uv,max_bytes)?;
   let uv_accessor=accessors.len();accessors.push(json!({"bufferView":uv_view,"componentType":5126,"count":n,"type":"VEC2"}));attrs["TEXCOORD_0"]=json!(uv_accessor);
  }
  if foliage{
   let tex=if let Some(v)=leaf_texture_index{v}else{
    let encoded=super::scene_assets::leaf_texture_png();let view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":encoded.len()}));append_buffer(&mut buffer,&encoded,max_bytes)?;align(&mut buffer,0);
    let tex=textures.len();images.push(json!({"bufferView":view,"mimeType":"image/png","name":"CC0 photo leaf cutout atlas"}));textures.push(json!({"source":tex,"sampler":0}));leaf_texture_index=Some(tex);tex
   };
   material["pbrMetallicRoughness"]["baseColorTexture"]=json!({"index":tex,"texCoord":0});
   material["alphaMode"]=json!("MASK");material["alphaCutoff"]=json!(super::scene_assets::LEAF_ALPHA_CUTOFF);
   material["extras"]=json!({"rustmapLeafCutout":true,"source":"Poly Haven CC0 derivative"});
  }else if projected_ground{
   // COLOR_0 retains the exact authored linear RGB. TEXCOORD_0 still
   // reconstructs world coordinates on the original clipped geometry.
   material["extras"]["rustmapProjectedGroundBase"]=json!("vertex-linear");
   if ground==GroundProfile::Forest{material["extras"]["rustmapSyntheticCanopy"]=json!(true);}else{material["extras"]["rustmapSyntheticGround"]=json!(ground.label());}
  }else if canopy{
   let tex=if let Some(&v)=ground_texture_indices.get(&ground){v}else{
    let encoded=ground_texture(clip_bounds,ground)?;let view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":encoded.len()}));append_buffer(&mut buffer,&encoded,max_bytes)?;align(&mut buffer,0);
    let tex=textures.len();let name=if ground==GroundProfile::Forest{"Synthetic continuous forest canopy reflectance".to_owned()}else{format!("Synthetic mapped {} surface reflectance",ground.label())};
    images.push(json!({"bufferView":view,"mimeType":"image/png","name":name}));textures.push(json!({"source":tex,"sampler":0}));ground_texture_indices.insert(ground,tex);tex
   };
   material["pbrMetallicRoughness"]["baseColorTexture"]=json!({"index":tex,"texCoord":0});
   if ground==GroundProfile::Forest{material["extras"]["rustmapSyntheticCanopy"]=json!(true);}else{material["extras"]["rustmapSyntheticGround"]=json!(ground.label());}
  }else if let Some(color)=image_color{
   let tex=if let Some(&v)=image_by_color.get(&color){v}else{
    let im=mesh.imagery().expect("group texture");
    // Opaque preblend retains the original paint under NoData and preserves
    // normal/multiply semantics without duplicate/z-fighting geometry.
    if image_by_color.len()>=24{bail!("live imagery material budget exceeded; use fewer ground paint colors")}
    let size=im.window.size;let rgb=image::RgbImage::from_raw(size,size,im.baked_rgb(color)).ok_or_else(||anyhow::anyhow!("invalid imagery texture"))?;
    let rgb=if size>512{image::imageops::resize(&rgb,512,512,image::imageops::FilterType::Triangle)}else{rgb};
    let mut encoded=Vec::new();use image::ImageEncoder;image::codecs::png::PngEncoder::new(&mut encoded).write_image(rgb.as_raw(),rgb.width(),rgb.height(),image::ExtendedColorType::Rgb8)?;
    image_bytes+=encoded.len();if image_bytes>24*1024*1024{bail!("live imagery byte budget exceeded")}
    let view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":encoded.len()}));append_buffer(&mut buffer,&encoded,max_bytes)?;align(&mut buffer,0);
    let tex=textures.len();images.push(json!({"bufferView":view,"mimeType":"image/png"}));textures.push(json!({"source":tex,"sampler":0}));image_by_color.insert(color,tex);tex
   };
   material["pbrMetallicRoughness"]["baseColorTexture"]=json!({"index":tex,"texCoord":0});
  }
  if let Some((kind,level))=skin{
   let strength=f32::from(level)/4.;
   material["extras"]=json!({"rustmapBuildingProfile":kind,"textureStrengthBucket":strength,"heightParallax":false});
   match kind{
    2|3=>{material["pbrMetallicRoughness"]["metallicFactor"]=json!(0.75);material["pbrMetallicRoughness"]["roughnessFactor"]=json!(0.47);},
    11=>{material["pbrMetallicRoughness"]["metallicFactor"]=json!(0.1);material["pbrMetallicRoughness"]["roughnessFactor"]=json!(0.25);},
    10=>{material["pbrMetallicRoughness"]["roughnessFactor"]=json!(0.96);},_=>{}
   }
   if photo.is_some(){
    let (name,_,_)=source(kind).expect("photo profile");
    let ids=if let Some(&v)=material_textures.get(&(name,level)){v}else{
     let (_,maps)=material_maps(kind,level)?.expect("photo profile");
     let mut ids=[0;3];for (i,encoded) in maps.into_iter().enumerate(){
      image_bytes+=encoded.len();if image_bytes>24*1024*1024{bail!("live imagery/PBR texture byte budget exceeded")}
      let view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":encoded.len()}));append_buffer(&mut buffer,&encoded,max_bytes)?;align(&mut buffer,0);
      let tex=textures.len();images.push(json!({"bufferView":view,"mimeType":"image/png","name":format!("CC0 {name} {}",["diffuse modulation","normal","occlusion-roughness-metallic"][i])}));
      textures.push(json!({"source":tex,"sampler":1}));ids[i]=tex;
     }
     material_textures.insert((name,level),ids);ids
    };
    material["pbrMetallicRoughness"]["baseColorTexture"]=json!({"index":ids[0],"texCoord":0});
    material["normalTexture"]=json!({"index":ids[1],"texCoord":0,"scale":strength*0.55});
    material["occlusionTexture"]=json!({"index":ids[2],"texCoord":0,"strength":strength*0.58});
    material["pbrMetallicRoughness"]["metallicRoughnessTexture"]=json!({"index":ids[2],"texCoord":0});
    material["pbrMetallicRoughness"]["roughnessFactor"]=json!(1.);
    material["extras"]["source"]=json!(format!("Poly Haven CC0 derivative: {name}"));
    material["extras"]["illustrativeProxy"]=json!(matches!(kind,6|8|9));
   }
  }
  if let Some(surface)=season_surface{material["extras"]["rustmapSeasonSurface"]=json!(surface);}
  if let Some(mut authored)=material_order.and_then(|o|palette.and_then(|p|p.get(&o))).copied(){
   use super::oblique_pbr::{MaterialKind,PbrMaterial};
   // A mapped wetland is not a water surface; an inherited water alias
   // must not give its vegetation/soil specular open-water behavior.
   if ground==GroundProfile::Wetland&&authored.kind==MaterialKind::Water{authored=PbrMaterial::preset(MaterialKind::Ground);}
   let extras=&mut material["extras"];
   extras["rustmapPbrKind"]=json!(authored.kind);
   if image_color.is_some(){extras["rustmapMeasuredImagery"]=json!(true);}
   extras["rustmapPbrNormalStrength"]=json!(authored.normal_strength);
   if authored.kind==MaterialKind::Water{extras["rustmapWaterShelfMetres"]=json!(authored.optical_shelf_m());extras["rustmapWaterShallowMix"]=json!(authored.shallow_mix());}
   extras["rustmapPbrAo"]=json!(authored.ao);
   extras["rustmapPbrRoughness"]=json!(authored.roughness);
   extras["rustmapPbrMetallic"]=json!(authored.metallic);
   material["pbrMetallicRoughness"]["roughnessFactor"]=json!(authored.roughness);
   material["pbrMetallicRoughness"]["metallicFactor"]=json!(authored.metallic);
   if material.get("normalTexture").is_some(){material["normalTexture"]["scale"]=json!(authored.normal_strength);}
   if material.get("occlusionTexture").is_some(){material["occlusionTexture"]["strength"]=json!(1.0-authored.ao);}
   let peak=authored.emissive.into_iter().fold(1.0_f32,f32::max);
   if authored.emissive.iter().any(|&v|v>0.){
    material["emissiveFactor"]=json!(authored.emissive.map(|v|v/peak));
    if peak>1.{material["extensions"]["KHR_materials_emissive_strength"]=json!({"emissiveStrength":peak});}
   }
   if authored.kind==MaterialKind::Unlit{material["extensions"]["KHR_materials_unlit"]=json!({});}
  }
  if fog_terrain&&projected.is_some(){material["extras"]["rustmapFogGround"]=json!(true);}
  if let Some(emission)=emission{material["extras"]["rustmapNightEmission"]=json!(emission);}
  materials.push(material);primitives.push(json!({"attributes":attrs,"material":mat}));
 }
 if count==0&&projected.is_none(){bail!("region has no supported 3D geometry")}
 if count==0{lo=[0.;3];hi=[0.;3];}
 let mut root=json!({"asset":{"version":"2.0","generator":"RustMap Studio · live experimental 3D"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":primitives}],"materials":materials,"buffers":[{"byteLength":buffer.len()}],"bufferViews":views,"accessors":accessors,"extras":{"verticalReference":"source-relative vertices, source elevation reference restored in tileset; no independent ellipsoid datum correction","referenceMetres":reference_m,"cartographicDisplayBias":"2 centimetres per saved layer rank; none for physical terrain and raised objects"}});
 let mut extensions=Vec::new();
 for name in ["KHR_materials_emissive_strength","KHR_materials_unlit"]{
  if root["materials"].as_array().is_some_and(|m|m.iter().any(|v|v["extensions"].get(name).is_some())){extensions.push(name);}
 }
 if !extensions.is_empty(){root["extensionsUsed"]=json!(extensions);}
 if count==0{root["scenes"]=json!([{"nodes":[]}]);for key in ["nodes","meshes","materials","buffers","bufferViews","accessors"]{root.as_object_mut().unwrap().remove(key);}}
 if projected.is_some(){root["extras"]["rustmapProjectedTile"]=json!({"crs":"EPSG:3857","bounds":bounds,"sourceBounds":clip_bounds});}
 if projected.is_some(){if let Some(season)=mesh.blender_forest_proxies(){root["extras"]["rustmapPhysicalForest"]=json!({"season":season,"spacingProjectedMetres":7,"modelHeightGroundMetres":12,"seed":1,"provenance":"Kenney Nature Kit 2.1 CC0 illustrative instances, not tree inventory"});}}
 if !textures.is_empty(){root["images"]=json!(images);root["textures"]=json!(textures);root["samplers"]=json!([{"magFilter":9729,"minFilter":9987,"wrapS":33071,"wrapT":33071},{"magFilter":9729,"minFilter":9987,"wrapS":10497,"wrapT":10497}]);if !image_by_color.is_empty(){root["extras"]["imagery"]=json!("georeferenced raster projected on measured terrain; optional source-colored roofs; not synthetic satellite");}if leaf_texture_index.is_some(){root["extras"]["foliage"]=json!("Alpha-tested photographed leaf atlas; illustrative canopy, not surveyed species");}}
 if ground_texture_indices.contains_key(&GroundProfile::Forest){root["extras"]["forestCanopy"]=json!("Synthetic continuous whole-canopy reflectance on exact source forest polygons; not measured imagery or surveyed crowns");}
 if ground_texture_indices.keys().any(|p|*p!=GroundProfile::Forest){root["extras"]["groundReflectance"]=json!("Synthetic class-specific mapped ground optical reflectance; not measured imagery or terrain");}
 if projected.is_some()&&root["materials"].as_array().is_some_and(|m|m.iter().any(|v|v["extras"]["rustmapProjectedGroundBase"]=="vertex-linear")){root["extras"]["groundReflectance"]=json!("Raw mapped ground paint; one footprint-filtered projected renderer material pass, no baked optical texture");}
 if !material_textures.is_empty(){root["extras"]["buildingMaterials"]=json!({"source":"Poly Haven CC0 256px derivatives; illustrative, not surveyed material observations","textureSets":material_textures.len(),"strengthQuantization":0.25,"unsupported":"analytic shaders, height parallax, transparency, rotated stochastic texture blend"});}
 if mesh.imagery_roofs(){root["extras"]["roofImagery"]=json!({"requested":true,"texturedSourceTriangles":roof_imagery_triangles,"materialBudgetOmittedSourceTriangles":roof_budget_omitted});}
 let mut pos=buffer;
 let mut metadata=serde_json::to_vec(&root)?;align(&mut metadata,b' ');align(&mut pos,0);let total=20+metadata.len()+if count==0{0}else{8+pos.len()};if total>max_bytes||total>u32::MAX as usize{bail!("projected GLB output byte budget exceeded: {total} bytes, capacity {max_bytes}; no geometry trimmed")}
 let mut glb=Vec::with_capacity(20+metadata.len()+if count==0{0}else{8});glb.extend(b"glTF");push32(&mut glb,2);push32(&mut glb,total as u32);push32(&mut glb,metadata.len()as u32);glb.extend(b"JSON");glb.extend(metadata);
 if count!=0{push32(&mut glb,pos.len()as u32);glb.extend(b"BIN\0");if projected.is_some(){let n=pos.len();let prefix=glb.len();pos.try_reserve_exact(prefix).map_err(|_|anyhow::anyhow!("projected GLB allocation failed"))?;pos.resize(total,0);pos.copy_within(0..n,prefix);pos[..prefix].copy_from_slice(&glb);glb=pos;}else{glb.extend(pos);}}
 // glTF Y-up -> 3D Tiles Z-up rotates local South into negative North.
 let center=[(hi[0]+lo[0])*0.5,-(hi[2]+lo[2])*0.5,(hi[1]+lo[1])*0.5];let half=[(hi[0]-lo[0])*0.5,(hi[2]-lo[2])*0.5,(hi[1]-lo[1])*0.5].map(|v|v.max(0.01));
 let tileset=json!({"asset":{"version":"1.1"},"geometricError":0,"root":{"boundingVolume":{"box":[center[0],center[1],center[2],half[0],0,0,0,half[1],0,0,0,half[2]]},"transform":transform,"geometricError":0,"refine":"REPLACE","content":{"uri":content_uri}}});
 Ok(Export{glb,tileset,triangles:count/3})
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn projected_night_apertures_keep_exact_emission_semantics(){
  use super::super::building_material::{MaterialSurface,NightEmission};
  let mut m=Mesh::default();
  for i in 0..4{let x=i as f64*2.;m.triangle([[x,0.,0.],[x+1.,0.,0.],[x,1.,0.]],[70,80,90],1,true).unwrap();}
  for (i,e) in [(0,NightEmission::Warm),(1,NightEmission::StreetLamp),(2,NightEmission::EntranceLamp)]{m.set_material_surface(i,Some(MaterialSurface::emitter(e)));}
  let b=[-1.,-1.,8.,3.];let cap=ProjectedCapacity{mesh_bytes:8*1024*1024,glb_bytes:8*1024*1024};
  let projected=export_mercator(&m,b,b,0.,cap).unwrap();
  let jlen=u32::from_le_bytes(projected.glb[12..16].try_into().unwrap())as usize;let doc:Value=serde_json::from_slice(&projected.glb[20..20+jlen]).unwrap();
  let markers=doc["materials"].as_array().unwrap().iter().filter_map(|m|m["extras"]["rustmapNightEmission"].as_str()).collect::<std::collections::BTreeSet<_>>();
  assert_eq!(markers,std::collections::BTreeSet::from(["entrance_lamp","street_lamp","window_warm"]));assert_eq!(projected.triangles,4);
  let live=export(&m,b,"model.glb").unwrap();let len=u32::from_le_bytes(live.glb[12..16].try_into().unwrap())as usize;let old:Value=serde_json::from_slice(&live.glb[20..20+len]).unwrap();
  assert!(old["materials"].as_array().unwrap().iter().all(|m|m["extras"]["rustmapNightEmission"].is_null()));
 }
 #[test]fn authored_layer_materials_survive_projected_glb_without_merging_layers(){
  use super::super::{oblique_pbr::{MaterialKind,MaterialPalette,PbrMaterial},scene_assets::GroundProfile};
  let mut m=Mesh::default();
  for (i,order) in [1,2,3].into_iter().enumerate(){let x=i as f64*2.;m.triangle([[x,0.,0.],[x+1.,0.,0.],[x,1.,0.]],[70,80,90],order,true).unwrap();}
  m.set_ground_profile(2,GroundProfile::Wetland);
  let mut water=PbrMaterial::preset(MaterialKind::Water);water.roughness=0.37;water.normal_strength=1.6;water.ao=0.8;water.water_shelf_m=Some(750.);water.water_shallow_mix=Some(0.6);
  let mut asphalt=PbrMaterial::preset(MaterialKind::Asphalt);asphalt.metallic=0.2;asphalt.emissive=[2.,0.5,0.];
  let p=MaterialPalette::from([(1,water),(2,asphalt),(3,water)]);
  let cap=ProjectedCapacity{mesh_bytes:8*1024*1024,glb_bytes:8*1024*1024};
  let e=export_mercator_with_materials(&m,[-1.,-1.,6.,3.],[-1.,-1.,6.,3.],0.,cap,&p).unwrap();
  assert_eq!(e.triangles,3);
  let len=u32::from_le_bytes(e.glb[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&e.glb[20..20+len]).unwrap();
  let materials=j["materials"].as_array().unwrap();assert_eq!(materials.len(),3);
  let w=materials.iter().find(|m|m["extras"]["rustmapPbrKind"]=="water").unwrap();
  let near=|v:&Value,n:f64|assert!((v.as_f64().unwrap()-n).abs()<1e-6);
  near(&w["pbrMetallicRoughness"]["roughnessFactor"],0.37);near(&w["extras"]["rustmapPbrNormalStrength"],1.6);near(&w["extras"]["rustmapPbrAo"],0.8);near(&w["extras"]["rustmapWaterShelfMetres"],750.);near(&w["extras"]["rustmapWaterShallowMix"],0.6);
  let a=materials.iter().find(|m|m["extras"]["rustmapPbrKind"]=="asphalt").unwrap();near(&a["pbrMetallicRoughness"]["metallicFactor"],0.2);near(&a["extensions"]["KHR_materials_emissive_strength"]["emissiveStrength"],2.);assert_eq!(a["emissiveFactor"],json!([1.,0.25,0.]));
  let wet=materials.iter().find(|m|m["extras"]["rustmapSyntheticGround"]=="wetland").unwrap();assert_eq!(wet["extras"]["rustmapPbrKind"],"ground");
  assert!(j["extensionsUsed"].as_array().unwrap().contains(&json!("KHR_materials_emissive_strength")));
  assert_eq!(m.triangles().len(),3);
 }

 #[test]fn clips_and_exports_valid_glb(){let mut m=Mesh::default();m.triangle([[-10.,0.,0.],[8.,0.,0.],[0.,12.,4.]],[180,120,0],1,true).unwrap();let a=export(&m,[-5.,-5.,5.,5.],"model.glb").unwrap();assert_eq!(&a.glb[..4],b"glTF");assert_eq!(u32::from_le_bytes(a.glb[8..12].try_into().unwrap())as usize,a.glb.len());assert!(a.triangles>=2);assert_eq!(a.tileset["asset"]["version"],"1.1");assert_eq!(a.tileset["root"]["transform"][12],R);assert!(export(&m,[-1e6,-1e6,1e6,1e6],"model.glb").is_err());}
 #[test]fn flat_road_glb_normals_face_up_without_changing_pickable_geometry(){
  let mut m=Mesh::default();m.road(&[[-40.,0.],[0.,0.],[45.,20.]],8.,[170,120,70],1).unwrap();
  let out=export(&m,[-70.,-70.,70.,70.],"model.glb").unwrap();assert_eq!(out.triangles,20);
  let jlen=u32::from_le_bytes(out.glb[12..16].try_into().unwrap())as usize;
  let j:Value=serde_json::from_slice(&out.glb[20..20+jlen]).unwrap();let bin=&out.glb[28+jlen..];
  let primitives=j["meshes"][0]["primitives"].as_array().unwrap();let mut vertices=0;
  for p in primitives{
   let get=|attr:&str|{let a=&j["accessors"][p["attributes"][attr].as_u64().unwrap()as usize];let v=&j["bufferViews"][a["bufferView"].as_u64().unwrap()as usize];let start=v["byteOffset"].as_u64().unwrap()as usize;let len=v["byteLength"].as_u64().unwrap()as usize;&bin[start..start+len]};
   let pos=get("POSITION");let ns=get("NORMAL");assert_eq!(pos.len(),ns.len());vertices+=pos.len()/12;
   // Local GLB axis Y is up. Angles differ by the real ECEF curvature,
   // but every flat road face (strip and round joint) faces the same sky.
   for n in ns.chunks_exact(12){let y=f32::from_le_bytes(n[4..8].try_into().unwrap());assert!(y>0.999,"road GLB normal faces the wrong side: {y}");}
  }
  assert_eq!(vertices,60);
 }
 #[test]fn drape_layer_order_does_not_move_physical_meshes(){
  use super::super::oblique_raster::Triangle;
  let mut m=Mesh::default();let v=[[0.,0.,4.],[1.,0.,4.],[0.,1.,4.]];
  m.triangle(v,[50;3],9,true).unwrap();
  for order in [1,8]{m.add_draped(Triangle{vertices:v,color:[90;3],order,lit:true,shadow:false}).unwrap()}
  let a=export(&m,[-2.,-2.,2.,2.],"model.glb").unwrap();
  let jlen=u32::from_le_bytes(a.glb[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&a.glb[20..20+jlen]).unwrap();
  let p=j["meshes"][0]["primitives"].as_array().unwrap();assert_eq!(p.len(),3);assert_eq!(a.triangles,3);
  let y=|i:usize|j["accessors"][p[i]["attributes"]["POSITION"].as_u64().unwrap()as usize]["max"][1].as_f64().unwrap();
  assert!((y(0)-4.).abs()<1e-5);assert!((y(1)-y(0)-0.02).abs()<1e-5);assert!((y(2)-y(0)-0.16).abs()<1e-5);
  assert!(j["materials"][0]["extras"].is_null());assert_eq!(j["materials"][2]["extras"]["rustmapDrapeOrder"],8);
  assert_eq!(m.triangles()[0].vertices,v);assert_eq!(m.triangles()[2].vertices,v);
  let bbox=&a.tileset["root"]["boundingVolume"]["box"];assert!((bbox[2].as_f64().unwrap()+bbox[11].as_f64().unwrap()-y(2)).abs()<1e-5);
 }
 #[test]fn imagery_preserves_geometry_and_exports_texture_only_for_ground(){
  use super::super::oblique_imagery::{ImageryBlend,ImageryGrid,ImageryWindow};
  let mut m=Mesh::default();m.set_dem_surface(true);
  m.triangle([[-10.,-10.,0.],[10.,-10.,0.],[0.,10.,0.]],[100;3],0,true).unwrap();
  m.triangle([[-2.,-2.,4.],[2.,-2.,4.],[0.,2.,4.]],[200;3],1,true).unwrap();
  let plain=export(&m,[-10.,-10.,10.,10.],"model.glb").unwrap();
  let grid=ImageryGrid::new(ImageryWindow{bounds:[-10.,-10.,10.,10.],size:2},vec![255;16],80,ImageryBlend::Normal).unwrap();m.set_imagery(grid);
  let textured=export(&m,[-10.,-10.,10.,10.],"model.glb").unwrap();
  assert_eq!(textured.triangles,plain.triangles);assert_eq!(textured.tileset,plain.tileset);
  let n=u32::from_le_bytes(textured.glb[12..16].try_into().unwrap())as usize;
  let j:Value=serde_json::from_slice(&textured.glb[20..20+n]).unwrap();
  assert_eq!(j["images"].as_array().unwrap().len(),1);assert_eq!(j["textures"].as_array().unwrap().len(),1);
  let p=j["meshes"][0]["primitives"].as_array().unwrap();
  assert_eq!(p.iter().filter(|v|!v["attributes"]["TEXCOORD_0"].is_null()).count(),1);
 }
 #[test]fn projected_ground_has_raw_paint_and_uv_without_baked_texture(){
  use super::super::scene_assets::GroundProfile;
  let bounds=[0.,0.,1024.,1024.];let mut mesh=Mesh::default();
  let color=[220,155,90];mesh.triangle([[0.,0.,0.],[1024.,0.,0.],[0.,1024.,0.]],color,1,false).unwrap();mesh.set_ground_profile(0,GroundProfile::Background);
  let cap=ProjectedCapacity{mesh_bytes:8*1024*1024,glb_bytes:8*1024*1024};
  let glb=export_mercator(&mesh,bounds,bounds,0.,cap).unwrap().glb;
  let len=u32::from_le_bytes(glb[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&glb[20..20+len]).unwrap();
  let mat=&j["materials"][0];assert_eq!(mat["extras"]["rustmapProjectedGroundBase"],"vertex-linear");assert_eq!(mat["extras"]["rustmapSyntheticGround"],"unclassified backdrop");assert!(mat["pbrMetallicRoughness"]["baseColorTexture"].is_null());assert!(j["images"].is_null());
  let p=&j["meshes"][0]["primitives"][0];assert!(!p["attributes"]["TEXCOORD_0"].is_null());
  let buffer=&glb[28+len..];let acc=&j["accessors"][p["attributes"]["COLOR_0"].as_u64().unwrap()as usize];let view=&j["bufferViews"][acc["bufferView"].as_u64().unwrap()as usize];let offset=view["byteOffset"].as_u64().unwrap()as usize;
  for i in 0..3{let actual=f32::from_le_bytes(buffer[offset+i*4..offset+(i+1)*4].try_into().unwrap());assert!((actual-linear(color[i])).abs()<1e-6);}
  // Ordinary Live3D still has the baked class texture; its contract is not changed.
  let live=export(&mesh,bounds,"model.glb").unwrap().glb;let n=u32::from_le_bytes(live[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&live[20..20+n]).unwrap();assert_eq!(j["images"].as_array().unwrap().len(),1);assert!(!j["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"].is_null());
 }
 #[test]fn universal_canopy_live_texture_and_gutter_match(){
  let bounds=[0.,0.,1024.,1024.];let mut mesh=Mesh::default();super::super::scene_assets::paint_canopy_surface(&[[0.,0.],[1024.,0.],[0.,1024.]],[55,95,58],1,&mut mesh).unwrap();
  let glb=export(&mesh,bounds,"model.glb").unwrap().glb;let n=u32::from_le_bytes(glb[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&glb[20..20+n]).unwrap();
  assert_eq!(j["images"].as_array().unwrap().len(),1);assert!(!j["extras"]["forestCanopy"].is_null());assert!(!j["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"].is_null());
  let a=image::load_from_memory(&canopy_texture(bounds).unwrap()).unwrap().to_rgb8();let b=image::load_from_memory(&canopy_texture([1024.,0.,2048.,1024.]).unwrap()).unwrap().to_rgb8();
  for y in 0..258{assert_eq!(a.get_pixel(256,y),b.get_pixel(0,y));assert_eq!(a.get_pixel(257,y),b.get_pixel(1,y));}
 }
 #[test]fn solid_crowns_and_opaque_roofs_export_separate_semantic_primitives(){
  use super::super::{oblique_raster::FoliageFace,building_material::{BuildingMaterial,MaterialSurface,NightEmission}};
  let mut m=Mesh::default();let v=[[0.,0.,4.],[1.,0.,4.],[0.,1.,4.]];
  m.triangle(v,[70,80,40],1,true).unwrap();m.set_foliage_face(0,FoliageFace::SolidEvergreen);
  m.triangle(v,[70,80,40],1,true).unwrap();
  m.roof_triangle(v,[120,80,60],1).unwrap();
  m.roof_triangle(v,[100,120,140],1).unwrap();
  m.set_material_surface(3,Some(MaterialSurface{kind:BuildingMaterial::Glass,uv:[[0.;2];3],repeat_m:4.,strength:1.,night_emission:NightEmission::Off}));
  let out=export(&m,[-2.,-2.,2.,2.],"model.glb").unwrap();assert_eq!(out.triangles,4);
  let n=u32::from_le_bytes(out.glb[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&out.glb[20..20+n]).unwrap();
  let labels=j["materials"].as_array().unwrap().iter().filter_map(|m|m["extras"]["rustmapSeasonSurface"].as_str()).collect::<std::collections::BTreeSet<_>>();
  assert_eq!(labels,std::collections::BTreeSet::from(["evergreen","roof"]));
  assert_eq!(j["meshes"][0]["primitives"].as_array().unwrap().len(),4);
  assert_eq!(m.triangles().iter().map(|t|t.vertices).collect::<Vec<_>>(),vec![v;4]);
 }
 #[test]fn leaf_cards_export_mask_texture_and_clipped_uv(){
  use super::super::oblique_raster::Triangle;
  let mut m=Mesh::default();let v=[[-10.,0.,1.],[10.,0.,1.],[0.,0.,15.]];
  m.add_foliage(Triangle{vertices:v,color:[220;3],order:1,lit:true,shadow:false},[[0.,1.],[1.,1.],[0.5,0.]]).unwrap();
  let exported=export(&m,[-5.,-5.,5.,5.],"model.glb").unwrap();assert!(exported.triangles>=2);
  let n=u32::from_le_bytes(exported.glb[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&exported.glb[20..20+n]).unwrap();
  assert_eq!(j["materials"][0]["alphaMode"],"MASK");assert!((j["materials"][0]["alphaCutoff"].as_f64().unwrap()-0.45).abs()<0.00001);
  assert_eq!(j["images"].as_array().unwrap().len(),1);assert!(!j["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"].is_null());
  // Midpoint on clipped vertical triangle; no XY area needed.
  assert_eq!(clipped_uv([-5.,0.,1.],v,[[0.,1.],[1.,1.],[0.5,0.]]),[0.25,1.]);
 }
 #[test]fn shared_photoscan_maps_have_valid_channels_uv_and_imagery_precedence(){
  use super::super::{building_material::{BuildingMaterial,MaterialSurface},oblique_imagery::{ImageryBlend,ImageryGrid,ImageryWindow}};
  let mut m=Mesh::default();let v=[[-10.,0.,1.],[10.,0.,1.],[0.,0.,15.]];let uv=[[0.,0.],[2.,0.],[1.,2.]];
  for kind in [BuildingMaterial::Concrete,BuildingMaterial::Stone]{
   m.triangle(v,[80,90,100],1,true).unwrap();m.set_material_surface(m.triangles().len()-1,Some(MaterialSurface{kind,uv,repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off}));
  }
  m.roof_triangle([[-2.,-2.,4.],[2.,-2.,4.],[0.,2.,4.]],[200;3],2).unwrap();
  m.set_material_surface(2,Some(MaterialSurface{kind:BuildingMaterial::Tiles,uv,repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off}));
  m.set_dem_surface(true);m.set_imagery(ImageryGrid::new(ImageryWindow{bounds:[-5.,-5.,5.,5.],size:2},vec![255;16],100,ImageryBlend::Normal).unwrap());m.set_imagery_roofs(true);
  let exported=export(&m,[-5.,-5.,5.,5.],"model.glb").unwrap();let n=u32::from_le_bytes(exported.glb[12..16].try_into().unwrap())as usize;
  let j:Value=serde_json::from_slice(&exported.glb[20..20+n]).unwrap();
  assert_eq!(j["extras"]["buildingMaterials"]["textureSets"],1);assert_eq!(j["images"].as_array().unwrap().len(),4);
  let materials=j["materials"].as_array().unwrap();
  let photo:Vec<_>=materials.iter().filter(|v|!v["normalTexture"].is_null()).collect();assert_eq!(photo.len(),2);assert_eq!(photo[0]["normalTexture"],photo[1]["normalTexture"]);
  let tex=photo[0]["occlusionTexture"]["index"].as_u64().unwrap()as usize;
  assert_eq!(photo[0]["pbrMetallicRoughness"]["metallicRoughnessTexture"]["index"],tex);
  let image=&j["images"][tex];let view=&j["bufferViews"][image["bufferView"].as_u64().unwrap()as usize];
  let off=28+n+view["byteOffset"].as_u64().unwrap()as usize;let length=view["byteLength"].as_u64().unwrap()as usize;
  let orm=image::load_from_memory(&exported.glb[off..off+length]).unwrap().to_rgb8();assert!(orm.pixels().all(|p|p[2]==0));assert!(orm.pixels().any(|p|p[0]!=p[1]));
  for primitive in j["meshes"][0]["primitives"].as_array().unwrap(){
   let a=&j["accessors"][primitive["attributes"]["TEXCOORD_0"].as_u64().unwrap()as usize];assert_eq!(a["count"],j["accessors"][primitive["attributes"]["POSITION"].as_u64().unwrap()as usize]["count"]);
  }
  assert_eq!(clipped_uv([-5.,0.,1.],v,uv),[0.5,0.]);
 }
 #[test]fn height_in_metres_at_latitude(){let y=R*(45f64.to_radians().tan().asinh());let f=Frame::new([-10.,y-10.,10.,y+10.]);let p=f.point([0.,y,100./45f64.to_radians().cos()]);assert!((p[1]-100.).abs()<1e-6);assert!(p[0].abs()<1e-6&&p[2].abs()<1e-6);}
}
