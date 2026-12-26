//! Opt-in bounded raw PostGIS parent blocks. Native envelope proof only: a
//! child intersecting an ambiguous feature falls back to the exact SQL predicate.
//! No rounded lon/lat clipping, no simplified data, no partial parent entries.
use super::{sources,tile_cache::{ByteCache,CacheBudget,MIB},Shared,parent_vector_disk::{self,ParentDisk,BlockState},source_cache::SourceIdentity};
use map_tile_render_gpu::tile::{Tile,ORIGIN};
use geojson::{GeoJson,Feature};
use std::{collections::{HashMap,HashSet},sync::{Arc,Mutex,Weak,atomic::{AtomicU64,AtomicUsize,Ordering}},time::{Duration,Instant}};
use tokio::sync::Mutex as AsyncMutex;
use lru::LruCache;
use std::num::NonZeroUsize;
use map_tile_render_gpu::source_failure::{SourceFailure,SourceFailureKind};
const PADDING:f64=1200.;
const MAX_ENTRIES:usize=32;
const MAX_BYTES:usize=16*MIB;
const BLOCK_BYTES:usize=8*MIB;
const COOLDOWN:Duration=Duration::from_secs(10);
const MAX_COOLDOWNS:usize=256;
const PREFETCH_BUDGET:Duration=Duration::from_secs(8);
const PREFETCH_ONE:Duration=Duration::from_secs(2);
// Native envelope (4 f64s), exact encoded feature offset and length (2 u32s).
const HEADER:usize=5;
const ROW:usize=40;
#[derive(Clone,Copy,Debug)]
pub(super) struct Settings{pub parent:u8,pub max:u8,pub ttl:Duration}
pub(super) fn settings()->anyhow::Result<Option<Settings>>{
    let p=match std::env::var("MAP_POSTGIS_PARENT_ZOOM"){Ok(v)=>v,Err(std::env::VarError::NotPresent)=>"off".into(),Err(e)=>return Err(e.into())};
    if p=="off"{return Ok(None);}
    let parent=p.parse::<u8>().map_err(|_|anyhow::anyhow!("MAP_POSTGIS_PARENT_ZOOM must be off or 1..20"))?;
    let max=std::env::var("MAP_POSTGIS_PARENT_MAX_ZOOM").unwrap_or_else(|_|"20".into()).parse::<u8>()?;
    let ttl=std::env::var("MAP_POSTGIS_PARENT_TTL_SECS").unwrap_or_else(|_|"300".into()).parse::<u64>()?;
    anyhow::ensure!((1..=20).contains(&parent)&&max>=parent&&max<=22&&(1..=86400).contains(&ttl),"invalid PostGIS parent cache band or TTL (1..86400 seconds)");
    Ok(Some(Settings{parent,max,ttl:Duration::from_secs(ttl)}))
}
#[derive(Clone,Debug,Eq,PartialEq,Hash)]
struct Key{prefix:String,name:String,revision:u64,parent:Tile}
fn contains(a:[f64;4],b:[f64;4])->bool{a[0]<=b[0]&&a[1]<=b[1]&&a[2]>=b[2]&&a[3]>=b[3]}
fn ancestor(tile:Tile,z:u8)->Option<Tile>{
    if tile.z<z{return None;}
    let shift=tile.z-z;let x=tile.x>>shift;let y=tile.y>>shift;
    if ((tile.x+u32::from(tile.span())-1)>>shift)!=x||((tile.y+u32::from(tile.span())-1)>>shift)!=y{return None;}
    Tile::new(z,x,y).ok()
}
fn native_bbox(bounds:[f64;4],srid:u8)->Option<([f64;4],f64)>{
    if srid==1{return Some((bounds,1e-12));}
    // Same analytic spherical Mercator as PROJ, but require a conservative
    // 1 mm clearance at every boundary before trusting the local test.
    if srid!=2||bounds[1]<= -89.||bounds[3]>=89.{return None;}
    let y=|lat:f64|ORIGIN*(std::f64::consts::FRAC_PI_4+lat.to_radians()/2.).tan().ln()/std::f64::consts::PI;
    Some(([ORIGIN*bounds[0]/180.,y(bounds[1]),ORIGIN*bounds[2]/180.,y(bounds[3])],0.001))
}
fn feature_bytes(f:&Feature)->Vec<u8>{serde_json::to_vec(f).expect("parsed finite GeoJSON serializes")}
pub(super) fn canonicalize(j:&mut GeoJson){if let GeoJson::FeatureCollection(c)=j{c.features.sort_by_cached_key(feature_bytes);}}
fn build(mut data:sources::PostgisTileData,at:u64)->Option<Vec<u8>>{
    let srid=match data.native_srid{4326=>1,3857=>2,_=>return None};
    let GeoJson::FeatureCollection(c)=&mut data.geojson else{return None};
    if c.features.len()>8000{return None;}
    let mut rows=Vec::with_capacity(c.features.len());
    for mut feature in c.features.drain(..){
        let meta=feature.foreign_members.take()?;
        let bounds:[f64;4]=serde_json::from_value(meta.get("_native_bounds")?.clone()).ok()?;
        if !bounds.iter().all(|v|v.is_finite())||bounds[0]>bounds[2]||bounds[1]>bounds[3]||feature.geometry.is_none(){return None;}
        rows.push((bounds,feature_bytes(&feature)));
    }
    rows.sort_unstable_by(|a,b|a.0[0].total_cmp(&b.0[0]));
    let mut block=Vec::new();block.extend(at.to_le_bytes());block.push(srid);block.extend((rows.len() as u32).to_le_bytes());
    let mut offset=HEADER+ROW*rows.len();
    for (bbox,feature) in &rows{for v in bbox{block.extend(v.to_le_bytes());}block.extend((offset as u32).to_le_bytes());block.extend((feature.len() as u32).to_le_bytes());offset+=feature.len();if offset>BLOCK_BYTES{return None;}}
    block.reserve_exact(offset+8-block.len());for(_,feature)in rows{block.extend(feature);}
    Some(block)
}
fn feature_visible(f:&Feature,selection:Option<&sources::ZoomSelection>)->bool{
    let Some(s)=selection else{return true;};
    let property=f.properties.as_ref().and_then(|props|{
        if let Some(v)=props.get(&s.field){return Some(v);}
        let mut keys=s.field.split('.');let mut v=props.get(keys.next()?)?;
        for (depth,k) in keys.enumerate(){if depth>=3||k.is_empty(){return None;}v=v.as_object()?.get(k)?;}Some(v)
    });
    let exception=property.and_then(|v|v.as_str()).is_some_and(|v|s.exceptions.iter().any(|e|e==v));
    s.default!=exception
}
fn read(block:&[u8],bbox:[f64;4],complete:bool,selection:Option<&sources::ZoomSelection>)->Option<GeoJson>{
    let (b,e)=native_bbox(bbox,*block.first()?)?;
    let count=u32::from_le_bytes(block.get(1..5)?.try_into().ok()?) as usize;if count>8000{return None;}
    let row_at=|i:usize|block.get(HEADER+i*ROW..HEADER+(i+1)*ROW);
    let coord=|row:&[u8],i:usize|f64::from_le_bytes(row[i*8..i*8+8].try_into().unwrap());
    // Sorted xmin is an index over the encoded native envelopes. Exclude
    // everything right of the child without decoding any attributes/geometry.
    let end=if complete{count}else{let(mut lo,mut hi)=(0,count);while lo<hi{let mid=(lo+hi)/2;if coord(row_at(mid)?,0)<=b[2]+e{lo=mid+1;}else{hi=mid;}}lo};
    let mut encoded=Vec::new();
    for i in 0..end{let row=row_at(i)?;let a=[coord(row,0),coord(row,1),coord(row,2),coord(row,3)];
        if !complete&&(a[2]<b[0]-e||a[3]<b[1]-e||a[1]>b[3]+e){continue;}
        let start=u32::from_le_bytes(row[32..36].try_into().ok()?) as usize;let len=u32::from_le_bytes(row[36..40].try_into().ok()?) as usize;
        let bytes=block.get(start..start.checked_add(len)?)?;
        let f:Feature=serde_json::from_slice(bytes).ok()?;
        if !feature_visible(&f,selection){continue;}
        // If a nonempty feature's exact native bbox is fully inside the
        // rectangle it necessarily intersects. A crossing envelope is not
        // enough to prove intersection: use the original SQL, never guess.
        if !complete&&!(a[0]>b[0]+e&&a[1]>b[1]+e&&a[2]<b[2]-e&&a[3]<b[3]-e){return None;}
        encoded.push((bytes,f));
    }
    encoded.sort_unstable_by(|a,b|a.0.cmp(b.0));
    Some(GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:encoded.into_iter().map(|(_,f)|f).collect(),foreign_members:None}))
}
#[derive(Clone)]struct CoverageRow{id:String,key:Option<Key>,status:&'static str,reason:Option<&'static str>,source_ms:Option<u64>}
#[derive(Clone)]struct Coverage{tile:Tile,rows:Vec<CoverageRow>,at:Instant}
#[derive(Clone,Copy)]struct Rejected{until:Instant,reason:&'static str}
struct Cooldowns{entries:LruCache<Key,Rejected>}
impl Cooldowns{
    fn new()->Self{Self{entries:LruCache::new(NonZeroUsize::new(MAX_COOLDOWNS).unwrap())}}
    fn get(&self,k:&Key)->Option<&'static str>{let r=self.entries.peek(k)?;(Instant::now()<r.until).then_some(r.reason)}
    fn reject(&mut self,k:&Key,reason:&'static str){self.entries.put(k.clone(),Rejected{until:Instant::now()+COOLDOWN,reason});}
    fn accept(&mut self,k:&Key){self.entries.pop(k);}
    fn clear(&mut self,prefix:&str){let keys=self.entries.iter().filter(|(k,_)|k.prefix==prefix).map(|(k,_)|k.clone()).collect::<Vec<_>>();for key in keys{self.entries.pop(&key);}}
}
fn failure_reason(error:&anyhow::Error)->&'static str{match error.downcast_ref::<SourceFailure>().map(|e|e.0){Some(SourceFailureKind::FeatureBudget)=>"feature_budget",Some(SourceFailureKind::ConnectionUnavailable)=>"connection_unavailable",Some(SourceFailureKind::QueryTimeout)=>"query_timeout",Some(SourceFailureKind::MissingRelation)=>"missing_relation",Some(SourceFailureKind::InvalidFilter)=>"invalid_filter",_=>"unsupported_or_source_error"}}
pub(super) struct ParentCache{
    config:Option<Settings>,disk:Option<Arc<ParentDisk>>,blocks:Mutex<ByteCache<Key>>,inflight:Mutex<HashMap<Key,Weak<AsyncMutex<()>>>>,
    coverage:Mutex<Option<Coverage>>,coverage_owner:AtomicUsize,cooldown:Mutex<Cooldowns>,cursor:Mutex<LruCache<Tile,usize>>,
    hits:AtomicU64,ram_hits:AtomicU64,loads:AtomicU64,complete:AtomicU64,fallback:AtomicU64,prefetch:AtomicU64,cooldown_skips:AtomicU64,
}
impl ParentCache{
    pub(super) fn configured(budget:Arc<CacheBudget>,public:bool)->anyhow::Result<Self>{
        let config=if public{None}else{settings()?};
        let disk=if let Some(c)=config{
            let epoch=std::env::var("MAP_POSTGIS_QUERY_CACHE_EPOCH").unwrap_or_default();
            anyhow::ensure!(!epoch.is_empty(),"persistent parent blocks require MAP_POSTGIS_QUERY_CACHE_EPOCH (source revision)");
            ParentDisk::configured(c.ttl)?
        }else{None};Ok(Self::new(budget,config,disk))
    }
    pub(super) fn disabled(budget:Arc<CacheBudget>)->Self{Self::new(budget,None,None)}
    fn new(budget:Arc<CacheBudget>,config:Option<Settings>,disk:Option<Arc<ParentDisk>>)->Self{
        Self{config,disk,blocks:Mutex::new(ByteCache::with_ttl(MAX_ENTRIES,MAX_BYTES,budget,config.map_or(Duration::ZERO,|c|c.ttl))),inflight:Mutex::new(HashMap::new()),coverage:Mutex::new(None),coverage_owner:AtomicUsize::new(0),cooldown:Mutex::new(Cooldowns::new()),cursor:Mutex::new(LruCache::new(NonZeroUsize::new(MAX_ENTRIES).unwrap())),hits:AtomicU64::new(0),ram_hits:AtomicU64::new(0),loads:AtomicU64::new(0),complete:AtomicU64::new(0),fallback:AtomicU64::new(0),prefetch:AtomicU64::new(0),cooldown_skips:AtomicU64::new(0)}
    }
    pub(super) fn fork(&self,budget:Arc<CacheBudget>)->Self{Self::new(budget,self.config,self.disk.clone())}
    pub(super) fn enabled(&self)->bool{self.config.is_some()}
    /// A pure raster/local/drawing project has no parent source age lineage.
    /// Preserve its regular derived PNG cache; mixed PostGIS projects remain
    /// conservative until all renderer/mask source ages are propagated.
    pub(super) fn affects_render(&self,app:&Shared)->bool{self.enabled()&&app.layers.iter().any(|layer|layer.dsn.is_some())}
    fn current(&self,k:&Key,ms:u64,touch:bool)->BlockState{self.disk.as_ref().map_or(BlockState::Unavailable,|d|d.current(&k.prefix,k.revision,&k.name,ms,touch))}
    fn live_row(&self,row:&CoverageRow)->(&'static str,Option<&'static str>){
        if let Some(k)=&row.key{match self.disk.as_ref().and_then(|d|d.revision(&k.prefix)){Some(r)if r==k.revision=>{},Some(_)=>return ("pending",Some("source_refreshed")),None=>return ("pending",Some("disk_unavailable"))}}
        if row.status=="ready"{let state=match (&row.key,row.source_ms){(Some(k),Some(ms))=>self.current(k,ms,false),_=>BlockState::Missing};if let Some(reason)=state.reason(){return ("pending",Some(reason));}}
        if row.status=="fallback"{if let Some(k)=&row.key{if let Some(reason)=self.cooldown.lock().unwrap().get(k){return ("fallback",Some(reason));}return ("pending",Some("retry_available"));}}
        (row.status,row.reason)
    }
    pub(super) fn stats(&self)->serde_json::Value{
        let (ram_entries,ram_bytes)={let blocks=self.blocks.lock().unwrap();(blocks.len(),blocks.bytes())};let coverage=self.coverage.lock().unwrap().clone();
        let plan=coverage.as_ref().map(|plan|{let rows=plan.rows.iter().map(|r|{let(status,reason)=self.live_row(r);(status,serde_json::json!({"id":r.id,"status":status,"reason":reason}))}).collect::<Vec<_>>();serde_json::json!({"tile":[u32::from(plan.tile.z),plan.tile.x,plan.tile.y],"checked_seconds_ago":plan.at.elapsed().as_secs(),"complete":!rows.is_empty()&&rows.iter().all(|(status,_)|*status=="ready"),"layers":rows.into_iter().map(|(_,j)|j).collect::<Vec<_>>()})});
        serde_json::json!({"enabled":self.enabled(),"parent_zoom":self.config.map(|x|x.parent),"max_zoom":self.config.map(|x|x.max),"ttl_seconds":self.config.map(|x|x.ttl.as_secs()),"hits":self.hits.load(Ordering::Relaxed),"ram_hits":self.ram_hits.load(Ordering::Relaxed),"loads_started":self.loads.load(Ordering::Relaxed),"complete_blocks":self.complete.load(Ordering::Relaxed),"fallbacks":self.fallback.load(Ordering::Relaxed),"prefetch_sources":self.prefetch.load(Ordering::Relaxed),"cooldown_skips":self.cooldown_skips.load(Ordering::Relaxed),"cooldown_seconds":COOLDOWN.as_secs(),"ram_entries":ram_entries,"ram_bytes":ram_bytes,"max_bytes_per_scope":MAX_BYTES,"max_entries_per_scope":MAX_ENTRIES,"disk":self.disk.as_ref().map(|d|d.stats()).unwrap_or_else(||serde_json::json!({"available":false})),"coverage":plan})
    }
    fn join(&self,k:&Key)->Arc<AsyncMutex<()>>{let mut map=self.inflight.lock().unwrap();map.retain(|_,v|v.strong_count()>0);if let Some(lock)=map.get(k).and_then(Weak::upgrade){return lock;}let lock=Arc::new(AsyncMutex::new(()));map.insert(k.clone(),Arc::downgrade(&lock));lock}
    fn ram(&self,k:&Key)->Option<Arc<Vec<u8>>>{let b=self.blocks.lock().unwrap().get_fresh(k)?;let ms=parent_vector_disk::source_timestamp(&b)?;if self.current(k,ms,true)!=BlockState::Current{self.blocks.lock().unwrap().remove(k);return None;}self.ram_hits.fetch_add(1,Ordering::Relaxed);Some(b)}
    /// Check again after insertion so a concurrent generation refresh/eviction
    /// cannot leave an addressable old RAM block after it has removed disk data.
    fn insert_ram(&self,k:&Key,b:Arc<Vec<u8>>)->Option<Arc<Vec<u8>>>{let ms=parent_vector_disk::source_timestamp(&b)?;if self.current(k,ms,false)!=BlockState::Current{return None;}self.blocks.lock().unwrap().put(k.clone(),b.clone());if self.current(k,ms,false)!=BlockState::Current{self.blocks.lock().unwrap().remove(k);return None;}Some(b)}
    async fn lookup(&self,k:&Key)->Option<Arc<Vec<u8>>>{let disk=self.disk.as_ref()?;if disk.revision(&k.prefix)?!=k.revision{return None;}if let Some(b)=self.ram(k){return Some(b);}let b=disk.lookup(k.prefix.clone(),k.revision,k.name.clone()).await?;self.insert_ram(k,b)}
    fn key(&self,app:&Shared,idx:usize,tile:Tile)->Option<Key>{let c=self.config?;if tile.z>c.max||app.layers[idx].cfg.postgis_simplify_m.is_some(){return None;}
        let dsn=app.layers[idx].dsn.as_deref()?;let config:tokio_postgres::Config=dsn.parse().ok()?;config.get_user()?;
        let identity=app.source_identities[idx]?;let parent=ancestor(tile,c.parent)?;let prefix=parent_vector_disk::source_prefix(app.project_slug.as_deref(),&identity.source);let revision=self.disk.as_ref()?.revision(&prefix)?;
        let name=parent_vector_disk::block_name(&prefix,&identity.filter,&app.source_cache.source_epoch(),revision,parent);Some(Key{prefix,name,revision,parent})
    }
    fn status(&self,k:&Key,status:&'static str,reason:Option<&'static str>,source_ms:Option<u64>){if let Some(plan)=self.coverage.lock().unwrap().as_mut(){if plan.tile==k.parent{for row in &mut plan.rows{if row.key.as_ref()==Some(k){row.status=status;row.reason=reason;row.source_ms=source_ms;}}}}}
    fn reject(&self,k:&Key,reason:&'static str){if self.disk.as_ref().and_then(|d|d.revision(&k.prefix))!=Some(k.revision){return;}self.cooldown.lock().unwrap().reject(k,reason);self.status(k,"fallback",Some(reason),None);}
    fn cooled(&self,k:&Key)->bool{let reason=self.cooldown.lock().unwrap().get(k);if let Some(reason)=reason{self.cooldown_skips.fetch_add(1,Ordering::Relaxed);self.status(k,"fallback",Some(reason),None);true}else{false}}
    fn ready(&self,k:&Key,b:&[u8],reason:Option<&'static str>)->Option<Instant>{let ms=parent_vector_disk::source_timestamp(b)?;let state=self.current(k,ms,false);if let Some(reason)=state.reason(){self.status(k,"pending",Some(reason),None);return None;}let at=parent_vector_disk::source_age(b,self.config?.ttl)?;self.cooldown.lock().unwrap().accept(k);self.status(k,"ready",reason,Some(ms));Some(at)}
    pub(super) async fn invalidate(&self,app:&Shared,identity:SourceIdentity)->anyhow::Result<usize>{
        if !self.enabled(){return Ok(0);}let prefix=parent_vector_disk::source_prefix(app.project_slug.as_deref(),&identity.source);
        let disk=self.disk.as_ref().ok_or_else(||anyhow::anyhow!("persistent parent cache unavailable; refresh not committed"))?;
        let removed=disk.refresh(prefix.clone()).await?;self.blocks.lock().unwrap().remove_where(|k|k.prefix==prefix);self.cooldown.lock().unwrap().clear(&prefix);
        if let Some(plan)=self.coverage.lock().unwrap().as_mut(){for row in &mut plan.rows{if row.key.as_ref().is_some_and(|k|k.prefix==prefix){row.status="pending";row.reason=Some("source_refreshed");row.source_ms=None;}}}Ok(removed)
    }
    async fn obtain(&self,app:&Shared,idx:usize,key:&Key)->Option<Arc<Vec<u8>>>{
        if let Some(b)=self.lookup(key).await{return Some(b);}if self.cooled(key){return None;}let lock=self.join(key);let _guard=lock.lock().await;
        if let Some(b)=self.lookup(key).await{return Some(b);}if self.cooled(key){return None;}
        let disk=self.disk.as_ref()?;if disk.revision(&key.prefix)?!=key.revision{return None;}
        let l=&app.layers[idx];let dsn=l.dsn.as_deref()?;let at=parent_vector_disk::now_ms()?;
        self.loads.fetch_add(1,Ordering::Relaxed);
        let bbox=key.parent.lonlat_bounds(PADDING);
        let data=if let Some(binding)=&l.catalog_leaf{let relation=format!("{}.{}",binding.table.schema,binding.table.table);sources::postgis_parent_data(dsn,&relation,&binding.table.geometry_column,bbox,Some((&binding.table,binding.filter.as_ref()))).await}else{sources::postgis_parent_data(dsn,l.cfg.table.as_deref()?,l.cfg.geometry_column.as_deref()?,bbox,None).await};
        let data=match data{Ok(d)=>d,Err(error)=>{self.reject(key,failure_reason(&error));return None;}};
        let Some(raw)=build(data,at)else{self.reject(key,"unsupported_or_block_budget");return None;};let block=Arc::new(raw);
        // Persist first. A failed disk write cannot create a RAM-only block.
        if !disk.store(key.prefix.clone(),key.revision,key.name.clone(),block.clone()).await{self.reject(key,"disk_unavailable_or_expired");return None;}
        let b=self.insert_ram(key,block)?;self.cooldown.lock().unwrap().accept(key);self.complete.fetch_add(1,Ordering::Relaxed);Some(b)
    }
    pub(super) async fn fetch(&self,app:&Shared,idx:usize,tile:Tile,bbox:[f64;4],selection:Option<&sources::ZoomSelection>)->Option<(GeoJson,Instant)>{
        let key=self.key(app,idx,tile)?;let coverage=key.parent.lonlat_bounds(PADDING);
        if !contains(coverage,bbox){self.fallback.fetch_add(1,Ordering::Relaxed);return None;}
        let result=if let Some(block)=self.obtain(app,idx,&key).await{
            let result=block.get(8..).and_then(|b|read(b,bbox,coverage==bbox,selection));let at=self.ready(&key,&block,if result.is_none(){Some("child_exact_query")}else{None});result.zip(at)
        }else{None};
        if result.is_some(){self.hits.fetch_add(1,Ordering::Relaxed);}else{self.fallback.fetch_add(1,Ordering::Relaxed);}result
    }
    fn planned_rows(&self,app:&Shared,tile:Tile,c:Settings,previous:Option<&Coverage>)->Vec<(usize,CoverageRow)>{
        let mut rows=Vec::new();for(idx,l)in app.layers.iter().enumerate(){
            if !l.cfg.visible||l.cfg.opacity<=0.||l.dsn.is_none()||!(tile.z..=c.max).any(|z|z>=l.cfg.min_zoom&&z<=l.cfg.max_zoom&&l.cfg.scale_range().includes(super::scale_visibility::xyz(z))){continue;}
            let key=self.key(app,idx,tile);
            let old=previous.and_then(|p|p.rows.iter().find(|r|r.id==l.cfg.id&&r.key==key));
            let row=if let Some(old)=old{let(status,reason)=self.live_row(old);CoverageRow{id:l.cfg.id.clone(),key:key.clone(),status,reason,source_ms:if status=="ready"{old.source_ms}else{None}}}else{CoverageRow{id:l.cfg.id.clone(),status:if key.is_some(){"pending"}else{"unsupported"},key:key.clone(),reason:if key.is_some(){None}else{Some("unsupported_or_disk_unavailable")},source_ms:None}};
            rows.push((idx,row));
        }rows
    }
    /// A saved paint revision keeps raw block identities; a new filter/source,
    /// zoom eligibility or layer tree changes only the coverage plan. Older
    /// in-flight snapshots may finish data reads but cannot replace the UI's
    /// coverage plan with their obsolete layer list.
    pub(super) fn reconcile(&self,app:&Shared){let Some(c)=self.config else{return};let owner=Arc::as_ptr(app) as usize;
        let previous={let plan=self.coverage.lock().unwrap();self.coverage_owner.store(owner,Ordering::Relaxed);plan.clone()};
        if let Some(previous)=previous{let tile=previous.tile;let rows=self.planned_rows(app,tile,c,Some(&previous)).into_iter().map(|(_,r)|r).collect();let mut plan=self.coverage.lock().unwrap();if self.coverage_owner.load(Ordering::Relaxed)==owner{*plan=Some(Coverage{tile,rows,at:Instant::now()});}}
    }
    // Record ALL eligible layers. Eight distinct deferred source attempts per
    // parent render, even if an active enabled layer was not in the paint list.
    // A round-robin cursor advances before awaiting each bounded request, so
    // dense/unavailable/slow layers cannot starve the rest of the plan.
    pub(super) async fn prefetch(&self,app:&Shared,tile:Tile,scheduled:&[(usize,i32)]){
        let Some(c)=self.config else{return};if tile.z!=c.parent||tile.is_metatile(){return;}
        let owner=Arc::as_ptr(app) as usize;let previous={let plan=self.coverage.lock().unwrap();let current=self.coverage_owner.load(Ordering::Relaxed);if current!=0&&current!=owner{return;}if current==0{self.coverage_owner.store(owner,Ordering::Relaxed);}plan.clone().filter(|p|p.tile==tile)};
        let deadline=tokio::time::Instant::now()+PREFETCH_BUDGET;
        let active_keys:HashSet<Key>=scheduled.iter().filter_map(|(idx,_)|self.key(app,*idx,tile)).collect();
        let mut rows=Vec::new();let mut deferred=Vec::new();let mut seen=HashSet::new();
        for(idx,row)in self.planned_rows(app,tile,c,previous.as_ref()){
            if let Some(k)=&row.key{if !active_keys.contains(k)&&row.status!="ready"&&seen.insert(k.clone()){deferred.push((idx,k.clone()));}}
            rows.push(row);
        }
        {let mut plan=self.coverage.lock().unwrap();if self.coverage_owner.load(Ordering::Relaxed)!=owner{return;}*plan=Some(Coverage{tile,rows,at:Instant::now()});}
        if deferred.is_empty(){return;}
        // Cursor is a position in the current remaining ordered list. Changes
        // to the list are harmless; modulo prevents out-of-range positions.
        let start=self.cursor.lock().unwrap().get(&tile).copied().unwrap_or(0)%deferred.len();let mut attempted=0;
        for off in 0..deferred.len(){let pos=(start+off)%deferred.len();let(idx,key)=&deferred[pos];
            if tokio::time::Instant::now()>=deadline||self.coverage_owner.load(Ordering::Relaxed)!=owner{break;}
            let Ok(existing)=tokio::time::timeout_at(deadline,self.lookup(key)).await else{break;};if let Some(b)=existing{self.ready(key,&b,None);continue;}
            if self.cooled(key){continue;}if attempted>=8{break;}attempted+=1;
            self.cursor.lock().unwrap().put(tile,pos+1);
            let one=deadline.min(tokio::time::Instant::now()+PREFETCH_ONE);
            let outcome=tokio::time::timeout_at(one,async{
                let _permit=app.permits.clone().acquire_owned().await.ok()?;self.prefetch.fetch_add(1,Ordering::Relaxed);self.obtain(app,*idx,key).await
            }).await;
            match outcome{Ok(Some(b))=>{self.ready(key,&b,None);},Ok(None)=>{},Err(_)=>self.reject(key,"prefetch_timeout")}
        }
    }
}
#[cfg(test)]mod coverage_tests{
    use super::*;
    fn block()->Arc<Vec<u8>>{let mut b=parent_vector_disk::now_ms().unwrap().to_le_bytes().to_vec();b.extend([1,0,0,0,0]);Arc::new(b)}
    fn key(prefix:String,filter:u8,revision:u64,tile:Tile)->Key{let name=parent_vector_disk::block_name(&prefix,&[filter;32],&[3;32],revision,tile);Key{prefix,name,revision,parent:tile}}
    #[tokio::test]async fn managed_eviction_expiry_revision_and_cooldown_are_live(){
        let t=tempfile::tempdir().unwrap();let ttl=Duration::from_secs(30);let disk=ParentDisk::test_open(t.path().join("vectors"),100,ttl);let c=ParentCache::new(CacheBudget::new(1024),Some(Settings{parent:14,max:20,ttl}),Some(disk.clone()));let tile=Tile::new(14,1,1).unwrap();let prefix=parent_vector_disk::source_prefix(Some("one"),&[1;32]);let a=key(prefix.clone(),1,0,tile);let b=key(prefix.clone(),2,0,tile);let third=key(prefix.clone(),3,0,tile);let raw=block();let ms=parent_vector_disk::source_timestamp(&raw).unwrap();
        assert!(disk.store(a.prefix.clone(),a.revision,a.name.clone(),raw.clone()).await);assert!(c.insert_ram(&a,raw.clone()).is_some());
        *c.coverage.lock().unwrap()=Some(Coverage{tile,at:Instant::now(),rows:vec![CoverageRow{id:"a".into(),key:Some(a.clone()),status:"ready",source_ms:Some(ms),reason:None}]});
        assert_eq!(c.stats()["coverage"]["complete"],true);assert!(c.ram(&a).is_some());
        for k in [&b,&third]{assert!(disk.store(k.prefix.clone(),k.revision,k.name.clone(),raw.clone()).await);}
        let coverage=c.stats()["coverage"].clone();assert_eq!(coverage["complete"],false);assert_eq!(coverage["layers"][0]["status"],"pending");assert_eq!(coverage["layers"][0]["reason"],"disk_missing_or_evicted");assert!(c.ram(&a).is_none());
        // A ready report retains the original fill timestamp, never the
        // current report time. Even with the file present, old age is pending.
        *c.coverage.lock().unwrap()=Some(Coverage{tile,at:Instant::now(),rows:vec![CoverageRow{id:"b".into(),key:Some(b.clone()),status:"ready",source_ms:Some(ms-31_000),reason:None}]});
        assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"expired");
        c.reject(&b,"feature_budget");assert!(c.cooled(&b));assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"feature_budget");
        c.cooldown.lock().unwrap().entries.put(b.clone(),Rejected{until:Instant::now()-Duration::from_secs(1),reason:"feature_budget"});assert!(!c.cooled(&b));assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"retry_available");
        assert!(disk.refresh(prefix.clone()).await.unwrap()>=1);assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"source_refreshed");assert!(c.insert_ram(&b,raw.clone()).is_none());
        let new=key(prefix.clone(),2,1,tile);assert!(disk.store(new.prefix.clone(),new.revision,new.name.clone(),raw.clone()).await);assert!(c.insert_ram(&new,raw).is_some());
    }
}
