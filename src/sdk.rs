//! Embeddable local vector and optional raster composition renderer. No HTTP server, database, or UI is
//! started. For project assets, source queries, composite recovery or WMS,
//! use the deployed Studio HTTP API instead.
use anyhow::{ensure, Result};
pub use crate::{blend::BlendMode, geometry::Style, tile::Tile};
use crate::{geometry::Scene, gpu, cuda::CudaRaster};

/// Explicit backend selection. There is no silent GPU-to-CPU substitution.
pub enum Backend<'a> {
    Cpu,
    Vulkan(&'a mut gpu::Gpu),
    Cuda(&'a mut CudaRaster),
}

/// Parsed and indexed WGS84 GeoJSON, reusable across tiles and styles.
pub struct VectorScene {
    scene: Scene,
}
impl VectorScene {
    pub fn from_geojson(json: &str) -> Result<Self> {
        ensure!(json.len() <= 32 * 1024 * 1024, "SDK GeoJSON exceeds 32 MiB");
        Self::new(json.parse()?)
    }

    pub fn new(json: geojson::GeoJson) -> Result<Self> {
        Ok(Self { scene: Scene::new(json)? })
    }

    pub fn metadata(&self) -> crate::geometry::SceneMetadata {
        self.scene.metadata()
    }

    /// Render straight RGBA8 through the native renderer. Only ordinary
    /// 256x256 XYZ tiles are supported by this facade. The underlying engine
    /// retains its geometry budgets and style validation.
    pub fn render_rgba(&self, tile: Tile, style: &Style, backend: Backend<'_>) -> Result<Vec<u8>> {
        ensure!(Tile::new(tile.z, tile.x, tile.y)? == tile, "SDK expects ordinary XYZ tile");
        style.validate()?;
        ensure!(style.spatial_mask.is_none() && style.pattern.is_none() && style.point_asset.is_none(),
            "SDK local vector facade does not resolve project masks or image assets");
        let vertices = self.scene.vertices(tile, style)?;
        let mut pixels = match backend {
            Backend::Cpu => gpu::cpu(&vertices),
            Backend::Vulkan(device) => device.render(&vertices)?,
            Backend::Cuda(device) => device.render_masked(&vertices, &[])?,
        };
        self.scene.paint_civil_symbols(tile, style, &mut pixels)?;
        self.scene.paint_labels(tile, style, &mut pixels)?;
        Ok(pixels)
    }

    /// PNG bytes; no file is created by the SDK.
    pub fn render_png(&self, tile: Tile, style: &Style, backend: Backend<'_>) -> Result<Vec<u8>> {
        gpu::png(&self.render_rgba(tile, style, backend)?)
    }
}


/// A reusable native scene decoded from one exact standard MVT ancestor.
/// The requested output must be a descendant; source geometries retain
/// Tegola's original encoded coordinates, extent, buffer and quantization.
pub struct MvtVectorScene{
    anchor:Tile,
    spec:MvtLayerSpec,
    native_projection:Option<NativeMvtProjection>,
    scene:VectorScene,
}
pub use crate::data::mvt_decode::{MvtSourceTile,MvtLayerSpec,TegolaCacheTile,ValidatedMvtLayer,ValidatedMvtTile,NativeMvtProjection};
impl MvtVectorScene{
    pub fn from_tile(source:&MvtSourceTile,spec:&MvtLayerSpec)->Result<Self>{
        ensure!(!spec.fields.contains_key(crate::mvt_decode::MEMBER_FIELD),"select an authorized native MVT member before rendering a shared physical group");
        ensure!(!spec.fields.contains_key(crate::mvt_decode::NATIVE_POINT_COORDINATE_FIELD),"exact Point transport requires a validated generation restoration");
        Ok(Self{anchor:source.anchor(),spec:spec.clone(),native_projection:None,scene:VectorScene::new(source.decode_layer(spec)?)?})
    }
    pub fn from_validated_layer(layer:ValidatedMvtLayer)->Result<Self>{
        ensure!(layer.membership_keys().is_none()&&!layer.spec.fields.contains_key(crate::mvt_decode::MEMBER_FIELD),"select an authorized native MVT member before rendering a shared physical group");
        ensure!(!layer.spec.fields.contains_key(crate::mvt_decode::NATIVE_POINT_COORDINATE_FIELD),"exact Point transport requires a validated generation restoration");
        let scene=if let Some(measures)=layer.line_measures{VectorScene{scene:Scene::new_measured(layer.json,measures)?}}else{VectorScene::new(layer.json)?};
        Ok(Self{anchor:layer.anchor,spec:layer.spec,native_projection:layer.native_projection,scene})
    }
    pub fn anchor(&self)->Tile{self.anchor}
    pub fn metadata(&self)->crate::geometry::SceneMetadata{self.scene.metadata()}
    fn validate_style(&self,style:&Style)->Result<()>{
        // In-process SDK render has no project asset resolver. The server
        // separately resolves saved assets before painting the same Scene.
        ensure!(style.pattern.is_none()&&style.point_asset.is_none(),"MVT SDK requires a project asset resolver");
        if let Some(p)=&self.native_projection{return p.supports(&self.spec,style);}
        for field in mvt_required_fields(style)?{ensure!(self.spec.fields.contains_key(&field),"MVT style references an unselected scalar field");}
        Ok(())
    }
    pub fn render_rgba(&self,tile:Tile,style:&Style,backend:Backend<'_>)->Result<Vec<u8>>{
        crate::data::mvt_decode::ensure_descendant(self.anchor,tile)?;
        self.validate_style(style)?;
        self.scene.render_rgba(tile,style,backend)
    }
    pub fn render_png(&self,tile:Tile,style:&Style,backend:Backend<'_>)->Result<Vec<u8>>{
        gpu::png(&self.render_rgba(tile,style,backend)?)
    }
}

/// Exact scalar attributes needed by the supported encoded-MVT paint
/// profile. The project compiler must still check authorization and source
/// schema; no field is implicitly exported solely because a style asks.
pub fn mvt_required_fields(style:&Style)->Result<std::collections::BTreeSet<String>>{
    style.validate()?;
    ensure!(style.expressions.is_none()&&!style.road_attributes&&!style.line_grade&&style.road_options.is_none()
        &&!style.civil_symbols&&!style.civil_symbols_monochrome&&!style.civil_symbols_fallback&&!style.civil_symbols_historical
        &&style.building_aggregation.is_none()&&style.spatial_mask.is_none()&&style.pattern.is_none()&&style.point_asset.is_none(),
        "MVT SDK style requires unsupported implicit/complex source attributes or project assets");
    let mut fields=std::collections::BTreeSet::new();
    fn condition(c:&crate::style_expr::Condition,fields:&mut std::collections::BTreeSet<String>)->Result<()>{
        if let Some((field,nested))=c.mvt_source_field(){ensure!(!nested,"MVT style nested field traversal unavailable");fields.insert(field.to_owned());}Ok(())
    }
    if let Some(filter)=&style.feature_filter{for c in &filter.conditions{condition(c,&mut fields)?;}}
    if let Some(passes)=&style.symbol_passes{for pass in passes{for c in &pass.conditions{condition(c,&mut fields)?;}}}
    if let Some(fill)=&style.feature_fill{fields.insert(fill.field.clone());}
    if let Some(zoom)=&style.feature_zoom{fields.insert(zoom.field.clone());}
    if let Some(declutter)=&style.point_declutter{if let Some(field)=&declutter.priority_field{fields.insert(field.clone());}}
    if let Some(label)=&style.label{
        ensure!(label.json_path.is_none(),"MVT label nested field traversal unavailable");fields.insert(label.field.clone());
        for field in [&label.size_field,&label.angle_field,&label.priority_field].into_iter().flatten(){fields.insert(field.clone());}
        for line in &label.extra_lines{ensure!(line.json_path.is_none(),"MVT label nested field traversal unavailable");fields.insert(line.field.clone());}
    }
    ensure!(fields.iter().all(|f|!f.starts_with("__rms_")),"internal MVT metadata is unavailable to paint");
    Ok(fields)
}


/// Exact native property dependencies for an authorized, managed source.
/// This is distinct from the ordinary public MVT SDK: nested OSM tag
/// projection and SQL NULL restoration require a generation manifest.
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub struct NativeMvtRequirements {
    pub direct:std::collections::BTreeSet<String>,
    pub optional_direct:std::collections::BTreeSet<String>,
    pub managed_tags:std::collections::BTreeSet<String>,
}
pub fn native_tag_key(key:&str)->bool{
    !key.is_empty()&&key.len()<=48&&key.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b':'|b'-'))
}
impl NativeMvtRequirements{
    fn field(&mut self,field:&str,path:Option<&str>)->Result<()>{
        if let Some(path)=path{
            ensure!(field=="tags"&&native_tag_key(path),"unavailable nested native MVT source field");
            self.managed_tags.insert(path.into());return Ok(());
        }
        if let Some(key)=field.strip_prefix("tags."){
            ensure!(native_tag_key(key),"unavailable nested native MVT tag");
            self.managed_tags.insert(key.into());
        }else{
            ensure!(!field.contains('.')&&field!="tags"&&!field.starts_with("__rms_"),"unavailable nested native MVT source field");
            self.direct.insert(field.into());
        }Ok(())
    }
    fn input(&mut self,input:&crate::style_expr::Input)->Result<()>{
        use crate::style_expr::Input;
        match input{
            Input::Zoom=>Ok(()),Input::Field{field}=>self.field(field,None),
            Input::ParsedField{field,json_path,..}=>self.field(field,json_path.as_deref()),
        }
    }
    fn implicit(&mut self,keys:impl IntoIterator<Item=&'static str>,nested:bool){
        for key in keys{
            self.optional_direct.insert(key.into());
            if nested{self.managed_tags.insert(key.into());}
        }
    }
}
pub fn mvt_native_requirements(style:&Style)->Result<NativeMvtRequirements>{
    style.validate()?;
    // Pattern images and marker assets affect paint, not source fields.
    // The saved-project renderer validates and resolves them separately;
    // standalone SDK rendering still explicitly rejects unresolved assets.
    ensure!(style.spatial_mask.is_none(),"native MVT spatial mask source unavailable");
    let mut r=NativeMvtRequirements::default();
    if let Some(filter)=&style.feature_filter{for c in &filter.conditions{r.input(c.native_source_input())?;}}
    if let Some(passes)=&style.symbol_passes{for pass in passes{for c in &pass.conditions{r.input(c.native_source_input())?;}}}
    if let Some(expr)=&style.expressions{for input in expr.native_source_inputs(){r.input(input)?;}}
    if let Some(fill)=&style.feature_fill{r.field(&fill.field,None)?;}
    if let Some(zoom)=&style.feature_zoom{r.field(&zoom.field,None)?;}
    if let Some(declutter)=&style.point_declutter{if let Some(field)=&declutter.priority_field{r.field(field,None)?;}}
    if let Some(label)=&style.label{
        r.field(&label.field,label.json_path.as_deref())?;
        for field in [&label.size_field,&label.angle_field,&label.priority_field].into_iter().flatten(){r.field(field,None)?;}
        for line in &label.extra_lines{r.field(&line.field,line.json_path.as_deref())?;}
    }
    if style.road_attributes||style.road_options.is_some(){
        r.implicit(["highway","lanes","lanes:forward","lanes:backward","lanes:both_ways","width","surface","tracktype","smoothness","access","motor_vehicle","construction","junction","oneway","ref","layer","bridge","tunnel"],true);
        r.implicit(["category"],false);
    }
    if style.line_grade{r.implicit(["layer","bridge","tunnel"],true);}
    if style.civil_symbols_historical{r.implicit(crate::civil_symbols::historical::source_keys(),true);}
    else if style.civil_symbols{
        r.implicit(["category","amenity","tourism","historic","railway","natural","man_made","building","leisure","landuse","kind"],false);
    }
    // Building aggregation uses exact direct source properties, never
    // synthesizes a top-level building tag from OSM tags.
    if style.building_aggregation.is_some(){r.implicit(["building","kind","highway","waterway","water","natural"],false);}
    if style.generalize&&style.generalization.as_ref().is_none_or(|r|r.aggregate_buildings){r.implicit(["building","kind"],false);}
    Ok(r)
}

/// Features whose established native paint depends on complete geometry,
/// which a clipped MVT—even at the target zoom—does not supply. These are
/// explicit migration blockers for fidelity, not unsupported style syntax.
/// Plain quantized paint is still a diagnostic profile, never lossless.
pub fn mvt_native_geometry_issues(style:&Style,kind:crate::mvt_decode::MvtGeometryKind)->Vec<&'static str>{
    use crate::{mvt_decode::MvtGeometryKind,labels::Placement};
    let mut issues=Vec::new();
    let dash=style.dash.is_some()||style.line_options.as_ref().is_some_and(|o|o.dash_pattern.is_some())
        ||style.symbol_passes.as_ref().is_some_and(|p|p.iter().any(|v|v.dash.is_some()));
    match kind{
        MvtGeometryKind::Point=>{},
        MvtGeometryKind::Line=>{
            if dash||style.road_attributes{issues.push("line_full_path_dash_phase");}
            if style.label.as_ref().is_some_and(|l|matches!(l.placement,Placement::Auto|Placement::Line)){issues.push("line_full_path_label_anchor");}
            if style.road_attributes&&style.road_options.as_ref().is_none_or(|o|o.arrows_min_zoom.is_some()){issues.push("line_full_path_arrow_phase");}
            if style.generalize&&style.generalization.as_ref().map_or(style.casing.is_none()&&!dash,|g|g.min_line_extent_px>0.||g.line_tolerance_px>0.){issues.push("line_complete_geometry_generalization");}
        },
        MvtGeometryKind::Polygon=>{
            if dash{issues.push("polygon_full_ring_dash_phase");}
            if style.label.as_ref().is_some_and(|l|matches!(l.placement,Placement::Auto|Placement::Polygon)){issues.push("polygon_complete_geometry_anchor");}
            if style.generalize&&(style.building_aggregation.is_some()||style.generalization.as_ref().is_none_or(|g|g.aggregate_buildings||g.min_polygon_bbox_px2>0.||g.polygon_tolerance_px>0.)){issues.push("polygon_complete_geometry_generalization");}
        },
    }
    issues
}

/// Complete-feature phase supplied by the measured-line source profile can
/// resolve dash and tangent label anchors, but never generalization, curved
/// text or missing collision-halo coverage. Call only for verified measured
/// source manifests and retain independent source coverage/quality gates.
pub fn mvt_native_measured_geometry_issues(style:&Style)->Vec<&'static str>{
    let mut issues=mvt_native_geometry_issues(style,crate::mvt_decode::MvtGeometryKind::Line);
    if crate::mvt_decode::validate_native_measured_style(style).is_ok(){
        issues.retain(|v|!matches!(*v,"line_full_path_dash_phase"|"line_full_path_label_anchor"));
    }issues
}

/// Experimental single-cache split profile. It is an explicit saved binding,
/// never inferred opportunistically on an individual tile request.
#[derive(Clone,Copy,Debug,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
#[serde(rename_all="snake_case")]
pub enum NativeOverlayProfile { MeasuredTangent, ExactPoint }

/// Exact restored managed Point geometry can use the full ordinary native
/// candidate renderer, including expressions, zoom filters, point generalization,
/// civil/history symbols and point collision. Assets/masks and non-point
/// dependent style operations remain explicitly unsupported.
pub fn mvt_native_exact_point_overlay_supported(style:&Style)->bool{
    use crate::labels::Placement;
    mvt_native_requirements(style).is_ok()&&!style.road_attributes&&!style.line_grade&&style.road_options.is_none()
        &&style.building_aggregation.is_none()&&style.spatial_mask.is_none()
        &&style.hatch.is_none()&&style.pattern.is_none()
        &&style.label.as_ref().is_none_or(|l|matches!(l.placement,Placement::Auto|Placement::Point))
}
/// Extract the exact existing composite base paint (no shared candidates).
pub fn mvt_native_shared_base_style(style:&Style)->Style{
    let mut base=style.clone();
    base.label=None; base.point_asset=None; base.civil_symbols=false;
    base.civil_symbols_historical=false; base.point_declutter=None;
    base.point[3]=0.; base.radius=0.; base.clear_point_expressions();
    if let Some(r)=&mut base.generalization{r.point_cell_px=0.;}
    base
}

/// Only the independently verified measured tangent line profile is admitted.
/// Point and polygon placement, curved labels, masks and source generalization
/// require a separate fidelity proof.
pub fn mvt_native_split_overlay_profile(style:&Style,kind:crate::mvt_decode::MvtGeometryKind,measured:bool)->Option<NativeOverlayProfile>{
    if measured&&kind==crate::mvt_decode::MvtGeometryKind::Line&&style.label.is_some()
      &&crate::mvt_decode::validate_native_measured_style(style).is_ok()
      &&mvt_native_measured_geometry_issues(style).is_empty()
      &&style.feature_zoom.is_none()&&style.feature_filter.is_none()
      &&style.spatial_mask.is_none()&&style.point_asset.is_none()
      &&style.point_declutter.is_none()&&!style.civil_symbols&&!style.civil_symbols_historical
      &&style.symbol_passes.is_none()&&style.symbol.is_none()&&style.hatch.is_none()&&style.pattern.is_none(){
        Some(NativeOverlayProfile::MeasuredTangent)
    }else{None}
}

#[cfg(test)]
mod native_geometry_eligibility_tests{
    use super::*;
    use crate::mvt_decode::MvtGeometryKind;
    #[test]
    fn native_full_path_and_anchor_issues_are_not_property_issues(){
        let mut style=Style::default();style.generalize=false;style.road_attributes=true;
        style.label=Some(crate::labels::LabelStyle::default());
        let issues=mvt_native_geometry_issues(&style,MvtGeometryKind::Line);
        assert!(issues.contains(&"line_full_path_dash_phase")&&issues.contains(&"line_full_path_label_anchor"));
        assert!(mvt_native_requirements(&style).is_ok());
        style.road_attributes=false;style.label=None;style.dash=None;style.width=0.;
        assert!(mvt_native_geometry_issues(&style,MvtGeometryKind::Line).is_empty());
        assert!(mvt_native_geometry_issues(&style,MvtGeometryKind::Polygon).is_empty());
    }
}

/// A local, already parsed layer in bottom-to-top paint order. The server
/// API remains authoritative for managed projects, source queries and masks.
pub struct CompositeLayer<'a> {
    pub scene: &'a VectorScene,
    pub style: &'a Style,
    pub opacity: f32,
    pub blend_mode: BlendMode,
}

pub use crate::sdk_raster::LocalRaster;
pub use crate::sdk_postgis::{PostgisSnapshot,PostgisSpec};

/// Native source in a local composition. A raster has its own georeferenced
/// colors/alpha; vector paint is not interpreted as a raster style.
pub enum LocalSource<'a> {
    Vector { scene: &'a VectorScene, style: &'a Style },
    Mvt { scene: &'a MvtVectorScene, style: &'a Style },
    Raster(&'a LocalRaster),
    Postgis{snapshot:&'a PostgisSnapshot,style:&'a Style},
}
pub struct LocalCompositeLayer<'a> {
    pub source: LocalSource<'a>,
    pub opacity: f32,
    pub blend_mode: BlendMode,
}

/// Render a bounded local vector/raster composition using the same
/// straight-alpha blend operation as server PNG/WMS. GPU choice applies
/// to vector rasterization; GDAL warp and composition remain on CPU.
pub fn render_local_rgba(tile: Tile, layers: &[LocalCompositeLayer<'_>], mut backend: Backend<'_>) -> Result<Vec<u8>> {
    ensure!((1..=128).contains(&layers.len()), "SDK composition requires 1..128 layers");
    ensure!(Tile::new(tile.z,tile.x,tile.y)?==tile,"SDK expects ordinary XYZ tile");
    let mut dst=vec![0;(crate::tile::SIZE*crate::tile::SIZE*4) as usize];
    for layer in layers {
        ensure!(layer.opacity.is_finite() && (0. ..=1.).contains(&layer.opacity), "invalid layer opacity");
        let src=match &layer.source {
            LocalSource::Vector{scene,style}=>{
                let backend=match &mut backend {
                    Backend::Cpu=>Backend::Cpu,
                    Backend::Vulkan(device)=>Backend::Vulkan(&mut **device),
                    Backend::Cuda(device)=>Backend::Cuda(&mut **device),
                };
                scene.render_rgba(tile,style,backend)?
            }
            LocalSource::Mvt{scene,style}=>{
                let backend=match &mut backend {
                    Backend::Cpu=>Backend::Cpu,
                    Backend::Vulkan(device)=>Backend::Vulkan(&mut **device),
                    Backend::Cuda(device)=>Backend::Cuda(&mut **device),
                };
                scene.render_rgba(tile,style,backend)?
            }
            LocalSource::Raster(source)=>source.render_rgba(tile)?,
            LocalSource::Postgis{snapshot,style}=>{
                let backend=match &mut backend {
                    Backend::Cpu=>Backend::Cpu,
                    Backend::Vulkan(device)=>Backend::Vulkan(&mut **device),
                    Backend::Cuda(device)=>Backend::Cuda(&mut **device),
                };
                snapshot.render_rgba(tile,style,backend)?
            }
        };
        layer.blend_mode.rgba(&mut dst,&src,layer.opacity);
    }
    Ok(dst)
}
pub fn render_local_png(tile: Tile, layers: &[LocalCompositeLayer<'_>], backend: Backend<'_>) -> Result<Vec<u8>> {
    gpu::png(&render_local_rgba(tile,layers,backend)?)
}

/// Existing Rust local-vector convenience API; same compositor and paint order.
pub fn render_composite_rgba(tile: Tile, layers: &[CompositeLayer<'_>], backend: Backend<'_>) -> Result<Vec<u8>> {
    ensure!((1..=128).contains(&layers.len()), "SDK composition requires 1..128 layers");
    let layers=layers.iter().map(|l|LocalCompositeLayer{
        source:LocalSource::Vector{scene:l.scene,style:l.style}, opacity:l.opacity,blend_mode:l.blend_mode
    }).collect::<Vec<_>>();
    render_local_rgba(tile,&layers,backend)
}
pub fn render_composite_png(tile: Tile, layers: &[CompositeLayer<'_>], backend: Backend<'_>) -> Result<Vec<u8>> {
    gpu::png(&render_composite_rgba(tile,layers,backend)?)
}

#[cfg(test)]
mod native_asset_source_tests{
 #[test]fn saved_asset_paint_does_not_change_native_source_fields(){
    use super::*;
    let style:Style=serde_json::from_value(serde_json::json!({"generalize":false,"fill":[0.4,0.8,0.4,1],"width":0,"point":[0,0,0,0],"radius":0,"label":{"field":"name","placement":"polygon"}})).unwrap();
    let mut pattern=style.clone();
    pattern.pattern=Some(serde_json::from_value(serde_json::json!({"asset_id":"a".repeat(64),"size":16,"gap":9,"angle":0,"opacity":0.68})).unwrap());
    assert_eq!(mvt_native_requirements(&style).unwrap().direct,mvt_native_requirements(&pattern).unwrap().direct);
    assert!(mvt_required_fields(&pattern).is_err(),"asset paint is not ordinary public MVT paint");
    let mut marker=style.clone();marker.label=None;marker.point_asset=Some(serde_json::from_value(serde_json::json!({"asset_id":"b".repeat(64),"size":16,"anchor":"center"})).unwrap());
    assert!(mvt_native_requirements(&marker).is_ok());
    assert!(mvt_native_exact_point_overlay_supported(&marker));
    assert!(mvt_required_fields(&marker).is_err());
 }
}
