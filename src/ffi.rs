//! Versioned in-process C ABI. No server, listener, or child process.
//! See sdk/native/rustmap_sdk.h for ownership and thread-safety contracts.
use crate::{cuda::CudaRaster, gpu, sdk::{self, Backend, BlendMode, LocalCompositeLayer, LocalSource, LocalRaster, PostgisSnapshot, PostgisSpec, Style, Tile, VectorScene}};
use anyhow::{anyhow, ensure, Context, Result};
use serde::Deserialize;
use std::{
    cell::RefCell, collections::HashMap, panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice, str, sync::{Arc, Mutex, OnceLock, atomic::{AtomicU64, Ordering}},
};

const MAX_JSON: usize = 32 * 1024 * 1024;
const MAX_REQUEST: usize = 4 * 1024 * 1024;
const MAX_SOURCE_BYTES: usize = 128 * 1024 * 1024;
const MAX_SCENES: usize = 128;
const MAX_RENDERERS: usize = 64;
const MAX_BUFFERS: usize = 32;
const MAX_ERROR: usize = 4096;

type Renderers = HashMap<u64, Arc<Mutex<Renderer>>>;
static RENDERERS: OnceLock<Mutex<Renderers>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);
thread_local! { static ERROR: RefCell<String> = const { RefCell::new(String::new()) }; }

fn registry() -> &'static Mutex<Renderers> {
    RENDERERS.get_or_init(|| Mutex::new(HashMap::new()))
}
fn next_id() -> Result<u64> {
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
        .map_err(|_| anyhow!("SDK handle space exhausted"))
}
fn set_error(message: String) {
    // Limit error size without splitting a UTF-8 code point.
    let mut end = message.len().min(MAX_ERROR);
    while !message.is_char_boundary(end) { end -= 1; }
    ERROR.with(|e| *e.borrow_mut() = message[..end].replace('\0', "�"));
}
fn status(f: impl FnOnce() -> Result<()>) -> i32 {
    ERROR.with(|e| e.borrow_mut().clear());
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => 0,
        Ok(Err(err)) => { set_error(format!("{err:#}")); 1 }
        Err(_) => { set_error("native renderer panicked; discard the affected context".to_owned()); 2 }
    }
}
fn use_renderer<T>(id: u64, f: impl FnOnce(&mut Renderer) -> Result<T>) -> Result<T> {
    // Hold the registry lock only for lookup. Distinct contexts can render concurrently.
    let handle = registry().lock().map_err(|_| anyhow!("SDK registry poisoned"))?
        .get(&id).cloned().ok_or_else(|| anyhow!("invalid renderer handle"))?;
    let mut renderer = handle.lock().map_err(|_| anyhow!("SDK renderer poisoned; close it"))?;
    f(&mut renderer)
}
unsafe fn text<'a>(p: *const u8, len: usize, max: usize) -> Result<&'a str> {
    ensure!(len <= max, "SDK input exceeds allowed byte count");
    ensure!(len > 0 && !p.is_null(), "SDK input is null or empty");
    Ok(str::from_utf8(unsafe { slice::from_raw_parts(p, len) })?)
}

enum Device {
    Cpu,
    Wgpu(gpu::Gpu),
    Cuda(CudaRaster),
}
enum SceneSource { Vector(VectorScene), Raster(LocalRaster), Postgis(PostgisSnapshot) }
struct Renderer {
    device: Device,
    scenes: HashMap<u64, (SceneSource, usize)>,
    buffers: HashMap<u64, Vec<u8>>,
    source_bytes: usize,
}
impl Renderer {
    fn new(backend: u32) -> Result<Self> {
        let device = match backend {
            0 => Device::Cpu,
            1 => {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
                let device = runtime.block_on(gpu::Gpu::new()).context("initializing WGPU")?;
                ensure!(gpu::is_hardware(&device.adapter), "WGPU selected a software/unknown adapter; choose CPU explicitly or configure a physical GPU");
                Device::Wgpu(device)
            }
            2 => Device::Cuda(CudaRaster::new().context("initializing CUDA")?),
            _ => return Err(anyhow!("unknown SDK backend; expected CPU=0, WGPU=1 or CUDA=2")),
        };
        Ok(Self { device, scenes: HashMap::new(), buffers: HashMap::new(), source_bytes: 0 })
    }
    fn render(&mut self, tile: Tile, layers: &[Layer], format: u32) -> Result<Vec<u8>> {
        ensure!((1..=128).contains(&layers.len()), "SDK composition requires 1..128 layers");
        ensure!(format <= 1, "unknown output format; expected PNG=0 or RGBA8=1");
        let default_style = Style::default();
        let layers = layers.iter().map(|layer| {
            let (scene, _) = self.scenes.get(&layer.scene)
                .ok_or_else(|| anyhow!("invalid scene handle for this renderer"))?;
            let source=match scene {
                SceneSource::Vector(scene)=>LocalSource::Vector{scene,style:layer.style.as_ref().unwrap_or(&default_style)},
                SceneSource::Postgis(snapshot)=>LocalSource::Postgis{snapshot,style:layer.style.as_ref().unwrap_or(&default_style)},
                SceneSource::Raster(raster)=>{
                    ensure!(layer.style.is_none(),"raster composition layer must omit vector style");
                    LocalSource::Raster(raster)
                }
            };
            Ok(LocalCompositeLayer { source, opacity: layer.opacity, blend_mode: layer.blend_mode })
        }).collect::<Result<Vec<_>>>()?;
        let backend = match &mut self.device {
            Device::Cpu => Backend::Cpu,
            Device::Wgpu(device) => Backend::Vulkan(device),
            Device::Cuda(device) => Backend::Cuda(device),
        };
        if format == 0 { sdk::render_local_png(tile, &layers, backend) }
        else { sdk::render_local_rgba(tile, &layers, backend) }
    }
}
fn opaque() -> f32 { 1.0 }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    scene: u64,
    #[serde(default)]
    style: Option<Style>,
    #[serde(default = "opaque")]
    opacity: f32,
    #[serde(default)]
    blend_mode: BlendMode,
}

/// Version 1 of the C ABI, not a package version.
#[no_mangle]
pub extern "C" fn rustmap_v1_abi_version() -> u32 { 1 }

/// Copy the calling thread's last error including NUL termination. A null
/// buffer or zero capacity queries the required size. Does not clear error.
/// SAFETY: if cap > 0 and dst is non-null, dst must be writable for cap bytes.
#[no_mangle]
pub unsafe extern "C" fn rustmap_v1_last_error(dst: *mut u8, cap: usize) -> usize {
    ERROR.with(|e| {
        let message = e.borrow();
        let data = message.as_bytes();
        if !dst.is_null() && cap > 0 {
            let mut n = data.len().min(cap - 1);
            while !message.is_char_boundary(n) { n -= 1; }
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), dst, n); *dst.add(n) = 0; }
        }
        data.len() + 1
    })
}

/// SAFETY: out must point to a writable u64.
#[no_mangle]
pub unsafe extern "C" fn rustmap_v1_renderer_create(backend: u32, out: *mut u64) -> i32 {
    status(|| {
        ensure!(!out.is_null(), "renderer output is null");
        unsafe { *out = 0; }
        // Do not hold the registry lock during driver initialization.
        let renderer = Renderer::new(backend)?;
        let mut map = registry().lock().map_err(|_| anyhow!("SDK registry poisoned"))?;
        ensure!(map.len() < MAX_RENDERERS, "SDK renderer context limit reached");
        let id = next_id()?;
        map.insert(id, Arc::new(Mutex::new(renderer)));
        unsafe { *out = id; }
        Ok(())
    })
}
#[no_mangle]
pub extern "C" fn rustmap_v1_renderer_destroy(renderer: u64) -> i32 {
    status(|| {
        // Release backend resources outside registry lock; an in-flight call
        // already holding an Arc can finish, but no new lookup can succeed.
        let entry = registry().lock().map_err(|_| anyhow!("SDK registry poisoned"))?
            .remove(&renderer).ok_or_else(|| anyhow!("invalid renderer handle"))?;
        drop(entry);
        Ok(())
    })
}

/// Load a WGS84 GeoJSON scene once, and reuse its native index across render calls.
/// SAFETY: json must be readable for len bytes, out must be writable for one u64.
/// The regions must not overlap.
#[no_mangle]
pub unsafe extern "C" fn rustmap_v1_scene_load(renderer: u64, json: *const u8, len: usize, out: *mut u64) -> i32 {
    status(|| {
        ensure!(!out.is_null(), "scene output is null");
        unsafe { *out = 0; }
        let source = unsafe { text(json, len, MAX_JSON) }?;
        use_renderer(renderer, |r| {
            ensure!(r.scenes.len() < MAX_SCENES && len <= MAX_SOURCE_BYTES - r.source_bytes,
                "SDK scene count/source byte limit reached");
            let scene = VectorScene::from_geojson(source)?;
            let id = next_id()?;
            r.scenes.insert(id, (SceneSource::Vector(scene), len));
            r.source_bytes += len;
            unsafe { *out = id; }
            Ok(())
        })
    })
}
/// Load a physical local georeferenced RGB(A) Byte raster. This function
/// is always present; a build without sdk-gdal returns an explicit error.
/// SAFETY: path must be readable for len bytes, out writable for one u64.
/// The regions must not overlap.
#[no_mangle]
pub unsafe extern "C" fn rustmap_v1_raster_load(renderer:u64,path:*const u8,len:usize,out:*mut u64)->i32 {
    status(||{
        ensure!(!out.is_null(),"raster output is null");
        unsafe{*out=0;}
        let path=unsafe{text(path,len,32*1024)}?;
        use_renderer(renderer,|r|{
            ensure!(r.scenes.len()<MAX_SCENES,"SDK source count limit reached");
            let raster=LocalRaster::open(path)?;
            let id=next_id()?;
            r.scenes.insert(id,(SceneSource::Raster(raster),0));
            unsafe{*out=id;}
            Ok(())
        })
    })
}
/// Direct read-only typed PostGIS AOI snapshot. The credentials are
/// passed separately, used only during this load and never retained.
/// SAFETY: dsn and spec_json must be readable for the respective lengths,
/// out writable for one u64, and the regions must not overlap.
#[no_mangle]
pub unsafe extern "C" fn rustmap_v1_postgis_load(renderer:u64,dsn:*const u8,dsn_len:usize,spec_json:*const u8,spec_len:usize,out:*mut u64)->i32 {
    status(||{
        ensure!(!out.is_null(),"PostGIS output is null");
        unsafe{*out=0;}
        let dsn=unsafe{text(dsn,dsn_len,8192)}?;
        let spec:PostgisSpec=serde_json::from_str(unsafe{text(spec_json,spec_len,64*1024)}?)
            .context("invalid embedded PostGIS source spec")?;
        use_renderer(renderer,|r|{
            ensure!(r.scenes.len()<MAX_SCENES,"SDK source count limit reached");
            let runtime=tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            let snapshot=runtime.block_on(PostgisSnapshot::load(dsn,&spec))?;
            let bytes=snapshot.source_bytes();
            ensure!(bytes<=MAX_SOURCE_BYTES-r.source_bytes,"SDK source byte limit reached");
            let id=next_id()?;
            r.scenes.insert(id,(SceneSource::Postgis(snapshot),bytes));
            r.source_bytes+=bytes;
            unsafe{*out=id;}
            Ok(())
        })
    })
}
#[no_mangle]
pub extern "C" fn rustmap_v1_scene_destroy(renderer: u64, scene: u64) -> i32 {
    status(|| use_renderer(renderer, |r| {
        let (_, len) = r.scenes.remove(&scene).ok_or_else(|| anyhow!("invalid scene handle for this renderer"))?;
        r.source_bytes -= len;
        Ok(())
    }))
}

/// SAFETY: C-layout output; caller must use buffer_copy and buffer_destroy.
/// No Rust allocation pointer crosses the ABI.
#[repr(C)]
pub struct RustMapBuffer {
    pub id: u64,
    pub len: usize,
}

/// SAFETY: layers_json must be readable for len bytes, out writable for
/// one RustMapBuffer. Those regions must not overlap.
#[no_mangle]
pub unsafe extern "C" fn rustmap_v1_render(
    renderer: u64, z: u32, x: u32, y: u32, format: u32,
    layers_json: *const u8, len: usize, out: *mut RustMapBuffer,
) -> i32 {
    status(|| {
        ensure!(!out.is_null(), "render output is null");
        unsafe { *out = RustMapBuffer { id: 0, len: 0 }; }
        let tile = Tile::new(u8::try_from(z).context("invalid zoom")?, x, y)?;
        let json = unsafe { text(layers_json, len, MAX_REQUEST) }?;
        let layers: Vec<Layer> = serde_json::from_str(json).context("invalid composition")?;
        use_renderer(renderer, |r| {
            ensure!(r.buffers.len() < MAX_BUFFERS, "SDK outstanding buffer limit reached; release previous results");
            let output = r.render(tile, &layers, format)?;
            let id = next_id()?;
            let len = output.len();
            r.buffers.insert(id, output);
            unsafe { *out = RustMapBuffer { id, len }; }
            Ok(())
        })
    })
}

/// SAFETY: dst must be writable for cap bytes. No bytes are written on error.
#[no_mangle]
pub unsafe extern "C" fn rustmap_v1_buffer_copy(renderer: u64, id: u64, dst: *mut u8, cap: usize) -> i32 {
    status(|| use_renderer(renderer, |r| {
        let data = r.buffers.get(&id).ok_or_else(|| anyhow!("invalid buffer handle for this renderer"))?;
        ensure!(!dst.is_null() && cap >= data.len(), "buffer destination too small or null");
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len()); }
        Ok(())
    }))
}
#[no_mangle]
pub extern "C" fn rustmap_v1_buffer_destroy(renderer: u64, id: u64) -> i32 {
    status(|| use_renderer(renderer, |r| {
        r.buffers.remove(&id).ok_or_else(|| anyhow!("invalid buffer handle for this renderer"))?;
        Ok(())
    }))
}
