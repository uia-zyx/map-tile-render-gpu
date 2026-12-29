//! Bounded native MVT 2.1 decoder shared by MBTiles and Tegola cache readers.
//! Coordinates remain in the original encoded XYZ ancestor. This is a
//! quantized/clipped vector format, not a lossless native geometry archive.
use anyhow::{bail,ensure,Context,Result};
use crate::{catalog::FilterExpr,tile::Tile};
use geozero::mvt::{Message,Tile as MvtTile,tile};
use serde::{Deserialize,Serialize};
use serde_json::{Map,Value};
use std::{collections::{BTreeMap,BTreeSet},io::Read,path::{Path,PathBuf},fs};
pub const MAX_COMPRESSED_BYTES:usize=2*1024*1024;
const MAX_BLOB:usize=MAX_COMPRESSED_BYTES;
const MAX_OUTPUT:usize=8*1024*1024;
const MAX_VERTICES:usize=250_000;
const MAX_FEATURES:usize=20_000;
fn valid_name(s:&str)->bool{!s.is_empty()&&s.len()<=128&&!s.chars().any(|c|c<' ')}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MvtLayerSpec{
    pub name:String,
    #[serde(default)] pub fields:BTreeMap<String,String>,
    #[serde(default,skip_serializing_if="Option::is_none")] pub filter:Option<FilterExpr>,
}
impl MvtLayerSpec{
    pub fn validate(&self)->Result<()>{
        ensure!(valid_name(&self.name)&&self.fields.len()<=128&&self.fields.iter().all(|(name,typ)|valid_name(name)&&matches!(typ.as_str(),"String"|"Number"|"Boolean")),"invalid MVT selected layer/fields");
        if let Some(filter)=&self.filter{filter.validate()?;validate_filter(filter,&self.fields)?;}
        Ok(())
    }
}
pub fn scalar_type(v:&Value)->Option<&'static str>{match v{Value::String(_)=>Some("String"),Value::Number(n) if n.as_f64().is_some_and(|f|f.is_finite()&&f.abs()<=9_007_199_254_740_992.)=>Some("Number"),Value::Bool(_)=>Some("Boolean"),_=>None}}
pub fn validate_filter(f:&FilterExpr,fields:&BTreeMap<String,String>)->Result<()> {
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
pub fn accepts(f:&FilterExpr,props:&Map<String,Value>)->bool {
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
fn uncompressed(blob:&[u8],allow_empty:bool)->Result<Vec<u8>>{
 ensure!((allow_empty||!blob.is_empty())&&blob.len()<=MAX_BLOB,"invalid vector tile size");
 if blob.starts_with(&[0x1f,0x8b]){
   // bufread single-member decoder exposes any trailing bytes.
   let mut z=flate2::bufread::GzDecoder::new(blob);let mut out=Vec::new();
   z.by_ref().take(MAX_OUTPUT as u64+1).read_to_end(&mut out)?;
   ensure!((allow_empty||!out.is_empty())&&out.len()<=MAX_OUTPUT&&z.get_ref().is_empty(),"gzip tile exceeds budget or has trailing data");
   Ok(out)
 }else{Ok(blob.to_vec())}
}
// Bounded framing preflight. Prost decodes fields, but limiting repeated
// embedded message counts *before* allocating their structs prevents a
// tiny malicious payload of zero-byte messages from expanding to GBs.
fn varint(bytes:&mut &[u8])->Result<u64>{
 let mut v=0;for i in 0..10{let (&b,rest)=bytes.split_first().context("malformed protobuf varint")?;*bytes=rest;ensure!(i<9||b<=1,"malformed protobuf varint");v|=((b&127) as u64)<<(7*i);if b<128{return Ok(v);}}bail!("invalid protobuf varint")
}
fn frame<'a>(bytes:&mut &'a [u8])->Result<(u32,u8,&'a [u8],u64)>{
 let key=varint(bytes)?;ensure!(key>>3>0&&key>>3<1<<29,"invalid protobuf field");let f=(key>>3) as u32;let w=(key&7) as u8;
 if w==0{return Ok((f,w,&[],varint(bytes)?));}
 let n=match w{1=>8,5=>4,2=>usize::try_from(varint(bytes)?)?,_=>bail!("unsupported protobuf wire type")};
 ensure!(n<=bytes.len(),"truncated protobuf field");let (v,r)=bytes.split_at(n);*bytes=r;Ok((f,w,v,0))
}
fn preflight(mut b:&[u8])->Result<()> {
 let mut layer_count=0;let mut top_count=0;let mut total_features=0;let mut total_values=0;let mut total_commands=0;let mut total_tags=0;
 while !b.is_empty(){let(f,w,mut l,_)=frame(&mut b)?;top_count+=1;ensure!(top_count<=128,"excessive tile fields");if f!=3{continue;}ensure!(w==2&&layer_count<64,"invalid MVT layer framing");layer_count+=1;let(mut name,mut version,mut extent,mut keys)=(false,false,false,0);
  while !l.is_empty(){let(f,w,mut v,n)=frame(&mut l)?;match f{
   1=>{ensure!(!name&&w==2&&v.len()<=128,"invalid MVT layer name");name=true;},
   15=>{ensure!(!version&&w==0&&n==2,"unsupported MVT version");version=true;},
   5=>{ensure!(!extent&&w==0&&(1..=16384).contains(&n),"invalid MVT extent");extent=true;},
   3=>{keys+=1;ensure!(w==2&&keys<=512&&v.len()<=128,"excessive MVT keys");},
   4=>{total_values+=1;ensure!(w==2&&total_values<=MAX_FEATURES,"excessive MVT values");let(mut cnt,mut last)=(0,0);while !v.is_empty(){let(k,t,d,n)=frame(&mut v)?;cnt+=1;last=k;ensure!(cnt==1&&match k{1=>t==2&&d.len()<=2048,2=>t==5,3=>t==1,4..=6=>t==0,7=>t==0&&n<=1,_=>false},"invalid MVT scalar");}ensure!(cnt==1&&last>0,"invalid MVT scalar");},
   2=>{total_features+=1;ensure!(w==2&&total_features<=MAX_FEATURES,"excessive MVT features");let(mut typ,mut geom,mut tags,mut id,mut cnt)=(false,false,false,false,0);while !v.is_empty(){let(k,t,mut d,n)=frame(&mut v)?;cnt+=1;ensure!(cnt<=16,"excessive MVT feature fields");match k{
    1=>{ensure!(!id&&t==0,"invalid MVT ID");id=true;},
    3=>{ensure!(!typ&&t==0&&(1..=3).contains(&n),"invalid MVT geometry kind");typ=true;},
    2|4=>{let flag=if k==2{&mut tags}else{&mut geom};ensure!(!*flag&&t==2,"invalid MVT packed array");*flag=true;let mut count=0;while !d.is_empty(){ensure!(varint(&mut d)?<=u32::MAX as u64,"MVT parameter exceeds u32");count+=1;}
      if k==2{total_tags+=count;ensure!(count<=1024&&total_tags<=500_000,"excessive MVT tags");}else{total_commands+=count;ensure!(total_commands<=MAX_VERTICES*3,"excessive MVT geometry commands");}},
    _=>{}
   }}ensure!(typ&&geom,"missing MVT geometry");},
   _=>{}
  }}ensure!(name&&version,"missing MVT name/version");
 }Ok(())
}
fn scalar(v:&tile::Value)->Result<Value>{
 let x=if let Some(s)=v.string_value.as_ref(){ensure!(s.len()<=2048&&!s.chars().any(|c|c<' '),"invalid MVT string");Value::String(s.clone())}else if let Some(f)=v.float_value{Value::from(f as f64)}else if let Some(f)=v.double_value{Value::from(f)}else if let Some(n)=v.int_value{Value::from(n)}else if let Some(n)=v.uint_value{Value::from(n)}else if let Some(n)=v.sint_value{Value::from(n)}else if let Some(b)=v.bool_value{Value::Bool(b)}else{bail!("invalid MVT scalar")};
 ensure!(scalar_type(&x).is_some(),"invalid MVT scalar range");Ok(x)
}
struct Commands<'a>{rest:&'a [u32],x:i64,y:i64,extent:i64,tile:Tile}
impl Commands<'_>{
 fn take(&mut self,expected:u32,exact:Option<u32>)->Result<usize>{let (&raw,r)=self.rest.split_first().context("missing MVT command")?;self.rest=r;let n=raw>>3;ensure!(raw&7==expected&&n>0&&exact.is_none_or(|v|n==v),"invalid MVT geometry command");Ok(n as usize)}
 fn points(&mut self,n:usize,budget:&mut usize)->Result<Vec<[i64;2]>>{ensure!(n<=self.rest.len()/2&&n<=*budget,"MVT vertex budget exceeded");*budget-=n;let mut out=Vec::with_capacity(n);for p in self.rest[..n*2].chunks_exact(2){let zig=|n:u32|((n>>1) as i64)^-((n&1) as i64);self.x+=zig(p[0]);self.y+=zig(p[1]);ensure!((-self.extent..=2*self.extent).contains(&self.x)&&(-self.extent..=2*self.extent).contains(&self.y),"MVT buffer exceeds one tile");out.push([self.x,self.y]);}self.rest=&self.rest[n*2..];Ok(out)}
 fn lonlat(&self,p:[i64;2])->Result<Vec<f64>>{let n=(1u64<<self.tile.z) as f64;let x=(self.tile.x as f64+p[0] as f64/self.extent as f64)/n;let y=(self.tile.y as f64+p[1] as f64/self.extent as f64)/n;ensure!((0.0..=1.0).contains(&x)&&(0. ..=1.).contains(&y),"MVT buffered wrap unsupported");Ok(vec![x*360.-180.,(std::f64::consts::PI*(1.-2.*y)).sinh().atan().to_degrees()])}
}
fn geometry(f:&tile::Feature,extent:u32,t:Tile,budget:&mut usize)->Result<geojson::Value>{
 let mut c=Commands{rest:&f.geometry,x:0,y:0,extent:extent as i64,tile:t};
 let typ=f.r#type.context("MVT geometry type missing")?;
 use geojson::Value::*;
 if typ==1{let n=c.take(1,None)?;let points=c.points(n,budget)?;ensure!(c.rest.is_empty(),"unexpected MVT point commands");let mut ll=points.into_iter().map(|p|c.lonlat(p)).collect::<Result<Vec<_>>>()?;return Ok(if ll.len()==1{Point(ll.remove(0))}else{MultiPoint(ll)});}
 ensure!(typ==2||typ==3,"unsupported MVT geometry");
 let mut lines=Vec::new();let mut polygons:Vec<Vec<Vec<Vec<f64>>>>=Vec::new();
 while !c.rest.is_empty(){let n=c.take(1,Some(1))?;let mut pts=c.points(n,budget)?;let n=c.take(2,None)?;pts.extend(c.points(n,budget)?);
  if typ==3{ensure!((3..=10000).contains(&pts.len()),"invalid MVT ring length");c.take(7,Some(1))?;pts.push(pts[0]);let area:i64=pts.windows(2).map(|p|p[0][0]*p[1][1]-p[1][0]*p[0][1]).sum();ensure!(area!=0,"degenerate MVT ring");let ring=pts.into_iter().map(|p|c.lonlat(p)).collect::<Result<Vec<_>>>()?;if area>0{polygons.push(vec![ring]);}else{polygons.last_mut().context("MVT hole without exterior")?.push(ring);}}
  else{ensure!(pts.len()>=2,"invalid MVT line");lines.push(pts.into_iter().map(|p|c.lonlat(p)).collect::<Result<Vec<_>>>()?);}
 }
 if typ==2{ensure!(!lines.is_empty(),"empty MVT line");Ok(if lines.len()==1{LineString(lines.remove(0))}else{MultiLineString(lines)})}else{ensure!(!polygons.is_empty(),"empty MVT polygon");Ok(if polygons.len()==1{Polygon(polygons.remove(0))}else{MultiPolygon(polygons)})}
}
fn decode_layer(decoded:&MvtTile,spec:&MvtLayerSpec,t:Tile,include_id:bool)->Result<geojson::GeoJson>{
 let mut names=std::collections::BTreeSet::new();let mut selected=None;
 for layer in &decoded.layers{ensure!(valid_name(&layer.name)&&names.insert(layer.name.as_str()),"duplicate or invalid MVT layer");if layer.name==spec.name{selected=Some(layer);}}
 let mut features=Vec::new();let mut budget=MAX_VERTICES;let mut output_bytes=0usize;
 if let Some(layer)=selected{
 let extent=layer.extent.unwrap_or(4096);
 let mut keys=std::collections::BTreeSet::new();ensure!(layer.keys.iter().all(|k|valid_name(k)&&keys.insert(k)),"duplicate or invalid MVT key");
 for f in &layer.features{ensure!(f.tags.len()%2==0,"malformed MVT tags");let mut props=Map::new();let mut seen=std::collections::BTreeSet::new();
  for pair in f.tags.chunks_exact(2){let k=layer.keys.get(pair[0] as usize).context("invalid MVT key index")?;let v=layer.values.get(pair[1] as usize).context("invalid MVT value index")?;ensure!(seen.insert(pair[0]),"duplicate MVT feature key");if let Some(typ)=spec.fields.get(k){let value=scalar(v)?;ensure!(scalar_type(&value)==Some(typ.as_str()),"MVT property type mismatch");output_bytes+=k.len()+value.as_str().map_or(24,str::len)+16;props.insert(k.clone(),value);}}
  let before=budget;let g=geometry(f,extent,t,&mut budget)?;output_bytes+=(before-budget)*64+96;ensure!(output_bytes<=MAX_OUTPUT,"vector MBTiles decoded budget exceeded");
  if spec.filter.as_ref().is_none_or(|f|accepts(f,&props)){features.push(geojson::Feature{geometry:Some(geojson::Geometry::new(g)),properties:Some(props),id:if include_id{f.id.map(|v|geojson::feature::Id::Number(v.into()))}else{None},..Default::default()});}
 }
 }
 Ok(geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{features,bbox:None,foreign_members:None}))
}

/// A parsed immutable MVT tile. Parse once, decode multiple selected layers
/// with explicit scalar schemas. Excluded attributes are never materialized.
pub struct MvtSourceTile{anchor:Tile,decoded:MvtTile}
impl MvtSourceTile{
    pub fn from_bytes(anchor:Tile,bytes:&[u8])->Result<Self>{Self::parse(anchor,bytes,true)}
    fn parse(anchor:Tile,bytes:&[u8],allow_empty:bool)->Result<Self>{
        ensure!(Tile::new(anchor.z,anchor.x,anchor.y)?==anchor,"MVT expects an ordinary XYZ ancestor");
        let pbf=uncompressed(bytes,allow_empty)?;preflight(&pbf)?;
        let decoded=MvtTile::decode(pbf.as_slice()).context("invalid MVT Tile message")?;
        let mut names=BTreeSet::new();
        ensure!(decoded.layers.iter().all(|layer|valid_name(&layer.name)&&names.insert(layer.name.as_str())),"duplicate or invalid MVT layer");
        Ok(Self{anchor,decoded})
    }
    pub fn anchor(&self)->Tile{self.anchor}
    pub fn validate_target(&self,target:Tile)->Result<()>{ensure_descendant(self.anchor,target)}
    pub fn decode_layer(&self,spec:&MvtLayerSpec)->Result<geojson::GeoJson>{
        spec.validate()?;decode_layer(&self.decoded,spec,self.anchor,true)
    }
}
/// Legacy MBTiles retains its existing nonempty BLOB and absent feature-ID
/// behavior, while both paths use the same bounded native decoder.
pub fn decode_legacy_mbtiles(bytes:&[u8],anchor:Tile,spec:&MvtLayerSpec)->Result<geojson::GeoJson>{
    spec.validate()?;
    let t=MvtSourceTile::parse(anchor,bytes,false)?;
    decode_layer(&t.decoded,spec,anchor,false)
}
pub fn ancestor_tile(target:Tile,anchor_zoom:u8)->Result<Tile>{
    ensure!(Tile::new(target.z,target.x,target.y)?==target&&anchor_zoom<=target.z,"invalid MVT target or ancestor zoom");
    let shift=target.z-anchor_zoom;
    Tile::new(anchor_zoom,target.x>>shift,target.y>>shift)
}
pub fn ensure_descendant(anchor:Tile,target:Tile)->Result<()>{
    ensure!(ancestor_tile(target,anchor.z)?==anchor,"MVT target is outside the encoded ancestor");
    Ok(())
}
/// Exact standard file-cache bytes written by Tegola v0.21.2. The aggregate
/// cache key has empty LayerName: basepath/map/z/x/y, without an extension.
/// A missing key is not an empty tile. No HTTP, process, SQL, or network.
pub struct TegolaCacheTile{pub anchor:Tile,pub bytes:Vec<u8>}
impl TegolaCacheTile{
    pub fn read(root:&Path,map:&str,target:Tile,anchor_zoom:u8)->Result<Option<Self>>{
        let anchor=ancestor_tile(target,anchor_zoom)?;
        ensure!(!map.is_empty()&&map.len()<=128&&map.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-')),"invalid Tegola map key");
        let root=root.canonicalize().context("Tegola cache root unavailable")?;
        ensure!(root.is_dir(),"Tegola cache root must be a directory");
        let components=[map.to_owned(),anchor.z.to_string(),anchor.x.to_string(),anchor.y.to_string()];
        let path=match cache_path(&root,&components)?{Some(path)=>path,None=>return Ok(None)};
        let before=fs::symlink_metadata(&path)?;
        ensure!(before.is_file()&&before.len()>0&&before.len()<=MAX_COMPRESSED_BYTES as u64,"Tegola cache tile exceeds byte limit");
        let mut file=fs::File::open(&path)?;
        ensure!(same_file(&before,&file.metadata()?),"Tegola cache tile changed during open");
        let mut bytes=Vec::with_capacity(before.len() as usize);
        (&mut file).take(MAX_COMPRESSED_BYTES as u64+1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64==before.len()&&same_file(&before,&file.metadata()?),"Tegola cache tile changed during read");
        let after=cache_path(&root,&components)?.context("Tegola cache tile replaced during read")?;
        ensure!(path==after&&same_file(&before,&fs::symlink_metadata(&after)?),"Tegola cache tile replaced during read");
        Ok(Some(Self{anchor,bytes}))
    }
    pub fn decode(&self)->Result<MvtSourceTile>{MvtSourceTile::from_bytes(self.anchor,&self.bytes)}
}
fn cache_path(root:&Path,components:&[String;4])->Result<Option<PathBuf>>{
    let mut path=root.to_path_buf();
    for (i,c) in components.iter().enumerate(){
        path.push(c);
        match fs::symlink_metadata(&path){
            Ok(m)=>ensure!(!m.file_type().is_symlink()&&if i+1==components.len(){m.is_file()}else{m.is_dir()},"Tegola cache path is not a regular file/directory"),
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
            Err(e)=>return Err(e.into())
        }
    }
    ensure!(path.canonicalize()?==path,"Tegola cache path changed");
    Ok(Some(path))
}
fn same_file(a:&fs::Metadata,b:&fs::Metadata)->bool{
    if !a.is_file()||!b.is_file()||a.len()!=b.len(){return false;}
    match (a.modified(),b.modified()){(Ok(x),Ok(y)) if x==y=>(),_=>return false}
    #[cfg(unix)] {use std::os::unix::fs::MetadataExt;if a.dev()!=b.dev()||a.ino()!=b.ino(){return false;}}
    true
}
