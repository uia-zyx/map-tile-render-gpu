//! Direct authorized source access and request-local grouping. Persistent
//! generated vector tiles belong exclusively to the active Tegola generation.
use super::{bad, fail, sources, ApiResult, Layer, Shared, diagnostics::SourceRenderFailure};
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
use sha2::{Digest,Sha256};
use lru::LruCache;
use std::num::NonZeroUsize;
use super::scene_cache::FetchedVector;
#[cfg(test)] use super::tile_cache;

const SOURCE_CAP: usize = 128;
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
    pub(super) fn for_layer(l:&Layer,bbox:[f64;4],tight:Option<[f64;4]>,zoom:Option<(&FeatureZoom,u8)>,auto:bool,direct_sql:bool)->Option<Self>{
        // An inactive managed source is not an eligible external SQL union.
        // Coalescence must never manufacture a fallback query for it.
        if requires_tegola(l)&&!direct_sql{return None;}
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
/// same immutable active union; no result outlives the active request.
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
        if GroupKey::for_layer(&app.layers[idx],bbox,tight,zoom,app.source_cache.auto_batch(),app.direct_sql).as_ref()!=Some(&self.key){return None;}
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
        canonicalize(&mut j);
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
        if let Some(store)=&l.cfg.source_store{
            return Ok(Some(SourceIdentity{source:store.identity()?,filter:digest(serde_json::to_vec(&store.filter)?)}));
        }
        let Some(dsn)=l.dsn.as_deref() else{return Ok(None)};
        let (source,filter)=if let Some(q)=&l.query{(serde_json::to_vec(&("query",&l.cache_source_alias,dsn,q.source_id(),&q.fingerprint,&q.data_revision))?,serde_json::to_vec(&q.filter)?)}else{match &l.catalog_leaf{
            Some(b)=>(serde_json::to_vec(&("catalog",&l.cache_source_alias,dsn,b.source_id(),&b.table))?,
                      serde_json::to_vec(&b.filter)?),
            None=>(serde_json::to_vec(&("configured",&l.cache_source_alias,dsn,&l.cfg.table,&l.cfg.geometry_column))?,
                   b"null".to_vec()),
        }};
        Ok(Some(SourceIdentity{source:digest(source),filter:digest(filter)}))
    }).collect()
}
/// Only the launcher validates and sets this immutable generation contract.
/// External catalog aliases/DSNs, unknown tables and mismatched pointers are
/// never granted a longer exact-result lifetime merely because they use OSM.
fn valid_regional_generation(g:&str)->bool{
    g.len()==16&&g.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'))
}
pub(super) fn managed_contour_table(schema:&str,table:&str,geom:&str)->bool{
    schema.strip_prefix("region_meta_").is_some_and(valid_regional_generation)
        &&matches!(table,"contours"|"index_contours")&&geom=="way"
}
fn managed_regional_table(source:&str,schema:&str,table:&str,geom:&str)->bool{
    match source{
        "regional"=>(schema=="map_region"||schema.strip_prefix("map_region_").is_some_and(valid_regional_generation))
            &&matches!(table,"planet_osm_point"|"planet_osm_line"|"planet_osm_polygon")&&geom=="way",
        "regional-terrain"=>managed_contour_table(schema,table,geom),
        _=>false,
    }
}
/// The exact generated schema and alias must belong to this immutable
/// generation. A legacy unversioned schema remains a candidate, not an
/// attestation; unrelated region_meta tables never inherit managed trust.
fn managed_schema_matches_generation(source:&str,schema:&str,table:&str,geom:&str,g:&str)->bool{
    if !valid_regional_generation(g)||!managed_regional_table(source,schema,table,geom){return false;}
    match source{
        "regional"=>schema.strip_prefix("map_region_")==Some(g),
        "regional-terrain"=>schema.strip_prefix("region_meta_")==Some(g),
        _=>false,
    }
}
pub(super) fn requires_tegola(l:&Layer)->bool{l.query.is_some()||managed_regional_candidate(l)}
pub(super) fn managed_regional_candidate(l:&Layer)->bool{
    // The historical plain schema is a managed legacy identity, not an
    // immutable generation. It must not be reclassified as external SQL.
    l.catalog_leaf.as_ref().is_some_and(|b|managed_regional_table(b.source_id(),&b.table.schema,&b.table.table,&b.table.geometry_column))
}
pub(super) fn managed_regional_source(l:&Layer)->Option<String>{
    let generation=std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION").ok()?;
    let binding=l.catalog_leaf.as_ref()?;
    if !managed_schema_matches_generation(binding.source_id(),&binding.table.schema,&binding.table.table,&binding.table.geometry_column,&generation)
       ||l.dsn.as_deref()!=Some(std::env::var("MAP_REGION_DSN").ok()?.as_str()){return None;}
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
#[derive(Clone)]
struct Policy{epoch:[u8;32],auto_batch:bool,tight_polygon_bounds:bool}
impl Policy{
 fn configured()->anyhow::Result<Self>{
  let auto_batch=env_u64("MAP_POSTGIS_AUTO_BATCH",1,0,1)?!=0&&!super::request_guard::public_viewer_enabled();
  let tight_polygon_bounds=env_u64("MAP_POSTGIS_TIGHT_POLYGON_BOUNDS",1,0,1)?!=0;
  let epoch=match std::env::var("MAP_SOURCE_REVISION"){Ok(v)=>v,Err(std::env::VarError::NotPresent)=>String::new(),Err(_)=>anyhow::bail!("invalid MAP_SOURCE_REVISION")};
  anyhow::ensure!(epoch.len()<=128&&!epoch.chars().any(|c|c.is_control()),"invalid MAP_SOURCE_REVISION");
  Ok(Self{epoch:digest(epoch),auto_batch,tight_polygon_bounds})
 }
}
// No raw vector bytes or prepared-scene cache: only active request union
// flights, short typed failure hints, and source revision/observability.
pub(super) struct SourceCache{
 policy:Policy,generation:AtomicU64,
 queries:AtomicU64,completed:AtomicU64,failures:AtomicU64,
 batch_started:AtomicU64,batch_completed:AtomicU64,batch_fallbacks:AtomicU64,batch_cooldown_skips:AtomicU64,
 batch_rejects:Mutex<LruCache<BatchRejectKey,Instant>>,batch_families:Mutex<LruCache<BatchRejectKey,Instant>>,
 batch_inflight:Mutex<HashMap<BatchRejectKey,Weak<BatchFlight>>>,batch_coalesced:AtomicU64,
}
impl SourceCache{
 #[cfg(test)] pub(super) fn new(_ttl:Duration,_budget:Arc<tile_cache::CacheBudget>)->Arc<Self>{Self::with_policy(Policy{epoch:digest(b""),auto_batch:false,tight_polygon_bounds:true})}
 fn with_policy(policy:Policy)->Arc<Self>{Arc::new(Self{policy,generation:0.into(),queries:0.into(),completed:0.into(),failures:0.into(),batch_started:0.into(),batch_completed:0.into(),batch_fallbacks:0.into(),batch_cooldown_skips:0.into(),batch_rejects:Mutex::new(LruCache::new(NonZeroUsize::new(256).unwrap())),batch_families:Mutex::new(LruCache::new(NonZeroUsize::new(128).unwrap())),batch_inflight:Mutex::new(HashMap::new()),batch_coalesced:0.into()})}
 pub(super) fn configured()->anyhow::Result<Arc<Self>>{Ok(Self::with_policy(Policy::configured()?))}
 pub(super) fn fork(&self)->Arc<Self>{Self::with_policy(self.policy.clone())}
 pub(super) fn final_cache_generation(&self)->u64{self.generation.load(Ordering::Acquire)}
 pub(super) fn auto_batch(&self)->bool{self.policy.auto_batch}
 pub(super) fn tight_bounds_enabled(&self)->bool{self.policy.tight_polygon_bounds}
 #[cfg(test)] pub(super) fn without_auto_batch_for_test(&self)->Arc<Self>{let mut p=self.policy.clone();p.auto_batch=false;Self::with_policy(p)}
 pub(super) fn source_epoch(&self)->[u8;32]{self.policy.epoch}
 fn batch_join(&self,key:&BatchRejectKey,generation:u64)->(Arc<BatchFlight>,bool){
  let mut map=self.batch_inflight.lock().unwrap();map.retain(|_,v|v.strong_count()>0);
  if let Some(flight)=map.get(key).and_then(Weak::upgrade){if flight.generation==generation&&flight.raw.get().is_none(){return (flight,true);}}
  let flight=Arc::new(BatchFlight::new(generation));map.insert(key.clone(),Arc::downgrade(&flight));(flight,false)
 }
 fn batch_rejected(&self,key:&BatchRejectKey)->bool{let now=Instant::now();self.batch_rejects.lock().unwrap().peek(key).is_some_and(|at|*at>now)||self.batch_families.lock().unwrap().peek(&key.family()).is_some_and(|at|*at>now)}
 fn remember_batch_rejection(&self,key:BatchRejectKey,ticket:u64){let mut exact=self.batch_rejects.lock().unwrap();let mut family=self.batch_families.lock().unwrap();if self.generation.load(Ordering::Relaxed)!=ticket{return;}family.put(key.family(),Instant::now()+Duration::from_secs(10));exact.put(key,Instant::now()+Duration::from_secs(120));}
 #[cfg(test)] fn invalidate_source(&self,_identity:SourceIdentity){self.generation.fetch_add(1,Ordering::Relaxed);self.batch_rejects.lock().unwrap().clear();self.batch_families.lock().unwrap().clear();}
 pub(super) fn stats(&self)->serde_json::Value{serde_json::json!({"provider":"direct_or_tegola","queries_started":self.queries.load(Ordering::Relaxed),"queries_completed":self.completed.load(Ordering::Relaxed),"query_failures":self.failures.load(Ordering::Relaxed),"auto_batch":self.auto_batch(),"tight_polygon_bounds":self.tight_bounds_enabled(),"batch_queries_started":self.batch_started.load(Ordering::Relaxed),"batch_queries_completed":self.batch_completed.load(Ordering::Relaxed),"batch_fallbacks":self.batch_fallbacks.load(Ordering::Relaxed),"batch_cooldown_skips":self.batch_cooldown_skips.load(Ordering::Relaxed),"batch_coalesced":self.batch_coalesced.load(Ordering::Relaxed)})}
}
fn canonicalize(j:&mut geojson::GeoJson){if let geojson::GeoJson::FeatureCollection(c)=j{c.features.sort_by_cached_key(|f|serde_json::to_vec(f).expect("parsed finite GeoJSON serializes"));}}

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
    fetch_vector_diagnostic_with_tile(app,idx,bbox,zoom,mask_filter,fresh,memo,tile,group,style,false).await?.into_json().map_err(|e|SourceRenderFailure::Fatal(fail(e)))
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
pub(super) fn saved_composite_bbox(style:&map_tile_render_gpu::geometry::Style,tile:map_tile_render_gpu::tile::Tile)->[f64;4]{
    tile.lonlat_bounds(style.query_padding_for_zoom(tile.z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING))
}
/// 3D-only source acquisition. A full projected scene cannot shrink its
/// source halo to fit a 2D MVT buffer. Online immutable managed sources may
/// use the same authorized catalog table/filter and actual-zoom selection.
/// The caller receives explicit provenance and MUST NOT cache the final
/// render under the native Tegola cache identity when this path was used.
pub(super) async fn fetch_oblique_vector(app:&Shared,idx:usize,bbox:[f64;4],view:map_tile_render_gpu::tile::Tile,memo:&FailureMemo,terrain:Option<&map_tile_render_gpu::engine::oblique_terrain::TerrainGrid>)->Result<(FetchedVector,bool),SourceRenderFailure>{
    let cancelled=||SourceRenderFailure::Fatal(super::ApiErrorData::typed(axum::http::StatusCode::SERVICE_UNAVAILABLE,"3D request cancelled by disconnected client","render_cancelled",true));
    if super::admission::client_cancelled(){return Err(cancelled());}
    let layer=&app.layers[idx];
    let style=&layer.cfg.style;
    let detail=style.scene3d.as_ref().is_some_and(|s|s.source_detail);
    // Full optical detail must never be silently read from a cartographic
    // (possibly clipped/pre-filtered) frozen Tegola generation. The stock
    // optical projects already opt into authorized direct SQL.
    if detail&&super::tegola_live::required(app,layer){
        return Err(SourceRenderFailure::Fatal(super::ApiErrorData::typed(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"Original 3D source detail requires direct SQL, not a cartographic Tegola generation","3d_source_detail_requires_direct",false).at("tegola_source",Some(&layer.cfg.id))));
    }
    let zoom=if detail{None}else{style.feature_zoom.as_ref().map(|r|(r,view.z))};
    if let Some(store)=layer.cfg.source_store.as_ref().filter(|s|detail&&s.is_shared_fgb()){
        let started=Instant::now();let cache=&app.source_cache;
        cache.queries.fetch_add(1,Ordering::Relaxed);
        let (data,reservation)=store.fetch_fgb_detail(bbox,None,&super::admission::client_cancelled).await.map_err(|e|{
            if super::admission::client_cancelled(){return cancelled();}
            cache.failures.fetch_add(1,Ordering::Relaxed);
            super::observability::layer_stage("native_source_store",&layer.cfg.id,idx,started.elapsed(),"original_detail_error");
            super::observability::source_failed(&layer.cfg.id,idx,super::observability::source_error(&e));
            SourceRenderFailure::Fatal(fail(e).at("native_source_store",Some(&layer.cfg.id)))
        })?;
        cache.completed.fetch_add(1,Ordering::Relaxed);
        if super::admission::client_cancelled(){return Err(cancelled());}
        super::observability::layer_stage("native_source_store",&layer.cfg.id,idx,started.elapsed(),"original_detail_stream");
        return Ok((FetchedVector::reserved(data,reservation),false));
    }
    if detail&&layer.cfg.source_store.is_none(){
        if let (Some(binding),Some(dsn))=(layer.catalog_leaf.as_ref(),layer.dsn.as_deref()){
            // Optical detail is a whole-feature acquisition, not an ordinary
            // 2D paint read (which would cap at 20k or narrow/simplify its
            // envelope). The catalog binding preserves its authorized filter.
            let started=Instant::now();let cache=&app.source_cache;
            cache.queries.fetch_add(1,Ordering::Relaxed);
            // The broad physical DEM halo can contain millions of buildings
            // which provably cannot reach this camera or cast a relevant
            // shadow. Discard only those before retaining their decoded scene;
            // other layers and Live GLB keep the exact full source stream.
            use map_tile_render_gpu::engine::oblique_scene::Role;
            let building_only=style.scene3d.as_ref().is_some_and(|s|s.role==Role::Building||
                (s.role==Role::Auto&&super::oblique::building_hint(&layer.cfg.id)))&&layer.overlay.is_none();
            let keep=|feature:&geojson::Feature|terrain.is_none_or(|d|map_tile_render_gpu::geometry::oblique_building_may_contribute(feature,d));
            let retain=if building_only&&terrain.is_some_and(|d|d.has_visibility()){Some(&keep as &(dyn Fn(&geojson::Feature)->bool+Send+Sync))}else{None};
            let mut data=sources::postgis_oblique_detail_stream(dsn,&binding.table,bbox,binding.filter.as_ref(),retain,Some(&super::admission::client_cancelled)).await.map_err(|e|{
                if super::admission::client_cancelled(){return cancelled();}
                cache.failures.fetch_add(1,Ordering::Relaxed);
                super::observability::layer_stage("postgis_source",&layer.cfg.id,idx,started.elapsed(),"original_detail_error");
                super::observability::source_failed(&layer.cfg.id,idx,super::observability::source_error(&e));
                SourceRenderFailure::Fatal(fail(e).at("postgis_source",Some(&layer.cfg.id)))
            })?;
            cache.completed.fetch_add(1,Ordering::Relaxed);
            if super::admission::client_cancelled(){return Err(cancelled());}
            canonicalize(&mut data.geojson);
            let reservation=data.large_budget.take().ok_or_else(||SourceRenderFailure::Fatal(fail(anyhow::anyhow!("original detail source missing reservation"))))?;
            super::observability::layer_stage("postgis_source",&layer.cfg.id,idx,started.elapsed(),"original_detail_pages");
            return Ok((FetchedVector::reserved(data.geojson,reservation),false));
        }
    }
    if layer.cfg.source_store.is_some()||!super::tegola_live::required(app,layer){
        return fetch_vector_diagnostic_with_tile(app,idx,bbox,zoom,None,false,Some(memo),Some(view),None,None,false).await.map(|raw|(raw,false));
    }
    let started=Instant::now();
    let runtime=super::tegola_live::active(app).map_err(SourceRenderFailure::Fatal)?;
    match runtime.source(app,idx,view,bbox,style,Some(memo.tegola_memo())).await{
        Ok(data)=>{
            let at=Instant::now();memo.record_oldest_hit(at);memo.record_deadline(at,Duration::from_secs(86400));
            super::observability::layer_stage("postgis_source",&layer.cfg.id,idx,started.elapsed(),"tegola_cache");
            Ok((data,false))
        },
        Err(error)=>{
            // A disconnected request may finish its already-started source
            // read, but must not start a second SQL halo query afterwards.
            if super::admission::client_cancelled(){return Err(cancelled());}
            if !runtime.authorize_oblique_halo_sql(app,idx,view,bbox,style,&error).map_err(|e|SourceRenderFailure::Fatal(super::tegola_live::source_error(app,Some(idx),view,e)))?{
                return Err(super::tegola_live::source_failure(app,idx,view,error,Some(memo.tegola_memo())));
            }
            let binding=layer.catalog_leaf.as_ref().ok_or_else(||SourceRenderFailure::Fatal(bad("missing authorized 3D catalog binding")))?;
            let dsn=layer.dsn.as_deref().ok_or_else(||SourceRenderFailure::Fatal(bad("missing authorized 3D source")))?;
            let simplify=overview_effective_simplification(layer,style,view.z);
            let area=overview_bbox_threshold(style,view.z,simplify);
            if super::admission::client_cancelled(){return Err(cancelled());}
            let cache=&app.source_cache;
            cache.queries.fetch_add(1,Ordering::Relaxed);
            // Do not tighten or truncate the oblique bbox, and use the ordinary
            // bounded SQL decoder, never expanded render admission.
            let data=sources::postgis_composite_data(dsn,&binding.table,bbox,None,binding.filter.as_ref(),zoom,simplify,area).await;
            let mut data=data.map_err(|e|{
                cache.failures.fetch_add(1,Ordering::Relaxed);
                super::observability::layer_stage("postgis_source",&layer.cfg.id,idx,started.elapsed(),"oblique_sql_halo_error");
                super::observability::source_failed(&layer.cfg.id,idx,super::observability::source_error(&e));
                SourceRenderFailure::Fatal(fail(e).at("postgis_source",Some(&layer.cfg.id)))
            })?;
            if super::admission::client_cancelled(){
                // The bounded SQL query reached a successful result; discard
                // it without further canonicalization or geometry assembly.
                cache.completed.fetch_add(1,Ordering::Relaxed);
                return Err(cancelled());
            }
            runtime.verify_stamp(app).map_err(|e|SourceRenderFailure::Fatal(super::tegola_live::source_error(app,Some(idx),view,e)))?;
            canonicalize(&mut data.geojson);
            cache.completed.fetch_add(1,Ordering::Relaxed);
            super::observability::layer_stage("postgis_source",&layer.cfg.id,idx,started.elapsed(),"oblique_sql_halo_fallback");
            tracing::info!(target:"map_tile_render_gpu::oblique",request_id=super::observability::request_id(),layer=super::observability::safe_id(&layer.cfg.id),z=view.z,x=view.x,y=view.y,"authorized managed SQL 3D halo fallback; not a Tegola cache hit");
            let raw=if !data.cacheable{let reservation=data.large_budget.take().ok_or_else(||SourceRenderFailure::Fatal(fail(anyhow::anyhow!("large ordinary source missing reservation"))))?;FetchedVector::reserved(data.geojson,reservation)}else{FetchedVector::plain(data.geojson)};
            Ok((raw,true))
        }
    }
}
/// Render-only payload. Managed regional projects require an active Tegola generation; external direct sources remain uncached.
pub(super) async fn fetch_vector_diagnostic_with_tile(app:&Shared,idx:usize,bbox:[f64;4],zoom:Option<(&FeatureZoom,u8)>,mask_filter:Option<&MaskFilter>,fresh:bool,memo:Option<&FailureMemo>,tile:Option<map_tile_render_gpu::tile::Tile>,group:Option<&GroupBatch>,style:Option<&map_tile_render_gpu::geometry::Style>,allow_reserved:bool)->Result<FetchedVector,SourceRenderFailure>{
    let l = &app.layers[idx];
    let source_started = std::time::Instant::now();
    if let Some(store)=&l.cfg.source_store{
        let cache=&app.source_cache;
        cache.queries.fetch_add(1,Ordering::Relaxed);
        // Preserve the cheap pooled read for ordinary windows. Only a
        // typed decoder/row budget failure may retry through the complete
        // physical-memory stream, and only a render-only caller that will
        // actually retain the reservation in its scene may use that path.
        // Overlays still need the independent bounded JSON merge contract.
        let result=match store.fetch(bbox,zoom).await{
            Ok(data)=>Ok((FetchedVector::plain(data),"direct_uncached")),
            Err(e) if allow_reserved&&l.overlay.is_none()&&mask_filter.is_none()&&store.is_shared_fgb()&&e.downcast_ref::<SourceFailure>().is_some_and(|v|v.0==SourceFailureKind::FeatureBudget)=>{
                store.fetch_fgb_detail(bbox,zoom,&super::admission::client_cancelled).await.map(|(data,lease)|(FetchedVector::reserved(data,lease),"render_detail_stream"))
            },
            Err(e)=>Err(e),
        };
        return match result{
            Ok((data,stage))=>{cache.completed.fetch_add(1,Ordering::Relaxed);super::observability::layer_stage("native_source_store",&l.cfg.id,idx,source_started.elapsed(),stage);Ok(data)},
            Err(e)=>{cache.failures.fetch_add(1,Ordering::Relaxed);let kind=e.downcast_ref::<SourceFailure>().map(|v|v.0);let strict=if let Some(detail)=e.downcast_ref::<map_tile_render_gpu::data::native_store::NativeStoreError>(){super::ApiErrorData::typed(if detail.code=="duckdb_spatial_unavailable"{axum::http::StatusCode::SERVICE_UNAVAILABLE}else{axum::http::StatusCode::UNPROCESSABLE_ENTITY},detail.message,detail.code,detail.code=="duckdb_spatial_unavailable")}else{fail(e)}.at("native_source_store",Some(&l.cfg.id));match kind{Some(kind)=>Err(SourceRenderFailure::Recoverable{kind,source_idx:idx,strict}),None=>Err(SourceRenderFailure::Fatal(strict))}}
        };
    }
    let dsn = l
        .dsn
        .as_deref()
        .ok_or_else(|| bad("missing vector source"))?;
    let cache = &app.source_cache;
    let identity=app.source_identities[idx].ok_or_else(||bad("missing vector source identity"))?;
    if super::tegola_live::required(app,l){
        let fatal=|status,code,message,retryable|SourceRenderFailure::Fatal(super::ApiErrorData::typed(status,message,code,retryable).at("tegola_source",Some(&l.cfg.id)));
        if fresh||mask_filter.is_some(){return Err(fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_frozen_source","Tegola source is frozen; recompile the saved generation instead of forcing SQL or masks",false));}
        let tile=tile.ok_or_else(||fatal(axum::http::StatusCode::UNPROCESSABLE_ENTITY,"tegola_viewport","Tegola source requires a bounded native XYZ viewport",false))?;
        let runtime=super::tegola_live::active(app).map_err(SourceRenderFailure::Fatal)?;
        let result=runtime.source(app,idx,tile,bbox,style.unwrap_or(&l.cfg.style),memo.map(|m|&m.tegola)).await;
        return match result{
            Ok(data)=>{if let Some(m)=memo{let at=Instant::now();m.record_oldest_hit(at);m.record_deadline(at,Duration::from_secs(86400));}
                super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"tegola_cache");Ok(data)},
            Err(error)=>Err(super::tegola_live::source_failure(app,idx,tile,error,memo.map(FailureMemo::tegola_memo)))

        };
    }
    let (key,tight,overview_bbox_area)=query_context(app,idx,identity,bbox,zoom,mask_filter,tile,style);
    let connection=if memo.is_some(){app.layers.iter().position(|layer|layer.dsn.as_deref()==Some(dsn)).unwrap_or(idx)}else{idx};
    if let Some(kind)=memo.and_then(|m|m.get(&key,connection)){return Err(known_failure(kind,idx));}
    if !fresh&&mask_filter.is_none()&&l.overlay.is_none()&&overview_bbox_area.is_none(){
      if let Some(group)=group{if let Some((j,_,_))=group.member(app,idx,bbox,tight,zoom).await{
        super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"group_query_member");return Ok(FetchedVector::plain(j));
      }}
    }
    cache.queries.fetch_add(1, Ordering::Relaxed);
    let simplify=key.simplification.map(f64::from_bits);
    if simplify!=l.cfg.postgis_simplify_m{
        tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&l.cfg.id),tile_zoom=tile.map(|t|t.z).unwrap_or(0),tolerance_m=simplify.unwrap_or(0.),"overview_screen_simplification");
    }
    let response = if let Some(binding)=&l.query{
        super::live_projects::saved_select_api::direct_fetch(app,binding,bbox).await
    }else if let Some(binding) = &l.catalog_leaf {
        // Expanded ordinary streams are limited to coarse direct render reads.
        // On detailed tiles/inspector/mask/hybrid paths retain the historical
        // bounded WKB/JSON contract. A failed group probe uses this same
        // direct-child path; neither parent nor group cap is expanded.
        if allow_reserved && style.is_some() && l.overlay.is_none() && mask_filter.is_none() && tile.is_some_and(|t|t.z<=12) {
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
        let kind=e.downcast_ref::<SourceFailure>().map(|failure|failure.0);
        if let (Some(memo),Some(kind))=(memo,kind){memo.put(key.clone(),connection,kind);}
        super::observability::layer_stage("postgis_source", &l.cfg.id,idx,source_started.elapsed(),"error");
        super::observability::source_failed(&l.cfg.id,idx,super::observability::source_error(&e));
        let strict=fail(e);
        match kind{Some(kind)=>SourceRenderFailure::Recoverable{kind,source_idx:idx,strict},None=>SourceRenderFailure::Fatal(strict)}
    })?;
    // Catalog-bound output has the same deterministic feature order in
    // independent and batched reads, including disabled auto-batch mode.
    // SQL without ORDER BY previously offered no stable row ordering.
    if l.catalog_leaf.is_some()||l.query.is_some(){canonicalize(&mut data.geojson);}
    cache.completed.fetch_add(1,Ordering::Relaxed);
    super::observability::layer_stage("postgis_source",&l.cfg.id,idx,source_started.elapsed(),"direct_uncached");
    if !data.cacheable{let reservation=data.large_budget.take().ok_or_else(||SourceRenderFailure::Fatal(fail(anyhow::anyhow!("large ordinary source missing reservation"))))?;return Ok(FetchedVector::reserved(data.geojson,reservation));}
    Ok(FetchedVector::plain(data.geojson))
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
        assert!(!cache.batch_join(&key,0).1);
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
    fn historical_regional_identity_is_reserved_but_external_alias_is_not(){
        assert!(managed_regional_table("regional","map_region","planet_osm_point","way"));
        assert!(managed_regional_table("regional","map_region_0123456789abcdef","planet_osm_line","way"));
        assert!(!managed_regional_table("external","map_region","planet_osm_point","way"));
        assert!(!managed_regional_table("regional","map_region","other_table","way"));
        assert!(!managed_regional_table("regional","map_region","planet_osm_point","geom"));
        assert!(!managed_regional_table("regional","map_user","planet_osm_point","way"));
    }
    #[test]
    fn managed_contour_identity_is_exact_and_generation_bound(){
        let g="0123456789abcdef";let s=format!("region_meta_{g}");
        for table in ["contours","index_contours"]{
            assert!(managed_regional_table("regional-terrain",&s,table,"way"));
            assert!(managed_schema_matches_generation("regional-terrain",&s,table,"way",g));
            assert!(!managed_schema_matches_generation("regional-terrain",&s,table,"way","1111111111111111"));
            assert!(!managed_regional_table("external",&s,table,"way"));
            assert!(!managed_regional_table("regional",&s,table,"way"));
            assert!(!managed_regional_table("regional-terrain",&s,table,"geom"));
            assert!(!managed_regional_table("regional-terrain","region_meta",table,"way"));
        }
        assert!(!managed_regional_table("regional-terrain",&s,"manifest","way"));
        assert!(!managed_regional_table("regional-terrain","region_meta_0123456789ABCDEF","contours","way"));
        assert!(!managed_regional_table("regional-terrain","map_region_0123456789abcdef","planet_osm_line","way"));
        assert!(!managed_schema_matches_generation("regional","map_region","planet_osm_line","way",g));
        assert!(managed_schema_matches_generation("regional","map_region_0123456789abcdef","planet_osm_line","way",g));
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
            Layer{cfg,scene:None,overlay:None,dsn:Some(dsn.into()),catalog_leaf:None,query:None,cache_source_alias:alias.into(),query_group:None}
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
}
