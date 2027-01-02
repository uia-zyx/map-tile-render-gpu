//! Typed, deterministic building-specific material semantics. Physical UVs are
//! assigned on the original building geometry before DEM grounding, and are
//! stable for adjacent tiles. No runtime external files or observed texture
//! claims are made for these illustrative material profiles.
use serde::{Deserialize,Serialize};
#[repr(u32)]
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum BuildingMaterial { #[default] Auto=0,Tiles=1,Metal=2,Copper=3,Concrete=4,Bitumen=5,Stone=6,Vegetation=7,Brick=8,Stucco=9,Wood=10,Glass=11 }
impl BuildingMaterial {
 /// Repeat size in real metres, not EPSG:3857 or screen pixels.
 pub fn repeat_m(self)->f64{match self{Self::Stone|Self::Brick=>2.,Self::Vegetation=>8.,_=>4.}}
}
/// Synthetic night-only emission on explicitly tagged faces: illustrative
/// facade panes or real selected light-fixture geometry. Never infer emission
/// from general glass material, roof glazing or observed illumination.
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum NightEmission{#[default] Off,Warm,Amber,Neutral,StreetLamp,EntranceLamp,VehicleHeadlight,VehicleTaillight}
impl NightEmission{
 /// Approximate self-emitted linear RGB, not point lights or indirect GI.
 pub fn radiance(self,night:bool)->[f32;3]{
  if !night{return [0.;3]}
  match self{Self::Off=>[0.;3],Self::Warm=>[0.87,0.44,0.13],Self::Amber=>[0.63,0.23,0.045],Self::Neutral=>[0.49,0.58,0.64],Self::StreetLamp=>[0.98,0.64,0.20],Self::EntranceLamp=>[0.95,0.59,0.17],Self::VehicleHeadlight=>[1.,0.94,0.75],Self::VehicleTaillight=>[1.,0.025,0.01]}
 }
 pub(super) fn blender_semantic(self)->Option<&'static str>{match self{Self::Off=>None,Self::Warm=>Some("window_warm"),Self::Amber=>Some("window_amber"),Self::Neutral=>Some("window_neutral"),Self::StreetLamp=>Some("street_lamp"),Self::EntranceLamp=>Some("entrance_lamp"),Self::VehicleHeadlight=>Some("vehicle_headlight"),Self::VehicleTaillight=>Some("vehicle_taillight")}}
 /// Window center in the original full, ungrounded building chart. Centimetre
 /// quantization and a building seed keep both triangles, winding and tiles
 /// coherent. This is a fixed synthetic occupancy pattern, not a time series.
 pub fn window_at(center:[f64;3],seed:u64)->Self{
  let q=center.map(|v|(v*100.).round() as i64 as u64);
  let h=hash(seed^q[0].rotate_left(17)^q[1].rotate_left(37)^q[2].rotate_left(51)^0x9cdb_7a40_8325_1109);
  if h%100>=42{return Self::Off}
  match (h>>19)%10{0=>Self::Neutral,1..=4=>Self::Amber,_=>Self::Warm}
 }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct MaterialSurface{
 pub kind:BuildingMaterial,
 /// Texture repeat coordinates in building-local physically scaled chart.
 pub uv:[[f32;2];3],
 pub repeat_m:f32,
 /// 0 disables texture while allowing semantic surface roughness.
 pub strength:f32,
 /// Explicit synthetic illumination semantic; independent of texture.
 pub night_emission:NightEmission,
}
impl MaterialSurface{
 /// Use for an existing light fixture face: the Auto kind is a sidecar-only
 /// marker, leaving its original layer paint and reflective profile alone.
 pub fn emitter(night_emission:NightEmission)->Self{Self{kind:BuildingMaterial::Auto,uv:[[0.;2];3],repeat_m:4.,strength:0.,night_emission}}
}
fn hash(mut h:u64)->u64{h=(h^(h>>30)).wrapping_mul(0xbf58476d1ce4e5b9);h=(h^(h>>27)).wrapping_mul(0x94d049bb133111eb);h^(h>>31)}
fn unit(h:u64)->f64{(h>>11)as f64/(1u64<<53)as f64}
pub fn parse_tag(v:Option<&str>)->Option<BuildingMaterial>{
 use BuildingMaterial::*;
 Some(match v?.trim().to_ascii_lowercase().replace([' ','-'],"_").as_str(){
 "roof_tiles"|"tiles"|"tile"|"clay"|"ceramic"|"terracotta"|"shingle"|"shingles"=>Tiles,
 "metal"|"tin"|"zinc"|"steel"|"aluminium"|"aluminum"|"corrugated_metal"|"sheet_metal"=>Metal,
 "copper"=>Copper,
 "concrete"|"cement"|"concrete_blocks"|"reinforced_concrete"|"gravel"=>Concrete,
 "bitumen"|"asphalt"|"tar"|"tar_paper"|"roofing_felt"|"membrane"=>Bitumen,
 "stone"|"natural_stone"|"slate"|"granite"|"sandstone"|"limestone"|"marble"|"rubble"=>Stone,
 "grass"|"green"|"living_roof"|"vegetation"|"green_roof"|"sedum"=>Vegetation,
 "brick"|"bricks"|"clinker"=>Brick,
 "stucco"|"plaster"|"render"|"rendered"|"painted"|"cement_render"=>Stucco,
 "wood"|"timber"|"wooden"|"boards"=>Wood,
 "glass"|"glazed"|"glazing"=>Glass,
 _=>return None,
 })
}
pub fn choose_roof(override_kind:BuildingMaterial,tag:Option<&str>,building:Option<&str>,pitched:bool,large:bool,seed:u64)->BuildingMaterial{
 use BuildingMaterial::*;
 if override_kind!=Auto{return override_kind}
 if let Some(k)=parse_tag(tag){return k}
 let b=building.unwrap_or("").to_ascii_lowercase();
 if matches!(b.as_str(),"industrial"|"warehouse"|"retail"|"hangar"|"garage"){return if seed%4==0{Bitumen}else{Metal}}
 if pitched{return if seed%5==0{Stone}else{Tiles}}
 if large{return [Concrete,Bitumen,Concrete,Metal,Concrete][(seed%5)as usize]}
 [Concrete,Bitumen,Tiles,Concrete,Stone][(seed%5)as usize]
}
pub fn choose_wall(override_kind:BuildingMaterial,tag:Option<&str>,building:Option<&str>,large:bool,seed:u64)->BuildingMaterial{
 use BuildingMaterial::*;
 if override_kind!=Auto{return override_kind}
 if let Some(k)=parse_tag(tag){return k}
 let b=building.unwrap_or("").to_ascii_lowercase();
 if matches!(b.as_str(),"industrial"|"warehouse"|"hangar"){return [Concrete,Metal,Concrete,Brick][(seed%4)as usize]}
 if matches!(b.as_str(),"church"|"cathedral"|"castle"|"chapel"){return if seed%3==0{Brick}else{Stone}}
 if matches!(b.as_str(),"office"|"commercial")&&large&&seed%4==0{return Glass}
 [Stucco,Concrete,Stucco,Brick,Stone,Stucco][(seed%6)as usize]
}
fn dot(a:[f64;3],b:[f64;3])->f64{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
fn sub(a:[f64;3],b:[f64;3])->[f64;3]{std::array::from_fn(|i|a[i]-b[i])}
fn cross(a:[f64;3],b:[f64;3])->[f64;3]{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn normal(a:[f64;3])->Option<[f64;3]>{let l=dot(a,a).sqrt();(l.is_finite()&&l>1e-10).then(||a.map(|x|x/l))}
/// Full feature chart anchored at a stable footprint coordinate. Roof slopes
/// follow the roof plane; vertical walls follow their edge tangent and height.
pub fn chart(kind:BuildingMaterial,v:[[f64;3];3],anchor:[f64;2],roof_axis:[f64;2],scale:f64,texture_scale:f64,seed:u64,strength:f64)->Option<MaterialSurface>{
 if kind==BuildingMaterial::Auto||!scale.is_finite()||scale<1.||!texture_scale.is_finite()||!(0.25..=4.).contains(&texture_scale)||!strength.is_finite(){return None}
 let mut n=normal(cross(sub(v[1],v[0]),sub(v[2],v[0])))?;
 let (t,b)=if n[2].abs()>0.45{
  if n[2]<0.{n=n.map(|x|-x)}
  let a=[roof_axis[0],roof_axis[1],0.];let d=dot(a,n);let t=normal(std::array::from_fn(|i|a[i]-d*n[i]))?;
  (t,cross(n,t))
 }else{
  let mut t=normal([n[1],-n[0],0.])?;if t[0]< -1e-9||(t[0].abs()<1e-9&&t[1]<0.){t=t.map(|x|-x)}
  (t,[0.,0.,1.])
 };
 let repeat=kind.repeat_m()*texture_scale;
 let projected=repeat*scale;
 let phase=[unit(hash(seed)),unit(hash(seed^0x9e3779b97f4a7c15))];
 let uv=v.map(|p|{let a=[p[0]-anchor[0],p[1]-anchor[1],p[2]];[(dot(a,t)/projected+phase[0])as f32,(dot(a,b)/projected+phase[1])as f32]});
 if uv.iter().flatten().any(|v|!v.is_finite()){return None}
 Some(MaterialSurface{kind,uv,repeat_m:repeat as f32,strength:strength.clamp(0.,1.)as f32,night_emission:NightEmission::Off})
}
// Small native CPU reference texture with smoothly band-limited frequencies.
// It does not purport to reproduce the actual GPU CC0 photo texture samples.
fn noise(p:[f64;2])->f64{
 let x=p[0].floor();let y=p[1].floor();let sx=p[0]-x;let sy=p[1]-y;let a=sx*sx*(3.-2.*sx);let b=sy*sy*(3.-2.*sy);
 let h=|i:f64,j:f64|unit(hash((i as i64 as u64).wrapping_mul(0x9e3779b97f4a7c15)^(j as i64 as u64).rotate_left(29)));
 let l=h(x,y)*(1.-a)+h(x+1.,y)*a;let r=h(x,y+1.)*(1.-a)+h(x+1.,y+1.)*a;l*(1.-b)+r*b
}
fn fade(foot:f64,freq:f64)->f64{((0.6-foot*freq)/0.42).clamp(0.,1.)}
fn seam(x:f64,freq:f64,width:f64,foot:f64)->f64{
 let cell=(x*freq).rem_euclid(1.);let d=cell.min(1.-cell);let smooth=(foot*freq*0.65).max(0.02);
 (1.-((d-width)/smooth).clamp(0.,1.))*fade(foot,freq)
}
fn stagger(uv:[f64;2],cols:f64,rows:f64,foot:f64)->f64{
 let y=(uv[1]*rows).floor();let x=uv[0]+if y.rem_euclid(2.)>0.5{0.5/cols}else{0.};
 seam(x,cols,0.038,foot).max(seam(uv[1],rows,0.035,foot))
}
/// Source palette remains the albedo base, including explicit colors. The
/// synthetic micro-pattern changes only reflectance, not camera projection.
pub fn shade_albedo(color:[u8;3],surface:&MaterialSurface,uv:[f64;2],footprint:f64)->[u8;3]{
 use BuildingMaterial::*;
 if surface.strength<=0.||surface.kind==Auto||uv.iter().any(|x|!x.is_finite())||!footprint.is_finite(){return color}
 let foot=footprint.abs();if foot>0.6/1.3{return color}let s=surface.strength as f64;
 let broad_weight=fade(foot,1.3);let detail_weight=fade(foot,9.);
 let broad=if broad_weight>0.{(noise([uv[0]*1.3,uv[1]*1.3])-0.5)*broad_weight}else{0.};
 let detail=if detail_weight>0.{(noise([uv[0]*9.,uv[1]*9.])-0.5)*detail_weight}else{0.};
 let (mul,channels): (f64,[f64;3])=match surface.kind{
 Tiles=>(1.+broad*0.21+detail*0.11-stagger(uv,9.,12.,foot)*0.20,[1.,1.,1.]),
 Metal=>(1.+broad*0.13+detail*0.035-seam(uv[0],4.,0.035,foot)*0.14,[1.,1.,1.]),
 Copper=>(1.+broad*0.20-seam(uv[0],4.,0.04,foot)*0.14,[1.-broad*0.07,1.+broad*0.10,1.+broad*0.04]),
 Concrete=>(1.+broad*0.19+detail*0.08-stagger(uv,2.,2.,foot)*0.05,[1.,1.,1.]),
 Bitumen=>(1.+broad*0.15+detail*0.035-seam(uv[1],3.,0.032,foot)*0.12,[1.,1.,1.]),
 Stone=>(1.+broad*0.16+detail*0.1-stagger(uv,4.,6.,foot)*0.18,[1.,1.,1.]),
 Vegetation=>(1.+broad*0.32+detail*0.24,[1.-broad*0.06,1.+broad*0.08,1.-broad*0.04]),
 Brick=>(1.+broad*0.14+detail*0.1+stagger(uv,9.,24.,foot)*0.12,[1.,1.,1.]),
 Stucco=>(1.+broad*0.10+detail*0.07,[1.,1.,1.]),
 Wood=>(1.+broad*0.18+detail*0.075-seam(uv[0],18.,0.03,foot)*0.16,[1.,1.,1.]),
 Glass=>(1.+broad*0.12-seam(uv[0],2.,0.025,foot)*0.15-seam(uv[1],2.,0.025,foot)*0.11,[1.,1.,1.]),
 Auto=>(1.,[1.;3]),
 };
 std::array::from_fn(|i|(color[i]as f64*(1.+s*(mul*channels[i]-1.))).round().clamp(0.,255.)as u8)
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn tags_override_and_auto_class(){assert_eq!(choose_roof(BuildingMaterial::Metal,Some("roof_tiles"),None,true,false,1),BuildingMaterial::Metal);assert_eq!(choose_wall(BuildingMaterial::Auto,Some("plaster"),None,false,1),BuildingMaterial::Stucco);assert_eq!(parse_tag(Some("green roof")),Some(BuildingMaterial::Vegetation));assert_eq!(parse_tag(Some("unknown_marker")),None);}
 #[test]fn uv_physical_and_shared_edge(){
  let a=[826000.,5423000.];let scale=(a[1]/6_378_137f64).cosh();let p=[a[0],a[1],0.];let q=[a[0]+4.*scale,a[1],0.];let r=[a[0],a[1]+4.*scale,0.];let s=[q[0],r[1],0.];
  let u=chart(BuildingMaterial::Tiles,[p,q,r],a,[1.,0.],scale,1.,4,1.).unwrap();let v=chart(BuildingMaterial::Tiles,[q,s,r],a,[1.,0.],scale,1.,4,1.).unwrap();
  assert!((u.uv[1][0]-u.uv[0][0]-1.).abs()<1e-5);assert_eq!(u.uv[1],v.uv[0]);assert_eq!(u.uv[2],v.uv[2]);
  let w=chart(BuildingMaterial::Metal,[p,q,[q[0],q[1],4.*scale]],a,[1.,0.],scale,2.,4,1.).unwrap();assert!((w.uv[2][1]-w.uv[0][1]-0.5).abs()<1e-5);
 }
 #[test]fn different_surfaces_and_antialias(){let c=[130,130,130];let mut a=MaterialSurface{kind:BuildingMaterial::Tiles,uv:[[0.;2];3],repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off};let x=shade_albedo(c,&a,[0.109,0.091],0.001);a.kind=BuildingMaterial::Metal;assert_ne!(shade_albedo(c,&a,[0.109,0.091],0.001),x);assert_eq!(shade_albedo(c,&a,[0.109,0.091],4.),c);a.strength=0.;assert_eq!(shade_albedo(c,&a,[0.4,0.9],0.001),c);}
}
