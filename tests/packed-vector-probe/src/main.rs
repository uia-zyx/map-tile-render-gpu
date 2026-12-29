//! Isolated measurement of a READY FlatGeobuf + MessagePack profile.
//! Native bbox is the R-tree shape, not the public render shape. Complete
//! untouched native EWKB and typed render feature are separate columns.
//! Not a replacement for the live renderer or a public MVT endpoint.
use anyhow::{ensure, Context, Result};
use flatgeobuf::{ColumnType, FgbReader, FgbWriter, GeometryType, FallibleStreamingIterator};
use geozero::{geojson::GeoJson, ColumnValue, FeatureProperties, PropertyProcessor};
use serde_json::{json, Map, Value};
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,BTreeSet}, fs::{self, File}, io::{self,Read,Seek,SeekFrom}, path::{Path,PathBuf}, sync::{Arc,atomic::{AtomicU64,Ordering}}, time::Instant};

const PAGE: usize=16384;
const MAX: usize=8*1024*1024+64;
type Hash=[u8;32];
type Box4=[f64;4];
fn digest(b:&[u8])->Hash { Sha256::digest(b).into() }
fn checksum(name:&str,data:&[u8])->Hash {let mut h=Sha256::new();h.update((name.len() as u64).to_le_bytes());h.update(name.as_bytes());h.update(data);h.finalize().into()}
fn u32at(b:&[u8],i:usize)->Result<usize>{Ok(u32::from_le_bytes(b.get(i..i+4).context("u32")?.try_into()?) as usize)}
fn intersect(a:Box4,b:Box4)->bool{a[0]<=b[2]&&a[2]>=b[0]&&a[1]<=b[3]&&a[3]>=b[1]}
#[derive(Debug,PartialEq)]
struct Row{ id:u64, feature:Value, ewkb:Vec<u8>,valid:bool }
struct Block{ bytes:Vec<u8>,count:usize,srid:u8 }
impl Block{
 fn open(p:&Path)->Result<Self>{let bytes=fs::read(p)?;ensure!(bytes.len()>=48&&bytes.len()<=MAX,"size");let name=p.file_name().unwrap().to_str().context("name")?;ensure!(checksum(name,&bytes[32..])==bytes[..32],"legacy checksum");let srid=bytes[40];ensure!(srid==1||srid==2,"SRID");let count=u32at(&bytes,44)?;ensure!(count<=8000&&48+52*count<=bytes.len(),"count");Ok(Self{bytes,count,srid})}
 fn b(&self,i:usize)->Result<Box4>{let r=&self.bytes[48+i*52..48+(i+1)*52];let mut a=[0.;4];for j in 0..4{a[j]=f64::from_le_bytes(r[j*8..j*8+8].try_into()?);}ensure!(a.iter().all(|v|v.is_finite())&&a[0]<=a[2]&&a[1]<=a[3],"bbox");Ok(a)}
 fn row(&self,i:usize)->Result<Row>{let r=&self.bytes[48+i*52..48+(i+1)*52];let s=40+u32at(r,32)?;let n=u32at(r,36)?;let w=40+u32at(r,40)?;let m=u32at(r,44)?;ensure!(s>=48+52*self.count&&w>=s+n&&w+m<=self.bytes.len(),"record span");Ok(Row{id:i as u64,feature:serde_json::from_slice(&self.bytes[s..s+n])?,ewkb:self.bytes[w..w+m].to_vec(),valid:r[48]==1})}
 fn select(&self,b:Box4)->Result<Vec<Row>>{(0..self.count).filter_map(|i|match self.b(i){Ok(a) if intersect(a,b)=>Some(self.row(i)),Ok(_)=>None,Err(e)=>Some(Err(e))}).collect()}
}
fn pack(old:&Block,path:&Path)->Result<()>{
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
 writer.write(File::create(path)?)?;Ok(())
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
// Integrity wrapper: manifest digest is bound to the exact legacy immutable
// content+revision identity. Pages include index/header, so corrupt omitted
// candidates cannot hide inside unchecked R-tree nodes. Reader never mmap's,
// never asks FlatGeobuf to bypass its own buffer verifier.
struct Manifest{len:u64,hashes:Vec<Hash>}
fn make_manifest(path:&Path,identity:Hash)->Result<(Vec<u8>,Hash)>{
 let data=fs::read(path)?;ensure!(data.len()<2*MAX,"packed size cap");let mut m=Vec::new();m.extend(identity);m.extend((data.len() as u64).to_le_bytes());for p in data.chunks(PAGE){m.extend(digest(p));}let root=digest(&m);Ok((m,root))
}
fn parse_manifest(m:&[u8],root:Hash,identity:Hash)->Result<Manifest>{ensure!(m.len()>=40&&digest(m)==root&&m[..32]==identity,"manifest/revision mismatch");let len=u64::from_le_bytes(m[32..40].try_into()?);ensure!(len>0&&len<2*MAX as u64&&m.len()==40+32*((len as usize+PAGE-1)/PAGE),"page count");Ok(Manifest{len,hashes:m[40..].chunks_exact(32).map(|p|p.try_into().unwrap()).collect()})}
struct Checked {file:File,manifest:Arc<Manifest>,pos:u64,last:Option<usize>,buf:Vec<u8>,bytes:Arc<AtomicU64>}
impl Checked{
 fn open(path:&Path,manifest:Arc<Manifest>,bytes:Arc<AtomicU64>)->Result<Self>{let file=File::open(path)?;ensure!(file.metadata()?.len()==manifest.len,"packed length");Ok(Self{file,manifest,pos:0,last:None,buf:Vec::new(),bytes})}
 fn page(&mut self,n:usize)->io::Result<()> {if self.last==Some(n){return Ok(())}let start=n as u64*PAGE as u64;let size=(self.manifest.len-start).min(PAGE as u64)as usize;self.file.seek(SeekFrom::Start(start))?;self.buf.resize(size,0);self.file.read_exact(&mut self.buf)?;self.bytes.fetch_add(size as u64,Ordering::Relaxed);if digest(&self.buf)!=self.manifest.hashes[n]{return Err(io::Error::new(io::ErrorKind::InvalidData,"page checksum"));}self.last=Some(n);Ok(())}
}
impl Read for Checked{
 fn read(&mut self,out:&mut[u8])->io::Result<usize>{let mut n=0;while n<out.len()&&self.pos<self.manifest.len{let page=(self.pos as usize)/PAGE;self.page(page)?;let o=self.pos as usize%PAGE;let take=(out.len()-n).min(self.buf.len()-o);out[n..n+take].copy_from_slice(&self.buf[o..o+take]);n+=take;self.pos+=take as u64;}Ok(n)}
}
impl Seek for Checked{
 fn seek(&mut self,s:SeekFrom)->io::Result<u64>{let p=match s{SeekFrom::Start(x)=>x as i128,SeekFrom::End(x)=>self.manifest.len as i128+x as i128,SeekFrom::Current(x)=>self.pos as i128+x as i128};if p<0||p>self.manifest.len as i128{return Err(io::Error::new(io::ErrorKind::InvalidInput,"seek outside cache"));}self.pos=p as u64;Ok(self.pos)}
}
fn select(reader:Checked,b:Box4)->Result<Vec<Row>>{let f=FgbReader::open(reader)?;let mut iter=f.select_bbox(b[0],b[1],b[2],b[3])?;let mut rows=Vec::new();while let Some(f)=iter.next()?{let mut p=Decoded::default();f.process_properties(&mut p)?;rows.push(p.finish()?);}rows.sort_unstable_by_key(|r|r.id);Ok(rows)}
fn files(p:&Path,out:&mut Vec<PathBuf>)->Result<()> {for e in fs::read_dir(p)?{let e=e?;if e.file_type()?.is_dir(){files(&e.path(),out)?;}else if e.file_name().to_string_lossy().ends_with(".bin")&&!e.file_name().to_string_lossy().ends_with(".exact.bin"){out.push(e.path());}}Ok(())}
fn bbox(z:u8,dx:i32,dy:i32,srid:u8)->Box4{
 let n=2f64.powi(z as i32);let x=((37.62+180.)/360.*n).floor()+dx as f64;let y=((1.-54.19f64.to_radians().tan().asinh()/std::f64::consts::PI)*n/2.).floor()+dy as f64;let pad=64./256.;
 let lon=|q:f64|q/n*360.-180.;let lat=|q:f64|((1.-2.*q/n)*std::f64::consts::PI).sinh().atan().to_degrees();
 let b=[lon(x-pad),lat(y+1.+pad),lon(x+1.+pad),lat(y-pad)];if srid==1{return [b[0]-1e-9,b[1]-1e-9,b[2]+1e-9,b[3]+1e-9]};let o=20037508.342789244;let my=|v:f64|o*(std::f64::consts::FRAC_PI_4+v.to_radians()/2.).tan().ln()/std::f64::consts::PI;
 [o*b[0]/180.-0.001,my(b[1])-0.001,o*b[2]/180.+0.001,my(b[3])+0.001]
}
struct Item{old:PathBuf,new:PathBuf,manifest:Arc<Manifest>,srid:u8,old_bytes:u64}
fn run(items:&[Item],workers:usize,new:bool)->Result<Value>{
 let bytes=Arc::new(AtomicU64::new(0));let start=Instant::now();let jobs:Vec<_>=(0..26).map(|n|(13+(n%10)as u8,(n/10)as i32-1,(n%3)as i32-1)).collect();
 let mut durations=std::thread::scope(|s|{let mut hs=Vec::new();for w in 0..workers{let bytes=bytes.clone();let jobs=&jobs;hs.push(s.spawn(move||->Result<Vec<f64>>{let mut times=Vec::new();for (i,&(z,x,y)) in jobs.iter().enumerate(){if i%workers!=w{continue}let t=Instant::now();for item in items {let b=bbox(z,x,y,item.srid);let rows=if new{select(Checked::open(&item.new,item.manifest.clone(),bytes.clone())?,b)?}else{bytes.fetch_add(item.old_bytes,Ordering::Relaxed);Block::open(&item.old)?.select(b)?};std::hint::black_box(rows);}times.push(t.elapsed().as_secs_f64()*1000.);}Ok(times)}));}let mut out=Vec::new();for h in hs{out.extend(h.join().expect("probe worker")?);}Ok::<_,anyhow::Error>(out)})?;
 durations.sort_by(f64::total_cmp);let n=durations.len();Ok(json!({"n":n,"p50_ms":durations[n/2],"p95_ms":durations[((n as f64*0.95).ceil()as usize)-1],"max_ms":durations[n-1],"elapsed_ms":start.elapsed().as_secs_f64()*1000.,"bytes":bytes.load(Ordering::Relaxed)}))
}
fn main()->Result<()>{
 let args:Vec<_>=std::env::args_os().collect();ensure!(args.len()==3,"probe CACHE_DIR EVIDENCE_JSON");let mut paths=Vec::new();files(Path::new(&args[1]),&mut paths)?;paths.sort_by_key(|p|std::cmp::Reverse(fs::metadata(p).map_or(0,|m|m.len())));let tmp=tempfile::tempdir()?;let mut items=Vec::new();let mut total_old=0;let mut total_new=0;let mut rows=0;let mut samples=0;let mut count=0;let mut encode_ms=0.;
 for path in paths {if items.len()>=32{break}let old=match Block::open(&path){Ok(v) if v.count>0=>v,_=>continue};let target=tmp.path().join(format!("{count}.fgb"));let start=Instant::now();pack(&old,&target)?;encode_ms+=start.elapsed().as_secs_f64()*1000.;let identity=digest(&old.bytes);let(manifest,root)=make_manifest(&target,identity)?;let side=target.with_extension("sha");fs::write(&side,&manifest)?;let checked=Arc::new(parse_manifest(&fs::read(&side)?,root,identity)?);ensure!(parse_manifest(&manifest,root,[0;32]).is_err(),"revision fence");
 let bytes=Arc::new(AtomicU64::new(0));for z in 13..=22{for(d,e)in [(0,0),(-1,0),(1,1)]{let b=bbox(z,d,e,old.srid);let expected=old.select(b)?;let got=select(Checked::open(&target,checked.clone(),bytes.clone())?,b)?;ensure!(expected==got&&expected.iter().zip(&got).all(|(a,b)|serde_json::to_vec(&a.feature).unwrap()==serde_json::to_vec(&b.feature).unwrap()),"bbox/typed row mismatch {z} {d} {e}");samples+=1;}}
 // Complete extent reconciles every typed property, coordinate and native
 // proof byte, including duplicate feature identities.
 let all=[-1e10,-1e10,1e10,1e10];ensure!(old.select(all)?==select(Checked::open(&target,checked.clone(),bytes.clone())?,all)?,"full feature mismatch");
 if count==0{let mut corrupt=fs::read(&target)?;corrupt[0]^=1;let p=tmp.path().join("corrupt.fgb");fs::write(&p,corrupt)?;ensure!(select(Checked::open(&p,checked.clone(),bytes.clone())?,all).is_err(),"corrupt index rejected");}
 count+=1;rows+=old.count;total_old+=old.bytes.len()as u64;total_new+=checked.len+manifest.len()as u64;items.push(Item{old:path,new:target,manifest:checked,srid:old.srid,old_bytes:old.bytes.len()as u64});
 }
 ensure!(items.len()>=4&&rows>0,"not enough actual prepared blocks");
 let mut compare=Vec::new();for n in [1,2,4,8,16]{let a=run(&items,n,false)?;let b=run(&items,n,true)?;let a2=run(&items,n,false)?;compare.push(json!({"clients":n,"legacy_a":a,"flatgeobuf":b,"legacy_b":a2}));}
 let result=json!({"profile":"experimental native-envelope-index FGB + typed MsgPack; not live HTTP or standard MVT","blocks":count,"rows":rows,"bbox_samples":samples,"legacy_bytes":total_old,"flatgeobuf_plus_manifest_bytes":total_new,"encode_ms":encode_ms,"corruption_and_identity_rejected":true,"comparisons":compare});fs::write(&args[2],serde_json::to_vec_pretty(&result)?)?;println!("PACKED_VECTOR_PROBE {}",result);Ok(())
}
