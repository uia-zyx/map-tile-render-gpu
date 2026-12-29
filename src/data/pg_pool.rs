//! Small bounded pool for only the server-configured PostGIS tile source
//! path. No query-result or metadata caching, no cross-credential reuse.
//! A lease is recycled explicitly only after a fully committed read-only
//! transaction; all errors/cancellation drop the client and abort its driver.
use crate::source_failure::{self, DriverPhase, SourceFailure, SourceFailureKind};
use anyhow::{anyhow, Result};
use std::{
    collections::{HashMap,VecDeque},
    sync::{Arc, Mutex, OnceLock,Weak,atomic::{AtomicU64,AtomicUsize,Ordering}},
    time::{Duration, Instant},
};
use tokio::{sync::{OwnedSemaphorePermit,Semaphore}, time::{timeout,timeout_at,Instant as Deadline}};
use tokio_postgres::{Client,NoTls};

pub(crate) const QUERY_TIMEOUT:Duration=Duration::from_secs(15);
const CONNECT_TIMEOUT:Duration=Duration::from_secs(15);
const CONNECT_RETRY_DELAY:Duration=Duration::from_millis(100);
const RESET_TIMEOUT:Duration=Duration::from_secs(2);
const ACTIVE_LIMIT:usize=8;
const IDLE_LIMIT:usize=8;
const DEFAULT_PER_DSN_IDLE_LIMIT:usize=2;
const MAX_PER_DSN_IDLE_LIMIT:usize=4;
const IDLE_TTL:Duration=Duration::from_secs(30);
const CONNECTION_LIFETIME:Duration=Duration::from_secs(120);

// Do not DEALLOCATE ALL: the client driver may retain its own prepared
// type-introspection statements. Reset session state/role, cursors, listeners,
// advisory locks, temporary objects and sequence state; leave no user values
// in the session. All layer queries still SET LOCAL within a read-only tx.
const RESET_SESSION:&str="CLOSE ALL; SET SESSION AUTHORIZATION DEFAULT; RESET ALL; UNLISTEN *; SELECT pg_advisory_unlock_all(); DISCARD TEMP; DISCARD SEQUENCES;";

pub(crate) struct AbortConnection(pub(crate) tokio::task::JoinHandle<()>);
impl Drop for AbortConnection {
    fn drop(&mut self){ self.0.abort(); }
}
struct Entry {
    client:Client,
    driver:AbortConnection,
    created:Instant,
    last_used:Instant,
    activity:Option<Arc<DsnActivity>>,
}
impl Entry {
    fn reusable(&self)->bool{
        !self.client.is_closed()&&!self.driver.0.is_finished()
            &&self.last_used.elapsed()<IDLE_TTL
            &&self.created.elapsed()<CONNECTION_LIFETIME-QUERY_TIMEOUT-RESET_TIMEOUT
    }
}
struct Idle {
    // Exact server DSN, including role/database/options. Bounded by IDLE_LIMIT;
    // never included in logs, public metrics, debug output or returned errors.
    key:String,
    entry:Entry,
}
/// Live peak is scoped to the exact server DSN, never emitted to metrics.
struct DsnActivity{active:AtomicUsize,peak:AtomicUsize}
struct DsnUse(Arc<DsnActivity>);
impl Drop for DsnUse{fn drop(&mut self){self.0.active.fetch_sub(1,Ordering::Relaxed);}}
struct WaitUse<'a>(&'a AtomicUsize);
impl Drop for WaitUse<'_>{fn drop(&mut self){self.0.fetch_sub(1,Ordering::Relaxed);}}
#[derive(Clone,Copy,Debug,Default)]
pub struct Pressure{pub active:usize,pub waiting:usize,pub wait_ewma_us:u64}
struct Pool {
    active:Arc<Semaphore>,
    idle:Mutex<VecDeque<Idle>>,
    activities:Mutex<HashMap<String,Weak<DsnActivity>>>,
    enabled:bool,
    idle_per_dsn:Option<usize>,
    waiting:AtomicUsize,
    wait_ewma_us:AtomicU64,
    connected:AtomicU64,
    reused:AtomicU64,
}
impl Pool {
    fn new(enabled:bool,idle_per_dsn:Option<usize>)->Self{
        Self{active:Arc::new(Semaphore::new(ACTIVE_LIMIT)),idle:Mutex::new(VecDeque::new()),
            activities:Mutex::new(HashMap::new()),enabled,idle_per_dsn,waiting:0.into(),
            wait_ewma_us:0.into(),connected:0.into(),reused:0.into()}
    }
    fn begin_dsn(&self,key:&str)->DsnUse{
        let mut map=self.activities.lock().unwrap_or_else(|e|e.into_inner());
        map.retain(|_,v|v.strong_count()>0);
        let activity=map.get(key).and_then(Weak::upgrade).unwrap_or_else(||{
            let value=Arc::new(DsnActivity{active:0.into(),peak:0.into()});
            map.insert(key.to_owned(),Arc::downgrade(&value));value
        });
        let active=activity.active.fetch_add(1,Ordering::Relaxed)+1;
        activity.peak.fetch_max(active,Ordering::Relaxed);
        DsnUse(activity)
    }
    fn idle_limit(&self,activity:Option<&DsnActivity>)->usize{
        self.idle_per_dsn.unwrap_or_else(||activity.map_or(DEFAULT_PER_DSN_IDLE_LIMIT,|a|a.peak.load(Ordering::Relaxed))
            .clamp(DEFAULT_PER_DSN_IDLE_LIMIT,MAX_PER_DSN_IDLE_LIMIT))
    }
    fn pressure(&self)->Pressure{
        Pressure{active:ACTIVE_LIMIT-self.active.available_permits(),waiting:self.waiting.load(Ordering::Relaxed),
            wait_ewma_us:self.wait_ewma_us.load(Ordering::Relaxed)}
    }
    fn record_wait(&self,elapsed:Duration){
        let sample=elapsed.as_micros().min(60_000_000) as u64;
        let _=self.wait_ewma_us.fetch_update(Ordering::Relaxed,Ordering::Relaxed,|old|Some((old.saturating_mul(7)+sample)/8));
    }
    fn take(&self,key:&str)->Option<Entry>{
        let mut idle=self.idle.lock().unwrap_or_else(|e|e.into_inner());
        idle.retain(|v|v.entry.reusable());
        let index=idle.iter().rposition(|v|v.key==key)?;
        idle.remove(index).map(|v|v.entry)
    }
    fn put(&self,key:String,mut entry:Entry){
        entry.last_used=Instant::now();
        if !entry.reusable(){return;}
        let mut idle=self.idle.lock().unwrap_or_else(|e|e.into_inner());
        idle.retain(|v|v.entry.reusable());
        if idle.iter().filter(|v|v.key==key).count()>=self.idle_limit(entry.activity.as_deref()){
            if let Some(i)=idle.iter().position(|v|v.key==key){idle.remove(i);}
        }
        if idle.len()>=IDLE_LIMIT{idle.pop_front();}
        idle.push_back(Idle{key,entry});
    }
}
static P:OnceLock<Pool>=OnceLock::new();
fn idle_policy(value:&str)->Result<Option<usize>>{
    if value=="auto"{return Ok(None);}
    Ok(Some(value.parse::<usize>().ok().filter(|n|(1..=MAX_PER_DSN_IDLE_LIMIT).contains(n))
        .ok_or_else(||anyhow!("MAP_POSTGIS_POOL_IDLE_PER_DSN must be auto or an integer in 1..=4"))?))
}
pub fn configure()->Result<()>{
    let value=std::env::var("MAP_POSTGIS_POOL_IDLE_PER_DSN").unwrap_or_else(|_|DEFAULT_PER_DSN_IDLE_LIMIT.to_string());
    let policy=idle_policy(&value)?;
    P.set(Pool::new(std::env::var("MAP_POSTGIS_POOL").as_deref()!=Ok("0"),policy))
        .map_err(|_|anyhow!("PostGIS pool already configured"))
}
fn pool()->&'static Pool{
    P.get_or_init(||Pool::new(std::env::var("MAP_POSTGIS_POOL").as_deref()!=Ok("0"),Some(DEFAULT_PER_DSN_IDLE_LIMIT)))
}
pub fn pressure()->Pressure{pool().pressure()}
pub fn snapshot()->serde_json::Value{
    let p=pool();let pressure=p.pressure();
    let idle=p.idle.lock().unwrap_or_else(|e|e.into_inner());
    serde_json::json!({"max_active":ACTIVE_LIMIT,"max_idle":IDLE_LIMIT,"active":pressure.active,
        "waiting":pressure.waiting,"wait_ewma_us":pressure.wait_ewma_us,
        "idle":idle.iter().filter(|v|v.entry.reusable()).count(),"idle_per_dsn_policy":p.idle_per_dsn.map_or_else(||"auto".to_owned(),|n|n.to_string()),
        "idle_per_dsn_ceiling":p.idle_per_dsn.unwrap_or(MAX_PER_DSN_IDLE_LIMIT),"connected":p.connected.load(Ordering::Relaxed),"reused":p.reused.load(Ordering::Relaxed)})
}

pub(crate) struct Lease {
    // On any exit without recycle, Entry drops before admission is released.
    entry:Option<Entry>,
    _activity:Option<DsnUse>,
    _permit:OwnedSemaphorePermit,
    key:Option<String>,
    pool:&'static Pool,
    reused:bool,
}
impl Lease {
    pub(crate) fn client(&mut self)->&mut Client {&mut self.entry.as_mut().expect("active lease").client}
    pub(crate) fn reused(&self)->bool{self.reused}
    pub(crate) async fn recycle(mut self,deadline:Deadline){
        if let Some(key)=self.key.take(){
            let Some(mut entry)=self.entry.take() else{return};
            // Every successfully committed transaction resets session state
            // before a different source using the same credentials can reuse
            // its socket. A reset error drops the driver, never the successful
            // tile data. No reuse after a failed/cancelled query.
            let stage=crate::observability::Stage::start("postgis_pool_reset");
            if entry.reusable() && matches!(timeout_at(deadline.min(Deadline::now()+RESET_TIMEOUT),entry.client.batch_execute(RESET_SESSION)).await,Ok(Ok(()))){
                entry.last_used=Instant::now();
                self.pool.put(key,entry);
                stage.finish("ok");
            }else{
                stage.finish("discarded");
            }
        }
    }
}

pub(crate) async fn acquire(dsn:&str,deadline:Deadline)->Result<Lease>{
    acquire_from_pool(pool(),dsn,deadline).await
}
// Embedded snapshots use their own bounded, unpooled admission. A driver
// running on one caller's Tokio runtime must never be recycled into another
// caller's runtime or alter the server's configured pool/session policy.
static SDK_SNAPSHOT_POOL:OnceLock<Pool>=OnceLock::new();
pub(crate) async fn acquire_unpooled_snapshot(dsn:&str,deadline:Deadline)->Result<Lease>{
    acquire_from_pool(SDK_SNAPSHOT_POOL.get_or_init(||Pool::new(false,Some(1))),dsn,deadline).await
}
async fn acquire_from_pool(p:&'static Pool,dsn:&str,deadline:Deadline)->Result<Lease>{
    let budget=deadline.min(Deadline::now()+CONNECT_TIMEOUT);
    timeout_at(budget,async{
        let wait_stage=crate::observability::Stage::start("postgis_pool_wait");
        let started=Instant::now();
        p.waiting.fetch_add(1,Ordering::Relaxed);
        let waiting=WaitUse(&p.waiting);
        let permit=p.active.clone().acquire_owned().await.map_err(|_|anyhow!("PostGIS connection admission closed"))?;
        drop(waiting);p.record_wait(started.elapsed());
        wait_stage.finish("ok");
        let activity=p.idle_per_dsn.is_none().then(||p.begin_dsn(dsn));
        if p.enabled {
            if let Some(entry)=p.take(dsn){
                p.reused.fetch_add(1,Ordering::Relaxed);
                return Ok(Lease{entry:Some(entry),_permit:permit,_activity:activity,key:Some(dsn.into()),pool:p,reused:true});
            }
        }
        // Exactly the previous typed transient connect retry, inside one
        // connect budget. No retry on auth, protocol, permission or SQL errors.
        let first=tokio_postgres::connect(dsn,NoTls).await;
        let (client,connection)=if first.as_ref().err().is_some_and(|e|
            source_failure::classify_driver(e,DriverPhase::Connect)==Some(SourceFailureKind::ConnectionUnavailable)){
            let retry_stage=crate::observability::Stage::start("postgis_connect_retry");
            tokio::time::sleep(CONNECT_RETRY_DELAY).await;
            let retried=tokio_postgres::connect(dsn,NoTls).await;
            retry_stage.finish(if retried.is_ok() {"ok"} else {"failed"});
            retried
        }else{first}.map_err(|e|source_failure::driver_failure(e,DriverPhase::Connect,"PostGIS connection failed"))?;
        let created=Instant::now();
        // Hard driver lifetime also retires idle connections if no further
        // requests arrive. A lease is never checked out close to expiry.
        let driver=AbortConnection(tokio::spawn(async move{
            let _=timeout(CONNECTION_LIFETIME,connection).await;
        }));
        p.connected.fetch_add(1,Ordering::Relaxed);
        Ok(Lease{entry:Some(Entry{client,driver,created,last_used:created,activity:activity.as_ref().map(|a|a.0.clone())}),
            _permit:permit,_activity:activity,key:p.enabled.then(||dsn.into()),pool:p,reused:false})
    }).await.map_err(|_|SourceFailure(SourceFailureKind::ConnectionUnavailable))?
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn adaptive_idle_is_bounded_by_observed_exact_dsn_peak(){
        let pool=Pool::new(true,None);
        let a=pool.begin_dsn("fixture-a");let b=pool.begin_dsn("fixture-a");let c=pool.begin_dsn("fixture-a");
        let other=pool.begin_dsn("fixture-b");
        assert_eq!(pool.idle_limit(Some(&a.0)),3);
        assert_eq!(pool.idle_limit(Some(&other.0)),2);
        let active=(0..8).map(|_|pool.begin_dsn("fixture-a")).collect::<Vec<_>>();
        assert_eq!(pool.idle_limit(Some(&a.0)),4);
        drop(active);drop(b);drop(c);assert_eq!(a.0.active.load(Ordering::Relaxed),1);
        assert_eq!(pool.idle_limit(Some(&a.0)),4);
        let fixed=Pool::new(true,Some(2));let first=fixed.begin_dsn("fixture");
        let _extra=(0..4).map(|_|fixed.begin_dsn("fixture")).collect::<Vec<_>>();
        assert_eq!(fixed.idle_limit(Some(&first.0)),2);
        assert_eq!(idle_policy("auto").unwrap(),None);assert!(idle_policy("8").is_err());
    }
    #[tokio::test]
    async fn actual_reset_and_reuse_if_configured(){
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{return;};
        let deadline=Deadline::now()+Duration::from_secs(30);
        let mut lease=acquire(&dsn,deadline).await.unwrap();
        let tx=lease.client().build_transaction().read_only(true).start().await.unwrap();
        let pid:i32=tx.query_one("SELECT pg_backend_pid()",&[]).await.unwrap().get(0);
        let original:String=tx.query_one("SHOW application_name",&[]).await.unwrap().get(0);
        tx.batch_execute("SET application_name = 'map-pool-fixture'; SELECT pg_advisory_lock(726592031)").await.unwrap();
        tx.commit().await.unwrap();
        lease.recycle(deadline).await;
        let mut second=acquire(&dsn,deadline).await.unwrap();
        assert!(second.reused());
        let row=second.client().query_one("SELECT pg_backend_pid(),current_setting('application_name'),(SELECT count(*) FROM pg_locks WHERE locktype='advisory' AND pid=pg_backend_pid())",&[]).await.unwrap();
        assert_eq!(row.get::<_,i32>(0),pid);
        assert_eq!(row.get::<_,String>(1),original);
        assert_eq!(row.get::<_,i64>(2),0);
        // No explicit recycle here: incomplete lease drops its driver.
        drop(second);
        let mut third=acquire(&dsn,deadline).await.unwrap();
        let pid2:i32=third.client().query_one("SELECT pg_backend_pid()",&[]).await.unwrap().get(0);
        assert_ne!(pid,pid2);
        eprintln!("POSTGIS POOL RESET PASS: actual backend PID reused; session GUC and advisory lock restored; incomplete lease retired");
    }
}
