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
    fields:std::collections::BTreeMap<String,String>,
    scene:VectorScene,
}
pub use crate::data::mvt_decode::{MvtSourceTile,MvtLayerSpec,TegolaCacheTile,ValidatedMvtLayer,ValidatedMvtTile};
impl MvtVectorScene{
    pub fn from_tile(source:&MvtSourceTile,spec:&MvtLayerSpec)->Result<Self>{
        Ok(Self{anchor:source.anchor(),fields:spec.fields.clone(),scene:VectorScene::new(source.decode_layer(spec)?)?})
    }
    pub fn from_validated_layer(layer:ValidatedMvtLayer)->Result<Self>{
        Ok(Self{anchor:layer.anchor,fields:layer.spec.fields,scene:VectorScene::new(layer.json)?})
    }
    pub fn anchor(&self)->Tile{self.anchor}
    pub fn metadata(&self)->crate::geometry::SceneMetadata{self.scene.metadata()}
    fn validate_style(&self,style:&Style)->Result<()>{
        for field in mvt_required_fields(style)?{ensure!(self.fields.contains_key(&field),"MVT style references an unselected scalar field");}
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
    Ok(fields)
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
