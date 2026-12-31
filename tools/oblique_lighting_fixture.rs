#[path="../src/engine/oblique_raster.rs"] mod oblique_raster;
#[path="../src/engine/oblique_lighting.rs"] mod oblique_lighting;
use oblique_raster as r;
use oblique_lighting::{self as l, LightingOptions};
use std::{io::{self,BufRead,Write},time::Instant};
fn main(){
 let mut mesh=r::Mesh::default();let stdin=io::stdin();let mut rect=None;
 for line in stdin.lock().lines(){let line=line.unwrap();let f=line.split_whitespace().collect::<Vec<_>>();if f.is_empty(){continue}let n=|i:usize|f[i].parse::<f64>().unwrap();let color=|i:usize|[n(i) as u8,n(i+1) as u8,n(i+2) as u8];match f[0]{
  "tile"=>rect=Some(r::TileRect::new(n(1) as u8,n(2) as u32,n(3) as u32,n(4) as u8).unwrap()),
  "tri"=>mesh.triangle([[n(5),n(6),0.],[n(7),n(8),0.],[n(9),n(10),0.]],color(1),n(4) as u32,false).unwrap(),
  "building"=>{let ring=(6..f.len()).step_by(2).map(|i|[n(i),n(i+1)]).collect::<Vec<_>>();assert_eq!(ring.len(),4);let roof=[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]];let h=r::mercator_height(n(5),ring[0][1]);mesh.prism(&roof,&[ring],h,color(1),n(4) as u32).unwrap();},
  "road"=>{let points=(6..f.len()).step_by(2).map(|i|[n(i),n(i+1)]).collect::<Vec<_>>();mesh.road(&points,n(5),color(1),n(4) as u32).unwrap();},_=>panic!()
 }}
 let out_dir=std::env::args().nth(1).unwrap_or_else(||".".into());std::fs::create_dir_all(&out_dir).unwrap();
 let rect=rect.unwrap().with_halo(32).unwrap();
 mesh.clear_flat_shadow_geometry();
 let camera=r::Camera::new(30,135).unwrap();let light=r::Lighting::Day;
 let source=r::render_with_light(&mesh,rect,camera,[229,231,211],light).unwrap();
 for (name,opt) in [
 ("base",LightingOptions{quality:0,ambient:0,ao:0,shadow:0,softness:0}),
 ("hard",LightingOptions{quality:2,ambient:0,ao:0,shadow:100,softness:0}),
 ("soft",LightingOptions{quality:2,ambient:0,ao:0,shadow:100,softness:4}),
 ("ao",LightingOptions{quality:2,ambient:0,ao:100,shadow:0,softness:0}),
 ("combined",LightingOptions{quality:3,ambient:70,ao:90,shadow:80,softness:3})]{
  let mut output=source.rgba.clone();let start=Instant::now();let metrics=l::apply(&mesh,rect,camera,light,opt,&mut output).unwrap();
  println!("{name}: {:.2} ms, {} raster samples, {} light samples, {} shaded pixels",start.elapsed().as_secs_f64()*1000.,metrics.raster_samples,metrics.shadow_samples,metrics.shaded_pixels);
  let size=rect.size();let core=size-64;let mut f=std::fs::File::create(format!("{out_dir}/{name}.ppm")).unwrap();write!(f,"P6\n{} {}\n255\n",core,core).unwrap();
  for y in 0..core{for x in 0..core{let i=((y+32)*size+x+32)*4;f.write_all(&output[i..i+3]).unwrap()}}
 }
}
