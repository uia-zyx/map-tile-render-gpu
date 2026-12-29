//! Opt-in local Byte RGB(A) optimization. A distro-owned GDAL binding runs
//! out of process, so driver faults, timeouts and cancellation cannot hang the
//! server. No libGDAL ABI assumptions, no dependency on the SDK feature.
use crate::source_failure::{SourceFailure,SourceFailureKind};
use anyhow::{anyhow,ensure,Result};
use std::{path::Path,process::Stdio,sync::{Mutex,OnceLock},time::{Duration,Instant}};
use tokio::{io::{AsyncReadExt,AsyncWriteExt},process::{Child,ChildStdin,ChildStdout,Command},sync::Semaphore,time::timeout};
const MAX_BYTES:usize=32*1024*1024;
const MAX_TEMP:u64=256*1024*1024;
const DEADLINE:Duration=Duration::from_secs(30);
const IDLE:Duration=Duration::from_secs(28); // child exits independently at 30s
const MAX_JOBS:usize=64;
const PYTHON:&str="/usr/bin/python3";
const SCRIPT:&str=include_str!("raster_rgb_worker.py");
const TARGET:&str="rustmap_raster_worker";
struct Pool{slots:Semaphore,idle:Mutex<Vec<Worker>>}
fn pool()->&'static Pool{
    static POOL:OnceLock<Pool>=OnceLock::new();
    POOL.get_or_init(||{
        let cpus=std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1);
        let cpus=std::env::var("MAP_CPU_THREADS").ok().and_then(|v|v.parse::<usize>().ok()).filter(|v|*v>0).map_or(cpus,|v|cpus.min(v));
        Pool{slots:Semaphore::new(cpus.clamp(1,2)),idle:Mutex::new(Vec::new())}
    })
}
struct Worker{child:Child,input:ChildStdin,output:ChildStdout,temp:tempfile::TempDir,jobs:usize,last:Instant}
impl Drop for Worker{
    fn drop(&mut self){let _=self.child.start_kill();}
}
pub(super) struct Output{pub raw:Vec<u8>,pub png:Vec<u8>}
fn generic()->anyhow::Error{anyhow!("native GDAL raster worker failed")}
fn read_header(h:[u8;12])->([u8;4],usize,usize){
    (h[..4].try_into().unwrap(),u32::from_be_bytes(h[4..8].try_into().unwrap()) as usize,u32::from_be_bytes(h[8..].try_into().unwrap()) as usize)
}
async fn monitor(temp:&Path)->Result<()> {
    // Same hard staging limits as the previous GDAL CLI. /vsimem is additionally
    // bounded by the child's address-space limit and exact output frame sizes.
    loop{
        tokio::time::sleep(Duration::from_millis(25)).await;
        let mut dirs=vec![temp.to_path_buf()];let mut bytes=0u64;let mut files=0usize;
        while let Some(dir)=dirs.pop(){
            let mut entries=tokio::fs::read_dir(dir).await.map_err(|_|generic())?;
            while let Some(entry)=entries.next_entry().await.map_err(|_|generic())?{
                files+=1;let ty=entry.file_type().await.map_err(|_|generic())?;
                if ty.is_dir(){dirs.push(entry.path());}else{
                    match entry.metadata().await{Ok(m)=>bytes=bytes.saturating_add(m.len()),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>continue,Err(_)=>return Err(generic())}
                }
                ensure!(files<=512&&bytes<=MAX_TEMP,"native GDAL raster staging exceeds budget");
            }
        }
    }
}
impl Worker{
    async fn start()->Result<Option<Self>>{
        let temp=tempfile::tempdir()?;
        let mut cmd=Command::new(PYTHON);
        cmd.args(["-I","-c",SCRIPT,"--persistent"])
            .env("GDAL_CACHEMAX","64").env("GDAL_NUM_THREADS","1").env("GDAL_PAM_ENABLED","NO")
            .env("CPL_TMPDIR",temp.path()).env("PROJ_NETWORK","OFF")
            .env("OPENBLAS_NUM_THREADS","1").env("OMP_NUM_THREADS","1")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        let mut child=match cmd.spawn(){Ok(c)=>c,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),Err(_)=>return Err(generic())};
        let input=child.stdin.take().ok_or_else(generic)?;let mut output=child.stdout.take().ok_or_else(generic)?;
        let mut header=[0u8;12];output.read_exact(&mut header).await.map_err(|_|generic())?;
        let (magic,version,reserved)=read_header(header);
        if magic==*b"UNSP"&&version==0&&reserved==0{return Ok(None);}
        ensure!(magic==*b"RGHI"&&(3060200..4000000).contains(&version)&&reserved==0,"invalid native GDAL worker startup");
        tracing::debug!(target:TARGET,version,pid=child.id().unwrap_or(0),"native_rgb_worker_ready");
        Ok(Some(Self{child,input,output,temp,jobs:0,last:Instant::now()}))
    }
    fn reusable(&mut self)->bool{self.jobs<MAX_JOBS&&self.last.elapsed()<IDLE&&matches!(self.child.try_wait(),Ok(None))}
    async fn exchange(&mut self,request:&[u8],size:u32,raw:bool,on_warp:&(impl Fn()+Sync+Send),on_derive:&(impl Fn()+Sync+Send))->Result<Option<Output>>{
        self.input.write_all(request).await.map_err(|_|generic())?;
        self.input.flush().await.map_err(|_|generic())?;
        let mut header=[0u8;12];self.output.read_exact(&mut header).await.map_err(|_|generic())?;
        let (magic,a,b)=read_header(header);
        self.jobs+=1;self.last=Instant::now();
        if magic==*b"UNSP"&&a==0&&b==0{return Ok(None);}
        ensure!(magic==*b"RGGO"&&a==0&&b==0,"invalid native GDAL warp stage");on_warp();
        self.output.read_exact(&mut header).await.map_err(|_|generic())?;
        let (magic,a,b)=read_header(header);
        ensure!(magic==*b"RGPN"&&a==0&&b==0,"invalid native GDAL derive stage");on_derive();
        self.output.read_exact(&mut header).await.map_err(|_|generic())?;
        let (magic,nraw,npng)=read_header(header);
        ensure!(magic==*b"RGW1"&&nraw<=MAX_BYTES&&(24..=MAX_BYTES).contains(&npng)&&(raw||nraw==0),"invalid native GDAL raster frame");
        let mut raw=vec![0u8;nraw];let mut png=vec![0u8;npng];
        self.output.read_exact(&mut raw).await.map_err(|_|generic())?;
        self.output.read_exact(&mut png).await.map_err(|_|generic())?;
        ensure!(raw.is_empty()||raw.starts_with(b"II*\0")||raw.starts_with(b"MM\0*"),"invalid native GDAL raw TIFF");
        ensure!(png.starts_with(b"\x89PNG\r\n\x1a\n")&&u32::from_be_bytes(png[16..20].try_into()?)==size&&u32::from_be_bytes(png[20..24].try_into()?)==size,"invalid native GDAL PNG tile");
        self.last=Instant::now();
        Ok(Some(Output{raw,png}))
    }
}
/// None means explicitly unsupported; a real failure must not be hidden by a
/// second CLI warp. Deadline includes admission, worker launch and transfer.
/// No internal job queue/payloads: the existing bounded render admission owns
/// request concurrency; callers hold only one semaphore wait until deadline.
pub(super) async fn render(path:&Path,bounds:[f64;4],size:u32,want_raw:bool,on_warp:impl Fn()+Sync+Send,on_derive:impl Fn()+Sync+Send)->Result<Option<Output>>{
    if !cfg!(target_os="linux")||std::env::var("MAP_RASTER_RGB_NATIVE").ok().as_deref()!=Some("1"){return Ok(None);}
    let Some(path)=path.to_str() else{return Ok(None)};
    if !path.to_ascii_lowercase().ends_with(".tif")&&!path.to_ascii_lowercase().ends_with(".tiff"){return Ok(None);}
    let mut args=vec![path.to_owned()];args.extend(bounds.into_iter().map(|v|v.to_string()));args.push(size.to_string());args.push(if want_raw{"1"}else{"0"}.into());
    let mut request=serde_json::to_vec(&args)?;request.push(b'\n');
    if request.len()>64*1024{return Ok(None);}
    let p=pool();
    timeout(DEADLINE,async{
        let _slot=p.slots.acquire().await.map_err(|_|generic())?;
        let cached={p.idle.lock().map_err(|_|generic())?.pop()};
        let cached=cached.and_then(|mut w|if w.reusable(){Some(w)}else{None});
        let mut worker=match cached{Some(w)=>w,None=>match Worker::start().await?{Some(w)=>w,None=>return Ok(None)}};
        // If this future is cancelled or times out while the child is in use,
        // Worker is still owned here, never in the pool: Drop kills it.
        let temp=worker.temp.path().to_path_buf();
        let result=tokio::select!{r=worker.exchange(&request,size,want_raw,&on_warp,&on_derive)=>r,m=monitor(&temp)=>{m?;return Err(generic())}}?;
        if result.is_some(){tracing::debug!(target:TARGET,size,pid=worker.child.id().unwrap_or(0),"native_rgb_worker_render");}
        if worker.reusable(){p.idle.lock().map_err(|_|generic())?.push(worker);}
        Ok(result)
    }).await.map_err(|_|SourceFailure(SourceFailureKind::RasterTimeout))?
}
