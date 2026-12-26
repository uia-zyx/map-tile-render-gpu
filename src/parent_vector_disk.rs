//! Managed, private persistent raw parent blocks. A durable per-source
//! generation tombstone fences old writers and old files after refresh.
use anyhow::{anyhow,ensure,Context,Result};
use sha2::{Digest,Sha256};
use std::{collections::HashMap,fs::{self,File,OpenOptions},io::{Read,Write},path::{Path,PathBuf},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
const MAGIC:&str="Map Tile Studio: native raw parent vectors v1\n";
const MARKER:&str=".map-parent-format";
const LOCK:&str=".map-parent-lock";
const TEMP:&str=".map-parent-tmp-";
const MAX_ENTRIES:usize=8192;
const MAX_REVISIONS:usize=8192;
const HEADER:u64=32;
const MAX_BLOCK:u64=8*1024*1024+8;
fn hex(bytes:&[u8])->String{use std::fmt::Write as _;let mut s=String::with_capacity(bytes.len()*2);for b in bytes{write!(&mut s,"{b:02x}").unwrap();}s}
fn hash(parts:&[&[u8]])->String{let mut h=Sha256::new();for p in parts{h.update((p.len() as u64).to_le_bytes());h.update(p);}hex(&h.finalize())}
fn hex64(s:&str)->bool{s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
fn owned(s:&str)->bool{s.strip_suffix(".bin").and_then(|v|v.split_once('.')).is_some_and(|(a,b)|hex64(a)&&hex64(b))}
fn revision_prefix(s:&str)->Option<&str>{s.strip_suffix(".rev").filter(|p|hex64(p))}
fn owned_temp(s:&str)->bool{s.strip_prefix(TEMP).is_some_and(|p|p.len()==12&&p.bytes().all(|b|b.is_ascii_alphanumeric()))}
fn checksum(name:&str,data:&[u8])->[u8;32]{let mut h=Sha256::new();h.update((name.len() as u64).to_le_bytes());h.update(name.as_bytes());h.update(data);{let value=h.finalize();let mut out=[0;32];out.copy_from_slice(&value);out}}
pub(super) fn source_prefix(project:Option<&str>,source:&[u8;32])->String{hash(&[b"parent-source-v1",if project.is_some(){b"project"}else{b"server"},project.unwrap_or_default().as_bytes(),source])}
pub(super) fn block_name(prefix:&str,filter:&[u8;32],epoch:&[u8;32],revision:u64,tile:map_tile_render_gpu::tile::Tile)->String{
    format!("{}.{}.bin",prefix,hash(&[b"raw-native-ewkb-1200-v2",filter,epoch,&revision.to_le_bytes(),&[tile.z],&tile.x.to_le_bytes(),&tile.y.to_le_bytes()]))
}
/// Distinct exact region and renderer-geometry contracts. Preserve legacy raw
/// 1200px block names; variants never alias a full-detail native block.
pub(super) fn block_name_variant(prefix:&str,filter:&[u8;32],epoch:&[u8;32],revision:u64,tile:map_tile_render_gpu::tile::Tile,padding:u16,simplification:Option<u64>)->String{
    if padding==1200&&simplification.is_none(){return block_name(prefix,filter,epoch,revision,tile);}
    let mode:&[u8]=if simplification.is_some(){b"simplified-renderer-v1"}else{b"raw-renderer-v1"};
    format!("{}.{}.bin",prefix,hash(&[b"native-ewkb-multiband-v1",filter,epoch,&revision.to_le_bytes(),&[tile.z],&tile.x.to_le_bytes(),&tile.y.to_le_bytes(),&padding.to_le_bytes(),mode,&simplification.unwrap_or(0).to_le_bytes()]))
}
pub(super) fn now_ms()->Option<u64>{SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis().try_into().ok()}
pub(super) fn source_timestamp(bytes:&[u8])->Option<u64>{Some(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?))}
fn timestamp_age(ms:u64,ttl:Duration)->Option<Instant>{let age=Duration::from_millis(now_ms()?.checked_sub(ms)?);if age>=ttl{return None;}Instant::now().checked_sub(age)}
pub(super) fn source_age(bytes:&[u8],ttl:Duration)->Option<Instant>{timestamp_age(source_timestamp(bytes)?,ttl)}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub(super) enum BlockState{Current,Expired,Missing,RevisionChanged,Replaced,Unavailable}
impl BlockState{pub(super) fn reason(self)->Option<&'static str>{match self{Self::Current=>None,Self::Expired=>Some("expired"),Self::Missing=>Some("disk_missing_or_evicted"),Self::RevisionChanged=>Some("source_refreshed"),Self::Replaced=>Some("block_replaced"),Self::Unavailable=>Some("disk_unavailable")}}}
#[derive(Clone)]struct Entry{size:u64,access:Instant,modified:SystemTime,source_ms:Option<u64>}
#[derive(Default)]struct Index{files:HashMap<String,Entry>,revisions:HashMap<String,u64>,bytes:u64}
pub(super) struct ParentDisk{root:PathBuf,_lock:File,quota:u64,ttl:Duration,index:Mutex<Index>,io:Arc<tokio::sync::Semaphore>,failed:AtomicBool,hits:AtomicU64,writes:AtomicU64,errors:AtomicU64}
// Explicitly unlock at final owner drop. A concurrently forked subprocess may
// briefly inherit the file description until exec; close alone can then leave
// flock held even though all ParentDisk owners have finished.
impl Drop for ParentDisk { fn drop(&mut self) { let _ = self._lock.unlock(); } }
impl ParentDisk{
    #[cfg(test)]pub(super) fn test_open(root:PathBuf,quota:u64,ttl:Duration)->Arc<Self>{Arc::new(Self::open(root,quota,ttl).unwrap())}
    pub(super) fn configured(ttl:Duration)->Result<Option<Arc<Self>>>{
        let path=PathBuf::from(std::env::var("MAP_POSTGIS_PARENT_DISK_DIR").context("enabled parent cache requires MAP_POSTGIS_PARENT_DISK_DIR")?);
        let mib=std::env::var("MAP_POSTGIS_PARENT_DISK_MAX_MIB").unwrap_or_else(|_|"512".into()).parse::<u64>()?;ensure!((16..=16384).contains(&mib),"parent disk quota must be 16..16384 MiB");
        match Self::open(path,mib*1024*1024,ttl){Ok(d)=>Ok(Some(Arc::new(d))),Err(_)=>{tracing::warn!("persistent parent vector cache unavailable; online PostGIS retained");Ok(None)}}
    }
    fn open(root:PathBuf,quota:u64,ttl:Duration)->Result<Self>{
        if !root.exists(){let mut b=fs::DirBuilder::new();#[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}b.create(&root)?;}
        let m=fs::symlink_metadata(&root)?;ensure!(m.is_dir()&&!m.file_type().is_symlink(),"invalid parent cache root");
        #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;ensure!(m.permissions().mode()&0o077==0,"parent vector cache requires private directory (0700)");}
        let root=root.canonicalize()?;let marker=root.join(MARKER);
        if !marker.exists(){ensure!(fs::read_dir(&root)?.next().is_none(),"unmarked parent cache must be empty");let mut f=OpenOptions::new().create_new(true).write(true).open(&marker)?;f.write_all(MAGIC.as_bytes())?;f.sync_all()?;}
        let m=fs::symlink_metadata(&marker)?;ensure!(m.is_file()&&!m.file_type().is_symlink()&&m.len()==MAGIC.len() as u64&&fs::read_to_string(&marker)?==MAGIC,"invalid parent cache marker");
        let lp=root.join(LOCK);if let Ok(m)=fs::symlink_metadata(&lp){ensure!(m.is_file()&&!m.file_type().is_symlink(),"invalid parent cache lock");}let lock=OpenOptions::new().create(true).read(true).write(true).truncate(false).open(lp)?;lock.try_lock().map_err(|_|anyhow!("parent cache already open"))?;
        let mut index=Index::default();for(i,item)in fs::read_dir(&root)?.enumerate(){ensure!(i<2*MAX_ENTRIES+MAX_REVISIONS+64,"parent directory entries exceeded");let item=item?;let n=item.file_name();let Some(n)=n.to_str()else{continue};let m=fs::symlink_metadata(item.path())?;
            if let Some(prefix)=revision_prefix(n){ensure!(m.is_file()&&!m.file_type().is_symlink()&&m.len()==40&&index.revisions.len()<MAX_REVISIONS,"invalid parent revision");let data=fs::read(item.path())?;ensure!(data.len()==40&&checksum(n,&data[32..])==data[..32],"parent revision checksum");index.revisions.insert(prefix.to_owned(),u64::from_le_bytes(data[32..].try_into()?));continue;}
            if !m.is_file()||m.file_type().is_symlink(){continue;}
            if owned_temp(n){fs::remove_file(item.path())?;continue;}
            if !owned(n){continue;}
            if m.len()<HEADER+13||m.len()>HEADER+MAX_BLOCK||m.modified()?.elapsed().is_ok_and(|age|age>=ttl){fs::remove_file(item.path())?;continue;}
            index.bytes=index.bytes.checked_add(m.len()).context("parent disk budget overflow")?;index.files.insert(n.to_owned(),Entry{size:m.len(),access:Instant::now(),modified:m.modified()?,source_ms:None});
        }
        let d=Self{root,_lock:lock,quota,ttl,index:Mutex::new(index),io:Arc::new(tokio::sync::Semaphore::new(4)),failed:AtomicBool::new(false),hits:AtomicU64::new(0),writes:AtomicU64::new(0),errors:AtomicU64::new(0)};
        {let mut i=d.index.lock().unwrap();while i.bytes>quota||i.files.len()>MAX_ENTRIES{ensure!(d.evict(&mut i),"parent disk quota unavailable");}}Ok(d)
    }
    fn delete(&self,i:&mut Index,name:&str)->bool{let Some(e)=i.files.get(name)else{return true};match fs::remove_file(self.root.join(name)){Ok(())=>{},Err(e)if e.kind()==std::io::ErrorKind::NotFound=>{},Err(_)=>{self.failed.store(true,Ordering::Relaxed);self.errors.fetch_add(1,Ordering::Relaxed);return false;}}i.bytes-=e.size;i.files.remove(name);true}
    fn evict(&self,i:&mut Index)->bool{let n=i.files.iter().min_by_key(|(_,e)|e.access).map(|(k,_)|k.clone());n.is_some_and(|n|self.delete(i,&n))}
    pub(super) fn revision(&self,prefix:&str)->Option<u64>{let i=self.index.lock().ok()?;if self.failed.load(Ordering::Relaxed){return None;}Some(*i.revisions.get(prefix).unwrap_or(&0))}
    /// A verified raw block may be used from RAM only while its managed disk
    /// entry and source revision are current. Metadata is checked, not block
    /// bytes reread, and a hot RAM hit also updates disk LRU.
    pub(super) fn current(&self,prefix:&str,revision:u64,name:&str,source_ms:u64,touch:bool)->BlockState{
        let Ok(mut i)=self.index.lock()else{return BlockState::Unavailable;};
        if self.failed.load(Ordering::Relaxed){return BlockState::Unavailable;}
        if *i.revisions.get(prefix).unwrap_or(&0)!=revision{return BlockState::RevisionChanged;}
        if timestamp_age(source_ms,self.ttl).is_none(){return BlockState::Expired;}
        let Some(e)=i.files.get(name).cloned()else{return BlockState::Missing;};
        if e.source_ms!=Some(source_ms){return BlockState::Replaced;}
        let valid=fs::symlink_metadata(self.root.join(name)).is_ok_and(|m|m.is_file()&&!m.file_type().is_symlink()&&m.len()==e.size&&m.modified().ok()==Some(e.modified));
        if !valid{self.errors.fetch_add(1,Ordering::Relaxed);self.delete(&mut i,name);return BlockState::Missing;}
        if touch{if let Some(e)=i.files.get_mut(name){e.access=Instant::now();}}
        BlockState::Current
    }
    fn get(&self,prefix:&str,revision:u64,name:&str)->Option<Arc<Vec<u8>>>{let mut i=self.index.lock().ok()?;if self.failed.load(Ordering::Relaxed)||*i.revisions.get(prefix).unwrap_or(&0)!=revision{return None;}let e=i.files.get(name)?.clone();let result=(||->Result<(Vec<u8>,SystemTime,u64)>{let p=self.root.join(name);let meta=fs::symlink_metadata(&p)?;ensure!(meta.is_file()&&!meta.file_type().is_symlink()&&meta.len()==e.size,"invalid parent block file");let mut buf=Vec::new();File::open(p)?.take(HEADER+MAX_BLOCK+1).read_to_end(&mut buf)?;ensure!(buf.len() as u64==e.size&&buf.len()>32,"parent block size");let data=&buf[32..];ensure!(checksum(name,data)==buf[..32]&&source_age(data,self.ttl).is_some(),"parent block checksum/age");Ok((data.to_vec(),meta.modified()?,source_timestamp(data).context("parent block timestamp")?))})();match result{Ok((data,modified,ms))=>{let e=i.files.get_mut(name)?;e.access=Instant::now();e.modified=modified;e.source_ms=Some(ms);self.hits.fetch_add(1,Ordering::Relaxed);Some(Arc::new(data))},Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);self.delete(&mut i,name);None}}}
    fn put(&self,prefix:&str,revision:u64,name:&str,data:&[u8])->bool{let Ok(mut i)=self.index.lock()else{return false};let size=data.len() as u64+HEADER;if self.failed.load(Ordering::Relaxed)||*i.revisions.get(prefix).unwrap_or(&0)!=revision||size>HEADER+MAX_BLOCK||size>self.quota||source_age(data,self.ttl).is_none(){return false;}if !self.delete(&mut i,name){return false;}while i.files.len()>=MAX_ENTRIES||i.bytes>self.quota-size{if !self.evict(&mut i){return false;}}
        let result=(||->Result<SystemTime>{let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(&self.root)?;f.write_all(&checksum(name,data))?;f.write_all(data)?;f.as_file().sync_all()?;ensure!(source_age(data,self.ttl).is_some(),"expired parent before commit");let modified=f.as_file().metadata()?.modified()?;f.persist_noclobber(self.root.join(name)).map_err(|_|anyhow!("parent block collision"))?;File::open(&self.root)?.sync_all()?;Ok(modified)})();match result{Ok(modified)=>{i.bytes+=size;i.files.insert(name.to_owned(),Entry{size,access:Instant::now(),modified,source_ms:source_timestamp(data)});self.writes.fetch_add(1,Ordering::Relaxed);true},Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);self.failed.store(true,Ordering::Relaxed);false}}}
    fn invalidate(&self,prefix:&str)->Result<usize>{let mut i=self.index.lock().map_err(|_|anyhow!("parent cache lock"))?;ensure!(!self.failed.load(Ordering::Relaxed),"parent disk unavailable");ensure!(i.revisions.contains_key(prefix)||i.revisions.len()<MAX_REVISIONS,"parent revision cap");let revision=i.revisions.get(prefix).copied().unwrap_or(0).checked_add(1).context("parent revision overflow")?;let name=format!("{prefix}.rev");let data=revision.to_le_bytes();
        // Commit tombstone before deleting data. Even a crash after the rename
        // cannot make the previous generation addressable on restart.
        let result=(||->Result<()>{let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(&self.root)?;f.write_all(&checksum(&name,&data))?;f.write_all(&data)?;f.as_file().sync_all()?;f.persist(self.root.join(name)).map_err(|_|anyhow!("parent revision commit"))?;File::open(&self.root)?.sync_all()?;Ok(())})();if let Err(e)=result{self.failed.store(true,Ordering::Relaxed);self.errors.fetch_add(1,Ordering::Relaxed);return Err(e);}i.revisions.insert(prefix.to_owned(),revision);let names=i.files.keys().filter(|n|n.starts_with(prefix)).cloned().collect::<Vec<_>>();let removed=names.iter().filter(|n|self.delete(&mut i,n)).count();ensure!(removed==names.len(),"parent revision committed; old block cleanup failed");Ok(removed)
    }
    pub(super) async fn lookup(self:&Arc<Self>,prefix:String,revision:u64,name:String)->Option<Arc<Vec<u8>>>{let disk=self.clone();let permit=disk.io.clone().acquire_owned().await.ok()?;tokio::task::spawn_blocking(move||{let _p=permit;disk.get(&prefix,revision,&name)}).await.ok().flatten()}
    pub(super) async fn store(self:&Arc<Self>,prefix:String,revision:u64,name:String,data:Arc<Vec<u8>>)->bool{let disk=self.clone();let Ok(permit)=disk.io.clone().acquire_owned().await else{return false};tokio::task::spawn_blocking(move||{let _p=permit;disk.put(&prefix,revision,&name,&data)}).await.unwrap_or(false)}
    pub(super) async fn refresh(self:&Arc<Self>,prefix:String)->Result<usize>{let disk=self.clone();let permit=disk.io.clone().acquire_owned().await?;tokio::task::spawn_blocking(move||{let _p=permit;disk.invalidate(&prefix)}).await?}
    pub(super) fn stats(&self)->serde_json::Value{let i=self.index.lock().unwrap();serde_json::json!({"available":!self.failed.load(Ordering::Relaxed),"entries":i.files.len(),"bytes":i.bytes,"quota_bytes":self.quota,"hits":self.hits.load(Ordering::Relaxed),"writes":self.writes.load(Ordering::Relaxed),"errors":self.errors.load(Ordering::Relaxed)})}
}
#[cfg(test)]mod tests{
    use super::*;
    fn block()->Vec<u8>{let mut b=now_ms().unwrap().to_le_bytes().to_vec();b.extend([1,0,0,0,0]);b}
    #[test]fn checksum_restart_quota_and_durable_refresh_fence(){
        let t=tempfile::tempdir().unwrap();let root=t.path().join("vectors");let ttl=Duration::from_secs(30);let prefix=source_prefix(Some("one"),&[1;32]);let tile=map_tile_render_gpu::tile::Tile::new(14,1,1).unwrap();let name=block_name(&prefix,&[2;32],&[3;32],0,tile);let data=block();
        let d=ParentDisk::open(root.clone(),100,ttl).unwrap();assert!(ParentDisk::open(root.clone(),100,ttl).is_err(),"a live owner excludes a second opener");assert!(d.put(&prefix,0,&name,&data));assert_eq!(&*d.get(&prefix,0,&name).unwrap(),&data);drop(d);
        let d=ParentDisk::open(root.clone(),100,ttl).unwrap();assert_eq!(&*d.get(&prefix,0,&name).unwrap(),&data);
        assert_eq!(d.invalidate(&prefix).unwrap(),1);assert!(!d.put(&prefix,0,&name,&data));drop(d);
        let d=ParentDisk::open(root.clone(),100,ttl).unwrap();assert_eq!(d.revision(&prefix),Some(1));assert!(d.get(&prefix,0,&name).is_none());let a=block_name(&prefix,&[2;32],&[3;32],1,tile);assert!(d.put(&prefix,1,&a,&data));
        let b=block_name(&prefix,&[4;32],&[3;32],1,tile);let c=block_name(&prefix,&[5;32],&[3;32],1,tile);assert!(d.put(&prefix,1,&b,&data));assert!(d.put(&prefix,1,&c,&data));assert_eq!(d.index.lock().unwrap().files.len(),2);assert!(d.get(&prefix,1,&a).is_none());
        let path=root.join(&c);let mut corrupt=fs::read(&path).unwrap();*corrupt.last_mut().unwrap()^=1;fs::write(&path,corrupt).unwrap();assert!(d.get(&prefix,1,&c).is_none());assert!(!path.exists());
        let mut expired=(now_ms().unwrap()-31_000).to_le_bytes().to_vec();expired.extend([1,0,0,0,0]);assert!(!d.put(&prefix,1,&c,&expired));
    }
}
