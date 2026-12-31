//! Deterministic procedural atmosphere for server-rendered 3D XYZ PNG.
//! World-referenced layered cloud density, projected cloud shadows, fog and
//! stylized precipitation/seasonal grading. Not observed weather or full
//! atmospheric radiative transfer; no invented weather measurements.
use super::oblique_raster::{Camera,Error,Lighting,TileRect,metres_per_pixel,WORLD};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct WeatherOptions{pub weather:u8,pub intensity:u8,pub season:u8,pub seed:u32}
impl Default for WeatherOptions{fn default()->Self{Self{weather:0,intensity:50,season:0,seed:1}}}
impl WeatherOptions{
 pub fn from_names(weather:&str,intensity:u8,season:&str,seed:u32)->Result<Self,Error>{Self{weather:match weather{"clear"=>0,"cloudy"=>1,"fog"=>2,"rain"=>3,"snow"=>4,_=>return Err(Error("invalid 3D weather"))},intensity,season:match season{"summer"=>0,"spring"=>1,"autumn"=>2,"winter"=>3,_=>return Err(Error("invalid 3D season"))},seed}.validate()}
 pub fn validate(self)->Result<Self,Error>{if self.weather>4||self.intensity>100||self.season>3{return Err(Error("3D weather intensity must be 0..100"))}Ok(self)}
 pub fn bytes(self)->[u8;7]{let [a,b,c,d]=self.seed.to_le_bytes();[self.weather,self.intensity,self.season,a,b,c,d]}
 pub fn active(self)->bool{self.season!=0||(self.weather!=0&&self.intensity!=0)}
}
fn hash(x:i64,y:i64,seed:u32)->f32{
 let mut h=(x as u64).wrapping_mul(0x9E3779B185EBCA87)^(y as u64).wrapping_mul(0xC2B2AE3D27D4EB4F)^(seed as u64).wrapping_mul(0xA0761D6478BD642F);
 h=(h^(h>>30)).wrapping_mul(0xBF58476D1CE4E5B9);h=(h^(h>>27)).wrapping_mul(0x94D049BB133111EB);((h^(h>>31))>>40) as f32/16777215.
}
fn smooth(v:f32)->f32{let v=v.clamp(0.,1.);v*v*(3.-2.*v)}
fn mix(a:f32,b:f32,t:f32)->f32{a+(b-a)*t}
fn noise(x:f64,y:f64,scale:f64,seed:u32)->f32 {
 // World-spanning X period makes the cloud field continuous at the date line.
 let nx=(2.*WORLD/scale).round().max(1.) as i64;let px=(x+WORLD)/(2.*WORLD)*nx as f64;
 let py=y/scale;let ix=px.floor() as i64;let iy=py.floor() as i64;
 let fx=smooth((px-px.floor()) as f32);let fy=smooth((py-py.floor()) as f32);
 let x0=ix.rem_euclid(nx);let x1=(ix+1).rem_euclid(nx);
 mix(mix(hash(x0,iy,seed),hash(x1,iy,seed),fx),mix(hash(x0,iy+1,seed),hash(x1,iy+1,seed),fx),fy)
}
fn cloud_density(x:f64,y:f64,mpp:f64,seed:u32)->f32{
 // Physical projected length scales, with high frequencies fading below the
 // footprint. Broad basemap zooms retain low-frequency synoptic patterns.
 let mut sum=0.;let mut weight=0.;
 for (i,(scale,w)) in [(420_000.,0.24),(96_000.,0.30),(22_000.,0.22),(5_000.,0.13),(1100.,0.075),(260.,0.035)].iter().enumerate(){
  let fade=(scale/(mpp*2.5)).clamp(0.,1.) as f32;let v=noise(x,y,*scale,seed.wrapping_add(i as u32*971));sum+=v*w*fade;weight+=w*fade;
 }
 if weight<1e-6{0.5}else{sum/weight}
}
#[derive(Clone,Copy,Default)]struct Atmospheric{cloud:f32,shadow:f32,tone:f32,fog:f32}
fn atmosphere(x:f64,y:f64,mpp:f64,camera:Camera,opt:WeatherOptions)->Atmospheric {
 let strength=opt.intensity as f32/100.;if strength==0.||opt.weather==0{return Atmospheric::default()}
 let tilt=(camera.tilt as f64).to_radians().tan();let az=(camera.azimuth as f64).to_radians();
 let density=|x:f64,y:f64,seed:u32|{let v=cloud_density(x,y,mpp,seed);let threshold=match opt.weather{1=>0.62-0.31*strength,3|4=>0.52-0.28*strength,_=>0.72-0.25*strength};smooth((v-threshold)/0.31)};
 // Two layers at different projected heights, sampled on the same global
 // world chart. Beer-like exponential opacity approximated with smooth mix.
 let altitude=1700.;let cx=x+az.sin()*tilt*altitude;let cy=y+az.cos()*tilt*altitude;
 let a=density(cx,cy,opt.seed);let b=density(cx+az.sin()*tilt*1100.,cy+az.cos()*tilt*1100.,opt.seed.wrapping_add(3719));
 let visible=(a*0.68+b*0.38).clamp(0.,1.);
 let lit=density(cx-430.,cy-300.,opt.seed);let tone=(0.72+(a-lit)*0.45).clamp(0.40,0.98);
 // Actual projection of an ideal cloud layer along sun rays to z=0. Cloud
 // size/shadows are world aligned; terrain relief shadow offset is approximate.
 let shadow=density(x+(-0.48/0.794)*altitude,y+(-0.37/0.794)*altitude,opt.seed)*strength;
 let fog=match opt.weather{2=>(0.35+noise(x,y,18_000.,opt.seed.wrapping_add(12))*0.55)*strength,3|4=>0.15*strength,_=>0.035*strength};
 Atmospheric{cloud:if opt.weather==2{visible*0.12*strength}else{visible*strength*if opt.weather==1{0.85}else{0.65}},shadow,tone,fog}
}
fn blend(a:Atmospheric,b:Atmospheric,t:f32)->Atmospheric{Atmospheric{cloud:mix(a.cloud,b.cloud,t),shadow:mix(a.shadow,b.shadow,t),tone:mix(a.tone,b.tone,t),fog:mix(a.fog,b.fog,t)}}
fn precipitation(x:f64,y:f64,mpp:f64,opt:WeatherOptions)->f32{
 if !matches!(opt.weather,3|4)||mpp>4.{return 0.}
 let rain=opt.weather==3;let scale=if rain{9.}else{5.};
 // Streaks are fixed along a slanted global lattice. They represent stylized
 // camera-visible precipitation, only when resolvable at this map zoom.
 let u=(x+y*if rain{0.45}else{0.15})/scale;let v=y/scale;
 let ix=u.floor() as i64;let iy=v.floor() as i64;let r=hash(ix,iy,opt.seed.wrapping_add(981));
 if r>opt.intensity as f32/100.*0.50{return 0.}
 let fx=(u-u.floor()) as f32-hash(ix,iy,opt.seed.wrapping_add(42));let fy=(v-v.floor()) as f32-hash(ix,iy,opt.seed.wrapping_add(67));
 let w=(mpp/scale) as f32;let shape=if rain {(1.-fx.abs()/(0.018+w*0.55)).clamp(0.,1.)*(1.-fy.abs()/(0.30+w*0.3)).clamp(0.,1.)}else{let d=(fx*fx+fy*fy).sqrt();(1.-d/(0.07+w*0.4)).clamp(0.,1.)};
 shape*(1.-(mpp/4.) as f32).clamp(0.,1.)
}
/// Apply after geometry lighting, before an optional sensor response. 8px
/// globally anchored bilinear atmospheric lattice keeps cost independent of
/// cloud complexity; precipitation and seasonal grade use actual output pixels.
pub fn apply(rect:TileRect,camera:Camera,light:Lighting,opt:WeatherOptions,rgba:&mut[u8])->Result<(),Error>{
 let opt=opt.validate()?;let n=rect.size();if rgba.len()!=n*n*4{return Err(Error("invalid weather image dimensions"))}if !opt.active(){return Ok(())}
 let [ox,oy]=rect.origin();let mpp=metres_per_pixel(rect.z);let stride=8usize;let g=n/stride+1;
 let world=|x:usize,y:usize|[((ox+x as i64) as f64+0.5)*mpp-WORLD,WORLD-((oy+y as i64) as f64+0.5)*mpp];
 let fields=if opt.weather!=0&&opt.intensity!=0{let mut cells=Vec::with_capacity(g*g);for y in 0..g{for x in 0..g{let [wx,wy]=world(x*stride,y*stride);cells.push(atmosphere(wx,wy,mpp*stride as f64,camera,opt));}}cells}else{vec![Atmospheric::default();g*g]};
 let decode:[f32;256]=std::array::from_fn(|i|{let v=i as f32/255.;if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)}});
 let encode:[u8;4097]=std::array::from_fn(|i|{let v=i as f32/4096.;let s=if v<=0.0031308{12.92*v}else{1.055*v.powf(1./2.4)-0.055};(s*255.).round() as u8});
 let day=if light==Lighting::Day{1.}else{0.15};
 for y in 0..n{for x in 0..n{let i=(y*n+x)*4;if rgba[i+3]==0{continue}
  let gx=x/stride;let gy=y/stride;let fx=(x%stride) as f32/stride as f32;let fy=(y%stride) as f32/stride as f32;
  let a=blend(blend(fields[gy*g+gx],fields[gy*g+gx+1],fx),blend(fields[(gy+1)*g+gx],fields[(gy+1)*g+gx+1],fx),fy);
  let [wx,wy]=world(x,y);let mut rgb=[decode[rgba[i] as usize],decode[rgba[i+1] as usize],decode[rgba[i+2] as usize]];
  // Seasonal display grading; green-dominant source pixels approximate
  // vegetation, not a classified land-cover model. No fabricated snow-depth.
  let green=((rgb[1]-rgb[0].max(rgb[2]))*5.).clamp(0.,1.);
  match opt.season{1=>{rgb[0]*=1.-green*0.10;rgb[1]*=1.+green*0.17;},2=>{rgb[0]=mix(rgb[0],(rgb[1]*1.3).min(1.),green*0.7);rgb[1]*=1.-green*0.18;rgb[2]*=1.-green*0.25;},3=>{let snow=(0.12+green*0.52)*day;for c in 0..3{rgb[c]=mix(rgb[c],[0.83,0.88,0.94][c],snow);}},_=>{}}
  let wet=if opt.weather==3{opt.intensity as f32/100.*0.15}else{0.};
  let snow=if opt.weather==4{opt.intensity as f32/100.*(0.05+green*0.25)*day}else{0.};
  let p=precipitation(wx,wy,mpp,opt)*if opt.weather==3{0.32}else{0.63};
  for c in 0..3{
    let base=rgb[c]*(1.-a.shadow*0.35*day)*(1.-wet);
    let snowy=mix(base,[0.81,0.87,0.92][c],snow);
    let fog=mix(snowy,[0.67,0.74,0.81][c]*day,a.fog);
    let cloud=mix(fog,[0.91,0.94,0.98][c]*a.tone*day,a.cloud);
    let v=mix(cloud,[0.72,0.82,0.94][c]*day,p);
    rgba[i+c]=encode[(v.clamp(0.,1.)*4096.).round() as usize];
  }
 }}
 Ok(())
}
#[cfg(test)]mod tests{
 use super::*;
 fn rendered(rect:TileRect,opt:WeatherOptions)->Vec<u8>{let mut src=vec![255;rect.size()*rect.size()*4];for p in src.chunks_exact_mut(4){p[..3].copy_from_slice(&[126,163,91])}apply(rect,Camera::default(),Lighting::Day,opt,&mut src).unwrap();src}
 #[test]fn modes_and_seed_affect_real_samples(){let rect=TileRect::new(17,65000,65000,1).unwrap();let orig=rendered(rect,WeatherOptions::default());let mut different=vec![];for weather in 1..=4{different.push(rendered(rect,WeatherOptions{weather,intensity:85,season:0,seed:5}))}for i in 0..different.len(){assert_ne!(orig,different[i]);for j in 0..i{assert_ne!(different[i],different[j]);}}assert_ne!(different[0],rendered(rect,WeatherOptions{weather:1,intensity:85,season:0,seed:55}));}
 #[test]fn independently_rendered_siblings_equal_metatile(){let z=18;let opt=WeatherOptions{weather:3,intensity:100,season:2,seed:99};let big=rendered(TileRect::new(z,120000,120000,2).unwrap(),opt);
 for dy in 0..2{for dx in 0..2{let small=rendered(TileRect::new(z,120000+dx,120000+dy,1).unwrap(),opt);for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big[start..start+1024],&small[y*1024..(y+1)*1024])}}}}
 #[test]fn low_zoom_cloud_field_is_nonuniform(){let r=TileRect::new(3,3,3,1).unwrap();let v=rendered(r,WeatherOptions{weather:1,intensity:100,season:0,seed:3});assert!(v.chunks_exact(4).any(|p|p!=&v[..4]));}
}
