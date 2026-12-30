//! Optional NVIDIA compute backend. The only server raster path in CUDA mode
//! launches the PTX kernel through the installed host Driver API. No CUDA runtime
//! or driver is bundled. Preparation and PNG encoding remain on CPU.
use crate::{geometry::Vertex, spatial_mask::{Coverage, MAX_MASKS}, tile::SIZE, cpu_raster};
use anyhow::{ensure, Context, Result};
use crate::render_failure::{CudaDriverFailure,RenderWorkLimit,RenderStyleConflict};
use libloading::Library;
use std::{ffi::{c_char,c_int,c_uint,c_void,CStr}, ptr, path::Path};

const BINS:usize=256;
const BIN:usize=16;
const MAX_VERTICES:usize=4_000_000;
const MAX_REFS:usize=125_000; // per launch, unchanged: 128 million sample tests
const MAX_PASSES:usize=4;
const MAX_TOTAL_REFS:usize=MAX_REFS*MAX_PASSES;
// Per-launch work is unchanged. Heavy ordinary tiles can stream ordered
// triangle chunks into a fixed 4 MiB sample-state buffer; there is still a
// hard request budget (64 launches max, at most 8M spatial references).
const MAX_STREAM_PASSES:usize=64;
fn raster_limit()->RenderWorkLimit {RenderWorkLimit("cuda_raster_budget","CUDA raster work exceeds bounded spatial batches; zoom in or reduce geometry")}

const PIXELS:usize=256*256;
const PTX:&str="/usr/local/share/map-tile-render-gpu/map-raster.ptx";
const SM89:&str="/usr/local/share/map-tile-render-gpu/map-raster-sm89.cubin";
type Handle=*mut c_void;
type DevPtr=u64;
type Code=c_int;
type Device=c_int;

#[derive(Debug)]
struct Prepared {
    offsets: Vec<u32>,
    refs: Vec<u32>,
    masks: Vec<u8>,
}
#[derive(Clone,Copy,Debug,Default)]
pub struct CudaTrace {pub request_id:u64,pub z:u8,pub x:u32,pub y:u32}
#[derive(Default)]
struct PlanStats { refs:Option<usize>, bins:Option<usize>, passes:Option<usize> }
fn validate_inputs(vertices:&[Vertex],masks:&[Coverage],max_vertices:usize)->Result<()> {
    ensure!(SIZE==256 && std::mem::size_of::<Vertex>()==32, "CUDA vertex/tile layout mismatch");
    if vertices.len()>max_vertices{return Err(RenderWorkLimit("cuda_vertex_budget","CUDA triangle vertex budget exceeded").into());}
    if vertices.len()%3!=0{return Err(RenderStyleConflict("CUDA triangle vertex count must be divisible by three").into());}
    if masks.len()>MAX_MASKS || masks.iter().any(|m|m.len()!=PIXELS){return Err(RenderStyleConflict("CUDA invalid mask atlas").into());}
    Ok(())
}
#[derive(Clone,Copy)]
struct TriangleBins{ x0:usize,x1:usize,y0:usize,y1:usize }
impl TriangleBins{
    fn count(self)->usize{(self.x1-self.x0+1)*(self.y1-self.y0+1)}
    fn indices(self)->impl Iterator<Item=usize>{(self.y0..=self.y1).flat_map(move|y|(self.x0..=self.x1).map(move|x|y*BIN+x))}
}
fn triangle_bins(t:&[Vertex],masks:usize)->Result<Option<TriangleBins>>{
    if !t.iter().all(|v|v.pos.iter().all(|x|x.is_finite()&&x.abs()<=1_000_000.)
        && v.color.iter().all(|x|x.is_finite()&&(0. ..=1.).contains(x))
        && v.mask_id as usize<=masks
        && v.color==t[0].color && v.inside_color==t[0].inside_color && v.mask_id==t[0].mask_id){return Err(RenderStyleConflict("CUDA invalid or interpolated triangle style attributes").into());}
    let p:[ [f32;2];3 ]=std::array::from_fn(|j|[(t[j].pos[0]+1.)*128.,(1.-t[j].pos[1])*128.]);
    let area=(p[1][0]-p[0][0])*(p[2][1]-p[0][1])-(p[1][1]-p[0][1])*(p[2][0]-p[0][0]);
    if area.abs()<1e-8{return Ok(None);}
    let bounds=|d:usize| {
        let lo=p[0][d].min(p[1][d]).min(p[2][d]).floor().clamp(0.,256.) as usize;
        let hi=p[0][d].max(p[1][d]).max(p[2][d]).ceil().clamp(0.,256.) as usize;
        (lo,hi)
    };
    let (x0,x1)=bounds(0);let(y0,y1)=bounds(1);
    if x0>=x1||y0>=y1{return Ok(None);}
    Ok(Some(TriangleBins{x0:x0/BIN,x1:(x1-1)/BIN,y0:y0/BIN,y1:(y1-1)/BIN}))
}
fn empty_bins()->Vec<Vec<u32>>{(0..BINS).map(|_|Vec::new()).collect()}
fn pack_bins(bins:Vec<Vec<u32>>,total:usize)->Prepared{
    let mut offsets=Vec::with_capacity(BINS+1);let mut refs=Vec::with_capacity(total);
    offsets.push(0);
    for bin in bins{refs.extend(bin);offsets.push(refs.len() as u32);}
    Prepared{offsets,refs,masks:Vec::new()}
}
#[cfg(test)]
fn prepare(vertices:&[Vertex], masks:&[Coverage], _trace:CudaTrace)->Result<Prepared>{
    validate_inputs(vertices,masks,MAX_VERTICES)?;
    let mut bins=empty_bins();let mut total=0usize;
    for (i,t) in vertices.chunks_exact(3).enumerate(){
        let Some(bounds)=triangle_bins(t,masks.len())? else{continue};
        total=total.checked_add(bounds.count()).ok_or_else(raster_limit)?;
        if total>MAX_TOTAL_REFS{return Err(raster_limit().into());}
        for b in bounds.indices(){bins[b].push(i as u32);}
    }
    let mut p=pack_bins(bins,total);p.masks=masks.iter().flat_map(|m|m.iter().copied()).collect();Ok(p)
}


/// Every pixel belongs to exactly one bin. Splitting only disjoint spatial
/// bins preserves full triangle order and one MSAA resolve per pixel. Never
/// split triangles across passes and blend already-resolved RGBA images.
struct SpatialPass { start:usize, end:usize }
#[cfg(test)]
fn passes(p:&Prepared,trace:CudaTrace)->Result<Vec<SpatialPass>>{passes_bounded(p,trace,MAX_PASSES)}
fn passes_bounded(p:&Prepared,trace:CudaTrace,limit:usize)->Result<Vec<SpatialPass>>{
    let mut out=Vec::new();
    let mut start=0;
    for bin in 0..BINS {
        let count=(p.offsets[bin+1]-p.offsets[bin]) as usize;
        if count>MAX_REFS {
            tracing::warn!(target:crate::observability::TARGET,request_id=trace.request_id,tile_z=trace.z,tile_x=trace.x,tile_y=trace.y,refs=p.refs.len(), bin, bin_refs=count, max_refs=MAX_REFS,"cuda_raster_bin_budget");
            return Err(raster_limit().into());
        }
        if (p.offsets[bin+1]-p.offsets[start]) as usize>MAX_REFS {
            out.push(SpatialPass{start,end:bin});
            start=bin;
        }
    }
    out.push(SpatialPass{start,end:BINS});
    if out.len()>limit {
        tracing::debug!(target:crate::observability::TARGET,request_id=trace.request_id,tile_z=trace.z,tile_x=trace.x,tile_y=trace.y,refs=p.refs.len(), passes=out.len(), max_passes=limit,"cuda_raster_pass_budget");
        return Err(raster_limit().into());
    }
    Ok(out)
}
impl SpatialPass {
    fn data<'a>(&self,p:&'a Prepared)->([u32;BINS+1],&'a [u32]){
        let lo=p.offsets[self.start];
        let hi=p.offsets[self.end];
        let offsets=std::array::from_fn(|i|p.offsets[i].clamp(lo,hi)-lo);
        (offsets,&p.refs[lo as usize..hi as usize])
    }
    fn copy_pixels(&self,whole:&mut[u8],part:&[u8]){
        for bin in self.start..self.end {
            let x=(bin%BIN)*BIN;
            let y=(bin/BIN)*BIN;
            for row in y..y+BIN {
                let at=(row*256+x)*4;
                whole[at..at+BIN*4].copy_from_slice(&part[at..at+BIN*4]);
            }
        }
    }
}

struct StreamChunk {
    range:std::ops::Range<usize>,
    prepared:Prepared,
    passes:Vec<SpatialPass>,
}
/// Greedy contiguous chunks, planned in a single traversal. A successful
/// dense request no longer builds and discards the first 500k references
/// before recursively rescanning its triangles. The launch, reference,
/// vertex and memory ceilings are unchanged. Each bin's triangle sequence
/// remains in original draw order, and all samples are resolved once.
fn stream_plan(vertices:&[Vertex],masks:&[Coverage],trace:CudaTrace,force_split:bool)->Result<Vec<StreamChunk>>{
    validate_inputs(vertices,masks,crate::geometry::MAX_DENSE_POLYGON_VERTICES)?;
    let mut out=Vec::new();let mut launches=0usize;let mut bins=empty_bins();let mut total=0usize;let mut start=0usize;
    let force_at=(vertices.len()/3/2)*3;
    let finish=|range:std::ops::Range<usize>,bins:Vec<Vec<u32>>,total:usize,out:&mut Vec<StreamChunk>,launches:&mut usize|->Result<()>{
        let prepared=pack_bins(bins,total);
        let passes=passes_bounded(&prepared,trace,MAX_STREAM_PASSES-*launches)?;
        *launches+=passes.len();
        out.push(StreamChunk{range,prepared,passes});Ok(())
    };
    for (index,t) in vertices.chunks_exact(3).enumerate(){
        let pos=index*3;let bounds=triangle_bins(t,masks.len())?;
        let overflow=bounds.is_some_and(|b|total+b.count()>MAX_TOTAL_REFS||b.indices().any(|i|bins[i].len()>=MAX_REFS));
        if pos-start+3>MAX_VERTICES||overflow||(force_split&&force_at>0&&pos==force_at){
            // Every individual triangle fits any empty chunk (<=256 refs).
            // Reserve at least one launch for the new chunk before allocating.
            finish(start..pos,std::mem::replace(&mut bins,empty_bins()),total,&mut out,&mut launches)?;
            if launches>=MAX_STREAM_PASSES{return Err(raster_limit().into());}
            start=pos;total=0;
        }
        if let Some(b)=bounds{total+=b.count();for i in b.indices(){bins[i].push(((pos-start)/3) as u32);}}
    }
    finish(start..vertices.len(),bins,total,&mut out,&mut launches)?;
    Ok(out)
}

struct Driver {
    _lib: Library,
    init: unsafe extern "C" fn(c_uint)->Code,
    version:unsafe extern "C" fn(*mut c_int)->Code,
    count:unsafe extern "C" fn(*mut c_int)->Code,
    device:unsafe extern "C" fn(*mut Device,c_int)->Code,
    name:unsafe extern "C" fn(*mut c_char,c_int,Device)->Code,
    attribute:unsafe extern "C" fn(*mut c_int,c_int,Device)->Code,
    uuid:unsafe extern "C" fn(*mut [u8;16],Device)->Code,
    create:unsafe extern "C" fn(*mut Handle,c_uint,Device)->Code,
    destroy:unsafe extern "C" fn(Handle)->Code,
    push:unsafe extern "C" fn(Handle)->Code,
    pop:unsafe extern "C" fn(*mut Handle)->Code,
    load:unsafe extern "C" fn(*mut Handle,*const c_void)->Code,
    function:unsafe extern "C" fn(*mut Handle,Handle,*const c_char)->Code,
    alloc:unsafe extern "C" fn(*mut DevPtr,usize)->Code,
    free:unsafe extern "C" fn(DevPtr)->Code,
    h2d:unsafe extern "C" fn(DevPtr,*const c_void,usize)->Code,
    d2h:unsafe extern "C" fn(*mut c_void,DevPtr,usize)->Code,
    launch:unsafe extern "C" fn(Handle,c_uint,c_uint,c_uint,c_uint,c_uint,c_uint,c_uint,Handle,*mut *mut c_void,*mut *mut c_void)->Code,
    sync:unsafe extern "C" fn()->Code,
}
impl Driver {
    fn open()->Result<Self>{
        // Driver is provided by NVIDIA container runtime, not by an SDK stub.
        let lib=unsafe{Library::new("libcuda.so.1")}.context("CUDA Driver API libcuda.so.1 unavailable; expose NVIDIA compute GPU")?;
        unsafe {
            macro_rules! sym {($name:literal)=>{*lib.get(concat!($name,"\0").as_bytes()).with_context(||format!("CUDA driver missing {}",$name))?};}
            Ok(Self{
                init:sym!("cuInit"),version:sym!("cuDriverGetVersion"),count:sym!("cuDeviceGetCount"),
                device:sym!("cuDeviceGet"),name:sym!("cuDeviceGetName"),attribute:sym!("cuDeviceGetAttribute"),
                uuid: sym!("cuDeviceGetUuid"),
                create:sym!("cuCtxCreate_v2"),destroy:sym!("cuCtxDestroy_v2"),push:sym!("cuCtxPushCurrent_v2"),
                pop:sym!("cuCtxPopCurrent_v2"),load:sym!("cuModuleLoadData"),function:sym!("cuModuleGetFunction"),
                alloc:sym!("cuMemAlloc_v2"),free:sym!("cuMemFree_v2"),h2d:sym!("cuMemcpyHtoD_v2"),
                d2h:sym!("cuMemcpyDtoH_v2"),launch:sym!("cuLaunchKernel"),sync:sym!("cuCtxSynchronize"),
                _lib:lib,
            })
        }
    }
    fn check(&self,code:Code,op:&'static str)->Result<()> {
        if code==0{return Ok(());}
        tracing::warn!(target: "map_tile_render_gpu::cuda", operation=op, driver_status=code, "cuda_driver_failure");
        Err(CudaDriverFailure{operation:op,status:code}.into())
    }
}
struct ContextGuard<'a>{driver:&'a Driver,ctx:Handle,active:bool}
impl ContextGuard<'_>{
    fn finish(mut self)->Result<()> {
        let mut current=ptr::null_mut();
        let status=unsafe{(self.driver.pop)(&mut current)};
        self.active=false;
        self.driver.check(status,"cuCtxPopCurrent")?;
        if current!=self.ctx{return Err(CudaDriverFailure{operation:"cuCtxPopCurrent context mismatch",status:-1}.into());}
        Ok(())
    }
}
impl Drop for ContextGuard<'_>{fn drop(&mut self){
    if self.active{
        let mut current=ptr::null_mut();
        let status=unsafe{(self.driver.pop)(&mut current)};
        if status!=0||current!=self.ctx {tracing::error!(target: "map_tile_render_gpu::cuda", status,"CUDA context pop failed");}
    }
}}
struct Buffer<'a>{driver:&'a Driver,ptr:DevPtr}
impl<'a> Buffer<'a>{
    fn new(driver:&'a Driver,bytes:usize)->Result<Self>{let mut p=0;driver.check(unsafe{(driver.alloc)(&mut p,bytes.max(1))},"cuMemAlloc")?;Ok(Self{driver,ptr:p})}
    fn upload(driver:&'a Driver,bytes:&[u8])->Result<Self>{let b=Self::new(driver,bytes.len())?;if !bytes.is_empty(){driver.check(unsafe{(driver.h2d)(b.ptr,bytes.as_ptr().cast(),bytes.len())},"cuMemcpyHtoD")?;}Ok(b)}
}
impl Drop for Buffer<'_>{fn drop(&mut self){let status=unsafe{(self.driver.free)(self.ptr)};if status!=0{tracing::error!(target: "map_tile_render_gpu::cuda", status,"CUDA buffer release failed");}}}

pub struct CudaRaster {
    driver:Driver, ctx:Handle, kernel:Handle, accumulator:Handle,
    pub name:String, uuid:String, major:i32, minor:i32, driver_version:i32, module_format:&'static str,
}
// Driver context is pushed only on the current thread for a single render;
// integration exclusively locks the backend Mutex. No simultaneous access.
unsafe impl Send for CudaRaster {}
impl Drop for CudaRaster{fn drop(&mut self){let status=unsafe{(self.driver.destroy)(self.ctx)};if status!=0{tracing::error!(target: "map_tile_render_gpu::cuda", status,"CUDA context destruction failed");}}}
impl CudaRaster {
    pub fn new()->Result<Self>{
        let vendor=std::env::var("MAP_GPU_VENDOR").unwrap_or_else(|_|"any".into());
        ensure!(matches!(vendor.as_str(),"any"|"nvidia"),"CUDA backend requires NVIDIA GPU");
        let index=std::env::var("MAP_CUDA_DEVICE").unwrap_or_else(|_|"0".into()).parse::<i32>().context("MAP_CUDA_DEVICE must be visible device ordinal")?;
        ensure!(index>=0,"MAP_CUDA_DEVICE must be nonnegative");
        let d=Driver::open()?;
        d.check(unsafe{(d.init)(0)},"cuInit")?;
        let (mut driver_version,mut count)=(0,0);
        d.check(unsafe{(d.version)(&mut driver_version)},"cuDriverGetVersion")?;
        d.check(unsafe{(d.count)(&mut count)},"cuDeviceGetCount")?;
        ensure!(index<count,"CUDA device ordinal {index} unavailable (visible devices: {count})");
        let mut dev=0;
        d.check(unsafe{(d.device)(&mut dev,index)},"cuDeviceGet")?;
        let mut raw=[0 as c_char;256];let mut id=[0;16];
        d.check(unsafe{(d.name)(raw.as_mut_ptr(),raw.len() as i32,dev)},"cuDeviceGetName")?;
        raw[255]=0;
        let name=unsafe{CStr::from_ptr(raw.as_ptr())}.to_string_lossy().into_owned();
        ensure!(!name.trim().is_empty(),"CUDA device has no name");
        d.check(unsafe{(d.uuid)(&mut id,dev)},"cuDeviceGetUuid")?;
        let uuid=id.iter().map(|b|format!("{b:02x}")).collect::<String>();
        let (mut major,mut minor)=(0,0);
        d.check(unsafe{(d.attribute)(&mut major,75,dev)},"compute capability major")?;
        d.check(unsafe{(d.attribute)(&mut minor,76,dev)},"compute capability minor")?;
        ensure!((major,minor)>=(7,5),"CUDA kernel requires compute capability 7.5 or newer");
        // RTX 4060 (8.9) uses native code to avoid PTX JIT version mismatch.
        // Other supported GPUs use the forward-compatible compute_75 PTX.
        let (file,module_format)=if (major,minor)==(8,9){(SM89,"sm_89 cubin")}else{(PTX,"compute_75 PTX")};
        let mut image=std::fs::read(Path::new(file)).context("CUDA kernel not installed; build the renderer-cuda Compose target")?;
        ensure!(!image.is_empty()&&image.len()<=2_000_000,"CUDA module invalid");
        if file==PTX {ensure!(!image.contains(&0),"CUDA PTX invalid");image.push(0);}
        else {ensure!(image.starts_with(b"\x7fELF"),"CUDA cubin invalid");}
        let mut ctx=ptr::null_mut();
        d.check(unsafe{(d.create)(&mut ctx,0,dev)},"cuCtxCreate")?;
        let build=(||{
            let guard=ContextGuard{driver:&d,ctx,active:true};
            let mut module=ptr::null_mut();let mut kernel=ptr::null_mut();let mut accumulator=ptr::null_mut();
            d.check(unsafe{(d.load)(&mut module,image.as_ptr().cast())},"cuModuleLoadData (check cubin/PTX and CUDA driver compatibility)")?;
            d.check(unsafe{(d.function)(&mut kernel,module,c"map_raster".as_ptr())},"cuModuleGetFunction")?;
            d.check(unsafe{(d.function)(&mut accumulator,module,c"map_raster_accumulate".as_ptr())},"cuModuleGetFunction accumulate")?;
            guard.finish()?;
            Result::<(Handle,Handle)>::Ok((kernel,accumulator))
        })();
        let (kernel,accumulator)=match build{Ok(k)=>k,Err(e)=>{unsafe{(d.destroy)(ctx)};return Err(e);}};
        let mut out=Self{driver:d,ctx,kernel,accumulator,name,uuid,major,minor,driver_version,module_format};
        // Actual initialization proof: same kernel, vertex ABI, ordered alpha,
        // edge/sample masks, allocation, launch, sync, readback and resolve.
        let (vertices,masks)=parity_fixture();
        let expected=cpu_raster::cpu_masked(&vertices,&masks);
        let got=out.render_masked(&vertices,&masks)?;
        ensure!(got==expected,"CUDA startup raster parity readback differs from CPU oracle");
        let chunks=stream_plan(&vertices,&masks,CudaTrace::default(),true)?;
        let streamed=out.render_stream(&vertices,&masks,&chunks)?;
        ensure!(streamed==expected,"CUDA startup ordered sample streaming differs from CPU oracle");
        Ok(out)
    }
    pub fn info(&self)->serde_json::Value {serde_json::json!({"adapter":self.name,"vendor":"0x10de","backend":"Cuda","device_type":"ComputeGpu","software":false,"hardware_confirmed":true,"uuid":self.uuid,"compute_capability":format!("{}.{}",self.major,self.minor),"driver_version":self.driver_version,"module_format":self.module_format,"kernel_readback_verified":true})}
    pub fn render_masked(&mut self,vertices:&[Vertex],masks:&[Coverage])->Result<Vec<u8>>{
        self.render_traced(vertices,masks,CudaTrace::default())
    }
    pub fn render_traced(&mut self,vertices:&[Vertex],masks:&[Coverage],trace:CudaTrace)->Result<Vec<u8>>{
        let mut stats=PlanStats::default();
        let result=self.render_impl(vertices,masks,trace,&mut stats);
        if let Err(e)=&result{
            let driver=e.downcast_ref::<CudaDriverFailure>();
            let work=e.downcast_ref::<RenderWorkLimit>();
            let code=work.map(|w|w.0).unwrap_or(if driver.is_some(){"cuda_driver_error"}else if e.is::<RenderStyleConflict>(){"style_conflict"}else{"internal_error"});
            tracing::warn!(target:crate::observability::TARGET,request_id=trace.request_id,tile_z=trace.z,tile_x=trace.x,tile_y=trace.y,vertices=vertices.len(),triangles=vertices.len()/3,masks=masks.len(),refs=stats.refs,bins=stats.bins,passes=stats.passes,error_class=code,driver_operation=driver.map(|d|d.operation),driver_status=driver.map(|d|d.status),"cuda_raster_failed");
        }
        result
    }
    fn render_impl(&mut self,vertices:&[Vertex],masks:&[Coverage],trace:CudaTrace,stats:&mut PlanStats)->Result<Vec<u8>>{
        let mut chunks=stream_plan(vertices,masks,trace,false)?;
        if chunks.len()>1||chunks[0].passes.len()>MAX_PASSES{
            let refs=chunks.iter().map(|c|c.prepared.refs.len()).sum::<usize>();
            let pass_count=chunks.iter().map(|c|c.passes.len()).sum::<usize>();
            stats.refs=Some(refs);stats.passes=Some(pass_count);
            tracing::debug!(target:crate::observability::TARGET,request_id=trace.request_id,tile_z=trace.z,tile_x=trace.x,tile_y=trace.y,refs,passes=pass_count,chunks=chunks.len(),"cuda_raster_stream");
            return self.render_stream(vertices,masks,&chunks);
        }
        let StreamChunk{prepared:mut p,passes:plan,..}=chunks.pop().expect("at least one CUDA stream chunk");
        p.masks=masks.iter().flat_map(|m|m.iter().copied()).collect();
        let bins=p.offsets.windows(2).filter(|w|w[0]!=w[1]).count();
        stats.refs=Some(p.refs.len());stats.bins=Some(bins);
        stats.passes=Some(plan.len());
        tracing::debug!(target:crate::observability::TARGET,request_id=trace.request_id,tile_z=trace.z,tile_x=trace.x,tile_y=trace.y,vertices=vertices.len(),triangles=vertices.len()/3,masks=masks.len(), refs=p.refs.len(),bins,passes=plan.len(), "cuda_raster_plan");
        let d=&self.driver;
        d.check(unsafe{(d.push)(self.ctx)},"cuCtxPushCurrent")?;
        let guard=ContextGuard{driver:d,ctx:self.ctx,active:true};
        let result=(||->Result<Vec<u8>>{
        let v=Buffer::upload(d,bytemuck::cast_slice(vertices))?;
        let m=Buffer::upload(d,&p.masks)?;
        let out=Buffer::new(d,PIXELS*4)?;
        let mut rgba=vec![0u8;PIXELS*4];
        let mut part=if plan.len()>1{vec![0u8;PIXELS*4]}else{Vec::new()};
        for pass in &plan {
            let (offsets,refs)=pass.data(&p);
            let o=Buffer::upload(d,bytemuck::cast_slice(&offsets))?;
            let r=Buffer::upload(d,bytemuck::cast_slice(refs))?;
            let mut handles=[v.ptr,o.ptr,r.ptr,m.ptr,out.ptr];
            let mut params=handles.each_mut().map(|p| (p as *mut DevPtr).cast::<c_void>());
            d.check(unsafe{(d.launch)(self.kernel,16,16,1,16,16,1,0,ptr::null_mut(),params.as_mut_ptr(),ptr::null_mut())},"cuLaunchKernel")?;
            d.check(unsafe{(d.sync)()},"cuCtxSynchronize")?;
            let pixels=if plan.len()==1{&mut rgba}else{&mut part};
            d.check(unsafe{(d.d2h)(pixels.as_mut_ptr().cast(),out.ptr,pixels.len())},"cuMemcpyDtoH")?;
            if plan.len()>1{pass.copy_pixels(&mut rgba,&part);}
        }
        cpu_raster::unpremultiply(&mut rgba);
        Ok(rgba)
        })();
        let pop=guard.finish();
        let rgba=result?;
        pop?;
        Ok(rgba)
    }
    fn render_stream(&mut self,vertices:&[Vertex],masks:&[Coverage],chunks:&[StreamChunk])->Result<Vec<u8>>{
        let d=&self.driver;
        d.check(unsafe{(d.push)(self.ctx)},"cuCtxPushCurrent")?;
        let guard=ContextGuard{driver:d,ctx:self.ctx,active:true};
        let result=(||->Result<Vec<u8>>{
            let mask_bytes:Vec<u8>=masks.iter().flat_map(|m|m.iter().copied()).collect();
            let m=Buffer::upload(d,&mask_bytes)?;
            let state=Buffer::new(d,PIXELS*16*std::mem::size_of::<f32>())?;
            let out=Buffer::new(d,PIXELS*4)?;
            let count=chunks.iter().map(|c|c.passes.len()).sum::<usize>();
            let mut index=0;
            for chunk in chunks{
                let v=Buffer::upload(d,bytemuck::cast_slice(&vertices[chunk.range.clone()]))?;
                for pass in &chunk.passes{
                    let (offsets,refs)=pass.data(&chunk.prepared);
                    let o=Buffer::upload(d,bytemuck::cast_slice(&offsets))?;
                    let r=Buffer::upload(d,bytemuck::cast_slice(refs))?;
                    let mut handles=[v.ptr,o.ptr,r.ptr,m.ptr,state.ptr,out.ptr];
                    let mut flags:u32=u32::from(index==0)|(u32::from(index+1==count)<<1);
                    let mut params=[ptr::null_mut();7];
                    for (dst,src) in params[..6].iter_mut().zip(handles.iter_mut()){*dst=(src as *mut DevPtr).cast::<c_void>();}
                    params[6]=(&mut flags as *mut u32).cast::<c_void>();
                    d.check(unsafe{(d.launch)(self.accumulator,16,16,1,16,16,1,0,ptr::null_mut(),params.as_mut_ptr(),ptr::null_mut())},"cuLaunchKernel accumulate")?;
                    d.check(unsafe{(d.sync)()},"cuCtxSynchronize accumulate")?;
                    index+=1;
                }
            }
            let mut rgba=vec![0;PIXELS*4];
            d.check(unsafe{(d.d2h)(rgba.as_mut_ptr().cast(),out.ptr,rgba.len())},"cuMemcpyDtoH accumulate")?;
            cpu_raster::unpremultiply(&mut rgba);
            Ok(rgba)
        })();
        let pop=guard.finish();let rgba=result?;pop?;Ok(rgba)
    }
}
fn parity_fixture()->(Vec<Vertex>,Vec<Coverage>){
    let mut v=vec![];
    let mut triangle=|coords:[[f32;2];3],color:[f32;4],mask_id|v.extend(coords.map(|p|Vertex{pos:[p[0]/128.-1.,1.-p[1]/128.],color,inside_color:[210,40,185,110],mask_id}));
    triangle([[0.,0.],[256.,0.],[0.,256.]],[0.2,0.5,0.8,1.],0);
    triangle([[256.,0.],[256.,256.],[0.,256.]],[0.2,0.5,0.8,1.],0);
    triangle([[-19.,2.],[249.,312.],[222.,-40.]],[0.9,0.1,0.3,0.37],1);
    triangle([[20.,254.],[260.,20.],[280.,40.]],[0.6,0.8,0.2,0.69],2);
    triangle([[0.375,0.125],[256.375,256.125],[0.375,256.125]],[0.8,0.1,0.4,0.5],0);
    triangle([[31.125,31.625],[31.875,31.625],[31.125,32.375]],[0.4,0.8,0.5,0.45],2);
    triangle([[2.,2.],[4.,4.],[6.,6.]],[0.5,0.4,0.3,1.],0);
    let masks=vec![(0..PIXELS).map(|p|((p%256+3*(p/256))%256)as u8).collect::<Vec<_>>().into(),
                   (0..PIXELS).map(|p|if p%256<128{0}else{255}).collect::<Vec<_>>().into()];
    (v,masks)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn vertex_and_budget(){
        assert_eq!(std::mem::offset_of!(Vertex,pos),0);assert_eq!(std::mem::offset_of!(Vertex,color),8);
        assert_eq!(std::mem::offset_of!(Vertex,inside_color),24);assert_eq!(std::mem::offset_of!(Vertex,mask_id),28);
        let(v,m)=parity_fixture();let p=prepare(&v,&m,CudaTrace::default()).unwrap();
        assert_eq!(p.offsets.len(),257);assert!(p.refs.windows(2).any(|w|w[0]!=w[1]));
        for w in p.offsets.windows(2){assert!(p.refs[w[0]as usize..w[1]as usize].windows(2).all(|x|x[0]<x[1]));}
        let mut bad=v.clone();bad[0].pos[0]=f32::NAN;assert!(prepare(&bad,&m,CudaTrace::default()).is_err());
        let mut bad=v.clone();bad[0].color[0]=0.7;assert!(prepare(&bad,&m,CudaTrace::default()).is_err());
        assert!(prepare(&v,&[],CudaTrace::default()).is_err());assert!(prepare(&v[..2],&[],CudaTrace::default()).is_err());
        let big=v[..3].repeat(2000);assert!(prepare(&big,&[],CudaTrace::default()).unwrap_err().downcast_ref::<RenderWorkLimit>().is_some());
    }
    fn host(exe:&str,v:&[Vertex],m:&[Coverage],offsets:&[u32],refs:&[u32])->Vec<u8>{
        use std::{io::Write,process::{Command,Stdio}};
        let mut child=Command::new(exe).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin=child.stdin.take().unwrap();
        let hdr=[v.len()as u32,refs.len()as u32,m.len()as u32];
        let masks:Vec<u8>=m.iter().flat_map(|m|m.iter().copied()).collect();
        for bytes in [bytemuck::cast_slice(&hdr),bytemuck::cast_slice(v),bytemuck::cast_slice(offsets),bytemuck::cast_slice(refs),&masks]{stdin.write_all(bytes).unwrap();}
        drop(stdin);
        let output=child.wait_with_output().unwrap();
        assert!(output.status.success());
        output.stdout
    }
    fn dense_fixture()->(Vec<Vertex>,Vec<Coverage>){
        let(mut v,m)=parity_fixture();
        // 560 long thin diagonal triangles cover small actual area but each
        // has 256 conservative bin references. Mixed masks, alpha and order,
        // diagonals cross bin boundaries; alternating winding.
        for i in 0..560 {
            let from=-2.0+(i%13)as f32*0.03;
            let to=2.0+(i%17)as f32*0.02;
            let mut pts=[[from,from],[to,to],[to-0.003,to+0.003]];
            if i%2==1{pts.swap(1,2);}
            v.extend(pts.map(|pos|Vertex{pos,color:[(i%7)as f32/7.,0.3,0.7,0.21],inside_color:[210,40,185,110],mask_id:(i%3)as u32}));
        }
        (v,m)
    }
    #[test]fn spatial_partition_exact_bounds(){
        let(v,m)=dense_fixture();let p=prepare(&v,&m,CudaTrace::default()).unwrap();
        assert!(p.refs.len()>MAX_REFS);
        let plan=passes(&p,CudaTrace::default()).unwrap();
        assert!(plan.len()>1&&plan.len()<=MAX_PASSES);
        let mut next=0;
        for pass in &plan{
            assert_eq!(next,pass.start);next=pass.end;
            let(o,r)=pass.data(&p);assert!(r.len()<=MAX_REFS);
            for bin in 0..BINS {
                let actual=&r[o[bin]as usize..o[bin+1]as usize];
                let expected=if (pass.start..pass.end).contains(&bin){&p.refs[p.offsets[bin]as usize..p.offsets[bin+1]as usize]}else{&[]};
                assert_eq!(actual,expected);
            }
        }
        assert_eq!(next,BINS);
        let bad=Prepared{offsets:(0..=BINS).map(|i|if i==0{0}else{(MAX_REFS+1)as u32}).collect(),refs:vec![0;MAX_REFS+1],masks:vec![]};
        assert!(passes(&bad,CudaTrace::default()).err().unwrap().is::<RenderWorkLimit>());
        // A maximum-sized four-pass plan succeeds; a pathological
        // fifth pass is refused even when the total ref budget still fits.
        let fake=|count:usize,each:usize|Prepared{
            offsets:(0..=BINS).map(|i|(i.min(count)*each)as u32).collect(),
            refs:vec![0;count*each],masks:vec![]};
        let four=fake(4,MAX_REFS);
        assert_eq!(passes(&four,CudaTrace::default()).unwrap().len(),MAX_PASSES);
        let five=fake(5,80_000);
        assert!(five.refs.len()<MAX_TOTAL_REFS);
        assert!(passes(&five,CudaTrace::default()).err().unwrap().is::<RenderWorkLimit>());
        println!("dense fixture {} triangles, {} references, {} passes",v.len()/3,p.refs.len(),plan.len());
    }
    #[test]fn spatial_partition_host_exact_rgba(){
        let Ok(exe)=std::env::var("MAP_CUDA_HOST_ORACLE")else{return;};
        let(v,m)=dense_fixture();let p=prepare(&v,&m,CudaTrace::default()).unwrap();
        let plan=passes(&p,CudaTrace::default()).unwrap();
        let mut got=vec![0;PIXELS*4];
        for pass in &plan {
            let(o,r)=pass.data(&p);
            let part=host(&exe,&v,&m,&o,r);
            pass.copy_pixels(&mut got,&part);
        }
        let expected=host(&exe,&v,&m,&p.offsets,&p.refs);
        assert_eq!(got,expected,"premultiplied GPU kernel oracle: spatial partition must be byte exact");
        cpu_raster::unpremultiply(&mut got);
        assert_eq!(got,cpu_raster::cpu_masked(&v,&m),"native CPU oracle: same complete mask/alpha/MSAA ordering");
        println!("dense {} refs, {} spatial passes, exact CPU and unchanged kernel RGBA",p.refs.len(),plan.len());
    }
    #[test]fn ordered_stream_handles_original_total_budget_failure(){
        let (v,_)=parity_fixture();
        let vertices=v[..3].repeat(2200);
        assert!(prepare(&vertices,&[],CudaTrace::default()).is_err());
        let chunks=stream_plan(&vertices,&[],CudaTrace::default(),false).unwrap();
        assert!(chunks.len()>1);
        let mut next=0;
        let mut per_bin=vec![Vec::<u32>::new();BINS];
        for chunk in &chunks{
            assert_eq!(next,chunk.range.start);next=chunk.range.end;
            for pass in &chunk.passes{
                let (offsets,refs)=pass.data(&chunk.prepared);
                assert!(refs.len()<=MAX_REFS);
                for bin in 0..BINS{per_bin[bin].extend(refs[offsets[bin] as usize..offsets[bin+1] as usize].iter().map(|r|*r+(chunk.range.start/3) as u32));}
            }
        }
        assert_eq!(next,vertices.len());
        let expected=(0..2200u32).collect::<Vec<_>>();
        assert!(per_bin.iter().all(|r|r==&expected));
        assert!(chunks.iter().map(|c|c.passes.len()).sum::<usize>()<=MAX_STREAM_PASSES);
    }
    #[test]fn observed_large_mesh_plans_complete_triangle_order_in_one_scan(){
        // Same input size and reference count as the observed successful
        // z9 CUDA stream. Synthetic bounded triangles, no physical GPU needed.
        let count=545_692usize;let double=25_248usize;let mut vertices=Vec::with_capacity(count*3);
        let mut expected=vec![Vec::<u32>::new();BINS];
        for i in 0..count{
            let bx=i%15;let by=(i/15)%16;let x=(bx*16+1) as f32;let y=(by*16+1) as f32;
            let w=if i<double{20.}else{2.};
            vertices.extend([[x,y],[x+w,y],[x,y+2.]].map(|p|Vertex{pos:[p[0]/128.-1.,1.-p[1]/128.],color:[0.5,0.3,0.2,0.4],inside_color:[0;4],mask_id:0}));
            expected[by*16+bx].push(i as u32);if i<double{expected[by*16+bx+1].push(i as u32);}
        }
        assert_eq!(vertices.len(),1_637_076);assert!(prepare(&vertices,&[],CudaTrace::default()).is_err());
        let chunks=stream_plan(&vertices,&[],CudaTrace::default(),false).unwrap();
        assert_eq!(chunks.len(),2);assert_eq!(chunks.iter().map(|c|c.prepared.refs.len()).sum::<usize>(),570_940);
        let mut actual=vec![Vec::<u32>::new();BINS];let mut end=0;let mut launches=0;
        for c in &chunks{assert_eq!(c.range.start,end);end=c.range.end;for pass in &c.passes{launches+=1;let(o,r)=pass.data(&c.prepared);assert!(r.len()<=MAX_REFS);for b in 0..BINS{actual[b].extend(r[o[b]as usize..o[b+1]as usize].iter().map(|n|*n+(c.range.start/3)as u32));}}}
        assert_eq!(end,vertices.len());assert_eq!(actual,expected);assert!(launches<=MAX_STREAM_PASSES);
        println!("OBSERVED_CUDA_MESH_PLAN_PASS vertices={} references=570940 chunks={} launches={launches}",vertices.len(),chunks.len());
    }
    #[test]fn ordered_stream_host_exact_rgba(){
        let Ok(exe)=std::env::var("MAP_CUDA_HOST_ORACLE")else{return;};
        let (v,m)=dense_fixture();
        let chunks=stream_plan(&v,&m,CudaTrace::default(),true).unwrap();
        let count=chunks.iter().map(|c|c.passes.len()).sum::<usize>() as u32;
        assert!(count>=2);
        use std::{io::Write,process::{Command,Stdio}};
        let mut child=Command::new(&exe).arg("--stream").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin=child.stdin.take().unwrap();
        stdin.write_all(&count.to_ne_bytes()).unwrap();
        let masks:Vec<u8>=m.iter().flat_map(|m|m.iter().copied()).collect();
        for chunk in chunks{
            let vertices=&v[chunk.range];
            for pass in chunk.passes{
                let (offsets,refs)=pass.data(&chunk.prepared);
                let hdr=[vertices.len() as u32,refs.len() as u32,m.len() as u32];
                for bytes in [bytemuck::cast_slice(&hdr),bytemuck::cast_slice(vertices),bytemuck::cast_slice(&offsets),bytemuck::cast_slice(refs),&masks]{stdin.write_all(bytes).unwrap();}
            }
        }
        drop(stdin);
        let output=child.wait_with_output().unwrap();assert!(output.status.success());
        let mut got=output.stdout;
        let p=prepare(&v,&m,CudaTrace::default()).unwrap();
        assert_eq!(got,host(&exe,&v,&m,&p.offsets,&p.refs),"sample state must be bit-exact before resolve");
        cpu_raster::unpremultiply(&mut got);
        assert_eq!(got,cpu_raster::cpu_masked(&v,&m),"ordered stream CPU parity");
    }
    #[test]fn kernel_host_cpu_oracle(){
        let Ok(exe)=std::env::var("MAP_CUDA_HOST_ORACLE")else{return;};
        use std::{io::Write,process::{Command,Stdio}};
        let (mut v,m)=parity_fixture();
        for _ in 0..2{
            let p=prepare(&v,&m,CudaTrace::default()).unwrap();
            let mut child=Command::new(&exe).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let mut stdin=child.stdin.take().unwrap();
            let hdr=[v.len()as u32,p.refs.len()as u32,m.len()as u32];
            for bytes in [bytemuck::cast_slice(&hdr),bytemuck::cast_slice(&v),bytemuck::cast_slice(&p.offsets),bytemuck::cast_slice(&p.refs),&p.masks]{stdin.write_all(bytes).unwrap();}
            drop(stdin);
            let output=child.wait_with_output().unwrap();
            assert!(output.status.success());
            let mut got=output.stdout;cpu_raster::unpremultiply(&mut got);
            assert_eq!(got,cpu_raster::cpu_masked(&v,&m),"host CUDA pixel algorithm parity");
            for vertex in &mut v{vertex.pos[0]-=2.;}
        }
        println!("CUDA host kernel exact RGBA parity (ordered masking, alpha, adjacent XYZ)");
    }
}
