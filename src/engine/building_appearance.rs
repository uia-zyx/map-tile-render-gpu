//! Illustrative, deterministic building shapes and painted material variation.
//! Original footprints and supplied maximum heights are retained. The source
//! tags are hints, not measurements of actual appearance or imagery.
use serde::{Deserialize,Serialize};
use std::f64;
use super::oblique_raster::{Mesh,Point3,Triangle,MAX_TRIANGLES,metres_per_pixel};
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum RoofShape{#[default] Auto,Flat,Gabled,Hipped,Shed}
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,Serialize)]
#[serde(default,deny_unknown_fields)]
pub struct BuildingAppearance{pub seed:u32,pub variation:f64,pub roof_shape:RoofShape,pub roof_texture:bool,pub facade_windows:bool,pub detail_zoom:u8}
impl Default for BuildingAppearance{fn default()->Self{Self{seed:1,variation:0.8,roof_shape:RoofShape::Auto,roof_texture:true,facade_windows:true,detail_zoom:18}}}
impl BuildingAppearance{pub fn validate(self)->anyhow::Result<()>{anyhow::ensure!(self.variation.is_finite()&&(0.0..=1.0).contains(&self.variation)&&(14..=22).contains(&self.detail_zoom),"invalid building appearance settings");Ok(())}}
#[derive(Default)]
pub struct Hints<'a>{pub building:Option<&'a str>,pub roof_shape:Option<&'a str>,pub roof_material:Option<&'a str>,pub roof_color:Option<&'a str>,pub wall_material:Option<&'a str>,pub wall_color:Option<&'a str>}
type RGB=[u8;3];
const TILES:[RGB;6]=[[145,98,80],[156,111,85],[130,92,76],[168,125,94],[113,88,81],[144,114,103]];
const METAL:[RGB;6]=[[124,131,129],[155,161,157],[108,119,124],[144,151,154],[167,169,157],[111,120,117]];
const FLAT:[RGB;6]=[[148,145,131],[163,159,148],[130,131,125],[183,181,165],[116,121,118],[153,151,149]];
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
fn color_for(opts:BuildingAppearance,h:&Hints,seed:u64,large:bool,shape:RoofShape,tint:Option<RGB>)->(RGB,RGB){
 let roof=match h.roof_material.unwrap_or("").to_ascii_lowercase().as_str(){"roof_tiles"|"tiles"|"clay"|"ceramic"|"terracotta"=>&TILES,"metal"|"tin"|"zinc"|"steel"|"copper"|"aluminium"=>&METAL,"slate"|"bitumen"|"concrete"|"asphalt"|"gravel"=>&FLAT,_ if matches!(h.building,Some("industrial"|"warehouse"|"retail"))=>&METAL,_ if shape!=RoofShape::Flat=>&TILES,_ if large&&seed%5==0=>&METAL,_ if seed%7==0=>&TILES,_=>&FLAT};
 let wall=match h.wall_material.unwrap_or("").to_ascii_lowercase().as_str(){"brick"=>&BRICK,"wood"|"timber"=>&WOOD,"glass"|"metal"=>&GLASS,_=>&WALL};
 let mut r=explicit_color(h.roof_color).unwrap_or(palette(roof,seed,opts.variation));let mut w=explicit_color(h.wall_color).unwrap_or(palette(wall,hash(seed),opts.variation));
 if let Some(t)=tint{r=blend(r,t,0.65);w=blend(w,t,0.65);}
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
 mesh.triangle(v,color,order,true)?;
 if cast&&!mesh.dem_surface(){mesh.add(Triangle{vertices:shadow(v),color:[0;3],order:0,lit:false,shadow:true})?;}Ok(())
}
fn quad(mesh:&mut Mesh,v:[Point3;4],c:RGB,o:u32,roof:bool,cast:bool)->anyhow::Result<()>{solid(mesh,[v[0],v[1],v[2]],c,o,roof,cast)?;solid(mesh,[v[0],v[2],v[3]],c,o,roof,cast)}
/// Texture in true mesh albedo: gently varied panel strips, not geometric
/// displacement or camera-space paint. Bounded and stable in full footprint.
fn roof_panel(mesh:&mut Mesh,v:[Point3;4],c:RGB,o:u32,n:usize,seed:u64,variation:f64)->anyhow::Result<()>{
 for i in 0..n{let a=i as f64/n as f64;let b=(i+1)as f64/n as f64;let f=1.+(((hash(seed^i as u64)%17)as f64-8.)/100.)*variation;quad(mesh,[lerp(v[0],v[1],a),lerp(v[0],v[1],b),lerp(v[3],v[2],b),lerp(v[3],v[2],a)],shade(c,f),o,true,true)?;}Ok(())
}
fn wall(mesh:&mut Mesh,a:[f64;2],b:[f64;2],za:f64,zb:f64,c:RGB,o:u32,windows:bool,mpp:f64,seed:u64,variation:f64,cell_cap:usize)->anyhow::Result<()>{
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
  for (x0,x1,y0,y1,col) in [(x0,x1,y0,ya,tone),(x0,x1,yb,y1,tone),(x0,xa,ya,yb,tone),(xb,x1,ya,yb,tone),(xa,xb,ya,yb,win)]{
   quad(mesh,[u(x0,y0),u(x1,y0),u(x1,y1),u(x0,y1)],col,o,false,false)?;
  }
 }}
 // Cast only the original wall silhouette.
 if !mesh.dem_surface(){for t in [[v[0],v[1],v[2]],[v[0],v[2],v[3]]]{mesh.add(Triangle{vertices:shadow(t),color:[0;3],order:0,lit:false,shadow:true})?;}}
 Ok(())
}
pub fn append(mesh:&mut Mesh,roof:&[[f64;2]],rings:&[Vec<[f64;2]>],height:f64,order:u32,z:u8,opts:BuildingAppearance,hints:Hints,tint:Option<RGB>)->anyhow::Result<()> {
 opts.validate()?;anyhow::ensure!(!rings.is_empty()&&rings[0].len()>=3&&height.is_finite()&&height>0.&&height<=4000.&&roof.len()%3==0,"invalid building geometry");
 let seed=stable(rings,opts.seed);let r=rectangle(rings);let ground_scale=(rings[0][0][1]/6_378_137.).cosh();let large=area(&rings[0]).abs()/ground_scale.powi(2)>600.;
 let shape=choose_shape(opts,&hints,seed,large,r.is_some());let (roof_color,wall_color)=color_for(opts,&hints,seed,large,shape,tint);
 let mpp=metres_per_pixel(z);let detail=z>=opts.detail_zoom;
 let edges=rings.iter().map(|r|r.windows(2).filter(|p|p[0]!=p[1]).count()+usize::from(r.first()!=r.last())).sum::<usize>().max(1);
 let cell_cap=if edges<=8{32/edges}else{0};
 if let Some(p)=r.filter(|_|shape!=RoofShape::Flat){
  let width=dist(p[1],p[2]);let long=dist(p[0],p[1]);let rise=(width*0.36).min(height*0.33);let eave=height-rise;let a=pt(p[0],eave);let b=pt(p[1],eave);let c=pt(p[2],eave);let d=pt(p[3],eave);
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
    for i in 0..4{wall(mesh,p[i],p[(i+1)%4],eave,eave,wall_color,order,detail&&opts.facade_windows,mpp,hash(seed^i as u64),opts.variation,cell_cap)?;}
   },
   RoofShape::Shed=>{
    let c=pt(p[2],height);let d=pt(p[3],height);roof_panel(mesh,[a,b,c,d],roof_color,order,strips,seed,opts.variation)?;
    let zs=[eave,eave,height,height];for i in 0..4{wall(mesh,p[i],p[(i+1)%4],zs[i],zs[(i+1)%4],wall_color,order,detail&&opts.facade_windows,mpp,hash(seed^i as u64),opts.variation,cell_cap)?;}
   },_=>unreachable!()
  }
 }else{
  // Preserve exact triangulated roofs including complex polygons and holes.
  // Rectangular flat roofs can carry bounded surface panels.
  if let Some(p)=r.filter(|_|detail&&opts.roof_texture){
   let n=(dist(p[0],p[1])/(mpp*3.).max(1.5*ground_scale)).floor().clamp(1.,10.)as usize;
   let n=if mesh.triangles().len()+n*4+32<MAX_TRIANGLES{n}else{1};
   roof_panel(mesh,p.map(|v|pt(v,height)),roof_color,order,n,seed,opts.variation)?;
  }else{for q in roof.chunks_exact(3){solid(mesh,[pt(q[0],height),pt(q[1],height),pt(q[2],height)],roof_color,order,true,true)?;}}
  for (j,p) in rings.iter().enumerate(){if p.len()<3{continue}let reverse=(area(p)<0.)!=(j>0);for i in 0..p.len(){let (mut a,mut b)=(p[i],p[(i+1)%p.len()]);if reverse{std::mem::swap(&mut a,&mut b)}wall(mesh,a,b,height,height,wall_color,order,detail&&opts.facade_windows,mpp,hash(seed^(j as u64).rotate_left(25)^i as u64),opts.variation,cell_cap)?;}}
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
}
