//! Short-lived validated PostGIS query bytes, isolated per resident project.
//! Query identity is stable across saved style revisions; never used by metadata,
//! preview or AI database APIs.
use super::{bad, fail, sources, tile_cache, ApiResult, Layer, Shared, diagnostics::SourceRenderFailure};
use map_tile_render_gpu::source_failure::{SourceFailure,SourceFailureKind};
use map_tile_render_gpu::{geometry::FeatureZoom, spatial_mask::MaskFilter};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration,Instant},
};
use tokio::sync::Mutex as AsyncMutex;
use sha2::{Digest,Sha256};
use lru::LruCache;
use std::num::NonZeroUsize;
use super::scene_cache::{FetchedVector,SceneCache};

const SOURCE_CAP: usize = 128;
const SOURCE_BYTES: usize = 8 * tile_cache::MIB;
const ALL_NON_GEOMETRY_V1:u8=1;
const CATALOG_CANONICAL_V2:u8=3;

#[derive(Clone, PartialEq, Eq, Hash)]
struct QueryKey {
    source: [u8;32],
    filter: [u8;32],
    epoch: [u8;32],
    // Current SQL returns all non-geometry attributes. If projection/subset
    // support is added, its exact identity must replace this contract marker.
    attribute_contract:u8,
    bounds: [u64; 4],
    tight_bounds:Option<[u64;4]>,
    // Exactly the effective attribute predicate, including its field/path.
    // Identical predicates at different zooms may safely share source bytes.
    selection: Option<sources::ZoomSelection>,
    simplification: Option<u64>,
    overview_bbox_area: Option<[u64;2]>,
    mask_filter: Option<MaskFilter>,
}

/// Per-composite, not persistent. A bad connection should not consume a
/// full timeout for every layer in a 128-layer map. Other failures are only
/// shared for the exact query key (including bbox, filter and zoom semantics).
#[derive(Default)]
pub(super) struct FailureMemo{
    connections:Mutex<HashMap<usize,SourceFailureKind>>,
    queries:Mutex<HashMap<QueryKey,SourceFailureKind>>,
    oldest_hit:Mutex<Option<Instant>>,
    deadline:Mutex<Option<Instant>>,
    tegola:super::tegola_live::RequestMemo,
}
impl FailureMemo{
    pub(super) fn tegola_memo(&self)->&super::tegola_live::RequestMemo{&self.tegola}
    pub(super) fn record_oldest_hit(&self,at:Instant){let mut old=self.oldest_hit.lock().unwrap();*old=Some(old.map_or(at,|prior|prior.min(at)));}
    pub(super) fn oldest_hit(&self)->Option<Instant>{*self.oldest_hit.lock().unwrap()}
    pub(super) fn record_deadline(&self,at:Instant,ttl:Duration){
        if let Some(at)=at.checked_add(ttl){let mut old=self.deadline.lock().unwrap();*old=Some(old.map_or(at,|prior|prior.min(at)));}
    }
    pub(super) fn deadline(&self)->Option<Instant>{*self.deadline.lock().unwrap()}
    fn get(&self,key:&QueryKey,connection:usize)->Option<SourceFailureKind>{self.connections.lock().unwrap().get(&connection).copied().or_else(||self.queries.lock().unwrap().get(key).copied())}
    fn put(&self,key:QueryKey,connection:usize,kind:SourceFailureKind){if kind==SourceFailureKind::ConnectionUnavailable{self.connections.lock().unwrap().insert(connection,kind);}else{self.queries.lock().unwrap().insert(key,kind);}}
}
fn known_failure(kind:SourceFailureKind,idx:usize)->SourceRenderFailure{SourceRenderFailure::Recoverable{kind,source_idx:idx,strict:fail(SourceFailure(kind).into())}}
/// Plan key omits per-project source alias for ordinary batching only:
/// exact connection/role, operator catalog identity and registered TableRef
/// still match. Authored groups retain their stricter alias and group scope.
#[derive(Clone,Debug,PartialEq,Eq,Hash)]
pub(super) struct GroupKey {
    authority:[u8;32],
    explicit:bool,
    bounds:[u64;4],
    tight_bounds:Option<[u64;4]>,
    selection:Option<sources::ZoomSelection>,
    simplification:Option<u64>,
}
impl GroupKey {
    pub(super) fn for_layer(l:&Layer,bbox:[f64;4],tight:Option<[f64;4]>,zoom:Option<(&FeatureZoom,u8)>,auto:bool)->Option<Self>{
        let binding=l.catalog_leaf.as_ref()?;
        let dsn=l.dsn.as_deref()?;
        let explicit=l.query_group.is_some();
        if (!explicit&&!auto)||l.overlay.is_some(){return None;}
        let authored=if explicit{Some((l.query_group.as_deref()?,l.cache_source_alias.as_str()))}else{None};
        let identity=serde_json::to_vec(&(dsn,binding.source_id(),&binding.table,authored)).ok()?;
        Some(Self{authority:digest(identity),explicit,bounds:bbox.map(f64::to_bits),tight_bounds:tight.map(|b|b.map(f64::to_bits)),
            selection:sources::zoom_selection(zoom),simplification:l.cfg.postgis_simplify_m.map(f64::to_bits)})
    }
    pub(super) fn explicit(&self)->bool{self.explicit}
}
// Rejections never cache data or errors for direct reads. They only skip a
// speculative optimization. Family hint expires quickly and is keyed by the
// exact authorized predicate set and comparable viewport extent, not values.
#[derive(Clone,Debug,Eq,PartialEq,Hash)]
struct BatchRejectKey{group:GroupKey,filters:[u8;32]}
impl BatchRejectKey{
    fn family(&self)->Self{let mut out=self.clone();let extent=|b:[u64;4]|{let b=b.map(f64::from_bits);let bucket=|n:f64|(n.max(1e-12).log2().round() as i64) as u64;[bucket(b[2]-b[0]),bucket(b[3]-b[1]),0,0]};out.group.bounds=extent(out.group.bounds);out.group.tight_bounds=out.group.tight_bounds.map(extent);out}
}
/// Request-scoped bounded union. Identical concurrent requests may share the
/// same immutable active union; only partitions enter durable leaf caches.
/// The weak registry retains neither payload nor connection after callers finish.
struct BatchFlight {
    generation:u64,
    raw:tokio::sync::OnceCell<Option<(geojson::GeoJson,u64,Instant)>>,
}
impl BatchFlight { fn new(generation:u64)->Self{Self{generation,raw:tokio::sync::OnceCell::new()}} }
/// Each partition retains its own alias, quota, epoch and generation fence.
pub(super) struct GroupBatch {
    pub(super) members: Vec<usize>,
    key:GroupKey,
    flight:tokio::sync::OnceCell<Option<Arc<BatchFlight>>>,
}
impl GroupBatch {
    pub(super) fn new(members:Vec<usize>,key:GroupKey)->Self{
        Self{members,key,flight:tokio::sync::OnceCell::new()}
    }
    async fn member(&self,app:&Shared,idx:usize,bbox:[f64;4],tight:Option<[f64;4]>,zoom:Option<(&FeatureZoom,u8)>)->Option<(geojson::GeoJson,u64,Instant)>{
        if GroupKey::for_layer(&app.layers[idx],bbox,tight,zoom,app.source_cache.auto_batch()).as_ref()!=Some(&self.key){return None;}
        let position=self.members.iter().position(|v|*v==idx)?;
        let cache=&app.source_cache;
        let flight=self.flight.get_or_init(||async{
            let layer=&app.layers[idx];
            let binding=layer.catalog_leaf.as_ref()?;
            let dsn=layer.dsn.as_deref()?;
            let filters=self.members.iter().map(|i|{
                let other=&app.layers[*i];
                let ob=other.catalog_leaf.as_ref()?;
                // Defense in depth: planner proves exact common style zoom
                // selection/bbox; never cross an authorized table/DSN/role.
                if other.query_group!=layer.query_group||other.dsn.as_deref()!=Some(dsn)||ob.table!=binding.table||ob.source_id()!=binding.source_id()
                    ||other.cfg.postgis_simplify_m!=layer.cfg.postgis_simplify_m||other.overlay.is_some()
                    ||(self.key.explicit&&other.cache_source_alias!=layer.cache_source_alias){return None;}
                Some(ob.filter.clone())
            }).collect::<Option<Vec<_>>>()?;
            let reject=BatchRejectKey{group:self.key.clone(),filters:digest(serde_json::to_vec(&filters).ok()?)};
            // A second HTTP request may join the same exact authorized union,
            // not merely wait for its lock and repeat SQL afterwards.
            let ticket=cache.generation.load(Ordering::Relaxed);
            let (flight,joined)=cache.batch_join(&reject,ticket);
            if joined{cache.batch_coalesced.fetch_add(1,Ordering::Relaxed);}
            flight.raw.get_or_init(||async{
            if cache.batch_rejected(&reject){cache.batch_cooldown_skips.fetch_add(1,Ordering::Relaxed);super::observability::layer_stage("postgis_group",&layer.cfg.id,idx,Duration::ZERO,"speculative_cooldown");return None;}
            let at=Instant::now();
            cache.queries.fetch_add(1,Ordering::Relaxed);
            cache.batch_started.fetch_add(1,Ordering::Relaxed);
            let data=match sources::postgis_composite_group_data(dsn,&binding.table,bbox,tight,&filters,zoom,layer.cfg.postgis_simplify_m).await{
                Ok(v)=>v,
                Err(error)=>{if error.downcast_ref::<SourceFailure>().is_some_and(|e|matches!(e.0,SourceFailureKind::FeatureBudget|SourceFailureKind::QueryTimeout)){cache.remember_batch_rejection(reject,ticket);}
                    cache.failures.fetch_add(1,Ordering::Relaxed);cache.batch_fallbacks.fetch_add(1,Ordering::Relaxed);
                    super::observability::layer_stage("postgis_group",&layer.cfg.id,idx,at.elapsed(),super::observability::source_error(&error));return None;}
            };
            cache.completed.fetch_add(1,Ordering::Relaxed);
            // Reject malformed membership before any child can consume it.
            let geojson::GeoJson::FeatureCollection(c)=&data.geojson else{cache.batch_fallbacks.fetch_add(1,Ordering::Relaxed);return None;};
            if c.features.iter().any(|f|member_flags(f,self.members.len()).is_none()){cache.batch_fallbacks.fetch_add(1,Ordering::Relaxed);return None;}
            cache.batch_completed.fetch_add(1,Ordering::Relaxed);
            Some((data.geojson,ticket,at))
            }).await;
            Some(flight)
        }).await.as_ref()?;
        let (raw,ticket,at)=flight.raw.get()?.as_ref()?;
        let geojson::GeoJson::FeatureCollection(c)=raw else{return None;};
        let mut selected=Vec::new();
        for f in &c.features{
            if member_flags(f,self.members.len())?[position].as_bool()? {
                let mut feature=f.clone();
                if let Some(fields)=feature.foreign_members.as_mut(){fields.remove("_query_members");if fields.is_empty(){feature.foreign_members=None;}}
                selected.push(feature);
            }
        }
        let mut j=geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:selected,foreign_members:None});
        super::parent_vector_cache::canonicalize(&mut j);
        Some((j,*ticket,*at))
    }
}
fn member_flags(f:&geojson::Feature,len:usize)->Option<&Vec<serde_json::Value>>{
    let values=f.foreign_members.as_ref()?.get("_query_members")?.as_array()?;
    (values.len()==len&&values.iter().all(|v|v.is_boolean())).then_some(values)
}

#[derive(Clone, Copy)]
pub(super) struct SourceIdentity { pub(super) source:[u8;32], pub(super) filter:[u8;32] }
fn digest(bytes: impl AsRef<[u8]>) -> [u8;32] { let value=Sha256::digest(bytes.as_ref()); let mut out=[0;32]; out.copy_from_slice(&value); out }
/// Length-delimited serialization and SHA-256 preserve the full exact DSN
/// (role, DB, options), configured and project source alias, table/geometry
/// and effective inherited predicate WITHOUT retaining credentials in keys.
pub(super) fn source_identities(layers:&[Layer])->anyhow::Result<Vec<Option<SourceIdentity>>> {
    layers.iter().map(|l| {
        let Some(dsn)=l.dsn.as_deref() else{return Ok(None)};
        let (source,filter)=match &l.catalog_leaf{
            Some(b)=>(serde_json::to_vec(&("catalog",&l.cache_source_alias,dsn,b.source_id(),&b.table))?,
                      serde_json::to_vec(&b.filter)?),
            None=>(serde_json::to_vec(&("configured",&l.cache_source_alias,dsn,&l.cfg.table,&l.cfg.geometry_column))?,
                   b"null".to_vec()),
        };
        Ok(Some(SourceIdentity{source:digest(source),filter:digest(filter)}))
    }).collect()
}
/// Only the launcher validates and sets this immutable generation contract.
/// External catalog aliases/DSNs, unknown tables and mismatched pointers are
/// never granted a longer exact-result lifetime merely because they use OSM.
pub(super) fn managed_regional_source(l:&Layer)->Option<String>{
    let generation=std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION").ok()?;
    if generation.len()!=16||!generation.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')){return None;}
    let binding=l.catalog_leaf.as_ref()?;
    if binding.source_id()!="regional"||binding.table.schema!=format!("map_region_{generation}")
       ||!matches!(binding.table.table.as_str(),"planet_osm_point"|"planet_osm_line"|"planet_osm_polygon")
       ||binding.table.geometry_column!="way"||l.dsn.as_deref()!=Some(std::env::var("MAP_REGION_DSN").ok()?.as_str()){return None;}
    Some(generation)
}
pub(super) fn managed_regional_generation(l:&Layer)->Option<String>{
    let generation=managed_regional_source(l)?;
    let pointer=std::env::var_os("MAP_POSTGIS_FINAL_STATIC_POINTER")?;
    let meta=std::fs::symlink_metadata(&pointer).ok()?;
    if !meta.is_file()||meta.len()>32{return None;}
    if std::fs::read_to_string(pointer).ok()?.trim()!=generation{return None;}
    Some(generation)
}
fn env_u64(name:&str,default:u64,min:u64,max:u64)->anyhow::Result<u64>{
    let value=match std::env::var(name){
        Ok(v)=>v.parse::<u64>().map_err(|_|anyhow::anyhow!("invalid {name}"))?,
        Err(std::env::VarError::NotPresent)=>default,
        Err(_)=>anyhow::bail!("invalid {name}"),
    };
    anyhow::ensure!((min..=max).contains(&value),"invalid {name} range {min}..{max}");
    Ok(value)
}
fn env_cache_mib(name:&str,default:u64,automatic:u64,min:u64,max:u64)->anyhow::Result<u64>{
    match std::env::var(name){
        Ok(v) if v=="auto"=>Ok(automatic.clamp(min,max)),
        Ok(v)=>{let n=v.parse::<u64>().map_err(|_|anyhow::anyhow!("invalid {name}"))?;anyhow::ensure!((min..=max).contains(&n),"invalid {name} range {min}..{max}");Ok(n)},
        Err(std::env::VarError::NotPresent)=>Ok(default),
        Err(_)=>anyhow::bail!("invalid {name}")
    }
}
fn automatic_cache_mib(memory:Option<u64>)->u64{memory.map_or(32,|m|(m/32).clamp(8,1024))}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Mode{Off,Write,ReadWrite}
impl Mode{
    fn parse(value:&str)->anyhow::Result<Self>{match value{
        "off"=>Ok(Self::Off),"write"=>Ok(Self::Write),"read-write"=>Ok(Self::ReadWrite),
        _=>anyhow::bail!("MAP_POSTGIS_QUERY_CACHE_MODE must be off, write or read-write")
    }}
    fn name(self)->&'static str{match self{Self::Off=>"off",Self::Write=>"write",Self::ReadWrite=>"read-write"}}
}
#[derive(Clone)]
struct Policy{ttl:Duration,mode:Mode,scope_bytes:usize,source_bytes:usize,epoch:[u8;32],disk_miss_reuse:bool,auto_batch:bool,tight_polygon_bounds:bool,scene_bytes:usize}
impl Policy{
    fn defaults(ttl:Duration)->Self{Self{ttl,mode:if ttl.is_zero(){Mode::Off}else{Mode::ReadWrite},
        scope_bytes:SOURCE_BYTES,source_bytes:SOURCE_BYTES,epoch:digest(b""),disk_miss_reuse:false,auto_batch:false,tight_polygon_bounds:true,scene_bytes:0}}
    fn configured()->anyhow::Result<(Self,usize)>{
        let ttl=Duration::from_secs(env_u64("MAP_POSTGIS_QUERY_CACHE_TTL_SECS",10,0,30)?);
        let mode=Mode::parse(&match std::env::var("MAP_POSTGIS_QUERY_CACHE_MODE"){
            Ok(v)=>v,Err(std::env::VarError::NotPresent)=>"read-write".into(),Err(_)=>anyhow::bail!("invalid MAP_POSTGIS_QUERY_CACHE_MODE"),
        })?;
        let auto=automatic_cache_mib(super::admission::cache_memory_mib());
        let global_mib=env_cache_mib("MAP_POSTGIS_QUERY_CACHE_GLOBAL_MIB",32,auto,1,4096)?;
        let scope_mib=env_cache_mib("MAP_POSTGIS_QUERY_CACHE_SCOPE_MIB",8,(global_mib/2).max(1),1,2048)?;
        let source_mib=env_cache_mib("MAP_POSTGIS_QUERY_CACHE_SOURCE_MIB",8,(scope_mib/2).max(1),1,1024)?;
        let global=global_mib as usize*tile_cache::MIB;let scope=scope_mib as usize*tile_cache::MIB;let source=source_mib as usize*tile_cache::MIB;
        anyhow::ensure!(source<=scope&&scope<=global,"query cache quotas must satisfy source <= project <= global");
        let disk_miss_reuse=env_u64("MAP_POSTGIS_QUERY_CACHE_DISK_MISS_REUSE",0,0,1)?!=0;
        let auto_batch=env_u64("MAP_POSTGIS_AUTO_BATCH",1,0,1)?!=0&&!super::request_guard::public_viewer_enabled();
        let tight_polygon_bounds=env_u64("MAP_POSTGIS_TIGHT_POLYGON_BOUNDS",1,0,1)?!=0;
        let scene_bytes=if super::request_guard::public_viewer_enabled(){0}else{(env_cache_mib("MAP_POSTGIS_SCENE_CACHE_MIB",8,(scope_mib/3).min(256),0,256)? as usize*tile_cache::MIB).min(scope)};
        let epoch=match std::env::var("MAP_POSTGIS_QUERY_CACHE_EPOCH"){
            Ok(v)=>v,Err(std::env::VarError::NotPresent)=>String::new(),Err(_)=>anyhow::bail!("invalid MAP_POSTGIS_QUERY_CACHE_EPOCH"),
        };
        anyhow::ensure!(epoch.len()<=128&&!epoch.chars().any(|c|c.is_control()),"invalid MAP_POSTGIS_QUERY_CACHE_EPOCH");
        Ok((Self{ttl,mode:if ttl.is_zero(){Mode::Off}else{mode},scope_bytes:scope,source_bytes:source,epoch:digest(epoch),disk_miss_reuse,auto_batch,tight_polygon_bounds,scene_bytes},global))
    }
}
pub(super) struct SourceCache {
    pub(super) parent:super::parent_vector_cache::ParentCache,
    pub(super) scenes:SceneCache,
    policy:Policy,
    budget:Arc<tile_cache::CacheBudget>,
    entries: Mutex<tile_cache::ByteCache<QueryKey>>,
    inflight: Mutex<HashMap<QueryKey, Weak<AsyncMutex<()>>>>,
    timeout_cooldown: Mutex<HashMap<QueryKey,Instant>>,
    timeout_cooldown_hits:AtomicU64,
    generation:AtomicU64,
    hits: AtomicU64,
    queries: AtomicU64,
    completed: AtomicU64,
    failures: AtomicU64,
    batch_started:AtomicU64,
    batch_completed:AtomicU64,
    batch_fallbacks:AtomicU64,
    batch_cooldown_skips:AtomicU64,
    batch_rejects:Mutex<LruCache<BatchRejectKey,Instant>>,
    batch_families:Mutex<LruCache<BatchRejectKey,Instant>>,
    batch_inflight:Mutex<HashMap<BatchRejectKey,Weak<BatchFlight>>>,
    batch_coalesced:AtomicU64,
    invalidations:AtomicU64,
    removed:AtomicU64,
}
impl SourceCache {
    pub(super) fn new(ttl: Duration, budget: Arc<tile_cache::CacheBudget>) -> Arc<Self> {
        Self::with_policy(Policy::defaults(ttl),budget.clone(),super::parent_vector_cache::ParentCache::disabled(budget))
    }
    fn with_policy(policy:Policy,budget:Arc<tile_cache::CacheBudget>,parent:super::parent_vector_cache::ParentCache)->Arc<Self>{
        Arc::new(Self{
            entries:Mutex::new(tile_cache::ByteCache::with_ttl(SOURCE_CAP.max(policy.scope_bytes/tile_cache::MIB*8).min(8192),policy.scope_bytes,budget.clone(),policy.ttl)),
            scenes:SceneCache::new(budget.clone(),if policy.mode==Mode::ReadWrite{policy.scene_bytes}else{0},policy.ttl),
            policy,budget,parent,inflight:Mutex::new(HashMap::new()),timeout_cooldown:Mutex::new(HashMap::new()),timeout_cooldown_hits:AtomicU64::new(0),generation:AtomicU64::new(0),
            hits:AtomicU64::new(0),queries:AtomicU64::new(0),completed:AtomicU64::new(0),
            failures:AtomicU64::new(0),batch_started:AtomicU64::new(0),batch_completed:AtomicU64::new(0),batch_fallbacks:AtomicU64::new(0),batch_cooldown_skips:0.into(),batch_rejects:Mutex::new(LruCache::new(NonZeroUsize::new(256).unwrap())),batch_families:Mutex::new(LruCache::new(NonZeroUsize::new(128).unwrap())),batch_inflight:Mutex::new(HashMap::new()),batch_coalesced:0.into(),invalidations:AtomicU64::new(0),removed:AtomicU64::new(0)
        })
    }
    pub(super) fn configured()->anyhow::Result<(Arc<Self>,Arc<tile_cache::CacheBudget>)>{
        let (policy,global)=Policy::configured()?;
        let budget=tile_cache::CacheBudget::new(global);
        let parent=super::parent_vector_cache::ParentCache::configured(budget.clone(),super::request_guard::public_viewer_enabled())?;
        Ok((Self::with_policy(policy,budget.clone(),parent),budget))
    }
    #[cfg(test)]
    pub(super) fn write_only_for_test(ttl:Duration,budget:Arc<tile_cache::CacheBudget>)->Arc<Self>{
        let mut policy=Policy::defaults(ttl);policy.mode=Mode::Write;Self::with_policy(policy,budget.clone(),super::parent_vector_cache::ParentCache::disabled(budget))
    }
    pub(super) fn fork(&self)->Arc<Self>{Self::with_policy(self.policy.clone(),self.budget.clone(),self.parent.fork(self.budget.clone()))}
    pub(super) fn ttl(&self) -> Duration {self.policy.ttl}
    pub(super) fn final_cache_readable(&self)->bool{self.readable()}
    pub(super) fn final_cache_generation(&self)->u64{self.generation.load(Ordering::Acquire)}
    pub(super) fn final_exact_ttl(&self,l:&Layer)->Duration{
        if managed_regional_generation(l).is_some(){Duration::from_secs(300).max(self.ttl())}else{self.ttl()}
    }
    pub(super) fn auto_batch(&self)->bool{self.policy.auto_batch}
    pub(super) fn tight_bounds_enabled(&self)->bool{self.policy.tight_polygon_bounds}
    #[cfg(test)]
    pub(super) fn without_auto_batch_for_test(&self)->Arc<Self>{let mut p=self.policy.clone();p.auto_batch=false;Self::with_policy(p,self.budget.clone(),self.parent.fork(self.budget.clone()))}
    fn readable(&self)->bool{self.policy.mode==Mode::ReadWrite&&!self.policy.ttl.is_zero()}
    fn writable(&self)->bool{self.policy.mode!=Mode::Off&&!self.policy.ttl.is_zero()}
    pub(super) fn disk_miss_reuse(&self)->bool{self.readable()&&self.policy.disk_miss_reuse}
    pub(super) fn source_epoch(&self)->[u8;32]{self.policy.epoch}
    #[cfg(test)]
    fn lookup(&self,key:&QueryKey)->Option<Arc<Vec<u8>>>{self.lookup_timed(key).map(|(data,_,_)|data)}
    fn lookup_timed(&self,key:&QueryKey)->Option<(Arc<Vec<u8>>,Instant,u64)>{
        if self.readable(){
            let mut entries=self.entries.lock().unwrap();let generation=self.generation.load(Ordering::Relaxed);
            let (value,reason)=entries.get_fresh_diagnostic(key);
            tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),key_id=super::observability::opaque_cache_key(key),reason,ttl_seconds=self.ttl().as_secs(),entries=entries.len(),scope_bytes=entries.bytes(),"postgis_raw_cache_lookup");
            value.map(|(bytes,at)|(bytes,at,generation))
        }else{None}
    }
    fn join(&self, key: &QueryKey) -> Arc<AsyncMutex<()>> {
        let mut map = self.inflight.lock().unwrap();
        map.retain(|_, v| v.strong_count() > 0);
        if let Some(lock) = map.get(key).and_then(Weak::upgrade) { return lock; }
        let lock = Arc::new(AsyncMutex::new(()));
        map.insert(key.clone(), Arc::downgrade(&lock));
        lock
    }
    fn batch_join(&self,key:&BatchRejectKey,generation:u64)->(Arc<BatchFlight>,bool){
        let mut map=self.batch_inflight.lock().unwrap();
        map.retain(|_,v|v.strong_count()>0);
        if let Some(flight)=map.get(key).and_then(Weak::upgrade){
            // Completed values may be reused only under the existing readable
            // cache TTL. Cache-off can still join work already in progress.
            let compatible=flight.generation==generation&&match flight.raw.get(){
                None=>true,
                Some(Some((_,_,at)))=>self.readable()&&at.elapsed()<self.ttl(),
                Some(None)=>false,
            };
            if compatible{return (flight,true);}
        }
        let flight=Arc::new(BatchFlight::new(generation));
        map.insert(key.clone(),Arc::downgrade(&flight));(flight,false)
    }
    fn batch_rejected(&self,key:&BatchRejectKey)->bool{let now=Instant::now();self.batch_rejects.lock().unwrap().peek(key).is_some_and(|at|*at>now)||self.batch_families.lock().unwrap().peek(&key.family()).is_some_and(|at|*at>now)}
    fn remember_batch_rejection(&self,key:BatchRejectKey,ticket:u64){let mut exact=self.batch_rejects.lock().unwrap();let mut family=self.batch_families.lock().unwrap();if self.generation.load(Ordering::Relaxed)!=ticket{return;}family.put(key.family(),Instant::now()+Duration::from_secs(10));exact.put(key,Instant::now()+Duration::from_secs(120));}
    fn forget(&self,key:&QueryKey){self.entries.lock().unwrap().remove(key);}
    // Coalesced waiters after a real timeout must not each launch another
    // ten-second query. This retains only a typed error, never empty/stale data.
    fn recently_timed_out(&self,key:&QueryKey)->bool{
        if !self.readable(){return false;}
        let mut map=self.timeout_cooldown.lock().unwrap();
        map.retain(|_,at|at.elapsed()<Duration::from_secs(2));
        let hit=map.contains_key(key);if hit{self.timeout_cooldown_hits.fetch_add(1,Ordering::Relaxed);}hit
    }
    fn remember_timeout(&self,key:&QueryKey,ticket:u64){
        if !self.readable(){return;}
        let mut map=self.timeout_cooldown.lock().unwrap();
        if self.generation.load(Ordering::Relaxed)!=ticket{return;}
        map.retain(|_,at|at.elapsed()<Duration::from_secs(2));
        if map.len()<SOURCE_CAP{map.insert(key.clone(),Instant::now());}
    }
    fn clear_timeout(&self,key:&QueryKey){self.timeout_cooldown.lock().unwrap().remove(key);}
    pub(super) fn invalidate_source(&self,identity:SourceIdentity)->usize{
        let mut entries=self.entries.lock().unwrap();
        // Keep removal and generation change atomic with store(). Older
        // in-flight queries (even from former style revisions) cannot refill.
        let generation=self.generation.fetch_add(1,Ordering::Relaxed)+1;
        self.batch_rejects.lock().unwrap().clear();self.batch_families.lock().unwrap().clear();
        self.scenes.invalidate(identity.source,generation);
        self.timeout_cooldown.lock().unwrap().retain(|key,_|key.source!=identity.source);
        let count=entries.remove_where(|key|key.source==identity.source);
        self.invalidations.fetch_add(1,Ordering::Relaxed);
        self.removed.fetch_add(count as u64,Ordering::Relaxed);
        count
    }
    #[cfg(test)]
    fn store(&self,key:QueryKey,ticket:u64,data:Arc<Vec<u8>>){
        if !self.writable(){return;}
        let mut entries=self.entries.lock().unwrap();
        if self.generation.load(Ordering::Relaxed)!=ticket{return;}
        let source=key.source;
        entries.put_scoped(key,data,self.policy.source_bytes,|k|k.source==source);
    }
    fn store_at(&self,key:QueryKey,ticket:u64,data:Arc<Vec<u8>>,at:Instant){self.store_with_residency(key,ticket,data,at,None)}
    fn store_disk_at(&self,key:QueryKey,ticket:u64,data:Arc<Vec<u8>>,at:Instant,ttl:Duration){self.store_with_residency(key,ticket,data,at,Some(ttl))}
    fn store_with_residency(&self,key:QueryKey,ticket:u64,data:Arc<Vec<u8>>,at:Instant,durable:Option<Duration>){
        let debug=tracing::enabled!(target:super::observability::TARGET,tracing::Level::DEBUG);
        let key_id=if debug{super::observability::opaque_cache_key(&key)}else{0};
        let payload_bytes=data.capacity();
        if !self.writable(){
            tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),key_id,reason="cache_disabled",payload_bytes,"postgis_raw_cache_admission");return;
        }
        let mut entries=self.entries.lock().unwrap();
        if self.generation.load(Ordering::Relaxed)!=ticket{
            tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),key_id,reason="generation_changed",payload_bytes,"postgis_raw_cache_admission");return;
        }
        let source=key.source;
        let reason=if let Some(ttl)=durable{entries.put_scoped_resident_at(key,data,self.policy.source_bytes,|k|k.source==source,at,ttl)}else{entries.put_scoped_diagnostic(key,data,self.policy.source_bytes,|k|k.source==source,at)};
        tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),key_id,reason,payload_bytes,entries=entries.len(),scope_bytes=entries.bytes(),scope_limit=self.policy.scope_bytes,source_limit=self.policy.source_bytes,global_bytes=self.budget.used(),global_limit=self.budget.limit(),ttl_seconds=self.ttl().as_secs(),"postgis_raw_cache_admission");
    }
    pub(super) fn stats(&self) -> serde_json::Value {
        let entries=self.entries.lock().unwrap();
        serde_json::json!({
            "parent":self.parent.stats(),
            "exact_disk":self.parent.exact_stats(),
            "scenes":self.scenes.stats(),
            "enabled": self.writable(), "mode": self.policy.mode.name(), "ttl_seconds": self.policy.ttl.as_secs(),
            "disk_miss_reuse":self.disk_miss_reuse(),
            "hits": self.hits.load(Ordering::Relaxed),
            "queries_started": self.queries.load(Ordering::Relaxed),
            "queries_completed": self.completed.load(Ordering::Relaxed),
            "query_failures": self.failures.load(Ordering::Relaxed),
            "timeout_cooldown_hits": self.timeout_cooldown_hits.load(Ordering::Relaxed),
            "auto_batch":self.auto_batch(),
            "tight_polygon_bounds":self.tight_bounds_enabled(),
            "batch_queries_started":self.batch_started.load(Ordering::Relaxed),
            "batch_queries_completed":self.batch_completed.load(Ordering::Relaxed),
            "batch_fallbacks":self.batch_fallbacks.load(Ordering::Relaxed),
            "batch_budget_cooldown_skips":self.batch_cooldown_skips.load(Ordering::Relaxed),
            "batch_speculative_cooldown_skips":self.batch_cooldown_skips.load(Ordering::Relaxed),
            "batch_coalesced":self.batch_coalesced.load(Ordering::Relaxed),
            "invalidations":self.invalidations.load(Ordering::Relaxed),
            "removed_entries":self.removed.load(Ordering::Relaxed),
            "entries":entries.len(),"bytes":entries.bytes(),
            "max_entries_per_scope": SOURCE_CAP,
            "max_bytes_per_source":self.policy.source_bytes,
            "max_bytes_per_scope": self.policy.scope_bytes,
            "max_bytes_all_scopes": self.budget.limit(),
            "bytes_all_scopes":self.budget.used()
        })
    }
}

/// Push only existing opt-in screen-space visibility rules. Native bbox
/// is an upper bound on the component rendered extent; retain a 5% margin.
pub(super) fn overview_bbox_threshold(style:&map_tile_render_gpu::geometry::Style,z:u8,simplify:Option<f64>)->Option<sources::OverviewExtent>{
    if simplify.is_none()||!style.generalize||style.spatial_mask.is_some(){return None;}
    let rules=style.generalization.as_ref().filter(|r|z<=r.max_zoom)?;
    let metres=map_tile_render_gpu::generalization::metres_per_px(z);
    let polygon_area_m2=if style.pattern.is_none(){0.95*rules.min_polygon_bbox_px2*metres*metres}else{0.};
    let line_diagonal_sq_m2=0.95*(rules.min_line_extent_px*metres).powi(2);
    (polygon_area_m2>0.||line_diagonal_sq_m2>0.).then_some(sources::OverviewExtent{polygon_area_m2,line_diagonal_sq_m2})
}
/// A configured OSM polygon overview already opts into metre
/// simplification and screen-space generalization. At world/region scales a
/// fixed 60m tolerance can be far below a pixel, exploding fill+stroke meshes.
/// Use a bounded fraction of the native pixel, deterministic for the entire
/// source feature at a given zoom (never tile-clipped simplification).
pub(super) fn overview_effective_simplification(l:&Layer,style:&map_tile_render_gpu::geometry::Style,z:u8)->Option<f64>{
    let configured=l.cfg.postgis_simplify_m?;
    let polygon_role=l.catalog_leaf.as_ref().is_some_and(|b|matches!(b.source_id(),"regional"|"classic-osm")&&b.table.table=="planet_osm_polygon");
    Some(overview_screen_tolerance(style,z,configured,l.cfg.max_zoom,polygon_role,l.overlay.is_some()))
}
fn overview_screen_tolerance(style:&map_tile_render_gpu::geometry::Style,z:u8,configured:f64,max_zoom:u8,polygon_role:bool,overlay:bool)->f64{
    if !polygon_role||max_zoom>11||z>11||overlay||!style.generalize
        ||style.label.as_ref().is_some_and(|l|l.active(z))||style.pattern.is_some()||style.polygon_fills.is_some()
        ||style.hatch.is_some()||style.casing.is_some()||style.spatial_mask.is_some()||style.symbol_passes.is_some()
        ||style.dash.is_some()||style.line_options.as_ref().is_some_and(|o|o.dash_pattern.is_some())
        ||style.expressions.is_some()||style.road_attributes||style.line_grade||style.building_aggregation.is_some(){
        return configured;
    }
    if !style.generalization.as_ref().is_some_and(|r|z<=r.max_zoom&&r.min_polygon_bbox_px2>0.&&!r.aggregate_buildings){return configured;}
    // Preserve the operator's minimum tolerance and the existing SQL bound.
    // 0.35px at z7 is about 428m; at z8 about 214m; at z10 the
    // stock configured 60m still wins. Never apply this to strict detail.
    configured.max((0.35*map_tile_render_gpu::generalization::metres_per_px(z)).min(1000.))
}
/// Version only the final PNG namespace of projects whose eligible saved
/// overview policy can change pixels. Raw keys already encode tolerance.
pub(super) fn overview_projection_policy(l:&Layer)->bool{
    (l.cfg.min_zoom..=l.cfg.max_zoom.min(11)).any(|z|overview_effective_simplification(l,&l.cfg.style,z)!=l.cfg.postgis_simplify_m)
}
/// For unlabeled homogeneous geometry, no shared point/label candidate can
/// depend on the 1200 px collision halo. Explicit coarse simplification
/// keeps the broad exact membership but selects by a tighter native bbox.
/// Unknown/point/mixed metadata still use the original bounds in SQL.
pub(super) fn tight_polygon_bounds(style:&map_tile_render_gpu::geometry::Style,tile:map_tile_render_gpu::tile::Tile,bbox:[f64;4],simplify:Option<f64>)->Option<[f64;4]>{
    if style.label.as_ref().is_some_and(|l|l.active(tile.z))||style.symbol_passes.is_some()||style.spatial_mask.is_some(){return None;}
    let coarse=simplify.is_some()&&tile.z<=12&&style.generalize&&style.building_aggregation.is_none()&&!style.generalization.as_ref().is_some_and(|g|g.aggregate_buildings);
    if simplify.is_some()&&!coarse{return None;}
    let tolerance=style.generalization.as_ref().filter(|r|style.generalize&&tile.z<=r.max_zoom).map_or(0.,|r|r.polygon_tolerance_px.max(r.line_tolerance_px));
    let padding=style.query_padding_for_zoom(tile.z)+2.*tolerance+16.;
    let padded=if coarse{[64.,128.,256.,512.,1024.].into_iter().find(|p|*p>=padding)?}else{[256.,512.,1024.].into_iter().find(|p|*p>=padding)?};
    let tight=tile.lonlat_bounds(padded);
    (tight!=bbox&&tight[0]>=bbox[0]&&tight[1]>=bbox[1]&&tight[2]<=bbox[2]&&tight[3]<=bbox[3]).then_some(tight)
}
/// All render paths have an owned render permit before entering this method.
/// Same-source duplicate misses serialize behind a bounded set of weak locks;
/// no cache lock is held during I/O or parsing. Failed/cancelled requests are
/// never inserted. Off does not store; write-only never reads or coalesces.
pub(super) async fn fetch(
    app: &Shared,
    idx: usize,
    bbox: [f64; 4],
    zoom: Option<(&FeatureZoom, u8)>,
    mask_filter: Option<&MaskFilter>,
) -> ApiResult<geojson::GeoJson> {
    fetch_diagnostic(app,idx,bbox,zoom,mask_filter,false,None).await.map_err(SourceRenderFailure::strict)
}
pub(super) async fn fetch_with_tile(app:&Shared,idx:usize,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,mask_filter:Option<&MaskFilter>,tile:map_tile_render_gpu::tile::Tile)->ApiResult<geojson::GeoJson>{
    fetch_diagnostic_with_tile(app,idx,bbox,zoom,mask_filter,false,None,Some(tile)).await.map_err(SourceRenderFailure::strict)
}
/// Same source selection/cache namespace as strict rendering. Only this
/// internal path retains the typed failure; a fresh retry bypasses both reads.
pub(super) async fn fetch_diagnostic(
    app:&Shared,idx:usize,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,
    mask_filter:Option<&MaskFilter>,fresh:bool,memo:Option<&FailureMemo>,
)->Result<geojson::GeoJson,SourceRenderFailure>{
    fetch_diagnostic_with_tile(app,idx,bbox,zoom,mask_filter,fresh,memo,None).await
}
pub(super) async fn fetch_diagnostic_with_tile(app:&Shared,idx:usize,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,mask_filter:Option<&MaskFilter>,fresh:bool,memo:Option<&FailureMemo>,tile:Option<map_tile_render_gpu::tile::Tile>)->Result<geojson::GeoJson,SourceRenderFailure>{
    fetch_group_diagnostic_with_tile(app,idx,bbox,zoom,mask_filter,fresh,memo,tile,None,None).await
}
pub(super) async fn fetch_group_diagnostic_with_tile(app:&Shared,idx:usize,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,mask_filter:Option<&MaskFilter>,fresh:bool,memo:Option<&FailureMemo>,tile:Option<map_tile_render_gpu::tile::Tile>,group:Option<&GroupBatch>,style:Option<&map_tile_render_gpu::geometry::Style>)->Result<geojson::GeoJson,SourceRenderFailure>{
    fetch_vector_diagnostic_with_tile(app,idx,bbox,zoom,mask_filter,fresh,memo,tile,group,style).await?.into_json().map_err(|e|SourceRenderFailure::Fatal(fail(e)))
}
fn query_context(app:&Shared,idx:usize,identity:SourceIdentity,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,mask_filter:Option<&MaskFilter>,tile:Option<map_tile_render_gpu::tile::Tile>,style:Option<&map_tile_render_gpu::geometry::Style>)->(QueryKey,Option<[f64;4]>,Option<sources::OverviewExtent>){
    let l=&app.layers[idx];let cache=&app.source_cache;
    let simplify=if mask_filter.is_none(){style.zip(tile).map_or(l.cfg.postgis_simplify_m,|(style,tile)|overview_effective_simplification(l,style,tile.z))}else{l.cfg.postgis_simplify_m};
    let overview_bbox_area=if l.overlay.is_none(){style.zip(tile).and_then(|(style,tile)|overview_bbox_threshold(style,tile.z,simplify))}else{None};
    // Local drawing additions are merged after the immutable native fetch.
    // They neither change the style's paint footprint nor its source BBOX.
    // Keep an identical candidate/key before and after a drawing revision;
    // SQL still gates actual narrowing on verified polygon-only native metadata.
    // Hybrid group batching, scene reuse and overview-size pruning remain
    // separately excluded where their semantics require it.
    let tight=if cache.tight_bounds_enabled(){style.zip(tile).and_then(|(style,tile)|tight_polygon_bounds(style,tile,bbox,simplify))}else{None};
    let key = QueryKey {
        source:identity.source,filter:identity.filter,epoch:cache.policy.epoch,attribute_contract:if l.catalog_leaf.is_some(){CATALOG_CANONICAL_V2}else{ALL_NON_GEOMETRY_V1},
        bounds: bbox.map(f64::to_bits),tight_bounds:tight.map(|b|b.map(f64::to_bits)),
        selection: sources::zoom_selection(zoom),
        simplification: simplify.map(f64::to_bits),
        overview_bbox_area: overview_bbox_area.map(sources::OverviewExtent::bits),
        // Currently applied after decoding; retain as conservative cache identity.
        mask_filter: mask_filter.cloned(),
    };
    (key,tight,overview_bbox_area)
}
fn durable_ticket_for_key(app:&Shared,idx:usize,identity:SourceIdentity,key:&QueryKey)->Option<super::parent_vector_cache::ExactTicket>{
    let selection=key.selection.as_ref().map(|sel|(&sel.field,sel.default,&sel.exceptions));
    serde_json::to_vec(&(key.source,key.filter,key.epoch,key.attribute_contract,key.bounds,key.tight_bounds,selection,key.simplification,key.overview_bbox_area)).ok()
        .and_then(|bytes|app.source_cache.parent.exact_ticket(app,idx,identity,&bytes))
}
pub(super) fn saved_composite_bbox(style:&map_tile_render_gpu::geometry::Style,tile:map_tile_render_gpu::tile::Tile)->[f64;4]{
    tile.lonlat_bounds(style.query_padding_for_zoom(tile.z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING))
}
/// Exact saved composite query, not draft, mask, drawing or mutable data.
/// Uses precisely the same style, padding, tight-bounds and selection key
/// as the foreground composite.
pub(super) fn saved_exact_warm_ticket(app:&Shared,idx:usize,tile:map_tile_render_gpu::tile::Tile)->Option<super::parent_vector_cache::ExactTicket>{
    let l=&app.layers[idx];let cache=&app.source_cache;let style=&l.cfg.style;
    if !cache.readable()||!cache.writable()||!cache.parent.exact_enabled()||l.overlay.is_some()||style.spatial_mask.is_some()||l.cfg.postgis_simplify_m.is_some()||!l.cfg.visible||l.cfg.opacity<=0.||!(l.cfg.min_zoom..=l.cfg.max_zoom).contains(&tile.z)||!l.cfg.scale_range().includes(super::scale_visibility::xyz(tile.z)){return None;}
    let identity=app.source_identities[idx]?;
    let (key,_,_)=query_context(app,idx,identity,saved_composite_bbox(style,tile),style.feature_zoom.as_ref().map(|r|(r,tile.z)),None,Some(tile),Some(style));
    durable_ticket_for_key(app,idx,identity,&key)
}
pub(super) async fn warm_saved_exact(app:&Shared,idx:usize,tile:map_tile_render_gpu::tile::Tile)->bool{
    let l=&app.layers[idx];let style=&l.cfg.style;
    fetch_vector_diagnostic_with_tile(app,idx,saved_composite_bbox(style,tile),style.feature_zoom.as_ref().map(|r|(r,tile.z)),None,false,None,Some(tile),None,Some(style)).await.is_ok()
}

/// Render-only payload wrapper defers exact cached JSON parsing until the
/// renderer knows whether the immutable scene is already resident.
pub(super) async fn fetch_vector_diagnostic_with_tile(app:&Shared,idx:usize,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,mask_filter:Option<&MaskFilter>,fresh:bool,memo:Option<&FailureMemo>,tile:Option<map_tile_render_gpu::tile::Tile>,group:Option<&GroupBatch>,style:Option<&map_tile_render_gpu::geometry::Style>)->Result<FetchedVector,SourceRenderFailure>{
    let l = &app.layers[idx];
    let source_started = std::time::Instant::now();
    let dsn = l
        .dsn
        .as_deref()
        .ok_or_else(|| bad("missing vector source"))?;
    let cache = &app.source_cache;
    let identity=app.source_identities[idx].ok_or_else(||bad("missing vector source identity"))?;
    if super::tegola_live::selected(app){
        let fatal=|status,code,message,retryable|SourceRenderFailure::Fatal(super::ApiErrorData::typed(status,message,code,retryable).at("tegola_source",Some(&l.cfg.id)));
        if fresh||mask_filter.is_some(){return Err(fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_frozen_source","Tegola source is frozen; recompile the saved generation instead of forcing SQL or masks",false));}
        let tile=tile.ok_or_else(||fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_viewport","Tegola source requires a bounded native XYZ viewport",false))?;
        let runtime=super::tegola_live::active(app).map_err(SourceRenderFailure::Fatal)?;
        let result=runtime.source(app,idx,tile,bbox,style.unwrap_or(&l.cfg.style),memo.map(|m|&m.tegola)).await;
        return match result{
            Ok(data)=>{if let Some(m)=memo{let at=Instant::now();m.record_oldest_hit(at);m.record_deadline(at,Duration::from_secs(86400));}
                super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"tegola_cache");Ok(data)},
            Err(error)=>{
                let reason=error.to_string();
                if reason.contains("does not cover this style search buffer"){Err(fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_coverage","Tegola encoded coverage is insufficient for this style search; use a compatible finer source generation",false))}
                else if reason.contains("spans multiple active physical source keys"){Err(fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_metatile_multiple_keys","Expanded metatile spans multiple physical Tegola keys; exact shared geometry/label coverage is not yet available",false))}
                else if reason.contains("unselected field")||reason.contains("unsupported implicit/complex"){Err(fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_style","Tegola saved style requires different source fields or unsupported paint; recompile",false))}
                else if reason.contains("MVT features")||reason.contains("MVT vertex budget")||reason.contains("decoded aggregate budget"){Err(fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_feature_budget","Tegola vector tile exceeds the native bounded profile; use a finer source generation",false))}
                else{Err(fatal(axum::http::StatusCode::SERVICE_UNAVAILABLE,"tegola_source_unavailable","Tegola cache/source generation unavailable; retry or rebuild the saved generation",true))}
            }
        };
    }
    let (key,tight,overview_bbox_area)=query_context(app,idx,identity,bbox,zoom,mask_filter,tile,style);
    // Strict high-zoom rendering is a separate, fail-closed source
    // policy. It never falls into exact child SQL or group-member SQL,
    // including recover_sources preview. Existing other APIs are unchanged.
    if let Some(tile)=tile.filter(|t|cache.parent.strict_for_source(t.z,managed_regional_source(l).is_some())){
        use super::parent_vector_cache::StrictParentError;
        let failure=|e:StrictParentError|SourceRenderFailure::Fatal(super::ApiErrorData::typed(
            if e.retryable(){axum::http::StatusCode::SERVICE_UNAVAILABLE}else{axum::http::StatusCode::UNPROCESSABLE_ENTITY},
            e.message(),e.code(),e.retryable()).at("strict_parent",Some(&l.cfg.id)));
        if fresh||overview_bbox_area.is_some()||l.overlay.is_some(){return Err(failure(StrictParentError::Ineligible));}
        let generation=cache.generation.load(Ordering::Acquire);
        let (j,at,block,reservation)=cache.parent.fetch_strict(app,idx,tile,bbox,key.selection.as_ref()).await.map_err(|e|failure(e))?;
        if cache.generation.load(Ordering::Acquire)!=generation||managed_regional_generation(l).is_none(){return Err(failure(StrictParentError::Unavailable));}
        if let Some(memo)=memo{memo.record_oldest_hit(at);memo.record_deadline(at,cache.parent.ttl());}
        super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"strict_parent_cache_hit");
        return Ok(if let Some(reservation)=reservation{FetchedVector::reserved(j,reservation)}else{FetchedVector::parent(j,block,bbox,key.selection.clone(),identity.source,generation)});
    }
    if fresh&&(cache.parent.enabled()||cache.parent.exact_enabled()){if cache.parent.invalidate(app,identity).await.is_err(){tracing::warn!(target: "map_tile_render_gpu::source_cache", "parent source refresh unavailable; exact online query retained");}}
    let connection=if memo.is_some(){app.layers.iter().position(|layer|layer.dsn.as_deref()==Some(dsn)).unwrap_or(idx)}else{idx};
    if let Some(kind)=memo.and_then(|m|m.get(&key,connection)){if fresh||!cache.readable(){cache.forget(&key);}super::observability::layer_stage("postgis_source", &l.cfg.id,idx,source_started.elapsed(),"memoized_failure");return Err(known_failure(kind,idx));}
    // Durable exact bytes use a stable explicit field contract, never a
    // process hash or raw DSN. Only launcher-attested managed source reads,
    // normal renderer styles, and complete raw results are eligible.
    let lookup_started=Instant::now();
    let stale_managed=managed_regional_source(l).is_some()&&managed_regional_generation(l).is_none();
    let exact_ticket=if !fresh&&cache.writable()&&cache.parent.exact_enabled()&&style.is_some()&&tile.is_some()&&mask_filter.is_none()&&l.overlay.is_none(){
        durable_ticket_for_key(app,idx,identity,&key)
    }else{None};
    // Exact RAM first (retains prepared-scene identity), then exact disk before
    // speculative parent work avoids a DB probe
    // when the same complete viewport is already durable.
    if !fresh&&!stale_managed&&cache.readable(){
        if let Some((bytes,at,generation))=cache.lookup_timed(&key){
            if let Some(memo)=memo{memo.record_oldest_hit(at);memo.record_deadline(at,cache.final_exact_ttl(l));}
            cache.hits.fetch_add(1,Ordering::Relaxed);
            super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"cache_hit");
            super::observability::layer_stage("postgis_vector_cache_lookup",&l.cfg.id,idx,lookup_started.elapsed(),"ram_hit");
            return Ok(FetchedVector::exact(None,bytes,if exact_ticket.is_some(){Instant::now()}else{at},identity.source,generation));
        }
        if let Some(token)=exact_ticket.as_ref(){
        let generation=cache.generation.load(Ordering::Acquire);
        if let Some((bytes,at,json))=cache.parent.exact_lookup(app,idx,token).await{
            if cache.generation.load(Ordering::Acquire)==generation{
                if let Some(memo)=memo{memo.record_oldest_hit(at);memo.record_deadline(at,token.ttl);}
                cache.store_disk_at(key.clone(),generation,bytes.clone(),at,token.ttl);
                super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"exact_disk_hit");
                super::observability::layer_stage("postgis_vector_cache_lookup",&l.cfg.id,idx,lookup_started.elapsed(),"exact_disk_hit");
                return Ok(FetchedVector::exact(Some(json),bytes,Instant::now(),identity.source,generation));
            }
        }
    }}
    // Disk-first parent blocks are independent of exact result cache mode.
    // An overview bbox-area predicate belongs to exact child SQL; a raw
    // parent block has no matching size-filter contract.
    // Neither a parent hit nor an uncertain membership enters exact cache.
    if !fresh&&!stale_managed&&overview_bbox_area.is_none() {let generation=cache.generation.load(Ordering::Relaxed);if let Some(tile)=tile{if let Some((j,at,block))=cache.parent.fetch(app,idx,tile,bbox,key.selection.as_ref()).await{
        if let Some(memo)=memo{memo.record_oldest_hit(at);memo.record_deadline(at,cache.parent.ttl());}
        super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"parent_cache_hit");super::observability::layer_stage("postgis_vector_cache_lookup",&l.cfg.id,idx,lookup_started.elapsed(),"parent_hit");return Ok(FetchedVector::parent(j,block,bbox,key.selection.clone(),identity.source,generation));
    }}}
    if fresh||!cache.readable(){
        tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),key_id=super::observability::opaque_cache_key(&key),reason=if fresh{"fresh"}else{"cache_not_readable"},ttl_seconds=cache.ttl().as_secs(),"postgis_raw_cache_lookup");
    }
    super::observability::layer_stage("postgis_vector_cache_lookup",&l.cfg.id,idx,lookup_started.elapsed(),"miss");
    let lock = cache.readable().then(|| cache.join(&key));
    let lock_wait=super::observability::Stage::start("postgis_cache_wait");
    let _guard = match &lock {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };
    lock_wait.finish("ok");
    if let Some(kind)=memo.and_then(|m|m.get(&key,connection)){if fresh||!cache.readable(){cache.forget(&key);}super::observability::layer_stage("postgis_source", &l.cfg.id,idx,source_started.elapsed(),"memoized_failure");return Err(known_failure(kind,idx));}
    if !fresh && !stale_managed && lock.is_some() {
        if let Some((bytes,at,generation)) = cache.lookup_timed(&key) {
            if let Some(memo)=memo{memo.record_oldest_hit(at);memo.record_deadline(at,cache.final_exact_ttl(l));}
            cache.hits.fetch_add(1, Ordering::Relaxed);
            super::observability::layer_stage("postgis_source", &l.cfg.id,idx,source_started.elapsed(),"cache_hit");
            return Ok(FetchedVector::exact(None,bytes,if exact_ticket.is_some(){Instant::now()}else{at},identity.source,generation));
        }
    }
    if !fresh&&!stale_managed&&lock.is_some(){if let Some(token)=exact_ticket.as_ref(){
        let generation=cache.generation.load(Ordering::Acquire);
        if let Some((bytes,at,json))=cache.parent.exact_lookup(app,idx,token).await{
            if cache.generation.load(Ordering::Acquire)==generation{
                if let Some(memo)=memo{memo.record_oldest_hit(at);memo.record_deadline(at,token.ttl);}
                cache.store_disk_at(key.clone(),generation,bytes.clone(),at,token.ttl);
                super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"exact_disk_hit");
                return Ok(FetchedVector::exact(Some(json),bytes,Instant::now(),identity.source,generation));
            }
        }
    }}
    if fresh{cache.clear_timeout(&key);}
    if !fresh&&cache.recently_timed_out(&key){
        super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"timeout_cooldown");
        return Err(known_failure(SourceFailureKind::QueryTimeout,idx));
    }
    if fresh||!cache.readable(){cache.forget(&key);}
    if !fresh&&!stale_managed&&mask_filter.is_none()&&l.overlay.is_none()&&overview_bbox_area.is_none(){
        if let Some(group)=group{
            if let Some((j,ticket,at))=group.member(app,idx,bbox,tight,zoom).await{
                cache.clear_timeout(&key);
                // Cache stores are age-capped to the original shared query
                // start by refusing a delayed partition after existing TTL.
                let payload=if at.elapsed()<cache.ttl(){
                    let bytes=Arc::new(serde_json::to_vec(&j).map_err(|e|SourceRenderFailure::Fatal(fail(e.into())))?);
                    if let Some(token)=exact_ticket.as_ref().filter(|_|cache.generation.load(Ordering::Acquire)==ticket){cache.parent.exact_store(app,idx,token,bytes.clone(),at).await;}
                    cache.store_at(key,ticket,bytes.clone(),at);
                    FetchedVector::exact(Some(j),bytes,at,identity.source,ticket)
                }else{FetchedVector::plain(j)};
                if let Some(memo)=memo{memo.record_oldest_hit(at);memo.record_deadline(at,cache.final_exact_ttl(l));}
                super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"group_query_member");
                return Ok(payload);
            }
        }
    }
    let ticket=cache.generation.load(Ordering::Relaxed);
    cache.queries.fetch_add(1, Ordering::Relaxed);
    let simplify=key.simplification.map(f64::from_bits);
    if simplify!=l.cfg.postgis_simplify_m{
        tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&l.cfg.id),tile_zoom=tile.map(|t|t.z).unwrap_or(0),tolerance_m=simplify.unwrap_or(0.),"overview_screen_simplification");
    }
    let response = if let Some(binding) = &l.catalog_leaf {
        // Expanded ordinary streams are limited to coarse direct render reads.
        // On detailed tiles/inspector/mask/hybrid paths retain the historical
        // bounded WKB/JSON contract. A failed group probe uses this same
        // direct-child path; neither parent nor group cap is expanded.
        if style.is_some() && l.overlay.is_none() && mask_filter.is_none() && tile.is_some_and(|t|t.z<=12) {
            sources::postgis_composite_render_data(dsn,&binding.table,bbox,tight,binding.filter.as_ref(),zoom,simplify,overview_bbox_area).await
        }else{
            sources::postgis_composite_data(dsn,&binding.table,bbox,tight,binding.filter.as_ref(),zoom,simplify,overview_bbox_area).await
        }
    } else {
        sources::postgis_composite_configured_data(
            dsn,
            l.cfg
                .table
                .as_deref()
                .ok_or_else(|| bad("missing vector table"))?,
            l.cfg
                .geometry_column
                .as_deref()
                .ok_or_else(|| bad("missing vector geometry column"))?,
            bbox,tight,
            zoom,
        )
        .await
    };
    let mut data = response.map_err(|e| {
        cache.failures.fetch_add(1, Ordering::Relaxed);
        if fresh||!cache.readable(){cache.forget(&key);}
        let kind=e.downcast_ref::<SourceFailure>().map(|failure|failure.0);
        if kind==Some(SourceFailureKind::QueryTimeout){cache.remember_timeout(&key,ticket);}
        if let (Some(memo),Some(kind))=(memo,kind){memo.put(key.clone(),connection,kind);}
        super::observability::layer_stage("postgis_source", &l.cfg.id,idx,source_started.elapsed(),"error");
        super::observability::source_failed(&l.cfg.id,idx,super::observability::source_error(&e));
        let strict=fail(e);
        match kind{Some(kind)=>SourceRenderFailure::Recoverable{kind,source_idx:idx,strict},None=>SourceRenderFailure::Fatal(strict)}
    })?;
    // Catalog-bound output has the same deterministic feature order in
    // independent and batched reads, including disabled auto-batch mode.
    // SQL without ORDER BY previously offered no stable row ordering.
    if cache.parent.enabled()||l.catalog_leaf.is_some(){super::parent_vector_cache::canonicalize(&mut data.geojson);if data.cacheable{data.bytes=serde_json::to_vec(&data.geojson).map_err(|e|SourceRenderFailure::Fatal(fail(e.into())))?;}}
    cache.clear_timeout(&key);
    cache.completed.fetch_add(1, Ordering::Relaxed);
    super::observability::layer_stage("postgis_source", &l.cfg.id,idx,source_started.elapsed(),if fresh{"fresh"}else{"cache_miss"});
    let at=Instant::now();
    if let Some(memo)=memo{memo.record_deadline(at,cache.final_exact_ttl(l));}
    if !data.cacheable{
        let reservation=data.large_budget.take().ok_or_else(||SourceRenderFailure::Fatal(fail(anyhow::anyhow!("large ordinary source missing reservation"))))?;
        super::observability::layer_stage("postgis_source", &l.cfg.id,idx,source_started.elapsed(),"large_uncached");
        tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),key_id=super::observability::opaque_cache_key(&key),reason="oversized_stream","postgis_raw_cache_admission");
        return Ok(FetchedVector::reserved(data.geojson,reservation));
    }
    let bytes=Arc::new(data.bytes);
    if let Some(token)=exact_ticket.as_ref().filter(|_|cache.generation.load(Ordering::Acquire)==ticket){cache.parent.exact_store(app,idx,token,bytes.clone(),at).await;}
    if !stale_managed{cache.store_at(key,ticket,bytes.clone(),at);}
    if fresh||stale_managed||!cache.readable(){Ok(FetchedVector::plain(data.geojson))}else{Ok(FetchedVector::exact(Some(data.geojson),bytes,at,identity.source,ticket))}
}

#[cfg(test)]
mod tests {
    use super::*;
    use map_tile_render_gpu::spatial_mask::MaskOperator;

    #[test]
    fn budget_rejections_are_hints_not_query_errors_and_fenced(){
        let cache=SourceCache::new(Duration::from_secs(30),tile_cache::CacheBudget::new(1024));
        let key=BatchRejectKey{group:GroupKey{authority:[4;32],explicit:false,bounds:[0_f64,0.,1.,1.].map(f64::to_bits),tight_bounds:None,selection:None,simplification:None},filters:[1;32]};
        assert!(!cache.batch_rejected(&key));cache.remember_batch_rejection(key.clone(),0);assert!(cache.batch_rejected(&key));
        let mut nearby=key.clone();nearby.group.bounds=[1_f64,1.,2.,2.].map(f64::to_bits);assert!(cache.batch_rejected(&nearby));
        let mut changed=key.clone();changed.filters=[2;32];assert!(!cache.batch_rejected(&changed));
        let mut changed_zoom=key.clone();changed_zoom.group.bounds=[0_f64,0.,0.25,0.25].map(f64::to_bits);assert!(!cache.batch_rejected(&changed_zoom));
        cache.invalidate_source(SourceIdentity{source:[1;32],filter:[2;32]});assert!(!cache.batch_rejected(&key));cache.remember_batch_rejection(key.clone(),0);assert!(!cache.batch_rejected(&key));
    }
    #[test]
    fn union_flight_shares_active_work_not_generation_or_expired_result(){
        let key=BatchRejectKey{group:GroupKey{authority:[4;32],explicit:false,bounds:[0_f64,0.,1.,1.].map(f64::to_bits),tight_bounds:None,selection:None,simplification:None},filters:[1;32]};
        let cache=SourceCache::new(Duration::from_secs(30),tile_cache::CacheBudget::new(1024));
        let (first,joined)=cache.batch_join(&key,0);assert!(!joined);
        let (second,joined)=cache.batch_join(&key,0);assert!(joined&&Arc::ptr_eq(&first,&second));
        let raw=||geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:vec![],foreign_members:None});
        assert!(first.raw.set(Some((raw(),0,Instant::now()-Duration::from_secs(31)))).is_ok());
        let (next,joined)=cache.batch_join(&key,0);assert!(!joined&&!Arc::ptr_eq(&first,&next));
        assert!(next.raw.set(Some((raw(),0,Instant::now()))).is_ok());
        assert!(cache.batch_join(&key,0).1);
        cache.invalidate_source(SourceIdentity{source:[1;32],filter:[2;32]});
        assert!(!cache.batch_join(&key,1).1);
        let off=SourceCache::new(Duration::ZERO,tile_cache::CacheBudget::new(1024));
        let (active,joined)=off.batch_join(&key,0);assert!(!joined);
        assert!(off.batch_join(&key,0).1);
        assert!(active.raw.set(Some((raw(),0,Instant::now()))).is_ok());
        assert!(!off.batch_join(&key,0).1);
    }
    #[test]
    fn tight_geometry_candidate_is_conservative_and_respects_label_zoom(){
        use map_tile_render_gpu::{tile::Tile,geometry::Style};
        let tile=Tile::new(18,158453,83917).unwrap();let full=tile.lonlat_bounds(1200.);
        let plain=Style::default();let b=tight_polygon_bounds(&plain,tile,full,None).unwrap();assert_eq!(b,tile.lonlat_bounds(256.));
        assert!(tight_polygon_bounds(&plain,tile,full,Some(60.)).is_none());
        let coarse:Style=serde_json::from_value(serde_json::json!({"generalize":true,"generalization":{"aggregate_buildings":false,"max_zoom":12,"min_polygon_bbox_px2":4.,"min_line_extent_px":1.}})).unwrap();
        let low=Tile::new(8,128,128).unwrap();let broad=low.lonlat_bounds(1200.);
        assert_eq!(tight_polygon_bounds(&coarse,low,broad,Some(60.)),Some(low.lonlat_bounds(64.)));
        let extent=overview_bbox_threshold(&coarse,8,Some(60.)).unwrap();assert!(extent.polygon_area_m2>extent.line_diagonal_sq_m2&&extent.line_diagonal_sq_m2>0.);
        assert!(overview_bbox_threshold(&coarse,13,Some(60.)).is_none());assert!(overview_bbox_threshold(&coarse,8,None).is_none());

        let labeled:Style=serde_json::from_value(serde_json::json!({"label":{"field":"name","size":12,"min_zoom":17}})).unwrap();
        assert!(tight_polygon_bounds(&labeled,tile,full,None).is_none());
        let lower=Tile::new(16,39613,20979).unwrap();assert!(tight_polygon_bounds(&labeled,lower,lower.lonlat_bounds(1200.),None).is_some());
    }
    #[test]
    fn overview_screen_tolerance_respects_physical_role_scale_and_label_contract(){
        use map_tile_render_gpu::geometry::Style;
        let plain:Style=serde_json::from_value(serde_json::json!({"generalize":true,"generalization":{"aggregate_buildings":false,"max_zoom":15,"min_polygon_bbox_px2":2.}})).unwrap();
        let at=|s:&Style,z|max_value_for_test(s,z);
        fn max_value_for_test(s:&Style,z:u8)->f64{overview_screen_tolerance(s,z,60.,11,true,false)}
        assert_eq!(at(&plain,5),1000.);
        assert!((at(&plain,7)-428.047).abs()<0.01);
        assert!((at(&plain,8)-214.024).abs()<0.01);
        assert_eq!(at(&plain,10),60.);
        assert_eq!(at(&plain,14),60.);
        assert_eq!(overview_screen_tolerance(&plain,7,60.,22,true,false),60.);
        assert_eq!(overview_screen_tolerance(&plain,7,60.,11,false,false),60.);
        assert_eq!(overview_screen_tolerance(&plain,7,60.,11,true,true),60.);
        let labeled:Style=serde_json::from_value(serde_json::json!({"generalize":true,"generalization":{"aggregate_buildings":false,"max_zoom":15,"min_polygon_bbox_px2":2.},"label":{"field":"name","size":12,"min_zoom":7}})).unwrap();
        assert_eq!(at(&labeled,7),60.);
        let mut exact=plain.clone();exact.generalize=false;assert_eq!(at(&exact,7),60.);
    }
    #[test]
    fn source_deadline_retains_earliest_actual_dependency(){
        let memo=FailureMemo::default();let now=Instant::now();
        memo.record_deadline(now,Duration::from_secs(300));
        memo.record_deadline(now-Duration::from_secs(25),Duration::from_secs(30));
        memo.record_deadline(now,Duration::from_secs(300));
        assert_eq!(memo.deadline(),Some(now+Duration::from_secs(5)));
    }
    #[test]
    fn failure_memo_is_exact_except_confirmed_connection_unavailable(){
        let memo=FailureMemo::default();let a=QueryKey{source:[0;32],filter:[0;32],epoch:[0;32],attribute_contract:ALL_NON_GEOMETRY_V1,bounds:[1,2,3,4],tight_bounds:None,selection:None,simplification:None,overview_bbox_area:None,mask_filter:None};let b=QueryKey{source:[1;32],..a.clone()};
        memo.put(a.clone(),5,SourceFailureKind::InvalidFilter);assert_eq!(memo.get(&a,5),Some(SourceFailureKind::InvalidFilter));assert_eq!(memo.get(&b,5),None);
        memo.put(b.clone(),5,SourceFailureKind::ConnectionUnavailable);assert_eq!(memo.get(&a,5),Some(SourceFailureKind::ConnectionUnavailable));assert_eq!(memo.get(&b,6),None);assert_eq!(FailureMemo::default().get(&a,5),None);
    }
    #[test]
    fn exact_source_identity_includes_connection_role_table_geometry_and_alias_not_paint(){
        fn source(dsn:&str,table:&str,geom:&str,alias:&str,color:[f32;4])->Layer{
            let cfg=serde_json::from_value(serde_json::json!({"id":"layer","title":"Test","kind":"postgis","table":table,
                "geometry_column":geom,"style":{"fill":color}})).unwrap();
            Layer{cfg,scene:None,overlay:None,dsn:Some(dsn.into()),catalog_leaf:None,cache_source_alias:alias.into(),query_group:None}
        }
        let red=[1.,0.,0.,1.];let blue=[0.,0.,1.,1.];
        let a=source("host=alpha dbname=maps user=reader","public.features","geom","source",red);
        let b=source("host=alpha dbname=maps user=reader","public.features","geom","source",blue);
        let identities=source_identities(&[a,b,
            source("host=beta dbname=maps user=reader","public.features","geom","source",red),
            source("host=alpha dbname=maps user=other","public.features","geom","source",red),
            source("host=alpha dbname=maps2 user=reader","public.features","geom","source",red),
            source("host=alpha dbname=maps user=reader","public.other","geom","source",red),
            source("host=alpha dbname=maps user=reader","public.features","geometry","source",red),
            source("host=alpha dbname=maps user=reader","public.features","geom","alias",red)
        ]).unwrap().into_iter().map(Option::unwrap).collect::<Vec<_>>();
        assert_eq!(identities[0].source,identities[1].source);
        for id in &identities[2..]{assert_ne!(identities[0].source,id.source);}
    }
    #[test]
    fn source_quota_and_targeted_clear_fence_inflight_stores(){
        let mut policy=Policy::defaults(Duration::from_secs(10));policy.scope_bytes=64;policy.source_bytes=24;
        let budget=tile_cache::CacheBudget::new(64);let cache=SourceCache::with_policy(policy,budget.clone(),super::super::parent_vector_cache::ParentCache::disabled(budget));
        let key=QueryKey{source:[1;32],filter:[0;32],epoch:[0;32],attribute_contract:ALL_NON_GEOMETRY_V1,
            bounds:[1,2,3,4],tight_bounds:None,selection:None,simplification:None,overview_bbox_area:None,mask_filter:None};
        let same=QueryKey{bounds:[2,2,3,4],..key.clone()};
        cache.remember_timeout(&key,0);assert!(cache.recently_timed_out(&key));assert!(!cache.recently_timed_out(&same));
        cache.clear_timeout(&key);assert!(!cache.recently_timed_out(&key));
        cache.remember_timeout(&key,0);
        let other=QueryKey{source:[2;32],..key.clone()};
        cache.store(other.clone(),0,Arc::new(vec![2;16]));
        cache.store(key.clone(),0,Arc::new(vec![1;16]));
        cache.store(same.clone(),0,Arc::new(vec![3;16]));
        assert!(cache.lookup(&key).is_none());
        assert!(cache.lookup(&same).is_some());
        assert!(cache.lookup(&other).is_some());
        assert_eq!(cache.invalidate_source(SourceIdentity{source:key.source,filter:key.filter}),1);
        assert!(!cache.recently_timed_out(&key));cache.remember_timeout(&key,0);assert!(!cache.recently_timed_out(&key));
        cache.store(same.clone(),0,Arc::new(vec![3;16]));
        assert!(cache.lookup(&same).is_none(),"old in-flight query refilled invalidated source");
        assert!(cache.lookup(&other).is_some(),"targeted clear removed another source");
        cache.store(same.clone(),cache.generation.load(Ordering::Relaxed),Arc::new(vec![3;16]));
        assert!(cache.lookup(&same).is_some());
        assert_eq!(cache.stats()["bytes"],32);
        let fork=cache.fork();assert!(fork.lookup(&same).is_none(),"scope leaked");
        let write=SourceCache::write_only_for_test(Duration::from_secs(10),tile_cache::CacheBudget::new(64));
        write.store(key.clone(),0,Arc::new(vec![4;16]));
        assert!(write.lookup(&key).is_none());assert_eq!(write.stats()["entries"],1);
    }
    #[test]
    fn exact_key_separates_bounds_selection_and_mask_and_joins_same_flight() {
        let cache = SourceCache::new(Duration::from_secs(10), tile_cache::CacheBudget::new(1024));
        let base = QueryKey {
            source: [0;32],filter:[0;32],epoch:[0;32],attribute_contract:ALL_NON_GEOMETRY_V1,
            bounds: [1, 2, 3, 4],tight_bounds:None,
            selection: Some(sources::ZoomSelection {field:"category".into(), default:true, exceptions:vec!["forest".into()]}),
            simplification: None,
            overview_bbox_area: None,
            mask_filter: None,
        };
        let same = base.clone();
        let a = cache.join(&base);
        let b = cache.join(&same);
        assert!(Arc::ptr_eq(&a, &b));
        for other in [
            QueryKey {
                source: [1;32],
                ..base.clone()
            },
            QueryKey {filter:[1;32],..base.clone()},
            QueryKey {overview_bbox_area:Some([1000_f64.to_bits(),0_f64.to_bits()]),..base.clone()},
            QueryKey {epoch:[1;32],..base.clone()},
            QueryKey {attribute_contract:2,..base.clone()},
            QueryKey {
                bounds: [1, 2, 3, 5],
                ..base.clone()
            },
            QueryKey {
                selection: Some(sources::ZoomSelection {field:"category".into(), default:false, exceptions:vec!["forest".into()]}),
                ..base.clone()
            },
            QueryKey {
                selection: Some(sources::ZoomSelection {field:"tags.category".into(), default:true, exceptions:vec!["forest".into()]}),
                ..base.clone()
            },
            QueryKey {
                simplification: Some(60.0_f64.to_bits()),
                ..base.clone()
            },
            QueryKey {
                mask_filter: Some(MaskFilter {
                    field: "kind".into(),
                    op: MaskOperator::In,
                    values: vec!["forest".into()],
                }),
                ..base.clone()
            },
        ] {
            assert!(!Arc::ptr_eq(&a, &cache.join(&other)));
        }
        let other_scope =
            SourceCache::new(Duration::from_secs(10), tile_cache::CacheBudget::new(1024));
        assert!(!Arc::ptr_eq(&a, &other_scope.join(&base)));
    }
}
