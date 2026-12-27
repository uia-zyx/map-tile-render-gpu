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
const EXACT_ENTRIES:usize=65536;
const HEADER:u64=32;
const MAX_BLOCK:u64=8*1024*1024+8;
const MAX_EXACT_BLOCK:u64=32*1024*1024+8;
fn block_limit(name:&str)->u64{if name.ends_with(".exact.bin"){MAX_EXACT_BLOCK}else{MAX_BLOCK}}
fn free_space_allows(available:Option<u64>,reserve:u64,size:u64)->bool{
    available.is_some_and(|free|reserve.checked_add(size).is_some_and(|needed|free>=needed))
}
#[cfg(unix)]
fn available_bytes(path:&Path)->Option<u64>{
    use std::os::unix::ffi::OsStrExt;
    let path=std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat=std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // POSIX statvfs writes the structure only on success. Use available
    // blocks for this user, not filesystem free blocks reserved for root.
    if unsafe{libc::statvfs(path.as_ptr(),stat.as_mut_ptr())}!=0{return None;}
    let stat=unsafe{stat.assume_init()};
    (stat.f_bavail as u128).checked_mul(stat.f_frsize as u128)?.try_into().ok()
}
#[cfg(not(unix))]
fn available_bytes(_path:&Path)->Option<u64>{None}
fn hex(bytes:&[u8])->String{use std::fmt::Write as _;let mut s=String::with_capacity(bytes.len()*2);for b in bytes{write!(&mut s,"{b:02x}").unwrap();}s}
fn hash(parts:&[&[u8]])->String{let mut h=Sha256::new();for p in parts{h.update((p.len() as u64).to_le_bytes());h.update(p);}hex(&h.finalize())}
fn hex64(s:&str)->bool{s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
fn owned(s:&str)->bool{s.strip_suffix(".exact.bin").or_else(||s.strip_suffix(".bin")).and_then(|v|v.split_once('.')).is_some_and(|(a,b)|hex64(a)&&hex64(b))}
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
/// Exact-query payloads have a distinct format/name but the same source
/// prefix so a durable refresh fences both exact and parent geometry.
pub(super) fn exact_name(prefix:&str,revision:u64,managed:&str,key:&[u8])->String{
    format!("{}.{}.exact.bin",prefix,hash(&[b"managed-exact-geojson-v1",managed.as_bytes(),&revision.to_le_bytes(),key]))
}
pub(super) fn now_ms()->Option<u64>{SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis().try_into().ok()}
pub(super) fn source_timestamp(bytes:&[u8])->Option<u64>{Some(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?))}
fn timestamp_age(ms:u64,ttl:Duration)->Option<Instant>{let age=Duration::from_millis(now_ms()?.checked_sub(ms)?);if age>=ttl{return None;}Instant::now().checked_sub(age)}
pub(super) fn source_age(bytes:&[u8],ttl:Duration)->Option<Instant>{timestamp_age(source_timestamp(bytes)?,ttl)}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub(super) enum BlockState{Current,Expired,Missing,RevisionChanged,Replaced,Unavailable}
impl BlockState{pub(super) fn reason(self)->Option<&'static str>{match self{Self::Current=>None,Self::Expired=>Some("expired"),Self::Missing=>Some("disk_missing_or_evicted"),Self::RevisionChanged=>Some("source_refreshed"),Self::Replaced=>Some("block_replaced"),Self::Unavailable=>Some("disk_unavailable")}}}
#[derive(Clone)]struct Entry{size:u64,access:Instant,modified:SystemTime,source_ms:Option<u64>}
#[derive(Default)]struct Index{files:HashMap<String,Entry>,revisions:HashMap<String,u64>,prefix_files:HashMap<String,usize>,bytes:u64}
impl Index{
    // All callers have already validated the managed hex-prefixed filename.
    fn insert_file(&mut self,name:String,entry:Entry){
        debug_assert!(!self.files.contains_key(&name));
        if let Some(prefix)=name.get(..64){*self.prefix_files.entry(prefix.to_owned()).or_default()+=1;}
        self.files.insert(name,entry);
    }
    fn remove_file(&mut self,name:&str){
        if self.files.remove(name).is_some(){
            if let Some(prefix)=name.get(..64){if let Some(n)=self.prefix_files.get_mut(prefix){*n-=1;if *n==0{self.prefix_files.remove(prefix);}}}
        }
    }
}
pub(super) struct ParentDisk{root:PathBuf,_lock:File,quota:u64,entry_limit:usize,reserve:Option<u64>,ttl:Duration,index:Mutex<Index>,io:Arc<tokio::sync::Semaphore>,failed:AtomicBool,hits:AtomicU64,writes:AtomicU64,errors:AtomicU64,space_skips:AtomicU64,index_misses:AtomicU64}
// Explicitly unlock at final owner drop. A concurrently forked subprocess may
// briefly inherit the file description until exec; close alone can then leave
// flock held even though all ParentDisk owners have finished.
impl Drop for ParentDisk { fn drop(&mut self) { let _ = self._lock.unlock(); } }
impl ParentDisk{
    #[cfg(test)]pub(super) fn test_open(root:PathBuf,quota:u64,ttl:Duration)->Arc<Self>{Arc::new(Self::open(root,quota,ttl).unwrap())}
    pub(super) fn configured(ttl:Duration)->Result<Option<Arc<Self>>>{
        let path=PathBuf::from(std::env::var("MAP_POSTGIS_PARENT_DISK_DIR").context("enabled parent cache requires MAP_POSTGIS_PARENT_DISK_DIR")?);
        let mib=std::env::var("MAP_POSTGIS_PARENT_DISK_MAX_MIB").unwrap_or_else(|_|"512".into()).parse::<u64>()?;ensure!((16..=16384).contains(&mib),"parent disk quota must be 16..16384 MiB");
        match Self::open(path,mib*1024*1024,ttl){Ok(d)=>Ok(Some(Arc::new(d))),Err(_)=>{tracing::warn!(target: "map_tile_render_gpu::parent_vector_disk", "persistent parent vector cache unavailable; online PostGIS retained");Ok(None)}}
    }
    fn open(root:PathBuf,quota:u64,ttl:Duration)->Result<Self>{Self::open_policy(root,quota,ttl,MAX_ENTRIES,None)}
    pub(super) fn configured_exact()->Result<Option<Arc<Self>>>{
        if !std::env::var("MAP_POSTGIS_EXACT_DISK").is_ok_and(|v|v=="1"){return Ok(None);}
        let path=PathBuf::from(std::env::var("MAP_POSTGIS_EXACT_DISK_DIR").context("enabled exact cache requires MAP_POSTGIS_EXACT_DISK_DIR")?);
        let quota=match std::env::var("MAP_POSTGIS_EXACT_DISK_MAX_MIB").unwrap_or_else(|_|"unlimited".into()).as_str(){"unlimited"=>u64::MAX,v=>{let n=v.parse::<u64>()?;ensure!((16..=16384).contains(&n),"exact disk quota must be unlimited or 16..16384 MiB");n*1024*1024}};
        let reserve=std::env::var("MAP_POSTGIS_EXACT_DISK_RESERVE_MIB").unwrap_or_else(|_|"5120".into()).parse::<u64>()?;ensure!((256..=1048576).contains(&reserve),"exact disk reserve must be 256..1048576 MiB");
        let ttl=std::env::var("MAP_POSTGIS_EXACT_DISK_TTL_SECS").unwrap_or_else(|_|"86400".into()).parse::<u64>()?;ensure!((1..=86400).contains(&ttl),"exact disk TTL must be 1..86400 seconds");
        match Self::open_policy(path,quota,Duration::from_secs(ttl),EXACT_ENTRIES,Some(reserve*1024*1024)){Ok(d)=>Ok(Some(Arc::new(d))),Err(_)=>{tracing::warn!(target: "map_tile_render_gpu::parent_vector_disk", "persistent exact PostGIS cache unavailable; online PostGIS retained");Ok(None)}}
    }
    pub(super) fn ttl(&self)->Duration{self.ttl}
    fn open_policy(root:PathBuf,quota:u64,ttl:Duration,entry_limit:usize,reserve:Option<u64>)->Result<Self>{
        if !root.exists(){let mut b=fs::DirBuilder::new();#[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}b.create(&root)?;}
        let m=fs::symlink_metadata(&root)?;ensure!(m.is_dir()&&!m.file_type().is_symlink(),"invalid parent cache root");
        #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;ensure!(m.permissions().mode()&0o077==0,"parent vector cache requires private directory (0700)");}
        let root=root.canonicalize()?;let marker=root.join(MARKER);
        if !marker.exists(){ensure!(fs::read_dir(&root)?.next().is_none(),"unmarked parent cache must be empty");let mut f=OpenOptions::new().create_new(true).write(true).open(&marker)?;f.write_all(MAGIC.as_bytes())?;f.sync_all()?;}
        let m=fs::symlink_metadata(&marker)?;ensure!(m.is_file()&&!m.file_type().is_symlink()&&m.len()==MAGIC.len() as u64&&fs::read_to_string(&marker)?==MAGIC,"invalid parent cache marker");
        let lp=root.join(LOCK);if let Ok(m)=fs::symlink_metadata(&lp){ensure!(m.is_file()&&!m.file_type().is_symlink(),"invalid parent cache lock");}let lock=OpenOptions::new().create(true).read(true).write(true).truncate(false).open(lp)?;lock.try_lock().map_err(|_|anyhow!("parent cache already open"))?;
        let mut index=Index::default();for(i,item)in fs::read_dir(&root)?.enumerate(){ensure!(i<2*entry_limit+MAX_REVISIONS+64,"parent directory entries exceeded");let item=item?;let n=item.file_name();let Some(n)=n.to_str()else{continue};let m=fs::symlink_metadata(item.path())?;
            if let Some(prefix)=revision_prefix(n){ensure!(m.is_file()&&!m.file_type().is_symlink()&&m.len()==40&&index.revisions.len()<MAX_REVISIONS,"invalid parent revision");let data=fs::read(item.path())?;ensure!(data.len()==40&&checksum(n,&data[32..])==data[..32],"parent revision checksum");index.revisions.insert(prefix.to_owned(),u64::from_le_bytes(data[32..].try_into()?));continue;}
            if !m.is_file()||m.file_type().is_symlink(){continue;}
            if owned_temp(n){fs::remove_file(item.path())?;continue;}
            if !owned(n){continue;}
            if m.len()<HEADER+13||m.len()>HEADER+block_limit(n)||m.modified()?.elapsed().is_ok_and(|age|age>=ttl){fs::remove_file(item.path())?;continue;}
            index.bytes=index.bytes.checked_add(m.len()).context("parent disk budget overflow")?;index.insert_file(n.to_owned(),Entry{size:m.len(),access:Instant::now(),modified:m.modified()?,source_ms:None});
        }
        let d=Self{root,_lock:lock,quota,entry_limit,reserve,ttl,index:Mutex::new(index),io:Arc::new(tokio::sync::Semaphore::new(4)),failed:AtomicBool::new(false),hits:AtomicU64::new(0),writes:AtomicU64::new(0),errors:AtomicU64::new(0),space_skips:AtomicU64::new(0),index_misses:AtomicU64::new(0)};
        {let mut i=d.index.lock().unwrap();while i.bytes>quota||i.files.len()>entry_limit{ensure!(d.evict(&mut i),"parent disk quota unavailable");}}Ok(d)
    }
    fn delete(&self,i:&mut Index,name:&str)->bool{let Some(e)=i.files.get(name)else{return true};match fs::remove_file(self.root.join(name)){Ok(())=>{},Err(e)if e.kind()==std::io::ErrorKind::NotFound=>{},Err(_)=>{self.failed.store(true,Ordering::Relaxed);self.errors.fetch_add(1,Ordering::Relaxed);return false;}}i.bytes-=e.size;i.remove_file(name);true}
    fn evict(&self,i:&mut Index)->bool{let n=i.files.iter().min_by_key(|(_,e)|e.access).map(|(k,_)|k.clone());n.is_some_and(|n|self.delete(i,&n))}
    pub(super) fn revision(&self,prefix:&str)->Option<u64>{let i=self.index.lock().ok()?;if self.failed.load(Ordering::Relaxed){return None;}Some(*i.revisions.get(prefix).unwrap_or(&0))}
    /// Index presence is only a negative lookup hint. Positive candidates
    /// must still pass get/current checksum, TTL, metadata and revision.
    /// No filesystem call or blocking worker for a known-absent key.
    pub(super) fn indexed(&self,prefix:&str,revision:u64,name:&str)->bool{
        let Ok(i)=self.index.lock()else{return false;};
        !self.failed.load(Ordering::Relaxed)&&*i.revisions.get(prefix).unwrap_or(&0)==revision&&i.files.contains_key(name)
    }
    pub(super) fn indexed_source(&self,prefix:&str,revision:u64)->bool{
        let Ok(i)=self.index.lock()else{return false;};
        !self.failed.load(Ordering::Relaxed)&&*i.revisions.get(prefix).unwrap_or(&0)==revision&&i.prefix_files.contains_key(prefix)
    }
    pub(super) fn indexed_candidates<'a>(&self,prefix:&str,revision:u64,names:impl IntoIterator<Item=&'a str>)->Vec<&'a str>{
        let Ok(i)=self.index.lock()else{return vec![];};
        if self.failed.load(Ordering::Relaxed)||*i.revisions.get(prefix).unwrap_or(&0)!=revision{return vec![];}
        names.into_iter().filter(|name|i.files.contains_key(*name)).collect()
    }
    fn lookup_indexed(&self,prefix:&str,revision:u64,name:&str)->bool{
        if self.indexed(prefix,revision,name){true}else{self.index_misses.fetch_add(1,Ordering::Relaxed);false}
    }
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
    fn get(&self,prefix:&str,revision:u64,name:&str)->Option<Arc<Vec<u8>>>{let mut i=self.index.lock().ok()?;if self.failed.load(Ordering::Relaxed)||*i.revisions.get(prefix).unwrap_or(&0)!=revision{return None;}let e=i.files.get(name)?.clone();let result=(||->Result<(Vec<u8>,SystemTime,u64)>{let p=self.root.join(name);let meta=fs::symlink_metadata(&p)?;ensure!(meta.is_file()&&!meta.file_type().is_symlink()&&meta.len()==e.size,"invalid parent block file");let mut buf=Vec::new();File::open(p)?.take(HEADER+block_limit(name)+1).read_to_end(&mut buf)?;ensure!(buf.len() as u64==e.size&&buf.len()>32,"parent block size");let data=&buf[32..];ensure!(checksum(name,data)==buf[..32]&&source_age(data,self.ttl).is_some(),"parent block checksum/age");Ok((data.to_vec(),meta.modified()?,source_timestamp(data).context("parent block timestamp")?))})();match result{Ok((data,modified,ms))=>{let e=i.files.get_mut(name)?;e.access=Instant::now();e.modified=modified;e.source_ms=Some(ms);self.hits.fetch_add(1,Ordering::Relaxed);Some(Arc::new(data))},Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);self.delete(&mut i,name);None}}}
    fn put(&self,prefix:&str,revision:u64,name:&str,data:&[u8])->bool{let Ok(mut i)=self.index.lock()else{return false};let size=data.len() as u64+HEADER;if self.failed.load(Ordering::Relaxed)||*i.revisions.get(prefix).unwrap_or(&0)!=revision||size>HEADER+block_limit(name)||size>self.quota||source_age(data,self.ttl).is_none(){return false;}if self.reserve.is_some_and(|reserve|!free_space_allows(available_bytes(&self.root),reserve,size)){self.space_skips.fetch_add(1,Ordering::Relaxed);return false;}if !self.delete(&mut i,name){return false;}while i.files.len()>=self.entry_limit||i.bytes>self.quota-size{if !self.evict(&mut i){return false;}}
        let result=(||->Result<SystemTime>{let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(&self.root)?;f.write_all(&checksum(name,data))?;f.write_all(data)?;f.as_file().sync_all()?;ensure!(source_age(data,self.ttl).is_some(),"expired parent before commit");let modified=f.as_file().metadata()?.modified()?;f.persist_noclobber(self.root.join(name)).map_err(|_|anyhow!("parent block collision"))?;File::open(&self.root)?.sync_all()?;Ok(modified)})();match result{Ok(modified)=>{i.bytes+=size;i.insert_file(name.to_owned(),Entry{size,access:Instant::now(),modified,source_ms:source_timestamp(data)});self.writes.fetch_add(1,Ordering::Relaxed);true},Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);self.failed.store(true,Ordering::Relaxed);false}}}
    fn invalidate(&self,prefix:&str)->Result<usize>{let mut i=self.index.lock().map_err(|_|anyhow!("parent cache lock"))?;ensure!(!self.failed.load(Ordering::Relaxed),"parent disk unavailable");ensure!(i.revisions.contains_key(prefix)||i.revisions.len()<MAX_REVISIONS,"parent revision cap");let revision=i.revisions.get(prefix).copied().unwrap_or(0).checked_add(1).context("parent revision overflow")?;let name=format!("{prefix}.rev");let data=revision.to_le_bytes();
        // Commit tombstone before deleting data. Even a crash after the rename
        // cannot make the previous generation addressable on restart.
        let result=(||->Result<()>{let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(&self.root)?;f.write_all(&checksum(&name,&data))?;f.write_all(&data)?;f.as_file().sync_all()?;f.persist(self.root.join(name)).map_err(|_|anyhow!("parent revision commit"))?;File::open(&self.root)?.sync_all()?;Ok(())})();if let Err(e)=result{self.failed.store(true,Ordering::Relaxed);self.errors.fetch_add(1,Ordering::Relaxed);return Err(e);}i.revisions.insert(prefix.to_owned(),revision);let names=i.files.keys().filter(|n|n.starts_with(prefix)).cloned().collect::<Vec<_>>();let removed=names.iter().filter(|n|self.delete(&mut i,n)).count();ensure!(removed==names.len(),"parent revision committed; old block cleanup failed");Ok(removed)
    }
    pub(super) async fn lookup(self:&Arc<Self>,prefix:String,revision:u64,name:String)->Option<Arc<Vec<u8>>>{if !self.lookup_indexed(&prefix,revision,&name){return None;}let disk=self.clone();let permit=disk.io.clone().acquire_owned().await.ok()?;tokio::task::spawn_blocking(move||{let _p=permit;disk.get(&prefix,revision,&name)}).await.ok().flatten()}
    pub(super) async fn store(self:&Arc<Self>,prefix:String,revision:u64,name:String,data:Arc<Vec<u8>>)->bool{let disk=self.clone();let Ok(permit)=disk.io.clone().acquire_owned().await else{return false};tokio::task::spawn_blocking(move||{let _p=permit;disk.put(&prefix,revision,&name,&data)}).await.unwrap_or(false)}
    pub(super) async fn lookup_exact(self:&Arc<Self>,prefix:String,revision:u64,name:String)->Option<Arc<Vec<u8>>>{if !self.lookup_indexed(&prefix,revision,&name){return None;}let disk=self.clone();let permit=disk.io.clone().try_acquire_owned().ok()?;tokio::task::spawn_blocking(move||{let _p=permit;disk.get(&prefix,revision,&name)}).await.ok().flatten()}
    pub(super) async fn store_exact(self:&Arc<Self>,prefix:String,revision:u64,name:String,data:Arc<Vec<u8>>)->bool{let disk=self.clone();let Ok(permit)=disk.io.clone().try_acquire_owned() else{return false};tokio::task::spawn_blocking(move||{let _p=permit;disk.put(&prefix,revision,&name,&data)}).await.unwrap_or(false)}
    pub(super) async fn refresh(self:&Arc<Self>,prefix:String)->Result<usize>{let disk=self.clone();let permit=disk.io.clone().acquire_owned().await?;tokio::task::spawn_blocking(move||{let _p=permit;disk.invalidate(&prefix)}).await?}
    pub(super) fn stats(&self)->serde_json::Value{let i=self.index.lock().unwrap();serde_json::json!({"available":!self.failed.load(Ordering::Relaxed),"entries":i.files.len(),"bytes":i.bytes,"quota_bytes":if self.quota==u64::MAX{None}else{Some(self.quota)},"unlimited":self.quota==u64::MAX,"reserve_bytes":self.reserve,"available_bytes":self.reserve.and_then(|_|available_bytes(&self.root)),"space_skips":self.space_skips.load(Ordering::Relaxed),"index_misses":self.index_misses.load(Ordering::Relaxed),"max_entries":self.entry_limit,"hits":self.hits.load(Ordering::Relaxed),"writes":self.writes.load(Ordering::Relaxed),"errors":self.errors.load(Ordering::Relaxed)})}
}
#[cfg(test)]mod tests{
    use super::*;
    #[tokio::test]
    async fn known_absent_parent_disk_keys_never_wait_for_io(){
        let root=tempfile::tempdir().unwrap();
        let disk=ParentDisk::test_open(root.path().join("parent"),16*1024*1024,Duration::from_secs(30));
        let prefix=source_prefix(None,&[9;32]);let tile=map_tile_render_gpu::tile::Tile::new(14,1,1).unwrap();
        let name=block_name(&prefix,&[1;32],&[2;32],0,tile);
        let _all=disk.io.clone().acquire_many_owned(4).await.unwrap();
        let start=Instant::now();
        for _ in 0..256{
            assert!(tokio::time::timeout(Duration::from_millis(100),disk.lookup(prefix.clone(),0,name.clone())).await.unwrap().is_none());
        }
        let elapsed=start.elapsed();
        assert_eq!(disk.stats()["index_misses"],256);
        assert_eq!(disk.stats()["hits"],0);
        assert!(!disk.indexed_source(&prefix,0));
        println!("NEGATIVE DISK INDEX PASS: 256 missing keys with all disk workers occupied, {:.3}ms, no worker acquisition",elapsed.as_secs_f64()*1000.);
    }

    fn block()->Vec<u8>{let mut b=now_ms().unwrap().to_le_bytes().to_vec();b.extend([1,0,0,0,0]);b}
    #[test]fn exact_unlimited_still_requires_free_space_and_fences_old_entries(){
        assert!(!free_space_allows(None,5,1));assert!(!free_space_allows(Some(5),5,1));assert!(free_space_allows(Some(6),5,1));assert!(!free_space_allows(Some(u64::MAX),u64::MAX,1));
        let t=tempfile::tempdir().unwrap();let root=t.path().join("exact");let ttl=Duration::from_secs(30);
        let prefix=source_prefix(Some("one"),&[1;32]);let name=exact_name(&prefix,0,"1234567890abcdef",b"key");
        assert!(owned(&name));let data=block();
        let d=ParentDisk::open_policy(root.clone(),u64::MAX,ttl,EXACT_ENTRIES,Some(u64::MAX)).unwrap();
        assert!(!d.put(&prefix,0,&name,&data));assert!(d.get(&prefix,0,&name).is_none());drop(d);
        let d=ParentDisk::open_policy(root.clone(),u64::MAX,ttl,EXACT_ENTRIES,None).unwrap();
        assert!(d.put(&prefix,0,&name,&data));assert_eq!(&*d.get(&prefix,0,&name).unwrap(),&data);drop(d);
        let d=ParentDisk::open_policy(root.clone(),u64::MAX,ttl,EXACT_ENTRIES,None).unwrap();
        assert_eq!(&*d.get(&prefix,0,&name).unwrap(),&data);assert_eq!(d.invalidate(&prefix).unwrap(),1);assert!(!d.put(&prefix,0,&name,&data));
    }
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
