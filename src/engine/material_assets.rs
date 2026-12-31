//! Small built-in CC0 photoscanned material pack. Original 1K sources,
//! official checksums, license, and 256px derivative provenance are recorded
//! in material_assets/manifest.json. No runtime network requests or paths.
use anyhow::{ensure,Result};
use image::GenericImageView;

pub const DIM:u32=256;
const MIPS:u32=9;
const MAPS:[(&[u8],&[u8],&[u8],&[u8]);5]=[
 (include_bytes!("material_assets/aerial_grass_rock-diff.jpg"),include_bytes!("material_assets/aerial_grass_rock-normal.png"),include_bytes!("material_assets/aerial_grass_rock-rough.png"),include_bytes!("material_assets/aerial_grass_rock-height-ao.png")),
 (include_bytes!("material_assets/forest_ground_04-diff.jpg"),include_bytes!("material_assets/forest_ground_04-normal.png"),include_bytes!("material_assets/forest_ground_04-rough.png"),include_bytes!("material_assets/forest_ground_04-height-ao.png")),
 (include_bytes!("material_assets/roof_tiles-diff.jpg"),include_bytes!("material_assets/roof_tiles-normal.png"),include_bytes!("material_assets/roof_tiles-rough.png"),include_bytes!("material_assets/roof_tiles-height-ao.png")),
 (include_bytes!("material_assets/aerial_asphalt_01-diff.jpg"),include_bytes!("material_assets/aerial_asphalt_01-normal.png"),include_bytes!("material_assets/aerial_asphalt_01-rough.png"),include_bytes!("material_assets/aerial_asphalt_01-height-ao.png")),
 (include_bytes!("material_assets/concrete_wall_005-diff.jpg"),include_bytes!("material_assets/concrete_wall_005-normal.png"),include_bytes!("material_assets/concrete_wall_005-rough.png"),include_bytes!("material_assets/concrete_wall_005-height-ao.png")),
];

pub(crate) struct MaterialTextures{
    _diffuse:wgpu::Texture,_packed:wgpu::Texture,_detail:wgpu::Texture,
    pub diffuse_view:wgpu::TextureView,pub packed_view:wgpu::TextureView,pub detail_view:wgpu::TextureView,
    pub sampler:wgpu::Sampler,
}
fn linear(v:u8)->f32{let x=v as f32/255.;if x<=0.04045{x/12.92}else{((x+0.055)/1.055).powf(2.4)}}
fn srgb(x:f32)->u8{let v=if x<=0.0031308{x*12.92}else{1.055*x.powf(1./2.4)-0.055};(v.clamp(0.,1.)*255.).round() as u8}
fn signed(x:u8)->f32{x as f32/127.5-1.}
fn pack_normal(n:[f32;3])->[u8;3]{
    let l=n[0].hypot(n[1]).hypot(n[2]);
    let n=if l<1e-5{[0.,0.,1.]}else{n.map(|v|v/l)};
    n.map(|v|((v+1.)*127.5).clamp(0.,255.).round() as u8)
}
/// Average diffuse in scene-linear space and renormalize tangent normals;
/// roughness is a linear scalar. Keeps fine texture detail stable at lower
/// zoom instead of aliasing distant texel patterns into the tile.
#[derive(Clone,Copy)] enum MapKind{Diffuse,NormalRough,HeightAo}
fn next_mip(data:&[u8],size:u32,kind:MapKind)->Vec<u8>{
    let new=size/2;let mut result=Vec::with_capacity((new*new*4) as usize);
    for y in 0..new{for x in 0..new{
        let indices=[(y*2*size+x*2)*4,(y*2*size+x*2+1)*4,((y*2+1)*size+x*2)*4,((y*2+1)*size+x*2+1)*4].map(|i|i as usize);
        if matches!(kind,MapKind::NormalRough){
            let mut n=[0.;3];for c in 0..3{n[c]=indices.iter().map(|&i|signed(data[i+c])).sum::<f32>()*0.25;}
            // Retain the lost normal variance as additional lobe roughness.
            // Prevent coarse mips from producing sparkling glossy pixels.
            let length=n[0].hypot(n[1]).hypot(n[2]).clamp(0.,1.);
            let rough_sq=indices.iter().map(|&i|(data[i+3]as f32/255.).powi(2)).sum::<f32>()*0.25;
            result.extend(pack_normal(n));result.push(((rough_sq+0.65*(1.-length)).clamp(0.,1.).sqrt()*255.).round()as u8);
        }else if matches!(kind,MapKind::HeightAo){
            for c in 0..3{result.push(((indices.iter().map(|&i|u16::from(data[i+c])).sum::<u16>()+2)/4)as u8);}result.push(255);
        }else{
            for c in 0..3{result.push(srgb(indices.iter().map(|&i|linear(data[i+c])).sum::<f32>()*0.25));}result.push(255);
        }
    }}
    result
}
fn decode_set(diff:&[u8],normal:&[u8],rough:&[u8],height_ao:&[u8])->Result<(Vec<u8>,Vec<u8>,Vec<u8>)>{
    let diffuse=image::load_from_memory(diff)?;let normal=image::load_from_memory(normal)?;let rough=image::load_from_memory(rough)?;let detail=image::load_from_memory(height_ao)?;
    ensure!([diffuse.dimensions(),normal.dimensions(),rough.dimensions(),detail.dimensions()].iter().all(|v|*v==(DIM,DIM)),"bundled PBR texture dimensions invalid");
    let rgba=diffuse.to_rgba8().into_raw();let normals=normal.to_rgb8();let rough=rough.to_luma8();
    let mut packed=Vec::with_capacity(rgba.len());
    for (n,r) in normals.pixels().zip(rough.pixels()){
        packed.extend(pack_normal(n.0.map(signed)));packed.push(r.0[0]);
    }
    Ok((rgba,packed,detail.to_rgba8().into_raw()))
}
/// Shared CPU texture mip pyramid for the native BVH tracer. The exact
/// decoded source bytes and mip recipe are the same as the GPU atlas.
struct CpuMip{size:u32,diffuse:Vec<u8>,normal_rough:Vec<u8>,height_ao:Vec<u8>}
pub(super) struct CpuAtlas{layers:Vec<Vec<CpuMip>>}
#[derive(Clone,Copy,Debug)]pub(super) struct CpuSample{pub albedo:[f64;3],pub normal:[f64;3],pub roughness:f64,pub height:f64,pub ao:f64}
impl CpuSample{
 fn mix(self,b:Self,w:f64)->Self{
  let f=|a:f64,b:f64|a+(b-a)*w;
  Self{albedo:std::array::from_fn(|i|f(self.albedo[i],b.albedo[i])),normal:std::array::from_fn(|i|f(self.normal[i],b.normal[i])),roughness:f(self.roughness,b.roughness),height:f(self.height,b.height),ao:f(self.ao,b.ao)}
 }
}
impl CpuMip{
 fn height(&self,uv:[f64;2])->f64{
  let n=i64::from(self.size);let a=uv.map(|x|x.rem_euclid(1.)*n as f64-0.5);let i=a.map(|x|x.floor()as i64);
  let f=[a[0]-i[0]as f64,a[1]-i[1]as f64];let at=|x:i64,y:i64|f64::from(self.height_ao[((y.rem_euclid(n)*n+x.rem_euclid(n))*4)as usize])/255.;
  let a=at(i[0],i[1])*(1.-f[0])+at(i[0]+1,i[1])*f[0];let b=at(i[0],i[1]+1)*(1.-f[0])+at(i[0]+1,i[1]+1)*f[0];a*(1.-f[1])+b*f[1]
 }
 fn sample(&self,uv:[f64;2])->CpuSample{
  let n=i64::from(self.size);let a=uv.map(|x|x.rem_euclid(1.)*n as f64-0.5);
  let i=a.map(|x|x.floor()as i64);let f=[a[0]-i[0]as f64,a[1]-i[1]as f64];
  let at=|x:i64,y:i64|((y.rem_euclid(n)*n+x.rem_euclid(n))*4)as usize;
  let mut out=CpuSample{albedo:[0.;3],normal:[0.;3],roughness:0.,height:0.,ao:0.};
  for (x,y,w) in [(i[0],i[1],(1.-f[0])*(1.-f[1])),(i[0]+1,i[1],f[0]*(1.-f[1])),(i[0],i[1]+1,(1.-f[0])*f[1]),(i[0]+1,i[1]+1,f[0]*f[1])]{
   let j=at(x,y);
   for c in 0..3{out.albedo[c]+=f64::from(linear(self.diffuse[j+c]))*w;out.normal[c]+=f64::from(signed(self.normal_rough[j+c]))*w;}
   out.roughness+=f64::from(self.normal_rough[j+3])/255.*w;out.height+=f64::from(self.height_ao[j])/255.*w;out.ao+=f64::from(self.height_ao[j+1])/255.*w;
  }out
 }
}
impl CpuAtlas{
 pub(super) fn height(&self,layer:usize,uv:[f64;2],lod:f64)->f64{
  let lod=lod.clamp(0.,8.);let l=lod.floor()as usize;let levels=&self.layers[layer];let a=levels[l].height(uv);if l==8{return a}let b=levels[l+1].height(uv);a+(b-a)*(lod-l as f64)
 }
 pub(super) fn sample(&self,layer:usize,uv:[f64;2],lod:f64)->CpuSample{
  let lod=lod.clamp(0.,8.);let l=lod.floor()as usize;let levels=&self.layers[layer];
  let a=levels[l].sample(uv);if l==8{return a}a.mix(levels[l+1].sample(uv),lod-l as f64)
 }
}
pub(super) fn cpu_atlas()->Result<&'static CpuAtlas>{
 static ATLAS:std::sync::OnceLock<CpuAtlas>=std::sync::OnceLock::new();
 if let Some(atlas)=ATLAS.get(){return Ok(atlas)}
 let mut layers=Vec::new();
 for (diff,norm,rough,detail) in MAPS{
  let (mut d,mut n,mut a)=decode_set(diff,norm,rough,detail)?;let mut size=DIM;let mut levels=Vec::new();
  for _ in 0..MIPS{
   let next=if size>1{Some((next_mip(&d,size,MapKind::Diffuse),next_mip(&n,size,MapKind::NormalRough),next_mip(&a,size,MapKind::HeightAo)))}else{None};
   levels.push(CpuMip{size,diffuse:d,normal_rough:n,height_ao:a});
   if let Some((dd,nn,aa))=next{d=dd;n=nn;a=aa;size/=2;}else{break}
  }layers.push(levels);
 }
 let _=ATLAS.set(CpuAtlas{layers});ATLAS.get().ok_or_else(||anyhow::anyhow!("CPU PBR atlas initialization failed"))
}
fn upload_mips(queue:&wgpu::Queue,texture:&wgpu::Texture,layer:u32,mut data:Vec<u8>,kind:MapKind){
    let mut size=DIM;
    for mip in 0..MIPS{
        queue.write_texture(wgpu::TexelCopyTextureInfo{texture,mip_level:mip,origin:wgpu::Origin3d{x:0,y:0,z:layer},aspect:wgpu::TextureAspect::All},
            &data,wgpu::TexelCopyBufferLayout{offset:0,bytes_per_row:Some(size*4),rows_per_image:Some(size)},wgpu::Extent3d{width:size,height:size,depth_or_array_layers:1});
        if size>1{data=next_mip(&data,size,kind);size/=2;}
    }
}
impl MaterialTextures{
    pub(crate) fn with_anisotropy(device:&wgpu::Device,queue:&wgpu::Queue,anisotropy:u16)->Result<Self>{
        let texture=|label,format|device.create_texture(&wgpu::TextureDescriptor{label:Some(label),size:wgpu::Extent3d{width:DIM,height:DIM,depth_or_array_layers:MAPS.len() as u32},mip_level_count:MIPS,sample_count:1,dimension:wgpu::TextureDimension::D2,format,usage:wgpu::TextureUsages::TEXTURE_BINDING|wgpu::TextureUsages::COPY_DST,view_formats:&[]});
        let diffuse=texture("CC0 material diffuse atlas",wgpu::TextureFormat::Rgba8UnormSrgb);
        let packed=texture("CC0 material normal/roughness atlas",wgpu::TextureFormat::Rgba8Unorm);
        let detail=texture("CC0 material height/AO atlas",wgpu::TextureFormat::Rgba8Unorm);
        for (i,(diff,norm,rough,height_ao)) in MAPS.iter().enumerate(){let (rgba,normal_rough,height_ao)=decode_set(diff,norm,rough,height_ao)?;
            upload_mips(queue,&diffuse,i as u32,rgba,MapKind::Diffuse);upload_mips(queue,&packed,i as u32,normal_rough,MapKind::NormalRough);upload_mips(queue,&detail,i as u32,height_ao,MapKind::HeightAo);
        }
        let view=wgpu::TextureViewDescriptor{dimension:Some(wgpu::TextureViewDimension::D2Array),..Default::default()};
        let diffuse_view=diffuse.create_view(&view);let packed_view=packed.create_view(&view);let detail_view=detail.create_view(&view);
        let sampler=device.create_sampler(&wgpu::SamplerDescriptor{label:Some("PBR trilinear/anisotropic repeat sampler"),address_mode_u:wgpu::AddressMode::Repeat,address_mode_v:wgpu::AddressMode::Repeat,mag_filter:wgpu::FilterMode::Linear,min_filter:wgpu::FilterMode::Linear,mipmap_filter:wgpu::FilterMode::Linear,anisotropy_clamp:anisotropy,..Default::default()});
        Ok(Self{_diffuse:diffuse,_packed:packed,_detail:detail,diffuse_view,packed_view,detail_view,sampler})
    }
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn diffuse_is_linear_and_normal_mips_are_unit(){
    let x=next_mip(&[0,0,0,255,255,255,255,255,0,0,0,255,255,255,255,255],2,MapKind::Diffuse);
    assert!((186..=189).contains(&x[0]));assert_eq!(x[3],255);
    let n=next_mip(&[128,128,255,0,128,128,255,255,128,128,255,100,128,128,255,100],2,MapKind::NormalRough);
    assert_eq!(n[2],255);assert!(n[3]>113);
 }
 #[test]fn normal_variance_increases_coarse_specular_roughness(){
    let flat=next_mip(&[128,128,255,40,128,128,255,40,128,128,255,40,128,128,255,40],2,MapKind::NormalRough);
    let varying=next_mip(&[220,128,215,40,35,128,215,40,220,128,215,40,35,128,215,40],2,MapKind::NormalRough);
    assert!(varying[3]>flat[3]+30);
    let detail=next_mip(&[0,255,0,255,255,0,0,255,0,255,0,255,255,0,0,255],2,MapKind::HeightAo);
    assert_eq!(detail,[128,128,0,255]);
 }
 #[test]fn bundled_maps_decode_and_mip_exact(){
    for (d,n,r,h) in MAPS{let (diff,packed,detail)=decode_set(d,n,r,h).unwrap();assert_eq!(detail.len(),diff.len());assert_eq!(diff.len(),DIM as usize*DIM as usize*4);assert_eq!(packed.len(),diff.len());let small=next_mip(&packed,DIM,MapKind::NormalRough);assert_eq!(small.len(),128*128*4);}
 }
}

/// Shared CC0 cutout atlas. CPU builds coverage-preserving straight-alpha
/// mips once; upload them as sRGB-encoded linear-premultiplied color so
/// GPU interpolation cannot bleed black into foliage edges.
pub(crate) struct FoliageTexture{
    _texture:wgpu::Texture,pub view:wgpu::TextureView,pub sampler:wgpu::Sampler,
}
impl FoliageTexture{
    pub(crate) fn new(device:&wgpu::Device,queue:&wgpu::Queue,anisotropy:u16)->Result<Self>{
        let mips=super::scene_assets::leaf_texture_mips();
        ensure!(!mips.is_empty(),"empty foliage atlas");
        let (width,height)=mips[0].dimensions();
        ensure!(width==height&&width<=1024&&width.is_power_of_two(),"invalid foliage atlas dimensions");
        let texture=device.create_texture(&wgpu::TextureDescriptor{label:Some("CC0 foliage cutout atlas"),size:wgpu::Extent3d{width,height,depth_or_array_layers:1},mip_level_count:mips.len()as u32,sample_count:1,dimension:wgpu::TextureDimension::D2,format:wgpu::TextureFormat::Rgba8UnormSrgb,usage:wgpu::TextureUsages::TEXTURE_BINDING|wgpu::TextureUsages::COPY_DST,view_formats:&[]});
        for (i,image) in mips.iter().enumerate(){
            let w=(width>>i).max(1);ensure!(image.dimensions()==(w,w),"invalid foliage mip dimensions");
            let mut premul=Vec::with_capacity(image.as_raw().len());
            for p in image.pixels(){let a=f32::from(p[3])/255.;premul.extend([srgb(linear(p[0])*a),srgb(linear(p[1])*a),srgb(linear(p[2])*a),p[3]]);}
            queue.write_texture(wgpu::TexelCopyTextureInfo{texture:&texture,mip_level:i as u32,origin:wgpu::Origin3d::ZERO,aspect:wgpu::TextureAspect::All},&premul,wgpu::TexelCopyBufferLayout{offset:0,bytes_per_row:Some(w*4),rows_per_image:Some(w)},wgpu::Extent3d{width:w,height:w,depth_or_array_layers:1});
        }
        let view=texture.create_view(&Default::default());
        let sampler=device.create_sampler(&wgpu::SamplerDescriptor{label:Some("foliage trilinear clamp sampler"),address_mode_u:wgpu::AddressMode::ClampToEdge,address_mode_v:wgpu::AddressMode::ClampToEdge,mag_filter:wgpu::FilterMode::Linear,min_filter:wgpu::FilterMode::Linear,mipmap_filter:wgpu::FilterMode::Linear,anisotropy_clamp:anisotropy,..Default::default()});
        Ok(Self{_texture:texture,view,sampler})
    }
}
