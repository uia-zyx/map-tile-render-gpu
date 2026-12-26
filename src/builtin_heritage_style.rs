//! Civilian, historically inspired cartography. Original colors and simple
//! line conventions, no tactical or official symbol reproduction. Elevations
//! and wetland hatch are drawn only from existing verified source features.
use super::{urban_style,Preset,Style};
use map_tile_render_gpu::{
    catalog::FilterExpr,
    geometry::{CasingStyle,HatchStyle,LineOptions,RoadOptions},
    labels::{FontFamily,FontSlant,FontWeight},
    marker::PointOutline,
    project::ProjectNode,
};
use anyhow::{ensure,Result};
use serde_json::json;

fn rgba(hex:u32,a:f32)->[f32;4]{[((hex>>16)&255) as f32/255.,((hex>>8)&255) as f32/255.,(hex&255) as f32/255.,a]}

pub(super) fn visibility(id:&str,visible:bool)->bool{
    let id=id.strip_prefix("overview-").unwrap_or(id);
    match id {
        "relief"|"hillshade"|"hillshade-light"|"misc-lines"|"other-areas"|"barriers"=>false,
        "local-poi"|"detail-points"=>true,
        "paper-color"|"paper-background"=>true,
        // Existing contour and spot-height layers retain the actual DEM
        // source and their original scale gates; never create a new source.
        _=>visible,
    }
}
pub(super) fn paint(id:&str,s:&mut Style)->Result<()> {
    let overview=id.starts_with("overview-");let canonical=id.strip_prefix("overview-").unwrap_or(id);
    let canonical=if canonical=="mid-buildings"{"buildings"}else{canonical};
    if !matches!(canonical,"paper-color"|"paper-background"|"landuse"|"rural-settlement"|
        "green"|"forest"|"natural-areas"|"other-areas"|"water"|"coastline"|"streams"|
        "buildings"|"major-roads"|"secondary-roads"|"minor-roads"|"paths"|"railways"|"admin-boundaries"|
        "barriers"|"misc-lines"|"contours"|"index-contours"|"places"|"poi"|"local-poi"|"detail-points"|"trees"|"heights"){return Ok(());}
    let labels=s.label.clone();
    // Reuse the neutral paint reset to avoid stale Russian category masks
    // and previous palette colors; retain all source-derived constraints.
    urban_style::paint(Preset::CityLight,id,s)?;
    let paper=rgba(0xfaf8eb,1.);let dark=rgba(0x28251f,1.);
    let surface=match canonical{
        "paper-color"|"paper-background"=>Some((paper,[0.;4],0.)),
        "landuse"=>Some((rgba(0xf3e7c7,1.),[0.;4],0.)),
        "rural-settlement"=>Some((rgba(0xf2dfa4,1.),rgba(0xc9ae71,0.65),0.25)),
        "green"=>Some((rgba(0xd8e6ab,1.),rgba(0xb4cb8a,0.65),0.27)),
        "forest"=>Some((rgba(0xbfd993,1.),rgba(0x8eaf67,0.7),0.32)),
        "natural-areas"=>Some((rgba(0xece7cc,0.78),[0.;4],0.)),
        "water"=>Some((rgba(0xb1e0e1,1.),rgba(0x367f96,0.94),0.65)),
        "buildings"=>Some((dark,dark,0.25)),
        _=>None,
    };
    if let Some((fill,edge,width))=surface{s.fill=fill;s.stroke=edge;s.width=width;}
    let road=match canonical{
        "major-roads"=>Some((rgba(0xe9ba72,1.),rgba(0x69543b,0.98),2.6,0.9)),
        "secondary-roads"=>Some((rgba(0xf6e2b4,1.),rgba(0x786549,0.96),1.9,0.75)),
        "minor-roads"=>Some((rgba(0xfffaf0,1.),rgba(0x8b7b62,0.94),1.25,0.62)),
        _=>None,
    };
    if let Some((ink,edge,width,outer))=road{
        s.stroke=ink;s.width=if overview{width*0.55}else{width};
        s.casing=Some(CasingStyle{color:edge,width:s.width+if overview{0.5}else{outer}});
        s.line_options=Some(LineOptions{width_stops:if overview{
            vec![[1.,0.35],[5.,0.55],[7.,0.8],[9.,1.]]
        }else{vec![[10.,0.6],[12.,0.75],[14.,0.95],[16.,1.15],[18.,1.45],[22.,1.8]]},..Default::default()});
        s.road_attributes=true;
        s.road_options=Some(RoadOptions{max_width_px:if overview{3.5}else{8.},width_from_tags:false,
            arrows_min_zoom:None,bridge_extra_px:0.65});
    }
    match canonical{
        "coastline"|"streams"=>{s.stroke=rgba(0x347e95,0.94);s.width=if overview{0.85}else{1.05};},
        "contours"=>{s.stroke=rgba(0xb28a5e,0.78);s.width=0.56;},
        "index-contours"=>{s.stroke=rgba(0x956b44,0.95);s.width=0.98;},
        "railways"=>{s.stroke=rgba(0x32322a,0.9);s.width=if overview{0.7}else{0.95};s.dash=Some([5.,3.]);s.casing=Some(CasingStyle{color:paper,width:s.width+0.65});},
        "paths"=>{s.stroke=rgba(0x71624e,0.85);s.width=0.65;s.dash=Some([3.,2.5]);},
        "admin-boundaries"=>{s.stroke=rgba(0x8e748d,0.72);s.width=0.7;s.dash=Some([6.,4.]);},
        "places"=>{s.point=dark;s.radius=if overview{1.75}else{1.5};s.point_outline=Some(PointOutline{color:paper,width:0.75});},
        "poi"|"local-poi"|"detail-points"|"trees"=>{
            s.point=[0.;4];s.radius=0.;
            s.civil_symbols=true;s.civil_symbols_monochrome=true;s.civil_symbols_fallback=false;
            s.civil_symbols_historical=true;
            s.point_outline=Some(PointOutline{color:[1.;4],width:0.8});
            if let Some(declutter)=&mut s.point_declutter{declutter.buffer_px=1.5;declutter.priority_field=None;}
        },
        "heights"=>{s.point=rgba(0x755238,1.);s.radius=1.55;s.point_outline=None;},
        _=>{},
    }
    s.label=labels;
    if let Some(label)=s.label.as_mut(){
        if matches!(canonical,"poi"|"local-poi"|"detail-points"){label.priority_field=None;}
        let (size,start,repeat)=match canonical{
            "places"=>(if overview{14.5}else{13.8},0,512.),
            "major-roads"=>(11.,13,380.),
            "secondary-roads"=>(10.5,15,360.),
            "minor-roads"=>(10.,17,340.),
            "streams"|"water"=>(11.,15,350.),
            "index-contours"=>(10.5,14,320.),
            "heights"=>(10.5,16,256.),
            "buildings"=>(9.5,20,256.),
            "poi"|"local-poi"=>(10.,18,256.),
            _=>(9.5,19,400.),
        };
        label.size=size;label.min_zoom=label.min_zoom.max(start);label.repeat_distance=repeat;
        let serif=matches!(canonical,"places"|"water"|"streams"|"index-contours"|"heights");
        label.font_family=if serif {FontFamily::LiberationSerif}else{FontFamily::LiberationSans};
        label.font_weight=if canonical=="places"{FontWeight::Bold}else{FontWeight::Regular};
        label.font_slant=if matches!(canonical,"water"|"streams"|"index-contours"|"heights"){FontSlant::Italic}else{FontSlant::Normal};
        label.color=if matches!(canonical,"water"|"streams"){rgba(0x306d83,1.)}
            else if matches!(canonical,"index-contours"|"heights"){rgba(0x805b3b,1.)}
            else{dark};
        label.halo=paper;label.halo_width=if canonical=="places"{1.65}else{1.15};
        label.background=None;
    }
    if s.label.as_ref().is_some_and(|label|label.min_zoom>label.max_zoom){s.label=None;}
    s.validate()
}

/// Narrow broad managed detail selections to classes that have an original
/// point glyph. Configured source filters remain authoritative: runtime
/// ANDs this project predicate with the read-only catalogue predicate.
pub(super) fn detail_symbol_filter(id:&str)->Option<FilterExpr>{
    let exact=|value:&str|FilterExpr::Eq{column:"category".into(),value:json!(value)};
    match id{
        "local-poi"=>Some(FilterExpr::Or{children:["bus_stop","tram_stop","stop_position","platform","grave_yard"].into_iter().map(exact).collect()}),
        "detail-points"=>Some(exact("survey_point")),
        _=>None,
    }
}

/// Additional paint leaf, not new geographic data: the source alias is
/// exactly the configured water layer and its existing source predicate is
/// intersected by the runtime with the typed actual wetland predicate below.
pub(super) fn wetland_overlay(node:&ProjectNode,column:&str)->Result<ProjectNode>{
    ensure!(matches!(column,"category"|"natural"),"unsupported wetland field");
    let mut overlay=node.clone();
    let ProjectNode::Layer{id,title,source_id,style,filter,style_ref,..}=&mut overlay else{
        anyhow::bail!("wetland overlay needs configured water layer");
    };
    ensure!(matches!(id.as_str(),"water"|"overview-water")&&id==source_id&&style_ref.is_none(),"unexpected water alias");
    *id=format!("preset-wetland-{id}");
    *title="Болота".into();
    let actual=FilterExpr::Eq{column:column.into(),value:json!("wetland")};
    *filter=Some(if let Some(old)=filter.take(){FilterExpr::And{children:vec![old,actual]}}else{actual});
    style.fill=rgba(0xe8f1d8,1.);
    style.stroke=rgba(0x7ca8af,0.82);style.width=0.42;
    style.hatch=Some(HatchStyle{color:rgba(0x428da6,0.87),spacing:5.,width:0.65,angle:0.});
    style.label=None;
    style.validate()?;
    Ok(overlay)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_original_point_mark_mode_and_narrow_detail(){
        for id in ["poi","local-poi","detail-points","trees"]{
            let mut s=Style::default();paint(id,&mut s).unwrap();
            assert!(s.civil_symbols&&s.civil_symbols_monochrome&&s.civil_symbols_historical&&!s.civil_symbols_fallback);
            assert_eq!(s.radius,0.);assert_eq!(s.point_outline.unwrap().color,[1.;4]);
        }
        assert!(visibility("local-poi",false)&&visibility("detail-points",false));
        assert!(detail_symbol_filter("poi").is_none());
        for id in ["local-poi","detail-points"]{detail_symbol_filter(id).unwrap().validate().unwrap();}
    }
    #[test]
    fn historical_palette_retains_actual_depth_and_contour_hierarchy(){
        let mut a=Style::default();let mut b=Style::default();
        paint("contours",&mut a).unwrap();paint("index-contours",&mut b).unwrap();
        assert!(b.width>a.width);assert!(a.stroke[0]>a.stroke[2]&&b.stroke[0]>b.stroke[2]);
        let mut w=Style::default();paint("water",&mut w).unwrap();assert!(w.fill[2]>w.fill[0]);
        // Hydrography and ordinary forest stay separate: no generic hatch on water.
        assert!(w.hatch.is_none());paint("forest",&mut a).unwrap();assert!(a.fill[1]>a.fill[0]);
        let water:ProjectNode=serde_json::from_value(json!({"kind":"layer","id":"water","source_id":"water","title":"Water","style":w,"visible":true,"opacity":1,"min_zoom":10,"max_zoom":22,
            "filter":{"op":"is_not_null","column":"id"}})).unwrap();
        let overlay=wetland_overlay(&water,"category").unwrap();let value=serde_json::to_value(&overlay).unwrap();
        assert_eq!(value["source_id"],"water");assert_eq!(value["id"],"preset-wetland-water");
        assert_eq!(value["filter"],json!({"op":"and","children":[{"op":"is_not_null","column":"id"},{"op":"eq","column":"category","value":"wetland"}]}));
        assert_eq!(value["style"]["hatch"]["angle"],0.);
        assert_eq!(value["min_zoom"],10);assert_eq!(value["max_zoom"],22);
        assert!(wetland_overlay(&water,"arbitrary").is_err());
    }
}
