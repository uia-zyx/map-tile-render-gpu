//! Native immutable full-feature archive read path. No helper process or
//! PostgreSQL at render time. SQLite is the local spatial index, not a server.
use anyhow::{bail,ensure,Context,Result};
use libloading::Library;
use map_tile_render_gpu::sources::ZoomSelection;
use serde::Deserialize;
use serde_json::{Map,Value};
use std::{collections::BTreeMap,ffi::{c_char,c_int,c_void,CString},fs,path::{Path,PathBuf},ptr,sync::{Arc,Mutex,OnceLock,atomic::{AtomicU64,Ordering}},time::{Duration,Instant,SystemTime}};
type Db=*mut c_void;
type Stmt=*mut c_void;
type Destructor=Option<unsafe extern "C" fn(*mut c_void)>;
const OK:c_int=0;
const ROW:c_int=100;
const DONE:c_int=101;
const MAX_OUTPUT:usize=32*1024*1024;
const MAX_FEATURES:usize=20_000;
const MAX_SCAN:usize=200_000;
const MAX_IDLE:usize=16;
const READ_TIMEOUT:Duration=Duration::from_secs(12);

struct Api{
    _library:Library,
    open:unsafe extern "C" fn(*const c_char,*mut Db,c_int,*const c_char)->c_int,
    close:unsafe extern "C" fn(Db)->c_int,
    prepare:unsafe extern "C" fn(Db,*const c_char,c_int,*mut Stmt,*mut *const c_char)->c_int,
    finalize:unsafe extern "C" fn(Stmt)->c_int,
    step:unsafe extern "C" fn(Stmt)->c_int,
    bind_i64:unsafe extern "C" fn(Stmt,c_int,i64)->c_int,
    bind_f64:unsafe extern "C" fn(Stmt,c_int,f64)->c_int,
    bind_text:unsafe extern "C" fn(Stmt,c_int,*const c_char,c_int,Destructor)->c_int,
    col_type:unsafe extern "C" fn(Stmt,c_int)->c_int,
    col_i64:unsafe extern "C" fn(Stmt,c_int)->i64,
    col_text:unsafe extern "C" fn(Stmt,c_int)->*const u8,
    col_bytes:unsafe extern "C" fn(Stmt,c_int)->c_int,
    progress:unsafe extern "C" fn(Db,c_int,Option<unsafe extern "C" fn(*mut c_void)->c_int>,*mut c_void),
    limit:unsafe extern "C" fn(Db,c_int,c_int)->c_int,
    busy:unsafe extern "C" fn(Db,c_int)->c_int,
}
impl Api{
    fn load()->Result<Self>{unsafe{
        // Fixed system library, never loaded from request data.
        #[cfg(target_os="linux")]const NAME:&str="libsqlite3.so.0";
        #[cfg(target_os="macos")]const NAME:&str="libsqlite3.dylib";
        #[cfg(target_os="windows")]const NAME:&str="sqlite3.dll";
        #[cfg(not(any(target_os="linux",target_os="macos",target_os="windows")))]const NAME:&str="libsqlite3.so";
        let l=Library::new(NAME).context("system SQLite runtime required for full-feature vector archives")?;
        let version=*l.get::<unsafe extern "C" fn()->c_int>(b"sqlite3_libversion_number\0")?;
        let v=version();ensure!((3_031_000..4_000_000).contains(&v),"SQLite >=3.31 <4 required");
        let threadsafe=*l.get::<unsafe extern "C" fn()->c_int>(b"sqlite3_threadsafe\0")?;ensure!(threadsafe()!=0,"thread-safe SQLite runtime required");
        macro_rules! sym{($n:literal)=>{*l.get(concat!($n,"\0").as_bytes())?}}
        Ok(Self{open:sym!("sqlite3_open_v2"),close:sym!("sqlite3_close_v2"),prepare:sym!("sqlite3_prepare_v2"),finalize:sym!("sqlite3_finalize"),step:sym!("sqlite3_step"),bind_i64:sym!("sqlite3_bind_int64"),bind_f64:sym!("sqlite3_bind_double"),bind_text:sym!("sqlite3_bind_text"),col_type:sym!("sqlite3_column_type"),col_i64:sym!("sqlite3_column_int64"),col_text:sym!("sqlite3_column_text"),col_bytes:sym!("sqlite3_column_bytes"),progress:sym!("sqlite3_progress_handler"),limit:sym!("sqlite3_limit"),busy:sym!("sqlite3_busy_timeout"),_library:l})
    }}
}
static API:OnceLock<Option<Api>>=OnceLock::new();
fn api()->Result<&'static Api>{API.get_or_init(||Api::load().ok()).as_ref().context("native SQLite runtime unavailable or incompatible")}

#[derive(Clone,Debug,PartialEq,Eq)]
struct Fingerprint{len:u64,modified:SystemTime,#[cfg(unix)]dev:u64,#[cfg(unix)]ino:u64}
fn fingerprint(path:&Path)->Result<Fingerprint>{
    let m=fs::metadata(path)?;ensure!(m.is_file(),"invalid vector archive");
    // A published archive never has a writer journal/WAL. Do not silently
    // attach stale or operator-mutated sidecars to an immutable snapshot.
    for suffix in ["-wal","-shm","-journal"]{
        let mut p=path.as_os_str().to_os_string();p.push(suffix);ensure!(!Path::new(&p).exists(),"vector archive has writer sidecar");
    }
    #[cfg(unix)]use std::os::unix::fs::MetadataExt;
    Ok(Fingerprint{len:m.len(),modified:m.modified()?,#[cfg(unix)]dev:m.dev(),#[cfg(unix)]ino:m.ino()})
}
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest{format:String,complete:bool,scope:String,feature_count:u64,bounds:Option<[f64;4]>,revision:String,archive_id:String}
fn manifest_valid(m:&Manifest)->bool{
    m.format=="rustmap-full-vector-v1"&&m.complete&&m.scope=="all_available_filtered_source_rows"
        &&!m.revision.is_empty()&&m.revision.len()<=128&&m.archive_id.starts_with("snapshot-")&&m.archive_id.len()<=96
        &&m.bounds.is_none_or(|b|b.iter().all(|v|v.is_finite())&&b[0]<=b[2]&&b[1]<=b[3])&&(m.feature_count==0)==m.bounds.is_none()
}
struct Conn{api:&'static Api,db:Db,deadline:Box<Instant>,manifest:Option<Manifest>}
// A connection is leased exclusively, never concurrently used. NOMUTEX
// permits sequential access from different blocking worker threads.
unsafe impl Send for Conn {}
impl Drop for Conn{fn drop(&mut self){unsafe{(self.api.progress)(self.db,0,None,ptr::null_mut());(self.api.close)(self.db);}}}
unsafe extern "C" fn deadline_check(user:*mut c_void)->c_int{
    if user.is_null(){return 1;}
    i32::from(Instant::now()>=*(user as *const Instant))
}
impl Conn{
    fn open(path:&Path)->Result<Self>{
        let a=api()?;let name=CString::new(path.to_str().context("archive path must be UTF-8")?)?;
        let mut db=ptr::null_mut();
        // READONLY | NOMUTEX; no URI parameters, create or extension loading.
        let status=unsafe{(a.open)(name.as_ptr(),&mut db,0x1|0x8000|0x01000000,ptr::null())};
        if status!=OK||db.is_null(){if !db.is_null(){unsafe{(a.close)(db);}}bail!("native vector archive open failed");}
        let mut c=Self{api:a,db,deadline:Box::new(Instant::now()+READ_TIMEOUT),manifest:None};
        unsafe{
            ensure!((a.busy)(db,250)==OK,"native SQLite busy configuration failed");
            (a.limit)(db,0,MAX_OUTPUT as c_int); // SQLITE_LIMIT_LENGTH
            (a.limit)(db,1,64*1024); // SQL text
            (a.limit)(db,2,256); // columns
            (a.limit)(db,4,16); // compound SELECT
            (a.limit)(db,7,0); // ATTACH databases
            (a.progress)(db,10000,Some(deadline_check),(&mut *c.deadline as *mut Instant).cast());
        }
        c.exec("PRAGMA query_only=ON")?;c.exec("PRAGMA trusted_schema=OFF")?;
        // Explicit per-connection cap, independent of any persisted DB
        // cache hint. No writable pager, mmap or unbounded temp sorter.
        c.exec("PRAGMA cache_size=-2048")?;c.exec("PRAGMA mmap_size=0")?;
        {
            let mut s=c.prepare("PRAGMA journal_mode")?;
            ensure!(s.next()?&&s.text(0,32)?==b"delete"&&!s.next()?,"unexpected archive journal mode");
        }
        // Reject unrelated SQLite files and unexpected views/schema. The
        // static writer creates these exact tables under the sealed format.
        {
            let mut s=c.prepare("SELECT name,type,sql FROM sqlite_master WHERE name IN ('metadata','layers','features','spatial') ORDER BY name")?;
            let expect=[("features","CREATE TABLE features(id INTEGER PRIMARY KEY,layer INTEGER NOT NULL,properties TEXT NOT NULL,geometry TEXT NOT NULL,ewkb BLOB NOT NULL)"),("layers","CREATE TABLE layers(id INTEGER PRIMARY KEY,name TEXT UNIQUE NOT NULL,fields TEXT NOT NULL,count INTEGER NOT NULL)"),("metadata","CREATE TABLE metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL)"),("spatial","CREATE VIRTUAL TABLE spatial USING rtree(id,minx,maxx,miny,maxy,minlayer,maxlayer)")];
            for (name,sql) in expect{ensure!(s.next()?&&s.text(0,64)?==name.as_bytes()&&s.text(1,16)?==b"table"&&s.text(2,2048)?==sql.as_bytes(),"unexpected vector archive schema");}
            ensure!(!s.next()?,"unexpected archive table");
        }
        let m={
            let mut s=c.prepare("SELECT value FROM metadata WHERE key='manifest'")?;
            ensure!(s.next()?,"unsealed vector archive");
            let m:Manifest=serde_json::from_slice(s.text(0,64*1024)?)?;
            ensure!(!s.next()?&&manifest_valid(&m),"invalid sealed vector archive manifest");m
        };
        c.manifest=Some(m);Ok(c)
    }
    fn reset_deadline(&mut self){*self.deadline=Instant::now()+READ_TIMEOUT;}
    fn prepare(&self,sql:&str)->Result<Statement<'_>>{
        let sql=CString::new(sql)?;let mut stmt=ptr::null_mut();
        let code=unsafe{(self.api.prepare)(self.db,sql.as_ptr(),-1,&mut stmt,ptr::null_mut())};
        if code!=OK||stmt.is_null(){if !stmt.is_null(){unsafe{(self.api.finalize)(stmt);}}bail!("invalid native vector archive query");}
        Ok(Statement{api:self.api,stmt,texts:Vec::new(),_conn:self})
    }
    fn exec(&self,sql:&str)->Result<()>{let mut s=self.prepare(sql)?;while s.next()?{}Ok(())}
    fn layer(&self,name:&str,fields:&[String])->Result<(i64,BTreeMap<String,String>,u64)>{
        let mut s=self.prepare("SELECT id,fields,count FROM layers WHERE name=?1")?;s.text_bind(1,name)?;
        ensure!(s.next()?,"unknown sealed vector layer");
        let id=s.integer(0)?;let contract:BTreeMap<String,String>=serde_json::from_slice(s.text(1,64*1024)?)?;
        let count=s.integer(2)?;ensure!(id>0&&id<=128&&count>=0&&!s.next()?,"invalid vector archive layer");
        ensure!(contract.len()==fields.len()&&fields.iter().all(|f|contract.get(f).is_some_and(|v|matches!(v.as_str(),"String"|"Number"|"Boolean"|"Other"))),"immutable vector archive attribute contract");
        Ok((id,contract,count as u64))
    }
}
struct Statement<'a>{api:&'static Api,stmt:Stmt,texts:Vec<CString>,_conn:&'a Conn}
impl Drop for Statement<'_>{fn drop(&mut self){unsafe{(self.api.finalize)(self.stmt);}}}
impl Statement<'_>{
    fn next(&mut self)->Result<bool>{match unsafe{(self.api.step)(self.stmt)}{ROW=>Ok(true),DONE=>Ok(false),_=>bail!("native archive query failed or exceeded deadline")}}
    fn integer(&self,i:c_int)->Result<i64>{ensure!(unsafe{(self.api.col_type)(self.stmt,i)}==1,"invalid archive integer");Ok(unsafe{(self.api.col_i64)(self.stmt,i)})}
    fn text(&self,i:c_int,cap:usize)->Result<&[u8]>{
        ensure!(unsafe{(self.api.col_type)(self.stmt,i)}==3,"invalid archive text");
        let p=unsafe{(self.api.col_text)(self.stmt,i)};let n=unsafe{(self.api.col_bytes)(self.stmt,i)};
        ensure!(n>=0&&n as usize<=cap&&!p.is_null(),"archive row exceeds byte limit");
        Ok(unsafe{std::slice::from_raw_parts(p,n as usize)})
    }
    fn text_bind(&mut self,i:c_int,v:&str)->Result<()>{
        let v=CString::new(v)?;let code=unsafe{(self.api.bind_text)(self.stmt,i,v.as_ptr(),-1,None)};
        ensure!(code==OK,"archive query parameter rejected");self.texts.push(v);Ok(())
    }
    fn int_bind(&mut self,i:c_int,v:i64)->Result<()>{ensure!(unsafe{(self.api.bind_i64)(self.stmt,i,v)}==OK,"archive int parameter rejected");Ok(())}
    fn float_bind(&mut self,i:c_int,v:f64)->Result<()>{ensure!(v.is_finite()&&unsafe{(self.api.bind_f64)(self.stmt,i,v)}==OK,"archive bbox parameter rejected");Ok(())}
}
struct Idle{path:PathBuf,key:Fingerprint,connection:Conn}
static IDLE:OnceLock<Mutex<Vec<Idle>>>=OnceLock::new();
static OPENED:AtomicU64=AtomicU64::new(0);
static REUSED:AtomicU64=AtomicU64::new(0);
static READS:AtomicU64=AtomicU64::new(0);
fn idle()->&'static Mutex<Vec<Idle>>{IDLE.get_or_init(||Mutex::new(Vec::new()))}
struct Lease{path:PathBuf,key:Fingerprint,connection:Option<Conn>}
impl Lease{
    fn get(path:&Path)->Result<Self>{
        let key=fingerprint(path)?;
        let existing={
            let mut pool=idle().lock().map_err(|_|anyhow::anyhow!("archive pool unavailable"))?;
            pool.retain(|i|i.path!=path||i.key==key);
            pool.iter().rposition(|i|i.path==path&&i.key==key).map(|i|pool.swap_remove(i).connection)
        };
        let mut connection=match existing{Some(c)=>{REUSED.fetch_add(1,Ordering::Relaxed);c},None=>{let c=Conn::open(path)?;OPENED.fetch_add(1,Ordering::Relaxed);c}};connection.reset_deadline();
        ensure!(fingerprint(path)?==key,"sealed archive changed during open");
        Ok(Self{path:path.to_owned(),key,connection:Some(connection)})
    }
    fn conn(&self)->&Conn{self.connection.as_ref().expect("lease owns connection")}
    fn finish(mut self)->Result<()>{
        ensure!(fingerprint(&self.path)?==self.key,"sealed archive changed during read");
        let connection=self.connection.take().context("archive lease closed")?;
        let mut pool=idle().lock().map_err(|_|anyhow::anyhow!("archive pool unavailable"))?;
        if pool.len()>=MAX_IDLE{pool.remove(0);}
        pool.push(Idle{path:self.path.clone(),key:self.key.clone(),connection});Ok(())
    }
}
static PERMITS:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
async fn permit()->Result<tokio::sync::OwnedSemaphorePermit>{
    Ok(tokio::time::timeout(Duration::from_secs(2),PERMITS.get_or_init(||Arc::new(tokio::sync::Semaphore::new(16))).clone().acquire_owned()).await??)
}
pub(super) async fn inspect(path:&Path,name:&str,fields:&[String])->Result<super::vector_mbtiles::Metadata>{
    let p=path.to_owned();let name=name.to_owned();let fields=fields.to_vec();let permit=permit().await?;
    tokio::task::spawn_blocking(move||{
        let _permit=permit;let lease=Lease::get(&p)?;let c=lease.conn();
        let (_,contract,count)=c.layer(&name,&fields)?;let m=c.manifest.as_ref().context("missing manifest")?;
        ensure!(count<=m.feature_count,"invalid archive feature count");
        let metadata=super::vector_mbtiles::Metadata{min_zoom:0,max_zoom:22,fields:contract,full_features:true,feature_count:Some(count),bounds:m.bounds,archive_id:Some(m.archive_id.clone()),archive_revision:Some(m.revision.clone())};
        ensure!(fingerprint(&p)?==lease.key,"sealed archive changed during inspection");
        // Metadata inspection of a staging archive must not retain an open
        // handle across its atomic rename (especially on Windows).
        drop(lease);Ok(metadata)
    }).await?
}
fn selected(props:&Map<String,Value>,zoom:Option<&ZoomSelection>)->bool{
    let Some(zoom)=zoom else{return true;};
    let value=if let Some(v)=props.get(&zoom.field){Some(v)}else{
        let keys=zoom.field.split('.').collect::<Vec<_>>();
        if keys.len()>4||keys.iter().any(|k|k.is_empty()){None}else{
            keys.first().and_then(|k|props.get(*k)).and_then(|v|keys.iter().skip(1).try_fold(v,|v,k|v.as_object()?.get(*k)))
        }
    };
    (value.and_then(Value::as_str).is_some_and(|v|zoom.exceptions.iter().any(|e|e==v)))!=zoom.default
}
pub(super) async fn fetch(path:&Path,settings:&super::vector_mbtiles::Settings,bbox:[f64;4],zoom:Option<ZoomSelection>)->Result<geojson::GeoJson>{
    let p=path.to_owned();let settings=settings.clone();let permit=permit().await?;
    tokio::task::spawn_blocking(move||{
        let _permit=permit;ensure!(bbox.iter().all(|v|v.is_finite())&&bbox[0]<=bbox[2]&&bbox[1]<=bbox[3],"invalid vector archive bbox");
        let lease=Lease::get(&p)?;let c=lease.conn();let m=c.manifest.as_ref().context("missing manifest")?;
        let saved=settings.metadata.as_ref().context("missing saved archive metadata")?;
        ensure!(saved.archive_id.as_deref()==Some(m.archive_id.as_str())&&saved.archive_revision.as_deref()==Some(m.revision.as_str()),"sealed vector archive identity changed; reload explicitly");
        let (ident,contract,count)=c.layer(&settings.layer,&settings.fields)?;
        ensure!(contract==saved.fields&&Some(count)==saved.feature_count,"sealed vector layer identity changed");
        let mut rows=Vec::new();let mut size=64usize;let mut scanned=0usize;
        {
            // R-tree first, no unbounded sort/materialization. Stable ID
            // ordering is restored for the bounded selected collection only.
            let mut q=c.prepare("SELECT f.id,f.properties,f.geometry FROM spatial AS s CROSS JOIN features AS f ON f.id=s.id WHERE s.minlayer<=?1 AND s.maxlayer>=?1 AND s.minx<=?2 AND s.maxx>=?3 AND s.miny<=?4 AND s.maxy>=?5 AND f.layer=?1 LIMIT ?6")?;
            q.int_bind(1,ident)?;q.float_bind(2,bbox[2])?;q.float_bind(3,bbox[0])?;q.float_bind(4,bbox[3])?;q.float_bind(5,bbox[1])?;
            let scan_limit=if zoom.is_some(){MAX_SCAN}else{MAX_FEATURES};q.int_bind(6,(scan_limit+1) as i64)?;
            while q.next()?{
                scanned+=1;ensure!(scanned<=scan_limit&&Instant::now()<*c.deadline,"vector archive candidate budget exceeded");
                let id=q.integer(0)?;ensure!(id>0,"invalid vector feature identity");
                let raw_props=q.text(1,MAX_OUTPUT)?;
                let props:Map<String,Value>=serde_json::from_slice(raw_props)?;
                ensure!(props.len()==contract.len()&&props.keys().all(|k|contract.contains_key(k)),"invalid vector archive attribute contract");
                if !selected(&props,zoom.as_ref()){continue;}
                let raw_geometry=q.text(2,MAX_OUTPUT)?;
                size=size.checked_add(raw_props.len()+raw_geometry.len()+128).context("vector archive byte limit overflow")?;
                ensure!(rows.len()<MAX_FEATURES&&size<=MAX_OUTPUT,"vector archive feature/byte budget exceeded");
                let geometry:geojson::Geometry=serde_json::from_slice(raw_geometry)?;
                rows.push((id,geojson::Feature{bbox:None,geometry:Some(geometry),id:None,properties:Some(props),foreign_members:None}));
            }
        }
        rows.sort_unstable_by_key(|r|r.0);ensure!(rows.windows(2).all(|w|w[0].0!=w[1].0),"duplicate vector archive feature identity");
        let result=geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:rows.into_iter().map(|r|r.1).collect(),foreign_members:None});
        lease.finish()?;READS.fetch_add(1,Ordering::Relaxed);Ok(result)
    }).await?
}
pub(super) fn stats()->Value{serde_json::json!({"native_sqlite":true,"opened":OPENED.load(Ordering::Relaxed),"pool_reuses":REUSED.load(Ordering::Relaxed),"completed_reads":READS.load(Ordering::Relaxed),"idle_handles":idle().lock().map(|p|p.len()).unwrap_or(0),"active_limit":16,"idle_limit":MAX_IDLE,"sqlite_page_cache_kib_per_handle":2048})}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn zoom_filter_matches_literal_and_nested_string_contract(){
        let props=serde_json::json!({"kind":"road","tag":{"class":"primary"},"tag.class":"literal","n":7}).as_object().unwrap().clone();
        let mut z=ZoomSelection{field:"tag.class".into(),default:false,exceptions:vec!["literal".into()]};assert!(selected(&props,Some(&z)));z.exceptions=vec!["primary".into()];assert!(!selected(&props,Some(&z)));
        z.field="n".into();z.exceptions=vec!["7".into()];assert!(!selected(&props,Some(&z)));z.default=true;assert!(selected(&props,Some(&z)));
    }
}
