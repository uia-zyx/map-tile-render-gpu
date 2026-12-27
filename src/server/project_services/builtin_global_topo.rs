//! Two original civilian presets inspired by Swiss National Maps and USGS
//! topographic conventions. Reuses actual registered OSM/DEM source partitions,
//! never creates geographic objects or claims national-series equivalence.
use super::{entry,heritage_style,urban_style,Preset,Style};
use anyhow::Result;
use map_tile_render_gpu::{
    geometry::{CasingStyle,DashPattern,FeatureFill,HatchStyle,LineCap,LineOptions,RoadOptions,SymbolShape,SymbolStyle},
    labels::{FontFamily,FontSlant,FontWeight},
    marker::PointOutline,
    pattern::PatternStyle,
    project::ProjectNode,
};

fn rgba(hex:u32,a:f32)->[f32;4]{[((hex>>16)&255) as f32/255.,((hex>>8)&255) as f32/255.,(hex&255) as f32/255.,a]}
pub(super) fn global_topo(p:Preset)->bool{matches!(p,Preset::SwissTopo|Preset::UsTopo)}
/// Swiss profile uses existing real NW relief; US profile emphasizes contour
/// linework without hypsometric tint. No DEM means no relief layer to enable.
pub(super) fn visibility(p:Preset,id:&str,visible:bool)->bool{
    let id=id.strip_prefix("overview-").unwrap_or(id);
    match id{
        "relief"=>false,
        "hillshade"|"hillshade-light"=>p==Preset::SwissTopo,
        "paper-color"|"paper-background"=>true,
        "other-areas"|"misc-lines"|"barriers"|"detail-points"|"local-poi"=>false,
        _=>visible,
    }
}
pub(super) fn paint(p:Preset,id:&str,s:&mut Style)->Result<()> {
    let swiss=p==Preset::SwissTopo;
    let overview=id.starts_with("overview-");
    let canonical=id.strip_prefix("overview-").unwrap_or(id);
    let canonical=if canonical=="mid-buildings"{"buildings"}else{canonical};
    if !matches!(canonical,"paper-color"|"paper-background"|"landuse"|"rural-settlement"|
        "green"|"forest"|"natural-areas"|"other-areas"|"water"|"coastline"|"streams"|
        "buildings"|"major-roads"|"secondary-roads"|"minor-roads"|"paths"|"railways"|"admin-boundaries"|
        "barriers"|"misc-lines"|"contours"|"index-contours"|"places"|"poi"|"local-poi"|"detail-points"|"trees"|"heights"){return Ok(());}
    let labels=s.label.clone();
    urban_style::paint(Preset::CityLight,id,s)?;
    let c=|eu,us,a|rgba(if swiss{eu}else{us},a);
    let paper=c(0xfffcf4,0xffffff,1.);let dark=c(0x302e2b,0x272727,1.);
    let surface=match canonical{
        "paper-color"|"paper-background"=>Some((paper,[0.;4],0.)),
        "landuse"=>Some((c(0xf6eee0,0xf1dfdc,1.),[0.;4],0.)),
        "rural-settlement"=>Some((c(0xebe4d9,0xe8d7d4,1.),c(0xb5a99d,0xc0adab,0.65),0.28)),
        "green"=>Some((c(0xe4edcb,0xe7efce,1.),c(0xb9c99a,0xc5d5ad,0.65),0.25)),
        "forest"=>Some((c(0xc9dda8,0xbfdba6,1.),c(0x8eaa6e,0x8fae7e,0.7),0.28)),
        "natural-areas"=>Some((c(0xf0eee0,0xf4efe6,0.86),[0.;4],0.)),
        "water"=>Some((c(0xb2d9ec,0xb8e0f3,1.),c(0x397daa,0x217ea9,0.95),0.65)),
        "buildings"=>Some((dark,dark,if swiss{0.20}else{0.28})),
        _=>None,
    };
    if let Some((fill,edge,width))=surface{s.fill=fill;s.stroke=edge;s.width=width;}
    // Only the normalized actual category field. No material, pavement or
    // building classification inferred from proximity or shape.
    if canonical=="landuse" {
        let field=s.feature_zoom.as_ref().map(|r|r.field.as_str()).filter(|f|matches!(*f,"category"|"landuse"));
        if let Some(field)=field {s.feature_fill=Some(FeatureFill{field:field.into(),categories:[
            ("industrial".into(),c(0xe1dfd9,0xddd8d5,1.)),
            ("commercial".into(),c(0xe9ddd5,0xeed4d3,1.)),
            ("retail".into(),c(0xe9ddd5,0xeed4d3,1.)),
            ("farmland".into(),c(0xf7f0dc,0xf8f5e8,1.)),
        ].into_iter().collect()});}
    }
    // Swiss design: textured woodland and fine dark double roads with warm
    // hierarchy. US design: solid woodland tint and red arterial lines,
    // small black local routes (rather than a recolored Swiss/Soviet casing).
    if swiss&&canonical=="forest"&&!overview {
        let e=entry("deciduous-tree")?;
        s.pattern=Some(PatternStyle{asset_id:e.asset_id.clone(),size:10.,gap:12.,angle:0.,opacity:0.40});
    }
    let road=match canonical {
        "major-roads"=>Some((c(0xe2a450,0xd5594e,1.),c(0x605347,0x8d3c36,0.98),if swiss{3.1}else{2.8},0.95)),
        "secondary-roads"=>Some((c(0xf6d59a,0xf7f2eb,1.),c(0x514b44,0x57534f,0.96),if swiss{2.3}else{1.8},0.85)),
        "minor-roads"=>Some((c(0xfffcf4,0x4a4744,1.),c(0x514b44,0x4a4744,0.95),if swiss{1.5}else{0.85},0.8)),
        _=>None,
    };
    if let Some((ink,edge,width,outer))=road{
        s.stroke=ink;s.width=if overview{width*0.52}else{width};
        s.casing=None;
        if swiss||canonical!="minor-roads" {s.casing=Some(CasingStyle{color:edge,width:s.width+if overview{0.42}else{outer}});}
        s.line_options=Some(LineOptions{width_stops:if overview{
            vec![[1.,0.35],[5.,0.56],[7.,0.82],[9.,1.]]
        }else{vec![[10.,0.57],[12.,0.73],[14.,0.95],[16.,1.12],[18.,1.42],[22.,1.75]]},..Default::default()});
        s.road_attributes=true;
        s.road_options=Some(RoadOptions{max_width_px:if overview{3.5}else{8.},width_from_tags:false,
            arrows_min_zoom:None,bridge_extra_px:0.6});
    }
    match canonical{
        "coastline"|"streams"=>{s.stroke=c(0x387eb0,0x1680ac,0.96);s.width=if overview{0.9}else{1.15};},
        "contours"=>{s.stroke=c(0xac754c,0xa36c42,0.77);s.width=if swiss{0.61}else{0.53};},
        "index-contours"=>{s.stroke=c(0x935633,0x844c2f,0.96);s.width=if swiss{1.05}else{0.95};},
        "railways"=>{s.dash=None;s.stroke=paper;s.width=if overview{0.7}else{0.95};s.casing=Some(CasingStyle{color:dark,width:s.width+0.7});
            s.line_options=Some(LineOptions{cap:LineCap::Butt,dash_pattern:Some(DashPattern{segments:if swiss{vec![6.,3.]}else{vec![3.,3.,1.,3.]},offset:0.}),..Default::default()});},
        "paths"=>{s.dash=None;s.stroke=c(0x6a5945,0x56514b,0.92);s.width=if swiss{0.78}else{0.7};
            s.line_options=Some(LineOptions{cap:LineCap::Butt,dash_pattern:Some(DashPattern{segments:if swiss{vec![3.5,2.]}else{vec![1.4,2.4]},offset:0.}),..Default::default()});},
        "admin-boundaries"=>{s.stroke=c(0xbd7296,0x9670a2,0.85);s.width=0.8;s.dash=Some([6.,4.]);},
        "places"=>{s.point=dark;s.radius=if swiss{1.75}else{1.9};s.symbol=Some(SymbolStyle{shape:if swiss{SymbolShape::Circle}else{SymbolShape::Square},..Default::default()});s.point_outline=Some(PointOutline{color:paper,width:0.75});},
        "poi"|"local-poi"|"detail-points"=>{s.point=dark;s.radius=1.65;s.civil_symbols=true;s.civil_symbols_monochrome=!swiss;s.civil_symbols_fallback=true;s.point_outline=Some(PointOutline{color:paper,width:0.65});},
        "heights"=>{s.point=c(0x4d4237,0x855536,1.);s.radius=1.6;s.symbol=Some(SymbolStyle{shape:if swiss{SymbolShape::Diamond}else{SymbolShape::Circle},..Default::default()});},
        "trees"=>{s.point=c(0x69914c,0x648849,0.9);s.radius=1.7;s.civil_symbols=true;s.civil_symbols_monochrome=false;},
        _=>{},
    }
    s.label=labels;
    if let Some(label)=s.label.as_mut(){
        let (size,start,repeat)=match canonical{
            "places"=>(if overview{14.5}else{13.6},0,512.),
            "major-roads"=>(11.,13,390.),
            "secondary-roads"=>(10.5,15,360.),
            "minor-roads"=>(10.,17,340.),
            "streams"|"water"=>(11.,15,350.),
            "index-contours"=>(10.,14,320.),
            "heights"=>(10.5,16,256.),
            "buildings"=>(9.5,20,256.),
            "poi"|"local-poi"=>(10.,18,256.),
            _=>(9.5,19,400.),
        };
        label.size=size;label.min_zoom=label.min_zoom.max(start);label.repeat_distance=repeat;
        let nature=matches!(canonical,"water"|"streams"|"index-contours"|"heights");
        // Installed open fonts, not a purported reproduction of proprietary
        // national cartographic typefaces. Culturally distinct typography.
        label.font_family=if swiss{
            if nature{FontFamily::DejaVuSerif}else{FontFamily::DejaVuSansCondensed}
        }else if matches!(canonical,"water"|"streams"){FontFamily::NotoSerif}else{FontFamily::LiberationSans};
        label.font_weight=if canonical=="places"{FontWeight::Bold}else{FontWeight::Regular};
        label.font_slant=if nature{FontSlant::Italic}else{FontSlant::Normal};
        label.color=if matches!(canonical,"water"|"streams"){c(0x306c98,0x22688f,1.)}
            else if matches!(canonical,"index-contours"|"heights"){c(0x8c542d,0x75472e,1.)}
            else{dark};
        label.halo=paper;label.halo_width=if canonical=="places"{1.45}else{1.05};
        label.background=None;
    }
    if s.label.as_ref().is_some_and(|label|label.min_zoom>label.max_zoom){s.label=None;}
    s.validate()
}
/// Category-filtered wetland fill. Reuse the confined source and actual
/// predicate validator; the paint is independent in each profile.
pub(super) fn wetland_overlay(p:Preset,node:&ProjectNode,column:&str)->Result<ProjectNode>{
    let mut overlay=heritage_style::wetland_overlay(node,column)?;
    let ProjectNode::Layer{style,..}=&mut overlay else{unreachable!()};
    let swiss=p==Preset::SwissTopo;
    style.fill=if swiss{rgba(0xe4f0e2,1.)}else{rgba(0xdcecea,1.)};
    style.stroke=rgba(if swiss{0x689db9}else{0x4595bb},0.88);
    style.hatch=Some(HatchStyle{color:rgba(if swiss{0x397daa}else{0x217ea9},0.86),
        spacing:if swiss{6.5}else{4.5},width:if swiss{0.6}else{0.7},angle:0.});
    style.validate()?;
    Ok(overlay)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn distinct_topographic_conventions(){
        let mut a=Style::default();let mut b=Style::default();
        for id in ["paper-background","forest","water","landuse","major-roads","minor-roads","railways","paths","places","heights","poi","contours","index-contours"]{
            paint(Preset::SwissTopo,id,&mut a).unwrap_or_else(|e|panic!("Swiss {id}: {e}"));
            paint(Preset::UsTopo,id,&mut b).unwrap_or_else(|e|panic!("US {id}: {e}"));
            assert_ne!(serde_json::to_value(&a).unwrap(),serde_json::to_value(&b).unwrap(),"{id}");
            if matches!(id,"paths"|"railways"){assert!(a.dash.is_none()&&b.dash.is_none());assert!(a.line_options.as_ref().unwrap().dash_pattern.is_some()&&b.line_options.as_ref().unwrap().dash_pattern.is_some());}
        }
        paint(Preset::SwissTopo,"minor-roads",&mut a).unwrap();paint(Preset::UsTopo,"minor-roads",&mut b).unwrap();
        assert!(a.casing.is_some()&&b.casing.is_none());
        assert!(visibility(Preset::SwissTopo,"hillshade-light",false));
        assert!(!visibility(Preset::UsTopo,"hillshade-light",true));
    }
}
