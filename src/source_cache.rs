//! Short-lived cache of validated PostGIS query bytes. Private to one immutable
//! active project snapshot. Never used by metadata, preview or AI database APIs.
use super::{bad, fail, sources, tile_cache, ApiResult, Layer, Shared};
use map_tile_render_gpu::{geometry::FeatureZoom, spatial_mask::MaskFilter};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;

const SOURCE_CAP: usize = 128;
const SOURCE_BYTES: usize = 8 * tile_cache::MIB;
pub(super) const ALL_SOURCE_BYTES: usize = 32 * tile_cache::MIB;

#[derive(Clone, PartialEq, Eq, Hash)]
struct QueryKey {
    identity: usize,
    bounds: [u64; 4],
    // Exactly the effective attribute predicate, including its field/path.
    // Identical predicates at different zooms may safely share source bytes.
    selection: Option<sources::ZoomSelection>,
    simplification: Option<u64>,
    mask_filter: Option<MaskFilter>,
}

fn same_source(a: &Layer, b: &Layer) -> bool {
    if a.dsn.is_none() || a.dsn != b.dsn || a.cfg.postgis_simplify_m != b.cfg.postgis_simplify_m {
        return false;
    }
    match (&a.catalog_leaf, &b.catalog_leaf) {
        (Some(a), Some(b)) => {
            a.source_id() == b.source_id() && a.table == b.table && a.filter == b.filter
        }
        (None, None) => {
            a.cfg.table == b.cfg.table && a.cfg.geometry_column == b.cfg.geometry_column
        }
        _ => false,
    }
}
pub(super) fn source_groups(layers: &[Layer]) -> Vec<usize> {
    layers
        .iter()
        .enumerate()
        .map(|(i, l)| {
            layers[..i]
                .iter()
                .position(|candidate| same_source(l, candidate))
                .unwrap_or(i)
        })
        .collect()
}

pub(super) fn configured_ttl() -> anyhow::Result<Duration> {
    let secs = match std::env::var("MAP_POSTGIS_QUERY_CACHE_TTL_SECS") {
        Ok(v) => v
            .parse::<u64>()
            .map_err(|_| anyhow::anyhow!("invalid MAP_POSTGIS_QUERY_CACHE_TTL_SECS (0..30)"))?,
        Err(std::env::VarError::NotPresent) => 10,
        Err(_) => anyhow::bail!("invalid MAP_POSTGIS_QUERY_CACHE_TTL_SECS (0..30)"),
    };
    anyhow::ensure!(secs <= 30, "MAP_POSTGIS_QUERY_CACHE_TTL_SECS must be 0..30");
    Ok(Duration::from_secs(secs))
}

pub(super) struct SourceCache {
    ttl: Duration,
    entries: Mutex<tile_cache::ByteCache<QueryKey>>,
    inflight: Mutex<HashMap<QueryKey, Weak<AsyncMutex<()>>>>,
    hits: AtomicU64,
    queries: AtomicU64,
    completed: AtomicU64,
    failures: AtomicU64,
}
impl SourceCache {
    pub(super) fn new(ttl: Duration, budget: Arc<tile_cache::CacheBudget>) -> Self {
        Self {
            ttl,
            entries: Mutex::new(tile_cache::ByteCache::with_ttl(
                SOURCE_CAP,
                SOURCE_BYTES,
                budget,
                ttl,
            )),
            inflight: Mutex::new(HashMap::new()),
            hits: AtomicU64::new(0),
            queries: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            failures: AtomicU64::new(0),
        }
    }
    pub(super) fn ttl(&self) -> Duration {
        self.ttl
    }
    fn lookup(&self, key: &QueryKey) -> Option<Arc<Vec<u8>>> {
        self.entries.lock().unwrap().get_fresh(key)
    }
    fn join(&self, key: &QueryKey) -> Arc<AsyncMutex<()>> {
        let mut map = self.inflight.lock().unwrap();
        map.retain(|_, v| v.strong_count() > 0);
        if let Some(lock) = map.get(key).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(AsyncMutex::new(()));
        map.insert(key.clone(), Arc::downgrade(&lock));
        lock
    }
    pub(super) fn stats(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": !self.ttl.is_zero(), "ttl_seconds": self.ttl.as_secs(),
            "hits": self.hits.load(Ordering::Relaxed),
            "queries_started": self.queries.load(Ordering::Relaxed),
            "queries_completed": self.completed.load(Ordering::Relaxed),
            "query_failures": self.failures.load(Ordering::Relaxed),
            "max_entries_per_scope": SOURCE_CAP,
            "max_bytes_per_scope": SOURCE_BYTES,
            "max_bytes_all_scopes": ALL_SOURCE_BYTES
        })
    }
}

/// All render paths have an owned render permit before entering this method.
/// Same-source duplicate misses serialize behind a bounded set of weak locks;
/// no cache lock is held during I/O or parsing. Failed/cancelled requests are
/// never inserted. Bypassed mode uses no sharing or storage.
pub(super) async fn fetch(
    app: &Shared,
    idx: usize,
    bbox: [f64; 4],
    zoom: Option<(&FeatureZoom, u8)>,
    mask_filter: Option<&MaskFilter>,
) -> ApiResult<geojson::GeoJson> {
    let l = &app.layers[idx];
    let dsn = l
        .dsn
        .as_deref()
        .ok_or_else(|| bad("missing vector source"))?;
    let cache = &app.source_cache;
    let key = QueryKey {
        identity: app.source_groups[idx],
        bounds: bbox.map(f64::to_bits),
        selection: sources::zoom_selection(zoom),
        simplification: l.cfg.postgis_simplify_m.map(f64::to_bits),
        // Currently applied after decoding; retain as conservative cache identity.
        mask_filter: mask_filter.cloned(),
    };
    if !cache.ttl.is_zero() {
        if let Some(bytes) = cache.lookup(&key) {
            cache.hits.fetch_add(1, Ordering::Relaxed);
            return sources::parse_postgis_tile(&bytes).map_err(fail);
        }
    }
    let lock = (!cache.ttl.is_zero()).then(|| cache.join(&key));
    let _guard = match &lock {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };
    if lock.is_some() {
        if let Some(bytes) = cache.lookup(&key) {
            cache.hits.fetch_add(1, Ordering::Relaxed);
            return sources::parse_postgis_tile(&bytes).map_err(fail);
        }
    }
    cache.queries.fetch_add(1, Ordering::Relaxed);
    let response = if let Some(binding) = &l.catalog_leaf {
        sources::postgis_geojson_filtered_zoom_simplified_data(
            dsn,
            &binding.table,
            bbox,
            binding.filter.as_ref(),
            zoom,
            l.cfg.postgis_simplify_m,
        )
        .await
    } else {
        sources::postgis_geojson_zoom_data(
            dsn,
            l.cfg
                .table
                .as_deref()
                .ok_or_else(|| bad("missing vector table"))?,
            l.cfg
                .geometry_column
                .as_deref()
                .ok_or_else(|| bad("missing vector geometry column"))?,
            bbox,
            zoom,
        )
        .await
    };
    let data = response.map_err(|e| {
        cache.failures.fetch_add(1, Ordering::Relaxed);
        fail(anyhow::anyhow!("PostGIS layer {}: {}", l.cfg.id, e))
    })?;
    cache.completed.fetch_add(1, Ordering::Relaxed);
    if lock.is_some() {
        cache.entries.lock().unwrap().put(key, Arc::new(data.bytes));
    }
    Ok(data.geojson)
}

#[cfg(test)]
mod tests {
    use super::*;
    use map_tile_render_gpu::spatial_mask::MaskOperator;

    #[test]
    fn exact_key_separates_bounds_selection_and_mask_and_joins_same_flight() {
        let cache = SourceCache::new(Duration::from_secs(10), tile_cache::CacheBudget::new(1024));
        let base = QueryKey {
            identity: 0,
            bounds: [1, 2, 3, 4],
            selection: Some(sources::ZoomSelection {field:"category".into(), default:true, exceptions:vec!["forest".into()]}),
            simplification: None,
            mask_filter: None,
        };
        let same = base.clone();
        let a = cache.join(&base);
        let b = cache.join(&same);
        assert!(Arc::ptr_eq(&a, &b));
        for other in [
            QueryKey {
                identity: 1,
                ..base.clone()
            },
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
