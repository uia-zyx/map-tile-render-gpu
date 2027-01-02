//! Illustrative, deterministic building shapes and painted material variation.
//! Original footprints and supplied maximum heights are retained. The source
//! tags are hints, not measurements of actual appearance or imagery.
use serde::{Deserialize,Serialize};
use std::f64;
use super::oblique_raster::{Mesh,Point3,Triangle,MAX_TRIANGLES,metres_per_pixel};
use super::building_material::{self as material,BuildingMaterial};
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum RoofShape{#[default] Auto,Flat,Gabled,Hipped,Shed}
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,Serialize)]
#[serde(default,deny_unknown_fields)]
pub struct BuildingAppearance{pub seed:u32,pub variation:f64,pub roof_shape:RoofShape,pub roof_texture:bool,pub facade_windows:bool,pub detail_zoom:u8,pub roof_material:BuildingMaterial,pub wall_material:BuildingMaterial,pub texture_scale:f64,pub surface_texture:bool}
impl Default for BuildingAppearance{fn default()->Self{Self{seed:1,variation:0.8,roof_shape:RoofShape::Auto,roof_texture:true,facade_windows:true,detail_zoom:18,roof_material:BuildingMaterial::Auto,wall_material:BuildingMaterial::Auto,texture_scale:1.,surface_texture:true}}}
impl BuildingAppearance{pub fn validate(self)->anyhow::Result<()>{anyhow::ensure!(self.variation.is_finite()&&(0.0..=1.0).contains(&self.variation)&&(14..=22).contains(&self.detail_zoom)&&self.texture_scale.is_finite()&&(0.25..=4.).contains(&self.texture_scale),"invalid building appearance settings");Ok(())}}
#[derive(Default)]
pub struct Hints<'a>{pub building:Option<&'a str>,pub roof_shape:Option<&'a str>,pub roof_material:Option<&'a str>,pub roof_color:Option<&'a str>,pub wall_material:Option<&'a str>,pub wall_color:Option<&'a str>}
type RGB=[u8;3];
const TILES:[RGB;6]=[[145,98,80],[156,111,85],[130,92,76],[168,125,94],[113,88,81],[144,114,103]];
const METAL:[RGB;6]=[[124,131,129],[155,161,157],[108,119,124],[144,151,154],[167,169,157],[111,120,117]];
const FLAT:[RGB;6]=[[148,145,131],[163,159,148],[130,131,125],[183,181,165],[116,121,118],[153,151,149]];
const BITUMEN:[RGB;6]=[[105,108,104],[120,122,115],[101,103,101],[133,132,125],[115,116,112],[128,126,122]];
const STONE:[RGB;6]=[[155,152,138],[170,164,148],[144,147,143],[184,178,160],[160,155,145],[138,139,135]];
const COPPER:[RGB;6]=[[102,135,118],[115,143,128],[110,142,136],[129,147,128],[88,114,106],[132,149,139]];
const GREEN_ROOF:[RGB;6]=[[97,119,79],[112,129,86],[83,104,75],[122,133,98],[96,116,85],[130,138,101]];
const WALL:[RGB;6]=[[187,179,161],[172,163,148],[198,190,174],[155,151,143],[184,171,153],[178,178,171]];
const BRICK:[RGB;6]=[[166,127,105],[178,144,122],[152,112,96],[181,153,129],[155,126,113],[165,144,131]];
const WOOD:[RGB;6]=[[140,117,91],[164,146,119],[148,134,112],[128,120,102],[164,153,130],[158,141,120]];
const GLASS:[RGB;6]=[[95,113,124],[111,126,133],[118,131,136],[90,108,119],[128,139,145],[101,120,130]];
fn hash(mut h:u64)->u64{h=(h^(h>>30)).wrapping_mul(0xbf58476d1ce4e5b9);h=(h^(h>>27)).wrapping_mul(0x94d049bb133111eb);h^(h>>31)}
fn stable(rings:&[Vec<[f64;2]>],seed:u32)->u64{
 // Independent of feature draw order, ring start and winding; full building
 // geometry is required by the 3D source acquisition path.
 let r=&rings[0];let min=[0,1].map(|i|r.iter().map(|p|p[i]).fold(f64::INFINITY,f64::min));let max=[0,1].map(|i|r.iter().map(|p|p[i]).fold(f64::NEG_INFINITY,f64::max));
 hash(seed as u64^((min[0]*100.).round() as i64 as u64).rotate_left(17)^((min[1]*100.).round() as i64 as u64).rotate_left(31)^((max[0]*100.).round() as i64 as u64).rotate_left(47)^((max[1]*100.).round() as i64 as u64))
}
fn explicit_color(v:Option<&str>)->Option<RGB>{
 let s=v?.trim();if let Some(h)=s.strip_prefix('#'){if h.len()==6&&h.bytes().all(|b|b.is_ascii_hexdigit()){let n=u32::from_str_radix(h,16).ok()?;return Some([(n>>16)as u8,(n>>8)as u8,n as u8])}}
 Some(match s.to_ascii_lowercase().as_str(){"red"=>[161,88,77],"brown"=>[126,92,76],"grey"|"gray"=>[137,140,138],"white"=>[218,218,206],"black"=>[59,62,63],"green"=>[91,119,91],"blue"=>[100,123,150],"yellow"=>[202,181,120],"beige"=>[199,187,163],"silver"=>[169,173,170],_=>return None})
}
fn blend(a:RGB,b:RGB,t:f64)->RGB{std::array::from_fn(|i|((a[i]as f64*(1.-t)+b[i]as f64*t).round()).clamp(0.,255.)as u8)}
fn palette(a:&[RGB;6],h:u64,variation:f64)->RGB{blend(a[0],a[(h%6)as usize],variation)}
fn shade(c:RGB,f:f64)->RGB{c.map(|v|(v as f64*f).round().clamp(0.,255.)as u8)}
fn material_palette(kind:BuildingMaterial,roof:bool)->&'static [RGB;6]{
 use BuildingMaterial::*;match kind{Tiles=>&TILES,Metal=>&METAL,Copper=>&COPPER,Bitumen=>&BITUMEN,Concrete if roof=>&FLAT,Stone=>&STONE,Vegetation=>&GREEN_ROOF,Brick=>&BRICK,Wood=>&WOOD,Glass=>&GLASS,_=>&WALL}
}
fn color_for(opts:BuildingAppearance,h:&Hints,seed:u64,roof_kind:BuildingMaterial,wall_kind:BuildingMaterial,tint:Option<RGB>)->(RGB,RGB){
 let mut r=explicit_color(h.roof_color).unwrap_or(palette(material_palette(roof_kind,true),seed,opts.variation));let mut w=explicit_color(h.wall_color).unwrap_or(palette(material_palette(wall_kind,false),hash(seed),opts.variation));
 if let Some(t)=tint{if explicit_color(h.roof_color).is_none(){r=blend(r,t,0.30);}if explicit_color(h.wall_color).is_none(){w=blend(w,t,0.42);}}
 (r,w)
}
fn area(r:&[[f64;2]])->f64{let o=r[0];r.iter().zip(r.iter().cycle().skip(1)).map(|(a,b)|(a[0]-o[0])*(b[1]-o[1])-(b[0]-o[0])*(a[1]-o[1])).sum::<f64>()*0.5}
fn dist(a:[f64;2],b:[f64;2])->f64{(a[0]-b[0]).hypot(a[1]-b[1])}
fn midpoint(a:[f64;2],b:[f64;2])->[f64;2]{[(a[0]+b[0])*0.5,(a[1]+b[1])*0.5]}
fn lerp(a:Point3,b:Point3,t:f64)->Point3{std::array::from_fn(|i|a[i]+(b[i]-a[i])*t)}
fn pt(p:[f64;2],z:f64)->Point3{[p[0],p[1],z]}
/// Gabled/hipped/shed roofs require an accurate convex, orthogonal footprint.
/// Nonrectangular buildings (including holes) retain exact triangulated flat roof.
fn rectangle(rings:&[Vec<[f64;2]>])->Option<[[f64;2];4]>{
 if rings.len()!=1{return None}let mut p=rings[0].clone();p.dedup();if p.len()>1&&p.first()==p.last(){p.pop();}if p.len()!=4{return None}
 if area(&p)<0.{p.reverse()}let e:Vec<_>=(0..4).map(|i|[p[(i+1)%4][0]-p[i][0],p[(i+1)%4][1]-p[i][1]]).collect();
 for i in 0..4{let a=e[i];let b=e[(i+1)%4];let l=a[0].hypot(a[1]);let m=b[0].hypot(b[1]);if l<1.||m<1.||(a[0]*b[0]+a[1]*b[1]).abs()>l*m*0.06||(a[0]*b[1]-a[1]*b[0])<=0.{return None}}
 // Canonical long edge and world-order tiebreaker, stable after ring rotation.
 let l=dist(p[0],p[1]);let w=dist(p[1],p[2]);let mut starts=if l>w*1.0001{vec![0,2]}else if w>l*1.0001{vec![1,3]}else{vec![0,1,2,3]};
 starts.sort_by(|a,b|p[*a][0].total_cmp(&p[*b][0]).then(p[*a][1].total_cmp(&p[*b][1])));
 let i=starts[0];Some(std::array::from_fn(|j|p[(i+j)%4]))
}
fn choose_shape(opts:BuildingAppearance,h:&Hints,seed:u64,large:bool,rect:bool)->RoofShape{
 if !rect{return RoofShape::Flat}
 if opts.roof_shape!=RoofShape::Auto{return opts.roof_shape}
 if let Some(s)=h.roof_shape{return match s{"gabled"=>RoofShape::Gabled,"hipped"=>RoofShape::Hipped,"skillion"|"shed"=>RoofShape::Shed,_=>RoofShape::Flat}}
 if large||matches!(h.building,Some("industrial"|"warehouse"|"office"|"commercial"|"apartments"|"retail")){return if seed%9==0{RoofShape::Shed}else{RoofShape::Flat}}
 match seed%8{0|1=>RoofShape::Flat,2|3|4=>RoofShape::Gabled,5|6=>RoofShape::Hipped,_=>RoofShape::Shed}
}
fn shadow(v:[Point3;3])->[Point3;3]{v.map(|p|[p[0]+0.48/0.794*p[2],p[1]+0.37/0.794*p[2],0.])}
fn solid(mesh:&mut Mesh,mut v:[Point3;3],color:RGB,order:u32,roof:bool,cast:bool)->anyhow::Result<()>{
 if roof{let a=v[0];let b=v[1];let c=v[2];if (b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])<0.{v.swap(1,2)}}
 if roof{mesh.roof_triangle(v,color,order)?;}else{mesh.triangle(v,color,order,true)?;}
 if cast&&!mesh.dem_surface(){mesh.add(Triangle{vertices:shadow(v),color:[0;3],order:0,lit:false,shadow:true})?;}Ok(())
}
fn quad(mesh:&mut Mesh,v:[Point3;4],c:RGB,o:u32,roof:bool,cast:bool)->anyhow::Result<()>{solid(mesh,[v[0],v[1],v[2]],c,o,roof,cast)?;solid(mesh,[v[0],v[2],v[3]],c,o,roof,cast)}
/// Texture in true mesh albedo: gently varied panel strips, not geometric
/// displacement or camera-space paint. Bounded and stable in full footprint.
fn roof_panel(mesh:&mut Mesh,v:[Point3;4],c:RGB,o:u32,n:usize,seed:u64,variation:f64)->anyhow::Result<()>{
 for i in 0..n{let a=i as f64/n as f64;let b=(i+1)as f64/n as f64;let f=1.+(((hash(seed^i as u64)%17)as f64-8.)/100.)*variation;quad(mesh,[lerp(v[0],v[1],a),lerp(v[0],v[1],b),lerp(v[3],v[2],b),lerp(v[3],v[2],a)],shade(c,f),o,true,true)?;}Ok(())
}
fn wall(mesh:&mut Mesh,a:[f64;2],b:[f64;2],za:f64,zb:f64,c:RGB,o:u32,windows:bool,mpp:f64,seed:u64,building_seed:u64,variation:f64,cell_cap:usize,glass_faces:&mut Vec<(usize,material::NightEmission)>)->anyhow::Result<()>{
 let len=dist(a,b);if len<1e-8{return Ok(())}
 let v=[pt(a,0.),pt(b,0.),pt(b,zb),pt(a,za)];
 // Wall texture is made of dark inset-looking window quads on subdivided
 // wall panels, not applied as coplanar decals. No false openings in mesh.
 let h=za.min(zb);let cols=((len/4.).floor().clamp(1.,6.)as usize).min(cell_cap.max(1));let rows=((h/3.5).floor().clamp(1.,4.)as usize).min((cell_cap/cols).max(1));
 let pixels=(len/cols as f64).min(h/rows as f64)/mpp;
 let budget=mesh.triangles().len()+cols*rows*18+16<MAX_TRIANGLES;
 if !windows||cell_cap==0||h<2.8||len<3.5||pixels<7.||!budget{return quad(mesh,v,c,o,false,true)}
 // Upper trapezoid above wall detail is needed for shed/gable variants.
 if za>h+1e-8||zb>h+1e-8{quad(mesh,[pt(a,h),pt(b,h),pt(b,zb),pt(a,za)],c,o,false,true)?;}
 let win=blend([65,84,94],[104,117,122],((hash(seed)%100)as f64)/100.);
 let u=|x:f64,z:f64|[a[0]+(b[0]-a[0])*x,a[1]+(b[1]-a[1])*x,z];
 for j in 0..rows{for i in 0..cols{
  let x0=i as f64/cols as f64;let x1=(i+1)as f64/cols as f64;let y0=j as f64*h/rows as f64;let y1=(j+1)as f64*h/rows as f64;
  let scale=(a[1]/6_378_137.).cosh();let hw=((x1-x0)*0.26).min(1.25*scale/len);let wmid=(x0+x1)*0.5;let xa=wmid-hw;let xb=wmid+hw;let hh=((y1-y0)*0.215).min(1.*scale);let hmid=y0+(y1-y0)*0.525;let ya=hmid-hh;let yb=hmid+hh;
  let tone=shade(c,1.+((hash(seed^(i as u64).rotate_left(7)^j as u64)%7)as f64-3.)*0.012*variation);
  for (part,(x0,x1,y0,y1,col)) in [(x0,x1,y0,ya,tone),(x0,x1,yb,y1,tone),(x0,xa,ya,yb,tone),(xb,x1,ya,yb,tone),(xa,xb,ya,yb,win)].into_iter().enumerate(){
   let start=mesh.triangles().len();
   quad(mesh,[u(x0,y0),u(x1,y0),u(x1,y1),u(x0,y1)],col,o,false,false)?;
   if part==4{let light=material::NightEmission::window_at(u(wmid,hmid),building_seed);glass_faces.extend((start..mesh.triangles().len()).map(|face|(face,light)));}
  }
 }}
 // Cast only the original wall silhouette.
 if !mesh.dem_surface(){for t in [[v[0],v[1],v[2]],[v[0],v[2],v[3]]]{mesh.add(Triangle{vertices:shadow(t),color:[0;3],order:0,lit:false,shadow:true})?;}}
 Ok(())
}
// These are bounded illustrative features on roofs, not an inventory of
// equipment observed in imagery. One maximum-elevation unit preserves the
// existing building height; the inferred deck is a small distance below it.
const MAX_ROOF_DETAILS:usize=10;
const MAX_ROOF_CANDIDATES:usize=64;
const MAX_DETAIL_EDGES:usize=160;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum RooftopKind{Hvac,Skylight,Vent,Utility,Membrane,Parapet}
#[derive(Clone,Copy,Debug)]
struct Rooftop{center:[f64;2],axis:[f64;2],half:[f64;2],kind:RooftopKind,ratio:f64,seed:u64}
impl Rooftop{
 fn corners(self,margin:f64)->[[f64;2];4]{
  let u=self.axis;let v=[-u[1],u[0]];let a=self.half[0]+margin;let b=self.half[1]+margin;
  [(-a,-b),(a,-b),(a,b),(-a,b)].map(|(x,y)|[self.center[0]+u[0]*x+v[0]*y,self.center[1]+u[1]*x+v[1]*y])
 }
 fn local(self,p:[f64;2])->[f64;2]{let d=[p[0]-self.center[0],p[1]-self.center[1]];[d[0]*self.axis[0]+d[1]*self.axis[1],-d[0]*self.axis[1]+d[1]*self.axis[0]]}
 fn radius(self)->f64{self.half[0].hypot(self.half[1])}
}
fn ring_contains(p:[f64;2],ring:&[[f64;2]])->bool{
 if ring.len()<3{return false}
 let mut inside=false;let mut a=ring[ring.len()-1];
 for &b in ring{
  if (a[1]>p[1])!=(b[1]>p[1])&&p[0]<(b[0]-a[0])*(p[1]-a[1])/(b[1]-a[1])+a[0]{inside=!inside;}
  a=b;
 }inside
}
fn inside_footprint(p:[f64;2],rings:&[Vec<[f64;2]>])->bool{rings.first().is_some_and(|r|ring_contains(p,r))&&!rings.iter().skip(1).any(|r|ring_contains(p,r))}
/// Exact slab segment/box test. A corner-only point-in-polygon test misses
/// concavities crossing a unit and a small courtyard entirely within it.
fn segment_hits_box(a:[f64;2],b:[f64;2],half:[f64;2])->bool{
 let(mut lo,mut hi)=(0f64,1f64);
 for k in 0..2{let d=b[k]-a[k];if d.abs()<1e-12{if a[k].abs()>half[k]{return false}}else{let x=(-half[k]-a[k])/d;let y=(half[k]-a[k])/d;lo=lo.max(x.min(y));hi=hi.min(x.max(y));if lo>hi{return false}}}
 true
}
fn fits_roof(q:Rooftop,margin:f64,rings:&[Vec<[f64;2]>])->bool{
 if !q.corners(margin).iter().all(|p|inside_footprint(*p,rings)){return false}
 let half=[q.half[0]+margin,q.half[1]+margin];
 !rings.iter().any(|r|r.iter().zip(r.iter().cycle().skip(1)).any(|(a,b)|segment_hits_box(q.local(*a),q.local(*b),half)))
}
fn roof_area(rings:&[Vec<[f64;2]>])->f64{
 area(&rings[0]).abs()-rings.iter().skip(1).filter(|r|r.len()>=3).map(|r|area(r).abs()).sum::<f64>()
}
fn ratio(seed:u64)->f64{(seed>>11)as f64/(1u64<<53)as f64}
/// Longest exterior edge gives a plausible, source-aligned equipment axis.
fn roof_axis(ring:&[[f64;2]])->([f64;2],[f64;2],[f64;2]){
 let mut best=([0f64;2],[0f64;2]);let mut len=0f64;
 for (&a,&b) in ring.iter().zip(ring.iter().cycle().skip(1)){
  let (a,b)=if a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).is_le(){(a,b)}else{(b,a)};
  let d=dist(a,b);if d>len+1e-7||(d>0.&&(d-len).abs()<1e-7&&(a[0],a[1])<(best.0[0],best.0[1])){best=(a,b);len=d;}
 }
 let axis=if len>1e-9{[(best.1[0]-best.0[0])/len,(best.1[1]-best.0[1])/len]}else{[1.,0.]};
 (axis,best.0,best.1)
}
fn plan_rooftop(rings:&[Vec<[f64;2]>],height:f64,scale:f64,mpp:f64,seed:u64,variation:f64)->Vec<Rooftop>{
 let mut out:Vec<Rooftop>=Vec::new();let a=roof_area(rings)/(scale*scale);
 let edges=rings.iter().map(Vec::len).sum::<usize>();
 if a<100.||height<3.*scale||variation<0.05||edges>MAX_DETAIL_EDGES||mpp/scale>2.0{return out}
 let r=&rings[0];let min=[0,1].map(|i|r.iter().map(|p|p[i]).fold(f64::INFINITY,f64::min));let max=[0,1].map(|i|r.iter().map(|p|p[i]).fold(f64::NEG_INFINITY,f64::max));
 let (axis,edge_a,edge_b)=roof_axis(r);
 let want=((a/105.).ceil()*variation.max(0.35)).ceil().clamp(1.,MAX_ROOF_DETAILS as f64)as usize;
 let clearance=0.25*scale;
 let no_overlap=|q:Rooftop,other:&[Rooftop]|other.iter().all(|p|dist(q.center,p.center)>q.radius()+p.radius()+clearance);
 for attempt in 0..MAX_ROOF_CANDIDATES{
  if out.len()>=want{break}
  let h=hash(seed^(attempt as u64).wrapping_mul(0x9e3779b97f4a7c15));
  let center=[min[0]+(max[0]-min[0])*ratio(h),min[1]+(max[1]-min[1])*ratio(hash(h))];
  let kind=if out.is_empty(){if h%2==0{RooftopKind::Hvac}else{RooftopKind::Utility}}else{match h%8{0|1=>RooftopKind::Hvac,2|3=>RooftopKind::Skylight,4=>RooftopKind::Vent,5=>RooftopKind::Utility,_=>RooftopKind::Membrane}};
  let (x,y,z)=match kind{RooftopKind::Hvac=>(4.5,2.7,0.78),RooftopKind::Skylight=>(2.8,1.8,0.36),RooftopKind::Vent=>(1.4,1.25,0.7),RooftopKind::Utility=>(5.5,4.0,1.),RooftopKind::Membrane=>(7.2,4.2,0.06),_=>unreachable!()};
  let size=0.83+ratio(hash(h^0x21))*0.4;
  let axis=if h%4==0{[-axis[1],axis[0]]}else{axis};
  let q=Rooftop{center,axis,half:[(x*size*scale).max(mpp*1.6)*0.5,(y*size*scale).max(mpp*1.3)*0.5],kind,ratio:if out.is_empty(){1.}else{z},seed:h};
  if fits_roof(q,clearance,rings)&&no_overlap(q,&out){out.push(q);}
 }
 // An illustrative narrow curb/rim segment parallel to the source roof edge.
 // Never attempt an approximate full polygon inset that could cross holes.
 if !out.is_empty()&&out.len()<MAX_ROOF_DETAILS&&a>220.&&dist(edge_a,edge_b)>5.*scale{
  let mid=midpoint(edge_a,edge_b);let n=[-axis[1],axis[0]];
  for sign in [1.,-1.]{
   let q=Rooftop{center:[mid[0]+n[0]*sign*1.2*scale,mid[1]+n[1]*sign*1.2*scale],axis,half:[(dist(edge_a,edge_b)*0.22).min(5.5*scale),0.32*scale],kind:RooftopKind::Parapet,ratio:0.65,seed:hash(seed^0xf1)};
   if fits_roof(q,clearance,rings)&&no_overlap(q,&out){out.push(q);break}
  }
 }
 out
}
// Equipment faces intentionally do not use the building roof marker:
// georeferenced raster roof imagery belongs on the actual source deck only.
fn detail_face(mesh:&mut Mesh,v:[Point3;3],color:RGB,order:u32,cast:bool)->anyhow::Result<()>{
 mesh.triangle(v,color,order,true)?;
 if cast&&!mesh.dem_surface(){mesh.add(Triangle{vertices:shadow(v),color:[0;3],order:0,lit:false,shadow:true})?;}Ok(())
}
fn detail_quad(mesh:&mut Mesh,v:[Point3;4],c:RGB,o:u32,cast:bool)->anyhow::Result<()>{detail_face(mesh,[v[0],v[1],v[2]],c,o,cast)?;detail_face(mesh,[v[0],v[2],v[3]],c,o,cast)}
fn detail_box(mesh:&mut Mesh,corners:[[f64;2];4],base:f64,top:f64,color:RGB,o:u32,cast:bool)->anyhow::Result<()>{
 let a=corners.map(|p|pt(p,base));let b=corners.map(|p|pt(p,top));
 detail_quad(mesh,b,color,o,cast)?;
 for i in 0..4{let j=(i+1)%4;detail_quad(mesh,[a[i],a[j],b[j],b[i]],shade(color,0.77),o,cast)?;}
 Ok(())
}
fn emit_rooftop(mesh:&mut Mesh,q:Rooftop,deck:f64,height:f64,roof_color:RGB,order:u32)->anyhow::Result<()>{
 let rise=(height-deck)*q.ratio;let top=if q.ratio==1.{height}else{deck+rise};let corners=q.corners(0.);
 let color=match q.kind{
  RooftopKind::Hvac=>[175,176,168],
  RooftopKind::Skylight=>[68,99,112],
  RooftopKind::Vent=>[127,133,129],
  RooftopKind::Utility=>blend([181,181,173],roof_color,0.35),
  RooftopKind::Membrane=>shade(roof_color,if q.seed%2==0{0.78}else{1.15}),
  RooftopKind::Parapet=>[185,179,161],
 };
 let c=shade(color,0.94+ratio(hash(q.seed^0x6a))*0.12);
 if matches!(q.kind,RooftopKind::Hvac|RooftopKind::Vent){
  // Dark grille on a metal unit. Raise its true narrow cap to the same
  // maximum height and leave the body slightly below it (not a coplanar decal).
  let body=deck+rise*0.84;
  detail_box(mesh,corners,deck,body,c,order,true)?;
  let l=if q.kind==RooftopKind::Hvac{2}else{1};
  for i in 0..l{let mut cap=q;let x=(i as f64-(l-1)as f64*0.5)*q.half[0]*0.89;cap.center=[q.center[0]+q.axis[0]*x,q.center[1]+q.axis[1]*x];cap.half=[q.half[0]*if l==2{0.30}else{0.52},q.half[1]*0.62];detail_box(mesh,cap.corners(0.),body,top,[78,83,82],order,false)?;}
 }else{detail_box(mesh,corners,deck,top,c,order,!matches!(q.kind,RooftopKind::Membrane))?;}
 Ok(())
}
/// Subdivide only a small, bounded number of unusually large source roof
/// triangles into four flat panels. This adds subtle albedo structure without
/// inventing an outline or adding pixels from a satellite image.
fn roof_surface(mesh:&mut Mesh,roof:&[[f64;2]],height:f64,c:RGB,o:u32,seed:u64,scale:f64,detail:bool,variation:f64)->anyhow::Result<()>{
 let mut splits=if detail{8}else{0};
 for t in roof.chunks_exact(3){
  let [a,b,d]=[t[0],t[1],t[2]];let area=((b[0]-a[0])*(d[1]-a[1])-(d[0]-a[0])*(b[1]-a[1])).abs()*0.5/(scale*scale);
  if splits>0&&area>70.&&mesh.triangles().len()+16<MAX_TRIANGLES{
   splits-=1;let p=midpoint(a,b);let q=midpoint(b,d);let r=midpoint(d,a);
   for face in [[a,p,r],[p,b,q],[r,q,d],[p,q,r]]{
    let center=[(face[0][0]+face[1][0]+face[2][0])/3.,(face[0][1]+face[1][1]+face[2][1])/3.];let h=hash(seed^(center[0].round()as i64 as u64).rotate_left(21)^(center[1].round()as i64 as u64));
    let col=shade(c,1.+(ratio(h)-0.5)*0.035*variation);
    solid(mesh,face.map(|p|pt(p,height)),col,o,true,true)?;
   }
  }else{solid(mesh,[pt(a,height),pt(b,height),pt(d,height)],c,o,true,true)?;}
 }Ok(())
}
#[derive(Clone,Copy,Debug,Default)]
pub struct RoofGeometryHints<'a>{pub height_projected:Option<f64>,pub orientation:Option<&'a str>,pub direction:Option<f64>}
fn orient_roof(mut p:[[f64;2];4],shape:RoofShape,h:RoofGeometryHints)->[[f64;2];4]{
 if let Some(b)=h.direction.filter(|v|v.is_finite()){
  let rad=b.to_radians();let down=[rad.sin(),rad.cos()];
  let e=[p[1][0]-p[0][0],p[1][1]-p[0][1]];let f=[p[3][0]-p[0][0],p[3][1]-p[0][1]];
  let dot=|a:[f64;2],b:[f64;2]|(a[0]*b[0]+a[1]*b[1])/a[0].hypot(a[1]).max(1e-9);
  // Ridge along the edge perpendicular to the indicated downhill vector.
  if dot(e,down).abs()>dot(f,down).abs(){p.rotate_left(1);}
  if shape==RoofShape::Shed{let downhill=[p[0][0]-p[3][0],p[0][1]-p[3][1]];if dot(downhill,down)<0.{p.rotate_left(2);}}
 }else if matches!(shape,RoofShape::Gabled|RoofShape::Hipped)&&h.orientation.is_some_and(|s|s.eq_ignore_ascii_case("across")){p.rotate_left(1);}
 p
}
pub fn append(mesh:&mut Mesh,roof:&[[f64;2]],rings:&[Vec<[f64;2]>],height:f64,order:u32,z:u8,opts:BuildingAppearance,hints:Hints,tint:Option<RGB>)->anyhow::Result<()> {
 append_with_roof_geometry(mesh,roof,rings,height,order,z,opts,hints,tint,RoofGeometryHints::default())
}
pub fn append_with_roof_geometry(mesh:&mut Mesh,roof:&[[f64;2]],rings:&[Vec<[f64;2]>],height:f64,order:u32,z:u8,opts:BuildingAppearance,hints:Hints,tint:Option<RGB>,roof_hints:RoofGeometryHints)->anyhow::Result<()> {
 opts.validate()?;anyhow::ensure!(!rings.is_empty()&&rings[0].len()>=3&&height.is_finite()&&height>0.&&height<=4000.&&roof.len()%3==0,"invalid building geometry");
 let start=mesh.triangles().len();let mut glass_faces=Vec::new();let mut equipment=Vec::new();
 let seed=stable(rings,opts.seed);let r=rectangle(rings);let ground_scale=(rings[0][0][1]/6_378_137.).cosh();let large=area(&rings[0]).abs()/ground_scale.powi(2)>600.;
 let shape=if roof_hints.height_projected==Some(0.){RoofShape::Flat}else{choose_shape(opts,&hints,seed,large,r.is_some())};
 let roof_kind=material::choose_roof(opts.roof_material,hints.roof_material,hints.building,shape!=RoofShape::Flat,large,seed);
 let wall_kind=material::choose_wall(opts.wall_material,hints.wall_material,hints.building,large,hash(seed));
 let (roof_color,wall_color)=color_for(opts,&hints,seed,roof_kind,wall_kind,tint);
 let mpp=metres_per_pixel(z);let detail=z>=opts.detail_zoom;
 let edges=rings.iter().map(|r|r.windows(2).filter(|p|p[0]!=p[1]).count()+usize::from(r.first()!=r.last())).sum::<usize>().max(1);
 let cell_cap=if edges<=8{32/edges}else{0};
 if let Some(p)=r.filter(|_|shape!=RoofShape::Flat).map(|p|orient_roof(p,shape,roof_hints)){
  let width=dist(p[1],p[2]);let long=dist(p[0],p[1]);let rise=roof_hints.height_projected.filter(|h|h.is_finite()&&*h>0.&&*h<=height-0.1).unwrap_or_else(||(width*0.36).min(height*0.33));let eave=height-rise;let a=pt(p[0],eave);let b=pt(p[1],eave);let c=pt(p[2],eave);let d=pt(p[3],eave);
  let stripes=if detail&&opts.roof_texture{(long/(mpp*3.).max(1.5*ground_scale)).floor().clamp(1.,10.)as usize}else{1};
  let strips=if mesh.triangles().len()+stripes*8+32<MAX_TRIANGLES{stripes}else{1};
  let m0=midpoint(p[0],p[3]);let m1=midpoint(p[1],p[2]);
  match shape{
   RoofShape::Gabled|RoofShape::Hipped=>{
    let inset=if shape==RoofShape::Hipped{(width*0.42/long).min(0.35)}else{0.};
    let u=lerp(pt(m0,height),pt(m1,height),inset);let v=lerp(pt(m0,height),pt(m1,height),1.-inset);
    roof_panel(mesh,[a,b,v,u],roof_color,order,strips,seed,opts.variation)?;
    roof_panel(mesh,[c,d,u,v],roof_color,order,strips,hash(seed),opts.variation)?;
    let col=if shape==RoofShape::Hipped{roof_color}else{wall_color};
    solid(mesh,[b,c,v],col,order,shape==RoofShape::Hipped,true)?;
    solid(mesh,[d,a,u],col,order,shape==RoofShape::Hipped,true)?;
    for i in 0..4{wall(mesh,p[i],p[(i+1)%4],eave,eave,wall_color,order,detail&&opts.facade_windows,mpp,hash(seed^i as u64),seed,opts.variation,cell_cap,&mut glass_faces)?;}
   },
   RoofShape::Shed=>{
    let c=pt(p[2],height);let d=pt(p[3],height);roof_panel(mesh,[a,b,c,d],roof_color,order,strips,seed,opts.variation)?;
    let zs=[eave,eave,height,height];for i in 0..4{wall(mesh,p[i],p[(i+1)%4],zs[i],zs[(i+1)%4],wall_color,order,detail&&opts.facade_windows,mpp,hash(seed^i as u64),seed,opts.variation,cell_cap,&mut glass_faces)?;}
   },_=>unreachable!()
  }
 }else{
  // Full footprint and maximum height remain unchanged. The deck is lowered
  // only when a bounded in-footprint illustrative object reaches the existing
  // height. Complex roofs including courtyards are never extended.
  let mut units=if detail&&opts.roof_texture{plan_rooftop(rings,height,ground_scale,mpp,seed,opts.variation)}else{Vec::new()};
  if mesh.triangles().len()+units.len()*64+roof.len()/3*2+edges*4+32>=MAX_TRIANGLES{units.clear();}
  let deck=if units.is_empty(){height}else{height-(height*0.12).min(1.35*ground_scale)};
  // Rectangular flat roofs can carry bounded surface panels.
  if let Some(p)=r.filter(|_|detail&&opts.roof_texture){
   let n=(dist(p[0],p[1])/(mpp*3.).max(1.5*ground_scale)).floor().clamp(1.,10.)as usize;
   let n=if mesh.triangles().len()+n*4+32<MAX_TRIANGLES{n}else{1};
   roof_panel(mesh,p.map(|v|pt(v,deck)),roof_color,order,n,seed,opts.variation)?;
  }else{roof_surface(mesh,roof,deck,roof_color,order,seed,ground_scale,detail&&opts.roof_texture&&large,opts.variation)?;}
  for (j,p) in rings.iter().enumerate(){if p.len()<3{continue}let reverse=(area(p)<0.)!=(j>0);for i in 0..p.len(){let (mut a,mut b)=(p[i],p[(i+1)%p.len()]);if reverse{std::mem::swap(&mut a,&mut b)}wall(mesh,a,b,deck,deck,wall_color,order,detail&&opts.facade_windows,mpp,hash(seed^(j as u64).rotate_left(25)^i as u64),seed,opts.variation,cell_cap,&mut glass_faces)?;}}
  for unit in units{
   let a=mesh.triangles().len();emit_rooftop(mesh,unit,deck,height,roof_color,order)?;
   let kind=match unit.kind{RooftopKind::Hvac|RooftopKind::Vent=>BuildingMaterial::Metal,RooftopKind::Skylight=>BuildingMaterial::Glass,RooftopKind::Membrane=>BuildingMaterial::Bitumen,_=>BuildingMaterial::Concrete};
   equipment.push((a..mesh.triangles().len(),kind));
  }
 }
 // Attach semantic material charts per emitted face, preserving both the
 // actual roof-imagery marker and the drawn layer's ordered identity.
 let strength=if opts.surface_texture{0.55+0.45*opts.variation}else{0.};
 let anchor=[0,1].map(|i|rings[0].iter().map(|p|p[i]).fold(f64::INFINITY,f64::min));let (axis,_,_)=roof_axis(&rings[0]);
 for i in start..mesh.triangles().len(){
  let t=mesh.triangles()[i];if t.shadow{continue}
  let window=glass_faces.binary_search_by_key(&i,|(face,_)|*face).ok().map(|j|glass_faces[j].1);
  let kind=if window.is_some(){BuildingMaterial::Glass}else if let Some((_,kind))=equipment.iter().find(|(range,_)|range.contains(&i)){*kind}else if mesh.is_roof(i){roof_kind}else{wall_kind};
  let skin=material::chart(kind,t.vertices,anchor,axis,ground_scale,opts.texture_scale,seed,strength).map(|mut surface|{surface.night_emission=window.unwrap_or_default();surface});
  mesh.set_material_surface(i,skin);
 }
 Ok(())
}

/// One illustrative, building-attached exterior aperture on a deterministic
/// subset of occupied-compatible buildings. Never a surveyed lamp or a
/// screen-space dot; placement is restricted to the original exterior
/// wall. Blender can sample this true emissive mesh even when detailed
/// facade geometry is below the mapped viewing resolution.
pub(super) fn append_entrance_fixture(mesh:&mut Mesh,rings:&[Vec<[f64;2]>],height:f64,order:u32,building:Option<&str>)->anyhow::Result<()>{
 if !mesh.blender_night_fixtures(){return Ok(())}
 if building.is_some_and(|v|matches!(v,"garage"|"garages"|"shed"|"roof"|"ruins"|"barn"|"greenhouse"|"construction"|"transformer_tower"|"industrial"|"warehouse")){return Ok(())}
 let Some(ring)=rings.first().filter(|r|r.len()>=3)else{return Ok(())};
 let seed=stable(rings,0xa918_6f31);
 if seed%100>=45{return Ok(())}
 let scale=(ring[0][1]/6_378_137.).cosh();if height<2.8*scale{return Ok(())}
 // Longest real exterior edge, tie-broken by absolute world coordinates.
 let mut edges=ring.iter().enumerate().map(|(i,a)|(*a,ring[(i+1)%ring.len()])).filter(|(a,b)|dist(*a,*b)>=3.5*scale).collect::<Vec<_>>();
 edges.sort_by(|(a,b),(c,d)|dist(*c,*d).total_cmp(&dist(*a,*b)).then(a[0].min(b[0]).total_cmp(&c[0].min(d[0]))).then(a[1].min(b[1]).total_cmp(&c[1].min(d[1]))));
 let Some((a,b))=edges.first().copied()else{return Ok(())};
 let len=dist(a,b);let tangent=[(b[0]-a[0])/len,(b[1]-a[1])/len];
 let winding=if area(ring)>0.{1.}else{-1.};
 let outward=[winding*tangent[1],-winding*tangent[0]];
 let middle=[(a[0]+b[0])*0.5,(a[1]+b[1])*0.5];
 let z=height.mul_add(0.75,0.).min(2.6*scale);
 let p=|u:f64,v:f64|[middle[0]+(tangent[0]*u+outward[0]*v)*scale,middle[1]+(tangent[1]*u+outward[1]*v)*scale,z];
 // Aperture 36cm by 30cm, protrudes by 9–39cm. A real geometric emitter,
 // downward facing, no enlarged light at coarse map zooms.
 let mut q=[p(-0.18,0.09),p(0.18,0.09),p(0.18,0.39),p(-0.18,0.39)];
 if winding<0.{q.reverse();}
 for v in [[q[0],q[1],q[2]],[q[0],q[2],q[3]]]{
   mesh.triangle(v,[180,141,88],order,true)?;
   mesh.set_material_surface(mesh.triangles().len()-1,Some(material::MaterialSurface::emitter(material::NightEmission::EntranceLamp)));
 }
 Ok(())
}

#[cfg(test)]
mod tests{
 use super::*;
 fn footprint()->(Vec<[f64;2]>,Vec<Vec<[f64;2]>>){let r=vec![[10.,10.],[34.,10.],[34.,22.],[10.,22.]];(vec![r[0],r[1],r[2],r[0],r[2],r[3]],vec![r])}
 #[test]fn roof_preserves_exact_max_height_and_footprint(){
  let (t,r)=footprint();for shape in [RoofShape::Flat,RoofShape::Gabled,RoofShape::Hipped,RoofShape::Shed]{let mut m=Mesh::default();append(&mut m,&t,&r,12.,1,16,BuildingAppearance{roof_shape:shape,..Default::default()},Hints::default(),None).unwrap();
   let v:Vec<_>=m.triangles().iter().filter(|v|!v.shadow).flat_map(|t|t.vertices).collect();
   assert_eq!(v.iter().map(|p|p[2]).fold(0.,f64::max),12.);
   assert!(v.iter().all(|p|(10.0..=34.).contains(&p[0])&&(10.0..=22.).contains(&p[1])&&(0.0..=12.).contains(&p[2])));
   if shape!=RoofShape::Flat{assert!(v.iter().any(|p|p[2]>0.&&p[2]<12.));}
  }
 }
 #[test]fn complex_roofs_stay_flat_and_seed_color_repeatable(){
  let(t,mut r)=footprint();r.push(vec![[13.,13.],[16.,13.],[16.,16.],[13.,16.]]);
  assert!(rectangle(&r).is_none());
  let mut m=Mesh::default();let opts=BuildingAppearance{roof_shape:RoofShape::Gabled,..Default::default()};
  append(&mut m,&t,&r,12.,1,15,opts,Hints::default(),None).unwrap();
  assert!(m.triangles().iter().filter(|v|!v.shadow).all(|t|t.vertices.iter().all(|p|p[2]==0.||p[2]==12.)));
  let h=stable(&r,opts.seed);r[0].rotate_left(2);r[0].reverse();assert_eq!(h,stable(&r,opts.seed));
  assert_eq!(explicit_color(Some("#aabbCC")),Some([170,187,204]));assert_eq!(explicit_color(Some("javascript:")),None);
  assert!(BuildingAppearance{variation:2.,..opts}.validate().is_err());
 }
 #[test]fn facade_and_roof_texture_lod(){
  let(t,r)=footprint();let opts=BuildingAppearance{roof_shape:RoofShape::Hipped,detail_zoom:18,..Default::default()};let mut a=Mesh::default();let mut b=Mesh::default();
  append(&mut a,&t,&r,12.,1,17,opts,Hints::default(),None).unwrap();append(&mut b,&t,&r,12.,1,21,opts,Hints::default(),None).unwrap();
  assert!(b.triangles().len()>a.triangles().len()*2);assert!(b.triangles().iter().filter(|t|!t.shadow).map(|t|t.color).collect::<std::collections::BTreeSet<_>>().len()>5);
 }
 #[test]fn roof_units_stay_inside_concavity_and_holes_and_preserve_height(){
  let outer=vec![[0.,0.],[48.,0.],[48.,14.],[28.,14.],[28.,42.],[0.,42.]];
  let hole=vec![[8.,8.],[20.,8.],[20.,23.],[8.,23.]];
  let rings=vec![outer,hole];let a=plan_rooftop(&rings,13.,1.,0.6,42,0.8);
  assert!(!a.is_empty()&&a.len()<=MAX_ROOF_DETAILS);
  assert!(a[0].ratio==1.&&a.iter().all(|q|fits_roof(*q,0.25,&rings)));
  let b=plan_rooftop(&rings,13.,1.,0.6,42,0.8);assert_eq!(a[0].center,b[0].center);
  assert!(plan_rooftop(&rings,13.,1.,3.,42,0.8).is_empty());
  // A hole wholly enclosed by a box (all 4 corners inside outer) must reject it.
  let q=Rooftop{center:[14.,15.],axis:[1.,0.],half:[8.,9.],kind:RooftopKind::Utility,ratio:1.,seed:1};
  assert!(!fits_roof(q,0.,&rings));
  let mut m=Mesh::default();for q in &a{emit_rooftop(&mut m,*q,11.8,13.,[140;3],1).unwrap();}
  let p=m.triangles().iter().filter(|t|!t.shadow).flat_map(|t|t.vertices).collect::<Vec<_>>();
  assert_eq!(p.iter().map(|v|v[2]).fold(0.,f64::max),13.);
  assert!(p.iter().all(|v|inside_footprint([v[0],v[1]],&rings)&&v[2]>=11.8&&v[2]<=13.));
  assert!(m.triangles().len()<=MAX_ROOF_DETAILS*64);
 }
 #[test]fn detailed_flat_roof_is_opt_out_and_keeps_max_height(){
  let r=vec![[0.,0.],[46.,0.],[46.,30.],[0.,30.]];let t=vec![r[0],r[1],r[2],r[0],r[2],r[3]];let rings=vec![r];
  let mut a=Mesh::default();let mut b=Mesh::default();let opts=BuildingAppearance{roof_shape:RoofShape::Flat,detail_zoom:18,facade_windows:false,..Default::default()};
  append(&mut a,&t,&rings,15.,1,18,opts,Hints::default(),None).unwrap();
  append(&mut b,&t,&rings,15.,1,18,BuildingAppearance{roof_texture:false,..opts},Hints::default(),None).unwrap();
  assert!(a.triangles().len()>b.triangles().len());
  let tops=|mesh:&Mesh|mesh.triangles().iter().filter(|t|!t.shadow).flat_map(|t|t.vertices).map(|v|v[2]).fold(0.,f64::max);
  assert_eq!(tops(&a),15.);assert_eq!(tops(&b),15.);
 }

 #[test]fn material_profiles_follow_source_tags_and_independent_texture_toggle(){
  let (t,r)=footprint();let opts=BuildingAppearance{roof_shape:RoofShape::Gabled,roof_texture:false,facade_windows:false,..Default::default()};
  let mut m=Mesh::default();append(&mut m,&t,&r,12.,1,16,opts,Hints{roof_material:Some("copper"),wall_material:Some("brick"),..Default::default()},None).unwrap();
  for (i,t) in m.triangles().iter().enumerate(){if t.shadow{assert!(m.material_surface(i).is_none());}else{let s=m.material_surface(i).unwrap();assert_eq!(s.kind,if m.is_roof(i){BuildingMaterial::Copper}else{BuildingMaterial::Brick});assert!(s.strength>0.);}}
  let mut m=Mesh::default();append(&mut m,&t,&r,12.,1,16,BuildingAppearance{roof_material:BuildingMaterial::Metal,surface_texture:false,texture_scale:2.,..opts},Hints{roof_material:Some("copper"),..Default::default()},None).unwrap();
  for i in 0..m.triangles().len(){if m.is_roof(i){let s=m.material_surface(i).unwrap();assert_eq!(s.kind,BuildingMaterial::Metal);assert_eq!(s.repeat_m,8.);assert_eq!(s.strength,0.);}}
 }
 #[test]fn facade_windows_are_tagged_glass_not_wall_material(){
  let(t,r)=footprint();let mut m=Mesh::default();append(&mut m,&t,&r,12.,1,21,BuildingAppearance{roof_shape:RoofShape::Flat,roof_texture:false,wall_material:BuildingMaterial::Brick,..Default::default()},Hints::default(),None).unwrap();
  assert!(m.triangles().iter().enumerate().any(|(i,_)|m.material_surface(i).is_some_and(|s|s.kind==BuildingMaterial::Glass)));
  assert!(m.triangles().iter().enumerate().any(|(i,_)|m.material_surface(i).is_some_and(|s|s.kind==BuildingMaterial::Brick)));
 }

 #[test]fn synthetic_window_pairs_are_stable_night_only_and_not_roof_glass(){
  let ring=vec![[-12.,0.],[12.,0.],[12.,12.],[-12.,12.]];let roof=[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]];
  let opts=BuildingAppearance{roof_shape:RoofShape::Flat,roof_texture:false,roof_material:BuildingMaterial::Glass,wall_material:BuildingMaterial::Brick,surface_texture:false,..Default::default()};
  let draw=|ring:Vec<[f64;2]>|{let mut m=Mesh::default();append(&mut m,&roof,&[ring],12.,3,20,opts,Hints::default(),None).unwrap();m};
  let a=draw(ring.clone());let mut reordered=ring;reordered.rotate_left(2);reordered.reverse();let b=draw(reordered);
  let panes=|m:&Mesh|{let mut out=Vec::new();for i in 0..m.triangles().len(){
    if let Some(s)=m.material_surface(i){assert_eq!(s.night_emission.radiance(false),[0.;3]);
      if m.is_roof(i)||s.kind!=BuildingMaterial::Glass{assert_eq!(s.night_emission,material::NightEmission::Off);continue}
      let p=m.triangles()[i].vertices;let mut points=p.map(|q|q.map(|v|(v*1e4).round()as i64));points.sort();
      out.push((points,s.night_emission as u8));}}
    out.sort();out};
  let aw=panes(&a);let bw=panes(&b);assert!(!aw.is_empty());assert_eq!(aw,bw);
  let marked=(0..a.triangles().len()).filter(|&i|!a.is_roof(i)&&a.material_surface(i).is_some_and(|s|s.kind==BuildingMaterial::Glass))
    .map(|i|a.material_surface(i).unwrap().night_emission).collect::<Vec<_>>();
  assert!(marked.iter().any(|e|*e==material::NightEmission::Off));assert!(marked.iter().any(|e|*e!=material::NightEmission::Off));
  assert!(marked.chunks_exact(2).all(|p|p[0]==p[1]),"both actual pane triangles share occupancy");
 }
 #[test]fn facade_windows_emit_in_real_cpu_and_ray_renders_without_changing_day_or_seams(){
  use super::super::{oblique_raster as r,oblique_raytrace as ray,oblique_lighting};
  let ring=vec![[-12.,0.],[12.,0.],[12.,12.],[-12.,12.]];let roof=[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]];
  let opts=BuildingAppearance{roof_shape:RoofShape::Flat,roof_texture:false,surface_texture:false,wall_material:BuildingMaterial::Brick,..Default::default()};
  let make=|emitting:bool|{let mut m=Mesh::default();append(&mut m,&roof,&[ring.clone()],12.,3,20,opts,Hints::default(),None).unwrap();
    if !emitting{for i in 0..m.triangles().len(){if let Some(mut surface)=m.material_surface(i).copied(){surface.night_emission=material::NightEmission::Off;m.set_material_surface(i,Some(surface));}}}m};
  let a=make(true);let b=make(false);let mid=1<<19;let rect=r::TileRect::new(20,mid-1,mid-1,2).unwrap();let camera=r::Camera::new(45,90).unwrap();let bg=[120;3];
  let draw=|m:&Mesh,light|r::render_with_quality(m,rect,camera,bg,light,1).unwrap().rgba;
  assert_eq!(draw(&a,r::Lighting::Day),draw(&b,r::Lighting::Day));
  let night=draw(&a,r::Lighting::Night);let dark=draw(&b,r::Lighting::Night);let warm=|p:&[u8]|p[0]>150&&p[0]>p[1]&&p[1]>p[2];
  let changed=night.chunks_exact(4).zip(dark.chunks_exact(4)).filter(|(p,q)|p!=q).count();
  assert!(changed>20);assert!(night.chunks_exact(4).filter(|p|warm(p)).count()>20);
  assert_eq!(dark.chunks_exact(4).filter(|p|warm(p)).count(),0);
  let mut lit=night.clone();oblique_lighting::apply(&a,rect,camera,r::Lighting::Night,oblique_lighting::LightingOptions{quality:1,..Default::default()},&mut lit).unwrap();
  assert!(night.chunks_exact(4).zip(lit.chunks_exact(4)).filter(|(p,q)|warm(p)&&p==q).count()>20,"geometry lighting must not multiply away emission");
  for dy in 0..2u32{for dx in 0..2u32{let tile=r::render_with_quality(&a,r::TileRect::new(20,mid-1+dx,mid-1+dy,1).unwrap(),camera,bg,r::Lighting::Night,1).unwrap().rgba;
    for y in 0..256usize{let src=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&tile[y*1024..(y+1)*1024],&night[src..src+1024]);}}}
  let ray_draw=|m:&Mesh,light|ray::render_pbr(m,rect,camera,bg,light,1,ray::RayOptions::default(),&|_|Some(ray::RayMaterial{kind:4,..Default::default()}),&|_,rgb|rgb).unwrap().rgba;
  let ray_night=ray_draw(&a,r::Lighting::Night);let ray_dark=ray_draw(&b,r::Lighting::Night);
  assert!(ray_night.chunks_exact(4).filter(|p|warm(p)).count()>20);assert_eq!(ray_dark.chunks_exact(4).filter(|p|warm(p)).count(),0);
  assert_eq!(ray_draw(&a,r::Lighting::Day),ray_draw(&b,r::Lighting::Day));
  eprintln!("synthetic window fixture: CPU changed pixels {changed}; warm CPU {}, ray {}",night.chunks_exact(4).filter(|p|warm(p)).count(),ray_night.chunks_exact(4).filter(|p|warm(p)).count());
 }

 #[test]fn explicit_roof_height_and_ridge_orientation_are_geometric(){
  let (t,r)=footprint();let opts=BuildingAppearance{roof_shape:RoofShape::Gabled,roof_texture:false,facade_windows:false,..Default::default()};
  let mut m=Mesh::default();append_with_roof_geometry(&mut m,&t,&r,12.,1,16,opts,Hints::default(),None,RoofGeometryHints{height_projected:Some(4.),orientation:Some("across"),direction:None}).unwrap();
  let peaks:Vec<_>=m.triangles().iter().filter(|v|!v.shadow).flat_map(|t|t.vertices).filter(|v|v[2]==12.).collect();assert!(!peaks.is_empty());
  assert!(peaks.iter().all(|p|(p[0]-22.).abs()<1e-8));assert!(peaks.iter().any(|p|p[1]==10.)&&peaks.iter().any(|p|p[1]==22.));
  assert!(m.triangles().iter().filter(|v|!v.shadow).flat_map(|t|t.vertices).any(|p|p[2]==8.));
  let mut shed=Mesh::default();append_with_roof_geometry(&mut shed,&t,&r,12.,1,16,BuildingAppearance{roof_shape:RoofShape::Shed,..opts},Hints::default(),None,RoofGeometryHints{height_projected:Some(3.),orientation:None,direction:Some(90.)}).unwrap();
  let top:Vec<_>=shed.triangles().iter().filter(|v|!v.shadow).flat_map(|t|t.vertices).filter(|v|v[2]==12.).collect();assert!(top.iter().all(|p|(p[0]-10.).abs()<1e-8));
 }

}
