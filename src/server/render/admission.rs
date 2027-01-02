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
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class { Interactive, Bulk, Prefetch }
impl Class {
    fn name(self) -> &'static str { match self { Self::Interactive => "interactive", Self::Bulk => "bulk", Self::Prefetch => "prefetch" } }
}
#[derive(Clone, Copy, Debug)]
struct ResourceLimit{cpus:usize,memory_mib:Option<u64>,cgroup_seen:bool}
impl ResourceLimit{
    fn ceiling(self)->usize{
        if self.cpus<2||self.memory_mib.is_some_and(|m|m<2048){return 1;}
        if !self.cgroup_seen{return 2;}
        match (self.cpus,self.memory_mib.unwrap_or(0)){
            (16..,16384..)=>4,
            (8..,8192..)=>3,
            _=>2
        }
    }
    fn memory_pressure(self)->bool{
        use std::fs;
        let low=fs::read_to_string("/proc/meminfo").ok().and_then(|s|s.lines()
            .find_map(|l|l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<u64>().ok()))
            .is_some_and(|k|k<1024*1024);
        let usage=["/sys/fs/cgroup/memory.current","/sys/fs/cgroup/memory/memory.usage_in_bytes"].into_iter()
            .find_map(|p|fs::read_to_string(p).ok()?.trim().parse::<u64>().ok());
        low||usage.zip(self.memory_mib).is_some_and(|(bytes,mib)|
            mib>0&&bytes/1048576>=mib.saturating_mul(9)/10)
    }
    fn detect()->Self{
        use std::{fs,path::{Path,Component}};
        let mut cpus=std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1);
        if let Ok(value)=std::env::var("MAP_CPU_THREADS"){if let Ok(n)=value.parse::<usize>(){if n>0{cpus=cpus.min(n);}}}
        let mut memory_mib=fs::read_to_string("/proc/meminfo").ok().and_then(|s|s.lines()
            .find_map(|l|l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok().map(|k|k/1024)));
        let mut cgroup_seen=false;
        // Walk visible ancestors, as the regional DB profile does. No host
        // inspection outside the container and no guessed unlimited cgroups.
        let groups=fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let root=Path::new("/sys/fs/cgroup");
        let mut scan=|base:&Path,rel:&str|{
            let relative=Path::new(rel.trim_start_matches('/'));
            if relative.components().any(|c|!matches!(c,Component::Normal(_))){return;}
            let mut dir=base.join(relative);
            loop{
                for name in ["memory.max","memory.high","memory.limit_in_bytes"]{
                    if let Ok(value)=fs::read_to_string(dir.join(name)){
                        cgroup_seen=true;
                        if let Some(bytes)=value.trim().parse::<u64>().ok().filter(|n|*n<(1u64<<50)){
                            // v1's unlimited sentinel must not inflate RAM.
                            let mib=bytes/1048576;
                            memory_mib=Some(memory_mib.map_or(mib,|old|old.min(mib)));
                        }
                    }
                }
                let cap=|q:&str,p:&str|q.trim().parse::<u64>().ok().zip(p.trim().parse::<u64>().ok())
                    .filter(|(q,p)|*q>0&&*p>0).map(|(q,p)|(q/p).max(1) as usize);
                if let Ok(value)=fs::read_to_string(dir.join("cpu.max")){
                    let mut fields=value.split_whitespace();
                    if let Some(n)=fields.next().zip(fields.next()).and_then(|(q,p)|cap(q,p)){cpus=cpus.min(n);}
                }
                if let (Ok(q),Ok(p))=(fs::read_to_string(dir.join("cpu.cfs_quota_us")),fs::read_to_string(dir.join("cpu.cfs_period_us"))){
                    if let Some(n)=cap(&q,&p){cpus=cpus.min(n);}
                }
                if dir==base||!dir.pop(){break;}
            }
        };
        scan(root,"");
        for line in groups.lines(){
            let mut parts=line.splitn(3,':');let _=parts.next();
            let controllers=parts.next().unwrap_or("");let rel=parts.next().unwrap_or("");
            if controllers.is_empty(){scan(root,rel);}
            else{
                for controller in ["memory","cpu","cpu,cpuacct","cpuacct,cpu"]{
                    if controllers.split(',').any(|v|controller.split(',').any(|c|v==c)){let base=root.join(controller);scan(&base,"");scan(&base,rel);}
                }
            }
        }
        Self{cpus:cpus.max(1),memory_mib,cgroup_seen}
    }
}
/// Shared effective container RAM detector for bounded cache sizing. Never
/// size from an unlimited cgroup sentinel or the physical host alone.
pub(super) fn cache_memory_mib()->Option<u64>{ResourceLimit::detect().memory_mib}
/// Adaptive payload budget for ONE exclusive cold CPU source-detail
/// raster scene, including measured terrain and post-lighting. Reserve
/// extra slack for per-feature grounding/drape tail copies, fixed buffers,
/// source retention, other 2D leases and allocator growth. No expanded
/// budget if effective or available physical RAM cannot be established.
pub(super) fn full_source_raster_mesh_bytes()->usize{
    use std::fs;
    let resources=ResourceLimit::detect();
    if resources.memory_pressure(){return 0}
    let Some(total)=resources.memory_mib.map(|m|m.saturating_mul(1048576)) else{return 0};
    let Some(available)=fs::read_to_string("/proc/meminfo").ok().and_then(|s|s.lines()
        .find_map(|l|l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<u64>().ok()))
        .map(|k|k.saturating_mul(1024)) else{return 0};
    let usage=["/sys/fs/cgroup/memory.current","/sys/fs/cgroup/memory/memory.usage_in_bytes"].into_iter()
        .find_map(|p|fs::read_to_string(p).ok()?.trim().parse::<u64>().ok());
    let cgroup_slack=usage.map_or(if resources.cgroup_seen{0}else{available},|u|total.saturating_sub(u));
    let bytes=(total/16).min(available/6).min(cgroup_slack/6);
    usize::try_from(bytes).unwrap_or(usize::MAX).min(map_tile_render_gpu::engine::oblique_raster::full_source_cpu_mesh_byte_ceiling())
}
#[derive(Clone, Copy, Debug)]
struct Config { active: usize, queued: usize, wait: Duration, burst: usize, source_fanout: Option<usize>,resources:Option<ResourceLimit> }
impl Config{fn initial(self)->usize{if self.resources.is_some(){self.active.min(2)}else{self.active}}}
impl Default for Config {
    fn default() -> Self {
        Self { active: 2, queued: 32, wait: Duration::from_secs(5), burst: 4, source_fanout: None,resources:None }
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
        let resources=(std::env::var("MAP_RENDER_MAX_ACTIVE").as_deref()==Ok("auto")).then(ResourceLimit::detect);
        let active=if let Some(r)=resources{r.ceiling()}else{bounded("MAP_RENDER_MAX_ACTIVE",2,1,4)?};
        Ok(Self {
            active,resources,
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
    active_prefetch: usize,
    prefetch_admitted:u64,
    prefetch_skipped:u64,
    streak: usize,
    admitted: u64,
    rejected: u64,
    timed_out: u64,
    cancelled: u64,
    disconnected_admitted: u64,
    wait_ms: u64,
    limit:usize,
    healthy:u8,
    raised:u64,
    lowered:u64,
    adjusted:Option<Instant>,
    window_started:Option<Instant>,
    probe_baseline:Option<Duration>,
}
impl QueueState {
    /// Feedback is intentionally conservative: only real interactive backlog
    /// and spare measured PostGIS capacity justify a one-slot increase.
    /// No waiting work is cancelled when pressure requires a lower limit.
    fn adjust(&mut self,config:Config,pressure:map_tile_render_gpu::PostgisPoolPressure,memory_high:bool,completed_ok:bool,now:Instant){
        if config.resources.is_none(){return;}
        let high=memory_high||pressure.waiting>0||pressure.active>=7||pressure.wait_ewma_us>=20_000;
        if high{
            self.healthy=0;self.window_started=None;self.probe_baseline=None;
            let floor=if memory_high{1}else{config.initial()};
            if self.limit>floor{
                self.limit-=1;self.lowered+=1;self.adjusted=Some(now);
                tracing::debug!(target:super::observability::TARGET,limit=self.limit,outcome=if memory_high{"memory_pressure"}else{"pool_pressure"},"render_auto_adjust");
            }
            return;
        }
        let healthy=completed_ok&&self.active_bulk==0&&self.active_prefetch==0&&self.bulk.is_empty()&&!self.interactive.is_empty()
            &&pressure.active<=4&&pressure.wait_ewma_us<3_000;
        if !healthy{
            self.healthy=0;self.window_started=None;self.probe_baseline=None;
            // Each separated burst starts at conservative capacity.
            if self.active==0&&self.interactive.is_empty()&&self.limit>config.initial(){
                self.limit=config.initial();self.lowered+=1;self.adjusted=Some(now);
            }
            return;
        }
        let first=*self.window_started.get_or_insert(now);
        self.healthy=self.healthy.saturating_add(1);
        if self.healthy<6{return;}
        let elapsed=now.saturating_duration_since(first);
        if self.probe_baseline.is_some_and(|prior|!prior.is_zero()&&elapsed.as_secs_f64()>prior.as_secs_f64()*1.20){
            self.limit=self.limit.saturating_sub(1).max(config.initial());
            self.lowered+=1;self.adjusted=Some(now);self.healthy=0;self.window_started=None;self.probe_baseline=None;
            tracing::debug!(target:super::observability::TARGET,limit=self.limit,outcome="completion_rate_regressed","render_auto_adjust");
            return;
        }
        if self.limit<config.active&&self.adjusted.is_none_or(|t|now.saturating_duration_since(t)>=Duration::from_secs(2)){
            self.probe_baseline=Some(elapsed);
            self.limit+=1;self.raised+=1;self.adjusted=Some(now);
            tracing::debug!(target:super::observability::TARGET,limit=self.limit,outcome="spare_capacity","render_auto_adjust");
        }else{self.probe_baseline=None;}
        self.healthy=0;self.window_started=None;
    }
    fn queue(&mut self, class: Class) -> &mut VecDeque<u64> {
        match class { Class::Interactive => &mut self.interactive, Class::Bulk => &mut self.bulk, Class::Prefetch => unreachable!("prefetch never queues") }
    }
    /// Never admit two bulk jobs. For active>=2, at least one slot is
    /// available to interactive work whenever it is waiting.
    fn next_class(&self, config: Config) -> Option<Class> {
        if self.active >= self.limit { return None; }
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
        Arc::new(Self { config, state: Mutex::new(QueueState{limit:config.initial(),..Default::default()}), changed: Notify::new() })
    }
    fn grant(self: &Arc<Self>, state: &mut QueueState, class: Class, start: Instant) -> Arc<Lease> {
        state.active += 1;
        if class == Class::Prefetch {
            state.active_prefetch += 1;
            state.prefetch_admitted = state.prefetch_admitted.saturating_add(1);
        } else if class == Class::Bulk {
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
        Arc::new(Lease { owner: self.clone(), class,completed_ok:AtomicBool::new(false),client:Arc::new(ClientCancellation::default()) })
    }
    async fn acquire(self: &Arc<Self>, class: Class) -> Result<Arc<Lease>, Reject> {
        let start = Instant::now();
        // Speculation never waits for a slot and never consumes the only
        // foreground slot. Do not start during any existing request, queue,
        // PostGIS pressure or memory pressure. At most one may be running.
        if class==Class::Prefetch{
            let pressure=map_tile_render_gpu::postgis_pool_pressure();
            let memory_high=self.config.resources.unwrap_or_else(ResourceLimit::detect).memory_pressure();
            let mut s=self.state.lock().unwrap();
            if s.limit<2||s.active!=0||!s.interactive.is_empty()||!s.bulk.is_empty()
                ||pressure.active>0||pressure.waiting>0||pressure.wait_ewma_us>=20_000||memory_high{
                s.prefetch_skipped=s.prefetch_skipped.saturating_add(1);
                return Err(Reject::PrefetchBusy);
            }
            return Ok(self.grant(&mut s,class,start));
        }
        let id = {
            let mut s = self.state.lock().unwrap();
            // The common case does not allocate/queue. Existing waiting work
            // always keeps its precedence and cannot be bypassed.
            if s.interactive.is_empty() && s.bulk.is_empty() && s.active < s.limit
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
            "max_active": self.config.active, "active_limit_now":s.limit,"max_bulk_active": 1,
            "adaptive":self.config.resources.is_some(),"adaptive_raised":s.raised,"adaptive_lowered":s.lowered,
            "effective_cpu_count":self.config.resources.map(|r|r.cpus),
            "effective_memory_mib":self.config.resources.and_then(|r|r.memory_mib),
            "cgroup_memory_observed":self.config.resources.map(|r|r.cgroup_seen),
            "max_queued": self.config.queued, "max_bulk_queued": self.config.queued / 2,
            "queue_wait_ms": self.config.wait.as_millis() as u64,
            "interactive_burst": self.config.burst, "active": s.active,
            "active_bulk": s.active_bulk, "active_prefetch":s.active_prefetch,"prefetch_admitted":s.prefetch_admitted,"prefetch_skipped":s.prefetch_skipped,"queued_interactive": s.interactive.len(),
            "queued_bulk": s.bulk.len(), "admitted": s.admitted, "rejected": s.rejected,
            "timed_out": s.timed_out, "cancelled_queued": s.cancelled, "disconnected_admitted":s.disconnected_admitted, "total_queue_wait_ms": s.wait_ms,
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

/// A client disconnect is a cooperative stop request, never proof native work
/// has stopped. Only safe wait points and phase boundaries observe this flag.
#[derive(Default)]
pub(crate) struct ClientCancellation { cancelled:AtomicBool, changed:Notify }
impl ClientCancellation {
    pub(crate) fn is_cancelled(&self)->bool { self.cancelled.load(Ordering::Acquire) }
    fn cancel(&self) {
        self.cancelled.store(true,Ordering::Release);
        self.changed.notify_waiters();
    }
    async fn cancelled(&self) {
        let wake=self.changed.notified();
        tokio::pin!(wake);
        wake.as_mut().enable();
        if !self.is_cancelled(){wake.await;}
    }
}
struct DisconnectWatch { owner:Arc<Admission>, client:Arc<ClientCancellation>, armed:bool }
impl Drop for DisconnectWatch {
    fn drop(&mut self){
        if self.armed{
            self.client.cancel();
            let mut s=self.owner.state.lock().unwrap();
            s.disconnected_admitted=s.disconnected_admitted.saturating_add(1);
        }
    }
}
pub(crate) struct Lease { owner: Arc<Admission>, class: Class,completed_ok:AtomicBool,client:Arc<ClientCancellation> }
impl Drop for Lease {
    fn drop(&mut self) {
        let feedback=if self.class==Class::Interactive{self.owner.config.resources.map(|r|(map_tile_render_gpu::postgis_pool_pressure(),r.memory_pressure()))}else{None};
        let mut s = self.owner.state.lock().unwrap();
        s.active -= 1;
        if self.class == Class::Prefetch {s.active_prefetch-=1;s.healthy=0;s.window_started=None;s.probe_baseline=None;}
        else if self.class == Class::Bulk { s.active_bulk -= 1;s.healthy=0;s.window_started=None;s.probe_baseline=None; }
        else if let Some((pressure,memory_high))=feedback{
            s.adjust(self.owner.config,pressure,memory_high,self.completed_ok.load(std::sync::atomic::Ordering::Relaxed),Instant::now());
        }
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
/// Bulk WMS workers retain the original independent conservative limit.
pub(crate) fn active_limit() -> usize { global().config.initial() }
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
    let no_bulk={let s=queue.state.lock().unwrap();s.active_bulk==0&&s.active_prefetch==0};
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
/// Capturable by native workers; the parent handler still owns the lease until
/// the worker joins. The token grants no new admission and no data authority.
pub(crate) fn client_cancellation()->Option<Arc<ClientCancellation>>{
    ACTIVE_LEASE.try_with(|lease|lease.client.clone()).ok()
}
pub(crate) fn client_cancelled()->bool{
    ACTIVE_LEASE.try_with(|lease|lease.client.is_cancelled()).unwrap_or(false)
}
/// Use exclusively for cancellation-safe *acquisition* futures (mutex/semaphore
/// waits). Never wrap GDAL, SQL source loads, GPU or spawn_blocking work here.
pub(crate) async fn client_wait<F:std::future::Future>(future:F)->Option<F::Output>{
    if let Some(client)=client_cancellation(){
        tokio::select!{biased; _=client.cancelled()=>None,result=future=>Some(result)}
    }else{Some(future.await)}
}
tokio::task_local! { static INHERITED_PREFETCH: bool; }
pub(crate) fn is_prefetch()->bool{
    ACTIVE_LEASE.try_with(|lease|lease.class==Class::Prefetch).unwrap_or(false)
        ||INHERITED_PREFETCH.try_with(|v|*v).unwrap_or(false)
}
/// Only a real interactive HTTP render may advertise viewport demand. Bulk
/// exports and speculative PNG tasks must not enqueue parent warming work.
pub(crate) fn is_interactive_render()->bool{
    ACTIVE_LEASE.try_with(|lease|lease.class==Class::Interactive).unwrap_or(false)
}
/// Tokio-spawned source jobs do not inherit task-local admission context.
/// Propagate only the speculative bit into those independent source jobs;
/// keep eager parent SQL and nested warmup disabled even inside their tasks.
/// The parent request still owns the admission lease and the source job
/// already owns its bounded source permit. No extra admission is created.
pub(crate) fn inherited_prefetch<F:std::future::Future>(future:F)->impl std::future::Future<Output=F::Output>{
    INHERITED_PREFETCH.scope(is_prefetch(),future)
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reject { Full, Timeout, PrefetchBusy }
impl Reject {
    fn status(self) -> StatusCode {
        match self { Self::Full => StatusCode::TOO_MANY_REQUESTS, Self::Timeout => StatusCode::SERVICE_UNAVAILABLE, Self::PrefetchBusy => StatusCode::TOO_MANY_REQUESTS }
    }
    fn code(self) -> &'static str {
        match self { Self::Full => "render_queue_full", Self::Timeout => "render_queue_timeout", Self::PrefetchBusy => "prefetch_busy" }
    }
    fn message(self) -> &'static str {
        match self { Self::Full => "Render queue is full; retry later", Self::Timeout => "Render queue wait expired; retry later", Self::PrefetchBusy => "Speculative render skipped while foreground capacity is unavailable" }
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
                "metatiles/{z}/{x}/{y}" | "tiles3d/{z}/{x}/{y}" | "scene3d/{z}/{x}/{y}/{file}") => interactive(),
        (&Method::GET | &Method::POST, "composite/{z}/{x}/{y}")
            if req.headers().get("x-map-prefetch").is_some_and(|v|v=="1") =>
                Some(Work{class:Class::Prefetch,protocol:Protocol::Json}),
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
fn rejection(work: Work, why: Reject, request_id: u64, queue_wait_ms: f64) -> Response {
    let mut response = match work.protocol {
        Protocol::Json => (why.status(), Json(json!({"code":why.code(), "error":why.message(), "stage":"render_admission", "request_id":request_id, "queue_wait_ms":queue_wait_ms, "retryable":true}))).into_response(),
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
            let request_id = super::observability::request_id();
            let queue_wait_ms = super::observability::milliseconds(start.elapsed());
            if why==Reject::PrefetchBusy{
                tracing::debug!(target:super::observability::TARGET,request_id,class=work.class.name(),outcome=why.code(),"render_prefetch_skipped");
            }else{
                tracing::warn!(target: super::observability::TARGET, request_id,
                    class=work.class.name(), outcome=why.code(), queue_wait_ms, "render_rejected");
            }
            return rejection(work, why, request_id, queue_wait_ms);
        }
    };
    // Once admitted, do not pretend cancellation stopped native GPU/GDAL or
    // spawn_blocking work. Detached handler keeps its lease until it returns.
    // Queued futures, on the other hand, drop immediately on client disconnect.
    // The outer HTTP future owns only a disconnect watch. Dropping it signals
    // detached cooperative handlers, but does not drop their active lease.
    let mut watch=DisconnectWatch{owner:queue.clone(),client:lease.client.clone(),armed:true};
    let joined=tokio::spawn(super::observability::inherited(async move {
        let mut response = ACTIVE_LEASE.scope(lease.clone(), next.run(req)).await;
        lease.completed_ok.store(response.status().is_success()&&!response.headers().contains_key("x-map-partial"),std::sync::atomic::Ordering::Relaxed);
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
    })).await;
    watch.armed=false;
    match joined {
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
        Admission::new(Config { active, queued, wait: Duration::from_millis(wait), burst, source_fanout: None,resources:None })
    }
    #[test]
    fn resources_and_feedback_bound_adaptive_admission(){
        let cap=|cpus,memory_mib,cgroup_seen|ResourceLimit{cpus,memory_mib:Some(memory_mib),cgroup_seen};
        assert_eq!(cap(1,1024,true).ceiling(),1);
        assert_eq!(cap(2,4096,true).ceiling(),2);
        assert_eq!(cap(4,8192,true).ceiling(),2);
        assert_eq!(cap(8,12288,true).ceiling(),3);
        assert_eq!(cap(16,16384,true).ceiling(),4);
        assert_eq!(cap(64,65536,false).ceiling(),2);
        let config=Config{active:4,resources:Some(cap(16,16384,true)),..Default::default()};
        let mut s=QueueState{limit:config.initial(),..Default::default()};
        let now=Instant::now();let low=map_tile_render_gpu::PostgisPoolPressure::default();
        for _ in 0..10{s.adjust(config,low,false,true,now);}
        assert_eq!(s.limit,2,"no real backlog");
        s.interactive.push_back(1);
        for n in 0..5{s.adjust(config,low,false,true,now+Duration::from_millis(n*10));}
        assert_eq!(s.limit,2);
        s.adjust(config,low,false,true,now+Duration::from_millis(50));assert_eq!(s.limit,3);
        // A slower completion window must lower capacity instead of blindly
        // maximizing CPU slots. Subsequent healthy windows can retry.
        for n in 0..6{s.adjust(config,low,false,true,now+Duration::from_millis(100+n*20));}
        assert_eq!(s.limit,2);
        for n in 0..6{s.adjust(config,low,false,true,now+Duration::from_secs(3)+Duration::from_millis(n*10));}
        assert_eq!(s.limit,3);
        for n in 0..6{s.adjust(config,low,false,true,now+Duration::from_secs(6)+Duration::from_millis(n*8));}
        assert_eq!(s.limit,4);
        let high=map_tile_render_gpu::PostgisPoolPressure{active:8,waiting:1,wait_ewma_us:30_000};
        s.adjust(config,high,false,true,now+Duration::from_secs(7));assert_eq!(s.limit,3);
        s.adjust(config,high,false,true,now+Duration::from_secs(7));assert_eq!(s.limit,2);
        s.adjust(config,low,true,true,now+Duration::from_secs(7));assert_eq!(s.limit,1);
        s.active_bulk=1;s.healthy=0;
        for _ in 0..10{s.adjust(config,low,false,true,now+Duration::from_secs(10));}
        assert_eq!(s.limit,1,"bulk work does not trigger expansion");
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
    async fn prefetch_never_queues_and_reserves_foreground_capacity(){
        let one=test_queue(1,4,500,2);
        assert_eq!(one.acquire(Class::Prefetch).await.err(),Some(Reject::PrefetchBusy));
        let q=test_queue(2,4,500,2);
        let visible=q.acquire(Class::Interactive).await.unwrap();
        assert_eq!(q.acquire(Class::Prefetch).await.err(),Some(Reject::PrefetchBusy));
        drop(visible);
        let spec=q.acquire(Class::Prefetch).await.unwrap();
        assert_eq!(q.acquire(Class::Prefetch).await.err(),Some(Reject::PrefetchBusy));
        let visible=tokio::time::timeout(Duration::from_millis(100),q.acquire(Class::Interactive)).await.unwrap().unwrap();
        assert_eq!(q.snapshot()["active"],2);
        assert_eq!(q.snapshot()["active_prefetch"],1);
        assert_eq!(q.snapshot()["queued_interactive"],0);
        assert_eq!(q.snapshot()["prefetch_skipped"],2);
        drop(spec);drop(visible);
        assert_eq!(q.snapshot()["active_prefetch"],0);
    }
    #[tokio::test]
    async fn spawned_source_inherits_only_speculative_admission(){
        let q=test_queue(2,4,500,2);
        let spec=q.acquire(Class::Prefetch).await.unwrap();
        ACTIVE_LEASE.scope(spec,async{
            assert!(is_prefetch());
            assert!(!is_interactive_render());
            // A plain spawn loses task-local state, the actual composite
            // vector-source wrapper must retain it and suppress parent SQL.
            assert!(!tokio::spawn(async{is_prefetch()}).await.unwrap());
            assert!(tokio::spawn(inherited_prefetch(async{is_prefetch()})).await.unwrap());
        }).await;
        assert_eq!(q.snapshot()["active_prefetch"],0);
        let visible=q.acquire(Class::Interactive).await.unwrap();
        ACTIVE_LEASE.scope(visible,async{
            assert!(is_interactive_render());
            assert!(!tokio::spawn(inherited_prefetch(async{is_prefetch()})).await.unwrap());
        }).await;
        assert_eq!(q.snapshot()["active"],0);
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
    #[tokio::test]
    async fn disconnected_3d_waiter_releases_only_its_slot_and_native_work_keeps_lease(){
        use axum::{routing::get,Router};
        use tower::ServiceExt;
        let q=test_queue(2,8,500,2);
        let cold=Arc::new(tokio::sync::Mutex::new(()));
        let native_started=Arc::new(Notify::new());
        let release_native=Arc::new(Notify::new());
        let later=Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cold2=cold.clone();let started2=native_started.clone();let release2=release_native.clone();let later2=later.clone();
        let app=Router::new().route("/tiles3d/{z}/{x}/{y}",get(move ||{
            let cold=cold2.clone();let started=started2.clone();let release=release2.clone();let later=later2.clone();
            async move {
                let Some(_cold)=client_wait(cold.lock()).await else{return "cancelled waiting"};
                // Simulates a running non-cancellable native/source operation.
                started.notify_one();release.notified().await;
                if client_cancelled(){return "cancelled before next stage"}
                later.fetch_add(1,Ordering::Relaxed);"done"
            }
        })).route("/tiles/{id}/{z}/{x}/{y}",get(||async{"2d"}))
          .layer(axum::middleware::from_fn_with_state(q.clone(),guard));
        let req=||Request::builder().uri("/tiles3d/12/123/456.png").body(Body::empty()).unwrap();
        let running=tokio::spawn(app.clone().oneshot(req()));
        native_started.notified().await;
        let waiting=tokio::spawn(app.clone().oneshot(req()));
        until(||q.snapshot()["active"]==2).await;
        waiting.abort();assert!(waiting.await.err().unwrap().is_cancelled());
        until(||q.snapshot()["active"]==1).await;
        assert_eq!(q.snapshot()["disconnected_admitted"],1);
        // Foreground 2D can proceed even before the old native stage finishes.
        let response=tokio::time::timeout(Duration::from_millis(100),app.clone().oneshot(Request::builder().uri("/tiles/a/1/1/1").body(Body::empty()).unwrap())).await.unwrap().unwrap();
        assert_eq!(response.status(),StatusCode::OK);
        running.abort();assert!(running.await.err().unwrap().is_cancelled());
        assert_eq!(q.snapshot()["active"],1,"must not release native stage early");
        release_native.notify_one();
        until(||q.snapshot()["active"]==0).await;
        assert_eq!(later.load(Ordering::Relaxed),0,"no obsolete next stage");
        assert_eq!(q.snapshot()["disconnected_admitted"],2);
    }

}

