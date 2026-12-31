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
 if !group_compatible(l,g){return vec![]}
 paint_layers(l,&g.name,geom_type(&g.geometry_type),member,&l.cfg.style,false)
}

/// Operator-only best-effort paint. Only explicit, authorized source fields
/// are read by the caller. Native PNG paint and strict public MVT stay intact.
pub(in crate::server) fn preview_paint(l:&Layer,name:&str,kind:MvtGeometryKind,member:Option<&str>,fields:&BTreeSet<String>)->(Vec<Value>,Vec<&'static str>){
 let mut s=l.cfg.style.clone();
 let mut notes=Vec::new();
 if s.feature_filter.is_some(){return (vec![],vec!["feature_filter_not_portable"])}
 if s.feature_zoom.as_ref().is_some_and(|f|!fields.contains(&f.field)){return (vec![],vec!["feature_zoom_field_unavailable"])}
 if s.feature_fill.as_ref().is_some_and(|f|!fields.contains(&f.field)){s.feature_fill=None;notes.push("categorical_fill_field_unavailable");}
 if s.label.as_ref().is_some_and(|v|!fields.contains(&v.field)||v.field_format.is_some()||v.json_path.is_some()){s.label=None;notes.push("label_field_or_format_unavailable");}
 if s.label.is_some(){notes.push("label_layout_approximated");}
 if s.polygon_fills.is_some()||s.hatch.is_some()||s.pattern.is_some(){notes.push("fill_pattern_not_portable");}
 if s.spatial_mask.is_some(){notes.push("spatial_mask_not_portable");}
 if s.expressions.is_some(){notes.push("paint_expressions_not_portable");}
 if s.road_attributes||s.road_options.is_some()||s.line_grade{notes.push("road_effects_not_portable");}
 if s.symbol.is_some()||s.symbol_passes.is_some()||s.point_asset.is_some()||s.civil_symbols{notes.push("custom_symbols_not_portable");}
 if s.building_aggregation.is_some()||s.point_declutter.is_some()||s.generalize||s.generalization.is_some(){notes.push("native_generalization_approximated");}
 if s.dash.is_some()||s.line_options.as_ref().is_some_and(|o|o.dash_pattern.is_some()){notes.push("line_dash_phase_approximated");}
 if !l.cfg.blend_mode.is_normal(){notes.push("blend_mode_not_portable");}
 let geom=match kind{MvtGeometryKind::Point=>"Point",MvtGeometryKind::Line=>"LineString",MvtGeometryKind::Polygon=>"Polygon"};
 let layers=paint_layers(l,name,geom,member,&s,true);
 if layers.is_empty(){notes.push("no_portable_paint");}
 (layers,notes)
}
/// Category eligibility is a layout/filter decision at native overscaled XYZ.
/// Composite paint values sample the worker tile zoom, not camera XYZ−1;
/// combining category eligibility and layer alpha there drops the final
/// native scale (and shows/hides categories one level too early).
fn geometry_filter_at_tile_zoom(s:&Style,lo:i32,hi:i32)->Option<Value>{
 let f=s.feature_zoom.as_ref()?;
 let at=|z:i32|{
  if z<0||z>22||z-1<lo||z-1>=hi{return json!(false)}
  let active=|r:[u8;2]| (i32::from(r[0])..=i32::from(r[1])).contains(&z);
  let base=active(f.default_range);
  let keys=f.categories.iter().filter(|(_,r)|active(**r)!=base).map(|(k,_)|k).collect::<Vec<_>>();
  if keys.is_empty(){json!(base)}else{json!(["match",["get",f.field],keys,!base,base])}
 };
 let mut prev=at(0);let mut out=vec![json!("step"),json!(["zoom"]),prev.clone()];
 for z in 1..=23{let next=at(z);if next!=prev{out.push(json!(z));out.push(next.clone());prev=next;}}
 Some(if out.len()==3{out.pop().unwrap()}else{Value::Array(out)})
}
/// Keep data-driven fill alpha independent of camera-driven layer opacity.
/// The original RGB conversion rounds the color components to bytes; retain
/// that same rounding while preserving the saved floating-point alpha.
/// MapLibre may pack the resulting premultiplied RGBA into GPU bytes;
/// this preview is not a claim of byte-identical native PNG colors.
fn rgba_color(v:[f32;4])->Value{
 let byte=|x:f32|(x.clamp(0.,1.)*255.).round() as u8;
 json!(format!("rgba({},{},{},{})",byte(v[0]),byte(v[1]),byte(v[2]),v[3].clamp(0.,1.)))
}
fn paint_layers(l:&Layer,name:&str,geom:&str,member:Option<&str>,s:&Style,preview:bool)->Vec<Value>{
 let c=&l.cfg;
 let zooms=(c.min_zoom..=c.max_zoom).filter(|z|c.scale_range().includes(super::super::super::scale_visibility::xyz(*z))).collect::<Vec<_>>();
 if zooms.is_empty(){return vec![]}
 let lo=(*zooms.first().unwrap() as i32)-1;let hi=*zooms.last().unwrap() as i32;
 let alpha_at=|alpha:Value|paint_at_zoom(c.visible,lo,hi,alpha);
 let geometry_filter=if preview{geometry_filter_at_tile_zoom(s,lo,hi)}else{None};
 let opacity=|alpha:f32|alpha_at(json!(alpha*c.opacity));
 let common=|suffix:&str,typ:&str|{let mut layer=json!({"id":format!("{}:{suffix}",c.id),"type":typ,"source":"map-data","source-layer":name,"metadata":{"rustmap:xyz_zoom":[zooms[0],zooms[zooms.len()-1]],"rustmap:leaf":c.id}});
  if let Some(member)=member{layer["filter"]=json!(["in",format!("|{member}|"),["get",MEMBER_FIELD]]);}
  if typ!="symbol"{if let Some(filter)=&geometry_filter{
   if member.is_some(){layer["filter"]=json!(["all",layer["filter"],filter]);}else{layer["filter"]=filter.clone();}
  }}layer};
 let mut out=Vec::new();
 if geom=="Polygon"&&(s.fill[3]>0.||s.feature_fill.as_ref().is_some_and(|f|f.categories.values().any(|rgba|rgba[3]>0.))){
  let mut x=common("fill","fill");
  let mut fill_color=json!(color(s.fill));let mut alpha=json!(s.fill[3]*c.opacity);
  if let Some(f)=&s.feature_fill{if !f.categories.is_empty(){
   let input=json!(["get",f.field]);
   let mut colors=vec![json!("match"),input];
   for (category,rgba) in &f.categories{colors.push(json!(category));colors.push(rgba_color(*rgba));}
   colors.push(rgba_color(s.fill));fill_color=Value::Array(colors);alpha=json!(c.opacity);
  }}
  x["paint"]=json!({"fill-color":fill_color,"fill-opacity":alpha_at(alpha)});out.push(x);
 }
 if geom!="Point"{
  if let Some(casing)=&s.casing{if casing.width>0.&&casing.color[3]>0.{
   let mut x=common("casing","line");x["layout"]=line_layout(s);x["paint"]=json!({"line-color":color(casing.color),"line-width":width_at_zoom(s,casing.width),"line-opacity":opacity(casing.color[3])});out.push(x);
  }}
  if s.width>0.&&s.stroke[3]>0.{let mut x=common("line","line");x["layout"]=line_layout(s);x["paint"]=json!({"line-color":color(s.stroke),"line-width":width_at_zoom(s,s.width),"line-opacity":opacity(s.stroke[3])});
   if preview{if let Some(dash)=s.line_options.as_ref().and_then(|o|o.dash_pattern.as_ref()).map(|d|d.segments.clone()).or_else(||s.dash.map(|d|d.to_vec())){x["paint"]["line-dasharray"]=json!(dash.into_iter().map(|d|d/s.width.max(0.1)).collect::<Vec<_>>());}}
   out.push(x);}
 }
 if geom=="Point"&&s.radius>0.&&s.point[3]>0.{
  let mut x=common("circle","circle");x["paint"]=json!({"circle-color":color(s.point),"circle-radius":s.radius,"circle-opacity":opacity(s.point[3])});
  if let Some(o)=&s.point_outline{if o.width>0.&&o.color[3]>0.{x["paint"]["circle-stroke-color"]=json!(color(o.color));x["paint"]["circle-stroke-width"]=json!(o.width);x["paint"]["circle-stroke-opacity"]=opacity(o.color[3]);}}
  out.push(x);
 }
 if preview{if let Some(label)=&s.label{
  use map_tile_render_gpu::labels::Placement;
  let min=lo.max(i32::from(label.min_zoom)-1);let max=hi.min(i32::from(label.max_zoom));
  if c.visible&&c.opacity>0.&&min<max{
   let mut x=common("label","symbol");
   // The vector worker lays out symbols at the actual/overscaled native
   // tile zoom, whereas the painter uses camera zoom XYZ−1. Preserve the
   // coarse layer gate but allow the last native XYZ bucket (including
   // singleton ranges). The text layout and camera opacity below enforce
   // the exact effective interval, so this extra worker bucket cannot
   // display or reserve a collision outside the saved label range.
   x["minzoom"]=json!(min.max(0));x["maxzoom"]=json!(max+1);
   let line=geom=="LineString"&&matches!(label.placement,Placement::Auto|Placement::Line);
   let text=json!(["case",["has",label.field],["concat",["to-string",["get",label.field]],label.suffix],""]);
   x["layout"]=json!({"text-field":label_text_at_tile_zoom(s,min,max,text),"text-font":label_font_stack(label),"text-size":label.size,"symbol-placement":if line{if label.repeat_distance>0.{"line"}else{"line-center"}}else{"point"},"text-offset":[label.offset_px[0]/f64::from(label.size),label.offset_px[1]/f64::from(label.size)]});
   if line&&label.repeat_distance>0.{x["layout"]["symbol-spacing"]=json!(label.repeat_distance.max(1.));}
   if line{if let Some(limit)=curved_label_max_angle(label){x["layout"]["text-max-angle"]=limit;}}
   if let Some(paint)=label_paint(label,c.visible,min,max,c.opacity){x["paint"]=paint;out.push(x);}
  }
 }}
 out
}

/// Preserve the saved bend tolerance for curved road/water labels. Native
/// PNG compares adjacent glyph tangents; MapLibre measures combined corner
/// turns in a short line window. This is the closest supported control,
/// not a claim of identical path placement or glyph metrics.
fn curved_label_max_angle(label:&map_tile_render_gpu::labels::LabelStyle)->Option<Value>{
 use map_tile_render_gpu::labels::LineLabelLayout;
 (label.line_layout==LineLabelLayout::FollowCurve).then(||json!(label.max_turn_deg.unwrap_or(25.)))
}

/// Suppress inactive labels before MapLibre's symbol layout, not merely
/// after placement with zero paint opacity. Invisible labels otherwise
/// occupy collision boxes and suppress valid labels at scale transitions.
/// The 256px TileJSON uses native XYZ worker overscaled zoom, NOT the
/// camera XYZ−1 used by paint_at_zoom. Keep both gates.
fn label_text_at_tile_zoom(s:&Style,lo:i32,hi:i32,text:Value)->Value{
 let at=|z:i32|{
  if z<0||z>22||z-1<lo||z-1>=hi{return json!("")}
  let Some(f)=&s.feature_zoom else{return text.clone()};
  let active=|r:[u8;2]| (i32::from(r[0])..=i32::from(r[1])).contains(&z);
  let base=active(f.default_range);
  let keys=f.categories.iter().filter(|(_,r)|active(**r)!=base).map(|(k,_)|k).collect::<Vec<_>>();
  let shown=if base{text.clone()}else{json!("")};
  if keys.is_empty(){return shown}
  let switched=if base{json!("")}else{text.clone()};
  json!(["match",["get",f.field],keys,switched,shown])
 };
 let mut prev=at(0);
 let mut out=vec![json!("step"),json!(["zoom"]),prev.clone()];
 for z in 1..=23{let next=at(z);if next!=prev{out.push(json!(z));out.push(next.clone());prev=next;}}
 if out.len()==3{out.pop().unwrap()}else{Value::Array(out)}
}

/// The operator preview emits no glyph URL/font-faces. MapLibre's local
/// TinySDF rasterizer infers weight and slant from the first stack name,
/// then renders with the CSS fallback list. Retain the native typographic
/// hierarchy without advertising exact historical glyphs or exporting fonts.
fn label_font_stack(label:&map_tile_render_gpu::labels::LabelStyle)->Vec<String>{
 use map_tile_render_gpu::labels::{FontFamily,FontWeight,FontSlant};
 // The historical family groups follow the native historical_font fallback
 // (ordinary sans/serif faces, not a claim that the historical file exists).
 let family=match label.font_family{
  FontFamily::DejaVuSerif|FontFamily::DejaVuSerifCondensed|FontFamily::LiberationSerif|FontFamily::NotoSerif|
  FontFamily::HistoricalT132|FontFamily::HistoricalD432|FontFamily::HistoricalDo431|FontFamily::HistoricalD231|
  FontFamily::HistoricalBm431|FontFamily::HistoricalD431=>"serif",
  FontFamily::DejaVuSansMono|FontFamily::LiberationMono=>"monospace",
  _=>"sans-serif",
 };
 let face=match (label.font_weight,label.font_slant){
  (FontWeight::Bold,FontSlant::Normal)=>"Bold",
  (FontWeight::Regular,FontSlant::Italic)=>"Italic",
  (FontWeight::Bold,FontSlant::Italic)=>"Bold Italic",
  (FontWeight::Regular,FontSlant::Normal)=>return vec![family.into()],
 };
 // Generic keywords cannot be part of a multiword CSS family (e.g.
 // "serif Bold" is invalid and leaves Canvas at its 10px default).
 // Use a known open family name with the style hint as first stack entry,
 // followed by the actual generic family. No font files are required.
 let hint=match family{"serif"=>"Liberation Serif","monospace"=>"Liberation Mono",_=>"Liberation Sans"};
 vec![format!("{hint} {face}"),family.into()]
}

/// MapLibre's text-opacity applies to both ink and halo. Keep the saved
/// alpha of each color independent, and reserve text-opacity for camera
/// layer visibility. Category selection is already exact at layout time;
/// a feature-dependent composite opacity can evaluate at the tile zoom
/// and wrongly hide the final native scale even after it was laid out.
/// In particular a transparent halo must stay
/// transparent even when its width is nonzero (native PNG permits this).
fn label_paint(label:&map_tile_render_gpu::labels::LabelStyle,visible:bool,lo:i32,hi:i32,opacity:f32)->Option<Value>{
 // The native label activity rule disables the whole label for zero ink
 // alpha, even if a halo exists. Do not leave an invisible collision slot.
 if !label.active(label.min_zoom){return None}
 let rgba=|v:[f32;4]|{
  let byte=|x:f32|(x.clamp(0.,1.)*255.).round() as u8;
  format!("rgba({},{},{},{})",byte(v[0]),byte(v[1]),byte(v[2]),v[3].clamp(0.,1.))
 };
 Some(json!({"text-color":rgba(label.color),"text-opacity":paint_at_zoom(visible,lo,hi,json!(opacity)),
  "text-halo-color":rgba(label.halo),"text-halo-width":label.halo_width}))
}

#[cfg(test)]
mod tests{
 use super::*;
 fn style(value:Value)->Style{serde_json::from_value(value).expect("fixture style")}
 #[test]
 fn best_effort_category_visibility_is_filtered_at_native_xyz(){
  let s=style(json!({"feature_zoom":{"field":"category","default_range":[0,22],"categories":{"forest":[8,12]}}}));
  assert_eq!(geometry_filter_at_tile_zoom(&s,-1,22).unwrap(),json!(["step",["zoom"],["match",["get","category"],["forest"],false,true],8,true,13,["match",["get","category"],["forest"],false,true],23,false]));
  assert_eq!(geometry_filter_at_tile_zoom(&s,9,10).unwrap(),json!(["step",["zoom"],false,10,true,11,false]));
  assert_eq!(geometry_filter_at_tile_zoom(&Style::default(),-1,22),None);
  let only_zero=style(json!({"feature_zoom":{"field":"category","default_range":[0,0],"categories":{}}}));
  assert_eq!(geometry_filter_at_tile_zoom(&only_zero,-1,0).unwrap(),json!(["step",["zoom"],true,1,false]));
  assert_eq!(geometry_filter_at_tile_zoom(&only_zero,4,22),Some(json!(false)));
  assert_eq!(rgba_color([0.25,0.5,0.75,0.5]),json!("rgba(64,128,191,0.5)"));
 }
 #[test]
 fn label_preview_preserves_independent_ink_and_halo_alpha_and_visibility(){
  let s=style(json!({"label":{"color":[0.25,0.5,0.75,0.5],"halo":[1,1,1,0],"halo_width":1.25},
                    "feature_zoom":{"field":"category","default_range":[0,22],"categories":{"forest":[8,12]}}}));
  let label=s.label.as_ref().unwrap();
  let paint=label_paint(label,true,-1,22,0.8).unwrap();
  assert_eq!(paint["text-color"],json!("rgba(64,128,191,0.5)"));
  assert_eq!(paint["text-halo-color"],json!("rgba(255,255,255,0)"));
  assert_eq!(paint["text-halo-width"],json!(1.25));
  assert_eq!(paint["text-opacity"],paint_at_zoom(true,-1,22,json!(0.8f32)));
  let mut alternate=label.clone();alternate.color[3]=0.25;alternate.halo[3]=0.75;
  let paint=label_paint(&alternate,true,-1,22,0.8).unwrap();
  assert_eq!(paint["text-color"],json!("rgba(64,128,191,0.25)"));
  assert_eq!(paint["text-halo-color"],json!("rgba(255,255,255,0.75)"));
  assert_eq!(paint["text-opacity"],paint_at_zoom(true,-1,22,json!(0.8f32)));
  assert_eq!(label_paint(&alternate,false,-1,22,0.8).unwrap()["text-opacity"],json!(0));
  assert_eq!(label_paint(&alternate,true,9,10,0.8).unwrap()["text-opacity"],json!(["step",["zoom"],0,9,0.8f32,10,0]));
  alternate.color[3]=0.;
  assert!(!alternate.active(alternate.min_zoom));
  assert!(label_paint(&alternate,true,-1,22,0.8).is_none());
 }
 #[test]
 fn curved_label_preview_honors_saved_bend_tolerance_only_for_curves(){
  use map_tile_render_gpu::labels::{LabelStyle,LineLabelLayout,Placement};
  let mut label=LabelStyle::default();
  assert_eq!(curved_label_max_angle(&label),None);
  label.placement=Placement::Line;label.line_layout=LineLabelLayout::FollowCurve;
  assert_eq!(curved_label_max_angle(&label),Some(json!(25.)));
  for limit in [5.,35.,45.,60.]{label.max_turn_deg=Some(limit);assert_eq!(curved_label_max_angle(&label),Some(json!(limit)));}
  label.line_layout=LineLabelLayout::Tangent;label.max_turn_deg=None;
  assert_eq!(curved_label_max_angle(&label),None);
 }
 #[test]
 fn label_layout_scale_gate_uses_native_xyz_and_exact_category_fallback(){
  let s=style(json!({"feature_zoom":{"field":"category","default_range":[0,22],
                 "categories":{"country":[1,9],"village":[10,22]}}}));
  let text=json!(["get","name"]);
  assert_eq!(label_text_at_tile_zoom(&s,0,22,text.clone()),json!(["step",["zoom"],"",1,
    ["match",["get","category"],["village"],"",text],10,
    ["match",["get","category"],["country"],"",text],23,""]));
  // A label whose native min and max are both XYZ10 must be laid out at
  // worker zoom 10 (camera 9), not silently cut off by a maxzoom layer gate.
  let unfiltered=Style::default();
  assert_eq!(label_text_at_tile_zoom(&unfiltered,9,10,text.clone()),json!(["step",["zoom"],"",10,text,11,""]));
  assert_eq!(label_text_at_tile_zoom(&unfiltered,-1,0,text.clone()),json!(["step",["zoom"],text,1,""]));
  assert_eq!(label_text_at_tile_zoom(&unfiltered,-1,22,text.clone()),json!(["step",["zoom"],text,23,""]));
 }
 #[test]
 fn label_preview_keeps_native_weight_slant_and_family_hierarchy(){
  use map_tile_render_gpu::labels::{FontFamily,FontWeight,FontSlant,LabelStyle};
  let mut label=LabelStyle::default();
  assert_eq!(label_font_stack(&label),["sans-serif"]);
  label.font_weight=FontWeight::Bold;
  assert_eq!(label_font_stack(&label),["Liberation Sans Bold","sans-serif"]);
  label.font_family=FontFamily::LiberationSerif;
  label.font_slant=FontSlant::Italic;
  assert_eq!(label_font_stack(&label),["Liberation Serif Bold Italic","serif"]);
  label.font_weight=FontWeight::Regular;
  assert_eq!(label_font_stack(&label),["Liberation Serif Italic","serif"]);
  label.font_family=FontFamily::HistoricalBm431;
  assert_eq!(label_font_stack(&label),["Liberation Serif Italic","serif"]);
  label.font_family=FontFamily::HistoricalCh122;label.font_weight=FontWeight::Bold;label.font_slant=FontSlant::Normal;
  assert_eq!(label_font_stack(&label),["Liberation Sans Bold","sans-serif"]);
  label.font_family=FontFamily::DejaVuSansMono;label.font_weight=FontWeight::Regular;
  assert_eq!(label_font_stack(&label),["monospace"]);
  // Exercise actual stock Russian-topo label roles rather than just fixtures.
  let preset:Value=serde_json::from_str(include_str!("../../../examples/presets/russian-topo.json")).unwrap();
  fn find_label(nodes:&Value,id:&str)->Option<LabelStyle>{
   for node in nodes.as_array()?{
    if node["id"]==id&&node["style"]["label"].is_object(){
     return Some(serde_json::from_value(node["style"]["label"].clone()).unwrap())
    }
    if let Some(label)=find_label(&node["children"],id){return Some(label)}
   }
   None
  }
  for (id,expected) in [
   ("places",["Liberation Serif Bold","serif"]),("streams",["Liberation Serif Italic","serif"]),
   ("major-roads",["Liberation Sans Bold","sans-serif"]),
  ]{
   let label=find_label(&preset["nodes"],id).expect("stock label");
   assert_eq!(label_font_stack(&label),expected,"{id}");
  }
 }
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
