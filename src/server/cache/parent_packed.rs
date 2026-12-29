//! Experimental optional native parent cache sidecar. FlatGeobuf's verified
//! Hilbert R-tree indexes original native envelopes, not clipped display paths.
//! Every selected page and manifest is authenticated with same private-cache
//! integrity model as the legacy block. Actual GEOS membership stays in the
//! original parent reader; no changes to native precision or feature ordering.
use anyhow::{ensure, Context, Result};
use flatgeobuf::{ColumnType, FgbReader, FgbWriter, GeometryType, FallibleStreamingIterator};
use geozero::{geojson::GeoJson, ColumnValue, FeatureProperties, PropertyProcessor};
use serde_json::{json, Map, Value};
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,BTreeSet}, fs::File, io::{self,Read,Seek,SeekFrom}};

const PAGE: usize=16384;
const MAX: usize=8*1024*1024+64;
pub(super) const MAX_PACKED:u64=16*1024*1024+65536;
const MAGIC:&[u8;8]=b"RMSFGB01";
const FIXED:usize=64;
type Hash=[u8;32];
type Box4=[f64;4];
fn digest(b:&[u8])->Hash { Sha256::digest(b).into() }
fn checksum(name:&str,data:&[u8])->Hash {let mut h=Sha256::new();h.update((name.len() as u64).to_le_bytes());h.update(name.as_bytes());h.update(data);h.finalize().into()}
fn u32at(b:&[u8],i:usize)->Result<usize>{Ok(u32::from_le_bytes(b.get(i..i+4).context("u32")?.try_into()?) as usize)}
#[derive(Debug,PartialEq)]
struct Row{ id:u64, feature:Value, ewkb:Vec<u8>,valid:bool }

struct Block<'a>{bytes:&'a [u8],count:usize}
impl<'a> Block<'a>{
 fn open(bytes:&'a[u8])->Result<Self>{ensure!(bytes.len()>=16&&bytes.len()<=MAX,"size");ensure!(matches!(bytes[8],1|2),"SRID");let count=u32at(bytes,12)?;ensure!(count>0&&count<=8000&&16+52*count<=bytes.len(),"count");Ok(Self{bytes,count})}
 fn b(&self,i:usize)->Result<Box4>{let r=&self.bytes[16+i*52..16+(i+1)*52];let mut a=[0.;4];for j in 0..4{a[j]=f64::from_le_bytes(r[j*8..j*8+8].try_into()?);}ensure!(a.iter().all(|v|v.is_finite())&&a[0]<=a[2]&&a[1]<=a[3],"bbox");Ok(a)}
 fn row(&self,i:usize)->Result<Row>{let r=&self.bytes[16+i*52..16+(i+1)*52];let s=8+u32at(r,32)?;let n=u32at(r,36)?;let w=8+u32at(r,40)?;let m=u32at(r,44)?;ensure!(s>=16+52*self.count&&w>=s+n&&w+m<=self.bytes.len(),"record span");Ok(Row{id:i as u64,feature:serde_json::from_slice(&self.bytes[s..s+n])?,ewkb:self.bytes[w..w+m].to_vec(),valid:r[48]==1})}
}
fn pack(old:&Block)->Result<Vec<u8>>{
 let mut keys=BTreeSet::<String>::new();let mut rows=Vec::new();
 for i in 0..old.count{let row=old.row(i)?;if let Some(obj)=row.feature.get("properties").and_then(Value::as_object){keys.extend(obj.keys().cloned())}rows.push(row);}
 ensure!(keys.len()<512,"property dictionary cap");
 let indexes:BTreeMap<String,usize>=keys.into_iter().enumerate().map(|(i,k)|(k,i+4)).collect();
 // Native rectangle bounds encoded by two opposite points; no coordinate
 // rounding, transform, simplification or clipping. R-tree uses their envelope.
 let mut writer=FgbWriter::create("rustmap-native-envelope-profile-v1",GeometryType::MultiPoint)?;
 for (name,t) in [("ordinal",ColumnType::ULong),("feature",ColumnType::Binary),("native_ewkb",ColumnType::Binary),("valid",ColumnType::Bool)]{writer.add_column(name,t,|_,_|{});}
 for key in indexes.keys(){writer.add_column(&format!("p:{key}"),ColumnType::Binary,|_,_|{});}
 for mut row in rows{let b=old.b(row.id as usize)?;let mut props=Map::new();if row.feature.get("properties").is_some_and(Value::is_object){props=std::mem::take(row.feature.get_mut("properties").unwrap().as_object_mut().unwrap());}
 let feature=rmp_serde::to_vec_named(&row.feature)?;
 let columns:Vec<_>=props.iter().map(|(k,v)|Ok((indexes[k],format!("p:{k}"),rmp_serde::to_vec_named(v)?))).collect::<Result<_>>()?;
 let geom=json!({"type":"MultiPoint","coordinates":[[b[0],b[1]],[b[2],b[3]]]}).to_string();
 let mut err=None;writer.add_feature_geom(GeoJson(&geom),|f|{
 let add=(|| -> geozero::error::Result<()>{
 f.property(0,"ordinal",&ColumnValue::ULong(row.id))?;
 f.property(1,"feature",&ColumnValue::Binary(&feature))?;
 f.property(2,"native_ewkb",&ColumnValue::Binary(&row.ewkb))?;
 f.property(3,"valid",&ColumnValue::Bool(row.valid))?;
 for (i,k,v) in &columns{f.property(*i,k,&ColumnValue::Binary(v))?;}Ok(())})();if let Err(e)=add{err=Some(e);}
 })?;if let Some(e)=err{return Err(e.into())}}
 let mut out=Vec::new();writer.write(&mut out)?;Ok(out)
}
#[derive(Default)]
struct Decoded {id:Option<u64>, feature:Option<Vec<u8>>, ewkb:Option<Vec<u8>>,valid:Option<bool>,props:Vec<(String,Vec<u8>)>}
impl PropertyProcessor for Decoded{
 fn property(&mut self,_:usize,k:&str,v:&ColumnValue)->geozero::error::Result<bool>{
 match (k,v){("ordinal",ColumnValue::ULong(x))=>self.id=Some(*x),("feature",ColumnValue::Binary(x))=>self.feature=Some(x.to_vec()),("native_ewkb",ColumnValue::Binary(x))=>self.ewkb=Some(x.to_vec()),("valid",ColumnValue::Bool(x))=>self.valid=Some(*x),(k,ColumnValue::Binary(x)) if k.starts_with("p:")=>self.props.push((k[2..].to_string(),x.to_vec())),_=>{}}Ok(false)
 }
}
impl Decoded{
 fn finish(self)->Result<Row>{let mut feature:Value=rmp_serde::from_slice(&self.feature.context("feature")?)?;for(k,v)in self.props{feature["properties"].as_object_mut().context("properties")?.insert(k,rmp_serde::from_slice(&v)?);}Ok(Row{id:self.id.context("ordinal")?,feature,ewkb:self.ewkb.context("native proof")?,valid:self.valid.context("valid")?})}
}

pub(super) fn encode(name:&str,raw_identity:Hash,raw:&[u8])->Result<Vec<u8>>{
 let old=Block::open(raw)?;let fgb=pack(&old)?;ensure!(fgb.len()>0&&(fgb.len()as u64)<MAX_PACKED-65536,"packed size cap");
 // [timestamp8, magic8, original srid/geos/count8, fgb length8,
 //  exact legacy key-bound checksum32, page digests..., manifest digest32].
 let mut manifest=Vec::new();manifest.extend(&raw[..8]);manifest.extend(MAGIC);manifest.extend(&raw[8..16]);manifest.extend((fgb.len()as u64).to_le_bytes());manifest.extend(raw_identity);
 for page in fgb.chunks(PAGE){manifest.extend(digest(page));}
 let hash=checksum(name,&manifest);manifest.extend(hash);manifest.extend(fgb);
 ensure!(manifest.len()as u64<=MAX_PACKED,"packed size");Ok(manifest)
}
struct Manifest{len:u64,offset:u64,hashes:Vec<Hash>}
struct Checked{file:File,manifest:Manifest,pos:u64,last:Option<usize>,buf:Vec<u8>,bytes:u64,failed:bool}
impl Checked{
 fn page(&mut self,n:usize)->io::Result<()>{
  if self.last==Some(n){return Ok(())}let start=n as u64*PAGE as u64;let size=(self.manifest.len-start).min(PAGE as u64)as usize;
  self.file.seek(SeekFrom::Start(self.manifest.offset+start))?;self.buf.resize(size,0);self.file.read_exact(&mut self.buf)?;self.bytes=self.bytes.saturating_add(size as u64);
  if digest(&self.buf)!=self.manifest.hashes[n]{return Err(io::Error::new(io::ErrorKind::InvalidData,"page checksum"));}self.last=Some(n);Ok(())
 }
}
impl Read for Checked{
 fn read(&mut self,out:&mut[u8])->io::Result<usize>{let mut n=0;while n<out.len()&&self.pos<self.manifest.len{let page=(self.pos as usize)/PAGE;if let Err(err)=self.page(page){self.failed=true;return Err(err)}let o=self.pos as usize%PAGE;let take=(out.len()-n).min(self.buf.len()-o);out[n..n+take].copy_from_slice(&self.buf[o..o+take]);n+=take;self.pos+=take as u64;}if n==4&&out.len()==4&&u32::from_le_bytes(out.try_into().unwrap())as u64>MAX_PACKED{self.failed=true;return Err(io::Error::new(io::ErrorKind::InvalidData,"packed size prefix"))}Ok(n)}
}
impl Seek for Checked{
 fn seek(&mut self,s:SeekFrom)->io::Result<u64>{let p=match s{SeekFrom::Start(x)=>x as i128,SeekFrom::End(x)=>self.manifest.len as i128+x as i128,SeekFrom::Current(x)=>self.pos as i128+x as i128};if p<0||p>self.manifest.len as i128{self.failed=true;return Err(io::Error::new(io::ErrorKind::InvalidInput,"seek outside cache"));}self.pos=p as u64;Ok(self.pos)}
}
pub(super) struct Subset{pub raw:Vec<u8>,pub read_bytes:u64}
/// file points at the legacy disk outer checksum followed by the packed
/// envelope. The outer digest is redundant for this index path; the bound
/// manifest digest plus every accessed page provide selective validation.
pub(super) fn subset(mut file:File,size:u64,name:&str,raw_identity:Hash,source_ms:u64,bbox:Box4,complete:bool)->Result<Subset>{
 ensure!(size>=32+FIXED as u64+64&&size<=MAX_PACKED+32,"packed length");
 file.seek(SeekFrom::Start(32))?;let mut fixed=[0;FIXED];file.read_exact(&mut fixed)?;
 ensure!(&fixed[8..16]==MAGIC&&fixed[32..64]==raw_identity&&u64::from_le_bytes(fixed[..8].try_into()?)==source_ms,"packed identity");
 let srid=fixed[16];let count=u32at(&fixed,20)?;ensure!(matches!(srid,1|2)&&count>0&&count<=8000,"packed rows");
 let len=u64::from_le_bytes(fixed[24..32].try_into()?);ensure!(len>0&&len<MAX_PACKED-65536,"packed payload size");
 let n=(len as usize+PAGE-1)/PAGE;let mut tail=vec![0u8;32*n+32];file.read_exact(&mut tail)?;
 let mut m=fixed.to_vec();m.extend(&tail[..32*n]);ensure!(checksum(name,&m)==tail[32*n..],"packed manifest checksum");
 let offset=(32+FIXED+tail.len())as u64;ensure!(offset+len==size,"packed span");
 let hashes=tail[..32*n].chunks_exact(32).map(|p|p.try_into().unwrap()).collect();
 let mut checked=Checked{file,manifest:Manifest{len,offset,hashes},pos:0,last:None,buf:Vec::new(),bytes:offset,failed:false};
 let f=FgbReader::open(&mut checked)?;
 ensure!(f.header().features_count()==count as u64&&f.header().index_node_size()==16&&f.header().geometry_type()==GeometryType::MultiPoint,"packed header");
 let (b,e)=super::parent_vector_cache::native_bbox(bbox,srid).context("packed native bounds")?;
 let mut iter=if complete{f.select_all()?}else{f.select_bbox(b[0]-e,b[1]-e,b[2]+e,b[3]+e)?};
 let expected=iter.size_hint().1.context("packed exact selection count")?;ensure!(expected<=count,"packed candidate cap");
 let mut rows=Vec::new();let mut ids=BTreeSet::new();
 while let Some(f)=iter.next()?{
  let g=f.geometry().context("packed envelope")?;let xy=g.xy().context("packed envelope XY")?;ensure!(xy.len()==4,"packed envelope size");
  let a=[xy.get(0),xy.get(1),xy.get(2),xy.get(3)];ensure!(a.iter().all(|v|v.is_finite())&&a[0]<=a[2]&&a[1]<=a[3],"packed bbox");
  let mut d=Decoded::default();f.process_properties(&mut d)?;let row=d.finish()?;ensure!(row.id<(count as u64)&&ids.insert(row.id),"packed ordinal");
  let feature:geojson::Feature=serde_json::from_value(row.feature)?;
  let json=serde_json::to_vec(&feature)?;
  rows.push((a,json,row.ewkb,row.valid));
 }
 drop(iter);
 ensure!(!checked.failed&&rows.len()==expected&&(!complete||rows.len()==count),"packed complete rows/read integrity");
 // Build a bounded subset in the exact existing native row contract. The
 // authoritative parent read performs native GEOS membership and canonical
 // feature order; this is intentionally a common proof, not another renderer.
 rows.sort_unstable_by(|a,b|a.0[0].total_cmp(&b.0[0]));
 let mut raw=Vec::new();raw.extend(&fixed[..8]);raw.extend(&fixed[16..20]);raw.extend((rows.len()as u32).to_le_bytes());
 let mut off=8+52*rows.len();
 for (a,json,ewkb,valid) in &rows{for v in a{raw.extend(v.to_le_bytes());}raw.extend((off as u32).to_le_bytes());raw.extend((json.len()as u32).to_le_bytes());off=off.checked_add(json.len()).context("packed size")?;raw.extend((off as u32).to_le_bytes());raw.extend((ewkb.len()as u32).to_le_bytes());off=off.checked_add(ewkb.len()).context("packed size")?;raw.extend([u8::from(*valid),0,0,0]);ensure!(off<=MAX-8,"packed subset limit");}
 raw.reserve_exact(off+8-raw.len());for(_,j,w,_)in rows{raw.extend(j);raw.extend(w);}
 Ok(Subset{raw,read_bytes:checked.bytes})
}
