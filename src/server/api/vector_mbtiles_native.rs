//! Native read-only MBTiles SQLite and MVT decoder. No Python or JSON
//! serialization round-trip in the tile path.
use anyhow::{bail,ensure,Context,Result};
use libloading::Library;
use super::{Metadata,Settings,scalar_type,accepts,path_ok};
use map_tile_render_gpu::tile::Tile;
use geozero::mvt::{Message,Tile as MvtTile,tile};
use std::io::Read;
use serde::Deserialize;
use serde_json::{Map,Value};
use std::{collections::BTreeMap,ffi::{c_char,c_int,c_void,CString},fs,path::{Path,PathBuf},ptr,sync::{Arc,Mutex,OnceLock,atomic::{AtomicU64,Ordering}},time::{Duration,Instant,SystemTime}};
type Db=*mut c_void;
type Stmt=*mut c_void;
type Destructor=Option<unsafe extern "C" fn(*mut c_void)>;
const OK:c_int=0;
const ROW:c_int=100;
const DONE:c_int=101;
const MAX_OUTPUT:usize=8*1024*1024;
const MAX_BLOB:usize=2*1024*1024;
const MAX_VERTICES:usize=250_000;
const MAX_FEATURES:usize=20_000;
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
    bind_text:unsafe extern "C" fn(Stmt,c_int,*const c_char,c_int,Destructor)->c_int,
    col_type:unsafe extern "C" fn(Stmt,c_int)->c_int,
    col_i64:unsafe extern "C" fn(Stmt,c_int)->i64,
    col_blob:unsafe extern "C" fn(Stmt,c_int)->*const u8,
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
        let l=Library::new(NAME).context("system SQLite runtime required for vector MBTiles")?;
        let version=*l.get::<unsafe extern "C" fn()->c_int>(b"sqlite3_libversion_number\0")?;
        let v=version();ensure!((3_031_000..4_000_000).contains(&v),"SQLite >=3.31 <4 required");
        let threadsafe=*l.get::<unsafe extern "C" fn()->c_int>(b"sqlite3_threadsafe\0")?;ensure!(threadsafe()!=0,"thread-safe SQLite runtime required");
        macro_rules! sym{($n:literal)=>{*l.get(concat!($n,"\0").as_bytes())?}}
        Ok(Self{open:sym!("sqlite3_open_v2"),close:sym!("sqlite3_close_v2"),prepare:sym!("sqlite3_prepare_v2"),finalize:sym!("sqlite3_finalize"),step:sym!("sqlite3_step"),bind_i64:sym!("sqlite3_bind_int64"),bind_text:sym!("sqlite3_bind_text"),col_type:sym!("sqlite3_column_type"),col_i64:sym!("sqlite3_column_int64"),col_blob:sym!("sqlite3_column_blob"),col_text:sym!("sqlite3_column_text"),col_bytes:sym!("sqlite3_column_bytes"),progress:sym!("sqlite3_progress_handler"),limit:sym!("sqlite3_limit"),busy:sym!("sqlite3_busy_timeout"),_library:l})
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
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Schema{Flat,Normalized}
impl Schema{
 fn zoom_sql(self,reverse:bool)->&'static str{match(self,reverse){
  (Self::Flat,false)=>"SELECT zoom_level FROM tiles ORDER BY zoom_level COLLATE BINARY LIMIT 1",
  (Self::Flat,true)=>"SELECT zoom_level FROM tiles ORDER BY zoom_level COLLATE BINARY DESC LIMIT 1",
  (Self::Normalized,false)=>"SELECT zoom_level FROM map ORDER BY zoom_level COLLATE BINARY LIMIT 1",
  (Self::Normalized,true)=>"SELECT zoom_level FROM map ORDER BY zoom_level COLLATE BINARY DESC LIMIT 1",
 }}
 fn sample_sql(self)->&'static str{match self{
  Self::Flat=>"SELECT tile_data FROM tiles ORDER BY zoom_level COLLATE BINARY LIMIT 1",
  Self::Normalized=>"SELECT i.tile_data,typeof(m.tile_id),length(CAST(m.tile_id AS BLOB)) FROM map AS m LEFT JOIN images AS i ON i.tile_id COLLATE BINARY=m.tile_id COLLATE BINARY ORDER BY m.zoom_level COLLATE BINARY LIMIT 1",
 }}
 fn tile_sql(self)->&'static str {match self{
  Self::Flat=>"SELECT tile_data FROM tiles WHERE zoom_level COLLATE BINARY=?1 AND tile_column COLLATE BINARY=?2 AND tile_row COLLATE BINARY=?3 LIMIT 2",
  // Read only the indexed physical tables. The conventional public tiles VIEW
  // is never executed, even when it contains arbitrary SQL or functions.
  Self::Normalized=>"SELECT i.tile_data,typeof(m.tile_id),length(CAST(m.tile_id AS BLOB)) FROM map AS m LEFT JOIN images AS i ON i.tile_id COLLATE BINARY=m.tile_id COLLATE BINARY WHERE m.zoom_level COLLATE BINARY=?1 AND m.tile_column COLLATE BINARY=?2 AND m.tile_row COLLATE BINARY=?3 LIMIT 2",
 }}
}
fn revision(key:&Fingerprint)->String{
 use sha2::{Digest,Sha256};
 let mut h=Sha256::new();h.update(b"external-mbtiles-file-v1");h.update(key.len.to_le_bytes());
 let elapsed=key.modified.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
 h.update(elapsed.as_secs().to_le_bytes());h.update(elapsed.subsec_nanos().to_le_bytes());
 #[cfg(unix)]{h.update(key.dev.to_le_bytes());h.update(key.ino.to_le_bytes());}
 h.finalize().iter().map(|b|format!("{b:02x}")).collect::<String>()
}
pub(super) fn verify_revision(path:&Path,expected:&str)->Result<()>{
 let path=path_ok(path,false)?;ensure!(revision(&fingerprint(&path)?)==expected,"external MBTiles changed; restart or reload configured archive");Ok(())
}
struct Conn{api:&'static Api,db:Db,deadline:Box<Instant>,metadata:Option<Map<String,Value>>,schema:Schema,derived_min:Option<u8>,derived_max:Option<u8>}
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
        let mut c=Self{api:a,db,deadline:Box::new(Instant::now()+READ_TIMEOUT),metadata:None,schema:Schema::Flat,derived_min:None,derived_max:None};
        unsafe{
            ensure!((a.busy)(db,250)==OK,"native SQLite busy configuration failed");
            (a.limit)(db,0,(MAX_BLOB+4096) as c_int); // SQLITE_LIMIT_LENGTH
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
        c.schema=c.check_schema()?;
        let mut metadata=Map::new();
        {
            let mut s=c.prepare("SELECT name,value FROM metadata LIMIT 65")?;
            while s.next()?{
                let key=std::str::from_utf8(s.text(0,128)?)?.to_owned();
                let value=std::str::from_utf8(s.text(1,128*1024)?)?.to_owned();
                ensure!(metadata.len()<64&&!metadata.contains_key(&key),"duplicate or excessive MBTiles metadata");
                metadata.insert(key,Value::String(value));
            }
        }
        // MBTiles 1.3 makes zoom metadata optional. Query the two indexed
        // physical extrema only once per connection, never scan tile blobs.
        if !metadata.contains_key("minzoom"){c.derived_min=Some(c.zoom_extreme(false)?);}
        if !metadata.contains_key("maxzoom"){c.derived_max=Some(c.zoom_extreme(true)?);}
        c.metadata=Some(metadata); Ok(c)
    }
    fn check_schema(&self)->Result<Schema> {
       use std::collections::BTreeSet;
       let mut tables=BTreeSet::new(); let mut count=0;let mut tiles_view=false;
       let mut s=self.prepare("SELECT name,type,sql FROM sqlite_master LIMIT 65")?;
       while s.next()?{
           count+=1;ensure!(count<=64,"excessive archive schema");
           let name=std::str::from_utf8(s.text(0,1024)?)?;
           let typ=s.text(1,16)?;
           if typ==b"view"&&name=="tiles"{ensure!(!tiles_view,"duplicate tiles view");tiles_view=true;continue;}
           ensure!(typ==b"table"||typ==b"index","unsupported MBTiles schema");
           if typ==b"table"&&!name.starts_with("sqlite_"){
               let sql=std::str::from_utf8(s.text(2,8192)?)?.trim_start().to_ascii_uppercase();
               ensure!(sql.starts_with("CREATE TABLE"),"unsupported MBTiles table");
               tables.insert(name.to_owned());
           }
       }
       let schema=if !tiles_view&&tables==BTreeSet::from(["metadata".to_owned(),"tiles".to_owned()]){Schema::Flat}
        else if tables==BTreeSet::from(["metadata".to_owned(),"map".to_owned(),"images".to_owned()]){Schema::Normalized}
        else{bail!("unexpected MBTiles tables")};
       self.check_columns("PRAGMA table_xinfo(metadata)",&["name","value"])?;
       let key=["zoom_level","tile_column","tile_row"];
       match schema{
        Schema::Flat=>{
         self.check_columns("PRAGMA table_xinfo(tiles)",&["zoom_level","tile_column","tile_row","tile_data"])?;
         self.check_unique("PRAGMA index_list(tiles)",&key)?;
        },
        Schema::Normalized=>{
         self.check_columns("PRAGMA table_xinfo(map)",&["zoom_level","tile_column","tile_row","tile_id"])?;
         self.check_columns("PRAGMA table_xinfo(images)",&["tile_id","tile_data"])?;
         self.check_unique("PRAGMA index_list(map)",&key)?;
         self.check_unique("PRAGMA index_list(images)",&["tile_id"])?;
        }
       }
       Ok(schema)
    }
    fn check_columns(&self,query:&str,expected:&[&str])->Result<()>{
       use std::collections::BTreeSet;
       let mut s=self.prepare(query)?;let mut cols=BTreeSet::new();
       while s.next()?{ensure!(cols.len()<expected.len()&&s.integer(6)?==0,"unsupported MBTiles table columns");cols.insert(std::str::from_utf8(s.text(1,128)?)?.to_owned());}
       ensure!(cols==expected.iter().map(|s|s.to_string()).collect(),"unexpected MBTiles columns");Ok(())
    }
    fn check_unique(&self,query:&str,expected:&[&str])->Result<()>{
       let mut s=self.prepare(query)?;let mut indexed=false;let mut count=0;
       while s.next()?{
           count+=1;ensure!(count<=64,"excessive MBTiles indexes");
           if s.integer(2)?!=1||s.integer(4)?!=0{continue;}
           let name=std::str::from_utf8(s.text(1,1024)?)?;
           let mut q=self.prepare("SELECT name,cid,key,coll FROM pragma_index_xinfo(?1) ORDER BY seqno")?;q.text_bind(1,name)?;
           let mut keys=Vec::new();let mut n=0;let mut ordinary=true;
           while q.next()?{n+=1;ensure!(n<=16,"excessive MBTiles index columns");if q.integer(2)?!=0{if q.integer(1)?<0||!q.text(3,128)?.eq_ignore_ascii_case(b"BINARY"){ordinary=false;continue;}keys.push(std::str::from_utf8(q.text(0,128)?)?.to_owned());}}
           if ordinary&&keys.iter().map(String::as_str).eq(expected.iter().copied()){indexed=true;}
       }
       ensure!(indexed,"indexed MBTiles unique key required");Ok(())
    }
    fn image_bytes(&self,t:Option<Tile>,xyz:bool)->Result<Option<Vec<u8>>>{
       let mut q=self.prepare(if t.is_some(){self.schema.tile_sql()}else{self.schema.sample_sql()})?;
       if let Some(t)=t{
           let row=if xyz{t.y as i64}else{(1i64<<t.z)-1-t.y as i64};
           q.int_bind(1,t.z as i64)?;q.int_bind(2,t.x as i64)?;q.int_bind(3,row)?;
       }
       if !q.next()?{return Ok(None);}
       if self.schema==Schema::Normalized{ensure!(matches!(q.text(1,16)?,b"text"|b"blob"|b"integer")&&(1..=256).contains(&q.integer(2)?),"invalid normalized MBTiles tile ID");}
       let bytes=q.blob(0,MAX_BLOB)?.to_vec();ensure!(!q.next()?,"duplicate MBTiles tile");Ok(Some(bytes))
    }
    fn zoom_extreme(&self,reverse:bool)->Result<u8>{
       let mut s=self.prepare(self.schema.zoom_sql(reverse))?;
       ensure!(s.next()?,"missing MBTiles zoom metadata for empty archive");
       let z=s.integer(0)?;ensure!((0..=22).contains(&z),"invalid MBTiles stored zoom");
       Ok(z as u8)
    }
    fn reset_deadline(&mut self){*self.deadline=Instant::now()+READ_TIMEOUT;}
    fn prepare(&self,sql:&str)->Result<Statement<'_>>{
        let sql=CString::new(sql)?;let mut stmt=ptr::null_mut();
        let code=unsafe{(self.api.prepare)(self.db,sql.as_ptr(),-1,&mut stmt,ptr::null_mut())};
        if code!=OK||stmt.is_null(){if !stmt.is_null(){unsafe{(self.api.finalize)(stmt);}}bail!("invalid native vector archive query");}
        Ok(Statement{api:self.api,stmt,texts:Vec::new(),_conn:self})
    }
    fn exec(&self,sql:&str)->Result<()>{let mut s=self.prepare(sql)?;while s.next()?{}Ok(())}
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
    fn blob(&self,i:c_int,cap:usize)->Result<&[u8]>{
        ensure!(unsafe{(self.api.col_type)(self.stmt,i)}==4,"invalid archive BLOB");
        let p=unsafe{(self.api.col_blob)(self.stmt,i)};let n=unsafe{(self.api.col_bytes)(self.stmt,i)};
        ensure!(n>0&&n as usize<=cap&&!p.is_null(),"archive tile exceeds byte limit");
        Ok(unsafe{std::slice::from_raw_parts(p,n as usize)})
    }
    fn text_bind(&mut self,i:c_int,v:&str)->Result<()>{
        let v=CString::new(v)?;let code=unsafe{(self.api.bind_text)(self.stmt,i,v.as_ptr(),-1,None)};
        ensure!(code==OK,"archive query parameter rejected");self.texts.push(v);Ok(())
    }
    fn int_bind(&mut self,i:c_int,v:i64)->Result<()>{ensure!(unsafe{(self.api.bind_i64)(self.stmt,i,v)}==OK,"archive int parameter rejected");Ok(())}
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
        ensure!(fingerprint(path)?==key,"MBTiles file changed during open");
        Ok(Self{path:path.to_owned(),key,connection:Some(connection)})
    }
    fn conn(&self)->&Conn{self.connection.as_ref().expect("lease owns connection")}
    fn finish(mut self)->Result<()>{
        ensure!(fingerprint(&self.path)?==self.key,"MBTiles file changed during read");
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

// The selected layer contract is validated on each newly opened file and
// compared to the loaded project metadata before every tile read.
fn zoom(v:&Value)->Result<u8>{
    let n=match v {Value::String(s)=>{ensure!(!s.is_empty()&&s.len()<=2&&s.bytes().all(|c|c.is_ascii_digit()),"invalid MBTiles zoom");s.parse::<u64>()?},Value::Number(n)=>n.as_u64().context("invalid MBTiles zoom")?,_=>bail!("invalid MBTiles zoom")};
    ensure!(n<=22,"invalid MBTiles zoom");Ok(n as u8)
}
struct UniqueJson(Value);
impl<'de> Deserialize<'de> for UniqueJson{
 fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error>{
  struct V;impl<'de> serde::de::Visitor<'de> for V{
   type Value=UniqueJson;
   fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result{f.write_str("JSON without duplicate keys")}
   fn visit_bool<E:serde::de::Error>(self,v:bool)->std::result::Result<Self::Value,E>{Ok(UniqueJson(Value::Bool(v)))}
   fn visit_i64<E:serde::de::Error>(self,v:i64)->std::result::Result<Self::Value,E>{Ok(UniqueJson(Value::from(v)))}
   fn visit_u64<E:serde::de::Error>(self,v:u64)->std::result::Result<Self::Value,E>{Ok(UniqueJson(Value::from(v)))}
   fn visit_f64<E:serde::de::Error>(self,v:f64)->std::result::Result<Self::Value,E>{Ok(UniqueJson(Value::from(v)))}
   fn visit_str<E:serde::de::Error>(self,v:&str)->std::result::Result<Self::Value,E>{Ok(UniqueJson(Value::from(v)))}
   fn visit_unit<E:serde::de::Error>(self)->std::result::Result<Self::Value,E>{Ok(UniqueJson(Value::Null))}
   fn visit_none<E:serde::de::Error>(self)->std::result::Result<Self::Value,E>{Ok(UniqueJson(Value::Null))}
   fn visit_seq<A:serde::de::SeqAccess<'de>>(self,mut a:A)->std::result::Result<Self::Value,A::Error>{let mut out=Vec::new();while let Some(v)=a.next_element::<UniqueJson>()?{out.push(v.0);}Ok(UniqueJson(Value::Array(out)))}
   fn visit_map<A:serde::de::MapAccess<'de>>(self,mut a:A)->std::result::Result<Self::Value,A::Error>{let mut out=Map::new();while let Some((k,v))=a.next_entry::<String,UniqueJson>()?{if out.insert(k,v.0).is_some(){return Err(serde::de::Error::custom("duplicate JSON key"));}}Ok(UniqueJson(Value::Object(out)))}
  }d.deserialize_any(V)
 }
}
fn metadata(c:&Conn,settings:&Settings)->Result<(Metadata,bool)>{
 let m=c.metadata.as_ref().context("missing MBTiles metadata")?;
 ensure!(m.get("format").and_then(Value::as_str).is_some_and(|s|s.eq_ignore_ascii_case("pbf")),"vector MBTiles format must be pbf");
 let scheme=m.get("scheme").and_then(Value::as_str).unwrap_or("tms");
 ensure!(scheme.eq_ignore_ascii_case("tms")||scheme.eq_ignore_ascii_case("xyz"),"invalid MBTiles scheme");
 let mut lo=if let Some(v)=m.get("minzoom"){zoom(v)?}else{c.derived_min.context("missing minzoom")?};let mut hi=if let Some(v)=m.get("maxzoom"){zoom(v)?}else{c.derived_max.context("missing maxzoom")?};
 ensure!(lo<=hi,"invalid archive zoom");
 let bounds=if let Some(b)=m.get("bounds").and_then(Value::as_str){let bounds=b.split(',').map(str::parse::<f64>).collect::<std::result::Result<Vec<_>,_>>()?;
 ensure!(bounds.len()==4&&bounds.iter().all(|v|v.is_finite())&&-180.<=bounds[0]&&bounds[0]<bounds[2]&&bounds[2]<=180.&&-85.051129<=bounds[1]&&bounds[1]<bounds[3]&&bounds[3]<=85.051129,"invalid archive bounds");Some([bounds[0],bounds[1],bounds[2],bounds[3]])}else{None};
 let doc=serde_json::from_str::<UniqueJson>(m.get("json").and_then(Value::as_str).context("missing vector MBTiles JSON")?)?.0;
 let layers=doc.get("vector_layers").and_then(Value::as_array).context("missing vector layers")?;
 ensure!(!layers.is_empty()&&layers.len()<=64,"invalid vector layers");
 let mut names=std::collections::BTreeSet::new();let mut selected=None;
 for l in layers{let id=l.get("id").and_then(Value::as_str).context("missing layer ID")?;ensure!(valid_name(id)&&names.insert(id),"invalid vector layer ID");if id==settings.layer{selected=Some(l);}}
 let layer=selected.context("selected vector layer missing")?;
 let fields=layer.get("fields").and_then(Value::as_object).context("selected vector fields missing")?;ensure!(fields.len()<=512,"excessive vector fields");
 let mut chosen=BTreeMap::new();for name in &settings.fields{let typ=fields.get(name).and_then(Value::as_str).context("selected vector field missing")?;ensure!(matches!(typ,"String"|"Number"|"Boolean"),"unsupported vector field type");chosen.insert(name.clone(),typ.to_owned());}
 if let Some(v)=layer.get("minzoom"){lo=lo.max(zoom(v)?);}if let Some(v)=layer.get("maxzoom"){hi=hi.min(zoom(v)?);}ensure!(lo<=hi,"invalid layer zoom");
 Ok((Metadata{min_zoom:lo,max_zoom:hi,fields:chosen,full_features:false,feature_count:None,bounds,archive_id:None,archive_revision:None},scheme.eq_ignore_ascii_case("xyz")))
}
fn valid_name(s:&str)->bool{!s.is_empty()&&s.len()<=128&&!s.chars().any(|c|c<' ')}
pub(super) async fn inspect(path:&Path,settings:&Settings)->Result<Metadata>{
 let p=path_ok(path,false)?;let settings=settings.clone();let permit=permit().await?;
 tokio::task::spawn_blocking(move||{let _permit=permit;let lease=Lease::get(&p)?;let (mut meta,_)=metadata(lease.conn(),&settings)?;meta.archive_revision=Some(revision(&lease.key));lease.finish()?;Ok(meta)}).await?
}
pub(super) async fn discover(path:&Path)->Result<super::ArchiveDiscovery>{
 let p=path_ok(path,false)?;let permit=permit().await?;
 tokio::task::spawn_blocking(move||{
  let _permit=permit;let lease=Lease::get(&p)?;let c=lease.conn();let m=c.metadata.as_ref().context("missing MBTiles metadata")?;
  let format=m.get("format").and_then(Value::as_str).context("missing MBTiles format")?.to_ascii_lowercase();
  let title=m.get("name").and_then(Value::as_str).filter(|s|valid_name(s)).map(str::to_owned);
  let discovery=if format=="pbf"{
   let doc=serde_json::from_str::<UniqueJson>(m.get("json").and_then(Value::as_str).context("missing vector MBTiles JSON")?)?.0;
   let layers=doc.get("vector_layers").and_then(Value::as_array).context("missing vector layers")?;
   ensure!(!layers.is_empty()&&layers.len()<=64,"invalid vector layers");
   let mut settings=Vec::new();
   for layer in layers{
    let id=layer.get("id").and_then(Value::as_str).context("missing MBTiles layer ID")?;
    let fields=layer.get("fields").and_then(Value::as_object).context("missing MBTiles fields")?;
    // Only the operator's explicitly mounted catalog is eligible for
    // automatic field discovery. No silent truncation/unsupported field types.
    ensure!(fields.len()<=128&&fields.iter().all(|(k,v)|valid_name(k)&&v.as_str().is_some_and(|t|matches!(t,"String"|"Number"|"Boolean"))),"unsupported declared vector fields");
    let mut entry=Settings{layer:id.to_owned(),fields:fields.keys().cloned().collect(),filter:None,metadata:None,full_features:false,expected_archive_id:None,expected_revision:None};
    let (mut meta,_)=metadata(c,&entry)?;meta.archive_revision=Some(revision(&lease.key));entry.metadata=Some(meta);
    settings.push(entry);
   }
   super::ArchiveDiscovery::Vector{title,layers:settings}
  }else if matches!(format.as_str(),"png"|"jpg"|"jpeg"|"webp"){
   // Only the indexed physical tables are queried, including normalized
   // raster archives. No GDAL driver or stored SQLite VIEW is executed.
   let scheme=m.get("scheme").and_then(Value::as_str).unwrap_or("tms");
   ensure!(scheme.eq_ignore_ascii_case("tms")||scheme.eq_ignore_ascii_case("xyz"),"invalid raster MBTiles scheme");
   let lo=if let Some(v)=m.get("minzoom"){zoom(v)?}else{c.derived_min.context("missing minzoom")?};
   let hi=if let Some(v)=m.get("maxzoom"){zoom(v)?}else{c.derived_max.context("missing maxzoom")?};
   ensure!(lo<=hi,"invalid archive zoom");
   let bounds=if let Some(b)=m.get("bounds").and_then(Value::as_str){
    let b=b.split(',').map(str::parse::<f64>).collect::<std::result::Result<Vec<_>,_>>()?;
    ensure!(b.len()==4&&b.iter().all(|n|n.is_finite())&&-180.<=b[0]&&b[0]<b[2]&&b[2]<=180.&&-85.051129<=b[1]&&b[1]<b[3]&&b[3]<=85.051129,"invalid archive bounds");Some([b[0],b[1],b[2],b[3]])
   }else{None};
   let sample=c.image_bytes(None,false)?.context("missing raster tile sample")?;
   let img=super::super::raster_mbtiles_decode::decode(&sample,&format)?;
   if let Some(size)=m.get("tile_size").or_else(||m.get("tileSize")){ensure!(size.as_str().and_then(|v|v.parse::<u32>().ok())==Some(img.width()),"raster metadata tile size disagrees with image");}
   super::ArchiveDiscovery::Raster{title,metadata:super::RasterMetadata{format,min_zoom:lo,max_zoom:hi,bounds,tile_size:img.width(),xyz:scheme.eq_ignore_ascii_case("xyz"),revision:revision(&lease.key)}}
  }else{bail!("unsupported MBTiles format")};
  lease.finish()?;Ok(discovery)
 }).await?
}
// Counts: nontransparent present, fully transparent present, missing within
// declared/unknown coverage, outside declared/native coverage. A transparent
// stored tile is a valid observation, never conflated with a missing tile.
pub(super) async fn raster_tiles(path:&Path,meta:&super::RasterMetadata,tile:Tile,native_size:bool,display:Option<map_tile_render_gpu::raster_display::RasterDisplaySettings>)->Result<(Vec<u8>,[u16;4])>{
 let p=path_ok(path,false)?;let meta=meta.clone();let permit=permit().await?;
 tokio::task::spawn_blocking(move||{
  let _permit=permit;
  ensure!(!native_size||!tile.is_metatile(),"native-size raster requires a single XYZ tile");
  let lease=Lease::get(&p)?;ensure!(revision(&lease.key)==meta.revision,"external raster MBTiles changed; restart or reload configured archive");
  let c=lease.conn();let output_size=if native_size{meta.tile_size}else{256};let span=tile.span() as u32;
  let mut result=image::RgbaImage::new(output_size*span,output_size*span);
  let mut coverage=[0u16;4];
  for dy in 0..span{for dx in 0..span{
   let t=Tile::new(tile.z,tile.x+dx,tile.y+dy)?;
   let present=if (meta.min_zoom..=meta.max_zoom).contains(&t.z){c.image_bytes(Some(t),meta.xyz)?}else{None};
   if let Some(blob)=present{
    let mut img=super::super::raster_mbtiles_decode::decode(&blob,&meta.format)?;
    ensure!(img.dimensions()==(meta.tile_size,meta.tile_size),"raster MBTiles variable/mismatched dimensions");
    coverage[if img.pixels().any(|p|p[3]!=0){0}else{1}]+=1;
    if output_size!=meta.tile_size{img=super::super::raster_mbtiles_decode::downsample_2(&img)?;}
    if let Some(settings)=&display{super::super::raster_mbtiles_decode::display(&mut img,settings)?;}
    image::imageops::replace(&mut result,&img,(dx*output_size) as i64,(dy*output_size) as i64);
   }else{
    let outside=!(meta.min_zoom..=meta.max_zoom).contains(&t.z)||meta.bounds.is_some_and(|b|{let a=t.lonlat_bounds(0.);a[2]<=b[0]||a[0]>=b[2]||a[3]<=b[1]||a[1]>=b[3]});
    coverage[if outside{3}else{2}]+=1;
   }
  }}
  lease.finish()?;
  let mut png=std::io::Cursor::new(Vec::new());
  image::DynamicImage::ImageRgba8(result).write_to(&mut png,image::ImageFormat::Png)?;
  Ok((png.into_inner(),coverage))
 }).await?
}
fn uncompressed(blob:&[u8])->Result<Vec<u8>>{
 ensure!(!blob.is_empty()&&blob.len()<=MAX_BLOB,"invalid vector tile size");
 if blob.starts_with(&[0x1f,0x8b]){
   // bufread single-member decoder exposes any trailing bytes.
   let mut z=flate2::bufread::GzDecoder::new(blob);let mut out=Vec::new();
   z.by_ref().take(MAX_OUTPUT as u64+1).read_to_end(&mut out)?;
   ensure!(!out.is_empty()&&out.len()<=MAX_OUTPUT&&z.get_ref().is_empty(),"gzip tile exceeds budget or has trailing data");
   Ok(out)
 }else{Ok(blob.to_vec())}
}
// Bounded framing preflight. Prost decodes fields, but limiting repeated
// embedded message counts *before* allocating their structs prevents a
// tiny malicious payload of zero-byte messages from expanding to GBs.
fn varint(bytes:&mut &[u8])->Result<u64>{
 let mut v=0;for i in 0..10{let (&b,rest)=bytes.split_first().context("malformed protobuf varint")?;*bytes=rest;ensure!(i<9||b<=1,"malformed protobuf varint");v|=((b&127) as u64)<<(7*i);if b<128{return Ok(v);}}bail!("invalid protobuf varint")
}
fn frame<'a>(bytes:&mut &'a [u8])->Result<(u32,u8,&'a [u8],u64)>{
 let key=varint(bytes)?;ensure!(key>>3>0&&key>>3<1<<29,"invalid protobuf field");let f=(key>>3) as u32;let w=(key&7) as u8;
 if w==0{return Ok((f,w,&[],varint(bytes)?));}
 let n=match w{1=>8,5=>4,2=>usize::try_from(varint(bytes)?)?,_=>bail!("unsupported protobuf wire type")};
 ensure!(n<=bytes.len(),"truncated protobuf field");let (v,r)=bytes.split_at(n);*bytes=r;Ok((f,w,v,0))
}
fn preflight(mut b:&[u8])->Result<()> {
 let mut layer_count=0;let mut top_count=0;let mut total_features=0;let mut total_values=0;let mut total_commands=0;let mut total_tags=0;
 while !b.is_empty(){let(f,w,mut l,_)=frame(&mut b)?;top_count+=1;ensure!(top_count<=128,"excessive tile fields");if f!=3{continue;}ensure!(w==2&&layer_count<64,"invalid MVT layer framing");layer_count+=1;let(mut name,mut version,mut extent,mut keys)=(false,false,false,0);
  while !l.is_empty(){let(f,w,mut v,n)=frame(&mut l)?;match f{
   1=>{ensure!(!name&&w==2&&v.len()<=128,"invalid MVT layer name");name=true;},
   15=>{ensure!(!version&&w==0&&n==2,"unsupported MVT version");version=true;},
   5=>{ensure!(!extent&&w==0&&(1..=16384).contains(&n),"invalid MVT extent");extent=true;},
   3=>{keys+=1;ensure!(w==2&&keys<=512&&v.len()<=128,"excessive MVT keys");},
   4=>{total_values+=1;ensure!(w==2&&total_values<=MAX_FEATURES,"excessive MVT values");let(mut cnt,mut last)=(0,0);while !v.is_empty(){let(k,t,d,n)=frame(&mut v)?;cnt+=1;last=k;ensure!(cnt==1&&match k{1=>t==2&&d.len()<=2048,2=>t==5,3=>t==1,4..=6=>t==0,7=>t==0&&n<=1,_=>false},"invalid MVT scalar");}ensure!(cnt==1&&last>0,"invalid MVT scalar");},
   2=>{total_features+=1;ensure!(w==2&&total_features<=MAX_FEATURES,"excessive MVT features");let(mut typ,mut geom,mut tags,mut id,mut cnt)=(false,false,false,false,0);while !v.is_empty(){let(k,t,mut d,n)=frame(&mut v)?;cnt+=1;ensure!(cnt<=16,"excessive MVT feature fields");match k{
    1=>{ensure!(!id&&t==0,"invalid MVT ID");id=true;},
    3=>{ensure!(!typ&&t==0&&(1..=3).contains(&n),"invalid MVT geometry kind");typ=true;},
    2|4=>{let flag=if k==2{&mut tags}else{&mut geom};ensure!(!*flag&&t==2,"invalid MVT packed array");*flag=true;let mut count=0;while !d.is_empty(){ensure!(varint(&mut d)?<=u32::MAX as u64,"MVT parameter exceeds u32");count+=1;}
      if k==2{total_tags+=count;ensure!(count<=1024&&total_tags<=500_000,"excessive MVT tags");}else{total_commands+=count;ensure!(total_commands<=MAX_VERTICES*3,"excessive MVT geometry commands");}},
    _=>{}
   }}ensure!(typ&&geom,"missing MVT geometry");},
   _=>{}
  }}ensure!(name&&version,"missing MVT name/version");
 }Ok(())
}
fn scalar(v:&tile::Value)->Result<Value>{
 let x=if let Some(s)=v.string_value.as_ref(){ensure!(s.len()<=2048&&!s.chars().any(|c|c<' '),"invalid MVT string");Value::String(s.clone())}else if let Some(f)=v.float_value{Value::from(f as f64)}else if let Some(f)=v.double_value{Value::from(f)}else if let Some(n)=v.int_value{Value::from(n)}else if let Some(n)=v.uint_value{Value::from(n)}else if let Some(n)=v.sint_value{Value::from(n)}else if let Some(b)=v.bool_value{Value::Bool(b)}else{bail!("invalid MVT scalar")};
 ensure!(scalar_type(&x).is_some(),"invalid MVT scalar range");Ok(x)
}
struct Commands<'a>{rest:&'a [u32],x:i64,y:i64,extent:i64,tile:Tile}
impl Commands<'_>{
 fn take(&mut self,expected:u32,exact:Option<u32>)->Result<usize>{let (&raw,r)=self.rest.split_first().context("missing MVT command")?;self.rest=r;let n=raw>>3;ensure!(raw&7==expected&&n>0&&exact.is_none_or(|v|n==v),"invalid MVT geometry command");Ok(n as usize)}
 fn points(&mut self,n:usize,budget:&mut usize)->Result<Vec<[i64;2]>>{ensure!(n<=self.rest.len()/2&&n<=*budget,"MVT vertex budget exceeded");*budget-=n;let mut out=Vec::with_capacity(n);for p in self.rest[..n*2].chunks_exact(2){let zig=|n:u32|((n>>1) as i64)^-((n&1) as i64);self.x+=zig(p[0]);self.y+=zig(p[1]);ensure!((-self.extent..=2*self.extent).contains(&self.x)&&(-self.extent..=2*self.extent).contains(&self.y),"MVT buffer exceeds one tile");out.push([self.x,self.y]);}self.rest=&self.rest[n*2..];Ok(out)}
 fn lonlat(&self,p:[i64;2])->Result<Vec<f64>>{let n=(1u64<<self.tile.z) as f64;let x=(self.tile.x as f64+p[0] as f64/self.extent as f64)/n;let y=(self.tile.y as f64+p[1] as f64/self.extent as f64)/n;ensure!((0.0..=1.0).contains(&x)&&(0. ..=1.).contains(&y),"MVT buffered wrap unsupported");Ok(vec![x*360.-180.,(std::f64::consts::PI*(1.-2.*y)).sinh().atan().to_degrees()])}
}
fn geometry(f:&tile::Feature,extent:u32,t:Tile,budget:&mut usize)->Result<geojson::Value>{
 let mut c=Commands{rest:&f.geometry,x:0,y:0,extent:extent as i64,tile:t};
 let typ=f.r#type.context("MVT geometry type missing")?;
 use geojson::Value::*;
 if typ==1{let n=c.take(1,None)?;let points=c.points(n,budget)?;ensure!(c.rest.is_empty(),"unexpected MVT point commands");let mut ll=points.into_iter().map(|p|c.lonlat(p)).collect::<Result<Vec<_>>>()?;return Ok(if ll.len()==1{Point(ll.remove(0))}else{MultiPoint(ll)});}
 ensure!(typ==2||typ==3,"unsupported MVT geometry");
 let mut lines=Vec::new();let mut polygons:Vec<Vec<Vec<Vec<f64>>>>=Vec::new();
 while !c.rest.is_empty(){let n=c.take(1,Some(1))?;let mut pts=c.points(n,budget)?;let n=c.take(2,None)?;pts.extend(c.points(n,budget)?);
  if typ==3{ensure!((3..=10000).contains(&pts.len()),"invalid MVT ring length");c.take(7,Some(1))?;pts.push(pts[0]);let area:i64=pts.windows(2).map(|p|p[0][0]*p[1][1]-p[1][0]*p[0][1]).sum();ensure!(area!=0,"degenerate MVT ring");let ring=pts.into_iter().map(|p|c.lonlat(p)).collect::<Result<Vec<_>>>()?;if area>0{polygons.push(vec![ring]);}else{polygons.last_mut().context("MVT hole without exterior")?.push(ring);}}
  else{ensure!(pts.len()>=2,"invalid MVT line");lines.push(pts.into_iter().map(|p|c.lonlat(p)).collect::<Result<Vec<_>>>()?);}
 }
 if typ==2{ensure!(!lines.is_empty(),"empty MVT line");Ok(if lines.len()==1{LineString(lines.remove(0))}else{MultiLineString(lines)})}else{ensure!(!polygons.is_empty(),"empty MVT polygon");Ok(if polygons.len()==1{Polygon(polygons.remove(0))}else{MultiPolygon(polygons)})}
}
fn decode(blob:&[u8],settings:&Settings,t:Tile,contract:&Metadata)->Result<geojson::GeoJson>{
 let pbf=uncompressed(blob)?;preflight(&pbf)?;let decoded=MvtTile::decode(pbf.as_slice()).context("invalid MVT Tile message")?;
 let mut names=std::collections::BTreeSet::new();let mut selected=None;
 for layer in &decoded.layers{ensure!(valid_name(&layer.name)&&names.insert(layer.name.as_str()),"duplicate or invalid MVT layer");if layer.name==settings.layer{selected=Some(layer);}}
 let mut features=Vec::new();let mut budget=MAX_VERTICES;let mut output_bytes=0usize;
 if let Some(layer)=selected{
 let extent=layer.extent.unwrap_or(4096);
 let mut keys=std::collections::BTreeSet::new();ensure!(layer.keys.iter().all(|k|valid_name(k)&&keys.insert(k)),"duplicate or invalid MVT key");
 for f in &layer.features{ensure!(f.tags.len()%2==0,"malformed MVT tags");let mut props=Map::new();let mut seen=std::collections::BTreeSet::new();
  for pair in f.tags.chunks_exact(2){let k=layer.keys.get(pair[0] as usize).context("invalid MVT key index")?;let v=layer.values.get(pair[1] as usize).context("invalid MVT value index")?;ensure!(seen.insert(pair[0]),"duplicate MVT feature key");if let Some(typ)=contract.fields.get(k){let value=scalar(v)?;ensure!(scalar_type(&value)==Some(typ.as_str()),"MVT property type mismatch");output_bytes+=k.len()+value.as_str().map_or(24,str::len)+16;props.insert(k.clone(),value);}}
  let before=budget;let g=geometry(f,extent,t,&mut budget)?;output_bytes+=(before-budget)*64+96;ensure!(output_bytes<=MAX_OUTPUT,"vector MBTiles decoded budget exceeded");
  if settings.filter.as_ref().is_none_or(|f|accepts(f,&props)){features.push(geojson::Feature{geometry:Some(geojson::Geometry::new(g)),properties:Some(props),..Default::default()});}
 }
 }
 Ok(geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{features,bbox:None,foreign_members:None}))
}
pub(super) async fn fetch(path:&Path,settings:&Settings,t:Tile)->Result<geojson::GeoJson>{
 let p=path_ok(path,false)?;let settings=settings.clone();let permit=permit().await?;
 tokio::task::spawn_blocking(move||{
 let _permit=permit;let lease=Lease::get(&p)?;let c=lease.conn();let (contract,xyz)=metadata(c,&settings)?;let saved=settings.metadata.as_ref().context("missing saved vector metadata")?;
 ensure!(saved.archive_revision.as_ref().is_none_or(|v|*v==revision(&lease.key)),"external MBTiles changed; restart or reload configured archive");
 ensure!(contract.min_zoom==saved.min_zoom&&contract.max_zoom==saved.max_zoom&&contract.fields==saved.fields&&contract.bounds==saved.bounds&&(contract.min_zoom..=contract.max_zoom).contains(&t.z),"vector MBTiles metadata changed or zoom invalid");
 let data=if let Some(bytes)=c.image_bytes(Some(t),xyz)?{decode(&bytes,&settings,t,&contract)?}else{geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{features:vec![],bbox:None,foreign_members:None})};
 lease.finish()?;READS.fetch_add(1,Ordering::Relaxed);Ok(data)
 }).await?
}

#[cfg(test)]
mod tests{
 use super::*;
 fn settings()->Settings{Settings{layer:"selected".into(),fields:vec!["kind".into(),"rank".into()],filter:None,metadata:None,full_features:false,expected_archive_id:None,expected_revision:None}}
 fn equal(a:&Value,b:&Value)->bool{match(a,b){(Value::Number(a),Value::Number(b))=>match(a.as_f64(),b.as_f64()){(Some(x),Some(y))=>(x-y).abs()<=1e-11,_=>false},(Value::Array(a),Value::Array(b))=>a.len()==b.len()&&a.iter().zip(b).all(|(a,b)|equal(a,b)),(Value::Object(a),Value::Object(b))=>a.len()==b.len()&&a.iter().all(|(k,v)|b.get(k).is_some_and(|x|equal(v,x))),_=>a==b}}
 #[cfg(unix)]fn cpu_ms()->f64{unsafe{let mut all=0.;for who in [libc::RUSAGE_SELF,libc::RUSAGE_CHILDREN]{let mut r:libc::rusage=std::mem::zeroed();if libc::getrusage(who,&mut r)==0{all+=(r.ru_utime.tv_sec+r.ru_stime.tv_sec) as f64*1000.+(r.ru_utime.tv_usec+r.ru_stime.tv_usec) as f64/1000.;}}all}}
 #[cfg(not(unix))]fn cpu_ms()->f64{0.}
 fn legacy(p:&Path,t:Tile)->Result<geojson::GeoJson>{
   let out=std::process::Command::new("python3").arg("-I").arg("-c").arg(include_str!("vector_mbtiles.py")).arg("tile").arg(p).arg("selected").arg("[\"kind\",\"rank\"]").arg(t.z.to_string()).arg(t.x.to_string()).arg(t.y.to_string()).output()?;
   ensure!(out.status.success(),"legacy test oracle failed");Ok(std::str::from_utf8(&out.stdout)?.parse()?)
 }
 #[tokio::test(flavor="multi_thread",worker_threads=8)]
 async fn native_legacy_real_fixture()->Result<()>{
   let Ok(path)=std::env::var("RUSTMAP_MBTILES_BENCH_FIXTURE") else{return Ok(());};let p=PathBuf::from(path);
   let mut s=settings();s.metadata=Some(inspect(&p,&s).await?);
   // same archive, coordinates, selected attributes and decode work
   let t=Tile::new(2,1,1)?;
   let a=fetch(&p,&s,t).await?;let b=legacy(&p,t)?;
   ensure!(equal(&serde_json::to_value(a)?,&serde_json::to_value(b)?),"legacy/native geometry differs");
   for workers in [1,2,4,8]{
    let mut measurements=Vec::new();
    for native in [false,true]{
     let start=Instant::now();let cpu_before=cpu_ms();let mut tasks=Vec::new();
     for _ in 0..workers{let p=p.clone();let s=s.clone();tasks.push(tokio::spawn(async move{let mut times=Vec::new();for _ in 0..8{let begin=Instant::now();if native{let _=fetch(&p,&s,t).await?;}else{let p=p.clone();tokio::task::spawn_blocking(move||legacy(&p,t)).await??;}times.push(begin.elapsed().as_secs_f64()*1000.);}Ok::<_,anyhow::Error>(times)}));}
     let mut times=Vec::new();for task in tasks{times.extend(task.await??);}times.sort_by(f64::total_cmp);measurements.push((start.elapsed().as_secs_f64()*1000.,times[times.len()/2],times[(times.len()-1)*95/100],cpu_ms()-cpu_before));
    }
    println!("MBTILES_BENCH workers={workers} legacy_wall_ms={:.3} legacy_p50={:.3} legacy_p95={:.3} native_wall_ms={:.3} native_p50={:.3} native_p95={:.3} legacy_cpu_ms={:.3} native_cpu_ms={:.3}",measurements[0].0,measurements[0].1,measurements[0].2,measurements[1].0,measurements[1].1,measurements[1].2,measurements[0].3,measurements[1].3);
   }
   for name in ["bad_command","bad_tags","bad_hole","gzip_tail"]{let variant=p.with_file_name(format!("{name}.mbtiles"));let mut settings=s.clone();settings.metadata=Some(inspect(&variant,&settings).await?);ensure!(fetch(&variant,&settings,t).await.is_err(),"malformed fixture accepted");}
   let normalized=p.with_file_name("normalized.mbtiles");let mut normalized_settings=s.clone();normalized_settings.metadata=Some(inspect(&normalized,&normalized_settings).await?);
   assert_eq!(normalized_settings.metadata.as_ref().unwrap().bounds,Some([-90.,-66.,90.,66.]));
   assert!(equal(&serde_json::to_value(fetch(&normalized,&normalized_settings,t).await?)?,&serde_json::to_value(legacy(&p,t)?)?));
   for name in ["broken_reference","long_id"]{let variant=p.with_file_name(format!("{name}.mbtiles"));let mut settings=normalized_settings.clone();settings.metadata=Some(inspect(&variant,&settings).await?);ensure!(fetch(&variant,&settings,t).await.is_err(),"invalid normalized reference accepted");}
   for name in ["view","unindexed","unsafe_index","unsafe_view","invalid_zoom","invalid_bounds"]{let variant=p.with_file_name(format!("{name}.mbtiles"));ensure!(inspect(&variant,&s).await.is_err(),"unsafe schema accepted");}
   println!("MBTILES_NATIVE_FIXTURE_PASS opened={} reused={} reads={}",OPENED.load(Ordering::Relaxed),REUSED.load(Ordering::Relaxed),READS.load(Ordering::Relaxed));Ok(())
 }
}
