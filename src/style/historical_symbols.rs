//! Compact, original geometric point marks, inspired by historical paper maps.
//! This is not a military or certified historical legend. Only actual scalar
//! or nested OSM tags participate; names, proximity, kind/category alone and
//! polygon centroids never imply a point. No fallback mark for unknown data.
use super::Glyph;
use crate::{marker::{MarkerLayout,PointAssetStyle},pattern::decode_svg};
use anyhow::Result;
use std::sync::OnceLock;

struct Rule {
    id:&'static str,tags:&'static [(&'static str,&'static str)],
    z:u8,size:f64,rank:f64,svg:&'static [u8],
}
macro_rules! mark {
    ($id:literal,[$(($k:literal,$v:literal)),+],$z:literal,$size:literal,$rank:literal,$body:literal) => {
        Rule{id:$id,tags:&[$(($k,$v)),+],z:$z,size:$size,rank:$rank,
            svg:concat!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><g stroke="#191919" stroke-width="3.8" stroke-linecap="round" stroke-linejoin="round" fill="none">"##,$body,"</g></svg>").as_bytes()}
    }
}
const RULES:&[Rule]=&[
    mark!("worship",[("amenity","place_of_worship"),("building","church")],14,12.,95.,
        r##"<path d="M7 28V18L16 11L25 18V28Z M16 11V3M11 7H21"/>"##),
    mark!("rail-station",[("railway","station"),("railway","halt")],14,11.,94.,
        r##"<rect x="4" y="12" width="24" height="9" fill="#191919"/><path d="M8 7H24M8 26H24"/>"##),
    mark!("well",[("man_made","water_well")],15,11.,89.,
        r##"<circle cx="16" cy="16" r="11"/><circle cx="16" cy="16" r="3" fill="#191919" stroke="none"/>"##),
    mark!("spring",[("natural","spring")],15,10.,89.,
        r##"<circle cx="12" cy="11" r="7"/><path d="M16 17Q21 23 27 19 M20 23L27 27"/>"##),
    mark!("water-tower",[("man_made","water_tower")],15,11.,88.,
        r##"<path d="M5 5H27L23 14H9Z" fill="#191919"/><path d="M12 14L10 28M20 14L22 28M9 22H23"/>"##),
    mark!("hospital",[("amenity","hospital"),("amenity","clinic")],14,11.,91.,
        r##"<path d="M16 5V27M5 16H27" stroke-width="6"/>"##),
    mark!("cemetery",[("landuse","cemetery"),("amenity","grave_yard")],15,11.,86.,
        r##"<path d="M10 5V25M4 13H16M23 10V28M17 17H29"/>"##),
    mark!("monument",[("historic","monument"),("historic","memorial")],16,10.,79.,
        r##"<path d="M16 4L10 23H22Z" fill="#191919"/><path d="M6 28H26"/>"##),
    mark!("school",[("amenity","school")],16,10.,74.,
        r##"<rect x="6" y="11" width="20" height="16"/><path d="M16 11V3L25 7L16 8"/>"##),
    mark!("museum",[("tourism","museum"),("amenity","library")],16,10.,73.,
        r##"<path d="M5 10L16 4L27 10ZM8 12V24M16 12V24M24 12V24M4 28H28"/>"##),
    mark!("stop",[("highway","bus_stop"),("railway","tram_stop"),("public_transport","stop_position"),("public_transport","platform")],16,9.,61.,
        r##"<circle cx="16" cy="8" r="5" fill="#191919"/><path d="M16 13V27M10 28H22"/>"##),
    mark!("crossing",[("railway","level_crossing")],17,10.,59.,
        r##"<path d="M5 5L27 27M27 5L5 27M4 16H28"/>"##),
    mark!("survey",[("man_made","survey_point")],17,11.,67.,
        r##"<path d="M16 4L28 25H4Z"/><circle cx="16" cy="18" r="2.8" fill="#191919" stroke="none"/>"##),
    mark!("bench",[("amenity","bench")],18,9.,15.,
        r##"<path d="M5 8H27M4 16H28M9 17V26M23 17V26"/>"##),
    mark!("tree",[("natural","tree")],17,9.,20.,
        r##"<circle cx="16" cy="12" r="9"/><path d="M16 21V28"/>"##),
];
static GLYPHS:OnceLock<Result<Vec<Glyph>,String>>=OnceLock::new();
fn glyphs()->Result<&'static [Glyph]>{
    GLYPHS.get_or_init(||RULES.iter().map(|r|{
        let pixels=decode_svg(r.svg)?;
        let spec=PointAssetStyle{asset_id:"0".repeat(64),size:r.size,..Default::default()};
        Ok(Glyph{layout:MarkerLayout::new(&spec,&pixels)?,pixels,rank:r.rank})
    }).collect::<Result<Vec<_>>>().map_err(|e|e.to_string()))
        .as_ref().map(Vec::as_slice).map_err(|e|anyhow::anyhow!("historical geometric mark library: {e}"))
}
pub(crate) fn source_keys()->std::collections::BTreeSet<&'static str>{
    RULES.iter().flat_map(|r|r.tags.iter().map(|(key,_)|*key))
        .chain(["military","landuse","building","amenity","man_made"]).collect()
}
fn raw_tags<'a>(props:&'a geojson::JsonObject,key:&str)->[Option<&'a str>;2] {
    [props.get(key).and_then(|v|v.as_str()).filter(|v|!v.is_empty()),
     props.get("tags").and_then(|v|v.as_object()).and_then(|v|v.get(key)).and_then(|v|v.as_str()).filter(|v|!v.is_empty())]
}
fn tag<'a>(props:&'a geojson::JsonObject,key:&str)->Option<&'a str>{
    let [direct,nested]=raw_tags(props,key);
    if direct.is_some() && nested.is_some() && direct!=nested {return None;}
    direct.or(nested)
}
fn excluded(props:&geojson::JsonObject)->bool{
    raw_tags(props,"military").into_iter().flatten().any(|v|v!="no")
        || ["landuse","building","amenity","man_made"].into_iter().any(|key|raw_tags(props,key).into_iter().flatten().any(|v|v=="military" || v=="bunker"))
}
pub(crate) fn for_properties(props:&geojson::JsonObject,z:u8)->Result<Option<&'static Glyph>>{
    if excluded(props){return Ok(None);}
    let matched=RULES.iter().position(|r|r.tags.iter().any(|(key,value)|tag(props,key)==Some(*value)));
    match matched {Some(i) if z>=RULES[i].z=>Ok(Some(&glyphs()?[i])),_=>Ok(None)}
}
pub(super) fn legend()->serde_json::Value{
    serde_json::json!(RULES.iter().map(|r|serde_json::json!({"id":r.id,"tags":r.tags,"min_zoom":r.z,"nominal_size_px":r.size,"priority":r.rank})).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::marker::PointOutline;
    use serde_json::json;
    #[test]
    fn exact_tags_only_fixed_silhouette_and_zoom(){
        for (i,r) in RULES.iter().enumerate(){
            assert!((9. ..=12.).contains(&r.size));
            for (key,value) in r.tags {
                for p in [json!({(*key):(*value)}),json!({"tags":{(*key):(*value)}})] {
                    let p=p.as_object().unwrap();
                    assert!(for_properties(p,r.z-1).unwrap().is_none());
                    assert!(std::ptr::eq(for_properties(p,r.z).unwrap().unwrap(),&glyphs().unwrap()[i]));
                    assert!(std::ptr::eq(for_properties(p,22).unwrap().unwrap(),&glyphs().unwrap()[i]));
                }
            }
            let g=&glyphs().unwrap()[i];let h=PointOutline{color:[1.;4],width:0.8};
            let mut plain=vec![0u8;32*32*4];let mut outlined=plain.clone();
            g.layout.paint_window_outlined(&g.pixels,[16.5,16.5],[0.,0.],32,32,&mut plain,&mut 0,None).unwrap();
            g.layout.paint_window_outlined(&g.pixels,[16.5,16.5],[0.,0.],32,32,&mut outlined,&mut 0,Some(&h)).unwrap();
            assert!(plain.chunks_exact(4).filter(|p|p[3]>128&&p[0]<60).count()>=3,"{}",r.id);
            assert!(plain.chunks_exact(4).zip(outlined.chunks_exact(4)).any(|(a,b)|a[3]==0&&b[3]>0&&b[0]>220),"{}",r.id);
            assert_eq!(outlined[0..4],[0;4]);
            let a=g.layout.bounds([16.,16.]);let b=g.layout.outlined_bounds([16.,16.],Some(&h));
            assert!(b.lower()[0]<a.lower()[0]&&b.upper()[0]>a.upper()[0]);
        }
        for p in [json!({"name":"well","category":"water_well","kind":"man_made"}),json!({"man_made":"tower"}),json!({"natural":"tree","tags":{"natural":"rock"}}),json!({"tags":{"amenity":"school","landuse":"military"}}),json!({"military":"barracks","amenity":"school"}),json!({"building":"bunker","amenity":"school"})]{
            assert!(for_properties(p.as_object().unwrap(),22).unwrap().is_none(),"{p}");
        }
    }
}
