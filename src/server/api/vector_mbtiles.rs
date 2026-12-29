//! Native read-only vector archives. Legacy indexed MBTiles uses a bounded
//! SQLite/PBF reader; sealed full-feature archives retain exact source geometry.
#[path="vector_mbtiles_native.rs"]
mod native;
use anyhow::{ensure,Context,Result};
use map_tile_render_gpu::{catalog::FilterExpr,tile::Tile};
use serde::{Deserialize,Serialize};
use serde_json::{Map,Value};
use std::{collections::{BTreeMap,BTreeSet},path::{Path,PathBuf}};
const MAX_FILE:u64=8*1024*1024*1024;
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub layer:String,
    #[serde(default)] pub fields:Vec<String>,
    #[serde(default,skip_serializing_if="Option::is_none")] pub filter:Option<FilterExpr>,
    #[serde(skip)] pub metadata:Option<Metadata>,
    #[serde(default,skip_serializing_if="is_false")] pub full_features:bool,
    #[serde(default,skip_serializing_if="Option::is_none")] pub expected_archive_id:Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")] pub expected_revision:Option<String>,
}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Metadata{
    pub min_zoom:u8,pub max_zoom:u8,pub fields:BTreeMap<String,String>,
    #[serde(default)] pub full_features:bool,
    #[serde(default)] pub feature_count:Option<u64>,
    #[serde(default)] pub bounds:Option<[f64;4]>,
    #[serde(default)] pub archive_id:Option<String>,
    #[serde(default)] pub archive_revision:Option<String>,
}
#[derive(Clone,Debug)]
pub(super) struct RasterMetadata{
 pub format:String,pub min_zoom:u8,pub max_zoom:u8,pub bounds:Option<[f64;4]>,pub tile_size:u32,pub xyz:bool,pub revision:String,
}
pub(super) enum ArchiveDiscovery{
 Vector{title:Option<String>,layers:Vec<Settings>},
 Raster{title:Option<String>,metadata:RasterMetadata},
}
pub(super) async fn discover(path:&Path)->Result<ArchiveDiscovery>{native::discover(path).await}
pub(super) fn verify_revision(path:&Path,settings:&Settings)->Result<()>{
 if settings.full_features{return Ok(());}
 let revision=settings.metadata.as_ref().and_then(|v|v.archive_revision.as_deref()).context("missing MBTiles file revision")?;
 native::verify_revision(path,revision)
}
pub(super) fn verify_raster_revision(path:&Path,meta:&RasterMetadata)->Result<()>{native::verify_revision(path,&meta.revision)}
pub(super) async fn raster_tiles(path:&Path,meta:&RasterMetadata,tile:Tile,native_size:bool,display:Option<&map_tile_render_gpu::raster_display::RasterDisplaySettings>)->Result<(Vec<u8>,[u16;4])>{
 native::raster_tiles(path,meta,tile,native_size,display.cloned()).await
}
fn is_false(v:&bool)->bool{!*v}
fn safe_name(s:&str)->bool{!s.is_empty()&&s.len()<=128&&!s.chars().any(char::is_control)}
fn path_ok(path:&Path,full:bool)->Result<PathBuf>{
    let original=path.to_string_lossy();ensure!(!original.contains("://")&&!original.starts_with("/vsi"),"vector MBTiles requires configured local path");
    let p=path.canonicalize().map_err(|_|anyhow::anyhow!("configured vector MBTiles unavailable"))?;
    let meta=p.metadata().map_err(|_|anyhow::anyhow!("configured vector MBTiles unavailable"))?;
    let max=if full{8192u64*1024*1024*1024}else{MAX_FILE};
    let extension=if full{"rmsvector"}else{"mbtiles"};
    ensure!(meta.is_file()&&(100..=max).contains(&meta.len())&&p.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case(extension)),"invalid configured vector archive path/size");
    Ok(p)
}
impl Settings{
    pub(super) async fn inspect(&mut self,path:&Path)->Result<()> {
        ensure!(safe_name(&self.layer)&&self.fields.len()<=128&&self.fields.iter().all(|v|safe_name(v))&&self.fields.iter().collect::<BTreeSet<_>>().len()==self.fields.len(),"invalid selected vector MBTiles layer/fields");
        let metadata:Metadata=if self.full_features{super::full_vector_native::inspect(&path_ok(path,true)?,&self.layer,&self.fields).await?}else{
            native::inspect(path,self).await?
        };
        ensure!(metadata.min_zoom<=metadata.max_zoom&&metadata.max_zoom<=22&&metadata.full_features==self.full_features&&metadata.fields.len()==self.fields.len()&&self.fields.iter().all(|f|metadata.fields.get(f).is_some_and(|t|matches!(t.as_str(),"String"|"Number"|"Boolean")||(self.full_features&&t=="Other"))),"invalid vector MBTiles metadata fields");
        if self.full_features{ensure!(self.expected_archive_id.is_some()&&self.expected_revision.is_some()&&metadata.archive_id==self.expected_archive_id&&metadata.archive_revision==self.expected_revision,"sealed archive identity differs from configured snapshot");}
        else{ensure!(self.expected_archive_id.is_none()&&self.expected_revision.is_none(),"legacy MBTiles cannot use sealed archive identity");}
        self.metadata=Some(metadata);self.validate_filter()
    }
    pub(super) fn validate_filter(&self)->Result<()> {
        if let Some(f)=&self.filter{ensure!(!self.full_features,"sealed full-feature snapshot data filter is immutable");f.validate()?;validate_filter(f,&self.metadata.as_ref().context("missing vector MBTiles metadata")?.fields)?;}Ok(())
    }
}
fn scalar_type(v:&Value)->Option<&'static str>{match v{Value::String(_)=>Some("String"),Value::Number(n) if n.as_f64().is_some_and(|f|f.is_finite()&&f.abs()<=9_007_199_254_740_992.)=>Some("Number"),Value::Bool(_)=>Some("Boolean"),_=>None}}
fn validate_filter(f:&FilterExpr,fields:&BTreeMap<String,String>)->Result<()> {
    use FilterExpr::*;
    let (column,value,ordered)=match f{
        And{children}|Or{children}=>{for c in children{validate_filter(c,fields)?;}return Ok(());},
        Eq{column,value}|Ne{column,value}=>(column,Some(value),false),
        Lt{column,value}|Lte{column,value}|Gt{column,value}|Gte{column,value}=>(column,Some(value),true),
        IsNull{column}|IsNotNull{column}=>(column,None,false),
    };
    let typ=fields.get(column).context("filter uses non-selected vector MBTiles field")?;
    if let Some(v)=value{ensure!(scalar_type(v)==Some(typ.as_str())&&(!ordered||typ!="Boolean"),"vector MBTiles filter type mismatch");}Ok(())
}
fn compare(a:&Value,b:&Value)->Option<std::cmp::Ordering>{match (a,b){
    (Value::String(a),Value::String(b))=>Some(a.cmp(b)),
    (Value::Number(a),Value::Number(b))=>a.as_f64()?.partial_cmp(&b.as_f64()?),
    (Value::Bool(a),Value::Bool(b))=>Some(a.cmp(b)),_=>None,
}}
fn accepts(f:&FilterExpr,props:&Map<String,Value>)->bool {
    use FilterExpr::*;use std::cmp::Ordering::*;
    let cmp=|col:&str,v:&Value|props.get(col).and_then(|a|compare(a,v));
    match f{
        And{children}=>children.iter().all(|c|accepts(c,props)),Or{children}=>children.iter().any(|c|accepts(c,props)),
        Eq{column,value}=>cmp(column,value)==Some(Equal),Ne{column,value}=>cmp(column,value).is_some_and(|v|v!=Equal),
        Lt{column,value}=>cmp(column,value)==Some(Less),Lte{column,value}=>cmp(column,value).is_some_and(|v|v!=Greater),
        Gt{column,value}=>cmp(column,value)==Some(Greater),Gte{column,value}=>cmp(column,value).is_some_and(|v|v!=Less),
        IsNull{column}=>props.get(column).is_none_or(Value::is_null),IsNotNull{column}=>props.get(column).is_some_and(|v|!v.is_null()),
    }
}
pub(super) async fn fetch(path:&Path,settings:&Settings,tile:Tile,bbox:[f64;4],zoom:Option<&map_tile_render_gpu::geometry::FeatureZoom>)->Result<geojson::GeoJson>{
    ensure!(!tile.is_metatile(),"vector MBTiles requires a native 256px XYZ viewport");
    let meta=settings.metadata.as_ref().context("missing vector MBTiles metadata")?;
    ensure!((meta.min_zoom..=meta.max_zoom).contains(&tile.z),"vector MBTiles native zoom unavailable");
    if settings.full_features{
        let selection=map_tile_render_gpu::sources::zoom_selection(zoom.map(|z|(z,tile.z)));
        return super::full_vector_native::fetch(&path_ok(path,true)?,settings,bbox,selection).await;
    }
    native::fetch(path,settings,tile).await
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn typed_filters_fail_closed_on_missing_wrong_type_or_unselected(){
        let fields=BTreeMap::from([("kind".to_owned(),"String".to_owned()),("rank".to_owned(),"Number".to_owned())]);
        let f:FilterExpr=serde_json::from_value(serde_json::json!({"op":"and","children":[{"op":"eq","column":"kind","value":"road"},{"op":"gte","column":"rank","value":2}]})).unwrap();
        assert!(validate_filter(&f,&fields).is_ok());
        let obj=serde_json::json!({"kind":"road","rank":2});assert!(accepts(&f,obj.as_object().unwrap()));
        for v in [serde_json::json!({"kind":"road"}),serde_json::json!({"kind":"road","rank":"2"}),serde_json::json!({"kind":"water","rank":3})]{assert!(!accepts(&f,v.as_object().unwrap()));}
        let bad:FilterExpr=serde_json::from_value(serde_json::json!({"op":"eq","column":"secret","value":true})).unwrap();assert!(validate_filter(&bad,&fields).is_err());
    }
}
