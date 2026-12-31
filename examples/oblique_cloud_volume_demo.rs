//! Bounded native cloud volume proof. Optional clear 512px Monaco PNG is an
//! existing renderer result, replayed through the real native weather pass.
//! The broad background in this standalone demo is deliberately synthetic.
use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_raster::{Camera,Lighting,TileRect},oblique_weather::{self,WeatherOptions}};
use std::{path::PathBuf,time::Instant};
fn save(path:&PathBuf,rgba:&[u8],size:usize)->Result<()>{image::save_buffer(path,rgba,size as u32,size as u32,image::ColorType::Rgba8)?;Ok(())}
fn synthetic(size:usize)->Vec<u8>{
 let mut out=Vec::with_capacity(size*size*4);
 for y in 0..size{for x in 0..size{
  let u=x as f64/size as f64;let v=y as f64/size as f64;
  let coast=0.62+0.12*(v*7.).sin()+0.03*(v*26.).sin();
  let s=(u*32.).sin()*(v*24.).cos()*0.5+(u*12.+v*10.).sin()*0.5;
  let rgb=if u>coast{[46,91,117]}else{[(113.+s*28.)as u8,(144.+s*29.)as u8,(82.+s*19.)as u8]};
  out.extend([rgb[0],rgb[1],rgb[2],255]);}}
 out
}
fn uniform(size:usize)->Vec<u8>{[104,115,98,255].repeat(size*size)}
fn render(data:&[u8],rect:TileRect,cam:Camera,light:Lighting,opt:WeatherOptions)->Result<(Vec<u8>,f64)>{
 let mut copy=data.to_vec();let t=Instant::now();oblique_weather::apply(rect,cam,light,opt,&mut copy)?;
 Ok((copy,t.elapsed().as_secs_f64()*1000.))
}
fn variation(p:&[u8])->f64{
 let (mut sum,mut sq)=(0.,0.);let n=p.len()/4;
 for c in p.chunks_exact(4){let l=0.21*f64::from(c[0])+0.72*f64::from(c[1])+0.07*f64::from(c[2]);sum+=l;sq+=l*l;}
 (sq/n as f64-(sum/n as f64).powi(2)).max(0.).sqrt()
}
fn main()->Result<()>{
 let args=std::env::args_os().skip(1).collect::<Vec<_>>();
 let out=PathBuf::from(args.first().cloned().unwrap_or_else(||"oblique-cloud-volume-proof".into()));std::fs::create_dir_all(&out)?;
 let cam=Camera::new(45,135)?;
 // Native cost across zoom scales (real weather code, synthetic input).
 for z in [5,8,10,12,16,18,20]{let center=1u32<<(z-1);let rect=TileRect::new(z,center-2,center-2,4)?;
  let raw=uniform(rect.size());let opts=WeatherOptions{weather:1,intensity:95,season:0,seed:9};let mut durations=vec![];
  for _ in 0..3{let(_,ms)=render(&raw,rect,cam,Lighting::Day,opts)?;durations.push(ms);}
  durations.sort_by(f64::total_cmp);println!("z{z} size={} volume_median_ms={:.3} samples={durations:?}",rect.size(),durations[1]);
 }
 let broad=TileRect::new(10,532,358,4)?;let base=synthetic(broad.size());
 let (_,seed)= (1..=16).map(|seed|{
  let opts=WeatherOptions{weather:1,intensity:90,season:0,seed};
  let (r,_)=render(&uniform(broad.size()),broad,cam,Lighting::Day,opts).unwrap();(variation(&r),seed)
 }).max_by(|a,b|a.0.total_cmp(&b.0)).unwrap();
 let opts=WeatherOptions{weather:1,intensity:90,season:0,seed};
 save(&out.join("broad-synthetic-clear.png"),&base,broad.size())?;
 let (r,ms)=render(&base,broad,cam,Lighting::Day,opts)?;
 save(&out.join("broad-synthetic-volume.png"),&r,broad.size())?;
 println!("synthetic broad z10 seed={seed}, elapsed_ms={ms:.2}");
 if let Some(path)=args.get(1){
  let clear=image::open(path)?.to_rgba8();anyhow::ensure!(clear.dimensions()==(512,512),"expected actual clear Monaco 512 square crop");
  let rect=TileRect::new(18,136480,95584,2)?;
  let raw=uniform(rect.size());let (score,seed)=(1..=48).map(|seed|{
   let opts=WeatherOptions{weather:1,intensity:95,season:0,seed};
   let (r,_)=render(&raw,rect,cam,Lighting::Day,opts).unwrap();(variation(&r),seed)
  }).max_by(|a,b|a.0.total_cmp(&b.0)).unwrap();
  let opts=WeatherOptions{weather:1,intensity:95,season:0,seed};
  save(&out.join("monaco-v12-clear.png"),clear.as_raw(),rect.size())?;
  let (r,ms)=render(clear.as_raw(),rect,cam,Lighting::Day,opts)?;
  save(&out.join("monaco-v13-volume.png"),&r,rect.size())?;
  println!("actual clear V12 Monaco replay seed={seed}, uniform luminance variation={score:.3}, elapsed_ms={ms:.2}");
  if let Some(night)=args.get(2){let src=image::open(night)?.to_rgba8();anyhow::ensure!(src.dimensions()==(512,512),"expected matching clear night crop");
   let (r,ms)=render(src.as_raw(),rect,cam,Lighting::Night,opts)?;save(&out.join("monaco-v13-night-volume.png"),&r,rect.size())?;println!("actual V12 night replay elapsed_ms={ms:.2}");}
 }
 Ok(())
}
