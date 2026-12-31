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
/// Tight query window for model placements, rather than maximum 300m building
/// padding: camera shift (<=tan 60°), cast-shadow displacement, model width.
pub fn asset_pad(opts:&AssetPlacement,z:u8,northing:f64)->f64{
 let scale=r::mercator_height(opts.height_m*1.3,northing.abs()+20_000.);
 (scale*4./r::metres_per_pixel(z)+12.).max(16.)
}
#[derive(Default)]
pub struct PlacementBudget{seen:HashSet<(i64,i64)>,candidates:usize,pub instances:usize}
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
   self.instances+=1;anyhow::ensure!(self.instances<=MAX_INSTANCES,"3D model instance budget; zoom in");
   emit(opts,p,z,order,hash,tint,mesh,false,elevation,ground.is_some(),heading)?;Ok(true)
 }
 pub fn scatter(&mut self,opts:&AssetPlacement,rings:&[Vec<[f64;2]>],bbox:[f64;4],source_bounds:[f64;4],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh)->anyhow::Result<usize>{
  self.scatter_grounded(opts,rings,bbox,source_bounds,z,order,tint,mesh,None)
 }
 pub fn scatter_grounded(&mut self,opts:&AssetPlacement,rings:&[Vec<[f64;2]>],bbox:[f64;4],source_bounds:[f64;4],z:u8,order:u32,tint:Option<[u8;3]>,mesh:&mut Mesh,ground:Option<&dyn Fn([f64;2])->Option<f64>>)->anyhow::Result<usize>{
  if z<opts.min_zoom||rings.is_empty(){return Ok(0)}
  let step=effective_spacing(opts,z);
  let minx=bbox[0].max(source_bounds[0]);let miny=bbox[1].max(source_bounds[1]);
  let maxx=bbox[2].min(source_bounds[2]);let maxy=bbox[3].min(source_bounds[3]);
  if minx>=maxx||miny>=maxy{return Ok(0)}
  let x0=(minx/step).floor() as i64;let x1=(maxx/step).floor() as i64;
  let y0=(miny/step).floor() as i64;let y1=(maxy/step).floor() as i64;
  let n=((x1-x0+1) as usize).saturating_mul((y1-y0+1) as usize);
  self.candidates=self.candidates.saturating_add(n);
  anyhow::ensure!(self.candidates<=MAX_CANDIDATES&&n.saturating_mul(rings.iter().map(Vec::len).sum::<usize>())<=MAX_RING_WORK,"3D vegetation placement budget; zoom in");
  let mut count=0;
  for y in y0..=y1{for x in x0..=x1{
   let hash=cell_hash(x,y,opts.seed);
   let p=[(x as f64+0.12+unit(hash)*0.76)*step,(y as f64+0.12+unit(mix(hash))*0.76)*step];
   if p[0]<minx||p[0]>maxx||p[1]<miny||p[1]>maxy||!inside_polygon(p,rings)||!self.seen.insert((x,y)){continue}
   let elevation=match ground{Some(sample)=>match sample(p).filter(|e|e.is_finite()){Some(e)=>e,None=>continue},None=>0.};
   self.instances+=1;anyhow::ensure!(self.instances<=MAX_INSTANCES,"3D vegetation instance budget; zoom in");
   emit(opts,p,z,order,hash,tint,mesh,true,elevation,ground.is_some(),None)?;count+=1;
  }}Ok(count)
 }
}
fn emit(opts:&AssetPlacement,p:[f64;2],z:u8,order:u32,hash:u64,tint:Option<[u8;3]>,mesh:&mut Mesh,scatter:bool,elevation:f64,terrain:bool,heading:Option<f64>)->anyhow::Result<()>{
 let model=model(opts.asset.model(hash));
 let variant=if opts.asset.vegetation(){0.78+unit(mix(hash^0x542a))*0.44}else{1.};
 let h=r::mercator_height(opts.height_m*variant,p[1]);
 // Kenney vehicle long axis is local Y. Clockwise from north on the source
 // maps to clockwise XY rotation. Other point assets retain seeded orientation.
 let angle=heading.filter(|h|matches!(opts.asset,Asset::Sedan|Asset::Van)&&h.is_finite()&&(0.0..360.).contains(h)).map(|h|-h.to_radians()).unwrap_or_else(||unit(mix(hash^0x9876))*std::f64::consts::TAU);let(s,c)=angle.sin_cos();
 let coord=|v:[i16;3]|{let x=v[0] as f64/4096.*h;let y=v[1] as f64/4096.*h;
  [p[0]+x*c-y*s,p[1]+x*s+y*c,elevation+v[2] as f64/4096.*h]};
 let full=z>=opts.detail_zoom&&(!scatter||effective_spacing(opts,z)>=8.||z>=21);
 let col=|color:[u8;3]|if let Some(t)=tint{std::array::from_fn(|i|((u16::from(color[i])+u16::from(t[i]))/2) as u8)}else{color};
 if full{
  for f in &model.faces{let v=[coord(model.vertices[f[0] as usize]),coord(model.vertices[f[1] as usize]),coord(model.vertices[f[2] as usize])];mesh.triangle(v,col(model.colors[f[3] as usize]),order,true)?;}
 }else if opts.asset.vegetation(){
  // Generalized canopy: 8 triangular facets, no per-pixel billboards or
  // expensive detail at overview scales. Ground polygons remain visible.
  let rad=if opts.asset.tree(){h*0.28}else{h*0.56};let top=[p[0],p[1],elevation+h];
  let color=col(if opts.asset.tree(){[78,119,63]}else{[91,129,66]});
  for i in 0..8{let a=i as f64*std::f64::consts::TAU/8.;let b=(i+1) as f64*std::f64::consts::TAU/8.;
   mesh.triangle([[p[0]+rad*a.cos(),p[1]+rad*a.sin(),elevation+h*0.45],[p[0]+rad*b.cos(),p[1]+rad*b.sin(),elevation+h*0.45],top],color,order,true)?;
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
 #[test]fn registry_is_bounded_and_variants_valid(){
  for m in models(){assert!(m.vertices.len()>3&&m.vertices.len()<10_000&&m.faces.len()>3&&m.faces.len()<10_000);assert!(m.faces.iter().all(|f| f[..3].iter().all(|v|(*v as usize)<m.vertices.len())&&(f[3] as usize)<m.colors.len()));assert_eq!(m.vertices.iter().map(|p|p[2]).min(),Some(0));assert_eq!(m.vertices.iter().map(|p|p[2]).max(),Some(4096));}
  for a in [Asset::ForestMix,Asset::Oak,Asset::Pine,Asset::Broadleaf,Asset::Bush,Asset::Grass,Asset::MeadowMix,Asset::HouseA,Asset::HouseB,Asset::Sedan,Asset::Van,Asset::Streetlight]{for seed in 0..3{assert!(!model(a.model(seed)).faces.is_empty());}}
  assert!(AssetPlacement{asset:Asset::Sedan,..Default::default()}.validate().is_err());
  assert!(AssetPlacement{asset:Asset::Sedan,placement:Placement::Points,..Default::default()}.validate().is_ok());
 }
 #[test]fn scatter_honors_holes_overlap_and_deterministic_grid(){
  let opts=AssetPlacement{spacing_m:10.,height_m:5.,min_zoom:15,detail_zoom:22,..Default::default()};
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

 #[test]fn source_vehicle_heading_aligns_long_axis(){
  let opts=AssetPlacement{asset:Asset::Sedan,placement:Placement::Points,min_zoom:15,detail_zoom:18,..Default::default()};
  let mut n=Mesh::default();let mut e=Mesh::default();let mut budget=PlacementBudget::default();
  budget.point_grounded_heading(&opts,[0.,0.],20,1,None,&mut n,None,Some(0.)).unwrap();
  budget.point_grounded_heading(&opts,[0.,0.],20,1,None,&mut e,None,Some(90.)).unwrap();
  let width=|m:&Mesh,a:usize|{let v=m.triangles().iter().flat_map(|t|t.vertices).map(|p|p[a]);v.clone().fold(f64::NEG_INFINITY,f64::max)-v.fold(f64::INFINITY,f64::min)};
  assert!(width(&n,0)<width(&n,1));assert!(width(&e,0)>width(&e,1));
 }

}
