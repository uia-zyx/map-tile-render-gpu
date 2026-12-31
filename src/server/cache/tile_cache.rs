//! Bounded PNG cache. The entry and byte caps are both enforced. All project
//! snapshots share one budget, including evicted snapshots serving in-flight
//! requests. Cache accounting uses Vec allocation capacity (conservatively
//! counting aliased buffers per entry), not bytes owned by active responses/rendering.
use lru::LruCache;
use map_tile_render_gpu::tile::Tile;
use std::{
    hash::Hash,
    num::NonZeroUsize,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub(super) const MIB: usize = 1024 * 1024;
pub(super) const PROJECT_ENTRIES: usize = 128;
pub(super) const PROJECT_BYTES: usize = 16 * MIB;
pub(super) const ALL_PROJECT_BYTES: usize = 64 * MIB;
const TTL: Duration = Duration::from_secs(30);
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum Key {
    // Exact persistent scope + disk generation. Only used in process RAM,
    // never serialized as a disk file name. Explicit clear/forget rotates it.
    DiskResident { scope:String, generation:u64, key:Box<Key> },
    Layer(usize, Tile, bool),
    Oblique { version:u8, tile:Tile, layers:Vec<usize>, tilt:u8, azimuth:u16, night:bool, fallback:u16, render_stamp:[u8;32], source_stamp:Option<[u8;32]> },
    Composite {
        tile: Tile,
        gpu: bool,
        layers: Vec<usize>,
        priorities: Vec<i32>,
        buffer_bits: u64,
        source_stamp: Option<[u8;32]>,
    },
}

pub(super) struct CacheBudget {
    used: AtomicUsize,
    limit: usize,
}
impl CacheBudget {
    pub(super) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            used: AtomicUsize::new(0),
            limit,
        })
    }
    pub(super) fn limit(&self)->usize { self.limit }
    pub(super) fn used(&self)->usize { self.used.load(Ordering::Relaxed) }
    pub(super) fn reserve(&self, n: usize) -> bool {
        self.used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(n).filter(|sum| *sum <= self.limit)
            })
            .is_ok()
    }
    pub(super) fn release(&self, n: usize) {
        let old = self.used.fetch_sub(n, Ordering::Relaxed);
        debug_assert!(old >= n);
    }
}

pub(super) type TilePngCache = ByteCache<Key>;

/// Only an already validated durable source may have a residency deadline
/// independent of its original SQL timestamp. Ordinary PNG and mutable
/// source entries always evaluate freshness against the original timestamp.
#[derive(Clone, Copy)]
enum Expiry {
    Original,
    ResidentUntil(Instant),
}
impl Expiry {
    fn fresh(self,at:Instant,ttl:Duration)->bool{
        match self {Self::Original=>at.elapsed()<ttl,Self::ResidentUntil(expires)=>Instant::now()<expires}
    }
}
pub(super) struct ByteCache<K: Eq + Hash> {
    entries: LruCache<K, (Instant, Expiry, Arc<Vec<u8>>)>,
    bytes: usize,
    max_bytes: usize,
    global: Arc<CacheBudget>,
    ttl: Duration,
}
impl<K: Eq + Hash> ByteCache<K> {
    pub(super) fn new(entries: usize, max_bytes: usize, global: Arc<CacheBudget>) -> Self {
        Self::with_ttl(entries, max_bytes, global, TTL)
    }
    pub(super) fn with_ttl(
        entries: usize,
        max_bytes: usize,
        global: Arc<CacheBudget>,
        ttl: Duration,
    ) -> Self {
        Self {
            entries: LruCache::new(NonZeroUsize::new(entries).expect("positive cache slots")),
            bytes: 0,
            max_bytes,
            global,
            ttl,
        }
    }
    fn remove_bytes(&mut self, n: usize) {
        self.bytes -= n;
        self.global.release(n);
    }
    fn evict_lru(&mut self) -> bool {
        if let Some((_, (_, _, data))) = self.entries.pop_lru() {
            self.remove_bytes(data.capacity());
            true
        } else {
            false
        }
    }
    pub(super) fn get_fresh(&mut self, key: &K) -> Option<Arc<Vec<u8>>> {
        self.get_fresh_timed(key).map(|(data,_)|data)
    }
    pub(super) fn get_fresh_timed(&mut self,key:&K)->Option<(Arc<Vec<u8>>,Instant)> {
        self.get_fresh_diagnostic(key).0
    }
    pub(super) fn get_fresh_diagnostic(&mut self,key:&K)->(Option<(Arc<Vec<u8>>,Instant)>,&'static str) {
        let Some((at,expires,data))=self.entries.get(key) else{return (None,"missing")};
        if expires.fresh(*at,self.ttl){return (Some((data.clone(),*at)),"hit");}
        let (_, _, expired) = self.entries.pop(key).expect("entry exists");
        self.remove_bytes(expired.capacity());
        (None,"expired")
    }
    pub(super) fn remove(&mut self,key:&K){if let Some((_,_,data))=self.entries.pop(key){self.remove_bytes(data.capacity());}}
    pub(super) fn ttl(&self)->Duration{self.ttl}
    pub(super) fn bytes(&self)->usize { self.bytes }
    pub(super) fn max_bytes(&self)->usize { self.max_bytes }
    pub(super) fn len(&self)->usize { self.entries.len() }
    pub(super) fn remove_where(&mut self, predicate: impl Fn(&K)->bool)->usize where K:Clone {
        let keys:Vec<K>=self.entries.iter().filter(|(k,_)|predicate(k)).map(|(k,_)|k.clone()).collect();
        let count=keys.len();
        for key in keys {self.remove(&key);}
        count
    }
    /// Enforce a second quota for one source without evicting other sources
    /// solely to satisfy that source's smaller limit.
    pub(super) fn put_scoped(&mut self,key:K,data:Arc<Vec<u8>>,limit:usize,predicate:impl Fn(&K)->bool) where K:Clone {
        self.put_scoped_at(key,data,limit,predicate,Instant::now())
    }
    pub(super) fn put_scoped_at(&mut self,key:K,data:Arc<Vec<u8>>,limit:usize,predicate:impl Fn(&K)->bool,at:Instant) where K:Clone {
        let _=self.put_scoped_diagnostic(key,data,limit,predicate,at);
    }
    pub(super) fn put_scoped_diagnostic(&mut self,key:K,data:Arc<Vec<u8>>,limit:usize,predicate:impl Fn(&K)->bool,at:Instant)->&'static str where K:Clone {
        self.put_scoped_until(key,data,limit,predicate,at,Expiry::Original)
    }
    /// Durable managed bytes retain the original SQL timestamp, but can be
    /// promoted into RAM for a new short residency. Never extend finite source
    /// freshness or the shared RAM byte/entry quota.
    pub(super) fn put_scoped_resident_at(&mut self,key:K,data:Arc<Vec<u8>>,limit:usize,predicate:impl Fn(&K)->bool,at:Instant,source_ttl:Duration)->&'static str where K:Clone {
        let Some(hot)=Instant::now().checked_add(self.ttl)else{return "expired";};
        let expires=if source_ttl==Duration::MAX{hot}else{
            let Some(source)=at.checked_add(source_ttl)else{return "expired";};
            source.min(hot)
        };
        self.put_scoped_until(key,data,limit,predicate,at,Expiry::ResidentUntil(expires))
    }
    fn put_scoped_until(&mut self,key:K,data:Arc<Vec<u8>>,limit:usize,predicate:impl Fn(&K)->bool,at:Instant,expires:Expiry)->&'static str where K:Clone {
        if !expires.fresh(at,self.ttl){return "expired";}
        self.remove(&key);
        let n=data.capacity();
        if self.ttl.is_zero()||n>limit{return "source_quota";}
        let mut group_bytes=self.entries.iter().filter(|(k,_)|predicate(k)).map(|(_,(_,_,v))|v.capacity()).sum::<usize>();
        while group_bytes>limit-n {
            let oldest=self.entries.iter().filter(|(k,_)|predicate(k)).last().map(|(k,(_,_,v))|(k.clone(),v.capacity()));
            let Some((old,size))=oldest else{return "source_quota"};
            self.remove(&old);group_bytes-=size;
        }
        self.put_until(key,data,at,expires)
    }
    /// Short process residency for already verified persistent data. Never
    /// re-age the source: the deadline is capped by its original disk age.
    pub(super) fn put_resident_at(&mut self,key:K,data:Arc<Vec<u8>>,at:Instant,source_ttl:Duration)->&'static str {
        let Some(hot)=Instant::now().checked_add(self.ttl)else{return "expired";};
        let Some(source)=at.checked_add(source_ttl)else{return "expired";};
        self.put_until(key,data,at,Expiry::ResidentUntil(source.min(hot)))
    }
    pub(super) fn put(&mut self, key: K, data: Arc<Vec<u8>>) {
        self.put_at(key,data,Instant::now());
    }
    pub(super) fn put_at(&mut self, key:K,data:Arc<Vec<u8>>,at:Instant){
        let _=self.put_at_diagnostic(key,data,at);
    }
    pub(super) fn put_at_diagnostic(&mut self,key:K,data:Arc<Vec<u8>>,at:Instant)->&'static str {
        self.put_until(key,data,at,Expiry::Original)
    }
    fn put_until(&mut self,key:K,data:Arc<Vec<u8>>,at:Instant,expires:Expiry)->&'static str {
        if !expires.fresh(at,self.ttl){return "expired";}
        if let Some((_, _, old)) = self.entries.pop(&key) {
            self.remove_bytes(old.capacity());
        }
        let n = data.capacity();
        if n > self.max_bytes || n > self.global.limit {return "entry_too_large";}
        while self.entries.len() >= self.entries.cap().get() || self.bytes > self.max_bytes - n {
            if !self.evict_lru() {return "scope_quota";}
        }
        // Never evict a different project's data to admit this entry. Under
        // global pressure, release only our oldest entries, or skip caching.
        while !self.global.reserve(n) {
            if !self.evict_lru() {return "global_quota";}
        }
        self.bytes += n;
        let evicted = self.entries.put(key, (at, expires, data));
        debug_assert!(evicted.is_none());
        "stored"
    }
}
impl<K: Eq + Hash> Drop for ByteCache<K> {
    fn drop(&mut self) {
        self.global.release(self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn k(id: usize) -> Key {
        Key::Layer(id, Tile::new(4, 0, 0).unwrap(), false)
    }
    fn data(n: usize) -> Arc<Vec<u8>> {
        Arc::new(vec![1; n])
    }

    #[test]
    fn durable_disk_promotion_preserves_source_age_and_finite_expiry(){
        let global=CacheBudget::new(128);let mut cache=ByteCache::with_ttl(8,128,global,Duration::from_secs(2));
        let old=Instant::now()-Duration::from_secs(60);
        assert_eq!(cache.put_scoped_resident_at(k(1),data(32),64,|_|true,old,Duration::MAX),"stored");
        assert_eq!(cache.get_fresh_timed(&k(1)).unwrap().1,old);
        assert_eq!(cache.put_scoped_resident_at(k(2),data(32),64,|_|true,old,Duration::from_secs(30)),"expired");
        assert!(cache.get_fresh(&k(2)).is_none());
    }
    #[test]
    fn finite_disk_residency_is_capped_by_original_source_deadline(){
        let global=CacheBudget::new(128);
        let mut cache=ByteCache::with_ttl(8,128,global.clone(),Duration::from_secs(30));
        let at=Instant::now()-Duration::from_secs(40);
        let ttl=Duration::from_secs(45);
        assert_eq!(cache.put_scoped_resident_at(k(1),data(32),64,|_|true,at,ttl),"stored");
        let entry=cache.entries.get(&k(1)).unwrap();
        assert_eq!(entry.0,at);
        assert!(matches!(entry.1,Expiry::ResidentUntil(deadline) if deadline==at+ttl));
        assert_eq!(cache.get_fresh_timed(&k(1)).unwrap().1,at);
        // Explicit residency deadline has no sliding renewal on hit.
        cache.entries.get_mut(&k(1)).unwrap().1=Expiry::ResidentUntil(Instant::now()-Duration::from_secs(1));
        assert!(cache.get_fresh(&k(1)).is_none());
        assert_eq!(global.used(),0);
    }
    #[test]
    fn exact_cache_removal_releases_only_that_entry(){
        let global=CacheBudget::new(128);let mut cache=TilePngCache::new(8,128,global.clone());cache.put(k(1),data(32));cache.put(k(2),data(24));cache.remove(&k(1));assert!(cache.get_fresh(&k(1)).is_none());assert_eq!(cache.get_fresh(&k(2)).unwrap().len(),24);assert_eq!(global.used.load(Ordering::Relaxed),24);
    }
    #[test]
    fn generic_source_bytes_ttl_and_disabled_cache_are_bounded() {
        let global = CacheBudget::new(128);
        let mut disabled = ByteCache::<usize>::with_ttl(2, 64, global.clone(), Duration::ZERO);
        disabled.put(1, data(32));
        assert!(disabled.get_fresh(&1).is_none());
        assert_eq!(global.used.load(Ordering::Relaxed), 0);
        let mut short =
            ByteCache::<usize>::with_ttl(2, 64, global.clone(), Duration::from_millis(5));
        short.put(1, data(32));
        std::thread::sleep(Duration::from_millis(25));
        assert!(short.get_fresh(&1).is_none());
        assert_eq!(global.used.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn composite_saved_key_cannot_alias_order_scope_or_expired_entries() {
        let global = CacheBudget::new(1024);
        let mut a = TilePngCache::new(8, 128, global.clone());
        let mut b = TilePngCache::new(8, 128, global.clone());
        let make = |layers: Vec<usize>, priorities: Vec<i32>, buffer: f64, gpu: bool| {
            Key::Composite {
                tile: Tile::new(4, 1, 2).unwrap(),
                gpu,
                layers,
                priorities,
                buffer_bits: buffer.to_bits(),
                source_stamp: None,
            }
        };
        let key = make(vec![1, 2], vec![0, 10], 4., false);
        a.put(key.clone(), data(32));
        assert!(a.get_fresh(&key).is_some());
        assert!(b.get_fresh(&key).is_none());
        for distinct in [
            make(vec![2, 1], vec![10, 0], 4., false),
            make(vec![1, 2], vec![0, 11], 4., false),
            make(vec![1, 2], vec![0, 10], 4.5, false),
            make(vec![1, 2], vec![0, 10], 4., true),
        ] {
            assert!(a.get_fresh(&distinct).is_none());
        }
        // Advance the stored insertion timestamp deterministically. Reading
        // a hit cannot prolong the existing 30-second freshness lifetime.
        a.entries.get_mut(&key).unwrap().0 = Instant::now() - TTL;
        assert!(a.get_fresh(&key).is_none());
        assert_eq!(global.used.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn full_wms_budget_fits_and_eviction_is_lru() {
        let global = CacheBudget::new(ALL_PROJECT_BYTES);
        let mut c = TilePngCache::new(PROJECT_ENTRIES, PROJECT_BYTES, global.clone());
        for i in 0..128 {
            c.put(k(i), data(1024));
        }
        for i in 0..128 {
            assert!(c.get_fresh(&k(i)).is_some());
        }
        c.get_fresh(&k(0));
        c.put(k(128), data(1024));
        assert!(c.get_fresh(&k(0)).is_some());
        assert!(c.get_fresh(&k(1)).is_none());
        assert_eq!(global.used.load(Ordering::Relaxed), 128 * 1024);
    }

    #[test]
    fn byte_limit_replace_expire_and_drop() {
        let global = CacheBudget::new(10);
        let mut c = TilePngCache::new(8, 8, global.clone());
        c.put(k(0), data(5));
        c.put(k(0), data(3));
        assert_eq!(c.bytes, 3);
        c.put(k(1), data(6));
        assert!(c.get_fresh(&k(0)).is_none());
        assert_eq!(c.bytes, 6);
        c.put(k(2), data(9));
        assert!(c.get_fresh(&k(2)).is_none());
        // Actual allocation, not only the compressed logical length, counts.
        let mut oversized = Vec::with_capacity(9);
        oversized.push(1);
        c.put(k(2), Arc::new(oversized));
        assert!(c.get_fresh(&k(2)).is_none());
        assert_eq!(global.used.load(Ordering::Relaxed), 6);
        c.entries.get_mut(&k(1)).unwrap().0 = Instant::now() - TTL;
        assert!(c.get_fresh(&k(1)).is_none());
        assert_eq!(global.used.load(Ordering::Relaxed), 0);
        c.put(k(3), data(8));
        drop(c);
        assert_eq!(global.used.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn concurrent_project_snapshots_cannot_exceed_the_global_budget() {
        let global = CacheBudget::new(16 * 1024);
        std::thread::scope(|scope| {
            for project in 0..8 {
                let global = global.clone();
                scope.spawn(move || {
                    let mut c = TilePngCache::new(128, 4096, global.clone());
                    for id in 0..512 {
                        c.put(k(id % 129), Arc::new(vec![project; 64 + id % 128]));
                        assert!(c.bytes <= 4096);
                        assert!(global.used.load(Ordering::Relaxed) <= global.limit);
                        if let Some(data) = c.get_fresh(&k(id % 129)) {
                            assert!(data.iter().all(|v| *v == project));
                        }
                    }
                });
            }
        });
        assert_eq!(global.used.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn shared_budget_counts_overlapping_snapshots_without_cross_scope_eviction() {
        let global = CacheBudget::new(12);
        let mut a = TilePngCache::new(128, 8, global.clone());
        let mut b = TilePngCache::new(128, 8, global.clone());
        a.put(k(0), data(8));
        b.put(k(0), data(4));
        b.put(k(1), data(8));
        assert!(b.get_fresh(&k(1)).is_none());
        assert_eq!(a.get_fresh(&k(0)).unwrap().len(), 8);
        assert_eq!(global.used.load(Ordering::Relaxed), 8);
        drop(a);
        b.put(k(1), data(8));
        assert!(b.get_fresh(&k(1)).is_some());
        assert_eq!(global.used.load(Ordering::Relaxed), 8);
    }
}
