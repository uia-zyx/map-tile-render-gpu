//! Built-in, licensed mesh library and deterministic, bounded placement.
//! No URLs or filesystem paths are accepted from a project. Assets describe
//! illustrative models, not measured object appearance or actual forest inventory.
use std::{collections::HashSet,sync::OnceLock};
use serde::{Deserialize,Serialize};
use super::oblique_raster::{self as r,Mesh,Triangle};
const MAX_CANDIDATES:usize=16_384;
const MAX_INSTANCES:usize=3500;
const MAX_RING_WORK:usize=4_000_000;
#[derive(Clone,Copy,Debug,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum Asset { ForestMix, Oak, Pine, Broadleaf, Bush, Grass, MeadowMix, HouseA, HouseB, Sedan, Van, Streetlight }
impl Asset {
 pub fn vegetation(self)->bool{matches!(self,Self::ForestMix|Self::Oak|Self::Pine|Self::Broadleaf|Self::Bush|Self::Grass|Self::MeadowMix)}
 fn tree(self)->bool{matches!(self,Self::ForestMix|Self::Oak|Self::Pine|Self::Broadleaf)}
 fn model(self,hash:u64)->&'static str{match self{
  Self::ForestMix=>["oak","pine","broadleaf"][(hash%3) as usize],
  Self::MeadowMix=>["grass","grass_leaves","bush"][(hash%3) as usize],
  Self::Oak=>"oak",Self::Pine=>"pine",Self::Broadleaf=>"broadleaf",Self::Bush=>"bush",Self::Grass=>"grass",
  Self::HouseA=>"house_a",Self::HouseB=>"house_b",Self::Sedan=>"sedan",Self::Van=>"van",Self::Streetlight=>"streetlight",
 }}
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum Placement { #[default] Points, Scatter }
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(default,deny_unknown_fields)]
pub struct AssetPlacement {
 pub asset:Asset,pub placement:Placement,
 /// EPSG:3857 lattice spacing; actual ground distance shrinks with latitude.
 pub spacing_m:f64,
 /// Explicit illustrative model height; physical metres above the ground.
 pub height_m:f64,pub seed:u32,pub min_zoom:u8,pub detail_zoom:u8,
}
impl Default for AssetPlacement {
 fn default()->Self {Self{asset:Asset::ForestMix,placement:Placement::Scatter,spacing_m:12.,height_m:10.,seed:1,min_zoom:15,detail_zoom:20}}
}
impl AssetPlacement{
 pub fn validate(&self)->anyhow::Result<()>{
  anyhow::ensure!(self.spacing_m.is_finite()&&(2.0..=200.).contains(&self.spacing_m)&&self.height_m.is_finite()&&(0.1..=100.).contains(&self.height_m),"invalid 3D asset spacing/height");
  anyhow::ensure!((10..=22).contains(&self.min_zoom)&&(self.min_zoom..=22).contains(&self.detail_zoom),"invalid 3D asset zoom range");
  anyhow::ensure!(self.placement!=Placement::Scatter||self.asset.vegetation(),"only illustrative vegetation may scatter over polygons; houses/vehicles/lights require explicit point sources");
  Ok(())
 }
}
#[derive(Deserialize)]
struct Model{ id:String, vertices:Vec<[i16;3]>,faces:Vec<[u16;4]>,colors:Vec<[u8;3]> }
static MODELS:OnceLock<Vec<Model>>=OnceLock::new();
fn models()->&'static [Model]{MODELS.get_or_init(||[include_str!("scene_assets/oak.json"),include_str!("scene_assets/pine.json"),include_str!("scene_assets/broadleaf.json"),include_str!("scene_assets/bush.json"),include_str!("scene_assets/grass.json"),include_str!("scene_assets/grass_leaves.json"),include_str!("scene_assets/house_a.json"),include_str!("scene_assets/house_b.json"),include_str!("scene_assets/sedan.json"),include_str!("scene_assets/van.json"),include_str!("scene_assets/streetlight.json")].iter().map(|s|serde_json::from_str(s).expect("validated built-in asset registry")).collect())}
fn model(id:&str)->&'static Model{models().iter().find(|m|m.id==id).expect("known built-in asset")}
fn mix(mut x:u64)->u64{x^=x>>30;x=x.wrapping_mul(0xbf58476d1ce4e5b9);x^=x>>27;x=x.wrapping_mul(0x94d049bb133111eb);x^(x>>31)}
/// Actual CC0 photographed leaf diffuse/alpha derivative. The provenance
/// manifest pins the original provider maps and derivative SHA-256.
pub const LEAF_ALPHA_CUTOFF:f32=0.45;
pub fn leaf_texture_png()->&'static [u8]{include_bytes!("scene_assets/leaf_cutout.png")}
pub fn leaf_texture()->&'static image::RgbaImage{&leaf_texture_mips()[0]}
/// Premultiplied downsampling followed by bounded, per-atlas-cell opacity
/// coverage normalization. Preserve transparent gaps in minified cards rather
/// than generating opaque black fringes or losing every leaf at distance.
pub fn leaf_texture_mips()->&'static [image::RgbaImage]{
 static MIPS:OnceLock<Vec<image::RgbaImage>>=OnceLock::new();
 MIPS.get_or_init(||{
  let base=image::load_from_memory_with_format(leaf_texture_png(),image::ImageFormat::Png).expect("validated embedded CC0 leaf atlas").into_rgba8();
  assert_eq!(base.dimensions(),(512,512));
  let cutoff=(LEAF_ALPHA_CUTOFF*255.).ceil()as u8;
  let coverage:Vec<f32>=(0..4).map(|k|{
    let a=(k%2)*256;let b=(k/2)*256;
    let mut count=0u32;for y in b..b+256{for x in a..a+256{if base.get_pixel(x,y)[3]>=cutoff{count+=1}}}
    count as f32/(256.*256.)
  }).collect();
  let mut raw=base.clone();let mut chain=vec![base];
  while raw.width()>8{
   let n=raw.width()/2;let mut next=image::RgbaImage::new(n,n);
   for y in 0..n{for x in 0..n{
    let mut alpha=0u32;let mut premul=[0u32;3];
    for dy in 0..2{for dx in 0..2{let p=raw.get_pixel(x*2+dx,y*2+dy);let a=u32::from(p[3]);alpha+=a;for c in 0..3{premul[c]+=u32::from(p[c])*a;}}}
    next.put_pixel(x,y,image::Rgba(if alpha==0{[0;4]}else{[(premul[0]/alpha)as u8,(premul[1]/alpha)as u8,(premul[2]/alpha)as u8,((alpha+2)/4)as u8]}));
   }}
   raw=next.clone();
   // Only the adjusted output is uploaded/used; next unscaled mip uses raw.
   let half=n/2;
   for k in 0..4{
    let x0=(k%2)*half;let y0=(k/2)*half;
    let mut values=Vec::with_capacity((half*half)as usize);
    for y in y0..y0+half{for x in x0..x0+half{values.push(next.get_pixel(x,y)[3]);}}
    values.sort_unstable_by(|a,b|b.cmp(a));let wanted=(coverage[k as usize]*values.len()as f32).round()as usize;
    if wanted==0||wanted>values.len(){continue}
    let boundary=values[wanted-1];if boundary==0{continue}
    let scale=(f32::from(cutoff)/f32::from(boundary)).clamp(0.65,2.5);
    for y in y0..y0+half{for x in x0..x0+half{let p=next.get_pixel_mut(x,y);p[3]=(f32::from(p[3])*scale).round().clamp(0.,255.)as u8;}}
   }
   chain.push(next);
  }
  chain
 })
}
pub fn leaf_sample(uv:[f32;2],level:usize)->[f32;4]{
 let mips=leaf_texture_mips();let im=&mips[level.min(mips.len()-1)];let n=im.width()as usize;
 let x=(uv[0].clamp(0.,1.)*n as f32-0.5).clamp(0.,(n-1)as f32);let y=(uv[1].clamp(0.,1.)*n as f32-0.5).clamp(0.,(n-1)as f32);
 let i=x.floor()as usize;let j=y.floor()as usize;let fx=x-i as f32;let fy=y-j as f32;
 let mut pre=[0.;3];let mut alpha=0.;
 for (u,v,w) in [(i,j,(1.-fx)*(1.-fy)),((i+1).min(n-1),j,fx*(1.-fy)),(i,(j+1).min(n-1),(1.-fx)*fy),((i+1).min(n-1),(j+1).min(n-1),fx*fy)]{
  let p=im.get_pixel(u as u32,v as u32);let a=w*f32::from(p[3])/255.;alpha+=a;
  for c in 0..3{pre[c]+=a*f32::from(p[c])/255.}
 }
 if alpha<=1e-8{[0.;4]}else{[pre[0]/alpha,pre[1]/alpha,pre[2]/alpha,alpha]}
}
/// Common projected UV derivative and interpolation functions for both the
/// native color raster and secondary CPU camera/light depth passes.
pub fn leaf_mip_for_projection(v:[[f64;2];3],uv:[[f32;2];3])->usize{
 let [a,b,c]=v;let area=(b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0]);if area.abs()<1e-12{return 0}
 let dx:[f64;2]=std::array::from_fn(|i|((f64::from(uv[1][i])-f64::from(uv[0][i]))*(c[1]-a[1])-(f64::from(uv[2][i])-f64::from(uv[0][i]))*(b[1]-a[1]))/area);
 let dy:[f64;2]=std::array::from_fn(|i|((b[0]-a[0])*(f64::from(uv[2][i])-f64::from(uv[0][i]))-(c[0]-a[0])*(f64::from(uv[1][i])-f64::from(uv[0][i])))/area);
 let rho=512.*dx[0].hypot(dx[1]).max(dy[0].hypot(dy[1]));
 rho.max(1.).log2().floor().clamp(0.,6.)as usize
}
pub fn leaf_uv_at(uv:[[f32;2];3],w:[f64;3])->[f32;2]{std::array::from_fn(|i|(w[0]*f64::from(uv[0][i])+w[1]*f64::from(uv[1][i])+w[2]*f64::from(uv[2][i]))as f32)}
fn cell_hash(x:i64,y:i64,seed:u32)->u64{mix((x as u64).wrapping_mul(0x9e3779b97f4a7c15)^(y as u64).rotate_left(29)^u64::from(seed))}
fn unit(x:u64)->f64{(x>>11) as f64/(1u64<<53) as f64}
fn in_ring(p:[f64;2],ring:&[[f64;2]])->bool{
 if ring.len()<3{return false}
 let mut inside=false;let mut a=ring[ring.len()-1];
 for &b in ring{
  if (a[1]>p[1])!=(b[1]>p[1])&&p[0]<(b[0]-a[0])*(p[1]-a[1])/(b[1]-a[1])+a[0]{inside=!inside;}
  a=b;
 }inside
}
pub fn inside_polygon(p:[f64;2],rings:&[Vec<[f64;2]>])->bool{rings.first().is_some_and(|r|in_ring(p,r))&&!rings.iter().skip(1).any(|r|in_ring(p,r))}
pub fn effective_spacing(opts:&AssetPlacement,z:u8)->f64{opts.spacing_m.max(r::metres_per_pixel(z)*10.)}
fn cluster_slots(asset:Asset,z:u8,density:f64)->u8{
 if z<18{return 1}
 match asset{
  // Two independently clipped siblings give fuller illustrative woodland
  // without tripling shadow casters in oblique high-pitch view.
  Asset::ForestMix=>if density>=0.85{2}else{1},
  _=>1,
 }
}

/// A synthetic whole-canopy reflectance field. Actual individual crown
/// positions below the pixel footprint are not observed by OSM. The exact
/// source polygon (including holes) provides coverage, while a continuous
/// world-space multiscale field supplies rounded light/dark canopy clusters.
/// Fixed metric scales retain geographic phase between adjacent tiles and
/// zooms; footprint attenuation prevents detail finer than a sample aliasing.
const CANOPY_SCALES:[f64;8]=[8.,32.,128.,512.,2048.,8192.,32768.,131072.];
fn canopy_lattice(x:i32,y:i32)->f64{
 let mut h=(x as u32).wrapping_mul(1664525).wrapping_add((y as u32).wrapping_mul(1013904223)).wrapping_add(374761393);
 h=(h^(h>>13)).wrapping_mul(1274126177);h^=h>>16;f64::from(h&65535)/32767.5-1.
}
fn smooth(lo:f64,hi:f64,v:f64)->f64{let t=((v-lo)/(hi-lo)).clamp(0.,1.);t*t*(3.-2.*t)}
fn canopy_octave(x:f64,y:f64,step:f64,i:usize)->[f64;3]{
 let qx=x/step+(i as f64*0.371).fract();let qy=y/step+(i as f64*0.613).fract();
 let ix=qx.floor() as i32+i as i32*7919;let iy=qy.floor() as i32+i as i32*104729;
 let fx=qx-qx.floor();let fy=qy-qy.floor();let u=fx*fx*(3.-2.*fx);let v=fy*fy*(3.-2.*fy);
 let a=canopy_lattice(ix,iy);let b=canopy_lattice(ix+1,iy);let c=canopy_lattice(ix,iy+1);let d=canopy_lattice(ix+1,iy+1);
 let ab=a+(b-a)*u;let cd=c+(d-c)*u;
 [ab+(cd-ab)*v,((b-a)+(d-c-b+a)*v)*6.*fx*(1.-fx),(cd-ab)*6.*fy*(1.-fy)]
}
/// sRGB reflectance multipliers. This is procedural optical appearance,
/// not a measured canopy height, tree count, NDVI or species observation.
/// Keep in sync with canopy_reflectance() in oblique_pbr.wgsl.
pub fn canopy_reflectance(x:f64,y:f64,footprint:f64)->[f64;3]{
 let m=footprint.max(0.05);let strength=0.36+0.64*smooth(0.35,2.4,m);
 let mut n=0.;let mut grad=0.;let mut sum=0.;
 for (i,step) in CANOPY_SCALES.iter().copied().enumerate(){
  let alias=1.-smooth(0.15,0.5,m/step);if alias<=0.{continue}
  let age=(step/(m*4.)).log2();let weight=alias/(1.+0.7*age*age);
  let v=canopy_octave(x,y,step,i);n+=v[0]*weight;grad+=(v[1]*0.55-v[2]*0.45)*weight;sum+=weight;
 }
 if sum<=0.{return [1.;3]}
 n/=sum;grad=(grad/sum).clamp(-1.,1.);
 // Soft rounded clump highlights and subdued inter-crown shadows. No
 // grid-cell constant shade or separate synthetic geometry fragments.
 let lighting=(0.76+0.50*smooth(-0.45,0.45,n)+0.13*grad).clamp(0.58,1.42);
 let channels=[lighting*(0.96+0.10*n),lighting*(1.025-0.04*n),lighting*(0.93+0.08*n)];
 channels.map(|v|1.+(v-1.)*strength)
}
/// Synthetic optical reflectance categories on original mapped polygons.
#[repr(u8)]
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,PartialOrd,Ord)]
pub enum GroundProfile{#[default] None=0,Forest=1,Grass=2,Scrub=3,Sand=4,Mineral=5,Cropland=6,BareSoil=7,Wetland=8,Background=9,Settlement=10}
impl GroundProfile{
 pub fn label(self)->&'static str{match self{Self::None=>"none",Self::Forest=>"forest",Self::Grass=>"grass/meadow",Self::Scrub=>"scrub/heath",Self::Sand=>"sand/beach",Self::Mineral=>"bare rock/scree",Self::Cropland=>"agricultural land",Self::BareSoil=>"bare soil",Self::Wetland=>"wetland",Self::Background=>"unclassified backdrop",Self::Settlement=>"settlement ground"}}
 pub fn mapped(category:Option<&str>,natural:Option<&str>,landuse:Option<&str>)->Self{Self::mapped_with_surface(category,natural,landuse,None)}
 pub fn mapped_with_surface(category:Option<&str>,natural:Option<&str>,landuse:Option<&str>,surface:Option<&str>)->Self{
  // Preserve explicit water, glacier and forest tags over inconsistent
  // redundant categories. Wetland is a distinct mapped class, not open water.
  if matches!(natural,Some("wood"|"water"|"bay"|"glacier"))||matches!(landuse,Some("forest"|"reservoir"|"basin")){return Self::None}
  if natural==Some("wetland")||category==Some("wetland"){return Self::Wetland}
  let classify=|tag|match tag{
   Some("grassland"|"grass"|"meadow"|"recreation_ground"|"park"|"garden"|"golf_course"|"village_green")=>Self::Grass,
   Some("scrub"|"heath"|"shrubbery")=>Self::Scrub,
   Some("sand"|"beach"|"dune")=>Self::Sand,
   Some("bare_rock"|"scree"|"shingle"|"quarry"|"rock")=>Self::Mineral,
   Some("farmland"|"orchard"|"vineyard"|"plant_nursery"|"allotments")=>Self::Cropland,
   Some("bare_earth"|"earth"|"dirt"|"ground"|"soil"|"mud"|"construction")=>Self::BareSoil,
   Some("residential"|"industrial"|"commercial"|"retail"|"railway"|"brownfield"|"garages")=>Self::Settlement,
   _=>Self::None,
  };
  [classify(natural),classify(surface),classify(landuse),classify(category)].into_iter().find(|p|*p!=Self::None).unwrap_or_default()
 }
}
/// Subtle class-specific procedural albedo, never a measured crop boundary,
/// dune, rock elevation, shrub location, or vegetation index. Fixed global
/// scales attenuate below the image footprint; no per-tile random seed.
pub fn ground_reflectance(profile:GroundProfile,x:f64,y:f64,footprint:f64)->[f64;3]{
 if profile==GroundProfile::None{return [1.;3]}
 if profile==GroundProfile::Forest{return canopy_reflectance(x,y,footprint)}
 let m=footprint.max(0.05);let mut n=0.;let mut grad=0.;let mut sum=0.;
 for(i,step)in CANOPY_SCALES.iter().copied().enumerate(){
  let alias=1.-smooth(0.15,0.5,m/step);if alias<=0.{continue}
  let age=(step/(m*4.)).log2();let weight=alias/(1.+0.7*age*age);
  let v=canopy_octave(x,y,step,i+(profile as usize)*11);
  n+=v[0]*weight;grad+=(v[1]*0.55-v[2]*0.45)*weight;sum+=weight;
 }
 if sum<=0.{return [1.;3]}
 n/=sum;grad=(grad/sum).clamp(-1.,1.);
 // Modulate the authored earth colour, never invent surveyed crops,
 // boundaries, row direction or individual plants. The variation is
 // continuous and footprint-filtered, just like the mapped canopy.
 if profile==GroundProfile::Cropland{
  let light=0.96+0.23*n+0.035*grad;
  return [light*(0.94+0.07*n),light*(1.05+0.04*n),light*(0.80+0.09*n)].map(|v|v.clamp(0.65,1.35));
 }
 // Distinguish mapped surface classes with optical albedo, not inferred
 // observed moisture, actual dark soil, or a cadastral soil map.
 if profile==GroundProfile::BareSoil{
  let light=0.76+0.40*smooth(-0.65,0.55,n)+0.08*grad;
  return [light*(1.02+0.10*n),light*(0.90+0.06*n),light*(0.77+0.09*n)].map(|v|v.clamp(0.45,1.35));
 }
 if profile==GroundProfile::Wetland{
  let light=0.69+0.30*smooth(-0.55,0.55,n)+0.06*grad;
  return [light*0.88,light*1.03,light*0.84].map(|v|v.clamp(0.45,1.35));
 }
 let (lighting,chroma)=match profile{
  GroundProfile::Grass=>(1.+0.21*n+0.045*grad,[0.055,-0.018,0.04]),
  GroundProfile::Scrub=>(0.91+0.27*smooth(-0.45,0.45,n)+0.085*grad,[0.065,-0.024,0.06]),
  GroundProfile::Sand=>(1.+0.12*n+0.025*grad,[0.028,0.008,-0.035]),
  GroundProfile::Mineral=>(1.+0.30*n+0.065*grad,[0.018,0.0,-0.025]),
  GroundProfile::Background=>(0.95+0.25*n+0.045*grad,[0.035,0.015,-0.025]),
  GroundProfile::Settlement=>(0.91+0.24*n+0.04*grad,[0.025,0.0,-0.025]),
  _=>unreachable!()
 };
 std::array::from_fn(|i|(lighting*(1.+chroma[i]*n)).clamp(0.65,1.35))
}
pub fn shade_ground(profile:GroundProfile,base:[u8;3],x:f64,y:f64,footprint:f64)->[u8;3]{
 if profile==GroundProfile::None{return base}
 if profile==GroundProfile::Forest{return shade_canopy(base,x,y,footprint)}
 let f=ground_reflectance(profile,x,y,footprint);
 std::array::from_fn(|i|(f64::from(base[i])*f[i]).round().clamp(0.,255.)as u8)
}
pub fn shade_canopy(base:[u8;3],x:f64,y:f64,footprint:f64)->[u8;3]{
 let factor=canopy_reflectance(x,y,footprint);std::array::from_fn(|i|(f64::from(base[i])*factor[i]).round().clamp(0.,255.)as u8)
}
/// Mark the original polygon triangles; the renderer shades only these
/// faces. No secondary tessellation and no per-forest texture work budget.
pub(super) fn paint_canopy_surface(tri:&[[f64;2]],base:[u8;3],order:u32,mesh:&mut Mesh)->anyhow::Result<()>{
 for p in tri.chunks_exact(3){mesh.triangle([[p[0][0],p[0][1],0.],[p[1][0],p[1][1],0.],[p[2][0],p[2][1],0.]],base,order,false)?;mesh.set_canopy_surface(mesh.triangles().len()-1,true);}
 Ok(())
}

/// Tight query window for model placements, rather than maximum 300m building
/// padding: camera shift (<=tan 60°), cast-shadow displacement, model width.
pub fn asset_pad(opts:&AssetPlacement,z:u8,northing:f64)->f64{
 let scale=r::mercator_height(opts.height_m*1.3,northing.abs()+20_000.);
 (scale*4./r::metres_per_pixel(z)+12.).max(16.)
}
#[derive(Default)]
pub struct PlacementBudget{seen:HashSet<(i64,i64,u8)>,candidates:usize,pub instances:usize}
impl PlacementBudget{
 pub fn point(&mut self,opts:&AssetPlacement,p:[f64;2],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh)->anyhow::Result<bool>{
   self.point_grounded(opts,p,z,order,tint,mesh,None)
 }
 pub fn point_grounded(&mut self,opts:&AssetPlacement,p:[f64;2],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh,ground:Option<&dyn Fn([f64;2])->Option<f64>>)->anyhow::Result<bool>{
   self.point_grounded_heading(opts,p,z,order,tint,mesh,ground,None)
 }
 pub fn point_grounded_heading(&mut self,opts:&AssetPlacement,p:[f64;2],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh,ground:Option<&dyn Fn([f64;2])->Option<f64>>,heading:Option<f64>)->anyhow::Result<bool>{
   if z<opts.min_zoom{return Ok(false)}
   let elevation=match ground{Some(sample)=>match sample(p).filter(|e|e.is_finite()){Some(e)=>e,None=>return Ok(false)},None=>0.};
   let hash=cell_hash((p[0]*100.).round() as i64,(p[1]*100.).round() as i64,opts.seed);
   self.instances+=1;anyhow::ensure!(self.instances as u64<=mesh.scaled_raster_work_limit(MAX_INSTANCES as u64),"3D model instance work exceeds admitted mesh capacity");
   emit(opts,p,z,order,hash,tint,mesh,false,elevation,ground.is_some(),heading)?;Ok(true)
 }
 pub fn scatter(&mut self,opts:&AssetPlacement,rings:&[Vec<[f64;2]>],bbox:[f64;4],source_bounds:[f64;4],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh)->anyhow::Result<usize>{
  self.scatter_grounded(opts,rings,bbox,source_bounds,z,order,tint,mesh,None)
 }
 pub fn scatter_grounded(&mut self,opts:&AssetPlacement,rings:&[Vec<[f64;2]>],bbox:[f64;4],source_bounds:[f64;4],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh,ground:Option<&dyn Fn([f64;2])->Option<f64>>)->anyhow::Result<usize>{
  self.scatter_grounded_filtered(opts,rings,bbox,source_bounds,z,order,tint,mesh,ground,None)
 }
 pub fn scatter_grounded_filtered(&mut self,opts:&AssetPlacement,rings:&[Vec<[f64;2]>],bbox:[f64;4],source_bounds:[f64;4],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh,ground:Option<&dyn Fn([f64;2])->Option<f64>>,visible:Option<&dyn Fn([f64;2],f64)->bool>)->anyhow::Result<usize>{
  if z<opts.min_zoom||rings.is_empty(){return Ok(0)}
  let step=effective_spacing(opts,z);
  let minx=bbox[0].max(source_bounds[0]);let miny=bbox[1].max(source_bounds[1]);
  let maxx=bbox[2].min(source_bounds[2]);let maxy=bbox[3].min(source_bounds[3]);
  if minx>=maxx||miny>=maxy{return Ok(0)}
  let x0=(minx/step).floor() as i64;let x1=(maxx/step).floor() as i64;
  let y0=(miny/step).floor() as i64;let y1=(maxy/step).floor() as i64;
  let n=((x1-x0+1) as usize).saturating_mul((y1-y0+1) as usize);
  let cell_y0=y0 as f64*step+0.5*step;let cell_y1=y1 as f64*step+0.5*step;
  let nearest_equator=if cell_y0<=0.&&cell_y1>=0.{0.}else{cell_y0.abs().min(cell_y1.abs())};
  let max_density=step/r::mercator_height(opts.height_m,nearest_equator);
  let max_slots=usize::from(cluster_slots(opts.asset,z,max_density));
  let candidate_slots=n.saturating_mul(max_slots);self.candidates=self.candidates.saturating_add(candidate_slots);
  anyhow::ensure!(self.candidates as u64<=mesh.scaled_raster_work_limit(MAX_CANDIDATES as u64)&&candidate_slots.saturating_mul(rings.iter().map(Vec::len).sum::<usize>()) as u64<=mesh.scaled_raster_work_limit(MAX_RING_WORK as u64),"3D vegetation placement budget; zoom in");
  let mut count=0;
  for y in y0..=y1{for x in x0..=x1{
   let hash=cell_hash(x,y,opts.seed);
   // Mixed forest denotes illustrative patch density, not surveyed
   // individual trees. Subcell locations, count and species depend only on
   // the global cell, latitude, zoom and seed, never traversal or tile bounds.
   let height=r::mercator_height(opts.height_m,(y as f64+0.5)*step);
   let density=step/height;
   let slots=cluster_slots(opts.asset,z,density);
   let seed_x=unit(hash);let seed_y=unit(mix(hash));
   for slot in 0..slots{
    let (u,v)=match slot{0=>(seed_x,seed_y),1=>((seed_x+0.5).fract(),(seed_y+0.35).fract()),_=>((seed_x+0.33).fract(),(seed_y+0.70).fract())};
    let p=[(x as f64+0.12+u*0.76)*step,(y as f64+0.12+v*0.76)*step];
    // Test every sibling independently: a parent outside the query,
    // polygon or a hole cannot suppress a valid child in another tile.
    if p[0]<minx||p[0]>maxx||p[1]<miny||p[1]>maxy||!inside_polygon(p,rings)||self.seen.contains(&(x,y,slot)){continue}
    let elevation=match ground{Some(sample)=>match sample(p).filter(|e|e.is_finite()){Some(e)=>e,None=>continue},None=>0.};
    if visible.is_some_and(|f|!f(p,elevation)){continue}
    self.seen.insert((x,y,slot));
    self.instances+=1;anyhow::ensure!(self.instances as u64<=mesh.scaled_raster_work_limit(MAX_INSTANCES as u64),"3D vegetation instance work exceeds admitted mesh capacity");
    let variant=if slot==0{hash}else{mix(hash^(u64::from(slot).wrapping_mul(0x9e3779b97f4a7c15)))};
    emit(opts,p,z,order,variant,tint,mesh,true,elevation,ground.is_some(),None)?;count+=1;
   }
  }}Ok(count)
 }
}
/// Procedural original canopy. A closed continuous shell (shared ring
/// vertices) avoids disconnected floating spheres and gives a coherent roof
/// silhouette from nadir. Mild correlated lobes and species proportions are
/// seeded per global placement; no photographic textures or real tree claims.
fn natural_foliage(id:&str,p:[f64;2],elevation:f64,h:f64,hash:u64,detail:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh)->anyhow::Result<()>{natural_foliage_scaled(id,p,elevation,h,hash,detail,order,tint,mesh,1.)}
fn natural_foliage_scaled(id:&str,p:[f64;2],elevation:f64,h:f64,hash:u64,detail:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh,crown_scale:f64)->anyhow::Result<()>{
 let rand=|key:u64|unit(mix(hash^key));
 let tone=|base:[u8;3],factor:f64|{
  let c=if let Some(t)=tint{std::array::from_fn(|i|((u16::from(base[i])+u16::from(t[i]))/2)as u8)}else{base};
  c.map(|v|(f64::from(v)*factor).round().clamp(0.,255.)as u8)
 };
 let phase=rand(0x8be4)*std::f64::consts::TAU;
 let foliage_start=mesh.triangles().len();
 if matches!(id,"grass"|"grass_leaves"){
  let n=if detail>=1{9}else{5};
  let grass_base=if rand(0x8879)<0.48{[65,94,37]}else{[97,119,57]};
  for i in 0..n{let k=i as u64;let a=phase+std::f64::consts::TAU*i as f64/n as f64;let (sn,cs)=a.sin_cos();
   let rad=h*(0.10+rand(0x9910+k)*0.61);let ww=h*(0.055+rand(0x3140+k)*0.065);
   let base=[p[0]+rad*cs,p[1]+rad*sn,elevation];
   let tip=[base[0]+h*0.45*cs,base[1]+h*0.45*sn,elevation+h*(0.48+0.52*rand(0x3870+k))];
   mesh.triangle([[base[0]-ww*sn,base[1]+ww*cs,base[2]],[base[0]+ww*sn,base[1]-ww*cs,base[2]],tip],tone(grass_base,0.84+0.28*rand(0x80e0+k)),order,true)?;
  }mesh.mark_solid_vegetation_from(foliage_start,r::FoliageFace::SolidGrass);return Ok(())
 }
 let (base,radius,levels)=match id{
  "pine"=>([42,76,45],0.27_f64,[(0.25,0.70),(0.43,1.0),(0.73,0.48)]),
  "broadleaf"=>([68,99,47],0.46,[(0.28,0.52),(0.58,1.0),(0.82,0.72)]),
  "bush"=>([76,101,47],0.80,[(0.10,0.60),(0.41,1.0),(0.75,0.69)]),
  _=>([57,89,40],0.43,[(0.30,0.58),(0.59,1.0),(0.83,0.78)]),
 };
 let tree=id!="bush";
 // h remains the configured model height (converted to projected metres).
 // Individual width, eccentricity and lean vary mildly, but are bounded.
 let scale=0.88+0.24*rand(0x765d);let rx=h*radius*scale*crown_scale;let ry=rx*(0.83+0.26*rand(0x15df));
 let lean=[h*(rand(0x7183)-0.5)*0.16,h*(rand(0x1af4)-0.5)*0.16];
 let individual=0.85+0.25*rand(0x7b10);
 let n=if detail>=2&&tree{10}else if detail>=1{8}else{7};
 let ring_levels=if detail>=2&&tree{&levels[..]}else if detail>=1{&levels[1..3]}else{&levels[1..2]};
 let mut rings=Vec::with_capacity(ring_levels.len());
 for (layer,(z,rad)) in ring_levels.iter().copied().enumerate(){
  let mut ring=Vec::with_capacity(n);
  for i in 0..n{let a=std::f64::consts::TAU*i as f64/n as f64;
   // Low-frequency lobe correlation across neighboring facets/layers;
   // bounded high-frequency jitter breaks identical regular crown rings.
   let wobble=1.+0.13*(3.*a+phase).cos()+0.065*(5.*a-phase*0.7).sin()+0.06*(rand(0x5800+i as u64)-0.5);
   let angle=a+phase+0.075*(rand(0x7100+i as u64)-0.5);let (sn,cs)=angle.sin_cos();
   let dz=0.045*(2.*a+phase+layer as f64*0.7).sin();
   ring.push([p[0]+lean[0]*z+rx*rad*wobble*cs,p[1]+lean[1]*z+ry*rad*wobble*sn,elevation+h*(z+dz)]);
  }rings.push(ring);
 }
 let bottom_z=if tree{0.20}else{0.0};let bottom=[p[0],p[1],elevation+h*bottom_z];
 let top=[p[0]+lean[0],p[1]+lean[1],elevation+h];
 let facet_tone=|layer:usize,i:usize|tone(base,individual*(0.88+0.07*layer as f64)*(0.94+0.12*rand(0xa011+i as u64)));
 let lower=&rings[0];for i in 0..n{let j=(i+1)%n;mesh.triangle([bottom,lower[j],lower[i]],facet_tone(0,i),order,true)?;}
 for (layer,pair) in rings.windows(2).enumerate(){for i in 0..n{let j=(i+1)%n;
  mesh.quad(pair[0][i],pair[0][j],pair[1][j],pair[1][i],facet_tone(layer+1,i),order,true)?;
 }}
 let upper=rings.last().unwrap();for i in 0..n{let j=(i+1)%n;mesh.triangle([upper[i],upper[j],top],facet_tone(rings.len(),i),order,true)?;}
 // Only crown geometry above, before emitting the woody trunk. The
 // procedural pine model is evergreen; broadleaf/bush are illustrative.
 mesh.mark_solid_vegetation_from(foliage_start,if id=="pine"{r::FoliageFace::SolidEvergreen}else{r::FoliageFace::SolidBroadleaf});
 if tree{
  // Closed crown plus small tapered trunk to the exact sampled ground.
  let trunk=h*(0.027+0.013*rand(0x812d));let sides=if detail>=2{5}else{4};let z=elevation+h*0.36;
  let rgb=tone([88,68,46],0.94+0.12*rand(0xb42f));
  for i in 0..sides{let a=phase+std::f64::consts::TAU*i as f64/sides as f64;let b=phase+std::f64::consts::TAU*(i+1)as f64/sides as f64;
   let aa=[p[0]+trunk*a.cos(),p[1]+trunk*a.sin(),elevation];let bb=[p[0]+trunk*b.cos(),p[1]+trunk*b.sin(),elevation];
   let cc=[p[0]+lean[0]*0.36+trunk*0.55*b.cos(),p[1]+lean[1]*0.36+trunk*0.55*b.sin(),z];
   let dd=[p[0]+lean[0]*0.36+trunk*0.55*a.cos(),p[1]+lean[1]*0.36+trunk*0.55*a.sin(),z];
   mesh.quad(aa,bb,cc,dd,rgb,order,true)?;
  }
 }
 Ok(())
}
/// Close broadleaf foliage is a volume of actual photographed alpha-cutout
/// planes, not an opaque faceted crown. Intermediate LOD uses a small solid
/// core to retain subpixel coverage; at resolved detail only the woody trunk
/// is opaque. The card order is fixed (nested LOD), so adding detail never
/// rotates or repositions an existing leaf cluster.
fn photo_crown_card_count(projected_height:f64,dense:bool)->u8{
 if projected_height<10.{8}
 else if dense {if projected_height<18.{8}else if projected_height<30.{9}else{10}}
 else if projected_height<18.{10}else if projected_height<30.{12}else{14}
}
fn cutout_foliage(id:&str,p:[f64;2],elevation:f64,h:f64,hash:u64,projected_height:f64,dense:bool,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh)->anyhow::Result<()>{
 let cards=photo_crown_card_count(projected_height,dense);
 if projected_height<10.{
  // At six to ten pixels, alpha silhouettes have few independent samples.
  // A narrow inner volume protects coverage without filling the whole crown.
  natural_foliage_scaled(id,p,elevation,h,hash,0,order,tint,mesh,0.48)?;
 }else if id!="bush"{
  // No opaque crown at close range. The tiny tapered stem, rooted to the
  // measured terrain pivot, is the only non-alpha vegetation geometry.
  let rand=|key:u64|unit(mix(hash^key));let phase=rand(0x8be4)*std::f64::consts::TAU;
  let trunk=h*(0.027+0.013*rand(0x812d));let lean=[h*(rand(0x7183)-0.5)*0.16,h*(rand(0x1af4)-0.5)*0.16];
  let z=elevation+h*0.42;let color=[88,68,46];
  for i in 0..4{let a=phase+std::f64::consts::TAU*i as f64/4.;let b=phase+std::f64::consts::TAU*(i+1)as f64/4.;
   let aa=[p[0]+trunk*a.cos(),p[1]+trunk*a.sin(),elevation];let bb=[p[0]+trunk*b.cos(),p[1]+trunk*b.sin(),elevation];
   let cc=[p[0]+lean[0]*0.42+trunk*0.55*b.cos(),p[1]+lean[1]*0.42+trunk*0.55*b.sin(),z];
   let dd=[p[0]+lean[0]*0.42+trunk*0.55*a.cos(),p[1]+lean[1]*0.42+trunk*0.55*a.sin(),z];
   mesh.quad(aa,bb,cc,dd,color,order,true)?;
  }
 }
 rounded_leaf_cards(id,p,elevation,h,hash,cards,order,tint,mesh)
}
// Vertical levels and tilts approximate a rounded crown, with broad central
// layers and smaller top/bottom lobes. Several near-horizontal layers give
// a natural overhead canopy; inclined layers prevent crossed-card gaps in
// oblique cameras. All geometry is tied to the same tree height and seed.
const CROWN_PLANES:[(f64,f64,f64);14]=[
 (0.62,1.00,0.10),(0.76,0.91,0.18),(0.48,0.90,0.16),(0.91,0.51,0.29),
 (0.56,0.95,0.64),(0.67,0.97,0.91),(0.70,0.93,0.78),(0.41,0.70,0.39),
 (0.81,0.80,0.22),(0.58,0.98,0.48),(0.71,0.91,0.54),(0.53,0.90,0.43),
 (0.66,0.95,0.32),(0.83,0.71,0.45),
];
fn rounded_leaf_cards(id:&str,p:[f64;2],elevation:f64,h:f64,hash:u64,cards:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh)->anyhow::Result<()>{
 let rand=|key:u64|unit(mix(hash^key));
 let radius=if id=="bush"{0.80}else if id=="broadleaf"{0.46}else{0.43};
 let phase=rand(0x10ac)*std::f64::consts::TAU;
 let light=(215.+40.*rand(0x5ba9)).round()as u8;
 let neutral=[(f64::from(light)*0.90).round()as u8,light,(f64::from(light)*0.92).round()as u8];
 let color=tint.map_or(neutral,|t|std::array::from_fn(|i|((u16::from(neutral[i])*3+u16::from(t[i]))/4)as u8));
 for (i,(level,lobe,pitch)) in CROWN_PLANES.iter().copied().take(usize::from(cards)).enumerate(){
  let k=i as u64;
  // Constant golden-angle increment, not a division by current LOD count.
  let angle=phase+2.399963229728653*i as f64+0.14*(rand(0xa100+k)-0.5);
  let (s,c)=angle.sin_cos();let pitch=pitch+0.08*(rand(0x20ab+k)-0.5);let (sp,cp)=pitch.sin_cos();
  let z=level+0.025*(rand(0x41ab+k)-0.5);
  let half_w=h*radius*lobe*(1.08+0.19*rand(0x51aa+k));
  let half_l=(half_w*(0.86+0.14*rand(0x61aa+k))).min(h*(1.-z)/sp.abs().max(0.05)).min(h*(z-0.18).max(0.02)/sp.abs().max(0.05));
  let center=[p[0]+h*0.09*(rand(0x81ab+k)-0.5),p[1]+h*0.09*(rand(0x91ab+k)-0.5),elevation+h*z];
  let u=[c*half_w,s*half_w,0.];let v=[-s*cp*half_l,c*cp*half_l,sp*half_l];
  let corners=[[-1.,-1.],[1.,-1.],[1.,1.],[-1.,1.]].map(|sgn|std::array::from_fn(|j|center[j]+sgn[0]*u[j]+sgn[1]*v[j]));
  // The three denser CC0 atlas patches preserve a layered crown silhouette;
  // the sparsest 18%-coverage patch remains in the unchanged CC0 atlas.
  let variant=if i==0||i==3{3}else{((mix(hash^k)%3)+1)as u32};
  let x=(variant%2)as f32*0.5;let y=(variant/2)as f32*0.5;
  let gutter=0.5/512.;let uv=[[x+gutter,y+0.5-gutter],[x+0.5-gutter,y+0.5-gutter],[x+0.5-gutter,y+gutter],[x+gutter,y+gutter]];
  mesh.add_foliage(Triangle{vertices:[corners[0],corners[1],corners[2]],color,order,lit:true,shadow:false},[uv[0],uv[1],uv[2]])?;
  mesh.add_foliage(Triangle{vertices:[corners[0],corners[2],corners[3]],color,order,lit:true,shadow:false},[uv[0],uv[2],uv[3]])?;
 }
 Ok(())
}
fn emit(opts:&AssetPlacement,p:[f64;2],z:u8,order:u32,hash:u64,tint:Option<[u8;3]>,mesh:&mut Mesh,scatter:bool,elevation:f64,terrain:bool,heading:Option<f64>)->anyhow::Result<()>{
 let model=model(opts.asset.model(hash));
 let variant=if opts.asset.vegetation(){0.78+unit(mix(hash^0x542a))*0.44}else{1.};
 let h=r::mercator_height(opts.height_m*variant,p[1]);
 // Pinned Kenney vehicle front is -Y (headlamp palette), not +Y.
 // Align the actual front with clockwise heading from source north.
 let angle=heading.filter(|h|matches!(opts.asset,Asset::Sedan|Asset::Van)&&h.is_finite()&&(0.0..360.).contains(h)).map(|h|std::f64::consts::PI-h.to_radians()).unwrap_or_else(||unit(mix(hash^0x9876))*std::f64::consts::TAU);let(s,c)=angle.sin_cos();
 // The source sedan mesh has cartoon-short proportions. Preserve its
 // height and width but bring the longitudinal silhouette to ~4.2 m for
 // a 1.55 m sedan; the van's ~4.5 m shape already has realistic proportions.
 let longitudinal=if opts.asset==Asset::Sedan{1.38}else{1.};
 let coord=|v:[i16;3]|{let x=v[0] as f64/4096.*h;let y=v[1] as f64/4096.*h*longitudinal;
  [p[0]+x*c-y*s,p[1]+x*s+y*c,elevation+v[2] as f64/4096.*h]};
 let full=z>=opts.detail_zoom&&(!scatter||effective_spacing(opts,z)>=8.||z>=21);
 let col=|color:[u8;3]|if let Some(t)=tint{std::array::from_fn(|i|((u16::from(color[i])+u16::from(t[i]))/2) as u8)}else{color};
 if opts.asset.vegetation(){
  // Ground scatter deliberately uses a medium crown at the first detailed
  // zoom. Keep exact mapped-tree high LOD and restore full crowns on closer
  // zooms; low shrubs are small enough to use the medium shell everywhere.
  let detail=if !full{0}else if scatter&&z==opts.detail_zoom{1}else{2};
  // Actual broadleaf photo cards only once large enough to resolve at the
  // selected zoom. Pine remains its solid needle-shaped LOD, not broadleaf.
  let projected_height=h/r::metres_per_pixel(z);
  let resolved_leaf=z>=18&&z>=opts.detail_zoom&&projected_height>=6.&&matches!(model.id.as_str(),"oak"|"broadleaf"|"bush");
  if resolved_leaf{
   // Even dense forest uses alpha cards as soon as the crown resolves.
   // Tight spacing selects fewer cards, not an opaque polygonal exterior.
   let dense=scatter&&opts.asset.tree()&&effective_spacing(opts,z)<8.;
   cutout_foliage(&model.id,p,elevation,h,hash,projected_height,dense,order,tint,mesh)?;
  }else{natural_foliage(&model.id,p,elevation,h,hash,detail,order,tint,mesh)?;}
 }else if full||opts.asset==Asset::Streetlight{
  for f in &model.faces{
   let v=[coord(model.vertices[f[0] as usize]),coord(model.vertices[f[1] as usize]),coord(model.vertices[f[2] as usize])];
   mesh.triangle(v,col(model.colors[f[3] as usize]),order,true)?;
   // In the pinned Kenney streetlight model, palette slot 9 is the
   // lamp-head face only. This is illustrative emission, not measured
   // operating status. Never mark the pole or a nearby arbitrary color.
   if mesh.blender_night_fixtures()&&matches!(opts.asset,Asset::Sedan|Asset::Van){
    use super::building_material::{MaterialSurface,NightEmission};
    // Exact pinned model palettes, and only the outward front panels,
    // not side indicators or unrelated yellow/red bodywork.
    let ys=[model.vertices[f[0] as usize][1],model.vertices[f[1] as usize][1],model.vertices[f[2] as usize][1]];
    let semantic=match opts.asset{
     Asset::Sedan if (140..=143).contains(&f[3])&&ys==[-3702;3]=>Some(NightEmission::VehicleHeadlight),
     Asset::Sedan if (149..=150).contains(&f[3])=>Some(NightEmission::VehicleTaillight),
     Asset::Van if (155..=162).contains(&f[3])&&ys==[-3868;3]=>Some(NightEmission::VehicleHeadlight),
     Asset::Van if (163..=164).contains(&f[3])=>Some(NightEmission::VehicleTaillight),
     _=>None};
    if let Some(semantic)=semantic{mesh.set_material_surface(mesh.triangles().len()-1,Some(MaterialSurface::emitter(semantic)));}
   }
   if opts.asset==Asset::Streetlight&&f[3]==9{
    use super::building_material::{MaterialSurface,NightEmission};
    mesh.set_material_surface(mesh.triangles().len()-1,Some(MaterialSurface::emitter(NightEmission::StreetLamp)));
   }
  }
 }else if matches!(opts.asset,Asset::Sedan|Asset::Van){
  // At z15–19 a physical car is small in the image. Keep the actual source
  // bounds and roof paint with a deterministic 20-triangle car silhouette,
  // rather than using the first palette slot (the source dark tire color)
  // for an opaque box. The original licensed mesh returns at detail zoom.
  let mut min=[i16::MAX;3];let mut max=[i16::MIN;3];
  let mut roof_min=[i16::MAX;2];let mut roof_max=[i16::MIN;2];
  for v in &model.vertices{
   for i in 0..3{min[i]=min[i].min(v[i]);max[i]=max[i].max(v[i]);}
   if v[2]>=2867{for i in 0..2{roof_min[i]=roof_min[i].min(v[i]);roof_max[i]=roof_max[i].max(v[i]);}}
  }
  // Weighted by actual horizontal upper-face area, not model palette order.
  let mut sum=[0.;3];let mut area=0.;
  for f in &model.faces{
   let [a,b,c]=[model.vertices[f[0] as usize],model.vertices[f[1] as usize],model.vertices[f[2] as usize]];
   if a[2].min(b[2]).min(c[2])<2867{continue}
   let dx=f64::from(b[0])-f64::from(a[0]);let dy=f64::from(b[1])-f64::from(a[1]);let ux=f64::from(c[0])-f64::from(a[0]);let uy=f64::from(c[1])-f64::from(a[1]);
   let weight=(dx*uy-dy*ux).abs();area+=weight;
   for i in 0..3{sum[i]+=weight*f64::from(model.colors[f[3] as usize][i]);}
  }
  let body=col(if area>0.{sum.map(|v|(v/area).round().clamp(0.,255.)as u8)}else{model.colors[0]});
  let window=col([105,119,131]);
  let body_height=2458; // approximately 60 percent of normalized model height
  let ring=|lo:[i16;2],hi:[i16;2],z|[coord([lo[0],lo[1],z]),coord([hi[0],lo[1],z]),coord([hi[0],hi[1],z]),coord([lo[0],hi[1],z])];
  let lower=[min[0],min[1]];let upper=[max[0],max[1]];
  let base=ring(lower,upper,0);let belt=ring(lower,upper,body_height);
  let glass_base=ring([roof_min[0].saturating_sub(160).max(lower[0]),roof_min[1].saturating_sub(340).max(lower[1])],[roof_max[0].saturating_add(160).min(upper[0]),roof_max[1].saturating_add(340).min(upper[1])],body_height);
  let top=ring(roof_min,roof_max,4096);
  for (low,high,color) in [(base,belt,body),(glass_base,top,window)]{
   for i in 0..4{let j=(i+1)%4;mesh.triangle([low[i],low[j],high[j]],color,order,true)?;mesh.triangle([low[i],high[j],high[i]],color,order,true)?;}
   mesh.triangle([high[0],high[1],high[2]],body,order,true)?;mesh.triangle([high[0],high[2],high[3]],body,order,true)?;
  }
  if mesh.blender_night_fixtures(){
   use super::building_material::{MaterialSurface,NightEmission};
   // Two physical front/rear apertures on the existing low-detail car.
   // Their x and z proportions are from the pinned source lamps; the y
   // location follows the corresponding simplified body end. Eight
   // triangles fit the already-reserved 28-triangle low-LOD budget.
   let x1=if opts.asset==Asset::Sedan{860}else{1043};
   let x2=if opts.asset==Asset::Sedan{1733}else{1669};
   let z1=if opts.asset==Asset::Sedan{1890}else{1820};
   let z2=if opts.asset==Asset::Sedan{2206}else{2162};
   for (front,semantic,color) in [(true,NightEmission::VehicleHeadlight,[250,240,210]),(false,NightEmission::VehicleTaillight,[225,65,58])]{
    let y=if front{min[1]-8}else{max[1]+8};
    for (xlo,xhi) in [(-x2,-x1),(x1,x2)]{
     let corners=[coord([xlo,y,z1]),coord([xhi,y,z1]),coord([xhi,y,z2]),coord([xlo,y,z2])];
     for inds in if front{[[0,1,2],[0,2,3]]}else{[[0,2,1],[0,3,2]]}{
      mesh.triangle(inds.map(|i|corners[i]),color,order,true)?;
      mesh.set_material_surface(mesh.triangles().len()-1,Some(MaterialSurface::emitter(semantic)));
     }
    }
   }
  }
 }else{
  // Simplified oriented bounding box; actual imported mesh replaces it at
  // configured detail zoom. Calculate bounds from model, not invented sizes.
  let mut min=[i16::MAX;3];let mut max=[i16::MIN;3];
  for v in &model.vertices{for i in 0..3{min[i]=min[i].min(v[i]);max[i]=max[i].max(v[i]);}}
  let v=[coord([min[0],min[1],0]),coord([max[0],min[1],0]),coord([max[0],max[1],0]),coord([min[0],max[1],0])];
  let ring=v.map(|v|[v[0],v[1]]);
  let color=col(model.colors[0]);
  if !terrain{mesh.prism(&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring.to_vec()],h,color,order)?;}else{
   let top=ring.map(|r|[r[0],r[1],elevation+h]);let base=ring.map(|r|[r[0],r[1],elevation]);
   mesh.triangle([top[0],top[1],top[2]],color,order,true)?;mesh.triangle([top[0],top[2],top[3]],color,order,true)?;
   for i in 0..4{let j=(i+1)%4;mesh.triangle([base[i],base[j],top[j]],color,order,true)?;mesh.triangle([base[i],top[j],top[i]],color,order,true)?;}
  }
 }
 // Simple canopy shadow ellipse, aligned with the same world-fixed sun as
 // the raster reference. Imported models are otherwise real mesh triangles.
 if opts.asset.tree()&&!terrain{
  let rad=h*0.23;let cx=p[0]+h*0.48/0.794*0.75;let cy=p[1]+h*0.37/0.794*0.75;
  for i in 0..6{let a=i as f64*std::f64::consts::TAU/6.;let b=(i+1) as f64*std::f64::consts::TAU/6.;
   mesh.add(Triangle{vertices:[[cx,cy,0.],[cx+rad*a.cos(),cy+rad*a.sin(),0.],[cx+rad*b.cos(),cy+rad*b.sin(),0.]],color:[0;3],order:0,lit:false,shadow:true})?;
  }
 }Ok(())
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn solid_foliage_seasons_preserve_summer_geometry_stems_and_alpha_contract(){
  assert_eq!(std::mem::size_of::<r::FoliageFace>(),std::mem::size_of::<Option<[[f32;2];3]>>());
  let z=20;let rect=r::TileRect::new(z,1<<(z-1),(1<<(z-1))-1,1).unwrap();let camera=r::Camera::new(0,0).unwrap();
  for id in ["oak","pine","bush","grass"]{
   let make=||{let mut mesh=Mesh::default();natural_foliage(id,[12.,12.],0.,8.,42,0,9,None,&mut mesh).unwrap();mesh};
   let reference=make();let mut winter=make();let mut autumn=make();
   let kind=match id{"pine"=>r::FoliageFace::SolidEvergreen,"grass"=>r::FoliageFace::SolidGrass,_=>r::FoliageFace::SolidBroadleaf};
   let crown_count=(0..reference.triangles().len()).filter(|&i|reference.foliage_face(i)==kind).count();
   assert_eq!(crown_count,if id=="grass"{5}else{14});assert!((0..crown_count).all(|i|reference.foliage_face(i)==kind));
   assert_eq!(reference.triangles().len(),crown_count+if matches!(id,"oak"|"pine"){8}else{0});
   assert!((crown_count..reference.triangles().len()).all(|i|reference.foliage_face(i)==r::FoliageFace::None));
   assert!((0..reference.triangles().len()).all(|i|reference.foliage_uv(i).is_none()));
   let before=r::render(&reference,rect,camera,[0;3]).unwrap().rgba;
   assert_eq!(winter.apply_mapped_season(0,|_|false),0);
   assert_eq!(r::render(&winter,rect,camera,[0;3]).unwrap().rgba,before);
   let winter_count=winter.apply_mapped_season(3,|_|false);
   assert!(winter_count>0&&winter_count<=crown_count);
   if id=="pine"{assert!(winter_count<crown_count);assert_eq!(autumn.apply_mapped_season(2,|_|false),0);}
   else{assert_eq!(autumn.apply_mapped_season(2,|_|false),crown_count);}
   for (i,t) in reference.triangles().iter().enumerate(){
    for m in [&winter,&autumn]{
     let changed=&m.triangles()[i];
     assert_eq!((t.vertices,t.order,t.lit,t.shadow),(changed.vertices,changed.order,changed.lit,changed.shadow));
     assert_eq!(m.foliage_face(i),reference.foliage_face(i));assert!(m.foliage_uv(i).is_none());
     if i>=crown_count{assert_eq!(changed.color,t.color,"woody stem must remain unchanged");}
    }
   }
   assert_ne!(r::render(&winter,rect,camera,[0;3]).unwrap().rgba,before);
   let mut rigid=make();rigid.translate_nonshadow_from(0,42.).unwrap();
   assert_eq!((0..rigid.triangles().len()).map(|i|rigid.foliage_face(i)).collect::<Vec<_>>(),(0..reference.triangles().len()).map(|i|reference.foliage_face(i)).collect::<Vec<_>>());
  }
 }

 #[test]fn registry_is_bounded_and_variants_valid(){
  for m in models(){assert!(m.vertices.len()>3&&m.vertices.len()<10_000&&m.faces.len()>3&&m.faces.len()<10_000);assert!(m.faces.iter().all(|f| f[..3].iter().all(|v|(*v as usize)<m.vertices.len())&&(f[3] as usize)<m.colors.len()));assert_eq!(m.vertices.iter().map(|p|p[2]).min(),Some(0));assert_eq!(m.vertices.iter().map(|p|p[2]).max(),Some(4096));}
  for a in [Asset::ForestMix,Asset::Oak,Asset::Pine,Asset::Broadleaf,Asset::Bush,Asset::Grass,Asset::MeadowMix,Asset::HouseA,Asset::HouseB,Asset::Sedan,Asset::Van,Asset::Streetlight]{for seed in 0..3{assert!(!model(a.model(seed)).faces.is_empty());}}
  assert!(AssetPlacement{asset:Asset::Sedan,..Default::default()}.validate().is_err());
  assert!(AssetPlacement{asset:Asset::Sedan,placement:Placement::Points,..Default::default()}.validate().is_ok());
 }
 #[test]fn scatter_honors_holes_overlap_and_deterministic_grid(){
  let opts=AssetPlacement{asset:Asset::Oak,spacing_m:10.,height_m:5.,min_zoom:15,detail_zoom:22,..Default::default()};
  let rings=vec![vec![[0.,0.],[100.,0.],[100.,100.],[0.,100.]],vec![[30.,30.],[70.,30.],[70.,70.],[30.,70.]]];
  let b=[0.,0.,100.,100.];let mut a=PlacementBudget::default();let mut mesh=Mesh::default();
  let n=a.scatter(&opts,&rings,b,b,20,1,None,&mut mesh).unwrap();assert_eq!(n,84);
  assert_eq!(a.scatter(&opts,&rings,b,b,20,1,None,&mut mesh).unwrap(),0);
  let mut left=PlacementBudget::default();let mut right=PlacementBudget::default();let mut lm=Mesh::default();let mut rm=Mesh::default();
  let l=left.scatter(&opts,&rings,[0.,0.,50.,100.],b,20,1,None,&mut lm).unwrap();
  let r=right.scatter(&opts,&rings,[50.,0.,100.,100.],b,20,1,None,&mut rm).unwrap();assert_eq!(l+r,n);assert!(left.seen.is_disjoint(&right.seen));
  assert_eq!(mesh.triangles().len(),lm.triangles().len()+rm.triangles().len());
  assert!(a.scatter(&opts,&rings,b,b,14,1,None,&mut mesh).unwrap()==0);
 }
 #[test]fn terrain_places_each_model_rigidly_and_rejects_missing(){
  let opts=AssetPlacement{asset:Asset::Oak,placement:Placement::Points,min_zoom:15,detail_zoom:18,..Default::default()};
  let mut budget=PlacementBudget::default();let mut mesh=Mesh::default();
  let sample=|p:[f64;2]|if p[0]<10.{Some(42.)}else{None};
  assert!(budget.point_grounded(&opts,[3.,5.],20,1,None,&mut mesh,Some(&sample)).unwrap());
  assert!(!budget.point_grounded(&opts,[30.,5.],20,1,None,&mut mesh,Some(&sample)).unwrap());
  assert!(mesh.triangles().iter().all(|t|!t.shadow&&t.vertices.iter().all(|v|v[2]>=42.)));
  assert!(mesh.triangles().iter().any(|t|t.vertices.iter().any(|v|v[2]==42.)));
  let mut b=PlacementBudget::default();let rings=vec![vec![[0.,0.],[30.,0.],[30.,30.],[0.,30.]]];let bb=[0.,0.,30.,30.];
  let sample=|p:[f64;2]|Some(p[0]+p[1]);
  let mut ground_mesh=Mesh::default();
  assert!(b.scatter_grounded(&opts,&rings,bb,bb,20,1,None,&mut ground_mesh,Some(&sample)).unwrap()>0);
  assert!(ground_mesh.triangles().iter().all(|t|!t.shadow&&t.vertices.iter().all(|v|v[2]>0.)));
 }

 #[test]fn actual_cc0_leaf_cards_have_alpha_holes_and_solid_far_lod(){
  let mips=leaf_texture_mips();assert_eq!(mips[0].dimensions(),(512,512));assert_eq!(mips.last().unwrap().dimensions(),(8,8));
  assert!(mips[0].pixels().any(|v|v[3]==0));assert!(mips[0].pixels().any(|v|v[3]==255&&v[1]>40));
  for im in mips.iter().take(6){assert!(im.pixels().any(|v|v[3]<100));assert!(im.pixels().any(|v|v[3]>160));}
  let opts=AssetPlacement{asset:Asset::Oak,placement:Placement::Points,min_zoom:15,detail_zoom:18,..Default::default()};
  let mut near=Mesh::default();let mut far=Mesh::default();let mut budget=PlacementBudget::default();
  let sample=|_|Some(42.);
  budget.point_grounded(&opts,[3.,5.],18,1,None,&mut near,Some(&sample)).unwrap();
  budget.point_grounded(&opts,[3.,5.],17,1,None,&mut far,Some(&sample)).unwrap();
  let leaves=(0..near.triangles().len()).filter(|&i|near.foliage_uv(i).is_some()).count();
  assert!((20..=24).contains(&leaves));assert_eq!(near.triangles().len(),leaves+8);
  assert!(near.triangles().iter().enumerate().filter(|(i,_)|near.foliage_uv(*i).is_none()).all(|(_,t)|t.vertices.iter().all(|v|v[2]<=42.+opts.height_m*1.23*0.42)));
  assert!((0..far.triangles().len()).all(|i|far.foliage_uv(i).is_none()));
  assert!(near.triangles().iter().any(|t|t.vertices.iter().any(|p|p[2]==42.)));
  let max=near.triangles().iter().flat_map(|t|t.vertices).map(|p|p[2]).fold(f64::NEG_INFINITY,f64::max);
  assert!(max<=42.+opts.height_m*1.23);
 }
 #[test]fn dense_scatter_uses_rounded_alpha_crown_at_detail_zoom(){
  let opts=AssetPlacement{asset:Asset::Oak,placement:Placement::Scatter,spacing_m:5.,height_m:8.,seed:15,min_zoom:15,detail_zoom:18};
  let bounds=[0.,0.,30.,30.];let rings=vec![vec![[0.,0.],[30.,0.],[30.,30.],[0.,30.]]];let sample=|_|Some(42.);
  let mut near=Mesh::default();let mut b=PlacementBudget::default();
  let n=b.scatter_grounded(&opts,&rings,bounds,bounds,18,1,None,&mut near,Some(&sample)).unwrap();assert!(n>0);
  assert_eq!(near.triangles().len(),24*n);
  assert_eq!((0..near.triangles().len()).filter(|&i|near.foliage_uv(i).is_some()).count(),16*n);
  assert_eq!(near.triangles().iter().filter(|t|t.vertices.iter().any(|v|v[2]==42.)).count(),8*n);
  let far_bounds=[0.,0.,100.,100.];let far_rings=vec![vec![[0.,0.],[100.,0.],[100.,100.],[0.,100.]]];
  for z in [15,16,17]{let mut far=Mesh::default();let mut b=PlacementBudget::default();let count=b.scatter_grounded(&opts,&far_rings,far_bounds,far_bounds,z,1,None,&mut far,Some(&sample)).unwrap();
   assert!(count>0);assert_eq!((0..far.triangles().len()).filter(|&i|far.foliage_uv(i).is_some()).count(),0);
   assert_eq!(far.triangles().len(),22*count);
  }
  let mut delayed=Mesh::default();let mut b=PlacementBudget::default();let opts=AssetPlacement{detail_zoom:20,..opts};
  b.scatter_grounded(&opts,&rings,bounds,bounds,18,1,None,&mut delayed,Some(&sample)).unwrap();
  assert!((0..delayed.triangles().len()).all(|i|delayed.foliage_uv(i).is_none()));
 }
 #[test]fn rounded_card_lods_are_nested_terrain_grounded_and_trunk_only(){
  let p=[11.,27.];let h=9.;let ground=42.;let hash=37;
  let mut low=Mesh::default();let mut high=Mesh::default();
  rounded_leaf_cards("oak",p,ground,h,hash,8,2,None,&mut low).unwrap();
  rounded_leaf_cards("oak",p,ground,h,hash,14,2,None,&mut high).unwrap();
  assert_eq!(low.triangles().len(),16);assert_eq!(high.triangles().len(),28);
  for i in 0..16{assert_eq!(low.triangles()[i].vertices,high.triangles()[i].vertices);assert_eq!(low.foliage_uv(i),high.foliage_uv(i));}
  for id in ["oak","broadleaf","bush"]{
   let mut mesh=Mesh::default();cutout_foliage(id,p,ground,h,hash,35.,false,2,None,&mut mesh).unwrap();
   let opaque=mesh.triangles().iter().enumerate().filter(|(i,_)|mesh.foliage_uv(*i).is_none()).collect::<Vec<_>>();
   assert_eq!(opaque.len(),if id=="bush"{0}else{8});
   assert!(opaque.iter().all(|(_,t)|t.vertices.iter().all(|v|v[2]<=ground+0.42*h+1e-10)));
   assert!(mesh.triangles().iter().all(|t|t.vertices.iter().all(|v|v[2]>=ground-1e-10&&v[2]<=ground+h+1e-10)));
   assert!((0..mesh.triangles().len()).any(|i|mesh.foliage_uv(i).is_some()));
  }
 }
 #[test]fn rounded_alpha_crown_retains_actual_raster_silhouette_from_nadir_and_oblique(){
  // Render the real CC0 atlas with the native CPU sampler. No mock alpha,
  // no fake per-tree inventory. The same sidecar is consumed by WGPU/GLB.
  let z=20;let rect=r::TileRect::new(z,1<<19,(1<<19)-1,1).unwrap();
  let extent=r::metres_per_pixel(z)*256.;let p=[extent/2.,extent/2.];let h=8.;
  let coverage=|mesh:&Mesh,camera:r::Camera|r::render(mesh,rect,camera,[0;3]).unwrap().rgba.chunks_exact(4).filter(|v|v[..3].iter().any(|&x|x!=0)).count();
  for hash in [11,37,98]{
   let mut solid=Mesh::default();natural_foliage("oak",p,0.,h,hash,0,1,None,&mut solid).unwrap();
   let mut card=Mesh::default();cutout_foliage("oak",p,0.,h,hash,h/r::metres_per_pixel(z),true,1,None,&mut card).unwrap();
   for tilt in [0,45,60]{let camera=r::Camera::new(tilt,135).unwrap();let a=coverage(&solid,camera);let b=coverage(&card,camera);
    eprintln!("rounded canopy: seed={hash} tilt={tilt}, solid pixels={a}, alpha pixels={b}, ratio={:.3}",b as f64/a as f64);
    assert!(a>0&&b as f64>=0.60*a as f64&&b as f64<=1.65*a as f64,"rounded canopy loses or over-expands the physical crown: seed={hash} tilt={tilt} {a}/{b}");
    // Opt-in reproduction artifact: actual renderer pixels, never a mockup.
    if hash==37 {if let Some(dir)=std::env::var_os("RUSTMAP_FOLIAGE_PROOF_DIR"){
      let dir=std::path::PathBuf::from(dir);std::fs::create_dir_all(&dir).unwrap();
      for (label,mesh) in [("opaque-reference",&solid),("rounded-alpha",&card)]{
       let result=r::render(mesh,rect,camera,[155,168,132]).unwrap();
       image::save_buffer(dir.join(format!("z20-tilt{tilt}-{label}.png")),&result.rgba,result.size as u32,result.size as u32,image::ColorType::Rgba8).unwrap();
      }
    }}
   }
  }
 }
 #[test]fn rounded_forest_cards_export_live_alpha_texture_and_keep_placements(){
  let opts=AssetPlacement{asset:Asset::Oak,placement:Placement::Scatter,spacing_m:5.,height_m:8.,seed:15,min_zoom:15,detail_zoom:18};
  let bounds=[0.,0.,30.,30.];let rings=vec![vec![[0.,0.],[30.,0.],[30.,30.],[0.,30.]],vec![[10.,10.],[20.,10.],[20.,20.],[10.,20.]]];
  let mut textured=Mesh::default();let mut b=PlacementBudget::default();
  let n=b.scatter_grounded(&opts,&rings,bounds,bounds,18,1,None,&mut textured,Some(&|_|Some(0.))).unwrap();
  let mut old=Mesh::default();let mut old_budget=PlacementBudget::default();let far=AssetPlacement{detail_zoom:22,..opts};
  let count=old_budget.scatter_grounded(&far,&rings,bounds,bounds,18,1,None,&mut old,Some(&|_|Some(0.))).unwrap();
  assert!(n>0);assert_eq!(n,count);assert_eq!(b.seen,old_budget.seen);
  assert_eq!(textured.triangles().len(),24*n);assert_eq!(old.triangles().len(),22*n);
  // Export the actual emitted scene, not a manually constructed mock card.
  let glb=super::super::live_scene::export(&textured,bounds,"model.glb").unwrap().glb;
  let size=u32::from_le_bytes(glb[12..16].try_into().unwrap())as usize;
  let j:serde_json::Value=serde_json::from_slice(&glb[20..20+size]).unwrap();
  let materials=j["materials"].as_array().unwrap();
  let leaf=materials.iter().find(|m|m["alphaMode"]=="MASK").unwrap();
  assert_eq!(leaf["doubleSided"],true);assert_eq!(leaf["alphaCutoff"].as_f64().unwrap() as f32,LEAF_ALPHA_CUTOFF);
  assert_eq!(j["images"].as_array().unwrap().len(),1);assert!(j["meshes"][0]["primitives"].as_array().unwrap().iter().any(|v|!v["attributes"]["TEXCOORD_0"].is_null()));
 }
 #[test]fn natural_crown_closed_varied_and_lower_triangle_cost(){
  use std::collections::{BTreeMap,BTreeSet};
  let mut m=Mesh::default();natural_foliage("oak",[0.,0.],42.,10.,37,2,1,None,&mut m).unwrap();
  assert_eq!(m.triangles().len(),70);assert!(m.triangles().len()<model("oak").faces.len());
  assert!(m.triangles().iter().all(|t|!t.shadow&&t.vertices.iter().all(|v|v[2]>=42.&&v[2]<=52.)));
  assert!(m.triangles().iter().any(|t|t.vertices.iter().any(|v|v[2]==42.)));
  assert!(m.triangles()[..60].iter().map(|t|t.color).collect::<BTreeSet<_>>().len()>6);
  let bits=|p:[f64;3]|p.map(f64::to_bits);
  let mut edges=BTreeMap::new();for t in &m.triangles()[..60]{for i in 0..3{let mut edge=[bits(t.vertices[i]),bits(t.vertices[(i+1)%3])];edge.sort();*edges.entry(edge).or_insert(0)+=1;}}
  assert!(edges.values().all(|count|*count==2),"crown shell must be manifold and continuous");
  let mut n=Mesh::default();natural_foliage("oak",[0.,0.],42.,10.,98,2,1,None,&mut n).unwrap();
  assert_ne!(m.triangles()[1].vertices,n.triangles()[1].vertices);
 }
 #[test]fn forest_density_clusters_split_without_duplicates_or_missing_siblings(){
  let opts=AssetPlacement{asset:Asset::ForestMix,spacing_m:14.,height_m:8.,min_zoom:15,detail_zoom:18,..Default::default()};
  let rings=vec![vec![[0.,0.],[100.,0.],[100.,100.],[0.,100.]],vec![[30.,30.],[70.,30.],[70.,70.],[30.,70.]]];
  let b=[0.,0.,100.,100.];let mut a=PlacementBudget::default();let mut mesh=Mesh::default();
  let n=a.scatter(&opts,&rings,b,b,18,1,None,&mut mesh).unwrap();assert!(n>70);
  assert_eq!(a.scatter(&opts,&rings,b,b,18,1,None,&mut mesh).unwrap(),0);
  let mut left=PlacementBudget::default();let mut right=PlacementBudget::default();let mut lm=Mesh::default();let mut rm=Mesh::default();
  let l=left.scatter(&opts,&rings,[0.,0.,47.,100.],b,18,1,None,&mut lm).unwrap();
  let r=right.scatter(&opts,&rings,[47.,0.,100.,100.],b,18,1,None,&mut rm).unwrap();
  assert_eq!(l+r,n);assert!(left.seen.is_disjoint(&right.seen));assert_eq!(a.seen,left.seen.union(&right.seen).copied().collect());
  let signature=|m:&Mesh|{let mut out=m.triangles().iter().enumerate().map(|(i,t)|(t.vertices.map(|p|p.map(f64::to_bits)),t.color,t.shadow,m.foliage_uv(i).map(|uv|uv.map(|p|p.map(f32::to_bits))))).collect::<Vec<_>>();out.sort();out};
  let mut split=signature(&lm);split.extend(signature(&rm));split.sort();assert_eq!(signature(&mesh),split);
 }
 #[test]fn medium_scatter_crown_reduces_faces_without_moving_tree(){
  let mut m=Mesh::default();natural_foliage("oak",[0.,0.],42.,10.,37,1,1,None,&mut m).unwrap();
  assert_eq!(m.triangles().len(),40);
  assert!(m.triangles().iter().any(|t|t.vertices.iter().any(|v|v[2]==42.)));
  assert!(m.triangles().iter().any(|t|t.vertices.iter().any(|v|v[2]==52.)));
 }
 #[test]fn meadow_patches_stay_low_with_bounded_geometry(){
  let opts=AssetPlacement{asset:Asset::MeadowMix,spacing_m:11.,height_m:1.2,min_zoom:15,detail_zoom:18,..Default::default()};
  let b=[0.,0.,55.,55.];let rings=vec![vec![[0.,0.],[55.,0.],[55.,55.],[0.,55.]]];
  let mut m=Mesh::default();let mut budget=PlacementBudget::default();
  let n=budget.scatter_grounded(&opts,&rings,b,b,18,1,None,&mut m,Some(&|_|Some(5.))).unwrap();
  assert_eq!(n,25);assert!(m.triangles().len()<=n*32);
  assert!(m.triangles().iter().all(|t|t.vertices.iter().all(|v|v[2]>=5.&&v[2]<=6.47)));
  assert!(m.triangles().iter().map(|t|t.color).collect::<HashSet<_>>().len()>10);
 }
 #[test]fn low_zoom_vehicle_uses_roof_paint_and_true_proportions(){
  let opts=AssetPlacement{asset:Asset::Sedan,placement:Placement::Points,min_zoom:15,detail_zoom:20,height_m:1.55,..Default::default()};
  let mut m=Mesh::default();let mut b=PlacementBudget::default();
  assert!(b.point_grounded_heading(&opts,[0.,0.],15,1,None,&mut m,Some(&|_|Some(5.)),Some(90.)).unwrap());
  assert_eq!(m.triangles().len(),20);
  let xy:Vec<_>=m.triangles().iter().flat_map(|t|t.vertices).collect();
  let length=xy.iter().map(|p|p[0]).fold(f64::NEG_INFINITY,f64::max)-xy.iter().map(|p|p[0]).fold(f64::INFINITY,f64::min);
  let width=xy.iter().map(|p|p[1]).fold(f64::NEG_INFINITY,f64::max)-xy.iter().map(|p|p[1]).fold(f64::INFINITY,f64::min);
  assert!((4.1..4.3).contains(&length));assert!((1.7..1.9).contains(&width));
  assert!(xy.iter().all(|p|p[2]>=5.&&p[2]<=6.55));
  let roofs:Vec<_>=m.triangles().iter().filter(|t|t.vertices.iter().all(|p|p[2]>6.5)).collect();
  assert_eq!(roofs.len(),2);assert!(roofs.iter().all(|t|t.color[0]>200&&t.color[1]>90));
 }
 #[test]fn blender_vehicle_lamps_preserve_forward_heading_at_both_lods(){
  use super::super::building_material::NightEmission;
  for asset in [Asset::Sedan,Asset::Van]{for z in [15,20]{
   let opts=AssetPlacement{asset,placement:Placement::Points,min_zoom:15,detail_zoom:20,height_m:1.55,..Default::default()};
   let mut m=Mesh::default();m.set_blender_night_fixtures(true);let mut b=PlacementBudget::default();
   assert!(b.point_grounded_heading(&opts,[0.,0.],z,1,None,&mut m,None,Some(90.)).unwrap());
   let heads:Vec<_>=m.triangles().iter().enumerate().filter(|(i,_)|m.material_surface(*i).is_some_and(|s|s.night_emission==NightEmission::VehicleHeadlight)).collect();
   let tails:Vec<_>=m.triangles().iter().enumerate().filter(|(i,_)|m.material_surface(*i).is_some_and(|s|s.night_emission==NightEmission::VehicleTaillight)).collect();
   assert!(heads.len()>=4&&tails.len()>=4);
   assert!(heads.iter().all(|(_,t)|t.vertices.iter().all(|v|v[0]>0.)));
   assert!(tails.iter().all(|(_,t)|t.vertices.iter().all(|v|v[0]<0.)));
   if z<20{assert_eq!(m.triangles().len(),28);}
  }}
 }
 #[test]fn source_vehicle_heading_aligns_long_axis(){
  let opts=AssetPlacement{asset:Asset::Sedan,placement:Placement::Points,min_zoom:15,detail_zoom:18,..Default::default()};
  let mut n=Mesh::default();let mut e=Mesh::default();let mut budget=PlacementBudget::default();
  budget.point_grounded_heading(&opts,[0.,0.],20,1,None,&mut n,None,Some(0.)).unwrap();
  budget.point_grounded_heading(&opts,[0.,0.],20,1,None,&mut e,None,Some(90.)).unwrap();
  let width=|m:&Mesh,a:usize|{let v=m.triangles().iter().flat_map(|t|t.vertices).map(|p|p[a]);v.clone().fold(f64::NEG_INFINITY,f64::max)-v.fold(f64::INFINITY,f64::min)};
  assert!(width(&n,0)<width(&n,1));assert!(width(&e,0)>width(&e,1));
 }

}

#[cfg(test)]mod universal_canopy_tests{
 use super::*;
 use crate::engine::{geometry::{Scene,Style},oblique_scene::{Role,SceneStyle,SceneStats}};
 fn rect(b:[f64;4])->Vec<[f64;2]>{let [a,b,c,d]=b;vec![[a,b],[c,b],[c,d],[a,b],[c,d],[a,d]]}
 #[test]fn mapped_point_and_transactional_woodland_keep_solid_vegetation_tags(){
  let z=15;let tile=crate::tile::Tile::new(z,1<<(z-1),(1<<(z-1))-1).unwrap();let [a,b,_,_]=tile.bounds();
  let point=crate::tile::unproject([a+100.,b+100.]);
  let raw=serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"natural":"tree","leaf_cycle":"evergreen"},"geometry":{"type":"Point","coordinates":point}}]});
  let scene=Scene::new(serde_json::from_value(raw).unwrap()).unwrap();
  let style=Style{scene3d:Some(SceneStyle{role:Role::Tree,source_detail:true,..Default::default()}),..Default::default()};
  let mut mesh=Mesh::default();let mut stats=SceneStats::default();
  scene.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut mesh,&mut stats).unwrap();
  assert_eq!(stats.trees,1);
  assert_eq!((0..mesh.triangles().len()).filter(|&i|mesh.foliage_face(i)==r::FoliageFace::SolidEvergreen).count(),16);
  assert!((0..mesh.triangles().len()).any(|i|mesh.foliage_face(i)==r::FoliageFace::None));
  assert_eq!(mesh.apply_mapped_season(2,|_|false),0);
  let points=[[a+10.,b+10.],[a+310.,b+10.],[a+310.,b+310.],[a+10.,b+310.],[a+10.,b+10.]].map(crate::tile::unproject);
  let raw=serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"natural":"wood"},"geometry":{"type":"Polygon","coordinates":[points]}}]});
  let scene=Scene::new(serde_json::from_value(raw).unwrap()).unwrap();
  let style=Style{fill:[0.3,0.5,0.2,1.],scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,assets:Some(AssetPlacement{asset:Asset::ForestMix,placement:Placement::Scatter,spacing_m:7.,height_m:8.,min_zoom:15,detail_zoom:18,..Default::default()}),..Default::default()}),..Default::default()};
  let mut mesh=Mesh::default();let mut stats=SceneStats::default();
  scene.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut mesh,&mut stats).unwrap();
  assert!(stats.asset_instances>0);assert_eq!(stats.forest_model_limited_layers,0);
  assert!((0..mesh.triangles().len()).any(|i|matches!(mesh.foliage_face(i),r::FoliageFace::SolidEvergreen|r::FoliageFace::SolidBroadleaf)));
  assert!((0..mesh.triangles().len()).all(|i|mesh.foliage_uv(i).is_none()));
 }

 #[test]fn exact_source_polygon_canopy_holes_coverage_and_real_png(){
  for z in [5,10,11,13,17,20]{
   let m=r::metres_per_pixel(z);let size=m*256.;let hole=size*0.25;
   let mut tri=Vec::new();for b in [[0.,0.,size,hole],[0.,3.*hole,size,size],[0.,hole,hole,3.*hole],[3.*hole,hole,size,3.*hole]]{tri.extend(rect(b));}
   let mut mesh=Mesh::default();paint_canopy_surface(&tri,[55,95,58],1,&mut mesh).unwrap();
   assert_eq!(mesh.triangles().len(),tri.len()/3);assert!((0..mesh.triangles().len()).all(|i|mesh.is_canopy_surface(i)));
   let rect=r::TileRect::new(z,1<<(z-1),(1<<(z-1))-1,1).unwrap();let camera=r::Camera::new(0,0).unwrap();
   let bg=[220;3];let output=r::render(&mesh,rect,camera,bg).unwrap();let mut colors=HashSet::new();
   for y in 0..256{for x in 0..256{let i=(y*256+x)*4;let c=&output.rgba[i..i+3];let in_hole=(64..192).contains(&x)&&(64..192).contains(&y);assert_eq!(c==bg,in_hole,"coverage z{z} {x}/{y}");if !in_hole{colors.insert([c[0],c[1],c[2]]);}}}
   assert!(colors.len()>20,"continuous texture lacks variation z{z}: {}",colors.len());
   eprintln!("canopy z{z}: {} source triangles, {} output colors, intact 49152 forest pixels / 16384 hole pixels",mesh.triangles().len(),colors.len());
   if let Some(dir)=std::env::var_os("RUSTMAP_CANOPY_PROOF_DIR"){
    let dir=std::path::PathBuf::from(dir);std::fs::create_dir_all(&dir).unwrap();
    let mut flat=Mesh::default();for t in mesh.triangles(){flat.add(*t).unwrap();}let reference=r::render(&flat,rect,camera,bg).unwrap();
    for (name,img) in [("flat-source",reference),("continuous-canopy",output)]{image::save_buffer(dir.join(format!("z{z}-{name}.png")),&img.rgba,img.size as u32,img.size as u32,image::ColorType::Rgba8).unwrap();}
   }
  }
 }
 #[test]fn continuous_canopy_shared_tile_edges_and_smooth_octave_transition(){
  for z in [10,13,17]{let m=r::metres_per_pixel(z);let size=m*512.;let mut mesh=Mesh::default();paint_canopy_surface(&rect([0.,-size,size,0.]),[65,104,61],1,&mut mesh).unwrap();
   let x=1<<(z-1);let y=1<<(z-1);let camera=r::Camera::new(0,0).unwrap();let whole=r::render(&mesh,r::TileRect::new(z,x,y,2).unwrap(),camera,[0;3]).unwrap();
   for dy in 0..2{for dx in 0..2{let child=r::render(&mesh,r::TileRect::new(z,x+dx,y+dy,1).unwrap(),camera,[0;3]).unwrap();for row in 0..256{let i=((dy as usize*256+row)*512+dx as usize*256)*4;assert_eq!(&whole.rgba[i..i+1024],&child.rgba[row*1024..(row+1)*1024],"seam z{z}");}}}
   let a=canopy_reflectance(12345.123,-65432.456,m*(1.-1e-6));let b=canopy_reflectance(12345.123,-65432.456,m*(1.+1e-6));assert!(a.iter().zip(b).all(|(a,b)|(a-b).abs()<0.0001));
  }
 }
 #[test]fn mapped_ground_reflectance_is_classified_filtered_and_distinct(){
  assert_eq!(std::mem::size_of::<GroundProfile>(),std::mem::size_of::<bool>());
  assert_eq!(GroundProfile::mapped(Some("grass"),None,Some("grass")),GroundProfile::Grass);
  assert_eq!(GroundProfile::mapped(Some("scrub"),Some("heath"),None),GroundProfile::Scrub);
  assert_eq!(GroundProfile::mapped(None,Some("beach"),None),GroundProfile::Sand);
  assert_eq!(GroundProfile::mapped(None,Some("scree"),None),GroundProfile::Mineral);
  assert_eq!(GroundProfile::mapped(Some("scrub"),Some("wood"),None),GroundProfile::None);
  assert_eq!(GroundProfile::mapped(Some("grass"),Some("water"),None),GroundProfile::None);
  assert_eq!(GroundProfile::mapped(Some("residential"),None,None),GroundProfile::Settlement);
  assert_eq!(GroundProfile::mapped(None,Some("wetland"),None),GroundProfile::Wetland);
  assert_eq!(GroundProfile::mapped_with_surface(None,None,Some("construction"),Some("mud")),GroundProfile::BareSoil);
  assert_eq!(GroundProfile::mapped_with_surface(None,Some("water"),None,Some("mud")),GroundProfile::None);
  assert_eq!(GroundProfile::mapped(Some("park"),None,None),GroundProfile::Grass);
  for tag in ["farmland","orchard","vineyard","plant_nursery","allotments"]{
   assert_eq!(GroundProfile::mapped(Some(tag),None,Some(tag)),GroundProfile::Cropland);
  }
  assert_eq!(GroundProfile::mapped(Some("farmland"),None,Some("reservoir")),GroundProfile::None);
  assert_eq!(GroundProfile::mapped(Some("orchard"),Some("wood"),None),GroundProfile::None);
  for z in [10,13,15]{
   let m=r::metres_per_pixel(z);
   let mut seen=std::collections::BTreeSet::new();
   for profile in [GroundProfile::Grass,GroundProfile::Scrub,GroundProfile::Sand,GroundProfile::Mineral,GroundProfile::Cropland,GroundProfile::BareSoil,GroundProfile::Wetland,GroundProfile::Background,GroundProfile::Settlement]{
    let samples=(0..128).map(|i|shade_ground(profile,[150,140,110],1001234.5+i as f64*m*3.1,-5001234.25+(i%17)as f64*m*4.3,m)).collect::<Vec<_>>();
    let colors=samples.iter().copied().collect::<std::collections::BTreeSet<_>>();
    assert!(colors.len()>10,"uniform or aliased ground at z{z}: {profile:?}");
    assert!(seen.insert(samples),"profile must have a distinct appearance");
    let a=ground_reflectance(profile,12345.123,-65432.456,m*(1.-1e-6));
    let b=ground_reflectance(profile,12345.123,-65432.456,m*(1.+1e-6));
    assert!(a.iter().zip(b).all(|(a,b)|(a-b).abs()<0.0001));
   }
  }
  assert_eq!(shade_ground(GroundProfile::Forest,[33,99,44],100.,-300.,5.),shade_canopy([33,99,44],100.,-300.,5.));
 }
 #[test]fn mapped_cropland_keeps_geometry_and_authored_base_color(){
  for z in [10,20]{
   let tile=crate::tile::Tile::new(z,1<<(z-1),(1<<(z-1))-1).unwrap();
   let [a,b,c,d]=tile.bounds();
   let dx=(c-a)*0.125;let dy=(d-b)*0.125;
   let points=[[a+dx,b+dy],[c-dx,b+dy],[c-dx,d-dy],[a+dx,d-dy],[a+dx,b+dy]].map(crate::tile::unproject);
   let raw=serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"category":"farmland","tags":{"landuse":"farmland"}},"geometry":{"type":"Polygon","coordinates":[points]}}]});
   let scene=Scene::new(serde_json::from_value(raw).unwrap()).unwrap();
   let color=[161,154,145];
   let style=Style{fill:[0.631,0.604,0.569,1.],scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,color:Some(color),..Default::default()}),..Default::default()};
   let mut mesh=r::Mesh::default();let mut stats=SceneStats::default();
   scene.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut mesh,&mut stats).unwrap();
   assert_eq!(stats.surfaces,1);assert_eq!(stats.asset_instances,0);
   assert_eq!(mesh.triangles().len(),2);
   assert!((0..2).all(|i|mesh.ground_profile(i)==GroundProfile::Cropland&&mesh.triangles()[i].color==color));
   let mut legacy=style.clone();legacy.scene3d.as_mut().unwrap().source_detail=false;
   let mut reference=r::Mesh::default();let mut old_stats=SceneStats::default();
   scene.append_oblique_mesh(tile,32.,&legacy,false,10.,1,&mut reference,&mut old_stats).unwrap();
   assert_eq!(mesh.triangles().iter().map(|t|t.vertices).collect::<Vec<_>>(),reference.triangles().iter().map(|t|t.vertices).collect::<Vec<_>>());
   let rect=r::TileRect::new(z,1<<(z-1),(1<<(z-1))-1,1).unwrap();
   let camera=r::Camera::new(0,0).unwrap();
   let actual=r::render(&mesh,rect,camera,[0;3]).unwrap();
   let previous=r::render(&reference,rect,camera,[0;3]).unwrap();
   assert_ne!(actual.rgba,previous.rgba);
   assert!(actual.rgba.chunks_exact(4).zip(previous.rgba.chunks_exact(4)).all(|(a,b)|a[3]==b[3]&&(a[..3]==[0;3])==(b[..3]==[0;3])));
  }
 }
 #[test]fn complete_source_scrub_keeps_footprint_and_no_fictitious_tall_forest(){
  let z=18;let tile=crate::tile::Tile::new(z,1<<17,(1<<17)-1).unwrap();let [a,b,_,_]=tile.bounds();
  let points:[[f64;2];5]=[[a+5.,b+5.],[a+80.,b+5.],[a+80.,b+80.],[a+5.,b+80.],[a+5.,b+5.]];let points=points.map(crate::tile::unproject);
  let raw=serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"natural":"scrub"},"geometry":{"type":"Polygon","coordinates":[points]}}]});
  let scene=Scene::new(serde_json::from_value(raw).unwrap()).unwrap();
  let style=Style{fill:[0.3,0.5,0.2,1.],scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,assets:Some(AssetPlacement{asset:Asset::ForestMix,spacing_m:6.,height_m:10.,min_zoom:15,detail_zoom:18,..Default::default()}),..Default::default()}),..Default::default()};
  let mut mesh=Mesh::default();let mut stats=SceneStats::default();scene.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut mesh,&mut stats).unwrap();
  assert_eq!(stats.surfaces,1);assert_eq!(stats.asset_instances,0);assert_eq!(stats.canopy_aggregated,0);
  assert_eq!(mesh.triangles().len(),2);assert!((0..2).all(|i|mesh.ground_profile(i)==GroundProfile::Scrub));
  let mut manual=style.clone();manual.scene3d.as_mut().unwrap().source_detail=false;
  assert_eq!(bytemuck::cast_slice::<_,u8>(&scene.vertices(tile,&style).unwrap()),bytemuck::cast_slice::<_,u8>(&scene.vertices(tile,&manual).unwrap()));
  let grid=super::super::oblique_terrain::TerrainGrid::from_meters([a,b],(b+100.)-b,2,2,vec![Some(0.),Some(2.),Some(3.),Some(5.)],0.).unwrap();
  grid.drape(&mut mesh,0,&mut 0).unwrap();
  assert!(!mesh.triangles().is_empty());assert!((0..mesh.triangles().len()).all(|i|mesh.ground_profile(i)==GroundProfile::Scrub&&mesh.is_draped(i)));
  let glb=super::super::live_scene::export(&mesh,[a,b,a+100.,b+100.],"model.glb").unwrap().glb;
  let json_len=u32::from_le_bytes(glb[12..16].try_into().unwrap())as usize;
  let meta:serde_json::Value=serde_json::from_slice(&glb[20..20+json_len]).unwrap();
  assert!(meta["extras"]["groundReflectance"].is_string());
 }
 #[test]fn terrain_clipping_retains_forest_material_marker(){
  let mut m=Mesh::default();paint_canopy_surface(&rect([0.,0.,10.,10.]),[55,95,58],1,&mut m).unwrap();
  let grid=super::super::oblique_terrain::TerrainGrid::from_meters([0.,0.],10.,2,2,vec![Some(0.),Some(2.),Some(3.),Some(5.)],0.).unwrap();
  grid.drape(&mut m,0,&mut 0).unwrap();assert!(!m.triangles().is_empty());assert!((0..m.triangles().len()).all(|i|m.is_canopy_surface(i)&&m.is_draped(i)));
 }
 #[test]fn expanded_cpu_source_does_not_falsely_report_reduced_forest(){
  let tile=crate::tile::Tile::new(19,1<<18,(1<<18)-1).unwrap();
  let bounds=tile.bounds();
  let input=|geometry|Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":geometry}]})).unwrap()).unwrap();
  let points=[[bounds[0]+5.,bounds[1]+5.],[bounds[0]+32.,bounds[1]+5.],[bounds[0]+32.,bounds[1]+32.],[bounds[0]+5.,bounds[1]+32.],[bounds[0]+5.,bounds[1]+5.]].map(crate::tile::unproject);
  let road=input(serde_json::json!({"type":"LineString","coordinates":[points[0],points[1]]}));
  let forest=input(serde_json::json!({"type":"Polygon","coordinates":[points]}));
  let base=Style{fill:[0.2,0.4,0.2,1.],scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,..Default::default()}),..Default::default()};
  let mut forest_style=base.clone();forest_style.scene3d.as_mut().unwrap().assets=Some(AssetPlacement{asset:Asset::ForestMix,spacing_m:7.,height_m:8.,min_zoom:15,detail_zoom:18,..Default::default()});
  let mut mesh=Mesh::for_full_source_raster(64*1024*1024);
  assert!(mesh.triangle_limit()>r::MAX_TRIANGLES+10000);
  for _ in 0..=r::MAX_TRIANGLES{mesh.triangle([[0.,0.,0.],[1.,0.,0.],[0.,1.,0.]],[1;3],0,false).unwrap();}
  let mut stats=SceneStats::default();
  road.append_oblique_mesh(tile,32.,&base,false,10.,1,&mut mesh,&mut stats).unwrap();
  assert_eq!(stats.forest_model_limited_layers,0,"a non-forest layer cannot reduce forest decoration");
  assert_eq!(stats.roads,1);
  let before=mesh.triangles().len();
  forest.append_oblique_mesh(tile,32.,&forest_style,false,10.,2,&mut mesh,&mut stats).unwrap();
  assert_eq!(stats.forest_model_limited_layers,0,"admitted expanded capacity must be honored");
  assert_eq!(stats.canopy_aggregated,1);
  assert!(stats.asset_instances>0);
  assert!(mesh.triangles().len()>before+2);
 }
 #[test]fn dense_model_budget_keeps_complete_forest_surface(){
  let tile=crate::tile::Tile::metatile(17,1<<16,(1<<16)-4,4).unwrap();let [a,b,c,d]=tile.bounds();
  let points:[[f64;2];5]=[[a,b],[c,b],[c,d],[a,d],[a,b]];let points=points.map(crate::tile::unproject);
  let raw=serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"natural":"wood"},"geometry":{"type":"Polygon","coordinates":[points]}}]});
  let scene=Scene::new(serde_json::from_value(raw).unwrap()).unwrap();let style=Style{fill:[0.2,0.4,0.2,1.],scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,assets:Some(AssetPlacement{asset:Asset::ForestMix,spacing_m:5.,height_m:8.,min_zoom:15,detail_zoom:18,..Default::default()}),..Default::default()}),..Default::default()};
  let mut mesh=Mesh::default();let mut stats=SceneStats::default();scene.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut mesh,&mut stats).unwrap();
  assert_eq!(stats.forest_model_limited_layers,1);assert_eq!(stats.asset_instances,0);assert_eq!(stats.canopy_aggregated,1);assert_eq!(mesh.triangles().len(),2);assert!((0..2).all(|i|mesh.is_canopy_surface(i)));
 }
}
