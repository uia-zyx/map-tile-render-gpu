//! Process-wide bounded admission for rendering HTTP requests. Separate bounded
//! FIFO queues, one bulk slot and an interactive burst cap; no render recursion.
use axum::{
    body::{Body, Bytes},
    extract::{MatchedPath, Query, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class { Interactive, Bulk }
impl Class {
    fn name(self) -> &'static str { match self { Self::Interactive => "interactive", Self::Bulk => "bulk" } }
}
#[derive(Clone, Copy, Debug)]
struct Config { active: usize, queued: usize, wait: Duration, burst: usize, source_fanout: Option<usize> }
impl Default for Config {
    fn default() -> Self {
        Self { active: 2, queued: 32, wait: Duration::from_secs(5), burst: 4, source_fanout: None }
    }
}
impl Config {
    fn from_env() -> anyhow::Result<Self> {
        fn bounded(name: &str, default: usize, min: usize, max: usize) -> anyhow::Result<usize> {
            match std::env::var(name) {
                Ok(value) => value.parse::<usize>().ok().filter(|n| (min..=max).contains(n))
                    .ok_or_else(|| anyhow::anyhow!("{name} must be an integer in {min}..={max}")),
                Err(std::env::VarError::NotPresent) => Ok(default),
                Err(_) => anyhow::bail!("invalid {name}"),
            }
        }
        Ok(Self {
            active: bounded("MAP_RENDER_MAX_ACTIVE", 2, 1, 4)?,
            queued: bounded("MAP_RENDER_MAX_QUEUED", 32, 2, 128)?,
            wait: Duration::from_millis(bounded("MAP_RENDER_QUEUE_WAIT_MS", 5000, 100, 60000)? as u64),
            burst: bounded("MAP_RENDER_INTERACTIVE_BURST", 4, 1, 16)?,
            source_fanout: match std::env::var("MAP_RENDER_SOURCE_FANOUT"){
                Ok(v) if v=="auto"=>None,
                Err(std::env::VarError::NotPresent)=>None,
                Ok(v)=>Some(v.parse::<usize>().ok().filter(|n|(2..=4).contains(n))
                    .ok_or_else(||anyhow::anyhow!("MAP_RENDER_SOURCE_FANOUT must be auto or an integer in 2..=4"))?),
                Err(_)=>anyhow::bail!("invalid MAP_RENDER_SOURCE_FANOUT"),
            },
        })
    }
}
#[derive(Default)]
struct QueueState {
    next: u64,
    interactive: VecDeque<u64>,
    bulk: VecDeque<u64>,
    active: usize,
    active_bulk: usize,
    streak: usize,
    admitted: u64,
    rejected: u64,
    timed_out: u64,
    cancelled: u64,
    wait_ms: u64,
}
impl QueueState {
    fn queue(&mut self, class: Class) -> &mut VecDeque<u64> {
        match class { Class::Interactive => &mut self.interactive, Class::Bulk => &mut self.bulk }
    }
    /// Never admit two bulk jobs. For active>=2, at least one slot is
    /// available to interactive work whenever it is waiting.
    fn next_class(&self, config: Config) -> Option<Class> {
        if self.active >= config.active { return None; }
        let bulk_eligible = self.active_bulk == 0 && !self.bulk.is_empty();
        if bulk_eligible && (self.interactive.is_empty() || self.streak >= config.burst) {
            Some(Class::Bulk)
        } else if !self.interactive.is_empty() {
            Some(Class::Interactive)
        } else if bulk_eligible {
            Some(Class::Bulk)
        } else {
            None
        }
    }
}
pub(crate) struct Admission {
    config: Config,
    state: Mutex<QueueState>,
    changed: Notify,
}
impl Admission {
    fn new(config: Config) -> Arc<Self> {
        Arc::new(Self { config, state: Mutex::new(QueueState::default()), changed: Notify::new() })
    }
    fn grant(self: &Arc<Self>, state: &mut QueueState, class: Class, start: Instant) -> Arc<Lease> {
        state.active += 1;
        if class == Class::Bulk {
            state.active_bulk += 1;
            state.streak = 0;
        } else if !state.bulk.is_empty() && state.active_bulk == 0 {
            state.streak = state.streak.saturating_add(1);
        } else {
            state.streak = 0;
        }
        state.admitted = state.admitted.saturating_add(1);
        state.wait_ms = state.wait_ms.saturating_add(start.elapsed().as_millis() as u64);
        tracing::debug!(target: super::observability::TARGET, request_id=super::observability::request_id(),
            class=class.name(), queue_wait_ms=super::observability::milliseconds(start.elapsed()),
            active=state.active, queued=state.bulk.len()+state.interactive.len(), "render_admitted");
        Arc::new(Lease { owner: self.clone(), class })
    }
    async fn acquire(self: &Arc<Self>, class: Class) -> Result<Arc<Lease>, Reject> {
        let start = Instant::now();
        let id = {
            let mut s = self.state.lock().unwrap();
            // The common case does not allocate/queue. Existing waiting work
            // always keeps its precedence and cannot be bypassed.
            if s.interactive.is_empty() && s.bulk.is_empty() && s.active < self.config.active
                && (class == Class::Interactive || s.active_bulk == 0) {
                return Ok(self.grant(&mut s, class, start));
            }
            // Bulk requests may not consume the entire pending queue.
            if s.interactive.len() + s.bulk.len() >= self.config.queued
                || (class == Class::Bulk && s.bulk.len() >= self.config.queued / 2) {
                s.rejected = s.rejected.saturating_add(1);
                return Err(Reject::Full);
            }
            s.next = s.next.wrapping_add(1);
            let id = s.next;
            s.queue(class).push_back(id);
            id
        };
        let mut waiter = Waiter { owner: self.clone(), class, id, pending: true };
        let result = tokio::time::timeout(self.config.wait, async {
            loop {
                // Register before examining state. notify_waiters cannot be
                // lost between the state inspection and awaiting.
                let wake = self.changed.notified();
                tokio::pin!(wake);
                wake.as_mut().enable();
                {
                    let mut s = self.state.lock().unwrap();
                    if s.next_class(self.config) == Some(class) && s.queue(class).front() == Some(&id) {
                        s.queue(class).pop_front();
                        waiter.pending = false;
                        let lease = self.grant(&mut s, class, start);
                        self.changed.notify_waiters();
                        return lease;
                    }
                }
                wake.await;
            }
        }).await;
        match result {
            Ok(lease) => Ok(lease),
            Err(_) => {
                waiter.remove(true);
                Err(Reject::Timeout)
            }
        }
    }
    fn snapshot(&self) -> Value {
        let s = self.state.lock().unwrap();
        json!({
            "max_active": self.config.active, "max_bulk_active": 1,
            "max_queued": self.config.queued, "max_bulk_queued": self.config.queued / 2,
            "queue_wait_ms": self.config.wait.as_millis() as u64,
            "interactive_burst": self.config.burst, "active": s.active,
            "active_bulk": s.active_bulk, "queued_interactive": s.interactive.len(),
            "queued_bulk": s.bulk.len(), "admitted": s.admitted, "rejected": s.rejected,
            "timed_out": s.timed_out, "cancelled_queued": s.cancelled, "total_queue_wait_ms": s.wait_ms,
        })
    }
}
struct Waiter { owner: Arc<Admission>, class: Class, id: u64, pending: bool }
impl Waiter {
    fn remove(&mut self, timeout: bool) {
        if !self.pending { return; }
        let mut s = self.owner.state.lock().unwrap();
        let q = s.queue(self.class);
        if let Some(i) = q.iter().position(|v| *v == self.id) {
            q.remove(i);
            if timeout { s.timed_out = s.timed_out.saturating_add(1); }
            else { s.cancelled = s.cancelled.saturating_add(1); }
        }
        self.pending = false;
        drop(s);
        self.owner.changed.notify_waiters();
    }
}
impl Drop for Waiter { fn drop(&mut self) { self.remove(false); } }

pub(crate) struct Lease { owner: Arc<Admission>, class: Class }
impl Drop for Lease {
    fn drop(&mut self) {
        let mut s = self.owner.state.lock().unwrap();
        s.active -= 1;
        if self.class == Class::Bulk { s.active_bulk -= 1; }
        drop(s);
        self.owner.changed.notify_waiters();
    }
}
static GLOBAL: OnceLock<Arc<Admission>> = OnceLock::new();
pub(crate) fn configure() -> anyhow::Result<()> {
    let queue = Admission::new(Config::from_env()?);
    GLOBAL.set(queue).map_err(|_| anyhow::anyhow!("render admission already configured"))
}
pub(crate) fn global() -> Arc<Admission> {
    GLOBAL.get_or_init(|| Admission::new(Config::default())).clone()
}
pub(crate) fn active_limit() -> usize { global().config.active }
/// Keep the process's existing eight-source work ceiling across the maximum
/// number of admitted interactive tiles. Wide views and non-native sources
/// remain at two; only explicitly opted-in selective PostGIS previews may increase.
fn fanout(config:Config,zoom:u8,eligible:bool)->usize{
    if !eligible||zoom<12{return 2;}
    config.source_fanout.unwrap_or(2).min(8/config.active).clamp(2,4)
}
pub(crate) fn source_fanout(zoom:u8,eligible:bool)->usize{
    let queue=global();
    // Do not widen the source window while an admitted bulk WMS/export can
    // already fan out workers on the same global database pool.
    let no_bulk=queue.state.lock().unwrap().active_bulk==0;
    fanout(queue.config,zoom,eligible&&no_bulk)
}
pub(crate) fn snapshot() -> Value { global().snapshot() }
/// Background parent fill must never enter or wait in the HTTP admission queue.
/// Foreground keeps priority; this is a snapshot, not an admission lease.
pub(crate) fn background_idle()->bool {let a=global();let s=a.state.lock().unwrap();s.active==0&&s.interactive.is_empty()&&s.bulk.is_empty()}

tokio::task_local! { static ACTIVE_LEASE: Arc<Lease>; }
/// An export producer outlives the HTTP handler. Retain the same admission
/// lease there so that aborting its response body cannot release it early.
pub(crate) fn retain() -> Option<Arc<Lease>> { ACTIVE_LEASE.try_with(Arc::clone).ok() }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reject { Full, Timeout }
impl Reject {
    fn status(self) -> StatusCode {
        match self { Self::Full => StatusCode::TOO_MANY_REQUESTS, Self::Timeout => StatusCode::SERVICE_UNAVAILABLE }
    }
    fn code(self) -> &'static str {
        match self { Self::Full => "render_queue_full", Self::Timeout => "render_queue_timeout" }
    }
    fn message(self) -> &'static str {
        match self { Self::Full => "Render queue is full; retry later", Self::Timeout => "Render queue wait expired; retry later" }
    }
}
#[derive(Clone, Copy, Debug)]
enum Protocol { Json, Wms(bool), Wmts }
#[derive(Clone, Copy, Debug)]
struct Work { class: Class, protocol: Protocol }
fn scoped(path: &str) -> &str {
    path.strip_prefix("/api/projects/").and_then(|p| p.split_once('/')).map(|(_, p)| p)
        .unwrap_or_else(|| path.trim_start_matches('/'))
}
fn classify(req: &Request) -> Option<Work> {
    // Match route templates, not user-controlled project identifiers.
    let path = scoped(req.extensions().get::<MatchedPath>()?.as_str());
    let interactive = || Some(Work { class: Class::Interactive, protocol: Protocol::Json });
    let bulk = || Some(Work { class: Class::Bulk, protocol: Protocol::Json });
    match (req.method(), path) {
        (&Method::GET | &Method::HEAD, "tiles/{id}/{z}/{x}/{y}" | "mvt/{id}/{z}/{x}/{y}" |
                "metatiles/{z}/{x}/{y}") => interactive(),
        (&Method::GET | &Method::HEAD | &Method::POST, "composite/{z}/{x}/{y}") => interactive(),
        (&Method::POST, "exports/sheets" | "exports/xyz" | "exports/xyz/download") => bulk(),
        (&Method::GET | &Method::HEAD, "ogc/{*path}") => {
            let parts = scoped(req.uri().path()).split('/').collect::<Vec<_>>();
            if matches!(parts.as_slice(), ["ogc","collections",_,"map","tiles",_,_,_,_]) { interactive() } else { None }
        }
        (&Method::GET | &Method::HEAD, "wms" | "wmts") => {
            let Query(raw) = Query::<HashMap<String, String>>::try_from_uri(req.uri()).ok()?;
            let mut q = HashMap::new();
            for (key, value) in raw {
                if q.insert(key.to_ascii_uppercase(), value).is_some() { return None; }
            }
            let request = q.get("REQUEST")?;
            if path == "wmts" {
                return request.eq_ignore_ascii_case("GetTile").then_some(Work { class: Class::Interactive, protocol: Protocol::Wmts });
            }
            let v11 = q.get("VERSION").is_some_and(|v| v == "1.1.1");
            let protocol = Protocol::Wms(v11);
            if request.eq_ignore_ascii_case("GetFeatureInfo") {
                return Some(Work { class: Class::Interactive, protocol });
            }
            if !request.eq_ignore_ascii_case("GetMap") { return None; }
            let width = q.get("WIDTH")?.parse::<u32>().ok()?;
            let height = q.get("HEIGHT")?.parse::<u32>().ok()?;
            let mercator = q.get(if v11 { "SRS" } else { "CRS" }).is_some_and(|v| v == "EPSG:3857");
            let class = if !mercator || width > super::wms::SMALL_MAX_DIM || height > super::wms::SMALL_MAX_DIM {
                Class::Bulk
            } else { Class::Interactive };
            Some(Work { class, protocol })
        }
        _ => None,
    }
}
fn rejection(work: Work, why: Reject) -> Response {
    let mut response = match work.protocol {
        Protocol::Json => (why.status(), Json(json!({"code":why.code(), "error":why.message(), "retryable":true}))).into_response(),
        Protocol::Wms(v11) => super::wms::exception(if v11 {"1.1.1"} else {"1.3.0"}, "NoApplicableCode", why.message(), why.status()),
        Protocol::Wmts => super::wmts::exception("NoApplicableCode", "REQUEST", why.message(), why.status()),
    };
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert("x-map-error-code", HeaderValue::from_static(why.code()));
    response
}
pub(crate) async fn guard(State(queue): State<Arc<Admission>>, req: Request, next: Next) -> Response {
    let Some(work) = classify(&req) else { return next.run(req).await; };
    let start = Instant::now();
    let lease = match queue.acquire(work.class).await {
        Ok(lease) => lease,
        Err(why) => {
            tracing::warn!(target: super::observability::TARGET, request_id=super::observability::request_id(),
                class=work.class.name(), outcome=why.code(), queue_wait_ms=super::observability::milliseconds(start.elapsed()), "render_rejected");
            return rejection(work, why);
        }
    };
    // Once admitted, do not pretend cancellation stopped native GPU/GDAL or
    // spawn_blocking work. Detached handler keeps its lease until it returns.
    // Queued futures, on the other hand, drop immediately on client disconnect.
    match tokio::spawn(super::observability::inherited(async move {
        let mut response = ACTIVE_LEASE.scope(lease.clone(), next.run(req)).await;
        if matches!(response.status(), StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE) && !response.headers().contains_key(header::RETRY_AFTER) {
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        }
        if work.class == Class::Bulk {
            // Sheet/large-WMS file streams and ZIP consumption retain the
            // lease until EOF or drop. The ZIP producer also retains a clone.
            let (parts, body) = response.into_parts();
            let stream = body.into_data_stream().map(move |chunk: Result<Bytes, axum::Error>| {
                let _keep_alive = &lease;
                chunk
            });
            response = Response::from_parts(parts, Body::from_stream(stream));
        }
        response
    })).await {
        Ok(response) => response,
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"Render task failed"}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{sync::mpsc, time::sleep};

    async fn until(mut predicate: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while !predicate() { sleep(Duration::from_millis(2)).await; }
        }).await.expect("admission state reached");
    }
    fn test_queue(active: usize, queued: usize, wait: u64, burst: usize) -> Arc<Admission> {
        Admission::new(Config { active, queued, wait: Duration::from_millis(wait), burst, source_fanout: None })
    }
    #[test]
    fn source_fanout_never_multiplies_global_work_limit(){
        for n in 1..=4{
            let config=Config{active:n,..Default::default()};
            assert_eq!(fanout(config,11,true),2);
            assert_eq!(fanout(config,18,false),2);
            assert_eq!(fanout(config,18,true),2);
            for explicit in [3,4]{
                let requested=Config{source_fanout:Some(explicit),..config};
                assert!(fanout(requested,18,true)*n<=8);
            }
        }
        let config=Config{source_fanout:Some(2),..Default::default()};
        assert_eq!(fanout(config,18,true),2);
        assert_eq!(fanout(Config::default(),18,true),2);
        assert_eq!(fanout(Config{source_fanout:Some(3),..Default::default()},18,true),3);
        assert_eq!(fanout(Config{source_fanout:Some(4),..Default::default()},18,true),4);
    }
    #[tokio::test]
    async fn bounded_queue_reserves_interactive_capacity_and_recovers() {
        let q = test_queue(2, 4, 500, 2);
        let b = q.acquire(Class::Bulk).await.unwrap();
        let i = q.acquire(Class::Interactive).await.unwrap();
        let mut pending = Vec::new();
        for n in 1..=2 {
            let q2 = q.clone();
            pending.push(tokio::spawn(async move { q2.acquire(Class::Bulk).await }));
            until(|| q.state.lock().unwrap().bulk.len() == n).await;
        }
        assert_eq!(q.acquire(Class::Bulk).await.err(), Some(Reject::Full));
        let q2 = q.clone();
        let cancelled = tokio::spawn(async move { q2.acquire(Class::Interactive).await });
        until(|| q.state.lock().unwrap().interactive.len() == 1).await;
        cancelled.abort();
        assert!(cancelled.await.err().unwrap().is_cancelled());
        until(|| q.snapshot()["cancelled_queued"] == 1).await;
        let q2 = q.clone();
        let fast = tokio::spawn(async move { q2.acquire(Class::Interactive).await });
        until(|| q.state.lock().unwrap().interactive.len() == 1).await;
        drop(i);
        let i2 = fast.await.unwrap().unwrap();
        assert_eq!(q.snapshot()["active_bulk"], 1);
        assert_eq!(q.snapshot()["active"], 2);
        for pending in pending { assert_eq!(pending.await.unwrap().err(), Some(Reject::Timeout)); }
        assert_eq!(q.snapshot()["timed_out"], 2);
        drop(i2);
        drop(b);
        assert_eq!(q.snapshot()["active"], 0);
        let recovered = q.acquire(Class::Bulk).await.unwrap();
        drop(recovered);
        assert_eq!(q.snapshot()["active"], 0);
    }
    #[tokio::test]
    async fn interactive_priority_fifo_and_bounded_bulk_starvation() {
        let q = test_queue(1, 8, 2000, 2);
        let active = q.acquire(Class::Interactive).await.unwrap();
        let (tx, mut rx) = mpsc::channel(8);
        for (index, class) in [(0,Class::Bulk),(1,Class::Interactive),(2,Class::Interactive),(3,Class::Interactive)] {
            let q2 = q.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let lease = q2.acquire(class).await.unwrap();
                tx.send((index, lease)).await.unwrap();
            });
            until(|| { let s = q.state.lock().unwrap(); s.bulk.len() + s.interactive.len() == index + 1 }).await;
        }
        drop(active);
        for expected in [1,2,0,3] {
            let (index, lease) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
            assert_eq!(index, expected);
            drop(lease);
        }
        assert_eq!(q.snapshot()["active"], 0);
    }
    #[tokio::test]
    async fn cancelled_admitted_handler_keeps_slot_until_actual_work_finishes() {
        use axum::{routing::get, Router};
        use tower::ServiceExt;
        let q = test_queue(1, 4, 500, 2);
        let release = Arc::new(Notify::new());
        let release2 = release.clone();
        let app = Router::new().route("/tiles/{id}/{z}/{x}/{y}", get(move || {
            let release = release2.clone();
            async move { release.notified().await; "done" }
        })).layer(axum::middleware::from_fn_with_state(q.clone(), guard));
        let work = tokio::spawn(app.oneshot(Request::builder().uri("/tiles/a/1/1/1").body(Body::empty()).unwrap()));
        until(|| q.snapshot()["active"] == 1).await;
        work.abort();
        assert!(work.await.err().unwrap().is_cancelled());
        assert_eq!(q.snapshot()["active"], 1);
        release.notify_one();
        until(|| q.snapshot()["active"] == 0).await;
    }
}
