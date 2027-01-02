//! Authoritative saved-project Tegola compilation. No client SQL, DSN or
//! arbitrary relation accepted. A compiled bundle is private and immutable;
//! compilation does not authorize or activate an unverified worker.
use super::*;
#[path = "tegola_manager.rs"]
pub(in crate::server) mod manager;
#[path = "tegola_line_measure_sql.rs"]
mod measured_sql;
#[path="tegola_point_domain.rs"]
mod point_domain;
pub(in crate::server) use point_domain::{PointDomain,covering_point_domain};
use anyhow::{ensure,bail};
use map_tile_render_gpu::{catalog::{BoundValue,ColumnKind,TableMetadata},sdk::{mvt_required_fields,mvt_native_requirements,mvt_native_geometry_issues,mvt_native_measured_geometry_issues,mvt_native_split_overlay_profile,mvt_native_shared_base_style,mvt_native_exact_point_overlay_supported,native_tag_key,NativeMvtProjection,NativeOverlayProfile},mvt_decode::{MvtGeometryKind,MvtLayerSpec,MEMBER_FIELD,MAX_MEMBERS,membership_token,NATIVE_MEASURE_FIELD,NATIVE_POINT_COORDINATE_FIELD,NATIVE_POINT_COORDINATE_ENCODING,validate_native_measured_style}};
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,BTreeSet};
use std::time::Duration;
use tokio_postgres::NoTls;
#[path="tegola_original_sql.rs"]
mod original_sql;
#[path="tegola_maplibre_style.rs"]
pub(in crate::server) mod maplibre_style;
use maplibre_style::{group_compatible,paint_for};
const ORIGINAL_FIELD:&str="__rms_full_geometry";
const MAX_GROUPS:usize=map_tile_render_gpu::tegola_project_cache::MAX_PROJECT_GROUPS;
const MAX_LEAVES:usize=128;
const MAX_OUTPUT:usize=256*1024;
const LEGACY_DECODED_LAYER_BYTES:usize=8*1024*1024;
const MANAGED_DECODED_LAYER_BYTES:usize=map_tile_render_gpu::mvt_decode::MAX_PROJECT_DECODED_BYTES;
// One dense complete feature can use at most half the existing managed
// decoded allowance at the conservative 8x WKB reconstruction charge.
// This remains under all existing project, page and vertex bounds; the
// previous immutable 1 MiB source generation stays readable.
const PREVIOUS_ORIGINAL_WKB_MAX_BYTES:usize=LEGACY_DECODED_LAYER_BYTES/8;
const ORIGINAL_WKB_MAX_BYTES:usize=MANAGED_DECODED_LAYER_BYTES/16;
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {pub revision:String,#[serde(default="default_cap")]pub cache_maxzoom:u8}
fn default_cap()->u8{14}
#[derive(Clone,Debug,Serialize)]
struct Issue {id:String,reason:&'static str}
#[derive(Clone,Debug,Serialize)]
struct Leaf {source_layer:String,source_identity:String,filter_identity:String,#[serde(skip_serializing_if="Option::is_none")] member:Option<String>,#[serde(skip_serializing_if="Option::is_none")] overlay_profile:Option<NativeOverlayProfile>}
#[derive(Clone,PartialEq)]
struct Group {id:String,name:String,sql:String,geometry_type:String,fields:BTreeMap<String,String>,filter:Option<FilterExpr>,projection:Option<NativeMvtProjection>,source_zoom_policy:Option<SourceZoomPolicy>,members:BTreeMap<String,Option<FilterExpr>>,measured:bool,exact_points:bool,point_domain:Option<PointDomain>,visibility:BTreeMap<String,u32>,original_geometry_type:Option<String>,original_geometry_max_bytes:Option<usize>,original_page_sql:Option<String>}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SourceZoomPolicy {rules:Vec<SourceZoomRule>}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceZoomRule {simplify_m:f64,min_extent:f64}
/// Exact existing native source selection schedule, restricted to an attested
/// managed 3857 overview whose visible output zoom always equals actual XYZ.
/// Geometry quantization/clipping is still a separate fidelity limitation.
pub(in crate::server) fn source_zoom_policy(l:&Layer,style:&Style,kind:MvtGeometryKind,cap:u8)->Result<Option<SourceZoomPolicy>>{
 let Some(_)=l.cfg.postgis_simplify_m else{return Ok(None)};
 ensure!(source_cache::managed_regional_generation(l).is_some()&&l.overlay.is_none()&&style.spatial_mask.is_none()&&l.cfg.max_zoom<=cap&&cap<=22&&kind!=MvtGeometryKind::Point,"source simplification requires actual managed XYZ and homogeneous geometry");
 let mut rules=Vec::new();for z in 0..=cap{
  let simplify=source_cache::overview_effective_simplification(l,style,z).context("source simplification unavailable")?;
  let min_extent=source_cache::overview_bbox_threshold(style,z,Some(simplify)).map_or(0.,|extent|if kind==MvtGeometryKind::Polygon{extent.polygon_area_m2}else{extent.line_diagonal_sq_m2});
  ensure!(simplify.is_finite()&&simplify>0.&&simplify<=1000.&&min_extent.is_finite()&&min_extent>=0.,"invalid source zoom rule");
  rules.push(SourceZoomRule{simplify_m:simplify,min_extent});
 }
 Ok(Some(SourceZoomPolicy{rules}))
}
/// Exactly the regular geometry-only capability used by the runtime; a
/// homogeneous simple polygon/line emits no shared point/label candidate.
/// Complete original transport uses one covering key, no clipped geometry
/// or quantized anchor. The selected key may be coarser than the render XYZ
/// because native generalization/label paint still sees the complete source.
pub(in crate::server) fn original_coverage_contract(l:&Layer,style:&Style)->std::result::Result<(),&'static str>{
 for z in (l.cfg.min_zoom..=l.cfg.max_zoom).filter(|z|l.cfg.scale_range().includes(super::super::scale_visibility::xyz(*z))){
  let required=if style.label.as_ref().is_some_and(|label|label.active(z)){style.query_padding_for_zoom(z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING)}else{style.query_padding_for_zoom(z)};
  if required>64.*2f64.powi(i32::from(z)){return Err("original_full_geometry_world_coverage_required")}
 }Ok(())
}
/// Only actual XYZ is valid for a per-zoom source simplification. Use
/// a versioned fixed shared-candidate halo, not a coarser original parent.
/// The generated SQL and source schedule both participate in cache identity.
pub(in crate::server) const SCHEDULED_ORIGINAL_HALO_PX:u32=1200;
pub(in crate::server) fn scheduled_original_coverage_contract(l:&Layer,style:&Style,cap:u8)->std::result::Result<(),&'static str>{
 if l.cfg.max_zoom>cap{return Err("scheduled_original_requires_actual_xyz")}
 for z in (l.cfg.min_zoom..=l.cfg.max_zoom).filter(|z|l.cfg.scale_range().includes(super::super::scale_visibility::xyz(*z))){
  let required=if style.label.as_ref().is_some_and(|label|label.active(z)){style.query_padding_for_zoom(z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING)}else{style.query_padding_for_zoom(z)};
  if !required.is_finite()||required>SCHEDULED_ORIGINAL_HALO_PX as f64{return Err("scheduled_original_style_halo_exceeds_bound")}
 }Ok(())
}
pub(in crate::server) fn regular_geometry_coverage_supported(style:&Style,kind:MvtGeometryKind,z:u8)->bool{
 // Native solid line casing is a second stroke, not a shared label or
 // symbol candidate. Evaluate only this paint exception to the public
 // MapLibre profile; the runtime still uses original query padding,
 // including casing width, and preserves both actual strokes.
 let solid_paint=if kind==MvtGeometryKind::Line&&style.casing.is_some(){
  let mut base=style.clone();base.casing=None;base.mvt_supported(z)
 }else{style.mvt_supported(z)};
 matches!(kind,MvtGeometryKind::Polygon|MvtGeometryKind::Line)&&solid_paint
   &&mvt_native_geometry_issues(style,kind).is_empty()&&style.feature_filter.is_none()
   &&style.feature_zoom.is_none()&&!style.civil_symbols_historical
}
/// Existing non-split shared PNG requests still need the complete 1200px
/// neighborhood. An individual interior viewport may fit, but the saved
/// project must not claim universal coverage/normal activation.
/// A per-XYZ homogeneous source with no active text cannot contribute
/// shared point or label candidates. This is coverage only; complete-source
/// geometry/quantization fidelity is independently audited.
pub(in crate::server) fn scheduled_geometry_only(style:&Style,kind:MvtGeometryKind,z:u8,source_simplification:bool)->bool{
 source_simplification&&matches!(kind,MvtGeometryKind::Polygon|MvtGeometryKind::Line)&&!style.label.as_ref().is_some_and(|label|label.active(z))
}
pub(in crate::server) fn shared_extent_requires_covered_viewport(l:&Layer,style:&Style,kind:MvtGeometryKind,cap:u8,overlay_profile:Option<NativeOverlayProfile>)->bool{
 if overlay_profile.is_some(){return false}
 (l.cfg.min_zoom..=l.cfg.max_zoom).filter(|z|l.cfg.scale_range().includes(super::super::scale_visibility::xyz(*z))).any(|z|{
  let available=64.*2f64.powi(i32::from(z.saturating_sub(cap)));
  !regular_geometry_coverage_supported(style,kind,z)&&!scheduled_geometry_only(style,kind,z,l.cfg.postgis_simplify_m.is_some())&&style.query_padding_for_zoom(z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING)>available
 })
}
/// Frozen source geometry and its paint-only overlay coverage are distinct.
/// The optional preview is only for the proven shared-coverage profile;
/// no coarse source is permitted for a per-XYZ source simplification.
pub(in crate::server) fn coverage_contract(l:&Layer,style:&Style,kind:MvtGeometryKind,measured:bool,source_simplification:bool,cap:u8,permit_split:bool)->std::result::Result<Option<NativeOverlayProfile>,&'static str>{
 let active=(l.cfg.min_zoom..=l.cfg.max_zoom).filter(|z|l.cfg.scale_range().includes(super::super::scale_visibility::xyz(*z)));
 if permit_split&&!source_simplification{
  if let Some(profile)=mvt_native_split_overlay_profile(style,kind,measured){
   let base=mvt_native_shared_base_style(style);
   for z in active.clone(){
    let available=64.*2f64.powi(i32::from(z.saturating_sub(cap)));
    if base.query_padding_for_zoom(z)>available{return Err("geometry_buffer_exceeds_tegola_anchor")}
    if style.label.as_ref().is_some_and(|label|label.active(z)){
     // Even the world z0 source must cover the vertical halo at an
     // arbitrary source edge. Runtime proves the actual rectangle again.
     let overlay=style.query_padding_for_zoom(z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING);
     if overlay>64.*2f64.powi(i32::from(z)){return Err("overlay_buffer_exceeds_world_ancestor")}
    }
   }
   return Ok(Some(profile))
  }
 }
 if active.clone().all(|z|style.query_padding_for_zoom(z)<=64.*2f64.powi(i32::from(z.saturating_sub(cap)))){Ok(None)}else{Err("style_search_buffer_exceeds_tegola_anchor")}
}
/// Exact Point overlay uses the entire restored point scene from one
/// covering key. No high-detail base point pass; encoded coordinates remain
/// standard MVT and the raw transport is internal to the trusted source.
pub(in crate::server) fn point_coverage_contract(l:&Layer,style:&Style,kind:MvtGeometryKind,source_simplification:bool,cap:u8,domain:Option<&PointDomain>)->std::result::Result<NativeOverlayProfile,&'static str>{
 if kind!=MvtGeometryKind::Point||source_simplification||!mvt_native_exact_point_overlay_supported(style){return Err("native_exact_point_style_unsupported")}
 for z in (l.cfg.min_zoom..=l.cfg.max_zoom).filter(|z|l.cfg.scale_range().includes(super::super::scale_visibility::xyz(*z))){
  let overlay=style.query_padding_for_zoom(z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING);
  if !overlay.is_finite()||overlay>4096.{return Err("native_exact_point_overlay_budget")}
  if domain.is_none()&&overlay>64.*2f64.powi(i32::from(z)){return Err("point_overlay_world_domain_not_attested")}
  if cap>22{return Err("invalid_exact_point_cache_cap")}
 }
 Ok(NativeOverlayProfile::ExactPoint)
}
pub(in crate::server) fn managed_point_domain(generation:&str)->Option<PointDomain>{
 let pointer=PathBuf::from(std::env::var_os("MAP_POSTGIS_FINAL_STATIC_POINTER")?);
 let source=PathBuf::from(std::env::var_os("MAP_SHEET_SOURCE_PROVENANCE")?);
 let digest=std::env::var("MAP_SHEET_PROVENANCE_SHA256").ok()?;
 point_domain::read_attested_domain(generation,&digest,&pointer,&source).ok()
}
impl SourceZoomPolicy{
 fn sql_case(&self,value:fn(&SourceZoomRule)->f64)->Result<String>{
  ensure!((1..=23).contains(&self.rules.len()),"invalid source zoom policy size");
  let mut out=String::from("CASE !Z!");for (z,rule) in self.rules.iter().enumerate(){let v=value(rule);ensure!(v.is_finite()&&v>=0.,"invalid source zoom number");out.push_str(&format!(" WHEN {z} THEN {v}"));}
  // Valid actual XYZ always matches an arm. NULL is fail-closed for any
  // invalid producer zoom rather than substituting a finer/coarser tolerance.
  out.push_str(" ELSE NULL END");Ok(out)
 }
}
struct Bundle {map:String,data_revision:String,manifest:Value,toml:String,bindings:Value,style:Value,tilejson:Value}
struct Plan {cache_maxzoom:u8,issues:Vec<Issue>,maplibre_unsupported:Vec<Issue>,native_fidelity_issues:Vec<Issue>,group_count:usize,postgis_leaves:usize,passthrough:Vec<String>,bundle:Option<Bundle>,preview_bundle:Option<Bundle>}
impl Plan {
 /// A complete managed scheduled-XYZ plan may be explicitly activated as a
 /// quantized native preview. Generic fidelity warnings are not sufficient:
 /// every one must bind a compiler-attested source_zoom_policy group (which
 /// is only emitted for verified managed 3857 geometry). External sources,
 /// missing bindings, unsupported reasons and blocked/partial plans fail closed.
 fn native_confirmation_ready(&self)->bool{
  let Some(bundle)=&self.bundle else{return false};
  if !self.issues.is_empty(){return false}
  let Some(groups)=bundle.manifest["source_manifest"]["layers"].as_array() else{return false};
  let mut confirmation=false;
  for issue in &self.native_fidelity_issues{
   match issue.reason{
    "exact_point_coordinate_preview"|"native_complete_geometry_bounded_preview"|"managed_zero_buffer_mask_quantized_preview"=>continue,
    "coarser_overlay_quantization"=>{confirmation=true;continue},
    "polygon_complete_geometry_generalization"|"polygon_complete_geometry_anchor"|
    "line_complete_geometry_generalization"|"line_full_path_dash_phase"|"line_full_path_label_anchor"|"line_full_path_arrow_phase"=>{
     let Some(name)=bundle.bindings["leaves"][issue.id.as_str()]["source_layer"].as_str() else{return false};
     if !groups.iter().any(|g|g["name"].as_str()==Some(name)&&g["source_zoom_policy"].is_object()){return false}
     confirmation=true;
    },
    _=>return false,
   }
  }
  confirmation
 }
 /// Automatic preparation is allowed only for a complete compiler-attested
 /// native plan. Coarser, uncertain overlays still require an explicit choice.
 fn native_automatic_ready(&self)->bool{
  self.bundle.is_some()&&self.issues.is_empty()&&!self.native_fidelity_issues.iter().any(|i|i.reason=="coarser_overlay_quantization")&&(
   self.native_fidelity_issues.iter().all(|i|matches!(i.reason,"exact_point_coordinate_preview"|"native_complete_geometry_bounded_preview"|"managed_zero_buffer_mask_quantized_preview"))||self.native_confirmation_ready())
 }
 fn summary(&self)->Value{json!({"state":if self.bundle.is_some(){"compiled_plan"}else{"blocked"},"compile_ready":self.bundle.is_some(),"native_confirmation_ready":self.native_confirmation_ready(),"native_automatic_ready":self.native_automatic_ready(),"partial_preview_ready":self.preview_bundle.is_some(),
    "maplibre_style_compatible":self.bundle.is_some()&&self.maplibre_unsupported.is_empty(),"postgis_leaves":self.postgis_leaves,"query_groups":self.group_count,
    "native_passthrough":self.passthrough,"issues":self.issues,"maplibre_unsupported":self.maplibre_unsupported,"native_fidelity_issues":self.native_fidelity_issues,
    "map":self.bundle.as_ref().map(|b|&b.map),"data_revision":self.bundle.as_ref().map(|b|&b.data_revision),"active":false,
    "profile":"quantized_mvt_not_lossless","group_limit":MAX_GROUPS,"logical_region_zoom":14,"physical_maxzoom":self.cache_maxzoom,"z22_source_grid_css_px":2f64.powi(22-i32::from(self.cache_maxzoom))/16.0,"addressing":"sparse_actual_xyz"})}
}
fn hex(b:&[u8])->String{b.iter().map(|v|format!("{v:02x}")).collect()}
fn canonical(v:&Value)->Result<Vec<u8>>{
 // UTF-8 compact sorted JSON; match Go's encoding/json escaping of U+2028/29.
 fn ordered(v:&Value)->Value{match v{Value::Object(m)=>Value::Object(m.iter().map(|(k,v)|(k.clone(),ordered(v))).collect::<BTreeMap<_,_>>().into_iter().collect()),Value::Array(a)=>Value::Array(a.iter().map(ordered).collect()),_=>v.clone()}}
 let s=serde_json::to_string(&ordered(v))?;
 Ok(s.replace('\u{2028}',"\\u2028").replace('\u{2029}',"\\u2029").into_bytes())
}
pub(in crate::server) fn digest(v:&Value)->Result<String>{Ok(hex(&Sha256::digest(canonical(v)?)))}
fn ident(s:&str)->Result<String>{
 ensure!(!s.is_empty()&&s.len()<=63&&s.bytes().enumerate().all(|(i,b)|b.is_ascii_alphabetic()||b==b'_'||(i>0&&b.is_ascii_digit())),"invalid registered identifier");
 Ok(format!("\"{s}\""))
}
fn token(s:&str)->bool{!s.is_empty()&&s.len()<=80&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-')}
fn normalize(f:&FilterExpr)->Result<FilterExpr>{
 f.validate()?;
 fn walk(f:&FilterExpr)->Result<FilterExpr>{match f{
  FilterExpr::And{children}|FilterExpr::Or{children}=>{
   let and=matches!(f,FilterExpr::And{..});let mut all=Vec::new();
   for c in children {let c=walk(c)?;match c{FilterExpr::And{children} if and=>all.extend(children),FilterExpr::Or{children} if !and=>all.extend(children),v=>all.push(v)}}
   let mut keyed=all.into_iter().map(|v|Ok((canonical(&serde_json::to_value(&v)?)?,v))).collect::<Result<Vec<_>>>()?;
   keyed.sort_by(|a,b|a.0.cmp(&b.0));keyed.dedup_by(|a,b|a.0==b.0);
   let mut children=keyed.into_iter().map(|(_,v)|v).collect::<Vec<_>>();
   if children.len()==1{return Ok(children.pop().unwrap())}
   Ok(if and{FilterExpr::And{children}}else{FilterExpr::Or{children}})
  },_=>Ok(f.clone())}}
 let out=walk(f)?;out.validate()?;Ok(out)
}
pub(in crate::server) fn member_for_filter(filter:Option<&FilterExpr>)->Result<String>{membership_token(&filter.map(normalize).transpose()?)}
fn literal(v:&BoundValue)->String{
 let s=match v {BoundValue::Integer(v)=>v.to_string(),BoundValue::Number(v)=>v.to_string(),BoundValue::Numeric(v)|BoundValue::Text(v)|BoundValue::Uuid(v)=>v.clone(),BoundValue::Bool(v)=>v.to_string()};
 // Text bytes only, then preserve catalog compiler's explicit type casts.
 // No quoted user text, SQL/Tegola tokens, locale or backslash interpolation.
 format!("convert_from(decode('{}','hex'),'UTF8')",hex(s.as_bytes()))
}
fn predicate(f:&FilterExpr,m:&TableMetadata)->Result<String>{
 let compiled=catalog::compile_filter(f,m,1)?;let mut out=String::new();let b=compiled.predicate.as_bytes();let mut i=0;
 while i<b.len(){if b[i]!=b'$'{out.push(b[i] as char);i+=1;continue;}
  let begin=i+1;i=begin;while i<b.len()&&b[i].is_ascii_digit(){i+=1;}
  ensure!(i>begin,"unexpected catalog placeholder");
  let n:usize=std::str::from_utf8(&b[begin..i])?.parse()?;ensure!(n>0,"invalid catalog placeholder");
  out.push_str(&literal(compiled.parameters.get(n-1).context("invalid catalog parameter")?));
 }
 Ok(out)
}
fn all_physical_zooms(cap:u8)->u32{(1u32<<(u32::from(cap)+1))-1}
/// Visibility is source coverage, not style paint visibility/opacity. At cap
/// retain every member that can paint any finer descendant up to z22.
pub(in crate::server) fn source_visibility_mask(l:&Layer,cap:u8)->u32{
 let mut mask=0;for z in l.cfg.min_zoom..=l.cfg.max_zoom.min(22){mask|=1u32<<z.min(cap);}mask
}
/// Mask-source geometry has its own authored active range, independent
/// of the referenced layer's display visibility/zoom range.
pub(in crate::server) fn project_source_visibility_mask(app:&App,idx:usize,cap:u8,mask_profile:bool)->u32{
 let mut result=source_visibility_mask(&app.layers[idx],cap);
 if mask_profile{
  for target in &app.layers{if let Some(mask)=&target.cfg.style.spatial_mask{
   for source in &mask.sources{if source.layer_id==app.layers[idx].cfg.id{
    for z in target.cfg.min_zoom.max(source.min_zoom)..=target.cfg.max_zoom.min(source.max_zoom).min(22){result|=1u32<<z.min(cap);}
   }}
  }}
 }
 result
}
pub(in crate::server) fn mask_source_fields(app:&App,idx:usize,enabled:bool)->BTreeSet<String>{
 if !enabled{return BTreeSet::new()}
 app.layers.iter().filter_map(|l|l.cfg.style.spatial_mask.as_ref()).flat_map(|m|m.sources.iter()).filter(|s|s.layer_id==app.layers[idx].cfg.id).filter_map(|s|s.filter.as_ref().map(|f|f.field.clone())).collect()
}
/// Standalone SDK stays strict: only a saved, explicitly authorized managed
/// project may resolve these linked native mask sources.
pub(in crate::server) fn server_mask_paint_style(app:&App,idx:usize,style:&Style,enabled:bool)->Result<Style>{
 let Some(mask)=&style.spatial_mask else{return Ok(style.clone())};
 ensure!(enabled,"managed spatial mask source profile is not active");
 mask.validate()?;
 let generation=source_cache::managed_regional_generation(&app.layers[idx]).context("mask target is not an immutable managed source")?;
 for src in &mask.sources{
  let source_idx=*app.ids.get(&src.layer_id).context("unknown mask source")?;
  let l=&app.layers[source_idx];
  ensure!(source_idx!=idx&&src.buffer_m==0.&&source_cache::managed_regional_generation(l).as_deref()==Some(generation.as_str())&&l.catalog_leaf.as_ref().is_some_and(|b|b.table.table=="planet_osm_polygon")&&l.cfg.postgis_simplify_m.is_none()&&l.overlay.is_none(),"mask requires a managed unsimplified zero-buffer polygon source");
  if let Some(f)=&src.filter{
   ensure!(f.field.strip_prefix("tags.").is_some_and(native_tag_key)||ident(&f.field).is_ok(),"unsupported mask source scalar field");
  }
 }
 let mut plain=style.clone();plain.spatial_mask=None;Ok(plain)
}
fn visibility_sql(mask:u32)->Result<String>{
 ensure!(mask!=0&&mask>>23==0,"invalid source visibility mask");
 let zooms=(0..=22).filter(|z|mask&(1u32<<z)!=0).map(|z|z.to_string()).collect::<Vec<_>>();
 Ok(format!("!Z! IN ({})",zooms.join(",")))
}
fn kind(s:&str)->Result<&'static str>{Ok(match s.to_ascii_uppercase().as_str(){
 "POINT"=>"Point","MULTIPOINT"=>"MultiPoint","LINESTRING"=>"LineString","MULTILINESTRING"=>"MultiLineString","POLYGON"=>"Polygon","MULTIPOLYGON"=>"MultiPolygon",_=>bail!("unsupported registered geometry")})}
// Same unbuffered XYZ frame used by ST_AsMVTGeom (extent 4096,
 // buffer 1024 = one-quarter tile = 64 CSS px). Never rely on provider token
 // rounding or float4 geometry bounding-box overlap to admit original points.
fn exact_point_frame_sql()->String{
 let frame="ST_TileEnvelope(!Z!,!X!,!Y!)";
 format!("ST_Expand({frame},(ST_XMax({frame})-ST_XMin({frame}))/4.0)")
}
fn group_for(m:&TableMetadata,fields:BTreeMap<String,String>,f:Option<FilterExpr>,projection:Option<NativeMvtProjection>,source_zoom_policy:Option<SourceZoomPolicy>)->Result<Group>{group_for_profile(m,fields,f,projection,source_zoom_policy,false)}
fn group_for_profile(m:&TableMetadata,fields:BTreeMap<String,String>,f:Option<FilterExpr>,projection:Option<NativeMvtProjection>,source_zoom_policy:Option<SourceZoomPolicy>,measured:bool)->Result<Group>{group_with_members_exact_profile(m,fields,f,projection,source_zoom_policy,BTreeMap::new(),measured,false,None,BTreeMap::new(),false)}
fn group_with_members(m:&TableMetadata,fields:BTreeMap<String,String>,f:Option<FilterExpr>,projection:Option<NativeMvtProjection>,source_zoom_policy:Option<SourceZoomPolicy>,members:BTreeMap<String,Option<FilterExpr>>)->Result<Group>{group_with_members_exact_profile(m,fields,f,projection,source_zoom_policy,members,false,false,None,BTreeMap::new(),false)}
fn original_identity(m:&TableMetadata)->Option<original_sql::OriginalIdentity>{
 let column=|name:&str,kind:ColumnKind|m.columns.iter().any(|c|c.name==name&&c.kind==kind&&!c.nullable);
 if m.srid!=3857{return None;}
 if (m.schema=="map_region"||m.schema.starts_with("map_region_"))
     &&matches!(m.table.as_str(),"planet_osm_line"|"planet_osm_polygon")&&column("id",ColumnKind::Text){
  Some(original_sql::OriginalIdentity::Osm)
 }else if source_cache::managed_contour_table(&m.schema,&m.table,&m.geometry_column)
     &&m.geometry_type.eq_ignore_ascii_case("LINESTRING")
     &&column("source_id",ColumnKind::Integer)&&column("part",ColumnKind::Integer){
  // The importer validates the composite PK and writes each original line
  // as stable, bounded consecutive parts. Never substitute row number,
  // geometry hash or a non-unique source_id for the exact part identity.
  Some(original_sql::OriginalIdentity::ContourPart)
 }else{None}
}
fn group_with_members_exact_profile(m:&TableMetadata,mut fields:BTreeMap<String,String>,f:Option<FilterExpr>,projection:Option<NativeMvtProjection>,source_zoom_policy:Option<SourceZoomPolicy>,members:BTreeMap<String,Option<FilterExpr>>,measured:bool,exact_points:bool,point_domain:Option<PointDomain>,visibility:BTreeMap<String,u32>,original:bool)->Result<Group>{
 ensure!(!original||!measured&&!exact_points&&visibility.is_empty()&&original_identity(m).is_some(),"original geometry requires immutable managed 2D Line/Polygon source and stable ID");
 ensure!(!measured||members.is_empty()&&visibility.is_empty(),"measured membership/visibility is unsupported");
 ensure!(!exact_points||!measured&&source_zoom_policy.is_none()&&m.srid==3857&&m.geometry_type.eq_ignore_ascii_case("POINT")&&m.table=="planet_osm_point"&&m.geometry_column=="way"&&m.schema.starts_with("map_region_")&&m.columns.iter().any(|c|c.name=="id"&&c.kind==ColumnKind::Text&&!c.nullable),"exact point requires attested 2D3857 managed Point source");
 ensure!(exact_points||point_domain.is_none(),"unbound point domain");
 ensure!(fields.len()+usize::from(!members.is_empty())+usize::from(exact_points)+usize::from(original)<=32,"native transport field budget exceeded");
 ensure!(matches!(m.srid,3857|4326),"unsupported source CRS");
 let mut geometry_type=kind(&m.geometry_type)?.to_owned();let geom=ident(&m.geometry_column)?;
 let f=f.as_ref().map(normalize).transpose()?;
 if !visibility.is_empty(){
  let tokens=if members.is_empty(){BTreeSet::from([membership_token(&f)?])}else{members.keys().cloned().collect()};
  ensure!(visibility.keys().cloned().collect::<BTreeSet<_>>()==tokens,"visibility does not match exact member contract");
  for mask in visibility.values(){visibility_sql(*mask)?;}
 }
 let table=format!("{}.{}",ident(&m.schema)?,ident(&m.table)?);
 let g=format!("t.{geom}");let projected=if let Some(policy)=&source_zoom_policy{
  ensure!(m.srid==3857,"source zoom policy only supports native Web Mercator");format!("ST_SimplifyPreserveTopology({g},({}))",policy.sql_case(|r|r.simplify_m)?)
 }else if m.srid==3857{g.clone()}else{format!("ST_Transform({g},3857)")};
 let exact_point_frame=exact_points.then(exact_point_frame_sql);
 // Tegola requires !BBOX!. Retain an indexed coarse bbox containing both its
 // provider frame and the exact encoder frame, even when provider decimals
 // round inwards. ST_Intersects below is the final f64 point admission.
 let bbox=if let Some(frame)=&exact_point_frame{format!("ST_Envelope(ST_Collect(!BBOX!,{frame}))")}else if m.srid==3857{"ST_Expand(!BBOX!,!PIXEL_WIDTH!*64)".to_owned()}else{"ST_Transform(ST_Expand(!BBOX!,!PIXEL_WIDTH!*64),4326)".to_owned()};
 let mut select=Vec::new();let mut measured_fields=Vec::new();
 ensure!(!fields.contains_key(MEMBER_FIELD),"reserved MVT membership field is not a source column");
 let mut member_where=None;
 if !members.is_empty(){
  ensure!(f.is_none()&&(2..=MAX_MEMBERS).contains(&members.len())&&fields.len()<32,"invalid managed membership group");
  let mut cases=Vec::new();let mut conditions=Vec::new();
  for (token,p) in &members{
   ensure!(*token==membership_token(p)?,"invalid managed membership token");
   let mut condition=p.as_ref().map(|f|predicate(f,m)).transpose()?.unwrap_or_else(||"TRUE".into());
   if let Some(mask)=visibility.get(token){condition=format!("({}) AND ({condition})",visibility_sql(*mask)?);}
   cases.push(format!("CASE WHEN ({condition}) THEN '{token}|' ELSE '' END"));conditions.push(format!("({condition})"));
  }
  let member_expr=format!("concat('|', {})",cases.join(", "));select.push(format!("{member_expr} AS \"{MEMBER_FIELD}\""));
  measured_fields.push((member_expr,format!("\"{MEMBER_FIELD}\"")));
  member_where=Some(conditions.join(" OR "));
 }
 for (name,typ) in &fields{
  if let Some(key)=name.strip_prefix("tags."){
   ensure!(typ=="String"&&native_tag_key(key)&&projection.as_ref().is_some_and(|p|p.tag_fields.contains(key)),"unauthorized nested tag alias");
   select.push(format!("t.\"tags\"->>'{key}' AS \"{name}\""));measured_fields.push((format!("t.\"tags\"->>'{key}'"),format!("\"{name}\"")));continue;
  }
  let c=m.columns.iter().find(|c|&c.name==name).context("unknown selected field")?;
  let id=ident(name)?;
  let expr=match(typ.as_str(),c.kind){
   ("String",ColumnKind::Text|ColumnKind::Uuid)=>format!("t.{id}::text AS {id}"),
   ("Number",ColumnKind::Integer)=>format!("t.{id}"),
   ("Number",ColumnKind::Number)=>format!("t.{id}::float8 AS {id}"),
   ("Boolean",ColumnKind::Boolean)=>format!("t.{id}"),
   _=>bail!("selected scalar type unsupported")
  };if measured||original{let scalar=if let Some((expr,_))=expr.rsplit_once(" AS "){expr.to_owned()}else{expr.clone()};measured_fields.push((scalar,id));}select.push(expr);
 }
 if exact_points{
  ensure!(!fields.contains_key(NATIVE_POINT_COORDINATE_FIELD),"reserved exact point transport field");
  // One coordinate transformation, original 2D WGS84 binary doubles from
  // big-endian WKB Point payload. Header is exactly 5 bytes for 2D Point.
  select.push(format!("('rmspt1:'||encode(substring(ST_AsBinary(ST_Transform({g},4326),'XDR') from 6 for 16),'hex')) AS \"{NATIVE_POINT_COORDINATE_FIELD}\""));
  fields.insert(NATIVE_POINT_COORDINATE_FIELD.into(),"String".into());
 }
 let mut sql=format!("SELECT ST_AsMVTGeom({projected},ST_TileEnvelope(!Z!,!X!,!Y!),4096,1024,true) AS geom{} FROM {table} AS t WHERE {g} && {bbox}",if select.is_empty(){String::new()}else{format!(", {}",select.join(", "))});
 if let Some(f)=&f{sql.push_str(" AND ");sql.push_str(&predicate(f,m)?);}
 if members.is_empty(){if let Some(mask)=visibility.get(&membership_token(&f)?){sql.push_str(&format!(" AND ({})",visibility_sql(*mask)?));}}
 if let Some(where_)=&member_where{sql.push_str(&format!(" AND ({where_})"));fields.insert(MEMBER_FIELD.into(),"String".into());}
 if let Some(policy)=&source_zoom_policy{
  // Preserve native original-geometry intersection and safe upper-bound
  // extent filter; never simplify the indexed geometry used for membership.
  sql.push_str(&format!(" AND ST_Intersects({g},{bbox})"));
  if policy.rules.iter().any(|r|r.min_extent>0.){
   let w=format!("(ST_XMax(Box3D({g}))-ST_XMin(Box3D({g})))");let h=format!("(ST_YMax(Box3D({g}))-ST_YMin(Box3D({g})))");
   let extent=if native_kind(&geometry_type)==MvtGeometryKind::Polygon{format!("({w}*{h})")}else{format!("({w}*{w}+{h}*{h})")};
   sql.push_str(&format!(" AND ({extent}>=({}) OR ST_XMin(Box3D({g})) < -20037500 OR ST_XMax(Box3D({g})) > 20037500)",policy.sql_case(|r|r.min_extent)?));
  }
  sql.push_str(&format!(" ORDER BY ST_XMin(Box3D({g})),ST_YMin(Box3D({g}))"));
 }
 if let Some(frame)=&exact_point_frame{
  // PostGIS && is a conservative float4 bbox index test; ST_AsMVTGeom can
  // round an original Point just outside the buffer onto its grid boundary.
  // Such a point must not be encoded as part of this exact source tile.
  // Keep the original f64 position, the full closed buffer and all attributes.
  sql.push_str(&format!(" AND ST_Intersects({g},{frame})"));
  // Point candidate thinning/ties must not inherit unstable heap order;
  // match the old source's coordinate ordering and use attested managed ID
  // only as a deterministic hidden tie (not a projected attribute).
  sql.push_str(&format!(" ORDER BY ST_X({g}),ST_Y({g}),t.\"id\""));
 }
 if measured{
  ensure!(m.srid==3857&&(m.schema=="map_region"||m.schema.starts_with("map_region_"))&&m.table=="planet_osm_line"&&native_kind(&geometry_type)==MvtGeometryKind::Line&&source_zoom_policy.is_none(),"measured profile requires attested managed unsimplified line source");
  ensure!(m.columns.iter().any(|c|c.name=="id"&&c.kind==ColumnKind::Text&&!c.nullable)&&fields.len()<32&&!fields.contains_key(NATIVE_MEASURE_FIELD),"measured source stable identity or attribute budget unavailable");
  let pred=f.as_ref().map(|f|predicate(f,m)).transpose()?;
  sql=measured_sql::measured_line_sql(&table,&g,&format!("{g} && b.frame AND ST_Intersects({g},b.frame)"),&measured_fields,pred.as_deref(),"t.\"id\"");
  fields.insert(NATIVE_MEASURE_FIELD.into(),"String".into());geometry_type="LineString".into();
 }
 let mut original_page_sql=None;
 let original_geometry_type=if original{
  ensure!(matches!(native_kind(&geometry_type),MvtGeometryKind::Line|MvtGeometryKind::Polygon),"original geometry kind unsupported");
  let mut conditions=Vec::new();if let Some(filter)=&f{conditions.push(predicate(filter,m)?);}if let Some(where_)=&member_where{conditions.push(where_.clone());}
  if let Some(policy)=&source_zoom_policy{
   if policy.rules.iter().any(|r|r.min_extent>0.){
    let w=format!("(ST_XMax(Box3D({g}))-ST_XMin(Box3D({g})))");let h=format!("(ST_YMax(Box3D({g}))-ST_YMin(Box3D({g})))");let extent=if native_kind(&geometry_type)==MvtGeometryKind::Polygon{format!("({w}*{h})")}else{format!("({w}*{w}+{h}*{h})")};
    conditions.push(format!("({extent}>=({}) OR ST_XMin(Box3D({g})) < -20037500 OR ST_XMax(Box3D({g})) > 20037500)",policy.sql_case(|r|r.min_extent)?));
   }
  }
  let combined=(!conditions.is_empty()).then(||conditions.join(" AND "));
  let identity=original_identity(m).context("missing stable original identity")?;
  let halo_px=if source_zoom_policy.is_some(){SCHEDULED_ORIGINAL_HALO_PX}else{64};
  sql=original_sql::original_geometry_sql_profile(&table,&g,&projected,&measured_fields,combined.as_deref(),ORIGINAL_WKB_MAX_BYTES,halo_px,identity);
  original_page_sql=Some(original_sql::original_page_sql(&table,&g,&projected,&measured_fields,combined.as_deref(),ORIGINAL_WKB_MAX_BYTES,halo_px,identity));
  fields.insert(ORIGINAL_FIELD.into(),"String".into());
  Some(std::mem::replace(&mut geometry_type,"Point".into()))
 }else{None};
 // Query identity contains only exact source selection and projection, not
 // leaf IDs, paint order, visibility, zoom or style revision.
 let mut identity=json!({"schema":m.schema,"table":m.table,"geometry":m.geometry_column,"srid":m.srid,"geometry_type":geometry_type,"fields":fields,"filter_expr":f,"sql":sql});
 if let Some(p)=&projection{identity["native_projection"]=serde_json::to_value(p)?;}if let Some(p)=&source_zoom_policy{identity["source_zoom_policy"]=serde_json::to_value(p)?;}if !members.is_empty(){identity["members"]=serde_json::to_value(&members)?;}
 if !visibility.is_empty(){identity["source_visibility"]=json!(visibility);}
 if measured{identity["native_line_measures"]=json!(true);identity["native_line_measure_encoding"]=json!("rmsm1");}
 if let Some(kind)=&original_geometry_type{identity["native_original_wkb_encoding"]=json!("rmsw1");identity["original_geometry_type"]=json!(kind);identity["native_original_wkb_max_bytes"]=json!(ORIGINAL_WKB_MAX_BYTES);if let Some(page)=&original_page_sql{identity["native_original_page_profile"]=json!("rms-pages-v1");identity["native_original_page_sql"]=json!(page);}}
 if exact_points{identity["native_point_coordinates"]=json!(NATIVE_POINT_COORDINATE_ENCODING);if let Some(domain)=&point_domain{identity["native_point_domain"]=json!(domain);}}
 let id=format!("q_{}",&digest(&identity)?[..24]);let name=format!("l_{}",hex(id.as_bytes()));
 Ok(Group{id,name,sql,geometry_type,fields,filter:f,projection,source_zoom_policy,members,measured,exact_points,point_domain,visibility,original_geometry_type,original_geometry_max_bytes:original.then_some(ORIGINAL_WKB_MAX_BYTES),original_page_sql})
}
pub(in crate::server) fn external_revisions()->Result<BTreeMap<String,String>>{
 let raw=std::env::var("MAP_TEGOLA_EXTERNAL_REVISIONS_JSON").unwrap_or_else(|_|"{}".into());ensure!(raw.len()<=16*1024,"revision policy too large");
 let v:BTreeMap<String,String>=serde_json::from_str(&raw)?;ensure!(v.len()<=64&&v.iter().all(|(k,v)|token(k)&&token(v)),"invalid revision policy");Ok(v)
}
pub(in crate::server) fn public_fields()->Result<BTreeMap<String,BTreeSet<String>>>{
 let raw=std::env::var("MAP_TEGOLA_PROJECT_FIELDS_JSON").unwrap_or_else(|_|"{}".into());ensure!(raw.len()<=256*1024,"field policy too large");
 let v:BTreeMap<String,BTreeSet<String>>=serde_json::from_str(&raw)?;ensure!(v.len()<=4096&&v.values().all(|x|x.len()<=32&&x.iter().all(|f|ident(f).is_ok())),"invalid public field policy");Ok(v)
}
fn fields_for(style:&Style,m:&TableMetadata,allow:Option<&BTreeSet<String>>,managed:bool)->Result<(BTreeMap<String,String>,Option<NativeMvtProjection>)>{
 let mut projection=NativeMvtProjection::default();
 let mut required=if managed{
  let r=mvt_native_requirements(style)?;projection.tag_fields=r.managed_tags;
  r.direct.union(&r.optional_direct).cloned().collect::<BTreeSet<_>>()
 }else{mvt_required_fields(style)?};
 if let Some(extra)=allow{required.extend(extra.iter().cloned());}
 let mut out=BTreeMap::new();
 for field in required{
  ensure!(managed||allow.is_some_and(|p|p.contains(&field)),"required field not authorized in raw public MVT");
  ensure!(field!=m.geometry_column&&field!="geom"&&field!="tags"&&!field.starts_with("__rms_"),"reserved MVT field");
  let Some(c)=m.columns.iter().find(|c|c.name==field)else{
   ensure!(managed&&!allow.is_some_and(|p|p.contains(&field)),"required scalar field unavailable");
   projection.missing_fields.insert(field);continue;
  };
  ident(&field)?;
  let typ=match c.kind{ColumnKind::Text|ColumnKind::Uuid=>"String",ColumnKind::Integer|ColumnKind::Number=>"Number",ColumnKind::Boolean=>"Boolean",_=>bail!("required scalar field unsupported")};
  if c.nullable{projection.null_fields.insert(field.clone());}
  out.insert(field,typ.into());
 }
 if !projection.tag_fields.is_empty(){
  ensure!(managed&&m.columns.iter().any(|c|c.name=="tags"&&c.pg_type=="jsonb"&&!c.nullable),"managed Flex tag schema unavailable");
  for key in &projection.tag_fields{ensure!(native_tag_key(key),"invalid managed tag key");out.insert(format!("tags.{key}"),"String".into());}
 }
 ensure!(out.len()<=32,"projected field count exceeds managed profile");
 let projection=if projection==NativeMvtProjection::default()&&(!managed||mvt_required_fields(style).is_ok()){None}else{Some(projection)};
 if let Some(p)=&projection{p.validate(&MvtLayerSpec{name:"compiled".into(),fields:out.clone(),filter:None})?;}
 Ok((out,projection))
}
fn fields_for_mask_sources(style:&Style,m:&TableMetadata,allow:Option<&BTreeSet<String>>,managed:bool,mask_fields:&BTreeSet<String>)->Result<(BTreeMap<String,String>,Option<NativeMvtProjection>)>{
 if mask_fields.is_empty(){return fields_for(style,m,allow,managed)}
 ensure!(managed&&native_kind(kind(&m.geometry_type)?)==MvtGeometryKind::Polygon,"mask source must be a managed polygon");
 let mut direct=allow.cloned().unwrap_or_default();
 for f in mask_fields{if !f.starts_with("tags."){direct.insert(f.clone());}}
 let (mut out,projection)=fields_for(style,m,Some(&direct),managed)?;
 let mut projection=projection.unwrap_or_default();
 for field in mask_fields{if let Some(key)=field.strip_prefix("tags."){
  ensure!(native_tag_key(key)&&m.columns.iter().any(|c|c.name=="tags"&&c.pg_type=="jsonb"&&!c.nullable),"mask source exact managed tag unavailable");
  projection.tag_fields.insert(key.into());ensure!(out.insert(field.clone(),"String".into()).is_none_or(|v|v=="String"),"mask field type mismatch");
 }else{ensure!(out.contains_key(field),"mask scalar source field missing");}}
 ensure!(out.len()<=32,"projected mask source field budget");
 projection.validate(&MvtLayerSpec{name:"compiled".into(),fields:out.clone(),filter:None})?;
 Ok((out,Some(projection)))
}
fn native_kind(s:&str)->MvtGeometryKind{if s.ends_with("Polygon"){MvtGeometryKind::Polygon}else if s.ends_with("LineString"){MvtGeometryKind::Line}else{MvtGeometryKind::Point}}
fn geom_type(s:&str)->&str{if s.ends_with("Polygon"){"Polygon"}else if s.ends_with("LineString"){"LineString"}else{"Point"}}
fn color(v:[f32;4])->String{format!("#{:02x}{:02x}{:02x}",(v[0].clamp(0.,1.)*255.).round() as u8,(v[1].clamp(0.,1.)*255.).round() as u8,(v[2].clamp(0.,1.)*255.).round() as u8)}
fn q(s:&str)->String{serde_json::to_string(s).expect("TOML safe string")}
fn generate(project:&str,req:&Request,scope:&str,data_revision:&str,groups:&BTreeMap<String,Group>,leaves:&BTreeMap<String,Leaf>,paint:Vec<Value>,unsupported:&[Issue],native_fidelity:&[Issue],group_shards:bool,mask_profile:bool,decoded_layer_allowance:usize)->Result<Bundle>{
 ensure!(matches!(decoded_layer_allowance,LEGACY_DECODED_LAYER_BYTES|MANAGED_DECODED_LAYER_BYTES),"invalid generation decoded layer allowance");
 ensure!(groups.values().all(|g|g.original_geometry_max_bytes.is_none_or(|n|g.original_geometry_type.is_some()&&matches!(n,PREVIOUS_ORIGINAL_WKB_MAX_BYTES|ORIGINAL_WKB_MAX_BYTES)&&decoded_layer_allowance==MANAGED_DECODED_LAYER_BYTES)),"invalid original geometry feature admission");
 let cap=req.cache_maxzoom;
 let layers=groups.values().map(|g|{let mut layer=json!({"id":g.id,"name":g.name,"sql":g.sql,"geometry_type":g.geometry_type,"fields":g.fields,"filters":[],"filter_expr":g.filter});if let Some(p)=&g.projection{layer["native_projection"]=json!(p);}if let Some(p)=&g.source_zoom_policy{layer["source_zoom_policy"]=json!(p);}if !g.members.is_empty(){layer["members"]=json!(g.members);}if !g.visibility.is_empty(){layer["source_visibility"]=json!(g.visibility);}if let Some(kind)=&g.original_geometry_type{layer["native_original_wkb_encoding"]=json!("rmsw1");layer["original_geometry_type"]=json!(kind);if let Some(max)=g.original_geometry_max_bytes{layer["native_original_wkb_max_bytes"]=json!(max);}if let Some(page)=&g.original_page_sql{layer["native_original_page_profile"]=json!("rms-pages-v1");layer["native_original_page_sql"]=json!(page);}}if g.measured{layer["native_line_measures"]=json!(true);layer["native_line_measure_encoding"]=json!("rmsm1");}if g.exact_points{layer["native_point_coordinates"]=json!(NATIVE_POINT_COORDINATE_ENCODING);if let Some(domain)=&g.point_domain{layer["native_point_domain"]=json!(domain);}}layer}).collect::<Vec<_>>();
 let mut source=json!({"project":project,"source_id":scope,"data_revision":data_revision,"cap":cap,"layers":layers,"validation_profile":"rust-native-mvt-v1","anchor_policy":{"logical_region_zoom":14,"physical_maxzoom":cap,"addressing":"sparse_actual_xyz"},
   "consumer_limits":{"compressed_bytes":map_tile_render_gpu::mvt_decode::MAX_COMPRESSED_BYTES,"expanded_bytes":map_tile_render_gpu::mvt_decode::MAX_EXPANDED_BYTES,"features":map_tile_render_gpu::mvt_decode::MAX_WIRE_FEATURES,"vertices_per_layer":250000,"command_varints":map_tile_render_gpu::mvt_decode::MAX_WIRE_COMMANDS,"tags":map_tile_render_gpu::mvt_decode::MAX_WIRE_TAGS,"decoded_layer_bytes":decoded_layer_allowance,"decoded_project_bytes":33554432}});
 if group_shards{source["cache_layout"]=json!("group_shards_v1");}
 if mask_profile{ensure!(group_shards,"managed mask profile requires group cache");source["native_mask_profile"]=json!("zero_buffer_managed_v1");}
 let map=format!("rms_{}",&digest(&source)?[..24]);
 let manifest=json!({"format":"rms-tegola-cache-v2","map":map,"cache_maxzoom":cap,"source_manifest":source,"native_lossless":false});
 let mut toml=format!("tile_buffer = 64\n[webserver]\nport = \"127.0.0.1:8080\"\n[cache]\ntype = \"file\"\nbasepath = \"${{TEGOLA_CACHE_PATH}}\"\nmax_zoom = {cap}\n[[providers]]\nname = \"rms\"\ntype = \"mvt_postgis\"\nuri = \"${{TEGOLA_PG_URI}}\"\nsrid = 3857\n");
 for g in groups.values(){toml.push_str(&format!("[[providers.layers]]\nname = {}\ngeometry_type = {}\ngeometry_fieldname = \"geom\"\nid_fieldname = \"\"\nsql = {}\n",q(&g.name),q(&g.geometry_type),q(&g.sql)));}
 toml.push_str(&format!("[[maps]]\nname = {}\n",q(&map)));
 for g in groups.values(){toml.push_str(&format!("[[maps.layers]]\nname = {}\nprovider_layer = {}\nmin_zoom = 0\nmax_zoom = {cap}\n",q(&g.name),q(&format!("rms.{}",g.name))));}
 let bindings=json!({"format":"rms-tegola-bindings-v1","project":project,"style_revision":req.revision,"map":map,"data_revision":data_revision,"leaves":leaves,"maplibre_unsupported":unsupported.iter().map(|u|&u.id).collect::<Vec<_>>(),"native_unsupported":[],"native_fidelity_issues":native_fidelity});
 let url=format!("/api/projects/{project}/tegola/tiles/{{z}}/{{x}}/{{y}}.pbf?map={map}&rev={}",req.revision);
 let tilejson=json!({"tilejson":"3.0.0","scheme":"xyz","tiles":[url],"tileSize":256,"minzoom":0,"maxzoom":cap,
  "vector_layers":groups.values().map(|g|{let mut visible_fields=g.fields.clone();visible_fields.remove(NATIVE_POINT_COORDINATE_FIELD);json!({"id":g.name,"fields":visible_fields,"minzoom":0,"maxzoom":cap})}).collect::<Vec<_>>()});
 // Relative route only: the API/adapter must resolve against trusted origin
 // before delivery/export. Never reflect untrusted Host or credentials.
 let mut layers=vec![json!({"id":"background","type":"background","paint":{"background-color":"#e5e9e9"}})];layers.extend(paint);
 let style=json!({"version":8,"name":"RustMap Studio · Tegola","metadata":{"rustmap:profile":"quantized MVT","rustmap:xyz-tile-size":256,"rustmap:camera-offset":-1,"rustmap:logical-region-zoom":14,"rustmap:physical-maxzoom":cap,"rustmap:maplibre-style-compatible":unsupported.is_empty()},
  "sources":{"map-data":{"type":"vector","tiles":tilejson["tiles"],"scheme":"xyz","minzoom":0,"maxzoom":cap}},"layers":layers});
 ensure!(serde_json::to_vec(&manifest)?.len()<=MAX_OUTPUT&&toml.len()<=MAX_OUTPUT&&serde_json::to_vec(&bindings)?.len()<=MAX_OUTPUT&&serde_json::to_vec(&style)?.len()<=MAX_OUTPUT&&serde_json::to_vec(&tilejson)?.len()<=MAX_OUTPUT,"compiled project bundle exceeds profile");
 Ok(Bundle{map,data_revision:data_revision.into(),manifest,toml,bindings,style,tilejson})
}
#[derive(Clone)]
struct Eligible {idx:usize,m:TableMetadata,fields:BTreeMap<String,String>,projection:Option<NativeMvtProjection>,policy:Option<SourceZoomPolicy>,filter:Option<FilterExpr>,exact_points:bool,point_domain:Option<PointDomain>,visibility:u32,cap:u8,request_mask:Option<u32>,original:bool}
struct Cluster {m:TableMetadata,fields:BTreeMap<String,String>,projection:Option<NativeMvtProjection>,policy:Option<SourceZoomPolicy>,members:BTreeMap<String,Option<FilterExpr>>,leaves:Vec<(usize,String)>,exact_points:bool,point_domain:Option<PointDomain>,visibility:BTreeMap<String,u32>,cap:u8,request_mask:Option<u32>,original:bool}
impl Cluster{
 fn new(v:Eligible)->Result<Self>{let token=membership_token(&v.filter)?;Ok(Self{m:v.m,fields:v.fields,projection:v.projection,policy:v.policy,members:BTreeMap::from([(token.clone(),v.filter)]),leaves:vec![(v.idx,token.clone())],exact_points:v.exact_points,point_domain:v.point_domain,visibility:BTreeMap::from([(token,v.visibility)]),cap:v.cap,request_mask:v.request_mask,original:v.original})}
 fn try_add(&mut self,v:&Eligible)->Result<bool>{
  if self.m.schema!=v.m.schema||self.m.table!=v.m.table||self.m.geometry_column!=v.m.geometry_column||self.m.srid!=v.m.srid||self.m.geometry_type!=v.m.geometry_type||self.policy!=v.policy||self.exact_points!=v.exact_points||self.point_domain!=v.point_domain||self.request_mask!=v.request_mask||self.original!=v.original{return Ok(false)}
  let token=membership_token(&v.filter)?;if let Some(existing)=self.members.get(&token){ensure!(existing==&v.filter,"managed membership hash collision");}
  let count=self.members.len()+usize::from(!self.members.contains_key(&token));if count>MAX_MEMBERS{return Ok(false)}
  let mut fields=self.fields.clone();for (name,typ) in &v.fields{if let Some(previous)=fields.insert(name.clone(),typ.clone()){ensure!(previous==*typ,"physical field type disagreement");}}
  if fields.len()+usize::from(count>1)+usize::from(self.exact_points)+usize::from(self.original)>32{return Ok(false)}
  let projection=match (&self.projection,&v.projection){(None,None)=>None,(a,b)=>{let mut p=a.clone().unwrap_or_default();if let Some(b)=b{p.null_fields.extend(b.null_fields.iter().cloned());p.missing_fields.extend(b.missing_fields.iter().cloned());p.tag_fields.extend(b.tag_fields.iter().cloned());}if p.validate(&MvtLayerSpec{name:"compiled".into(),fields:fields.clone(),filter:None}).is_err(){return Ok(false)}Some(p)}};
  self.fields=fields;self.projection=projection;self.members.insert(token.clone(),v.filter.clone());self.leaves.push((v.idx,token.clone()));self.visibility.entry(token).and_modify(|m|*m|=v.visibility).or_insert(v.visibility);Ok(true)
 }
 fn finish(self)->Result<(Group,Vec<(usize,Option<String>)>)>{
  let multi=self.members.len()>1;let filter=if multi{None}else{self.members.values().next().cloned().flatten()};
  let visibility=if self.visibility.values().all(|m|*m==all_physical_zooms(self.cap)){BTreeMap::new()}else{self.visibility};
  let group=group_with_members_exact_profile(&self.m,self.fields,filter,self.projection,self.policy,if multi{self.members}else{BTreeMap::new()},false,self.exact_points,self.point_domain,visibility,self.original)?;
  Ok((group,self.leaves.into_iter().map(|(i,token)|(i,multi.then_some(token))).collect()))
 }
}
fn coalesce_managed(mut candidates:Vec<Eligible>)->Result<Vec<(Group,Vec<(usize,Option<String>)>)>>{
 // Sort deterministic source contracts, not paint order; the same catalog
 // and projected field sets give the same immutable groups and member IDs.
 let mut keyed=Vec::new();for v in candidates.drain(..){let mut contract=json!({"schema":v.m.schema,"table":v.m.table,"geom":v.m.geometry_column,"srid":v.m.srid,"kind":v.m.geometry_type,"policy":v.policy,"fields":v.fields,"projection":v.projection,"filter":v.filter});if v.original{contract["original"]=json!(true);}if v.exact_points{contract["exact_points"]=json!(true);contract["point_domain"]=json!(v.point_domain);}let key=canonical(&contract)?;keyed.push((key,v));}
 keyed.sort_by(|a,b|a.0.cmp(&b.0));let mut clusters:Vec<Cluster>=Vec::new();
 for (_,v) in keyed{let mut added=false;for c in &mut clusters{if c.try_add(&v)?{added=true;break}}if !added{clusters.push(Cluster::new(v)?);}}
 clusters.into_iter().map(Cluster::finish).collect()
}
// Keep ordinary metadata failures scoped to the registered table. A failed
// PostgreSQL statement aborts its transaction unless rolled back to a
// savepoint; continuing in that same failed transaction would mislabel every
// other layer. No SQL, credentials, or raw database messages leave this plan.
async fn inspect_metadata(tx:&mut tokio_postgres::Transaction<'_>,table:&catalog::TableRef)->Result<std::result::Result<(TableMetadata,i32),&'static str>>{
 use map_tile_render_gpu::source_failure::{SourceFailure,SourceFailureKind::*};
 let sp=tx.savepoint("rms_metadata").await?;
 let inspected=async{
  let m=catalog::inspect_table(&sp,table).await?;
  let d:i32=sp.query_opt("SELECT coord_dimension::integer FROM public.geometry_columns WHERE f_table_schema=$1 AND f_table_name=$2 AND f_geometry_column=$3",&[&m.schema,&m.table,&m.geometry_column]).await?.context("configured geometry metadata missing")?.try_get(0)?;
  Ok::<_,anyhow::Error>((m,d))
 }.await;
 match inspected{
  Ok(value)=>{sp.commit().await?;Ok(Ok(value))},
  Err(error)=>{
   sp.rollback().await?;
   let reason=match error.downcast_ref::<SourceFailure>().map(|v|v.0){
    Some(MissingRelation)=>"catalog_relation_or_geometry_missing",
    Some(QueryTimeout)=>"catalog_metadata_timeout",
    Some(ConnectionUnavailable)=>"catalog_connection_unavailable",
    _=>{
     // Exact, registered physical relation only. This authorization check
     // reads no row data and deliberately exposes no schema/table names.
     let permission=tx.savepoint("rms_permission").await?;
     let check=permission.query_opt("SELECT pg_catalog.has_schema_privilege(n.oid,'USAGE'),pg_catalog.has_table_privilege(c.oid,'SELECT') FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1 AND c.relname=$2",&[&table.schema,&table.table]).await;
     match check{
      Ok(row)=>{permission.commit().await?;match row{
       None=>"catalog_relation_or_geometry_missing",
       Some(r) if matches!(r.try_get::<_,bool>(0),Ok(false))||matches!(r.try_get::<_,bool>(1),Ok(false))=>"catalog_permission_denied",
       _=>"catalog_metadata_or_geometry_unsupported",
      }},
      Err(_)=>{permission.rollback().await?;"catalog_metadata_unavailable"}
     }
    }
   };
   Ok(Err(reason))
  }
 }
}
fn field_issue(error:&anyhow::Error)->&'static str{
 // Only these compiler-owned static error contracts are distinguished.
 // Do not surface arbitrary driver, parser, or external provider text.
 match error.to_string().as_str(){
  "required field not authorized in raw public MVT"=>"required_field_not_authorized",
  "required scalar field unavailable"|"mask scalar source field missing"=>"required_scalar_field_missing",
  "required scalar field unsupported"|"mask field type mismatch"=>"required_scalar_field_type_unsupported",
  "managed Flex tag schema unavailable"|"mask source exact managed tag unavailable"=>"managed_tag_schema_unavailable",
  "reserved MVT field"|"invalid managed tag key"=>"invalid_or_reserved_field",
  "projected field count exceeds managed profile"|"projected mask source field budget"=>"projected_field_budget",
  _=>"native_style_or_public_fields_unsupported",
 }
}
fn close_failed_mask_dependencies(app:&Shared,issues:&mut Vec<Issue>){
 let mut failed=issues.iter().map(|v|v.id.clone()).collect::<BTreeSet<_>>();
 loop{
  let mut changed=false;
  for l in &app.layers{
   if !failed.contains(&l.cfg.id)&&l.cfg.style.spatial_mask.as_ref().is_some_and(|mask|mask.sources.iter().any(|src|failed.contains(&src.layer_id))){
    failed.insert(l.cfg.id.clone());issues.push(Issue{id:l.cfg.id.clone(),reason:"mask_dependency_unavailable"});changed=true;
   }
  }
  if !changed{break}
 }
}
// Parse and describe each generated physical SQL query, including hidden
// leaves, on the same restricted read-only role used by Tegola. Only the
// compiler's own spatial tokens are substituted; user literal values have
// already been hex encoded by predicate(). PostgreSQL does not execute this
// statement or materialize MVT. A short savepoint-local timeout bounds DDL
// locks and restores the original metadata transaction settings on rollback.
fn preflight_sql(sql:&str)->Result<String>{
 ensure!(!sql.contains(';'),"unexpected query terminator in compiler output");
 Ok(sql.replace("!BBOX!","ST_TileEnvelope(14,5000,5000)").replace("!PIXEL_WIDTH!","9.554628535647032::double precision").replace("!Z!","14").replace("!X!","5000").replace("!Y!","5000"))
}
fn query_preflight_reason(error:&tokio_postgres::Error)->&'static str{
 match error.as_db_error().map(|e|e.code().code()){
  Some("42P01"|"42703"|"3F000")=>"tegola_query_relation_or_column_missing",
  Some("42501")=>"tegola_query_permission_denied",
  Some("42883"|"42804"|"42846"|"42P18")=>"tegola_query_type_unsupported",
  Some("42601")=>"tegola_query_syntax_invalid",
  Some("57014"|"55P03")=>"tegola_query_preflight_timeout",
  _=>"tegola_query_validation_unavailable",
 }
}
fn declared_query_output(g:&Group,columns:&[tokio_postgres::Column])->bool{
 let mut seen=BTreeSet::new();
 columns.len()==g.fields.len()+1&&columns.iter().all(|c|{
  if !seen.insert(c.name()){return false}
  let ty=c.type_().name();
  if c.name()=="geom"{return ty=="geometry"}
  match g.fields.get(c.name()).map(String::as_str){
   Some("String")=>matches!(ty,"text"|"varchar"|"bpchar"),
   Some("Number")=>matches!(ty,"int2"|"int4"|"int8"|"float4"|"float8"|"numeric"),
   Some("Boolean")=>ty=="bool",
   _=>false,
  }
 })&&seen.contains("geom")
}
async fn validate_generated_group(tx:&mut tokio_postgres::Transaction<'_>,group:&Group)->Result<Option<&'static str>>{
 let sql=match preflight_sql(&group.sql){Ok(sql)=>sql,Err(_)=>return Ok(Some("tegola_query_syntax_invalid"))};
 let sp=tx.savepoint("rms_query_preflight").await?;
 sp.batch_execute("SET LOCAL statement_timeout = '750ms'; SET LOCAL lock_timeout = '500ms';").await?;
 let issue=match sp.prepare(&sql).await{
  Ok(stmt)=>{let matches=stmt.params().is_empty()&&declared_query_output(group,stmt.columns());drop(stmt);if matches{None}else{Some("tegola_query_output_schema_mismatch")}},
  Err(error)=>Some(query_preflight_reason(&error)),
 };
 sp.rollback().await?;Ok(issue)
}
type PhysicalGroups=Vec<(Group,Vec<(usize,Option<String>)>)>;
fn build_eligible_groups(managed:bool,eligible:Vec<Eligible>,measured:PhysicalGroups)->Result<PhysicalGroups>{
 let mut built=if managed{coalesce_managed(eligible)?}else{
  eligible.into_iter().map(|v|Ok((group_for(&v.m,v.fields,v.filter,v.projection,v.policy)?,vec![(v.idx,None)]))).collect::<Result<Vec<_>>>()?
 };
 built.extend(measured);Ok(built)
}
async fn preflight_physical_groups(app:&Shared,tx:&mut tokio_postgres::Transaction<'_>,managed:bool,eligible:Vec<Eligible>,measured:PhysicalGroups,issues:&mut Vec<Issue>)->Result<PhysicalGroups>{
 let mut verified=BTreeSet::new();let mut rejected_groups=BTreeMap::<String,&'static str>::new();let mut probes=0usize;
 // A failed physical group is identified atomically. Rebuild any remaining
 // healthy memberships/mask targets from the same authorized candidates,
 // with a finite retry budget; never keep an unbound member in the cache.
 for _ in 0..3{
  close_failed_mask_dependencies(app,issues);
  let failed=issues.iter().map(|v|v.id.as_str()).collect::<BTreeSet<_>>();
  let built=build_eligible_groups(managed,eligible.iter().filter(|v|!failed.contains(app.layers[v.idx].cfg.id.as_str())).cloned().collect(),measured.iter().filter(|(_,bindings)|bindings.iter().all(|(idx,_)|!failed.contains(app.layers[*idx].cfg.id.as_str()))).cloned().collect())?;
  if built.iter().map(|(g,_)|&g.id).collect::<BTreeSet<_>>().len()>MAX_GROUPS{return Ok(built)}
  let mut rejected=false;
  for (group,bindings) in &built{
   if verified.contains(&group.id){continue}
   let issue=if let Some(reason)=rejected_groups.get(&group.id){Some(*reason)}else{
    if probes>=2*MAX_GROUPS{issues.push(Issue{id:"project".into(),reason:"query_preflight_budget"});return Ok(vec![])}
    probes+=1;validate_generated_group(tx,group).await?
   };
   if let Some(reason)=issue{
    rejected_groups.insert(group.id.clone(),reason);
    for (idx,_) in bindings{issues.push(Issue{id:app.layers[*idx].cfg.id.clone(),reason});}
    rejected=true;
   }else{verified.insert(group.id.clone());}
  }
  if !rejected{return Ok(built)}
 }
 issues.push(Issue{id:"project".into(),reason:"query_preflight_budget"});Ok(vec![])
}
/// First saved SQL profile: one explicit versioned external connection,
/// query-derived layers only (local raster/vector passthrough stays separate).
/// Every source is re-described under the read-only role before lowering.
async fn compile_saved_queries(app:&Shared,project:&str,req:&Request)->Result<Plan>{
 let mut plan=Plan{cache_maxzoom:req.cache_maxzoom,issues:vec![],maplibre_unsupported:vec![],native_fidelity_issues:vec![],group_count:0,postgis_leaves:0,passthrough:vec![],bundle:None,preview_bundle:None};
 let first=app.layers.iter().find(|l|l.query.is_some()).context("saved query missing")?;
 let authority=first.query.as_ref().unwrap();let source=authority.source_id();let revision=&authority.data_revision;let dsn=first.dsn.as_deref().context("missing query connection")?;
 let fields_policy=public_fields()?;
 let scope=format!("src_{}",&hex(&Sha256::digest(serde_json::to_vec(&(source,dsn))?))[..24]);
 let mut groups=BTreeMap::new();let mut leaves=BTreeMap::new();let mut paint=Vec::new();
 let mut checked_queries=BTreeMap::new();
 for (idx,l) in app.layers.iter().enumerate(){
  if !matches!(l.cfg.kind,Kind::Postgis){plan.passthrough.push(l.cfg.id.clone());if l.cfg.visible&&l.cfg.opacity>0.{plan.maplibre_unsupported.push(Issue{id:l.cfg.id.clone(),reason:"non_tegola_source"})}continue}
  plan.postgis_leaves+=1;
  let Some(q)=&l.query else{plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"mixed_saved_query_source_profile"});continue};
  if q.source_id()!=source||&q.data_revision!=revision||l.dsn.as_deref()!=Some(dsn)||!q.verify_saved_revision()||l.overlay.is_some(){plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"saved_query_source_revision_or_scope"});continue}
  // Re-describe each exact persisted query once per compiler operation,
  // not once per dependent style. Include SQL and contract in the key.
  let key=(q.fingerprint.clone(),q.request.sql.clone(),serde_json::to_string(&q.request.geometry)?);
  if !checked_queries.contains_key(&key){ensure!(checked_queries.len()<8,"saved SELECT source budget exceeded");
   let checked=super::saved_select_api::verify_request(app,&q.request).await.map_err(|_|anyhow::anyhow!("saved query metadata could not be revalidated"))?;
   ensure!(checked.verified.source_fingerprint==q.fingerprint&&checked.verified.data_revision==*revision&&checked.dsn==dsn,"saved query identity changed; save again");
   checked_queries.insert(key.clone(),checked);
  }
  let checked=&checked_queries[&key];
  let geometry=&q.request.geometry;let kind=native_kind(&geometry.geometry_type);
  let fields=geometry.fields.iter().map(|(k,v)|(k.clone(),format!("{v:?}"))).collect::<BTreeMap<_,_>>();
  let allow=fields_policy.get(&format!("project/{project}/{}",l.cfg.id));
  let required=mvt_required_fields(&l.cfg.style);
  if required.is_err()||required.as_ref().is_ok_and(|r|r.iter().any(|f|!fields.contains_key(f)))||(!fields.is_empty()&&!allow.is_some_and(|p|fields.keys().all(|f|p.contains(f)))){plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"saved_query_style_or_public_fields_unsupported"});continue}
  if !l.cfg.style.mvt_supported(l.cfg.min_zoom)||coverage_contract(l,&l.cfg.style,kind,false,false,req.cache_maxzoom,false).is_err(){plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"saved_query_style_coverage_unsupported"});continue}
  let filter=q.filter.as_ref().map(normalize).transpose()?;
  let sql=geometry.tile_sql_with_filter(&checked.contract,&checked.verified,filter.as_ref())?;
  let identity=json!({"query_fingerprint":q.fingerprint,"filter":filter,"sql":sql,"fields":fields,"geometry":geometry.geometry_type});
  let id=format!("q_{}",&digest(&identity)?[..24]);let name=format!("l_{}",hex(id.as_bytes()));
  let group=Group{id:id.clone(),name:name.clone(),sql,geometry_type:geometry.geometry_type.clone(),fields,filter,projection:None,source_zoom_policy:None,members:BTreeMap::new(),measured:false,exact_points:false,point_domain:None,visibility:BTreeMap::new(),original_geometry_type:None,original_geometry_max_bytes:None,original_page_sql:None};
  let identity=app.source_identities[idx].context("missing saved query source identity")?;
  leaves.insert(l.cfg.id.clone(),Leaf{source_layer:name,source_identity:hex(&identity.source),filter_identity:hex(&identity.filter),member:None,overlay_profile:None});
  if group_compatible(l,&group){paint.extend(paint_for(l,&group,None));}else if l.cfg.visible&&l.cfg.opacity>0.{plan.maplibre_unsupported.push(Issue{id:l.cfg.id.clone(),reason:"native_style_not_maplibre_basic"});}if let Some(previous)=groups.insert(id,group.clone()){ensure!(previous==group,"saved query group collision")}
  for reason in mvt_native_geometry_issues(&l.cfg.style,kind){plan.native_fidelity_issues.push(Issue{id:l.cfg.id.clone(),reason});}
 }
 ensure!(plan.postgis_leaves<=MAX_LEAVES&&groups.len()<=MAX_GROUPS,"saved query source profile exceeds limits");
 plan.group_count=groups.len();
 if plan.issues.is_empty()&&!groups.is_empty(){plan.bundle=Some(generate(project,req,&scope,revision,&groups,&leaves,paint,&plan.maplibre_unsupported,&plan.native_fidelity_issues,false,false,LEGACY_DECODED_LAYER_BYTES)?);}
 Ok(plan)
}
/// Distinct registered aliases may share the same managed generation and
/// read-only connection only after each leaf independently passes attestation.
/// A stale managed candidate must never inherit an external revision.
fn matching_catalog_scope(source:&str,dsn:&str,managed:Option<&str>,candidate_source:&str,candidate_dsn:Option<&str>,candidate_managed:Option<&str>,candidate_reserved:bool)->bool{
 candidate_dsn==Some(dsn)&&match managed{
  Some(g)=>candidate_reserved&&candidate_managed==Some(g),
  None=>!candidate_reserved&&candidate_managed.is_none()&&candidate_source==source,
 }
}
async fn compile(app:&Shared,project:&str,req:&Request)->Result<Plan>{
 ensure!((14..=22).contains(&req.cache_maxzoom)&&valid_revision(&req.revision)&&app.project_slug.as_deref()==Some(project),"invalid saved project revision or cache cap");
 if app.layers.iter().any(|l|l.query.is_some()){return compile_saved_queries(app,project,req).await}
 let mut plan=Plan{cache_maxzoom:req.cache_maxzoom,issues:vec![],maplibre_unsupported:vec![],native_fidelity_issues:vec![],group_count:0,postgis_leaves:0,passthrough:vec![],bundle:None,preview_bundle:None};
 let mut candidates=Vec::new();
 for (idx,l) in app.layers.iter().enumerate(){
  if !matches!(l.cfg.kind,Kind::Postgis){plan.passthrough.push(l.cfg.id.clone());if l.cfg.visible&&l.cfg.opacity>0.{plan.maplibre_unsupported.push(Issue{id:l.cfg.id.clone(),reason:"non_tegola_source"});}continue;}
  plan.postgis_leaves+=1;
  if l.catalog_leaf.is_none()||l.dsn.is_none()||l.overlay.is_some(){plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"unbound_or_overlay_source"});continue}
  candidates.push((idx,l));
 }
 ensure!(plan.postgis_leaves<=MAX_LEAVES,"project leaf profile exceeds limit");
 if candidates.is_empty(){if plan.issues.is_empty(){plan.issues.push(Issue{id:"project".into(),reason:"no_postgis_sources"});}return Ok(plan)}
 let first=candidates[0].1;let binding=first.catalog_leaf.as_ref().unwrap();let source=binding.source_id();let dsn=first.dsn.as_deref().unwrap();
 let managed=source_cache::managed_regional_generation(first);
 let narrow_points=(0..=22).all(|z|map_tile_render_gpu::shared_overlay::simple_circle_halo(app.layers.iter().map(|l|&l.cfg.style),z,32.).is_some_and(|p|p<=64.));
 // Managed sources compile the complete authorized group contract first.
 // Standard-only maps select aggregate persistence below by default; private
 // or richer managed maps retain the proven group layout. Previously selected
 // immutable generations remain readable. Explicit 0/1 stays compatible;
 // external sources retain the existing default.
 let layout_mode=std::env::var("MAP_TEGOLA_GROUP_CACHE");
 let auto_layout=layout_mode.as_deref()==Ok("auto")||matches!(&layout_mode,Err(std::env::VarError::NotPresent));
 let group_shards=match layout_mode.as_deref(){Ok("0")=>false,Ok("1")=>true,_=>managed.is_some()};
 let mask_profile=group_shards&&managed.is_some();
 let permit_points=std::env::var("MAP_TEGOLA_EXACT_POINT_PREVIEW").as_deref()==Ok("1");let attested_point_domain=if permit_points{managed.as_deref().and_then(managed_point_domain)}else{None};
 let revisions=external_revisions()?;let policy=public_fields()?;
 let data_revision=if let Some(g)=managed.as_ref(){g.clone()}else if source_cache::managed_regional_candidate(first){let reason=if source_cache::managed_regional_source(first).is_some(){"stale_managed_generation"}else{"managed_generation_verification_required"};plan.issues.push(Issue{id:first.cfg.id.clone(),reason});return Ok(plan)}
  else if let Some(r)=revisions.get(source){r.clone()}else{plan.issues.push(Issue{id:first.cfg.id.clone(),reason:"external_data_revision_required"});return Ok(plan)};
 // Authorization scope, not raw credentials. This opaque digest stays in
 // private bundle; HTTP summary only contains generated map id.
 let canonical_source=if managed.is_some(){"regional"}else{source};
 let scope=format!("src_{}",&hex(&Sha256::digest(serde_json::to_vec(&(canonical_source,dsn))?))[..24]);
 let (mut client,connection)=tokio_postgres::connect(dsn,NoTls).await.context("catalog connection unavailable")?;
 let driver=tokio::spawn(async move{let _=connection.await;});struct Abort(tokio::task::JoinHandle<()>);impl Drop for Abort{fn drop(&mut self){self.0.abort();}}let _driver=Abort(driver);
 let mut tx=client.build_transaction().read_only(true).start().await?;
 tx.batch_execute("SET LOCAL statement_timeout = '8s'; SET LOCAL lock_timeout = '2s'; SET LOCAL search_path = pg_catalog, public;").await?;
 let mut metadata=BTreeMap::<(String,String,String),std::result::Result<(TableMetadata,i32),&'static str>>::new();let mut groups=BTreeMap::<String,Group>::new();let mut leaves=BTreeMap::new();let mut paint=Vec::new();let mut eligible=Vec::new();let mut measured_built=Vec::new();let mut overlay_profiles=BTreeMap::new();let permit_split=std::env::var("MAP_TEGOLA_SPLIT_OVERLAY_PREVIEW").as_deref()==Ok("1");
 for (idx,l) in candidates{
  let b=l.catalog_leaf.as_ref().unwrap();
  if !matching_catalog_scope(source,dsn,managed.as_deref(),b.source_id(),l.dsn.as_deref(),source_cache::managed_regional_generation(l).as_deref(),source_cache::managed_regional_candidate(l)){plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"multiple_or_stale_source_scopes"});continue}
  let meta_key=(b.table.schema.clone(),b.table.table.clone(),b.table.geometry_column.clone());
  if !metadata.contains_key(&meta_key){
   let inspected=inspect_metadata(&mut tx,&b.table).await?;
   metadata.insert(meta_key.clone(),inspected);
  }
  let (m,d)=match metadata.get(&meta_key).unwrap(){
   Ok(value)=>value,
   Err(reason)=>{plan.issues.push(Issue{id:l.cfg.id.clone(),reason:*reason});continue}
  };
  if *d!=2||!matches!(m.srid,3857|4326)||kind(&m.geometry_type).is_err(){plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"unsupported_crs_dimension_or_geometry"});continue}
  let source_policy=if m.srid==3857{source_zoom_policy(l,&l.cfg.style,native_kind(kind(&m.geometry_type)?),req.cache_maxzoom)}else if l.cfg.postgis_simplify_m.is_none(){Ok(None)}else{Err(anyhow::anyhow!("source simplification CRS not supported"))};
  let Ok(source_policy)=source_policy else{plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"source_simplification_depends_on_actual_zoom"});continue};
  let allow=policy.get(&format!("project/{project}/{}",l.cfg.id));
  let Ok(plain_style)=server_mask_paint_style(app,idx,&l.cfg.style,mask_profile)else{plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"managed_mask_source_profile_unsupported"});continue};
  let required_masks=mask_source_fields(app,idx,mask_profile);
  let (fields,projection)=match fields_for_mask_sources(&plain_style,m,allow,managed.is_some(),&required_masks){
   Ok(value)=>value,
   Err(error)=>{plan.issues.push(Issue{id:l.cfg.id.clone(),reason:field_issue(&error)});continue}
  };
  let filter=b.filter.as_ref().map(normalize).transpose();let Ok(filter)=filter else{plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"typed_catalog_predicate_unsupported"});continue};
  if filter.as_ref().is_some_and(|f|predicate(f,m).is_err()){plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"typed_catalog_predicate_unsupported"});continue}
    let geom_kind=native_kind(kind(&m.geometry_type)?);
  let phase=mvt_native_geometry_issues(&l.cfg.style,geom_kind).iter().any(|v|matches!(*v,"line_full_path_dash_phase"|"line_full_path_label_anchor"));
  let measured=std::env::var("MAP_TEGOLA_MEASURED_PREVIEW").as_deref()==Ok("1")&&managed.as_ref().is_some_and(|g|m.schema==format!("map_region_{g}")||m.schema=="map_region")&&geom_kind==MvtGeometryKind::Line&&source_policy.is_none()&&phase&&validate_native_measured_style(&l.cfg.style).is_ok();
  let exact_points=permit_points&&managed.is_some()&&m.srid==3857&&m.geometry_type.eq_ignore_ascii_case("POINT")&&m.table=="planet_osm_point"&&m.geometry_column=="way"&&source_policy.is_none();
  let point_domain=if exact_points{attested_point_domain.clone()}else{None};
  if exact_points&&fields.len()>=32{plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"exact_point_transport_field_budget"});continue}
  let regular_coverage=coverage_contract(l,&l.cfg.style,geom_kind,measured,source_policy.is_some(),req.cache_maxzoom,permit_split);
  let scheduled_original=source_policy.is_some()&&regular_coverage.is_err()&&scheduled_original_coverage_contract(l,&plain_style,req.cache_maxzoom).is_ok();
  let original=group_shards&&managed.is_some()&&!measured&&!exact_points&&matches!(geom_kind,MvtGeometryKind::Line|MvtGeometryKind::Polygon)&&
   (scheduled_original||source_policy.is_none()&&original_coverage_contract(l,&plain_style).is_ok()
   &&(regular_coverage.is_err()||!mvt_native_geometry_issues(&l.cfg.style,geom_kind).is_empty()||shared_extent_requires_covered_viewport(l,&plain_style,geom_kind,req.cache_maxzoom,None)));
  let coverage=if original{if scheduled_original{scheduled_original_coverage_contract(l,&plain_style,req.cache_maxzoom).map(|_|None)}else{original_coverage_contract(l,&plain_style).map(|_|None)}}else if exact_points{point_coverage_contract(l,&l.cfg.style,geom_kind,source_policy.is_some(),req.cache_maxzoom,point_domain.as_ref()).map(Some)}else{regular_coverage};
  match coverage{
   Ok(Some(profile))=>{overlay_profiles.insert(idx,profile);},Ok(None)=>{},Err(reason)=>{plan.issues.push(Issue{id:l.cfg.id.clone(),reason});continue}
  }
  if measured{match group_for_profile(m,fields,filter,projection,source_policy,true){Ok(group)=>measured_built.push((group,vec![(idx,None)])),Err(_)=>plan.issues.push(Issue{id:l.cfg.id.clone(),reason:"typed_catalog_predicate_or_measured_profile_unsupported"})};}else{let visibility=if original{all_physical_zooms(req.cache_maxzoom)}else if managed.is_some()&&(!exact_points||narrow_points&&(l.cfg.min_zoom..=l.cfg.max_zoom).all(|z|l.cfg.style.query_padding_for_zoom(z)<=64.)){project_source_visibility_mask(app,idx,req.cache_maxzoom,mask_profile)}else{all_physical_zooms(req.cache_maxzoom)};eligible.push(Eligible{idx,m:m.clone(),fields,projection,policy:source_policy,filter,exact_points,point_domain,visibility,cap:req.cache_maxzoom,request_mask:(group_shards&&exact_points&&visibility==all_physical_zooms(req.cache_maxzoom)).then(||source_visibility_mask(l,req.cache_maxzoom)),original});}
 }
 // Validate physical queries before any activation or actual MVT read.
 // The same compilation includes hidden leaves and rechecks the generated
 // profile after an identified query or mask dependency is omitted.
 let built=preflight_physical_groups(app,&mut tx,managed.is_some(),eligible,measured_built,&mut plan.issues).await?;
 let mut ordered=BTreeMap::new();
 for (group,bindings) in built{for (idx,member) in bindings{ordered.insert(idx,(group.id.clone(),member));}if let Some(previous)=groups.get(&group.id){ensure!(previous==&group,"query group identity collision");}else{groups.insert(group.id.clone(),group);}}
 for (idx,(group_id,member)) in ordered{let l=&app.layers[idx];let group=groups.get(&group_id).context("missing compiled query group")?;
  let kind=native_kind(group.original_geometry_type.as_deref().unwrap_or(&group.geometry_type));
  let fidelity=if group.original_geometry_type.is_some(){vec![]}else if group.measured{mvt_native_measured_geometry_issues(&l.cfg.style)}else{mvt_native_geometry_issues(&l.cfg.style,native_kind(&group.geometry_type))};
  for reason in fidelity{plan.native_fidelity_issues.push(Issue{id:l.cfg.id.clone(),reason});}
  let overlay_profile=overlay_profiles.remove(&idx);
  if group.original_geometry_type.is_some(){plan.native_fidelity_issues.push(Issue{id:l.cfg.id.clone(),reason:"native_complete_geometry_bounded_preview"});}
  if let Some(profile)=overlay_profile{plan.native_fidelity_issues.push(Issue{id:l.cfg.id.clone(),reason:if profile==NativeOverlayProfile::ExactPoint{"exact_point_coordinate_preview"}else{"coarser_overlay_quantization"}});}
  let coverage_style=server_mask_paint_style(app,idx,&l.cfg.style,mask_profile)?;
  if l.cfg.style.spatial_mask.is_some(){plan.native_fidelity_issues.push(Issue{id:l.cfg.id.clone(),reason:"managed_zero_buffer_mask_quantized_preview"});}
  if group.original_geometry_type.is_none()&&shared_extent_requires_covered_viewport(l,&coverage_style,kind,req.cache_maxzoom,overlay_profile){plan.native_fidelity_issues.push(Issue{id:l.cfg.id.clone(),reason:"shared_extent_requires_covered_viewport"});}
  let identity=app.source_identities[idx].context("missing saved source identity")?;
  leaves.insert(l.cfg.id.clone(),Leaf{source_layer:group.name.clone(),source_identity:hex(&identity.source),filter_identity:hex(&identity.filter),member:member.clone(),overlay_profile});
  if group_compatible(l,group){paint.extend(paint_for(l,group,member.as_deref()));}
  else if l.cfg.visible&&l.cfg.opacity>0.{plan.maplibre_unsupported.push(Issue{id:l.cfg.id.clone(),reason:if group.original_geometry_type.is_some(){"native_original_geometry_private"}else{"native_style_not_maplibre_basic"}});}
 }
 tx.commit().await?;
 plan.group_count=groups.len();
 if groups.len()>MAX_GROUPS{plan.issues.push(Issue{id:"project".into(),reason:"query_group_budget"});}
 if !groups.is_empty()&&groups.len()<=MAX_GROUPS{
  // Generation-level policy only. First compile the complete
  // authorized group contract, then choose the existing aggregate transport
  // iff every authored source (including currently hidden leaves) is the
  // standard public profile. Never silently omit a private/masked/latent
  // source to achieve aggregation. Explicit 0/1 policies are unchanged;
  // no duplicate physical writes or retry through another
  // layout on a producer/consumer budget failure.
  let aggregate_standard=plan.issues.is_empty()&&auto_layout&&managed.is_some()&&group_shards
    &&plan.maplibre_unsupported.is_empty()&&plan.passthrough.is_empty()
    &&plan.native_fidelity_issues.iter().all(|i|i.reason=="exact_point_coordinate_preview")
    &&groups.values().all(|g|g.original_geometry_type.is_none()&&!g.measured)
    &&leaves.values().all(|l|l.overlay_profile.is_none_or(|p|p==NativeOverlayProfile::ExactPoint))
    &&app.layers.iter().all(|l|l.cfg.style.spatial_mask.is_none()
      &&l.cfg.style.feature_filter.is_none()&&l.cfg.style.feature_zoom.is_none()
      &&l.cfg.blend_mode.is_normal()&&l.cfg.style.mvt_supported(l.cfg.min_zoom));
  let physical_groups=group_shards&&!aggregate_standard;
  let physical_mask=mask_profile&&physical_groups;
  let mut bundle=generate(project,req,&scope,&data_revision,&groups,&leaves,paint,&plan.maplibre_unsupported,&plan.native_fidelity_issues,physical_groups,physical_mask,if managed.is_some(){MANAGED_DECODED_LAYER_BYTES}else{LEGACY_DECODED_LAYER_BYTES})?;
  if plan.issues.is_empty(){plan.bundle=Some(bundle);}
  else if plan.issues.iter().all(|v|app.ids.contains_key(&v.id)){
   // Preview binding is private and distinct from a complete production
   // binding even when the remaining source groups have identical hashes.
   bundle.bindings["native_unsupported"]=json!(plan.issues.iter().map(|v|v.id.clone()).collect::<BTreeSet<_>>());
   bundle.bindings["preview_issues"]=json!(plan.issues.iter().map(|v|(v.id.clone(),v.reason)).collect::<BTreeMap<_,_>>());
   bundle.bindings["maplibre_unsupported"]=json!(plan.issues.iter().map(|v|v.id.clone()).collect::<Vec<_>>());
   plan.preview_bundle=Some(bundle);
  }
 }
 Ok(plan)
}
fn private_dir(p:&Path)->Result<()>{
 if !p.exists(){let mut b=std::fs::DirBuilder::new();#[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}b.create(p)?;}
 let m=std::fs::symlink_metadata(p)?;ensure!(m.is_dir()&&!m.file_type().is_symlink(),"private export directory required");
 #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;ensure!(m.permissions().mode()&0o077==0,"export directory must be private");}
 Ok(())
}
fn private_root()->Result<PathBuf>{
 let root=PathBuf::from(std::env::var_os("MAP_TEGOLA_PROJECT_EXPORT_ROOT").context("Tegola export root is not configured")?);
 ensure!(root.is_absolute(),"absolute private export root required");private_dir(&root)?;
 ensure!(root.canonicalize()?==root,"export root must not traverse symlinks");Ok(root)
}
fn write_once(path:&Path,bytes:&[u8])->Result<()>{
 use std::io::Write;
 if path.exists(){ensure!(path.symlink_metadata()?.is_file()&&std::fs::read(path)?==bytes,"immutable compiled file differs");return Ok(())}
 let dir=path.parent().context("missing export parent")?;
 let mut f=tempfile::NamedTempFile::new_in(dir)?;
 f.write_all(bytes)?;f.as_file().sync_all()?;
 match f.persist_noclobber(path){Ok(_)=>{},Err(e)=>{if !path.symlink_metadata()?.is_file()||std::fs::read(path)?!=bytes{return Err(e.error.into())}}}
 #[cfg(unix)]{std::fs::File::open(dir)?.sync_all()?;}Ok(())
}
/// Native and Go consumers admit at most MAX_OUTPUT wire bytes. A compact
/// JSON manifest can meet that contract even when pretty printing does not.
/// Preserve the original bytes for small manifests (stable existing cache
/// generations); repair only the exact, previously invalid, oversized pretty
/// serialization of this same value. No style, SQL or source identity changes.
fn write_bounded_json(path:&Path,value:&Value)->Result<()>{
 let compact=serde_json::to_vec(value)?;
 ensure!(compact.len()<=MAX_OUTPUT,"compiled JSON exceeds consumer byte profile");
 let pretty=serde_json::to_vec_pretty(value)?;
 if pretty.len()<=MAX_OUTPUT{return write_once(path,&pretty)}
 if path.exists(){
  let meta=path.symlink_metadata()?;
  ensure!(meta.is_file(),"immutable compiled JSON is not a regular file");
  if meta.len()==compact.len() as u64{return write_once(path,&compact)}
  // Legacy writer admitted compact length and then wrote pretty bytes.
  // Only an exact serialization of the requested JSON can be repaired;
  // mismatched content and symlinks remain hard errors.
  ensure!(meta.len()==pretty.len() as u64&&std::fs::read(path)?==pretty,"immutable compiled JSON differs");
  return manager::replace_pointer(path,&compact);
 }
 write_once(path,&compact)
}
#[cfg(test)]
#[test]
fn compiled_json_wire_contract_preserves_and_repairs_identical_manifests(){
 let dir=tempfile::tempdir().unwrap();let path=dir.path().join("export.json");
 let small=json!({"schema":[{"id":"fixture"}]});
 write_bounded_json(&path,&small).unwrap();assert_eq!(std::fs::read(&path).unwrap(),serde_json::to_vec_pretty(&small).unwrap());
 let large=json!({"layers":(0..3000).map(|i|json!({"id":i,"nested":{"fields":["a","b","c"],"mask":true}})).collect::<Vec<_>>()});
 let compact=serde_json::to_vec(&large).unwrap();let pretty=serde_json::to_vec_pretty(&large).unwrap();
 assert!(compact.len()<=MAX_OUTPUT&&pretty.len()>MAX_OUTPUT);
 let legacy=dir.path().join("legacy.json");std::fs::write(&legacy,&pretty).unwrap();
 write_bounded_json(&legacy,&large).unwrap();assert_eq!(std::fs::read(&legacy).unwrap(),compact);
 write_bounded_json(&legacy,&large).unwrap();
 let fresh=dir.path().join("fresh.json");write_bounded_json(&fresh,&large).unwrap();assert_eq!(std::fs::read(&fresh).unwrap(),compact);
 // Same byte count is not evidence that immutable JSON matches.
 let mut altered=pretty.clone();altered[0]=b' ';std::fs::write(&fresh,&altered).unwrap();assert!(write_bounded_json(&fresh,&large).is_err());assert_eq!(std::fs::read(&fresh).unwrap(),altered);
 #[cfg(unix)]{let link=dir.path().join("link.json");std::os::unix::fs::symlink(&legacy,&link).unwrap();assert!(write_bounded_json(&link,&large).is_err());}
 let too_big=json!({"data":"a".repeat(MAX_OUTPUT)});assert!(write_bounded_json(&path,&too_big).is_err());assert_eq!(std::fs::read(&path).unwrap(),serde_json::to_vec_pretty(&small).unwrap());
}
fn publish(project:&str,req:&Request,b:&Bundle)->Result<()>{
 let root=private_root()?;let p=root.join(project);private_dir(&p)?;let g=p.join(&b.map);private_dir(&g)?;
 let bind=g.join("bindings");private_dir(&bind)?;
 write_bounded_json(&g.join("export.json"),&b.manifest)?;
 write_once(&g.join("tegola.toml"),b.toml.as_bytes())?;
 write_bounded_json(&bind.join(format!("{}.json",req.revision)),&b.bindings)?;
 write_bounded_json(&bind.join(format!("{}.style.json",req.revision)),&b.style)?;
 write_bounded_json(&bind.join(format!("{}.tilejson.json",req.revision)),&b.tilejson)?;
 Ok(())
}
/// Publish only immutable native source files and a separately addressed
/// operator binding. Never create a complete-style document or update active.
fn publish_preview(project:&str,req:&Request,b:&Bundle)->Result<String>{
 let root=private_root()?;let p=root.join(project);private_dir(&p)?;let g=p.join(&b.map);private_dir(&g)?;
 let bind=g.join("bindings");private_dir(&bind)?;
 let id=digest(&b.bindings)?;
 ensure!(serde_json::to_vec(&b.bindings)?.len()<=MAX_OUTPUT,"operator preview binding exceeds profile");
 write_bounded_json(&g.join("export.json"),&b.manifest)?;
 write_once(&g.join("tegola.toml"),b.toml.as_bytes())?;
 write_bounded_json(&bind.join(format!("{id}.preview.json")),&b.bindings)?;
 Ok(id)
}
async fn saved(s:&Service,k:&str,r:&Request)->ApiResult<Shared>{
 slug(k)?;if request_guard::public_viewer_enabled(){return Err(unavailable())}
 if !valid_revision(&r.revision)||!(14..=22).contains(&r.cache_maxzoom){return Err(bad("valid saved project revision and cache maxzoom required"))}
 let store=s.store.clone();let key=k.to_owned();let base=s.base.clone();let budget=s.cache_budget.clone();let expected=r.revision.clone();
 tokio::task::spawn_blocking(move||{
  let (draft,revision)=store.read_active_revision(&key).map_err(fail)?.ok_or_else(unknown)?;
  if revision.as_deref()!=Some(expected.as_str()){return Err(revision_conflict())}
  if draft.direct_sql{return Err(ApiError(StatusCode::CONFLICT,"Tegola preparation is disabled in direct SQL mode".into()))}
  build(&base,&store,&key,&draft,budget).map_err(|_|bad("saved project metadata or source binding unavailable"))
 }).await.map_err(|e|fail(e.into()))?
}
async fn execute(s:Service,k:String,r:Request,persist:bool)->ApiResult<Response>{
 let app=saved(&s,&k,&r).await?;
 let plan=tokio::time::timeout(Duration::from_secs(30),compile(&app,&k,&r)).await.map_err(|_|bad("Tegola metadata planning timed out"))?.map_err(|_|bad("Tegola source metadata, authorization or typed query plan unavailable"))?;
 let mut summary=plan.summary();
 if persist{
  let Some(bundle)=plan.bundle else{return Ok(no_store((StatusCode::UNPROCESSABLE_ENTITY,Json(summary)).into_response()))};
  let _lock=s.snapshots.lock().await;
  if s.store.active_revision(&k).map_err(fail)?.as_deref()!=Some(r.revision.as_str()){return Err(revision_conflict())}
  if app.layers.iter().any(|l|source_cache::managed_regional_candidate(l)&&source_cache::managed_regional_generation(l).is_none()){return Err(revision_conflict())}
  let key=k.clone();let req=r.clone();
  tokio::task::spawn_blocking(move||publish(&key,&req,&bundle)).await.map_err(|e|fail(e.into()))?.map_err(|_|bad("private Tegola compilation storage unavailable or generation differs"))?;
  summary["state"]=json!("compiled");summary["active"]=json!(false);
 }
 Ok(no_store(Json(summary).into_response()))
}
pub(super) async fn plan(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<Request>)->ApiResult<Response>{execute(s,k,r,false).await}
pub(super) async fn prepare(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<Request>)->ApiResult<Response>{execute(s,k,r,true).await}

#[cfg(test)]
mod tests{
 use super::*;
 fn m(table:&str)->TableMetadata{TableMetadata{id:table.into(),schema:"fixture".into(),table:table.into(),geometry_column:"geom".into(),geometry_type:"MULTIPOLYGON".into(),srid:3857,columns:vec![]}}
 #[test]
 fn managed_contour_compiler_scope_cannot_bind_stale_or_external_sources(){
  let g="0123456789abcdef";let dsn="fixture-readonly";
  assert!(matching_catalog_scope("regional",dsn,Some(g),"regional-terrain",Some(dsn),Some(g),true));
  assert!(matching_catalog_scope("regional-terrain",dsn,Some(g),"regional",Some(dsn),Some(g),true));
  assert!(!matching_catalog_scope("regional",dsn,Some(g),"regional-terrain",Some(dsn),None,true));
  assert!(!matching_catalog_scope("regional",dsn,Some(g),"regional-terrain",Some(dsn),Some("aaaaaaaaaaaaaaaa"),true));
  assert!(!matching_catalog_scope("regional",dsn,Some(g),"regional-terrain",Some("wrong-role"),Some(g),true));
  assert!(!matching_catalog_scope("regional",dsn,Some(g),"external",Some(dsn),None,false));
  assert!(!matching_catalog_scope("regional",dsn,None,"regional",Some(dsn),None,true));
  assert!(!matching_catalog_scope("external",dsn,None,"different-external",Some(dsn),None,false));
  assert!(matching_catalog_scope("external",dsn,None,"external",Some(dsn),None,false));
 }
 #[test]
 fn contour_original_transport_uses_composite_key_for_both_queries(){
  use original_sql::OriginalIdentity;
  let fields=vec![(r#"t."ELEV"::float8"#.into(),r#""ELEV""#.into())];
  let query=|identity|original_sql::original_geometry_sql_profile(r#""region_meta_0123456789abcdef"."index_contours""#,r#"t."way""#,r#"t."way""#,&fields,None,ORIGINAL_WKB_MAX_BYTES,64,identity);
  let page=|identity|original_sql::original_page_sql(r#""region_meta_0123456789abcdef"."index_contours""#,r#"t."way""#,r#"t."way""#,&fields,None,ORIGINAL_WKB_MAX_BYTES,64,identity);
  let stable=r#"(t."source_id"::text||':'||t."part"::text) AS __rms_id"#;
  for (contour,osm) in [(query(OriginalIdentity::ContourPart),query(OriginalIdentity::Osm)),(page(OriginalIdentity::ContourPart),page(OriginalIdentity::Osm))]{
   assert!(contour.contains(stable)&&contour.contains(r#"t."ELEV"::float8"#));
   assert_eq!(contour.replace(stable,r#"t."id" AS __rms_id"#),osm,"existing original source SQL must be byte-for-byte identical apart from fixed identity");
  }
 }
 #[test]
 fn exact_point_frame_matches_encoder_buffer(){
  let frame=exact_point_frame_sql();
  assert_eq!(frame,"ST_Expand(ST_TileEnvelope(!Z!,!X!,!Y!),(ST_XMax(ST_TileEnvelope(!Z!,!X!,!Y!))-ST_XMin(ST_TileEnvelope(!Z!,!X!,!Y!)))/4.0)");
  assert!(!frame.contains("!PIXEL_WIDTH!"),"exact frame must not depend on rounded provider tokens");
 }
 #[test]
 fn measured_group_refuses_unattested_or_missing_stable_identity(){
  let mut table=m("planet_osm_line");table.geometry_type="MULTILINESTRING".into();
  assert!(group_for_profile(&table,BTreeMap::new(),None,None,None,true).is_err());
  table.schema="map_region_0123456789abcdef".into();
  assert!(group_for_profile(&table,BTreeMap::new(),None,None,None,true).is_err());
  assert!(group_for_profile(&table,BTreeMap::new(),None,None,None,false).is_ok());
 }
 #[test]
 fn measured_tangent_overlay_contract_is_explicit_and_never_uses_source_simplification(){
  let cfg:LayerConfig=serde_json::from_value(json!({"id":"line","title":"Line","kind":"postgis","min_zoom":5,"max_zoom":22,"style":{"generalize":false,"fill":[0,0,0,0],"stroke":[1,0,0,1],"width":2,"point":[0,0,0,0],"radius":0,"label":{"field":"name","size":20,"placement":"line","line_layout":"tangent","min_zoom":5,"max_zoom":22}}})).unwrap();
  let mut layer=Layer{cfg,scene:None,overlay:None,dsn:None,catalog_leaf:None,query:None,cache_source_alias:"fixture".into(),query_group:None};
  let style=layer.cfg.style.clone();
  assert!(coverage_contract(&layer,&style,MvtGeometryKind::Line,true,false,22,false).is_err(),"no automatic split");
  assert_eq!(coverage_contract(&layer,&style,MvtGeometryKind::Line,true,false,22,true).unwrap(),Some(NativeOverlayProfile::MeasuredTangent));
  assert!(coverage_contract(&layer,&style,MvtGeometryKind::Line,false,false,22,true).is_err(),"unmeasured line cannot use complete-path label split");
  assert!(coverage_contract(&layer,&style,MvtGeometryKind::Line,true,true,22,true).is_err(),"coarse overlay cannot change exact source-z schedule");
  layer.cfg.min_zoom=0;let mut low=style.clone();low.label.as_mut().unwrap().min_zoom=0;
  assert_eq!(coverage_contract(&layer,&low,MvtGeometryKind::Line,true,false,22,true),Err("overlay_buffer_exceeds_world_ancestor"));
  assert_eq!(coverage_contract(&layer,&style,MvtGeometryKind::Line,true,false,22,true).unwrap(),Some(NativeOverlayProfile::MeasuredTangent),"inactive label needs only native base buffer");
  assert!(shared_extent_requires_covered_viewport(&layer,&style,MvtGeometryKind::Line,22,None));
  assert!(!shared_extent_requires_covered_viewport(&layer,&style,MvtGeometryKind::Line,22,Some(NativeOverlayProfile::MeasuredTangent)));
  let mut solid=style.clone();solid.label=None;assert!(!shared_extent_requires_covered_viewport(&layer,&solid,MvtGeometryKind::Line,22,None));
  assert!(shared_extent_requires_covered_viewport(&layer,&solid,MvtGeometryKind::Point,22,None),"a point needs the shared candidate halo even without a label");
  let mut curved=style.clone();curved.label.as_mut().unwrap().line_layout=map_tile_render_gpu::labels::LineLabelLayout::FollowCurve;
  assert!(coverage_contract(&layer,&curved,MvtGeometryKind::Line,true,false,22,true).is_err());
 }
 #[test]
 fn visibility_ranges_keep_cap_descendants_and_ignore_paint_visibility(){
  let cfg:LayerConfig=serde_json::from_value(json!({"id":"detail","title":"Detail","kind":"postgis","min_zoom":15,"max_zoom":22,"style":{}})).unwrap();
  let mut layer=Layer{cfg,scene:None,overlay:None,dsn:None,catalog_leaf:None,query:None,cache_source_alias:"fixture".into(),query_group:None};
  assert_eq!(source_visibility_mask(&layer,14),1u32<<14);
  assert_eq!(source_visibility_mask(&layer,22),((1u32<<23)-1)&!((1u32<<15)-1));
  layer.cfg.visible=false;layer.cfg.opacity=0.;
  assert_eq!(source_visibility_mask(&layer,14),1u32<<14);
  layer.cfg.min_zoom=5;layer.cfg.max_zoom=9;
  assert_eq!(source_visibility_mask(&layer,14),((1u32<<10)-1)&!((1u32<<5)-1));
  assert_eq!(visibility_sql(source_visibility_mask(&layer,14)).unwrap(),"!Z! IN (5,6,7,8,9)");
 }
 #[test]
 fn deterministic_query_groups_and_paint_independence(){
  let mut groups=BTreeMap::new();let mut leaves=BTreeMap::new();
  for i in 0..43{
   let g=group_for(&m(&format!("table_{}",i%3)),BTreeMap::new(),None,None,None).unwrap();
   leaves.insert(format!("leaf-{i}"),Leaf{source_layer:g.name.clone(),source_identity:"a".repeat(64),filter_identity:"b".repeat(64),member:None,overlay_profile:None});
   groups.insert(g.id.clone(),g);
  }
  assert_eq!(groups.len(),3);assert_eq!(leaves.len(),43);
  let a=Request{revision:"a".repeat(64),cache_maxzoom:14};let b=Request{revision:"b".repeat(64),cache_maxzoom:14};
  let x=generate("fixture",&a,"source","generation",&groups,&leaves,vec![],&[],&[],false,false,LEGACY_DECODED_LAYER_BYTES).unwrap();
  let y=generate("fixture",&b,"source","generation",&groups,&leaves,vec![json!({"different":"paint"})],&[],&[],false,false,LEGACY_DECODED_LAYER_BYTES).unwrap();
  let shards=generate("fixture",&a,"source","generation",&groups,&leaves,vec![],&[],&[],true,false,LEGACY_DECODED_LAYER_BYTES).unwrap();
  assert_ne!(shards.map,x.map);assert_eq!(shards.manifest["source_manifest"]["cache_layout"],"group_shards_v1");
  assert_eq!(x.map,y.map);assert_eq!(x.manifest,y.manifest);assert_eq!(x.toml,y.toml);assert_ne!(x.bindings,y.bindings);assert_ne!(x.style,y.style);
  assert_ne!(x.map,generate("fixture",&a,"source","new-generation",&groups,&leaves,vec![],&[],&[],false,false,LEGACY_DECODED_LAYER_BYTES).unwrap().map);
  assert!(x.toml.contains("${TEGOLA_PG_URI}")&&x.toml.contains("${TEGOLA_CACHE_PATH}"));
  let f:FilterExpr=serde_json::from_value(json!({"op":"and","children":[{"op":"eq","column":"a","value":"x"},{"op":"eq","column":"b","value":7},{"op":"eq","column":"a","value":"x"}]})).unwrap();
  let g:FilterExpr=serde_json::from_value(json!({"op":"and","children":[{"op":"eq","column":"b","value":7},{"op":"eq","column":"a","value":"x"}]})).unwrap();
  assert_eq!(normalize(&f).unwrap(),normalize(&g).unwrap());
  assert_eq!(literal(&BoundValue::Text("!BBOX!';DROP".into())),"convert_from(decode('2142424f5821273b44524f50','hex'),'UTF8')");
 }
 #[tokio::test]
 async fn actual_managed_property_sql_and_soviet_coverage(){
  use map_tile_render_gpu::{tegola_project_cache::TegolaProjectCache,mvt_decode::MvtSourceTile,sdk::{MvtVectorScene,Backend}};
  use axum::{body::{Body,to_bytes},http::Request as HttpRequest};use tower::ServiceExt;
  if std::env::var("RUSTMAP_TEGOLA_MANAGED_PROPERTIES_LIVE").as_deref()!=Ok("1"){return}
  let dsn=std::env::var("MAP_REGION_DSN").unwrap();let generation=std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION").unwrap();
  let schema=format!("map_region_{generation}");let (mut client,conn)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();let connection=tokio::spawn(async move{conn.await.unwrap()});
  let tx=client.build_transaction().read_only(true).start().await.unwrap();
  let table=catalog::TableRef{id:"lines".into(),schema:schema.clone(),table:"planet_osm_line".into(),geometry_column:"way".into()};
  let m=catalog::inspect_table(&tx,&table).await.unwrap();
  let points=catalog::TableRef{id:"points".into(),schema:schema.clone(),table:"planet_osm_point".into(),geometry_column:"way".into()};
  let pm=catalog::inspect_table(&tx,&points).await.unwrap();
  let point_fields=BTreeMap::from([("id".into(),"String".into())]);
  let exact=group_with_members_exact_profile(&pm,point_fields.clone(),None,None,None,BTreeMap::new(),false,true,None,BTreeMap::new(),false).unwrap();
  let ordinary=group_for(&pm,point_fields,None,None,None).unwrap();
  let frame=exact_point_frame_sql();
  assert!(exact.sql.contains(&format!("t.\"way\" && ST_Envelope(ST_Collect(!BBOX!,{frame}))")));
  assert!(exact.sql.contains(&format!("AND ST_Intersects(t.\"way\",{frame})")));
  assert!(!ordinary.sql.contains(&frame)&&exact.id!=ordinary.id,"ordinary point profile unchanged; exact cache namespace differs");
  let style:Style=serde_json::from_value(json!({"generalize":false,"road_attributes":true,"line_grade":true,"stroke":[0.2,0.3,0.7,1.0],"width":2,"label":{"field":"tags.name","size":12,"min_zoom":0,"max_zoom":22}})).unwrap();
  assert!(fields_for(&style,&m,None,false).is_err(),"external source must not gain managed tag authorization");
  let (fields,projection)=fields_for(&style,&m,None,true).unwrap();let projection=projection.unwrap();
  assert!(fields.contains_key("tags.highway")&&fields.contains_key("tags.name")&&!fields.contains_key("tags")&&projection.missing_fields.contains("highway"));
  let filter:FilterExpr=serde_json::from_value(json!({"op":"eq","column":"kind","value":"road"})).unwrap();
  let g=group_for(&m,fields,Some(filter.clone()),Some(projection),None).unwrap();
  let mut measured_style=style.clone();measured_style.road_options=Some(map_tile_render_gpu::geometry::RoadOptions{arrows_min_zoom:None,..Default::default()});
  validate_native_measured_style(&measured_style).unwrap();
  let (mf,mp)=fields_for(&measured_style,&m,None,true).unwrap();
  let mg=group_for_profile(&m,mf,Some(filter),mp,None,true).unwrap();
  assert!(mg.measured&&mg.fields.contains_key(NATIVE_MEASURE_FIELD)&&mg.id!=g.id&&mg.sql.contains("ST_AddMeasure"));
  let anchor=Tile::new(14,5000,5000).unwrap();let sql=g.sql.replace("!Z!","14").replace("!X!","5000").replace("!Y!","5000").replace("!BBOX!","ST_TileEnvelope(14,5000,5000)").replace("!PIXEL_WIDTH!","9.5546285356");
  let bytes:Vec<u8>=tx.query_one(&format!("SELECT ST_AsMVT(q,$1,4096,'geom') FROM ({sql}) q"),&[&g.name]).await.unwrap().get(0);assert!(!bytes.is_empty());
  tx.batch_execute("SET LOCAL jit=off").await.unwrap();
  let measured_sql=mg.sql.replace("!Z!","14").replace("!X!","5000").replace("!Y!","5000").replace("!BBOX!","ST_TileEnvelope(14,5000,5000)").replace("!PIXEL_WIDTH!","9.5546285356");
  let measured_bytes:Vec<u8>=tx.query_one(&format!("SELECT ST_AsMVT(q,$1,4096,'geom') FROM ({measured_sql}) q"),&[&mg.name]).await.unwrap().get(0);
  let spec=map_tile_render_gpu::mvt_decode::ProjectMvtLayerSpec{layer:MvtLayerSpec{name:mg.name.clone(),fields:mg.fields.clone(),filter:None},geometry_kind:MvtGeometryKind::Line};
  let proof=map_tile_render_gpu::mvt_decode::validate_measured_project_bytes(anchor,&measured_bytes,&[spec],&BTreeSet::from([mg.name.clone()])).unwrap();
  assert!(proof.decoded_budget_bytes()>0);println!("TEGOLA_MANAGED_COMPILER_MEASURED_SQL_PASS {} bytes",measured_bytes.len());
  tx.commit().await.unwrap();drop(client);connection.await.unwrap();
  let src=MvtSourceTile::from_bytes(anchor,&bytes).unwrap();let raw=src.decode_layer(&MvtLayerSpec{name:g.name.clone(),fields:g.fields.clone(),filter:None}).unwrap();
  let geojson::GeoJson::FeatureCollection(raw)=raw else{panic!("fixture raw collection")};let raw=raw.features[0].properties.as_ref().unwrap();assert_eq!(raw["tags.highway"],"primary");assert!(!raw.contains_key("id")&&!raw.contains_key("tags.population")&&!raw.contains_key("tags"));
  let mut groups=BTreeMap::new();groups.insert(g.id.clone(),g.clone());let req=Request{revision:"a".repeat(64),cache_maxzoom:14};let bundle=generate("managed-property",&req,"scope",&generation,&groups,&BTreeMap::new(),vec![],&[],&[],false,false,MANAGED_DECODED_LAYER_BYTES).unwrap();
  assert_eq!(bundle.manifest["source_manifest"]["consumer_limits"]["decoded_layer_bytes"],33554432);assert_eq!(bundle.manifest["source_manifest"]["consumer_limits"]["decoded_project_bytes"],33554432);
  let external=generate("managed-property",&req,"scope",&generation,&groups,&BTreeMap::new(),vec![],&[],&[],false,false,LEGACY_DECODED_LAYER_BYTES).unwrap();
  assert_eq!(external.manifest["source_manifest"]["consumer_limits"]["decoded_layer_bytes"],8388608);assert_ne!(bundle.map,external.map);
  let td=tempfile::tempdir().unwrap();let manifest=td.path().join("export.json");std::fs::write(&manifest,serde_json::to_vec(&bundle.manifest).unwrap()).unwrap();let dir=td.path().join(&bundle.map).join("14/5000");std::fs::create_dir_all(&dir).unwrap();
  // Test-only proof for actual SQL-generated standard MVT, not a producer
  // lifecycle witness. Hosted IPC separately exercises genuine Go commit.
  std::fs::write(dir.join("5000"),&bytes).unwrap();std::fs::write(dir.join("5000.rms-proof.json"),serde_json::to_vec(&json!({"format":"rms-tegola-proof-v1","validation_profile":"rust-native-mvt-v1","map":bundle.map,"key":format!("{}/14/5000/5000",bundle.map),"z":14,"x":5000,"y":5000,"bytes":bytes.len(),"sha256":hex(&Sha256::digest(&bytes))})).unwrap()).unwrap();
  let cache=TegolaProjectCache::open(&manifest,td.path(),&td.path().join("no-worker.sock")).unwrap();cache.verify_native_style(&g.name,&style).unwrap();let tile=cache.read_ready(anchor).unwrap().unwrap().into_validated(&cache).unwrap();let layer=tile.into_layers().pop().unwrap();
  let geojson::GeoJson::FeatureCollection(restored)=layer.json() else{panic!("fixture restored collection")};let props=restored.features[0].properties.as_ref().unwrap();assert_eq!(props["tags"]["highway"],"primary");assert!(!props.contains_key("highway")&&!props.contains_key("tags.highway"));
  let pixels=MvtVectorScene::from_validated_layer(layer).unwrap().render_rgba(anchor,&style,Backend::Cpu).unwrap();assert!(pixels.chunks_exact(4).any(|p|p[3]>0));
  assert!(mvt_native_geometry_issues(&style,MvtGeometryKind::Line).contains(&"line_full_path_label_anchor"));
  // Use the actually shipped regional style and Soviet preset against the
  // same three physical Flex schemas. No claim that this synthetic schema
  // replaces the independent real Tula PBF browser gate.
  let root=PathBuf::from(env!("CARGO_MANIFEST_DIR"));let mut conf:Value=serde_json::from_slice(&std::fs::read(root.join("examples/import/config.json")).unwrap()).unwrap();
  conf["renderer"]=json!("cpu");for t in conf["catalog"]["sources"][0]["tables"].as_array_mut().unwrap(){t["schema"]=json!(schema);}
  conf["layers"].as_array_mut().unwrap().retain(|l|l["path"].as_str().is_none_or(|p|!p.starts_with("data/")));
  std::fs::copy(root.join("examples/import/paper-background.geojson"),td.path().join("paper-background.geojson")).unwrap();let config=td.path().join("config.json");std::fs::write(&config,serde_json::to_vec(&conf).unwrap()).unwrap();
  let base=Arc::new(App::new(&config).await.unwrap());
  // The actual stock overview-forest layer has source simplification and
  // extent culling. Compare its compiled actual-Z SQL to independent direct
  // PostGIS source selection at 7/8/10 (not an encoded round-trip oracle).
  let overview=base.layers.iter().find(|l|l.cfg.id=="overview-forest").expect("stock forest overview");
  let (mut client,conn)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();let connection=tokio::spawn(async move{conn.await.unwrap()});
  let tx=client.build_transaction().read_only(true).start().await.unwrap();
  let m=catalog::inspect_table(&tx,&overview.catalog_leaf.as_ref().unwrap().table).await.unwrap();
  let policy=source_zoom_policy(overview,&overview.cfg.style,MvtGeometryKind::Polygon,14).unwrap().unwrap();
  assert!(source_zoom_policy(overview,&overview.cfg.style,MvtGeometryKind::Polygon,8).is_err(),"source simplification must not overzoom");
  let mut paint_style=overview.cfg.style.clone();paint_style.fill=[0.1,0.2,0.3,1.];assert_eq!(source_zoom_policy(overview,&paint_style,MvtGeometryKind::Polygon,14).unwrap(),Some(policy.clone()));
  let mut changed_style=paint_style.clone();changed_style.generalization.as_mut().unwrap().min_polygon_bbox_px2=5.;assert_ne!(source_zoom_policy(overview,&changed_style,MvtGeometryKind::Polygon,14).unwrap(),Some(policy.clone()));
  let allow=BTreeSet::from(["id".into()]);let (fields,projection)=fields_for(&overview.cfg.style,&m,Some(&allow),true).unwrap();
  assert_eq!(fields,BTreeMap::from([("category".into(),"String".into()),("id".into(),"String".into())]));
  let filter=serde_json::from_value(json!({"op":"eq","column":"kind","value":"green"})).unwrap();
  let group=group_for(&m,fields,Some(filter),projection,Some(policy.clone())).unwrap();
  let mut counts=vec![];
  for z in [7u8,8,10]{
   let x=5000>>(14-z);let y=x;let tile=Tile::new(z,x,y).unwrap();let envelope=format!("ST_TileEnvelope({z},{x},{y})");
   let metres=map_tile_render_gpu::generalization::metres_per_px(z);let tolerance=60f64.max((0.35*metres).min(1000.));let threshold=0.95*2.*metres*metres;
   assert_eq!(policy.rules[z as usize].simplify_m,tolerance);assert_eq!(policy.rules[z as usize].min_extent,threshold);
   let sql=group.sql.replace("!Z!",&z.to_string()).replace("!X!",&x.to_string()).replace("!Y!",&y.to_string()).replace("!BBOX!",&envelope).replace("!PIXEL_WIDTH!",&metres.to_string());
   let oracle=format!("SELECT ST_AsMVTGeom(ST_SimplifyPreserveTopology(t.way,{tolerance}),{envelope},4096,1024,true) geom,t.category::text AS category,t.id::text AS id FROM \"{schema}\".planet_osm_polygon t WHERE t.kind='green' AND t.way && ST_Expand({envelope},{metres}*64) AND ST_Intersects(t.way,ST_Expand({envelope},{metres}*64)) AND ((ST_XMax(Box3D(t.way))-ST_XMin(Box3D(t.way)))*(ST_YMax(Box3D(t.way))-ST_YMin(Box3D(t.way))) >= {threshold} OR ST_XMin(Box3D(t.way)) < -20037500 OR ST_XMax(Box3D(t.way)) > 20037500) ORDER BY ST_XMin(Box3D(t.way)),ST_YMin(Box3D(t.way))");
   let run=|sql:String|format!("SELECT ST_AsMVT(q,$1,4096,'geom') FROM ({sql}) q");
   let a:Vec<u8>=tx.query_one(&run(sql),&[&group.name]).await.unwrap().get(0);let b:Vec<u8>=tx.query_one(&run(oracle),&[&group.name]).await.unwrap().get(0);
   assert_eq!(a,b,"exact source simplification/extent and encoded bytes differ at z{z}");
   let spec=MvtLayerSpec{name:group.name.clone(),fields:group.fields.clone(),filter:None};let raw=MvtSourceTile::from_bytes(tile,&a).unwrap().decode_layer(&spec).unwrap();
   let geojson::GeoJson::FeatureCollection(fc)=raw else{panic!("fixture overview collection")};let ids=fc.features.iter().map(|f|f.properties.as_ref().unwrap()["id"].as_str().unwrap()).collect::<BTreeSet<_>>();
   assert!(ids.contains("overview-big"));if z<10{assert!(!ids.contains("overview-small"));}else{assert!(ids.contains("overview-small"));}counts.push((z,fc.features.len(),a.len()));
  }
  tx.commit().await.unwrap();drop(client);connection.await.unwrap();println!("TEGOLA_EXACT_OVERVIEW_SOURCE_SQL_PASS {counts:?}; paint reuse and changed source schedule fenced");
  let store=ProjectStore::new(Some(td.path().join("projects"))).unwrap();let router=super::super::router(store.clone(),base.clone());
  async fn call(app:&Router,method:&str,uri:&str,body:Value)->(StatusCode,Value){let res=app.clone().oneshot(HttpRequest::builder().method(method).uri(uri).header("content-type","application/json").body(Body::from(body.to_string())).unwrap()).await.unwrap();let code=res.status();let bytes=to_bytes(res.into_body(),1024*1024).await.unwrap();(code,serde_json::from_slice(&bytes).unwrap())}
  async fn membership_oracle(tx:&tokio_postgres::Transaction<'_>,eligible:Vec<Eligible>,tile:Tile,label:&str)->Vec<(Group,Vec<(usize,Option<String>)>)>{
   use map_tile_render_gpu::mvt_decode::{MvtSourceTile,select_membership_json,ProjectMvtLayerSpec,validate_project_bytes};
   fn ids(json:geojson::GeoJson)->BTreeMap<String,Option<geojson::Geometry>>{let geojson::GeoJson::FeatureCollection(fc)=json else{panic!("fixture collection")};let n=fc.features.len();let result=fc.features.into_iter().map(|f|(f.properties.unwrap()["id"].as_str().unwrap().to_owned(),f.geometry)).collect::<BTreeMap<_,_>>();assert_eq!(result.len(),n,"duplicate stable fixture source identity");result}
   let inputs=eligible.iter().map(|v|(v.idx,v.clone())).collect::<BTreeMap<_,_>>();let built=coalesce_managed(eligible).unwrap();
   let metres=map_tile_render_gpu::generalization::metres_per_px(tile.z);let envelope=format!("ST_TileEnvelope({},{},{})",tile.z,tile.x,tile.y);let mut compared=0usize;let mut nonempty=0usize;let mut aggregate=Vec::new();let mut specs=Vec::new();let mut query_time=std::time::Duration::ZERO;let mut aggregate_sql=Vec::new();
   for (group,bindings) in &built{
    let sql=group.sql.replace("!Z!",&tile.z.to_string()).replace("!X!",&tile.x.to_string()).replace("!Y!",&tile.y.to_string()).replace("!BBOX!",&envelope).replace("!PIXEL_WIDTH!",&metres.to_string());
    assert!(group.name.chars().all(|v|v.is_ascii_alphanumeric()||v=='_'));aggregate_sql.push(format!("(SELECT ST_AsMVT(q,'{}',4096,'geom',NULL) AS data FROM ({sql}) AS q)",group.name));let before=std::time::Instant::now();let raw:Vec<u8>=tx.query_one(&format!("SELECT ST_AsMVT(q,$1,4096,'geom') FROM ({sql}) q"),&[&group.name]).await.unwrap().get(0);query_time+=before.elapsed();aggregate.extend_from_slice(&raw);specs.push(ProjectMvtLayerSpec{layer:MvtLayerSpec{name:group.name.clone(),fields:group.fields.clone(),filter:None},geometry_kind:native_kind(&group.geometry_type)});
    let actual=MvtSourceTile::from_bytes(tile,&raw).unwrap().decode_layer(&MvtLayerSpec{name:group.name.clone(),fields:group.fields.clone(),filter:None}).unwrap();
    let allowed=group.members.keys().cloned().collect::<BTreeSet<_>>();
    for (idx,member) in bindings{let v=&inputs[idx];let g=format!("t.\"{}\"",v.m.geometry_column);let table=format!("\"{}\".\"{}\"",v.m.schema,v.m.table);
     let mut projected=g.clone();let mut extra=String::new();
     if let Some(p)=&v.policy{let rule=&p.rules[tile.z as usize];projected=format!("ST_SimplifyPreserveTopology({g},{})",rule.simplify_m);extra.push_str(&format!(" AND ST_Intersects({g},ST_Expand({envelope},{metres}*64))"));if rule.min_extent>0.{let w=format!("(ST_XMax(Box3D({g}))-ST_XMin(Box3D({g})))");let h=format!("(ST_YMax(Box3D({g}))-ST_YMin(Box3D({g})))");let extent=if native_kind(kind(&v.m.geometry_type).unwrap())==MvtGeometryKind::Polygon{format!("({w}*{h})")}else{format!("({w}*{w}+{h}*{h})")};extra.push_str(&format!(" AND ({extent}>={} OR ST_XMin(Box3D({g})) < -20037500 OR ST_XMax(Box3D({g})) > 20037500)",rule.min_extent));}}
     let bound=v.filter.as_ref().map(|f|catalog::compile_filter(f,&v.m,1).unwrap());let mut args=bound.as_ref().map(|b|b.parameters.iter().map(BoundValue::as_sql).collect::<Vec<_>>()).unwrap_or_default();let name=&group.name;args.push(name);
     if let Some(bound)=&bound{extra.push_str(&format!(" AND ({})",bound.predicate));}
     if v.visibility&(1u32<<tile.z)==0{extra.push_str(" AND FALSE");}
     let expected_sql=format!("SELECT ST_AsMVT(q,${}::text,4096,'geom') FROM (SELECT ST_AsMVTGeom({projected},{envelope},4096,1024,true) geom,t.id::text AS id FROM {table} t WHERE {g} && ST_Expand({envelope},{metres}*64){extra}) q",args.len());
     let expected:Vec<u8>=tx.query_one(&expected_sql,&args).await.unwrap().get(0);
     let expected=MvtSourceTile::from_bytes(tile,&expected).unwrap().decode_layer(&MvtLayerSpec{name:group.name.clone(),fields:BTreeMap::from([("id".into(),"String".into())]),filter:None}).unwrap();
     let selected=if let Some(token)=member{select_membership_json(&actual,token,&allowed).unwrap()}else{actual.clone()};let a=ids(selected);let b=ids(expected);assert_eq!(a,b,"actual SQL bound predicate geometry membership mismatch {label} leaf {idx}");compared+=1;if !a.is_empty(){nonempty+=1;}
    }
   }
   assert_eq!(compared,inputs.len());assert!(nonempty>0);
   // Pinned Tegola v0.21.2 Provider.MVTForLayers concatenates all
   // physical provider SQL subqueries in ONE PostgreSQL statement.
   let before_one=std::time::Instant::now();let one_query:Vec<u8>=tx.query_one(&format!("SELECT ({}) AS data",aggregate_sql.join("||")),&[]).await.unwrap().get(0);let one_query_time=before_one.elapsed();
   assert_eq!(one_query,aggregate,"Tegola combined PostgreSQL statement differs from independent physical group bytes");
   let before=std::time::Instant::now();let strict=validate_project_bytes(tile,&aggregate,&specs).unwrap();let decode_time=before.elapsed();assert_eq!(strict.into_layers().len(),built.len());
   let schedules=inputs.values().map(|v|serde_json::to_string(&json!({"table":v.m.table,"policy":v.policy})).unwrap()).collect::<BTreeSet<_>>();
   let mut encoder=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());use std::io::Write;encoder.write_all(&aggregate).unwrap();let packed=encoder.finish().unwrap();assert!(packed.len()<=map_tile_render_gpu::mvt_decode::MAX_COMPRESSED_BYTES);
   println!("TEGOLA_STOCK_GROUP_COST {label} independent_schedules={} groups={} raw_bytes={} compressed_bytes={} sequential_query_ms={:.2} one_tegola_shape_statement_ms={:.2} strict_decode_ms={:.2}",schedules.len(),built.len(),aggregate.len(),packed.len(),query_time.as_secs_f64()*1000.,one_query_time.as_secs_f64()*1000.,decode_time.as_secs_f64()*1000.);
   println!("TEGOLA_MANAGED_MEMBERSHIP_SQL_PARITY {label} leaves={compared} groups={} nonempty={nonempty}",built.len());built
  }
  let (mut client,conn)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();let connection=tokio::spawn(async move{conn.await.unwrap()});let tx=client.build_transaction().read_only(true).start().await.unwrap();
  // Dedicated NULL/NE/AND/OR fixture against actual read-only rows. The
  // shared MVT must not disclose filter-only kind, nor confuse SQL NULL.
  let pm=catalog::inspect_table(&tx,&catalog::TableRef{id:"points".into(),schema:schema.clone(),table:"planet_osm_point".into(),geometry_column:"way".into()}).await.unwrap();
  let probe_filters=vec![Some(json!({"op":"is_null","column":"nullable_probe"})),Some(json!({"op":"eq","column":"nullable_probe","value":"x"})),Some(json!({"op":"ne","column":"nullable_probe","value":"x"})),Some(json!({"op":"and","children":[{"op":"eq","column":"kind","value":"amenity"},{"op":"or","children":[{"op":"is_null","column":"nullable_probe"},{"op":"eq","column":"nullable_probe","value":"x"}]}]})),None,Some(json!({"op":"eq","column":"nullable_probe","value":"x"}))];
  let probe:Vec<Eligible>=probe_filters.into_iter().enumerate().map(|(idx,f)|Eligible{idx,m:pm.clone(),fields:BTreeMap::from([("id".into(),"String".into()),("nullable_probe".into(),"String".into())]),projection:Some(NativeMvtProjection{null_fields:BTreeSet::from(["nullable_probe".into()]),..Default::default()}),policy:None,filter:f.map(|v|normalize(&serde_json::from_value(v).unwrap()).unwrap()),exact_points:false,point_domain:None,visibility:all_physical_zooms(22),cap:22,request_mask:None,original:false}).collect();
  let mut scheduled=probe.clone();for (i,v) in scheduled.iter_mut().enumerate(){v.visibility=if i%2==0{1u32<<14}else{1u32<<9};}
  // Same filter may bind two independently ranged paint leaves; a physical
  // token's union intentionally retains authorized rows needed by either.
  // Distinct range fixtures use one unique filter each.
  scheduled.pop();
  let ranged=membership_oracle(&tx,scheduled,anchor,"visibility-scheduled-actual14").await;
  assert!(ranged[0].0.sql.contains("!Z! IN")&&!ranged[0].0.visibility.is_empty());
  let probe=membership_oracle(&tx,probe,anchor,"nullable-inherited").await;assert_eq!(probe.len(),1);assert_eq!(probe[0].0.members.len(),5);assert!(!probe[0].0.fields.contains_key("kind"));
  for (project,request) in [("tegola-base-schema",json!({"title":"Regional schema","clone_configured":true})),("tegola-soviet-schema",json!({"title":"Soviet schema","preset":"soviet-civil"}))]{
   let prefix=format!("/api/projects/{project}");let (st,p)=call(&router,"POST",&prefix,request).await;assert_eq!(st,StatusCode::OK,"{p}");let rev=store.active_revision(project).unwrap().unwrap();
   let draft=store.read_active(project).unwrap().unwrap();let project_app=super::super::build(&base,&store,project,&draft,CacheBudget::new(tile_cache::ALL_PROJECT_BYTES)).unwrap();
   let mut candidates=Vec::new();let mut property_unsupported=0usize;let mut meta=BTreeMap::new();
   for (idx,l) in project_app.layers.iter().enumerate(){if l.dsn.is_none(){continue;}let binding=l.catalog_leaf.as_ref().unwrap();let key=(binding.table.schema.clone(),binding.table.table.clone(),binding.table.geometry_column.clone());
    if !meta.contains_key(&key){meta.insert(key.clone(),catalog::inspect_table(&tx,&binding.table).await.unwrap());}let m=meta.get(&key).unwrap().clone();
    let policy=source_zoom_policy(l,&l.cfg.style,native_kind(kind(&m.geometry_type).unwrap()),22).unwrap();
    let s=&l.cfg.style;let kind=native_kind(kind(&m.geometry_type).unwrap());let mut base=s.clone();
    base.label=None;base.point_asset=None;base.civil_symbols=false;base.civil_symbols_historical=false;base.point_declutter=None;base.point[3]=0.;base.radius=0.;base.clear_point_expressions();if let Some(r)=&mut base.generalization{r.point_cell_px=0.;}
    let active=(l.cfg.min_zoom..=l.cfg.max_zoom).filter(|z|l.cfg.scale_range().includes(super::super::super::scale_visibility::xyz(*z))).collect::<Vec<_>>();
    let full_pad=active.iter().map(|z|s.query_padding_for_zoom(*z)).fold(0.,f64::max);let base_pad=active.iter().map(|z|base.query_padding_for_zoom(*z)).fold(0.,f64::max);
    if full_pad>64.{println!("TEGOLA_STOCK_HALO_DIAG project={project} id={} kind={:?} full={full_pad:.1} base={base_pad:.1} source_schedule={} labels={:?} point_asset={} point_declutter={} civil={} historical={} generalize={} native_issues={:?}",l.cfg.id,kind,policy.is_some(),s.label.as_ref().map(|l|l.placement),s.point_asset.is_some(),s.point_declutter.is_some(),s.civil_symbols,s.civil_symbols_historical,s.generalize,mvt_native_geometry_issues(s,kind));}

    let (fields,projection)=fields_for(&l.cfg.style,&m,Some(&BTreeSet::from(["id".into()])),true).unwrap_or_else(|_|{property_unsupported+=1;(BTreeMap::from([("id".into(),"String".into())]),None)});
    candidates.push(Eligible{idx,m,fields,projection,policy,filter:binding.filter.as_ref().map(normalize).transpose().unwrap(),exact_points:false,point_domain:None,visibility:all_physical_zooms(22),cap:22,request_mask:None,original:false});
   }
   let n=candidates.len();let groups=membership_oracle(&tx,candidates,anchor,project).await;println!("TEGOLA_STOCK_FULL_MEMBER_ORACLE {project} leaves={n} groups={} property_diagnostic_only={property_unsupported}",groups.len());assert!(groups.len()<=MAX_GROUPS,"stock managed physical grouping exceeds profile");
   for cap in [14,18,22]{let (st,p)=call(&router,"POST",&format!("{prefix}/tegola/plan"),json!({"revision":rev,"cache_maxzoom":cap})).await;assert_eq!(st,StatusCode::OK,"{p}");assert!(p["postgis_leaves"].as_u64().unwrap()>=30&&p["native_fidelity_issues"].is_array());assert!(p["compile_ready"]==true||!p["issues"].as_array().unwrap().is_empty());assert!(p["query_groups"].as_u64().unwrap()<=MAX_GROUPS as u64,"stock compile group budget: {p}");assert!(!p["issues"].as_array().unwrap().iter().any(|issue|issue["reason"]=="source_simplification_depends_on_actual_zoom"),"stock overview actual XYZ must compile: {p}");println!("TEGOLA_STOCK_SCHEMA_COVERAGE {project} cap{cap} {}",p);}
  }
  tx.commit().await.unwrap();drop(client);connection.await.unwrap();
  println!("TEGOLA_MANAGED_PROPERTY_SQL_PASS actual readonly PostGIS MVT, authorized scalar tags, native nested restoration and strict source fidelity report");
 }
 #[tokio::test]
 async fn actual_managed_contour_scope_and_original_sql(){
  use axum::{body::{Body,to_bytes},http::Request as HttpRequest};use tower::ServiceExt;
  if std::env::var("RUSTMAP_TEGOLA_CONTOUR_LIVE").as_deref()!=Ok("1"){return}
  let generation=std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION").unwrap();
  let dsn=std::env::var("MAP_REGION_DSN").unwrap();
  let dir=tempfile::tempdir().unwrap();
  let config=dir.path().join("config.json");
  let raw:Value=serde_json::from_slice(&std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/import/config.json")).unwrap()).unwrap();
  let terrain_schema=format!("region_meta_{generation}");let osm_schema=format!("map_region_{generation}");
  let mut layers=vec![json!({"id":"roads","title":"Roads","kind":"postgis","min_zoom":0,"max_zoom":22,"style":{"generalize":false,"stroke":[1,0,0,1],"width":1.0}})];
  let mut contour_tables=vec![];let mut trees=vec![json!({"source_id":"regional","table_id":"lines","nodes":[{"kind":"layer","layer_id":"roads"}]})];
  for (id,table) in [("contours","contours"),("index-contours","index_contours")]{
   let mut l=raw["layers"].as_array().unwrap().iter().find(|l|l["id"]==id).unwrap().clone();
   l["kind"]=json!("postgis");l.as_object_mut().unwrap().remove("path");
   layers.push(l);contour_tables.push(json!({"id":id,"schema":terrain_schema,"table":table,"geometry_column":"way"}));
   trees.push(json!({"source_id":"regional-terrain","table_id":id,"nodes":[{"kind":"layer","layer_id":id}]}));
  }
  std::fs::write(&config,json!({"renderer":"cpu","layers":layers,"catalog":{"sources":[
   {"id":"regional","title":"OSM","dsn_env":"MAP_REGION_DSN","tables":[{"id":"lines","schema":osm_schema,"table":"planet_osm_line","geometry_column":"way"}]},
   {"id":"regional-terrain","title":"Relief","dsn_env":"MAP_REGION_DSN","tables":contour_tables}
  ],"trees":trees}}).to_string()).unwrap();
  let base=Arc::new(App::new(&config).await.unwrap());
  assert_eq!(base.layers.len(),3);
  assert!(base.layers.iter().all(|l|source_cache::managed_regional_generation(l).as_deref()==Some(generation.as_str())));
  let store=ProjectStore::new(Some(dir.path().join("projects"))).unwrap();
  let router=super::super::router(store.clone(),base.clone());
  let res=router.clone().oneshot(HttpRequest::builder().method("POST").uri("/api/projects/contour-proof").header("content-type","application/json")
    .body(Body::from(json!({"title":"Contours and OSM","clone_configured":true}).to_string())).unwrap()).await.unwrap();
  assert_eq!(res.status(),StatusCode::OK);
  let rev=store.active_revision("contour-proof").unwrap().unwrap();
  let req=Request{revision:rev,cache_maxzoom:22};
  let draft=store.read_active("contour-proof").unwrap().unwrap();
  let app=super::super::build(&base,&store,"contour-proof",&draft,CacheBudget::new(tile_cache::ALL_PROJECT_BYTES)).unwrap();
  let plan=compile(&app,"contour-proof",&req).await.unwrap();
  assert!(plan.issues.is_empty()&&plan.bundle.is_some(),"{:?}",plan.summary());
  assert_eq!(plan.postgis_leaves,3);assert_eq!(plan.group_count,3);
  let res=router.clone().oneshot(HttpRequest::builder().method("POST").uri("/api/projects/contour-proof/tegola/plan").header("content-type","application/json")
    .body(Body::from(json!({"revision":req.revision,"cache_maxzoom":22}).to_string())).unwrap()).await.unwrap();
  assert_eq!(res.status(),StatusCode::OK);
  let summary:Value=serde_json::from_slice(&to_bytes(res.into_body(),1024*1024).await.unwrap()).unwrap();
  assert_eq!(summary["compile_ready"],true,"{summary}");assert_eq!(summary["data_revision"],generation);
  assert_eq!(summary["postgis_leaves"],3);
  let b=plan.bundle.unwrap();let groups=b.manifest["source_manifest"]["layers"].as_array().unwrap();
  let (client,connection)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();let driver=tokio::spawn(connection);
  let anchor=Tile::new(14,5000,5000).unwrap();
  for id in ["contours","index-contours"]{
   let name=b.bindings["leaves"][id]["source_layer"].as_str().unwrap();
   let g=groups.iter().find(|g|g["name"]==name).unwrap();
   assert_eq!(g["original_geometry_type"],"LineString");
   let sql=g["sql"].as_str().unwrap().replace("!Z!","14").replace("!X!","5000").replace("!Y!","5000").replace("!BBOX!","ST_TileEnvelope(14,5000,5000)").replace("!PIXEL_WIDTH!","9.5546285356");
   assert!(sql.contains(r#"(t."source_id"::text||':'||t."part"::text) AS __rms_id"#));
   let data:Vec<u8>=client.query_one(&format!("SELECT ST_AsMVT(q,$1,4096,'geom') FROM ({sql}) q"),&[&name]).await.unwrap().get(0);
   let spec=MvtLayerSpec{name:name.into(),fields:serde_json::from_value(g["fields"].clone()).unwrap(),filter:None};
   let raw=map_tile_render_gpu::mvt_decode::MvtSourceTile::from_bytes(anchor,&data).unwrap().decode_layer(&spec).unwrap();
   let geojson::GeoJson::FeatureCollection(fc)=raw else{panic!("contour packets")};
   assert_eq!(fc.features.len(),2,"both parts of same source_id must be present");
   let mut ids=BTreeSet::new();
   for feature in fc.features{
    let p=feature.properties.unwrap();let packet=p[ORIGINAL_FIELD].as_str().unwrap();
    // Two distinct private packet identities, exact same original height.
    use base64::Engine;
    let bytes=base64::engine::general_purpose::STANDARD.decode(packet.strip_prefix("rmsw1:").unwrap()).unwrap();
    ids.insert(hex(&bytes[..16]));
    if id=="index-contours"{assert_eq!(p["ELEV"].as_f64(),Some(123.0));}
   }
   let expected=client.query_one("SELECT md5('42:0'),md5('42:1')",&[]).await.unwrap();
   let expected=BTreeSet::from([expected.get::<_,String>(0),expected.get::<_,String>(1)]);
   assert_eq!(ids,expected);
   println!("MANAGED_CONTOUR_PLAN_AND_SQL_PASS {id}: {} bytes",data.len());
  }
  drop(client);driver.await.unwrap().unwrap();
 }
 #[tokio::test]
 async fn actual_saved_43_leaves_compile_real_catalog(){
  use axum::{body::{Body,to_bytes},http::Request as HttpRequest};use tower::ServiceExt;
  if std::env::var("RUSTMAP_TEGOLA_COMPILER_LIVE").as_deref()!=Ok("1"){return}
  let dir=tempfile::tempdir().unwrap();let config=dir.path().join("config.json");
  let tables=["tegola_polygons","tegola_points","tegola_dense"].into_iter().map(|t|json!({"id":t,"schema":"map_tile_test","table":t,"geometry_column":"geom"})).collect::<Vec<_>>();
  std::fs::write(&config,json!({"renderer":"cpu","layers":[],"catalog":{"sources":[{"id":"fixture","title":"Read-only fixture","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN","tables":tables}]}}).to_string()).unwrap();
  let base=Arc::new(App::new(&config).await.unwrap());let store=ProjectStore::new(Some(dir.path().join("projects"))).unwrap();
  let router=super::super::router(store.clone(),base);
  async fn call(app:&Router,method:&str,uri:&str,body:Value)->(StatusCode,Value){
   let res=app.clone().oneshot(HttpRequest::builder().method(method).uri(uri).header("content-type","application/json").body(Body::from(body.to_string())).unwrap()).await.unwrap();
   let code=res.status();let bytes=to_bytes(res.into_body(),1024*1024).await.unwrap();(code,serde_json::from_slice(&bytes).unwrap())
  }
  let project="tegola-43";let prefix=format!("/api/projects/{project}");
  let (st,_)=call(&router,"POST",&prefix,json!({"title":"Tegola 43","clone_configured":false})).await;assert_eq!(st,StatusCode::OK);
  let sources=["tegola_polygons","tegola_points","tegola_dense"].into_iter().map(|t|json!({"kind":"catalog","id":t,"source_id":"fixture","table_id":t})).collect::<Vec<_>>();
  let mut nodes=Vec::new();
  for i in 0..43{
   let table=["tegola_polygons","tegola_points","tegola_dense"][i%3];
   nodes.push(json!({"kind":"layer","id":format!("leaf-{i}"),"title":format!("Leaf {i}"),"source_id":table,
    "filter":{"op":"and","children":[{"op":"eq","column":"active","value":true},{"op":"gte","column":"rank","value":0}]},
    "min_zoom":if i%2==0{14}else{18},"max_zoom":22,"visible":i%3!=1,"style":{"generalize":false,"fill":[0.1,0.6,0.3,1.0],"point":[1.0,0.4,0.0,1.0],"radius":4.0}}));
  }
  let draft=json!({"title":"43 leaves","sources":sources,"nodes":nodes});
  let (st,_)=call(&router,"PUT",&prefix,draft.clone()).await;assert_eq!(st,StatusCode::OK);
  let rev=store.active_revision(project).unwrap().expect("project history must be enabled");
  let req=json!({"revision":rev,"cache_maxzoom":14});
  let (st,p)=call(&router,"POST",&format!("{prefix}/tegola/plan"),req.clone()).await;assert_eq!(st,StatusCode::OK,"{p}");
  assert_eq!(p["postgis_leaves"],43);assert_eq!(p["query_groups"],3);assert_eq!(p["compile_ready"],true,"{p}");
  let (st,c)=call(&router,"POST",&format!("{prefix}/tegola/prepare"),req.clone()).await;assert_eq!(st,StatusCode::OK,"{c}");assert_eq!(c["active"],false);
  let map=c["map"].as_str().unwrap();let root=private_root().unwrap().join(project).join(map);
  let manifest:Value=serde_json::from_slice(&std::fs::read(root.join("export.json")).unwrap()).unwrap();
  let bindings:Value=serde_json::from_slice(&std::fs::read(root.join("bindings").join(format!("{rev}.json"))).unwrap()).unwrap();
  assert_eq!(manifest["source_manifest"]["layers"].as_array().unwrap().len(),3);
  assert_eq!(bindings["leaves"].as_object().unwrap().len(),43);
  assert!(manifest.to_string().contains("ST_AsMVTGeom")&&manifest.to_string().contains("convert_from(decode"));
  assert!(!manifest.to_string().contains(&std::env::var("MAP_TILE_TEST_POSTGIS_DSN").unwrap()));
  assert!(!private_root().unwrap().join(project).join("active.json").exists());
  let mut changed=draft;changed["nodes"][0]["style"]["fill"]=json!([0.9,0.1,0.2,1.0]);
  let (st,_)=call(&router,"PUT",&prefix,changed).await;assert_eq!(st,StatusCode::OK);
  let newrev=store.active_revision(project).unwrap().unwrap();assert_ne!(rev,newrev);
  let (st,new)=call(&router,"POST",&format!("{prefix}/tegola/prepare"),json!({"revision":newrev,"cache_maxzoom":14})).await;assert_eq!(st,StatusCode::OK,"{new}");assert_eq!(new["map"],map);
  let (st,_)=call(&router,"POST",&format!("{prefix}/tegola/prepare"),req).await;assert_eq!(st,StatusCode::CONFLICT);
  // Actual Parse/Describe preflight: syntax/column/type failures are local
  // to a savepoint, and a query that would divide by zero on execution is
  // still describable. No source rows or MVT are generated during this step.
  let (mut client,connection)=tokio_postgres::connect(&std::env::var("MAP_TILE_TEST_POSTGIS_DSN").unwrap(),NoTls).await.unwrap();
  let driver=tokio::spawn(connection);
  let mut tx=client.build_transaction().read_only(true).start().await.unwrap();
  let table=catalog::TableRef{id:"known".into(),schema:"map_tile_test".into(),table:"tegola_polygons".into(),geometry_column:"geom".into()};
  let (meta,_)=inspect_metadata(&mut tx,&table).await.unwrap().unwrap();
  let healthy=group_for(&meta,BTreeMap::new(),None,None,None).unwrap();
  assert_eq!(validate_generated_group(&mut tx,&healthy).await.unwrap(),None);
  let mut bad=healthy.clone();bad.sql="SELECT FROM".into();
  assert_eq!(validate_generated_group(&mut tx,&bad).await.unwrap(),Some("tegola_query_syntax_invalid"));
  bad.sql="SELECT t.nonexistent_geom AS geom FROM map_tile_test.tegola_polygons t".into();
  assert_eq!(validate_generated_group(&mut tx,&bad).await.unwrap(),Some("tegola_query_relation_or_column_missing"));
  bad.sql="SELECT ST_MakePoint(0,0) AS geom, 42 AS unexpected".into();
  assert_eq!(validate_generated_group(&mut tx,&bad).await.unwrap(),Some("tegola_query_output_schema_mismatch"));
  bad.sql="SELECT ST_MakePoint(1/0,0) AS geom".into();
  assert_eq!(validate_generated_group(&mut tx,&bad).await.unwrap(),None,"Parse/Describe must not execute a generated query");
  assert_eq!(validate_generated_group(&mut tx,&healthy).await.unwrap(),None,"one failed preflight poisoned the next healthy group");
  tx.commit().await.unwrap();drop(client);driver.await.unwrap().unwrap();
  println!("TEGOLA_GROUP_QUERY_PREFLIGHT_ACTUAL_PASS actual read-only Parse/Describe, exact typed output, syntax/missing column/wrong schema, no execution, savepoint recovery");
  println!("TEGOLA_REAL_SAVED_COMPILER_PASS 43 leaves / 3 exact query groups, paint-only same map, stale revision rejected, credentials absent, no activation");
 }
}

#[cfg(test)]
mod native_confirmation_policy_tests{
 use super::*;
 #[test]fn only_managed_scheduled_bound_fidelity_can_be_confirmed(){
  let bundle=Bundle{map:"test".into(),data_revision:"0123456789abcdef".into(),manifest:json!({"source_manifest":{"layers":[{"name":"overview","source_zoom_policy":{"rules":[]}},{"name":"external"}]}}),toml:String::new(),bindings:json!({"leaves":{"road":{"source_layer":"overview"},"unknown":{"source_layer":"external"}}}),style:json!({}),tilejson:json!({})};
  let mut p=Plan{cache_maxzoom:22,issues:vec![],maplibre_unsupported:vec![],native_fidelity_issues:vec![Issue{id:"road".into(),reason:"line_full_path_label_anchor"}],group_count:2,postgis_leaves:2,passthrough:vec![],bundle:Some(bundle),preview_bundle:None};
  assert!(p.native_confirmation_ready());assert_eq!(p.summary()["native_confirmation_ready"],true);assert!(p.native_automatic_ready());
  p.native_fidelity_issues.push(Issue{id:"road".into(),reason:"coarser_overlay_quantization"});assert!(p.native_confirmation_ready());assert!(!p.native_automatic_ready());p.native_fidelity_issues.pop();
  p.native_fidelity_issues.push(Issue{id:"unknown".into(),reason:"line_full_path_label_anchor"});assert!(!p.native_confirmation_ready());p.native_fidelity_issues.pop();
  p.native_fidelity_issues.push(Issue{id:"road".into(),reason:"shared_extent_requires_covered_viewport"});assert!(!p.native_confirmation_ready());p.native_fidelity_issues.pop();
  p.issues.push(Issue{id:"road".into(),reason:"source unavailable"});assert!(!p.native_confirmation_ready());p.issues.clear();p.bundle=None;assert!(!p.native_confirmation_ready());
 }
}
