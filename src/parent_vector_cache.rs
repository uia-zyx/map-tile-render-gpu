//! Opt-in bounded raw PostGIS parent blocks. Native envelope proof only: a
//! child intersecting an ambiguous feature falls back to the exact SQL predicate.
//! No rounded lon/lat clipping, no simplified data, no partial parent entries.
use super::{sources,tile_cache::{ByteCache,CacheBudget,MIB},Shared};
use map_tile_render_gpu::tile::{Tile,ORIGIN};
use geojson::{GeoJson,Feature};
use std::{collections::{HashMap,HashSet},sync::{Arc,Mutex,Weak,atomic::{AtomicU64,Ordering}},time::Duration};
use tokio::sync::Mutex as AsyncMutex;
const PADDING:f64=1200.;
const MAX_ENTRIES:usize=32;
const MAX_BYTES:usize=16*MIB;
const BLOCK_BYTES:usize=8*MIB;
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
    let ttl=std::env::var("MAP_POSTGIS_PARENT_TTL_SECS").unwrap_or_else(|_|"30".into()).parse::<u64>()?;
    anyhow::ensure!((1..=20).contains(&parent)&&max>=parent&&max<=22&&(1..=300).contains(&ttl),"invalid PostGIS parent cache band or TTL (1..300 seconds)");
    Ok(Some(Settings{parent,max,ttl:Duration::from_secs(ttl)}))
}
#[derive(Clone,Copy,Debug,Eq,PartialEq,Hash)]
struct Key{source:usize,parent:Tile}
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
fn build(mut data:sources::PostgisTileData)->Option<Vec<u8>>{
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
    let mut block=Vec::new();block.push(srid);block.extend((rows.len() as u32).to_le_bytes());
    let mut offset=HEADER+ROW*rows.len();
    for (bbox,feature) in &rows{for v in bbox{block.extend(v.to_le_bytes());}block.extend((offset as u32).to_le_bytes());block.extend((feature.len() as u32).to_le_bytes());offset+=feature.len();if offset>BLOCK_BYTES{return None;}}
    block.reserve_exact(offset-block.len());for(_,feature)in rows{block.extend(feature);}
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
pub(super) struct ParentCache{
    config:Option<Settings>,blocks:Mutex<ByteCache<Key>>,inflight:Mutex<HashMap<Key,Weak<AsyncMutex<()>>>>,
    hits:AtomicU64,loads:AtomicU64,complete:AtomicU64,fallback:AtomicU64,prefetch:AtomicU64,
}
impl ParentCache{
    pub(super) fn new(budget:Arc<CacheBudget>)->Self{
        let config=settings().expect("validated parent cache settings");
        Self{config,blocks:Mutex::new(ByteCache::with_ttl(MAX_ENTRIES,MAX_BYTES,budget,config.map_or(Duration::ZERO,|c|c.ttl))),inflight:Mutex::new(HashMap::new()),hits:AtomicU64::new(0),loads:AtomicU64::new(0),complete:AtomicU64::new(0),fallback:AtomicU64::new(0),prefetch:AtomicU64::new(0)}
    }
    pub(super) fn enabled(&self)->bool{self.config.is_some()}
    pub(super) fn stats(&self)->serde_json::Value{serde_json::json!({"enabled":self.enabled(),"parent_zoom":self.config.map(|x|x.parent),"max_zoom":self.config.map(|x|x.max),"ttl_seconds":self.config.map(|x|x.ttl.as_secs()),"hits":self.hits.load(Ordering::Relaxed),"loads_started":self.loads.load(Ordering::Relaxed),"complete_blocks":self.complete.load(Ordering::Relaxed),"fallbacks":self.fallback.load(Ordering::Relaxed),"prefetch_sources":self.prefetch.load(Ordering::Relaxed),"max_bytes_per_scope":MAX_BYTES,"max_entries_per_scope":MAX_ENTRIES})}
    fn join(&self,k:Key)->Arc<AsyncMutex<()>>{let mut map=self.inflight.lock().unwrap();map.retain(|_,v|v.strong_count()>0);if let Some(lock)=map.get(&k).and_then(Weak::upgrade){return lock;}let lock=Arc::new(AsyncMutex::new(()));map.insert(k,Arc::downgrade(&lock));lock}
    fn lookup(&self,k:Key)->Option<Arc<Vec<u8>>>{self.blocks.lock().unwrap().get_fresh(&k)}
    fn key(&self,app:&Shared,idx:usize,tile:Tile)->Option<Key>{let c=self.config?;if tile.z>c.max||app.layers[idx].dsn.is_none()||app.layers[idx].cfg.postgis_simplify_m.is_some(){return None;}Some(Key{source:app.source_groups[idx],parent:ancestor(tile,c.parent)?})}
    async fn obtain(&self,app:&Shared,idx:usize,key:Key)->Option<Arc<Vec<u8>>>{
        if let Some(b)=self.lookup(key){return Some(b);}let lock=self.join(key);let _guard=lock.lock().await;
        if let Some(b)=self.lookup(key){return Some(b);}
        let l=&app.layers[idx];let dsn=l.dsn.as_deref()?;
        self.loads.fetch_add(1,Ordering::Relaxed);
        let bbox=key.parent.lonlat_bounds(PADDING);
        let data=if let Some(binding)=&l.catalog_leaf{let relation=format!("{}.{}",binding.table.schema,binding.table.table);sources::postgis_parent_data(dsn,&relation,&binding.table.geometry_column,bbox,Some((&binding.table,binding.filter.as_ref()))).await}else{sources::postgis_parent_data(dsn,l.cfg.table.as_deref()?,l.cfg.geometry_column.as_deref()?,bbox,None).await};
        let block=Arc::new(build(data.ok()?)?);
        self.complete.fetch_add(1,Ordering::Relaxed);self.blocks.lock().unwrap().put(key,block.clone());Some(block)
    }
    pub(super) async fn fetch(&self,app:&Shared,idx:usize,tile:Tile,bbox:[f64;4],selection:Option<&sources::ZoomSelection>,fresh:bool)->Option<GeoJson>{
        let key=self.key(app,idx,tile)?;let coverage=key.parent.lonlat_bounds(PADDING);
        if fresh{let lock=self.join(key);let _guard=lock.lock().await;self.blocks.lock().unwrap().remove(&key);return None;}
        if !contains(coverage,bbox){self.fallback.fetch_add(1,Ordering::Relaxed);return None;}
        let result=if let Some(block)=self.obtain(app,idx,key).await{read(&block,bbox,coverage==bbox,selection)}else{None};
        if result.is_some(){self.hits.fetch_add(1,Ordering::Relaxed);}else{self.fallback.fetch_add(1,Ordering::Relaxed);}result
    }
    // Selected enabled project sources that are not visible at the parent zoom
    // are prepared without painting, bounded by eight unique queries per request.
    // Active sources load on demand. No detached tasks outlive admission.
    pub(super) async fn prefetch(&self,app:&Shared,tile:Tile){
        let Some(c)=self.config else{return};if tile.z!=c.parent||tile.is_metatile(){return;}
        let mut seen=HashSet::new();let mut attempted=0;
        for(idx,l)in app.layers.iter().enumerate(){
            if !l.cfg.visible||l.cfg.opacity<=0.||l.cfg.min_zoom<=tile.z&&l.cfg.max_zoom>=tile.z&&l.cfg.scale_range().includes(super::scale_visibility::xyz(tile.z)){continue;}
            if !(tile.z..=c.max).any(|z|z>=l.cfg.min_zoom&&z<=l.cfg.max_zoom&&l.cfg.scale_range().includes(super::scale_visibility::xyz(z))){continue;}
            let Some(key)=self.key(app,idx,tile)else{continue};if !seen.insert(key)||self.lookup(key).is_some(){continue;}
            if attempted>=8{break;}attempted+=1;
            let Ok(_permit)=app.permits.clone().acquire_owned().await else{break;};
            self.prefetch.fetch_add(1,Ordering::Relaxed);let _=self.obtain(app,idx,key).await;
        }
    }
}
