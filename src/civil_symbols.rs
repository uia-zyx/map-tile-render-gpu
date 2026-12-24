//! Repository-owned original civilian point signs. Fixed nominal screen sizes
//! and finite zoom gates; no arbitrary image path, external fetch or inference
//! of a point from a polygon/line. These are not a certified historical legend.
use crate::{
    marker::{MarkerLayout, PointAssetStyle},
    pattern::decode_svg,
};
use anyhow::Result;
use image::RgbaImage;
use std::sync::OnceLock;

pub(crate) const MAX_EXTENT: f64 = 24.;
struct Rule {
    id: &'static str,
    categories: &'static [&'static str],
    min_zoom: u8,
    size: f64,
    rank: f64,
    svg: &'static [u8],
}
macro_rules! rule { ($id:literal, [$($cat:literal),+], $z:literal, $sz:literal, $rank:literal) => { Rule { id: $id, categories: &[$($cat),+], min_zoom: $z, size: $sz, rank: $rank, svg: include_bytes!(concat!("../examples/osm-postgis/presets/symbols/",$id,".svg")) } }; }
const RULES: &[Rule] = &[
    rule!("hospital", ["hospital", "clinic"], 14, 22., 100.),
    rule!("railway-station", ["station", "halt"], 14, 22., 96.),
    rule!("worship", ["church", "place_of_worship"], 14, 22., 95.),
    rule!("lighthouse", ["lighthouse"], 14, 22., 94.),
    rule!("castle", ["castle"], 14, 22., 93.),
    rule!("peak", ["peak"], 14, 20., 92.),
    rule!("harbour", ["harbour", "marina"], 14, 22., 90.),
    rule!("university", ["university"], 15, 21., 85.),
    rule!("cemetery", ["cemetery"], 15, 21., 84.),
    rule!("bridge", ["bridge"], 15, 21., 83.),
    rule!("water-tower", ["water_tower"], 15, 21., 82.),
    rule!("windmill", ["windmill"], 15, 21., 81.),
    rule!("spring", ["spring"], 15, 21., 80.),
    rule!("well", ["water_well"], 15, 21., 79.),
    rule!("museum", ["museum"], 15, 21., 78.),
    rule!("monument", ["monument"], 15, 21., 76.),
    rule!("school", ["school"], 16, 20., 72.),
    rule!("library", ["library"], 16, 20., 71.),
    rule!("townhall", ["townhall"], 16, 20., 70.),
    rule!("theatre", ["theatre"], 16, 20., 69.),
    rule!("viewpoint", ["viewpoint"], 16, 20., 68.),
    rule!(
        "public-service",
        ["community_centre", "police"],
        16,
        20.,
        66.
    ),
    rule!("fire-station", ["fire_station"], 16, 20., 66.),
    rule!("factory", ["industrial", "factory"], 16, 20., 65.),
    rule!("quarry", ["quarry"], 16, 20., 64.),
    rule!("ruins", ["ruins"], 16, 20., 63.),
    rule!("aquarium", ["aquarium"], 16, 20., 62.),
    rule!("zoo", ["zoo"], 16, 20., 61.),
    rule!("pier", ["pier"], 16, 20., 60.),
    rule!("rail-crossing", ["level_crossing"], 17, 19., 58.),
    rule!("tunnel", ["tunnel"], 17, 19., 57.),
    rule!("memorial", ["memorial"], 17, 19., 56.),
    rule!("fountain", ["fountain"], 17, 19., 52.),
    rule!("gallery", ["gallery"], 17, 19., 50.),
    rule!("shelter", ["shelter", "alpine_hut"], 17, 19., 49.),
    rule!("hotel", ["hotel"], 17, 19., 40.),
    rule!("attraction", ["attraction"], 17, 19., 38.),
    rule!("park-bench", ["bench"], 18, 18., 10.),
];

#[derive(Debug)]
pub(crate) struct Glyph {
    pub layout: MarkerLayout,
    pub pixels: RgbaImage,
    pub rank: f64,
}
static GLYPHS: OnceLock<Result<Vec<Glyph>, String>> = OnceLock::new();
fn glyphs() -> Result<&'static [Glyph]> {
    GLYPHS
        .get_or_init(|| {
            RULES
                .iter()
                .map(|r| {
                    let pixels = decode_svg(r.svg)?;
                    // MarkerLayout validates a digest-shaped ID. The actual data are
                    // immutable compile-time SVGs, never looked up from this dummy ID.
                    let spec = PointAssetStyle {
                        asset_id: "0".repeat(64),
                        size: r.size,
                        ..Default::default()
                    };
                    Ok(Glyph {
                        layout: MarkerLayout::new(&spec, &pixels)?,
                        pixels,
                        rank: r.rank,
                    })
                })
                .collect::<Result<Vec<_>>>()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|e| anyhow::anyhow!("civil sign library: {e}"))
}
/// Exact normalized category or direct OSM point tag. No name-based guessing.
pub(crate) fn for_properties(props: &geojson::JsonObject, z: u8) -> Result<Option<&'static Glyph>> {
    let category = props.get("category").and_then(|v| v.as_str());
    let mut matched = None;
    if let Some(c) = category {
        matched = RULES.iter().position(|r| r.categories.contains(&c));
    } else {
        // Precedence follows source import: a named amenity or tourist point
        // takes precedence over its building subtype. Unrecognized tags stay absent.
        for k in [
            "amenity", "tourism", "historic", "railway", "natural", "man_made", "building",
            "leisure", "landuse",
        ] {
            if let Some(c) = props.get(k).and_then(|v| v.as_str()) {
                if let Some(i) = RULES.iter().position(|r| r.categories.contains(&c)) {
                    matched = Some(i);
                    break;
                }
            }
        }
    }
    match matched {
        Some(i) if z >= RULES[i].min_zoom => Ok(Some(&glyphs()?[i])),
        _ => Ok(None),
    }
}

/// Public finite legend shown by the editor; threshold is on global XYZ zoom.
pub fn legend() -> serde_json::Value {
    serde_json::json!({"symbols":RULES.iter().map(|r|serde_json::json!({"id":r.id,"categories":r.categories,"min_zoom":r.min_zoom,"nominal_size_px":r.size,"priority":r.rank})).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_classes_scale_and_assets() {
        assert_eq!(glyphs().unwrap().len(), 38);
        for (i, r) in RULES.iter().enumerate() {
            for cat in r.categories {
                let p = json!({"category":cat}).as_object().unwrap().clone();
                assert!(for_properties(&p, r.min_zoom - 1).unwrap().is_none());
                assert!(std::ptr::eq(
                    for_properties(&p, r.min_zoom).unwrap().unwrap(),
                    &glyphs().unwrap()[i]
                ));
                assert!(glyphs().unwrap()[i].pixels.pixels().any(|p| p[3] > 0));
            }
        }
        assert!(
            for_properties(json!({"name":"hospital"}).as_object().unwrap(), 22)
                .unwrap()
                .is_none()
        );
        assert!(
            for_properties(json!({"amenity":"hospital"}).as_object().unwrap(), 14)
                .unwrap()
                .is_some()
        );
    }
}
