//! Bounded thematic polygon masks. Color changes at raster sample coordinates,
//! not by splitting roads; the original topology, casing and rank stay intact.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const MAX_MASKS: usize = 8;
pub const MAX_SOURCES: usize = 4;
pub const MAX_BUFFER_METRES: f64 = 100.;
pub const MAX_BUFFER_PX: f64 = 128.;
pub type Coverage = Arc<[u8]>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskOperation {
    #[default]
    Include,
    Exclude,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskOperator {
    #[default]
    In,
    NotIn,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MaskFilter {
    pub field: String,
    #[serde(default)]
    pub op: MaskOperator,
    pub values: Vec<String>,
}
fn max_zoom() -> u8 {
    22
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MaskSource {
    pub layer_id: String,
    #[serde(default)]
    pub operation: MaskOperation,
    #[serde(default)]
    pub filter: Option<MaskFilter>,
    #[serde(default)]
    pub buffer_m: f64,
    #[serde(default)]
    pub min_zoom: u8,
    #[serde(default = "max_zoom")]
    pub max_zoom: u8,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MaskDefinition {
    pub sources: Vec<MaskSource>,
    #[serde(default)]
    pub invert: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpatialMask {
    pub sources: Vec<MaskSource>,
    #[serde(default)]
    pub invert: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside_stroke: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside_fill: Option<[f32; 4]>,
}
impl MaskSource {
    pub fn active(&self, z: u8) -> bool {
        self.min_zoom <= z && z <= self.max_zoom
    }
    pub fn padding(&self, z: u8) -> f64 {
        // Conservative Web Mercator ground conversion for all supported latitudes.
        (self.buffer_m * 12. / crate::generalization::metres_per_px(z)).min(MAX_BUFFER_PX) + 2.
    }
}
impl SpatialMask {
    pub fn definition(&self) -> MaskDefinition {
        MaskDefinition {
            sources: self.sources.clone(),
            invert: self.invert,
        }
    }
    pub fn validate(&self) -> Result<()> {
        let sources = &self.sources;
        ensure!(
            !sources.is_empty()
                && sources.len() <= MAX_SOURCES
                && sources
                    .iter()
                    .any(|s| s.operation == MaskOperation::Include),
            "spatial mask requires 1..4 sources, at least one inclusion"
        );
        let text = |s: &str| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
        for s in sources {
            ensure!(
                !s.layer_id.is_empty()
                    && s.layer_id.len() <= 80
                    && s.layer_id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
                "invalid mask layer id"
            );
            ensure!(
                s.buffer_m.is_finite()
                    && (0. ..=MAX_BUFFER_METRES).contains(&s.buffer_m)
                    && s.min_zoom <= s.max_zoom
                    && s.max_zoom <= 22,
                "invalid mask zoom or buffer (0..100 m)"
            );
            if let Some(f) = &s.filter {
                ensure!(
                    text(&f.field)
                        && !f.values.is_empty()
                        && f.values.len() <= 64
                        && f.values.iter().all(|v| text(v)),
                    "invalid mask category filter"
                );
            }
        }
        ensure!(
            self.inside_stroke.is_some() || self.inside_fill.is_some(),
            "spatial mask requires a stroke or fill color"
        );
        for c in [self.inside_stroke, self.inside_fill].into_iter().flatten() {
            ensure!(
                c.iter().all(|v| v.is_finite() && (0. ..=1.).contains(v)),
                "invalid mask color"
            );
        }
        Ok(())
    }
}
