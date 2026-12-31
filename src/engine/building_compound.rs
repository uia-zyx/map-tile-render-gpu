//! Strict OSM Simple 3D Buildings dimensions and conservative same-source
//! compound-parent coverage. Partial/ambiguous coverage is deliberately retained.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum TopSource{Supplied,Levels,Estimated}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Dimensions{pub top_m:f64,pub base_m:f64,pub roof_m:Option<f64>,pub source:TopSource,pub capped:bool}
#[derive(Clone,Copy,Debug)]
pub struct HeightInput{pub top:Option<f64>,pub levels:Option<f64>,pub min_height:Option<f64>,pub min_level:Option<f64>,pub roof_height:Option<f64>,pub roof_levels:Option<f64>,pub fallback:f64,pub level_m:f64,pub cap:f64}
/// OSM min_height is the bottom elevation relative to ground, while height
/// is the top relative to ground. Levels include skipped floors and exclude
/// roof height. Invalid contradictory dimensions never invent a volume.
pub fn dimensions(i:HeightInput)->Option<Dimensions>{
 let valid=|n:f64|n.is_finite()&&n>=0.;
 let base=i.min_height.filter(|v|valid(*v)).or_else(||i.min_level.filter(|v|valid(*v)).map(|v|v*i.level_m)).unwrap_or(0.);
 let roof=i.roof_height.filter(|v|valid(*v)).or_else(||i.roof_levels.filter(|v|valid(*v)&&*v>0.).map(|v|v*i.level_m));
 let (top,source)=if let Some(h)=i.top.filter(|h|h.is_finite()&&*h>=0.5){(h,TopSource::Supplied)}
 else if let Some(levels)=i.levels.filter(|v|valid(*v)&&*v>=0.5){(levels*i.level_m+roof.unwrap_or(0.),TopSource::Levels)}
 else{(i.fallback.max(base+0.5),TopSource::Estimated)};
 let capped=top>i.cap;let top=top.min(i.cap);
 if !top.is_finite()||!base.is_finite()||base<0.||top-base<0.1{return None}
 // A roof cannot consume the entire supplied building volume; invalid
 // roof height falls back to the existing appearance shape estimation.
 let roof_m=roof.filter(|v|*v<=top-base-0.1);
 Some(Dimensions{top_m:top,base_m:base,roof_m,source,capped})
}
pub fn parse_length(s:&str)->Option<f64>{
 let t=s.trim();let n=t.strip_suffix("m").unwrap_or(t).trim().parse::<f64>().ok()?;
 (n.is_finite()&&n>=0.).then_some(n)
}
/// Bearing clockwise from north. Only numeric finite bearings or standard
/// 8 cardinal/intercardinal values; no guessed direction for unknown strings.
pub fn parse_direction(s:&str)->Option<f64>{
 let t=s.trim().to_ascii_uppercase();let n=match t.as_str(){"N"=>0.,"NNE"=>22.5,"NE"=>45.,"ENE"=>67.5,"E"=>90.,"ESE"=>112.5,"SE"=>135.,"SSE"=>157.5,"S"=>180.,"SSW"=>202.5,"SW"=>225.,"WSW"=>247.5,"W"=>270.,"WNW"=>292.5,"NW"=>315.,"NNW"=>337.5,_=>t.parse::<f64>().ok()?};
 (n.is_finite()&&(0.0..=360.).contains(&n)).then_some(n.rem_euclid(360.))
}
const MAX_PARTS:usize=24;
const MAX_TRIANGLES:usize=384;
const MAX_PAIR_WORK:usize=250_000;
pub fn cross(a:[f64;2],b:[f64;2],c:[f64;2])->f64{(b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])}
fn triangle_area(t:[[f64;2];3])->f64{cross(t[0],t[1],t[2]).abs()*0.5}
fn poly_area(p:&[[f64;2]])->f64{
 if p.len()<3{return 0.}
 p[1..].windows(2).map(|w|cross(p[0],w[0],w[1])).sum::<f64>().abs()*0.5
}
fn aabb(t:[[f64;2];3])->[f64;4]{[t.iter().map(|p|p[0]).fold(f64::INFINITY,f64::min),t.iter().map(|p|p[1]).fold(f64::INFINITY,f64::min),t.iter().map(|p|p[0]).fold(f64::NEG_INFINITY,f64::max),t.iter().map(|p|p[1]).fold(f64::NEG_INFINITY,f64::max)]}
fn pair_overlap(a:[[f64;2];3],mut b:[[f64;2];3])->f64{
 let x=aabb(a);let y=aabb(b);if x[2]<=y[0]||y[2]<=x[0]||x[3]<=y[1]||y[3]<=x[1]{return 0.}
 if cross(b[0],b[1],b[2])<0.{b.swap(1,2)}
 // Work in local coordinates for robust tiny triangles at world-scale XY.
 let o=a[0];let loc=|p:[f64;2]|[p[0]-o[0],p[1]-o[1]];
 let mut poly=a.map(loc).to_vec();let b=b.map(loc);
 for i in 0..3{
  if poly.len()<3{return 0.}
  let p=b[i];let q=b[(i+1)%3];let input=std::mem::take(&mut poly);
  let mut last=*input.last().unwrap();let mut d=cross(p,q,last);
  for v in input{let e=cross(p,q,v);let inside=e>=0.;if (d>=0.)!=inside{let div=d-e;if div!=0.{let t=d/div;poly.push([last[0]+(v[0]-last[0])*t,last[1]+(v[1]-last[1])*t]);}}if inside{poly.push(v)}last=v;d=e;}
 }
 poly_area(&poly)
}
fn total_area(t:&[[f64;2]])->f64{t.chunks_exact(3).map(|v|triangle_area([v[0],v[1],v[2]])).sum()}
fn overlaps(a:&[[f64;2]],b:&[[f64;2]],work:&mut usize)->Option<f64>{
 let mut area=0.;
 for u in a.chunks_exact(3){for v in b.chunks_exact(3){*work=work.saturating_add(1);if *work>MAX_PAIR_WORK{return None}area+=pair_overlap([u[0],u[1],u[2]],[v[0],v[1],v[2]]);}}
 Some(area)
}
/// Prove parent coverage using triangulated source geometry, including all
/// courtyard holes. Only ground-starting visible parts may be passed here.
/// Every used part must be wholly inside the parent. If one exact outline
/// covers it, or disjoint contained parts exactly sum to its area, return true.
/// Cross-layer, partial, overlapping, invalid or over-budget cases keep parent.
pub fn complete_parent(parent:&[[f64;2]],parts:&[&[[f64;2]]],work:&mut usize)->bool{
 if parent.is_empty()||parent.len()%3!=0||parent.len()/3>MAX_TRIANGLES||parts.is_empty()||parts.len()>MAX_PARTS{return false}
 let area=total_area(parent);if !area.is_finite()||area<=0.{return false}
 let epsilon=(area*1e-8).clamp(1e-5,0.005);
 let mut used:Vec<(&[[f64;2]],f64)>=Vec::new();let mut sum=0.;
 for &part in parts{
  if part.is_empty()||part.len()%3!=0||part.len()/3>MAX_TRIANGLES{continue}
  let a=total_area(part);if !a.is_finite()||a<=epsilon{continue}
  let Some(overlap)=overlaps(parent,part,work)else{return false};
  if (a-overlap).abs()>epsilon{continue}
  if (area-a).abs()<=epsilon{return true}
  used.push((part,a));sum+=a;
 }
 if (area-sum).abs()>epsilon{return false}
 for i in 0..used.len(){for j in i+1..used.len(){let Some(inter)=overlaps(used[i].0,used[j].0,work)else{return false};if inter>epsilon{return false}}}
 true
}
#[cfg(test)]mod tests{
 use super::*;
 fn rect(x:f64,y:f64,w:f64,h:f64)->Vec<[f64;2]>{let (a,b,c,d)=([x,y],[x+w,y],[x+w,y+h],[x,y+h]);vec![a,b,c,a,c,d]}
 #[test]fn osg_dimensions_are_total_not_thickness(){
  let inp=HeightInput{top:Some(13.),levels:None,min_height:Some(10.),min_level:Some(1.),roof_height:Some(1.2),roof_levels:None,fallback:10.,level_m:3.2,cap:300.};
  let d=dimensions(inp).unwrap();assert_eq!((d.base_m,d.top_m),(10.,13.));assert_eq!(d.roof_m,Some(1.2));
  let d=dimensions(HeightInput{top:None,levels:Some(5.),min_height:None,min_level:Some(2.),roof_height:Some(2.),..inp}).unwrap();assert_eq!((d.base_m,d.top_m),(6.4,18.));assert_eq!(d.source,TopSource::Levels);
  assert!(dimensions(HeightInput{top:Some(10.),min_height:Some(11.),..inp}).is_none());
  assert_eq!(parse_direction("NW"),Some(315.));assert_eq!(parse_direction("361"),None);assert_eq!(parse_length("10 m"),Some(10.));
 }
 #[test]fn suppress_only_proven_complete_ground_outline(){
  let p=rect(826000.,5423000.,20.,20.);let a=rect(826000.,5423000.,10.,20.);let b=rect(826010.,5423000.,10.,20.);let bad=rect(826009.,5423000.,10.,20.);
  assert!(complete_parent(&p,&[&p],&mut 0));
  assert!(complete_parent(&p,&[&a,&b],&mut 0));
  assert!(!complete_parent(&p,&[&a],&mut 0));
  assert!(!complete_parent(&p,&[&a,&bad],&mut 0)); // equal total area but overlap/gap
  assert!(!complete_parent(&p,&[&a,&rect(826010.,5423000.,9.99,20.)],&mut 0));
  // Four disjoint pieces describe a parent courtyard; an outer rectangle
  // would erroneously cover the hole and must not suppress the parent.
  let top=rect(0.,0.,20.,5.);let bottom=rect(0.,15.,20.,5.);let left=rect(0.,5.,5.,10.);let right=rect(15.,5.,5.,10.);
  let court=[top.clone(),bottom.clone(),left.clone(),right.clone()].concat();
  assert!(complete_parent(&court,&[&top,&bottom,&left,&right],&mut 0));
  assert!(!complete_parent(&court,&[&rect(0.,0.,20.,20.)],&mut 0));
  assert!(!complete_parent(&p,&[&p],&mut MAX_PAIR_WORK));
 }
}
