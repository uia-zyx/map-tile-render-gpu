//! Experimental offscreen 3D GPU PBR backend for ground-registered XYZ tiles.
//! Uses the same world-space mesh/camera contract as the CPU reference. No
//! window, external image download, or transformations of previously rendered PNGs.
use super::{gpu::is_hardware, oblique_raster::{Camera, Lighting, Mesh, TileRect, Triangle, WORLD, metres_per_pixel}};
use anyhow::{anyhow, ensure, Result};
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use super::{material_assets::{MaterialTextures,FoliageTexture},oblique_gpu_imagery::GpuImagery,oblique_imagery::ImageryBlend};

const COLOR:wgpu::TextureFormat=wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH:wgpu::TextureFormat=wgpu::TextureFormat::Depth24PlusStencil8;
const SHADOW_FORMAT:wgpu::TextureFormat=wgpu::TextureFormat::Depth32Float;
const SHADER:&str=include_str!("oblique_pbr.wgsl");
const SUN:[f32;3]=[-0.48,-0.37,0.794];

#[repr(u32)]
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum MaterialKind{#[default] Neutral=0, Water=1, Grass=2, Ground=3, Masonry=4, Asphalt=5, Unlit=6}

/// Metallic/roughness PBR parameters plus deterministic analytic normal/bump
/// maps. `displacement_m` moves mesh vertices only for explicitly selected
/// Ground materials; use a tessellated DEM surface. This is not a texture-file
/// or glTF material importer. Values are validated before GPU allocation.
#[derive(Clone,Copy,Debug,PartialEq,Deserialize,Serialize)]
#[serde(default,deny_unknown_fields)]
pub struct PbrMaterial {
    pub kind:MaterialKind,
    pub roughness:f32,
    pub metallic:f32,
    pub ao:f32,
    pub normal_strength:f32,
    pub displacement_m:f32,
    /// Illustrative distance from mapped shore, not measured water depth.
    #[serde(skip_serializing_if="Option::is_none")] pub water_shelf_m:Option<f32>,
    #[serde(skip_serializing_if="Option::is_none")] pub water_shallow_mix:Option<f32>,
    /// Linear emission color; independent of incident light.
    pub emissive:[f32;3],
}
impl Default for PbrMaterial{fn default()->Self{Self::preset(MaterialKind::Neutral)}}
impl PbrMaterial{
    pub fn preset(kind:MaterialKind)->Self{
        let (roughness,metallic,ao,normal_strength)=match kind{
            MaterialKind::Water=>(0.12,0.0,1.0,0.32),
            MaterialKind::Grass=>(0.91,0.0,0.82,0.20),
            MaterialKind::Ground=>(0.90,0.0,0.85,0.43),
            MaterialKind::Masonry=>(0.78,0.0,0.92,0.32),
            MaterialKind::Asphalt=>(0.96,0.0,0.95,0.15),
            _=>(0.78,0.0,1.0,0.0),
        };
        Self{kind,roughness,metallic,ao,normal_strength,displacement_m:0.0,water_shelf_m:None,water_shallow_mix:None,emissive:[0.;3]}
    }
    pub fn optical_shelf_m(self)->f64{f64::from(self.water_shelf_m.unwrap_or(520.))}
    pub fn shallow_mix(self)->f64{f64::from(self.water_shallow_mix.unwrap_or(1.))}
    pub fn validate(self)->Result<()>{
        ensure!(self.kind==MaterialKind::Water||(self.water_shelf_m.is_none()&&self.water_shallow_mix.is_none()),"optical shelf is a water-only material setting");
        ensure!(self.water_shelf_m.is_none_or(|v|v.is_finite()&&(0.0..=2000.0).contains(&v)),"invalid optical water shelf width");
        ensure!(self.water_shallow_mix.is_none_or(|v|v.is_finite()&&(0.0..=1.0).contains(&v)),"invalid optical water shallow colour mix");
        ensure!([self.roughness,self.metallic,self.ao].iter().all(|v|v.is_finite()&&(0.0..=1.0).contains(v)),"invalid PBR coefficients");
        ensure!(self.normal_strength.is_finite()&&(0.0..=4.0).contains(&self.normal_strength),"invalid PBR normal strength");
        ensure!(self.displacement_m.is_finite()&&(0.0..=10.0).contains(&self.displacement_m),"invalid PBR displacement");
        ensure!(self.kind==MaterialKind::Ground||self.displacement_m==0.0,"vertex displacement is limited to tessellated ground");
        ensure!(self.emissive.iter().all(|v|v.is_finite()&&(0.0..=4.0).contains(v)),"invalid PBR emission");
        Ok(())
    }
}
/// Layer ordering is authoritative; explicit material assignments are per
/// triangle order and never inferred from its paint color.
pub type MaterialPalette=BTreeMap<u32,PbrMaterial>;

#[repr(C)]
#[derive(Clone,Copy,Pod,Zeroable)]
struct Vertex{clip:[f32;3],pos:[f32;3],normal:[f32;3],color:[f32;3],pbr:[f32;4],emission_kind:[f32;4],depth_plane:[f32;4],imagery:f32,material_uv:[f32;2],material_surface:[f32;4],leaf_uv:[f32;2],leaf:f32}
#[repr(C)]
#[derive(Clone,Copy,Pod,Zeroable)]
struct LightVertex{pos:[f32;3],uv:[f32;2],leaf:f32}
#[repr(C)]
#[derive(Clone,Copy,Pod,Zeroable)]
struct Globals{light:[f32;4],view_dir:[f32;4],ambient:[f32;4],settings:[f32;4],world_cells:[i32;4],shadow_pos:[f32;4],shadow_depth:[f32;4],imagery_rect:[f32;4],imagery_settings:[f32;4],solar_color:[f32;4]}
struct Targets{size:u32,samples:u32,color:wgpu::Texture,msaa_color:Option<wgpu::Texture>,depth:wgpu::Texture,readback:wgpu::Buffer}
struct PipelineSet{ground:wgpu::RenderPipeline,solid:wgpu::RenderPipeline,terrain:wgpu::RenderPipeline,shadow:wgpu::RenderPipeline}
pub struct GpuPbrRenderer{
    device:wgpu::Device,queue:wgpu::Queue,
    single:PipelineSet,multisample:Option<PipelineSet>,
    uniform:wgpu::Buffer,bind:wgpu::BindGroup,shadow_bind:wgpu::BindGroup,shadow_layout:wgpu::BindGroupLayout,shadow_sampler:wgpu::Sampler,light_pipeline:wgpu::RenderPipeline,light_foliage_pipeline:wgpu::RenderPipeline,light_target:wgpu::Texture,light_size:u32,light_vertex:wgpu::Buffer,light_capacity:u64,vertex:wgpu::Buffer,capacity:u64,targets:Targets,
    pub adapter:wgpu::AdapterInfo,pub sample_count:u32,pub max_sample_count:u32,pub anisotropy:u16,_material_textures:MaterialTextures,imagery:GpuImagery,foliage:FoliageTexture,
}
#[derive(Debug)]
pub struct PbrRendered{pub rgba:Vec<u8>,pub size:usize,pub triangles:usize,pub submitted_triangles:usize,pub upload_bytes:usize,pub shadow_map_size:u32,pub shadow_triangles:usize,pub aa_samples:u32}
fn srgb_to_linear(v:u8)->f32{let x=v as f32/255.;if x<=0.04045{x/12.92}else{((x+0.055)/1.055).powf(2.4)}}
fn unpremultiply_coverage(rgba:&mut [u8]){
    for p in rgba.chunks_exact_mut(4){
        if p[3]==0{p[..3].fill(0);}else if p[3]<255{
            let a=p[3] as f32/255.;
            for c in &mut p[..3]{let x=(srgb_to_linear(*c)/a).clamp(0.,1.);let y=if x<=0.0031308{x*12.92}else{1.055*x.powf(1./2.4)-0.055};*c=(y*255.).round().clamp(0.,255.) as u8;}
        }
    }
}
fn normal(p:[[f64;3];3])->Option<[f32;3]>{
    let a=[p[1][0]-p[0][0],p[1][1]-p[0][1],p[1][2]-p[0][2]];
    let b=[p[2][0]-p[0][0],p[2][1]-p[0][1],p[2][2]-p[0][2]];
    let n=[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
    let len=n[0].hypot(n[1]).hypot(n[2]);if len<1e-14{None}else{Some(n.map(|x|(x/len) as f32))}
}
#[derive(Clone,Copy)]
struct Projection{origin:[f64;2],m:f64,size:f64,u:[f64;2],tan:f64,sin:f64,cos:f64,range:f64,center_depth:f64}
impl Projection{
    fn new(rect:TileRect,camera:Camera)->Self{
        let m=metres_per_pixel(rect.z);let size=rect.size() as f64;
        let [ox,oy]=rect.origin();let origin=[ox as f64*m-WORLD,WORLD-oy as f64*m];
        let t=(camera.tilt as f64).to_radians();let a=(camera.azimuth as f64).to_radians();
        // Camera-relative depth avoids loss of f32 precision near the world edge.
        // Fixed range per zoom, independent of geometry/tile span.
        Self{origin,m,size,u:[a.sin(),a.cos()],tan:t.tan(),sin:t.sin(),cos:t.cos(),range:(8192.*m).max(131_072.),center_depth:0.}
    }
    fn project(self,p:[f64;3])->[f64;3]{
        let x=p[0]-self.origin[0];let y=p[1]-self.origin[1];
        [(x-self.u[0]*p[2]*self.tan)/self.m,(self.u[1]*p[2]*self.tan-y)/self.m,
         0.5+((self.u[0]*x+self.u[1]*y)*self.sin+p[2]*self.cos-self.center_depth)/self.range]
    }
    /// Fit physical camera depth to screen rectangle and actual source
    /// altitude bounds. For a visible screen point depth is dot(screen,u)
    /// * sin(tilt) + z/cos(tilt), so even enormous offscreen polygon
    /// vertices don't waste the quantization range. Flat reference unchanged.
    fn fit_terrain_depth(mut self,mesh:&Mesh,palette:&MaterialPalette)->Self{
        if !mesh.dem_surface(){return self}
        let Some((lo,hi))=light_bounds(mesh,palette) else{return self};
        let extent=self.size*self.m;
        let x=self.u[0]*self.sin*extent;let y=-self.u[1]*self.sin*extent;
        let min=x.min(0.)+y.min(0.)+lo/self.cos;
        let max=x.max(0.)+y.max(0.)+hi/self.cos;
        self.center_depth=(min+max)*0.5;
        self.range=(max-min+8.).max(32.);
        self
    }
    fn texture_coord(self,p:[f64;3])->[f32;3]{
        [((p[0]-self.origin[0])+self.origin[0].rem_euclid(1024.)) as f32,((p[1]-self.origin[1])+self.origin[1].rem_euclid(1024.)) as f32,p[2] as f32]
    }
}
fn displace(mut p:[f64;3],material:PbrMaterial)->[f64;3]{
    if material.displacement_m>0.{
        // Demonstration physical vertex displacement: same function at shared
        // coordinates, in real metres converted to Mercator vertical scale.
        let x=p[0].rem_euclid(256.)*std::f64::consts::TAU/256.;
        let y=p[1].rem_euclid(256.)*std::f64::consts::TAU/256.;
        let h=(x*4.+y*3.).sin()*0.32+(x*2.-y*5.).cos()*0.20+0.52;
        p[2]+=super::oblique_raster::mercator_height(h*material.displacement_m as f64,p[1]);
    } p
}
fn prepare(t:&Triangle,mut material:PbrMaterial,p:Projection)->Option<[Vertex;3]>{
    if t.shadow{material=PbrMaterial::preset(MaterialKind::Unlit);}
    let points=t.vertices.map(|v|displace(v,material));
    let v=points.map(|v|p.project(v));
    if v.iter().any(|a|a.iter().any(|x|!x.is_finite())){return None}
    if (0..2).any(|axis|v.iter().all(|a|a[axis]<0.)||v.iter().all(|a|a[axis]>p.size)){return None}
    // Flat polygons supplied with arbitrary winding should be lit from above.
    let mut n=normal(points)?;if n[2] < -0.9999 {n=n.map(|x|-x);}
    let color=t.color.map(srgb_to_linear);
    let ex=v[1][0]-v[0][0];let ey=v[1][1]-v[0][1];let ez=v[1][2]-v[0][2];
    let fx=v[2][0]-v[0][0];let fy=v[2][1]-v[0][1];let fz=v[2][2]-v[0][2];
    let area=ex*fy-ey*fx;
    let depth_plane=if area.abs()>1e-14{
        let ax=(ez*fy-ey*fz)/area;let ay=(ex*fz-ez*fx)/area;
        let half=p.size*0.5;
        let center=v[0][2]+ax*(half-v[0][0])+ay*(half-v[0][1]);
        [ax as f32,ay as f32,center as f32,half as f32]
    }else{[0.,0.,0.,0.]};

    Some(std::array::from_fn(|i|Vertex{
        clip:[(v[i][0]/p.size*2.-1.) as f32,(1.-v[i][1]/p.size*2.) as f32,v[i][2] as f32],
        pos:p.texture_coord(points[i]),normal:n,color,
        pbr:[material.roughness,material.metallic,material.ao,material.normal_strength],
        emission_kind:[material.emissive[0],material.emissive[1],material.emissive[2],material.kind as u32 as f32],depth_plane,imagery:0.,material_uv:[0.;2],material_surface:[0.;4],leaf_uv:[0.;2],leaf:0.,
    }))
}
// Bound projected bounding-box work like the CPU reference. Triangle limits
// alone do not protect from many full-viewport overlapping shapes.
fn estimated_pixel_work(v:&[Vertex;3],size:u32)->u64{
    let size=size as f32;
    let coord=|p:&Vertex,axis:usize|(p.clip[axis]*0.5+0.5)*size;
    let count=|axis:usize|{
        let lo=v.iter().map(|p|coord(p,axis)).fold(f32::INFINITY,f32::min).floor().clamp(0.,size);
        let hi=v.iter().map(|p|coord(p,axis)).fold(f32::NEG_INFINITY,f32::max).ceil().clamp(0.,size);
        (hi-lo).max(0.) as u64
    };
    count(0).saturating_mul(count(1))
}
impl Targets{
 fn new(device:&wgpu::Device,size:u32,samples:u32)->Self{
    let texture=|label,format,usage,sample_count|device.create_texture(&wgpu::TextureDescriptor{label:Some(label),size:wgpu::Extent3d{width:size,height:size,depth_or_array_layers:1},mip_level_count:1,sample_count,dimension:wgpu::TextureDimension::D2,format,usage,view_formats:&[]});
    let color=texture("3D tile color",COLOR,wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::COPY_SRC,1);
    let msaa_color=(samples>1).then(||texture("3D MSAA color",COLOR,wgpu::TextureUsages::RENDER_ATTACHMENT,samples));
    let depth=texture("3D tile depth/stencil",DEPTH,wgpu::TextureUsages::RENDER_ATTACHMENT,samples);
    // Tile sizes 256/512/1024 guarantee rows aligned to 256 bytes.
    let readback=device.create_buffer(&wgpu::BufferDescriptor{label:Some("3D RGBA readback"),size:(size*size*4) as u64,usage:wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::MAP_READ,mapped_at_creation:false});
    Self{size,samples,color,msaa_color,depth,readback}
 }
}
/// Parallel sun projection: q = xy - sun.xy / sun.z * z, so points
/// on the same sunlight ray share q. Highest z wins. Global-grid snapping
/// keeps neighboring metatiles' samples aligned at equal shadow GSD.
#[derive(Clone,Copy,Debug)]
struct LightProjection{origin:[f64;2],step:f64,size:u32,z_min:f64,z_range:f64,slope:[f64;2]}
impl LightProjection{
    fn new(p:Projection,z_min:f64,z_max:f64,size:u32)->Self{
        Self::with_sun(p,z_min,z_max,size,SUN)
    }
    fn with_sun(p:Projection,z_min:f64,z_max:f64,size:u32,sun:[f32;3])->Self{
        let slope=[sun[0] as f64/sun[2] as f64,sun[1] as f64/sun[2] as f64];
        let offset=[p.u[0]*p.tan-slope[0],p.u[1]*p.tan-slope[1]];
        let (lo_x,hi_x)=((offset[0]*z_min).min(offset[0]*z_max),(offset[0]*z_min).max(offset[0]*z_max));
        let (lo_y,hi_y)=((offset[1]*z_min).min(offset[1]*z_max),(offset[1]*z_min).max(offset[1]*z_max));
        let lo=[p.origin[0]+lo_x,p.origin[1]-p.size*p.m+lo_y];
        let hi=[p.origin[0]+p.size*p.m+hi_x,p.origin[1]+hi_y];
        let mut step=p.m*0.5;
        while (hi[0]-lo[0]).max(hi[1]-lo[1])>(size as f64-8.)*step{step*=2.;}
        Self{origin:lo.map(|v|(v/step).floor()*step-3.*step),step,size,z_min:z_min-2.,z_range:(z_max-z_min+4.).max(4.),slope}
    }
    fn uv(self,v:[f64;3])->[f64;2]{
        let q=[v[0]-self.slope[0]*v[2],v[1]-self.slope[1]*v[2]];
        [(q[0]-self.origin[0])/self.step,(q[1]-self.origin[1])/self.step]
    }
    fn uniforms(self,p:Projection)->([f32;4],[f32;4]){
        let chart=[p.origin[0]-p.origin[0].rem_euclid(1024.),p.origin[1]-p.origin[1].rem_euclid(1024.)];
        ([ (self.origin[0]-chart[0]) as f32,(self.origin[1]-chart[1]) as f32,(1./(self.step*self.size as f64)) as f32,self.step as f32],
         [self.z_min as f32,(1./self.z_range) as f32,1./self.size as f32,1.])
    }
}
fn light_texture(device:&wgpu::Device,size:u32)->wgpu::Texture{
    device.create_texture(&wgpu::TextureDescriptor{label:Some("terrain sun depth"),size:wgpu::Extent3d{width:size,height:size,depth_or_array_layers:1},mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,format:SHADOW_FORMAT,usage:wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::TEXTURE_BINDING,view_formats:&[]})
}
fn light_bounds(mesh:&Mesh,palette:&MaterialPalette)->Option<(f64,f64)>{
    let mut lo=f64::INFINITY;let mut hi=f64::NEG_INFINITY;
    for t in mesh.triangles().iter().filter(|t|!t.shadow){
        let mat=palette.get(&t.order).copied().unwrap_or_default();
        for v in t.vertices.map(|v|displace(v,mat)){lo=lo.min(v[2]);hi=hi.max(v[2]);}
    }
    (lo.is_finite()&&hi.is_finite()).then_some((lo,hi))
}
fn light_geometry(mesh:&Mesh,palette:&MaterialPalette,p:Projection,l:LightProjection,budget:u64)->Option<(Vec<LightVertex>,u32)>{
    let mut out=Vec::new();let mut leaves=Vec::new();let mut work=0u64;let size=l.size as f64;
    for (i,t) in mesh.triangles().iter().enumerate().filter(|(_,t)|!t.shadow){
        let mat=palette.get(&t.order).copied().unwrap_or_default();
        let v=t.vertices.map(|v|displace(v,mat));let uv=v.map(|v|l.uv(v));
        if (0..2).any(|axis|uv.iter().all(|v|v[axis]<0.)||uv.iter().all(|v|v[axis]>size)){continue}
        let extent=|axis:usize|{
            let lo=uv.iter().map(|v|v[axis]).fold(f64::INFINITY,f64::min).floor().clamp(0.,size);
            let hi=uv.iter().map(|v|v[axis]).fold(f64::NEG_INFINITY,f64::max).ceil().clamp(0.,size);
            (hi-lo).max(0.) as u64
        };
        work=work.saturating_add(extent(0).saturating_mul(extent(1)));
        if work>budget{return None}
        let uv=mesh.foliage_uv(i);
        let target=if uv.is_some(){&mut leaves}else{&mut out};
        target.extend((0..3).map(|j|LightVertex{pos:p.texture_coord(v[j]),uv:uv.map_or([0.;2],|u|u[j]),leaf:if uv.is_some(){1.}else{0.}}));
    }
    let opaque=out.len()as u32;out.extend(leaves);Some((out,opaque))
}
fn vertex_buffer(device:&wgpu::Device,capacity:u64)->wgpu::Buffer{
    device.create_buffer(&wgpu::BufferDescriptor{label:Some("3D vertex buffer"),size:capacity,usage:wgpu::BufferUsages::VERTEX|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false})
}
impl GpuPbrRenderer{
    /// Hardware policy and vendor/backend selection match the existing 2D
    /// WGPU renderer. SwiftShader/llvmpipe are never advertised as hardware.
    pub async fn new(require_hardware:bool)->Result<Self>{Self::new_with_samples(require_hardware,0).await}
    /// 0/4: request 4x MSAA with capability fallback; 1: single sample.
    pub async fn new_with_samples(require_hardware:bool,requested_samples:u32)->Result<Self>{
        ensure!(matches!(requested_samples,0|1|4),"3D AA samples must be auto(0), 1 or 4");
        let strict=require_hardware||super::gpu::hardware_required()?;
        let backends=match std::env::var("MAP_GPU_BACKEND").as_deref(){
            Ok("vulkan")=>wgpu::Backends::VULKAN,Ok("gl")=>wgpu::Backends::GL,
            Ok("auto")|Err(_)=>wgpu::Backends::VULKAN|wgpu::Backends::GL,_=>return Err(anyhow!("invalid MAP_GPU_BACKEND")),
        };
        let vendor=match std::env::var("MAP_GPU_VENDOR").as_deref(){Ok("nvidia")=>Some(0x10de),Ok("amd")=>Some(0x1002),Ok("intel")=>Some(0x8086),Ok("any")|Err(_)=>None,_=>return Err(anyhow!("invalid MAP_GPU_VENDOR"))};
        #[cfg(target_os="linux")]
        super::gpu::linux_diagnostics();
        let instance=wgpu::Instance::new(&wgpu::InstanceDescriptor{backends,..Default::default()});
        let mut adapters:Vec<_>=instance.enumerate_adapters(backends).into_iter().map(|a|{let i=a.get_info();(a,i)}).collect();
        tracing::info!(target:"map_tile_render_gpu::oblique",?backends,?vendor,strict,count=adapters.len(),"3D graphics adapter discovery");
        for (_,info) in &adapters{
            tracing::info!(target:"map_tile_render_gpu::oblique",adapter=%super::gpu::adapter_description(info),
              eligible=super::gpu::eligible(info,vendor,strict),"3D graphics adapter");
        }
        let discovered=adapters.iter().map(|(_,i)|super::gpu::adapter_description(i)).collect::<Vec<_>>().join("; ");
        adapters.retain(|(_,i)|super::gpu::eligible(i,vendor,strict));
        adapters.sort_by_key(|(_,i)|std::cmp::Reverse(super::gpu::adapter_rank(i)));
        let mut errors=vec![];
        for (adapter,info) in adapters{
            match Self::from_adapter(adapter,requested_samples).await{
                Ok(v)=>{tracing::info!(target:"map_tile_render_gpu::oblique",adapter=%super::gpu::adapter_description(&info),"selected 3D graphics adapter");return Ok(v)},
                Err(e)=>errors.push(format!("{}: {e:#}",super::gpu::adapter_description(&info)))
            }
        }
        Err(anyhow!("no usable 3D graphics adapter; backend={backends:?}; vendor={vendor:?}; hardware_required={strict}; discovered={}; initialization_errors={errors:?}. CUDA/nvidia-smi visibility does not establish Vulkan or OpenGL support; inspect --gpu-info / --vulkan-info / --gl-info.",if discovered.is_empty(){"none"}else{&discovered}))
    }
    async fn from_adapter(adapter:wgpu::Adapter,requested_samples:u32)->Result<Self>{
        let info=adapter.get_info();
        let color_flags=adapter.get_texture_format_features(COLOR).flags;
        let depth_flags=adapter.get_texture_format_features(DEPTH).flags;
        let supports_msaa=color_flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4|wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)&&depth_flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4);
        let sample_count=if requested_samples!=1&&supports_msaa{4}else{1};
        let anisotropy=if adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING){8}else{1};
        let (device,queue)=adapter.request_device(&wgpu::DeviceDescriptor{label:Some("3D PBR tile renderer"),required_features:wgpu::Features::empty(),required_limits:wgpu::Limits::downlevel_defaults(),memory_hints:wgpu::MemoryHints::Performance},None).await?;
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader=device.create_shader_module(wgpu::ShaderModuleDescriptor{label:Some("3D world-space PBR"),source:wgpu::ShaderSource::Wgsl(SHADER.into())});
        let material_textures=MaterialTextures::with_anisotropy(&device,&queue,anisotropy)?;
        let imagery=GpuImagery::new(&device,&queue,None,anisotropy);
        let foliage=FoliageTexture::new(&device,&queue,anisotropy)?;
        let texture_entry=|binding|wgpu::BindGroupLayoutEntry{binding,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Texture{sample_type:wgpu::TextureSampleType::Float{filterable:true},view_dimension:wgpu::TextureViewDimension::D2Array,multisampled:false},count:None};
        let light_size=1024;let light_target=light_texture(&device,light_size);
        let shadow_sampler=device.create_sampler(&wgpu::SamplerDescriptor{label:Some("terrain sun PCF compare"),compare:Some(wgpu::CompareFunction::GreaterEqual),..Default::default()});
        let shadow_layout=device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor{label:Some("3D light/camera and CC0 materials, terrain sun map"),entries:&[wgpu::BindGroupLayoutEntry{binding:0,visibility:wgpu::ShaderStages::VERTEX_FRAGMENT,ty:wgpu::BindingType::Buffer{ty:wgpu::BufferBindingType::Uniform,has_dynamic_offset:false,min_binding_size:None},count:None},texture_entry(1),texture_entry(2),wgpu::BindGroupLayoutEntry{binding:3,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),count:None},wgpu::BindGroupLayoutEntry{binding:4,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Texture{sample_type:wgpu::TextureSampleType::Depth,view_dimension:wgpu::TextureViewDimension::D2,multisampled:false},count:None},wgpu::BindGroupLayoutEntry{binding:5,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),count:None},wgpu::BindGroupLayoutEntry{binding:6,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Texture{sample_type:wgpu::TextureSampleType::Float{filterable:true},view_dimension:wgpu::TextureViewDimension::D2,multisampled:false},count:None},wgpu::BindGroupLayoutEntry{binding:7,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),count:None},texture_entry(8),wgpu::BindGroupLayoutEntry{binding:9,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Texture{sample_type:wgpu::TextureSampleType::Float{filterable:true},view_dimension:wgpu::TextureViewDimension::D2,multisampled:false},count:None},wgpu::BindGroupLayoutEntry{binding:10,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),count:None}]});
        let pipe_layout=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor{label:Some("3D PBR pipeline layout"),bind_group_layouts:&[&shadow_layout],push_constant_ranges:&[]});
        let attrs=wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x3,3=>Float32x3,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32,8=>Float32x2,9=>Float32x4,10=>Float32x2,11=>Float32];
        let pipeline=|shadow:bool,flat_ground:bool,terrain_depth:bool,count:u32|{
            let face=wgpu::StencilFaceState{compare:if shadow{wgpu::CompareFunction::Equal}else{wgpu::CompareFunction::Always},fail_op:wgpu::StencilOperation::Keep,depth_fail_op:wgpu::StencilOperation::Keep,pass_op:if shadow{wgpu::StencilOperation::IncrementClamp}else{wgpu::StencilOperation::Replace}};
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{
                label:Some(if shadow{"3D shadow mask"}else{"3D PBR depth raster"}),layout:Some(&pipe_layout),
                vertex:wgpu::VertexState{module:&shader,entry_point:Some("vertex"),compilation_options:Default::default(),buffers:&[wgpu::VertexBufferLayout{array_stride:std::mem::size_of::<Vertex>() as u64,step_mode:wgpu::VertexStepMode::Vertex,attributes:&attrs}]},
                primitive:wgpu::PrimitiveState{cull_mode:None,..Default::default()},
                depth_stencil:Some(wgpu::DepthStencilState{format:DEPTH,depth_write_enabled:!shadow,depth_compare:if shadow||flat_ground{wgpu::CompareFunction::Always}else{wgpu::CompareFunction::GreaterEqual},stencil:wgpu::StencilState{front:face,back:face,read_mask:0xff,write_mask:0xff},bias:Default::default()}),
                multisample:wgpu::MultisampleState{count,..Default::default()},fragment:Some(wgpu::FragmentState{module:&shader,entry_point:Some(if shadow{"shadow_fragment"}else if terrain_depth{"terrain_fragment"}else{"fragment"}),compilation_options:Default::default(),targets:&[Some(wgpu::ColorTargetState{format:COLOR,blend:if shadow{Some(wgpu::BlendState::ALPHA_BLENDING)}else{None},write_mask:wgpu::ColorWrites::ALL})]}),multiview:None,cache:None
            })
        };
        let set=|count|PipelineSet{ground:pipeline(false,true,false,count),solid:pipeline(false,false,false,count),terrain:pipeline(false,false,true,count),shadow:pipeline(true,false,false,count)};
        let single=set(1);let multisample=supports_msaa.then(||set(4));
        let max_sample_count=if supports_msaa{4}else{1};
        let light_layout=device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor{label:Some("terrain sun pass light coordinates"),entries:&[wgpu::BindGroupLayoutEntry{binding:0,visibility:wgpu::ShaderStages::VERTEX,ty:wgpu::BindingType::Buffer{ty:wgpu::BufferBindingType::Uniform,has_dynamic_offset:false,min_binding_size:None},count:None},wgpu::BindGroupLayoutEntry{binding:9,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Texture{sample_type:wgpu::TextureSampleType::Float{filterable:true},view_dimension:wgpu::TextureViewDimension::D2,multisampled:false},count:None},wgpu::BindGroupLayoutEntry{binding:10,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),count:None}]});
        let light_pipe=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor{label:Some("terrain sun pass"),bind_group_layouts:&[&light_layout],push_constant_ranges:&[]});
        let light_attrs=wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32];
        let light_pipeline_for=|masked:bool|device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{label:Some(if masked{"terrain cutout directional depth"}else{"terrain opaque directional depth"}),layout:Some(&light_pipe),vertex:wgpu::VertexState{module:&shader,entry_point:Some("light_vertex"),compilation_options:Default::default(),buffers:&[wgpu::VertexBufferLayout{array_stride:std::mem::size_of::<LightVertex>() as u64,step_mode:wgpu::VertexStepMode::Vertex,attributes:&light_attrs}]},primitive:wgpu::PrimitiveState{cull_mode:None,..Default::default()},depth_stencil:Some(wgpu::DepthStencilState{format:SHADOW_FORMAT,depth_write_enabled:true,depth_compare:wgpu::CompareFunction::GreaterEqual,stencil:Default::default(),bias:Default::default()}),multisample:Default::default(),fragment:masked.then_some(wgpu::FragmentState{module:&shader,entry_point:Some("light_fragment"),compilation_options:Default::default(),targets:&[]}),multiview:None,cache:None});
        let light_pipeline=light_pipeline_for(false);let light_foliage_pipeline=light_pipeline_for(true);
        let uniform=device.create_buffer(&wgpu::BufferDescriptor{label:Some("3D global lighting"),size:std::mem::size_of::<Globals>() as u64,usage:wgpu::BufferUsages::UNIFORM|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false});
        let bind=Self::main_bind(&device,&shadow_layout,&uniform,&material_textures,&light_target,&shadow_sampler,&imagery,&foliage);
        let shadow_bind=device.create_bind_group(&wgpu::BindGroupDescriptor{label:Some("terrain depth light coordinates"),layout:&light_layout,entries:&[wgpu::BindGroupEntry{binding:0,resource:uniform.as_entire_binding()},wgpu::BindGroupEntry{binding:9,resource:wgpu::BindingResource::TextureView(&foliage.view)},wgpu::BindGroupEntry{binding:10,resource:wgpu::BindingResource::Sampler(&foliage.sampler)}]});
        let light_capacity=65536;let light_vertex=vertex_buffer(&device,light_capacity);
        let capacity=65536;let vertex=vertex_buffer(&device,capacity);let targets=Targets::new(&device,256,sample_count);
        if let Some(e)=device.pop_error_scope().await{return Err(anyhow!("3D GPU pipeline validation: {e}"))}
        Ok(Self{device,queue,single,multisample,uniform,bind,shadow_bind,shadow_layout,shadow_sampler,light_pipeline,light_foliage_pipeline,light_target,light_size,light_vertex,light_capacity,vertex,capacity,targets,adapter:info,sample_count,max_sample_count,anisotropy,_material_textures:material_textures,imagery,foliage})
    }
    fn main_bind(device:&wgpu::Device,layout:&wgpu::BindGroupLayout,uniform:&wgpu::Buffer,materials:&MaterialTextures,target:&wgpu::Texture,sampler:&wgpu::Sampler,imagery:&GpuImagery,foliage:&FoliageTexture)->wgpu::BindGroup{
        let view=target.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor{label:Some("3D light and material bindings"),layout,entries:&[
            wgpu::BindGroupEntry{binding:0,resource:uniform.as_entire_binding()},
            wgpu::BindGroupEntry{binding:1,resource:wgpu::BindingResource::TextureView(&materials.diffuse_view)},
            wgpu::BindGroupEntry{binding:2,resource:wgpu::BindingResource::TextureView(&materials.packed_view)},
            wgpu::BindGroupEntry{binding:3,resource:wgpu::BindingResource::Sampler(&materials.sampler)},
            wgpu::BindGroupEntry{binding:4,resource:wgpu::BindingResource::TextureView(&view)},
            wgpu::BindGroupEntry{binding:5,resource:wgpu::BindingResource::Sampler(sampler)},
            wgpu::BindGroupEntry{binding:6,resource:wgpu::BindingResource::TextureView(&imagery.view)},
            wgpu::BindGroupEntry{binding:7,resource:wgpu::BindingResource::Sampler(&imagery.sampler)},
            wgpu::BindGroupEntry{binding:8,resource:wgpu::BindingResource::TextureView(&materials.detail_view)},
            wgpu::BindGroupEntry{binding:9,resource:wgpu::BindingResource::TextureView(&foliage.view)},
            wgpu::BindGroupEntry{binding:10,resource:wgpu::BindingResource::Sampler(&foliage.sampler)}
        ]})
    }
    pub fn render(&mut self,mesh:&Mesh,rect:TileRect,camera:Camera,bg:[u8;3],light:Lighting,palette:&MaterialPalette)->Result<PbrRendered>{
        self.render_with_texture_details(mesh,rect,camera,bg,light,palette,true)
    }
    /// Native comparison/preview control. The server always uses bundled
    /// textures; callers with their own PNG cache must distinguish this flag.
    pub fn render_with_texture_details(&mut self,mesh:&Mesh,rect:TileRect,camera:Camera,bg:[u8;3],light:Lighting,palette:&MaterialPalette,textures_enabled:bool)->Result<PbrRendered>{
        self.render_with_terrain_shadows(mesh,rect,camera,bg,light,palette,textures_enabled,true)
    }
    /// Native comparison control; server uses actual terrain sun depth by default.
    pub fn render_with_terrain_shadows(&mut self,mesh:&Mesh,rect:TileRect,camera:Camera,bg:[u8;3],light:Lighting,palette:&MaterialPalette,textures_enabled:bool,terrain_shadows:bool)->Result<PbrRendered>{
        self.render_with_quality_and_shadows(mesh,rect,camera,bg,light,palette,textures_enabled,terrain_shadows,0)
    }
    /// Runtime quality selection reuses prebuilt pipelines and one device.
    /// 0=auto/default, 1=performance, 4=high (capability fallback to 1).
    pub fn render_with_quality_and_shadows(&mut self,mesh:&Mesh,rect:TileRect,camera:Camera,bg:[u8;3],light:Lighting,palette:&MaterialPalette,textures_enabled:bool,terrain_shadows:bool,requested_samples:u32)->Result<PbrRendered>{
        mesh.validate_standard_triangle_budget()?;
        ensure!(matches!(requested_samples,0|1|4),"3D AA samples must be auto(0), 1 or 4");
        let mut samples=if requested_samples==0{self.sample_count}else{requested_samples.min(self.max_sample_count)};
        Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;
        for m in palette.values(){m.validate()?;}
        let p=Projection::new(rect,camera).fit_terrain_depth(mesh,palette);let size=rect.size() as u32;
        // Sky/ground plane supplies depth for empty background and accepts the
        // same shadow mask as real flat ground; no painter's-order overlays.
        let [x,y]=p.origin;let s=p.size*p.m;
        let a=[x,y,0.];let b=[x,y-s,0.];let c=[x+s,y-s,0.];let d=[x+s,y,0.];
        let mut ground=Vec::new();let mut terrain=Vec::new();let mut solid=Vec::new();let mut shadows=Vec::new();
        if !mesh.dem_surface(){for tri in [[a,b,c],[a,c,d]]{if let Some(v)=prepare(&Triangle{vertices:tri,color:bg,order:0,lit:false,shadow:false},PbrMaterial::preset(MaterialKind::Unlit),p){ground.extend(v)}}}
        let mut pixel_work=(size as u64).pow(2)*2;let work_limit=if is_hardware(&self.adapter){120_000_000}else{40_000_000};
        let mut triangles:Vec<_>=mesh.triangles().iter().enumerate().collect();
        triangles.sort_by_key(|(_,t)|(t.order,t.color));
        // Distinct overlay layer rank, not arbitrary u32 order. A bounded
        // eight-ULP priority only changes raster depth, not world geometry,
        // source heights, normals, textures or shadow maps. Raised objects
        // continue to win by physical camera depth.
        let mut drape_ranks=BTreeMap::new();
        if mesh.dem_surface(){for &(i,t) in &triangles{if mesh.is_draped(i)&&!drape_ranks.contains_key(&t.order){let rank=drape_ranks.len()+1;drape_ranks.insert(t.order,rank);}}}
        ensure!(drape_ranks.len()<=4096,"3D GPU ordered drape layer limit");
        for (i,t) in triangles{
            let mut mat=palette.get(&t.order).copied().unwrap_or_else(||PbrMaterial::preset(if t.lit{MaterialKind::Neutral}else{MaterialKind::Unlit}));
            let emission=mesh.material_surface(i).map_or([0.;3],|surface|surface.night_emission.radiance(light==Lighting::Night));
            for (channel,value) in mat.emissive.iter_mut().zip(emission){*channel+=value;}
            let emitting_unlit=mat.kind==MaterialKind::Unlit&&emission!=[0.;3];
            if t.shadow&&(light!=Lighting::Day||mesh.dem_surface()){continue}
            if let Some(mut v)=prepare(t,mat,p){if emitting_unlit{for a in &mut v{a.emission_kind[3]=7.;}}if let Some(uv)=mesh.foliage_uv(i){for (j,a) in v.iter_mut().enumerate(){a.leaf_uv=uv[j];a.leaf=1.;}}if let Some(surface)=mesh.material_surface(i).filter(|s|s.kind!=super::building_material::BuildingMaterial::Auto){for (j,a) in v.iter_mut().enumerate(){a.material_uv=surface.uv[j];a.material_surface=[surface.kind as u32 as f32,surface.repeat_m,surface.strength,1.];}}let ground_profile=mesh.ground_profile(i);if ground_profile!=super::scene_assets::GroundProfile::None{for a in &mut v{a.material_surface[3]=-(ground_profile as u8 as f32);}}if mesh.uses_imagery(i){for a in &mut v{a.imagery=1.;}}if mesh.is_draped(i){let rank=drape_ranks.get(&t.order).copied().unwrap_or(0);let bias=rank as f32*(8.0/16_777_216.0);for a in &mut v{a.depth_plane[2]+=bias;}}pixel_work=pixel_work.saturating_add(estimated_pixel_work(&v,size));ensure!(pixel_work<=work_limit,"3D GPU raster work budget exceeded; zoom in");if t.shadow{shadows.extend(v)}else if !mesh.dem_surface()&&mat.displacement_m==0.&&t.vertices.iter().all(|v|v[2].abs()<1e-8){ground.extend(v)}else if mesh.dem_surface()&&(mesh.is_draped(i)||t.order==0){terrain.extend(v)}else{solid.extend(v)}}
        }
        if pixel_work.saturating_mul(samples as u64)>work_limit{samples=1;}
        let g=ground.len() as u32;let h=g+terrain.len() as u32;let s=h+solid.len() as u32;let end=s+shadows.len() as u32;
        let mut data=ground;data.extend(terrain);data.extend(solid);data.extend(shadows);let bytes=bytemuck::cast_slice::<Vertex,u8>(&data);
        ensure!(bytes.len() as u64<=self.device.limits().max_buffer_size,"3D GPU vertex buffer limit");
        if bytes.len() as u64>self.capacity{self.capacity=(bytes.len() as u64).next_power_of_two().min(self.device.limits().max_buffer_size);self.vertex=vertex_buffer(&self.device,self.capacity);}
        if size!=self.targets.size||samples!=self.targets.samples{self.targets=Targets::new(&self.device,size,samples);}
        if !bytes.is_empty(){self.queue.write_buffer(&self.vertex,0,bytes);}
        let night=matches!(light,Lighting::Night);let solar=light.solar();let sun=solar.direction.map(|d|d as f32);
        let (mut shadow_pos,mut shadow_depth)=([0.;4],[0.;4]);
        let mut light_data=Vec::new();let mut actual_size=0u32;let mut light_opaque=0u32;
        if terrain_shadows&&(mesh.dem_surface()||!light.is_legacy())&&!night{
            if let Some((lo,hi))=light_bounds(mesh,palette){
                let hw=is_hardware(&self.adapter);let mut resolution=if hw{2048}else{1024};
                let budget=if hw{64_000_000}else{16_000_000};
                while resolution>=128{
                    let lp=LightProjection::with_sun(p,lo,hi,resolution,sun);
                    if let Some((v,opaque))=light_geometry(mesh,palette,p,lp,budget){
                        if !v.is_empty(){(shadow_pos,shadow_depth)=lp.uniforms(p);light_data=v;actual_size=resolution;light_opaque=opaque;}
                        break;
                    }
                    resolution/=2;
                }
            }
        }
        let light_bytes=bytemuck::cast_slice::<LightVertex,u8>(&light_data);
        if actual_size>0{
            ensure!(light_bytes.len() as u64<=self.device.limits().max_buffer_size,"3D GPU sun vertex buffer limit");
            if light_bytes.len() as u64>self.light_capacity{self.light_capacity=(light_bytes.len() as u64).next_power_of_two().min(self.device.limits().max_buffer_size);self.light_vertex=vertex_buffer(&self.device,self.light_capacity);}
            if actual_size!=self.light_size{self.light_size=actual_size;self.light_target=light_texture(&self.device,actual_size);self.bind=Self::main_bind(&self.device,&self.shadow_layout,&self.uniform,&self._material_textures,&self.light_target,&self.shadow_sampler,&self.imagery,&self.foliage);}
            self.queue.write_buffer(&self.light_vertex,0,light_bytes);
        }
        let (imagery_rect,imagery_settings)=if let Some(grid)=mesh.imagery(){
            let [a,b,c,d]=grid.window.bounds;let chart=[p.origin[0]-p.origin[0].rem_euclid(1024.),p.origin[1]-p.origin[1].rem_euclid(1024.)];
            ([(a-chart[0]) as f32,(d-chart[1]) as f32,(1./(c-a)) as f32,(1./(d-b)) as f32],[grid.opacity as f32/100.,if grid.blend==ImageryBlend::Multiply{1.}else{0.},1.,0.])
        }else{([0.;4],[0.;4])};
        if !self.imagery.matches(mesh.imagery()){
            self.imagery=GpuImagery::new(&self.device,&self.queue,mesh.imagery(),self.anisotropy);
            self.bind=Self::main_bind(&self.device,&self.shadow_layout,&self.uniform,&self._material_textures,&self.light_target,&self.shadow_sampler,&self.imagery,&self.foliage);
        }
        let settings=Globals{light:[sun[0],sun[1],sun[2],solar.intensity],view_dir:[(p.u[0]*p.sin) as f32,(p.u[1]*p.sin) as f32,p.cos as f32,0.],ambient:[solar.ambient_rgb[0],solar.ambient_rgb[1],solar.ambient_rgb[2],0.],settings:[if night{1.}else{0.},p.m as f32,if textures_enabled{1.}else{0.},0.],world_cells:[(p.origin[0]/1024.).floor() as i32,(p.origin[1]/1024.).floor() as i32,0,0],shadow_pos,shadow_depth,imagery_rect,imagery_settings,solar_color:if light.is_legacy(){[0.,0.,0.,0.]}else{[solar.direct_rgb[0],solar.direct_rgb[1],solar.direct_rgb[2],1.]}};
        self.queue.write_buffer(&self.uniform,0,bytemuck::bytes_of(&settings));
        let color=self.targets.color.create_view(&Default::default());
        let msaa_color=self.targets.msaa_color.as_ref().map(|t|t.create_view(&Default::default()));
        let render_color=msaa_color.as_ref().unwrap_or(&color);
        let resolve_color=msaa_color.as_ref().map(|_|&color);
        let depth=self.targets.depth.create_view(&Default::default());
        let pipelines=if samples>1{self.multisample.as_ref().expect("validated multisample support")}else{&self.single};
        let mut enc=self.device.create_command_encoder(&Default::default());
        if actual_size>0{
            let view=self.light_target.create_view(&Default::default());
            let mut pass=enc.begin_render_pass(&wgpu::RenderPassDescriptor{label:Some("terrain real sun depth"),color_attachments:&[],depth_stencil_attachment:Some(wgpu::RenderPassDepthStencilAttachment{view:&view,depth_ops:Some(wgpu::Operations{load:wgpu::LoadOp::Clear(0.),store:wgpu::StoreOp::Store}),stencil_ops:None}),occlusion_query_set:None,timestamp_writes:None});
            pass.set_bind_group(0,&self.shadow_bind,&[]);pass.set_vertex_buffer(0,self.light_vertex.slice(..light_bytes.len() as u64));
            if light_opaque>0{pass.set_pipeline(&self.light_pipeline);pass.draw(0..light_opaque,0..1);}
            if light_opaque<light_data.len() as u32{pass.set_pipeline(&self.light_foliage_pipeline);pass.draw(light_opaque..light_data.len() as u32,0..1);}
        }
        {
            let mut pass=enc.begin_render_pass(&wgpu::RenderPassDescriptor{label:Some("3D PBR render"),color_attachments:&[Some(wgpu::RenderPassColorAttachment{view:render_color,resolve_target:resolve_color,ops:wgpu::Operations{load:wgpu::LoadOp::Clear(if mesh.dem_surface(){wgpu::Color::TRANSPARENT}else{wgpu::Color::BLACK}),store:if samples>1{wgpu::StoreOp::Discard}else{wgpu::StoreOp::Store}}})],depth_stencil_attachment:Some(wgpu::RenderPassDepthStencilAttachment{view:&depth,depth_ops:Some(wgpu::Operations{load:wgpu::LoadOp::Clear(0.),store:wgpu::StoreOp::Discard}),stencil_ops:Some(wgpu::Operations{load:wgpu::LoadOp::Clear(0),store:wgpu::StoreOp::Discard})}),occlusion_query_set:None,timestamp_writes:None});
            if !bytes.is_empty(){pass.set_vertex_buffer(0,self.vertex.slice(..bytes.len() as u64));pass.set_bind_group(0,&self.bind,&[]);
            // Stencil = 1 only at the nearest visible flat ground. Shadows
            // increment it once, so overlapping projected shadows never stack.
            pass.set_pipeline(&pipelines.ground);pass.set_stencil_reference(1);pass.draw(0..g,0..1);
            if h>g{pass.set_pipeline(&pipelines.terrain);pass.set_stencil_reference(0);pass.draw(g..h,0..1);}
            if s>h{pass.set_pipeline(&pipelines.solid);pass.set_stencil_reference(0);pass.draw(h..s,0..1);}
            if end>s{pass.set_pipeline(&pipelines.shadow);pass.set_stencil_reference(1);pass.draw(s..end,0..1);}}
        }
        enc.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo{texture:&self.targets.color,mip_level:0,origin:wgpu::Origin3d::ZERO,aspect:wgpu::TextureAspect::All},wgpu::TexelCopyBufferInfo{buffer:&self.targets.readback,layout:wgpu::TexelCopyBufferLayout{offset:0,bytes_per_row:Some(size*4),rows_per_image:Some(size)}},wgpu::Extent3d{width:size,height:size,depth_or_array_layers:1});
        self.queue.submit(Some(enc.finish()));
        let (tx,rx)=std::sync::mpsc::sync_channel(1);let slice=self.targets.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read,move|r|{let _=tx.send(r);});self.device.poll(wgpu::Maintain::Wait);
        rx.recv().map_err(|_|anyhow!("3D GPU readback failed"))??;
        let mut rgba=slice.get_mapped_range().to_vec();self.targets.readback.unmap();
        // MSAA resolve averages premultiplied samples across transparent DEM
        // coverage. Convert linear RGB back to straight alpha for PNG output.
        if samples>1&&mesh.dem_surface(){unpremultiply_coverage(&mut rgba);}
        Ok(PbrRendered{rgba,size:size as usize,triangles:mesh.triangles().len(),submitted_triangles:(end/3) as usize,upload_bytes:bytes.len()+light_bytes.len(),shadow_map_size:actual_size,shadow_triangles:light_data.len()/3,aa_samples:samples})
    }
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn projected_work_is_clipped_and_bounded(){
  let mut v=[Vertex::zeroed();3];v[0].clip=[-9.,-9.,0.];v[1].clip=[9.,-9.,0.];v[2].clip=[0.,9.,0.];assert_eq!(estimated_pixel_work(&v,256),65_536);
  v[0].clip=[2.,2.,0.];v[1].clip=[3.,2.,0.];v[2].clip=[2.,3.,0.];assert_eq!(estimated_pixel_work(&v,256),0);
 }
 #[test]fn light_projection_is_parallel_and_globally_snapped(){
  let p=Projection::new(TileRect::new(18,(1<<17)-1,(1<<17)-1,2).unwrap(),Camera::new(30,135).unwrap());
  let l=LightProjection::new(p,20.,320.,1024);
  let v=[45.,80.,30.];let toward=std::array::from_fn(|i|v[i]+SUN[i] as f64*80.);
  let a=l.uv(v);let b=l.uv(toward);
  assert!((a[0]-b[0]).abs()<1e-10&&(a[1]-b[1]).abs()<1e-10);
  assert!((l.origin[0]/l.step-(l.origin[0]/l.step).round()).abs()<1e-9);
  assert!((l.origin[1]/l.step-(l.origin[1]/l.step).round()).abs()<1e-9);
  assert!(l.z_min<20.&&l.z_min+l.z_range>320.);
 }
 #[test]fn water_optics_settings_do_not_rewrite_old_project_defaults(){
  let legacy=PbrMaterial::preset(MaterialKind::Water);let encoded=serde_json::to_value(legacy).unwrap();
  assert!(encoded.get("water_shelf_m").is_none()&&encoded.get("water_shallow_mix").is_none());assert_eq!(legacy.optical_shelf_m(),520.);assert_eq!(legacy.shallow_mix(),1.);
  let custom:PbrMaterial=serde_json::from_value(serde_json::json!({"kind":"water","water_shelf_m":1200.,"water_shallow_mix":0.4})).unwrap();
  assert!(custom.validate().is_ok());assert_eq!(custom.optical_shelf_m(),1200.);assert!((custom.shallow_mix()-0.4).abs()<1e-6);
  let mut m=custom;m.water_shelf_m=Some(2001.);assert!(m.validate().is_err());m=custom;m.water_shallow_mix=Some(-0.1);assert!(m.validate().is_err());m=custom;m.kind=MaterialKind::Grass;assert!(m.validate().is_err());
 }
 #[test]fn validates_materials(){let mut m=PbrMaterial::default();m.roughness=f32::NAN;assert!(m.validate().is_err());m=PbrMaterial::preset(MaterialKind::Ground);m.displacement_m=2.;assert!(m.validate().is_ok());assert_ne!(displace([3.,7.,0.],m)[2],0.);m.kind=MaterialKind::Water;assert!(m.validate().is_err());}
}
