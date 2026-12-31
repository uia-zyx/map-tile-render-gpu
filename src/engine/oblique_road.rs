//! Optional physical carriageway appearance for 3D only. OSM width/lanes
//! are source attributes; class defaults and illustrative markings are not
//! a survey of traffic infrastructure.
use serde::{Deserialize,Serialize};
use super::oblique_raster::{Error,Mesh,mercator_height,metres_per_pixel};
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum Markings{#[default] None,Tagged,Illustrative}
#[derive(Clone,Debug,Deserialize,Serialize,PartialEq)]
#[serde(default,deny_unknown_fields)]
pub struct RoadAppearance{
 pub width_field:String,pub lanes_field:String,pub class_field:String,
 pub fixed_width_m:Option<f64>,pub fallback_width_m:Option<f64>,pub lane_width_m:f64,
 pub markings:Markings,pub marking_min_zoom:u8,
}
impl Default for RoadAppearance{fn default()->Self{Self{width_field:"width".into(),lanes_field:"lanes".into(),class_field:"highway".into(),fixed_width_m:None,fallback_width_m:None,lane_width_m:3.2,markings:Markings::None,marking_min_zoom:19}}}
impl RoadAppearance{
 pub fn validate(&self)->Result<(),Error>{
  let width=|v:f64|v.is_finite()&&(0.5..=60.).contains(&v);
  let field=|v:&str|!v.is_empty()&&v.len()<=128&&v.chars().all(|c|c.is_alphanumeric()||matches!(c,'_'|':'|'.'|'-'));
  if !self.fixed_width_m.is_none_or(width)||!self.fallback_width_m.is_none_or(width)||!self.lane_width_m.is_finite()||!(2.0..=4.5).contains(&self.lane_width_m)||!(16..=22).contains(&self.marking_min_zoom)||!field(&self.width_field)||!field(&self.lanes_field)||!field(&self.class_field){return Err(Error("invalid 3D physical road appearance"))}Ok(())
 }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum WidthSource{Authored,Tagged,Lanes,Estimated}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct ResolvedRoad{pub width_m:f64,pub source:WidthSource,pub lanes:Option<u8>,pub markings:bool}
#[derive(Clone,Copy,Default)]
pub struct Hints<'a>{
 pub class:Option<&'a str>,pub width:Option<f64>,pub lanes:Option<u8>,
 pub oneway:Option<&'a str>,pub lane_markings:Option<&'a str>,pub centreline:Option<&'a str>,
 pub surface:Option<&'a str>,pub tunnel:Option<&'a str>,
}
pub fn parse_width(s:&str)->Option<f64>{
 let s=s.trim();let (v,factor)=if let Some(v)=s.strip_suffix("ft"){(v,0.3048)}else if let Some(v)=s.strip_suffix("'"){(v,0.3048)}else if let Some(v)=s.strip_suffix("m"){(v,1.)}else{(s,1.)};
 v.trim().parse::<f64>().ok().map(|n|n*factor).filter(|n|n.is_finite()&&(0.5..=60.).contains(n))
}
pub fn parse_lanes(v:f64)->Option<u8>{(v.is_finite()&&v.fract()==0.&&(1. ..=16.).contains(&v)).then_some(v as u8)}
fn class_width(class:&str,oneway:bool)->Option<f64>{
 Some(match class{
 "motorway"=>if oneway{7.5}else{10.},"trunk"=>if oneway{7.}else{9.},"primary"=>if oneway{5.5}else{8.},"secondary"=>if oneway{4.8}else{7.},"tertiary"=>if oneway{4.}else{6.5},
 "motorway_link"|"trunk_link"|"primary_link"|"secondary_link"|"tertiary_link"=>4.5,
 "residential"|"unclassified"=>if oneway{3.5}else{5.5},"living_street"=>4.5,"service"=>3.5,"track"=>3.,
 "pedestrian"=>3.,"cycleway"=>2.5,"footway"=>1.8,"path"=>1.2,"steps"=>1.5,"bridleway"=>2.,"road"=>5.5,
 _=>return None,
 })
}
fn vehicular(c:&str)->bool{matches!(c,"motorway"|"trunk"|"primary"|"secondary"|"tertiary"|"motorway_link"|"trunk_link"|"primary_link"|"secondary_link"|"tertiary_link"|"residential"|"unclassified")}
fn positive(v:Option<&str>)->bool{matches!(v,Some("yes"|"true"|"1"))}
pub fn resolve(opts:&RoadAppearance,h:Hints<'_>)->Option<ResolvedRoad>{
 let class=h.class.unwrap_or("");let oneway=positive(h.oneway)||h.oneway==Some("-1");
 let class_default=class_width(class,oneway);
 let valid_width=h.width.filter(|w|w.is_finite()&&(0.5..=60.).contains(w));
 let lanes=h.lanes.filter(|n|(1..=16).contains(n));
 let (width,source)=if let Some(w)=opts.fixed_width_m{(w,WidthSource::Authored)}
 else if let Some(w)=valid_width{(w,WidthSource::Tagged)}
 else if let Some(lanes)=lanes{((f64::from(lanes)*opts.lane_width_m).clamp(0.5,60.),WidthSource::Lanes)}
 else if let Some(w)=opts.fallback_width_m{(w,WidthSource::Estimated)}
 else{(class_default?,WidthSource::Estimated)};
 let tagged=positive(h.lane_markings)||positive(h.centreline);
 let explicit_no=h.lane_markings==Some("no")||h.centreline==Some("no");
 let unpaved=matches!(h.surface,Some("gravel"|"ground"|"dirt"|"earth"|"sand"|"mud"|"unpaved"|"grass"|"fine_gravel"|"compacted"));
 let eligible=!explicit_no&&!positive(h.tunnel)&&width>=3.0&&lanes!=Some(1)&&(!oneway||lanes.is_some_and(|x|x>=2));
 // A tagged centerline can justify one divider even when lane count is
 // absent; no implied full lane count from a road class.
 let markings=eligible&&match opts.markings{Markings::None=>false,Markings::Tagged=>tagged,Markings::Illustrative=>tagged||(vehicular(class)&&!unpaved&&lanes.is_some_and(|n|n>=2))};
 Some(ResolvedRoad{width_m:width,source,lanes,markings})
}
/// Build physical carriageway and bounded optional divider strips. Dashed
/// phase uses a canonical segment direction and absolute world projection,
/// so clipped collinear source segments retain the same pattern.
pub fn append(mesh:&mut Mesh,points:&[[f64;2]],road:ResolvedRoad,opts:&RoadAppearance,northing:f64,z:u8,color:[u8;3],order:u32,clip:Option<[f64;4]>)->Result<usize,Error>{
 let scale=mercator_height(1.,northing);let width=road.width_m*scale;
 mesh.road(points,width,color,order)?;
 if !road.markings||z<opts.marking_min_zoom{return Ok(0)}
 let stripe=0.15*scale;
 // Skip sub-pixel strips instead of making them physically too wide.
 if stripe/metres_per_pixel(z)<0.18{return Ok(0)}
 let n=road.lanes.unwrap_or(2).clamp(2,8);
 let dash=3.*scale;let period=9.*scale;let mut count=0usize;
 for pair in points.windows(2){
  let [mut a,mut b]=[pair[0],pair[1]];
  if (b[0],b[1])<(a[0],a[1]){std::mem::swap(&mut a,&mut b);}
  let dx=b[0]-a[0];let dy=b[1]-a[1];let len=dx.hypot(dy);if len<stripe{continue}
  let u=[dx/len,dy/len];let normal=[-u[1],u[0]];let phase=(a[0]*u[0]+a[1]*u[1]).rem_euclid(period);
  let (mut lo,mut hi)=(0f64,len);
  if let Some(b)=clip{let pad=width*0.5+stripe;let min=[b[0]-pad,b[1]-pad];let max=[b[2]+pad,b[3]+pad];
   for i in 0..2{if u[i].abs()<1e-12{if a[i]<min[i]||a[i]>max[i]{lo=len;hi=0.;}}else{let p=(min[i]-a[i])/u[i];let q=(max[i]-a[i])/u[i];lo=lo.max(p.min(q));hi=hi.min(p.max(q));}}
   if lo>=hi{continue}
  }
  for lane in 1..n{let offset=width*(f64::from(lane)/f64::from(n)-0.5);if offset.abs()+stripe>width*0.5{continue}
   let mut t=((lo+phase)/period).floor()*period-phase;while t<hi{
    let start=t.max(lo);let end=(t+dash).min(hi);t+=period;
    if end-start<stripe*0.5{continue}
    if count>=4096{return Err(Error("3D road marking work budget exceeded; zoom in or disable markings"))}
    let p=|s:f64,v:f64|[a[0]+u[0]*s+normal[0]*(offset+v),a[1]+u[1]*s+normal[1]*(offset+v),0.];
    mesh.quad(p(start,stripe*0.5),p(end,stripe*0.5),p(end,-stripe*0.5),p(start,-stripe*0.5),[250,250,242],order,false)?;
    count+=1;
   }
  }
 }
 Ok(count)
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn source_priority_and_bounds(){
 let o=RoadAppearance::default();assert_eq!(parse_width("7.5 m"),Some(7.5));assert!((parse_width("12 ft").unwrap()-3.6576).abs()<1e-8);assert_eq!(parse_width("3;7"),None);assert_eq!(parse_lanes(2.5),None);
 let h=Hints{class:Some("primary"),width:Some(9.),lanes:Some(4),..Default::default()};let r=resolve(&o,h).unwrap();assert_eq!(r.width_m,9.);assert_eq!(r.source,WidthSource::Tagged);assert!(!r.markings);
 let r=resolve(&o,Hints{width:None,..h}).unwrap();assert_eq!(r.width_m,12.8);assert_eq!(r.source,WidthSource::Lanes);
 assert_eq!(resolve(&o,Hints{width:None,lanes:None,..h}).unwrap().width_m,8.);
 assert_eq!(resolve(&RoadAppearance{fixed_width_m:Some(5.),..o.clone()},h).unwrap().width_m,5.);
 assert!(resolve(&o,Hints{class:Some("river"),..Default::default()}).is_none());
 }
 #[test]fn explicit_marking_and_physical_width(){
 let opt=RoadAppearance{markings:Markings::Tagged,marking_min_zoom:18,..Default::default()};
 let h=Hints{class:Some("primary"),lanes:Some(2),..Default::default()};
 assert!(!resolve(&opt,h).unwrap().markings);let r=resolve(&opt,Hints{lane_markings:Some("yes"),..h}).unwrap();assert!(r.markings);
 let mut m=Mesh::default();m.set_dem_surface(true);let northing=7_000_000.;
 let count=append(&mut m,&[[0.,northing],[100.,northing]],r,&opt,northing,20,[100,100,100],2,None).unwrap();assert!(count>0);
 let road=m.triangles().iter().filter(|t|t.color==[100,100,100]).flat_map(|t|t.vertices).map(|p|p[1]);let (min,max)=road.fold((f64::INFINITY,f64::NEG_INFINITY),|(a,b),v|(a.min(v),b.max(v)));
 assert!(((max-min)/mercator_height(1.,northing)-r.width_m).abs()<1e-6);
 let mut absent=Mesh::default();assert_eq!(append(&mut absent,&[[0.,northing],[100.,northing]],r,&opt,northing,17,[100,100,100],2,None).unwrap(),0);
 }
 #[test]fn phase_is_stable_when_collinear_line_is_clipped(){
 let opt=RoadAppearance{markings:Markings::Illustrative,marking_min_zoom:18,..Default::default()};
 let r=resolve(&opt,Hints{class:Some("primary"),lanes:Some(2),..Default::default()}).unwrap();
 let make=|p:&[[f64;2]]|{let mut m=Mesh::default();m.set_dem_surface(true);append(&mut m,p,r,&opt,0.,20,[100,100,100],1,None).unwrap();m.triangles().iter().filter(|t|t.color==[250,250,242]).flat_map(|t|t.vertices).map(|p|p[0]).filter(|x|*x>=25.&&*x<=75.).collect::<Vec<_>>()};
 let full=make(&[[0.,0.],[100.,0.]]);let clipped=make(&[[20.,0.],[80.,0.]]);assert_eq!(full,clipped);
 }
 #[test]fn physical_road_markings_follow_terrain(){
  use super::super::oblique_terrain::TerrainGrid;
  let opt=RoadAppearance{fixed_width_m:Some(8.),markings:Markings::Tagged,marking_min_zoom:18,..Default::default()};
  let road=resolve(&opt,Hints{class:Some("primary"),lanes:Some(2),lane_markings:Some("yes"),..Default::default()}).unwrap();
  let grid=TerrainGrid::from_meters([-100.,-100.],100.,3,3,vec![Some(0.),Some(2.),Some(4.),Some(5.),Some(7.),Some(9.),Some(10.),Some(12.),Some(14.)],0.).unwrap();
  let mut m=Mesh::default();grid.append(&mut m,[90,120,70]).unwrap();let start=m.triangles().len();
  let n=append(&mut m,&[[-65.,-10.],[70.,30.]],road,&opt,0.,20,[80,80,80],2,None).unwrap();assert!(n>0);
  let mut work=0;grid.drape(&mut m,start,&mut work).unwrap();assert!(m.triangles().len()>start);
  let mut marking_seen=false;
  for i in start..m.triangles().len(){let t=m.triangles()[i];assert!(m.is_draped(i));marking_seen|=t.color==[250,250,242];
   for p in t.vertices{assert!((p[2]-grid.sample(p[0],p[1]).unwrap()-0.01).abs()<1e-6)}}
  assert!(marking_seen);
 }

 #[test]fn long_roads_only_build_visible_marking_intervals(){
 let opt=RoadAppearance{markings:Markings::Illustrative,marking_min_zoom:18,..Default::default()};
 let r=resolve(&opt,Hints{class:Some("primary"),lanes:Some(2),..Default::default()}).unwrap();
 let mut mesh=Mesh::default();mesh.set_dem_surface(true);
 let n=append(&mut mesh,&[[-100_000.,0.],[100_000.,0.]],r,&opt,0.,20,[100,100,100],1,Some([-100.,-10.,100.,10.])).unwrap();
 assert!(n>0&&n<40);
 }

}
