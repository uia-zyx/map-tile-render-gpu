#[path="../src/engine/oblique_raster.rs"] mod oblique_raster;
#[path="../src/engine/oblique_weather.rs"] mod oblique_weather;
use oblique_raster as r;
use oblique_weather::{self as w,WeatherOptions};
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
 let rect=rect.unwrap();let camera=r::Camera::new(30,135).unwrap();let light=r::Lighting::Day;
 let source=r::render_with_light(&mesh,rect,camera,[229,231,211],light).unwrap();
 for (name,opt) in [("clear",WeatherOptions::default()),("cloudy",WeatherOptions{weather:1,intensity:85,season:0,seed:1}),("fog",WeatherOptions{weather:2,intensity:85,season:0,seed:1}),("rain",WeatherOptions{weather:3,intensity:85,season:2,seed:1}),("snow",WeatherOptions{weather:4,intensity:85,season:3,seed:1}),("spring",WeatherOptions{weather:0,intensity:0,season:1,seed:1})]{
  let mut output=source.rgba.clone();let start=Instant::now();w::apply(rect,camera,light,opt,&mut output).unwrap();
  println!("{name}: {:.2} ms",start.elapsed().as_secs_f64()*1000.);
  let size=rect.size();let mut f=std::fs::File::create(format!("{out_dir}/{name}.ppm")).unwrap();write!(f,"P6\n{} {}\n255\n",size,size).unwrap();
  for p in output.chunks_exact(4){f.write_all(&p[..3]).unwrap()}
 }
 // Broad synoptic visual proof using same source renderer, synthetic terrain
 // palette explicitly labeled fixture rather than satellite imagery.
 let rect=r::TileRect::new(5,19,10,2).unwrap();let source=r::render_with_light(&mesh,rect,camera,[138,161,113],light).unwrap();
 let mut output=source.rgba;w::apply(rect,camera,light,WeatherOptions{weather:1,intensity:95,season:0,seed:97},&mut output).unwrap();
 let size=rect.size();let mut f=std::fs::File::create(format!("{out_dir}/clouds-wide.ppm")).unwrap();write!(f,"P6\n{} {}\n255\n",size,size).unwrap();for p in output.chunks_exact(4){f.write_all(&p[..3]).unwrap()}
}
