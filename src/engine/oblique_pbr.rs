//! Experimental offscreen 3D GPU PBR backend for ground-registered XYZ tiles.
//! Uses the same world-space mesh/camera contract as the CPU reference. No
//! window, external image download, or transformations of previously rendered PNGs.
use super::{gpu::is_hardware, oblique_raster::{Camera, Lighting, Mesh, TileRect, Triangle, WORLD, metres_per_pixel}};
use anyhow::{anyhow, ensure, Result};
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use super::material_assets::MaterialTextures;

const COLOR:wgpu::TextureFormat=wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH:wgpu::TextureFormat=wgpu::TextureFormat::Depth24PlusStencil8;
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
        Self{kind,roughness,metallic,ao,normal_strength,displacement_m:0.0,emissive:[0.;3]}
    }
    pub fn validate(self)->Result<()>{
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
struct Vertex{clip:[f32;3],pos:[f32;3],normal:[f32;3],color:[f32;3],pbr:[f32;4],emission_kind:[f32;4]}
#[repr(C)]
#[derive(Clone,Copy,Pod,Zeroable)]
struct Globals{light:[f32;4],view_dir:[f32;4],ambient:[f32;4],settings:[f32;4],world_cells:[i32;4]}
struct Targets{size:u32,color:wgpu::Texture,depth:wgpu::Texture,readback:wgpu::Buffer}
pub struct GpuPbrRenderer{
    device:wgpu::Device,queue:wgpu::Queue,
    ground:wgpu::RenderPipeline,solid:wgpu::RenderPipeline,shadow:wgpu::RenderPipeline,
    uniform:wgpu::Buffer,bind:wgpu::BindGroup,vertex:wgpu::Buffer,capacity:u64,targets:Targets,
    pub adapter:wgpu::AdapterInfo,_material_textures:MaterialTextures,
}
#[derive(Debug)]
pub struct PbrRendered{pub rgba:Vec<u8>,pub size:usize,pub triangles:usize,pub submitted_triangles:usize,pub upload_bytes:usize}
fn srgb_to_linear(v:u8)->f32{let x=v as f32/255.;if x<=0.04045{x/12.92}else{((x+0.055)/1.055).powf(2.4)}}
fn normal(p:[[f64;3];3])->Option<[f32;3]>{
    let a=[p[1][0]-p[0][0],p[1][1]-p[0][1],p[1][2]-p[0][2]];
    let b=[p[2][0]-p[0][0],p[2][1]-p[0][1],p[2][2]-p[0][2]];
    let n=[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
    let len=n[0].hypot(n[1]).hypot(n[2]);if len<1e-14{None}else{Some(n.map(|x|(x/len) as f32))}
}
#[derive(Clone,Copy)]
struct Projection{origin:[f64;2],m:f64,size:f64,u:[f64;2],tan:f64,sin:f64,cos:f64,range:f64}
impl Projection{
    fn new(rect:TileRect,camera:Camera)->Self{
        let m=metres_per_pixel(rect.z);let size=rect.size() as f64;
        let origin=[rect.x as f64*256.*m-WORLD,WORLD-rect.y as f64*256.*m];
        let t=(camera.tilt as f64).to_radians();let a=(camera.azimuth as f64).to_radians();
        // Camera-relative depth avoids loss of f32 precision near the world edge.
        // Fixed range per zoom, independent of geometry/tile span.
        Self{origin,m,size,u:[a.sin(),a.cos()],tan:t.tan(),sin:t.sin(),cos:t.cos(),range:(8192.*m).max(131_072.)}
    }
    fn project(self,p:[f64;3])->[f64;3]{
        let x=p[0]-self.origin[0];let y=p[1]-self.origin[1];
        [(x-self.u[0]*p[2]*self.tan)/self.m,(self.u[1]*p[2]*self.tan-y)/self.m,
         0.5+((self.u[0]*x+self.u[1]*y)*self.sin+p[2]*self.cos)/self.range]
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
    Some(std::array::from_fn(|i|Vertex{
        clip:[(v[i][0]/p.size*2.-1.) as f32,(1.-v[i][1]/p.size*2.) as f32,v[i][2] as f32],
        pos:p.texture_coord(points[i]),normal:n,color,
        pbr:[material.roughness,material.metallic,material.ao,material.normal_strength],
        emission_kind:[material.emissive[0],material.emissive[1],material.emissive[2],material.kind as u32 as f32],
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
 fn new(device:&wgpu::Device,size:u32)->Self{
    let texture=|label,format,usage|device.create_texture(&wgpu::TextureDescriptor{label:Some(label),size:wgpu::Extent3d{width:size,height:size,depth_or_array_layers:1},mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,format,usage,view_formats:&[]});
    let color=texture("3D tile color",COLOR,wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::COPY_SRC);
    let depth=texture("3D tile depth/stencil",DEPTH,wgpu::TextureUsages::RENDER_ATTACHMENT);
    // Tile sizes 256/512/1024 guarantee rows aligned to 256 bytes.
    let readback=device.create_buffer(&wgpu::BufferDescriptor{label:Some("3D RGBA readback"),size:(size*size*4) as u64,usage:wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::MAP_READ,mapped_at_creation:false});
    Self{size,color,depth,readback}
 }
}
fn vertex_buffer(device:&wgpu::Device,capacity:u64)->wgpu::Buffer{
    device.create_buffer(&wgpu::BufferDescriptor{label:Some("3D vertex buffer"),size:capacity,usage:wgpu::BufferUsages::VERTEX|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false})
}
impl GpuPbrRenderer{
    /// Hardware policy and vendor/backend selection match the existing 2D
    /// WGPU renderer. SwiftShader/llvmpipe are never advertised as hardware.
    pub async fn new(require_hardware:bool)->Result<Self>{
        let strict=require_hardware||super::gpu::hardware_required()?;
        let backends=match std::env::var("MAP_GPU_BACKEND").as_deref(){
            Ok("vulkan")=>wgpu::Backends::VULKAN,Ok("gl")=>wgpu::Backends::GL,
            Ok("auto")|Err(_)=>wgpu::Backends::VULKAN|wgpu::Backends::GL,_=>return Err(anyhow!("invalid MAP_GPU_BACKEND")),
        };
        let vendor=match std::env::var("MAP_GPU_VENDOR").as_deref(){Ok("nvidia")=>Some(0x10de),Ok("amd")=>Some(0x1002),Ok("intel")=>Some(0x8086),Ok("any")|Err(_)=>None,_=>return Err(anyhow!("invalid MAP_GPU_VENDOR"))};
        let instance=wgpu::Instance::new(&wgpu::InstanceDescriptor{backends,..Default::default()});
        let mut adapters:Vec<_>=instance.enumerate_adapters(backends).into_iter().filter(|a|{let i=a.get_info();(!strict||is_hardware(&i))&&vendor.is_none_or(|v|v==i.vendor)}).collect();
        adapters.sort_by_key(|a|{let i=a.get_info();std::cmp::Reverse((is_hardware(&i),i.device_type==wgpu::DeviceType::DiscreteGpu,i.backend==wgpu::Backend::Vulkan))});
        let mut errors=vec![];
        for adapter in adapters {match Self::from_adapter(adapter).await{Ok(v)=>return Ok(v),Err(e)=>errors.push(e.to_string())}}
        Err(anyhow!("no usable 3D graphics adapter; hardware_required={strict}; errors={errors:?}"))
    }
    async fn from_adapter(adapter:wgpu::Adapter)->Result<Self>{
        let info=adapter.get_info();
        let (device,queue)=adapter.request_device(&wgpu::DeviceDescriptor{label:Some("3D PBR tile renderer"),required_features:wgpu::Features::empty(),required_limits:wgpu::Limits::downlevel_defaults(),memory_hints:wgpu::MemoryHints::Performance},None).await?;
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader=device.create_shader_module(wgpu::ShaderModuleDescriptor{label:Some("3D world-space PBR"),source:wgpu::ShaderSource::Wgsl(SHADER.into())});
        let material_textures=MaterialTextures::new(&device,&queue)?;
        let texture_entry=|binding|wgpu::BindGroupLayoutEntry{binding,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Texture{sample_type:wgpu::TextureSampleType::Float{filterable:true},view_dimension:wgpu::TextureViewDimension::D2Array,multisampled:false},count:None};
        let layout=device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor{label:Some("3D light/camera and CC0 materials"),entries:&[wgpu::BindGroupLayoutEntry{binding:0,visibility:wgpu::ShaderStages::VERTEX_FRAGMENT,ty:wgpu::BindingType::Buffer{ty:wgpu::BufferBindingType::Uniform,has_dynamic_offset:false,min_binding_size:None},count:None},texture_entry(1),texture_entry(2),wgpu::BindGroupLayoutEntry{binding:3,visibility:wgpu::ShaderStages::FRAGMENT,ty:wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),count:None}]});
        let pipe_layout=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor{label:Some("3D PBR pipeline layout"),bind_group_layouts:&[&layout],push_constant_ranges:&[]});
        let attrs=wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x3,3=>Float32x3,4=>Float32x4,5=>Float32x4];
        let pipeline=|shadow:bool,flat_ground:bool|{
            let face=wgpu::StencilFaceState{compare:if shadow{wgpu::CompareFunction::Equal}else{wgpu::CompareFunction::Always},fail_op:wgpu::StencilOperation::Keep,depth_fail_op:wgpu::StencilOperation::Keep,pass_op:if shadow{wgpu::StencilOperation::IncrementClamp}else{wgpu::StencilOperation::Replace}};
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{
                label:Some(if shadow{"3D shadow mask"}else{"3D PBR depth raster"}),layout:Some(&pipe_layout),
                vertex:wgpu::VertexState{module:&shader,entry_point:Some("vertex"),compilation_options:Default::default(),buffers:&[wgpu::VertexBufferLayout{array_stride:std::mem::size_of::<Vertex>() as u64,step_mode:wgpu::VertexStepMode::Vertex,attributes:&attrs}]},
                primitive:wgpu::PrimitiveState{cull_mode:None,..Default::default()},
                depth_stencil:Some(wgpu::DepthStencilState{format:DEPTH,depth_write_enabled:!shadow,depth_compare:if shadow||flat_ground{wgpu::CompareFunction::Always}else{wgpu::CompareFunction::GreaterEqual},stencil:wgpu::StencilState{front:face,back:face,read_mask:0xff,write_mask:0xff},bias:Default::default()}),
                multisample:Default::default(),fragment:Some(wgpu::FragmentState{module:&shader,entry_point:Some(if shadow{"shadow_fragment"}else{"fragment"}),compilation_options:Default::default(),targets:&[Some(wgpu::ColorTargetState{format:COLOR,blend:if shadow{Some(wgpu::BlendState::ALPHA_BLENDING)}else{None},write_mask:wgpu::ColorWrites::ALL})]}),multiview:None,cache:None
            })
        };
        let ground=pipeline(false,true);let solid=pipeline(false,false);let shadow=pipeline(true,false);
        let uniform=device.create_buffer(&wgpu::BufferDescriptor{label:Some("3D global lighting"),size:std::mem::size_of::<Globals>() as u64,usage:wgpu::BufferUsages::UNIFORM|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false});
        let bind=device.create_bind_group(&wgpu::BindGroupDescriptor{label:Some("3D light and material bindings"),layout:&layout,entries:&[wgpu::BindGroupEntry{binding:0,resource:uniform.as_entire_binding()},wgpu::BindGroupEntry{binding:1,resource:wgpu::BindingResource::TextureView(&material_textures.diffuse_view)},wgpu::BindGroupEntry{binding:2,resource:wgpu::BindingResource::TextureView(&material_textures.packed_view)},wgpu::BindGroupEntry{binding:3,resource:wgpu::BindingResource::Sampler(&material_textures.sampler)}]});
        let capacity=65536;let vertex=vertex_buffer(&device,capacity);let targets=Targets::new(&device,256);
        if let Some(e)=device.pop_error_scope().await{return Err(anyhow!("3D GPU pipeline validation: {e}"))}
        Ok(Self{device,queue,ground,solid,shadow,uniform,bind,vertex,capacity,targets,adapter:info,_material_textures:material_textures})
    }
    pub fn render(&mut self,mesh:&Mesh,rect:TileRect,camera:Camera,bg:[u8;3],light:Lighting,palette:&MaterialPalette)->Result<PbrRendered>{
        self.render_with_texture_details(mesh,rect,camera,bg,light,palette,true)
    }
    /// Native comparison/preview control. The server always uses bundled
    /// textures; callers with their own PNG cache must distinguish this flag.
    pub fn render_with_texture_details(&mut self,mesh:&Mesh,rect:TileRect,camera:Camera,bg:[u8;3],light:Lighting,palette:&MaterialPalette,textures_enabled:bool)->Result<PbrRendered>{
        Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?;
        for m in palette.values(){m.validate()?;}
        let p=Projection::new(rect,camera);let size=rect.size() as u32;
        // Sky/ground plane supplies depth for empty background and accepts the
        // same shadow mask as real flat ground; no painter's-order overlays.
        let [x,y]=p.origin;let s=p.size*p.m;
        let a=[x,y,0.];let b=[x,y-s,0.];let c=[x+s,y-s,0.];let d=[x+s,y,0.];
        let mut ground=Vec::new();let mut solid=Vec::new();let mut shadows=Vec::new();
        for tri in [[a,b,c],[a,c,d]]{if let Some(v)=prepare(&Triangle{vertices:tri,color:bg,order:0,lit:false,shadow:false},PbrMaterial::preset(MaterialKind::Unlit),p){ground.extend(v)}}
        let mut pixel_work=(size as u64).pow(2)*2;let work_limit=if is_hardware(&self.adapter){120_000_000}else{40_000_000};
        let mut triangles:Vec<_>=mesh.triangles().iter().collect();
        triangles.sort_by_key(|t|(t.order,t.color));
        for t in triangles{
            let mat=palette.get(&t.order).copied().unwrap_or_else(||PbrMaterial::preset(if t.lit{MaterialKind::Neutral}else{MaterialKind::Unlit}));
            if t.shadow&&matches!(light,Lighting::Night){continue}
            if let Some(v)=prepare(t,mat,p){pixel_work=pixel_work.saturating_add(estimated_pixel_work(&v,size));ensure!(pixel_work<=work_limit,"3D GPU raster work budget exceeded; zoom in");if t.shadow{shadows.extend(v)}else if mat.displacement_m==0.&&t.vertices.iter().all(|v|v[2].abs()<1e-8){ground.extend(v)}else{solid.extend(v)}}
        }
        let g=ground.len() as u32;let s=g+solid.len() as u32;let end=s+shadows.len() as u32;
        let mut data=ground;data.extend(solid);data.extend(shadows);let bytes=bytemuck::cast_slice::<Vertex,u8>(&data);
        ensure!(bytes.len() as u64<=self.device.limits().max_buffer_size,"3D GPU vertex buffer limit");
        if bytes.len() as u64>self.capacity{self.capacity=(bytes.len() as u64).next_power_of_two().min(self.device.limits().max_buffer_size);self.vertex=vertex_buffer(&self.device,self.capacity);}
        if size!=self.targets.size {self.targets=Targets::new(&self.device,size);}
        self.queue.write_buffer(&self.vertex,0,bytes);
        let night=matches!(light,Lighting::Night);
        let settings=Globals{light:[SUN[0],SUN[1],SUN[2],if night{0.20}else{2.25}],view_dir:[(p.u[0]*p.sin) as f32,(p.u[1]*p.sin) as f32,p.cos as f32,0.],ambient:if night{[0.045,0.075,0.16,0.]}else{[0.43,0.48,0.56,0.]},settings:[if night{1.}else{0.},p.m as f32,if textures_enabled{1.}else{0.},0.],world_cells:[(p.origin[0]/1024.).floor() as i32,(p.origin[1]/1024.).floor() as i32,0,0]};
        self.queue.write_buffer(&self.uniform,0,bytemuck::bytes_of(&settings));
        let color=self.targets.color.create_view(&Default::default());let depth=self.targets.depth.create_view(&Default::default());
        let mut enc=self.device.create_command_encoder(&Default::default());
        {
            let mut pass=enc.begin_render_pass(&wgpu::RenderPassDescriptor{label:Some("3D PBR render"),color_attachments:&[Some(wgpu::RenderPassColorAttachment{view:&color,resolve_target:None,ops:wgpu::Operations{load:wgpu::LoadOp::Clear(wgpu::Color::BLACK),store:wgpu::StoreOp::Store}})],depth_stencil_attachment:Some(wgpu::RenderPassDepthStencilAttachment{view:&depth,depth_ops:Some(wgpu::Operations{load:wgpu::LoadOp::Clear(0.),store:wgpu::StoreOp::Discard}),stencil_ops:Some(wgpu::Operations{load:wgpu::LoadOp::Clear(0),store:wgpu::StoreOp::Discard})}),occlusion_query_set:None,timestamp_writes:None});
            pass.set_vertex_buffer(0,self.vertex.slice(..bytes.len() as u64));pass.set_bind_group(0,&self.bind,&[]);
            // Stencil = 1 only at the nearest visible flat ground. Shadows
            // increment it once, so overlapping projected shadows never stack.
            pass.set_pipeline(&self.ground);pass.set_stencil_reference(1);pass.draw(0..g,0..1);
            if s>g{pass.set_pipeline(&self.solid);pass.set_stencil_reference(0);pass.draw(g..s,0..1);}
            if end>s{pass.set_pipeline(&self.shadow);pass.set_stencil_reference(1);pass.draw(s..end,0..1);}
        }
        enc.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo{texture:&self.targets.color,mip_level:0,origin:wgpu::Origin3d::ZERO,aspect:wgpu::TextureAspect::All},wgpu::TexelCopyBufferInfo{buffer:&self.targets.readback,layout:wgpu::TexelCopyBufferLayout{offset:0,bytes_per_row:Some(size*4),rows_per_image:Some(size)}},wgpu::Extent3d{width:size,height:size,depth_or_array_layers:1});
        self.queue.submit(Some(enc.finish()));
        let (tx,rx)=std::sync::mpsc::sync_channel(1);let slice=self.targets.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read,move|r|{let _=tx.send(r);});self.device.poll(wgpu::Maintain::Wait);
        rx.recv().map_err(|_|anyhow!("3D GPU readback failed"))??;
        let rgba=slice.get_mapped_range().to_vec();self.targets.readback.unmap();
        Ok(PbrRendered{rgba,size:size as usize,triangles:mesh.triangles().len(),submitted_triangles:(end/3) as usize,upload_bytes:bytes.len()})
    }
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn projected_work_is_clipped_and_bounded(){
  let mut v=[Vertex::zeroed();3];v[0].clip=[-9.,-9.,0.];v[1].clip=[9.,-9.,0.];v[2].clip=[0.,9.,0.];assert_eq!(estimated_pixel_work(&v,256),65_536);
  v[0].clip=[2.,2.,0.];v[1].clip=[3.,2.,0.];v[2].clip=[2.,3.,0.];assert_eq!(estimated_pixel_work(&v,256),0);
 }
 #[test]fn validates_materials(){let mut m=PbrMaterial::default();m.roughness=f32::NAN;assert!(m.validate().is_err());m=PbrMaterial::preset(MaterialKind::Ground);m.displacement_m=2.;assert!(m.validate().is_ok());assert_ne!(displace([3.,7.,0.],m)[2],0.);m.kind=MaterialKind::Water;assert!(m.validate().is_err());}
}
