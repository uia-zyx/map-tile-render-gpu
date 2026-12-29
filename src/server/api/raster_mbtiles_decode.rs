//! Bounded native static image decode for local MBTiles tile blobs.
//! WebP uses the published libwebp simple decode ABI, a fixed system library
//! (https://github.com/webmproject/libwebp/blob/main/src/webp/decode.h).
use anyhow::{bail,ensure,Context,Result};
use image::{ImageFormat,ImageReader,RgbaImage};
use libloading::Library;
use std::{ffi::c_int,io::Cursor,sync::OnceLock};
struct Webp{
 _library:Library,
 info:unsafe extern "C" fn(*const u8,usize,*mut c_int,*mut c_int)->c_int,
 decode:unsafe extern "C" fn(*const u8,usize,*mut u8,usize,c_int)->*mut u8,
}
impl Webp{
 fn load()->Option<Self>{unsafe{
  #[cfg(target_os="linux")]let names=["libwebp.so.7"];
  #[cfg(target_os="macos")]let names=["libwebp.7.dylib"];
  #[cfg(target_os="windows")]let names=["libwebp-7.dll","libwebp.dll"];
  #[cfg(not(any(target_os="linux",target_os="macos",target_os="windows")))]let names=["libwebp.so.7"];
  let l=names.iter().find_map(|name|Library::new(name).ok())?;
  let info=*l.get(b"WebPGetInfo\0").ok()?;let decode=*l.get(b"WebPDecodeRGBAInto\0").ok()?;
  Some(Self{_library:l,info,decode})
 }}
}
static WEBP:OnceLock<Option<Webp>>=OnceLock::new();
fn webp(blob:&[u8])->Result<RgbaImage>{
 let a=WEBP.get_or_init(Webp::load).as_ref().context("native WebP runtime unavailable")?;
 // Static standard RIFF/WebP only. Reject animation and malformed/trailing
 // chunks rather than silently choosing one frame from a multi-frame input.
 ensure!(blob.len()>=12&&&blob[..4]==b"RIFF"&&&blob[8..12]==b"WEBP","invalid WebP envelope");
 let len=u32::from_le_bytes(blob[4..8].try_into()?) as usize;
 ensure!(len.checked_add(8)==Some(blob.len()),"invalid WebP RIFF length");
 let mut at=12usize;let mut chunks=0;
 while at<blob.len(){
  ensure!(blob.len()-at>=8&&chunks<128,"invalid WebP chunk");chunks+=1;
  let typ=&blob[at..at+4];let n=u32::from_le_bytes(blob[at+4..at+8].try_into()?) as usize;at+=8;
  ensure!(n<=blob.len()-at&&typ!=b"ANIM"&&typ!=b"ANMF","unsupported animated/corrupt WebP tile");
  if typ==b"VP8X"{ensure!(n==10&&blob[at]&2==0,"animated WebP tile unsupported");}
  at=at.checked_add(n+(n&1)).context("WebP chunk overflow")?;ensure!(at<=blob.len(),"truncated WebP padding");
 }
 let(mut w,mut h)=(0,0);
 ensure!(unsafe{(a.info)(blob.as_ptr(),blob.len(),&mut w,&mut h)}==1&&w==h&&matches!(w,256|512),"unsupported WebP tile dimensions");
 let mut rgba=vec![0u8;w as usize*h as usize*4];
 let out=unsafe{(a.decode)(blob.as_ptr(),blob.len(),rgba.as_mut_ptr(),rgba.len(),w*4)};
 ensure!(out==rgba.as_mut_ptr(),"WebP tile decode failed");
 RgbaImage::from_raw(w as u32,h as u32,rgba).context("invalid WebP output")
}
pub(super) fn decode(blob:&[u8],format:&str)->Result<RgbaImage>{
 ensure!(!blob.is_empty()&&blob.len()<=2*1024*1024,"raster tile blob exceeds budget");
 let format=match format{"png"=>ImageFormat::Png,"jpg"|"jpeg"=>ImageFormat::Jpeg,"webp"=>return webp(blob),_=>bail!("unsupported raster tile format")};
 let mut limits=image::Limits::default();limits.max_image_width=Some(512);limits.max_image_height=Some(512);limits.max_alloc=Some(16*1024*1024);
 let mut reader=ImageReader::with_format(Cursor::new(blob),format);reader.limits(limits.clone());let dims=reader.into_dimensions()?;
 ensure!(dims.0==dims.1&&matches!(dims.0,256|512),"unsupported raster tile dimensions");
 let mut reader=ImageReader::with_format(Cursor::new(blob),format);reader.limits(limits);let img=reader.decode()?.to_rgba8();
 ensure!(img.dimensions()==dims,"raster tile dimensions changed");Ok(img)
}

// Native 512 imagery remains available at 512 through the dedicated endpoint;
// the Studio's fixed 256px compositing grid uses a transparent-safe box filter.
pub(super) fn downsample_2(src:&RgbaImage)->Result<RgbaImage>{
 ensure!(src.dimensions()==(512,512),"unsupported raster downsample");
 Ok(RgbaImage::from_fn(256,256,|x,y|{
  let mut a=0u32;let mut sums=[0u32;3];
  for j in 0..2{for i in 0..2{
   let p=src.get_pixel(x*2+i,y*2+j);let alpha=p[3] as u32;a+=alpha;
   for k in 0..3{sums[k]+=p[k] as u32*alpha;}
  }}
  let mut out=[0u8;4];out[3]=((a+2)/4) as u8;
  if a>0{for k in 0..3{out[k]=((sums[k]+a/2)/a) as u8;}}
  image::Rgba(out)
 }))
}
pub(super) fn display(img:&mut RgbaImage,s:&map_tile_render_gpu::raster_display::RasterDisplaySettings)->Result<()>{
 s.validate()?;ensure!(s.black>=0.&&s.white<=255.,"native raster MBTiles display samples are RGB bytes 0..255");if s.identity(){return Ok(());}
 let bands=s.bands.unwrap_or([1,2,3]);ensure!(bands.iter().all(|v|(1..=3).contains(v)),"native raster MBTiles has three decoded RGB display channels");
 let lut:[u8;256]=std::array::from_fn(|i|(255.*((i as f64-s.black)/(s.white-s.black)).clamp(0.,1.).powf(1./s.gamma)).round() as u8);
 for p in img.pixels_mut(){let raw=p.0;for i in 0..3{p[i]=lut[raw[(bands[i]-1) as usize] as usize];}if s.transparent_rgb.is_some_and(|v|p.0[..3]==v){p[3]=0;}}
 Ok(())
}
