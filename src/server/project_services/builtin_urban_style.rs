//! Original, restrained day/night palettes for a real configured city map.
//! This module changes presentation only; no source, path, query, feature
//! filter, source-derived visibility gates or stored project is rewritten.
use super::{Preset,Style};
use map_tile_render_gpu::{
    geometry::{CasingStyle,LineOptions,RoadOptions},
    labels::{FontFamily,FontSlant,FontWeight},
    marker::PointOutline,
};
use anyhow::Result;

fn rgba(hex:u32,alpha:f32)->[f32;4] {
    [((hex>>16)&255) as f32/255.,((hex>>8)&255) as f32/255.,(hex&255) as f32/255.,alpha]
}
fn choose(night:bool,day:u32,dark:u32,alpha:f32)->[f32;4]{rgba(if night {dark}else{day},alpha)}
fn road_stops(overview:bool)->Vec<[f64;2]>{
    if overview {vec![[1.,0.35],[5.,0.52],[7.,0.72],[9.,1.0]]}
    else {vec![[10.,0.45],[12.,0.66],[14.,0.9],[15.,1.0],[16.,1.23],[18.,1.65],[20.,1.9],[22.,2.0]]}
}
pub(super) fn urban(preset:Preset)->bool {matches!(preset,Preset::CityLight|Preset::CityNight)}
/// Default visibility in a fresh city preset. Every layer remains in the
/// project and can be re-enabled; no alteration to source filters or aliases.
pub(super) fn visibility(id:&str,visible:bool)->bool{
    let id=id.strip_prefix("overview-").unwrap_or(id);
    match id {
        "relief"|"hillshade"|"hillshade-light"|"contours"|"index-contours"|"heights"|
        "other-areas"|"misc-lines"|"barriers"|"trees"|"detail-points"|"local-poi"=>false,
        "paper-color"|"paper-background"=>true,
        _=>visible,
    }
}
pub(super) fn paint(preset:Preset,id:&str,s:&mut Style)->Result<()> {
    let night=preset==Preset::CityNight;
    let overview=id.starts_with("overview-");
    let canonical=id.strip_prefix("overview-").unwrap_or(id);
    let canonical=if canonical=="mid-buildings"{"buildings"}else{canonical};
    if !matches!(canonical,"paper-color"|"paper-background"|"landuse"|"rural-settlement"|
        "green"|"forest"|"natural-areas"|"other-areas"|"water"|"coastline"|"streams"|
        "buildings"|"major-roads"|"secondary-roads"|"minor-roads"|"paths"|
        "railways"|"admin-boundaries"|"barriers"|"misc-lines"|"contours"|"index-contours"|
        "places"|"poi"|"local-poi"|"detail-points"|"trees"|"heights") {return Ok(());}
    let color=|day,dark,alpha|choose(night,day,dark,alpha);
    let paper=color(0xf5f4ef,0x182630,1.);
    let ink=color(0x293941,0xe2e8e9,1.);
    let muted_ink=color(0x52646b,0xb7c7cd,1.);
    // The operator's geometry policy and feature filters survive. The old
    // Russian conditional colors and paint masks are deliberately not inherited
    // into the new neutral presets (they would obscure the intended palette).
    s.feature_fill=None;
    s.spatial_mask=None;
    s.polygon_fills=None;
    s.expressions=None;
    s.symbol_passes=None;
    s.pattern=None;
    s.hatch=None;
    s.point_asset=None;
    s.civil_symbols=false;
    s.civil_symbols_monochrome=false;
    s.civil_symbols_fallback=false;
    s.civil_symbols_historical=false;
    s.point_outline=None;
    s.symbol=None;
    s.casing=None;
    s.dash=None;
    s.line_options=None;
    s.road_options=None;
    s.road_attributes=false;
    s.fill=[0.;4];s.stroke=[0.;4];s.point=[0.;4];s.width=0.;s.radius=0.;
    let surface=match canonical{
        "paper-color"|"paper-background"=>Some((paper,[0.;4],0.)),
        "landuse"=>Some((color(0xece9e2,0x22343e,1.),[0.;4],0.)),
        "rural-settlement"=>Some((color(0xe5e8dc,0x263e3a,1.),[0.;4],0.)),
        "green"=>Some((color(0xdce9d5,0x284339,1.),color(0xb9ceb3,0x39584a,0.65),0.28)),
        "forest"=>Some((color(0xc9dcc5,0x314e40,1.),color(0xb0c8ab,0x446552,0.7),0.3)),
        "natural-areas"=>Some((color(0xe8e5da,0x293a40,0.78),[0.;4],0.)),
        "water"=>Some((color(0xb3d2e0,0x2a526c,1.),color(0x8db6c6,0x447f99,0.88),0.55)),
        "buildings"=>Some((color(0xbfc4c3,0x485b67,0.95),color(0xa6aeae,0x687a84,0.8),0.26)),
        _=>None,
    };
    if let Some((fill,edge,width))=surface{s.fill=fill;s.stroke=edge;s.width=width;}
    let road=match canonical {
        "major-roads"=>Some((color(0xf3d4a0,0xd1ae7c,1.),color(0xc6aa83,0x73604a,0.96),3.3,1.15)),
        "secondary-roads"=>Some((color(0xffecc9,0xadb5b1,1.),color(0xd0bfa1,0x59676b,0.96),2.65,0.9)),
        "minor-roads"=>Some((color(0xffffff,0x758893,1.),color(0xd5d5cd,0x33444d,0.95),1.85,0.7)),
        _=>None,
    };
    if let Some((stroke,edge,width,casing))=road{
        s.stroke=stroke;s.width=if overview {width*0.52}else{width};
        s.casing=Some(CasingStyle {color:edge,width:s.width+if overview{0.52}else{casing}});
        s.line_options=Some(LineOptions{width_stops:road_stops(overview),..Default::default()});
        s.road_attributes=true;
        s.road_options=Some(RoadOptions{max_width_px:if overview{3.5}else{10.},width_from_tags:false,
            arrows_min_zoom:None,bridge_extra_px:0.6});
    }
    match canonical{
        "paths"=>{s.stroke=color(0xa9a59a,0x60757b,0.88);s.width=0.8;s.dash=Some([3.,2.5]);
            s.line_options=Some(LineOptions{width_stops:vec![[14.,0.8],[16.,1.],[18.,1.5],[22.,2.]],..Default::default()});},
        "coastline"|"streams"=>{s.stroke=color(0x75a8be,0x538cac,0.94);s.width=if overview{0.85}else{1.15};
            s.line_options=Some(LineOptions{width_stops:vec![[6.,0.65],[12.,0.85],[16.,1.],[20.,1.55]],..Default::default()});},
        "railways"=>{s.stroke=color(0x899398,0x7d939a,0.88);s.width=if overview{0.65}else{0.95};
            s.dash=Some([4.,3.]);},
        "admin-boundaries"=>{s.stroke=color(0x9d8da4,0x8a839e,0.6);s.width=0.7;s.dash=Some([6.,4.]);},
        "barriers"|"misc-lines"|"other-areas"=>{s.stroke=color(0xafa99e,0x657980,0.6);s.width=0.5;},
        "contours"|"index-contours"=>{s.stroke=color(0xb49b7c,0x9b896e,0.62);s.width=if canonical=="index-contours"{1.0}else{0.55};},
        "places"=>{s.point=ink;s.radius=if overview{1.8}else{1.65};
            s.point_outline=Some(PointOutline{color:paper,width:0.75});},
        "poi"|"local-poi"|"detail-points"=>{s.point=color(0x567883,0xb5c9d0,0.9);s.radius=1.75;
            s.point_outline=Some(PointOutline{color:paper,width:0.7});},
        "trees"=>{s.point=color(0x749471,0x6a937d,0.85);s.radius=1.5;},
        "heights"=>{s.point=muted_ink;s.radius=1.6;},
        _=>{},
    }
    if let Some(label)=s.label.as_mut() {
        let (size,start,repeat)=match canonical{
            "places"=>(if overview{15.5}else{14.5},0,512.),
            "major-roads"=>(11.5,13,420.),
            "secondary-roads"=>(10.5,15,400.),
            "minor-roads"=>(10.,17,360.),
            "streams"|"water"=>(11.,15,360.),
            "poi"|"local-poi"=>(10.,18,256.),
            "buildings"=>(9.5,20,256.),
            "detail-points"=>(9.5,20,256.),
            _=>(10.,19,400.),
        };
        label.size=size;label.min_zoom=label.min_zoom.max(start);label.repeat_distance=repeat;
        label.font_family=FontFamily::DejaVuSans;
        label.font_weight=if canonical=="places"{FontWeight::Bold}else{FontWeight::Regular};
        label.font_slant=if matches!(canonical,"streams"|"water"){FontSlant::Italic}else{FontSlant::Normal};
        label.color=if canonical=="places"{ink}else if matches!(canonical,"streams"|"water"){color(0x416d86,0xa8ccdd,1.)}else{muted_ink};
        label.halo=color(0xf5f4ef,0x182630,0.97);
        label.halo_width=if canonical=="places"{1.7}else{1.25};
        label.background=None;
    }
    if s.label.as_ref().is_some_and(|label|label.min_zoom>label.max_zoom){s.label=None;}
    if matches!(canonical,"places"|"poi"|"local-poi"|"detail-points") {
        if let Some(policy)=s.point_declutter.as_mut(){policy.buffer_px=if canonical=="places"{8.}else{5.};}
    }
    s.validate()
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn original_city_palettes_keep_visibility_filters_and_have_a_stable_hierarchy(){
        let mut day=Style::default();let mut night=day.clone();
        paint(Preset::CityLight,"paper-color",&mut day).unwrap();paint(Preset::CityNight,"paper-color",&mut night).unwrap();
        assert_ne!(day.fill,night.fill);assert!(day.fill[0]>0.85&&night.fill[0]<0.15);
        for p in [Preset::CityLight,Preset::CityNight]{
            let mut widths=Vec::new();
            for id in ["major-roads","secondary-roads","minor-roads","paths"]{
                let mut s=Style::default();paint(p,id,&mut s).unwrap();widths.push(s.width);
                assert!(s.spatial_mask.is_none());assert!(s.line_options.is_some());
            }
            assert!(widths.windows(2).all(|p|p[0]>p[1]));
            let mut s=Style::default();s.feature_zoom=Some(serde_json::from_value(serde_json::json!({"field":"category","default_range":[0,22],"categories":{"primary":[9,22]}})).unwrap());
            let preserved=serde_json::to_value(&s.feature_zoom).unwrap();
            paint(p,"major-roads",&mut s).unwrap();assert_eq!(preserved,serde_json::to_value(&s.feature_zoom).unwrap());
            let one=serde_json::to_value(&s).unwrap();paint(p,"major-roads",&mut s).unwrap();assert_eq!(one,serde_json::to_value(&s).unwrap());
        }
    }
}
