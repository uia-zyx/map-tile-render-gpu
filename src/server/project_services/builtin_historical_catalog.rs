//! Repository-owned editable historical paint profile. Only named, known
//! OSM catalogue contracts may activate it. No external files or SQL text.
use anyhow::{ensure,Result};
use map_tile_render_gpu::{catalog::FilterExpr,geometry::{CasingStyle,FeatureFill,FeatureZoom,HatchStyle},labels::HistoricalRole,project::ProjectNode};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap,BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog{version:u8,reference:String,areas:Vec<Area>,lines:Vec<Line>,roads:Vec<Road>,patterns:Vec<Pattern>,not_inferred:Vec<String>}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct Area{layer:String,classic_field:Option<String>,restricted:bool,kinds:Vec<String>,classes:Vec<AreaClass>}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct AreaClass{keys:Vec<String>,color:String,min_zoom:u8}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct Line{layer:String,classic_field:Option<String>,kinds:Vec<String>,passes:Vec<Pass>}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct Pass{title:String,keys:Vec<String>,color:String,width:f64,dash:Option<[f64;2]>,min_zoom:u8}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct Road{layer:String,keys:Vec<String>,color:String,edge:String,width:f64,casing:f64,overview_scale:f64,label_min_zoom:u8}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct Pattern{layer:String,id:String,title:String,keys:Vec<String>,color:String,spacing:f64,width:f64,angle:f64,min_zoom:u8}
fn color(hex:&str,alpha:f32)->Result<[f32;4]>{
    ensure!(hex.len()==6&&hex.bytes().all(|c|c.is_ascii_hexdigit()),"invalid profile color");
    let x=u32::from_str_radix(hex,16)?;
    Ok([((x>>16)&255) as f32/255.,((x>>8)&255) as f32/255.,(x&255) as f32/255.,alpha])
}
fn keys_ok(keys:&[String])->bool{!keys.is_empty()&&keys.iter().all(|k|!k.is_empty()&&k.len()<48&&k.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_'))}
fn any(field:&str,keys:impl IntoIterator<Item=String>)->FilterExpr{
    FilterExpr::Or{children:keys.into_iter().map(|value|FilterExpr::Eq{column:field.into(),value:json!(value)}).collect()}
}
fn add_filter(filter:&mut Option<FilterExpr>,extra:FilterExpr){
    *filter=Some(if let Some(old)=filter.take(){FilterExpr::And{children:vec![old,extra]}}else{extra});
}
fn known(s:&str)->bool{matches!(s,"regional"|"classic-osm")}

pub(super) fn load()->Result<Catalog>{
    let p:Catalog=serde_json::from_str(include_str!("../../../examples/presets/historical-civil-catalog.json"))?;
    ensure!(p.version==1&&!p.reference.is_empty()&&!p.not_inferred.is_empty(),"unknown historical profile version");
    for a in &p.areas{
        ensure!(matches!(a.layer.as_str(),"landuse"|"green"|"forest"|"natural-areas"|"other-areas")&&a.classes.len()<=16,"invalid historical area");
        let mut distinct=BTreeSet::new();
        for c in &a.classes{ensure!(keys_ok(&c.keys)&&c.min_zoom<=22&&c.keys.iter().all(|k|distinct.insert(k)),"duplicate or invalid area class");color(&c.color,1.)?;}
        ensure!(!a.restricted||keys_ok(&a.kinds),"restricted area needs explicit kinds");
    }
    for l in &p.lines{ensure!(matches!(l.layer.as_str(),"railways"|"paths"|"admin-boundaries"|"misc-lines")&&(1..=8).contains(&l.passes.len()),"invalid profile line");
        for pass in &l.passes{ensure!(keys_ok(&pass.keys)&&pass.keys.len()<=8&&pass.min_zoom<=22&&(0.5..=8.).contains(&pass.width),"invalid line pass");color(&pass.color,1.)?;}
    }
    for r in &p.roads{ensure!(matches!(r.layer.as_str(),"major-roads"|"secondary-roads"|"minor-roads")&&keys_ok(&r.keys)&&r.width>0.&&r.casing>0.&&r.label_min_zoom<=22,"invalid road profile");color(&r.color,1.)?;color(&r.edge,1.)?;}
    for o in &p.patterns{
        ensure!(keys_ok(&o.keys)&&o.min_zoom<=22&&p.areas.iter().any(|a|a.layer==o.layer&&o.keys.iter().all(|k|a.classes.iter().any(|c|c.keys.contains(k)))),"hatch must refer to actual profile categories");
    }
    Ok(p)
}
impl Catalog{
    /// A named profile changes only a fresh preset's paint/typed filters; the
    /// existing catalogue source alias, SQL predicate, and layer-scale gates
    /// are preserved. No new table, geometry, label or guessed category.
    pub(super) fn apply(&self,node:&mut ProjectNode,source:&str,table:&str)->Result<Vec<ProjectNode>>{
        if !known(source){return Ok(vec![]);}
        let ProjectNode::Layer{id,style,filter,visible,max_zoom,..}=node else{return Ok(vec![]);};
        let overview=id.starts_with("overview-");let key=id.strip_prefix("overview-").unwrap_or(id).to_owned();
        let node_max=*max_zoom;
        if table=="planet_osm_polygon" {
            if let Some(a)=self.areas.iter().find(|a|a.layer==key){
                // The classic default.style has separate natural, leisure and
                // landuse fields. Never pretend those equal Flex category.
                let field=if source=="regional"{Some("category")}else{a.classic_field.as_deref()};
                if let Some(field)=field{
                    if a.restricted && key=="other-areas" && overview{return Ok(vec![]);}
                    let mut fills=BTreeMap::new();let mut ranges=BTreeMap::new();
                    for c in &a.classes{for k in &c.keys{fills.insert(k.clone(),color(&c.color,1.)?);ranges.insert(k.clone(),[c.min_zoom,22]);}}
                    style.feature_fill=Some(FeatureFill{field:field.into(),categories:fills});
                    if a.restricted {
                        // Sparse safe categories only; no broad miscellaneous or
                        // protective/tactical datasets are enabled by this profile.
                        add_filter(filter,FilterExpr::And{children:vec![any("kind",a.kinds.clone()),any("category",ranges.keys().cloned())]});
                        style.fill=[0.;4];style.stroke=[0.;4];style.width=0.;*visible=true;
                        style.feature_zoom=Some(FeatureZoom{field:field.into(),default_range:[22,22],categories:ranges});
                        if let Some(l)=style.label.as_mut(){l.min_zoom=16;super::heritage_style::set_role(l,if key=="natural-areas"{HistoricalRole::Terrain}else{HistoricalRole::Secondary});l.size=9.5;}
                    }else if let Some(z)=style.feature_zoom.as_mut().filter(|z|z.field==field){
                        // Explicit style zooms: bring known farmland to detailed
                        // scales and avoid revealing unnamed/unknown categories.
                        z.categories.extend(ranges);
                    }
                    style.validate()?;
                }
            }
        }else if table=="planet_osm_line"{
            if let Some(r)=self.roads.iter().find(|r|r.layer==key){
                style.stroke=color(&r.color,1.)?;style.width=r.width*if overview{r.overview_scale}else{1.};
                style.casing=Some(CasingStyle{color:color(&r.edge,0.96)?,width:style.width+if overview{0.5}else{r.casing}});
                if let Some(l)=style.label.as_mut(){l.min_zoom=l.min_zoom.max(r.label_min_zoom);}
            }
            if let Some(l)=self.lines.iter().find(|l|l.layer==key){
                let field=if source=="regional"{Some(if key=="admin-boundaries"{"tags.admin_level"}else{"category"})}else{l.classic_field.as_deref()};
                if let Some(field)=field {
                    if key=="misc-lines" {
                        if overview{return Ok(vec![]);}
                        let all=l.passes.iter().flat_map(|p|p.keys.iter().cloned()).collect::<BTreeSet<_>>();
                        add_filter(filter,FilterExpr::And{children:vec![any("kind",l.kinds.clone()),any("category",all)]});
                        *visible=true;
                        if let Some(label)=style.label.as_mut(){label.field="tags.name".into();super::heritage_style::set_role(label,HistoricalRole::Secondary);label.min_zoom=18;label.size=9.5;}
                    }
                    let mut passes=Vec::new();
                    for p in &l.passes {
                        let conditions=p.keys.iter().map(|k|json!({"input":{"kind":"field","field":field},"op":"eq","value":k})).collect::<Vec<_>>();
                        passes.push(serde_json::from_value(json!({"title":p.title,"mode":"any","conditions":conditions,"min_zoom":p.min_zoom,"max_zoom":22,
                            "fill":[0,0,0,0],"stroke":color(&p.color,0.95)?,"width":p.width*if overview{0.72}else{1.},"dash":p.dash}))?);
                    }
                    // Ordered, globally anchored per-class line passes share
                    // the one underlying source acquisition and preserve the
                    // configured feature zoom/generalization rules.
                    style.symbol_passes=Some(passes);style.casing=None;style.dash=None;style.line_options=None;style.road_options=None;style.road_attributes=false;
                    style.expressions=None;style.stroke=[0.;4];style.width=0.;
                }
            }
            style.validate()?;
        }
        // Hatches are optional additional paint leaves, each bound to the exact
        // same real source and intersected with existing filter + known class.
        if table!="planet_osm_polygon"||overview||source!="regional"{return Ok(vec![]);}
        let mut copies=Vec::new();
        for p in self.patterns.iter().filter(|p|p.layer==key&&p.min_zoom<=node_max) {
            let mut copy=node.clone();
            let ProjectNode::Layer{id,title,style,filter,min_zoom,..}=&mut copy else{unreachable!()};
            *id=format!("preset-surface-{}",p.id);*title=p.title.clone();*min_zoom=(*min_zoom).max(p.min_zoom);
            add_filter(filter,any("category",p.keys.clone()));style.fill=[0.;4];style.stroke=[0.;4];style.width=0.;style.feature_fill=None;
            style.label=None;style.hatch=Some(HatchStyle{color:color(&p.color,0.72)?,spacing:p.spacing,width:p.width,angle:p.angle});
            style.validate()?;copies.push(copy);
        }
        Ok(copies)
    }
}

pub(super) fn surface_alias(id:&str,source_id:&str)->bool{
    matches!((id,source_id),("preset-surface-orchard","green")|("preset-surface-scrub","forest")|("preset-surface-sand","natural-areas"))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn actual_catalog_applies_bounded_classes_and_keeps_source_alias(){
        let p=load().unwrap();
        for (id,table) in [("landuse","planet_osm_polygon"),("forest","planet_osm_polygon"),("natural-areas","planet_osm_polygon"),("other-areas","planet_osm_polygon"),("railways","planet_osm_line"),("paths","planet_osm_line"),("admin-boundaries","planet_osm_line"),("misc-lines","planet_osm_line"),("major-roads","planet_osm_line")] {
            let mut n:ProjectNode=serde_json::from_value(json!({"kind":"layer","id":id,"source_id":id,"title":id,"style":{},"visible":true,"opacity":1,"min_zoom":10,"max_zoom":22})).unwrap();
            let added=p.apply(&mut n,"regional",table).unwrap();let value=serde_json::to_value(n).unwrap();assert_eq!(value["source_id"],id);
            if table.ends_with("line")&&id!="major-roads"{assert!(value["style"]["symbol_passes"].is_array());}
            for extra in added {let v=serde_json::to_value(extra).unwrap();assert_eq!(v["source_id"],id);assert!(v["style"]["hatch"].is_object());}
        }
    }
}
