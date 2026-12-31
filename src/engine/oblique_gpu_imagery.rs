//! Optional georeferenced source imagery as GPU surface albedo, not a screen
//! overlay. Linear-premultiplied mipmaps keep source NoData transparent.
use super::oblique_imagery::ImageryGrid;
use std::hash::{Hash,Hasher};
use std::sync::OnceLock;
pub(super) struct GpuImagery{
    _texture:wgpu::Texture,pub view:wgpu::TextureView,pub sampler:wgpu::Sampler,
    key:Option<(u32,u64)>,
}
fn tables()->(&'static [u16;256],&'static [u8;65536]){
    static LINEAR:OnceLock<[u16;256]>=OnceLock::new();
    static SRGB:OnceLock<Box<[u8;65536]>>=OnceLock::new();
    (LINEAR.get_or_init(||std::array::from_fn(|i|{let v=i as f64/255.;let u=if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)};(u*65535.).round() as u16})),
     SRGB.get_or_init(||{let mut table=Box::new([0;65536]);for(i,p)in table.iter_mut().enumerate(){let v=i as f64/65535.;let u=if v<=0.0031308{v*12.92}else{1.055*v.powf(1./2.4)-0.055};*p=(u.clamp(0.,1.)*255.).round()as u8;}table}))
}
/// Store sRGB encoding of linear premultiplied channels in an sRGB texture;
/// hardware filtering therefore happens on premultiplied linear values.
fn premultiply(data:&[u8])->Vec<u8>{
    let (linear,srgb)=tables();let mut out=Vec::with_capacity(data.len());
    for p in data.chunks_exact(4){
        for c in 0..3{out.push(srgb[((u32::from(linear[p[c]as usize])*u32::from(p[3])+127)/255)as usize]);}
        out.push(p[3]);
    }out
}
fn mip(data:&[u8],size:u32)->Vec<u8>{
    let n=size/2;let (linear,srgb)=tables();let mut out=Vec::with_capacity((n*n*4)as usize);
    // Exact overlap areas in integer lattice units also cover NPOT edges.
    for y in 0..n{for x in 0..n{
        let ax=x*size;let bx=(x+1)*size;let ay=y*size;let by=(y+1)*size;
        let mut sum=[0u64;4];let mut weights=0u64;
        for sy in ay/n..(by+n-1)/n{for sx in ax/n..(bx+n-1)/n{
            let wx=bx.min((sx+1)*n)-ax.max(sx*n);let wy=by.min((sy+1)*n)-ay.max(sy*n);let w=u64::from(wx*wy);
            let p=&data[((sy*size+sx)*4)as usize..][..4];
            for i in 0..3{sum[i]+=u64::from(linear[p[i]as usize])*w;}sum[3]+=u64::from(p[3])*w;weights+=w;
        }}
        for i in 0..3{out.push(srgb[((sum[i]+weights/2)/weights)as usize]);}out.push(((sum[3]+weights/2)/weights)as u8);
    }}out
}
impl GpuImagery{
    pub fn new(device:&wgpu::Device,queue:&wgpu::Queue,grid:Option<&ImageryGrid>,anisotropy:u16)->Self{
        let key=Self::key(grid);let size=grid.map_or(1,|g|g.window.size);
        let levels=u32::BITS-size.leading_zeros();
        let texture=device.create_texture(&wgpu::TextureDescriptor{label:Some("3D georeferenced premultiplied imagery"),size:wgpu::Extent3d{width:size,height:size,depth_or_array_layers:1},mip_level_count:levels,sample_count:1,dimension:wgpu::TextureDimension::D2,format:wgpu::TextureFormat::Rgba8UnormSrgb,usage:wgpu::TextureUsages::TEXTURE_BINDING|wgpu::TextureUsages::COPY_DST,view_formats:&[]});
        let mut data=grid.map_or_else(||vec![0;4],|g|premultiply(g.rgba()));let mut width=size;
        for level in 0..levels{
            queue.write_texture(wgpu::TexelCopyTextureInfo{texture:&texture,mip_level:level,origin:wgpu::Origin3d::ZERO,aspect:wgpu::TextureAspect::All},&data,wgpu::TexelCopyBufferLayout{offset:0,bytes_per_row:Some(width*4),rows_per_image:Some(width)},wgpu::Extent3d{width,height:width,depth_or_array_layers:1});
            if width>1{data=mip(&data,width);width/=2;}
        }
        let view=texture.create_view(&Default::default());
        let sampler=device.create_sampler(&wgpu::SamplerDescriptor{label:Some("3D imagery filtered clamp sampler"),address_mode_u:wgpu::AddressMode::ClampToEdge,address_mode_v:wgpu::AddressMode::ClampToEdge,mag_filter:wgpu::FilterMode::Linear,min_filter:wgpu::FilterMode::Linear,mipmap_filter:wgpu::FilterMode::Linear,anisotropy_clamp:anisotropy,..Default::default()});
        Self{_texture:texture,view,sampler,key}
    }
    fn key(grid:Option<&ImageryGrid>)->Option<(u32,u64)>{grid.map(|g|{let mut h=std::collections::hash_map::DefaultHasher::new();g.rgba().hash(&mut h);(g.window.size,h.finish())})}
    pub fn matches(&self,grid:Option<&ImageryGrid>)->bool{self.key==Self::key(grid)}
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn no_data_and_npot_mips_are_premultiplied(){
        let a=premultiply(&[255,0,0,255,255,0,0,0]);assert_eq!(&a[..4],&[255,0,0,255]);assert_eq!(&a[4..],&[0,0,0,0]);
        let mut s=vec![0;36];s[32..].copy_from_slice(&[255,0,0,255]);let b=mip(&s,3);
        assert_eq!(b.len(),4);assert_eq!(b[3],28);assert!((92..=96).contains(&b[0]));
    }
}
