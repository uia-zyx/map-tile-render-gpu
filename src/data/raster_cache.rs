//! Opt-in private source cache for standalone GeoTIFF/COG. No client path is used.
//! A one-process directory and per-warp async lock fence concurrent fresh writes.
use anyhow::{ensure,Result};
use sha2::{Digest,Sha256};
use std::{collections::HashMap,fs::{self,File,OpenOptions},io::{Read,Write},path::{Path,PathBuf},sync::{Arc,Mutex,OnceLock,Weak,atomic::{AtomicU64,Ordering}},time::{Duration,SystemTime}};
const MARKER:&str="map-raster-window-cache-v1\n";
const MAX:usize=32*1024*1024;
const RAM:usize=32*1024*1024;
const ENTRIES:usize=8192;
fn hash(parts:&[&[u8]])->String { let mut h=Sha256::new();for p in parts{h.update((p.len() as u64).to_le_bytes());h.update(p);}h.finalize().iter().map(|b|format!("{b:02x}")).collect() }
fn owned(n:&str)->bool{n.len()==68&&n.ends_with(".bin")&&n.as_bytes()[..64].iter().copied().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))}
fn young(t:SystemTime,ttl:Duration)->bool{t.elapsed().is_ok_and(|d|d<ttl)}
struct Entry{len:u64,at:SystemTime,ram:Option<Arc<Vec<u8>>>}
#[derive(Default)]struct State{entries:HashMap<String,Entry>,bytes:u64,ram:usize}
pub struct Cache{dir:PathBuf,_lock:File,ttl:Duration,quota:u64,epoch:String,state:Mutex<State>,locks:Mutex<HashMap<String,Weak<tokio::sync::Mutex<()>>>>,ram_hits:AtomicU64,disk_hits:AtomicU64,warps:AtomicU64,derived:AtomicU64}
static CACHE:OnceLock<Option<Cache>>=OnceLock::new();
pub fn configured()->bool{std::env::var("MAP_PUBLIC_VIEWER").as_deref()!=Ok("1")&&std::env::var_os("MAP_RASTER_SOURCE_CACHE_DIR").is_some_and(|p|!p.is_empty())}
pub fn cache()->Option<&'static Cache>{
 if !configured(){return None}
 CACHE.get_or_init(||match Cache::open(){Ok(c)=>Some(c),Err(_)=>{tracing::warn!(target: "map_tile_render_gpu::raster_cache", "raster source cache unavailable; using online GDAL");None}}).as_ref()
}
fn num(key:&str,default:u64,min:u64,max:u64)->Result<u64>{let n=std::env::var(key).ok().map_or(Ok(default),|v|v.parse::<u64>())?;ensure!((min..=max).contains(&n),"invalid cache limit");Ok(n)}
impl Cache{
 fn open()->Result<Self>{
  let path=PathBuf::from(std::env::var("MAP_RASTER_SOURCE_CACHE_DIR")?);
  let ttl=Duration::from_secs(num("MAP_RASTER_SOURCE_CACHE_TTL_SECS",300,1,86400)?);
  let quota=num("MAP_RASTER_SOURCE_CACHE_MAX_MIB",512,32,16384)?*1024*1024;
  let epoch=std::env::var("MAP_RASTER_SOURCE_CACHE_EPOCH")?;
  ensure!(!epoch.is_empty()&&epoch.len()<=128&&!epoch.chars().any(char::is_control),"invalid raster epoch");
  if !path.exists(){let mut b=fs::DirBuilder::new();#[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}b.create(&path)?;}
  let m=fs::symlink_metadata(&path)?;ensure!(m.is_dir()&&!m.file_type().is_symlink(),"private cache directory required");
  #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;ensure!(m.permissions().mode()&0o077==0,"cache directory mode must be 0700");}
  let dir=path.canonicalize()?;
  let marker=dir.join(".format");
  if !marker.exists(){ensure!(fs::read_dir(&dir)?.next().is_none(),"unmarked cache directory must be empty");let mut f=OpenOptions::new().create_new(true).write(true).open(&marker)?;f.write_all(MARKER.as_bytes())?;f.sync_all()?;}
  let m=fs::symlink_metadata(&marker)?;ensure!(m.is_file()&&m.len()==MARKER.len() as u64&&fs::read_to_string(&marker)?==MARKER,"invalid marker");
  let lp=dir.join(".lock");if let Ok(m)=fs::symlink_metadata(&lp){ensure!(m.is_file(),"invalid lock");}
  let lock=OpenOptions::new().create(true).read(true).write(true).truncate(false).open(lp)?;lock.try_lock()?;
  let mut state=State::default();
  for (i,e) in fs::read_dir(&dir)?.enumerate(){ensure!(i<2*ENTRIES+64,"cache directory too large");let e=e?;let n=e.file_name().to_string_lossy().into_owned();let m=fs::symlink_metadata(e.path())?;if !m.is_file(){continue}if n.starts_with(".raster-tmp-")&&n.len()==24&&n.as_bytes()[12..].iter().copied().all(|b|b.is_ascii_alphanumeric()){fs::remove_file(e.path())?;continue}if !owned(&n){continue}let at=m.modified()?;if m.len()<=32||m.len()>MAX as u64+32||!young(at,ttl){fs::remove_file(e.path())?;continue}state.bytes+=m.len();state.entries.insert(n,Entry{len:m.len(),at,ram:None});}
  let c=Self{dir,_lock:lock,ttl,quota,epoch,state:Mutex::new(state),locks:Mutex::new(HashMap::new()),ram_hits:AtomicU64::new(0),disk_hits:AtomicU64::new(0),warps:AtomicU64::new(0),derived:AtomicU64::new(0)};
  {let mut s=c.state.lock().unwrap();while s.bytes>quota||s.entries.len()>ENTRIES{ensure!(c.evict(&mut s),"cache quota");}}
  Ok(c)
 }
 pub fn key(&self,revision:&str,params:&[u8])->String{hash(&[MARKER.as_bytes(),self.epoch.as_bytes(),revision.as_bytes(),params])}
 pub fn lock(&self,key:&str)->Arc<tokio::sync::Mutex<()>>{let mut map=self.locks.lock().unwrap();map.retain(|_,v|v.strong_count()>0);if let Some(lock)=map.get(key).and_then(Weak::upgrade){return lock}let lock=Arc::new(tokio::sync::Mutex::new(()));map.insert(key.to_owned(),Arc::downgrade(&lock));lock}
 fn remove(&self,s:&mut State,n:&str)->bool{if let Err(e)=fs::remove_file(self.dir.join(n)){if e.kind()!=std::io::ErrorKind::NotFound{return false}}if let Some(e)=s.entries.remove(n){s.bytes-=e.len;s.ram-=e.ram.map_or(0,|v|v.len());}true}
 fn evict(&self,s:&mut State)->bool{let n=s.entries.iter().min_by_key(|(_,e)|e.at).map(|(n,_)|n.clone());n.is_some_and(|n|self.remove(s,&n))}
 fn promote(s:&mut State,n:&str,data:Arc<Vec<u8>>){while s.ram+data.len()>RAM{let other=s.entries.iter().filter(|(_,e)|e.ram.is_some()).min_by_key(|(_,e)|e.at).map(|(n,_)|n.clone());let Some(other)=other else{return};s.ram-=s.entries.get_mut(&other).unwrap().ram.take().unwrap().len();}if let Some(e)=s.entries.get_mut(n){s.ram+=data.len();e.ram=Some(data);}}
 pub fn forget(&self,key:&str){self.remove(&mut self.state.lock().unwrap(),&format!("{key}.bin"));}
 pub fn get(&self,key:&str)->Option<Arc<Vec<u8>>>{
  let n=format!("{key}.bin");let mut s=self.state.lock().unwrap();let e=s.entries.get(&n)?;if !young(e.at,self.ttl){self.remove(&mut s,&n);return None}
  if let Some(data)=&e.ram{self.ram_hits.fetch_add(1,Ordering::Relaxed);return Some(data.clone())}
  let result=(||->Result<Vec<u8>>{let path=self.dir.join(&n);let m=fs::symlink_metadata(&path)?;ensure!(m.is_file()&&m.len()==e.len,"invalid entry");let mut data=Vec::new();File::open(path)?.take(MAX as u64+33).read_to_end(&mut data)?;ensure!(data.len() as u64==e.len&&data.len()>32,"invalid size");let payload=data.split_off(32);let mut h=Sha256::new();h.update(key.as_bytes());h.update(&payload);ensure!(data.as_slice()==&h.finalize()[..],"checksum mismatch");Ok(payload)})();
  match result{Ok(data)=>{let data=Arc::new(data);self.disk_hits.fetch_add(1,Ordering::Relaxed);Self::promote(&mut s,&n,data.clone());Some(data)},Err(_)=>{self.remove(&mut s,&n);None}}
 }
 pub fn put(&self,key:&str,data:&[u8]){
  if data.is_empty()||data.len()>MAX{return}let n=format!("{key}.bin");let len=data.len() as u64+32;let mut s=self.state.lock().unwrap();
  if !self.remove(&mut s,&n){return}while s.bytes+len>self.quota||s.entries.len()>=ENTRIES{if !self.evict(&mut s){return}}
  let result=(||->Result<SystemTime>{let mut f=tempfile::Builder::new().prefix(".raster-tmp-").rand_bytes(12).tempfile_in(&self.dir)?;let mut h=Sha256::new();h.update(key.as_bytes());h.update(data);f.write_all(&h.finalize())?;f.write_all(data)?;f.as_file().sync_all()?;let at=f.as_file().metadata()?.modified()?;f.persist_noclobber(self.dir.join(&n))?;Ok(at)})();
  if let Ok(at)=result{s.bytes+=len;s.entries.insert(n.clone(),Entry{len,at,ram:None});Self::promote(&mut s,&n,Arc::new(data.to_vec()));}
 }
 pub fn warp(&self){self.warps.fetch_add(1,Ordering::Relaxed);}
 pub fn derive(&self){self.derived.fetch_add(1,Ordering::Relaxed);}
 fn stats(&self)->serde_json::Value{let s=self.state.lock().unwrap();serde_json::json!({"enabled":true,"ttl_seconds":self.ttl.as_secs(),"disk_bytes":s.bytes,"ram_bytes":s.ram,"entries":s.entries.len(),"ram_hits":self.ram_hits.load(Ordering::Relaxed),"disk_hits":self.disk_hits.load(Ordering::Relaxed),"warps_started":self.warps.load(Ordering::Relaxed),"derivations_started":self.derived.load(Ordering::Relaxed)})}
}
pub fn stats()->serde_json::Value{cache().map(Cache::stats).unwrap_or_else(||serde_json::json!({"enabled":false}))}
// Conservative local revision. Unix ctime catches in-place changes even when
// mtime is restored; identity includes inode/device, mtime and size. External
// TIFF sidecars and unsupported formats bypass cache entirely.
pub fn revision(path:&Path)->Option<String>{
 #[cfg(not(unix))]{let _=path;None}
 #[cfg(unix)]{
 use std::os::unix::fs::MetadataExt;
 if !matches!(path.extension()?.to_str()?.to_ascii_lowercase().as_str(),"tif"|"tiff"){return None}
 let stem=path.file_stem()?.to_str()?.to_ascii_lowercase();let name=path.file_name()?.to_str()?.to_ascii_lowercase();
 for (i,e) in fs::read_dir(path.parent()?).ok()?.enumerate(){if i>4096{return None}let e=e.ok()?;let n=e.file_name().to_str()?.to_ascii_lowercase();if n!=name&&(n.starts_with(&format!("{name}."))||n.starts_with(&format!("{stem}."))){return None}}
 let m=fs::metadata(path).ok()?;if !m.is_file(){return None}
 let signature=format!("{:?}|{}|{}|{}|{}|{}|{}|{}",path,m.dev(),m.ino(),m.len(),m.mtime(),m.mtime_nsec(),m.ctime(),m.ctime_nsec());Some(hash(&[signature.as_bytes()]))
 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_managed_file_quota_evicts_without_touching_unowned_files() {
        let temp=tempfile::tempdir().unwrap();
        let dir=temp.path().to_path_buf();
        let unrelated=dir.join("operator.txt");
        fs::write(&unrelated,b"unchanged").unwrap();
        // Small deterministic quota uses the real production admission,
        // checksum and eviction implementation without allocating large TIFFs.
        let cache=Cache{
            _lock:File::create(dir.join(".lock")).unwrap(),dir:dir.clone(),
            ttl:Duration::from_secs(60),quota:192,epoch:"unit-fixture".into(),
            state:Mutex::new(State::default()),locks:Mutex::new(HashMap::new()),
            ram_hits:AtomicU64::new(0),disk_hits:AtomicU64::new(0),
            warps:AtomicU64::new(0),derived:AtomicU64::new(0),
        };
        let keys=(0..4).map(|i|cache.key("revision",&[i])).collect::<Vec<_>>();
        let data=vec![42u8;64]; // 64 payload + 32 checksum = 96 bytes
        for key in &keys {
            cache.put(key,&data);
            assert_eq!(cache.get(key).unwrap().as_slice(),data.as_slice());
            let actual=fs::read_dir(&dir).unwrap().map(|e|e.unwrap())
                .filter(|e|owned(&e.file_name().to_string_lossy()))
                .map(|e|e.metadata().unwrap().len()).sum::<u64>();
            let state=cache.state.lock().unwrap();
            assert!(actual<=192);
            assert_eq!(actual,state.bytes);
            assert!(state.entries.len()<=2);
            assert!(state.ram<=128);
        }
        let state=cache.state.lock().unwrap();
        assert_eq!(state.entries.len(),2);
        assert_eq!(state.bytes,192);
        assert_eq!(fs::read(&unrelated).unwrap(),b"unchanged");
    }

    #[test]
    fn aged_ram_entry_is_not_returned_even_when_file_bytes_are_intact() {
        let temp=tempfile::tempdir().unwrap();
        let dir=temp.path().to_path_buf();
        let cache=Cache{
            _lock:File::create(dir.join(".lock")).unwrap(),dir:dir.clone(),
            ttl:Duration::from_secs(3),quota:1024,epoch:"unit-fixture".into(),
            state:Mutex::new(State::default()),locks:Mutex::new(HashMap::new()),
            ram_hits:AtomicU64::new(0),disk_hits:AtomicU64::new(0),
            warps:AtomicU64::new(0),derived:AtomicU64::new(0),
        };
        let key=cache.key("revision",b"window");
        cache.put(&key,b"raw source");
        assert_eq!(cache.get(&key).unwrap().as_slice(),b"raw source");
        let name=format!("{key}.bin");
        {
            let mut s=cache.state.lock().unwrap();
            s.entries.get_mut(&name).unwrap().at=SystemTime::now()-Duration::from_secs(4);
            assert!(s.entries.get(&name).unwrap().ram.is_some());
        }
        assert!(cache.get(&key).is_none());
        assert!(!dir.join(name).exists());
        assert_eq!(cache.state.lock().unwrap().bytes,0);
    }
}
