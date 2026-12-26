//! Small bounded pool for only the server-configured PostGIS tile source
//! path. No query-result or metadata caching, no cross-credential reuse.
//! A lease is recycled explicitly only after a fully committed read-only
//! transaction; all errors/cancellation drop the client and abort its driver.
use crate::source_failure::{self, DriverPhase, SourceFailure, SourceFailureKind};
use anyhow::{anyhow, Result};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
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
const PER_DSN_IDLE_LIMIT:usize=2;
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
struct Pool {
    active:Arc<Semaphore>,
    idle:Mutex<VecDeque<Idle>>,
    enabled:bool,
}
impl Pool {
    fn new(enabled:bool)->Self{
        Self{active:Arc::new(Semaphore::new(ACTIVE_LIMIT)),idle:Mutex::new(VecDeque::new()),enabled}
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
        if idle.iter().filter(|v|v.key==key).count()>=PER_DSN_IDLE_LIMIT{
            if let Some(i)=idle.iter().position(|v|v.key==key){idle.remove(i);}
        }
        if idle.len()>=IDLE_LIMIT{idle.pop_front();}
        idle.push_back(Idle{key,entry});
    }
}
fn pool()->&'static Pool{
    static P:OnceLock<Pool>=OnceLock::new();
    P.get_or_init(||Pool::new(std::env::var("MAP_POSTGIS_POOL").as_deref()!=Ok("0")))
}

pub(crate) struct Lease {
    // On any exit without recycle, Entry drops before admission is released.
    entry:Option<Entry>,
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
    let p=pool();
    let budget=deadline.min(Deadline::now()+CONNECT_TIMEOUT);
    timeout_at(budget,async{
        let wait_stage=crate::observability::Stage::start("postgis_pool_wait");
        let permit=p.active.clone().acquire_owned().await.map_err(|_|anyhow!("PostGIS connection admission closed"))?;
        wait_stage.finish("ok");
        if p.enabled {
            if let Some(entry)=p.take(dsn){
                return Ok(Lease{entry:Some(entry),_permit:permit,key:Some(dsn.into()),pool:p,reused:true});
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
        Ok(Lease{entry:Some(Entry{client,driver,created,last_used:created}),
            _permit:permit,key:p.enabled.then(||dsn.into()),pool:p,reused:false})
    }).await.map_err(|_|SourceFailure(SourceFailureKind::ConnectionUnavailable))?
}

#[cfg(test)]
mod tests{
    use super::*;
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
