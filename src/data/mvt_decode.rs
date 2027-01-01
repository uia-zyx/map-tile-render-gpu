//! Bounded native MVT 2.1 decoder shared by MBTiles and Tegola cache readers.
//! Coordinates remain in the original encoded XYZ ancestor. This is a
//! quantized/clipped vector format, not a lossless native geometry archive.
use anyhow::{bail,ensure,Context,Result};
use crate::{catalog::FilterExpr,tile::Tile};
use geozero::mvt::{Message,Tile as MvtTile,tile};
use serde::{Deserialize,Serialize};
use serde_json::{Map,Value};
use std::{collections::{BTreeMap,BTreeSet},io::Read,path::{Path,PathBuf},fs};
// Wire admission is independent of the native decoded GeoJSON/scene budgets.
pub const MAX_COMPRESSED_BYTES:usize=16*1024*1024;
pub const MAX_EXPANDED_BYTES:usize=32*1024*1024;
pub const MAX_WIRE_FEATURES:usize=100_000;
pub const MAX_WIRE_COMMANDS:usize=3_000_000;
pub const MAX_WIRE_TAGS:usize=2_000_000;
const MAX_BLOB:usize=MAX_COMPRESSED_BYTES;
const MAX_OUTPUT:usize=8*1024*1024;
pub const MAX_PROJECT_DECODED_BYTES:usize=32*1024*1024;
/// Dense native decode consumes one estimated aggregate slot only once a
/// generation-authorized single layer exceeds the original 8 MiB allowance.
/// Four slots bound concurrent extra dense admissions to 128 MiB of the
/// existing estimate; this is not a measurement of allocator RSS.
#[derive(Debug)]
pub struct ProjectDecodeReservation{_permit:tokio::sync::OwnedSemaphorePermit}
static DENSE_DECODE_SLOTS:std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>>=std::sync::OnceLock::new();
pub(crate) type DecodeReservation=Option<std::sync::Arc<ProjectDecodeReservation>>;
pub(crate) fn reserve_dense(allowance:usize,estimate:usize,reservation:&mut DecodeReservation)->Result<()>{
 if allowance>MAX_OUTPUT&&estimate>MAX_OUTPUT&&reservation.is_none(){
  let permit=DENSE_DECODE_SLOTS.get_or_init(||std::sync::Arc::new(tokio::sync::Semaphore::new(4))).clone().try_acquire_owned().context("Tegola dense decode admission busy")?;
  *reservation=Some(std::sync::Arc::new(ProjectDecodeReservation{_permit:permit}));
 }Ok(())
}
fn charge(total:&mut usize,cost:usize,limit:usize,allowance:usize,error:&'static str,reservation:&mut DecodeReservation)->Result<()>{
 *total=total.checked_add(cost).context("MVT decoded budget overflow")?;ensure!(*total<=limit,error);reserve_dense(allowance,*total,reservation)
}
const MAX_VERTICES:usize=250_000;
const MAX_FEATURES:usize=20_000;
/// Reserved, generation-derived logical-leaf membership; never an arbitrary
/// database field or source identity. Raw MVT stays standard scalar data.
pub const MEMBER_FIELD:&str="__rms_members";
/// Explicit attested managed 2D Point coordinate transport, one standard MVT scalar.
pub const NATIVE_POINT_COORDINATE_FIELD:&str="__rms_point_coordinates";
pub const NATIVE_POINT_COORDINATE_ENCODING:&str="rmspt1";
pub const MAX_MEMBERS:usize=32;
pub fn membership_token(filter:&Option<FilterExpr>)->Result<String>{
    use sha2::{Digest,Sha256};
    let value=serde_json::to_value(filter)?;
    let canonical=serde_json::to_string(&value)?.replace('\u{2028}',"\\u2028").replace('\u{2029}',"\\u2029");
    Ok(format!("m_{}",Sha256::digest(canonical.as_bytes())[..12].iter().map(|b|format!("{b:02x}")).collect::<String>()))
}
fn valid_member_token(v:&str)->bool{v.strip_prefix("m_").is_some_and(|s|s.len()==24&&s.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')))}
pub fn parse_membership<'a>(value:&'a Value,allowed:&BTreeSet<String>)->Result<Vec<&'a str>>{
    let text=value.as_str().context("missing scalar MVT source membership")?;
    ensure!((2..=MAX_MEMBERS).contains(&allowed.len())&&text.len()<=1+MAX_MEMBERS*27,"invalid MVT membership budget");
    let inner=text.strip_prefix('|').and_then(|v|v.strip_suffix('|')).context("invalid MVT membership delimiters")?;
    let tokens=inner.split('|').collect::<Vec<_>>();
    ensure!(!tokens.is_empty()&&tokens.len()<=allowed.len()&&tokens.iter().all(|v|valid_member_token(v)&&allowed.contains(*v))&&tokens.windows(2).all(|p|p[0]<p[1]),"invalid, unknown or duplicate MVT membership token");
    Ok(tokens)
}
pub fn select_membership_json(json:&geojson::GeoJson,member:&str,allowed:&BTreeSet<String>)->Result<geojson::GeoJson>{
    ensure!(allowed.contains(member),"unknown requested MVT source membership");
    let geojson::GeoJson::FeatureCollection(fc)=json else{bail!("expected MVT feature collection")};
    let mut features=Vec::new();for feature in &fc.features{
        let props=feature.properties.as_ref().context("missing MVT membership properties")?;
        if parse_membership(props.get(MEMBER_FIELD).context("missing MVT membership field")?,allowed)?.contains(&member){
            let mut selected=feature.clone();selected.properties.as_mut().expect("validated properties").remove(MEMBER_FIELD);features.push(selected);
        }
    }
    Ok(geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features,foreign_members:None}))
}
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
fn membership_projected(f:&FilterExpr,fields:&BTreeMap<String,String>)->bool{
    use FilterExpr::*;match f{
        And{children}|Or{children}=>children.iter().all(|c|membership_projected(c,fields)),
        Eq{column,..}|Ne{column,..}|IsNull{column}|IsNotNull{column}=>fields.contains_key(column),
        Lt{column,..}|Lte{column,..}|Gt{column,..}|Gte{column,..}=>fields.get(column).is_some_and(|v|v=="Number"),
    }
}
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
 ensure!((allow_empty||!blob.is_empty())&&blob.len()<=if blob.starts_with(&[0x1f,0x8b]){MAX_BLOB}else{MAX_EXPANDED_BYTES},"invalid vector tile size");
 if blob.starts_with(&[0x1f,0x8b]){
   // bufread single-member decoder exposes any trailing bytes.
   let mut z=flate2::bufread::GzDecoder::new(blob);let mut out=Vec::new();
   z.by_ref().take(MAX_EXPANDED_BYTES as u64+1).read_to_end(&mut out)?;
   ensure!(out.len()<=MAX_EXPANDED_BYTES,"MVT expanded bytes budget exceeded");
   ensure!((allow_empty||!out.is_empty())&&z.get_ref().is_empty(),"gzip tile exceeds budget or has trailing data");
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

/// Group shard transport is a bounded framing contract, not a second tile
/// codec. The same strict project validator is applied after exact assembly.
pub(crate) const MAX_GROUP_BUNDLE_BYTES:usize=MAX_COMPRESSED_BYTES+16*1024;
#[derive(Clone,Debug,Deserialize,PartialEq,Eq)]
pub(crate) struct GroupReceipt{pub group:String,pub bytes:usize,pub sha256:String}
pub(crate) struct GroupBundle{pub raw_sha:String,pub shards:Vec<(String,Vec<u8>)>,pub encoded:Vec<u8>}
fn valid_group_name(s:&str)->bool{s.strip_prefix("l_").is_some_and(|v|!v.is_empty()&&s.len()<=128&&v.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')))}
fn group_sha(bytes:&[u8])->String{use sha2::{Sha256,Digest};Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect()}
pub(crate) fn group_receipts(shards:&[(String,Vec<u8>)])->Vec<GroupReceipt>{shards.iter().map(|(group,bytes)|GroupReceipt{group:group.clone(),bytes:bytes.len(),sha256:group_sha(bytes)}).collect()}
pub(crate) fn assemble_group_shards(shards:&[(String,Vec<u8>)])->Result<(String,Vec<u8>)>{
    ensure!((1..=24).contains(&shards.len()),"invalid group shard count");
    let mut raw=Vec::new();let mut seen=BTreeSet::new();let mut compressed=0usize;
    for (name,bytes) in shards{
        ensure!(valid_group_name(name)&&seen.insert(name)&&bytes.starts_with(&[0x1f,0x8b]),"invalid group shard");
        compressed=compressed.checked_add(bytes.len()).context("group compressed budget overflow")?;
        ensure!(compressed<=MAX_COMPRESSED_BYTES,"group compressed budget exceeded");
        let body=uncompressed(bytes,true)?;
        if !body.is_empty(){
            let mut cursor=body.as_slice();let (f,w,mut layer,_)=frame(&mut cursor)?;
            ensure!(f==3&&w==2&&cursor.is_empty(),"group shard contains multiple or invalid top-level frames");
            let mut found=false;
            while !layer.is_empty(){let(f,w,data,_)=frame(&mut layer)?;if f==1{
                ensure!(!found&&w==2&&data==name.as_bytes(),"group shard source layer identity differs");
                found=true;
            }}
            ensure!(found,"group shard missing source layer name");
        }
        ensure!(raw.len().saturating_add(body.len())<=MAX_EXPANDED_BYTES,"group expanded budget exceeded");
        raw.extend_from_slice(&body);
    }
    let digest=group_sha(&raw);
    // A verified, bounded single layer is already a complete MVT gzip
    // stream. Preserve its exact bytes rather than re-compressing every
    // ready cache hit. Multiple layers still need one gzip member.
    if shards.len()==1{return Ok((digest,shards[0].1.clone()));}
    let encode=|level|{
        use std::io::Write;
        let mut encoder=flate2::write::GzEncoder::new(Vec::new(),level);
        encoder.write_all(&raw)?;encoder.finish()
    };
    let mut encoded=encode(flate2::Compression::fast())?;
    // Keep the existing transport ceiling and accept every bundle formerly
    // fitting at the default level, including dense near-limit tiles.
    if encoded.len()>MAX_COMPRESSED_BYTES{encoded=encode(flate2::Compression::default())?;}
    ensure!(encoded.len()<=MAX_COMPRESSED_BYTES,"assembled group compressed budget exceeded");
    Ok((digest,encoded))
}

#[cfg(test)]
#[test]
fn ready_group_assembly_reuses_single_verified_gzip_and_preserves_layer_frames()->Result<()>{
    use std::io::Write;
    let shard=|name:&str|->Result<(Vec<u8>,Vec<u8>)>{
        // One valid tile layer frame, MVT version 2 and extent 4096.
        let mut layer=vec![0x0a,name.len() as u8];layer.extend_from_slice(name.as_bytes());
        layer.extend_from_slice(&[0x78,2,0x28,0x80,0x20]);
        let mut raw=vec![0x1a,layer.len() as u8];raw.extend(layer);
        let mut encoder=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::best());
        encoder.write_all(&raw)?;Ok((raw,encoder.finish()?))
    };
    let (a,ga)=shard("l_a")?;let (b,gb)=shard("l_b")?;
    let (digest,encoded)=assemble_group_shards(&[("l_a".into(),ga.clone())])?;
    assert_eq!(encoded,ga);assert_eq!(digest,group_sha(&a));
    let (digest,encoded)=assemble_group_shards(&[("l_a".into(),ga.clone()),("l_b".into(),gb)])?;
    let raw=[a,b].concat();
    assert_eq!(uncompressed(&encoded,true)?,raw);assert_eq!(digest,group_sha(&raw));
    assert!(assemble_group_shards(&[("l_b".into(),ga.clone())]).is_err());
    let mut trailing=ga;trailing.push(0);
    assert!(assemble_group_shards(&[("l_a".into(),trailing)]).is_err());
    Ok(())
}
pub(crate) fn parse_group_bundle(bytes:&[u8])->Result<GroupBundle>{
    ensure!(bytes.len()>=39&&bytes.len()<=MAX_GROUP_BUNDLE_BYTES&&bytes[..5]==*b"RMSG1","invalid group bundle header");
    let expected=bytes[5..37].iter().map(|b|format!("{b:02x}")).collect::<String>();
    let count=u16::from_be_bytes(bytes[37..39].try_into().unwrap())as usize;let mut rest=&bytes[39..];
    ensure!((1..=24).contains(&count),"invalid group shard count");let mut shards=Vec::with_capacity(count);
    for _ in 0..count{
        ensure!(rest.len()>=2,"truncated group name");let n=u16::from_be_bytes(rest[..2].try_into().unwrap())as usize;rest=&rest[2..];
        ensure!(n>0&&n<=128&&rest.len()>=n+4,"invalid group name length");
        let name=std::str::from_utf8(&rest[..n])?.to_owned();rest=&rest[n..];
        let size=u32::from_be_bytes(rest[..4].try_into().unwrap())as usize;rest=&rest[4..];
        ensure!(size>0&&size<=MAX_COMPRESSED_BYTES&&rest.len()>=size,"invalid group byte length");
        shards.push((name,rest[..size].to_vec()));rest=&rest[size..];
    }
    ensure!(rest.is_empty(),"group bundle trailing bytes");
    let (raw_sha,encoded)=assemble_group_shards(&shards)?;
    ensure!(raw_sha==expected,"group bundle aggregate identity mismatch");
    Ok(GroupBundle{raw_sha,shards,encoded})
}
fn preflight(mut b:&[u8],strict_project:bool)->Result<()> {
 let mut layer_count=0;let mut top_count=0;let mut total_features=0;let mut total_values=0;let mut total_commands=0;let mut total_tags=0;
 while !b.is_empty(){let(f,w,mut l,_)=frame(&mut b)?;top_count+=1;ensure!(top_count<=128,"excessive tile fields");if f!=3{ensure!(!strict_project,"unexpected MVT project tile field");continue;}ensure!(w==2&&layer_count<64,"invalid MVT layer framing");layer_count+=1;let(mut name,mut version,mut extent,mut keys)=(false,false,false,0);
  while !l.is_empty(){let(f,w,mut v,n)=frame(&mut l)?;match f{
   1=>{ensure!(!name&&w==2&&v.len()<=128,"invalid MVT layer name");name=true;},
   15=>{ensure!(!version&&w==0&&n==2,"unsupported MVT version");version=true;},
   5=>{ensure!(!extent&&w==0&&(1..=16384).contains(&n),"invalid MVT extent");extent=true;},
   3=>{keys+=1;ensure!(w==2&&keys<=512&&v.len()<=128,"excessive MVT keys");},
   4=>{total_values+=1;ensure!(w==2&&total_values<=MAX_WIRE_FEATURES,"excessive MVT values");let(mut cnt,mut last)=(0,0);while !v.is_empty(){let(k,t,d,n)=frame(&mut v)?;cnt+=1;last=k;ensure!(cnt==1&&match k{1=>t==2&&d.len()<=2048,2=>t==5,3=>t==1,4..=6=>t==0,7=>t==0&&n<=1,_=>false},"invalid MVT scalar");}ensure!(cnt==1&&last>0,"invalid MVT scalar");},
   2=>{total_features+=1;ensure!(w==2&&total_features<=MAX_WIRE_FEATURES,"excessive MVT features");let(mut typ,mut geom,mut tags,mut id,mut cnt)=(false,false,false,false,0);while !v.is_empty(){let(k,t,mut d,n)=frame(&mut v)?;cnt+=1;ensure!(cnt<=16,"excessive MVT feature fields");match k{
    1=>{ensure!(!id&&t==0,"invalid MVT ID");id=true;},
    3=>{ensure!(!typ&&t==0&&(1..=3).contains(&n),"invalid MVT geometry kind");typ=true;},
    2|4=>{let flag=if k==2{&mut tags}else{&mut geom};ensure!(!*flag&&t==2,"invalid MVT packed array");*flag=true;let mut count=0;while !d.is_empty(){ensure!(varint(&mut d)?<=u32::MAX as u64,"MVT parameter exceeds u32");count+=1;}
      if k==2{total_tags+=count;ensure!(count<=1024&&total_tags<=MAX_WIRE_TAGS,"excessive MVT tags");}else{total_commands+=count;ensure!(total_commands<=MAX_WIRE_COMMANDS,"excessive MVT geometry commands");}},
    _=>{ensure!(!strict_project,"unexpected MVT project feature field");}
   }}ensure!(typ&&geom,"missing MVT geometry");},
   _=>{ensure!(!strict_project,"unexpected MVT project layer field");}
  }}ensure!(name&&version,"missing MVT name/version");
 }Ok(())
}
#[cfg(test)]
#[test]
fn dense_wire_frame_exceeds_legacy_caps_but_preserves_new_hard_bounds()->Result<()>{
    use std::io::Write;
    let count=38_886usize;
    let mut state=0x9e3779b97f4a7c15u64;
    let mut values=Vec::with_capacity(count);
    let mut features=Vec::with_capacity(count);
    for i in 0..count{
        let text=(0..370).map(|_|{state^=state<<13;state^=state>>7;state^=state<<17;
            (b'a'+(state%26) as u8) as char}).collect::<String>();
        values.push(tile::Value{string_value:Some(text),..Default::default()});
        features.push(tile::Feature{id:None,tags:vec![0,i as u32],r#type:Some(1),geometry:vec![9,0,0]});
    }
    let raw=MvtTile{layers:vec![tile::Layer{name:"l_aa".into(),version:2,extent:Some(4096),features,keys:vec!["name".into()],values}]}.encode_to_vec();
    let mut encoder=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());
    encoder.write_all(&raw)?;
    let bytes=encoder.finish()?;
    assert!(bytes.len()>2*1024*1024&&bytes.len()<MAX_COMPRESSED_BYTES);
    assert!(raw.len()>8*1024*1024&&raw.len()<MAX_EXPANDED_BYTES);
    let decoded=uncompressed(&bytes,false)?;
    assert_eq!(decoded,raw);preflight(&decoded,true)?;
    let parsed=MvtTile::decode(decoded.as_slice())?;
    assert_eq!(parsed.layers[0].features.len(),count);
    let mut excessive=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());
    for _ in 0..33 {excessive.write_all(&vec![0;1024*1024])?;}
    assert_eq!(uncompressed(&excessive.finish()?,true).unwrap_err().to_string(),"MVT expanded bytes budget exceeded");
    println!("TEGOLA_DENSE_WIRE_PASS compressed={} expanded={} features={}",bytes.len(),raw.len(),count);
    Ok(())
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
fn decode_layer(decoded:&MvtTile,spec:&MvtLayerSpec,t:Tile,include_id:bool,authorized_aliases:bool,limit:usize,allowance:usize,error:&'static str,reservation:&mut DecodeReservation)->Result<(geojson::GeoJson,usize)>{
 let mut names=std::collections::BTreeSet::new();let mut selected=None;
 for layer in &decoded.layers{ensure!(valid_name(&layer.name)&&names.insert(layer.name.as_str()),"duplicate or invalid MVT layer");if layer.name==spec.name{selected=Some(layer);}}
 let mut features=Vec::new();let mut budget=MAX_VERTICES;let mut output_bytes=0usize;
 if let Some(layer)=selected{
 let extent=layer.extent.unwrap_or(4096);
 // MVT 2.1 requires unique feature tag key indices, while layer
 // dictionary strings SHOULD be unique. PostGIS parallel ST_AsMVT can
 // emit equivalent dictionaries under different indices. Only an exact
 // generation-authorized project schema may accept those name aliases.
 // Legacy MBTiles/raw SDK preserve their existing strict dictionary rule.
 let mut keys=std::collections::BTreeSet::new();ensure!(layer.keys.iter().all(|k|valid_name(k)&&
     if authorized_aliases{spec.fields.contains_key(k)}else{keys.insert(k)}),"duplicate or invalid MVT key");
 for f in &layer.features{ensure!(f.tags.len()%2==0,"malformed MVT tags");let mut props=Map::new();let mut seen=std::collections::BTreeSet::new();
  for pair in f.tags.chunks_exact(2){let k=layer.keys.get(pair[0] as usize).context("invalid MVT key index")?;let v=layer.values.get(pair[1] as usize).context("invalid MVT value index")?;ensure!(seen.insert(k.as_str()),"duplicate MVT feature key");if let Some(typ)=spec.fields.get(k){let value=scalar(v)?;ensure!(scalar_type(&value)==Some(typ.as_str()),"MVT property type mismatch");charge(&mut output_bytes,k.len()+value.as_str().map_or(24,str::len)+16,limit,allowance,error,reservation)?;props.insert(k.clone(),value);}}
  charge(&mut output_bytes,96,limit,allowance,error,reservation)?;
  // Bound allocation before geometry decoding, not after retaining a full
  // feature. Keep the independent 250k source vertex cap unchanged.
  let available=(limit-output_bytes)/64;let local=budget.min(available);
  // When entering a feature could exceed the old layer allowance reserve
  // the dense slot first, using a conservative command-array upper bound.
  let possible=local.min(f.geometry.len()/2);
  reserve_dense(allowance,output_bytes.saturating_add(possible*64),reservation)?;
  let mut remaining=local;let g=geometry(f,extent,t,&mut remaining).map_err(|e|if available<budget&&e.to_string()=="MVT vertex budget exceeded"{anyhow::anyhow!(error)}else{e})?;
  let used=local-remaining;budget-=used;charge(&mut output_bytes,used*64,limit,allowance,error,reservation)?;
  if spec.filter.as_ref().is_none_or(|f|accepts(f,&props)){features.push(geojson::Feature{geometry:Some(geojson::Geometry::new(g)),properties:Some(props),id:if include_id{f.id.map(|v|geojson::feature::Id::Number(v.into()))}else{None},..Default::default()});}
 }
 }
 Ok((geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{features,bbox:None,foreign_members:None}),output_bytes))
}

/// A parsed immutable MVT tile. Parse once, decode multiple selected layers
/// with explicit scalar schemas. Excluded attributes are never materialized.
pub struct MvtSourceTile{anchor:Tile,decoded:MvtTile}
impl MvtSourceTile{
    pub fn from_bytes(anchor:Tile,bytes:&[u8])->Result<Self>{Self::parse(anchor,bytes,true,false)}
    fn parse(anchor:Tile,bytes:&[u8],allow_empty:bool,strict_project:bool)->Result<Self>{
        ensure!(Tile::new(anchor.z,anchor.x,anchor.y)?==anchor,"MVT expects an ordinary XYZ ancestor");
        let pbf=uncompressed(bytes,allow_empty)?;preflight(&pbf,strict_project)?;
        let decoded=MvtTile::decode(pbf.as_slice()).context("invalid MVT Tile message")?;
        let mut names=BTreeSet::new();
        ensure!(decoded.layers.iter().all(|layer|valid_name(&layer.name)&&names.insert(layer.name.as_str())),"duplicate or invalid MVT layer");
        Ok(Self{anchor,decoded})
    }
    pub fn anchor(&self)->Tile{self.anchor}
    pub fn validate_target(&self,target:Tile)->Result<()>{ensure_descendant(self.anchor,target)}
    pub fn decode_layer(&self,spec:&MvtLayerSpec)->Result<geojson::GeoJson>{
        spec.validate()?;Ok(decode_layer(&self.decoded,spec,self.anchor,true,false,MAX_OUTPUT,MAX_OUTPUT,"vector MBTiles decoded budget exceeded",&mut None)?.0)
    }
}
/// Legacy MBTiles retains its existing nonempty BLOB and absent feature-ID
/// behavior, while both paths use the same bounded native decoder.
pub fn decode_legacy_mbtiles(bytes:&[u8],anchor:Tile,spec:&MvtLayerSpec)->Result<geojson::GeoJson>{
    spec.validate()?;
    let t=MvtSourceTile::parse(anchor,bytes,false,false)?;
    Ok(decode_layer(&t.decoded,spec,anchor,false,false,MAX_OUTPUT,MAX_OUTPUT,"vector MBTiles decoded budget exceeded",&mut None)?.0)
}

/// Produce a portable, standard gzip MVT payload from an already verified
/// project tile. Exact point and measured-line source groups have ordinary
/// quantized geometry plus native transport-only properties. The latter must
/// not leave the private native cache. Remove both key and unused value
/// entries, preserving all other typed properties and geometry commands.
pub fn portable_cache_mvt(bytes:&[u8])->Result<Vec<u8>>{
    let raw=uncompressed(bytes,true)?;
    if raw.is_empty(){return Ok(Vec::new())}
    preflight(&raw,true)?;
    let mut tile=MvtTile::decode(raw.as_slice()).context("invalid portable MVT")?;
    let mut changed=false;
    for layer in &mut tile.layers{
        if !layer.keys.iter().any(|k|matches!(k.as_str(),NATIVE_MEASURE_FIELD|NATIVE_POINT_COORDINATE_FIELD)){continue;}
        changed=true;
        let old_keys=std::mem::take(&mut layer.keys);
        let old_values=std::mem::take(&mut layer.values);
        let mut keys=vec![None;old_keys.len()];let mut values=vec![None;old_values.len()];
        for (i,key) in old_keys.into_iter().enumerate(){
            if !matches!(key.as_str(),NATIVE_MEASURE_FIELD|NATIVE_POINT_COORDINATE_FIELD){keys[i]=Some(u32::try_from(layer.keys.len())?);layer.keys.push(key);}
        }
        for feature in &mut layer.features{
            let old_tags=std::mem::take(&mut feature.tags);
            ensure!(old_tags.len()%2==0,"invalid portable MVT property pairs");
            feature.tags.reserve(old_tags.len());
            for tag in old_tags.chunks_exact(2){
                let key=keys.get(tag[0] as usize).context("invalid portable MVT key")?;
                let value=values.get_mut(tag[1] as usize).context("invalid portable MVT value")?;
                let Some(key)=key else{continue};
                let index=match *value{Some(index)=>index,None=>{
                    let index=u32::try_from(layer.values.len())?;layer.values.push(old_values[tag[1] as usize].clone());*value=Some(index);index
                }};
                feature.tags.extend([*key,index]);
            }
        }
    }
    if !changed&&bytes.starts_with(&[0x1f,0x8b]){return Ok(bytes.to_vec())}
    use std::io::Write;
    let mut encoder=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());
    if changed{let message=tile.encode_to_vec();ensure!(message.len()<=MAX_EXPANDED_BYTES,"portable MVT expanded budget");encoder.write_all(&message)?;}else{encoder.write_all(&raw)?;}
    let out=encoder.finish()?;ensure!(out.len()<=MAX_COMPRESSED_BYTES,"portable MVT compressed budget");Ok(out)
}

/// Request-local authorization for a standard MVT response from an immutable
/// managed generation which retains deleted logical sources. The declared
/// membership set is the authenticated cache contract; the bound set contains
/// only current saved leaves. Fields are current style/explicit policy fields.
#[derive(Clone)]
pub struct PublicMvtLayerSubset{
    pub fields:BTreeSet<String>,
    pub memberships:Option<(BTreeSet<String>,BTreeSet<String>)>,
}

/// Filter verified wire data, not reconstructed GeoJSON. Geometry commands,
/// IDs and scalar types are preserved. Rebuild dictionaries solely from the
/// retained property pairs so deleted rows, membership tokens and private
/// native transports cannot survive as unused dictionary entries.
pub fn public_cache_mvt_subset(bytes:&[u8],selected:&BTreeMap<String,PublicMvtLayerSubset>)->Result<Vec<u8>>{
    public_cache_mvt_subset_inner(bytes,selected,false)
}
/// Archived empty tiles are absent SQLite rows, not empty MVT BLOBs.
pub fn archive_cache_mvt_subset(bytes:&[u8],selected:&BTreeMap<String,PublicMvtLayerSubset>)->Result<Vec<u8>>{
    public_cache_mvt_subset_inner(bytes,selected,true)
}
fn public_cache_mvt_subset_inner(bytes:&[u8],selected:&BTreeMap<String,PublicMvtLayerSubset>,omit_empty:bool)->Result<Vec<u8>>{
    let raw=uncompressed(bytes,true)?;
    preflight(&raw,true)?;
    let mut tile=MvtTile::decode(raw.as_slice()).context("invalid public MVT subset")?;
    let mut names=BTreeSet::new();
    ensure!(tile.layers.iter().all(|l|valid_name(&l.name)&&names.insert(l.name.clone())),"duplicate or invalid public MVT layer");
    for profile in selected.values(){
        if let Some((declared,bound))=&profile.memberships{
            ensure!(!bound.is_empty()&&(2..=MAX_MEMBERS).contains(&declared.len())&&bound.is_subset(declared),"invalid public MVT membership subset");
        }
    }
    tile.layers.retain(|l|selected.contains_key(&l.name));
    for layer in &mut tile.layers{
        let profile=&selected[&layer.name];
        ensure!(!layer.keys.iter().any(|k|k==crate::data::postgis_wkb::ORIGINAL_WKB_FIELD),"private original geometry cannot be exposed as standard MVT");
        let old_keys=std::mem::take(&mut layer.keys);
        let old_values=std::mem::take(&mut layer.values);
        let mut keys=BTreeMap::<&str,u32>::new();
        let mut values=BTreeMap::<usize,u32>::new();
        let mut member_values=BTreeMap::<String,u32>::new();
        for mut feature in std::mem::take(&mut layer.features){
            ensure!(feature.tags.len()%2==0,"invalid public MVT property pairs");
            let mut seen=BTreeSet::new();
            let mut membership=None;
            for tag in feature.tags.chunks_exact(2){
                let key=old_keys.get(tag[0] as usize).context("invalid public MVT key")?.as_str();
                let value=old_values.get(tag[1] as usize).context("invalid public MVT value")?;
                ensure!(seen.insert(key),"duplicate public MVT feature key");
                if key==MEMBER_FIELD{
                    let (declared,bound)=profile.memberships.as_ref().context("unexpected public MVT membership")?;
                    let scalar=scalar(value)?;
                    let retained=parse_membership(&scalar,declared)?.into_iter().filter(|v|bound.contains(*v)).collect::<Vec<_>>();
                    membership=Some(if retained.is_empty(){String::new()}else{format!("|{}|",retained.join("|"))});
                }
            }
            if profile.memberships.is_some(){
                if membership.as_deref().context("missing public MVT membership")?.is_empty(){continue;}
            }
            let old_tags=std::mem::take(&mut feature.tags);
            feature.tags.reserve(old_tags.len());
            for tag in old_tags.chunks_exact(2){
                let key=old_keys[tag[0] as usize].as_str();
                let vi=tag[1] as usize;
                if key!=MEMBER_FIELD&&(!profile.fields.contains(key)||key.starts_with("__rms_")){continue;}
                let ki=if let Some(index)=keys.get(key){*index}else{
                    let index=u32::try_from(layer.keys.len())?;
                    layer.keys.push(key.to_owned());keys.insert(key,index);index
                };
                let index=if key==MEMBER_FIELD{
                    let text=membership.as_ref().context("missing retained MVT membership")?;
                    if let Some(index)=member_values.get(text){*index}else{
                        let index=u32::try_from(layer.values.len())?;
                        layer.values.push(tile::Value{string_value:Some(text.clone()),..Default::default()});
                        member_values.insert(text.clone(),index);index
                    }
                }else if let Some(index)=values.get(&vi){*index}else{
                    let index=u32::try_from(layer.values.len())?;
                    layer.values.push(old_values[vi].clone());values.insert(vi,index);index
                };
                feature.tags.extend([ki,index]);
            }
            layer.features.push(feature);
        }
    }
    if omit_empty{tile.layers.retain(|l|!l.features.is_empty());}
    let raw=tile.encode_to_vec();
    if omit_empty&&raw.is_empty(){return Ok(Vec::new())}
    ensure!(raw.len()<=MAX_EXPANDED_BYTES,"public MVT subset expanded budget");
    preflight(&raw,true)?;
    use std::io::Write;
    let mut encoder=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());
    encoder.write_all(&raw)?;
    let out=encoder.finish()?;
    ensure!(out.len()<=MAX_COMPRESSED_BYTES,"public MVT subset compressed budget");Ok(out)
}

#[cfg(test)]
#[test]
fn public_subset_compacts_deleted_members_groups_and_private_values(){
    let keep=format!("m_{}","a".repeat(24));let gone=format!("m_{}","b".repeat(24));
    let val=|v:&str|tile::Value{string_value:Some(v.into()),..Default::default()};
    let feature=|id,tags|tile::Feature{id:Some(id),tags,r#type:Some(tile::GeomType::Point as i32),geometry:vec![9,8,12]};
    let layers=vec![
        tile::Layer{version:2,name:"shared".into(),extent:Some(4096),
            keys:vec![MEMBER_FIELD.into(),"name".into(),"deleted_field".into(),NATIVE_POINT_COORDINATE_FIELD.into()],
            values:vec![val(&format!("|{keep}|{gone}|")),val(&format!("|{gone}|")),val("retained"),val("deleted row"),val("deleted field"),val("exact-private"),val("unused")],
            features:vec![feature(1,vec![0,0,1,2,2,4,3,5]),feature(2,vec![0,1,1,3])]},
        tile::Layer{version:2,name:"other".into(),extent:Some(4096),keys:vec!["name".into()],values:vec![val("removed group")],features:vec![feature(3,vec![0,0])]},
    ];
    let raw=MvtTile{layers}.encode_to_vec();
    let selected=BTreeMap::from([("shared".into(),PublicMvtLayerSubset{fields:BTreeSet::from(["name".into()]),memberships:Some((BTreeSet::from([keep.clone(),gone.clone()]),BTreeSet::from([keep.clone()])))})]);
    let filtered=public_cache_mvt_subset(&raw,&selected).unwrap();
    assert_eq!(archive_cache_mvt_subset(&raw,&selected).unwrap(),filtered);
    assert!(archive_cache_mvt_subset(&raw,&BTreeMap::new()).unwrap().is_empty());
    let result=MvtTile::decode(uncompressed(&filtered,false).unwrap().as_slice()).unwrap();
    assert_eq!(result.layers.len(),1);let l=&result.layers[0];assert_eq!(l.keys,[MEMBER_FIELD,"name"]);
    assert_eq!(l.values,vec![val(&format!("|{keep}|")),val("retained")]);
    assert_eq!(l.features,vec![feature(1,vec![0,0,1,1])]);assert_eq!(l.features[0].geometry,[9,8,12]);
    let group_only=BTreeMap::from([("other".into(),PublicMvtLayerSubset{fields:BTreeSet::from(["name".into()]),memberships:None})]);
    let result=MvtTile::decode(uncompressed(&public_cache_mvt_subset(&raw,&group_only).unwrap(),false).unwrap().as_slice()).unwrap();
    assert_eq!(result.layers.len(),1);assert_eq!(result.layers[0].name,"other");assert_eq!(result.layers[0].features[0].id,Some(3));
    let mut invalid=selected;invalid.get_mut("shared").unwrap().memberships.as_mut().unwrap().1.insert("unknown".into());
    assert!(public_cache_mvt_subset(&raw,&invalid).is_err());
}

#[cfg(test)]
#[test]
fn portable_cache_mvt_strips_transport_values_and_preserves_wire_geometry(){
    let original=tile::Feature{id:None,tags:vec![0,0,1,1,2,2,3,3],r#type:Some(tile::GeomType::Point as i32),geometry:vec![9,8,12]};
    let strval=|text:&str|tile::Value{string_value:Some(text.into()),..Default::default()};
    let raw=MvtTile{layers:vec![tile::Layer{version:2,name:"points".into(),features:vec![original.clone()],
        keys:vec![NATIVE_POINT_COORDINATE_FIELD.into(),"name".into(),NATIVE_MEASURE_FIELD.into(),"flag".into()],
        values:vec![strval("exact-private"),strval("visible-name"),strval("measure-private"),tile::Value{bool_value:Some(true),..Default::default()}],extent:Some(4096)}]}.encode_to_vec();
    let out=portable_cache_mvt(&raw).unwrap();
    let pbf=uncompressed(&out,false).unwrap();
    let result=MvtTile::decode(pbf.as_slice()).unwrap();
    let layer=&result.layers[0];assert_eq!(layer.keys,["name","flag"]);
    assert_eq!(layer.values.len(),2);assert_eq!(layer.values[0],strval("visible-name"));assert_eq!(layer.values[1].bool_value,Some(true));
    assert_eq!(layer.features[0].tags,[0,0,1,1]);assert_eq!(layer.features[0].geometry,original.geometry);
    assert_eq!(portable_cache_mvt(&out).unwrap(),out);
    let mut empty=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());use std::io::Write;empty.write_all(&[]).unwrap();assert!(portable_cache_mvt(&empty.finish().unwrap()).unwrap().is_empty());
}

/// Validated project-layer payloads, with no fields discarded from the
/// original encoded bytes. This contract is stricter than ordinary SDK or
/// legacy MBTiles decoding because the original raw bytes may be served to
/// MapLibre. It rejects hidden unknown fields, feature IDs, unused values
/// and unexpected layers/attributes before the producer publishes a key.
/// Authenticated generation-scoped ordered measure extension for standard
/// MVT line features. Original cumulative distance is in EPSG:3857 metres;
/// xy is the exact encoded 4096-extent coordinate sequence. Native decoder
/// rejects collapse/reordering rather than assigning ambiguous measures.
pub const NATIVE_MEASURE_FIELD:&str="__rms_line_measure";
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub struct NativeLineMeasure{
    id:String,part:u32,sequence:u32,total_m:f64,m:Vec<f64>,xy:Vec<[i32;2]>,
}
/// Complete-path phase is defined only for unsimplified measured lines.
/// Tangent labels use authenticated full total and global repeated index;
/// curved text, source-dependent simplification and arrows remain blocked.
pub fn validate_native_measured_style(style:&crate::geometry::Style)->Result<()>{
    use crate::labels::{LineLabelLayout,Placement};
    ensure!(!style.generalize&&style.label.as_ref().is_none_or(|l|l.line_layout==LineLabelLayout::Tangent&&matches!(l.placement,Placement::Auto|Placement::Line))&&(!style.road_attributes||style.road_options.as_ref().is_some_and(|o|o.arrows_min_zoom.is_none())),"measured native MVT requires unsimplified tangent line paint without curved labels or arrows");Ok(())
}
impl NativeLineMeasure{
    fn parse(raw:&str)->Result<Self>{
        use base64::{engine::general_purpose::STANDARD,Engine};
        let Some(encoded)=raw.strip_prefix("rmsm1:")else{
            // Explicit older diagnostic generation scalar, bounded by the
            // common strict MVT parser. New measured producer uses rmsm1.
            return Ok(serde_json::from_str(raw)?);
        };
        let b=STANDARD.decode(encoded).context("invalid native compact line measure base64")?;
        ensure!(STANDARD.encode(&b)==encoded&&b.len()>=34,"invalid native compact line measure header");
        let id=b[..16].iter().map(|v|format!("{v:02x}")).collect::<String>();
        let part=u32::from_be_bytes(b[16..20].try_into().unwrap());
        let sequence=u32::from_be_bytes(b[20..24].try_into().unwrap());
        let total_m=f64::from_be_bytes(b[24..32].try_into().unwrap());
        let count=u16::from_be_bytes(b[32..34].try_into().unwrap())as usize;
        ensure!((2..=96).contains(&count)&&b.len()==34+12*count,"invalid native compact line measure count");
        let mut m=Vec::with_capacity(count);let mut xy=Vec::with_capacity(count);
        for p in b[34..].chunks_exact(12){
            m.push(f64::from_be_bytes(p[..8].try_into().unwrap()));
            xy.push([i16::from_be_bytes(p[8..10].try_into().unwrap())as i32,i16::from_be_bytes(p[10..12].try_into().unwrap())as i32]);
        }
        Ok(Self{id,part,sequence,total_m,m,xy})
    }
    pub(crate) fn distances(&self)->&[f64]{&self.m}
    pub(crate) fn total(&self)->f64{self.total_m}
    pub(crate) fn stable_identity(&self)->(&str,u32){(&self.id,self.part)}
    pub(crate) fn first_is_source(&self)->bool{self.m[0]<=1e-8}
    pub(crate) fn last_is_source(&self)->bool{(self.total_m-self.m[self.m.len()-1]).abs()<=1e-8}
    fn validate(&self,anchor:Tile,geometry:&geojson::Geometry)->Result<()>{
        ensure!(self.id.len()==32&&self.id.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')),"invalid native line identity");
        ensure!(self.total_m.is_finite()&&self.total_m>0.&&self.total_m<=1e9,"invalid original line measure total");
        ensure!((2..=96).contains(&self.m.len())&&self.m.len()==self.xy.len()&&self.m.iter().all(|v|v.is_finite()&&*v>=0.&&*v<=self.total_m+1e-8)&&self.m.windows(2).all(|p|p[1]>p[0]),"invalid ordered native line measures");
        let geojson::Value::LineString(coords)=&geometry.value else{bail!("native measured line must be single ordered path")};
        ensure!(coords.len()==self.xy.len(),"native measured path vertex count differs");
        let n=(1u64<<anchor.z) as f64;
        for (xy,ll) in self.xy.iter().zip(coords){
            ensure!(xy.iter().all(|v|(-1024..=5120).contains(v)),"native measured xy outside configured buffer");
            let x=(anchor.x as f64+xy[0] as f64/4096.)/n;
            let y=(anchor.y as f64+xy[1] as f64/4096.)/n;
            ensure!(ll.len()==2&&(ll[0]-(x*360.-180.)).abs()<=1e-12&&(ll[1]-(std::f64::consts::PI*(1.-2.*y)).sinh().atan().to_degrees()).abs()<=1e-12,"native measured encoded vertex order differs");
        }
        let grid=crate::generalization::metres_per_px(anchor.z)/16.;
        for (xy,m) in self.xy.windows(2).zip(self.m.windows(2)){
            ensure!(xy[0]!=xy[1],"native measured path collapsed");
            let actual=((xy[1][0]-xy[0][0]) as f64).hypot((xy[1][1]-xy[0][1]) as f64)*grid;
            ensure!(((m[1]-m[0])-actual).abs()<=grid*1.5+1e-6,"native measured segment length differs from encoded geometry");
        }Ok(())
    }
}
pub struct ValidatedMvtLayer{
    pub(crate) anchor:Tile,pub(crate) spec:MvtLayerSpec,pub(crate) json:geojson::GeoJson,decoded_budget_bytes:usize,pub(crate) native_projection:Option<NativeMvtProjection>,pub(crate) line_measures:Option<Vec<NativeLineMeasure>>,encoded_extent:u32,pub(crate) members:Option<BTreeSet<String>>,pub(crate) original_ids:Option<Vec<[u8;16]>>,pub(crate) original_wkb_bytes:usize,decode_reservation:DecodeReservation,
}
impl ValidatedMvtLayer{
    pub fn anchor(&self)->Tile{self.anchor}
    pub fn name(&self)->&str{&self.spec.name}
    pub fn json(&self)->&geojson::GeoJson{&self.json}
    pub fn into_json(self)->geojson::GeoJson{self.json}
    pub fn membership_keys(&self)->Option<&BTreeSet<String>>{self.members.as_ref()}
    /// Programmatic SDK users select one authorized logical member before
    /// rendering; never paint the whole physical union as one thematic leaf.
    pub fn select_member(&self,member:&str)->Result<Self>{
        ensure!(self.line_measures.is_none(),"measured membership unsupported");
        let allowed=self.members.as_ref().context("MVT source has no logical memberships")?;
        let json=select_membership_json(&self.json,member,allowed)?;
        let mut spec=self.spec.clone();spec.fields.remove(MEMBER_FIELD);spec.filter=None;
        Ok(Self{anchor:self.anchor,spec,json,decoded_budget_bytes:self.decoded_budget_bytes,native_projection:self.native_projection.clone(),members:None,line_measures:None,encoded_extent:self.encoded_extent,original_ids:None,original_wkb_bytes:0,decode_reservation:self.decode_reservation.clone()})
    }
    pub fn into_native_parts(self)->(geojson::GeoJson,Option<Vec<NativeLineMeasure>>){(self.json,self.line_measures)}
}

/// Generation-private native source projection. Raw MVT stays scalar and
/// standard; only native rendering reconstructs selected original fields.
/// SQL NULL and absent source columns are not interchangeable.
#[derive(Clone,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub struct NativeMvtProjection{
    pub null_fields:BTreeSet<String>,
    pub missing_fields:BTreeSet<String>,
    pub tag_fields:BTreeSet<String>,
}
impl NativeMvtProjection{
    pub fn validate(&self,spec:&MvtLayerSpec)->Result<()>{
        ensure!(self.null_fields.len()+self.missing_fields.len()+self.tag_fields.len()<=128,"native MVT source projection exceeds budget");
        ensure!(self.null_fields.iter().all(|k|valid_name(k)&&!k.contains('.')&&k!="tags"&&spec.fields.contains_key(k)),"invalid native SQL NULL projection");
        ensure!(self.missing_fields.iter().all(|k|valid_name(k)&&!k.contains('.')&&k!="tags"&&!spec.fields.contains_key(k)),"invalid native absent column projection");
        ensure!(self.tag_fields.iter().all(|k|crate::sdk::native_tag_key(k)&&spec.fields.get(&format!("tags.{k}")).is_some_and(|t|t=="String")),"invalid native managed tag projection");
        ensure!(!spec.fields.contains_key("tags")&&spec.fields.keys().filter(|k|k.contains('.')).all(|k|k.strip_prefix("tags.").is_some_and(|tag|self.tag_fields.contains(tag))),"unsupported native nested property");
        Ok(())
    }
    pub fn supports(&self,spec:&MvtLayerSpec,style:&crate::geometry::Style)->Result<()>{
        self.validate(spec)?;
        let r=crate::sdk::mvt_native_requirements(style)?;
        ensure!(r.direct.iter().chain(&r.optional_direct).all(|k|spec.fields.contains_key(k)||self.missing_fields.contains(k)),"Tegola native source column unavailable; recompile source");
        ensure!(r.managed_tags.is_subset(&self.tag_fields),"Tegola native source tag unavailable; recompile source");
        Ok(())
    }
    fn restore(&self,spec:&MvtLayerSpec,json:&mut geojson::GeoJson,layer_base:usize,limit:usize,allowance:usize,error:&'static str,reservation:&mut DecodeReservation)->Result<usize>{
        self.validate(spec)?;
        let geojson::GeoJson::FeatureCollection(fc)=json else{bail!("native MVT expected feature collection")};
        let mut added=0usize;
        for feature in &mut fc.features{
            let props=feature.properties.as_mut().context("missing native MVT properties")?;
            for key in &self.null_fields{
                if !props.contains_key(key){charge(&mut added,key.len()+64,limit,MAX_OUTPUT,error,reservation)?;reserve_dense(allowance,layer_base+added,reservation)?;props.insert(key.clone(),Value::Null);}
            }
            // The managed import records an object of string valued OSM
            // tags. No alias is copied into the direct namespace. This
            // preserves road nested-first and historical conflict rejection.
            if !self.tag_fields.is_empty(){
                let mut tags=Map::new();
                for key in &self.tag_fields{
                    if let Some(value)=props.remove(&format!("tags.{key}")){
                        ensure!(value.is_string(),"native managed tag must be text");
                        charge(&mut added,key.len()+64,limit,MAX_OUTPUT,error,reservation)?;reserve_dense(allowance,layer_base+added,reservation)?;tags.insert(key.clone(),value);
                    }
                }
                charge(&mut added,64,limit,MAX_OUTPUT,error,reservation)?;reserve_dense(allowance,layer_base+added,reservation)?;props.insert("tags".into(),Value::Object(tags));
            }

        }Ok(added)
    }
}
pub struct ValidatedMvtTile{
    anchor:Tile,layers:Vec<ValidatedMvtLayer>,decoded_budget_bytes:usize,layer_allowance:usize,decode_reservation:DecodeReservation,
}
impl ValidatedMvtTile{
    pub fn anchor(&self)->Tile{self.anchor}
    pub fn layers(&self)->&[ValidatedMvtLayer]{&self.layers}
    pub fn into_layers(self)->Vec<ValidatedMvtLayer>{self.layers}
    pub fn decoded_budget_bytes(&self)->usize{self.decoded_budget_bytes}
    pub fn decode_reservation(&self)->Option<std::sync::Arc<ProjectDecodeReservation>>{self.decode_reservation.clone()}
    fn share_decode_reservation(&mut self){for layer in &mut self.layers{layer.decode_reservation=self.decode_reservation.clone();}}
    /// Reassemble authenticated, generation-authorized full source geometry
    /// before member predicates and nested native projections are evaluated.
    pub(crate) fn restore_original_geometries(&mut self,originals:&BTreeMap<String,(MvtGeometryKind,usize,Option<FilterExpr>)>)->Result<()> {
        ensure!(originals.keys().all(|n|self.layers.iter().any(|l|&l.spec.name==n)),"unknown original geometry group");
        for layer in &mut self.layers{
            let Some((kind,feature_limit,filter))=originals.get(&layer.spec.name) else{continue};
            ensure!(layer.encoded_extent==4096&&layer.spec.fields.get(crate::data::postgis_wkb::ORIGINAL_WKB_FIELD).is_some_and(|t|t=="String"),"invalid original geometry source schema");
            let layer_left=self.layer_allowance.checked_sub(layer.decoded_budget_bytes).context("original geometry layer admission exceeded")?;
            let total_left=MAX_PROJECT_DECODED_BYTES.checked_sub(self.decoded_budget_bytes).context("original geometry aggregate admission exceeded")?;
            let limit=layer.decoded_budget_bytes.checked_add(layer_left.min(total_left)).context("original geometry budget overflow")?;
            let geojson::GeoJson::FeatureCollection(fc)=&mut layer.json else{bail!("original geometry expected collection")};
            let rows=std::mem::take(&mut fc.features);
            let (json,added,ids,wkb_bytes)=crate::data::postgis_wkb::assemble_original_packets(layer.anchor,rows,layer.decoded_budget_bytes,limit,Some(*kind),*feature_limit,true,|estimate|reserve_dense(self.layer_allowance,estimate,&mut self.decode_reservation))?;
            if let Some(filter)=filter{
                let geojson::GeoJson::FeatureCollection(fc)=&json else{bail!("original geometry expected collection")};
                ensure!(fc.features.iter().all(|f|f.properties.as_ref().is_some_and(|p|accepts(filter,p))),"original geometry feature outside declared data predicate");
            }
            layer.json=json;layer.original_ids=Some(ids);layer.original_wkb_bytes=wkb_bytes;
            layer.spec.fields.remove(crate::data::postgis_wkb::ORIGINAL_WKB_FIELD);
            layer.spec.filter=filter.clone();
            layer.decoded_budget_bytes+=added;self.decoded_budget_bytes+=added;
        }self.share_decode_reservation();Ok(())
    }
    pub(crate) fn validate_memberships(&mut self,contracts:&BTreeMap<String,BTreeMap<String,Option<FilterExpr>>>)->Result<()> {
        self.validate_memberships_at_zoom(contracts,&BTreeMap::new())
    }
    pub(crate) fn validate_memberships_at_zoom(&mut self,contracts:&BTreeMap<String,BTreeMap<String,Option<FilterExpr>>>,visibility:&BTreeMap<String,BTreeMap<String,u32>>)->Result<()> {
        for layer in &mut self.layers{if let Some(contract)=contracts.get(&layer.spec.name){
            let allowed=contract.keys().cloned().collect::<BTreeSet<_>>();
            let geojson::GeoJson::FeatureCollection(fc)=&layer.json else{bail!("invalid membership feature collection")};
            for feature in &fc.features{
                let props=feature.properties.as_ref().context("missing membership properties")?;
                let tokens=parse_membership(props.get(MEMBER_FIELD).context("missing membership field")?,&allowed)?;
                for (member,filter) in contract{
                    let enabled=visibility.get(&layer.spec.name).and_then(|v|v.get(member)).is_none_or(|mask|mask&(1u32<<self.anchor.z)!=0);
                    if !enabled{ensure!(!tokens.contains(&member.as_str()),"MVT membership outside physical source visibility");}
                    let projected=filter.as_ref().is_none_or(|f|membership_projected(f,&layer.spec.fields));
                    if projected{let expected=enabled&&filter.as_ref().is_none_or(|f|accepts(f,props));ensure!(tokens.contains(&member.as_str())==expected,"MVT membership disagrees with projected predicate");}
                }
            }
            layer.members=Some(allowed);
        }else if let Some(schedule)=visibility.get(&layer.spec.name){
            let enabled=schedule.values().any(|mask|mask&(1u32<<self.anchor.z)!=0);
            let geojson::GeoJson::FeatureCollection(fc)=&layer.json else{bail!("invalid scheduled feature collection")};
            ensure!(enabled||fc.features.is_empty(),"MVT features outside physical source visibility");
        }}Ok(())
    }
    /// Reconstruct native original f64 WGS84 Point coordinates only for
    /// explicitly attested generation groups. The raw MVT still holds
    /// standard encoded quantized geometry for browser consumers.
    pub fn restore_exact_points(&mut self,exact_layers:&BTreeSet<String>)->Result<()>{
        ensure!(exact_layers.iter().all(|name|self.layers.iter().any(|l|&l.spec.name==name)),"unknown exact point source group");
        for layer in &mut self.layers{
            if !exact_layers.contains(&layer.spec.name){continue;}
            ensure!(layer.encoded_extent==4096&&layer.spec.fields.get(NATIVE_POINT_COORDINATE_FIELD).is_some_and(|t|t=="String")&&layer.line_measures.is_none(),"invalid native exact point source schema");
            let geojson::GeoJson::FeatureCollection(fc)=&mut layer.json else{bail!("native exact point expected collection")};
            for feature in &mut fc.features{
                let p=feature.properties.as_mut().context("missing exact point properties")?;
                let raw=p.remove(NATIVE_POINT_COORDINATE_FIELD).context("missing exact point coordinate scalar")?;
                let h=raw.as_str().and_then(|v|v.strip_prefix("rmspt1:")).context("invalid exact point scalar prefix")?;
                ensure!(h.len()==32&&h.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')),"invalid exact point scalar encoding");
                let native=[f64::from_bits(u64::from_str_radix(&h[..16],16)?),f64::from_bits(u64::from_str_radix(&h[16..],16)?)];
                ensure!(native[0].is_finite()&&native[1].is_finite()&&native[0].abs()<=180.&&native[1].abs()<=85.0511287798066,"invalid exact point coordinate range");
                let geom=feature.geometry.as_mut().context("missing exact point geometry")?;
                let geojson::Value::Point(quant)=&geom.value else{bail!("exact native point profile rejects MultiPoint")};
                let a=layer.anchor.pixel(crate::tile::project(&native)?);let b=layer.anchor.pixel(crate::tile::project(quant)?);
                let half_grid=256./4096./2.+0.0001;
                ensure!(a.into_iter().zip(b).all(|(x,y)|(x-y).abs()<=half_grid),"exact point coordinates differ from encoded geometry grid");
                ensure!(a.into_iter().all(|v|v>=-64.-0.0001&&v<=320.+0.0001),"exact point outside encoded source buffer");
                geom.value=geojson::Value::Point(native.to_vec());
            }
            // Transport-only scalar cannot be an authored native paint field.
            // Retain original decoded admission accounting (conservative).
            layer.spec.fields.remove(NATIVE_POINT_COORDINATE_FIELD);
        }Ok(())
    }
    pub(crate) fn restore_line_measures(&mut self,measured:&BTreeSet<String>,compact_policy:Option<&BTreeSet<String>>)->Result<()>{
        for layer in &mut self.layers{
            if !measured.contains(&layer.spec.name){continue;}
            ensure!(layer.encoded_extent==4096&&layer.spec.fields.get(NATIVE_MEASURE_FIELD).is_some_and(|t|t=="String"),"invalid native line measure schema");
            let geojson::GeoJson::FeatureCollection(fc)=&mut layer.json else{bail!("native line measure expected collection")};
            let mut measures=Vec::with_capacity(fc.features.len());let mut added=0usize;
            let mut ranges:BTreeMap<(String,u32),Vec<(u32,f64,f64,f64)>>=BTreeMap::new();
            for f in &mut fc.features{
                let p=f.properties.as_mut().context("missing native measured properties")?;
                let raw=p.remove(NATIVE_MEASURE_FIELD).context("native measured feature lacks metadata")?;
                let raw=raw.as_str().context("invalid native measured property")?;
                if let Some(policy)=compact_policy{ensure!(raw.starts_with("rmsm1:")==policy.contains(&layer.spec.name),"native measured scalar encoding differs from generation manifest");}
                let meta=NativeLineMeasure::parse(raw)?;
                meta.validate(layer.anchor,f.geometry.as_ref().context("missing native measured geometry")?)?;
                ranges.entry((meta.id.clone(),meta.part)).or_default().push((meta.sequence,meta.m[0],*meta.m.last().unwrap(),meta.total_m));
                added=added.checked_add(raw.len()+meta.m.len()*16+128).context("native measure decoded budget overflow")?;
                ensure!(layer.decoded_budget_bytes.saturating_add(added)<=self.layer_allowance,"native measure decoded layer budget exceeded");
                ensure!(self.decoded_budget_bytes.saturating_add(added)<=MAX_PROJECT_DECODED_BYTES,"native measure aggregate budget exceeded");
                reserve_dense(self.layer_allowance,layer.decoded_budget_bytes+added,&mut self.decode_reservation)?;
                measures.push(meta);
            }
            for parts in ranges.values_mut(){parts.sort_by_key(|r|r.0);ensure!(parts.windows(2).all(|r|r[0].0<r[1].0&&r[0].2<=r[1].1+1e-8&&(r[0].3-r[1].3).abs()<=1e-8),"native measured source fragments overlap or disagree");}
            layer.decoded_budget_bytes+=added;self.decoded_budget_bytes+=added;
            layer.line_measures=Some(measures);
        }self.share_decode_reservation();Ok(())
    }
    pub(crate) fn restore_native_properties(&mut self,projections:&BTreeMap<String,NativeMvtProjection>)->Result<()>{
        for layer in &mut self.layers{if let Some(spec)=projections.get(&layer.spec.name){
            let layer_left=self.layer_allowance.checked_sub(layer.decoded_budget_bytes).context("native MVT restored layer budget exceeded")?;
            let total_left=MAX_PROJECT_DECODED_BYTES.checked_sub(self.decoded_budget_bytes).context("native MVT aggregate projection budget exceeded")?;
            let error=if total_left<layer_left{"native MVT aggregate projection budget exceeded"}else{"native MVT restored layer budget exceeded"};
            let added=spec.restore(&layer.spec,&mut layer.json,layer.decoded_budget_bytes,layer_left.min(total_left),self.layer_allowance,error,&mut self.decode_reservation)?;
            layer.decoded_budget_bytes=layer.decoded_budget_bytes.checked_add(added).context("native MVT layer budget overflow")?;
            ensure!(layer.decoded_budget_bytes<=self.layer_allowance,"native MVT restored layer budget exceeded");
            layer.native_projection=Some(spec.clone());
            self.decoded_budget_bytes=self.decoded_budget_bytes.checked_add(added).context("native MVT decoded budget overflow")?;
            ensure!(self.decoded_budget_bytes<=MAX_PROJECT_DECODED_BYTES,"native MVT aggregate projection budget exceeded");
        }}self.share_decode_reservation();Ok(())
    }
}
/// Exact complete source geometry witness, before clipping/rasterization.
fn original_geometry_bounds(g:&geojson::Geometry)->Result<([f64;4],usize)>{
    let mut b=[f64::INFINITY,f64::INFINITY,f64::NEG_INFINITY,f64::NEG_INFINITY];let mut vertices=0usize;
    let mut point=|p:&[f64]|->Result<()>{ensure!(p.len()==2&&p.iter().all(|v|v.is_finite()),"invalid original page coordinate");b[0]=b[0].min(p[0]);b[1]=b[1].min(p[1]);b[2]=b[2].max(p[0]);b[3]=b[3].max(p[1]);vertices+=1;Ok(())};
    use geojson::Value::*;
    match &g.value{LineString(v)=>for p in v{point(p)?},MultiLineString(v)|Polygon(v)=>for a in v{for p in a{point(p)?}},MultiPolygon(v)=>for a in v{for r in a{for p in r{point(p)?}}},_=>bail!("unexpected complete page geometry family")}
    ensure!(vertices>0,"empty original page geometry");Ok((b,vertices))
}
/// Retained native feature charge excludes discarded packet rows but includes
/// complete 2D coordinate containers and projected properties. Use the same
/// 8*WKB+512 conservative geometry estimator as original packet admission.
fn original_wkb_size(g:&geojson::Geometry)->Result<usize>{
    use geojson::Value::*;
    let line=|v:&Vec<Vec<f64>>|9+16*v.len();
    let poly=|v:&Vec<Vec<Vec<f64>>>|9+v.iter().map(|r|4+16*r.len()).sum::<usize>();
    Ok(match &g.value{LineString(v)=>line(v),MultiLineString(v)=>9+v.iter().map(line).sum::<usize>(),Polygon(v)=>poly(v),MultiPolygon(v)=>9+v.iter().map(poly).sum::<usize>(),_=>bail!("unexpected complete page geometry family")})
}
/// Retained geometry no longer owns either original WKB packet bytes or
/// the temporary decoder. Charge every actual Vec capacity (not length),
/// recursively, plus 64 bytes per nonempty heap allocation. The independent
/// raw/page decoder admission is unchanged. This is a conservative retained
/// allocation model, not an allocator RSS measurement.
fn retained_geometry_charge(g:&geojson::Geometry)->Result<usize>{
    fn vec_charge<T>(v:&Vec<T>)->usize{
        if v.capacity()==0{0}else{v.capacity().saturating_mul(std::mem::size_of::<T>()).saturating_add(64)}
    }
    fn line_charge(v:&Vec<Vec<f64>>)->usize{
        v.iter().fold(vec_charge(v),|n,p|n.saturating_add(vec_charge(p)))
    }
    fn poly_charge(v:&Vec<Vec<Vec<f64>>>)->usize{
        v.iter().fold(vec_charge(v),|n,r|n.saturating_add(line_charge(r)))
    }
    use geojson::Value::*;
    Ok(match &g.value{
        LineString(v)=>line_charge(v),
        MultiLineString(v)|Polygon(v)=>poly_charge(v),
        MultiPolygon(v)=>v.iter().fold(vec_charge(v),|n,p|n.saturating_add(poly_charge(p))),
        _=>bail!("unexpected complete page geometry family")
    })
}
fn retained_property_charge(v:&serde_json::Value)->usize{
    use serde_json::Value::*;
    match v{
        String(s)=>64usize.saturating_add(s.len().saturating_mul(2)),
        Array(a)=>a.iter().fold(64usize,|n,v|n.saturating_add(retained_property_charge(v))),
        Object(o)=>o.iter().fold(64usize,|n,(k,v)|n.saturating_add(64).saturating_add(k.len().saturating_mul(2)).saturating_add(retained_property_charge(v))),
        _=>64,
    }
}
#[cfg(test)]
#[test]
fn retained_original_geometry_charges_actual_nested_capacities(){
    let mut line=Vec::with_capacity(16);
    for i in 0..8{let mut p=Vec::with_capacity(2);p.extend([i as f64,1.]);line.push(p);}
    let expected=16*std::mem::size_of::<Vec<f64>>()+64+8*(2*std::mem::size_of::<f64>()+64);
    let g=geojson::Geometry::new(geojson::Value::LineString(line));
    assert_eq!(retained_geometry_charge(&g).unwrap(),expected);
    assert_eq!(original_wkb_size(&g).unwrap(),9+16*8);
    let g2=geojson::Geometry::new(geojson::Value::MultiLineString(vec![vec![vec![0.,0.],vec![1.,1.]],vec![vec![2.,2.],vec![3.,3.]]]));
    let geojson::Value::MultiLineString(lines)=&g2.value else{unreachable!()};
    let exact=lines.capacity()*std::mem::size_of::<Vec<Vec<f64>>>()+64+lines.iter().map(|l|l.capacity()*std::mem::size_of::<Vec<f64>>()+64+l.iter().map(|p|p.capacity()*8+64).sum::<usize>()).sum::<usize>();
    assert_eq!(retained_geometry_charge(&g2).unwrap(),exact);
}
#[cfg(test)]
#[test]
fn original_page_member_viewports_filter_complete_features_and_keep_exact_order()->Result<()>{
    let anchor=Tile::new(14,5000,5000)?;
    let a="m_000000000000000000000001".to_owned();let b="m_000000000000000000000002".to_owned();
    let both=format!("|{a}|{b}|");let only_b=format!("|{b}|");
    let row=|x:f64,token:&str|geojson::Feature{
        geometry:Some(geojson::Geometry::new(geojson::Value::LineString(vec![vec![x,1.],vec![x+0.5,1.]]))),
        properties:Some(serde_json::Map::from_iter([(MEMBER_FIELD.to_owned(),serde_json::Value::String(token.to_owned())),("name".to_owned(),serde_json::Value::String("complete".to_owned()))])),
        ..Default::default()
    };
    let rows=vec![row(10.,&both),row(20.,&both),row(30.,&only_b),row(40.,&both)];
    let expected_1=rows[0].geometry.clone();let expected_2=rows[1].geometry.clone();
    let layer=ValidatedMvtLayer{anchor,spec:MvtLayerSpec{name:"original".into(),fields:BTreeMap::new(),filter:None},json:geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:rows,foreign_members:None}),decoded_budget_bytes:8192,native_projection:None,line_measures:None,encoded_extent:4096,members:Some(BTreeSet::from([a.clone(),b.clone()])),original_ids:Some(vec![[1;16],[2;16],[3;16],[4;16]]),original_wkb_bytes:4*(9+32),decode_reservation:None};
    let mut tile=ValidatedMvtTile{anchor,layers:vec![layer],decoded_budget_bytes:8192,layer_allowance:MAX_PROJECT_DECODED_BYTES,decode_reservation:None};
    let selection=BTreeMap::from([(a.clone(),[0.,0.,35.,2.]),(b.clone(),[19.,0.,21.,2.])]);
    let (features,vertices,wkb,_)=tile.retain_original_page_bbox([0.,0.,35.,2.],Some(&selection))?;
    assert_eq!((features,vertices,wkb),(2,4,82));let layer=&tile.layers[0];
    assert_eq!(layer.original_ids.as_deref(),Some(&[[1;16],[2;16]][..]));
    let geojson::GeoJson::FeatureCollection(fc)=&layer.json else{panic!("collection")};
    assert_eq!(fc.features[0].geometry,expected_1);assert_eq!(fc.features[1].geometry,expected_2);
    assert_eq!(fc.features[0].properties.as_ref().unwrap()[MEMBER_FIELD],serde_json::Value::String(format!("|{a}|")));
    assert_eq!(fc.features[1].properties.as_ref().unwrap()[MEMBER_FIELD],serde_json::Value::String(both));
    assert_eq!(fc.features[0].properties.as_ref().unwrap()["name"],serde_json::Value::String("complete".into()));
    Ok(())
}
pub(crate) struct OriginalPageWitness<'a>{pub ids:&'a [[u8;16]],pub bounds:[f64;4],pub wkb_bytes:usize,pub vertices:usize}
impl ValidatedMvtTile{
    pub(crate) fn original_page_witness(&self)->Result<OriginalPageWitness<'_>>{
        ensure!(self.layers.len()==1,"invalid complete page layer count");let l=&self.layers[0];
        let ids=l.original_ids.as_deref().context("missing original page identities")?;
        let geojson::GeoJson::FeatureCollection(fc)=&l.json else{bail!("invalid complete page collection")};
        ensure!(ids.len()==fc.features.len()&&!ids.is_empty(),"original page identity count mismatch");
        let mut b=[f64::INFINITY,f64::INFINITY,f64::NEG_INFINITY,f64::NEG_INFINITY];let mut vertices=0usize;
        for f in &fc.features{let (v,n)=original_geometry_bounds(f.geometry.as_ref().context("missing original page geometry")?)?;b[0]=b[0].min(v[0]);b[1]=b[1].min(v[1]);b[2]=b[2].max(v[2]);b[3]=b[3].max(v[3]);vertices=vertices.checked_add(n).context("page vertex count overflow")?;}
        Ok(OriginalPageWitness{ids,bounds:b,wkb_bytes:l.original_wkb_bytes,vertices})
    }
    /// Only unscheduled full original geometry has an exact original envelope
    /// available per feature. Validate its page witness before calling this.
    /// No coordinate is clipped or simplified; identity and properties move.
    pub(crate) fn retain_original_page_bbox(&mut self,bbox:[f64;4],members:Option<&BTreeMap<String,[f64;4]>>)->Result<(usize,usize,usize,usize)>{
        ensure!(self.layers.len()==1,"invalid complete page layer count");
        let layer=&mut self.layers[0];let allowed=layer.members.as_ref();
        ensure!(members.is_none_or(|m|allowed.is_some_and(|a|m.keys().all(|k|a.contains(k)))),"invalid original page membership selection");
        let geojson::GeoJson::FeatureCollection(fc)=&mut layer.json else{bail!("invalid complete page collection")};
        let ids=layer.original_ids.take().context("missing original page identities")?;
        ensure!(ids.len()==fc.features.len(),"original page identity count mismatch");
        let mut kept=Vec::new();let mut iter=ids.into_iter();let mut bytes=0usize;let mut previous_bytes=0usize;let mut wkb=0usize;let mut vertices=0usize;let mut error=None;
        fc.features.retain_mut(|f|{
            let id=iter.next().expect("checked original page identity count");
            if error.is_some(){return false}
            let result=(||->Result<bool>{
                let g=f.geometry.as_ref().context("missing original page geometry")?;
                let (bounds,n)=original_geometry_bounds(g)?;
                let overlaps=|b:[f64;4]|bounds[0]<=b[2]&&bounds[2]>=b[0]&&bounds[1]<=b[3]&&bounds[3]>=b[1];
                if !overlaps(bbox){return Ok(false)}
                if let Some(member_bounds)=members{
                    let props=f.properties.as_mut().context("missing original page membership properties")?;
                    let tokens=parse_membership(props.get(MEMBER_FIELD).context("missing original page membership")?,allowed.context("missing original page membership contract")?)?;
                    let selected=tokens.into_iter().filter(|name|member_bounds.get(*name).is_some_and(|b|overlaps(*b))).collect::<Vec<_>>();
                    if selected.is_empty(){return Ok(false)}
                    // Native request-local membership index must reflect only
                    // the members whose actual padded viewport intersects.
                    let text=format!("|{}|",selected.join("|"));
                    props.insert(MEMBER_FIELD.into(),serde_json::Value::String(text));
                }
                let size=original_wkb_size(g)?;
                wkb=wkb.checked_add(size).context("original page WKB overflow")?;
                vertices=vertices.checked_add(n).context("original page vertex overflow")?;
                let cost=f.properties.as_ref().map_or(0,|p|p.iter().fold(64usize,|n,(k,v)|n.saturating_add(64).saturating_add(k.len().saturating_mul(2)).saturating_add(retained_property_charge(v))));
                let geometry=retained_geometry_charge(g)?;
                bytes=bytes.saturating_add(geometry).saturating_add(512).saturating_add(cost);
                previous_bytes=previous_bytes.saturating_add(size.saturating_mul(8)).saturating_add(512).saturating_add(cost);
                kept.push(id);Ok(true)
            })();
            match result{Ok(keep)=>keep,Err(e)=>{error=Some(e);false}}
        });
        if let Some(e)=error{return Err(e)}
        // The entire authenticated page was already independently admitted;
        // retaining a subset cannot exceed that original conservative charge.
        let previous_bytes=previous_bytes.min(self.decoded_budget_bytes);
        let bytes=bytes.min(self.decoded_budget_bytes);
        fc.features.shrink_to_fit();layer.original_ids=Some(kept);layer.original_wkb_bytes=wkb;
        layer.decoded_budget_bytes=bytes;self.decoded_budget_bytes=bytes;
        Ok((fc.features.len(),vertices,wkb,previous_bytes))
    }
    pub(crate) fn merge_original_pages(mut pages:Vec<Self>,reservation:DecodeReservation)->Result<Self>{
        ensure!(!pages.is_empty(),"missing selected original pages");
        let mut first=pages.remove(0);let anchor=first.anchor;let mut layer=first.layers.pop().context("missing original page layer")?;let group=layer.spec.name.clone();let mut total=first.decoded_budget_bytes;let mut wkb=0usize;let mut features=Vec::new();let mut ids=BTreeSet::new();let mut vertices=0usize;
        let mut append=|l:&mut ValidatedMvtLayer|->Result<()>{
            ensure!(l.spec.name==group&&l.anchor==anchor&&l.line_measures.is_none(),"original page source mismatch");
            let original=l.original_ids.take().context("missing original page identities")?;
            let geojson::GeoJson::FeatureCollection(fc)=&mut l.json else{bail!("invalid original page collection")};
            ensure!(original.len()==fc.features.len(),"original page identity count mismatch");
            wkb=wkb.checked_add(l.original_wkb_bytes).context("original page WKB overflow")?;
            for (id,f) in original.into_iter().zip(std::mem::take(&mut fc.features)){
                ensure!(ids.insert(id),"duplicate original feature across selected pages");
                let (bounds,n)=original_geometry_bounds(f.geometry.as_ref().context("missing original page geometry")?)?;
                vertices=vertices.checked_add(n).context("original page vertex overflow")?;
                if vertices>MAX_VERTICES||features.len()>=MAX_FEATURES{
                    tracing::warn!(event="tegola_original_page_admission",phase="selected_geometry_merge",source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,source_group=group.as_str(),selected_vertices=vertices,vertex_limit=MAX_VERTICES,selected_features=features.len()+1,feature_limit=MAX_FEATURES,"original complete features exceed bounded geometry admission");
                    ensure!(vertices<=MAX_VERTICES,"selected original page geometry budget exceeded");
                    bail!("selected original page feature budget exceeded");
                }
                features.push((bounds,id,f));
            }Ok(())
        };
        append(&mut layer)?;
        for mut page in pages{ensure!(page.anchor==anchor&&page.layers.len()==1,"original page parent mismatch");total=total.checked_add(page.decoded_budget_bytes).context("selected original page budget overflow")?;ensure!(total<=MAX_PROJECT_DECODED_BYTES,"selected original page aggregate budget exceeded");append(&mut page.layers[0])?;}
        drop(append);
        features.sort_by(|a,b|a.0[0].total_cmp(&b.0[0]).then_with(||a.0[1].total_cmp(&b.0[1])).then_with(||a.1.cmp(&b.1)));
        layer.original_ids=Some(features.iter().map(|(_,id,_)|*id).collect());layer.original_wkb_bytes=wkb;
        layer.json=geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:features.into_iter().map(|(_,_,f)|f).collect(),foreign_members:None});
        layer.decoded_budget_bytes=total;first.layers=vec![layer];first.decoded_budget_bytes=total;first.decode_reservation=reservation;first.share_decode_reservation();Ok(first)
    }
}
/// Validate the complete raw MVT against a generation-specific manifest.
/// A declared layer may be omitted in a valid empty tile. No unknown layer,
/// raw attribute or feature ID may pass through to downstream clients.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum MvtGeometryKind{Point,Line,Polygon}
impl MvtGeometryKind{
    fn number(self)->i32{match self{Self::Point=>1,Self::Line=>2,Self::Polygon=>3}}
}
#[derive(Clone,Debug)]
pub struct ProjectMvtLayerSpec{pub layer:MvtLayerSpec,pub geometry_kind:MvtGeometryKind}
pub fn validate_project_bytes(anchor:Tile,bytes:&[u8],specs:&[ProjectMvtLayerSpec])->Result<ValidatedMvtTile>{
    validate_project_bytes_for_generation(anchor,bytes,specs,MAX_OUTPUT)
}
pub(crate) fn validate_project_bytes_for_generation(anchor:Tile,bytes:&[u8],specs:&[ProjectMvtLayerSpec],layer_allowance:usize)->Result<ValidatedMvtTile>{validate_project_bytes_with_reservation(anchor,bytes,specs,layer_allowance,None)}
pub(crate) fn validate_project_bytes_with_reservation(anchor:Tile,bytes:&[u8],specs:&[ProjectMvtLayerSpec],layer_allowance:usize,mut decode_reservation:DecodeReservation)->Result<ValidatedMvtTile>{
    ensure!(matches!(layer_allowance,MAX_OUTPUT|MAX_PROJECT_DECODED_BYTES),"invalid MVT generation decoded layer allowance");
    ensure!((1..=64).contains(&specs.len()),"invalid MVT project layer count");
    let mut by_name=BTreeMap::new();
    for spec in specs{spec.layer.validate()?;ensure!(by_name.insert(spec.layer.name.as_str(),spec).is_none(),"duplicate MVT project layer specification");}
    let parsed=MvtSourceTile::parse(anchor,bytes,true,true)?;
    for layer in &parsed.decoded.layers{
        let spec=by_name.get(layer.name.as_str()).context("unexpected MVT project source layer")?;
        ensure!(layer.keys.iter().all(|key|spec.layer.fields.contains_key(key)),"unexpected MVT project attribute");
        // PostGIS registers selected SQL column names even if all rows are
        // NULL. Every key above is manifest-authorized; an unused key has no
        // value to disclose. Unreferenced VALUES are never allowed.
        let mut values_used=vec![false;layer.values.len()];
        for f in &layer.features{
            ensure!(f.id.is_none(),"unexpected MVT project feature identity");
            ensure!(f.r#type==Some(spec.geometry_kind.number()),"MVT project geometry kind differs from manifest");
            ensure!(f.tags.len()%2==0,"invalid MVT project tags");
            for pair in f.tags.chunks_exact(2){
                ensure!((pair[0] as usize)<layer.keys.len(),"invalid MVT project key index");
                *values_used.get_mut(pair[1] as usize).context("invalid MVT project value index")?=true;
            }
        }
        ensure!(values_used.iter().all(|v|*v),"unused MVT project value could expose unselected data");
    }
    let mut layers=Vec::with_capacity(specs.len());let mut total=0usize;
    for project_spec in specs{
        let spec=&project_spec.layer;
        let available=MAX_PROJECT_DECODED_BYTES-total;let error=if available<=layer_allowance{"MVT project decoded aggregate budget exceeded"}else{"vector MBTiles decoded budget exceeded"};
        let (json,budget)=decode_layer(&parsed.decoded,spec,anchor,false,true,layer_allowance.min(available),layer_allowance,error,&mut decode_reservation)?;
        total=total.checked_add(budget).context("MVT project aggregate budget overflow")?;
        ensure!(total<=MAX_PROJECT_DECODED_BYTES,"MVT project decoded aggregate budget exceeded");
        // A declared data predicate cannot be applied only after decoding:
        // the original raw MVT would still disclose rejected records.
        if spec.filter.is_some(){
            let expected=parsed.decoded.layers.iter().find(|l|l.name==spec.name).map_or(0,|l|l.features.len());
            ensure!(matches!(&json,geojson::GeoJson::FeatureCollection(c) if c.features.len()==expected),"MVT project contains row outside declared data predicate");
        }
        layers.push(ValidatedMvtLayer{anchor,spec:spec.clone(),json,decoded_budget_bytes:budget,native_projection:None,members:None,line_measures:None,original_ids:None,original_wkb_bytes:0,encoded_extent:parsed.decoded.layers.iter().find(|l|l.name==spec.name).and_then(|l|l.extent).unwrap_or(4096),decode_reservation:None});
    }
    let mut result=ValidatedMvtTile{anchor,layers,decoded_budget_bytes:total,layer_allowance,decode_reservation};result.share_decode_reservation();Ok(result)
}

/// Validate ordinary MVT bytes plus generation-scoped ordered measure extension.
pub fn validate_measured_project_bytes(anchor:Tile,bytes:&[u8],specs:&[ProjectMvtLayerSpec],measured:&BTreeSet<String>)->Result<ValidatedMvtTile>{
    ensure!(measured.iter().all(|n|specs.iter().any(|s|&s.layer.name==n&&s.geometry_kind==MvtGeometryKind::Line)),"invalid measured layer selection");
    let mut tile=validate_project_bytes(anchor,bytes,specs)?;tile.restore_line_measures(measured,None)?;Ok(tile)
}

pub fn ancestor_tile(target:Tile,anchor_zoom:u8)->Result<Tile>{
    ensure!(Tile::new(target.z,target.x,target.y)?==target&&anchor_zoom<=target.z,"invalid MVT target or ancestor zoom");
    let shift=target.z-anchor_zoom;
    Tile::new(anchor_zoom,target.x>>shift,target.y>>shift)
}
/// Choose the finest source ancestor whose actual buffered bounds contain
/// the complete native target search rectangle. A coarser label source is
/// still a tile of the same generation/cache; no different project/source.
/// The result is a coverage fact, not a precision or density guarantee.
pub fn covering_ancestor(target:Tile,max_zoom:u8,source_buffer_px:f64,required_padding_px:f64)->Result<Tile>{
    ensure!(!target.is_metatile()&&max_zoom<=22&&source_buffer_px.is_finite()&&(0. ..=256.).contains(&source_buffer_px)&&required_padding_px.is_finite()&&(0. ..=4096.).contains(&required_padding_px),"invalid MVT coverage request");
    let target_bounds=target.lonlat_bounds(required_padding_px);
    for z in (0..=target.z.min(max_zoom)).rev(){
        let anchor=ancestor_tile(target,z)?;let available=anchor.lonlat_bounds(source_buffer_px);
        if target_bounds[0]>=available[0]&&target_bounds[1]>=available[1]&&target_bounds[2]<=available[2]&&target_bounds[3]<=available[3]{return Ok(anchor);}
    }bail!("no MVT source ancestor covers required native label search")
}
/// A native expanded viewport may reuse one *already selected* physical
/// source key only when every native cell maps to that exact key at cap.
/// Never invent a coarser tile merely to accommodate a metatile. The
/// caller must separately prove that the encoded geometry buffer covers
/// its complete style/overlay search envelope.
pub fn shared_physical_anchor(target:Tile,cap:u8)->Result<Tile>{
    let z=target.z.min(cap);
    let first=Tile::new(target.z,target.x,target.y)?;
    let anchor=ancestor_tile(first,z)?;
    let end=u32::from(target.span())-1;
    let last=Tile::new(target.z,target.x.checked_add(end).context("invalid expanded XYZ extent")?,target.y.checked_add(end).context("invalid expanded XYZ extent")?)?;
    ensure!(ancestor_tile(last,z)?==anchor,"Tegola metatile spans multiple active physical source keys");
    Ok(anchor)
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
        let bytes=match read_bounded_file(&root,&components,MAX_COMPRESSED_BYTES)?{Some(bytes)=>bytes,None=>return Ok(None)};
        Ok(Some(Self{anchor,bytes}))
    }
    pub fn decode(&self)->Result<MvtSourceTile>{MvtSourceTile::from_bytes(self.anchor,&self.bytes)}
}
pub(crate) fn read_bounded_file(root:&Path,components:&[String],max_bytes:usize)->Result<Option<Vec<u8>>>{
    ensure!(!components.is_empty()&&components.iter().all(|c|!c.is_empty()&&c!="."&&c!=".."&&!c.contains('/')&&!c.contains('\\')),"invalid cache path component");
    let path=match cache_path(root,components)?{Some(path)=>path,None=>return Ok(None)};
    let before=fs::symlink_metadata(&path)?;
    ensure!(before.is_file()&&before.len()>0&&before.len()<=max_bytes as u64,"cache file exceeds byte limit");
    let mut file=fs::File::open(&path)?;
    ensure!(same_file(&before,&file.metadata()?),"cache file changed during open");
    let mut bytes=Vec::with_capacity(before.len() as usize);
    (&mut file).take(max_bytes as u64+1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64==before.len()&&same_file(&before,&file.metadata()?),"cache file changed during read");
    let after=cache_path(root,components)?.context("cache file replaced during read")?;
    ensure!(path==after&&same_file(&before,&fs::symlink_metadata(&after)?),"cache file replaced during read");
    Ok(Some(bytes))
}
pub(crate) fn with_bounded_file<T>(root:&Path,components:&[String],max_bytes:usize,read:impl FnOnce(&mut fs::File,usize)->Result<T>)->Result<Option<T>>{
    ensure!(!components.is_empty()&&components.iter().all(|c|!c.is_empty()&&c!="."&&c!=".."&&!c.contains('/')&&!c.contains('\\')),"invalid cache path component");
    let path=match cache_path(root,components)?{Some(path)=>path,None=>return Ok(None)};
    let before=fs::symlink_metadata(&path)?;ensure!(before.is_file()&&before.len()>0&&before.len()<=max_bytes as u64,"cache file exceeds byte limit");
    let mut file=fs::File::open(&path)?;ensure!(same_file(&before,&file.metadata()?),"cache file changed during open");
    let result=read(&mut file,before.len() as usize)?;
    ensure!(same_file(&before,&file.metadata()?),"cache file changed during read");
    let after=cache_path(root,components)?.context("cache file replaced during read")?;
    ensure!(path==after&&same_file(&before,&fs::symlink_metadata(&after)?),"cache file replaced during read");Ok(Some(result))
}
fn cache_path(root:&Path,components:&[String])->Result<Option<PathBuf>>{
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

#[cfg(test)]
mod native_property_tests{
    use super::*;
    use crate::sdk::{Backend,MvtVectorScene,VectorScene};
    use serde_json::json;
    fn encoded(name:&str,typ:i32,geometry:Vec<u32>,props:&[(&str,Value)])->Vec<u8>{
        let keys=props.iter().map(|(k,_)|(*k).to_owned()).collect();
        let values=props.iter().map(|(_,v)|match v{
            Value::String(s)=>tile::Value{string_value:Some(s.clone()),..Default::default()},
            Value::Bool(v)=>tile::Value{bool_value:Some(*v),..Default::default()},
            v=>tile::Value{int_value:v.as_i64(),..Default::default()},
        }).collect();
        let tags=(0..props.len() as u32).flat_map(|i|[i,i]).collect();
        MvtTile{layers:vec![tile::Layer{version:2,name:name.into(),features:vec![tile::Feature{id:None,tags,r#type:Some(typ),geometry}],keys,values,extent:Some(4096)}]}.encode_to_vec()
    }
    fn check(mut style:crate::geometry::Style,typ:i32,kind:MvtGeometryKind,geometry:Vec<u32>,
        raw:&[(&str,Value)],expected:Value)->Result<()>{
        style.generalize=false;
        let req=crate::sdk::mvt_native_requirements(&style)?;
        let mut fields:BTreeMap<String,String>=raw.iter().map(|(k,v)|((*k).into(),scalar_type(v).unwrap().into())).collect();
        let mut null_fields=BTreeSet::new();
        let mut missing_fields=BTreeSet::new();
        for key in req.direct.iter().chain(&req.optional_direct){
            if fields.contains_key(key){continue;}
            if expected.get(key).is_some_and(Value::is_null){fields.insert(key.clone(),"String".into());null_fields.insert(key.clone());}
            else{missing_fields.insert(key.clone());}
        }
        for key in &req.managed_tags{fields.insert(format!("tags.{key}"),"String".into());}
        let spec=MvtLayerSpec{name:"native".into(),fields,filter:None};
        let projection=NativeMvtProjection{null_fields,missing_fields,tag_fields:req.managed_tags};
        projection.supports(&spec,&style)?;
        let target=Tile::new(18,80008,80008)?;
        let pbf=encoded("native",typ,geometry,raw);
        let mut decoded=validate_project_bytes(target,&pbf,&[ProjectMvtLayerSpec{layer:spec.clone(),geometry_kind:kind}])?;
        let mut oracle=decoded.layers()[0].json().clone();
        let geojson::GeoJson::FeatureCollection(fc)=&mut oracle else{panic!("collection")};
        fc.features[0].properties=Some(expected.as_object().unwrap().clone());
        decoded.restore_native_properties(&BTreeMap::from([("native".into(),projection)]))?;
        let layer=decoded.into_layers().pop().unwrap();
        let geojson::GeoJson::FeatureCollection(fc)=layer.json() else{panic!("collection")};
        assert_eq!(fc.features[0].properties.as_ref().unwrap(),expected.as_object().unwrap());
        let local=MvtVectorScene::from_validated_layer(layer)?;
        let original=VectorScene::new(oracle)?;
        let a=local.render_rgba(target,&style,Backend::Cpu)?;
        let b=original.render_rgba(target,&style,Backend::Cpu)?;
        assert_eq!(a,b,"native property reconstruction changed paint");
        assert!(a.chunks_exact(4).any(|p|p[3]>0),"nonempty property witness expected");
        Ok(())
    }
    #[test]
    fn source_visibility_rejects_disabled_tokens_and_nonempty_inactive_groups()->Result<()>{
        let anchor=Tile::new(14,5000,5000)?;
        let a=Some(serde_json::from_value(json!({"op":"is_null","column":"nullable"}))?);
        let b=Some(serde_json::from_value(json!({"op":"eq","column":"nullable","value":"x"}))?);
        let ka=membership_token(&a)?;let kb=membership_token(&b)?;
        let contracts=BTreeMap::from([("fixture".into(),BTreeMap::from([(ka.clone(),a),(kb.clone(),b)]))]);
        let visibility=BTreeMap::from([("fixture".into(),BTreeMap::from([(ka.clone(),1u32<<9),(kb.clone(),1u32<<14)]))]);
        let specs=[ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"fixture".into(),fields:BTreeMap::from([(MEMBER_FIELD.into(),"String".into()),("nullable".into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Point}];
        let raw=encoded("fixture",1,vec![9,4096,4096],&[(MEMBER_FIELD,json!(format!("|{kb}|"))),("nullable",json!("x"))]);
        let mut valid=validate_project_bytes(anchor,&raw,&specs)?;valid.validate_memberships_at_zoom(&contracts,&visibility)?;
        let raw=encoded("fixture",1,vec![9,4096,4096],&[(MEMBER_FIELD,json!(format!("|{ka}|")))]);
        let mut invalid=validate_project_bytes(anchor,&raw,&specs)?;assert!(invalid.validate_memberships_at_zoom(&contracts,&visibility).is_err());
        let hidden=[ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"fixture".into(),fields:BTreeMap::from([(MEMBER_FIELD.into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Point}];
        let mut hidden_bad=validate_project_bytes(anchor,&raw,&hidden)?;assert!(hidden_bad.validate_memberships_at_zoom(&contracts,&visibility).is_err());
        let single=[ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"single".into(),fields:BTreeMap::new(),filter:None},geometry_kind:MvtGeometryKind::Point}];
        let inactive=BTreeMap::from([("single".into(),BTreeMap::from([(membership_token(&None)?,1u32<<9)]))]);
        let raw=encoded("single",1,vec![9,4096,4096],&[]);
        let mut invalid=validate_project_bytes(anchor,&raw,&single)?;assert!(invalid.validate_memberships_at_zoom(&BTreeMap::new(),&inactive).is_err());
        let mut empty=validate_project_bytes(anchor,&[],&single)?;empty.validate_memberships_at_zoom(&BTreeMap::new(),&inactive)?;
        Ok(())
    }
    #[test]
    fn managed_member_tokens_are_exact_authorized_and_sdk_selection_is_explicit()->Result<()>{
        let anchor=Tile::new(14,5000,5000)?;
        let a=Some(serde_json::from_value(json!({"op":"is_null","column":"nullable"}))?);
        let b=Some(serde_json::from_value(json!({"op":"eq","column":"nullable","value":"x"}))?);
        let ka=membership_token(&a)?;let kb=membership_token(&b)?;
        let contract=BTreeMap::from([(ka.clone(),a),(kb.clone(),b)]);let allowed=contract.keys().cloned().collect::<BTreeSet<_>>();
        let specs=[ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"fixture".into(),fields:BTreeMap::from([(MEMBER_FIELD.into(),"String".into()),("nullable".into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Point}];
        let contracts=BTreeMap::from([("fixture".into(),contract)]);
        let raw=encoded("fixture",1,vec![9,4096,4096],&[(MEMBER_FIELD,json!(format!("|{ka}|")))]);
        let mut parsed=validate_project_bytes(anchor,&raw,&specs)?;parsed.validate_memberships(&contracts)?;let layer=parsed.into_layers().pop().unwrap();
        assert_eq!(layer.membership_keys(),Some(&allowed));let selected=layer.select_member(&ka)?;let geojson::GeoJson::FeatureCollection(fc)=selected.json()else{panic!("fixture")};assert_eq!(fc.features.len(),1);assert!(!fc.features[0].properties.as_ref().unwrap().contains_key(MEMBER_FIELD));
        let geojson::GeoJson::FeatureCollection(fc)=layer.select_member(&kb)?.into_json()else{panic!("fixture")};assert!(fc.features.is_empty());
        assert!(layer.select_member("m_000000000000000000000000").is_err());assert!(MvtVectorScene::from_validated_layer(layer).is_err());assert!(MvtVectorScene::from_validated_layer(selected).is_ok());
        for bad in [format!("|{ka}|{ka}|"),format!("|{kb}|"),"|m_000000000000000000000000|".into(),String::new()]{let raw=encoded("fixture",1,vec![9,4096,4096],&[(MEMBER_FIELD,json!(bad))]);let mut validated=validate_project_bytes(anchor,&raw,&specs)?;assert!(validated.validate_memberships(&contracts).is_err());}
        Ok(())
    }
    #[test]
    fn native_project_null_dictionary_keys_remain_authorized_only()->Result<()>{
        let anchor=Tile::new(14,5000,5000)?;
        let bytes=encoded("fixture",1,vec![9,4096,4096],&[("name",json!("witness"))]);
        let mut tile=MvtTile::decode(bytes.as_slice())?;
        tile.layers[0].keys.push("nullable".into());
        let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"fixture".into(),fields:BTreeMap::from([("name".into(),"String".into()),("nullable".into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Point};
        let specs=[spec];
        assert!(validate_project_bytes(anchor,&tile.encode_to_vec(),&specs).is_ok());
        tile.layers[0].keys.push("unselected_private".into());
        assert!(validate_project_bytes(anchor,&tile.encode_to_vec(),&specs).err().unwrap().to_string().contains("unexpected MVT project attribute"));tile.layers[0].keys.pop();
        tile.layers[0].values.push(tile::Value{string_value:Some("unused_private".into()),..Default::default()});
        assert!(validate_project_bytes(anchor,&tile.encode_to_vec(),&specs).err().unwrap().to_string().contains("unused MVT project value"));tile.layers[0].values.pop();
        tile.layers[0].features[0].tags.extend([0,0]);
        assert!(validate_project_bytes(anchor,&tile.encode_to_vec(),&specs).err().unwrap().to_string().contains("duplicate MVT feature key"));
        Ok(())
    }
    #[test]
    fn native_projection_preserves_road_precedence_and_label_nested_tag()->Result<()>{
        let mut style=crate::geometry::Style::default();
        style.road_attributes=true;style.line_grade=true;
        style.stroke=[0.1,0.2,0.8,1.];style.width=2.;
        style.label=Some(serde_json::from_value(json!({"field":"tags.name","size":12,"min_zoom":0,"max_zoom":22}))?);
        check(style,2,MvtGeometryKind::Line,vec![9,512,4096,10,7168,0],
            &[("highway",json!("service")),("category",json!("residential")),("tags.highway",json!("motorway")),("tags.name",json!("Road")),("tags.bridge",json!("yes")),("tags.layer",json!("2")),("tags.surface",json!("gravel"))],
            json!({"highway":"service","category":"residential","tags":{"highway":"motorway","name":"Road","bridge":"yes","layer":"2","surface":"gravel"}}))
    }
    #[test]
    fn native_projection_preserves_null_missing_and_typed_expressions()->Result<()>{
        let mut style=crate::geometry::Style::default();
        style.radius=6.;style.point=[0.1,0.1,0.1,1.];
        style.feature_filter=Some(serde_json::from_value(json!({"mode":"all","conditions":[
            {"input":{"kind":"field","field":"nullable"},"op":"eq","value":null},
            {"input":{"kind":"field","field":"missing"},"op":"is_null"}
        ]}))?);
        style.expressions=Some(serde_json::from_value(json!({"point":{"op":"rules","rules":[{"min_zoom":0,"max_zoom":22,"stop":true,
            "predicate":{"kind":"all","children":[{"kind":"condition","condition":{"input":{"kind":"parsed_field","field":"tags","json_path":"lanes","format":"number"},"op":"gte","value":2}},
            {"kind":"not","child":{"kind":"condition","condition":{"input":{"kind":"field","field":"missing"},"op":"eq","value":null}}}]},
            "value":[0.0,0.8,0.2,1.0]}],"fallback":[1.0,0.0,0.0,1.0]}}))?);
        check(style,1,MvtGeometryKind::Point,vec![9,4096,4096],&[("tags.lanes",json!("3"))],json!({"nullable":null,"tags":{"lanes":"3"}}))
    }
    #[test]
    fn native_historical_projection_keeps_direct_nested_conflicts()->Result<()>{
        let mut style=crate::geometry::Style::default();
        style.radius=4.;style.point=[0.2,0.2,0.3,1.];
        style.civil_symbols=true;style.civil_symbols_monochrome=true;style.civil_symbols_historical=true;
        check(style,1,MvtGeometryKind::Point,vec![9,4096,4096],
            &[("natural",json!("tree")),("tags.natural",json!("rock")),("tags.amenity",json!("school"))],
            json!({"natural":"tree","tags":{"natural":"rock","amenity":"school"}}))
    }
}

#[cfg(test)]
mod expanded_physical_key_tests {
    use super::*;
    #[test]
    fn expanded_viewport_uses_only_the_natural_shared_key() -> Result<()> {
        let parent=Tile::new(14,5000,5000)?;
        for span in [1,2,4] {
            let target=Tile::metatile(18,80008,80008,span)?;
            assert_eq!(shared_physical_anchor(target,14)?,parent);
            let scale=18-u8::try_from(u32::from(span).ilog2())?;
            assert_eq!(shared_physical_anchor(target,scale)?.z,scale);
            if span>1{
                assert!(shared_physical_anchor(target,scale+1).unwrap_err().to_string().contains("multiple active physical source keys"));
                assert!(ancestor_tile(target,14).is_err(),"ordinary source API must not silently accept expanded addressing");
            }
        }
        assert!(shared_physical_anchor(Tile::metatile(22,0,0,4)?,22).is_err());
        let world_end=(1u32<<22)-4;
        assert_eq!(shared_physical_anchor(Tile::metatile(22,world_end,world_end,4)?,20)?,Tile::new(20,(1<<20)-1,(1<<20)-1)?);
        Ok(())
    }
    #[test]
    fn physical_key_alone_is_not_style_halo_coverage() -> Result<()> {
        let anchor=Tile::new(14,5000,5000)?;
        let inside=Tile::metatile(18,80008,80008,4)?;
        let border=Tile::metatile(18,80000,80000,4)?;
        assert_eq!(shared_physical_anchor(inside,14)?,anchor);
        assert_eq!(shared_physical_anchor(border,14)?,anchor);
        let coverage=anchor.lonlat_bounds(crate::data::sources::MVT_BUFFER_PX);
        let covered=|b:[f64;4]|b[0]>=coverage[0]&&b[1]>=coverage[1]&&b[2]<=coverage[2]&&b[3]<=coverage[3];
        assert!(covered(inside.lonlat_bounds(crate::shared_overlay::SHARED_QUERY_PADDING)));
        assert!(!covered(border.lonlat_bounds(crate::shared_overlay::SHARED_QUERY_PADDING)));
        Ok(())
    }
}

#[cfg(test)]
mod dense_generation_admission_tests{
 use super::*;
 use crate::sdk::{Backend,MvtVectorScene,VectorScene};
 fn spec(name:&str,kind:MvtGeometryKind,fields:BTreeMap<String,String>)->ProjectMvtLayerSpec{
   ProjectMvtLayerSpec{layer:MvtLayerSpec{name:name.into(),fields,filter:None},geometry_kind:kind}
 }
 fn zig(n:i32)->u32{((n<<1)^(n>>31))as u32}
 #[test]
 fn dense_generation_admission_preserves_geometry_and_aggregate_bound()->Result<()>{
    let anchor=Tile::new(8,160,93)?;
    let rows=5800usize;
    let mut features=Vec::with_capacity(rows);let mut oracle=Vec::with_capacity(rows);
    for i in 0..rows{
        let x=16+(i%80)as i32*48;let y=16+(i/80)as i32*48;
        let mut points=Vec::with_capacity(24);
        for j in 0..6{points.push([x+j*2,y]);}
        for j in 0..6{points.push([x+12,y+j*2]);}
        for j in 0..6{points.push([x+12-j*2,y+12]);}
        for j in 0..6{points.push([x,y+12-j*2]);}
        let mut commands=vec![9,zig(x),zig(y),(23<<3)|2];let mut prev=points[0];
        for p in points.iter().skip(1){commands.extend([zig(p[0]-prev[0]),zig(p[1]-prev[1])]);prev=*p;}
        commands.push(15);
        features.push(tile::Feature{id:None,tags:vec![],r#type:Some(3),geometry:commands});
        let mut ring=points.iter().map(|p|{
            let x=(anchor.x as f64+p[0]as f64/4096.)/256.;
            let y=(anchor.y as f64+p[1]as f64/4096.)/256.;
            vec![x*360.-180.,(std::f64::consts::PI*(1.-2.*y)).sinh().atan().to_degrees()]
        }).collect::<Vec<_>>();ring.push(ring[0].clone());
        oracle.push(geojson::Feature{geometry:Some(geojson::Geometry::new(geojson::Value::Polygon(vec![ring]))),properties:Some(Map::new()),..Default::default()});
    }
    let raw=MvtTile{layers:vec![tile::Layer{name:"dense".into(),version:2,extent:Some(4096),features,keys:vec![],values:vec![]}]}.encode_to_vec();
    let specs=[spec("dense",MvtGeometryKind::Polygon,BTreeMap::new())];
    let legacy=validate_project_bytes(anchor,&raw,&specs).err().expect("old per-layer cap must reject");
    assert_eq!(legacy.to_string(),"vector MBTiles decoded budget exceeded");
    assert!(MvtSourceTile::from_bytes(anchor,&raw)?.decode_layer(&specs[0].layer).is_err(),"legacy SDK budget must remain");
    let dense=validate_project_bytes_for_generation(anchor,&raw,&specs,MAX_PROJECT_DECODED_BYTES)?;
    assert_eq!(dense.decoded_budget_bytes(),rows*(24*64+96));assert!(dense.decoded_budget_bytes()>MAX_OUTPUT);
    let held=dense.decode_reservation().expect("dense generation must own admission");
    let json=geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{features:oracle,bbox:None,foreign_members:None});
    assert_eq!(dense.layers()[0].json(),&json);
    let native=MvtVectorScene::from_validated_layer(dense.into_layers().pop().unwrap())?;
    let reference=VectorScene::new(json)?;
    let mut style=crate::geometry::Style::default();style.generalize=false;style.fill=[0.35,0.65,0.25,1.];style.stroke=[0.,0.,0.,0.];style.width=0.;
    // Dense decoder admission is independent of the existing SDK mesh
    // budget. Exercise ordinary fill-only geometry, without generating
    // millions of optional outline/join vertices.
    assert_eq!(native.metadata().feature_count,rows);
    let actual=native.render_rgba(anchor,&style,Backend::Cpu)?;
    assert_eq!(actual,reference.render_rgba(anchor,&style,Backend::Cpu)?);
    assert!(actual.chunks_exact(4).any(|p|p[3]>0));
    // Four actual held dense admission slots; a fifth must fail immediately
    // without waiting (a metatile can hold several parents at once).
    let mut slots=vec![Some(held)];
    for _ in 1..4{let mut lock=None;reserve_dense(MAX_PROJECT_DECODED_BYTES,MAX_OUTPUT+1,&mut lock)?;slots.push(lock);}
    assert_eq!(reserve_dense(MAX_PROJECT_DECODED_BYTES,MAX_OUTPUT+1,&mut None).err().unwrap().to_string(),"Tegola dense decode admission busy");
    drop(slots);
    // Aggregate overflow via repeated dictionary scalar references, even
    // though wire, feature/vertex and command limits all still fit.
    let f=tile::Feature{id:None,tags:vec![0,0],r#type:Some(1),geometry:vec![9,4096,4096]};
    let big=MvtTile{layers:vec![tile::Layer{name:"wide".into(),version:2,extent:Some(4096),features:vec![f;16000],keys:vec!["name".into()],values:vec![tile::Value{string_value:Some("x".repeat(2048)),..Default::default()}]}]}.encode_to_vec();
    let spec=spec("wide",MvtGeometryKind::Point,BTreeMap::from([("name".into(),"String".into())]));
    let fault=validate_project_bytes_for_generation(anchor,&big,&[spec],MAX_PROJECT_DECODED_BYTES).err().expect("aggregate may not exceed 32 MiB");
    assert_eq!(fault.to_string(),"MVT project decoded aggregate budget exceeded");
    assert!(DENSE_DECODE_SLOTS.get().unwrap().available_permits()==4,"failed decode leaked admission");
    println!("TEGOLA_DENSE_GENERATION_NATIVE_RGBA_PASS rows={rows} decoded={}",rows*(24*64+96));
    Ok(())
 }
}

#[cfg(test)]
mod authorized_dictionary_alias_tests{
 use super::*;
 #[test]
 fn parallel_project_dictionary_aliases_preserve_exact_members_and_reject_duplicate_feature_fields()->Result<()>{
    let anchor=Tile::new(10,642,374)?;
    let a="m_111111111111111111111111";
    let b="m_222222222222222222222222";
    let text=|v:&str|tile::Value{string_value:Some(format!("|{v}|")),..Default::default()};
    let number=|v|tile::Value{int_value:Some(v),..Default::default()};
    let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"fixture".into(),fields:BTreeMap::from([(MEMBER_FIELD.into(),"String".into()),("rank".into(),"Number".into())]),filter:None},geometry_kind:MvtGeometryKind::Point};
    // Same physical dictionary duplication observed from parallel PostGIS:
    // two identical authorized key strings, and two corresponding value
    // subdictionaries. Every feature uses one index for each logical field.
    let values=vec![text(a),text(b),text(a),text(b),number(1),number(2)];
    let tags=[vec![0,0,2,4],vec![0,1,2,5],vec![1,2,2,4],vec![1,3,2,5]];
    let features=tags.into_iter().enumerate().map(|(i,tags)|tile::Feature{id:None,tags,r#type:Some(1),geometry:vec![9,200+20*i as u32,400]}).collect::<Vec<_>>();
    let parallel=MvtTile{layers:vec![tile::Layer{version:2,name:"fixture".into(),extent:Some(4096),keys:vec![MEMBER_FIELD.into(),MEMBER_FIELD.into(),"rank".into()],values,features}]};
    let mut canonical=parallel.clone();
    canonical.layers[0].keys=vec![MEMBER_FIELD.into(),"rank".into()];
    canonical.layers[0].values=vec![text(a),text(b),number(1),number(2)];
    for (i,f) in canonical.layers[0].features.iter_mut().enumerate(){f.tags=vec![0,(i%2)as u32,1,2+(i%2)as u32];}
    let old=validate_project_bytes(anchor,&canonical.encode_to_vec(),std::slice::from_ref(&spec))?;
    let new=validate_project_bytes(anchor,&parallel.encode_to_vec(),std::slice::from_ref(&spec))?;
    assert_eq!(old.layers()[0].json(),new.layers()[0].json());
    assert_eq!(old.decoded_budget_bytes(),new.decoded_budget_bytes());
    let predicate=|v|serde_json::from_value::<FilterExpr>(serde_json::json!({"op":"eq","column":"rank","value":v})).unwrap();
    let contract=BTreeMap::from([("fixture".into(),BTreeMap::from([(a.into(),Some(predicate(1))),(b.into(),Some(predicate(2)))]))]);
    let mut old=old;let mut new=new;
    old.validate_memberships_at_zoom(&contract,&BTreeMap::new())?;new.validate_memberships_at_zoom(&contract,&BTreeMap::new())?;
    for token in [a,b]{
        let x=old.layers()[0].select_member(token)?;let y=new.layers()[0].select_member(token)?;
        assert_eq!(x.json(),y.json());
        assert!(matches!(y.json(),geojson::GeoJson::FeatureCollection(c) if c.features.len()==2));
    }
    // Raw/legacy SDK still rejects a duplicate dictionary key. Only the
    // strict generation-approved path permits equivalent dictionary aliases.
    assert!(MvtSourceTile::from_bytes(anchor,&parallel.encode_to_vec())?.decode_layer(&spec.layer).is_err());
    for conflicting_value in [0,1]{
        let mut bad=parallel.clone();bad.layers[0].features[0].tags.extend([1,conflicting_value]);
        assert_eq!(validate_project_bytes(anchor,&bad.encode_to_vec(),std::slice::from_ref(&spec)).err().unwrap().to_string(),"duplicate MVT feature key");
    }
    let mut bad=parallel.clone();bad.layers[0].keys.extend(["private".into(),"private".into()]);
    assert_eq!(validate_project_bytes(anchor,&bad.encode_to_vec(),std::slice::from_ref(&spec)).err().unwrap().to_string(),"unexpected MVT project attribute");
    let mut bad=parallel.clone();bad.layers[0].values.push(text(a));
    assert_eq!(validate_project_bytes(anchor,&bad.encode_to_vec(),std::slice::from_ref(&spec)).err().unwrap().to_string(),"unused MVT project value could expose unselected data");
    let mut bad=parallel.clone();bad.layers[0].values[2]=number(99);
    assert_eq!(validate_project_bytes(anchor,&bad.encode_to_vec(),std::slice::from_ref(&spec)).err().unwrap().to_string(),"MVT property type mismatch");
    println!("TEGOLA_PARALLEL_AUTHORIZED_DICTIONARY_ALIAS_PASS features=4");
    Ok(())
 }
}

#[cfg(test)]
#[test]
fn actual_original_packet_profile_restores_family_and_then_filter()->Result<()> {
    use base64::{engine::general_purpose::STANDARD,Engine};
    let anchor=Tile::new(14,5000,5000)?;
    let raw=STANDARD.decode(include_str!("../../tests/fixtures/tegola-original-packet.b64").trim())?;
    let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"original_geometry".into(),fields:BTreeMap::from([(crate::data::postgis_wkb::ORIGINAL_WKB_FIELD.into(),"String".into()),("category".into(),"String".into()),("rank".into(),"Number".into()),("active".into(),"Boolean".into()),("nullable".into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Point};
    for (kind,active) in [(MvtGeometryKind::Line,true),(MvtGeometryKind::Polygon,false)] {
        let mut tile=validate_project_bytes_for_generation(anchor,&raw,&[spec.clone()],MAX_PROJECT_DECODED_BYTES)?;
        let geojson::GeoJson::FeatureCollection(fc)=&mut tile.layers[0].json else{bail!("fixture collection")};
        let field=crate::data::postgis_wkb::ORIGINAL_WKB_FIELD;
        let id=|f:&geojson::Feature|->Result<[u8;16]>{let raw=STANDARD.decode(&f.properties.as_ref().unwrap()[field].as_str().unwrap()[6..])?;Ok(raw[..16].try_into()?)};
        let selected=fc.features.iter().filter(|f|f.properties.as_ref().unwrap().get("active").and_then(Value::as_bool)==Some(active)).map(id).collect::<Result<BTreeSet<_>>>()?;
        fc.features.retain(|f|selected.contains(&id(f).unwrap()));
        let filter=FilterExpr::Eq{column:"active".into(),value:Value::Bool(active)};
        let baseline=tile.decoded_budget_bytes();
        tile.restore_original_geometries(&BTreeMap::from([("original_geometry".into(),(kind,crate::data::postgis_wkb::LEGACY_ORIGINAL_FEATURE_WKB,Some(filter)))]))?;
        ensure!(tile.decoded_budget_bytes()>baseline,"original allocation not charged");
        let geojson::GeoJson::FeatureCollection(fc)=&tile.layers[0].json else{bail!("restored collection")};
        assert_eq!(fc.features.len(),2);assert!(!tile.layers[0].spec.fields.contains_key(field));
        assert!(fc.features.iter().all(|f|!f.properties.as_ref().unwrap().contains_key(field)));
    }
    let mut tile=validate_project_bytes_for_generation(anchor,&raw,&[spec],MAX_PROJECT_DECODED_BYTES)?;
    assert!(tile.restore_original_geometries(&BTreeMap::from([("original_geometry".into(),(MvtGeometryKind::Line,crate::data::postgis_wkb::LEGACY_ORIGINAL_FEATURE_WKB,None))])).is_err(),"mixed geometry family must fail closed");
    Ok(())
}

#[cfg(test)]
#[test]
fn actual_large_original_feature_respects_versioned_admission()->Result<()> {
    use base64::{engine::general_purpose::STANDARD,Engine};
    use crate::data::postgis_wkb::{ORIGINAL_WKB_FIELD,LEGACY_ORIGINAL_FEATURE_WKB,MAX_ORIGINAL_FEATURE_WKB};
    let anchor=Tile::new(14,5000,5000)?;
    let raw=STANDARD.decode(include_str!("../../tests/fixtures/tegola-original-large.pbf.gz.b64").trim())?;
    let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"original_geometry".into(),fields:BTreeMap::from([(ORIGINAL_WKB_FIELD.into(),"String".into()),("category".into(),"String".into()),("rank".into(),"Number".into()),("active".into(),"Boolean".into()),("nullable".into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Point};
    let mut old=validate_project_bytes_for_generation(anchor,&raw,&[spec.clone()],MAX_PROJECT_DECODED_BYTES)?;
    assert!(old.restore_original_geometries(&BTreeMap::from([("original_geometry".into(),(MvtGeometryKind::Line,LEGACY_ORIGINAL_FEATURE_WKB,None))])).is_err());
    let mut current=validate_project_bytes_for_generation(anchor,&raw,&[spec],MAX_PROJECT_DECODED_BYTES)?;
    let before=current.decoded_budget_bytes();
    current.restore_original_geometries(&BTreeMap::from([("original_geometry".into(),(MvtGeometryKind::Line,MAX_ORIGINAL_FEATURE_WKB,None))]))?;
    assert_eq!(current.decoded_budget_bytes()-before,352025*8+512);
    let geojson::GeoJson::FeatureCollection(fc)=current.layers[0].json() else{bail!("restored original collection")};
    assert_eq!(fc.features.len(),1);
    let geojson::Value::LineString(points)=&fc.features[0].geometry.as_ref().unwrap().value else{bail!("restored original line")};
    assert_eq!(points.len(),22001);
    assert_eq!(fc.features[0].properties.as_ref().unwrap()["category"],Value::String("road".into()));
    println!("ACTUAL_POSTGIS_LARGE_ORIGINAL_FEATURE_PASS vertices={} bytes={} charged={}",points.len(),352025,current.decoded_budget_bytes()-before);
    Ok(())
}
