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
 /// Procedural illustrative vehicles per kilometre, never observed traffic.
 #[serde(skip_serializing_if="Option::is_none")]
 pub illustrative_vehicles_per_km:Option<f64>,
}
impl Default for RoadAppearance{fn default()->Self{Self{width_field:"width".into(),lanes_field:"lanes".into(),class_field:"highway".into(),fixed_width_m:None,fallback_width_m:None,lane_width_m:3.2,markings:Markings::None,marking_min_zoom:19,illustrative_vehicles_per_km:None}}}
impl RoadAppearance{
 pub fn validate(&self)->Result<(),Error>{
  let width=|v:f64|v.is_finite()&&(0.5..=60.).contains(&v);
  let field=|v:&str|!v.is_empty()&&v.len()<=128&&v.chars().all(|c|c.is_alphanumeric()||matches!(c,'_'|':'|'.'|'-'));
  if !self.fixed_width_m.is_none_or(width)||!self.fallback_width_m.is_none_or(width)||!self.lane_width_m.is_finite()||!(2.0..=4.5).contains(&self.lane_width_m)||!(16..=22).contains(&self.marking_min_zoom)||!field(&self.width_field)||!field(&self.lanes_field)||!field(&self.class_field)||self.illustrative_vehicles_per_km.is_some_and(|n|!n.is_finite()||!(0.0..=30.).contains(&n)){return Err(Error("invalid 3D physical road appearance"))}Ok(())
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
pub(super) fn class_width(class:&str,oneway:bool)->Option<f64>{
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
/// Optical appearance of known surface tags, or a conservative class-based
/// proxy when the tag is absent. This never changes the physical road width.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct RoadSkin {
 pub color:[u8;3],
 pub texture:Option<super::building_material::BuildingMaterial>,
}
pub fn optical_skin(base:[u8;3],h:Hints<'_>)->RoadSkin{
 use super::building_material::BuildingMaterial::{Bitumen,Concrete,Vegetation};
 let kind=h.surface.or_else(||match h.class{
  Some("motorway"|"trunk"|"primary"|"secondary"|"tertiary"|"motorway_link"|"trunk_link"|"primary_link"|"secondary_link"|"tertiary_link"|"residential"|"unclassified"|"living_street"|"service")=>Some("asphalt"),
  Some("track")=>Some("ground"),_=>None});
 // Mix inferred reflectance with authored palette, rather than replacing it.
 // Values are material proxies, not observed surface color.
 let (shade,weight,texture)=match kind{
  Some("asphalt"|"bitumen"|"paved"|"tar")=>([52,54,55],0.48,Some(Bitumen)),
  Some("concrete"|"concrete:plates"|"concrete:lanes")=>([140,139,132],0.58,Some(Concrete)),
  Some("paving_stones"|"sett"|"cobblestone"|"unhewn_cobblestone"|"stone")=>([129,122,111],0.58,None),
  Some("gravel"|"fine_gravel"|"compacted"|"pebblestone")=>([157,145,124],0.62,None),
  Some("ground"|"dirt"|"earth"|"unpaved"|"mud")=>([119,95,71],0.62,None),
  Some("sand")=>([183,163,116],0.68,None),
  Some("grass"|"grass_paver")=>([91,111,70],0.60,Some(Vegetation)),
  _=>return RoadSkin{color:base,texture:None},
 };
 let color=std::array::from_fn(|i|(f64::from(base[i])*(1.-weight)+f64::from(shade[i])*weight).round() as u8);
 RoadSkin{color,texture}
}
/// The native drape triangulates roads against DEM facets. Attach the aligned
/// repeat chart afterwards so every new asphalt face reaches the actual GLB
/// as the same licensed texture without modifying geometry or paint stripes.
pub fn apply_optical_skin(mesh:&mut Mesh,start:usize,anchor:[f64;2],northing:f64,skin:RoadSkin){
 use super::building_material::{MaterialSurface,NightEmission};
 let Some(kind)=skin.texture else{return};
 let repeat=kind.repeat_m();
 let projected=repeat*mercator_height(1.,northing);
 for i in start..mesh.triangles().len(){
  let t=mesh.triangles()[i];
  if t.shadow||t.color!=skin.color{continue}
  let uv=t.vertices.map(|p|[((p[0]-anchor[0])/projected) as f32,((p[1]-anchor[1])/projected) as f32]);
  if uv.iter().flatten().all(|v|v.is_finite()){
   mesh.set_material_surface(i,Some(MaterialSurface{kind,uv,repeat_m:repeat as f32,strength:0.65,night_emission:NightEmission::Off}));
  }
 }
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
/// Procedural decoration derived from full road geometry, not observed
/// vehicles, traffic conditions or routing. Keep source geometry untouched.
// At z15 a physical sedan is roughly one pixel long at mid-latitudes.
// Render a truthful small silhouette rather than omitting it (never upscale).
pub const VEHICLE_MIN_ZOOM:u8=15;
const VEHICLE_BASE_PER_LAYER:usize=384;
const VEHICLE_MAX_SEGMENTS:usize=500_000;
pub fn vehicle_order(layer_order:u32)->u32{0x10000+layer_order}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct IllustrativeVehicle{pub xy:[f64;2],pub heading_deg:f64,pub van:bool}
pub struct VehicleSampler{segments:usize,seen:std::collections::HashSet<(u64,u64)>,max_instances:usize,pub limited:bool}
impl Default for VehicleSampler{fn default()->Self{Self{segments:0,seen:Default::default(),max_instances:VEHICLE_BASE_PER_LAYER,limited:false}}}
fn mix(mut x:u64)->u64{x^=x>>30;x=x.wrapping_mul(0xbf58476d1ce4e5b9);x^=x>>27;x=x.wrapping_mul(0x94d049bb133111eb);x^(x>>31)}
fn unit(x:u64)->f64{(x>>11) as f64/(1u64<<53) as f64}
pub fn illustrative_vehicle_eligible(class:Option<&str>,tunnel:Option<&str>,bridge:Option<&str>,access:Option<&str>,motor_vehicle:Option<&str>)->bool{
 matches!(class,Some("motorway"|"trunk"|"primary"|"secondary"|"tertiary"|"motorway_link"|"trunk_link"|"primary_link"|"secondary_link"|"tertiary_link"|"residential"|"living_street"|"unclassified"|"service"))
 &&matches!(tunnel,None|Some("no"))&&matches!(bridge,None|Some("no"))
 &&!matches!(access,Some("no"|"private"|"agricultural"|"forestry"|"customers"))
 &&!matches!(motor_vehicle,Some("no"|"private"|"agricultural"|"forestry"|"customers"))
}
fn clip_segment(a:[f64;2],b:[f64;2],bounds:[f64;4],margin:f64)->Option<(f64,f64)>{
 let (mut lo,mut hi)=(0f64,1f64);
 for k in 0..2{let delta=b[k]-a[k];let min=bounds[k]-margin;let max=bounds[2+k]+margin;
  if delta.abs()<1e-12{if a[k]<min||a[k]>max{return None}}
  else{let t0=(min-a[k])/delta;let t1=(max-a[k])/delta;lo=lo.max(t0.min(t1));hi=hi.min(t0.max(t1));}
 }(lo<hi).then_some((lo,hi))
}
impl VehicleSampler{
 /// Keep the optional decoration admitted by physical mesh capacity, instead
 /// of imposing the fixed legacy 384 cars on an expanded full-source frame.
 pub fn for_mesh(mesh:&Mesh,z:u8)->Self{
  // More than 2000 triangles in a detailed imported car; the simple
  // silhouette uses at most 28. Reserve the majority of mesh for mapped
  // geometry; optional decorations must never consume the source budget.
  let faces=if z>=20{2100}else{28};
  let spare=mesh.triangle_limit().saturating_sub(mesh.triangles().len())/4/faces;
  let admitted=mesh.scaled_raster_work_limit(VEHICLE_BASE_PER_LAYER as u64) as usize;
  Self{max_instances:spare.min(admitted),..Default::default()}
 }
 /// World-stable full-line distance phase. Only visible/halo intervals are
 /// visited, without splitting original source features or accumulating
 /// unbounded samples from a long road. Reversing an ordinary two-way line
 /// yields the same illustrative distribution. No positions off the road.
 pub fn samples(&mut self,points:&[[f64;2]],road:ResolvedRoad,density:f64,z:u8,bounds:[f64;4],oneway:Option<&str>)->Vec<IllustrativeVehicle>{
  if self.limited||z<VEHICLE_MIN_ZOOM||!(0.0..=30.).contains(&density)||density==0.||road.width_m<3.0||points.len()<2{return vec![]}
  if points.len()>VEHICLE_MAX_SEGMENTS-self.segments{self.limited=true;return vec![]}
  self.segments+=points.len();
  let first=points[0];let last=points[points.len()-1];
  let reverse=(first[0],first[1])>(last[0],last[1])||(first==last&&(points[1][0],points[1][1])>(points[points.len()-2][0],points[points.len()-2][1]));
  let at=|i:usize|if reverse{points[points.len()-1-i]}else{points[i]};
  let distance=|a:[f64;2],b:[f64;2]|(b[0]-a[0]).hypot(b[1]-a[1])/mercator_height(1.,(a[1]+b[1])*0.5);
  let total=(0..points.len()-1).map(|i|distance(at(i),at(i+1))).sum::<f64>();
  if !total.is_finite()||!(25.0..=2_000_000.).contains(&total){return vec![]}
  let key=(0..points.len()).fold(mix(points.len() as u64),|h,i|{let p=at(i);mix(h^p[0].to_bits()^p[1].to_bits().rotate_left(21))});
  let step=1000./density;let phase=5.+unit(key)*step;let mut prefix=0.;let mut out=Vec::new();
  for i in 0..points.len()-1{
   let a=at(i);let b=at(i+1);let length=distance(a,b);
   if length<1e-6{continue}
   let dx=b[0]-a[0];let dy=b[1]-a[1];let projected=dx.hypot(dy);
   let scale=mercator_height(1.,(a[1]+b[1])*0.5);
   if let Some((lo,hi))=clip_segment(a,b,bounds,road.width_m*scale*0.5){
    let mut n=((prefix+lo*length-phase)/step).ceil().max(0.) as u64;
    let end=(prefix+hi*length).min(total-5.);
    while phase+n as f64*step<end{
     let distance=phase+n as f64*step;let identity=(key,n);let h=mix(key^n.wrapping_mul(0x9e3779b97f4a7c15));
     n+=1;
     let fraction=((distance-prefix)/length).clamp(0.,1.);
     // One-way follows the source direction; ordinary two-way placements
     // choose a seeded side. Unknown lane counts only justify a conservative
     // width-contained lane offset, not invented lane observations.
     let backwards=match oneway{Some("yes"|"true"|"1")=>reverse,Some("-1")=>!reverse,_=>h&1!=0};
     let sign=if backwards{-1.}else{1.};let side=if road.width_m>=5.5&&road.lanes!=Some(1){road.width_m*0.22*scale*sign}else{0.};
     let p=[a[0]+dx*fraction+dy/projected*side,a[1]+dy*fraction-dx/projected*side];
     if p[0]<bounds[0]||p[0]>bounds[2]||p[1]<bounds[1]||p[1]>bounds[3]{continue}
     // Deduplicate only identical full-road/sample geometry. Mutually
     // suppressing cars from *different* intersecting roads would make a
     // child tile depend on which unrelated road arrived in another halo.
     if self.seen.contains(&identity){continue}
     if self.seen.len()>=self.max_instances{self.limited=true;return out}
     self.seen.insert(identity);
     let heading=(dx.atan2(dy).to_degrees()+if backwards{180.}else{0.}).rem_euclid(360.);
     out.push(IllustrativeVehicle{xy:p,heading_deg:heading,van:h%10==0});
    }
   }
   prefix+=length;
  }
  out
 }
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn illustrative_vehicles_are_bounded_stable_and_inside_carriageway(){
  let road=resolve(&RoadAppearance::default(),Hints{class:Some("residential"),width:Some(8.),lanes:Some(2),..Default::default()}).unwrap();
  let line=[[0.,0.],[500.,0.],[1000.,0.]];
  let produce=|line:&[[f64;2]],bounds,z|VehicleSampler::default().samples(line,road,20.,z,bounds,None);
  let full=produce(&line,[-10.,-10.,1010.,10.],19);
  assert!(!full.is_empty()&&full.len()<30,"vehicle count {}",full.len());
  assert_eq!(full,produce(&[line[2],line[1],line[0]],[-10.,-10.,1010.,10.],21));
  let child=produce(&line,[250.,-10.,750.,10.],19);
  assert_eq!(child,full.iter().copied().filter(|v|(250.0..=750.0).contains(&v.xy[0])).collect::<Vec<_>>());
  assert!(full.iter().all(|v|v.xy[1].abs()<road.width_m*0.5&&(v.heading_deg==90.||v.heading_deg==270.)));
  assert_eq!(full,produce(&line,[-10.,-10.,1010.,10.],15));
  assert!(produce(&line,[-10.,-10.,1010.,10.],14).is_empty());
  assert!(!illustrative_vehicle_eligible(Some("footway"),None,None,None,None));
  assert!(!illustrative_vehicle_eligible(Some("primary"),Some("yes"),None,None,None));
  assert!(!illustrative_vehicle_eligible(Some("primary"),None,Some("yes"),None,None));
  assert!(!illustrative_vehicle_eligible(Some("service"),None,None,Some("private"),None));
  assert!(illustrative_vehicle_eligible(Some("primary"),None,None,None,None));
  let crossing=[[500.,-500.],[500.,500.]];
  let produce_both=|bounds,z|{let mut gen=VehicleSampler::default();let mut result=gen.samples(&line,road,20.,z,bounds,None);result.extend(gen.samples(&crossing,road,20.,z,bounds,None));result};
  let parent=produce_both([-10.,-510.,1010.,510.],19);
  let child=produce_both([250.,-125.,750.,125.],19);
  assert_eq!(child,parent.iter().copied().filter(|v|(250.0..=750.0).contains(&v.xy[0])&&(-125.0..=125.0).contains(&v.xy[1])).collect::<Vec<_>>(),"other roads do not change shared halo positions");
 }
 #[test]fn optical_skin_uses_tags_without_changing_geographic_width(){
  use super::super::building_material::BuildingMaterial;
  let base=[119,115,109];
  let h=Hints{class:Some("residential"),width:Some(5.5),..Default::default()};
  let asphalt=optical_skin(base,Hints{surface:Some("asphalt"),..h});
  let dirt=optical_skin(base,Hints{surface:Some("ground"),..h});
  assert_eq!(asphalt.texture,Some(BuildingMaterial::Bitumen));assert_ne!(asphalt.color,dirt.color);
  assert!(asphalt.color[0]<dirt.color[0]);
  assert_eq!(optical_skin(base,Hints{surface:Some("uncertain"),..h}),RoadSkin{color:base,texture:None});
  let road=resolve(&RoadAppearance::default(),h).unwrap();
  assert_eq!(road.width_m,5.5);
  let mut m=Mesh::default();m.set_dem_surface(true);
  append(&mut m,&[[0.,0.],[8.,0.]],road,&RoadAppearance::default(),0.,15,asphalt.color,2,None).unwrap();
  apply_optical_skin(&mut m,0,[0.,0.],0.,asphalt);
  for (i,t) in m.triangles().iter().enumerate(){
   let skin=m.material_surface(i).unwrap();assert_eq!(skin.kind,BuildingMaterial::Bitumen);
   for (v,uv) in t.vertices.iter().zip(skin.uv){assert!((f64::from(uv[0])*4.-v[0]).abs()<1e-6);assert!((f64::from(uv[1])*4.-v[1]).abs()<1e-6)}
  }
  let expanded=Mesh::for_full_source_raster(128*1024*1024);
  assert!(VehicleSampler::for_mesh(&expanded,15).max_instances>VEHICLE_BASE_PER_LAYER);
  assert!(VehicleSampler::for_mesh(&Mesh::default(),20).max_instances<VEHICLE_BASE_PER_LAYER);
 }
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
