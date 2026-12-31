#[path="../src/engine/oblique_raster.rs"] mod r;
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
 let rect=rect.unwrap();for (name,camera,light) in [("overhead",r::Camera::new(0,135).unwrap(),r::Lighting::Day),("day",r::Camera::default(),r::Lighting::Day),("night",r::Camera::default(),r::Lighting::Night)]{
  let mut times=Vec::new();let mut output=None;for _ in 0..5{let start=Instant::now();let value=r::render_with_light(&mesh,rect,camera,[229,231,211],light).unwrap();times.push(start.elapsed().as_secs_f64()*1000.);output=Some(value);}
  let out=output.unwrap();times.sort_by(f64::total_cmp);println!("{name} {}x{} triangles={} samples={} CPU render p50_ms={:.3} max_ms={:.3}",out.size,out.size,out.triangles,out.tested_samples,times[2],times[4]);
  let mut file=std::fs::File::create(format!("{out_dir}/oblique-{name}.ppm")).unwrap();write!(file,"P6\n{} {}\n255\n",out.size,out.size).unwrap();for px in out.rgba.chunks_exact(4){file.write_all(&px[..3]).unwrap();}
 }
}
