//! Optional NVIDIA compute backend. The only server raster path in CUDA mode
//! launches the PTX kernel through the installed host Driver API. No CUDA runtime
//! or driver is bundled. Preparation and PNG encoding remain on CPU.
use crate::{geometry::Vertex, spatial_mask::{Coverage, MAX_MASKS}, tile::SIZE, cpu_raster};
use anyhow::{bail, ensure, Context, Result};
use libloading::Library;
use std::{ffi::{c_char,c_int,c_uint,c_void,CStr}, ptr, path::Path};

const BINS:usize=256;
const BIN:usize=16;
const MAX_VERTICES:usize=4_000_000;
const MAX_REFS:usize=125_000; // worst case 128 million per-sample tests before edge checks
const PIXELS:usize=256*256;
const PTX:&str="/usr/local/share/map-tile-render-gpu/map-raster.ptx";
const SM89:&str="/usr/local/share/map-tile-render-gpu/map-raster-sm89.cubin";
type Handle=*mut c_void;
type DevPtr=u64;
type Code=c_int;
type Device=c_int;

struct Prepared {
    offsets: Vec<u32>,
    refs: Vec<u32>,
    masks: Vec<u8>,
}
fn prepare(vertices:&[Vertex], masks:&[Coverage])->Result<Prepared>{
    ensure!(SIZE==256 && std::mem::size_of::<Vertex>()==32, "CUDA vertex/tile layout mismatch");
    ensure!(vertices.len()<=MAX_VERTICES && vertices.len()%3==0, "CUDA invalid triangle vertex count");
    ensure!(masks.len()<=MAX_MASKS && masks.iter().all(|m|m.len()==PIXELS),"CUDA invalid mask atlas");
    let mut bins:Vec<Vec<u32>>=(0..BINS).map(|_|Vec::new()).collect();
    let mut total=0usize;
    for (i,t) in vertices.chunks_exact(3).enumerate(){
        ensure!(t.iter().all(|v|v.pos.iter().all(|x|x.is_finite()&&x.abs()<=1_000_000.)
            && v.color.iter().all(|x|x.is_finite()&&(0. ..=1.).contains(x))
            && v.mask_id as usize<=masks.len()
            && v.color==t[0].color && v.inside_color==t[0].inside_color && v.mask_id==t[0].mask_id),
            "CUDA triangle contains invalid or interpolated style attributes");
        let p:[ [f32;2];3 ]=std::array::from_fn(|j|[(t[j].pos[0]+1.)*128.,(1.-t[j].pos[1])*128.]);
        let area=(p[1][0]-p[0][0])*(p[2][1]-p[0][1])-(p[1][1]-p[0][1])*(p[2][0]-p[0][0]);
        if area.abs()<1e-8{continue;}
        let bounds=|d:usize| {
            let lo=p[0][d].min(p[1][d]).min(p[2][d]).floor().clamp(0.,256.) as usize;
            let hi=p[0][d].max(p[1][d]).max(p[2][d]).ceil().clamp(0.,256.) as usize;
            (lo,hi)
        };
        let (x0,x1)=bounds(0);let(y0,y1)=bounds(1);
        if x0>=x1||y0>=y1{continue;}
        let (bx0,bx1,by0,by1)=(x0/BIN,(x1-1)/BIN,y0/BIN,(y1-1)/BIN);
        total=total.checked_add((bx1-bx0+1)*(by1-by0+1)).context("CUDA bin reference overflow")?;
        ensure!(total<=MAX_REFS,"CUDA raster pixel-work budget exceeded");
        for y in by0..=by1 {for x in bx0..=bx1 {bins[y*BIN+x].push(i as u32);}}
    }
    let mut offsets=Vec::with_capacity(BINS+1);let mut refs=Vec::with_capacity(total);
    offsets.push(0);
    for bin in bins{refs.extend(bin);offsets.push(refs.len() as u32);}
    Ok(Prepared{offsets,refs,masks:masks.iter().flat_map(|m|m.iter().copied()).collect()})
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
    error:unsafe extern "C" fn(Code,*mut *const c_char)->Code,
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
                error:sym!("cuGetErrorName"),_lib:lib,
            })
        }
    }
    fn check(&self,code:Code,op:&str)->Result<()> {
        if code==0{return Ok(());}
        let mut name=ptr::null();
        let text=unsafe{if (self.error)(code,&mut name)==0&&!name.is_null(){CStr::from_ptr(name).to_string_lossy().into_owned()}else{"unknown".into()}};
        bail!("CUDA {op} failed: {text} ({code})")
    }
}
struct ContextGuard<'a>{driver:&'a Driver,ctx:Handle,active:bool}
impl ContextGuard<'_>{
    fn finish(mut self)->Result<()> {
        let mut current=ptr::null_mut();
        let status=unsafe{(self.driver.pop)(&mut current)};
        self.active=false;
        self.driver.check(status,"cuCtxPopCurrent")?;
        ensure!(current==self.ctx,"CUDA context stack mismatch");
        Ok(())
    }
}
impl Drop for ContextGuard<'_>{fn drop(&mut self){
    if self.active{
        let mut current=ptr::null_mut();
        let status=unsafe{(self.driver.pop)(&mut current)};
        if status!=0||current!=self.ctx {tracing::error!(status,"CUDA context pop failed");}
    }
}}
struct Buffer<'a>{driver:&'a Driver,ptr:DevPtr}
impl<'a> Buffer<'a>{
    fn new(driver:&'a Driver,bytes:usize)->Result<Self>{let mut p=0;driver.check(unsafe{(driver.alloc)(&mut p,bytes.max(1))},"cuMemAlloc")?;Ok(Self{driver,ptr:p})}
    fn upload(driver:&'a Driver,bytes:&[u8])->Result<Self>{let b=Self::new(driver,bytes.len())?;if !bytes.is_empty(){driver.check(unsafe{(driver.h2d)(b.ptr,bytes.as_ptr().cast(),bytes.len())},"cuMemcpyHtoD")?;}Ok(b)}
}
impl Drop for Buffer<'_>{fn drop(&mut self){let status=unsafe{(self.driver.free)(self.ptr)};if status!=0{tracing::error!(status,"CUDA buffer release failed");}}}

pub struct CudaRaster {
    driver:Driver, ctx:Handle, kernel:Handle,
    pub name:String, uuid:String, major:i32, minor:i32, driver_version:i32, module_format:&'static str,
}
// Driver context is pushed only on the current thread for a single render;
// integration exclusively locks the backend Mutex. No simultaneous access.
unsafe impl Send for CudaRaster {}
impl Drop for CudaRaster{fn drop(&mut self){let status=unsafe{(self.driver.destroy)(self.ctx)};if status!=0{tracing::error!(status,"CUDA context destruction failed");}}}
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
            let mut module=ptr::null_mut();let mut kernel=ptr::null_mut();
            d.check(unsafe{(d.load)(&mut module,image.as_ptr().cast())},"cuModuleLoadData (check cubin/PTX and CUDA driver compatibility)")?;
            d.check(unsafe{(d.function)(&mut kernel,module,c"map_raster".as_ptr())},"cuModuleGetFunction")?;
            guard.finish()?;
            Result::<Handle>::Ok(kernel)
        })();
        let kernel=match build{Ok(k)=>k,Err(e)=>{unsafe{(d.destroy)(ctx)};return Err(e);}};
        let mut out=Self{driver:d,ctx,kernel,name,uuid,major,minor,driver_version,module_format};
        // Actual initialization proof: same kernel, vertex ABI, ordered alpha,
        // edge/sample masks, allocation, launch, sync, readback and resolve.
        let (vertices,masks)=parity_fixture();
        let expected=cpu_raster::cpu_masked(&vertices,&masks);
        let got=out.render_masked(&vertices,&masks)?;
        ensure!(got==expected,"CUDA startup raster parity readback differs from CPU oracle");
        Ok(out)
    }
    pub fn info(&self)->serde_json::Value {serde_json::json!({"adapter":self.name,"vendor":"0x10de","backend":"Cuda","device_type":"ComputeGpu","software":false,"hardware_confirmed":true,"uuid":self.uuid,"compute_capability":format!("{}.{}",self.major,self.minor),"driver_version":self.driver_version,"module_format":self.module_format,"kernel_readback_verified":true})}
    pub fn render_masked(&mut self,vertices:&[Vertex],masks:&[Coverage])->Result<Vec<u8>>{
        let p=prepare(vertices,masks)?;
        let d=&self.driver;
        d.check(unsafe{(d.push)(self.ctx)},"cuCtxPushCurrent")?;
        let guard=ContextGuard{driver:d,ctx:self.ctx,active:true};
        let result=(||->Result<Vec<u8>>{
        let v=Buffer::upload(d,bytemuck::cast_slice(vertices))?;
        let o=Buffer::upload(d,bytemuck::cast_slice(&p.offsets))?;
        let r=Buffer::upload(d,bytemuck::cast_slice(&p.refs))?;
        let m=Buffer::upload(d,&p.masks)?;
        let out=Buffer::new(d,PIXELS*4)?;
        let mut handles=[v.ptr,o.ptr,r.ptr,m.ptr,out.ptr];
        let mut params=handles.each_mut().map(|p| (p as *mut DevPtr).cast::<c_void>());
        d.check(unsafe{(d.launch)(self.kernel,16,16,1,16,16,1,0,ptr::null_mut(),params.as_mut_ptr(),ptr::null_mut())},"cuLaunchKernel")?;
        d.check(unsafe{(d.sync)()},"cuCtxSynchronize")?;
        let mut rgba=vec![0u8;PIXELS*4];
        d.check(unsafe{(d.d2h)(rgba.as_mut_ptr().cast(),out.ptr,rgba.len())},"cuMemcpyDtoH")?;
        cpu_raster::unpremultiply(&mut rgba);
        Ok(rgba)
        })();
        let pop=guard.finish();
        let rgba=result?;
        pop?;
        Ok(rgba)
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
        let(v,m)=parity_fixture();let p=prepare(&v,&m).unwrap();
        assert_eq!(p.offsets.len(),257);assert!(p.refs.windows(2).any(|w|w[0]!=w[1]));
        for w in p.offsets.windows(2){assert!(p.refs[w[0]as usize..w[1]as usize].windows(2).all(|x|x[0]<x[1]));}
        let mut bad=v.clone();bad[0].pos[0]=f32::NAN;assert!(prepare(&bad,&m).is_err());
        let mut bad=v.clone();bad[0].color[0]=0.7;assert!(prepare(&bad,&m).is_err());
        assert!(prepare(&v,&[]).is_err());assert!(prepare(&v[..2],&[]).is_err());
        let big=v[..3].repeat(500);assert!(prepare(&big,&[]).is_err());
    }
    #[test]fn kernel_host_cpu_oracle(){
        let Ok(exe)=std::env::var("MAP_CUDA_HOST_ORACLE")else{return;};
        use std::{io::Write,process::{Command,Stdio}};
        let (mut v,m)=parity_fixture();
        for _ in 0..2{
            let p=prepare(&v,&m).unwrap();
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
