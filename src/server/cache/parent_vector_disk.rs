//! Managed, private persistent raw parent blocks. A durable per-source
//! generation tombstone fences old writers and old files after refresh.
use anyhow::{anyhow,ensure,Context,Result};
use sha2::{Digest,Sha256};
use std::{collections::{HashMap,HashSet},num::NonZeroUsize,fs::{self,File,OpenOptions},io::{Read,Write},path::{Path,PathBuf},sync::{Arc,Mutex,Weak,atomic::{AtomicBool,AtomicU64,Ordering}},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
const MAGIC:&str="Map Tile Studio: native raw parent vectors v1\n";
const MARKER:&str=".map-parent-format";
const LOCK:&str=".map-parent-lock";
const TEMP:&str=".map-parent-tmp-";
const MAX_ENTRIES:usize=8192;
const MAX_REVISIONS:usize=8192;
const EXACT_ENTRIES:usize=65536; // finite compatibility quota only
const HEADER:u64=32;
const LEGACY_SCAN_MAX:usize=4096;
const NEGATIVE_MAX:usize=4096;
const NEGATIVE_TTL:Duration=Duration::from_secs(1);
const MAX_BLOCK:u64=8*1024*1024+8;
const MAX_EXACT_BLOCK:u64=32*1024*1024+8;
fn block_limit(name:&str)->u64{if name.ends_with(".packed.bin"){16*1024*1024+65536}else if name.ends_with(".exact.bin"){MAX_EXACT_BLOCK}else{MAX_BLOCK}}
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
fn owned(s:&str)->bool{s.strip_suffix(".packed.bin").or_else(||s.strip_suffix(".exact.bin")).or_else(||s.strip_suffix(".managed.bin")).or_else(||s.strip_suffix(".bin")).and_then(|v|v.split_once('.')).is_some_and(|(a,b)|hex64(a)&&hex64(b))}
fn revision_prefix(s:&str)->Option<&str>{s.strip_suffix(".rev").filter(|p|hex64(p))}
fn owned_temp(s:&str)->bool{s.strip_prefix(TEMP).is_some_and(|p|p.len()==12&&p.bytes().all(|b|b.is_ascii_alphanumeric()))}
fn checksum(name:&str,data:&[u8])->[u8;32]{let mut h=Sha256::new();h.update((name.len() as u64).to_le_bytes());h.update(name.as_bytes());h.update(data);{let value=h.finalize();let mut out=[0;32];out.copy_from_slice(&value);out}}
/// Read exactly one bounded payload allocation. The fixed digest prefix does
/// not need to be copied into an intermediate file-sized buffer. Verify the
/// same complete file checksum, age and expected byte count on every read.
fn read_payload(path:&Path,name:&str,expected:u64,ttl:Duration)->Result<Vec<u8>>{
    ensure!((HEADER+13..=HEADER+block_limit(name)).contains(&expected),"invalid vector block size");
    let mut f=File::open(path)?;
    let mut digest=[0u8;32];f.read_exact(&mut digest)?;
    let mut data=Vec::with_capacity((expected-HEADER) as usize);
    f.take(block_limit(name)+1).read_to_end(&mut data)?;
    ensure!(data.len() as u64+HEADER==expected&&checksum(name,&data)==digest&&source_age(&data,ttl).is_some(),"vector block checksum/age/size");
    Ok(data)
}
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
/// A density rejection is not a vector payload or a completed tile. Give it
/// a separate checksummed key in the same source/revision shard namespace so
/// a refresh removes it automatically. This marker contract is deliberately
/// versioned with the parent feature/byte budget; bump on policy changes.
pub(super) fn density_marker_name(prefix:&str,name:&str)->Option<String>{
    if !hex64(prefix)||!owned(name)||!name.starts_with(prefix)||!name.ends_with(".managed.bin"){return None;}
    Some(format!("{}.{}.managed.bin",prefix,hash(&[b"parent-density-ledger-v1-8000-6291456",name.as_bytes()])))
}
/// Separate complete page manifest and deterministic page ordinals. Orphan
/// pages from failed/retried builds cannot be admitted without the manifest;
/// a retry replaces at most the same bounded ordinal slots.
pub(super) fn page_manifest_name(prefix:&str,name:&str)->Option<String>{
    if !hex64(prefix)||!owned(name)||!name.starts_with(prefix)||!name.ends_with(".managed.bin"){return None;}
    Some(format!("{}.{}.managed.bin",prefix,hash(&[b"strict-parent-paged-manifest-v1",name.as_bytes()])))
}
pub(super) fn page_payload_name(prefix:&str,manifest:&str,ordinal:u32)->Option<String>{
    if !hex64(prefix)||!owned(manifest)||!manifest.starts_with(prefix)||!manifest.ends_with(".managed.bin"){return None;}
    Some(format!("{}.{}.managed.bin",prefix,hash(&[b"strict-parent-paged-payload-v1",manifest.as_bytes(),&ordinal.to_le_bytes()])))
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
type ReadFlight=tokio::sync::OnceCell<Option<Arc<Vec<u8>>>>;
#[derive(Clone,Debug,Eq,PartialEq,Hash)]struct ReadKey{prefix:String,revision:u64,name:String}
pub(super) struct ParentDisk{root:PathBuf,_lock:File,quota:u64,entry_limit:usize,reserve:Option<u64>,ttl:Duration,direct:bool,packed_allowed:bool,legacy_prefixes:Option<HashSet<String>>,negative:Mutex<lru::LruCache<String,(u64,Instant)>>,mutation_epoch:AtomicU64,negative_hits:AtomicU64,path_probes:AtomicU64,path_probe_micros:AtomicU64,revision_probes:AtomicU64,revision_probe_micros:AtomicU64,direct_bytes:AtomicU64,pending_bytes:AtomicU64,index:Mutex<Index>,read_flights:Mutex<HashMap<ReadKey,Weak<ReadFlight>>>,read_coalesced:AtomicU64,read_bytes:AtomicU64,io:Arc<tokio::sync::Semaphore>,write_io:Arc<tokio::sync::Semaphore>,failed:AtomicBool,hits:AtomicU64,writes:AtomicU64,errors:AtomicU64,space_skips:AtomicU64,index_misses:AtomicU64,packed_hits:AtomicU64,packed_read_bytes:AtomicU64,packed_written_bytes:AtomicU64,packed_misses:AtomicU64,packed_errors:AtomicU64}
#[cfg(feature="packed-parent-cache")]
pub(super) struct PackedPending {
    pub(super) raw:Vec<u8>,pub(super) source_ms:u64,pub(super) read_bytes:u64,
    raw_meta:(u64,SystemTime),packed_meta:(u64,SystemTime),name:String,
}
#[cfg(feature="packed-parent-cache")]
fn packed_name(name:&str)->Option<String>{
    Some(format!("{}.packed.bin",name.strip_suffix(".managed.bin")?))
}
#[cfg(feature="packed-parent-cache")]
fn regular_meta(path:&Path,limit:u64)->Result<(u64,SystemTime)>{
    let m=fs::symlink_metadata(path)?;ensure!(m.is_file()&&!m.file_type().is_symlink()&&m.len()>=HEADER+13&&m.len()<=HEADER+limit,"packed cache metadata");Ok((m.len(),m.modified()?))
}
// Explicitly unlock at final owner drop. A concurrently forked subprocess may
// briefly inherit the file description until exec; close alone can then leave
// flock held even though all ParentDisk owners have finished.
impl Drop for ParentDisk { fn drop(&mut self) { let _ = self._lock.unlock(); } }
/// Auto is the default for a compiled codec; the parent constructor still
/// requires strict managed unlimited disk. Exact disk never enables sidecars.
fn packed_operator_enabled(value:Option<&str>)->bool{matches!(value,None|Some("auto"|"1"))}
#[cfg(test)]
#[test]
fn packed_operator_auto_default_and_explicit_disable(){
    assert!(packed_operator_enabled(None));assert!(packed_operator_enabled(Some("auto")));assert!(packed_operator_enabled(Some("1")));
    assert!(!packed_operator_enabled(Some("0")));assert!(!packed_operator_enabled(Some("invalid")));
}
impl ParentDisk{
    #[cfg(test)]pub(super) fn test_open(root:PathBuf,quota:u64,ttl:Duration)->Arc<Self>{Arc::new(Self::open(root,quota,ttl).unwrap())}
    pub(super) fn configured(ttl:Duration,strict:bool)->Result<Option<Arc<Self>>>{
        let path=PathBuf::from(std::env::var("MAP_POSTGIS_PARENT_DISK_DIR").context("enabled parent cache requires MAP_POSTGIS_PARENT_DISK_DIR")?);
        let quota=match std::env::var("MAP_POSTGIS_PARENT_DISK_MAX_MIB").unwrap_or_else(|_|"512".into()).as_str(){"unlimited"=>u64::MAX,v=>{let mib=v.parse::<u64>()?;ensure!((16..=16384).contains(&mib),"parent disk quota must be unlimited or 16..16384 MiB");mib*1024*1024}};
        let reserve=if quota==u64::MAX{Some(Self::configured_reserve()?)}else{None};
        match Self::open_policy(path,quota,ttl,MAX_ENTRIES,reserve){Ok(mut d)=>{d.packed_allowed=cfg!(feature="packed-parent-cache")&&strict&&d.direct&&match std::env::var("MAP_POSTGIS_PARENT_PACKED"){Ok(v)=>packed_operator_enabled(Some(&v)),Err(std::env::VarError::NotPresent)=>packed_operator_enabled(None),Err(_)=>false};Ok(Some(Arc::new(d)))},Err(_)=>{tracing::warn!(target: "map_tile_render_gpu::parent_vector_disk", "persistent parent vector cache unavailable; online PostGIS retained");Ok(None)}}
    }
    fn open(root:PathBuf,quota:u64,ttl:Duration)->Result<Self>{Self::open_policy(root,quota,ttl,MAX_ENTRIES,None)}
    pub(super) fn configured_exact()->Result<Option<Arc<Self>>>{
        if !std::env::var("MAP_POSTGIS_EXACT_DISK").is_ok_and(|v|v=="1"){return Ok(None);}
        let path=PathBuf::from(std::env::var("MAP_POSTGIS_EXACT_DISK_DIR").context("enabled exact cache requires MAP_POSTGIS_EXACT_DISK_DIR")?);
        let quota=match std::env::var("MAP_POSTGIS_EXACT_DISK_MAX_MIB").unwrap_or_else(|_|"unlimited".into()).as_str(){"unlimited"=>u64::MAX,v=>{let n=v.parse::<u64>()?;ensure!((16..=16384).contains(&n),"exact disk quota must be unlimited or 16..16384 MiB");n*1024*1024}};
        let reserve=Self::configured_reserve()?;
        // Only launcher-attested immutable generations can use this exact store.
        // Explicit finite TTL remains supported; default follows generation.
        let ttl=match std::env::var("MAP_POSTGIS_EXACT_DISK_TTL_SECS").unwrap_or_else(|_|"unlimited".into()).as_str(){"unlimited"=>Duration::MAX,v=>{let seconds=v.parse::<u64>()?;ensure!((1..=86400).contains(&seconds),"exact disk TTL must be unlimited or 1..86400 seconds");Duration::from_secs(seconds)}};
        match Self::open_policy(path,quota,ttl,EXACT_ENTRIES,Some(reserve)){Ok(d)=>Ok(Some(Arc::new(d))),Err(_)=>{tracing::warn!(target: "map_tile_render_gpu::parent_vector_disk", "persistent exact PostGIS cache unavailable; online PostGIS retained");Ok(None)}}
    }
    fn configured_reserve()->Result<u64>{let mib=std::env::var("MAP_POSTGIS_EXACT_DISK_RESERVE_MIB").unwrap_or_else(|_|"5120".into()).parse::<u64>()?;ensure!((256..=1048576).contains(&mib),"vector disk reserve must be 256..1048576 MiB");Ok(mib*1024*1024)}
    pub(super) fn ttl(&self)->Duration{self.ttl}
    pub(super) fn managed_unlimited(&self)->bool{self.direct}
    pub(super) fn ttl_for_name(&self,name:&str)->Duration{if self.direct&&(name.ends_with(".managed.bin")||name.ends_with(".packed.bin")){Duration::MAX}else{self.ttl}}
    fn open_policy(root:PathBuf,quota:u64,ttl:Duration,entry_limit:usize,reserve:Option<u64>)->Result<Self>{
        if !root.exists(){let mut b=fs::DirBuilder::new();#[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}b.create(&root)?;}
        let m=fs::symlink_metadata(&root)?;ensure!(m.is_dir()&&!m.file_type().is_symlink(),"invalid parent cache root");
        #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;ensure!(m.permissions().mode()&0o077==0,"parent vector cache requires private directory (0700)");}
        let root=root.canonicalize()?;let marker=root.join(MARKER);
        if !marker.exists(){ensure!(fs::read_dir(&root)?.next().is_none(),"unmarked parent cache must be empty");let mut f=OpenOptions::new().create_new(true).write(true).open(&marker)?;f.write_all(MAGIC.as_bytes())?;f.sync_all()?;}
        let m=fs::symlink_metadata(&marker)?;ensure!(m.is_file()&&!m.file_type().is_symlink()&&m.len()==MAGIC.len() as u64&&fs::read_to_string(&marker)?==MAGIC,"invalid parent cache marker");
        let lp=root.join(LOCK);if let Ok(m)=fs::symlink_metadata(&lp){ensure!(m.is_file()&&!m.file_type().is_symlink(),"invalid parent cache lock");}let lock=OpenOptions::new().create(true).read(true).write(true).truncate(false).open(lp)?;lock.try_lock().map_err(|_|anyhow!("parent cache already open"))?;
        let direct=quota==u64::MAX;let mut index=Index::default();if !direct{for(i,item)in fs::read_dir(&root)?.enumerate(){ensure!(i<2*entry_limit+MAX_REVISIONS+64,"parent directory entries exceeded");let item=item?;let n=item.file_name();let Some(n)=n.to_str()else{continue};let m=fs::symlink_metadata(item.path())?;
            if let Some(prefix)=revision_prefix(n){ensure!(m.is_file()&&!m.file_type().is_symlink()&&m.len()==40&&index.revisions.len()<MAX_REVISIONS,"invalid parent revision");let data=fs::read(item.path())?;ensure!(data.len()==40&&checksum(n,&data[32..])==data[..32],"parent revision checksum");index.revisions.insert(prefix.to_owned(),u64::from_le_bytes(data[32..].try_into()?));continue;}
            if !m.is_file()||m.file_type().is_symlink(){continue;}
            if owned_temp(n){fs::remove_file(item.path())?;continue;}
            if !owned(n){continue;}
            if m.len()<HEADER+13||m.len()>HEADER+block_limit(n)||m.modified()?.elapsed().is_ok_and(|age|age>=ttl){fs::remove_file(item.path())?;continue;}
            index.bytes=index.bytes.checked_add(m.len()).context("parent disk budget overflow")?;index.insert_file(n.to_owned(),Entry{size:m.len(),access:Instant::now(),modified:m.modified()?,source_ms:None});
        }}
        let legacy_prefixes=if direct{Self::legacy_prefixes(&root)}else{None};
        let d=Self{root,_lock:lock,quota,entry_limit,reserve,ttl,direct,packed_allowed:false,legacy_prefixes,negative:Mutex::new(lru::LruCache::new(NonZeroUsize::new(NEGATIVE_MAX).unwrap())),mutation_epoch:0.into(),negative_hits:0.into(),path_probes:0.into(),path_probe_micros:0.into(),revision_probes:0.into(),revision_probe_micros:0.into(),direct_bytes:AtomicU64::new(0),pending_bytes:AtomicU64::new(0),index:Mutex::new(index),read_flights:Mutex::new(HashMap::new()),read_coalesced:0.into(),read_bytes:0.into(),io:Arc::new(tokio::sync::Semaphore::new(4)),write_io:Arc::new(tokio::sync::Semaphore::new(2)),failed:AtomicBool::new(false),hits:AtomicU64::new(0),writes:AtomicU64::new(0),errors:AtomicU64::new(0),space_skips:AtomicU64::new(0),index_misses:AtomicU64::new(0),packed_hits:0.into(),packed_read_bytes:0.into(),packed_written_bytes:0.into(),packed_misses:0.into(),packed_errors:0.into()};
        {let mut i=d.index.lock().unwrap();while i.bytes>quota||i.files.len()>entry_limit{ensure!(d.evict(&mut i),"parent disk quota unavailable");}}Ok(d)
    }
    /// Only a bounded, filename-only compatibility hint; large/ambiguous
    /// roots are unknown, never falsely reported as empty. Internal writes
    /// always use sharded paths. No full cache index or payload read.
    fn legacy_prefixes(root:&Path)->Option<HashSet<String>>{
        let mut prefixes=HashSet::new();
        for (i,item) in fs::read_dir(root).ok()?.enumerate(){
            if i>=LEGACY_SCAN_MAX{return None;}
            let item=item.ok()?;let name=item.file_name();let Some(name)=name.to_str()else{continue;};
            if owned(name){prefixes.insert(name[..64].to_owned());}
        }
        Some(prefixes)
    }
    // Unlimited mode uses deterministic bounded-depth paths and no complete
    // resident index. Legacy flat files remain
    // readable. Private root + checked non-symlink directories are mandatory.
    fn checked_dir(path:&Path,create:bool)->Result<bool>{
        match fs::symlink_metadata(path){Ok(m)=>{ensure!(m.is_dir()&&!m.file_type().is_symlink(),"invalid vector shard");Ok(true)},
            Err(e) if e.kind()==std::io::ErrorKind::NotFound&&create=>{let mut b=fs::DirBuilder::new();#[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}match b.create(path){Ok(())=>{},Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>return Err(e.into())};Self::checked_dir(path,false)},
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(false),Err(e)=>Err(e.into())}
    }
    fn direct_path(&self,prefix:&str,name:&str,create:bool)->Result<PathBuf>{
        ensure!(hex64(prefix)&&owned(name)&&name.starts_with(prefix),"invalid vector key");
        let directory=self.root.join(prefix);
        if Self::checked_dir(&directory,create)?{
            let shard=directory.join(&name[65..67]);
            if Self::checked_dir(&shard,create)?{
                let target=shard.join(name);
                if create||fs::symlink_metadata(&target).is_ok(){return Ok(target);}
            }
        }
        Ok(self.root.join(name))
    }
    fn direct_revision(&self,prefix:&str)->Option<u64>{
        let at=Instant::now();let result=self.read_direct_revision(prefix);
        self.revision_probes.fetch_add(1,Ordering::Relaxed);
        self.revision_probe_micros.fetch_add(at.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,Ordering::Relaxed);result
    }
    fn read_direct_revision(&self,prefix:&str)->Option<u64>{
        if !hex64(prefix)||self.failed.load(Ordering::Relaxed){return None;}let name=format!("{prefix}.rev");let path=self.root.join(&name);
        match fs::symlink_metadata(&path){
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Some(0),
            Ok(m) if m.is_file()&&!m.file_type().is_symlink()&&m.len()==40=>{
                let mut data=[0u8;40];File::open(path).ok()?.read_exact(&mut data).ok()?;
                if checksum(&name,&data[32..])!=data[..32]{return None;}Some(u64::from_le_bytes(data[32..].try_into().ok()?))
            },_=>None}
    }
    fn direct_exists_hint(&self,prefix:&str,name:&str)->bool{
        if !hex64(prefix)||!owned(name)||!name.starts_with(prefix){return false;}
        let epoch=self.mutation_epoch.load(Ordering::Acquire);
        if self.negative.lock().ok().and_then(|mut n|n.get(name).copied()).is_some_and(|(seen,at)|seen==epoch&&at.elapsed()<NEGATIVE_TTL)&&self.mutation_epoch.load(Ordering::Acquire)==epoch{
            self.negative_hits.fetch_add(1,Ordering::Relaxed);return false;
        }
        let start=Instant::now();
        // Only genuine ENOENT on both valid sharded and compatible flat
        // paths can become a short negative hint. Permission, corruption,
        // symlink, invalid size or other errors are never negatively cached.
        let check=||->Result<Option<bool>>{
            let directory=self.root.join(prefix);
            if Self::checked_dir(&directory,false)?{
                let shard=directory.join(&name[65..67]);
                if Self::checked_dir(&shard,false)?{
                    match fs::symlink_metadata(shard.join(name)){
                        Ok(m)=>return Ok(Some(m.is_file()&&!m.file_type().is_symlink()&&m.len()>=HEADER+13&&m.len()<=HEADER+block_limit(name))),
                        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},
                        Err(e)=>return Err(e.into())
                    }
                }
            }
            match fs::symlink_metadata(self.root.join(name)){
                Ok(m)=>Ok(Some(m.is_file()&&!m.file_type().is_symlink()&&m.len()>=HEADER+13&&m.len()<=HEADER+block_limit(name))),
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),
                Err(e)=>Err(e.into())
            }
        };
        let outcome=check();self.path_probes.fetch_add(1,Ordering::Relaxed);
        self.path_probe_micros.fetch_add(start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,Ordering::Relaxed);
        if matches!(&outcome,Ok(None))&&self.mutation_epoch.load(Ordering::Acquire)==epoch{
            if let Ok(mut n)=self.negative.lock(){n.put(name.to_owned(),(epoch,Instant::now()));}
        }
        matches!(outcome,Ok(Some(true)))
    }
    fn direct_exists(&self,prefix:&str,revision:u64,name:&str)->bool{
        self.direct_revision(prefix)==Some(revision)&&self.direct_exists_hint(prefix,name)
    }
    fn direct_verified(&self,name:&str,size:u64,modified:SystemTime,source_ms:u64){
        if let Ok(mut i)=self.index.lock(){
            i.remove_file(name);
            if i.files.len()>=1024{if let Some(old)=i.files.iter().min_by_key(|(_,e)|e.access).map(|(n,_)|n.clone()){i.remove_file(&old);}}
            i.insert_file(name.to_owned(),Entry{size,access:Instant::now(),modified,source_ms:Some(source_ms)});
        }
    }
    fn direct_get(&self,prefix:&str,revision:u64,name:&str)->Option<Arc<Vec<u8>>>{
        if self.direct_revision(prefix)!=Some(revision){return None;}
        let path=self.direct_path(prefix,name,false).ok()?;
        let result=(||->Result<(Vec<u8>,u64,SystemTime,u64)>{let meta=fs::symlink_metadata(&path)?;ensure!(meta.is_file()&&!meta.file_type().is_symlink()&&meta.len()>=HEADER+13&&meta.len()<=HEADER+block_limit(name),"invalid vector block file");let data=read_payload(&path,name,meta.len(),self.ttl_for_name(name))?;let modified=meta.modified()?;ensure!(fs::symlink_metadata(&path).is_ok_and(|after|after.is_file()&&!after.file_type().is_symlink()&&after.len()==meta.len()&&after.modified().ok()==Some(modified)),"vector block replaced during read");let ms=source_timestamp(&data).context("vector timestamp")?;Ok((data,meta.len(),modified,ms))})();
        let (data,size,modified,ms)=match result{Ok(v)=>v,Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);return None;}};
        if self.direct_revision(prefix)!=Some(revision){return None;}
        self.direct_verified(name,size,modified,ms);
        self.read_bytes.fetch_add(size,Ordering::Relaxed);self.hits.fetch_add(1,Ordering::Relaxed);Some(Arc::new(data))
    }
    fn direct_current(&self,prefix:&str,revision:u64,name:&str,source_ms:u64)->BlockState{
        if self.direct_revision(prefix)!=Some(revision){return BlockState::RevisionChanged;}
        if timestamp_age(source_ms,self.ttl_for_name(name)).is_none(){return BlockState::Expired;}
        let verified={let Ok(i)=self.index.lock()else{return BlockState::Unavailable;};i.files.get(name).cloned()};
        let Some(verified)=verified else{return BlockState::Replaced;};
        if verified.source_ms!=Some(source_ms){return BlockState::Replaced;}
        let Some(path)=self.direct_path(prefix,name,false).ok()else{return BlockState::Unavailable;};
        let Ok(meta)=fs::symlink_metadata(&path)else{return BlockState::Missing;};
        if !meta.is_file()||meta.file_type().is_symlink()||meta.len()!=verified.size||meta.modified().ok()!=Some(verified.modified){return BlockState::Replaced;}
        if self.direct_revision(prefix)!=Some(revision){return BlockState::RevisionChanged;}BlockState::Current
    }
    fn direct_put(&self,prefix:&str,revision:u64,name:&str,data:&[u8])->bool{
        // Concurrent distinct writes stage/checksum/fsync independently.
        // Reserve pending bytes before writing, then serialize only revision
        // validation and atomic commit so refresh cannot resurrect old data.
        let size=data.len() as u64+HEADER;
        {
            let Ok(_fence)=self.index.lock()else{return false;};
            if self.direct_revision(prefix)!=Some(revision)||size>HEADER+block_limit(name)||source_age(data,self.ttl_for_name(name)).is_none(){return false;}
            let pending=self.pending_bytes.load(Ordering::Relaxed);
            if self.reserve.is_some_and(|reserve|!free_space_allows(available_bytes(&self.root),reserve,size.saturating_add(pending))){self.space_skips.fetch_add(1,Ordering::Relaxed);return false;}
            self.pending_bytes.fetch_add(size,Ordering::Relaxed);
        }
        struct Pending<'a>{bytes:&'a AtomicU64,size:u64}
        impl Drop for Pending<'_>{fn drop(&mut self){self.bytes.fetch_sub(self.size,Ordering::Relaxed);}}
        let _pending=Pending{bytes:&self.pending_bytes,size};
        let result=(||->Result<SystemTime>{let path=self.direct_path(prefix,name,true)?;let directory=path.parent().context("vector shard")?;
            let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(directory)?;
            f.write_all(&checksum(name,data))?;f.write_all(data)?;f.as_file().sync_all()?;
            let _fence=self.index.lock().map_err(|_|anyhow!("vector commit lock"))?;
            ensure!(self.direct_revision(prefix)==Some(revision)&&source_age(data,self.ttl_for_name(name)).is_some(),"vector changed before commit");
            if self.reserve.is_some_and(|reserve|!free_space_allows(available_bytes(&self.root),reserve,0)){self.space_skips.fetch_add(1,Ordering::Relaxed);return Err(anyhow!("vector space reserve"));}
            if let Ok(m)=fs::symlink_metadata(&path){ensure!(m.is_file()&&!m.file_type().is_symlink(),"invalid vector destination");}
            let modified=f.as_file().metadata()?.modified()?;f.persist(&path).map_err(|_|anyhow!("vector commit"))?;
            // Invalidate all short hints even if a later durability sync fails.
            self.mutation_epoch.fetch_add(1,Ordering::AcqRel);
            File::open(directory)?.sync_all()?;File::open(directory.parent().context("vector prefix")?)?.sync_all()?;File::open(&self.root)?.sync_all()?;Ok(modified)})();
        match result{Ok(modified)=>{if let Some(ms)=source_timestamp(data){self.direct_verified(name,size,modified,ms);}self.direct_bytes.fetch_add(size,Ordering::Relaxed);self.writes.fetch_add(1,Ordering::Relaxed);true},Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);false}}
    }
    fn direct_invalidate(&self,prefix:&str)->Result<usize>{
        let _fence=self.index.lock().map_err(|_|anyhow!("vector cache lock"))?;
        let revision=self.direct_revision(prefix).context("vector revision")?.checked_add(1).context("vector revision overflow")?;
        let name=format!("{prefix}.rev");let data=revision.to_le_bytes();let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(&self.root)?;
        f.write_all(&checksum(&name,&data))?;f.write_all(&data)?;f.as_file().sync_all()?;f.persist(self.root.join(name)).map_err(|_|anyhow!("vector revision commit"))?;self.mutation_epoch.fetch_add(1,Ordering::AcqRel);File::open(&self.root)?.sync_all()?;
        // Tombstone is the correctness fence. Cleanup only the known source
        // and owned filenames, streaming without collecting unbounded metadata.
        let mut removed=0usize;
        let directory=self.root.join(prefix);
        if Self::checked_dir(&directory,false)?{
            for shard in fs::read_dir(&directory)?{let shard=shard?;let n=shard.file_name();let Some(n)=n.to_str()else{continue};if n.len()!=2||!n.bytes().all(|c|c.is_ascii_hexdigit())||!Self::checked_dir(&shard.path(),false)?{continue;}
                for item in fs::read_dir(shard.path())?{let item=item?;let n=item.file_name();let Some(n)=n.to_str()else{continue};let m=fs::symlink_metadata(item.path())?;if m.is_file()&&!m.file_type().is_symlink()&&owned(n)&&n.starts_with(prefix){fs::remove_file(item.path())?;removed=removed.saturating_add(1);}}
            }
        }
        // Legacy flat format was capped before this migration.
        for item in fs::read_dir(&self.root)?{let item=item?;let n=item.file_name();let Some(n)=n.to_str()else{continue};if owned(n)&&n.starts_with(prefix){let m=fs::symlink_metadata(item.path())?;if m.is_file()&&!m.file_type().is_symlink(){fs::remove_file(item.path())?;removed=removed.saturating_add(1);}}}
        Ok(removed)
    }
    fn delete(&self,i:&mut Index,name:&str)->bool{let Some(e)=i.files.get(name)else{return true};match fs::remove_file(self.root.join(name)){Ok(())=>{},Err(e)if e.kind()==std::io::ErrorKind::NotFound=>{},Err(_)=>{self.failed.store(true,Ordering::Relaxed);self.errors.fetch_add(1,Ordering::Relaxed);return false;}}i.bytes-=e.size;i.remove_file(name);true}
    fn evict(&self,i:&mut Index)->bool{let n=i.files.iter().min_by_key(|(_,e)|e.access).map(|(k,_)|k.clone());n.is_some_and(|n|self.delete(i,&n))}
    pub(super) fn revision(&self,prefix:&str)->Option<u64>{if self.direct{return self.direct_revision(prefix);}let i=self.index.lock().ok()?;if self.failed.load(Ordering::Relaxed){return None;}Some(*i.revisions.get(prefix).unwrap_or(&0))}
    /// Index presence is only a negative lookup hint. Positive candidates
    /// must still pass get/current checksum, TTL, metadata and revision.
    /// No filesystem call or blocking worker for a known-absent key.
    pub(super) fn indexed(&self,prefix:&str,revision:u64,name:&str)->bool{
        if self.direct{return self.direct_exists(prefix,revision,name);}let Ok(i)=self.index.lock()else{return false;};
        !self.failed.load(Ordering::Relaxed)&&*i.revisions.get(prefix).unwrap_or(&0)==revision&&i.files.contains_key(name)
    }
    pub(super) fn indexed_source(&self,prefix:&str,revision:u64)->bool{
        if self.direct{return self.direct_revision(prefix)==Some(revision)&&(self.legacy_prefixes.as_ref().is_none_or(|p|p.contains(prefix))||Self::checked_dir(&self.root.join(prefix),false).unwrap_or(false));}let Ok(i)=self.index.lock()else{return false;};
        !self.failed.load(Ordering::Relaxed)&&*i.revisions.get(prefix).unwrap_or(&0)==revision&&i.prefix_files.contains_key(prefix)
    }
    pub(super) fn indexed_candidates<'a>(&self,prefix:&str,revision:u64,names:impl IntoIterator<Item=&'a str>)->Vec<&'a str>{
        if self.direct{
            // These are hints, not admitted blocks. Read the common source
            // revision once per batch instead of reopening it per candidate.
            // Every eventual selected block still passes full lookup/current
            // verification, and a concurrent refresh discards all hints.
            if self.direct_revision(prefix)!=Some(revision){return vec![];}
            let out=names.into_iter().filter(|n|self.direct_exists_hint(prefix,n)).collect();
            return if self.direct_revision(prefix)==Some(revision){out}else{vec![]};
        }let Ok(i)=self.index.lock()else{return vec![];};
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
        if self.direct{return self.direct_current(prefix,revision,name,source_ms);}let Ok(mut i)=self.index.lock()else{return BlockState::Unavailable;};
        if self.failed.load(Ordering::Relaxed){return BlockState::Unavailable;}
        if *i.revisions.get(prefix).unwrap_or(&0)!=revision{return BlockState::RevisionChanged;}
        if timestamp_age(source_ms,self.ttl_for_name(name)).is_none(){return BlockState::Expired;}
        let Some(e)=i.files.get(name).cloned()else{return BlockState::Missing;};
        if e.source_ms!=Some(source_ms){return BlockState::Replaced;}
        let valid=fs::symlink_metadata(self.root.join(name)).is_ok_and(|m|m.is_file()&&!m.file_type().is_symlink()&&m.len()==e.size&&m.modified().ok()==Some(e.modified));
        if !valid{self.errors.fetch_add(1,Ordering::Relaxed);self.delete(&mut i,name);return BlockState::Missing;}
        if touch{if let Some(e)=i.files.get_mut(name){e.access=Instant::now();}}
        BlockState::Current
    }
    fn get(&self,prefix:&str,revision:u64,name:&str)->Option<Arc<Vec<u8>>>{if self.direct{return self.direct_get(prefix,revision,name);}let mut i=self.index.lock().ok()?;if self.failed.load(Ordering::Relaxed)||*i.revisions.get(prefix).unwrap_or(&0)!=revision{return None;}let e=i.files.get(name)?.clone();let result=(||->Result<(Vec<u8>,SystemTime,u64)>{let p=self.root.join(name);let meta=fs::symlink_metadata(&p)?;ensure!(meta.is_file()&&!meta.file_type().is_symlink()&&meta.len()==e.size,"invalid parent block file");let data=read_payload(&p,name,e.size,self.ttl_for_name(name))?;let ms=source_timestamp(&data).context("parent block timestamp")?;Ok((data,meta.modified()?,ms))})();match result{Ok((data,modified,ms))=>{let e=i.files.get_mut(name)?;e.access=Instant::now();e.modified=modified;e.source_ms=Some(ms);self.read_bytes.fetch_add(e.size,Ordering::Relaxed);self.hits.fetch_add(1,Ordering::Relaxed);Some(Arc::new(data))},Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);self.delete(&mut i,name);None}}}
    fn put(&self,prefix:&str,revision:u64,name:&str,data:&[u8])->bool{if self.direct{return self.direct_put(prefix,revision,name,data);}let Ok(mut i)=self.index.lock()else{return false};let size=data.len() as u64+HEADER;if self.failed.load(Ordering::Relaxed)||*i.revisions.get(prefix).unwrap_or(&0)!=revision||size>HEADER+block_limit(name)||size>self.quota||source_age(data,self.ttl_for_name(name)).is_none(){return false;}if self.reserve.is_some_and(|reserve|!free_space_allows(available_bytes(&self.root),reserve,size)){self.space_skips.fetch_add(1,Ordering::Relaxed);return false;}if !self.delete(&mut i,name){return false;}while i.files.len()>=self.entry_limit||i.bytes>self.quota-size{if !self.evict(&mut i){return false;}}
        let result=(||->Result<SystemTime>{let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(&self.root)?;f.write_all(&checksum(name,data))?;f.write_all(data)?;f.as_file().sync_all()?;ensure!(source_age(data,self.ttl_for_name(name)).is_some(),"expired parent before commit");let modified=f.as_file().metadata()?.modified()?;f.persist_noclobber(self.root.join(name)).map_err(|_|anyhow!("parent block collision"))?;File::open(&self.root)?.sync_all()?;Ok(modified)})();match result{Ok(modified)=>{i.bytes+=size;i.insert_file(name.to_owned(),Entry{size,access:Instant::now(),modified,source_ms:source_timestamp(data)});self.writes.fetch_add(1,Ordering::Relaxed);true},Err(_)=>{self.errors.fetch_add(1,Ordering::Relaxed);self.failed.store(true,Ordering::Relaxed);false}}}
    fn invalidate(&self,prefix:&str)->Result<usize>{if self.direct{return self.direct_invalidate(prefix);}let mut i=self.index.lock().map_err(|_|anyhow!("parent cache lock"))?;ensure!(!self.failed.load(Ordering::Relaxed),"parent disk unavailable");ensure!(i.revisions.contains_key(prefix)||i.revisions.len()<MAX_REVISIONS,"parent revision cap");let revision=i.revisions.get(prefix).copied().unwrap_or(0).checked_add(1).context("parent revision overflow")?;let name=format!("{prefix}.rev");let data=revision.to_le_bytes();
        // Commit tombstone before deleting data. Even a crash after the rename
        // cannot make the previous generation addressable on restart.
        let result=(||->Result<()>{let mut f=tempfile::Builder::new().prefix(TEMP).rand_bytes(12).tempfile_in(&self.root)?;f.write_all(&checksum(&name,&data))?;f.write_all(&data)?;f.as_file().sync_all()?;f.persist(self.root.join(name)).map_err(|_|anyhow!("parent revision commit"))?;File::open(&self.root)?.sync_all()?;Ok(())})();if let Err(e)=result{self.failed.store(true,Ordering::Relaxed);self.errors.fetch_add(1,Ordering::Relaxed);return Err(e);}i.revisions.insert(prefix.to_owned(),revision);let names=i.files.keys().filter(|n|n.starts_with(prefix)).cloned().collect::<Vec<_>>();let removed=names.iter().filter(|n|self.delete(&mut i,n)).count();ensure!(removed==names.len(),"parent revision committed; old block cleanup failed");Ok(removed)
    }
    fn read_flight(&self,key:&ReadKey)->Arc<ReadFlight>{
        let mut flights=self.read_flights.lock().unwrap();
        flights.retain(|_,f|f.strong_count()>0);
        if let Some(f)=flights.get(key).and_then(Weak::upgrade){
            self.read_coalesced.fetch_add(1,Ordering::Relaxed);return f;
        }
        let f=Arc::new(ReadFlight::new());flights.insert(key.clone(),Arc::downgrade(&f));f
    }
    async fn lookup_shared(self:&Arc<Self>,prefix:String,revision:u64,name:String,defer_index:bool,revalidate_before_return:bool)->Option<Arc<Vec<u8>>>{
        let key=ReadKey{prefix:prefix.clone(),revision,name:name.clone()};
        let flight=self.read_flight(&key);
        let hit=flight.get_or_init(||async {
            let disk=self.clone();let permit=disk.io.clone().acquire_owned().await.ok()?;
            tokio::task::spawn_blocking(move||{
                let _p=permit;
                if defer_index&&disk.direct&&!disk.lookup_indexed(&prefix,revision,&name){return None;}
                disk.get(&prefix,revision,&name)
            }).await.ok().flatten()
        }).await.as_ref()?.clone();
        // Waiters may resume after an edit or a refresh. All of them check
        // the original generation, timestamp and verified file metadata.
        // Raw parent admission has its own before/after immutable metadata
        // fences immediately after this await. Exact/marker consumers have no
        // such admission hook and MUST retain this post-wait validation.
        if revalidate_before_return {
            let ms=source_timestamp(&hit)?;
            if self.current(&key.prefix,revision,&key.name,ms,false)!=BlockState::Current{return None;}
        }
        Some(hit)
    }
    pub(super) async fn lookup(self:&Arc<Self>,prefix:String,revision:u64,name:String)->Option<Arc<Vec<u8>>>{
        if !self.lookup_indexed(&prefix,revision,&name){return None;}
        self.lookup_shared(prefix,revision,name,false,true).await
    }
    /// Pending verified bytes ONLY for ParentCache::insert_ram. The caller
    /// must immediately run its existing before/after immutable metadata
    /// fences, and may not inspect or return these bytes first. This avoids
    /// a third identical sync metadata round trip on the hot parent path.
    pub(super) async fn lookup_for_parent_admission(self:&Arc<Self>,prefix:String,revision:u64,name:String)->Option<Arc<Vec<u8>>>{
        if !self.lookup_indexed(&prefix,revision,&name){return None;}
        self.lookup_shared(prefix,revision,name,false,false).await
    }
    pub(super) async fn store(self:&Arc<Self>,prefix:String,revision:u64,name:String,data:Arc<Vec<u8>>)->bool{let disk=self.clone();let Ok(permit)=disk.io.clone().acquire_owned().await else{return false};tokio::task::spawn_blocking(move||{let _p=permit;disk.put(&prefix,revision,&name,&data)}).await.unwrap_or(false)}
    pub(super) async fn lookup_exact(self:&Arc<Self>,prefix:String,revision:u64,name:String)->Option<Arc<Vec<u8>>>{if !self.direct&&!self.lookup_indexed(&prefix,revision,&name){return None;}self.lookup_shared(prefix,revision,name,true,true).await}
    pub(super) async fn store_exact(self:&Arc<Self>,prefix:String,revision:u64,name:String,data:Arc<Vec<u8>>)->bool{let disk=self.clone();let Ok(permit)=disk.write_io.clone().acquire_owned().await else{return false};tokio::task::spawn_blocking(move||{let _p=permit;disk.put(&prefix,revision,&name,&data)}).await.unwrap_or(false)}
    pub(super) async fn refresh(self:&Arc<Self>,prefix:String)->Result<usize>{let disk=self.clone();let permit=disk.io.clone().acquire_owned().await?;tokio::task::spawn_blocking(move||{let _p=permit;disk.invalidate(&prefix)}).await?}
    pub(super) fn packed_enabled(&self)->bool{self.packed_allowed}
    #[cfg(feature="packed-parent-cache")]
    pub(super) async fn store_packed_page(self:&Arc<Self>,prefix:String,revision:u64,raw_name:String,identity:[u8;32],raw:Arc<Vec<u8>>){
        if !self.packed_enabled(){return;}let Some(name)=packed_name(&raw_name)else{return;};
        let disk=self.clone();let Ok(permit)=disk.write_io.clone().acquire_owned().await else{return;};
        let _=tokio::task::spawn_blocking(move||{
            let _p=permit;if disk.direct_revision(&prefix)!=Some(revision){return;}
            // The page manifest's authenticated identity is the SHA256 of
            // the complete original raw payload, not a renormalized feature.
            let actual:[u8;32]=Sha256::digest(&raw[..]).into();if actual!=identity{disk.packed_errors.fetch_add(1,Ordering::Relaxed);return;}
            match super::parent_packed::encode(&name,identity,&raw){
                Ok(data)=>{let n=data.len()as u64+HEADER;if disk.put(&prefix,revision,&name,&data){disk.packed_written_bytes.fetch_add(n,Ordering::Relaxed);}else{disk.packed_errors.fetch_add(1,Ordering::Relaxed);}},
                Err(_)=>{disk.packed_errors.fetch_add(1,Ordering::Relaxed);}
            }
        }).await;
    }
    #[cfg(feature="packed-parent-cache")]
    pub(super) fn packed_current(&self,prefix:&str,revision:u64,raw_name:&str,pending:&PackedPending)->bool{
        if self.direct_revision(prefix)!=Some(revision)||timestamp_age(pending.source_ms,self.ttl_for_name(raw_name)).is_none(){return false;}
        let Some(raw)=self.direct_path(prefix,raw_name,false).ok()else{return false;};
        let Some(packed)=self.direct_path(prefix,&pending.name,false).ok()else{return false;};
        regular_meta(&raw,block_limit(raw_name)).ok()==Some(pending.raw_meta)&&regular_meta(&packed,block_limit(&pending.name)).ok()==Some(pending.packed_meta)&&self.direct_revision(prefix)==Some(revision)
    }
    #[cfg(feature="packed-parent-cache")]
    pub(super) async fn lookup_packed_page(self:&Arc<Self>,prefix:String,revision:u64,raw_name:String,identity:[u8;32],raw_bytes:u32,at:u64,bbox:[f64;4],complete:bool)->Option<PackedPending>{
        if !self.packed_enabled(){return None;}let name=packed_name(&raw_name)?;let disk=self.clone();
        let permit=disk.io.clone().acquire_owned().await.ok()?;
        tokio::task::spawn_blocking(move||{
            let _p=permit;if disk.direct_revision(&prefix)!=Some(revision){return None;}
            let path=disk.direct_path(&prefix,&name,false).ok()?;
            if !fs::symlink_metadata(&path).is_ok_and(|m|m.is_file()&&!m.file_type().is_symlink()){disk.packed_misses.fetch_add(1,Ordering::Relaxed);return None;}
            let result=(||->Result<PackedPending>{
                let raw_path=disk.direct_path(&prefix,&raw_name,false)?;
                let raw_meta=regular_meta(&raw_path,block_limit(&raw_name))?;
                ensure!(raw_meta.0==u64::from(raw_bytes)+HEADER,"packed raw size");
                let packed_meta=regular_meta(&path,block_limit(&name))?;
                let mut header=[0u8;40];File::open(&raw_path)?.read_exact(&mut header)?;
                let source_ms=u64::from_le_bytes(header[32..].try_into()?);
                ensure!(source_ms==at&&timestamp_age(source_ms,disk.ttl_for_name(&raw_name)).is_some(),"packed age");
                // Authenticate selective read against the complete paged
                // manifest's existing raw digest. Neither raw bytes nor an
                // unverified packed subset become a complete raw RAM block.
                let subset=super::parent_packed::subset(File::open(&path)?,packed_meta.0,&name,identity,source_ms,bbox,complete)?;
                let read_bytes=subset.read_bytes+40;
                let pending=PackedPending{raw:subset.raw,source_ms,raw_meta,packed_meta,name:name.clone(),read_bytes};
                ensure!(disk.packed_current(&prefix,revision,&raw_name,&pending),"packed source changed");
                disk.packed_read_bytes.fetch_add(read_bytes,Ordering::Relaxed);Ok(pending)
            })();
            match result{Ok(p)=>Some(p),Err(_)=>{disk.packed_errors.fetch_add(1,Ordering::Relaxed);None}}
        }).await.ok().flatten()
    }
    #[cfg(feature="packed-parent-cache")]
    pub(super) fn packed_hit(&self){self.packed_hits.fetch_add(1,Ordering::Relaxed);}
    pub(super) fn stats(&self)->serde_json::Value{let i=self.index.lock().unwrap();let mut result=serde_json::json!({"available":!self.failed.load(Ordering::Relaxed),"entries":if self.direct{None}else{Some(i.files.len())},"bytes":if self.direct{None}else{Some(i.bytes)},"index_mode":if self.direct{"direct_sharded"}else{"bounded_lru"},"verified_metadata_entries":if self.direct{Some(i.files.len())}else{None},"session_written_bytes":self.direct_bytes.load(Ordering::Relaxed),"pending_write_bytes":self.pending_bytes.load(Ordering::Relaxed),"exact_read_workers":4,"exact_write_workers":2,"quota_bytes":if self.quota==u64::MAX{None}else{Some(self.quota)},"unlimited":self.quota==u64::MAX,"reserve_bytes":self.reserve,"available_bytes":self.reserve.and_then(|_|available_bytes(&self.root)),"space_skips":self.space_skips.load(Ordering::Relaxed),"index_misses":self.index_misses.load(Ordering::Relaxed),"max_entries":if self.direct{None}else{Some(self.entry_limit)},"hits":self.hits.load(Ordering::Relaxed),"read_coalesced":self.read_coalesced.load(Ordering::Relaxed),"session_read_bytes":self.read_bytes.load(Ordering::Relaxed),"writes":self.writes.load(Ordering::Relaxed),"errors":self.errors.load(Ordering::Relaxed)});let timings=serde_json::json!({"path_probes":self.path_probes.load(Ordering::Relaxed),"path_probe_micros":self.path_probe_micros.load(Ordering::Relaxed),"negative_hits":self.negative_hits.load(Ordering::Relaxed),"negative_limit":NEGATIVE_MAX,"legacy_index_complete":self.legacy_prefixes.is_some(),"packed_enabled":self.packed_enabled(),"packed_hits":self.packed_hits.load(Ordering::Relaxed),"packed_read_bytes":self.packed_read_bytes.load(Ordering::Relaxed),"packed_written_bytes":self.packed_written_bytes.load(Ordering::Relaxed),"packed_misses":self.packed_misses.load(Ordering::Relaxed),"packed_errors":self.packed_errors.load(Ordering::Relaxed),"revision_probes":self.revision_probes.load(Ordering::Relaxed),"revision_probe_micros":self.revision_probe_micros.load(Ordering::Relaxed)});result.as_object_mut().unwrap().extend(timings.as_object().unwrap().clone());result}
}
#[cfg(test)]mod tests{
    use super::*;
    #[tokio::test]
    async fn legacy_flat_parent_is_discoverable_after_unlimited_restart(){
        let dir=tempfile::tempdir().unwrap();let root=dir.path().join("legacy");
        let prefix=source_prefix(Some("legacy"),&[53;32]);
        let tile=map_tile_render_gpu::tile::Tile::new(14,101,102).unwrap();
        let name=block_name(&prefix,&[11;32],&[12;32],0,tile);
        let data=Arc::new(block());
        {
            let disk=ParentDisk::test_open(root.clone(),16*1024*1024,Duration::from_secs(30));
            assert!(disk.store(prefix.clone(),0,name.clone(),data.clone()).await);
            assert!(root.join(&name).is_file());assert!(!root.join(&prefix).exists());
        }
        let disk=Arc::new(ParentDisk::open_policy(root,u64::MAX,Duration::from_secs(30),16,None).unwrap());
        assert!(disk.indexed_source(&prefix,0));
        assert_eq!(disk.indexed_candidates(&prefix,0,[name.as_str()]),vec![name.as_str()]);
        assert_eq!(disk.lookup(prefix.clone(),0,name.clone()).await.as_deref(),Some(data.as_ref()));
    }
    #[tokio::test]
    async fn negative_metadata_hint_is_bounded_and_invalidated_by_persistence(){
        let dir=tempfile::tempdir().unwrap();let disk=Arc::new(ParentDisk::open_policy(dir.path().join("hint"),u64::MAX,Duration::MAX,16,None).unwrap());
        let prefix=source_prefix(None,&[54;32]);let tile=map_tile_render_gpu::tile::Tile::new(14,103,104).unwrap();
        let name=block_name(&prefix,&[13;32],&[14;32],0,tile);
        assert!(!disk.indexed_source(&prefix,0));
        for _ in 0..64{assert!(!disk.indexed(&prefix,0,&name));}
        assert_eq!(disk.path_probes.load(Ordering::Relaxed),1);
        assert_eq!(disk.negative_hits.load(Ordering::Relaxed),63);
        let data=Arc::new(block());assert!(disk.store(prefix.clone(),0,name.clone(),data.clone()).await);
        assert!(disk.indexed_source(&prefix,0));assert!(disk.indexed(&prefix,0,&name));
        assert_eq!(disk.lookup(prefix.clone(),0,name.clone()).await.as_deref(),Some(data.as_ref()));
        assert!(disk.refresh(prefix.clone()).await.is_ok());assert!(!disk.indexed(&prefix,0,&name));
        let bad=block_name(&prefix,&[15;32],&[16;32],1,tile);let path=disk.direct_path(&prefix,&bad,true).unwrap();
        fs::write(&path,b"bad").unwrap();
        let before=disk.path_probes.load(Ordering::Relaxed);
        assert!(!disk.indexed(&prefix,1,&bad));assert!(!disk.indexed(&prefix,1,&bad));
        assert_eq!(disk.path_probes.load(Ordering::Relaxed),before+2);
        // Existing malformed files are not recorded as absent and cannot
        // enter the fully verified cache. Repair remains visible immediately.
        assert!(disk.store(prefix.clone(),1,bad.clone(),data.clone()).await);
        assert_eq!(disk.lookup(prefix,1,bad).await.as_deref(),Some(data.as_ref()));
    }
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

    #[tokio::test]
    async fn identical_concurrent_blocks_share_one_verified_disk_read(){
        let t=tempfile::tempdir().unwrap();
        let disk=Arc::new(ParentDisk::open_policy(t.path().join("flight"),u64::MAX,Duration::MAX,16,None).unwrap());
        let prefix=source_prefix(Some("flight"),&[41;32]);
        let name=exact_name(&prefix,0,"1234567890abcdef",b"key");
        let mut data=block();data.extend(vec![7;128*1024]);let data=Arc::new(data);
        assert!(disk.store_exact(prefix.clone(),0,name.clone(),data.clone()).await);
        let all=disk.io.clone().acquire_many_owned(4).await.unwrap();
        let mut jobs=Vec::new();
        for _ in 0..8{let disk=disk.clone();let prefix=prefix.clone();let name=name.clone();jobs.push(tokio::spawn(async move{disk.lookup_exact(prefix,0,name).await}));}
        tokio::time::timeout(Duration::from_secs(2),async{
            while disk.read_coalesced.load(Ordering::Relaxed)<7{tokio::task::yield_now().await;}
        }).await.expect("all readers joined the same flight");
        drop(all);
        let mut results=Vec::new();for job in jobs{results.push(job.await.unwrap().unwrap());}
        assert!(results.iter().all(|v|Arc::ptr_eq(v,&results[0])&&v.as_slice()==data.as_slice()));
        assert_eq!(disk.hits.load(Ordering::Relaxed),1);
        assert_eq!(disk.read_bytes.load(Ordering::Relaxed),data.len() as u64+HEADER);
        assert_eq!(disk.refresh(prefix.clone()).await.unwrap(),1);
        assert!(disk.lookup_exact(prefix,0,name).await.is_none());
        println!("VECTOR READ FLIGHT PASS: eight concurrent readers, one complete checksummed read");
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
    #[tokio::test]
    async fn immutable_density_marker_is_distinct_durable_and_refresh_fenced(){
        let t=tempfile::tempdir().unwrap();let root=t.path().join("density");let prefix=source_prefix(Some("one"),&[19;32]);
        let tile=map_tile_render_gpu::tile::Tile::new(14,9903,5244).unwrap();
        let make=|revision,filter:[u8;32]|{let mut n=block_name(&prefix,&filter,&[3;32],revision,tile);n.truncate(n.len()-4);n.push_str(".managed.bin");n};
        let original=make(0,[5;32]);let marker=density_marker_name(&prefix,&original).unwrap();
        assert_ne!(marker,original);assert_ne!(marker,density_marker_name(&prefix,&make(0,[6;32])).unwrap());
        assert!(density_marker_name(&prefix,&block_name(&prefix,&[5;32],&[3;32],0,tile)).is_none());
        let mut raw=(now_ms().unwrap()-172800000).to_le_bytes().to_vec();raw.extend(b"DENS1");
        let disk=Arc::new(ParentDisk::open_policy(root.clone(),u64::MAX,Duration::from_secs(1),2,None).unwrap());
        assert!(disk.store(prefix.clone(),0,marker.clone(),Arc::new(raw.clone())).await);
        assert!(disk.lookup(prefix.clone(),0,original.clone()).await.is_none());drop(disk);
        let disk=Arc::new(ParentDisk::open_policy(root,u64::MAX,Duration::from_secs(1),2,None).unwrap());
        assert_eq!(disk.lookup(prefix.clone(),0,marker.clone()).await.as_deref(),Some(&raw));
        assert_eq!(disk.refresh(prefix.clone()).await.unwrap(),1);
        assert!(disk.lookup(prefix.clone(),0,marker.clone()).await.is_none());
        assert!(disk.lookup(prefix.clone(),1,density_marker_name(&prefix,&make(1,[5;32])).unwrap()).await.is_none());
        println!("DENSITY LEDGER DISK PASS: distinct key/filter, aged managed marker recovered after restart, revision refresh removes/fences");
    }
    #[tokio::test]
    async fn unlimited_sharded_exact_does_not_evict_or_skip_busy_workers(){
        let t=tempfile::tempdir().unwrap();let root=t.path().join("durable");let prefix=source_prefix(Some("one"),&[6;32]);
        let disk=Arc::new(ParentDisk::open_policy(root.clone(),u64::MAX,Duration::MAX,2,None).unwrap());
        let keys=(0..12).map(|n|exact_name(&prefix,0,"1234567890abcdef",&[n])).collect::<Vec<_>>();
        let mut old=(now_ms().unwrap()-172_800_000).to_le_bytes().to_vec();old.extend([1,0,0,0,0]);let data=Arc::new(old);
        let all=disk.write_io.clone().acquire_many_owned(2).await.unwrap();
        let writer={let disk=disk.clone();let prefix=prefix.clone();let name=keys[0].clone();let data=data.clone();tokio::spawn(async move{disk.store_exact(prefix,0,name,data).await})};
        tokio::time::sleep(Duration::from_millis(20)).await;assert!(!writer.is_finished());drop(all);assert!(writer.await.unwrap());
        let all=disk.io.clone().acquire_many_owned(4).await.unwrap();
        let reader={let disk=disk.clone();let prefix=prefix.clone();let name=keys[0].clone();tokio::spawn(async move{disk.lookup_exact(prefix,0,name).await})};
        tokio::time::sleep(Duration::from_millis(20)).await;assert!(!reader.is_finished());drop(all);assert_eq!(&*reader.await.unwrap().unwrap(),&*data);
        let mut tasks=Vec::new();for name in keys.iter().skip(1){let disk=disk.clone();let prefix=prefix.clone();let name=name.clone();let data=data.clone();tasks.push(tokio::spawn(async move{disk.store_exact(prefix,0,name,data).await}));}
        for task in tasks{assert!(task.await.unwrap());}
        assert!(disk.stats()["max_entries"].is_null());assert_eq!(disk.stats()["writes"],12);
        assert!(disk.index.lock().unwrap().files.len()<=1024);drop(disk);
        let disk=Arc::new(ParentDisk::open_policy(root,u64::MAX,Duration::MAX,2,None).unwrap());
        assert_eq!(disk.index.lock().unwrap().files.len(),0,"no full startup index");
        for name in &keys{assert_eq!(&*disk.lookup_exact(prefix.clone(),0,name.clone()).await.unwrap(),&*data);}
        assert_eq!(disk.refresh(prefix.clone()).await.unwrap(),12);
        assert!(disk.lookup_exact(prefix.clone(),0,keys[0].clone()).await.is_none());
        assert!(!disk.store_exact(prefix,0,keys[0].clone(),data).await);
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
