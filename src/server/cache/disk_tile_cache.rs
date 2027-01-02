//! Opt-in persistent complete composite PNG cache. A private, marked
//! directory is owned by one renderer process; no arbitrary path cleanup.
//! Age is insertion time or oldest reused query result (not most recent read).
use super::{tile_cache::{Key,TilePngCache}, App};
use anyhow::{anyhow, ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak, atomic::{AtomicBool,AtomicU64,Ordering}},
    time::{Duration, Instant, SystemTime},
};
const MAGIC: &str = "Map Tile Studio: complete tile cache v1\n";
const MARKER: &str = ".map-cache-format";
const LOCK: &str = ".map-cache-lock";
const TMP_PREFIX: &str = ".map-tmp-";
const MAX_ENTRIES: usize = 8192;
const MAX_FILE: u64 = 5 * 1024 * 1024;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const HEADER_BYTES: u64 = 32;
const MAX_SCOPE_COUNTERS:usize=16384;
fn free_space_allows(available:Option<u64>,reserve:u64,size:u64)->bool{
    available.is_some_and(|free|reserve.checked_add(size).is_some_and(|need|free>=need))
}
#[cfg(unix)]
fn available_bytes(path:&Path)->Option<u64>{
    use std::{ffi::CString,os::unix::ffi::OsStrExt};
    let path=CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat=std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe{libc::statvfs(path.as_ptr(),stat.as_mut_ptr())}!=0{return None}
    let stat=unsafe{stat.assume_init()};
    (stat.f_bavail as u64).checked_mul(stat.f_frsize as u64)
}
#[cfg(not(unix))]
fn available_bytes(_: &Path)->Option<u64>{None}


fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes { write!(&mut out, "{b:02x}").unwrap(); }
    out
}
fn hash(bytes: &[u8]) -> String { hex(&Sha256::digest(bytes)) }
fn part(h: &mut Sha256, data: &[u8]) {
    h.update((data.len() as u64).to_le_bytes());
    h.update(data);
}
fn digest_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    // Preserve exact cache identity while avoiding unoptimized SHA-256 startup
    // costs for hundreds of MiB debug executables. ring is already used by rustls.
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
    }
    Ok(hex(hash.finish().as_ref()))
}
fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn owned_entry(s: &str) -> bool {
    s.strip_suffix(".bin").and_then(|x| x.split_once('.')).is_some_and(|(a,b)| hex64(a) && hex64(b))
}
fn owned_temp(s: &str) -> bool {
    s.strip_prefix(TMP_PREFIX).is_some_and(|p| p.len() == 12 && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}
fn fresh(at: SystemTime, ttl: Duration) -> bool {
    at.elapsed().is_ok_and(|age| age < ttl)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Write, ReadWrite }
impl Mode {
    fn label(self) -> &'static str { match self { Self::Write => "write", Self::ReadWrite => "read-write" } }
}
#[derive(Clone)]
struct Entry { size:u64, at:SystemTime }
#[derive(Default)]
struct Index {
    entries: HashMap<String,Entry>,
    bytes:u64,
    count:usize,
    // Unlimited disk mode does not keep a metadata record per tile in RAM.
    // Scope counters are reporting only; when the reporting bound is reached
    // unknown scope totals are omitted rather than limiting data admission.
    scopes:HashMap<String,(usize,u64)>,
    scopes_complete:bool,
    hits:u64, misses:u64, writes:u64, errors:u64,
    space_skips:u64,
}

pub(super) struct DiskCache {
    root:PathBuf, _lock:File, namespace:String, mode:Mode, quota:u64, reserve:Option<u64>, ttl:Duration,
    index:Mutex<Index>, io:Arc<tokio::sync::Semaphore>, generation:AtomicU64, degraded:AtomicBool, l1_enabled:bool, l1_hits:AtomicU64, l1_promotions:AtomicU64, flights:Mutex<HashMap<String,Weak<tokio::sync::Mutex<()>>>>,
}
#[derive(Clone)]
pub(super) struct Binding {
    cache:Arc<DiskCache>, scope:String,
}
impl DiskCache {
    /// Invalid settings are explicit startup errors; an unavailable cache
    /// directory or a second process degrades to the existing online path.
    pub(super) fn configured(config:&Path, public:bool)->Result<Option<Arc<Self>>> {
        let mode = match std::env::var("MAP_DISK_TILE_CACHE_MODE").unwrap_or_else(|_|"off".into()).as_str() {
            "off"=>return Ok(None),
            "write"=>Mode::Write, "read-write"=>Mode::ReadWrite,
            _=>return Err(anyhow!("MAP_DISK_TILE_CACHE_MODE must be off, write or read-write")),
        };
        if public { return Ok(None); }
        let l1_enabled=match std::env::var("MAP_DISK_TILE_CACHE_L1").unwrap_or_else(|_|"1".into()).as_str(){
            "1"=>true,"0"=>false,_=>return Err(anyhow!("MAP_DISK_TILE_CACHE_L1 must be 0 or 1")),
        };
        let epoch=std::env::var("MAP_DISK_TILE_CACHE_EPOCH").unwrap_or_default();
        ensure!(!epoch.is_empty() && epoch.len()<=128 && !epoch.chars().any(char::is_control),
            "enabled disk tile cache requires MAP_DISK_TILE_CACHE_EPOCH (1..128 characters)");
        let quota=match std::env::var("MAP_DISK_TILE_CACHE_MAX_MIB").unwrap_or_else(|_|"unlimited".into()).as_str(){
            "unlimited"=>u64::MAX,
            _=>configured_number("MAP_DISK_TILE_CACHE_MAX_MIB",512,16,16384)?*1024*1024,
        };
        let reserve=if quota==u64::MAX{Some(configured_number("MAP_DISK_TILE_CACHE_RESERVE_MIB",5120,256,1048576)?*1024*1024)}else{None};
        let ttl = Duration::from_secs(configured_number("MAP_DISK_TILE_CACHE_TTL_SECS",30,1,86400)?);
        let path=PathBuf::from(std::env::var("MAP_DISK_TILE_CACHE_DIR").context("MAP_DISK_TILE_CACHE_DIR required")?);
        let result=(||->Result<Self>{
            // The namespace binds an exact engine build and base configuration.
            // No credential values are serialized into the cache metadata.
            let mut identity=Sha256::new();
            let executable=digest_file(&std::env::current_exe()?)?;
            let configuration=digest_file(config)?;
            for bytes in [epoch.as_bytes(), executable.as_bytes(), configuration.as_bytes()] {
                part(&mut identity,bytes);
            }
            // Source deadlines are encoded against this TTL. A changed
            // operator TTL must not re-age an existing mutable-data file.
            part(&mut identity,&ttl.as_secs().to_le_bytes());
            Self::open_policy(path, hex(&identity.finalize()), mode, quota, ttl,reserve)
        })();
        match result {
            Ok(mut cache)=>{cache.l1_enabled=l1_enabled;Ok(Some(Arc::new(cache)))},
            Err(_)=> {
                tracing::warn!(target: "map_tile_render_gpu::disk_tile_cache", "persistent tile cache unavailable; online rendering retained");
                Ok(None)
            }
        }
    }
    #[cfg(test)]
    fn open(root:PathBuf, namespace:String, mode:Mode, quota:u64, ttl:Duration)->Result<Self> {
        Self::open_policy(root,namespace,mode,quota,ttl,None)
    }
    fn open_policy(root:PathBuf, namespace:String, mode:Mode, quota:u64, ttl:Duration,reserve:Option<u64>)->Result<Self> {
        if !root.exists() {
            let mut builder=fs::DirBuilder::new();
            #[cfg(unix)] { use std::os::unix::fs::DirBuilderExt; builder.mode(0o700); }
            builder.create(&root)?;
        }
        let m=fs::symlink_metadata(&root)?;
        ensure!(m.is_dir()&&!m.file_type().is_symlink(),"cache directory must not be a symlink");
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            ensure!(m.permissions().mode()&0o077==0,"cache directory must be private (0700)");
        }
        let root=root.canonicalize()?;
        let marker=root.join(MARKER);
        if !marker.exists() {
            ensure!(fs::read_dir(&root)?.next().is_none(),"unmarked cache directory must be empty");
            let mut f=OpenOptions::new().create_new(true).write(true).open(&marker)?;
            f.write_all(MAGIC.as_bytes())?; f.sync_all()?;
        }
        let marker_meta=fs::symlink_metadata(&marker)?;
        ensure!(marker_meta.is_file()&&!marker_meta.file_type().is_symlink()&&marker_meta.len()==MAGIC.len() as u64,
            "invalid cache marker");
        ensure!(fs::read_to_string(&marker)?==MAGIC,"unknown cache format");
        let lp=root.join(LOCK);
        if let Ok(meta)=fs::symlink_metadata(&lp) {
            ensure!(meta.is_file()&&!meta.file_type().is_symlink(),"invalid cache lock file");
        }
        let lock=OpenOptions::new().create(true).read(true).write(true).truncate(false).open(lp)?;
        lock.try_lock().map_err(|_|anyhow!("cache already in use"))?;
        let mut state=Index{scopes_complete:true,..Index::default()};
        for (i,item) in fs::read_dir(&root)?.enumerate() {
            ensure!(quota==u64::MAX||i<2*MAX_ENTRIES+64,"finite cache directory entry bound exceeded");
            let item=item?;
            let name=item.file_name();
            let Some(name)=name.to_str() else {continue};
            let meta=fs::symlink_metadata(item.path())?;
            if !meta.is_file() || meta.file_type().is_symlink() { continue; }
            if owned_temp(name) {
                // A killed process may leave one uncommitted managed tempfile.
                fs::remove_file(item.path())?; continue
            }
            if !owned_entry(name) {continue}
            let at=meta.modified()?;
            if meta.len()<HEADER_BYTES+8 || meta.len()>MAX_FILE || !fresh(at,ttl) {
                fs::remove_file(item.path())?; continue
            }
            state.bytes=state.bytes.checked_add(meta.len()).context("disk cache size overflow")?;
            state.count+=1;
            if quota==u64::MAX{Self::scope_insert(&mut state,name,meta.len());}
            else{state.entries.insert(name.to_owned(),Entry{size:meta.len(),at});}
        }
        let cache=Self{root,_lock:lock,namespace,mode,quota,reserve,ttl,index:Mutex::new(state),io:Arc::new(tokio::sync::Semaphore::new(4)),generation:AtomicU64::new(0),degraded:AtomicBool::new(false),l1_enabled:true,l1_hits:AtomicU64::new(0),l1_promotions:AtomicU64::new(0),flights:Mutex::new(HashMap::new())};
        {
            let mut i=cache.index.lock().unwrap();
            while i.bytes>quota || i.entries.len()>MAX_ENTRIES {
                ensure!(cache.evict(&mut i),"could not enforce disk cache quota");
            }
        }
        Ok(cache)
    }
    /// Root 3D demo only: its layers are in-memory GeoJSON loaded at startup.
    /// Bind exact decoded source bytes, not a path or unversioned SQL source.
    pub(super) fn bind_static_oblique(self:&Arc<Self>, identities:&[[u8;32]])->Option<Binding>{
        if identities.is_empty(){return None;}
        let mut h=Sha256::new();
        part(&mut h,self.namespace.as_bytes());
        part(&mut h,b"root-static-oblique-v1");
        for identity in identities{part(&mut h,identity);}
        Some(Binding{cache:self.clone(),scope:hex(&h.finalize())})
    }
    pub(super) fn bind(self:&Arc<Self>, app:&App, draft:&map_tile_render_gpu::project::ProjectDraft, revision:Option<&str>)->Option<Binding> {
        // A non-versioned/damaged project is never admitted to persistent storage.
        let revision=revision?;
        let project=app.project_slug.as_ref()?;
        let mut h=Sha256::new();
        for v in [self.namespace.as_str(),project.as_str(),revision,app.backend.as_str(),app.adapter.as_deref().unwrap_or("")] {
            part(&mut h,v.as_bytes());
        }
        // Canonical JSON includes materialized style, filters and complete
        // layer order. Revisions survive restarts, while saves/rollbacks rotate.
        let bytes=serde_json::to_vec(&serde_json::to_value(draft).ok()?).ok()?;
        part(&mut h,&bytes);
        for file in &app.shared_store_files{part(&mut h,file.fingerprint.as_bytes());}
        part(&mut h,map_tile_render_gpu::labels::historical_font_fingerprint());
        if app.layers.iter().any(super::source_cache::overview_projection_policy){
            // Old rendered PNGs differ only for affected overview projects.
            // Keep their files intact; select a new namespace, never re-age
            // a stale full-detail image or invalidate raw parent storage.
            part(&mut h,b"overview-screen-simplification-v1");
        }
        // Operator source generation must rotate persistent PNGs as well.
        if app.layers.iter().any(|layer|layer.dsn.is_some()){part(&mut h,&app.source_cache.source_epoch());}
        for layer in &app.layers {
            // Vector MBTiles is a configured immutable-at-runtime source.
            // Persisted namespaces need a dedicated source revision contract.
            if layer.cfg.vector_mbtiles.is_some()||layer.cfg.raster_mbtiles.is_some()||layer.cfg.source_store.is_some(){return None;}
            if let Some(dsn)=layer.dsn.as_deref() {
                let db:tokio_postgres::Config=dsn.parse().ok()?;
                db.get_user()?; // implicit OS roles are not a stable persistent namespace
                // Distinguish endpoints, roles, schemas/options; never hash
                // password values or expose a connection string.
                let visible_identity=format!("{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
                    db.get_hosts(),db.get_hostaddrs(),db.get_ports(),db.get_user(),db.get_dbname(),db.get_options());
                part(&mut h,visible_identity.as_bytes());
            }
            if let Some(path)=&layer.cfg.path {
                let meta=fs::metadata(path).ok()?;
                part(&mut h,format!("{:?}|{}|{:?}",path,meta.len(),meta.modified().ok()?).as_bytes());
            }
        }
        Some(Binding{cache:self.clone(),scope:hex(&h.finalize())})
    }
    fn scope_insert(i:&mut Index,name:&str,size:u64){
        let Some(scope)=name.get(..64)else{return};
        if let Some(total)=i.scopes.get_mut(scope){total.0+=1;total.1=total.1.saturating_add(size);}
        else if i.scopes.len()<MAX_SCOPE_COUNTERS && i.scopes_complete{i.scopes.insert(scope.to_owned(),(1,size));}
        else{i.scopes_complete=false;}
    }
    fn unlimited(&self)->bool{self.quota==u64::MAX}
    fn entry(&self,i:&Index,name:&str)->Option<Entry>{
        if self.unlimited(){
            let meta=fs::symlink_metadata(self.root.join(name)).ok()?;
            if !meta.is_file()||meta.file_type().is_symlink(){return None;}
            Some(Entry{size:meta.len(),at:meta.modified().ok()?})
        }else{i.entries.get(name).cloned()}
    }
    fn delete(&self,i:&mut Index,name:&str)->bool {
        let Some(entry)=self.entry(i,name) else {return true};
        match fs::remove_file(self.root.join(name)) {
            Ok(())=>{},
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},
            Err(_)=>{i.errors+=1; self.degraded.store(true,Ordering::Relaxed); return false}
        }
        i.bytes=i.bytes.saturating_sub(entry.size);
        i.count=i.count.saturating_sub(1);
        if self.unlimited(){
            if let Some(scope)=name.get(..64){if let Some(total)=i.scopes.get_mut(scope){
                total.0=total.0.saturating_sub(1);total.1=total.1.saturating_sub(entry.size);
                if total.0==0{i.scopes.remove(scope);}
            }}
        }else{i.entries.remove(name);}
        true
    }
    fn evict(&self,i:&mut Index)->bool {
        let oldest=i.entries.iter().min_by_key(|(_,e)|e.at).map(|(n,_)|n.clone());
        oldest.is_some_and(|n|self.delete(i,&n))
    }
    fn get(&self,name:&str)->(Option<Arc<Vec<u8>>>,&'static str){
        let (data,reason,_)=self.get_timed(name);(data,reason)
    }
    fn get_timed(&self, name:&str)->(Option<Arc<Vec<u8>>>,&'static str,Option<(SystemTime,u64)>) {
        let (entry,generation)={
            let Ok(mut i)=self.index.lock() else{return (None,"lock_error",None)};
            if self.degraded.load(Ordering::Relaxed){return (None,"degraded",None);}
            let Some(entry)=self.entry(&i,name) else {i.misses+=1; return (None,"missing",None)};
            if entry.size<HEADER_BYTES+8||entry.size>MAX_FILE||!fresh(entry.at,self.ttl) {
                self.delete(&mut i,name); i.misses+=1; return (None,"expired",None);
            }
            (entry,self.generation.load(Ordering::Acquire))
        };
        // Bounded blocking workers read different files concurrently;
        // never serialize all disk reads/checksums under the index mutex.
        let result=(||->Result<Vec<u8>>{
            let path=self.root.join(name);
            let meta=fs::symlink_metadata(&path)?;
            ensure!(meta.is_file()&&!meta.file_type().is_symlink()&&meta.len()==entry.size,"invalid cache file");
            let mut bytes=Vec::new();
            File::open(path)?.take(MAX_FILE+1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64==entry.size,"cache size mismatch");
            let payload=bytes.get(HEADER_BYTES as usize..).context("cache header")?;
            ensure!(payload.starts_with(PNG_MAGIC),"cache PNG signature");
            let mut check=Sha256::new();
            part(&mut check,name.as_bytes()); check.update(payload);
            ensure!(&bytes[..HEADER_BYTES as usize]==&check.finalize()[..],"cache checksum mismatch");
            Ok(payload.to_vec())
        })();
        let Ok(mut i)=self.index.lock()else{return (None,"lock_error",None)};
        if generation!=self.generation.load(Ordering::Acquire)||self.degraded.load(Ordering::Relaxed){
            i.misses+=1;return (None,"generation_changed",None);
        }
        // If another worker replaced the file during the read, do not
        // remove that new copy or serve an expired/old read.
        if self.entry(&i,name).is_none_or(|current|current.at!=entry.at||current.size!=entry.size){
            i.misses+=1;return (None,"entry_changed",None);
        }
        if !fresh(entry.at,self.ttl){self.delete(&mut i,name);i.misses+=1;return (None,"expired",None);}
        match result {
            Ok(data)=>{i.hits+=1; (Some(Arc::new(data)),"hit",Some((entry.at,generation)))},
            Err(_)=>{i.errors+=1; self.delete(&mut i,name); i.misses+=1; (None,"invalid_or_unreadable",None)}
        }
    }
    fn put(&self,name:&str,generation:u64,bytes:&[u8],oldest:Option<Instant>)->(&'static str,Option<SystemTime>) {
        let Ok(mut i)=self.index.lock() else {return ("lock_error",None);};
        let size=bytes.len() as u64 + HEADER_BYTES;
        if generation!=self.generation.load(Ordering::Acquire){return ("generation_changed",None);}
        if size>MAX_FILE || size>self.quota{return ("entry_too_large",None);}
        if !bytes.starts_with(PNG_MAGIC){return ("invalid_png",None);}
        // The reused SQL result may already be too old for disk admission.
        // Never extend a stale image lifetime by storing it as newly rendered.
        let at=if let Some(oldest)=oldest{
            let age=oldest.elapsed();if age>=self.ttl{return ("expired",None);}
            let Some(at)=SystemTime::now().checked_sub(age)else{return ("clock_error",None);};Some(at)
        }else{None};
        if self.reserve.is_some_and(|reserve|!free_space_allows(available_bytes(&self.root),reserve,size)){
            i.space_skips+=1;return ("disk_space_reserve",None);
        }
        if !self.delete(&mut i,name){return ("delete_error",None);}
        // Finite mode retains the old bounded eviction policy. Unlimited
        // mode stores directly on disk, without a per-tile RAM index or cap.
        while !self.unlimited()&&(i.entries.len()>=MAX_ENTRIES || i.bytes>self.quota-size) {
            if !self.evict(&mut i){return ("disk_quota",None);}
        }
        let mut failure="io_error";
        let result=(||->Result<Entry>{
            let mut f=tempfile::Builder::new().prefix(TMP_PREFIX).rand_bytes(12).tempfile_in(&self.root)?;
            let mut digest=Sha256::new(); part(&mut digest,name.as_bytes()); digest.update(bytes);
            f.write_all(&digest.finalize())?;f.write_all(bytes)?;
            if let Some(at)=at{
                // Only touch the owned managed temp file before sync/persist.
                // Unsupported or rounded-forward mtime fails closed.
                failure="mtime_age_unavailable";
                f.as_file().set_times(std::fs::FileTimes::new().set_modified(at))?;
                ensure!(f.as_file().metadata()?.modified()?<=at,"cache age could not be preserved");
                failure="io_error";
            }
            f.as_file().sync_all()?;
            let at=f.as_file().metadata()?.modified()?;
            if oldest.is_some(){failure="expired";ensure!(fresh(at,self.ttl),"cache source age expired before commit");failure="io_error";}
            f.persist_noclobber(self.root.join(name)).map_err(|_|anyhow!("cache entry collision"))?;
            Ok(Entry{size,at})
        })();
        match result {
            Ok(entry)=>{let stored_at=entry.at;i.bytes=i.bytes.saturating_add(size);i.count+=1;
                if self.unlimited(){Self::scope_insert(&mut i,name,size);}
                else{i.entries.insert(name.to_owned(),entry);}
                i.writes+=1;("stored",Some(stored_at))},
            Err(_)=>{i.errors+=1;(failure,None)},
        }
    }
}
fn configured_number(name:&str, default:u64,min:u64,max:u64)->Result<u64>{
    let value=std::env::var(name).map(|v|v.parse::<u64>()).unwrap_or(Ok(default)).map_err(|_|anyhow!("invalid {name}"))?;
    ensure!((min..=max).contains(&value),"invalid {name} range"); Ok(value)
}
impl Binding {
    fn name(&self,key:&Key)->String {
        // Key includes viewport span, renderer, draw order, priorities and
        // collision buffer. Binary fingerprint prevents schema drift.
        format!("{}.{}.bin",self.scope,hash(format!("{key:?}").as_bytes()))
    }
    pub(super) fn diagnostic_key(&self,key:&Key)->u64{super::observability::opaque_cache_key(&(self.scope.as_str(),key))}
    /// Process-local only: never expose the actual disk namespace or its stable hash.
    pub(super) fn diagnostic_scope(&self)->u64{super::observability::opaque_cache_key(&self.scope.as_str())}
    pub(super) fn ttl(&self)->Duration{self.cache.ttl}
    pub(super) fn write_only(&self)->bool { self.cache.mode==Mode::Write }
    fn l1_usable(&self)->bool{self.cache.l1_enabled&&!self.write_only()&&!self.cache.degraded.load(Ordering::Relaxed)}
    fn l1_key(&self,key:&Key,generation:u64)->Key{Key::DiskResident{scope:self.scope.clone(),generation,key:Box::new(key.clone())}}
    fn promote_l1(&self,ram:&Mutex<TilePngCache>,key:&Key,bytes:Arc<Vec<u8>>,at:SystemTime,generation:u64){
        if !self.l1_usable()||self.generation()!=generation{return}
        // Take monotonic time first, then compute wall-clock age: the small
        // conversion delay makes this conservative, never extends expiry.
        let now=Instant::now();let Some(age)=at.elapsed().ok()else{return};
        let Some(original)=now.checked_sub(age)else{return};
        if let Ok(mut l1)=ram.lock(){
            if self.generation()==generation&&self.l1_usable()&&l1.put_resident_at(self.l1_key(key,generation),bytes,original,self.ttl())=="stored"{
                self.cache.l1_promotions.fetch_add(1,Ordering::Relaxed);
            }
        }
    }
    /// RAM hit needs no filesystem I/O. It is already a validated/admitted
    /// immutable PNG for this exact source/quality key and disk generation;
    /// its own LRU residency and original source deadline remain bounded.
    pub(super) async fn lookup_l1(&self,key:&Key,ram:&Mutex<TilePngCache>)->(Option<Arc<Vec<u8>>>,&'static str){
        if !self.l1_usable(){return self.lookup_diagnostic(key).await}
        let generation=self.generation();let resident=self.l1_key(key,generation);
        let hit=ram.lock().ok().and_then(|mut c|c.get_fresh(&resident));
        if let Some(data)=hit{if self.generation()==generation&&self.l1_usable(){
            self.cache.l1_hits.fetch_add(1,Ordering::Relaxed);return (Some(data),"ram_disk_hit");
        }}
        let name=self.name(key);let cache=self.cache.clone();
        let Ok(Ok(permit))=tokio::time::timeout(Duration::from_millis(250),cache.io.clone().acquire_owned()).await else{return (None,"io_busy")};
        let (data,reason,meta)=tokio::task::spawn_blocking(move||{let _permit=permit;cache.get_timed(&name)}).await.unwrap_or((None,"worker_error",None));
        if let (Some(bytes),Some((at,generation)))=(data.as_ref(),meta){self.promote_l1(ram,key,bytes.clone(),at,generation);}
        (data,reason)
    }
    pub(super) fn clear_l1(&self,ram:&Mutex<TilePngCache>){
        if let Ok(mut c)=ram.lock(){c.remove_where(|k|matches!(k,Key::DiskResident{scope,..}if scope==&self.scope));}
    }
    pub(super) async fn forget_l1(&self,key:&Key,ram:&Mutex<TilePngCache>){
        self.forget(key).await;
        if let Ok(mut c)=ram.lock(){c.remove_where(|k|matches!(k,Key::DiskResident{scope,key:inner,..}if scope==&self.scope&&inner.as_ref()==key));}
    }
    pub(super) fn generation(&self)->u64 {
        self.cache.generation.load(Ordering::Acquire)
    }
    pub(super) async fn lookup(&self,key:&Key)->Option<Arc<Vec<u8>>> {
        self.lookup_diagnostic(key).await.0
    }
    pub(super) fn join(&self,key:&Key)->Arc<tokio::sync::Mutex<()>>{
        let name=self.name(key);
        let mut flights=self.cache.flights.lock().unwrap();
        flights.retain(|_,v|v.strong_count()>0);
        if let Some(flight)=flights.get(&name).and_then(Weak::upgrade){return flight;}
        let flight=Arc::new(tokio::sync::Mutex::new(()));flights.insert(name,Arc::downgrade(&flight));flight
    }
    pub(super) async fn lookup_diagnostic(&self,key:&Key)->(Option<Arc<Vec<u8>>>,&'static str) {
        if self.write_only(){return (None,"write_only");}
        let name=self.name(key);let cache=self.cache.clone();
        let Ok(Ok(permit))=tokio::time::timeout(Duration::from_millis(250),cache.io.clone().acquire_owned()).await else{return (None,"io_busy")};
        tokio::task::spawn_blocking(move||{let _permit=permit;cache.get(&name)}).await.unwrap_or((None,"worker_error"))
    }
    #[cfg(test)]
    pub(super) async fn store(&self,key:&Key,ticket:u64,bytes:Arc<Vec<u8>>) {
        self.store_with_age(key,ticket,bytes,None).await;
    }
    pub(super) async fn store_with_age(&self,key:&Key,ticket:u64,bytes:Arc<Vec<u8>>,oldest:Option<Instant>) {
        let _=self.store_with_age_diagnostic(key,ticket,bytes,oldest).await;
    }
    pub(super) async fn store_with_age_diagnostic(&self,key:&Key,ticket:u64,bytes:Arc<Vec<u8>>,oldest:Option<Instant>)->&'static str {
        self.store_timed(key,ticket,bytes,oldest).await.0
    }
    async fn store_timed(&self,key:&Key,ticket:u64,bytes:Arc<Vec<u8>>,oldest:Option<Instant>)->(&'static str,Option<SystemTime>){
        let name=self.name(key);let cache=self.cache.clone();
        let Ok(Ok(permit))=tokio::time::timeout(Duration::from_millis(250),cache.io.clone().acquire_owned()).await else{return ("io_busy",None)};
        tokio::task::spawn_blocking(move||{let _permit=permit;cache.put(&name,ticket,&bytes,oldest)}).await.unwrap_or(("worker_error",None))
    }
    pub(super) async fn store_l1_with_age_diagnostic(&self,key:&Key,ticket:u64,bytes:Arc<Vec<u8>>,oldest:Option<Instant>,ram:&Mutex<TilePngCache>)->&'static str{
        // A failed replacement must not leave the old resident for this key.
        if let Ok(mut c)=ram.lock(){c.remove(&self.l1_key(key,ticket));}
        let (reason,at)=self.store_timed(key,ticket,bytes.clone(),oldest).await;
        if let Some(at)=at{self.promote_l1(ram,key,bytes,at,ticket);}
        reason
    }
    pub(super) async fn forget(&self,key:&Key) {
        let name=self.name(key);let cache=self.cache.clone();
        let _=tokio::task::spawn_blocking(move||{
            if let Ok(mut i)=cache.index.lock(){cache.generation.fetch_add(1,Ordering::AcqRel);cache.delete(&mut i,&name);}
        }).await;
    }
    pub(super) async fn clear(&self)->Option<(usize,usize)> {
        let binding=self.clone();
        let permit=binding.cache.io.clone().try_acquire_owned().ok()?;
        tokio::task::spawn_blocking(move||{
            let _permit=permit;
            let mut i=binding.cache.index.lock().ok()?;
            binding.cache.generation.fetch_add(1,Ordering::AcqRel);
            if binding.cache.unlimited(){
                let mut removed=0usize;let mut failed=0usize;
                for item in fs::read_dir(&binding.cache.root).ok()?{
                    let item=match item{Ok(item)=>item,Err(_)=>{failed+=1;continue}};
                    let name=item.file_name();
                    let Some(name)=name.to_str()else{continue};
                    if !owned_entry(name)||!name.starts_with(binding.scope.as_str()){continue;}
                    if binding.cache.entry(&i,name).is_none(){continue;}
                    if binding.cache.delete(&mut i,name){removed+=1;}else{failed+=1;}
                }
                Some((removed,failed))
            }else{
                let names=i.entries.keys().filter(|n|n.starts_with(binding.scope.as_str())).cloned().collect::<Vec<_>>();
                let removed=names.iter().filter(|n|binding.cache.delete(&mut i,n)).count();
                Some((removed,names.len()-removed))
            }
        }).await.ok().flatten()
    }
    pub(super) fn stats(&self)->Value {
        let Ok(i)=self.cache.index.try_lock() else {return json!({"mode":self.cache.mode.label(),"enabled":true,"busy":true})};
        let totals=if self.cache.unlimited(){
            i.scopes.get(&self.scope).copied().or(i.scopes_complete.then_some((0,0)))
        }else{Some(i.entries.iter().filter(|(n,e)|n.starts_with(self.scope.as_str())&&fresh(e.at,self.cache.ttl))
            .fold((0usize,0u64),|(n,b),(_,e)|(n+1,b+e.size)))};
        json!({"enabled":true,"mode":self.cache.mode.label(),"ttl_seconds":self.cache.ttl.as_secs(),
            "quota_bytes":if self.cache.unlimited(){None}else{Some(self.cache.quota)},
            "unlimited":self.cache.unlimited(),"reserve_bytes":self.cache.reserve,
            "space_skips":i.space_skips,"project_entries":totals.map(|v|v.0),"project_bytes":totals.map(|v|v.1),
            "managed_entries":i.count,"managed_bytes":i.bytes,"degraded":self.cache.degraded.load(Ordering::Relaxed),"hits":i.hits,"misses":i.misses,"writes":i.writes,"errors":i.errors,
            "l1_enabled":self.l1_usable(),"l1_hits":self.cache.l1_hits.load(Ordering::Relaxed),"l1_promotions":self.cache.l1_promotions.load(Ordering::Relaxed)})
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use map_tile_render_gpu::tile::Tile;
    #[test]
    fn streaming_file_fingerprint_matches_previous_sha256(){
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("file");
        for size in [0,1,55,64,65535,65536,65537,2*65536+137]{
            let data:Vec<u8>=(0..size).map(|i| (i%251) as u8).collect();
            fs::write(&path,&data).unwrap();
            assert_eq!(digest_file(&path).unwrap(),hash(&data));
        }
    }
    fn key(x:u32)->Key{
        Key::Composite{tile:Tile::new(4,x,1).unwrap(),gpu:false,layers:vec![0,1],priorities:vec![0,1],buffer_bits:4f64.to_bits(),source_stamp:None}
    }
    fn cache(path:&Path,quota:u64,ttl:Duration,mode:Mode)->Arc<DiskCache>{
        Arc::new(DiskCache::open(path.into(),"test".into(),mode,quota,ttl).unwrap())
    }
    fn bind(cache:&Arc<DiskCache>, char:char)->Binding{
        Binding{cache:cache.clone(),scope:char.to_string().repeat(64)}
    }
    fn png()->Arc<Vec<u8>>{
        Arc::new(map_tile_render_gpu::gpu::png(&vec![0;256*256*4]).unwrap())
    }
    #[tokio::test]
    async fn generation_scoped_l1_budget_clear_and_age(){
        let d=tempfile::tempdir().unwrap();
        let data=png(); let ttl=Duration::from_secs(2);
        let c=cache(&d.path().join("cache"),1024*1024,ttl,Mode::ReadWrite);
        let a=bind(&c,'a'); let b=bind(&c,'b');
        let budget=super::super::tile_cache::CacheBudget::new(1024*1024);
        let ram=Mutex::new(TilePngCache::new(4,1024*1024,budget.clone()));
        a.store(&key(1),a.generation(),data.clone()).await;
        assert_eq!(a.lookup_l1(&key(1),&ram).await.1,"hit");
        assert_eq!(a.lookup_l1(&key(1),&ram).await.1,"ram_disk_hit");
        assert!(b.lookup_l1(&key(1),&ram).await.0.is_none());
        assert_eq!(budget.used(),data.len());
        let ticket=a.generation();
        assert_eq!(a.clear().await,Some((1,0)));
        a.clear_l1(&ram);
        assert_eq!(budget.used(),0);
        assert!(a.lookup_l1(&key(1),&ram).await.0.is_none());
        assert_eq!(a.store_l1_with_age_diagnostic(&key(1),ticket,data.clone(),None,&ram).await,"generation_changed");
        assert_eq!(a.store_l1_with_age_diagnostic(&key(1),a.generation(),data.clone(),Some(Instant::now()-Duration::from_millis(1200)),&ram).await,"stored");
        assert_eq!(a.lookup_l1(&key(1),&ram).await.1,"ram_disk_hit");
        tokio::time::sleep(Duration::from_millis(1000)).await;
        assert!(a.lookup_l1(&key(1),&ram).await.0.is_none());
        assert_eq!(budget.used(),0);
        assert_eq!(a.store_l1_with_age_diagnostic(&key(2),a.generation(),data.clone(),None,&ram).await,"stored");
        a.forget_l1(&key(2),&ram).await;
        assert!(a.lookup_l1(&key(2),&ram).await.0.is_none());
        let tiny=Mutex::new(TilePngCache::new(1,1,budget.clone()));
        a.store(&key(3),a.generation(),data.clone()).await;
        assert_eq!(a.lookup_l1(&key(3),&tiny).await.1,"hit");
        assert_eq!(a.lookup_l1(&key(3),&tiny).await.1,"hit");
        assert_eq!(budget.used(),0);
    }
    #[tokio::test]
    async fn l1_old_validated_read_cannot_repopulate_after_clear(){
        let d=tempfile::tempdir().unwrap();
        let data=png();
        let c=cache(&d.path().join("cache"),1024*1024,Duration::from_secs(60),Mode::ReadWrite);
        let b=bind(&c,'a');
        let budget=super::super::tile_cache::CacheBudget::new(1024*1024);
        let ram=Mutex::new(TilePngCache::new(4,1024*1024,budget.clone()));
        let k=key(1);
        let ticket=b.generation();
        b.store(&k,ticket,data.clone()).await;
        // Simulate a read that completed validation but was suspended before
        // process residency while a user cleared the persistent generation.
        let (bytes,reason,meta)=c.get_timed(&b.name(&k));
        assert_eq!(reason,"hit");
        let (at,generation)=meta.unwrap();
        assert_eq!(generation,ticket);
        assert_eq!(b.clear().await,Some((1,0)));
        b.clear_l1(&ram);
        b.promote_l1(&ram,&k,bytes.unwrap(),at,generation);
        assert_eq!(budget.used(),0);
        assert!(b.lookup_l1(&k,&ram).await.0.is_none());
        // A cold render begun before clear cannot readmit completed output.
        assert_eq!(b.store_l1_with_age_diagnostic(&k,ticket,data.clone(),None,&ram).await,"generation_changed");
        assert_eq!(budget.used(),0);
        assert_eq!(b.store_l1_with_age_diagnostic(&k,b.generation(),data,None,&ram).await,"stored");
        assert_eq!(b.lookup_l1(&k,&ram).await.1,"ram_disk_hit");
    }
    #[tokio::test]
    async fn l1_write_only_and_off_are_disk_only(){
        let d=tempfile::tempdir().unwrap();let data=png();
        let budget=super::super::tile_cache::CacheBudget::new(1024*1024);
        let ram=Mutex::new(TilePngCache::new(4,1024*1024,budget.clone()));
        let c=cache(&d.path().join("write"),1024*1024,Duration::from_secs(60),Mode::Write);
        let b=bind(&c,'a');
        assert_eq!(b.store_l1_with_age_diagnostic(&key(1),b.generation(),data.clone(),None,&ram).await,"stored");
        assert_eq!(b.lookup_l1(&key(1),&ram).await.1,"write_only");
        assert_eq!(budget.used(),0);
        let mut c=DiskCache::open(d.path().join("off"),"test".into(),Mode::ReadWrite,1024*1024,Duration::from_secs(60)).unwrap();
        c.l1_enabled=false;let c=Arc::new(c);let b=bind(&c,'a');
        assert_eq!(b.store_l1_with_age_diagnostic(&key(1),b.generation(),data,None,&ram).await,"stored");
        assert_eq!(b.lookup_l1(&key(1),&ram).await.1,"hit");
        assert_eq!(b.lookup_l1(&key(1),&ram).await.1,"hit");
        assert_eq!(budget.used(),0);
    }
    #[tokio::test]
    async fn restart_scope_quota_corruption_and_invalidation(){
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("cache");
        let data=png();
        let max=(data.len() as u64+HEADER_BYTES)*2;
        let c=cache(&path,max,Duration::from_secs(60),Mode::ReadWrite);
        let a=bind(&c,'a'); let b=bind(&c,'b');
        assert!(DiskCache::open(path.clone(),"test".into(),Mode::ReadWrite,max,Duration::from_secs(60)).is_err());
        a.store(&key(1),a.generation(),data.clone()).await;
        b.store(&key(1),b.generation(),data.clone()).await;
        assert_eq!(&*a.lookup(&key(1)).await.unwrap(),&*data);
        assert!(a.lookup(&key(2)).await.is_none());
        assert_eq!(a.stats()["project_entries"],1);
        drop((a,b,c));
        let c=cache(&path,max,Duration::from_secs(60),Mode::ReadWrite);
        let a=bind(&c,'a');let b=bind(&c,'b');
        assert_eq!(&*a.lookup(&key(1)).await.unwrap(),&*data);
        let old=a.generation();
        assert_eq!(a.clear().await,Some((1,0)));
        a.store(&key(1),old,data.clone()).await;
        assert!(a.lookup(&key(1)).await.is_none());
        assert!(b.lookup(&key(1)).await.is_some());
        a.store(&key(2),a.generation(),data.clone()).await;
        a.store(&key(3),a.generation(),data.clone()).await;
        assert!(c.index.lock().unwrap().bytes<=max);
        assert_eq!(c.index.lock().unwrap().entries.len(),2);
        let name=a.name(&key(3)); let file=path.join(&name);
        let mut corrupted=fs::read(&file).unwrap(); corrupted[40]^=1;fs::write(&file,corrupted).unwrap();
        assert!(a.lookup(&key(3)).await.is_none());
        let ticket=a.generation();a.store(&key(4),ticket,data.clone()).await;
        a.forget(&key(4)).await;
        a.store(&key(4),ticket,data.clone()).await;
        assert!(a.lookup(&key(4)).await.is_none());
        assert!(c.index.lock().unwrap().errors>=1);
    }
    #[tokio::test]
    async fn write_only_and_expiry(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("cache");
        let c=cache(&path,1024*1024,Duration::from_millis(5),Mode::Write);
        let b=bind(&c,'a');
        b.store(&key(1),b.generation(),png()).await;
        assert!(b.lookup(&key(1)).await.is_none());
        assert_eq!(c.index.lock().unwrap().entries.len(),1);
        drop((b,c));
        std::thread::sleep(Duration::from_millis(30));
        let c=cache(&path,1024*1024,Duration::from_millis(5),Mode::ReadWrite);
        assert!(bind(&c,'a').lookup(&key(1)).await.is_none());
        assert!(c.index.lock().unwrap().entries.is_empty());
    }
    #[tokio::test]
    async fn reused_query_age_persists_and_expired_age_is_not_admitted(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("cache");
        let ttl=Duration::from_secs(8);
        let c=cache(&path,1024*1024,ttl,Mode::ReadWrite);
        let b=bind(&c,'a');let data=png();
        let old=Instant::now().checked_sub(Duration::from_secs(3)).unwrap();
        b.store_with_age(&key(1),b.generation(),data.clone(),Some(old)).await;
        let file=path.join(b.name(&key(1)));
        let modified=fs::metadata(&file).unwrap().modified().unwrap();
        assert!(modified.elapsed().unwrap()>=Duration::from_secs(3));
        assert_eq!(&*b.lookup(&key(1)).await.unwrap(),&*data);
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(),modified);
        let expired=Instant::now().checked_sub(ttl).unwrap();
        b.store_with_age(&key(2),b.generation(),data.clone(),Some(expired)).await;
        assert!(!path.join(b.name(&key(2))).exists());
        drop((b,c));
        let c=cache(&path,1024*1024,Duration::from_secs(2),Mode::ReadWrite);
        assert!(bind(&c,'a').lookup(&key(1)).await.is_none());
        assert!(!file.exists());
    }
    #[tokio::test]
    async fn unlimited_disk_retains_beyond_former_entry_limit_without_ram_index(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("cache");
        let ttl=Duration::from_secs(60);
        let c=Arc::new(DiskCache::open_policy(path.clone(),"test".into(),Mode::ReadWrite,u64::MAX,ttl,Some(0)).unwrap());
        let b=bind(&c,'a');let data=png();
        // Prepopulate the actual marked cache on disk (same format/checksum)
        // without 8200 redundant fsyncs. Startup and lookup are native code.
        for n in 0..MAX_ENTRIES+3{
            let name=format!("{}.{}.bin","a".repeat(64),hash(&n.to_le_bytes()));
            let mut digest=Sha256::new();part(&mut digest,name.as_bytes());digest.update(&*data);
            let mut payload=digest.finalize().to_vec();payload.extend_from_slice(&data);
            fs::write(path.join(name),payload).unwrap();
        }
        drop((b,c));
        let c=Arc::new(DiskCache::open_policy(path.clone(),"test".into(),Mode::ReadWrite,u64::MAX,ttl,Some(0)).unwrap());
        let b=bind(&c,'a');
        assert_eq!(b.stats()["project_entries"],MAX_ENTRIES+3);
        assert!(c.index.lock().unwrap().entries.is_empty());
        for n in [0,MAX_ENTRIES+2]{
            let name=format!("{}.{}.bin","a".repeat(64),hash(&n.to_le_bytes()));
            assert_eq!(c.get(&name).0.unwrap().as_ref(),data.as_ref());
        }
        b.store(&key(1),b.generation(),data.clone()).await;
        assert_eq!(b.lookup(&key(1)).await.unwrap().as_ref(),data.as_ref());
        assert_eq!(b.stats()["project_entries"],MAX_ENTRIES+4);
        assert!(c.index.lock().unwrap().entries.is_empty());
        drop((b,c));
        let c=Arc::new(DiskCache::open_policy(path.clone(),"test".into(),Mode::ReadWrite,u64::MAX,ttl,Some(u64::MAX)).unwrap());
        let b=bind(&c,'a');
        assert_eq!(b.store_with_age_diagnostic(&key(2),b.generation(),data.clone(),None).await,"disk_space_reserve");
        assert_eq!(b.lookup(&key(1)).await.unwrap().as_ref(),data.as_ref());
        assert_eq!(b.stats()["space_skips"],1);
        assert_eq!(b.clear().await,Some((MAX_ENTRIES+4,0)));
        assert_eq!(b.stats()["project_entries"],0);
        assert!(!free_space_allows(None,5,1));assert!(!free_space_allows(Some(5),5,1));
        assert!(free_space_allows(Some(6),5,1));assert!(!free_space_allows(Some(u64::MAX),u64::MAX,1));
    }
    #[test]
    fn unmanaged_dir_never_cleaned(){
        let d=tempfile::tempdir().unwrap();
        let file=d.path().join("unrelated-user-file");
        fs::write(&file,"untouched").unwrap();
        assert!(DiskCache::open(d.path().into(),"test".into(),Mode::ReadWrite,1024,Duration::from_secs(1)).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(),"untouched");
    }
}
