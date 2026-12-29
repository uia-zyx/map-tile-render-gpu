//! Read-only configured MBTiles vector sources. The fixed, bounded stdlib
//! helper reads exactly one TMS row and emits selected MVT geometry and
//! properties for the native Scene renderer; no rasterization by GDAL.
use anyhow::{ensure,Context,Result};
use map_tile_render_gpu::{catalog::FilterExpr,tile::Tile};
use serde::{Deserialize,Serialize};
use serde_json::{Map,Value};
use std::{collections::{BTreeMap,BTreeSet},path::{Path,PathBuf},process::Stdio,time::Duration};
use tokio::{io::AsyncReadExt,process::Command,time::timeout};
const MAX_FILE:u64=8*1024*1024*1024;
const MAX_OUTPUT:usize=8*1024*1024;
const MAX_METADATA:usize=64*1024;
const LIMITS:&str="import resource\nresource.setrlimit(resource.RLIMIT_AS,(512*1024*1024,512*1024*1024))\nresource.setrlimit(resource.RLIMIT_CPU,(10,10))\n";
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub layer:String,
    #[serde(default)] pub fields:Vec<String>,
    #[serde(default,skip_serializing_if="Option::is_none")] pub filter:Option<FilterExpr>,
    #[serde(skip)] pub metadata:Option<Metadata>,
    #[serde(default,skip_serializing_if="is_false")] pub full_features:bool,
}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Metadata{
    pub min_zoom:u8,pub max_zoom:u8,pub fields:BTreeMap<String,String>,
    #[serde(default)] pub full_features:bool,
    #[serde(default)] pub feature_count:Option<u64>,
    #[serde(default)] pub bounds:Option<[f64;4]>,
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
        let bytes=helper("inspect",path,self,None,None,None,MAX_METADATA).await?;
        let metadata:Metadata=serde_json::from_slice(&bytes).context("invalid vector MBTiles metadata")?;
        ensure!(metadata.min_zoom<=metadata.max_zoom&&metadata.max_zoom<=22&&metadata.full_features==self.full_features&&metadata.fields.len()==self.fields.len()&&self.fields.iter().all(|f|metadata.fields.get(f).is_some_and(|t|matches!(t.as_str(),"String"|"Number"|"Boolean")||(self.full_features&&t=="Other"))),"invalid vector MBTiles metadata fields");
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
async fn helper(mode:&str,path:&Path,settings:&Settings,tile:Option<Tile>,bbox:Option<[f64;4]>,zoom:Option<&map_tile_render_gpu::geometry::FeatureZoom>,limit:usize)->Result<Vec<u8>>{
    let p=path_ok(path,settings.full_features)?;
    let mut cmd=Command::new("python3");
    let script=if settings.full_features{include_str!("full_vector_archive.py")}else{include_str!("vector_mbtiles.py")};
    cmd.arg("-I").arg("-c").arg(format!("{LIMITS}{script}"))
        .arg(mode).arg(p).arg(&settings.layer).arg(serde_json::to_string(&settings.fields)?)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    if let Some(t)=tile{
        if settings.full_features{
            let selection=map_tile_render_gpu::sources::zoom_selection(zoom.map(|z|(z,t.z))).map(|z|serde_json::json!({"field":z.field,"default":z.default,"exceptions":z.exceptions}));
            cmd.arg(serde_json::to_string(&bbox.context("snapshot query bbox required")?)?).arg(serde_json::to_string(&selection)?);
        }else{cmd.arg(t.z.to_string()).arg(t.x.to_string()).arg(t.y.to_string());}
    }
    let mut child=cmd.spawn().map_err(|_|anyhow::anyhow!("vector MBTiles helper unavailable"))?;
    let stdout=child.stdout.take().context("vector MBTiles helper stdout unavailable")?;
    let mut bytes=Vec::new();
    let status=timeout(Duration::from_secs(15),async{
        stdout.take(limit as u64+1).read_to_end(&mut bytes).await?;
        ensure!(bytes.len()<=limit,"vector MBTiles exceeds decoded byte budget");
        Ok::<_,anyhow::Error>(child.wait().await?)
    }).await.map_err(|_|anyhow::anyhow!("vector MBTiles read exceeded time limit"))??;
    ensure!(status.success(),"invalid or unsupported vector MBTiles data");Ok(bytes)
}
pub(super) async fn fetch(path:&Path,settings:&Settings,tile:Tile,bbox:[f64;4],zoom:Option<&map_tile_render_gpu::geometry::FeatureZoom>)->Result<geojson::GeoJson>{
    ensure!(!tile.is_metatile(),"vector MBTiles requires a native 256px XYZ viewport");
    let meta=settings.metadata.as_ref().context("missing vector MBTiles metadata")?;
    ensure!((meta.min_zoom..=meta.max_zoom).contains(&tile.z),"vector MBTiles native zoom unavailable");
    let bytes=helper("tile",path,settings,Some(tile),Some(bbox),zoom,if settings.full_features{32*1024*1024}else{MAX_OUTPUT}).await?;
    let mut data:geojson::GeoJson=std::str::from_utf8(&bytes).context("invalid vector MBTiles geometry")?.parse().map_err(|_|anyhow::anyhow!("invalid vector MBTiles output"))?;
    let geojson::GeoJson::FeatureCollection(ref mut c)=data else{anyhow::bail!("invalid vector MBTiles collection")};
    ensure!(c.features.len()<=20_000,"vector MBTiles feature budget exceeded");
    if let Some(f)=&settings.filter{c.features.retain(|v|v.properties.as_ref().is_some_and(|p|accepts(f,p)));}
    Ok(data)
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
