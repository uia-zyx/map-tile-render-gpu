//! Immutable preprocessed scenes derived only from an already-authorized,
//! exact query-cache payload. A weak identity token cannot extend source data
//! lifetime or survive replacement as a cache hit (no pointer ABA). Source
//! TTL, fresh requests and project snapshot isolation remain authoritative.
use super::tile_cache::CacheBudget;
use geojson::GeoJson;
use map_tile_render_gpu::{geometry::Scene,sources};
use lru::LruCache;
use std::{num::NonZeroUsize,sync::{Arc,Weak,Mutex,atomic::{AtomicU64,Ordering::Relaxed}},time::{Instant,Duration}};

pub(super) struct FetchedVector {
    json: Option<GeoJson>,
    raw: Option<Raw>,
    reservation:Option<Arc<sources::LargeTileBudget>>,
    shared_scene:Option<Arc<Scene>>,shared_json:Option<Arc<GeoJson>>,
}
#[derive(Clone,Debug,Eq,PartialEq,Hash)]
struct Identity { pointer:usize, context:Option<ParentSelection> }
#[derive(Clone,Debug,Eq,PartialEq,Hash)]
struct ParentSelection { bbox:[u64;4], zoom:Option<sources::ZoomSelection> }
struct Raw { bytes:Arc<Vec<u8>>, at:Instant, source:[u8;32], generation:u64, context:Option<ParentSelection> }
impl FetchedVector {
    pub(super) fn plain(json:GeoJson)->Self{Self{json:Some(json),raw:None,reservation:None,shared_scene:None,shared_json:None}}
    pub(super) fn exact(json:Option<GeoJson>,bytes:Arc<Vec<u8>>,at:Instant,source:[u8;32],generation:u64)->Self{Self{json,raw:Some(Raw{bytes,at,source,generation,context:None}),reservation:None,shared_scene:None,shared_json:None}}
    /// Parent membership and native topology have already been checked on
    /// every request. Exact immutable block plus exact child selection avoids
    /// rebuilding the scene; parent data age stays owned by ParentCache.
    pub(super) fn parent(json:GeoJson,bytes:Arc<Vec<u8>>,bbox:[f64;4],zoom:Option<sources::ZoomSelection>,source:[u8;32],generation:u64)->Self{Self{json:Some(json),raw:Some(Raw{bytes,at:Instant::now(),source,generation,context:Some(ParentSelection{bbox:bbox.map(f64::to_bits),zoom})}),reservation:None,shared_scene:None,shared_json:None}}
    pub(super) fn reserved(json:GeoJson,reservation:Arc<sources::LargeTileBudget>)->Self{Self{json:Some(json),raw:None,reservation:Some(reservation),shared_scene:None,shared_json:None}}
    pub(super) fn prepared(scene:Arc<Scene>,json:Arc<GeoJson>)->Self{Self{json:None,raw:None,reservation:None,shared_scene:Some(scene),shared_json:Some(json)}}
    pub(super) fn into_json(self)->anyhow::Result<GeoJson>{
        anyhow::ensure!(self.reservation.is_none(),"large render payload requires native scene");
        if let Some(json)=self.shared_json{return Ok((*json).clone());}
        match self.json{Some(j)=>Ok(j),None=>sources::parse_postgis_tile(&self.raw.expect("exact payload").bytes)}
    }
    fn into_scene(mut self)->anyhow::Result<Scene>{
        let reservation=self.reservation.take();
        Scene::new_reserved(self.into_json()?,reservation)
    }
}
struct Entry { raw:Weak<Vec<u8>>, at:Instant, source:[u8;32], scene:Arc<Scene>, size:usize }
struct Entries { entries:LruCache<Identity,Entry>, bytes:usize, generation:u64 }
pub(super) struct SceneCache {
    entries:Mutex<Entries>, budget:Arc<CacheBudget>, max_bytes:usize, ttl:Duration,
    hits:AtomicU64, misses:AtomicU64, admitted:AtomicU64, skipped:AtomicU64, evictions:AtomicU64,
}
impl SceneCache {
    pub(super) fn new(budget:Arc<CacheBudget>,max_bytes:usize,ttl:Duration)->Self{Self{entries:Mutex::new(Entries{entries:LruCache::new(NonZeroUsize::new(64).unwrap()),bytes:0,generation:0}),budget,max_bytes,ttl,hits:0.into(),misses:0.into(),admitted:0.into(),skipped:0.into(),evictions:0.into()}}
    fn remove(&self,entries:&mut Entries,key:&Identity){if let Some(e)=entries.entries.pop(key){entries.bytes-=e.size;self.budget.release(e.size);self.evictions.fetch_add(1,Relaxed);}}
    fn prune(&self,entries:&mut Entries){let dead:Vec<_>=entries.entries.iter().filter(|(_,e)|e.raw.strong_count()==0||e.at.elapsed()>=self.ttl).map(|(k,_)|k.clone()).collect();for k in dead{self.remove(entries,&k);}}
    pub(super) fn invalidate(&self,source:[u8;32],generation:u64){let mut e=self.entries.lock().unwrap();e.generation=generation;let keys:Vec<_>=e.entries.iter().filter(|(_,v)|v.source==source).map(|(k,_)|k.clone()).collect();for k in keys{self.remove(&mut e,&k);}}
    /// Call in an owned blocking permit. No lock is held during parsing or
    /// triangulation. Duplicate concurrent builds are harmless and bounded by
    /// the request admission semaphore; only one scene is retained per payload.
    pub(super) fn prepare(&self,mut payload:FetchedVector,allow:bool)->anyhow::Result<(Arc<Scene>,&'static str)>{
        if let Some(scene)=payload.shared_scene.take(){return Ok((scene,"tegola_parent_scene"));}
        let raw=payload.raw.take();
        if !allow||self.max_bytes==0||self.ttl.is_zero()||raw.is_none(){
            payload.raw=raw;return Ok((Arc::new(payload.into_scene()?),"bypass"));
        }
        let raw=raw.unwrap();let key=Identity{pointer:Arc::as_ptr(&raw.bytes) as usize,context:raw.context.clone()};
        let token=Arc::downgrade(&raw.bytes);
        {
            let mut e=self.entries.lock().unwrap();self.prune(&mut e);
            let generation=e.generation;
            if let Some(old)=e.entries.get(&key){if generation==raw.generation&&Weak::ptr_eq(&old.raw,&token)&&old.source==raw.source&&raw.at.elapsed()<self.ttl{self.hits.fetch_add(1,Relaxed);return Ok((old.scene.clone(),"hit"));}}
        }
        self.misses.fetch_add(1,Relaxed);
        let json=match payload.json.take(){Some(j)=>j,None=>sources::parse_postgis_tile(&raw.bytes)?};
        let scene=Arc::new(Scene::new(json)?);
        if Arc::strong_count(&raw.bytes)<2{self.skipped.fetch_add(1,Relaxed);return Ok((scene,"miss"));}
        let size=scene.cache_allocation_upper_bound().saturating_add(1024).saturating_add(raw.context.as_ref().and_then(|c|c.zoom.as_ref()).map_or(0,|z|z.field.capacity()+z.exceptions.iter().map(|s|s.capacity()+64).sum::<usize>()));
        let mut e=self.entries.lock().unwrap();self.prune(&mut e);
        // If the exact source payload could not be cached, this derived scene
        // must not consume retention quota or be independently retrievable.
        if size>self.max_bytes||raw.at.elapsed()>=self.ttl||raw.generation!=e.generation||Arc::strong_count(&raw.bytes)<2{self.skipped.fetch_add(1,Relaxed);return Ok((scene,"miss"));}
        if let Some(prior)=e.entries.get(&key){if Weak::ptr_eq(&prior.raw,&token){return Ok((scene,"miss"));}}
        self.remove(&mut e,&key);
        loop{
            if e.entries.len()<e.entries.cap().get()&&e.bytes<=self.max_bytes-size&&self.budget.reserve(size){break;}
            let Some(old)=e.entries.peek_lru().map(|(k,_)|k.clone())else{self.skipped.fetch_add(1,Relaxed);return Ok((scene,"miss"));};self.remove(&mut e,&old);
        }
        e.entries.put(key,Entry{raw:token,at:raw.at,source:raw.source,scene:scene.clone(),size});e.bytes+=size;self.admitted.fetch_add(1,Relaxed);
        Ok((scene,"miss"))
    }
    pub(super) fn stats(&self)->serde_json::Value {let mut e=self.entries.lock().unwrap();self.prune(&mut e);serde_json::json!({"enabled":self.max_bytes>0&&!self.ttl.is_zero(),"entries":e.entries.len(),"accounted_bytes":e.bytes,"max_bytes_per_scope":self.max_bytes,"shared_source_budget_bytes":self.budget.limit(),"hits":self.hits.load(Relaxed),"misses":self.misses.load(Relaxed),"admitted":self.admitted.load(Relaxed),"skipped":self.skipped.load(Relaxed),"evictions":self.evictions.load(Relaxed)})}
}
impl Drop for SceneCache{fn drop(&mut self){let e=self.entries.get_mut().unwrap();self.budget.release(e.bytes);}}

#[cfg(test)]
mod tests {
    use super::*;
    fn point(x:f64)->Arc<Vec<u8>>{Arc::new(format!(r#"{{"type":"FeatureCollection","features":[{{"type":"Feature","properties":{{"kind":"a"}},"geometry":{{"type":"Point","coordinates":[{x},0]}}}}]}}"#).into_bytes())}
    fn exact(raw:&Arc<Vec<u8>>,generation:u64)->FetchedVector{FetchedVector::exact(None,raw.clone(),Instant::now(),[1;32],generation)}
    #[test]
    fn identity_revision_fresh_and_quota(){
        let budget=CacheBudget::new(1<<20);let raw=point(0.);let cache=SceneCache::new(budget.clone(),1<<19,Duration::from_secs(30));
        let (a,status)=cache.prepare(exact(&raw,0),true).unwrap();assert_eq!(status,"miss");
        let (b,status)=cache.prepare(exact(&raw,0),true).unwrap();assert_eq!(status,"hit");assert!(Arc::ptr_eq(&a,&b));
        let (fresh,status)=cache.prepare(exact(&raw,0),false).unwrap();assert_eq!(status,"bypass");assert!(!Arc::ptr_eq(&a,&fresh));
        // Even equal bytes in a newly authorized result are not an identity hit.
        let changed=point(1.);let (c,status)=cache.prepare(exact(&changed,0),true).unwrap();assert_eq!(status,"miss");assert!(!Arc::ptr_eq(&a,&c));
        assert_eq!(cache.stats()["entries"],2);assert!(budget.used()>0);
        cache.invalidate([1;32],1);assert_eq!(budget.used(),0);assert_eq!(cache.stats()["entries"],0);
        // In-flight old generation cannot re-admit; new version can.
        cache.prepare(exact(&raw,0),true).unwrap();assert_eq!(cache.stats()["entries"],0);
        cache.prepare(exact(&raw,1),true).unwrap();assert_eq!(cache.stats()["entries"],1);
        drop(raw);assert_eq!(cache.stats()["entries"],0);assert_eq!(budget.used(),0);
        let tiny=SceneCache::new(budget.clone(),100,Duration::from_secs(30));tiny.prepare(exact(&changed,0),true).unwrap();assert_eq!(tiny.stats()["entries"],0);assert_eq!(budget.used(),0);
    }
    #[test]
    fn parent_child_context_and_expiration(){
        let budget=CacheBudget::new(1<<20);let block=Arc::new(vec![42;128]);let raw=point(0.);
        let cache=SceneCache::new(budget.clone(),1<<19,Duration::from_millis(25));
        let p=|bbox,zoom|FetchedVector::parent(sources::parse_postgis_tile(&raw).unwrap(),block.clone(),bbox,zoom,[2;32],0);
        let a=[0.,0.,1.,1.];let b=[0.,0.,2.,2.];let selection=Some(sources::ZoomSelection{field:"kind".into(),default:true,exceptions:vec!["b".into()]});
        let (s,_)=cache.prepare(p(a,None),true).unwrap();let (same,hit)=cache.prepare(p(a,None),true).unwrap();assert_eq!(hit,"hit");assert!(Arc::ptr_eq(&same,&s));
        assert_eq!(cache.prepare(p(b,None),true).unwrap().1,"miss");assert_eq!(cache.prepare(p(a,selection),true).unwrap().1,"miss");
        std::thread::sleep(Duration::from_millis(35));assert_eq!(cache.stats()["entries"],0);assert_eq!(budget.used(),0);
    }
    #[test]
    fn scope_isolated_and_lru(){
        let budget=CacheBudget::new(1<<20);let raw=point(0.);let other=point(1.);let third=point(2.);
        let first=SceneCache::new(budget.clone(),1<<19,Duration::from_secs(30));first.prepare(exact(&raw,0),true).unwrap();let one=budget.used();
        let tiny=SceneCache::new(budget.clone(),one+128,Duration::from_secs(30));assert_eq!(tiny.prepare(exact(&raw,0),true).unwrap().1,"miss");
        tiny.prepare(exact(&other,0),true).unwrap();assert_eq!(tiny.stats()["entries"],1);assert_eq!(tiny.prepare(exact(&third,0),true).unwrap().1,"miss");assert_eq!(tiny.stats()["entries"],1);
        assert_eq!(first.prepare(exact(&raw,0),true).unwrap().1,"hit");drop(tiny);assert_eq!(budget.used(),one);drop(first);assert_eq!(budget.used(),0);
    }
}
