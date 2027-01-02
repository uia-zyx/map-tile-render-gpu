pub use crate::aggregation::BuildingAggregation;
#[path = "polygon_fill.rs"]
mod polygon_fill;
pub use polygon_fill::PolygonFill;
use crate::aggregation::Grid as BuildingGrid;
use crate::civil_symbols::{self, Glyph};
pub use crate::declutter::PointDeclutter;
use crate::declutter::{self, PointCandidate, POINT_ICON_QUERY_PADDING, POINT_TEXT_QUERY_PADDING};
pub use crate::generalization::Generalization;
use crate::generalization::{metres_per_px, point_cell, simplify_line, simplify_polygon};
pub use crate::labels::LabelStyle;
use crate::labels::{self, Candidate, Placement, TextLayout, MAX_CANDIDATES};
use crate::marker::MarkerLayout;
pub use crate::marker::{PointAssetStyle, PointOutline};
use crate::pattern::PatternStyle;
use crate::shared_overlay::{SharedFeature, SHARED_QUERY_PADDING};
use crate::spatial_mask::{MaskOperator, MaskSource, SpatialMask, MAX_BUFFER_PX};
use crate::style_expr::{StyleExpressions,SymbolPass,FeatureFilter};
use crate::tile::{project, Tile, SIZE};
use anyhow::{bail,Context, Result};
use geojson::{GeoJson, Geometry, Value};
use rstar::{Envelope, RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
    pub inside_color: [u8; 4],
    pub mask_id: u32,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CasingStyle {
    pub color: [f32; 4],
    /// Total outer width, including the inner stroke.
    pub width: f64,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolShape {
    #[default]
    Circle,
    Square,
    Triangle,
    Diamond,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolAnchor {
    #[default]
    Center,
    Bottom,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SymbolStyle {
    pub shape: SymbolShape,
    pub anchor: SymbolAnchor,
    #[serde(skip_serializing_if="Vec::is_empty")]
    pub components: Vec<SymbolComponent>,
}
/// Ordered geometric marker components. Coordinates are CSS/render pixels
/// relative to the feature anchor; component color is independent of base paint.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolComponent {
    pub shape: SymbolShape,
    pub radius: f64,
    pub color: [f32;4],
    pub offset: [f64;2],
    pub angle: f64,
}
impl SymbolComponent {
    fn validate(&self)->Result<()> {
        anyhow::ensure!(self.radius.is_finite() && (1. ..=32.).contains(&self.radius)
            && self.color.iter().all(|n|n.is_finite() && (0. ..=1.).contains(n))
            && self.offset.iter().all(|n|n.is_finite() && (-32. ..=32.).contains(n))
            && self.angle.is_finite() && (0. ..=360.).contains(&self.angle),
            "invalid point component radius/color/offset/angle");
        Ok(())
    }
    fn center(&self,p:[f64;2],anchor:SymbolAnchor)->[f64;2] {
        [p[0]+self.offset[0],p[1]+self.offset[1]-if matches!(anchor,SymbolAnchor::Bottom){self.radius}else{0.}]
    }
    fn extent(&self)->f64 {
        // Circumscribed radius encloses rotated square/triangle corners.
        if matches!(self.shape,SymbolShape::Square|SymbolShape::Triangle){self.radius*std::f64::consts::SQRT_2}else{self.radius}
    }
}
impl SymbolStyle {
    fn stack_bounds(&self,p:[f64;2])->Option<AABB<[f64;2]>> {
        let mut lo=[f64::INFINITY;2];let mut hi=[f64::NEG_INFINITY;2];
        for component in self.components.iter().filter(|v|v.color[3]>0.) {
            let c=component.center(p,self.anchor);let r=component.extent();
            for i in 0..2 {lo[i]=lo[i].min(c[i]-r);hi[i]=hi[i].max(c[i]+r);}
        }
        lo[0].is_finite().then(||AABB::from_corners(lo,hi))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HatchStyle {
    pub color: [f32; 4],
    pub spacing: f64,
    pub width: f64,
    /// Clockwise line angle relative to the horizontal in screen coordinates.
    pub angle: f64,
}
/// Conversion for map print styling, not geographic ground scale.
pub fn mm_to_px(mm: f64, dpi: f64) -> Result<f64> {
    if !mm.is_finite()
        || !(0.0..=100.).contains(&mm)
        || !dpi.is_finite()
        || !(48.0..=1200.).contains(&dpi)
    {
        bail!("invalid physical style size or DPI");
    }
    Ok(mm * dpi / 25.4)
}
/// Per-feature scale selection by an exact attribute; unknown values use the
/// declared fallback. This is independent of geometry simplification.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureZoom {
    pub field: String,
    pub default_range: [u8; 2],
    pub categories: BTreeMap<String, [u8; 2]>,
}
impl FeatureZoom {
    fn validate(&self) -> Result<()> {
        let field = |s: &str| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
        let range = |r: [u8; 2]| r[0] <= r[1] && r[1] <= 22;
        if !field(&self.field)
            || self.categories.len() > 64
            || !range(self.default_range)
            || self.categories.iter().any(|(k, r)| !field(k) || !range(*r))
        {
            bail!("invalid feature zoom ranges");
        }
        Ok(())
    }
    /// Optional SQL pushdown for the normalized textual category column.
    /// The renderer retains the same check for all local and remote data.
    pub fn category_selection(&self, z: u8) -> Option<(bool, Vec<String>)> {
        if self.field != "category" {
            return None;
        }
        let active = |r: [u8; 2]| (r[0]..=r[1]).contains(&z);
        let default = active(self.default_range);
        Some((
            default,
            self.categories
                .iter()
                .filter(|(_, r)| active(**r) != default)
                .map(|(k, _)| k.clone())
                .collect(),
        ))
    }
    fn visible(&self, props: &geojson::JsonObject, z: u8) -> bool {
        let r = feature_property(props, &self.field)
            .and_then(|v| v.as_str())
            .and_then(|v| self.categories.get(v))
            .copied()
            .unwrap_or(self.default_range);
        (r[0]..=r[1]).contains(&z)
    }
}
/// Portable line controls, with zoom stops interpreted as width multipliers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineCap {
    Butt,
    #[default]
    Round,
    Square,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineJoin {
    Bevel,
    #[default]
    Round,
    Miter,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LineOptions {
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    pub width_stops: Vec<[f64; 2]>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub dash_pattern: Option<DashPattern>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DashPattern {
    /// Alternating on/off lengths, even count so period is unambiguous.
    pub segments: Vec<f64>,
    /// Positive phase advances the sequence at the start of the source path.
    pub offset: f64,
}
impl DashPattern {
    fn validate(&self)->Result<()> {
        anyhow::ensure!((2..=8).contains(&self.segments.len()) && self.segments.len()%2==0
            && self.segments.iter().all(|n|n.is_finite() && (0.5..=256.).contains(n))
            && self.offset.is_finite() && (-2048. ..=2048.).contains(&self.offset),
            "dash sequence requires 2..8 even lengths of 0.5..256 px and offset +/-2048 px");
        Ok(())
    }
}
impl Default for LineOptions {
    fn default() -> Self {
        Self {
            cap: LineCap::Round,
            join: LineJoin::Round,
            miter_limit: 2.,
            width_stops: vec![],
            dash_pattern: None,
        }
    }
}
impl LineOptions {
    fn validate(&self) -> Result<()> {
        if let Some(dash)=&self.dash_pattern{dash.validate()?;}
        if !self.miter_limit.is_finite()
            || !(1. ..=4.).contains(&self.miter_limit)
            || self.width_stops.len() > 12
            || self.width_stops.iter().any(|r| {
                !r[0].is_finite()
                    || r[0].fract() != 0.
                    || !(0. ..=22.).contains(&r[0])
                    || !r[1].is_finite()
                    || !(0.25..=2.).contains(&r[1])
            })
            || self.width_stops.windows(2).any(|w| w[0][0] >= w[1][0])
        {
            bail!("invalid line options or nonascending zoom stops");
        }
        Ok(())
    }
    fn factor(&self, z: u8) -> f64 {
        let z = f64::from(z);
        let Some(first) = self.width_stops.first() else {
            return 1.;
        };
        if z <= first[0] {
            return first[1];
        }
        for w in self.width_stops.windows(2) {
            if z <= w[1][0] {
                return w[0][1] + (w[1][1] - w[0][1]) * (z - w[0][0]) / (w[1][0] - w[0][0]);
            }
        }
        self.width_stops.last().map_or(1., |r| r[1])
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoadOptions {
    pub max_width_px: f64,
    pub width_from_tags: bool,
    pub arrows_min_zoom: Option<u8>,
    pub bridge_extra_px: f64,
}
impl Default for RoadOptions {
    fn default() -> Self {
        Self {
            max_width_px: 7.,
            width_from_tags: true,
            arrows_min_zoom: Some(18),
            bridge_extra_px: 0.8,
        }
    }
}
impl RoadOptions {
    fn validate(&self) -> Result<()> {
        if !self.max_width_px.is_finite()
            || !(0.5..=18.).contains(&self.max_width_px)
            || !self.bridge_extra_px.is_finite()
            || !(0. ..=3.).contains(&self.bridge_extra_px)
            || self.arrows_min_zoom.is_some_and(|z| z > 22)
        {
            bail!("invalid road options");
        }
        Ok(())
    }
}
/// Categorical polygon fill, with the layer's normal fill as fallback.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureFill {
    pub field: String,
    pub categories: BTreeMap<String, [f32; 4]>,
}
impl FeatureFill {
    fn validate(&self) -> Result<()> {
        let key = |s: &str| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
        if !key(&self.field)
            || self.categories.len() > 64
            || self.categories.iter().any(|(k, c)| {
                !key(k) || c.iter().any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
            })
        {
            bail!("invalid categorical polygon fill");
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    /// Optional independent 3D scene paint; 2D drawing ignores this field.
    #[serde(skip_serializing_if="Option::is_none")]
    pub scene3d: Option<super::oblique_scene::SceneStyle>,
    pub fill: [f32; 4],
    #[serde(default,skip_serializing_if = "Option::is_none")]
    pub polygon_fills: Option<Vec<PolygonFill>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expressions: Option<StyleExpressions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature_filter: Option<FeatureFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol_passes: Option<Vec<SymbolPass>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature_fill: Option<FeatureFill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spatial_mask: Option<SpatialMask>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point_outline: Option<PointOutline>,
    pub stroke: [f32; 4],
    pub width: f64,
    pub point: [f32; 4],
    pub radius: f64,
    pub generalize: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generalization: Option<Generalization>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature_zoom: Option<FeatureZoom>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub road_attributes: bool,
    /// Opt in to the same explicit transport grade ordering without road
    /// class/width/tag paint overrides. Line-only scenes and saved paint.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub line_grade: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_options: Option<LineOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub road_options: Option<RoadOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point_declutter: Option<PointDeclutter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub building_aggregation: Option<BuildingAggregation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<LabelStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub casing: Option<CasingStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<SymbolStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hatch: Option<HatchStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<PatternStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point_asset: Option<PointAssetStyle>,
    /// Automatic repository-owned civil signs by categorical point attributes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub civil_symbols: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub civil_symbols_monochrome: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub civil_symbols_fallback: bool,
    /// Original compact historical-inspired marks, exact actual OSM tags only.
    #[serde(skip_serializing_if="std::ops::Not::not")]
    pub civil_symbols_historical: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            scene3d: None,
            fill: [0.18, 0.55, 0.39, 0.85],
            polygon_fills: None,
            expressions: None,
            feature_filter: None,
            symbol_passes: None,
            feature_fill: None,
            spatial_mask: None,
            point_outline: None,
            stroke: [0.10, 0.27, 0.21, 1.],
            width: 1.6,
            point: [0.95, 0.58, 0.20, 1.],
            radius: 5.,
            generalize: true,
            generalization: None,
            feature_zoom: None,
            road_attributes: false,
            line_grade: false,
            line_options: None,
            road_options: None,
            point_declutter: None,
            building_aggregation: None,
            label: None,
            dash: None,
            casing: None,
            symbol: None,
            hatch: None,
            pattern: None,
            point_asset: None,
            civil_symbols: false,
            civil_symbols_monochrome: false,
            civil_symbols_fallback: false,
            civil_symbols_historical: false,
        }
    }
}
/// Small, owned per-feature paint values; never clone the expression tree,
/// feature attributes or labels for an individual geometry.
#[derive(Clone, Copy, Debug)]
pub struct ResolvedGeometry {
    pub fill: [f32;4],
    pub stroke: [f32;4],
    pub point: [f32;4],
    pub width: f64,
    pub radius: f64,
    pub point_outline_color: Option<[f32;4]>,
}
impl ResolvedGeometry {
    pub fn point_visible(&self) -> bool { self.radius > 0. && self.point[3] > 0. }
    pub fn outline_extent(&self, style:&Style) -> f64 {
        if self.point_outline_color.is_some_and(|c|c[3]>0.) {
            style.point_outline.as_ref().map_or(0.,|o|o.width)
        } else {0.}
    }
}
impl Style {
    fn base_geometry(&self) -> ResolvedGeometry {
        ResolvedGeometry{fill:self.fill,stroke:self.stroke,point:self.point,width:self.width,
            radius:self.radius,point_outline_color:self.point_outline.as_ref().map(|o|o.color)}
    }
    /// Pure geometry paint resolution, independent of tile traversal or data
    /// acquisition. Expression opacity deliberately excludes label text.
    pub fn resolved_for_properties(&self, props:&geojson::JsonObject, z:u8) -> ResolvedGeometry {
        let mut v=self.base_geometry();
        if let Some(r)=&self.feature_fill {
            v.fill=feature_property(props,&r.field).and_then(|v|v.as_str())
                .and_then(|key|r.categories.get(key)).copied().unwrap_or(v.fill);
        }
        let Some(e)=&self.expressions else {return v};
        if let Some(x)=&e.fill {v.fill=x.evaluate(props,z);}
        if let Some(x)=&e.stroke {v.stroke=x.evaluate(props,z);}
        if let Some(x)=&e.point {v.point=x.evaluate(props,z);}
        if let Some(x)=&e.width {v.width=x.evaluate(props,z);}
        if let Some(x)=&e.radius {v.radius=x.evaluate(props,z);}
        if let Some(x)=&e.opacity {
            let opacity=x.evaluate(props,z) as f32;
            v.fill[3]*=opacity;v.stroke[3]*=opacity;v.point[3]*=opacity;
            if let Some(c)=&mut v.point_outline_color {c[3]*=opacity;}
        }
        v
    }
    fn maximum_radius(&self) -> f64 {
        self.expressions.as_ref().and_then(|e|e.radius.as_ref())
            .map_or(self.radius,|e|self.radius.max(e.max_output(|v|v)))
    }
    fn maximum_width(&self) -> f64 {
        let width=self.expressions.as_ref().and_then(|e|e.width.as_ref())
            .map_or(self.width,|e|self.width.max(e.max_output(|v|v)));
        self.symbol_passes.as_ref().map_or(width,|p|p.iter().map(|r|r.width).fold(width,f64::max))
    }
    fn point_stack(&self)->Option<&SymbolStyle> {
        self.symbol.as_ref().filter(|s|!s.components.is_empty())
    }
    fn has_dash(&self)->bool {
        self.dash.is_some() || self.line_options.as_ref().is_some_and(|o|o.dash_pattern.is_some())
    }
    pub(crate) fn may_draw_points(&self) -> bool {
        if let Some(stack)=self.point_stack(){return stack.stack_bounds([0.,0.]).is_some();}
        let Some(e)=&self.expressions else {return self.radius>0. && self.point[3]>0.};
        let radius=e.radius.as_ref().map_or(self.radius,|v|v.max_output(|v|v));
        let color=e.point.as_ref().map_or(f64::from(self.point[3]),|v|v.max_output(|c|f64::from(c[3])));
        let opacity=e.opacity.as_ref().map_or(1.,|v|v.max_output(|v|v));
        radius>0. && color>0. && opacity>0.
    }
    /// Shared composition paints point symbols above the geometry base pass.
    /// Remove their expressions too, so no expression may resurrect a point.
    pub fn clear_point_expressions(&mut self) {
        if let Some(symbol)=&mut self.symbol{symbol.components.clear();}
        if let Some(e)=&mut self.expressions {
            e.point=None;
            e.radius=None;
            if e.is_empty(){self.expressions=None;}
        }
    }
    pub fn validate(&self) -> Result<()> {
        if let Some(scene)=&self.scene3d{scene.validate()?;}
        for c in self.fill.into_iter().chain(self.stroke).chain(self.point) {
            if !c.is_finite() || !(0.0..=1.0).contains(&c) {
                bail!("RGBA components must be in [0,1]")
            }
        }
        if !self.width.is_finite()
            || !(0.0..=64.0).contains(&self.width)
            || !self.radius.is_finite()
            || !(0.0..=64.0).contains(&self.radius)
        {
            bail!("style widths/radii must be 0..64 px")
        }
        if let Some(filter)=&self.feature_filter {filter.validate()?;}
        if let Some(fills)=&self.polygon_fills {
            anyhow::ensure!((1..=polygon_fill::MAX_POLYGON_FILLS).contains(&fills.len()),"polygon fills require 1..4 ordered components");
            for fill in fills {fill.validate()?;}
            anyhow::ensure!(self.expressions.is_none() && self.symbol_passes.is_none()
                && self.feature_fill.is_none() && self.spatial_mask.is_none()
                && self.pattern.is_none() && self.hatch.is_none() && self.building_aggregation.is_none()
                && !self.generalization.as_ref().is_some_and(|g|g.aggregate_buildings),
                "polygon fill stack cannot be combined with expressions, symbol passes, categorical/image/base hatch fills, masks or aggregation");
        }
        if let Some(passes)=&self.symbol_passes {
            anyhow::ensure!((1..=8).contains(&passes.len()),"symbol passes require 1..8 ordered rules");
            for pass in passes {pass.validate()?;}
            anyhow::ensure!(serde_json::to_vec(passes)?.len()<=12*1024,"symbol pass document exceeds 12 KiB");
            anyhow::ensure!(self.expressions.is_none() && self.feature_fill.is_none()
                && self.spatial_mask.is_none() && self.pattern.is_none() && self.point_asset.is_none()
                && self.hatch.is_none() && self.casing.is_none()
                && self.line_options.is_none() && self.road_options.is_none() && !self.road_attributes
                && !self.civil_symbols && self.point_outline.is_none() && self.point_declutter.is_none()
                && self.symbol.is_none() && self.building_aggregation.is_none()
                && !self.generalization.as_ref().is_some_and(|g|g.aggregate_buildings),
                "symbol passes require plain line/polygon paint; advanced paint, masks and aggregation are incompatible");
        }
        if let Some(e)=&self.expressions {
            e.validate()?;
            anyhow::ensure!(
                self.feature_fill.is_none() && self.spatial_mask.is_none()
                && self.pattern.is_none() && self.point_asset.is_none()
                && self.hatch.is_none() && self.casing.is_none()
                && self.line_options.is_none() && self.road_options.is_none()
                && !self.road_attributes && !self.civil_symbols
                && self.building_aggregation.is_none()
                && !self.generalization.as_ref().is_some_and(|g|g.aggregate_buildings),
                "style expressions cannot be combined with advanced paint, masks, aggregation or automatic symbol rules"
            );
        }
        if let Some(mask) = &self.spatial_mask {
            mask.validate()?;
            anyhow::ensure!(
                self.pattern.is_none(),
                "spatial masks and image patterns are mutually exclusive"
            );
        }
        if let Some(r) = &self.feature_fill {
            r.validate()?;
            anyhow::ensure!(
                self.pattern.is_none(),
                "categorical fill and pattern are mutually exclusive"
            );
        }
        if let Some(o) = &self.point_outline {
            o.validate()?;
        }
        if let Some(stack)=self.point_stack(){
            anyhow::ensure!(stack.components.len()<=8,"point stack supports up to eight components");
            for component in &stack.components{component.validate()?;}
            anyhow::ensure!(self.expressions.is_none() && self.point_asset.is_none()
                && !self.civil_symbols && self.point_outline.is_none(),
                "point stacks are independent of base paint and incompatible with expressions/image/automatic markers/base outline");
        }
        if let Some(options) = &self.line_options {
            options.validate()?;
            anyhow::ensure!(options.dash_pattern.is_none() || (self.dash.is_none() && !self.road_attributes),
                "dash sequence is incompatible with legacy dash and road-attribute painting");
        }
        if let Some(options) = &self.road_options {
            options.validate()?;
        }
        if let Some(rules) = &self.feature_zoom {
            rules.validate()?;
        }
        if let Some(rules) = &self.building_aggregation {
            rules.validate()?;
        }
        if let Some(rules) = &self.point_declutter {
            rules.validate()?;
        }
        if let Some(rules) = &self.generalization {
            rules.validate()?;
        }
        if let Some(label) = &self.label {
            label.validate()?;
        }
        if self.dash.is_some_and(|d| {
            d.into_iter()
                .any(|v| !v.is_finite() || !(0.5..=256.).contains(&v))
        }) {
            bail!("dash on/off lengths must be 0.5..256 px");
        }
        let rgba_ok = |c: [f32; 4]| {
            c.into_iter()
                .all(|v| v.is_finite() && (0.0..=1.0).contains(&v))
        };
        if self.casing.as_ref().is_some_and(|c| {
            !rgba_ok(c.color) || !c.width.is_finite() || !(self.width..=64.).contains(&c.width)
        }) {
            bail!("casing width must include inner stroke and be <=64 px; RGBA must be valid");
        }
        if self.hatch.as_ref().is_some_and(|h| {
            !rgba_ok(h.color)
                || !h.spacing.is_finite()
                || !(2.0..=64.).contains(&h.spacing)
                || !h.width.is_finite()
                || !(0.5..=8.).contains(&h.width)
                || h.width > h.spacing
                || !h.angle.is_finite()
                || !(0.0..=180.).contains(&h.angle)
        }) {
            bail!("invalid hatch spacing, width, angle or RGBA");
        }
        anyhow::ensure!(!self.civil_symbols_historical || (self.civil_symbols && self.civil_symbols_monochrome && !self.civil_symbols_fallback), "historical point marks require automatic monochrome signs with no fallback");
        if self.civil_symbols && self.point_asset.is_some() {
            bail!("civil symbols and a single point asset are mutually exclusive");
        }
        if let Some(marker) = &self.point_asset {
            marker.validate()?;
        }
        if let Some(pattern) = &self.pattern {
            pattern.validate()?;
        }
        Ok(())
    }
    /// Initial geometry-only MVT profile. Anything with server-only visibility,
    /// symbol selection, masking or nonportable painting stays on PNG.
    pub fn mvt_supported(&self, min_zoom: u8) -> bool {
        let gated = self.generalize
            && self
                .generalization
                .as_ref()
                .map_or(min_zoom <= 13 && self.fill[3] > 0., |g| {
                    min_zoom <= g.max_zoom && (g.aggregate_buildings || g.point_cell_px > 0.)
                });
        !gated
            && self.expressions.is_none()
            && self.symbol_passes.is_none()
            && self.polygon_fills.is_none()
            && self.spatial_mask.is_none()
            && self.feature_fill.is_none()
            && self.point_outline.is_none()
            && !self.road_attributes
            && !self.line_grade
            && self.line_options.is_none()
            && self.road_options.is_none()
            && self.point_declutter.is_none()
            && self.building_aggregation.is_none()
            && self.label.is_none()
            && !self.has_dash()
            && self.casing.is_none()
            && self.symbol.is_none()
            && self.hatch.is_none()
            && self.pattern.is_none()
            && self.point_asset.is_none()
            && !self.civil_symbols
    }
    fn outline_extent(&self) -> f64 {
        self.point_outline.as_ref().map_or(0., PointOutline::extent)
    }
    fn item_fill_category<'a>(&self, item: &'a Item) -> Option<&'a str> {
        let rule = self.feature_fill.as_ref()?;
        let key = feature_property(&item.properties, &rule.field)?.as_str()?;
        rule.categories.contains_key(key).then_some(key)
    }
    fn item_fill(&self, item: &Item) -> [f32; 4] {
        self.feature_fill
            .as_ref()
            .and_then(|f| self.item_fill_category(item).and_then(|v| f.categories.get(v)))
            .copied()
            .unwrap_or(self.fill)
    }
    fn geometry_padding(&self) -> f64 {
        let extent = if self
            .symbol
            .as_ref()
            .is_some_and(|s| matches!(s.anchor, SymbolAnchor::Bottom))
        {
            self.maximum_radius() * 2.
        } else {
            self.maximum_radius()
        };
        let extent = self.point_stack().and_then(|v|v.stack_bounds([0.,0.]))
            .map_or(extent,|b|b.lower().into_iter().chain(b.upper()).map(f64::abs).fold(extent,f64::max));
        let extent = self
            .point_asset
            .as_ref()
            .map_or(extent, |m| m.query_extent());
        let extent = if self.civil_symbols {
            extent.max(civil_symbols::MAX_EXTENT)
        } else {
            extent
        };
        let extent = if self.road_attributes {
            extent.max(48.)
        } else {
            extent
        };
        // All potential candidates in a world-grid cell must be fetched even
        // when they are outside the visible symbol radius of this tile.
        let thinning = if self.generalize {
            self.generalization.as_ref().map_or(0., |r| r.point_cell_px)
        } else {
            0.
        };
        let (factor, miter) = self.line_options.as_ref().map_or((1., 1.), |o| {
            (
                o.width_stops.iter().map(|r| r[1]).fold(1., f64::max),
                if o.join == LineJoin::Miter {
                    o.miter_limit
                } else {
                    1.5
                },
            )
        });
        let stroke =
            (self.casing.as_ref().map_or(self.maximum_width(), |c| c.width) * factor).min(64.) / 2. * miter;
        (extent + self.outline_extent()).max(stroke)
            + 6.
            + thinning
            + self
                .building_aggregation
                .as_ref()
                .filter(|_| self.generalize)
                .map_or(0., |r| r.halo(self.width))
    }
    /// Source-query halo must match the renderer's label collision neighborhood.
    pub fn query_padding(&self) -> f64 {
        let base = if let Some(label)=&self.label {
            label.source_padding().max(self.geometry_padding())
        } else {
            self.geometry_padding()
        };
        if self.point_declutter.is_some() || self.civil_symbols {
            base.max(POINT_TEXT_QUERY_PADDING)
        } else {
            base
        }
    }
    pub fn query_padding_for_zoom(&self, z: u8) -> f64 {
        let label=self.label.as_ref().filter(|s|s.active(z));
        let text = label.is_some();
        let base = if let Some(label)=label {
            label.source_padding().max(self.geometry_padding())
        } else {
            self.geometry_padding()
        };
        if self.declutter(z).is_some() {
            base.max(if text {
                POINT_TEXT_QUERY_PADDING
            } else {
                if self.point_asset.is_some() || self.civil_symbols {
                    512.
                } else {
                    POINT_ICON_QUERY_PADDING
                }
            })
        } else {
            base
        }
    }
    fn styled_at_zoom(&self, z: u8) -> Self {
        let mut s = self.clone();
        if let Some(o) = &self.line_options {
            let f = o.factor(z);
            s.width = (s.width * f).min(64.);
            if let Some(c) = &mut s.casing {
                c.width = (c.width * f).min(64.);
            }
        }
        s
    }
    fn inspection_point_supported(&self,z:u8,shared:bool)->bool{
        !shared && self.declutter(z).is_none() && self.point_asset.is_none() && self.symbol.is_none()
            && self.rules(z).is_none_or(|r|r.point_cell_px<=0.) && self.point_outline.is_none()
    }
    /// Whether this style has any geometry supported by source hit-testing at
    /// this zoom. An unknown source geometry type stays conservative; actual
    /// feature visibility is checked while inspecting the indexed geometry.
    pub fn inspection_possible(&self,z:u8,metadata:Option<SceneMetadata>,shared:bool)->bool{
        if self.spatial_mask.is_some()||self.symbol_passes.is_some()||self.polygon_fills.is_some()||self.aggregate(z).is_some(){return false;}
        let s=self.styled_at_zoom(z);
        if s.expressions.is_some(){
            return (metadata.is_none_or(|m|m.point_parts>0)&&s.inspection_point_supported(z,shared)&&s.may_draw_points())
                ||metadata.is_none_or(|m|m.line_parts>0||m.polygon_parts>0);
        }
        let stroke=s.width>0.&&s.stroke[3]>0.||s.casing.as_ref().is_some_and(|c|c.width>0.&&c.color[3]>0.);
        let fill=s.fill[3]>0.||s.feature_fill.as_ref().is_some_and(|f|f.categories.values().any(|c|c[3]>0.))||s.pattern.is_some()||s.hatch.as_ref().is_some_and(|h|h.color[3]>0.);
        (metadata.is_none_or(|m|m.point_parts>0)&&s.inspection_point_supported(z,shared)&&s.radius>0.&&s.point[3]>0.)
         ||(metadata.is_none_or(|m|m.line_parts>0)&&stroke)
         ||(metadata.is_none_or(|m|m.polygon_parts>0)&&(fill||stroke))
    }
    fn aggregate(&self, z: u8) -> Option<&BuildingAggregation> {
        self.building_aggregation.as_ref().filter(|r| {
            self.generalize
                && self.expressions.is_none()
                && self.feature_fill.as_ref().is_none_or(|f| {
                    r.separate_feature_fill && f.categories.len() <= 8
                })
                && self.spatial_mask.is_none()
                && self.pattern.is_none()
                && self.fill[3] > 0.
                && self.hatch.is_none()
                && self.casing.is_none()
                && !self.has_dash()
                && r.active(z)
        })
    }
    fn declutter(&self, z: u8) -> Option<&PointDeclutter> {
        static CIVIL_DEFAULT: PointDeclutter = PointDeclutter {
            priority_field: None,
            buffer_px: 4.,
            min_zoom: 0,
            max_zoom: 22,
        };
        self.point_declutter
            .as_ref()
            .filter(|r| r.active(z))
            .or(self.civil_symbols.then_some(&CIVIL_DEFAULT))
    }
    fn rules(&self, z: u8) -> Option<&Generalization> {
        self.generalization
            .as_ref()
            .filter(|r| self.generalize && z <= r.max_zoom)
    }
    fn line_tolerance(&self, z: u8) -> f64 {
        if !self.generalize || self.has_dash() {
            return 0.;
        }
        match &self.generalization {
            None => {
                if self.casing.is_none() {
                    0.5
                } else {
                    0.
                }
            }
            Some(r) if z <= r.max_zoom => r.line_tolerance_px,
            _ => 0.,
        }
    }
}
#[derive(Clone, Debug)]
enum Shape {
    Point([f64; 2]),
    Line(Vec<[f64; 2]>),
    Polygon {
        rings: Vec<Vec<[f64; 2]>>,
        tri: Vec<[f64; 2]>,
    },
}
#[derive(Clone, Debug)]
struct Item {
    order: usize,
    building: bool,
    shape: Shape,
    bounds: AABB<[f64; 2]>,
    properties: Arc<geojson::JsonObject>,
    stable_key: u64,
    polygon_anchor: Option<[f64; 2]>,
    native_measure:Option<Arc<crate::mvt_decode::NativeLineMeasure>>,
}
// Exact keys win; nested JSONB thematic fields can be used without flattening.
fn agent_column_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 63
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c==b'_')
}
pub(crate) fn feature_property<'a>(
    props: &'a geojson::JsonObject,
    field: &str,
) -> Option<&'a serde_json::Value> {
    if let Some(value) = props.get(field) {
        return Some(value);
    }
    let mut keys = field.split('.');
    let mut value = props.get(keys.next()?)?;
    for (depth, key) in keys.enumerate() {
        if depth >= 3 || key.is_empty() {
            return None;
        }
        value = value.as_object()?.get(key)?;
    }
    Some(value)
}
fn building_tag_value<'a>(props:&'a geojson::JsonObject,key:&str)->Option<&'a serde_json::Value>{
    feature_property(props,key).or_else(||props.get("tags").and_then(|v|v.get(key)))
}
fn positive_building_tag(v:Option<&serde_json::Value>)->bool{match v{
    Some(serde_json::Value::Bool(b))=>*b,
    Some(serde_json::Value::String(s))=>!s.trim().is_empty()&&!["no","false","0"].iter().any(|v|s.trim().eq_ignore_ascii_case(v)),
    _=>false,
}}
fn is_building_part(props:&geojson::JsonObject)->bool{positive_building_tag(building_tag_value(props,"building:part"))}
/// Before retaining a streamed original building source, prove that all of
/// its polygon components cannot contribute to this measured terrain/camera
/// or light projection. Preserve complete part geometries even when
/// offscreen: they participate in existing compound-parent coverage proofs.
/// Unknown bounds, geometry collections and absent terrain are retained.
pub fn oblique_building_may_contribute(feature:&geojson::Feature,terrain:&super::oblique_terrain::TerrainGrid)->bool{
    use super::{oblique_raster as r,oblique_terrain::Contribution};
    if !terrain.has_visibility()||feature.properties.as_ref().is_some_and(is_building_part){return true}
    let Some(geometry)=&feature.geometry else{return true};
    let mut bounds=[f64::INFINITY,f64::INFINITY,f64::NEG_INFINITY,f64::NEG_INFINITY];
    let mut visit=|p:&Vec<f64>|->Result<()>{
        let p=crate::tile::project(p)?;
        bounds[0]=bounds[0].min(p[0]);bounds[1]=bounds[1].min(p[1]);bounds[2]=bounds[2].max(p[0]);bounds[3]=bounds[3].max(p[1]);Ok(())
    };
    let valid=match &geometry.value{
        Value::Polygon(rings)=>rings.iter().flatten().try_for_each(&mut visit),
        Value::MultiPolygon(polygons)=>polygons.iter().flatten().flatten().try_for_each(&mut visit),
        _=>return true
    };
    if valid.is_err()||bounds.iter().any(|p|!p.is_finite()){return true}
    // Identical DEM visibility envelope to the downstream per-feature test,
    // with an intentionally larger maximum for every possible building
    // component (actual source height/fallback is capped at MAX_HEIGHT_M).
    // No footprint is changed. The whole feature is retained whenever
    // there is any uncertainty or possible receiver/shadow contribution.
    let Some(z)=terrain.height_bounds(bounds) else{return true};
    let h=r::mercator_height(r::MAX_HEIGHT_M,bounds[1].abs().max(bounds[3].abs()));
    terrain.contribution(bounds,[z[0],z[1]+h])!=Contribution::Outside
}
fn numeric_property(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|v| v.is_finite())
}
impl Item {
    fn visible_at(&self, style: &Style, z: u8) -> bool {
        if style.feature_filter.as_ref().is_some_and(|f|!f.matches(&self.properties,z)){return false;}
        if style
            .feature_zoom
            .as_ref()
            .is_some_and(|r| !r.visible(&self.properties, z))
        {
            return false;
        }
        let Some(rules) = style.rules(z) else {
            return true;
        };
        let lo = self.bounds.lower();
        let hi = self.bounds.upper();
        let m = metres_per_px(z);
        let w = (hi[0] - lo[0]) / m;
        let h = (hi[1] - lo[1]) / m;
        match &self.shape {
            Shape::Point(_) => true,
            Shape::Line(_) => w.hypot(h) >= rules.min_line_extent_px,
            Shape::Polygon { .. } => style.pattern.is_some() || w * h >= rules.min_polygon_bbox_px2,
        }
    }
}
impl RTreeObject for Item {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SceneMetadata {
    pub geometry_type: &'static str,
    /// Number of source feature records with a non-null geometry (not decomposed multipart counts).
    pub feature_count: usize,
    pub point_parts: usize,
    pub line_parts: usize,
    pub polygon_parts: usize,
}
#[derive(Clone, Debug, Serialize)]
pub struct DeclaredContourMetadata {
    pub interval_m: f64,
    pub vertical_datum: Option<String>,
}
pub struct Scene {
    tree: RTree<Item>,
    metadata: SceneMetadata,
    _large_source_budget:Option<Arc<crate::sources::LargeTileBudget>>,
    native_measured:bool,
    auto_volume:bool,
}
/// Only caller-approved scalar fields; no IDs, nested tag dictionaries,
/// foreign members or arbitrary raw source properties.
fn inspection_feature(item:&Item, columns:&[String])->geojson::Feature {
    let properties=columns.iter().filter_map(|name|item.properties.get(name).and_then(|v|match v {
        serde_json::Value::String(s)=>Some(serde_json::Value::String(s.chars().take(256).collect())),
        serde_json::Value::Number(_) | serde_json::Value::Bool(_) | serde_json::Value::Null=>Some(v.clone()),_=>None
    }).map(|v|(name.clone(),v))).collect();
    let count=match &item.shape{Shape::Point(_)=>1,Shape::Line(l)=>l.len(),Shape::Polygon{rings,..}=>rings.iter().map(Vec::len).sum()};
    let ll=|p:&[f64;2]|crate::tile::unproject(*p).to_vec();
    let geometry=(count<=1024).then(||Geometry::new(match &item.shape{Shape::Point(p)=>Value::Point(ll(p)),Shape::Line(p)=>Value::LineString(p.iter().map(ll).collect()),Shape::Polygon{rings,..}=>Value::Polygon(rings.iter().map(|r|r.iter().map(ll).collect()).collect())}));
    geojson::Feature{bbox:None,geometry,id:None,properties:Some(properties),foreign_members:None}
}
#[cfg(test)]
mod inspector_geometry_tests {
 use super::*;
 #[test]
 fn geometry_hit_holes_features_and_scalar_allowlist(){
  let input=serde_json::json!({"type":"FeatureCollection","features":[
   {"type":"Feature","id":"private","properties":{"name":"area","category":"visible","secret":"never","nested":{"password":"never"}},"geometry":{"type":"Polygon","coordinates":[[[-1.,-1.],[1.,-1.],[1.,1.],[-1.,1.],[-1.,-1.]],[[0.2,0.2],[0.8,0.2],[0.8,0.8],[0.2,0.8],[0.2,0.2]]]}},
   {"type":"Feature","properties":{"name":"hidden","category":"hide"},"geometry":{"type":"Point","coordinates":[0.,0.]}},
   {"type":"Feature","properties":{"name":"point"},"geometry":{"type":"Point","coordinates":[0.,0.]}}
  ]});
  let scene=Scene::new(input.to_string().parse().unwrap()).unwrap();let style:Style=serde_json::from_value(serde_json::json!({"width":0,"generalize":false,"feature_zoom":{"field":"category","default_range":[0,22],"categories":{"hide":[0,0]}}})).unwrap();
  let columns=vec!["name".to_owned(),"nested".to_owned()];let hits=scene.inspect_at(&style,12,[0.,0.],[20.,20.],0.,&columns,10,false).unwrap();assert_eq!(hits.len(),2);let raw=serde_json::to_string(&hits).unwrap();assert!(raw.contains("area")&&raw.contains("point"));assert!(!raw.contains("hidden")&&!raw.contains("secret")&&!raw.contains("private")&&!raw.contains("nested"));
  let hole=project(&[0.5,0.5]).unwrap();assert!(scene.inspect_at(&style,12,hole,[20.,20.],0.,&columns,10,false).unwrap().is_empty());
  assert_eq!(scene.inspect_at(&style,12,[0.,0.],[20.,20.],0.,&columns,10,true).unwrap().len(),1);
  let (page,more)=scene.inspect_page(&columns,1,1).unwrap();assert_eq!(page.len(),1);assert!(more);
 }
 #[test]
 fn expression_inspection_resolves_hidden_geometry_and_dynamic_paint(){
  let input=serde_json::json!({"type":"FeatureCollection","features":[
   {"type":"Feature","properties":{"name":"Visible","kind":"show"},"geometry":{"type":"Point","coordinates":[0.,0.]}},
   {"type":"Feature","properties":{"name":"Hidden","kind":"hide"},"geometry":{"type":"Point","coordinates":[0.,0.]}},
   {"type":"Feature","properties":{"name":"Hidden area","kind":"hide"},"geometry":{"type":"Polygon","coordinates":[[[-1.,-1.],[1.,-1.],[1.,1.],[-1.,1.],[-1.,-1.]]]}}
  ]});
  let scene=Scene::new(input.to_string().parse().unwrap()).unwrap();
  let style:Style=serde_json::from_value(serde_json::json!({"radius":0,"point":[0,0,0,0],"width":0,"generalize":false,"expressions":{
    "point":{"op":"literal","value":[1,0,0,1]},"radius":{"op":"literal","value":10},
    "opacity":{"op":"match","input":{"kind":"field","field":"kind"},"branches":[{"key":"hide","value":0}],"fallback":1}
  }})).unwrap();
  assert!(scene.inspection_possible(&style,12,false));
  let hits=scene.inspect_at(&style,12,[0.,0.],[20.,20.],0.,&["name".into()],10,false).unwrap();
  assert_eq!(hits.len(),1);assert_eq!(hits[0].properties.as_ref().unwrap()["name"],"Visible");
  assert!(scene.inspect_at(&style,12,[0.,0.],[20.,20.],0.,&["name".into()],10,true).unwrap().is_empty());
 }

}
/// Casing and interior strokes use the same whole-feature simplification
/// tolerance. Keep a small opportunistic per-layer cache, not a render cap:
/// after the memory/entry allowance the exact original path is recomputed.
#[derive(Default)]
struct LineReuse<'a>{
    values:std::collections::HashMap<usize,std::borrow::Cow<'a,[[f64;2]]>>,
    owned_points:usize,
}
impl<'a> LineReuse<'a>{
    fn remember(&mut self,order:usize,original_len:usize,tolerance:f64,points:std::borrow::Cow<'a,[[f64;2]]>){
        if tolerance<=0.||original_len<=2||self.values.len()>=16_384{return;}
        let owned=match &points{std::borrow::Cow::Owned(v)=>v.len(),std::borrow::Cow::Borrowed(_)=>0};
        if self.owned_points.saturating_add(owned)>262_144{return;}
        self.owned_points+=owned;
        self.values.insert(order,points);
    }
    fn take(&mut self,order:usize)->Option<std::borrow::Cow<'a,[[f64;2]]>>{self.values.remove(&order)}
}
const MAX_VERTICES: usize = 4_000_000;
// Ordinary dense polygons can preserve their ordered meshes across multiple
// raster submissions. Keep each feature's existing tessellation limit and
// bound the complete tile (8M * 32 bytes). Complex styles retain old limits.
pub const MAX_DENSE_POLYGON_VERTICES:usize=8_000_000;
/// Keep smaller CPU meshes available for normal cross-layer batching.
pub const CPU_ORDERED_BATCH_VERTICES:usize=MAX_VERTICES;
pub enum CpuGeometryOutput {
    Mesh(Vec<Vertex>),
    Raster(Vec<u8>),
}
/// Backward-compatible name for the original polygon-only CPU result.
pub type CpuPolygonOutput=CpuGeometryOutput;
#[cfg(test)]
mod mvt_geometry_tests {
    use super::*;
    #[test]
    fn agent_local_vector_schema_and_scalar_sample_never_return_raw_geometries() {
        let scene=Scene::new(serde_json::from_value::<GeoJson>(serde_json::json!({
            "type":"FeatureCollection","features":[
                {"type":"Feature","id":"private-id","properties":{"category":"road","secret":"never-send-me","nested":{"x":"private-nested"},"long":"x".repeat(300)},"geometry":{"type":"MultiPoint","coordinates":[[10,10],[11,11]]}},
                {"type":"Feature","properties":{"category":"park","secret":"never-send-me"},"geometry":{"type":"Point","coordinates":[20,20]}}
            ]
        })).unwrap()).unwrap();
        let profile=scene.agent_file_profile();
        assert_eq!(profile["geometry"]["feature_count"],2);
        assert!(profile["schema_sample_only"].as_bool().unwrap());
        assert!(!profile.to_string().contains("never-send-me"));
        assert!(!profile.to_string().contains("private-id"));
        let cols=["category".into(),"nested".into(),"long".into()];
        let sample=scene.agent_file_sample(&cols,20).unwrap();
        assert_eq!(sample["rows"].as_array().unwrap().len(),2,"multipart shares one feature property record");
        for row in sample["rows"].as_array().unwrap() {
            assert!(row[1].is_null());
            if let Some(long)=row[2].as_str(){assert_eq!(long.chars().count(),256);}
        }
        assert!(!sample.to_string().contains("never-send-me"));
        assert!(!sample.to_string().contains("private-nested"));
        assert!(scene.agent_file_sample(&[],20).is_err());
        assert!(scene.agent_file_sample(&cols,21).is_err());
    }
    #[test]
    fn dense_plain_polygon_feature_batches_preserve_complete_order(){
        let tile=Tile::new(0,0,0).unwrap();
        let style=Style{fill:[0.3,0.5,0.2,0.6],stroke:[0.1,0.2,0.3,0.48],width:0.65,generalize:false,..Default::default()};
        let feature=serde_json::json!({"type":"Feature","properties":{},"geometry":{"type":"Polygon","coordinates":[[[-1.,-1.],[1.,-1.],[1.,1.],[-1.,1.],[-1.,-1.]]]}});
        let make=|n:usize|Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":vec![feature.clone();n]})).unwrap()).unwrap();
        let one=make(1).vertices_masked(tile,&style,0).unwrap();
        assert!(!one.is_empty());
        let count=MAX_VERTICES/one.len()+1;
        let scene=make(count);
        assert!(scene.vertices_masked(tile,&style,0).err().unwrap().is::<crate::render_failure::RenderWorkLimit>());
        let got=scene.vertices_masked_dense_polygons(tile,&style,0).unwrap();
        assert_eq!(got.len(),count*one.len());
        let expected=bytemuck::cast_slice::<Vertex,u8>(&one);
        assert!(got.chunks_exact(one.len()).all(|v|bytemuck::cast_slice::<Vertex,u8>(v)==expected));
    }
    #[test]
    fn ordered_cpu_chunks_preserve_translucent_overlap_and_metatile_samples(){
        // Several partially overlapping fills and strokes make per-chunk RGBA
        // compositing observably wrong: only one final resolve is equivalent.
        let features=(0..12).map(|i|{
            let x=-30.+i as f64*2.7;
            let y=10.+i as f64*1.1;
            serde_json::json!({"type":"Feature","properties":{},"geometry":{"type":"Polygon","coordinates":[[[x,y],[x+40.,y],[x+40.,y-28.],[x,y-28.],[x,y]]]}})
        }).collect::<Vec<_>>();
        let scene=Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":features})).unwrap()).unwrap();
        let style=Style{fill:[0.9,0.2,0.1,0.27],stroke:[0.1,0.8,0.4,0.49],width:1.75,generalize:false,..Default::default()};
        for tile in [Tile::new(0,0,0).unwrap(),Tile::metatile(1,0,0,2).unwrap()]{
            let complete=scene.vertices_masked(tile,&style,0).unwrap();
            let expected=crate::gpu::cpu_viewport(&complete,tile.size()).unwrap();
            assert!(matches!(scene.cpu_polygon_output(tile,&style,0).unwrap(),CpuPolygonOutput::Mesh(_)));
            for batch in [3,67,257]{
                let CpuPolygonOutput::Raster(actual)=scene.cpu_polygon_output_with_batch(tile,&style,0,batch).unwrap() else{panic!("expected ordered chunks")};
                assert_eq!(actual,expected,"batch {batch}, size {}",tile.size());
            }
        }
        let tile=Tile::new(0,0,0).unwrap();
        assert!(matches!(scene.cpu_polygon_output_with_batch(tile,&style,1,3).unwrap(),CpuPolygonOutput::Mesh(_)));
    }
    #[test]
    fn ordered_cpu_line_chunks_preserve_translucent_crossings(){
        let features=(0..12).map(|i|{
            let x=-30.+i as f64*2.7;
            let y=10.+i as f64*1.1;
            serde_json::json!({"type":"Feature","properties":{},"geometry":{"type":"LineString","coordinates":[[x,y],[x+40.,y-28.],[x,y-28.],[x+40.,y]]}})
        }).collect::<Vec<_>>();
        let scene=Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":features})).unwrap()).unwrap();
        let style=Style{fill:[0.;4],stroke:[0.1,0.8,0.4,0.49],width:1.75,generalize:false,..Default::default()};
        for tile in [Tile::new(0,0,0).unwrap(),Tile::metatile(1,0,0,2).unwrap()]{
            let complete=scene.vertices_masked(tile,&style,0).unwrap();
            let expected=crate::gpu::cpu_viewport(&complete,tile.size()).unwrap();
            assert!(matches!(scene.cpu_geometry_output(tile,&style,0).unwrap(),CpuGeometryOutput::Mesh(_)));
            for batch in [3,67,257]{
                let CpuGeometryOutput::Raster(actual)=scene.cpu_geometry_output_with_batch(tile,&style,0,batch,true).unwrap() else{panic!("expected ordered chunks")};
                assert_eq!(actual,expected,"line batch {batch}, size {}",tile.size());
            }
        }
        let tile=Tile::new(0,0,0).unwrap();
        assert!(matches!(scene.cpu_geometry_output_with_batch(tile,&style,1,3,true).unwrap(),CpuGeometryOutput::Mesh(_)));
        assert!(matches!(scene.cpu_polygon_output_with_batch(tile,&style,0,3).unwrap(),CpuPolygonOutput::Mesh(_)));
        let mut cased=style.clone();
        cased.casing=Some(CasingStyle{color:[0.7,0.2,0.1,0.7],width:4.});
        assert!(matches!(scene.cpu_geometry_output_with_batch(tile,&cased,0,3,true).unwrap(),CpuGeometryOutput::Mesh(_)));
        let mut dashed=style.clone();dashed.dash=Some([4.,4.]);
        assert!(matches!(scene.cpu_geometry_output_with_batch(tile,&dashed,0,3,true).unwrap(),CpuGeometryOutput::Mesh(_)));
    }
    #[test]
    fn geometry_only_profile_preserves_visibility_and_strips_source_data() {
        let scene=Scene::new(serde_json::from_value::<GeoJson>(serde_json::json!({
            "type":"FeatureCollection","features":[
                {"type":"Feature","id":9,"properties":{"category":"show","secret":"private"},"geometry":{"type":"Point","coordinates":[10,10]}},
                {"type":"Feature","id":10,"properties":{"category":"hide","secret":"private"},"geometry":{"type":"Point","coordinates":[20,20]}}
            ]
        })).unwrap()).unwrap();
        let style:Style=serde_json::from_value(serde_json::json!({"generalize":false,"feature_zoom":{"field":"category","default_range":[0,22],"categories":{"hide":[3,3]}}})).unwrap();
        let tile = Tile::new(0, 0, 0).unwrap();
        let GeoJson::FeatureCollection(result) = scene.mvt_geometry(tile, &style).unwrap() else {
            panic!("expected features")
        };
        assert_eq!(result.features.len(), 1);
        assert!(result.features[0].id.is_none());
        assert!(result.features[0].properties.as_ref().unwrap().is_empty());
        assert!(!Style::default().mvt_supported(0)); // implicit small-building aggregation
        let masked:Style=serde_json::from_value(serde_json::json!({"generalize":false,"spatial_mask":{"sources":[{"layer_id":"mask"}],"inside_stroke":[1,1,1,1]}})).unwrap();
        assert!(!masked.mvt_supported(0));
        assert!(scene.mvt_geometry(tile, &masked).is_err());
    }
}
impl Scene {
    pub fn new(json: GeoJson) -> Result<Self> {Self::new_reserved(json,None)}
    pub fn new_reserved(json:GeoJson,reservation:Option<Arc<crate::sources::LargeTileBudget>>)->Result<Self>{Self::new_internal(json,reservation,None)}
    /// A generation-validated MVT path, never inferred from ordinary user GeoJSON properties.
    pub fn new_measured(json:GeoJson,measures:Vec<crate::mvt_decode::NativeLineMeasure>)->Result<Self>{Self::new_internal(json,None,Some(measures))}
    fn new_internal(json:GeoJson,reservation:Option<Arc<crate::sources::LargeTileBudget>>,measures:Option<Vec<crate::mvt_decode::NativeLineMeasure>>)->Result<Self>{
        let native_measured=measures.is_some();
        let vertex_limit=reservation.as_ref().and_then(|b|b.detail_vertex_limit()).unwrap_or(MAX_VERTICES);
        let mut measures=measures.map(Vec::into_iter);
        let feature_count = match &json {
            GeoJson::Geometry(_) => 1,
            GeoJson::Feature(f) => usize::from(f.geometry.is_some()),
            GeoJson::FeatureCollection(fc) => {
                fc.features.iter().filter(|f| f.geometry.is_some()).count()
            }
        };
        let mut shapes = Vec::new();
        let mut flags = Vec::new();
        let mut push =
            |g: Geometry, building: bool, properties: geojson::JsonObject| -> Result<()> {
                let begin = shapes.len();
                add(g, &mut shapes)?;
                let measure=if let Some(values)=&mut measures{
                    let m=values.next().context("missing generation-validated line measure")?;
                    anyhow::ensure!(shapes.len()==begin+1&&matches!(&shapes[begin],Shape::Line(l) if l.len()==m.distances().len()),"measured source shape differs from validated path");
                    Some(Arc::new(m))
                }else{None};
                flags.extend(std::iter::repeat_n(
                    (building, Arc::new(properties),measure),
                    shapes.len() - begin,
                ));
                Ok(())
            };
        let is_building = |f: &geojson::Feature| {
            f.properties.as_ref().is_some_and(|p|is_building_part(p)||match building_tag_value(p,"building"){
                Some(v)=>positive_building_tag(Some(v)),
                None=>p.get("kind").and_then(|v|v.as_str())==Some("building"),
            })
        };
        match json {
            GeoJson::Geometry(g) => push(g, false, geojson::JsonObject::new())?,
            GeoJson::Feature(f) => {
                let b = is_building(&f);
                if let Some(g) = f.geometry {
                    push(g, b, f.properties.unwrap_or_default())?
                }
            }
            GeoJson::FeatureCollection(fc) => {
                for f in fc.features {
                    let b = is_building(&f);
                    if let Some(g) = f.geometry {
                        push(g, b, f.properties.unwrap_or_default())?
                    }
                }
            }
        }
        anyhow::ensure!(measures.as_ref().is_none_or(|v|v.len()==0),"unused generation-validated line measures");
        let mut count = 0usize;
        let mut parts = [0usize; 3];
        let mut auto_volume=false;
        let mut items = Vec::with_capacity(shapes.len());
        for (order, (shape, (building, properties,native_measure))) in shapes.into_iter().zip(flags).enumerate() {
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            let mut stable_key = 0xcbf29ce484222325u64;
            let mut visit = |p: &[f64; 2]| {
                count += 1;
                for v in p {
                    stable_key = hash_bytes(stable_key, &v.to_bits().to_le_bytes());
                }
                for i in 0..2 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            };
            match &shape {
                Shape::Point(p) => visit(p),
                Shape::Line(l) => l.iter().for_each(&mut visit),
                Shape::Polygon { rings, .. } => rings.iter().flatten().for_each(&mut visit),
            }
            if let Some(m)=&native_measure{
                let (id,part)=m.stable_identity();
                // The original geometry hash cannot be reproduced from clipped
                // MVT. Use a generation-stable source/part identity for all
                // fragments instead; tie ordering is deterministic but not a
                // promise of old full-geometry hash ordering.
                stable_key=hash_bytes(hash_bytes(0xcbf29ce484222325u64,id.as_bytes()),&part.to_le_bytes());
            }
            if count > vertex_limit {
                return Err(anyhow::Error::new(crate::source_failure::SourceFailure(crate::source_failure::SourceFailureKind::FeatureBudget)).context("source vertices exceed admitted scene memory"));
            }
            if lo[0].is_finite() {
                if !auto_volume{auto_volume=match &shape{
                    Shape::Polygon{..}=>building,
                    Shape::Point(_)=>feature_property(&properties,"natural").and_then(|v|v.as_str())==Some("tree"),
                    Shape::Line(_)=>false,
                };}
                parts[match &shape {
                    Shape::Point(_) => 0,
                    Shape::Line(_) => 1,
                    Shape::Polygon { .. } => 2,
                }] += 1;
                let polygon_anchor = match &shape {
                    Shape::Polygon { rings, tri } => interior_centroid(rings, tri),
                    _ => None,
                };
                items.push(Item {
                    order,
                    building,
                    shape,
                    bounds: AABB::from_corners(lo, hi),
                    properties,
                    stable_key,
                    polygon_anchor,native_measure,
                })
            }
        }
        let geometry_type = match parts.map(|n| n > 0) {
            [true, false, false] => "Point",
            [false, true, false] => "LineString",
            [false, false, true] => "Polygon",
            [false, false, false] => "Unknown",
            _ => "Mixed",
        };
        Ok(Self {
            tree: RTree::bulk_load(items),
            _large_source_budget:reservation,native_measured,auto_volume,
            metadata: SceneMetadata {
                geometry_type,
                feature_count,
                point_parts: parts[0],
                line_parts: parts[1],
                polygon_parts: parts[2],
            },
        })
    }
    /// Join bounded immutable base and local geometry before symbolization.
    /// Append order is distinct and the base scene/query cache is never mutated.
    pub fn joined_drawing(&self,overlay:&Scene,kind:&str)->Result<Self>{
        let a=self.metadata();let b=overlay.metadata();
        anyhow::ensure!([a,b].iter().all(|m|m.geometry_type==kind||m.geometry_type=="Unknown"),"local additions require homogeneous source geometry");
        let mut items=Vec::with_capacity(self.tree.size()+overlay.tree.size());
        let offset=self.tree.iter().map(|i|i.order).max().map_or(0,|n|n.saturating_add(1));
        let vertices=|i:&Item|match &i.shape{Shape::Point(_)=>1,Shape::Line(l)=>l.len(),Shape::Polygon{rings,..}=>rings.iter().map(Vec::len).sum()};
        let mut total=0usize;
        for (tree,shift) in [(&self.tree,0),(&overlay.tree,offset)] {for i in tree.iter(){total=total.saturating_add(vertices(i));if total>MAX_VERTICES{return Err(anyhow::Error::new(crate::source_failure::SourceFailure(crate::source_failure::SourceFailureKind::FeatureBudget)).context("source has too many vertices"));}let mut item=i.clone();item.order=item.order.saturating_add(shift);items.push(item);}}
        Ok(Self{tree:RTree::bulk_load(items),_large_source_budget:self._large_source_budget.clone(),native_measured:self.native_measured,auto_volume:self.auto_volume||overlay.auto_volume,metadata:SceneMetadata{geometry_type:if a.geometry_type=="Unknown"{b.geometry_type}else{a.geometry_type},feature_count:a.feature_count+b.feature_count,point_parts:a.point_parts+b.point_parts,line_parts:a.line_parts+b.line_parts,polygon_parts:a.polygon_parts+b.polygon_parts}})
    }
    /// Conservative retained heap charge for a processed scene. Includes all
    /// ring/triangle capacities, recursively allocated attributes and generous
    /// per-item R-tree/allocator overhead (shared multipart properties charged
    /// once per part, deliberately overcounted). Active renders own their Arc
    /// outside cache retention accounting, just like the PNG/source caches.
    pub fn cache_allocation_upper_bound(&self)->usize {
        fn cost(v:&serde_json::Value)->usize{match v{
            serde_json::Value::String(s)=>s.capacity(),
            serde_json::Value::Array(a)=>a.iter().fold(a.capacity().saturating_mul(64),|n,v|n.saturating_add(cost(v))),
            serde_json::Value::Object(o)=>o.iter().fold(256usize,|n,(k,v)|n.saturating_add(256).saturating_add(k.capacity()).saturating_add(cost(v))),_=>0}}
        self.tree.iter().fold(4096usize,|n,i|{
            let shape=match &i.shape{Shape::Point(_)=>0,Shape::Line(l)=>l.capacity().saturating_mul(16),Shape::Polygon{rings,tri}=>rings.iter().fold(rings.capacity().saturating_mul(24).saturating_add(tri.capacity().saturating_mul(16)),|n,r|n.saturating_add(r.capacity().saturating_mul(16)))};
            let attributes=i.properties.iter().fold(256usize,|n,(k,v)|n.saturating_add(256).saturating_add(k.capacity()).saturating_add(cost(v)));
            n.saturating_add(1024).saturating_add(shape).saturating_add(attributes)
        })
    }
    pub fn metadata(&self) -> SceneMetadata {
        self.metadata
    }
    /// Potential volume from the loaded original geometry, computed just once
    /// on ingestion. A flat background polygon does not count as a 3D source.
    pub fn oblique_volume_capable(&self,style:&Style,building_hint:bool)->bool{
        use super::{oblique_scene::Role,scene_assets::Placement};
        let m=self.metadata;let opts=style.scene3d.as_ref();
        let role=opts.map_or(Role::Auto,|v|v.role);
        if role==Role::Omit{return false;}
        if opts.and_then(|v|v.assets.as_ref()).is_some_and(|a|match a.placement{
            Placement::Points=>m.point_parts>0,Placement::Scatter=>m.polygon_parts>0,
        }){return true;}
        match role{
            Role::Building=>m.polygon_parts>0,
            Role::Tree=>m.point_parts>0,
            Role::Auto=>self.auto_volume||building_hint&&m.polygon_parts>0,
            Role::Ground|Role::Omit=>false,
        }
    }


    /// Bounded schema hints from the already loaded, authorized local vector
    /// scene. No filesystem access, geometry coordinates, feature IDs or raw
    /// values are exposed. These are sample hints, not a complete schema.
    pub fn agent_file_profile(&self) -> serde_json::Value {
        let mut fields = BTreeMap::<String, std::collections::BTreeSet<&'static str>>::new();
        let mut inspected = 0usize;
        for item in self.tree.iter().take(128) {
            inspected += 1;
            for (name, value) in item.properties.iter().take(128) {
                if !agent_column_name(name) || (!fields.contains_key(name) && fields.len() >= 64) {
                    continue;
                }
                let kind = match value {
                    serde_json::Value::Null => "null",
                    serde_json::Value::Bool(_) => "boolean",
                    serde_json::Value::Number(_) => "number",
                    serde_json::Value::String(_) => "string",
                    serde_json::Value::Array(_) => "array",
                    serde_json::Value::Object(_) => "object",
                };
                fields.entry(name.clone()).or_default().insert(kind);
            }
        }
        let fields = fields.into_iter().map(|(name, types)| serde_json::json!({"name":name,"types":types})).collect::<Vec<_>>();
        serde_json::json!({"geometry":self.metadata,"fields":fields,"inspected_parts":inspected,
            "schema_sample_only":true,"coordinates_returned":false,"crs":"EPSG:4326 source (projected internally for rendering)"})
    }

    /// The caller must intersect columns with the operator and user allowlists
    /// before invoking this local in-memory sample. Never return nested values
    /// or coordinates; stop after a bounded number of parts and distinct rows.
    pub fn agent_file_sample(&self, columns: &[String], limit: u32) -> Result<serde_json::Value> {
        anyhow::ensure!((1..=20).contains(&limit) && (1..=8).contains(&columns.len())
            && columns.iter().all(|c|agent_column_name(c))
            && columns.iter().collect::<std::collections::BTreeSet<_>>().len()==columns.len(),
            "invalid vector sample columns or limit");
        let mut seen = std::collections::HashSet::new();
        let mut rows = Vec::new();
        let mut inspected=0usize;
        for item in self.tree.iter().take(256) {
            inspected += 1;
            if !seen.insert(Arc::as_ptr(&item.properties)) {continue;}
            let row = columns.iter().map(|name| match item.properties.get(name) {
                Some(serde_json::Value::String(v)) => serde_json::Value::String(v.chars().take(256).collect()),
                Some(serde_json::Value::Bool(v)) => serde_json::Value::Bool(*v),
                Some(serde_json::Value::Number(v)) => serde_json::Value::Number(v.clone()),
                _ => serde_json::Value::Null,
            }).collect::<Vec<_>>();
            rows.push(row);
            if rows.len() == limit as usize {break;}
        }
        Ok(serde_json::json!({"columns":columns,"rows":rows,"limit":limit,"inspected_parts":inspected,
            "executed":true,"sample_only":true,"cells_truncated_to_chars":256,
            "non_scalar_values_omitted":true,"coordinates_returned":false}))
    }

    pub fn inspection_possible(&self,style:&Style,z:u8,shared:bool)->bool{
        style.inspection_possible(z,Some(self.metadata),shared)
    }
    /// Read-only, indexed source geometry hit-testing. This is not a pixel
    /// color picker; labels do not count as geometry. Styles whose visibility
    /// depends on a spatial mask or another object's placement fail closed.
    pub fn inspect_at(&self, style: &Style, z:u8, xy:[f64;2], resolution:[f64;2],
                      tolerance:f64, columns:&[String], limit:usize, shared:bool) -> Result<Vec<geojson::Feature>> {
        style.validate()?;
        anyhow::ensure!(z<=22 && xy.iter().all(|v|v.is_finite()) && resolution.iter().all(|v|v.is_finite()&&*v>0.)
            && (0. ..=16.).contains(&tolerance) && (1..=50).contains(&limit),"invalid inspector search");
        if style.spatial_mask.is_some() || style.symbol_passes.is_some() || style.polygon_fills.is_some() || style.aggregate(z).is_some(){return Ok(vec![]);}
        let source_resolution=metres_per_px(z);
        let styled=style.styled_at_zoom(z);
        let half_stroke=styled.casing.as_ref().map_or(styled.maximum_width(), |c| c.width).max(0.)/2.;
        let padding=(half_stroke.max(styled.maximum_radius()+styled.outline_extent())*source_resolution).min(source_resolution*128.);
        let search=AABB::from_corners([xy[0]-resolution[0]*tolerance-padding,xy[1]-resolution[1]*tolerance-padding],
            [xy[0]+resolution[0]*tolerance+padding,xy[1]+resolution[1]*tolerance+padding]);
        let local=|p:[f64;2]|[(p[0]-xy[0])/resolution[0],(p[1]-xy[1])/resolution[1]];
        let segment=|a:[f64;2],b:[f64;2]|{let [x,y]=local(a);let [u,v]=local(b);let d=[u-x,v-y];let n=d[0]*d[0]+d[1]*d[1];let t=if n>0.{(-(x*d[0]+y*d[1])/n).clamp(0.,1.)}else{0.};(x+t*d[0]).hypot(y+t*d[1])};
        let edge=|p:&[[f64;2]]|p.windows(2).map(|w|segment(w[0],w[1])).fold(f64::INFINITY,f64::min);
        let contains=|ring:&[[f64;2]]|{let mut inside=false;for w in ring.windows(2){let [a,b]=w[0];let [c,d]=w[1];if (b>xy[1])!=(d>xy[1]) && xy[0]<(c-a)*(xy[1]-b)/(d-b)+a{inside=!inside;}}inside};
        let point_supported=styled.inspection_point_supported(z,shared);
        let mut hits=Vec::new();let mut inspected=0usize;let mut coords=0usize;
        for item in self.tree.locate_in_envelope_intersecting(&search){
            inspected+=1;anyhow::ensure!(inspected<=20_000,"inspector candidate budget exceeded; zoom in");
            if !item.visible_at(&styled,z){continue;}
            let paint=styled.resolved_for_properties(&item.properties,z);
            let stroke=paint.width>0. && paint.stroke[3]>0. || styled.casing.as_ref().is_some_and(|c|c.width>0.&&c.color[3]>0.);
            let stroke_tolerance=tolerance+styled.casing.as_ref().map_or(paint.width,|c|c.width)/2.*source_resolution/resolution[0].min(resolution[1]);
            let distance=match &item.shape{
                Shape::Point(p) if point_supported && paint.point_visible() => {let [x,y]=local(*p);let dist=x.hypot(y);if dist>tolerance+paint.radius*source_resolution/resolution[0].min(resolution[1]){continue;}dist},
                Shape::Line(points) if stroke=>{coords=coords.saturating_add(points.len());anyhow::ensure!(coords<=1_000_000,"inspector coordinate budget exceeded; zoom in");let simplified=simplify_line(points,styled.line_tolerance(z)*source_resolution);let d=edge(&simplified);if d>stroke_tolerance{continue;}d},
                Shape::Polygon{rings,..}=>{coords=coords.saturating_add(rings.iter().map(Vec::len).sum::<usize>());anyhow::ensure!(coords<=1_000_000,"inspector coordinate budget exceeded; zoom in");
                    let simplified=styled.rules(z).and_then(|r|simplify_polygon(rings,r.polygon_tolerance_px*source_resolution));
                    let single=simplified.map(|r|vec![r]);let rings=single.as_deref().unwrap_or(rings);
                    let fill=paint.fill[3]>0. || styled.pattern.is_some() || styled.hatch.as_ref().is_some_and(|h|h.color[3]>0.);
                    if fill && rings.first().is_some_and(|r|contains(r)) && !rings.iter().skip(1).any(|r|contains(r)){0.}else if stroke{let d=rings.iter().map(|r|edge(r)).fold(f64::INFINITY,f64::min);if d>stroke_tolerance{continue;}d}else{continue;}
                },_=>continue};
            hits.push((distance,item));
        }
        hits.sort_by(|(a,i),(b,j)|a.total_cmp(b).then_with(||j.order.cmp(&i.order)));
        let mut seen=std::collections::HashSet::new();Ok(hits.into_iter().filter(|(_,i)|seen.insert(Arc::as_ptr(&i.properties))).take(limit).map(|(_,i)|inspection_feature(i,columns)).collect())
    }

    /// A page of distinct source records in source order. No hidden or nested
    /// attributes are serialized. Geometry is omitted for large shapes rather
    /// than silently truncated; a source page is not a count or global scan API.
    pub fn inspect_page(&self, columns:&[String],offset:usize,limit:usize)->Result<(Vec<geojson::Feature>,bool)> {
        anyhow::ensure!(offset<=10_000 && (1..=50).contains(&limit),"invalid inspector page");
        anyhow::ensure!(self.tree.size()<=250_000,"local attribute page exceeds source part budget");
        let mut items=self.tree.iter().collect::<Vec<_>>();items.sort_unstable_by_key(|i|i.order);
        let mut seen=std::collections::HashSet::new();
        let mut page=items.into_iter().filter(|i|seen.insert(Arc::as_ptr(&i.properties))).skip(offset).take(limit+1).map(|i|inspection_feature(i,columns)).collect::<Vec<_>>();
        let more=page.len()>limit;page.truncate(limit);Ok((page,more))
    }

    /// The terrain generator records ELEV, index and interval_m on every
    /// contour line. Only consistent actual feature metadata is accepted;
    /// arbitrary line geometry or guessed elevation differences aren't a
    /// contour source. Datum is explicitly declared or unknown.
    pub fn declared_contour_metadata(&self)->Option<DeclaredContourMetadata>{
        if self.metadata.geometry_type!="LineString" || self.tree.size()==0{return None;}
        let mut interval:Option<f64>=None;
        let mut datum:Option<String>=None;
        let mut datum_known=true;
        for item in self.tree.iter(){
            let p=&item.properties;
            p.get("ELEV").and_then(|v|v.as_f64()).filter(|v|v.is_finite())?;
            p.get("index").and_then(|v|v.as_bool())?;
            let n=p.get("interval_m").and_then(|v|v.as_f64()).filter(|v|v.is_finite()&&(1.0..=1000.0).contains(v))?;
            if interval.is_some_and(|x|(x-n).abs()>1e-8){return None;}
            interval=Some(n);
            match p.get("vertical_datum").and_then(|v|v.as_str()).filter(|d|!d.is_empty()&&d.chars().count()<=120&&!d.chars().any(char::is_control)){
                Some(v) if datum_known => {
                    if datum.as_deref().is_some_and(|d|d!=v){datum_known=false;datum=None;}
                    else{datum=Some(v.to_owned());}
                }
                _=>{datum_known=false;datum=None;}
            }
        }
        Some(DeclaredContourMetadata{interval_m:interval?,vertical_datum:datum})
    }

    /// Build a separate scene of world-space 3D meshes from native geometry.
    /// No use of the 2D tessellated screen vertices or painted PNG.
    /// The polygon roof triangulation was computed from full source geometry.
    pub fn append_oblique_mesh(&self,tile:Tile,pad:f64,style:&Style,
        building_hint:bool,default_height_m:f64,order:u32,mesh:&mut super::oblique_raster::Mesh,
        stats:&mut super::oblique_scene::SceneStats)->Result<()> {
        self.append_oblique_mesh_with_terrain(tile,pad,style,building_hint,default_height_m,order,mesh,stats,None)
    }
    pub fn append_oblique_mesh_with_terrain(&self,tile:Tile,pad:f64,style:&Style,
        building_hint:bool,default_height_m:f64,order:u32,mesh:&mut super::oblique_raster::Mesh,
        stats:&mut super::oblique_scene::SceneStats,terrain:Option<&super::oblique_terrain::TerrainGrid>)->Result<()> {
        use super::{oblique_scene::{Role,SceneStyle},oblique_raster as r,scene_assets::{Placement,PlacementBudget,asset_pad}};
        let options=style.scene3d.as_ref().cloned().unwrap_or(SceneStyle{fallback_height_m:default_height_m,..Default::default()});
        options.validate()?;if options.role==Role::Omit{return Ok(())}
        // A synthetic optical scene starts with the original shapes. Keep
        // explicit feature_filter, but never let 2D cartographic size/zoom
        // generalization disappear buildings or paths before sensor sampling.
        let source_style;
        let style=if options.source_detail {
            source_style=Style{generalize:false,generalization:None,feature_zoom:None,..style.clone()};
            &source_style
        }else{style};
        let [a,b,c,d]=tile.padded_bounds(pad);
        let rgb=|v:[f32;4]|[v[0],v[1],v[2]].map(|n|(n.clamp(0.,1.)*255.).round() as u8);
        let height_value=|item:&Item,field:&str|feature_property(&item.properties,field).or_else(||{
            item.properties.get("tags").and_then(|v|v.get(field))
        }).and_then(|v|v.as_f64().or_else(||v.as_str()?.trim().trim_end_matches(" m").parse::<f64>().ok())).filter(|v|v.is_finite()&&*v>=0.5);
        let height=|item:&Item,tree:bool,stats:&mut super::oblique_scene::SceneStats|{
            let mut h=if let Some(h)=options.fixed_height_m{stats.supplied_height+=1;h}
                else if let Some(h)=height_value(item,&options.height_field){stats.supplied_height+=1;h}
                else if !tree&&height_value(item,&options.levels_field).is_some(){stats.inferred_levels+=1;height_value(item,&options.levels_field).unwrap()*options.level_height_m}
                else {stats.estimated_height+=1;options.fallback_height_m};
            if h>r::MAX_HEIGHT_M {h=r::MAX_HEIGHT_M;stats.height_capped+=1}
            r::mercator_height(h,(item.bounds.lower()[1]+item.bounds.upper()[1])*0.5)
        };
        use super::building_compound::{self,HeightInput,TopSource};
        let tag_number=|item:&Item,key:&str|building_tag_value(&item.properties,key)
            .and_then(|v|v.as_f64().filter(|x|x.is_finite()&&*x>=0.)
              .or_else(||v.as_str().and_then(building_compound::parse_length)));
        let building_dimensions=|item:&Item|building_compound::dimensions(HeightInput{
            top:options.fixed_height_m.or_else(||tag_number(item,&options.height_field)),
            levels:tag_number(item,&options.levels_field),min_height:tag_number(item,"min_height"),
            min_level:tag_number(item,"building:min_level"),roof_height:tag_number(item,"roof:height"),
            roof_levels:tag_number(item,"roof:levels"),fallback:options.fallback_height_m,
            level_m:options.level_height_m,cap:r::MAX_HEIGHT_M,
        });
        let mut compound_work=0usize;
        let m=r::metres_per_pixel(tile.z);let mut visible:Vec<_>=self.tree.locate_in_envelope_intersecting(&AABB::from_corners([a,b],[c,d])).filter(|item|item.visible_at(style,tile.z)).collect();
        // Full-source optical geometry has already passed source memory,
        // component and Scene::new_internal vertex admission. The mesh,
        // terrain clipping, asset and raster-work limits still apply.
        // Do not impose a second arbitrary 20k count on admitted parts.
        anyhow::ensure!(options.source_detail||visible.len()<=20_000,"3D source part budget; zoom in");
        visible.sort_unstable_by_key(|i|i.order);
        let mut terrain_work=0u64;let mut asset_budget=PlacementBudget::default();
        // Transactional optional woodland geometry. A costly scatter is not
        // allowed to erase the source polygon or leave partial placement.
        let mut forest_mesh=r::Mesh::default();forest_mesh.set_dem_surface(mesh.dem_surface());
        let mut forest_instances=0usize;let mut forest_models_limited=false;
        let mut vehicles=super::oblique_road::VehicleSampler::for_mesh(mesh,tile.z);
        let vehicle_decoration=options.road_appearance.as_ref().and_then(|r|r.illustrative_vehicles_per_km).filter(|n|*n>0.&&tile.z>=super::oblique_road::VEHICLE_MIN_ZOOM&&terrain.is_none_or(|d|d.allows_grounding()));
        let vehicle_bounds=if vehicle_decoration.is_some(){
            let model=super::scene_assets::AssetPlacement{asset:super::scene_assets::Asset::Van,height_m:2.2,..Default::default()};
            let extra=terrain.and_then(|dem|dem.height_bounds([a,b,c,d])).map_or(0.,|h|h[0].abs().max(h[1].abs())*2./m);
            Some(tile.padded_bounds((asset_pad(&model,tile.z,b.abs().max(d.abs()))+extra).min(pad)))
        }else{None};
        let ground=|p:[f64;2]|terrain.and_then(|dem|dem.sample_ground(p[0],p[1]));
        let ground_sampler=terrain.map(|_|&ground as &dyn Fn([f64;2])->Option<f64>);
        use super::oblique_terrain::Contribution;
        let asset_contribution=|dem:&super::oblique_terrain::TerrainGrid,opts:&super::scene_assets::AssetPlacement,p:[f64;2],elevation:f64|{
            // Every built-in normalized asset has Z in [0,1] and XY radius
            // <=1.065 x height. Allow 1.22 vegetation height variation and
            // conservative radial margin regardless of model orientation.
            let h=r::mercator_height(opts.height_m*if opts.asset.vegetation(){1.22}else{1.},p[1]);
            let rad=h*1.5+0.01;dem.contribution([p[0]-rad,p[1]-rad,p[0]+rad,p[1]+rad],[elevation,elevation+h+0.01])
        };
        for item in visible {
            let start=mesh.triangles().len();let mut relief_clearance_m=None;
            let mut road_vehicles=Vec::new();let mut road_skin=None;
            let paint=style.resolved_for_properties(&item.properties,tile.z);
            let is_building=options.role==Role::Building||(options.role==Role::Auto&&(item.building||building_hint));
            use super::scene_assets::GroundProfile;
            let surface_tag=|key:&str|item.properties.get("tags").and_then(|v|v.get(key))
                .or_else(||feature_property(&item.properties,key)).and_then(|v|v.as_str());
            let mapped_ground=if options.source_detail&&!is_building&&matches!(&item.shape,Shape::Polygon{..}){
                // Only the known non-geographic bundled paper feature gets a
                // neutral illustrative backdrop. Arbitrary unmapped polygons
                // remain unclassified, not invented grass, soil, or forest.
                if surface_tag("name")==Some("White cartographic background (not geographic data)"){GroundProfile::Background}
                else{GroundProfile::mapped_with_surface(surface_tag("category").or_else(||surface_tag("leisure")),surface_tag("natural"),surface_tag("landuse"),surface_tag("surface"))}
            }else{GroundProfile::None};
            // An explicit strict DSM already represents elevated surfaces.
            // Never build another structure, tree, or point asset on top of it.
            if terrain.is_some_and(|d|!d.allows_grounding())&&(matches!(&item.shape,Shape::Polygon{..})&&is_building||matches!(&item.shape,Shape::Point(_))){
                stats.terrain_skipped+=1;continue
            }
            let is_part=is_building_part(&item.properties);
            // Complete coverage is proved against the whole available source
            // envelope, not merely the currently visible tile. Never remove a
            // parent for partial, raised-only, hidden, ambiguous or other
            // source-layer parts. The original source feature remains intact.
            if is_building&&!is_part&&positive_building_tag(building_tag_value(&item.properties,"building")){
                if let Shape::Polygon{tri,..}=&item.shape{
                    let parts:Vec<&[[f64;2]]>=self.tree.locate_in_envelope_intersecting(&item.bounds)
                        .filter(|candidate|is_building_part(&candidate.properties)&&candidate.visible_at(style,tile.z))
                        .filter_map(|candidate|{
                            let Shape::Polygon{tri,..}=&candidate.shape else{return None};
                            let paint=style.resolved_for_properties(&candidate.properties,tile.z);
                            if paint.fill[3]<=0.&&options.color.is_none(){return None}
                            // Malformed explicit minimum heights cannot prove
                            // ground coverage. Missing minimum defaults to 0.
                            if ["min_height","building:min_level"].iter().any(|key|building_tag_value(&candidate.properties,key).is_some()&&tag_number(candidate,key).is_none()){return None}
                            let d=building_dimensions(candidate)?;
                            if d.base_m>1e-8{return None}
                            Some(tri.as_slice())
                        }).take(25).collect();
                    if building_compound::complete_parent(tri,&parts,&mut compound_work){stats.compound_parents_suppressed+=1;continue}
                }
            }
            // Only 3D terrain-backed camera rendering has visibility. Live
            // GLB, flat rendering and callers with no camera stay unchanged.
            let contribution=if let Some(dem)=terrain.filter(|d|d.has_visibility()){
                match &item.shape{
                    Shape::Polygon{..} if is_building&&(paint.fill[3]>0.||options.color.is_some())=>{
                        let [x0,y0]=item.bounds.lower();let [x1,y1]=item.bounds.upper();let xy=[x0,y0,x1,y1];
                        // Same source height provenance/cap as actual building
                        // emission. Temporary stats avoid counting a discarded
                        // source as a rendered feature.
                        let h=building_dimensions(item).map(|d|r::mercator_height(d.top_m,(y0+y1)*0.5)).unwrap_or_else(||height(item,false,&mut super::oblique_scene::SceneStats::default()));
                        dem.height_bounds(xy).map_or(Contribution::Visible,|z|dem.contribution(xy,[z[0],z[1]+h]))
                    },
                    Shape::Point(p) if options.assets.as_ref().is_some_and(|v|v.placement==Placement::Points)=>{
                        let opts=options.assets.as_ref().unwrap();
                        dem.sample(p[0],p[1]).map_or(Contribution::Visible,|e|asset_contribution(dem,opts,*p,e))
                    },
                    Shape::Point(p) if options.role==Role::Tree||(options.role==Role::Auto&&feature_property(&item.properties,"natural").and_then(|v|v.as_str())==Some("tree"))=>{
                        let h=height(item,true,&mut super::oblique_scene::SceneStats::default());let rad=h*0.24;
                        dem.sample(p[0],p[1]).map_or(Contribution::Visible,|e|dem.contribution([p[0]-rad,p[1]-rad,p[0]+rad,p[1]+rad],[e,e+h]))
                    },_=>Contribution::Visible
                }
            }else{Contribution::Visible};
            if contribution==Contribution::Outside{stats.visibility_culled_features+=1;continue}
            match &item.shape {
                Shape::Polygon{rings,tri} if paint.fill[3]>0.||options.color.is_some()=>{
                    let color=options.color.unwrap_or_else(||rgb(paint.fill));
                    if is_building {
                        let Some(dim)=building_dimensions(item) else{stats.invalid_building_dimensions+=1;continue};
                        // Texture geometry is synthetic, never substitute unknown
                        // building height. Leave a conservative room margin under
                        // roofs even for thin raised parts and explicit high ridges.
                        if mesh.roof_relief_enabled()&&dim.source==TopSource::Supplied&&!dim.capped{
                            let volume=dim.top_m-dim.base_m;
                            let clearance=volume-dim.roof_m.unwrap_or(volume*0.33).max(volume*0.33);
                            if clearance>0.{relief_clearance_m=Some((clearance*0.20).min(0.30));}
                        }
                        match dim.source{TopSource::Supplied=>stats.supplied_height+=1,TopSource::Levels=>stats.inferred_levels+=1,TopSource::Estimated=>stats.estimated_height+=1}
                        if dim.capped{stats.height_capped+=1;}
                        let north=(item.bounds.lower()[1]+item.bounds.upper()[1])*0.5;
                        let base=r::mercator_height(dim.base_m,north);let h=r::mercator_height(dim.top_m-dim.base_m,north);
                        if let Some(mut appearance)=options.building_appearance {
                            // Offscreen light occluders retain exact footprint,
                            // foundation, roof shape and rooftop geometry. Only
                            // coplanar facade color subdivisions cannot affect
                            // their shadow silhouette, so do not allocate them.
                            if contribution==Contribution::ShadowOnly&&appearance.facade_windows{appearance.facade_windows=false;stats.shadow_only_buildings+=1;}
                            use super::building_appearance::{self,Hints};
                            let tag=|key:&str|feature_property(&item.properties,key).or_else(||item.properties.get("tags").and_then(|v|v.get(key))).and_then(|v|v.as_str());
                            let direction=building_tag_value(&item.properties,"roof:direction").and_then(|v|v.as_str().and_then(building_compound::parse_direction)
                                .or_else(||v.as_f64().filter(|n|n.is_finite()&&(0.0..=360.).contains(n)).map(|n|n.rem_euclid(360.))));
                            building_appearance::append_with_roof_geometry(mesh,tri,rings,h,order,tile.z,appearance,Hints{building:tag("building").or_else(||tag("building:part")),roof_shape:tag("roof:shape"),roof_material:tag("roof:material"),roof_color:tag("roof:colour").or_else(||tag("roof:color")),wall_material:tag("building:material"),wall_color:tag("building:colour").or_else(||tag("building:color"))},options.color,building_appearance::RoofGeometryHints{height_projected:dim.roof_m.map(|n|r::mercator_height(n,north)),orientation:tag("roof:orientation"),direction})?;
                        }else{mesh.building_prism(tri,rings,h,color,order)?;}
                        if mesh.blender_night_fixtures()&&base<=0.{
                            let building=feature_property(&item.properties,"building").or_else(||item.properties.get("tags").and_then(|v|v.get("building"))).and_then(|v|v.as_str());
                            super::building_appearance::append_entrance_fixture(mesh,rings,h,order,building)?;
                        }
                        if base>0.{mesh.raise_building_from(start,base,tri,color,order)?;stats.building_raised_parts+=1;}
                        if is_part{stats.building_parts+=1;}
                        stats.buildings+=1;
                    }
                    else {
                        let physical_woodland=mesh.blender_forest_proxies().is_some();
                        let protected_ground=physical_woodland&&(matches!(surface_tag("natural"),Some("water"|"bay"|"glacier"|"wetland"))
                            ||matches!(surface_tag("landuse"),Some("reservoir"|"basin"))
                            ||options.material.as_ref().is_some_and(|m|matches!(m.kind,super::oblique_pbr::MaterialKind::Water|super::oblique_pbr::MaterialKind::Asphalt)));
                        let explicit_woodland=physical_woodland&&options.source_detail
                            &&(surface_tag("natural")==Some("wood")||surface_tag("landuse")==Some("forest")||matches!(surface_tag("category"),Some("wood"|"forest")));
                        let forest=!protected_ground&&(options.assets.as_ref().is_some_and(|v|v.asset==super::scene_assets::Asset::ForestMix&&v.placement==Placement::Scatter)||explicit_woodland);
                        if forest&&mapped_ground==GroundProfile::None{
                            super::scene_assets::paint_canopy_surface(tri,color,order,mesh)?;
                            stats.canopy_aggregated+=1;
                        }else{
                            for p in tri.chunks_exact(3){mesh.triangle([[p[0][0],p[0][1],0.],[p[1][0],p[1][1],0.],[p[2][0],p[2][1],0.]],color,order,false)?;mesh.set_ground_profile(mesh.triangles().len()-1,mapped_ground);}
                        }
                        stats.surfaces+=1;
                    }
                },
                Shape::Line(points) if paint.width>0.&&paint.stroke[3]>0.=>{
                    let color=options.color.unwrap_or_else(||rgb(paint.stroke));
                    let mut physical=false;
                    use super::oblique_road::{self,Hints,WidthSource,RoadAppearance};
                    // Full-source optics uses physical metres for recognized
                    // highway classes even without a separate authored road
                    // material. A one-screen-pixel 2D style would otherwise
                    // widen a footpath to 153 projected metres at zoom 10.
                    // Do not infer roadway width for railway/barriers/other
                    // arbitrary line layers, and never override explicit options.
                    let implicit_road=RoadAppearance::default();
                    let highway=road_tag_value(item,"highway").or_else(||feature_property(&item.properties,"category"))
                        .and_then(|v|v.as_str());
                    let road=options.road_appearance.as_ref().or_else(||{
                        (options.source_detail&&highway.is_some_and(|class|oblique_road::class_width(class,false).is_some()))
                            .then_some(&implicit_road)
                    });
                    if let Some(road)=road {
                        let val=|key:&str|road_tag_value(item,key).or_else(||feature_property(&item.properties,key));
                        let text=|key:&str|val(key).and_then(|v|v.as_str());
                        let width=val(&road.width_field).and_then(|v|v.as_f64().or_else(||v.as_str().and_then(oblique_road::parse_width)));
                        let lane=|key:&str|val(key).and_then(|v|v.as_f64().or_else(||v.as_str()?.parse().ok())).and_then(oblique_road::parse_lanes);
                        let oneway=text("oneway");
                        let lanes=lane(&road.lanes_field).or_else(||{let f=lane("lanes:forward");let b=lane("lanes:backward");let both=lane("lanes:both_ways").unwrap_or(0);
                            if f.is_some()&&b.is_some()||matches!(oneway,Some("yes"|"1"|"-1"|"true")){oblique_road::parse_lanes(f64::from(f.unwrap_or(0))+f64::from(b.unwrap_or(0))+f64::from(both))}else{None}});
                        let hints=Hints{width,lanes,class:text(&road.class_field).or_else(||text("category")),oneway,lane_markings:text("lane_markings"),centreline:text("centreline").or_else(||text("centerline")),surface:text("surface"),tunnel:text("tunnel")};
                        if let Some(resolved)=oblique_road::resolve(road,hints){
                            match resolved.source{WidthSource::Authored=>stats.road_width_authored+=1,WidthSource::Tagged=>stats.road_width_tagged+=1,WidthSource::Lanes=>stats.road_width_lanes+=1,WidthSource::Estimated=>stats.road_width_estimated+=1}
                            let north=(item.bounds.lower()[1]+item.bounds.upper()[1])*0.5;
                            // Optical full-source style uses source surface tags and
                            // the existing asphalt texture without widening roads.
                            let color=if options.source_detail{
                                let skin=oblique_road::optical_skin(color,hints);road_skin=Some((skin,item.bounds.lower(),north));skin.color
                            }else{color};
                            stats.road_marking_segments+=oblique_road::append(mesh,points,resolved,road,north,tile.z,color,order,Some([a,b,c,d]))?;
                            if let Some((density,bounds))=vehicle_decoration.zip(vehicle_bounds){
                                if oblique_road::illustrative_vehicle_eligible(hints.class,hints.tunnel,text("bridge"),text("access"),text("motor_vehicle")){
                                    road_vehicles=vehicles.samples(points,resolved,density,tile.z,bounds,oneway);
                                }
                            }
                            physical=true;
                        }
                    }
                    if !physical{mesh.road(points,paint.width*m,color,order)?;}stats.roads+=1;
                },
                Shape::Point(_) if options.assets.as_ref().is_some_and(|v|v.placement==Placement::Points&&(!options.source_detail||tile.z>=v.min_zoom))=>{},
                Shape::Point(p) if options.role==Role::Tree||(options.role==Role::Auto&&feature_property(&item.properties,"natural").and_then(|v|v.as_str())==Some("tree"))=>{
                    let h=height(item,true,stats);let rad=h*0.24;let c=options.color.unwrap_or([83,125,70]);
                    let trunk=[[p[0]-h*0.05,p[1]-h*0.05],[p[0]+h*0.05,p[1]-h*0.05],[p[0]+h*0.05,p[1]+h*0.05],[p[0]-h*0.05,p[1]+h*0.05]];
                    mesh.prism(&[trunk[0],trunk[1],trunk[2],trunk[0],trunk[2],trunk[3]],&[trunk.to_vec()],h*0.52,[117,86,59],order)?;
                    let crown_start=mesh.triangles().len();
                    for i in 0..8{let a=i as f64*std::f64::consts::TAU/8.;let b=(i+1) as f64*std::f64::consts::TAU/8.;let pa=[p[0]+a.cos()*rad,p[1]+a.sin()*rad,h*0.54];let pb=[p[0]+b.cos()*rad,p[1]+b.sin()*rad,h*0.54];
                        mesh.triangle([pa,pb,[p[0],p[1],h]],c,order,true)?;mesh.triangle([pb,pa,[p[0],p[1],h*0.31]],c,order,true)?;}
                    // Existing mapped point, illustrative crown. Do not
                    // assume deciduous/evergreen status if tags are absent.
                    let kind=match surface_tag("leaf_cycle"){Some("evergreen")=>r::FoliageFace::SolidEvergreen,Some("deciduous")=>r::FoliageFace::SolidBroadleaf,_=>r::FoliageFace::SolidMixed};
                    mesh.mark_solid_vegetation_from(crown_start,kind);
                    stats.trees+=1;
                },_=>{}
            }
            if let Some(dem)=terrain{
                if mesh.triangles().len()>start{
                    match &item.shape{
                        Shape::Polygon{..} if is_building=>{
                            let anchor=[(item.bounds.lower()[0]+item.bounds.upper()[0])*0.5,(item.bounds.lower()[1]+item.bounds.upper()[1])*0.5];
                            if !dem.ground_building(mesh,start,anchor)?{stats.terrain_skipped+=1}
                        }
                        Shape::Point(p)=>{if !dem.ground_rigid(mesh,start,*p)?{stats.terrain_skipped+=1}}
                        _=>dem.drape(mesh,start,&mut terrain_work)?,
                    }
                }
            }
            if let Some((skin,anchor,northing))=road_skin{super::oblique_road::apply_optical_skin(mesh,start,anchor,northing,skin);}
            if let Some(depth)=relief_clearance_m{mesh.mark_known_roof_faces(start,depth);}
            // Instance geometry is rigidly placed at its own DEM pivot AFTER
            // draping the source, so crowns/vehicles are never flattened twice.
            for car in road_vehicles{
                use super::scene_assets::{Asset,AssetPlacement};
                let asset=if car.van{Asset::Van}else{Asset::Sedan};
                let opts=AssetPlacement{asset,placement:Placement::Points,spacing_m:12.,height_m:if car.van{2.2}else{1.55},seed:1,min_zoom:super::oblique_road::VEHICLE_MIN_ZOOM,detail_zoom:20};
                if let Some(dem)=terrain.filter(|d|d.has_visibility()){
                    let Some(elevation)=ground(car.xy)else{continue};
                    if asset_contribution(dem,&opts,car.xy,elevation)==Contribution::Outside{stats.visibility_culled_assets+=1;continue}
                }
                // Synthetic decoration uses a separate neutral material key:
                // the car's painted model is not a textured asphalt face.
                // Never let an optional illustration crowd a mapped road out
                // of the render; the sampler already reserves the bulk of
                // mesh capacity for the source scene.
                let reserve=if tile.z>=opts.detail_zoom{2100}else{28};
                if mesh.triangles().len().saturating_add(reserve)>mesh.triangle_limit(){vehicles.limited=true;break;}
                if asset_budget.point_grounded_heading(&opts,car.xy,tile.z,super::oblique_road::vehicle_order(order),None,mesh,ground_sampler,Some(car.heading_deg))?{
                    stats.asset_instances+=1;stats.illustrative_vehicles+=1;
                }
            }
            if let Some(assets)=options.assets.as_ref().filter(|_|terrain.is_none_or(|d|d.allows_grounding())) {
                match &item.shape {
                    Shape::Polygon{rings,..} if !is_building&&assets.placement==Placement::Scatter=>{
                        let [x0,y0]=item.bounds.lower();let [x1,y1]=item.bounds.upper();
                        let tile_bounds=tile.padded_bounds(asset_pad(assets,tile.z,y0.abs().max(y1.abs())).min(pad));
                        let forest=assets.asset==super::scene_assets::Asset::ForestMix;
                        // Mapped scrub/heath is not a stand of full-height trees.
                        if forest&&(mesh.blender_forest_proxies().is_some()||forest_models_limited||mapped_ground!=GroundProfile::None){continue}
                        let target=if forest{&mut forest_mesh}else{&mut *mesh};
                        let result=if let Some(dem)=terrain.filter(|d|d.has_visibility()){
                            let culled=std::cell::Cell::new(0usize);
                            let contributes=|p,e|{let keep=asset_contribution(dem,assets,p,e)!=Contribution::Outside;if !keep{culled.set(culled.get()+1);}keep};
                            let result=asset_budget.scatter_grounded_filtered(assets,rings,tile_bounds,[x0,y0,x1,y1],tile.z,order,options.color,target,ground_sampler,Some(&contributes));
                            stats.visibility_culled_assets+=culled.get();result
                        }else{asset_budget.scatter_grounded(assets,rings,tile_bounds,[x0,y0,x1,y1],tile.z,order,options.color,target,ground_sampler)};
                        match result{
                            Ok(n)=>{if forest{forest_instances+=n;}else{stats.asset_instances+=n;}}
                            Err(e) if forest&&(e.to_string().contains("3D vegetation placement budget")||e.to_string().contains("3D vegetation instance budget")||e.to_string().contains("3D vegetation instance work exceeds admitted mesh capacity")||e.to_string().contains("3D triangle budget exceeded"))=>{
                                forest_models_limited=true;forest_mesh=r::Mesh::default();forest_instances=0;
                            }
                            Err(e)=>return Err(e),
                        }
                    },
                    Shape::Point(p) if assets.placement==Placement::Points=>{
                        let heading=feature_property(&item.properties,"heading_deg").and_then(numeric_property);
                        if !terrain.is_some_and(|d|d.has_visibility())&&matches!(assets.asset,super::scene_assets::Asset::Sedan|super::scene_assets::Asset::Van){
                            // Only nearby vehicles need an expensive high-detail mesh;
                            // conservative camera tilt <=60°, including relative DEM Z.
                            let extra=ground(*p).unwrap_or(0.).abs()*2./m;
                            let [a,b,c,d]=tile.padded_bounds((asset_pad(assets,tile.z,p[1])+extra).min(pad));
                            if p[0]<a||p[0]>c||p[1]<b||p[1]>d{continue}
                        }
                        if asset_budget.point_grounded_heading(assets,*p,tile.z,order,options.color,mesh,ground_sampler,heading)?{
                            stats.asset_instances+=1;
                            if assets.asset==super::scene_assets::Asset::Streetlight{stats.streetlight_models+=1;}
                        }
                    },_=>{}
                }
            }
        }
        // Only optional forest geometry can trigger this diagnostic. Previously a
        // large, otherwise complete flat CPU source mesh falsely reported a
        // missing forest on every non-forest layer. Honor its admitted byte-
        // budgeted capacity and keep the forest addition transactional.
        if forest_models_limited||(!forest_mesh.triangles().is_empty()
            &&mesh.triangles().len().saturating_add(forest_mesh.triangles().len())>mesh.triangle_limit()){
            stats.forest_model_limited_layers+=1;
        }else{
            for (i,t) in forest_mesh.triangles().iter().copied().enumerate(){
                if let Some(uv)=forest_mesh.foliage_uv(i){mesh.add_foliage(t,uv)?;}else{mesh.add(t)?;}
                mesh.set_foliage_face(mesh.triangles().len()-1,forest_mesh.foliage_face(i));
            }
            stats.asset_instances+=forest_instances;
        }
        if vehicles.limited{stats.illustrative_vehicle_limited_layers+=1;}
        Ok(())
    }
    /// Bounded visible geometry for MVT. Source attributes and ids are never
    /// serialized to the client or to the GDAL staging file. Scene parts are
    /// individual geometric features (multipart identity is not retained).
    pub fn mvt_geometry(&self, tile: Tile, style: &Style) -> Result<GeoJson> {
        self.mvt_geometry_inner(tile,style,&[],false)
    }
    /// Aggregate MVT encoder consumes already projected Web Mercator
    /// geometry and only explicitly operator-allowlisted scalar fields.
    /// The historical geometry-only endpoint retains its old contract.
    pub fn mvt_geometry_projected(&self,tile:Tile,style:&Style,fields:&[String])->Result<GeoJson>{
        anyhow::ensure!(fields.len()<=32,"aggregate MVT field budget exceeded");
        self.mvt_geometry_inner(tile,style,fields,true)
    }
    fn mvt_geometry_inner(&self,tile:Tile,style:&Style,fields:&[String],projected:bool)->Result<GeoJson>{
        style.validate()?;
        anyhow::ensure!(
            style.mvt_supported(tile.z),
            "style is not supported by the geometry-only MVT profile"
        );
        let [a, b, c, d] = tile.padded_bounds(crate::sources::MVT_BUFFER_PX);
        let mut parts = Vec::new();
        let mut coordinates = 0usize;
        for item in self
            .tree
            .locate_in_envelope_intersecting(&AABB::from_corners([a, b], [c, d]))
        {
            if !item.visible_at(style, tile.z) {
                continue;
            }
            let stroke = style.width > 0. && style.stroke[3] > 0.;
            let n = match &item.shape {
                Shape::Point(_) if style.radius > 0. && style.point[3] > 0. => 1,
                Shape::Line(points) if stroke => points.len(),
                Shape::Polygon { rings, .. } if stroke || style.fill[3] > 0. => {
                    rings.iter().map(Vec::len).sum()
                }
                _ => continue,
            };
            coordinates = coordinates.saturating_add(n);
            anyhow::ensure!(
                parts.len() < 20_000 && coordinates <= 250_000,
                "MVT geometry feature/coordinate budget exceeded; zoom in"
            );
            parts.push(item);
        }
        parts.sort_unstable_by_key(|i| i.order);
        let ll = |p: &[f64; 2]| if projected{p.to_vec()}else{crate::tile::unproject(*p).to_vec()};
        let mut features = Vec::with_capacity(parts.len());
        let line_tol = style.line_tolerance(tile.z) * metres_per_px(tile.z);
        for item in parts {
            let value = match &item.shape {
                Shape::Point(p) => Value::Point(ll(p)),
                Shape::Line(points) => {
                    Value::LineString(simplify_line(points, line_tol).iter().map(ll).collect())
                }
                Shape::Polygon { rings, .. } => {
                    let simplified = style.rules(tile.z).and_then(|r| {
                        simplify_polygon(rings, r.polygon_tolerance_px * metres_per_px(tile.z))
                    });
                    Value::Polygon(match simplified {
                        Some(ring) => vec![ring.iter().map(ll).collect()],
                        None => rings.iter().map(|r| r.iter().map(ll).collect()).collect(),
                    })
                }
            };
            features.push(geojson::Feature {
                bbox: None,
                geometry: Some(Geometry::new(value)),
                id: None,
                properties: Some(fields.iter().filter_map(|field|feature_property(&item.properties,field).map(|v|(field.clone(),v.clone()))).collect()),
                foreign_members: None,
            });
        }
        Ok(GeoJson::FeatureCollection(geojson::FeatureCollection {
            bbox: None,
            features,
            foreign_members: None,
        }))
    }
    fn point_label_anchor(
        style: &Style,
        z: u8,
        p: [f64; 2],
        height: i32,
        marker: Option<&MarkerLayout>,
        resolved: Option<&ResolvedGeometry>,
    ) -> [f64; 2] {
        let mut p = labels::world_pixel(z, p);
        let radius=resolved.map_or(style.radius,|v|if v.point_visible(){v.radius}else{0.});
        let outline=resolved.map_or(style.outline_extent(),|v|if v.point_visible(){v.outline_extent(style)}else{0.});
        let extent = if style
            .symbol
            .as_ref()
            .is_some_and(|s| matches!(s.anchor, SymbolAnchor::Bottom))
        {
            radius * 2.
        } else {
            radius
        };
        let stack_top=style.point_stack().map_or(-extent-outline,|v|v.stack_bounds([0.,0.]).map_or(0.,|b|b.lower()[1].min(0.)));
        let top = marker.map_or(stack_top, |m| {
            if m.visible() {
                (m.top() - style.outline_extent()).min(0.)
            } else {
                0.
            }
        });
        p[1] += top - 3. - height as f64 / 2.;
        p
    }
    fn civil_glyph(item: &Item, style: &Style, z: u8) -> Result<Option<&'static Glyph>> {
        if style.civil_symbols_historical {
            civil_symbols::historical::for_properties(&item.properties,z)
        } else if style.civil_symbols {
            civil_symbols::for_properties_theme(
                &item.properties,
                z,
                style.civil_symbols_monochrome,
                style.civil_symbols_fallback,
            )
        } else {
            Ok(None)
        }
    }
    fn point_priority(item: &Item, style: &Style, rules: &PointDeclutter) -> f64 {
        let field = rules
            .priority_field
            .as_ref()
            .or_else(|| style.label.as_ref().and_then(|l| l.priority_field.as_ref()));
        field
            .and_then(|k| feature_property(&item.properties, k))
            .and_then(numeric_property)
            .unwrap_or_else(|| {
                if style.civil_symbols {
                    Self::civil_glyph(item,style,22)
                    .ok()
                    .flatten()
                    .map_or(0., |g| g.rank)
                } else {
                    0.
                }
            })
    }
    // Shared by vertices and labels, computed entirely in global XYZ pixel
    // coordinates from the same padded immutable source selection.
    #[cfg(test)]
    fn point_visibility(
        &self,
        tile: Tile,
        style: &Style,
    ) -> Result<Option<std::collections::BTreeSet<usize>>> {
        self.point_visibility_with_marker(tile, style, None)
    }
    fn point_visibility_with_marker(
        &self,
        tile: Tile,
        style: &Style,
        marker: Option<&MarkerLayout>,
    ) -> Result<Option<std::collections::BTreeSet<usize>>> {
        let Some(rules) = style.declutter(tile.z) else {
            return Ok(None);
        };
        rules.validate()?;
        let label = style.label.as_ref().filter(|s| {
            s.active(tile.z) && matches!(s.placement, Placement::Auto | Placement::Point)
        });
        let pad = if let Some(label)=label {
            label.source_padding().max(POINT_TEXT_QUERY_PADDING)
        } else if marker.is_some() || style.civil_symbols {
            512.
        } else {
            POINT_ICON_QUERY_PADDING
        };
        let [a, b, c, d] = tile.padded_bounds(pad);
        let bounds = AABB::from_corners([a, b], [c, d]);
        let mut candidates = Vec::new();
        let mut layouts = BTreeMap::<(String,u32), Option<Arc<TextLayout>>>::new();
        let mut inspected = 0usize;
        for item in self.tree.locate_in_envelope_intersecting(&bounds) {
            inspected += 1;
            if inspected > 100_000 {
                return Err(crate::render_failure::RenderWorkLimit("collision_budget","point collision feature budget exceeded").into());
            }
            if !item.visible_at(style, tile.z) {
                continue;
            }
            let Shape::Point(p) = item.shape else {
                continue;
            };
            let glyph = Self::civil_glyph(item, style, tile.z)?;
            if style.civil_symbols && glyph.is_none() {
                continue;
            }
            let marker = glyph.map(|g| &g.layout).or(marker);
            let resolved=style.expressions.as_ref().map(|_|style.resolved_for_properties(&item.properties,tile.z));
            let radius=resolved.as_ref().map_or(style.radius,|v|v.radius);
            let outline=resolved.as_ref().map_or(style.outline_extent(),|v|v.outline_extent(style));
            let point_visible = marker.map_or(
                resolved.as_ref().map_or_else(||style.may_draw_points(),ResolvedGeometry::point_visible),
                MarkerLayout::visible,
            );
            let anchor = labels::world_pixel(tile.z, p);
            let mut boxes = Vec::with_capacity(2);
            if point_visible {
                if let Some(marker) = marker {
                    boxes.push(marker.outlined_bounds(anchor, style.point_outline.as_ref()));
                } else if let Some(bounds)=style.point_stack().and_then(|v|v.stack_bounds(anchor)) {
                    boxes.push(bounds);
                } else {
                    let mut center = anchor;
                    if style
                        .symbol
                        .as_ref()
                        .is_some_and(|s| matches!(s.anchor, SymbolAnchor::Bottom))
                    {
                        center[1] -= radius;
                    }
                    let radius = radius + outline;
                    boxes.push(AABB::from_corners(
                        [center[0] - radius, center[1] - radius],
                        [center[0] + radius, center[1] + radius],
                    ));
                }
            }
            let priority = Self::point_priority(item, style, rules);
            let mut text = String::new();
            let mut rank_key=item.stable_key;
            if let Some(s) = label {
                if let Some(value) =
                    s.text_for_properties(&item.properties)
                {
                    let size=s.size_for(&item.properties);
                    rank_key=label_rank_key(item.stable_key,s,&item.properties);
                    let layout_key=(value.clone(),size.to_bits());
                    if !layouts.contains_key(&layout_key) {
                        if layouts.len() >= MAX_CANDIDATES {
                            return Err(crate::render_failure::RenderWorkLimit("label_budget","point label text budget exceeded").into());
                        }
                        layouts.insert(layout_key.clone(), TextLayout::new_sized(&value, s,size)?.map(Arc::new));
                    }
                    if let Some(layout) = layouts[&layout_key].clone() {
                        text = value;
                        let c = Candidate::new(
                            s.displaced(Self::point_label_anchor(style, tile.z, p, layout.height, marker,resolved.as_ref())),
                            s.angle_for(&item.properties),
                            text.clone(),
                            priority,
                            rank_key,
                            layout,
                        );
                        boxes.push(c.bounds);
                    }
                }
            }
            if !boxes.is_empty() {
                // Bound before allocating the entire candidate collection.
                if candidates.len() >= 16_384 {
                    return Err(crate::render_failure::RenderWorkLimit("collision_budget","point collision candidate budget exceeded").into());
                }
                candidates.push(PointCandidate {
                    id: item.order,
                    key: rank_key,
                    priority,
                    anchor,
                    text,
                    boxes,
                });
            }
        }
        Ok(Some(declutter::select(candidates, rules.buffer_px)?))
    }
    fn building_contours(
        &self,
        items: &[&Item],
        tile: Tile,
        style: &Style,
        rules: &BuildingAggregation,
        mesh: &mut Vec<Vertex>,
    ) -> Result<std::collections::HashSet<usize>> {
        let m = metres_per_px(tile.z);
        let eligible = |i: &Item| {
            let lo = i.bounds.lower();
            let hi = i.bounds.upper();
            i.building
                && matches!(&i.shape,Shape::Polygon{rings,..} if rings.len()==1)
                && (hi[0] - lo[0]) <= rules.max_footprint_px * m
                && (hi[1] - lo[1]) <= rules.max_footprint_px * m
                && i.visible_at(style, tile.z)
        };
        let nearby = (rules.gap_px + 2. * rules.cell_px) * m;
        let categorical = style.feature_fill.is_some() && rules.separate_feature_fill;
        let mut grouped = std::collections::HashSet::new();
        let mut grids = BTreeMap::<Option<&str>, (BuildingGrid, [f32; 4])>::new();
        let mut checks = 0usize;
        // When the user explicitly opts in, any visible competing class in
        // the morphological neighborhood prevents a synthetic closure. This
        // is deliberately conservative; mixed-source footprints stay exact.
        let mut safe = std::collections::HashSet::new();
        if categorical {
            for item in items.iter().copied().filter(|i| eligible(i)) {
                if style.item_fill(item)[3] <= 0. {
                    continue;
                }
                let class = style.item_fill_category(item);
                let lo = item.bounds.lower();
                let hi = item.bounds.upper();
                let envelope = AABB::from_corners(
                    [lo[0] - nearby, lo[1] - nearby],
                    [hi[0] + nearby, hi[1] + nearby],
                );
                let mut competing = false;
                for i in self.tree.locate_in_envelope_intersecting(&envelope) {
                    checks += 1;
                    if checks > 2_000_000 {
                        return Err(crate::render_failure::RenderWorkLimit("geometry_budget","building aggregation neighbor budget exceeded").into());
                    }
                    if i.order != item.order && i.building && i.visible_at(style, tile.z)
                        && style.item_fill_category(i) != class
                    {
                        competing = true;
                        break;
                    }
                }
                if !competing {
                    safe.insert(item.order);
                }
            }
        }
        for item in items.iter().copied().filter(|i| eligible(i)) {
            if categorical && !safe.contains(&item.order) {
                continue;
            }
            let class = style.item_fill_category(item);
            let lo = item.bounds.lower();
            let hi = item.bounds.upper();
            let envelope = AABB::from_corners(
                [lo[0] - nearby, lo[1] - nearby],
                [hi[0] + nearby, hi[1] + nearby],
            );
            let mut has_neighbor = false;
            for i in self.tree.locate_in_envelope_intersecting(&envelope) {
                checks += 1;
                if checks > 2_000_000 {
                    return Err(crate::render_failure::RenderWorkLimit("geometry_budget","building aggregation neighbor budget exceeded").into());
                }
                if i.order != item.order && eligible(i)
                    && (!categorical || (safe.contains(&i.order) && style.item_fill_category(i) == class))
                {
                    has_neighbor = true;
                    break;
                }
            }
            if !has_neighbor {
                continue;
            }
            let Shape::Polygon { tri, .. } = &item.shape else {
                continue;
            };
            let (grid, _) = grids.entry(class).or_insert_with(|| {
                (BuildingGrid::new(rules, style.width), style.item_fill(item))
            });
            for t in tri.chunks_exact(3) {
                grid.triangle(
                    [tile.pixel(t[0]), tile.pixel(t[1]), tile.pixel(t[2])],
                    false,
                )?;
            }
            grouped.insert(item.order);
        }
        for (_, (mut grid, fill)) in grids {
            if rules.barrier_width_px > 0. {
                for i in items {
                    let kind = i.properties.get("kind").and_then(|v| v.as_str());
                    let barrier = matches!(kind, Some("road" | "water" | "waterway"))
                        || ["highway", "waterway", "water"].iter().any(|k| {
                            i.properties
                                .get(*k)
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| !s.is_empty() && s != "no")
                        })
                        || i.properties.get("natural").and_then(|v| v.as_str()) == Some("water");
                    if !barrier {
                        continue;
                    }
                    match &i.shape {
                        Shape::Line(points) => {
                            for seg in points.windows(2) {
                                grid.line_barrier(
                                    tile.pixel(seg[0]),
                                    tile.pixel(seg[1]),
                                    rules.barrier_width_px,
                                )?;
                            }
                        }
                        Shape::Polygon { tri, .. } => {
                            for t in tri.chunks_exact(3) {
                                grid.triangle(
                                    [tile.pixel(t[0]), tile.pixel(t[1]), tile.pixel(t[2])],
                                    true,
                                )?;
                            }
                        }
                        _ => {}
                    }
                }
            }
            let (fills, edges) = grid.contours();
            for [a, b, c, d] in fills {
                triangle(mesh, [a, b], [c, b], [a, d], fill);
                triangle(mesh, [c, b], [c, d], [a, d], fill);
                if mesh.len() > MAX_VERTICES {
                    return Err(crate::render_failure::RenderWorkLimit("geometry_budget","building aggregate fill exceeds vertex budget").into());
                }
            }
            if style.width > 0. && style.stroke[3] > 0. {
                let bounds = tile.bounds();
                let world = |p: [f64; 2]| [bounds[0] + p[0] * m, bounds[3] - p[1] * m];
                for [a, b] in edges {
                    line(mesh, &[world(a), world(b)], tile, style);
                    if mesh.len() > MAX_VERTICES {
                        return Err(crate::render_failure::RenderWorkLimit("geometry_budget","building aggregate outline exceeds vertex budget").into());
                    }
                }
            }
        }
        Ok(grouped)
    }
    pub(crate) fn shared_features(
        &self,
        tile: Tile,
        style: &Style,
        marker: Option<&MarkerLayout>,
        candidate_limit: usize,
    ) -> Result<Vec<SharedFeature>> {
        style.validate()?;
        if style.point_asset.is_some() && marker.is_none() {
            bail!("point image layout required for shared selection");
        }
        let labels = self.label_candidates_with_marker(tile, style, marker, false)?;
        let shared_padding=style.label.as_ref().filter(|s|s.active(tile.z))
            .map_or(SHARED_QUERY_PADDING,|s|s.source_padding().max(SHARED_QUERY_PADDING));
        let [a, b, c, d] = tile.padded_bounds(shared_padding);
        let bounds = AABB::from_corners([a, b], [c, d]);
        let mut point_labels = BTreeMap::new();
        let mut result = Vec::new();
        let mut inspected = 0usize;
        let point_ids: std::collections::BTreeSet<_> = self
            .tree
            .locate_in_envelope_intersecting(&bounds)
            .filter(|i| matches!(i.shape, Shape::Point(_)))
            .map(|i| i.order)
            .take(100_001)
            .collect();
        if point_ids.len() > 100_000 {
            return Err(crate::render_failure::RenderWorkLimit("overlay_budget","shared overlay point feature budget exceeded").into());
        }
        for c in labels {
            if c.owner.is_some_and(|o| point_ids.contains(&o)) {
                point_labels.insert(c.owner.unwrap(), c);
            } else {
                if result.len() >= candidate_limit {
                    return Err(crate::render_failure::RenderWorkLimit("overlay_budget","shared overlay feature candidate budget exceeded").into());
                }
                result.push(SharedFeature {
                    point: None,
                    point_paint: None,
                    civil_glyph: None,
                    anchor: c.anchor,
                    key: c.key,
                    priority: c.priority,
                    text: c.text.clone(),
                    boxes: vec![c.bounds],
                    label: Some(c),
                });
            }
        }
        for i in self.tree.locate_in_envelope_intersecting(&bounds) {
            inspected += 1;
            if inspected > 100_000 {
                return Err(crate::render_failure::RenderWorkLimit("overlay_budget","shared overlay feature budget exceeded").into());
            }
            if !i.visible_at(style, tile.z) {
                continue;
            }
            let Shape::Point(p) = i.shape else {
                continue;
            };
            let civil_glyph = Self::civil_glyph(i, style, tile.z)?;
            if style.civil_symbols && civil_glyph.is_none() {
                continue;
            }
            let marker = civil_glyph.map(|g| &g.layout).or(marker);
            let resolved=style.expressions.as_ref().map(|_|style.resolved_for_properties(&i.properties,tile.z));
            let radius=resolved.as_ref().map_or(style.radius,|v|v.radius);
            let outline=resolved.as_ref().map_or(style.outline_extent(),|v|v.outline_extent(style));
            let mark_visible = marker.map_or(
                resolved.as_ref().map_or_else(||style.may_draw_points(),ResolvedGeometry::point_visible),
                MarkerLayout::visible,
            );
            let anchor = labels::world_pixel(tile.z, p);
            let mut boxes = Vec::with_capacity(2);
            if mark_visible {
                if let Some(m) = marker {
                    boxes.push(m.outlined_bounds(anchor, style.point_outline.as_ref()));
                } else if let Some(bounds)=style.point_stack().and_then(|v|v.stack_bounds(anchor)) {
                    boxes.push(bounds);
                } else {
                    let mut center = anchor;
                    if style
                        .symbol
                        .as_ref()
                        .is_some_and(|s| matches!(s.anchor, SymbolAnchor::Bottom))
                    {
                        center[1] -= radius;
                    }
                    let r = radius + outline;
                    boxes.push(AABB::from_corners(
                        [center[0] - r, center[1] - r],
                        [center[0] + r, center[1] + r],
                    ));
                }
            }
            let label = point_labels.remove(&i.order);
            if let Some(c) = &label {
                boxes.push(c.bounds);
            }
            if boxes.is_empty() {
                continue;
            }
            // Explicit shared mode supersedes independent zoom gates: the configured
            // numeric importance field still applies to this selected layer bundle.
            let field = style
                .point_declutter
                .as_ref()
                .and_then(|v| v.priority_field.as_ref())
                .or_else(|| style.label.as_ref().and_then(|v| v.priority_field.as_ref()));
            let priority = field
                .and_then(|k| feature_property(&i.properties, k))
                .and_then(numeric_property)
                .unwrap_or_else(|| civil_glyph.map_or(0., |g| g.rank));
            if result.len() >= candidate_limit {
                return Err(crate::render_failure::RenderWorkLimit("overlay_budget","shared overlay feature candidate budget exceeded").into());
            }
            result.push(SharedFeature {
                point: mark_visible.then_some(p),
                point_paint: resolved,
                civil_glyph,
                anchor,
                key: if label.is_some(){style.label.as_ref().map_or(i.stable_key,|s|label_rank_key(i.stable_key,s,&i.properties))}else{i.stable_key},
                priority,
                text: label.as_ref().map_or_else(String::new, |v| v.text.clone()),
                boxes,
                label,
            });
        }
        Ok(result)
    }
    fn verify_measured_style(&self,style:&Style)->Result<()>{
        if self.native_measured{crate::mvt_decode::validate_native_measured_style(style)?;}Ok(())
    }
    pub fn vertices(&self, tile: Tile, style: &Style) -> Result<Vec<Vertex>> {
        self.vertices_masked(tile, style, 0)
    }
    /// mask_id is a one-based entry in the render's coverage atlas; zero is unmasked.
    pub fn vertices_masked(&self, tile: Tile, style: &Style, mask_id: u32) -> Result<Vec<Vertex>> {
        self.vertices_masked_impl(tile,style,mask_id,false,None)
    }
    /// Server CPU/CUDA ordinary polygons: bound each feature independently,
    /// preserving one ordered sample raster and the original complete source.
    /// No source simplification, dropped rings or per-feature RGBA compositing.
    pub fn vertices_masked_dense_polygons(&self,tile:Tile,style:&Style,mask_id:u32)->Result<Vec<Vertex>>{
        self.vertices_masked_impl(tile,style,mask_id,self.dense_polygon_eligible(style,mask_id),None)
    }
    fn dense_polygon_eligible(&self,style:&Style,mask_id:u32)->bool{
        self.metadata.polygon_parts>0&&self.metadata.point_parts==0&&self.metadata.line_parts==0
            &&mask_id==0&&style.spatial_mask.is_none()&&style.pattern.is_none()&&style.polygon_fills.is_none()
            &&style.hatch.is_none()&&style.casing.is_none()&&!style.has_dash()&&style.symbol_passes.is_none()
            &&style.building_aggregation.is_none()&&!style.line_grade&&!style.road_attributes
    }
    fn dense_line_eligible(&self,style:&Style,mask_id:u32)->bool{
        // A single independent stroke per source part, in authored order.
        // Casings/grade/road networks/symbol passes have cross-feature
        // ordering and retain their existing contract and physical limits.
        self.metadata.line_parts>0&&self.metadata.point_parts==0&&self.metadata.polygon_parts==0
            &&mask_id==0&&style.spatial_mask.is_none()&&style.pattern.is_none()&&style.polygon_fills.is_none()
            &&style.hatch.is_none()&&style.casing.is_none()&&!style.has_dash()&&style.symbol_passes.is_none()
            &&style.building_aggregation.is_none()&&!style.line_grade&&!style.road_attributes&&style.expressions.is_none()
    }
    /// CPU-only path for ordinary independent polygons or lines: preserve
    /// small meshes and stream large layers through one ordered sample raster.
    /// GPU, masks, and complex styles retain their original bounds.
    pub fn cpu_geometry_output(&self,tile:Tile,style:&Style,mask_id:u32)->Result<CpuGeometryOutput>{
        self.cpu_geometry_output_with_batch(tile,style,mask_id,CPU_ORDERED_BATCH_VERTICES,true)
    }
    /// Original polygon entrypoint retained for consumers; lines continue to
    /// use their legacy bounded mesh here. Server CPU routes opt in explicitly.
    pub fn cpu_polygon_output(&self,tile:Tile,style:&Style,mask_id:u32)->Result<CpuPolygonOutput>{
        self.cpu_geometry_output_with_batch(tile,style,mask_id,CPU_ORDERED_BATCH_VERTICES,false)
    }
    #[cfg(test)]
    fn cpu_polygon_output_with_batch(&self,tile:Tile,style:&Style,mask_id:u32,batch:usize)->Result<CpuPolygonOutput>{
        self.cpu_geometry_output_with_batch(tile,style,mask_id,batch,false)
    }
    fn cpu_geometry_output_with_batch(&self,tile:Tile,style:&Style,mask_id:u32,batch:usize,allow_lines:bool)->Result<CpuGeometryOutput>{
        let line=allow_lines&&self.dense_line_eligible(style,mask_id);
        if !line&&!self.dense_polygon_eligible(style,mask_id){
            return Ok(CpuGeometryOutput::Mesh(self.vertices_masked(tile,style,mask_id)?));
        }
        let mut raster=None;
        let mut count=0usize;
        let mut paint=|vertices:&[Vertex]|->Result<()>{
            if raster.is_none(){
                raster=Some(crate::cpu_raster::OrderedCpuRaster::new(tile.size()).map_err(|e|->anyhow::Error{
                    if e.kind()==std::io::ErrorKind::OutOfMemory{
                        crate::render_failure::RenderWorkLimit("geometry_budget","insufficient memory for ordered CPU samples").into()
                    }else{e.into()}
                })?);
            }
            raster.as_mut().unwrap().paint(vertices);
            count=count.saturating_add(vertices.len());
            Ok(())
        };
        let mesh=self.vertices_masked_impl(tile,style,mask_id,true,Some((batch,&mut paint)))?;
        if raster.is_some(){
            let mut raster=raster.unwrap();
            raster.paint(&mesh);
            let vertices=count.saturating_add(mesh.len());
            if line{tracing::info!(vertices,"ordered_cpu_line_raster");}
            else{tracing::info!(vertices,"ordered_cpu_polygon_raster");}
            Ok(CpuGeometryOutput::Raster(raster.finish()))
        }else{
            Ok(CpuGeometryOutput::Mesh(mesh))
        }
    }
    fn vertices_masked_impl(&self,tile:Tile,style:&Style,mask_id:u32,dense_features:bool,mut ordered:Option<(usize,&mut dyn FnMut(&[Vertex])->Result<()>)>)->Result<Vec<Vertex>>{
        self.verify_measured_style(style)?;
        style.validate()?;
        if style.line_grade {
            if !RoadNetworkMesh::can_group(self,style) || (style.symbol_passes.is_some() && mask_id!=0) {
                return Err(crate::render_failure::RenderStyleConflict("line grade ordering requires compatible line-only source geometry").into());
            }
            let mut network=RoadNetworkMesh::default();
            network.append_scene_masked(self,tile,style,mask_id)?;
            return Ok(network.finish());
        }
        if let Some(passes)=&style.symbol_passes {
            if mask_id!=0 || self.metadata.point_parts!=0 {return Err(crate::render_failure::RenderStyleConflict("symbol passes support line/polygon geometry without masks only").into());}
            return self.symbol_pass_vertices(tile,style,passes);
        }
        let mask = style.spatial_mask.as_ref();
        let [a, b, c, d] = tile.padded_bounds(style.geometry_padding());
        let effective = style.styled_at_zoom(tile.z);
        let style = &effective;
        let mut items: Vec<_> = self
            .tree
            .locate_in_envelope_intersecting(&AABB::from_corners([a, b], [c, d]))
            .take(if style.expressions.is_some(){100_001}else{usize::MAX})
            .collect();
        if style.expressions.is_some() && items.len()>100_000 {
            return Err(crate::render_failure::RenderWorkLimit("geometry_budget","style expression feature budget exceeded").into());
        }
        items.retain(|i| {
            i.visible_at(style, tile.z)
                && !((style.point_asset.is_some() || style.civil_symbols)
                    && matches!(i.shape, Shape::Point(_)))
        });
        let point_visibility = if style.point_asset.is_some() || style.civil_symbols {
            None
        } else {
            self.point_visibility_with_marker(tile, style, None)?
        };
        if let Some(visible) = &point_visibility {
            items.retain(|i| !matches!(i.shape, Shape::Point(_)) || visible.contains(&i.order));
        }
        items.sort_unstable_by_key(|i| i.order);
        // Label-led selection is already separate. Do not remove symbols on a
        // labelled layer until labels and marker thinning share one plan.
        if let Some(size) = style
            .rules(tile.z)
            .map(|r| r.point_cell_px)
            .filter(|n| *n > 0.)
            .filter(|_| {
                point_visibility.is_none()
                    && !style.label.as_ref().is_some_and(|l| l.active(tile.z))
            })
        {
            let mut selected = BTreeMap::<(i64, i64), (u64, usize)>::new();
            for i in &items {
                if let Shape::Point(p) = i.shape {
                    if style.expressions.is_some() && !style.resolved_for_properties(&i.properties,tile.z).point_visible() {
                        continue;
                    }
                    let key = point_cell(p, tile.z, size);
                    let candidate = (i.stable_key, i.order);
                    selected
                        .entry(key)
                        .and_modify(|v| *v = (*v).min(candidate))
                        .or_insert(candidate);
                }
            }
            items.retain(|i| match i.shape {
                Shape::Point(p) => {
                    selected.get(&point_cell(p, tile.z, size)) == Some(&(i.stable_key, i.order))
                }
                _ => true,
            });
        }
        let mut mesh = Vec::new();
        // Global pixel-aligned 4px cells avoid grouping across tile boundaries.
        // Only tagged, individually tiny buildings are eligible; isolated ones keep their geometry.
        let mut groups = std::collections::BTreeMap::<(i64, i64), Vec<(&Item, [f64; 4])>>::new();
        let mut grouped = if let Some(rules) = style.aggregate(tile.z) {
            self.building_contours(&items, tile, style, rules, &mut mesh)?
        } else {
            std::collections::HashSet::new()
        };
        if style.expressions.as_ref().is_none_or(|e|!e.affects_surfaces())
            && style.feature_fill.is_none()
            && style.spatial_mask.is_none()
            && style.building_aggregation.is_none()
            && style.generalize
            && style.pattern.is_none()
            && style.polygon_fills.is_none()
            && style.fill[3] > 0.
            && style.hatch.is_none()
            && style.casing.is_none()
            && !style.has_dash()
            && style.generalization.as_ref().map_or(tile.z <= 13, |r| {
                r.aggregate_buildings && tile.z <= r.max_zoom
            })
        {
            for item in &items {
                if !item.building
                    || !matches!(&item.shape, Shape::Polygon { rings, .. } if rings.len()==1)
                {
                    continue;
                }
                let low = item.bounds.lower();
                let high = item.bounds.upper();
                let b = [low[0], low[1], high[0], high[1]];
                if b[2] - b[0] > 2.5 * metres_per_px(tile.z)
                    || b[3] - b[1] > 2.5 * metres_per_px(tile.z)
                {
                    continue;
                }
                let cell = point_cell(
                    [(low[0] + high[0]) / 2., (low[1] + high[1]) / 2.],
                    tile.z,
                    4.,
                );
                groups.entry(cell).or_default().push((item, b));
            }
            for group in groups.values() {
                if group.len() < 2 {
                    continue;
                }
                let bounds = group.iter().fold(
                    [
                        f64::INFINITY,
                        f64::INFINITY,
                        f64::NEG_INFINITY,
                        f64::NEG_INFINITY,
                    ],
                    |acc, (_, b)| {
                        [
                            acc[0].min(b[0]),
                            acc[1].min(b[1]),
                            acc[2].max(b[2]),
                            acc[3].max(b[3]),
                        ]
                    },
                );
                if bounds[2] - bounds[0] > 5. * metres_per_px(tile.z)
                    || bounds[3] - bounds[1] > 5. * metres_per_px(tile.z)
                {
                    continue;
                }
                for (i, _) in group {
                    grouped.insert(i.order);
                }
                let [a, b, c, d] = bounds;
                let lo = tile.pixel([a, b]);
                let hi = tile.pixel([c, d]);
                triangle(&mut mesh, [lo[0], hi[1]], hi, lo, style.fill);
                triangle(&mut mesh, hi, [hi[0], lo[1]], lo, style.fill);
                if style.width > 0. && style.stroke[3] > 0. {
                    line(
                        &mut mesh,
                        &[[a, b], [a, d], [c, d], [c, b], [a, b]],
                        tile,
                        style,
                    );
                }
            }
        }
        // All line casings first, so intersecting inner lanes join rather than being
        // arbitrarily interrupted by a subsequent feature's casing.
        let casing = style.casing.as_ref().map(|c| {
            let mut s = style.clone();
            s.width = c.width;
            s.stroke = c.color;
            s.casing = None;
            s
        });
        let line_tol = style.line_tolerance(tile.z) * metres_per_px(tile.z);
        if style.road_attributes {
            let mut network = RoadNetworkMesh::default();
            network.add_items(&items, tile, style, mask_id)?;
            mesh.extend(network.finish());
        }
        let mut line_reuse=LineReuse::default();
        if let Some(outer) = casing.as_ref().filter(|_| !style.road_attributes) {
            for item in &items {
                if let Shape::Line(points) = &item.shape {
                    let prepared=simplify_line(points,line_tol);
                    line_measured(&mut mesh,&prepared,tile,outer,item.native_measure.as_deref());
                    line_reuse.remember(item.order,points.len(),line_tol,prepared);
                    if mesh.len() > MAX_VERTICES {
                        return Err(crate::render_failure::RenderWorkLimit("geometry_budget","tile exceeds casing vertex budget").into());
                    }
                }
            }
        }
        let mut hatch_work = 0usize;
        let mut polygon_fill_work=0usize;
        // One style copy per tile, not per feature; the legacy path borrows
        // the unchanged effective style and emits the same vertex sequence.
        let mut resolved_style=style.expressions.as_ref().map(|_|{
            let mut s=style.clone();
            s.expressions=None;
            s
        });
        let mut feature_mesh=Vec::new();
        for item in items {
            if grouped.contains(&item.order) {
                continue;
            }
            if let Some(appearance)=&mut resolved_style {
                let v=style.resolved_for_properties(&item.properties,tile.z);
                appearance.fill=v.fill;appearance.stroke=v.stroke;appearance.point=v.point;
                appearance.width=v.width;appearance.radius=v.radius;
                if let (Some(outline),Some(color))=(&mut appearance.point_outline,v.point_outline_color) {
                    outline.color=color;
                }
            }
            let style=resolved_style.as_ref().unwrap_or(style);
            {
            let mut mesh=if dense_features{&mut feature_mesh}else{&mut mesh};
            match &item.shape {
                Shape::Point(p) => point_symbol(&mut mesh, tile.pixel(*p), style, tile.size()),
                Shape::Line(l) => {
                    if !style.road_attributes {
                        let start = mesh.len();
                        let prepared=line_reuse.take(item.order).unwrap_or_else(||simplify_line(l,line_tol));
                        line_measured(&mut mesh,&prepared,tile,style,item.native_measure.as_deref());
                        mark_mask(
                            &mut mesh[start..],
                            mask_id,
                            mask.and_then(|m| m.inside_stroke),
                        );
                    }
                }
                Shape::Polygon { rings, tri } => {
                    // Approximation is explicitly opted in for standalone surfaces only.
                    // Preserve holes, hatch/dash phase and composite/pattern geometry.
                    let reduced = style
                        .rules(tile.z)
                        .filter(|_| {
                            style.pattern.is_none()
                                && style.polygon_fills.is_none()
                                && style.hatch.is_none()
                                && style.casing.is_none()
                                && !style.has_dash()
                        })
                        .and_then(|r| {
                            simplify_polygon(rings, r.polygon_tolerance_px * metres_per_px(tile.z))
                        })
                        .and_then(|ring| {
                            let flat: Vec<_> =
                                ring[..ring.len() - 1].iter().flat_map(|p| *p).collect();
                            let indices = earcutr::earcut(&flat, &[], 2).ok()?;
                            if indices.is_empty() {
                                return None;
                            }
                            Some((
                                vec![ring.clone()],
                                indices.into_iter().map(|i| ring[i]).collect::<Vec<_>>(),
                            ))
                        });
                    let (rings, tri) = reduced.as_ref().map_or((rings, tri), |(r, t)| (r, t));
                    let fill = style.item_fill(item);
                    if let Some(components)=&style.polygon_fills {
                        polygon_fill::draw_stack(&mut mesh,tri,tile,components,&mut polygon_fill_work,&mut hatch_work)?;
                    } else if fill[3] > 0. {
                        let start = mesh.len();
                        for q in tri.chunks_exact(3) {
                            clipped_triangle(
                                &mut mesh,
                                tile.pixel(q[0]),
                                tile.pixel(q[1]),
                                tile.pixel(q[2]),
                                fill,
                                tile.size(),
                            )
                        }
                        mark_mask(
                            &mut mesh[start..],
                            mask_id,
                            mask.and_then(|m| m.inside_fill),
                        );
                    }
                    if let Some(hatch) = &style.hatch {
                        if hatch.color[3] > 0. {
                            for q in tri.chunks_exact(3) {
                                hatch_triangle(
                                    &mut mesh,
                                    [tile.pixel(q[0]), tile.pixel(q[1]), tile.pixel(q[2])],
                                    tile,
                                    hatch,
                                    &mut hatch_work,
                                )?;
                            }
                        }
                    }
                    for ring in rings {
                        if let Some(outer) = casing.as_ref() {
                            line(&mut mesh, ring, tile, outer);
                        }
                        let start = mesh.len();
                        line(&mut mesh, ring, tile, style);
                        mark_mask(
                            &mut mesh[start..],
                            mask_id,
                            mask.and_then(|m| m.inside_stroke),
                        );
                    }
                }
            }
            if mesh.len() > MAX_VERTICES {
                return Err(crate::render_failure::RenderWorkLimit("geometry_budget","tile or individual feature exceeds vertex budget").into())
            }
            }
            if dense_features{
                if let Some((batch,paint))=ordered.as_mut(){
                    // A nonempty next feature would cross the cross-layer batch
                    // boundary. Flush ordered triangles without resolving samples.
                    if !mesh.is_empty() && !feature_mesh.is_empty() && mesh.len().saturating_add(feature_mesh.len())>*batch{
                        paint(&mesh)?;
                        mesh.clear();
                    }
                } else if mesh.len().saturating_add(feature_mesh.len())>MAX_DENSE_POLYGON_VERTICES{
                    return Err(crate::render_failure::RenderWorkLimit("geometry_budget","dense polygon tile exceeds bounded ordered mesh budget").into());
                }
                mesh.append(&mut feature_mesh);
            }
        }
        Ok(mesh)
    }
    /// One source query and deterministic feature order. Every pass is drawn
    /// across all its matching features before the next pass starts. Labels
    /// remain in the existing separate overlay and are not repeated per pass.
    fn symbol_pass_vertices(&self,tile:Tile,style:&Style,passes:&[SymbolPass])->Result<Vec<Vertex>> {
        let [a,b,c,d]=tile.padded_bounds(style.geometry_padding());
        let mut items=self.tree.locate_in_envelope_intersecting(&AABB::from_corners([a,b],[c,d]))
            .take(100_001).collect::<Vec<_>>();
        if !(items.len()<=100_000) {return Err(crate::render_failure::RenderWorkLimit("geometry_budget","symbol pass feature budget exceeded").into());}
        items.retain(|i|i.visible_at(style,tile.z));
        items.sort_unstable_by_key(|i|i.order);
        let mut paint=style.clone();
        paint.symbol_passes=None;
        let mut mesh=Vec::new();
        let mut coordinate_work=0usize;
        for pass in passes {
            if tile.z<pass.min_zoom || tile.z>pass.max_zoom {continue;}
            paint.fill=pass.fill;paint.stroke=pass.stroke;paint.width=pass.width;paint.dash=pass.dash;
            let line_tol=paint.line_tolerance(tile.z)*metres_per_px(tile.z);
            let fill=paint.fill[3]>0.;
            let stroke=paint.width>0. && paint.stroke[3]>0.;
            if !fill && !stroke {continue;}
            for item in &items {
                if !pass.matches(&item.properties,tile.z) {continue;}
                let count=match &item.shape {
                    Shape::Line(points)=>points.len(),
                    Shape::Polygon{rings,tri}=>rings.iter().map(Vec::len).sum::<usize>().saturating_add(tri.len()),
                    Shape::Point(_)=>0,
                };
                coordinate_work=coordinate_work.saturating_add(count);
                if !(coordinate_work<=12_000_000) {return Err(crate::render_failure::RenderWorkLimit("geometry_budget","symbol pass coordinate budget exceeded").into());}
                match &item.shape {
                    Shape::Line(points) => if stroke {line_measured(&mut mesh,&simplify_line(points,line_tol),tile,&paint,item.native_measure.as_deref());},
                    Shape::Polygon{rings,tri} => {
                        let reduced=paint.rules(tile.z).filter(|_|!paint.has_dash())
                            .and_then(|r|simplify_polygon(rings,r.polygon_tolerance_px*metres_per_px(tile.z)))
                            .and_then(|ring|{
                                let flat=ring[..ring.len()-1].iter().flat_map(|p|*p).collect::<Vec<_>>();
                                let indices=earcutr::earcut(&flat,&[],2).ok()?;
                                if indices.is_empty(){return None;}
                                Some((vec![ring.clone()],indices.into_iter().map(|i|ring[i]).collect::<Vec<_>>()))
                            });
                        let (rings,tri)=reduced.as_ref().map_or((rings,tri),|(r,t)|(r,t));
                        if fill {
                            for q in tri.chunks_exact(3){
                                clipped_triangle(&mut mesh,tile.pixel(q[0]),tile.pixel(q[1]),tile.pixel(q[2]),paint.fill,tile.size());
                                if !(mesh.len()<=MAX_VERTICES) {return Err(crate::render_failure::RenderWorkLimit("geometry_budget","symbol pass vertex budget exceeded").into());}
                            }
                        }
                        if stroke {for ring in rings {
                            line(&mut mesh,ring,tile,&paint);
                            if !(mesh.len()<=MAX_VERTICES) {return Err(crate::render_failure::RenderWorkLimit("geometry_budget","symbol pass vertex budget exceeded").into());}
                        }}
                    }
                    Shape::Point(_)=>unreachable!("point source rejected before pass rendering"),
                }
                if !(mesh.len()<=MAX_VERTICES) {return Err(crate::render_failure::RenderWorkLimit("geometry_budget","symbol pass vertex budget exceeded").into());}
            }
        }
        Ok(mesh)
    }
    pub fn spatial_mask_vertices(&self, tile: Tile, source: &MaskSource) -> Result<Vec<Vertex>> {
        let [a, b, c, d] = tile.padded_bounds(source.padding(tile.z));
        let mut mesh = Vec::new();
        for item in self
            .tree
            .locate_in_envelope_intersecting(&AABB::from_corners([a, b], [c, d]))
        {
            let Shape::Polygon { rings, tri } = &item.shape else {
                continue;
            };
            if let Some(filter) = &source.filter {
                // Missing values never match either operator. Exact textual tags,
                // or JSON scalar values converted to their textual representation.
                let Some(value) = feature_property(&item.properties, &filter.field) else {
                    continue;
                };
                let matched = match value {
                    serde_json::Value::String(v) => filter.values.contains(v),
                    serde_json::Value::Number(v) => filter.values.contains(&v.to_string()),
                    serde_json::Value::Bool(v) => filter.values.contains(&v.to_string()),
                    _ => continue,
                };
                if matched != (filter.op == MaskOperator::In) {
                    continue;
                }
            }
            for q in tri.chunks_exact(3) {
                clipped_triangle(
                    &mut mesh,
                    tile.pixel(q[0]),
                    tile.pixel(q[1]),
                    tile.pixel(q[2]),
                    [1.; 4],
                    tile.size(),
                );
                if mesh.len() > MAX_VERTICES {
                    return Err(crate::render_failure::RenderWorkLimit("mask_budget","spatial mask vertex budget exceeded").into());
                }
            }
            if source.buffer_m > 0. {
                // Radius is constant for this feature across all tiles, including
                // high latitude scale correction. Cap the screen guard at 128 px.
                let radius = (source.buffer_m * (item.bounds.center()[1] / 6378137.).cosh()
                    / metres_per_px(tile.z))
                .min(MAX_BUFFER_PX);
                if radius >= 0.125 {
                    let buffer = Style {
                        width: radius * 2.,
                        stroke: [1.; 4],
                        line_options: Some(LineOptions::default()),
                        ..Style::default()
                    };
                    for ring in rings {
                        line(&mut mesh, ring, tile, &buffer);
                        if mesh.len() > MAX_VERTICES {
                            return Err(crate::render_failure::RenderWorkLimit("mask_budget","spatial mask vertex budget exceeded").into());
                        }
                    }
                }
            }
        }
        Ok(mesh)
    }
    /// Identical polygon coverage for texture fills on both backends. Holes
    /// are already excluded by earcut; no stroke/point/line enters this mask.
    pub fn polygon_coverage(&self, tile: Tile) -> Result<Vec<Vertex>> {
        self.polygon_coverage_with_style(tile, &Style::default())
    }
    pub fn polygon_coverage_with_style(&self, tile: Tile, style: &Style) -> Result<Vec<Vertex>> {
        let [a, b, c, d] = tile.padded_bounds(1.0);
        let mut mesh = Vec::new();
        for item in self
            .tree
            .locate_in_envelope_intersecting(&AABB::from_corners([a, b], [c, d]))
        {
            if !item.visible_at(style, tile.z) {
                continue;
            }
            if let Shape::Polygon { tri, .. } = &item.shape {
                for q in tri.chunks_exact(3) {
                    clipped_triangle(
                        &mut mesh,
                        tile.pixel(q[0]),
                        tile.pixel(q[1]),
                        tile.pixel(q[2]),
                        [1.; 4],
                        tile.size(),
                    );
                    if mesh.len() > MAX_VERTICES {
                        return Err(crate::render_failure::RenderWorkLimit("pattern_budget","pattern coverage vertex budget exceeded").into());
                    }
                }
            }
        }
        Ok(mesh)
    }
    /// Overlay actual sanitized image assets (resolved by the owning App) above vector geometry.
    pub fn paint_markers(
        &self,
        tile: Tile,
        style: &Style,
        layout: &MarkerLayout,
        pixels: &image::RgbaImage,
        rgba: &mut [u8],
    ) -> Result<usize> {
        style.validate()?;
        if style.point_asset.is_none() {
            bail!("point image style required");
        }
        if !layout.visible() {
            return Ok(0);
        }
        let visibility = self.point_visibility_with_marker(tile, style, Some(layout))?;
        let [a, b, c, d] = tile.padded_bounds(style.geometry_padding());
        let selection = AABB::from_corners([a, b], [c, d]);
        let mut points = Vec::new();
        let mut inspected = 0usize;
        for item in self.tree.locate_in_envelope_intersecting(&selection) {
            inspected += 1;
            if inspected > 100_000 {
                return Err(crate::render_failure::RenderWorkLimit("geometry_budget","point image feature budget exceeded").into());
            }
            if !item.visible_at(style, tile.z) {
                continue;
            }
            if let Shape::Point(p) = item.shape {
                if visibility
                    .as_ref()
                    .is_some_and(|v| !v.contains(&item.order))
                {
                    continue;
                }
                points.push((item, p));
            }
        }
        // Preserve the optional older cell thinning when no priority rule or active labels.
        if let Some(size) = style
            .rules(tile.z)
            .map(|r| r.point_cell_px)
            .filter(|n| *n > 0.)
            .filter(|_| {
                visibility.is_none() && !style.label.as_ref().is_some_and(|l| l.active(tile.z))
            })
        {
            let mut selected = BTreeMap::<(i64, i64), (u64, usize)>::new();
            for (i, p) in &points {
                let k = point_cell(*p, tile.z, size);
                let v = (i.stable_key, i.order);
                selected
                    .entry(k)
                    .and_modify(|q| *q = (*q).min(v))
                    .or_insert(v);
            }
            points.retain(|(i, p)| {
                selected.get(&point_cell(*p, tile.z, size)) == Some(&(i.stable_key, i.order))
            });
        }
        // Stable overlay stacking for the same set of points even if the source order changes.
        points.sort_by(|(a, p), (b, q)| {
            a.stable_key
                .cmp(&b.stable_key)
                .then_with(|| p[0].total_cmp(&q[0]))
                .then_with(|| p[1].total_cmp(&q[1]))
        });
        let mut work = 0usize;
        let mut painted = 0usize;
        for (_, p) in points {
            if layout.paint_outlined(
                pixels,
                labels::world_pixel(tile.z, p),
                tile,
                rgba,
                &mut work,
                style.point_outline.as_ref(),
            )? {
                painted += 1;
            }
        }
        Ok(painted)
    }
    /// Paint classified civil signs with the same per-feature icon/text collision
    /// selection as the single-image mode. No geometry or guessed features added.
    pub fn paint_civil_symbols(&self, tile: Tile, style: &Style, rgba: &mut [u8]) -> Result<usize> {
        if !style.civil_symbols {
            return Ok(0);
        }
        style.validate()?;
        let visibility = self.point_visibility_with_marker(tile, style, None)?;
        let [a, b, c, d] = tile.padded_bounds(style.geometry_padding());
        let bounds = AABB::from_corners([a, b], [c, d]);
        let mut points = Vec::new();
        let mut inspected = 0usize;
        for i in self.tree.locate_in_envelope_intersecting(&bounds) {
            inspected += 1;
            if inspected > 100_000 {
                return Err(crate::render_failure::RenderWorkLimit("geometry_budget","civil symbol feature budget exceeded").into());
            }
            if !i.visible_at(style, tile.z) {
                continue;
            }
            let Shape::Point(p) = i.shape else { continue };
            if visibility.as_ref().is_some_and(|v| !v.contains(&i.order)) {
                continue;
            }
            if let Some(g) = Self::civil_glyph(i, style, tile.z)? {
                points.push((i.stable_key, p, g));
            }
        }
        points.sort_by(|(a, p, _), (b, q, _)| {
            a.cmp(b)
                .then_with(|| p[0].total_cmp(&q[0]))
                .then_with(|| p[1].total_cmp(&q[1]))
        });
        let mut work = 0usize;
        let mut painted = 0;
        for (_, p, g) in points {
            if g.layout.paint_outlined(
                &g.pixels,
                labels::world_pixel(tile.z, p),
                tile,
                rgba,
                &mut work,
                style.point_outline.as_ref(),
            )? {
                painted += 1;
            }
        }
        Ok(painted)
    }
    /// Composite glyphs onto a straight-RGBA CPU or GPU tile. Both
    /// backends share exactly the same label placement/rasterizer.
    pub fn paint_labels(&self, tile: Tile, style: &Style, rgba: &mut [u8]) -> Result<usize> {
        self.paint_labels_with_marker(tile, style, None, rgba)
    }
    pub fn paint_labels_with_marker(
        &self,
        tile: Tile,
        style: &Style,
        marker: Option<&MarkerLayout>,
        rgba: &mut [u8],
    ) -> Result<usize> {
        if style.point_asset.is_some() && marker.is_none() {
            bail!("point image asset layout required");
        }
        let Some(s) = style.label.as_ref().filter(|s| s.active(tile.z)) else {
            return Ok(0);
        };
        s.validate()?;
        let candidates = self.label_candidates_with_marker(tile, style, marker, true)?;
        labels::paint_candidates_with_buffer(
            candidates,
            s,
            style.declutter(tile.z).map_or(0., |r| r.buffer_px),
            labels::tile_origin(tile),
            tile.size() as usize,
            tile.size() as usize,
            rgba,
        )
    }
    #[cfg(test)]
    fn label_candidates(&self, tile: Tile, style: &Style) -> Result<Vec<Candidate>> {
        self.label_candidates_with_marker(tile, style, None, true)
    }
    fn label_candidates_with_marker(
        &self,
        tile: Tile,
        style: &Style,
        marker: Option<&MarkerLayout>,
        preselect_points: bool,
    ) -> Result<Vec<Candidate>> {
        self.verify_measured_style(style)?;
        let Some(s) = style.label.as_ref().filter(|s| s.active(tile.z)) else {
            return Ok(Vec::new());
        };
        let padding=s.query_padding();
        let [a, b, c, d] = tile.padded_bounds(padding);
        let bounds = AABB::from_corners([a, b], [c, d]);
        let search = labels::tile_search_rect(tile,padding);
        let mut candidates = Vec::new();
        let point_visibility = if preselect_points {
            self.point_visibility_with_marker(tile, style, marker)?
        } else {
            None
        };
        // Keep only a tile-local bounded layout cache. Layout doesn't depend
        // on which tile was requested; shared multiparts reuse text metrics.
        let mut layouts = BTreeMap::<(String,u32), Option<Arc<TextLayout>>>::new();
        let mut curve_runs=BTreeMap::<(String,u32),Option<Arc<labels::CurveRun>>>::new();
        let mut shaped_glyphs=0usize;
        let mut inspected = 0usize;
        for item in self.tree.locate_in_envelope_intersecting(&bounds) {
            inspected += 1;
            if inspected > 100_000 {
                return Err(crate::render_failure::RenderWorkLimit("label_budget","label feature budget exceeded").into());
            }
            if !item.visible_at(style, tile.z)
                || matches!(item.shape, Shape::Point(_))
                    && point_visibility
                        .as_ref()
                        .is_some_and(|v| !v.contains(&item.order))
            {
                continue;
            }
            let glyph = if matches!(item.shape, Shape::Point(_)) {
                Self::civil_glyph(item, style, tile.z)?
            } else {
                None
            };
            if style.civil_symbols && matches!(item.shape, Shape::Point(_)) && glyph.is_none() {
                continue;
            }
            let marker = glyph.map(|g| &g.layout).or(marker);
            let kind = match &item.shape {
                Shape::Point(_) => Placement::Point,
                Shape::Line(_) => Placement::Line,
                Shape::Polygon { .. } => Placement::Polygon,
            };
            if s.placement != Placement::Auto && s.placement != kind {
                continue;
            }
            let mut selected_text =
                s.primary_text_for_properties(&item.properties);
            if style.road_attributes && s.field == "name" && s.field_format.is_none() {
                let reference = road_tag(item, "ref");
                if !reference.is_empty() {
                    let name = selected_text.as_deref().unwrap_or("");
                    let label = if tile.z <= 14 || name.is_empty() || name == reference {
                        reference.to_owned()
                    } else {
                        format!("{name} · {reference}")
                    };
                    selected_text = s.text(&serde_json::Value::String(label)).or(selected_text);
                }
            }
            let Some(text) = s.append_lines(selected_text,&item.properties) else {
                continue;
            };
            let size=s.size_for(&item.properties);
            let rotation=s.angle_for(&item.properties);
            let priority = if let Some(rules) = style
                .declutter(tile.z)
                .filter(|_| matches!(item.shape, Shape::Point(_)))
            {
                Self::point_priority(item, style, rules)
            } else {
                s.priority_field
                    .as_ref()
                    .and_then(|key| feature_property(&item.properties, key))
                    .and_then(numeric_property)
                    .unwrap_or(0.)
            };
            let key = hash_bytes(label_rank_key(item.stable_key,s,&item.properties), text.as_bytes());
            if s.line_layout==labels::LineLabelLayout::FollowCurve {
                let Shape::Line(points)=&item.shape else{continue;};
                let layout_key=(text.clone(),size.to_bits());
                if !curve_runs.contains_key(&layout_key){
                    if curve_runs.len()>=MAX_CANDIDATES{return Err(crate::render_failure::RenderWorkLimit("label_budget","curved label text budget exceeded").into());}
                    let run=labels::CurveRun::shape(&text,s,size)?;
                    shaped_glyphs=shaped_glyphs.saturating_add(run.as_ref().map_or(0,labels::CurveRun::glyph_count));
                    if shaped_glyphs>100_000{return Err(crate::render_failure::RenderWorkLimit("label_budget","curved label shaped glyph budget exceeded").into());}
                    curve_runs.insert(layout_key.clone(),run.map(Arc::new));
                }
                let Some(run)=curve_runs[&layout_key].as_ref()else{continue;};
                let tol=if style.rules(tile.z).is_some(){style.line_tolerance(tile.z)*metres_per_px(tile.z)}else{0.};
                let simplified=simplify_line(points,tol);
                let Some(path)=labels::CurvePath::new(&simplified,tile.z)else{continue;};
                // Reuse the existing global complete-feature anchor phase and
                // clipped search, but sample actual per-cluster path tangents.
                line_label_anchors(&simplified,tile.z,search,run.width as f64,s.repeat_distance,&mut |_anchor,_angle,part,distance|{
                    if let Some(curve)=path.place(run,distance,s){
                        if candidates.len()>=MAX_CANDIDATES{return Err(crate::render_failure::RenderWorkLimit("label_budget","curved label candidate budget exceeded").into());}
                        let mut candidate=Candidate::new_curve(curve,text.clone(),priority,hash_bytes(key,&part.to_le_bytes()),run);
                        candidate.owner=Some(item.order);candidates.push(candidate);
                    }
                    Ok(())
                })?;
                continue;
            }
            let layout_key=(text.clone(),size.to_bits());
            if !layouts.contains_key(&layout_key) {
                if layouts.len() >= MAX_CANDIDATES {
                    return Err(crate::render_failure::RenderWorkLimit("label_budget","label text budget exceeded").into());
                }
                layouts.insert(layout_key.clone(), TextLayout::new_sized(&text, s,size)?.map(Arc::new));
            }
            let Some(layout) = layouts[&layout_key].clone() else {
                continue;
            };
            let mut add = |anchor: [f64; 2], angle: f64, part: u64, _distance:f64| -> Result<()> {
                let anchor=s.displaced(anchor);
                let angle=angle+rotation;
                if labels::point_in_rect(anchor, search) {
                    if candidates.len() >= MAX_CANDIDATES {
                        return Err(crate::render_failure::RenderWorkLimit("label_budget","label candidate budget exceeded").into());
                    }
                    let mut candidate = Candidate::new(
                        anchor,
                        angle,
                        text.clone(),
                        priority,
                        hash_bytes(key, &part.to_le_bytes()),
                        layout.clone(),
                    );
                    candidate.owner = Some(item.order);
                    candidates.push(candidate);
                }
                Ok(())
            };
            match &item.shape {
                Shape::Point(p) => {
                    let resolved=style.expressions.as_ref().map(|_|style.resolved_for_properties(&item.properties,tile.z));
                    add(
                        Self::point_label_anchor(style, tile.z, *p, layout.height, marker,resolved.as_ref()),
                        0.,
                        0,
                        0.,
                    )?;
                }
                Shape::Polygon { .. } => {
                    if let Some(p) = item.polygon_anchor {
                        add(labels::world_pixel(tile.z, p), 0., 0, 0.)?;
                    }
                }
                Shape::Line(points) => {
                    let tol = if style.rules(tile.z).is_some() {
                        style.line_tolerance(tile.z) * metres_per_px(tile.z)
                    } else {
                        0.
                    };
                    line_label_anchors_measured(
                        &simplify_line(points, tol),
                        tile.z,
                        search,
                        layout.width as f64,
                        s.repeat_distance,
                        item.native_measure.as_deref(),
                        &mut add,
                    )?;
                }
            }
        }
        Ok(candidates)
    }
}
fn label_rank_key(key:u64,s:&LabelStyle,props:&geojson::JsonObject)->u64 {
    // When otherwise identical features carry distinct dynamic typography,
    // ensure collision ties do not depend on source row traversal order.
    if s.size_field.is_some()||s.angle_field.is_some(){
        hash_bytes(hash_bytes(key,&s.size_for(props).to_bits().to_le_bytes()),&s.angle_for(props).to_bits().to_le_bytes())
    }else{key}
}
fn hash_bytes(mut key: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        key = (key ^ *b as u64).wrapping_mul(0x100000001b3);
    }
    key
}
fn interior_centroid(rings: &[Vec<[f64; 2]>], tri: &[[f64; 2]]) -> Option<[f64; 2]> {
    // Use a translated origin to preserve sub-metre precision in EPSG:3857.
    let origin = *tri.first()?;
    let mut total = 0.;
    let mut sum = [0., 0.];
    let mut best = (0., origin);
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    for t in tri.chunks_exact(3) {
        let area = cross(t[0], t[1], t[2]).abs();
        if area <= 0. {
            continue;
        }
        let center = [
            (t[0][0] + t[1][0] + t[2][0]) / 3.,
            (t[0][1] + t[1][1] + t[2][1]) / 3.,
        ];
        if area > best.0 {
            best = (area, center);
        }
        sum[0] += (center[0] - origin[0]) * area;
        sum[1] += (center[1] - origin[1]) * area;
        total += area;
    }
    if total <= 0. {
        return None;
    }
    let center = [origin[0] + sum[0] / total, origin[1] + sum[1] / total];
    // Centroid of a concave shape or a polygon with holes can be outside.
    // The existing earcut triangles represent the real filled interior.
    let contains = |ring: &[[f64; 2]]| {
        let mut inside = false;
        for seg in ring.windows(2) {
            let a = seg[0];
            let b = seg[1];
            if (a[1] > center[1]) != (b[1] > center[1])
                && center[0] < (b[0] - a[0]) * (center[1] - a[1]) / (b[1] - a[1]) + a[0]
            {
                inside = !inside;
            }
        }
        inside
    };
    let inside =
        rings.first().is_some_and(|r| contains(r)) && !rings.iter().skip(1).any(|r| contains(r));
    Some(if inside { center } else { best.1 })
}
fn clip_rect(a: [f64; 2], b: [f64; 2], r: [f64; 4]) -> Option<(f64, f64)> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let (mut lo, mut hi): (f64, f64) = (0., 1.);
    for (p, q) in [
        (-dx, a[0] - r[0]),
        (dx, r[2] - a[0]),
        (-dy, a[1] - r[1]),
        (dy, r[3] - a[1]),
    ] {
        if p == 0. {
            if q < 0. {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0. {
                lo = lo.max(t);
            } else {
                hi = hi.min(t);
            }
            if lo > hi {
                return None;
            }
        }
    }
    Some((lo, hi))
}
fn line_label_anchors<F>(
    points: &[[f64; 2]],
    z: u8,
    search: [f64; 4],
    text_width: f64,
    repeat: f64,
    add: &mut F,
) -> Result<()>
where
    F: FnMut([f64; 2], f64, u64, f64) -> Result<()>,
{
    line_label_anchors_measured(points,z,search,text_width,repeat,None,add)
}
fn line_label_anchors_measured<F>(
    points:&[[f64;2]],z:u8,search:[f64;4],text_width:f64,repeat:f64,
    measure:Option<&crate::mvt_decode::NativeLineMeasure>,add:&mut F,
)->Result<()> where F:FnMut([f64;2],f64,u64,f64)->Result<()>{
    anyhow::ensure!(measure.is_none_or(|m|m.distances().len()==points.len()),"measured tangent native path no longer aligned");
    let scale=metres_per_px(z);
    let length = |p: &[[f64; 2]]| {
        let a = labels::world_pixel(z, p[0]);
        let b = labels::world_pixel(z, p[1]);
        (b[0] - a[0]).hypot(b[1] - a[1])
    };
    let total = measure.map_or_else(||points.windows(2).map(length).sum::<f64>(),|m|m.total()/scale);
    if total < text_width + 8. {
        return Ok(());
    }
    let spacing = repeat.max(text_width + 16.);
    let repeated = repeat > 0. && total > spacing * 1.25;
    // Fixed phase from the full feature, not from its clipped tile portion.
    let first = if repeated { spacing * 0.5 } else { total * 0.5 };
    let mut distance = 0.;
    for (segment_index,seg) in points.windows(2).enumerate() {
        let a = labels::world_pixel(z, seg[0]);
        let b = labels::world_pixel(z, seg[1]);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let length = dx.hypot(dy);
        if length < 1e-8 {continue;}
        let d=measure.map_or(length,|m|{
            let values=m.distances();distance=values[segment_index]/scale;
            (values[segment_index+1]-values[segment_index])/scale
        });
        if let Some((lo, hi)) = clip_rect(a, b, search) {
            let begin = distance + lo * d;
            let end = distance + hi * d;
            let (mut n, last) = if repeated {
                (
                    ((begin - first) / spacing).ceil().max(0.) as u64,
                    ((end - first) / spacing).floor().max(-1.) as i64,
                )
            } else {
                (0, 0)
            };
            let mut angle = dy.atan2(dx);
            if angle > std::f64::consts::FRAC_PI_2 {
                angle -= std::f64::consts::PI;
            }
            if angle < -std::f64::consts::FRAC_PI_2 {
                angle += std::f64::consts::PI;
            }
            while (n as i64) <= last {
                let t = if repeated {
                    first + n as f64 * spacing
                } else {
                    first
                };
                // Half-open segments ensure a repeated anchor at a vertex is
                // emitted once, with always the same tangent.
                if t >= begin
                    && t <= end
                    && t >= distance
                    && t < distance + d
                    && t + text_width / 2. < total
                    && t > text_width / 2.
                {
                    let u = (t - distance) / d;
                    let anchor=[a[0]+u*dx,a[1]+u*dy];
                    // Measured paths from independent physical tiles share a
                    // world-grid anchor. Canonicalize sub-millipixel numerical
                    // noise before the established half-pixel glyph rounding;
                    // otherwise a mathematically identical repeat can flicker
                    // by one pixel at an exact rounding tie.
                    let anchor=if measure.is_some(){anchor.map(|v|(v*1024.).round()/1024.)}else{anchor};
                    add(anchor,angle,n,t)?;
                }
                n += 1;
                if !repeated {
                    break;
                }
            }
        }
        distance += d;
    }
    Ok(())
}
fn coords(c: &[Vec<f64>]) -> Result<Vec<[f64; 2]>> {
    c.iter().map(|p| project(p)).collect()
}
fn polygon(r: &[Vec<Vec<f64>>]) -> Result<Shape> {
    let mut rings = Vec::new();
    let mut flat = Vec::new();
    let mut holes = Vec::new();
    let mut pts = Vec::new();
    if r.is_empty() {
        bail!("polygon outer ring missing")
    }
    for ring in r {
        let mut p = coords(ring)?;
        if p.len() < 4 || p.first() != p.last() {
            bail!("invalid polygon ring")
        }
        p.pop();
        if !pts.is_empty() {
            holes.push(pts.len())
        }
        for q in &p {
            flat.extend_from_slice(q);
            pts.push(*q)
        }
        p.push(p[0]);
        rings.push(p);
    }
    let indices =
        earcutr::earcut(&flat, &holes, 2).map_err(|e| anyhow::anyhow!("invalid polygon: {e:?}"))?;
    let tri = indices.into_iter().map(|i| pts[i]).collect();
    Ok(Shape::Polygon { rings, tri })
}
fn add(g: Geometry, s: &mut Vec<Shape>) -> Result<()> {
    match g.value {
        Value::Point(p) => s.push(Shape::Point(project(&p)?)),
        Value::MultiPoint(ps) => {
            for p in ps {
                s.push(Shape::Point(project(&p)?))
            }
        }
        Value::LineString(l) => s.push(Shape::Line(coords(&l)?)),
        Value::MultiLineString(ls) => {
            for l in ls {
                s.push(Shape::Line(coords(&l)?))
            }
        }
        Value::Polygon(p) => s.push(polygon(&p)?),
        Value::MultiPolygon(ps) => {
            for p in ps {
                s.push(polygon(&p)?)
            }
        }
        Value::GeometryCollection(gs) => {
            for g in gs {
                add(g, s)?
            }
        }
    }
    Ok(())
}
fn v(p: [f64; 2], color: [f32; 4]) -> Vertex {
    Vertex {
        pos: [
            (p[0] / SIZE as f64 * 2. - 1.) as f32,
            (1. - p[1] / SIZE as f64 * 2.) as f32,
        ],
        color,
        inside_color: [0; 4],
        mask_id: 0,
    }
}
fn mark_mask(vertices: &mut [Vertex], mask_id: u32, color: Option<[f32; 4]>) {
    if mask_id == 0 {
        return;
    }
    if let Some(c) = color {
        let color = c.map(|v| (v * 255.).round() as u8);
        for v in vertices {
            v.mask_id = mask_id;
            v.inside_color = color;
        }
    }
}
fn triangle(out: &mut Vec<Vertex>, a: [f64; 2], b: [f64; 2], c: [f64; 2], color: [f32; 4]) {
    out.extend([v(a, color), v(b, color), v(c, color)])
}
// Clip large polygon triangles in f64 before converting to the GPU's f32 clip coordinates.
fn clipped_triangle(out: &mut Vec<Vertex>, a: [f64; 2], b: [f64; 2], c: [f64; 2], color: [f32; 4], size: u32) {
    let max = size as f64;
    if [a, b, c]
        .iter()
        .all(|p| p[0] >= 0. && p[0] <= max && p[1] >= 0. && p[1] <= max)
    {
        triangle(out, a, b, c, color);
        return;
    }
    let mut poly = vec![a, b, c];
    let mut temp = Vec::with_capacity(8);
    for (axis, limit, increasing) in [
        (0, 0., true),
        (0, max, false),
        (1, 0., true),
        (1, max, false),
    ] {
        if poly.is_empty() {
            return;
        }
        let inside = |p: [f64; 2]| {
            if increasing {
                p[axis] >= limit
            } else {
                p[axis] <= limit
            }
        };
        let mut last = *poly.last().unwrap();
        for current in poly.iter().copied() {
            if inside(last) != inside(current) {
                let t = (limit - last[axis]) / (current[axis] - last[axis]);
                let mut p = [
                    last[0] + t * (current[0] - last[0]),
                    last[1] + t * (current[1] - last[1]),
                ];
                p[axis] = limit;
                temp.push(p);
            }
            if inside(current) {
                temp.push(current)
            }
            last = current;
        }
        std::mem::swap(&mut poly, &mut temp);
        temp.clear();
    }
    for i in 1..poly.len().saturating_sub(1) {
        triangle(out, poly[0], poly[i], poly[i + 1], color)
    }
}
pub(crate) fn point_symbol(out: &mut Vec<Vertex>, p: [f64; 2], s: &Style, size:u32) {
    point_symbol_resolved(out,p,s,&s.base_geometry(),size);
}
pub(crate) fn point_symbol_resolved(out: &mut Vec<Vertex>, mut p: [f64; 2], s: &Style,paint:&ResolvedGeometry,size:u32) {
    if let Some(stack)=s.point_stack(){
        for c in stack.components.iter().filter(|v|v.color[3]>0.) {
            let p=c.center(p,stack.anchor);let r=c.extent();
            if p[0]< -r || p[1]< -r || p[0]>size as f64+r || p[1]>size as f64+r{continue;}
            point_shape_rotated(out,p,c.radius,c.shape,c.color,size,c.angle);
        }
        return;
    }
    let r = paint.radius;
    if !paint.point_visible() {
        return;
    }
    let shape = s.symbol.as_ref().map_or(SymbolShape::Circle, |v| v.shape);
    if s.symbol
        .as_ref()
        .is_some_and(|v| matches!(v.anchor, SymbolAnchor::Bottom))
    {
        p[1] -= r;
    }
    let outline = paint.outline_extent(s);
    let outer = r + outline;
    if p[0] < -outer || p[1] < -outer || p[0] > size as f64 + outer || p[1] > size as f64 + outer {
        return;
    }
    if let Some(color) = paint.point_outline_color {
        if outline > 0. {
            point_shape(out, p, outer, shape, color,size);
        }
    }
    point_shape(out, p, r, shape, paint.point,size);
}
fn point_shape(out: &mut Vec<Vertex>, p: [f64; 2], r: f64, shape: SymbolShape, color: [f32; 4], size: u32) {
    point_shape_rotated(out,p,r,shape,color,size,0.);
}
fn point_shape_rotated(out: &mut Vec<Vertex>, p: [f64;2],r:f64,shape:SymbolShape,color:[f32;4],size:u32,angle:f64) {
    let corners: &[[f64; 2]] = match shape {
        SymbolShape::Circle => {
            circle(out, p, r, color, size);
            return;
        }
        SymbolShape::Square => &[[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]],
        SymbolShape::Triangle => &[[0., -1.], [1., 1.], [-1., 1.]],
        SymbolShape::Diamond => &[[0., -1.], [1., 0.], [0., 1.], [-1., 0.]],
    };
    let (sin,cos)=angle.to_radians().sin_cos();
    let at = |q: [f64; 2]| [p[0] + (q[0]*cos-q[1]*sin)*r, p[1] + (q[0]*sin+q[1]*cos)*r];
    for i in 1..corners.len() - 1 {
        triangle(
            out,
            at(corners[0]),
            at(corners[i]),
            at(corners[i + 1]),
            color,
        );
    }
}
// Convex polygon clipping by a signed half-plane. Triangle remains within
// the original polygon triangulation, preserving interior holes.
fn halfplane(poly: &[[f64; 2]], n: [f64; 2], c: f64) -> Vec<[f64; 2]> {
    let mut dst = Vec::with_capacity(poly.len() + 1);
    let Some(mut a) = poly.last().copied() else {
        return dst;
    };
    let d = |p: [f64; 2]| n[0] * p[0] + n[1] * p[1] - c;
    for &b in poly {
        let da = d(a);
        let db = d(b);
        if (da >= 0.) != (db >= 0.) {
            let t = da / (da - db);
            dst.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
        }
        if db >= 0. {
            dst.push(b);
        }
        a = b;
    }
    dst
}
fn hatch_triangle(
    out: &mut Vec<Vertex>,
    t: [[f64; 2]; 3],
    tile: Tile,
    h: &HatchStyle,
    work: &mut usize,
) -> Result<()> {
    // Limit stripes by tile-clipped extent rather than full geographic
    // polygon size (important for continent-sized polygons at high zoom).
    let max = tile.size() as f64;
    let mut poly = t.to_vec();
    for (n, c) in [
        ([1., 0.], 0.),
        ([-1., 0.], -max),
        ([0., 1.], 0.),
        ([0., -1.], -max),
    ] {
        poly = halfplane(&poly, n, c);
        if poly.len() < 3 {
            return Ok(());
        }
    }
    let a = h.angle.to_radians();
    let n = [-a.sin(), a.cos()];
    let origin = labels::tile_origin(tile);
    let phase = (origin[0] * n[0] + origin[1] * n[1]).rem_euclid(h.spacing);
    let dot = |p: [f64; 2]| n[0] * p[0] + n[1] * p[1];
    let lo = poly.iter().map(|&p| dot(p)).fold(f64::INFINITY, f64::min);
    let hi = poly
        .iter()
        .map(|&p| dot(p))
        .fold(f64::NEG_INFINITY, f64::max);
    let start = ((lo + phase - h.width / 2.) / h.spacing).ceil() as i32;
    let end = ((hi + phase + h.width / 2.) / h.spacing).floor() as i32;
    for k in start..=end {
        *work += 1;
        if *work > 1_000_000 {
            return Err(crate::render_failure::RenderWorkLimit("pattern_budget","hatch stripe work budget exceeded").into());
        }
        let center = k as f64 * h.spacing - phase;
        let strip = halfplane(&poly, n, center - h.width / 2.);
        let strip = halfplane(&strip, [-n[0], -n[1]], -center - h.width / 2.);
        for i in 1..strip.len().saturating_sub(1) {
            triangle(out, strip[0], strip[i], strip[i + 1], h.color);
        }
        if out.len() > MAX_VERTICES {
            return Err(crate::render_failure::RenderWorkLimit("pattern_budget","hatch vertex budget exceeded").into());
        }
    }
    Ok(())
}
fn circle(out: &mut Vec<Vertex>, p: [f64; 2], r: f64, color: [f32; 4], size: u32) {
    if r <= 0.
        || color[3] <= 0.
        || p[0] < -r
        || p[1] < -r
        || p[0] > size as f64 + r
        || p[1] > size as f64 + r
    {
        return;
    }
    // The sample angles are independent of radius, feature, tile and paint.
    // Calculate the same native f64 sin/cos once, including the closing
    // sample at TAU (not a substituted zero). Preserve triangle order.
    static RING:std::sync::OnceLock<[[f64;2];17]>=std::sync::OnceLock::new();
    let ring=RING.get_or_init(||std::array::from_fn(|i|{
        let angle=i as f64*std::f64::consts::TAU/16.;
        [angle.cos(),angle.sin()]
    }));
    let at=|q:[f64;2]|[p[0]+r*q[0],p[1]+r*q[1]];
    let mut previous=at(ring[0]);
    for &q in &ring[1..]{
        let next=at(q);
        triangle(out,p,previous,next,color);
        previous=next;
    }
}
// Liang-Barsky clips very long line segments before conversion to f32.
fn clip(mut a: [f64; 2], mut b: [f64; 2], pad: f64, size: u32) -> Option<([f64; 2], [f64; 2])> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let max=size as f64+pad;
    let inside=|p:[f64;2]| p[0]> -pad&&p[1]> -pad&&p[0]<max&&p[1]<max;
    if inside(a)&&inside(b){
        // Liang-Barsky would retain lo=0, hi=1. Preserve its arithmetic,
        // including f64 rounding during endpoint reconstruction.
        return Some(([a[0]+0.*dx,a[1]+0.*dy],[a[0]+1.*dx,a[1]+1.*dy]));
    }
    let mut lo: f64 = 0.;
    let mut hi: f64 = 1.;
    for (p, q) in [
        (-dx, a[0] + pad),
        (dx, size as f64 + pad - a[0]),
        (-dy, a[1] + pad),
        (dy, size as f64 + pad - a[1]),
    ] {
        if p == 0. {
            if q < 0. {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0. {
                lo = lo.max(t)
            } else {
                hi = hi.min(t)
            }
            if lo > hi {
                return None;
            }
        }
    }
    b = [a[0] + hi * dx, a[1] + hi * dy];
    a = [a[0] + lo * dx, a[1] + lo * dy];
    Some((a, b))
}
// Attribution uses only exact tags; preserve the palette chosen by each style.
fn road_tag_value<'a>(item:&'a Item,key:&str)->Option<&'a serde_json::Value>{
    item.properties.get("tags").and_then(|v|v.as_object()).and_then(|t|t.get(key))
        .or_else(||item.properties.get(key))
}
fn road_tag<'a>(item: &'a Item, key: &str) -> &'a str {
    road_tag_value(item,key).and_then(|v|v.as_str()).unwrap_or("")
}
fn affirmative(v: &str) -> bool {
    !v.is_empty() && !matches!(v, "no" | "false" | "0" | "unknown" | "none" | "?")
}
fn tagged_grade(i:&Item,key:&str)->bool{
    road_tag_value(i,key).is_some_and(|v|v.as_bool().unwrap_or_else(||v.as_i64()==Some(1)||v.as_str().is_some_and(affirmative)))
}
fn road_level(i: &Item) -> i8 {
    let explicit=road_tag_value(i,"layer").and_then(|v|v.as_i64().or_else(||v.as_str()?.parse().ok()))
        .filter(|n|(-5..=5).contains(n)).map(|n|n as i8);
    explicit.unwrap_or(match (tagged_grade(i,"tunnel"),tagged_grade(i,"bridge")) {
        (true,false)=>-1,
        (false,true)=>1,
        // Missing or contradictory tags must not invent a vertical order.
        _=>0,
    })
}
#[cfg(test)]
fn road_appearance(i: &Item, base: &Style, z: u8) -> Style {
    let mut s=base.clone();road_appearance_into(i,base,z,&mut s);s
}
fn road_appearance_into(i:&Item,base:&Style,z:u8,s:&mut Style){
    // Styles can carry large label/filter/category documents. Mesh generation
    // changes only these four fields; reset them and reuse the per-layer copy.
    s.width=base.width;s.stroke=base.stroke;s.dash=base.dash;s.casing=base.casing.clone();
    let default_options=RoadOptions::default();
    let options=base.road_options.as_ref().unwrap_or(&default_options);
    // A bridge is a characteristic of a highway, not a highway class.
    // Generic classifications such as category=bridge must not reset the
    // real motorway/primary/etc paint inherited from the approach.
    let highway=road_tag(i,"highway");
    let category=if !highway.is_empty() && highway!="no" {highway}
        else {i.properties.get("category").and_then(|v|v.as_str()).unwrap_or("")};
    let class = match category {
        "motorway" => 1.28,
        "trunk" => 1.15,
        "primary" => 1.0,
        "secondary" => 1.0,
        "tertiary" => 0.85,
        "residential" | "unclassified" => 1.0,
        "service" | "living_street" => 0.78,
        "track" => 0.85,
        x if x.ends_with("_link") => 0.67,
        _ => 1.0,
    };
    let edge = s.casing.as_ref().map(|c| (c.width - s.width).max(0.));
    s.width *= class;
    if z >= 16 && options.width_from_tags && s.width > 0. {
        let lanes = road_tag(i, "lanes")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && (1. ..=16.).contains(n))
            .or_else(|| {
                let n = ["lanes:forward", "lanes:backward", "lanes:both_ways"]
                    .into_iter()
                    .filter_map(|k| road_tag(i, k).parse::<f64>().ok())
                    .filter(|n| n.is_finite() && (0. ..=16.).contains(n))
                    .sum::<f64>();
                (n >= 1. && n <= 16.).then_some(n)
            });
        if let Some(n) = lanes {
            s.width *= (0.85 + n * 0.075).clamp(0.85, 1.65);
        }
        let w = road_tag(i, "width")
            .trim_end_matches(" m")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && (0.5..=60.).contains(n));
        if let Some(w) = w {
            let centre = i.bounds.center();
            let ground_resolution = metres_per_px(z) / (centre[1] / 6378137.).cosh();
            s.width = s.width.max(
                (w / ground_resolution.max(0.001))
                    .clamp(0.5, options.max_width_px)
                    .min(s.width * 1.6),
            );
        }
    }
    s.width = s.width.clamp(0., options.max_width_px);
    if let Some(c) = s.casing.as_mut() {
        c.width = (s.width + edge.unwrap_or(0.)).min(24.);
    }
    let unpaved = matches!(
        road_tag(i, "surface"),
        "unpaved"
            | "gravel"
            | "fine_gravel"
            | "ground"
            | "dirt"
            | "earth"
            | "sand"
            | "mud"
            | "compacted"
            | "grass"
            | "pebblestone"
    ) || matches!(
        road_tag(i, "tracktype"),
        "grade2" | "grade3" | "grade4" | "grade5"
    ) || matches!(
        road_tag(i, "smoothness"),
        "bad" | "very_bad" | "horrible" | "very_horrible" | "impassable"
    );
    if unpaved && z >= 14 {
        s.dash = Some([5., 3.]);
    }
    if matches!(road_tag(i, "access"), "private" | "no")
        || matches!(road_tag(i, "motor_vehicle"), "private" | "no")
    {
        if z >= 15 {
            s.stroke[3] *= 0.65;
        }
    }
    if tagged_grade(i,"tunnel") {
        s.dash = Some([5., 4.]);
        s.stroke[3] *= 0.58;
        if let Some(c) = s.casing.as_mut() {
            c.color[3] *= 0.62;
        }
    }
    if tagged_grade(i,"bridge") && z >= 14 && options.bridge_extra_px > 0. {
        if let Some(c) = s.casing.as_mut() {
            c.width = (c.width + options.bridge_extra_px).min(24.);
        } else {
            s.casing = Some(CasingStyle {
                color: [0.18, 0.16, 0.14, 0.85],
                width: (s.width + options.bridge_extra_px).min(24.),
            });
        }
    }
    if category == "construction" || affirmative(road_tag(i, "construction")) {
        s.dash = Some([3., 3.]);
        s.stroke[3] *= 0.75;
    }
 }
/// A bounded common symbol-level mesh. For each vertical level all casings
/// precede all interiors, across independently sourced road classes.
#[derive(Default)]
struct RoadLevelMesh {
    ordered: Vec<Vertex>,
    outer: Vec<Vertex>,
    inner: Vec<Vertex>,
    arrows: Vec<Vertex>,
}
impl RoadLevelMesh {
    fn flush_roads(&mut self){
        // Move/retire previous buffers, do not retain their capacity after
        // an independent same-level paint block.
        for source in [&mut self.outer,&mut self.inner,&mut self.arrows]{
            let mut moved=std::mem::take(source);
            if self.ordered.is_empty(){self.ordered=moved;}else{self.ordered.append(&mut moved);}
        }
    }
}
#[derive(Default)]
pub struct RoadNetworkMesh {
    levels: [RoadLevelMesh; 11],
    count: usize,
}
impl RoadNetworkMesh {
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn can_group(scene: &Scene, style: &Style) -> bool {
        (style.road_attributes || style.line_grade)
            && scene.metadata.point_parts == 0
            && scene.metadata.polygon_parts == 0
    }
    pub fn append_scene(&mut self, scene: &Scene, tile: Tile, style: &Style) -> Result<()> {
        self.append_scene_masked(scene, tile, style, 0)
    }
    pub fn append_scene_masked(
        &mut self,
        scene: &Scene,
        tile: Tile,
        style: &Style,
        mask_id: u32,
    ) -> Result<()> {
        style.validate()?;scene.verify_measured_style(style)?;
        if !Self::can_group(scene, style) {
            return Err(crate::render_failure::RenderStyleConflict("line grade grouping requires a line-only attributed scene").into());
        }
        let [a, b, c, d] = tile.padded_bounds(style.geometry_padding());
        let capped=style.symbol_passes.is_some() || style.expressions.is_some();
        let mut items: Vec<_> = scene.tree
            .locate_in_envelope_intersecting(&AABB::from_corners([a,b],[c,d]))
            .take(if capped{100_001}else{usize::MAX})
            .collect();
        if capped && items.len()>100_000 {
            return Err(crate::render_failure::RenderWorkLimit("geometry_budget","line grade feature budget exceeded").into());
        }
        items.retain(|i|i.visible_at(style,tile.z));
        items.sort_unstable_by_key(|i|i.order);
        let style=style.styled_at_zoom(tile.z);
        if style.road_attributes {self.add_items(&items,tile,&style,mask_id)}
        else {self.add_grade_items(&items,tile,&style,mask_id)}
    }
    /// Non-road transport lines retain their own stroke, casing, dash,
    /// expression and ordered symbol-pass paint. Grade affects only paint
    /// order, never road classification, widths or arrow generation.
    fn add_grade_items(&mut self,items:&[&Item],tile:Tile,style:&Style,mask_id:u32)->Result<()> {
        let mut levels:[Vec<&Item>;11]=std::array::from_fn(|_|Vec::new());
        for item in items {levels[(road_level(item)+5) as usize].push(*item);}
        let mut coordinate_work=0usize;
        for (index,items) in levels.into_iter().enumerate(){
            if items.is_empty(){continue;}
            let mut mesh=Vec::new();
            if let Some(passes)=&style.symbol_passes{
                let mut paint=style.clone();paint.symbol_passes=None;
                for pass in passes{
                    if tile.z<pass.min_zoom||tile.z>pass.max_zoom{continue;}
                    paint.fill=pass.fill;paint.stroke=pass.stroke;paint.width=pass.width;paint.dash=pass.dash;
                    let stroke=paint.width>0.&&paint.stroke[3]>0.;
                    if !stroke && paint.fill[3]==0.{continue;}
                    let tolerance=paint.line_tolerance(tile.z)*metres_per_px(tile.z);
                    for item in &items{
                        if !pass.matches(&item.properties,tile.z){continue;}
                        let Shape::Line(points)=&item.shape else {continue;};
                        coordinate_work=coordinate_work.saturating_add(points.len());
                        if coordinate_work>12_000_000{return Err(crate::render_failure::RenderWorkLimit("geometry_budget","line grade symbol pass coordinate budget exceeded").into());}
                        if stroke{line_measured(&mut mesh,&simplify_line(points,tolerance),tile,&paint,item.native_measure.as_deref());}
                        if mesh.len().saturating_add(self.count)>MAX_VERTICES{return Err(crate::render_failure::RenderWorkLimit("road_budget","line grade vertex budget exceeded").into());}
                    }
                }
            }else{
                let tolerance=style.line_tolerance(tile.z)*metres_per_px(tile.z);
                let mut line_reuse=LineReuse::default();
                if let Some(c)=&style.casing{
                    let mut outer=style.clone();outer.width=c.width;outer.stroke=c.color;outer.casing=None;
                    for item in &items{
                        if let Shape::Line(points)=&item.shape{
                            let prepared=simplify_line(points,tolerance);
                            line_measured(&mut mesh,&prepared,tile,&outer,item.native_measure.as_deref());
                            line_reuse.remember(item.order,points.len(),tolerance,prepared);
                        }
                        if mesh.len().saturating_add(self.count)>MAX_VERTICES{return Err(crate::render_failure::RenderWorkLimit("road_budget","line grade casing vertex budget exceeded").into());}
                    }
                }
                let mut resolved=style.expressions.as_ref().map(|_|{let mut p=style.clone();p.expressions=None;p});
                for item in &items{
                    let Shape::Line(points)=&item.shape else {continue;};
                    if let Some(p)=&mut resolved{
                        let v=style.resolved_for_properties(&item.properties,tile.z);
                        p.fill=v.fill;p.stroke=v.stroke;p.point=v.point;p.width=v.width;p.radius=v.radius;
                    }
                    let paint=resolved.as_ref().unwrap_or(style);
                    let start=mesh.len();
                    let prepared=line_reuse.take(item.order).unwrap_or_else(||simplify_line(points,tolerance));
                    line_measured(&mut mesh,&prepared,tile,paint,item.native_measure.as_deref());
                    mark_mask(&mut mesh[start..],mask_id,style.spatial_mask.as_ref().and_then(|m|m.inside_stroke));
                    if mesh.len().saturating_add(self.count)>MAX_VERTICES{return Err(crate::render_failure::RenderWorkLimit("road_budget","line grade vertex budget exceeded").into());}
                }
            }
            if !mesh.is_empty(){
                // Keep the relative order of authored non-road layers at
                // this same grade. Road intersections still share casings
                // inside adjacent road runs.
                let level=&mut self.levels[index];level.flush_roads();
                self.count=self.count.saturating_add(mesh.len());
                level.ordered.append(&mut mesh);
            }
        }
        Ok(())
    }
    fn add_items(&mut self, items: &[&Item], tile: Tile, base: &Style, mask_id: u32) -> Result<()> {
        let mut s=base.clone();
        let mut outer=base.clone();
        let metres=metres_per_px(tile.z);
        for i in items {
            let Shape::Line(points) = &i.shape else {
                continue;
            };
            road_appearance_into(i,base,tile.z,&mut s);
            let p = simplify_line(points,s.line_tolerance(tile.z)*metres);
            let batch = &mut self.levels[(road_level(i) + 5) as usize];
            let previous = batch.outer.len() + batch.inner.len() + batch.arrows.len();
            if let Some(c) = &s.casing {
                outer.width=c.width;outer.stroke=c.color;outer.casing=None;outer.dash=s.dash;
                // Bridge cap overrides are local to this feature. All other
                // line options are invariant and already owned by outer.
                match (outer.line_options.as_mut(),s.line_options.as_ref()){
                    (Some(o),Some(original))=>o.cap=original.cap,
                    (None,Some(original))=>outer.line_options=Some(original.clone()),
                    (_,None)=>outer.line_options=None,
                }
                if tagged_grade(i,"bridge") && tile.z>=14 && !outer.has_dash(){
                    let opts=outer.line_options.get_or_insert_with(LineOptions::default);
                    opts.cap=LineCap::Butt;
                }
                line_measured(&mut batch.outer,&p,tile,&outer,i.native_measure.as_deref());
            }
            let start = batch.inner.len();
            line_measured(&mut batch.inner,&p,tile,&s,i.native_measure.as_deref());
            mark_mask(
                &mut batch.inner[start..],
                mask_id,
                base.spatial_mask.as_ref().and_then(|m| m.inside_stroke),
            );
            let direction = match road_tag(i, "oneway") {
                "yes" | "1" | "true" => 1.,
                "-1" => -1.,
                "no" | "0" | "false" => 0.,
                _ if road_tag(i, "junction") == "roundabout" => 1.,
                _ => 0.,
            };
            if s.road_options
                .clone()
                .unwrap_or_default()
                .arrows_min_zoom
                .is_some_and(|z| tile.z >= z)
                && direction != 0.
                && s.width >= 1.
            {
                road_arrows(&mut batch.arrows, &p, tile, direction, s.width)?;
            }
            self.count += batch.outer.len() + batch.inner.len() + batch.arrows.len() - previous;
            if self.count > MAX_VERTICES {
                return Err(crate::render_failure::RenderWorkLimit("road_budget","road network vertex budget exceeded").into());
            }
        }
        Ok(())
    }
    pub fn finish(self) -> Vec<Vertex> {
        let mut mesh = Vec::with_capacity(self.count);
        for mut batch in self.levels {
            mesh.append(&mut batch.ordered);
            mesh.append(&mut batch.outer);
            mesh.append(&mut batch.inner);
            mesh.append(&mut batch.arrows);
        }
        mesh
    }
}
fn road_arrows(
    mesh: &mut Vec<Vertex>,
    points: &[[f64; 2]],
    tile: Tile,
    direction: f64,
    width: f64,
) -> Result<()> {
    let mut length: f64 = 0.;
    let mut next: f64 = 40.;
    let period: f64 = 76.;
    for segment in points.windows(2) {
        let a = tile.pixel(segment[0]);
        let b = tile.pixel(segment[1]);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let d = dx.hypot(dy);
        if d <= 1e-8 {
            continue;
        }
        // Skip invisible repetitions mathematically rather than stepping along huge ways.
        if let Some((c, e)) = clip(a, b, 10., tile.size()) {
            let from = (c[0] - a[0]).hypot(c[1] - a[1]);
            let to = (e[0] - a[0]).hypot(e[1] - a[1]);
            let start = next.max(length + from);
            let mut k = next + ((start - next) / period).ceil() * period;
            while k <= length + to {
                let t = (k - length) / d;
                let p = [a[0] + dx * t, a[1] + dy * t];
                let u = [direction * dx / d, direction * dy / d];
                let v = [-u[1], u[0]];
                let size = (width * 0.9).clamp(2.2, 4.0);
                triangle(
                    mesh,
                    [p[0] + u[0] * size, p[1] + u[1] * size],
                    [
                        p[0] - u[0] * size + v[0] * size * 0.65,
                        p[1] - u[1] * size + v[1] * size * 0.65,
                    ],
                    [
                        p[0] - u[0] * size - v[0] * size * 0.65,
                        p[1] - u[1] * size - v[1] * size * 0.65,
                    ],
                    [0.12, 0.11, 0.1, 0.7],
                );
                if mesh.len() > MAX_VERTICES {
                    return Err(crate::render_failure::RenderWorkLimit("road_budget","road direction vertex budget exceeded").into());
                }
                k += period;
            }
        }
        length += d;
        if next < length {
            next += ((length - next) / period).ceil() * period;
        }
    }
    Ok(())
}
fn direction(a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let d = dx.hypot(dy);
    (d > 1e-8).then(|| [dx / d, dy / d])
}
fn stroke_cap(
    out: &mut Vec<Vertex>,
    p: [f64; 2],
    outward: [f64; 2],
    r: f64,
    cap: LineCap,
    color: [f32; 4],
) {
    match cap {
        LineCap::Butt => {}
        LineCap::Round => {
            let start = outward[1].atan2(outward[0]) - std::f64::consts::FRAC_PI_2;
            let at = |i: usize| {
                let a = start + std::f64::consts::PI * i as f64 / 8.;
                [p[0] + r * a.cos(), p[1] + r * a.sin()]
            };
            let mut previous=at(0);
            for i in 1..=8{
                let next=at(i);
                triangle(out,p,previous,next,color);
                previous=next;
            }
        }
        LineCap::Square => {
            let n = [-outward[1] * r, outward[0] * r];
            let q = [p[0] + outward[0] * r, p[1] + outward[1] * r];
            let a = [p[0] + n[0], p[1] + n[1]];
            let b = [p[0] - n[0], p[1] - n[1]];
            let c = [q[0] + n[0], q[1] + n[1]];
            let d = [q[0] - n[0], q[1] - n[1]];
            triangle(out, a, b, c, color);
            triangle(out, b, d, c, color);
        }
    }
}
fn round_step(r:f64)->f64{
    (2.*(1.-(0.125/r).min(1.)).acos()).min(std::f64::consts::FRAC_PI_4)
}
fn stroke_join(
    out: &mut Vec<Vertex>,
    p: [f64; 2],
    prev: [f64; 2],
    next: [f64; 2],
    r: f64,
    s: &Style,
    step:f64,
) {
    let join = s.line_options.as_ref().map_or(LineJoin::Round, |o| o.join);
    if join == LineJoin::Round {
        dashed_round_join(out, p, prev, next, r, step, s.stroke);
        return;
    }
    let cross = prev[0] * next[1] - prev[1] * next[0];
    if cross.abs() < 1e-10 {
        return;
    }
    let side = -cross.signum();
    let n1 = [-prev[1] * side, prev[0] * side];
    let n2 = [-next[1] * side, next[0] * side];
    let a = [p[0] + n1[0] * r, p[1] + n1[1] * r];
    let b = [p[0] + n2[0] * r, p[1] + n2[1] * r];
    triangle(out, p, a, b, s.stroke);
    if join == LineJoin::Miter {
        let denom = 1. + n1[0] * n2[0] + n1[1] * n2[1];
        if denom > 1e-8 {
            let m = [(n1[0] + n2[0]) * r / denom, (n1[1] + n2[1]) * r / denom];
            if m[0].hypot(m[1]) <= r * s.line_options.as_ref().map_or(2., |o| o.miter_limit) {
                triangle(out, a, [p[0] + m[0], p[1] + m[1]], b, s.stroke);
            }
        }
    }
}
fn line(out: &mut Vec<Vertex>, p: &[[f64; 2]], tile: Tile, s: &Style) {line_measured(out,p,tile,s,None)}
fn line_measured(out:&mut Vec<Vertex>,p:&[[f64;2]],tile:Tile,s:&Style,measure:Option<&crate::mvt_decode::NativeLineMeasure>){
    if s.width <= 0. || s.stroke[3] <= 0. {
        return;
    }
    let r = s.width / 2.;
    if let Some(pattern)=s.line_options.as_ref().and_then(|o|o.dash_pattern.as_ref()) {
        dashed_sequence_measured(out,p,tile,s,&pattern.segments,pattern.offset,measure);
        return;
    }
    if let Some(dash) = s.dash {
        dashed_sequence_measured(out,p,tile,s,&dash,0.,measure);
        return;
    }
    let projection=tile.pixel_projection();
    // Explicit line options already allocate a projected path for joins.
    // Reuse it for segment clipping before deduplicating join vertices.
    // Very large paths retain the original streaming segment pass: do not
    // allocate a new large buffer before the existing vertex-budget checks.
    let mut projected=(s.line_options.is_some()&&p.len()<=16_384&&out.len()<=MAX_VERTICES)
        .then(||p.iter().map(|p|projection.pixel(*p)).collect::<Vec<_>>());
    for (index,seg) in p.windows(2).enumerate() {
        let (a,b)=projected.as_ref().map_or_else(||(projection.pixel(seg[0]),projection.pixel(seg[1])),|px|(px[index],px[index+1]));
        if let Some((a, b)) = clip(a,b,r + 1.,tile.size()) {
            let Some(d) = direction(a, b) else {
                continue;
            };
            let n = [-d[1] * r, d[0] * r];
            let al = [a[0] + n[0], a[1] + n[1]];
            let ar = [a[0] - n[0], a[1] - n[1]];
            let bl = [b[0] + n[0], b[1] + n[1]];
            let br = [b[0] - n[0], b[1] - n[1]];
            triangle(out, al, ar, bl, s.stroke);
            triangle(out, ar, br, bl, s.stroke);
        }
        if out.len() > MAX_VERTICES {
            return;
        }
    }
    // Legacy profiles retain their original round-circle geometry. Explicit
    // line options avoid full-disc overdraw at every intermediate vertex.
    let Some(o) = s.line_options.as_ref() else {
        for p in p {
            circle(out, projection.pixel(*p), r, s.stroke, tile.size());
            if out.len() > MAX_VERTICES {
                return;
            }
        }
        return;
    };
    let mut px=projected.take().unwrap_or_else(||p.iter().map(|p|projection.pixel(*p)).collect());
    px.dedup_by(|a,b|!((b[0]-a[0]).hypot(b[1]-a[1])>1e-8));
    if px.len() < 2 {
        return;
    }
    let closed = px.first() == px.last();
    let pad = r * o.miter_limit.max(1.5) + 1.;
    let near = |p: [f64; 2]| {
        p[0] >= -pad && p[1] >= -pad && p[0] <= tile.size() as f64 + pad && p[1] <= tile.size() as f64 + pad
    };
    let step=if o.join==LineJoin::Round{round_step(r)}else{0.};
    let mut previous_direction=None;
    for w in px.windows(3) {
        if near(w[1]) {
            let a=previous_direction.unwrap_or_else(||direction(w[0],w[1]));
            let b=direction(w[1],w[2]);
            if let (Some(a),Some(b))=(a,b){stroke_join(out,w[1],a,b,r,s,step);}
            previous_direction=Some(b);
        }else{previous_direction=None;}
        if out.len() > MAX_VERTICES {
            return;
        }
    }
    let first = px[0];
    let last = px[px.len() - 1];
    if let (Some(a), Some(b)) = (direction(px[0], px[1]), direction(px[px.len() - 2], last)) {
        if closed {
            if near(first) {
                stroke_join(out,first,b,a,r,s,step);
            }
        } else {
            if near(first) {
                stroke_cap(out, first, [-a[0], -a[1]], r, o.cap, s.stroke);
            }
            if near(last) {
                stroke_cap(out, last, b, r, o.cap, s.stroke);
            }
        }
    }
}
/// Round outer wedge at a genuine, uninterrupted dash bend. The rectangular
/// stroke segments already cover the inner area, so a full disc would paint
/// overlapping alpha and produce a dark knot. No geometry is moved.
fn dashed_round_join(
    out: &mut Vec<Vertex>,
    p: [f64; 2],
    prev: [f64; 2],
    next: [f64; 2],
    r: f64,
    max_step: f64,
    color: [f32; 4],
) {
    let cross = prev[0] * next[1] - prev[1] * next[0];
    let dot = prev[0] * next[0] + prev[1] * next[1];
    // Straight or exact reversal: both rectangular strokes cover the corner.
    if cross.abs() < 1e-10 {
        return;
    }
    let bend = cross.atan2(dot);
    let side = -cross.signum();
    let normal = [-prev[1] * side, prev[0] * side];
    let start = normal[1].atan2(normal[0]);
    // At most sixteen triangles per bend, with a tighter chord error for
    // wide styles and only one for a small turn. Existing mesh budget wins.
    let count = (bend.abs() / max_step).ceil().clamp(1., 16.) as usize;
    let pt = |i: usize| {
        let angle = start + bend * i as f64 / count as f64;
        let (sin, cos) = angle.sin_cos();
        [p[0] + r * cos, p[1] + r * sin]
    };
    let mut previous = pt(0);
    for i in 1..=count {
        let next = pt(i);
        triangle(out, p, previous, next, color);
        previous = next;
    }
}
fn dashed_line(out: &mut Vec<Vertex>, p: &[[f64; 2]], tile: Tile, s: &Style, dash: [f64; 2]) {
    dashed_sequence(out,p,tile,s,&dash,0.);
}
fn dash_segment(pattern:&[f64],phase:f64)->(bool,f64,f64) {
    // All lengths validated positive, at most eight entries.
    let mut start=0.;
    for (i,&len) in pattern.iter().enumerate(){
        let end=start+len;
        if phase<end || i+1==pattern.len(){return (i%2==0,phase-start,(end-phase).max(0.));}
        start=end;
    }
    unreachable!()
}
fn dashed_sequence(out:&mut Vec<Vertex>,p:&[[f64;2]],tile:Tile,s:&Style,dash:&[f64],offset:f64) {dashed_sequence_measured(out,p,tile,s,dash,offset,None)}
fn dashed_sequence_measured(out:&mut Vec<Vertex>,p:&[[f64;2]],tile:Tile,s:&Style,dash:&[f64],offset:f64,measure:Option<&crate::mvt_decode::NativeLineMeasure>){
    // Measured scenes require unsimplified native paint. A mismatch cannot
    // legally arise from their verified style/source contract.
    if measure.is_some_and(|m|m.distances().len()!=p.len()){return;}
    let scale=metres_per_px(tile.z);
    let r = s.width / 2.;
    let period: f64 = dash.iter().sum();
    let pad = s
        .line_options
        .as_ref()
        .map_or(r + 1., |o| r * o.miter_limit.max(1.5) + 1.);
    let origin = labels::tile_origin(tile);
    let search = [-pad, -pad, tile.size() as f64 + pad, tile.size() as f64 + pad];
    let mut distance: f64 = 0.;
    let mut previous_dir: Option<[f64; 2]> = None;
    let step=if s.line_options.as_ref().is_none_or(|o|o.join==LineJoin::Round){round_step(r)}else{0.};
    for (segment_index, seg) in p.windows(2).enumerate() {
        let to_local = |p| {
            let p = labels::world_pixel(tile.z, p);
            [p[0] - origin[0], p[1] - origin[1]]
        };
        let a = to_local(seg[0]);
        let b = to_local(seg[1]);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let length = dx.hypot(dy);
        if length < 1e-8 {
            continue;
        }
        let dir = [dx / length, dy / length];
        let measured_length=measure.map_or(length,|m|{
            let values=m.distances();distance=values[segment_index]/scale;
            (values[segment_index+1]-values[segment_index])/scale
        });
        // A dash that spans a vertex is one continuous stroke. Fill only its
        // outside corner, not the gap at the ends of independent dash runs.
        // Global phase and position remain identical on adjacent XYZ tiles.
        if let Some(prev) = previous_dir {
            let (on,phase,remain)=dash_segment(dash,(distance+offset).rem_euclid(period));
            if on && phase > 1e-7
                && remain > 1e-7
                && a[0] >= search[0]
                && a[0] <= search[2]
                && a[1] >= search[1]
                && a[1] <= search[3]
            {
                stroke_join(out,a,prev,dir,r,s,step);
            }
        }
        previous_dir = Some(dir);
        if out.len() > MAX_VERTICES {
            return;
        }
        if let Some((lo, hi)) = clip_rect(a, b, search) {
            let mut t = lo * measured_length;
            let end = hi * measured_length;
            let n = [-dy * r / length, dx * r / length];
            while t < end - 1e-7 {
                let (on,phase,remain)=dash_segment(dash,(distance+t+offset).rem_euclid(period));
                let stop = (t + remain.max(1e-7)).min(end);
                if on {
                    let at = |s: f64| [a[0] + dx * s / measured_length, a[1] + dy * s / measured_length];
                    let aa = at(t);
                    let bb = at(stop);
                    let al = [aa[0] + n[0], aa[1] + n[1]];
                    let ar = [aa[0] - n[0], aa[1] - n[1]];
                    let bl = [bb[0] + n[0], bb[1] + n[1]];
                    let br = [bb[0] - n[0], bb[1] - n[1]];
                    triangle(out, al, ar, bl, s.stroke);
                    triangle(out, ar, br, bl, s.stroke);
                    if let Some(o) = &s.line_options {
                        if phase < 1e-7 || (segment_index == 0 && t < 1e-7&&measure.is_none_or(|m|m.first_is_source())) {
                            stroke_cap(out, aa, [-dir[0], -dir[1]], r, o.cap, s.stroke);
                        }
                        if (stop - t - remain).abs() < 1e-7
                            || (segment_index + 2 == p.len() && (stop - measured_length).abs() < 1e-7&&measure.is_none_or(|m|m.last_is_source()))
                        {
                            stroke_cap(out, bb, dir, r, o.cap, s.stroke);
                        }
                    }
                }
                t = stop;
                // The caller subsequently reports the existing mesh budget.
                if out.len() > MAX_VERTICES {
                    return;
                }
            }
        }
        distance += measured_length;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_geometry_preparation_fast_paths(){
        fn reference_clip(mut a:[f64;2],mut b:[f64;2],pad:f64,size:u32)->Option<([f64;2],[f64;2])>{
            let dx=b[0]-a[0];let dy=b[1]-a[1];
            let mut lo:f64=0.;let mut hi:f64=1.;
            for (p,q) in [(-dx,a[0]+pad),(dx,size as f64+pad-a[0]),(-dy,a[1]+pad),(dy,size as f64+pad-a[1])]{
                if p==0.{if q<0.{return None;}}else{
                    let t=q/p;if p<0.{lo=lo.max(t)}else{hi=hi.min(t)}
                    if lo>hi{return None;}
                }
            }
            b=[a[0]+hi*dx,a[1]+hi*dy];a=[a[0]+lo*dx,a[1]+lo*dy];Some((a,b))
        }
        let bits=|q:Option<([f64;2],[f64;2])>|q.map(|(a,b)|[a.map(f64::to_bits),b.map(f64::to_bits)]);
        let mut rng=7u64;
        for size in [256,512,1024]{
            let pad=3.25;
            for k in 0..20_000{
                let mut v=||{rng=rng.wrapping_mul(6364136223846793005).wrapping_add(1);((rng>>11)as f64)/(1u64<<53)as f64*(size as f64+40.)-20.};
                let a=if k%17==0{[-0.,size as f64+pad]}else{[v(),v()]};
                let b=if k%19==0{a}else{[v(),v()]};
                assert_eq!(bits(clip(a,b,pad,size)),bits(reference_clip(a,b,pad,size)));
            }
        }
        for r in [0.125,0.5,2.4,32.]{
            for p in [[0.,0.],[127.625,30.125],[255.3,256.2],[-0.2,0.4],[510.,512.]]{
                let mut expected=Vec::new();let mut actual=Vec::new();let color=[0.6,0.2,0.1,0.7];
                for i in 0..16{
                    let a=i as f64*std::f64::consts::TAU/16.;let b=(i+1)as f64*std::f64::consts::TAU/16.;
                    triangle(&mut expected,p,[p[0]+r*a.cos(),p[1]+r*a.sin()],[p[0]+r*b.cos(),p[1]+r*b.sin()],color);
                }
                circle(&mut actual,p,r,color,1024);
                if p[0]< -r||p[1]< -r{expected.clear();}
                assert_eq!(bytemuck::cast_slice::<_,u8>(&actual),bytemuck::cast_slice::<_,u8>(&expected));
            }
        }
    }
    #[test]
    fn nested_thematic_fields() {
        let data = serde_json::json!({"tags":{"ref":"A 8","height":"25","bad":"NaN"},"tags.ref":"literal"});
        let p = data.as_object().unwrap();
        assert_eq!(feature_property(p, "tags.ref").unwrap(), "literal");
        assert_eq!(
            feature_property(p, "tags.height").and_then(numeric_property),
            Some(25.)
        );
        assert!(feature_property(p, "tags.bad")
            .and_then(numeric_property)
            .is_none());
        assert!(feature_property(p, "tags.missing").is_none());
        assert!(feature_property(p, "tags.height.a").is_none());
    }
    #[test]
    fn feature_scale_visibility_across_render_paths() {
        let j=r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"category":"city","name":"City"},"geometry":{"type":"Point","coordinates":[0,0]}},{"type":"Feature","properties":{"category":"bench","name":"Bench"},"geometry":{"type":"Point","coordinates":[0,0]}}]}"#.parse().unwrap();
        let scene = Scene::new(j).unwrap();
        let rule = FeatureZoom {
            field: "category".into(),
            default_range: [19, 22],
            categories: BTreeMap::from([("city".into(), [1, 22])]),
        };
        assert_eq!(
            rule.category_selection(1),
            Some((false, vec!["city".into()]))
        );
        assert_eq!(rule.category_selection(20), Some((true, vec![])));
        let mut st = Style {
            feature_zoom: Some(rule),
            generalize: false,
            ..Default::default()
        };
        let low = Tile::new(1, 1, 1).unwrap();
        let one = scene.vertices(low, &st).unwrap().len();
        assert!(one > 0);
        st.feature_zoom = None;
        assert_eq!(scene.vertices(low, &st).unwrap().len(), one * 2);
        st.feature_zoom = Some(FeatureZoom {
            field: "category".into(),
            default_range: [19, 22],
            categories: BTreeMap::new(),
        });
        assert!(scene.vertices(low, &st).unwrap().is_empty());
    }
    #[test]
    fn road_attributes_change_width_dash_level_with_actual_tags() {
        let j=r#"{"type":"Feature","properties":{"category":"motorway","tags":{"bridge":"yes","lanes":"6","width":"12","surface":"gravel","layer":"2","oneway":"-1"}},"geometry":{"type":"LineString","coordinates":[[0,0],[0.001,0.001]]}}"#.parse().unwrap();
        let scene = Scene::new(j).unwrap();
        let i = scene.tree.iter().next().unwrap();
        let base = Style {
            width: 2.,
            road_attributes: true,
            ..Default::default()
        };
        let road = road_appearance(i, &base, 19);
        assert!(road.width > base.width && road.casing.is_some() && road.dash.is_some());
        assert_eq!(road_level(i), 2);
        assert_eq!(road_tag(i, "oneway"), "-1");
    }
    #[test]
    fn zoom_stops_interpolate_and_validate() {
        let mut o = LineOptions {
            width_stops: vec![[1., 0.5], [11., 1.5]],
            ..Default::default()
        };
        assert_eq!(o.factor(6), 1.);
        assert!(o.validate().is_ok());
        o.width_stops.push([5., 1.]);
        assert!(o.validate().is_err());
    }
    #[test]
    fn grouped_road_casings_go_below_all_interiors_and_bridges_above() {
        let make = |a: [f64; 2], b: [f64; 2], level: i8| {
            Scene::new(serde_json::json!({"type":"Feature","properties":{"tags":{"layer":level.to_string()}},"geometry":{"type":"LineString","coordinates":[a,b]}}).to_string().parse().unwrap()).unwrap()
        };
        let a = make([-5., -20.], [30., -20.], 0);
        let b = make([12., -5.], [12., -35.], 0);
        let bridge = make([12., -5.], [12., -35.], 1);
        let tile = Tile::new(1, 1, 1).unwrap();
        let base = Style {
            road_attributes: true,
            width: 3.,
            stroke: [1., 0., 0., 1.],
            casing: Some(CasingStyle {
                color: [0., 0., 0., 1.],
                width: 6.,
            }),
            ..Default::default()
        };
        let top = Style {
            stroke: [0., 1., 0., 1.],
            ..base.clone()
        };
        let mut batch = RoadNetworkMesh::default();
        batch.append_scene(&a, tile, &base).unwrap();
        batch.append_scene(&b, tile, &top).unwrap();
        let mesh = batch.finish();
        let colors: Vec<_> = mesh.iter().map(|v| v.color).collect();
        let last_black = colors.iter().rposition(|c| *c == [0., 0., 0., 1.]).unwrap();
        let first_red = colors.iter().position(|c| *c == base.stroke).unwrap();
        assert!(last_black < first_red);
        let mut batch = RoadNetworkMesh::default();
        batch.append_scene(&bridge, tile, &top).unwrap();
        batch.append_scene(&a, tile, &base).unwrap();
        let mesh = batch.finish();
        let last_black = mesh
            .iter()
            .rposition(|v| v.color == [0., 0., 0., 1.])
            .unwrap();
        let first_red = mesh.iter().position(|v| v.color == base.stroke).unwrap();
        assert!(last_black > first_red);
    }
    #[test]
    fn offscreen_empty() {
        let j = r#"{"type":"Point","coordinates":[10,10]}"#.parse().unwrap();
        let s = Scene::new(j).unwrap();
        assert!(s
            .vertices(Tile::new(10, 0, 0).unwrap(), &Style::default())
            .unwrap()
            .is_empty());
    }
    #[test]
    fn categorical_fills_preserve_unmatched_polygon_color() {
        let j = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"category":"residential"},"geometry":{"type":"Polygon","coordinates":[[[-20,-10],[-5,-10],[-5,10],[-20,10],[-20,-10]]]}},
            {"type":"Feature","properties":{"category":"meadow"},"geometry":{"type":"Polygon","coordinates":[[[5,-10],[20,-10],[20,10],[5,10],[5,-10]]]}}
        ]}"#.parse().unwrap();
        let scene = Scene::new(j).unwrap();
        let brown = [0.72, 0.47, 0.29, 1.];
        let fallback = [0.1, 0.5, 0.3, 1.];
        let style = Style {
            fill: fallback,
            feature_fill: Some(FeatureFill {
                field: "category".into(),
                categories: BTreeMap::from([("residential".into(), brown)]),
            }),
            width: 0.,
            generalize: false,
            ..Default::default()
        };
        let mesh = scene.vertices(Tile::new(0, 0, 0).unwrap(), &style).unwrap();
        assert!(mesh.iter().any(|v| v.color == brown));
        assert!(mesh.iter().any(|v| v.color == fallback));
    }
    #[test]
    fn triangle_polygon_hole() {
        let j=r#"{"type":"Polygon","coordinates":[[[-10,-10],[10,-10],[10,10],[-10,10],[-10,-10]],[[-5,-5],[-5,5],[5,5],[5,-5],[-5,-5]]]}"#.parse().unwrap();
        let s = Scene::new(j).unwrap();
        let style = Style {
            width: 0.,
            ..Style::default()
        };
        assert_eq!(
            s.vertices(Tile::new(0, 0, 0).unwrap(), &style)
                .unwrap()
                .len(),
            24
        );
    }
}

#[cfg(test)]
mod label_seam_tests {
    use super::*;
    use crate::{
        gpu::cpu,
        tile::{unproject, ORIGIN},
    };
    use serde_json::json;
    const Z: u8 = 8;
    const BOUNDARY: f64 = 128. * 256.;
    const Y: f64 = 100. * 256. + 128.;
    fn ll(x: f64, y: f64) -> [f64; 2] {
        let scale = 2. * ORIGIN / ((1u64 << Z) as f64 * 256.);
        unproject([x * scale - ORIGIN, ORIGIN - y * scale])
    }
    fn scene(features: Vec<serde_json::Value>) -> Scene {
        Scene::new(
            json!({"type":"FeatureCollection","features":features})
                .to_string()
                .parse()
                .unwrap(),
        )
        .unwrap()
    }
    fn point(x: f64, y: f64, name: &str, priority: i32) -> serde_json::Value {
        json!({"type":"Feature","geometry":{"type":"Point","coordinates":ll(x,y)},"properties":{"name":name,"priority":priority}})
    }
    fn style() -> Style {
        Style {
            fill: [0.; 4],
            stroke: [0.; 4],
            point: [0.; 4],
            radius: 0.,
            width: 0.,
            label: Some(LabelStyle {
                priority_field: Some("priority".into()),
                ..LabelStyle::default()
            }),
            ..Style::default()
        }
    }
    fn tiles() -> (Tile, Tile) {
        (
            Tile::new(Z, 127, 100).unwrap(),
            Tile::new(Z, 128, 100).unwrap(),
        )
    }
    fn render(s: &Scene, tile: Tile, style: &Style) -> Vec<u8> {
        let mut rgba = cpu(&s.vertices(tile, style).unwrap());
        s.paint_labels(tile, style, &mut rgba).unwrap();
        rgba
    }
    fn stitched(s: &Scene, style: &Style) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let (left, right) = tiles();
        let a = render(s, left, style);
        let b = render(s, right, style);
        let mut merged = Vec::with_capacity(2 * a.len());
        for y in 0..SIZE as usize {
            let i = y * SIZE as usize * 4;
            let end = i + SIZE as usize * 4;
            merged.extend_from_slice(&a[i..end]);
            merged.extend_from_slice(&b[i..end]);
        }
        (a, b, merged)
    }
    #[test]
    fn stock_curves_do_not_expand_inactive_or_shared_source_halo(){
        let mut tangent=style();let label=tangent.label.as_mut().unwrap();
        label.placement=Placement::Line;label.min_zoom=17;label.repeat_distance=340.;
        let mut curve=tangent.clone();let l=curve.label.as_mut().unwrap();
        l.line_layout=labels::LineLabelLayout::FollowCurve;l.max_turn_deg=Some(35.);
        for z in 0..17{
            assert_eq!(curve.query_padding_for_zoom(z),tangent.query_padding_for_zoom(z));
        }
        // The composite source request uses the max of the layer padding
        // and existing shared neighborhood, not an enlarged compound halo.
        for z in 0..=22{
            assert_eq!(curve.query_padding_for_zoom(z).max(SHARED_QUERY_PADDING),
                       tangent.query_padding_for_zoom(z).max(SHARED_QUERY_PADDING));
        }
        assert_eq!(curve.query_padding_for_zoom(17),1024.);
    }
    #[test]
    fn curved_scene_keeps_global_line_phase_and_no_duplicate_candidates(){
        let coords=vec![ll(BOUNDARY-145.,Y-32.),ll(BOUNDARY-65.,Y-26.),ll(BOUNDARY-25.,Y-12.),ll(BOUNDARY,Y),ll(BOUNDARY+28.,Y+16.),ll(BOUNDARY+65.,Y+26.),ll(BOUNDARY+145.,Y+31.)];
        let scene=scene(vec![json!({"type":"Feature","geometry":{"type":"LineString","coordinates":coords},"properties":{"name":"Северная река","priority":10}})]);
        let mut style=style();let l=style.label.as_mut().unwrap();l.placement=Placement::Line;l.line_layout=labels::LineLabelLayout::FollowCurve;l.max_turn_deg=Some(40.);l.repeat_distance=0.;l.size=18.;
        let (left,right)=tiles();let c=scene.label_candidates(left,&style).unwrap();let r=scene.label_candidates(right,&style).unwrap();assert_eq!(c.len(),1);assert_eq!(r.len(),1);assert_eq!(c[0].key,r[0].key);
        let (a,b,merged)=stitched(&scene,&style);assert!(a.chunks_exact(4).any(|p|p[3]>0)&&b.chunks_exact(4).any(|p|p[3]>0));
        let mut wide=vec![0;SIZE as usize*SIZE as usize*8];labels::paint_candidates(c,style.label.as_ref().unwrap(),labels::tile_origin(left),2*SIZE as usize,SIZE as usize,&mut wide).unwrap();assert_eq!(merged,wide);
        let mut tangent=style.clone();let l=tangent.label.as_mut().unwrap();l.line_layout=labels::LineLabelLayout::Tangent;l.max_turn_deg=None;assert_ne!(stitched(&scene,&tangent).2,merged);
    }
    #[test]
    fn cyrillic_label_crosses_seam_byte_exact_against_global_render() {
        let text = "Северо-Восточная набережная реки";
        let s = scene(vec![
            point(BOUNDARY, Y, text, 10),
            point(BOUNDARY + 870., Y, "далеко", 5),
        ]);
        let style = style();
        let (a, b, merged) = stitched(&s, &style);
        let (left, right) = tiles();
        assert_ne!(
            s.label_candidates(left, &style).unwrap().len(),
            s.label_candidates(right, &style).unwrap().len()
        );
        assert!(a.chunks_exact(4).any(|p| p[3] > 0) && b.chunks_exact(4).any(|p| p[3] > 0));
        let mut wide = vec![0; SIZE as usize * SIZE as usize * 8];
        labels::paint_candidates(
            s.label_candidates(left, &style).unwrap(),
            style.label.as_ref().unwrap(),
            labels::tile_origin(left),
            2 * SIZE as usize,
            SIZE as usize,
            &mut wide,
        )
        .unwrap();
        assert_eq!(merged, wide);
        // Same pixels regardless of tile request order.
        assert_eq!(render(&s, right, &style), b);
        assert_eq!(render(&s, left, &style), a);
    }
    #[test]
    fn composed_rotated_background_and_size_field_are_byte_exact_at_seam(){
        let mut a=point(BOUNDARY,Y,"Озеро",10);
        let mut b=point(BOUNDARY,Y+140.,"Озеро",10);
        a["properties"]["height"]=json!(72);
        a["properties"]["size"]=json!(13);
        b["properties"]["height"]=json!(72);
        b["properties"]["size"]=json!(22);
        let s=scene(vec![a,b]);
        let mut style=style();
        let base=stitched(&s,&style).2;
        let label=style.label.as_mut().unwrap();
        label.extra_lines=vec![labels::LabelLine{field:"height".into(),field_format:None,json_path:None,suffix:" m".into()}];
        label.background=Some(labels::LabelBackground{color:[1.,0.,0.,1.],padding:5.});
        label.offset_px=[1.,-8.];
        label.angle_deg=25.;
        label.size_field=Some("size".into());
        let (a,b,merged)=stitched(&s,&style);
        assert_ne!(base,merged);
        assert!(a.chunks_exact(4).any(|p|p[0]==255&&p[1]==0&&p[3]==255));
        assert!(b.chunks_exact(4).any(|p|p[0]==255&&p[1]==0&&p[3]==255));
        let (left,right)=tiles();
        let candidates=s.label_candidates(left,&style).unwrap();
        assert_eq!(candidates.len(),2);
        assert!(candidates.iter().all(|c|c.text=="Озеро\n72 m"));
        assert_ne!(candidates[0].layout.height,candidates[1].layout.height);
        let mut wide=vec![0;SIZE as usize*SIZE as usize*8];
        labels::paint_candidates(candidates,style.label.as_ref().unwrap(),
            labels::tile_origin(left),2*SIZE as usize,SIZE as usize,&mut wide).unwrap();
        assert_eq!(wide,merged);
        assert_eq!(render(&s,right,&style),b);
        assert_eq!(render(&s,left,&style),a);
    }
    #[test]
    fn alternate_face_is_byte_exact_at_tile_seam_and_visually_distinct() {
        let s = scene(vec![point(BOUNDARY, Y, "Северная река", 10)]);
        let base = style();
        let baseline = stitched(&s, &base).2;
        let mut checked = 0;
        for face in labels::available_fonts() {
            if face == labels::FontFace::default() {
                continue;
            }
            let mut styled = base.clone();
            let label = styled.label.as_mut().unwrap();
            label.font_family = face.font_family;
            label.font_weight = face.font_weight;
            label.font_slant = face.font_slant;
            let (a, b, merged) = stitched(&s, &styled);
            assert!(a.chunks_exact(4).any(|p| p[3] > 0) && b.chunks_exact(4).any(|p| p[3] > 0));
            let (left, _) = tiles();
            let mut wide = vec![0; SIZE as usize * SIZE as usize * 8];
            labels::paint_candidates(
                s.label_candidates(left, &styled).unwrap(),
                styled.label.as_ref().unwrap(),
                labels::tile_origin(left),
                2 * SIZE as usize,
                SIZE as usize,
                &mut wide,
            )
            .unwrap();
            assert_eq!(merged, wide);
            if baseline != merged {
                checked += 1;
            }
        }
        if labels::available_fonts().len() > 1 {
            assert!(checked > 0);
        }
    }
    #[test]
    fn label_crosses_four_tile_corner_without_partial_loss() {
        let style = style();
        let label = style.label.as_ref().unwrap();
        let text = "Перекрёсток мировых тайлов";
        let layout = TextLayout::new(text, label).unwrap().unwrap();
        let corner_y = 101. * 256.;
        // The text anchor (after point offset) lies at both tile boundaries.
        let s = scene(vec![point(
            BOUNDARY,
            corner_y + 3. + layout.height as f64 / 2.,
            text,
            1,
        )]);
        let tiles = [
            Tile::new(Z, 127, 100).unwrap(),
            Tile::new(Z, 128, 100).unwrap(),
            Tile::new(Z, 127, 101).unwrap(),
            Tile::new(Z, 128, 101).unwrap(),
        ];
        let images = tiles.map(|t| render(&s, t, &style));
        assert!(images.iter().all(|i| i.chunks_exact(4).any(|p| p[3] > 0)));
        let mut merged = Vec::new();
        for row in 0..2 {
            for y in 0..SIZE as usize {
                let i = y * SIZE as usize * 4;
                let end = i + SIZE as usize * 4;
                merged.extend_from_slice(&images[row * 2][i..end]);
                merged.extend_from_slice(&images[row * 2 + 1][i..end]);
            }
        }
        let mut reference = vec![0; SIZE as usize * SIZE as usize * 16];
        labels::paint_candidates(
            s.label_candidates(tiles[0], &style).unwrap(),
            label,
            labels::tile_origin(tiles[0]),
            2 * SIZE as usize,
            2 * SIZE as usize,
            &mut reference,
        )
        .unwrap();
        assert_eq!(merged, reference);
    }

    #[test]
    fn priority_collision_ignores_feature_input_order_and_is_seam_safe() {
        let high = point(BOUNDARY, Y, "Главная улица", 50);
        let low = point(BOUNDARY + 1., Y, "Низкий приоритет", 1);
        let style = style();
        let a = stitched(&scene(vec![high.clone(), low.clone()]), &style).2;
        let b = stitched(&scene(vec![low, high.clone()]), &style).2;
        let expected = stitched(&scene(vec![high]), &style).2;
        assert_eq!(a, b);
        assert_eq!(a, expected);
    }
    #[test]
    fn polygon_center_and_hole_anchor_are_inside() {
        let outer = vec![[0., 0.], [8., 0.], [8., 8.], [0., 8.], [0., 0.]];
        let tri = vec![[0., 0.], [8., 0.], [8., 8.], [0., 0.], [8., 8.], [0., 8.]];
        assert_eq!(interior_centroid(&[outer.clone()], &tri), Some([4., 4.]));
        let hole = vec![[2., 2.], [2., 6.], [6., 6.], [6., 2.], [2., 2.]];
        let s = scene(vec![json!({"type":"Feature","geometry":{"type":"Polygon",
          "coordinates":[outer.iter().map(|p|ll(BOUNDARY+p[0]*10.,Y+p[1]*10.)).collect::<Vec<_>>(),
                          hole.iter().map(|p|ll(BOUNDARY+p[0]*10.,Y+p[1]*10.)).collect::<Vec<_>>()]},
          "properties":{"name":"Полигон"}})]);
        let item = s.tree.iter().next().unwrap();
        let p = labels::world_pixel(Z, item.polygon_anchor.unwrap());
        assert!(p[0] > BOUNDARY && p[0] < BOUNDARY + 80. && p[1] > Y && p[1] < Y + 80.);
        assert!(
            !(p[0] > BOUNDARY + 20. && p[0] < BOUNDARY + 60. && p[1] > Y + 20. && p[1] < Y + 60.)
        );
    }
    #[test]
    fn contour_numeric_elevation_repeats_and_stitches() {
        let s = scene(vec![
            json!({"type":"Feature","geometry":{"type":"LineString",
          "coordinates":[ll(BOUNDARY-128.,Y),ll(BOUNDARY+640.,Y)]},"properties":{"elevation":135}}),
        ]);
        let mut style = style();
        style.label = Some(LabelStyle {
            field: "elevation".into(),
            suffix: " м".into(),
            repeat_distance: 256.,
            ..LabelStyle::default()
        });
        let (left, right) = tiles();
        let candidates = s.label_candidates(left, &style).unwrap();
        assert_eq!(candidates.len(), 3);
        assert!(candidates
            .iter()
            .all(|c| c.text == "135 м" && c.angle.abs() < 1e-8));
        let (a, b, merged) = stitched(&s, &style);
        assert!(a.chunks_exact(4).any(|p| p[3] > 0) && b.chunks_exact(4).any(|p| p[3] > 0));
        let mut wide = vec![0; SIZE as usize * SIZE as usize * 8];
        labels::paint_candidates(
            candidates,
            style.label.as_ref().unwrap(),
            labels::tile_origin(left),
            2 * SIZE as usize,
            SIZE as usize,
            &mut wide,
        )
        .unwrap();
        assert_eq!(merged, wide);
        assert!(!s.label_candidates(right, &style).unwrap().is_empty());
    }
    #[test]
    fn dash_bend_rounds_only_inside_on_run_across_tile_seam() {
        // East then south, exactly at the tile boundary. Upper-right corner
        // is not covered by either rectangular segment without a join.
        let bend = |offset: f64| {
            scene(vec![
                json!({"type":"Feature","geometry":{"type":"LineString","coordinates":[ll(BOUNDARY-offset,Y),ll(BOUNDARY,Y),ll(BOUNDARY,Y+40.)]}}),
            ])
        };
        let style = Style {
            width: 10.,
            stroke: [0.1, 0.2, 0.3, 1.],
            dash: Some([20., 10.]),
            ..Style::default()
        };
        let (left, right) = tiles();
        let continuous = bend(10.);
        let r = cpu(&continuous.vertices(right, &style).unwrap());
        let l = cpu(&continuous.vertices(left, &style).unwrap());
        let at = |buf: &[u8], x: usize, y: usize| buf[(y * SIZE as usize + x) * 4 + 3];
        assert_eq!(at(&r, 1, 126), 255);
        assert_eq!(at(&l, 255, 126), 255);
        assert_eq!(at(&r, 4, 123), 0);
        // At end of the on-run, do not round into the off-run.
        let gap = cpu(&bend(20.).vertices(right, &style).unwrap());
        assert_eq!(at(&gap, 1, 126), 0);
        let off = cpu(&bend(25.).vertices(right, &style).unwrap());
        assert_eq!(at(&off, 1, 126), 0);
        // Mirrored bend with a duplicate vertex; outer arc stays a single
        // translucent stroke rather than a dark overlapping join.
        let mirror = scene(vec![
            json!({"type":"Feature","geometry":{"type":"LineString","coordinates":[ll(BOUNDARY-10.,Y),ll(BOUNDARY,Y),ll(BOUNDARY,Y),ll(BOUNDARY,Y-40.)]}}),
        ]);
        let mut translucent = style.clone();
        translucent.stroke[3] = 0.5;
        let r = cpu(&mirror.vertices(right, &translucent).unwrap());
        assert_eq!(at(&r, 1, 129), 128);
        assert_eq!(at(&r, 4, 132), 0);
    }
    #[test]
    fn component_stack_offset_rotation_order_and_collision_bounds() {
        let s=scene(vec![point(BOUNDARY,Y,"",0)]);
        let red=SymbolComponent{shape:SymbolShape::Square,radius:12.,color:[1.,0.,0.,1.],offset:[0.,0.],angle:45.};
        let blue=SymbolComponent{shape:SymbolShape::Circle,radius:4.,color:[0.,0.,1.,1.],offset:[8.,0.],angle:0.};
        let mut style=Style{point:[0.;4],radius:0.,symbol:Some(SymbolStyle{components:vec![red.clone(),blue],..Default::default()}),..Default::default()};
        let (left,right)=tiles();
        assert!(style.validate().is_ok() && style.may_draw_points());
        let l=cpu(&s.vertices(left,&style).unwrap());let r=cpu(&s.vertices(right,&style).unwrap());
        let at=|buf:&[u8],x:usize,y:usize|{let i=(y*256+x)*4;[buf[i],buf[i+1],buf[i+2],buf[i+3]]};
        assert_eq!(at(&l,255,128),[255,0,0,255]);
        assert_eq!(at(&r,8,128),[0,0,255,255]);
        assert_eq!(at(&r,14,128),[255,0,0,255]);
        assert_eq!(at(&r,19,128),[0;4]);
        let features=s.shared_features(right,&style,None,16).unwrap();
        assert_eq!(features.len(),1);assert!(features[0].point.is_some());
        assert!(features[0].boxes[0].upper()[0]>=BOUNDARY+16.);
        let mut base=style.clone();base.clear_point_expressions();
        assert!(!base.may_draw_points());assert!(s.vertices(right,&base).unwrap().is_empty());
        style.symbol.as_mut().unwrap().components.reverse();
        assert_eq!(at(&cpu(&s.vertices(right,&style).unwrap()),8,128),[255,0,0,255]);
        style.symbol.as_mut().unwrap().components[0].radius=33.;
        assert!(style.validate().is_err());
    }
    #[test]
    fn custom_dash_sequence_phase_on_both_xyz_tiles() {
        let s=scene(vec![json!({"type":"Feature","geometry":{"type":"LineString",
            "coordinates":[ll(BOUNDARY-100.,Y+0.5),ll(BOUNDARY+100.,Y+0.5)]}})]);
        let pattern=DashPattern{segments:vec![8.,4.,2.,6.],offset:3.};
        let mut style=Style{width:3.,stroke:[1.,0.,0.,1.],generalize:true,
            line_options:Some(LineOptions{cap:LineCap::Butt,dash_pattern:Some(pattern.clone()),..Default::default()}),..Default::default()};
        assert!(style.validate().is_ok());assert_eq!(style.line_tolerance(Z),0.);
        let (left,right)=tiles();
        let l=cpu(&s.vertices(left,&style).unwrap());let r=cpu(&s.vertices(right,&style).unwrap());
        for x in -98i32..98 {
            let at=if x<0{l[(128*256+(x+256)as usize)*4+3]}else{r[(128*256+x as usize)*4+3]};
            let phase=(x as f64+100.5+3.).rem_euclid(20.);
            assert_eq!(at,if phase<8. || (12. ..14.).contains(&phase){255}else{0},"x={x}, phase={phase}");
        }
        style.dash=Some([8.,4.]);assert!(style.validate().is_err());
        style.dash=None;style.line_options.as_mut().unwrap().dash_pattern.as_mut().unwrap().segments.push(1.);
        assert!(style.validate().is_err());
    }
    #[test]
    fn dashed_line_phase_is_continuous_across_xyz_boundary() {
        let s = scene(vec![
            json!({"type":"Feature","geometry":{"type":"LineString",
            "coordinates":[ll(BOUNDARY-101.,Y+0.5),ll(BOUNDARY+140.,Y+0.5)]},"properties":{}}),
        ]);
        let style = Style {
            width: 3.,
            stroke: [0.1, 0.2, 0.3, 1.],
            dash: Some([7., 5.]),
            ..Style::default()
        };
        let (a, b) = tiles();
        let l = cpu(&s.vertices(a, &style).unwrap());
        let r = cpu(&s.vertices(b, &style).unwrap());
        let at = |buf: &[u8], x: usize| buf[(128 * SIZE as usize + x) * 4 + 3];
        assert_eq!(at(&l, 255), 255);
        assert_eq!(at(&r, 0), 255);
        assert_eq!(at(&r, 1), 255);
        assert_eq!(at(&r, 2), 0);
        assert_eq!(at(&r, 6), 0);
        assert_eq!(at(&r, 7), 255);
    }
    #[test]
    fn hatch_global_phase_matches_analytic_reference_and_preserves_hole() {
        let outer = [
            [BOUNDARY - 200., Y - 100.],
            [BOUNDARY + 200., Y - 100.],
            [BOUNDARY + 200., Y + 100.],
            [BOUNDARY - 200., Y + 100.],
            [BOUNDARY - 200., Y - 100.],
        ];
        let hole = [
            [BOUNDARY - 15., Y - 15.],
            [BOUNDARY - 15., Y + 15.],
            [BOUNDARY + 15., Y + 15.],
            [BOUNDARY + 15., Y - 15.],
            [BOUNDARY - 15., Y - 15.],
        ];
        let ring = |r: &[[f64; 2]]| r.iter().map(|p| ll(p[0], p[1])).collect::<Vec<_>>();
        let scene = scene(vec![
            json!({"type":"Feature","geometry":{"type":"Polygon","coordinates":[ring(&outer),ring(&hole)]}}),
        ]);
        for angle in [0., 37., 90., 135.] {
            let h = HatchStyle {
                color: [0.2, 0.5, 0.2, 1.],
                spacing: 9.75,
                width: 2.5,
                angle,
            };
            let style = Style {
                fill: [0.; 4],
                stroke: [0.; 4],
                width: 0.,
                hatch: Some(h.clone()),
                ..Style::default()
            };
            let (left, right) = tiles();
            for tile in [left, right] {
                let pixels = cpu(&scene.vertices(tile, &style).unwrap());
                let origin = labels::tile_origin(tile);
                let a = angle.to_radians();
                let mut mismatch = 0;
                let mut total = 0;
                let mut seam_mismatch = 0;
                for y in 35..221 {
                    for x in 0..256 {
                        let wx = origin[0] + x as f64;
                        let wy = origin[1] + y as f64;
                        if (wx - BOUNDARY).abs() > 190. {
                            continue;
                        }
                        let inside_hole = (wx - BOUNDARY).abs() < 14. && (wy - Y).abs() < 14.;
                        if inside_hole {
                            assert_eq!(pixels[(y * 256 + x) * 4 + 3], 0);
                            continue;
                        }
                        if (wx - BOUNDARY).abs() < 16. && (wy - Y).abs() < 16. {
                            continue;
                        }
                        let mut covered = 0;
                        let mut ambiguous = false;
                        for (dx, dy) in [
                            (0.375, 0.125),
                            (0.875, 0.375),
                            (0.125, 0.625),
                            (0.625, 0.875),
                        ] {
                            let p =
                                (-(wx + dx) * a.sin() + (wy + dy) * a.cos()).rem_euclid(h.spacing);
                            let d = p.min(h.spacing - p);
                            if (d - h.width / 2.).abs() < 0.002 {
                                ambiguous = true;
                            }
                            if d < h.width / 2. {
                                covered += 1;
                            }
                        }
                        if !ambiguous {
                            total += 1;
                            if pixels[(y * 256 + x) * 4 + 3]
                                != (covered as f64 * 255. / 4.).round() as u8
                            {
                                mismatch += 1;
                                if x == 0 || x == 255 {
                                    seam_mismatch += 1;
                                }
                            }
                        }
                    }
                }
                eprintln!("angle {angle} tile {} analytical mismatches {mismatch}/{total} seam {seam_mismatch}",tile.x);
                assert!(mismatch * 1000 <= total * 2);
                assert_eq!(seam_mismatch, 0);
            }
        }
    }
    #[test]
    fn compound_width_and_bottom_symbol_at_shared_seam() {
        let road = scene(vec![
            json!({"type":"Feature","geometry":{"type":"LineString","coordinates":[ll(BOUNDARY-80.,Y),ll(BOUNDARY+80.,Y)]}}),
        ]);
        let s = Style {
            width: 4.,
            stroke: [1., 1., 0., 1.],
            casing: Some(CasingStyle {
                color: [0., 0., 0., 1.],
                width: 10.,
            }),
            ..Style::default()
        };
        let (l, r) = tiles();
        for (tile, x) in [(l, 255), (r, 0)] {
            let p = cpu(&road.vertices(tile, &s).unwrap());
            let get = |y: usize| &p[(y * 256 + x) * 4..(y * 256 + x) * 4 + 4];
            assert_eq!(get(128), &[255, 255, 0, 255]);
            assert_eq!(get(124), &[0, 0, 0, 255]);
            assert_eq!(get(122), &[0, 0, 0, 0]);
        }
        let marker = scene(vec![point(BOUNDARY, Y, "", 0)]);
        let s = Style {
            radius: 12.,
            symbol: Some(SymbolStyle {
                shape: SymbolShape::Square,
                anchor: SymbolAnchor::Bottom,
                ..Default::default()
            }),
            point: [1., 0., 0., 1.],
            ..Style::default()
        };
        for (tile, x) in [(l, 255), (r, 0)] {
            let p = cpu(&marker.vertices(tile, &s).unwrap());
            assert_eq!(p[(105 * 256 + x) * 4 + 3], 255);
            assert_eq!(p[(127 * 256 + x) * 4 + 3], 255);
            assert_eq!(p[(128 * 256 + x) * 4 + 3], 0);
        }
    }
    #[test]
    fn civil_symbol_validation_and_physical_conversion() {
        assert!((mm_to_px(25.4, 96.).unwrap() - 96.).abs() < 1e-10);
        assert!(mm_to_px(-1., 96.).is_err());
        assert_eq!(
            serde_json::to_value(Style::default())
                .unwrap()
                .as_object()
                .unwrap()
                .len(),
            6
        );
        let mut s = Style::default();
        s.casing = Some(CasingStyle {
            color: [0., 0., 0., 1.],
            width: 0.,
        });
        assert!(s.validate().is_err());
        s.casing = None;
        s.hatch = Some(HatchStyle {
            color: [0., 0., 0., 1.],
            width: 8.,
            spacing: 2.,
            angle: 30.,
        });
        assert!(s.validate().is_err());
        s.hatch.as_mut().unwrap().spacing = 10.;
        assert!(s.validate().is_ok());
    }
    #[test]
    fn style_defaults_and_invalid_label_values() {
        let json = serde_json::to_value(Style::default()).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 6);
        let mut style = Style::default();
        style.label = Some(LabelStyle {
            size: 33.,
            ..LabelStyle::default()
        });
        assert!(style.validate().is_err());
        style.label = Some(LabelStyle::default());
        style.dash = Some([0., 5.]);
        assert!(style.validate().is_err());
        style.dash = Some([3., 5.]);
        assert!(style.validate().is_ok());
    }
}

#[cfg(test)]
mod metadata_tests {
    use super::*;
    #[test]
    fn metadata_counts_features_not_multipart_pieces() {
        let j=r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"MultiPoint","coordinates":[[1,2],[3,4]]},"properties":{}},{"type":"Feature","geometry":{"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]]},"properties":{}},{"type":"Feature","geometry":null,"properties":{}}]}"#.parse().unwrap();
        let m = Scene::new(j).unwrap().metadata();
        assert_eq!(m.feature_count, 2);
        assert_eq!(m.point_parts, 2);
        assert_eq!(m.line_parts, 0);
        assert_eq!(m.polygon_parts, 1);
        assert_eq!(m.geometry_type, "Mixed");
        let p = Scene::new(r#"{"type":"Point","coordinates":[0,0]}"#.parse().unwrap())
            .unwrap()
            .metadata();
        assert_eq!(p.feature_count, 1);
        assert_eq!(p.geometry_type, "Point");
    }
}

#[cfg(test)]
mod generalization_integration {
    use super::*;
    fn parse(features: &str) -> Scene {
        Scene::new(
            format!(r#"{{"type":"FeatureCollection","features":[{features}]}}"#)
                .parse()
                .unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn recognizes_imported_building_kind_and_honors_explicit_no() {
        let scene = parse(
            r#"{"type":"Feature","properties":{"kind":"building"},"geometry":{"type":"Polygon","coordinates":[[[0.4,-0.4],[0.8,-0.4],[0.8,-0.8],[0.4,-0.8],[0.4,-0.4]]]}},
        {"type":"Feature","properties":{"kind":"building"},"geometry":{"type":"Polygon","coordinates":[[[1.6,-1.6],[2.0,-1.6],[2.0,-2.0],[1.6,-2.0],[1.6,-1.6]]]}},
        {"type":"Feature","properties":{"kind":"building","building":"no"},"geometry":{"type":"Polygon","coordinates":[[[2.6,-2.6],[3.0,-2.6],[3.0,-3.0],[2.6,-3.0],[2.6,-2.6]]]}}"#,
        );
        let style = Style {
            width: 0.,
            ..Style::default()
        };
        assert_eq!(scene.tree.iter().filter(|i| i.building).count(), 2);
        assert_eq!(
            scene
                .vertices(Tile::new(0, 0, 0).unwrap(), &style)
                .unwrap()
                .len(),
            12
        );
    }
    #[test]
    fn optional_culling_and_thinning_follow_zoom_and_style() {
        let scene = parse(
            r#"{"type":"Feature","properties":{},"geometry":{"type":"MultiPoint","coordinates":[[0.4,-0.4],[0.8,-0.4],[1.2,-0.4]]}},
        {"type":"Feature","properties":{},"geometry":{"type":"Polygon","coordinates":[[[0.4,-0.4],[0.8,-0.4],[0.8,-0.8],[0.4,-0.8],[0.4,-0.4]]]}},
        {"type":"Feature","properties":{},"geometry":{"type":"LineString","coordinates":[[0.4,-0.4],[0.8,-0.4]]}}"#,
        );
        let mut style = Style {
            generalization: Some(Generalization {
                max_zoom: 0,
                min_polygon_bbox_px2: 1.,
                min_line_extent_px: 1.,
                point_cell_px: 8.,
                ..Generalization::default()
            }),
            ..Style::default()
        };
        let low = Tile::new(0, 0, 0).unwrap();
        let high = Tile::new(1, 1, 1).unwrap();
        assert_eq!(scene.vertices(low, &style).unwrap().len(), 48);
        let high_count = scene.vertices(high, &style).unwrap().len();
        style.generalize = false;
        assert!(scene.vertices(low, &style).unwrap().len() > 48);
        assert_eq!(scene.vertices(high, &style).unwrap().len(), high_count);
        assert_eq!(scene.metadata().feature_count, 3);
    }
    #[test]
    fn global_cell_selection_works_across_tile_seams() {
        // 12px cells straddle the x=256 world-pixel seam at z1.
        let scene = parse(
            r#"{"type":"Feature","properties":{},"geometry":{"type":"MultiPoint","coordinates":[[-0.2,-1],[0.2,-1],[0.4,-1]]}}"#,
        );
        let style = Style {
            radius: 5.,
            generalization: Some(Generalization {
                point_cell_px: 12.,
                ..Generalization::default()
            }),
            ..Style::default()
        };
        let origin = |t: Tile| {
            let vertices = scene.vertices(t, &style).unwrap();
            assert_eq!(vertices.len(), 48);
            let point = vertices[0].pos;
            [
                ((point[0] as f64 + 1.) * 128.) + t.x as f64 * 256.,
                ((1. - point[1] as f64) * 128.) + t.y as f64 * 256.,
            ]
        };
        let left = origin(Tile::new(1, 0, 1).unwrap());
        let right = origin(Tile::new(1, 1, 1).unwrap());
        assert!((left[0] - right[0]).abs() < 0.0001 && (left[1] - right[1]).abs() < 0.0001);
    }
    #[test]
    fn a_wiggly_line_reduces_mesh_and_dashed_geometry_stays_exact() {
        let coords: Vec<_> = (0..1000)
            .map(|i| [i as f64 * 0.001, (i % 2) as f64 * 0.001])
            .collect();
        let scene = Scene::new(
            serde_json::json!({"type":"LineString","coordinates":coords})
                .to_string()
                .parse()
                .unwrap(),
        )
        .unwrap();
        let tile = Tile::new(0, 0, 0).unwrap();
        let mut style = Style {
            generalize: false,
            ..Style::default()
        };
        let raw = scene.vertices(tile, &style).unwrap().len();
        style.generalize = true;
        let simplified = scene.vertices(tile, &style).unwrap().len();
        assert!(simplified < raw / 10, "raw {raw}, simplified {simplified}");
        style.dash = Some([4., 2.]);
        let dashed = scene.vertices(tile, &style).unwrap().len();
        style.generalize = false;
        assert_eq!(dashed, scene.vertices(tile, &style).unwrap().len());
    }
    #[test]
    fn synthetic_contours_mesh_reduction() {
        let scene = Scene::new(
            include_str!("../../tests/fixtures/regional/data/test-contours.geojson")
                .parse()
                .unwrap(),
        )
        .unwrap();
        let [x, y] = crate::tile::project(&[37.62, 54.19]).unwrap();
        let n = 1u32 << 12;
        let o = crate::tile::ORIGIN;
        let tile = Tile::new(
            12,
            ((x + o) / (2. * o) * n as f64) as u32,
            ((o - y) / (2. * o) * n as f64) as u32,
        )
        .unwrap();
        let mut style = Style {
            generalize: false,
            ..Style::default()
        };
        let before_time = std::time::Instant::now();
        let before = scene.vertices(tile, &style).unwrap().len();
        let raw_time = before_time.elapsed();
        style.generalize = true;
        style.generalization = Some(Generalization {
            line_tolerance_px: 0.75,
            ..Generalization::default()
        });
        let after_time = std::time::Instant::now();
        let after = scene.vertices(tile, &style).unwrap().len();
        eprintln!(
            "Synthetic contour regression: {} features; z12 mesh {} -> {} vertices, elapsed {:?} -> {:?}",
            scene.metadata().feature_count,
            before,
            after,
            raw_time,
            after_time.elapsed()
        );
        assert!(
            after > 0 && after < before,
            "before {before}, after {after}"
        );
    }
}

#[cfg(test)]
mod declutter_integration {
    use super::*;
    fn collection(rows: &[([f64; 2], f64, &str)]) -> Scene {
        let features:Vec<_>=rows.iter().map(|(p,rank,name)|serde_json::json!({"type":"Feature","properties":{"importance":rank,"name":name},"geometry":{"type":"Point","coordinates":p}})).collect();
        Scene::new(
            serde_json::json!({"type":"FeatureCollection","features":features})
                .to_string()
                .parse()
                .unwrap(),
        )
        .unwrap()
    }
    fn style() -> Style {
        Style {
            radius: 5.,
            point_declutter: Some(PointDeclutter {
                priority_field: Some("importance".into()),
                buffer_px: 8.,
                min_zoom: 1,
                max_zoom: 1,
            }),
            label: Some(LabelStyle {
                field: "name".into(),
                ..LabelStyle::default()
            }),
            ..Style::default()
        }
    }
    fn render(s: &Scene, t: Tile, style: &Style) -> Vec<u8> {
        let mut rgba = crate::gpu::cpu(&s.vertices(t, style).unwrap());
        s.paint_labels(t, style, &mut rgba).unwrap();
        rgba
    }
    #[test]
    fn point_and_text_choose_same_highest_priority_across_tile_edge() {
        let rows = [
            ([-0.5, -4.], 1., "OLD"),
            ([0.5, -4.], 20., "Важный"),
            ([0.5, -4.], 20., "Я"),
        ];
        let scene = collection(&rows);
        let rev = collection(&[rows[2], rows[1], rows[0]]);
        let expected = collection(&[rows[1]]);
        let style = style();
        for tile in [Tile::new(1, 0, 1).unwrap(), Tile::new(1, 1, 1).unwrap()] {
            let vertices = scene.vertices(tile, &style).unwrap();
            assert_eq!(vertices.len(), 48);
            let candidates = scene.label_candidates(tile, &style).unwrap();
            assert_eq!(candidates.len(), 1);
            assert_eq!(candidates[0].text, "Важный");
            assert_eq!(
                render(&scene, tile, &style),
                render(&expected, tile, &style)
            );
            assert_eq!(render(&scene, tile, &style), render(&rev, tile, &style));
        }
        // Compare adjacent tile label strips to one wider world-pixel render.
        let left = Tile::new(1, 0, 1).unwrap();
        let right = Tile::new(1, 1, 1).unwrap();
        let mut wide = vec![0; 512 * 256 * 4];
        labels::paint_candidates_with_buffer(
            scene.label_candidates(left, &style).unwrap(),
            style.label.as_ref().unwrap(),
            8.,
            labels::tile_origin(left),
            512,
            256,
            &mut wide,
        )
        .unwrap();
        for (x, tile) in [left, right].into_iter().enumerate() {
            let mut tile_rgba = vec![0; 256 * 256 * 4];
            scene.paint_labels(tile, &style, &mut tile_rgba).unwrap();
            for row in 0..256 {
                assert_eq!(
                    &tile_rgba[row * 256 * 4..(row + 1) * 256 * 4],
                    &wide[(row * 512 + x * 256) * 4..(row * 512 + x * 256 + 256) * 4]
                );
            }
        }
        // Zoom gating and absence of rule retain the original independent symbols.
        assert_eq!(
            scene
                .vertices(Tile::new(0, 0, 0).unwrap(), &style)
                .unwrap()
                .len(),
            144
        );
        assert!(style.query_padding_for_zoom(1) >= POINT_TEXT_QUERY_PADDING);
        assert!(style.query_padding_for_zoom(0) < POINT_TEXT_QUERY_PADDING);
    }
    #[test]
    fn text_boxes_not_only_marker_distances_decide_collision() {
        // x distance ~21px here, icons of 5px radius do not overlap, but text rectangles do.
        let scene = collection(&[
            ([-7.5, -4.], 9., "Long important station"),
            ([7.5, -4.], 1., "Other station"),
        ]);
        let mut style = style();
        style.point_declutter.as_mut().unwrap().buffer_px = 0.;
        let tile = Tile::new(1, 0, 1).unwrap();
        let visible = scene.point_visibility(tile, &style).unwrap().unwrap();
        assert_eq!(visible.len(), 1);
        assert!(visible.contains(&0));
        style.label = None;
        let visible = scene.point_visibility(tile, &style).unwrap().unwrap();
        assert_eq!(visible.len(), 2);
    }
}

#[cfg(test)]
mod building_contour_integration {
    use super::*;
    fn xy(x: f64, y: f64) -> [f64; 2] {
        let m = metres_per_px(1);
        crate::tile::unproject([-crate::tile::ORIGIN + x * m, crate::tile::ORIGIN - y * m])
    }
    fn rect(x: f64, y: f64, w: f64, h: f64, kind: &str) -> serde_json::Value {
        serde_json::json!({"type":"Feature","properties":{"kind":kind},"geometry":{"type":"Polygon","coordinates":[[xy(x,y),xy(x+w,y),xy(x+w,y+h),xy(x,y+h),xy(x,y)]]}})
    }
    #[test]
    fn aggregate_contour_joins_near_buildings_but_not_quarter_bbox() {
        let features = [
            rect(250.1, 270.1, 4., 4., "building"),
            rect(256.1, 270.1, 4., 4., "building"),
            rect(250.1, 276.1, 4., 4., "building"),
            rect(280.1, 280.1, 4., 4., "building"),
            rect(265.1, 270.1, 4., 4., "park"),
        ];
        let scene = Scene::new(
            serde_json::json!({"type":"FeatureCollection","features":features})
                .to_string()
                .parse()
                .unwrap(),
        )
        .unwrap();
        let style = Style {
            width: 0.,
            fill: [1., 0., 0., 1.],
            building_aggregation: Some(BuildingAggregation::default()),
            ..Style::default()
        };
        let left = Tile::new(1, 0, 1).unwrap();
        let right = Tile::new(1, 1, 1).unwrap();
        let l = crate::gpu::cpu(&scene.vertices(left, &style).unwrap());
        let r = crate::gpu::cpu(&scene.vertices(right, &style).unwrap());
        let sample = |buf: &[u8], x: usize, y: usize| buf[(y * 256 + x) * 4 + 3];
        assert_eq!(sample(&l, 255, 16), 255, "gap at tile border should close");
        assert_eq!(sample(&r, 2, 22), 0, "empty quarter corner must stay empty");
        assert_eq!(
            sample(&r, 25, 25),
            255,
            "isolated building remains unchanged"
        );
        let mut mesh = Vec::new();
        let items: Vec<_> = scene.tree.iter().collect();
        assert_eq!(
            scene
                .building_contours(
                    &items,
                    left,
                    &style,
                    style.building_aggregation.as_ref().unwrap(),
                    &mut mesh
                )
                .unwrap()
                .len(),
            3
        );
    }
    #[test]
    fn categorical_contours_only_join_same_class_when_explicitly_enabled() {
        let with_class = |x, y, class| {
            let mut f = rect(x, y, 4., 4., "building");
            f["properties"]["tags"] = serde_json::json!({"map:quarter_class": class});
            f
        };
        let features = [
            with_class(250.1, 270.1, "rural"),
            with_class(256.1, 270.1, "rural"),
            with_class(250.1, 290.1, "noncombustible"),
            with_class(256.1, 290.1, "urban_type"),
            with_class(280.1, 310.1, "unknown"),
            with_class(286.1, 310.1, "unknown"),
        ];
        let scene = Scene::new(
            serde_json::json!({"type":"FeatureCollection","features":features})
                .to_string().parse().unwrap(),
        ).unwrap();
        let mut style = Style {
            width: 0.,
            fill: [0.5, 0.5, 0.5, 1.],
            feature_fill: Some(FeatureFill {
                field: "tags.map:quarter_class".into(),
                categories: BTreeMap::from([
                    ("rural".into(), [0., 1., 0., 1.]),
                    ("noncombustible".into(), [1., 0., 0., 1.]),
                    ("urban_type".into(), [1., 1., 0., 1.]),
                    ("unknown".into(), [0.5, 0.5, 0.5, 1.]),
                ]),
            }),
            building_aggregation: Some(BuildingAggregation {
                separate_feature_fill: true,
                ..BuildingAggregation::default()
            }),
            ..Style::default()
        };
        let left = Tile::new(1, 0, 1).unwrap();
        let right = Tile::new(1, 1, 1).unwrap();
        let l = crate::gpu::cpu(&scene.vertices(left, &style).unwrap());
        let r = crate::gpu::cpu(&scene.vertices(right, &style).unwrap());
        let sample = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
            buf[(y * 256 + x) * 4..(y * 256 + x) * 4 + 4].try_into().unwrap()
        };
        assert_eq!(sample(&l, 255, 16), [0, 255, 0, 255]);
        assert_eq!(sample(&r, 1, 16), [0, 255, 0, 255]);
        assert_eq!(sample(&l, 255, 36)[3], 0);
        assert_eq!(sample(&r, 1, 36), [255, 255, 0, 255]);
        assert_eq!(sample(&r, 29, 56), sample(&r, 25, 56));
        assert_eq!(sample(&r, 29, 56)[3], 255);
        style.building_aggregation.as_mut().unwrap().separate_feature_fill = false;
        let old = crate::gpu::cpu(&scene.vertices(left, &style).unwrap());
        assert_eq!(sample(&old, 255, 16)[3], 0);
    }
    #[test]
    fn actual_regional_buildings_optional_benchmark() {
        let Ok(path) = std::env::var("MAP_GENERALIZATION_REGION_BUILDINGS") else {
            eprintln!("Regional extracted buildings benchmark opt-in");
            return;
        };
        let scene = Scene::new(std::fs::read_to_string(path).unwrap().parse().unwrap()).unwrap();
        let [x, y] = crate::tile::project(&[37.62, 54.19]).unwrap();
        let n = 1u32 << 12;
        let o = crate::tile::ORIGIN;
        let tile = Tile::new(
            12,
            ((x + o) / (2. * o) * n as f64) as u32,
            ((o - y) / (2. * o) * n as f64) as u32,
        )
        .unwrap();
        let style = Style {
            width: 0.,
            building_aggregation: Some(BuildingAggregation::default()),
            ..Style::default()
        };
        let mut aggregated_mesh = Vec::new();
        let items: Vec<_> = scene.tree.iter().collect();
        let selected = scene
            .building_contours(
                &items,
                tile,
                &style,
                style.building_aggregation.as_ref().unwrap(),
                &mut aggregated_mesh,
            )
            .unwrap()
            .len();
        let mut raw = style.clone();
        raw.generalize = false;
        let before = scene.vertices(tile, &raw).unwrap().len();
        let start = std::time::Instant::now();
        let after = scene.vertices(tile, &style).unwrap().len();
        eprintln!("Regional PBF buildings: {} features; {} parts participate; z12 fill mesh {} -> {}; aggregate geometry call {:?}",scene.metadata().feature_count,selected,before,after,start.elapsed());
        assert!(selected > 0 && after > 0);
    }
}

#[cfg(test)]
mod image_marker_integration {
    use super::*;
    use crate::marker::{MarkerAnchor, PointAssetStyle};
    #[test]
    fn real_image_bounds_suppress_point_bundle_and_primitive_is_absent() {
        let features = [([-5., -4.], 1., "OLD"), ([5., -4.], 10., "New")];
        let scene = |rows: &[([f64; 2], f64, &str)]| {
            Scene::new(serde_json::json!({"type":"FeatureCollection","features":rows.iter().map(|(p,rank,name)|serde_json::json!({"type":"Feature","properties":{"importance":rank,"name":name},"geometry":{"type":"Point","coordinates":p}})).collect::<Vec<_>>()}).to_string().parse().unwrap()).unwrap()
        };
        let s = scene(&features);
        let expected = scene(&[features[1]]);
        let style = Style {
            radius: 1.,
            point_asset: Some(PointAssetStyle {
                asset_id: "a".repeat(64),
                size: 40.,
                angle: 23.,
                anchor: MarkerAnchor::Bottom,
                ..PointAssetStyle::default()
            }),
            point_declutter: Some(PointDeclutter {
                priority_field: Some("importance".into()),
                buffer_px: 4.,
                ..PointDeclutter::default()
            }),
            label: Some(LabelStyle::default()),
            ..Style::default()
        };
        let sprite = image::RgbaImage::from_pixel(32, 16, image::Rgba([220, 40, 20, 255]));
        let marker = MarkerLayout::new(style.point_asset.as_ref().unwrap(), &sprite).unwrap();
        let render = |s: &Scene, tile: Tile| {
            let v = s.vertices(tile, &style).unwrap();
            assert!(v.is_empty());
            let mut rgba = crate::gpu::cpu(&v);
            s.paint_markers(tile, &style, &marker, &sprite, &mut rgba)
                .unwrap();
            s.paint_labels_with_marker(tile, &style, Some(&marker), &mut rgba)
                .unwrap();
            rgba
        };
        for tile in [Tile::new(1, 0, 1).unwrap(), Tile::new(1, 1, 1).unwrap()] {
            let selected = s
                .point_visibility_with_marker(tile, &style, Some(&marker))
                .unwrap()
                .unwrap();
            assert_eq!(selected, std::collections::BTreeSet::from([1]));
            let labels = s
                .label_candidates_with_marker(tile, &style, Some(&marker), true)
                .unwrap();
            assert_eq!(labels.len(), 1);
            assert_eq!(labels[0].text, "New");
            assert_eq!(render(&s, tile), render(&expected, tile));
        }
        assert!(style.query_padding_for_zoom(1) >= POINT_TEXT_QUERY_PADDING);
        assert!(render(&expected, Tile::new(1, 1, 1).unwrap())
            .chunks_exact(4)
            .any(|p| p[0] == 220 && p[1] == 40 && p[2] == 20 && p[3] == 255));
    }
}

#[cfg(test)]
mod contour_metadata_tests {
    use super::*;
    #[test]
    fn actual_contour_metadata_only(){
        let scene=|a:serde_json::Value,b:serde_json::Value|Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":[
            {"type":"Feature","properties":a,"geometry":{"type":"LineString","coordinates":[[1,1],[2,2]]}},
            {"type":"Feature","properties":b,"geometry":{"type":"LineString","coordinates":[[2,2],[3,3]]}}
        ]})).unwrap()).unwrap();
        let a=serde_json::json!({"ELEV":10.,"index":false,"interval_m":5.,"vertical_datum":"Declared test datum"});
        let b=serde_json::json!({"ELEV":15.,"index":true,"interval_m":5.,"vertical_datum":"Declared test datum"});
        let m=scene(a.clone(),b).declared_contour_metadata().unwrap();
        assert_eq!(m.interval_m,5.);assert_eq!(m.vertical_datum.as_deref(),Some("Declared test datum"));
        assert!(scene(a.clone(),serde_json::json!({"ELEV":20.,"index":false,"interval_m":10.})).declared_contour_metadata().is_none());
        assert!(scene(a.clone(),serde_json::json!({"ELEV":20.})).declared_contour_metadata().is_none());
        assert!(scene(a,serde_json::json!({"ELEV":20.,"index":false,"interval_m":5.})).declared_contour_metadata().unwrap().vertical_datum.is_none());
    }
}

#[cfg(test)]
mod expression_geometry_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn expression_point_anchor_and_shared_base_are_consistent() {
        let mut style: Style=serde_json::from_value(json!({
            "radius":0,"point":[0,0,0,0],
            "point_outline":{"color":[1,1,1,1],"width":2},
            "symbol":{"anchor":"bottom"},
            "expressions":{
                "radius":{"op":"interpolate","input":{"kind":"field","field":"rank"},"stops":[{"at":0,"value":4},{"at":10,"value":32}],"fallback":3},
                "point":{"op":"literal","value":[1,0,0,1]},
                "opacity":{"op":"case","branches":[{"mode":"all","conditions":[{"input":{"kind":"field","field":"hidden"},"op":"eq","value":true}],"value":0}],"fallback":1}
            }
        })).unwrap();
        style.validate().unwrap();
        assert!(style.query_padding_for_zoom(5)>=64.+2.);
        let props=json!({"rank":10}).as_object().unwrap().clone();
        let hidden=json!({"rank":10,"hidden":true}).as_object().unwrap().clone();
        let visible=style.resolved_for_properties(&props,5);
        let invisible=style.resolved_for_properties(&hidden,5);
        assert!(visible.point_visible() && !invisible.point_visible());
        assert_eq!(visible.radius,32.);
        assert_eq!(visible.outline_extent(&style),2.);
        assert_eq!(invisible.point_outline_color.unwrap()[3],0.);
        let a=Scene::point_label_anchor(&style,5,[0.,0.],12,None,Some(&visible));
        let b=Scene::point_label_anchor(&style,5,[0.,0.],12,None,Some(&invisible));
        assert_eq!(b[1]-a[1],66.); // resolved bottom anchor and outline, not the static zero radius
        // Labels still get an anchor even when geometry opacity is zero.
        assert_eq!(a[0],b[0]);
        style.clear_point_expressions();
        assert!(!style.resolved_for_properties(&props,5).point_visible());
        assert!(style.expressions.as_ref().unwrap().opacity.is_some());
        style.validate().unwrap();
        assert!(!style.mvt_supported(5));
    }
}

#[cfg(test)]
mod live_volume_capability_tests{
    use super::*;
    #[test]
    fn plain_paper_cannot_disable_clipped_source_cap(){
        let plain=Scene::new(r#"{"type":"Feature","properties":{},"geometry":{"type":"Polygon","coordinates":[[[0.0,0.0],[0.001,0.0],[0.001,0.001],[0.0,0.0]]]}}"#.parse().unwrap()).unwrap();
        let building=Scene::new(r#"{"type":"Feature","properties":{"building":"yes"},"geometry":{"type":"Polygon","coordinates":[[[0.0,0.0],[0.001,0.0],[0.001,0.001],[0.0,0.0]]]}}"#.parse().unwrap()).unwrap();
        let style=Style::default();
        assert!(!plain.oblique_volume_capable(&style,false));
        assert!(plain.oblique_volume_capable(&style,true));
        assert!(building.oblique_volume_capable(&style,false));
        assert!(plain.joined_drawing(&building,"Polygon").unwrap().oblique_volume_capable(&style,false));
        let ground=Style{scene3d:Some(super::super::oblique_scene::SceneStyle{role:super::super::oblique_scene::Role::Ground,..Default::default()}),..Default::default()};
        assert!(!building.oblique_volume_capable(&ground,false));
    }
}
