//! Portable MapLibre styling of standard MVT groups only. This gate must not
 //! grant public access to the private original-geometry or measured transports.
 //! It preserves native source authorization; PNG remains authoritative for
 //! complete-path effects, masks, symbols, and the rest of the advanced profile.
use super::*;
use map_tile_render_gpu::geometry::{LineCap,LineJoin};

pub(super) fn portable_style(s:&Style,kind:MvtGeometryKind,z:u8)->bool{
 let mut base=s.clone();
 if base.feature_fill.is_some(){
  if kind!=MvtGeometryKind::Polygon{return false;}
  base.feature_fill=None;
 }
 if base.point_outline.is_some(){
  if kind!=MvtGeometryKind::Point{return false;}
  base.point_outline=None;
 }
 if base.casing.is_some(){
  if kind!=MvtGeometryKind::Line{return false;}
  base.casing=None;
 }
 if let Some(options)=&base.line_options{
  // Dash phase is a complete-path native operation; do not pretend that a
  // MapLibre dash array clipped into different tiles reproduces it.
  if kind==MvtGeometryKind::Point||options.dash_pattern.is_some(){return false;}
  base.line_options=None;
 }
 base.mvt_supported(z)&&s.feature_filter.is_none()&&s.feature_zoom.is_none()
}
pub(super) fn group_compatible(l:&Layer,g:&Group)->bool{
 g.original_geometry_type.is_none()&&!g.measured
  &&l.cfg.blend_mode.is_normal()
  &&portable_style(&l.cfg.style,native_kind(&g.geometry_type),l.cfg.min_zoom)
  &&l.cfg.style.feature_fill.as_ref().is_none_or(|f|
      g.fields.get(&f.field).is_some_and(|t|t=="String"))
}
fn paint_at_zoom(visible:bool,lo:i32,hi:i32,alpha:Value)->Value{
 if !visible{json!(0)}
 else if lo<=-1&&hi>=22{alpha}
 else if lo<=-1{json!(["step",["zoom"],alpha,hi,0])}
 else{json!(["step",["zoom"],0,lo,alpha,hi,0])}
}
fn width_at_zoom(s:&Style,base:f64)->Value{
 let Some(o)=s.line_options.as_ref()else{return json!(base)};
 if o.width_stops.is_empty(){return json!(base.min(64.))}
 let factor=|z:f64|->f64{
  let first=o.width_stops[0];if z<=first[0]{return first[1]}
  for w in o.width_stops.windows(2){
   if z<=w[1][0]{return w[0][1]+(w[1][1]-w[0][1])*(z-w[0][0])/(w[1][0]-w[0][0]);}
  }
  o.width_stops.last().expect("nonempty width controls")[1]
 };
 // Evaluate the native clamp at every requested integer XYZ. Interpolating
 // the already-clamped end controls would give the wrong width between them.
 // The camera is XYZ−1, and style interpolation is continuous between exact
 // native zooms, which is intentionally not claimed as pixel-identical PNG.
 let mut stops=vec![json!("interpolate"),json!(["linear"]),json!(["zoom"])];
 for z in 0..=22{stops.push(json!(z-1));stops.push(json!((base*factor(f64::from(z))).min(64.)));}
 Value::Array(stops)
}
fn line_layout(s:&Style)->Value{
 let Some(o)=&s.line_options else{return json!({"line-cap":"round","line-join":"round"})};
 let cap=match o.cap{LineCap::Butt=>"butt",LineCap::Round=>"round",LineCap::Square=>"square"};
 let join=match o.join{LineJoin::Bevel=>"bevel",LineJoin::Round=>"round",LineJoin::Miter=>"miter"};
 json!({"line-cap":cap,"line-join":join,"line-miter-limit":o.miter_limit})
}
pub(super) fn paint_for(l:&Layer,g:&Group,member:Option<&str>)->Vec<Value>{
 let c=&l.cfg;let s=&c.style;
 let zooms=(c.min_zoom..=c.max_zoom).filter(|z|c.scale_range().includes(super::super::super::scale_visibility::xyz(*z))).collect::<Vec<_>>();
 if zooms.is_empty()||!group_compatible(l,g){return vec![]}
 let lo=(*zooms.first().unwrap() as i32)-1;let hi=*zooms.last().unwrap() as i32;
 let opacity=|alpha:f32|paint_at_zoom(c.visible,lo,hi,json!(alpha*c.opacity));
 let common=|suffix:&str,typ:&str|{let mut layer=json!({"id":format!("{}:{suffix}",c.id),"type":typ,"source":"map-data","source-layer":g.name,"metadata":{"rustmap:xyz_zoom":[zooms[0],zooms[zooms.len()-1]],"rustmap:leaf":c.id}});
  if let Some(member)=member{layer["filter"]=json!(["in",format!("|{member}|"),["get",MEMBER_FIELD]]);}layer};
 let mut out=Vec::new();let geom=geom_type(&g.geometry_type);
 if geom=="Polygon"&&(s.fill[3]>0.||s.feature_fill.as_ref().is_some_and(|f|f.categories.values().any(|rgba|rgba[3]>0.))){
  let mut x=common("fill","fill");
  let mut fill_color=json!(color(s.fill));let mut alpha=json!(s.fill[3]*c.opacity);
  if let Some(f)=&s.feature_fill{if !f.categories.is_empty(){
   let input=json!(["get",f.field]);
   let mut colors=vec![json!("match"),input.clone()];let mut opacities=vec![json!("match"),input];
   for (category,rgba) in &f.categories{colors.push(json!(category));colors.push(json!(color(*rgba)));opacities.push(json!(category));opacities.push(json!(rgba[3]*c.opacity));}
   colors.push(fill_color);opacities.push(alpha);fill_color=Value::Array(colors);alpha=Value::Array(opacities);
  }}
  x["paint"]=json!({"fill-color":fill_color,"fill-opacity":paint_at_zoom(c.visible,lo,hi,alpha)});out.push(x);
 }
 if geom!="Point"{
  if let Some(casing)=&s.casing{if casing.width>0.&&casing.color[3]>0.{
   let mut x=common("casing","line");x["layout"]=line_layout(s);x["paint"]=json!({"line-color":color(casing.color),"line-width":width_at_zoom(s,casing.width),"line-opacity":opacity(casing.color[3])});out.push(x);
  }}
  if s.width>0.&&s.stroke[3]>0.{let mut x=common("line","line");x["layout"]=line_layout(s);x["paint"]=json!({"line-color":color(s.stroke),"line-width":width_at_zoom(s,s.width),"line-opacity":opacity(s.stroke[3])});out.push(x);}
 }
 if geom=="Point"&&s.radius>0.&&s.point[3]>0.{
  let mut x=common("circle","circle");x["paint"]=json!({"circle-color":color(s.point),"circle-radius":s.radius,"circle-opacity":opacity(s.point[3])});
  if let Some(o)=&s.point_outline{if o.width>0.&&o.color[3]>0.{x["paint"]["circle-stroke-color"]=json!(color(o.color));x["paint"]["circle-stroke-width"]=json!(o.width);x["paint"]["circle-stroke-opacity"]=opacity(o.color[3]);}}
  out.push(x);
 }
 out
}

#[cfg(test)]
mod tests{
 use super::*;
 fn style(value:Value)->Style{serde_json::from_value(value).expect("fixture style")}
 #[test]
 fn portable_maplibre_style_does_not_weaken_private_or_native_effects(){
  let s=style(json!({"generalize":false,"feature_fill":{"field":"name","categories":{"park":[0,1,0,1]}},"fill":[0,0,0,0],"line_options":{"cap":"butt","join":"bevel","width_stops":[[10,0.5],[14,2]]}}));
  assert!(portable_style(&s,MvtGeometryKind::Polygon,0));
  assert!(!portable_style(&s,MvtGeometryKind::Point,0));
  assert_eq!(width_at_zoom(&s,40.)[3+2*14+1],json!(64.));
  assert_eq!(width_at_zoom(&s,40.)[3+2*13+1],json!(64.)); // 40 × 1.625 clamps at 64
  assert_eq!(width_at_zoom(&s,40.)[3+2*12+1],json!(50.));
  let p=style(json!({"generalize":false,"point_outline":{"color":[1,1,0,1],"width":3}}));
  assert!(portable_style(&p,MvtGeometryKind::Point,0));
  let mut blocked=s.clone();blocked.dash=Some([4.,3.]);assert!(!portable_style(&blocked,MvtGeometryKind::Polygon,0));
  let mut blocked=s.clone();blocked.label=Some(Default::default());assert!(!portable_style(&blocked,MvtGeometryKind::Polygon,0));
  let native=style(json!({"generalize":false,"casing":{"color":[0,0,0,1],"width":6},"width":3}));
  assert!(portable_style(&native,MvtGeometryKind::Line,0));
 }
}
