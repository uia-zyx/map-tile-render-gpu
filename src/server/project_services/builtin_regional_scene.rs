//! Explicit, source-independent 3D paint from the existing ready example.
//! Only known committed regional PostGIS projects are seeded; no source,
//! DEM, SQL, geometry, cache, or existing saved project is changed.
use super::*;
use map_tile_render_gpu::engine::oblique_scene::{Role,SceneStyle};

const PROFILES:&str=include_str!("../../../examples/scene3d/scene_styles.json");
const MATERIALS:&str=include_str!("../../../examples/scene3d/style.json");

fn alias(id:&str)->Option<&'static str>{
    match id.strip_prefix("overview-").unwrap_or(id) {
        "paper-color"|"paper-background"=>Some("land"),
        "landuse"|"rural-settlement"=>Some("urban"),
        "green"=>Some("parks"),
        "forest"=>Some("forest"),
        "natural-areas"|"other-areas"=>Some("rock"),
        "water"=>Some("water"),
        "coastline"|"streams"=>Some("streams"),
        "buildings"|"mid-buildings"=>Some("buildings"),
        "major-roads"|"secondary-roads"=>Some("major-roads"),
        "minor-roads"=>Some("minor-roads"),
        "paths"|"railways"|"barriers"|"misc-lines"=>Some("paths"),
        "trees"=>Some("trees"),
        // Labels, boundaries, contour lines and unknown aliases are
        // cartographic overlays, not physical geometry.
        _=>None,
    }
}
fn rgb(code:&str)->Result<[u8;3]>{
    anyhow::ensure!(code.len()==7&&code.starts_with('#')&&code.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit),"invalid bundled scene palette");
    Ok([u8::from_str_radix(&code[1..3],16)?,u8::from_str_radix(&code[3..5],16)?,u8::from_str_radix(&code[5..7],16)?])
}
fn scene_paint(template:&Value,profile:&Value,id:&str)->Result<SceneStyle>{
    let Some(key)=alias(id) else {return Ok(SceneStyle{role:Role::Omit,..Default::default()})};
    let layer=template["layers"].as_array().context("missing scene material catalog")?.iter()
        .find(|l|l["id"].as_str()==Some(key)).context("missing scene material alias")?;
    let mut scene:SceneStyle=serde_json::from_value(layer["style"]["scene3d"].clone())?;
    // The standalone GeoJSON template opts into original detail. SQL
    // generation owns its separate source policy (including legacy stock
    // snapshots used for exact, edit-safe upgrades and overview omissions).
    scene.source_detail=false;
    if let Some(code)=profile["colors"][key].as_str(){scene.color=Some(rgb(code)?);}
    if scene.color.is_none(){
        let fill=layer["style"]["fill"].as_array().context("missing natural material color")?;
        anyhow::ensure!(fill.len()==4,"invalid natural material color");
        let mut color=[0u8;3];
        for i in 0..3{let value=fill[i].as_f64().context("invalid natural material color")?;
            anyhow::ensure!((0.0..=1.0).contains(&value),"invalid natural material color");
            color[i]=(value*255.).round() as u8;}
        scene.color=Some(color);
    }
    // Existing 3D geometry reads the original OSM height/level fields and
    // reports a fallback separately. No fixed synthetic building heights.
    scene.validate()?;
    Ok(scene)
}
// Keep only the original detailed source aliases in a physical scene.
fn source_detail_policy(id:&str,scene:&mut SceneStyle){
    if scene.role==Role::Omit{return}
    // The detailed regional SQL aliases cover every overview subset.
    // Keep 2D paint/zoom untouched; drawing both copies in 3D would
    // duplicate roads, surfaces and vegetation.
    if id.starts_with("overview-")||id=="paper-color" {
        scene.role=Role::Omit;
    }else if id!="rural-settlement" {
        // rural-settlement's category gate distinguishes actual village
        // polygons from generic administrative boundaries. Preserve it.
        scene.source_detail=true;
    }
}
pub(super) fn drafts(base:&Shared,source_detail:bool,enable_nature:bool,enable_urban:bool)->Result<Vec<(String,ProjectDraft)>>{
    // Match the exact active regional attestation and original configured
    // geometry types. Arbitrary user catalog aliases never enter this seed.
    let generation=|id:&str,table:&str|base.ids.get(id).and_then(|i|base.layers.get(*i)).and_then(|layer|{
        (layer.catalog_leaf.as_ref()?.table.table.as_str()==table).then(||source_cache::managed_regional_generation(layer)).flatten()
    });
    let Some(g)=generation("buildings","planet_osm_polygon") else{return Ok(vec![])};
    if generation("overview-major-roads","planet_osm_line").as_deref()!=Some(g.as_str())
        ||generation("overview-places","planet_osm_point").as_deref()!=Some(g.as_str())
        ||!base.ids.contains_key("paper-color")||!base.ids.contains_key("paper-background")||request_guard::public_viewer_enabled(){return Ok(vec![])}
    let material:Value=serde_json::from_str(MATERIALS)?;
    let profiles:Value=serde_json::from_str(PROFILES)?;
    let mut out=Vec::new();
    for profile in profiles["profiles"].as_array().context("missing bundled scene style catalog")?{
        let id=profile["id"].as_str().context("missing scene style id")?;
        let title=profile["title"].as_str().context("missing scene title")?;
        anyhow::ensure!(id.starts_with("scene-")&&id.len()<=80&&id.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'),"invalid scene style id");
        let mut draft=super::super::live_projects::config_from_base(base,format!("{title} · Синтетическая сцена"));
        // Full geometry on the private PostGIS source; no forced vector-cache
        // preparation or clipping of building rings into artificial facades.
        draft.direct_sql=true;
        if let Some(view)=&mut draft.view {view.zoom=view.zoom.clamp(14,17);}
        for node in &mut draft.nodes{
            let ProjectNode::Layer{id,style,visible,..}=node else{continue};
            let Some(layer)=base.ids.get(id).and_then(|i|base.layers.get(*i)) else{continue};
            if matches!(layer.cfg.kind,Kind::Raster|Kind::Hillshade){continue}
            // Only the two native paper GeoJSON layers and attested OSM
            // relations receive material paint. Other vector aliases stay
            // visible in 2D but are explicitly omitted from the 3D geometry.
            let trusted=matches!(id.as_str(),"paper-color"|"paper-background")||
                source_cache::managed_regional_generation(layer).as_deref()==Some(g.as_str());
            let scene=if trusted{scene_paint(&material,profile,id)?}else{SceneStyle{role:Role::Omit,..Default::default()}};
            if let Some(color)=scene.color{
                let [r,g,b]=color.map(|c|f32::from(c)/255.);
                for paint in [&mut style.fill,&mut style.stroke,&mut style.point]{
                    if paint[3]>0.{*paint=[r,g,b,paint[3]];}
                }
            }
            let mut scene=scene;
            if source_detail{source_detail_policy(id,&mut scene);}
            // Physical natural polygons (bare rock, sand, shoreline, etc.)
            // are optional in cartographic presets but belong to the stock
            // synthetic optical scene. Do not edit the base map configuration.
            if enable_nature&&scene.source_detail&&id=="natural-areas"{*visible=true;}
            // The procedural vehicle decoration consumes only existing
            // detailed roads; no observed traffic or imported point rows.
            if enable_urban&&scene.source_detail&&matches!(id.as_str(),"major-roads"|"secondary-roads"|"minor-roads"){
                if let Some(road)=&mut scene.road_appearance{road.illustrative_vehicles_per_km=Some(5.);}
            }
            style.scene3d=Some(scene);
        }
        if enable_urban&&generation("detail-points","planet_osm_point").as_deref()==Some(g.as_str()){
            // A new 3D-only view of the existing configured point alias;
            // inherited source authorization still applies and the typed
            // category predicate never queries other point features.
            if let Some(mut lamp)=draft.nodes.iter().find(|node|matches!(node,ProjectNode::Layer{id,..} if id=="detail-points")).cloned(){
                if let ProjectNode::Layer{id,title,style,style_ref,filter,visible,opacity,min_zoom,max_zoom,..}=&mut lamp{
                    *id="scene-mapped-streetlights".into();
                    *title="Уличные фонари OSM · условные модели (не наблюдение работы)".into();
                    *style_ref=None;
                    *filter=Some(map_tile_render_gpu::catalog::FilterExpr::Eq{column:"category".into(),value:json!("street_lamp")});
                    *visible=true;*opacity=1.;
                    // When operator allows editable dynamic source ranges,
                    // use z17; otherwise respect the configured alias gate.
                    if std::env::var("MAP_PROJECT_EDITABLE_SOURCE_ZOOM").as_deref()==Ok("1"){*min_zoom=17;}
                    let asset_min=(*min_zoom).max(17);
                    if asset_min<=*max_zoom{
                        use map_tile_render_gpu::engine::scene_assets::{Asset,AssetPlacement,Placement};
                        *style=map_tile_render_gpu::geometry::Style{fill:[0.;4],stroke:[0.;4],point:[0.;4],width:0.,radius:0.,generalize:false,
                            scene3d:Some(SceneStyle{role:Role::Auto,assets:Some(AssetPlacement{asset:Asset::Streetlight,placement:Placement::Points,spacing_m:12.,height_m:6.,seed:4,min_zoom:asset_min,detail_zoom:asset_min}),..Default::default()}),..Default::default()};
                        draft.nodes.push(lamp);
                    }
                }
            }
        }
        draft.validate()?;
        out.push((id.to_owned(),draft));
    }
    Ok(out)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn standalone_source_detail_is_not_inherited_by_regional_legacy_or_current_policy(){
        let material:Value=serde_json::from_str(MATERIALS).unwrap();
        let mut before=material.clone();for layer in before["layers"].as_array_mut().unwrap(){layer["style"]["scene3d"].as_object_mut().unwrap().remove("source_detail");}
        let profiles:Value=serde_json::from_str(PROFILES).unwrap();let config:Value=serde_json::from_str(include_str!("../../../examples/import/config.json")).unwrap();
        for profile in profiles["profiles"].as_array().unwrap(){
            for layer in config["layers"].as_array().unwrap(){let id=layer["id"].as_str().unwrap();
                let mut old=scene_paint(&before,profile,id).unwrap();let mut new=scene_paint(&material,profile,id).unwrap();
                assert_eq!(serde_json::to_value(&old).unwrap(),serde_json::to_value(&new).unwrap(),"legacy {id}");assert!(!new.source_detail);
                source_detail_policy(id,&mut old);source_detail_policy(id,&mut new);
                assert_eq!(serde_json::to_value(&old).unwrap(),serde_json::to_value(&new).unwrap(),"current {id}");
            }
        }
    }
    #[test]fn optical_source_policy_uses_detailed_aliases_without_duplicate_overview(){
        let materials:Value=serde_json::from_str(MATERIALS).unwrap();
        let profiles:Value=serde_json::from_str(PROFILES).unwrap();
        let config:Value=serde_json::from_str(include_str!("../../../examples/import/config.json")).unwrap();
        for profile in profiles["profiles"].as_array().unwrap(){
            for layer in config["layers"].as_array().unwrap(){
                let id=layer["id"].as_str().unwrap();
                let mut options=scene_paint(&materials,profile,id).unwrap();
                let old=options.clone();source_detail_policy(id,&mut options);
                if id.starts_with("overview-")||id=="paper-color"{assert_eq!(options.role,Role::Omit,"{id}");assert!(!options.source_detail);}
                else if id=="rural-settlement"||old.role==Role::Omit{assert_eq!(options.role,old.role);assert!(!options.source_detail);}
                else{assert!(options.source_detail,"{id}");assert_eq!(options.role,old.role);assert_eq!(options.color,old.color);assert!(layer.get("postgis_simplify_m").is_none(),"detailed alias has a source tolerance: {id}");}
            }
        }
    }
    #[test]fn existing_material_catalog_drives_real_regional_aliases(){
        let materials:Value=serde_json::from_str(MATERIALS).unwrap();
        let profiles:Value=serde_json::from_str(PROFILES).unwrap();
        let entries=profiles["profiles"].as_array().unwrap();assert_eq!(entries.len(),16);
        let mut palettes=std::collections::HashSet::new();
        for profile in entries{
            let palette=["paper-background","water","forest","buildings","major-roads"].map(|id|scene_paint(&materials,profile,id).unwrap().color.unwrap());
            assert!(palettes.insert(palette),"duplicate material palette");
            let ground=scene_paint(&materials,profile,"paper-background").unwrap();
            assert_eq!(ground.role,Role::Ground);assert_ne!(ground.color,Some([255;3]));
            let building=scene_paint(&materials,profile,"buildings").unwrap();
            assert_eq!(building.role,Role::Building);assert_ne!(building.color,Some([0;3]));
            assert!(building.fixed_height_m.is_none()&&building.building_appearance.is_some());
            assert_eq!(building.height_field,"height");assert_eq!(building.levels_field,"building:levels");
            assert!(scene_paint(&materials,profile,"forest").unwrap().assets.is_some());
            assert!(scene_paint(&materials,profile,"trees").unwrap().assets.is_some());
            assert_eq!(scene_paint(&materials,profile,"places").unwrap().role,Role::Omit);
            assert_eq!(scene_paint(&materials,profile,"contours").unwrap().role,Role::Omit);
        }
    }
}

