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
#[path="historical_symbols.rs"]
pub(crate) mod historical;

pub(crate) const MAX_EXTENT: f64 = 24.;
struct Rule {
    id: &'static str,
    categories: &'static [&'static str],
    min_zoom: u8,
    size: f64,
    rank: f64,
    svg: &'static [u8],
}
macro_rules! rule { ($id:literal, [$($cat:literal),+], $z:literal, $sz:literal, $rank:literal) => { Rule { id: $id, categories: &[$($cat),+], min_zoom: $z, size: $sz, rank: $rank, svg: include_bytes!(concat!("../../examples/presets/symbols/",$id,".svg")) } }; }
const RULES: &[Rule] = &[
    rule!("hospital", ["hospital", "clinic"], 14, 14., 100.),
    rule!("railway-station", ["station", "halt"], 14, 14., 96.),
    rule!("worship", ["church", "place_of_worship"], 14, 14., 95.),
    rule!("lighthouse", ["lighthouse"], 14, 14., 94.),
    rule!("castle", ["castle"], 14, 14., 93.),
    rule!("peak", ["peak"], 14, 12., 92.),
    rule!("harbour", ["harbour", "marina"], 14, 14., 90.),
    rule!("university", ["university"], 15, 13., 85.),
    rule!("cemetery", ["cemetery"], 15, 13., 84.),
    rule!("bridge", ["bridge"], 15, 13., 83.),
    rule!("water-tower", ["water_tower"], 15, 13., 82.),
    rule!("windmill", ["windmill"], 15, 13., 81.),
    rule!("spring", ["spring"], 15, 13., 80.),
    rule!("well", ["water_well"], 15, 13., 79.),
    rule!("museum", ["museum"], 15, 13., 78.),
    rule!("monument", ["monument"], 15, 13., 76.),
    rule!("school", ["school"], 16, 12., 72.),
    rule!("library", ["library"], 16, 12., 71.),
    rule!("townhall", ["townhall"], 16, 12., 70.),
    rule!("theatre", ["theatre"], 16, 12., 69.),
    rule!("viewpoint", ["viewpoint"], 16, 12., 68.),
    rule!(
        "public-service",
        ["community_centre", "police"],
        16,
        12.,
        66.
    ),
    rule!("fire-station", ["fire_station"], 16, 12., 66.),
    rule!("factory", ["industrial", "factory"], 16, 12., 65.),
    rule!("quarry", ["quarry"], 16, 12., 64.),
    rule!("ruins", ["ruins"], 16, 12., 63.),
    rule!("aquarium", ["aquarium"], 16, 12., 62.),
    rule!("zoo", ["zoo"], 16, 12., 61.),
    rule!("pier", ["pier"], 16, 12., 60.),
    rule!("rail-crossing", ["level_crossing"], 17, 11., 58.),
    rule!("tunnel", ["tunnel"], 17, 11., 57.),
    rule!("memorial", ["memorial"], 17, 11., 56.),
    rule!("fountain", ["fountain"], 17, 11., 52.),
    rule!("gallery", ["gallery"], 17, 11., 50.),
    rule!("shelter", ["shelter", "alpine_hut"], 17, 11., 49.),
    rule!("hotel", ["hotel"], 17, 11., 40.),
    rule!("attraction", ["attraction"], 17, 11., 38.),
    rule!("park-bench", ["bench"], 18, 10., 10.),
    rule!(
        "bus-stop",
        [
            "bus_stop",
            "stop_position",
            "platform",
            "bus_station",
            "tram_stop"
        ],
        16,
        12.,
        74.
    ),
    rule!(
        "dining",
        ["restaurant", "fast_food", "food_court"],
        17,
        11.,
        45.
    ),
    rule!("cafe", ["cafe", "bar", "pub", "biergarten"], 17, 11., 40.),
    rule!(
        "shop",
        [
            "shop",
            "supermarket",
            "convenience",
            "department_store",
            "mall",
            "clothes",
            "bakery"
        ],
        17,
        11.,
        38.
    ),
    rule!(
        "parking",
        [
            "parking",
            "parking_entrance",
            "parking_space",
            "motorcycle_parking"
        ],
        17,
        11.,
        45.
    ),
    rule!("fuel", ["fuel", "charging_station"], 15, 12., 65.),
    rule!(
        "pharmacy",
        ["pharmacy", "doctors", "dentist", "healthcare"],
        16,
        12.,
        71.
    ),
    rule!("toilets", ["toilets", "shower"], 18, 10., 35.),
    rule!("information", ["information", "guidepost"], 17, 11., 53.),
    rule!(
        "waste",
        ["waste_basket", "recycling", "waste_disposal"],
        19,
        10.,
        10.
    ),
    rule!("crossing", ["crossing"], 19, 10., 15.),
    rule!("entrance", ["entrance"], 19, 10., 17.),
    rule!(
        "gate",
        [
            "gate",
            "lift_gate",
            "swing_gate",
            "cycle_barrier",
            "turnstile",
            "barrier",
            "chain"
        ],
        19,
        10.,
        14.
    ),
    rule!("street-lamp", ["street_lamp"], 19, 10., 11.),
    rule!(
        "traffic-signal",
        ["traffic_signals", "stop", "give_way"],
        18,
        10.,
        22.
    ),
    rule!("bank", ["bank", "atm"], 17, 11., 45.),
    rule!("office", ["office", "diplomatic"], 18, 11., 43.),
    rule!("elevator", ["elevator"], 18, 11., 33.),
    rule!(
        "bicycle",
        ["bicycle_rental", "bicycle_parking"],
        17,
        11.,
        40.
    ),
    rule!("survey", ["survey_point"], 15, 12., 80.),
    rule!(
        "emergency",
        ["emergency", "defibrillator", "fire_hydrant"],
        17,
        11.,
        71.
    ),
    rule!(
        "water-drinking",
        ["drinking_water", "water_point"],
        17,
        11.,
        66.
    ),
    rule!("isolated-tree", ["tree"], 17, 10., 15.),
    rule!("power-tower", ["tower", "power"], 16, 11., 57.),
    rule!("generic-point", ["other"], 17, 10., 4.),
    rule!("postal", ["post_office", "post_box"], 17, 11., 54.),
    rule!("artwork", ["artwork", "cannon"], 17, 11., 45.),
    rule!(
        "bollard",
        ["bollard", "block", "kerb", "guard_rail"],
        19,
        10.,
        10.
    ),
];

#[derive(Debug)]
pub(crate) struct Glyph {
    pub layout: MarkerLayout,
    pub pixels: RgbaImage,
    pub rank: f64,
}
static GLYPHS: OnceLock<Result<Vec<Glyph>, String>> = OnceLock::new();
static BLACK_GLYPHS: OnceLock<Result<Vec<Glyph>, String>> = OnceLock::new();
// Replace original six-digit SVG colours, not the pixels: preserve antialiasing,
// white interiors and alpha while rendering dark ink for the Russian style.
fn monochrome_svg(svg: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(svg.len());
    let mut i = 0;
    while i < svg.len() {
        if svg[i] == b'#'
            && i + 7 <= svg.len()
            && svg[i + 1..i + 7].iter().all(u8::is_ascii_hexdigit)
        {
            let code = std::str::from_utf8(&svg[i + 1..i + 7]).unwrap_or("");
            let n = u32::from_str_radix(code, 16).unwrap_or(0);
            let rgb = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
            let paper = rgb.iter().all(|c| *c >= 210);
            result.extend_from_slice(if paper { b"#fffaf0" } else { b"#151515" });
            i += 7;
        } else {
            result.push(svg[i]);
            i += 1;
        }
    }
    result
}
fn glyphs() -> Result<&'static [Glyph]> {
    theme_glyphs(false)
}
fn theme_glyphs(black: bool) -> Result<&'static [Glyph]> {
    (if black { &BLACK_GLYPHS } else { &GLYPHS })
        .get_or_init(|| {
            RULES
                .iter()
                .map(|r| {
                    let pixels = if black {
                        decode_svg(&monochrome_svg(r.svg))?
                    } else {
                        decode_svg(r.svg)?
                    };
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
    for_properties_theme(props, z, false, false)
}
pub(crate) fn for_properties_theme(
    props: &geojson::JsonObject,
    z: u8,
    black: bool,
    fallback: bool,
) -> Result<Option<&'static Glyph>> {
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
    if matched.is_none() && fallback {
        let kind = props
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("other");
        matched = RULES
            .iter()
            .position(|r| r.categories.contains(&kind))
            .or_else(|| RULES.iter().position(|r| r.id == "generic-point"));
    }
    match matched {
        Some(i) if z >= RULES[i].min_zoom => Ok(Some(&theme_glyphs(black)?[i])),
        _ => Ok(None),
    }
}

/// Public finite legend shown by the editor; threshold is on global XYZ zoom.
pub fn legend() -> serde_json::Value {
    serde_json::json!({"historical_symbols":historical::legend(),"symbols":RULES.iter().map(|r|serde_json::json!({"id":r.id,"categories":r.categories,"min_zoom":r.min_zoom,"nominal_size_px":r.size,"priority":r.rank})).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn original_black_theme_and_kind_fallback() {
        let p = json!({"category":"clothes","kind":"shop"});
        let g = for_properties_theme(p.as_object().unwrap(), 20, true, true)
            .unwrap()
            .unwrap();
        assert!(g
            .pixels
            .pixels()
            .any(|p| p[3] > 0 && p[0] < 30 && p[0] == p[1] && p[1] == p[2]));
        let p = json!({"category":"unmapped-shop","kind":"shop"});
        assert!(for_properties_theme(p.as_object().unwrap(), 20, true, true)
            .unwrap()
            .is_some());
        assert!(for_properties_theme(p.as_object().unwrap(), 16, true, true)
            .unwrap()
            .is_none());
    }
    #[test]
    fn compact_signs_have_visible_ink_at_nominal_small_sizes() {
        for (i, rule) in RULES.iter().enumerate() {
            let rgba = &theme_glyphs(true).unwrap()[i].pixels;
            let size = rule.size as u32;
            let small =
                image::imageops::resize(rgba, size, size, image::imageops::FilterType::Triangle);
            let ink = small
                .pixels()
                .filter(|p| p[3] >= 100 && p[0] < 100 && p[1] < 100 && p[2] < 100)
                .count();
            assert!(
                ink >= 7,
                "{}: insufficient ink at {}px ({ink})",
                rule.id,
                size
            );
            assert!(
                small.pixels().any(|p| p[3] < 100),
                "{}: no transparent margin",
                rule.id
            );
            assert!(
                rgba.pixels()
                    .any(|p| p[3] > 128 && p[0] < 30 && p[0] == p[1] && p[1] == p[2]),
                "{}: no black ink",
                rule.id
            );
        }
    }
    #[test]
    fn exact_classes_scale_and_assets() {
        assert_eq!(glyphs().unwrap().len(), RULES.len());
        assert_eq!(theme_glyphs(true).unwrap().len(), RULES.len());
        for (i, r) in RULES.iter().enumerate() {
            assert!((10. ..=14.).contains(&r.size));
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
