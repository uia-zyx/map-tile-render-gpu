//! Deterministic procedural atmosphere for server-rendered 3D XYZ PNG.
//! World-referenced 3D density, actual view/sun optical-depth integration, fog and
//! stylized precipitation/seasonal grading. Not observed weather or full
//! atmospheric radiative transfer (single scattering + ambient fill); no invented weather measurements.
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
// A real three-dimensional value-noise volume, globally periodic in
// Mercator X. Vertical coordinates are physical metres above the scene
// reference; horizontal coordinates use the world-projected chart.
fn hash3(x:i64,y:i64,z:i64,seed:u32)->f32{
 let mut h=(x as u64).wrapping_mul(0x9E3779B185EBCA87)^(y as u64).wrapping_mul(0xC2B2AE3D27D4EB4F)^(z as u64).wrapping_mul(0xD6E8FEB86659FD93)^(seed as u64).wrapping_mul(0xA0761D6478BD642F);
 h=(h^(h>>30)).wrapping_mul(0xBF58476D1CE4E5B9);
 h=(h^(h>>27)).wrapping_mul(0x94D049BB133111EB);
 ((h^(h>>31))>>40) as f32/16777215.
}
#[derive(Clone,Copy)]struct Octave{nx:i64,scale:f64,vertical:f64,weight:f32,seed:u32}
impl Octave{
 fn new(scale:f64,vertical:f64,weight:f32,seed:u32)->Self{
  Self{nx:(2.*WORLD/scale).round().max(1.)as i64,scale,vertical,weight,seed}
 }
 fn sample(self,x:f64,y:f64,z:f64)->f32{
  let px=(x+WORLD)/(2.*WORLD)*self.nx as f64;
  let py=y/self.scale;let pz=z/self.vertical;
  let ix=px.floor()as i64;let iy=py.floor()as i64;let iz=pz.floor()as i64;
  let fx=smooth((px-px.floor())as f32);let fy=smooth((py-py.floor())as f32);let fz=smooth((pz-pz.floor())as f32);
  let x0=ix.rem_euclid(self.nx);let x1=(ix+1).rem_euclid(self.nx);
  let layer=|z|mix(mix(hash3(x0,iy,z,self.seed),hash3(x1,iy,z,self.seed),fx),mix(hash3(x0,iy+1,z,self.seed),hash3(x1,iy+1,z,self.seed),fx),fy);
  mix(layer(iz),layer(iz+1),fz)
 }
}
// One shared field is integrated along the camera and sun rays. Density
// varies continuously in XYZ, including vertical gaps and cloud tops.
#[derive(Clone,Copy)]struct CloudVolume{
 octaves:[Octave;7],weight:f32,base:f64,top:f64,threshold:f32,extinction:f32,
}
impl CloudVolume{
 fn new(mpp:f64,opt:WeatherOptions)->Self{
  let amount=opt.intensity as f32/100.;
  let rainy=matches!(opt.weather,3|4);
  let (base,top)=if rainy{(650.,2500.)}else{(950.,3100.)};
  let scales=[(180_000.,9000.,0.17),(38_000.,4200.,0.20),(8500.,1300.,0.28),(2800.,650.,0.20),(850.,310.,0.10),(210.,130.,0.05),(1_500_000.,8000.,(mpp/30_000.-1.).clamp(0.,1.)as f32*0.9)];
  let octaves=std::array::from_fn(|i|{
    let (s,v,w)=scales[i];let fade=((s/(mpp*1.6)-1.0)*0.55).clamp(0.,1.)as f32;
    Octave::new(s,v,w*fade,opt.seed.wrapping_add(i as u32*971))
  });
  let weight=octaves.iter().map(|o|o.weight).sum();
  let threshold=if rainy{0.56-amount*0.24}else{0.78-amount*0.29};
  // Extinction per physical metre; density controls actual optical depth.
  let extinction=if rainy{0.0025}else{0.0038};
  Self{octaves,weight,base,top,threshold,extinction:extinction*amount}
 }
 fn density(&self,x:f64,y:f64,z:f64)->f32{
  if z<=self.base||z>=self.top||self.extinction==0.{return 0.}
  let h=((z-self.base)/(self.top-self.base))as f32;
  // Condensation envelope: thin wisps at cloud base/top, denser interior.
  let vertical=smooth(h/0.18)*smooth((1.-h)/0.20);
  let shape=if self.weight<1e-6{0.5}else{
    self.octaves.iter().filter(|o|o.weight>0.).map(|o|o.sample(x,y,z)*o.weight).sum::<f32>()/self.weight
  };
  vertical*smooth((shape-self.threshold)/0.085)
 }
 /// Optical transmission from a point toward the top of the same slab.
 /// Sun path uses physical metres and local Mercator horizontal scale.
 fn sun_transmission(&self,x:f64,y:f64,z:f64,scale:f64,steps:u32)->f32{
  if z>=self.top||self.extinction==0.{return 1.}
  let start=z.max(self.base);let dz=(self.top-start)/steps as f64;
  let mut tau=0.;
  for i in 0..steps{
    let h=start+(i as f64+0.5)*dz;let delta=(h-z)*scale;
    let density=self.density(x+SUN[0]/SUN[2]*delta,y+SUN[1]/SUN[2]*delta,h);
    tau+=density*self.extinction*(dz/SUN[2])as f32;
    if tau>10.{return 0.}
  }
  (-tau).exp()
 }
 fn march(&self,x:f64,y:f64,scale:f64,camera:Camera,light:Lighting)->Atmospheric{
  let tilt=(camera.tilt as f64).to_radians();
  let az=(camera.azimuth as f64).to_radians();
  let ray=[az.sin()*tilt.tan()*scale,az.cos()*tilt.tan()*scale];
  let view=[az.sin()*tilt.sin(),az.cos()*tilt.sin(),tilt.cos()];
  // A bounded single-scattering phase approximation; ambient fill
  // represents unresolved diffuse skylight, not a multiple-scattering solve.
  let cosine=-(SUN[0]*view[0]+SUN[1]*view[1]+SUN[2]*view[2]);
  let anisotropy=0.28f64;
  let phase=((1.-anisotropy*anisotropy)/(1.+anisotropy*anisotropy-2.*anisotropy*cosine).powf(1.5))as f32;
  let day=light==Lighting::Day;
  let ambient=if day{[0.18,0.22,0.30]}else{[0.012,0.022,0.042]};
  let direct=if day{[1.46,1.42,1.32]}else{[0.075,0.095,0.15]};
  let mut trans=1.;let mut radiance=[0.;3];let steps=12;
  let dz=(self.top-self.base)/steps as f64;
  let step_length=(dz/tilt.cos())as f32;
  // Orthographic ray starts on the near (upper) face of the slab. The
  // front-to-back Beer-Lambert integral uses actual 3D sample positions.
  for i in 0..steps{
    let z=self.top-(i as f64+0.5)*dz;
    let cx=x+ray[0]*z;let cy=y+ray[1]*z;
    let rho=self.density(cx,cy,z);
    if rho<1e-5{continue}
    let a=1.-(-rho*self.extinction*step_length).exp();
    let sun=self.sun_transmission(cx,cy,z,scale,4);
    for c in 0..3{radiance[c]+=trans*a*(ambient[c]+direct[c]*phase*sun);}
    trans*=1.-a;
    if trans<0.015{break}
  }
  let ground=self.sun_transmission(x,y,0.,scale,10);
  Atmospheric{trans,radiance,ground,fog:0.}
 }
}
const SUN:[f64;3]=[-0.48,-0.37,0.794];
#[derive(Clone,Copy)]struct Atmospheric{trans:f32,radiance:[f32;3],ground:f32,fog:f32}
impl Default for Atmospheric{
 fn default()->Self{Self{trans:1.,radiance:[0.;3],ground:1.,fog:0.}}
}
fn mercator_scale(y:f64)->f64{
 // cosh(northing / R) = sec(latitude) in Web Mercator.
 let r=WORLD/std::f64::consts::PI;(y/r).cosh().clamp(1.,12.)
}
fn atmosphere(x:f64,y:f64,volume:Option<&CloudVolume>,camera:Camera,light:Lighting,opt:WeatherOptions)->Atmospheric{
 let strength=opt.intensity as f32/100.;
 if strength==0.||opt.weather==0{return Atmospheric::default()}
 let mut a=volume.map_or_else(Atmospheric::default,|c|c.march(x,y,mercator_scale(y),camera,light));
 a.fog=match opt.weather{2=>(0.35+noise(x,y,18_000.,opt.seed.wrapping_add(12))*0.55)*strength,3|4=>0.15*strength,_=>0.035*strength};
 a
}
fn blend(a:Atmospheric,b:Atmospheric,t:f32)->Atmospheric{Atmospheric{
 trans:mix(a.trans,b.trans,t),radiance:std::array::from_fn(|i|mix(a.radiance[i],b.radiance[i],t)),
 ground:mix(a.ground,b.ground,t),fog:mix(a.fog,b.fog,t)
}}
/// Fixed world footprint at detailed zooms, coarser globally aligned grid
/// at small scale. No per-request size/halo decisions can change sample phase.
fn cloud_stride(mpp:f64)->usize{
 // Keep a bounded coarse grid; regional optical gradients can refine once.
 let minimum=8;
 ((64./mpp).ceil()as usize).max(minimum).next_power_of_two().clamp(8,512)
}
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
/// Apply after geometry lighting and before the sensor. Native CPU
/// volume is evaluated on a globally anchored, scale-aware lattice and
/// interpolated. No-data/coverage alpha is untouched. The ground projection
/// is onto the scene reference plane rather than a per-pixel height buffer.
pub fn apply(rect:TileRect,camera:Camera,light:Lighting,opt:WeatherOptions,rgba:&mut[u8])->Result<(),Error>{
 let opt=opt.validate()?;Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;let n=rect.size();if rgba.len()!=n*n*4{return Err(Error("invalid weather image dimensions"))}if !opt.active(){return Ok(())}
 let [ox,oy]=rect.origin();let mpp=metres_per_pixel(rect.z);let stride=cloud_stride(mpp)as i64;
 let anchor_x=ox.div_euclid(stride)*stride;let anchor_y=oy.div_euclid(stride)*stride;
 let gx=((ox+n as i64-1-anchor_x)/stride+2)as usize;let gy=((oy+n as i64-1-anchor_y)/stride+2)as usize;
 let world=|x:i64,y:i64|[((x as f64+0.5)*mpp)-WORLD,WORLD-(y as f64+0.5)*mpp];
 let active=opt.weather!=0&&opt.intensity!=0;
 let refine=active&&matches!(opt.weather,1|3|4)&&(20.0..=5000.).contains(&mpp);
 let volume=if active&&matches!(opt.weather,1|3|4){Some(CloudVolume::new(mpp*stride as f64/if refine{2.}else{1.},opt))}else{None};
 let mut fields=Vec::with_capacity(gx*gy);
 for y in 0..gy{for x in 0..gx{
  let [wx,wy]=world(anchor_x+x as i64*stride,anchor_y+y as i64*stride);
  fields.push(if active{atmosphere(wx,wy,volume.as_ref(),camera,light,opt)}else{Atmospheric::default()});
 }}
 // Globally anchored half-cell samples, evaluated only on actual optical
 // gradients. Edge decisions depend on their shared endpoints, not request
 // bounds, so adjacent metatiles and arbitrary halos remain exact.
 let (fields,gx,stride)=if refine{
  let fine=stride/2;let nx=gx*2-1;let ny=gy*2-1;
  let mut refined=Vec::with_capacity(nx*ny);
  for y in 0..ny{for x in 0..nx{
   let ix=x/2;let iy=y/2;let fx=(x%2)as f32*0.5;let fy=(y%2)as f32*0.5;
   if x%2==0&&y%2==0{refined.push(fields[iy*gx+ix]);continue}
   let a=fields[iy*gx+ix];let b=fields[iy*gx+(ix+1).min(gx-1)];
   let c=fields[(iy+1).min(gy-1)*gx+ix];let d=fields[(iy+1).min(gy-1)*gx+(ix+1).min(gx-1)];
   let interpolated=blend(blend(a,b,fx),blend(c,d,fx),fy);
   let contrast=|u:Atmospheric,v:Atmospheric| (u.trans-v.trans).abs().max((u.ground-v.ground).abs()).max((u.radiance[1]-v.radiance[1]).abs());
   let variation=match(x%2,y%2){(1,0)=>contrast(a,b),(0,1)=>contrast(a,c),_=>0.};
   // Always test cell interiors: faint/small clouds may be missed by all four
   // corner rays. Edge decisions and interpolants are shared by both cells.
   let detail=(x%2==1&&y%2==1)||variation>0.075;
   refined.push(if detail{
    let [wx,wy]=world(anchor_x+x as i64*fine,anchor_y+y as i64*fine);
    atmosphere(wx,wy,volume.as_ref(),camera,light,opt)
   }else{interpolated});
  }}
  (refined,nx,fine)
 }else{(fields,gx,stride)};
 let decode:[f32;256]=std::array::from_fn(|i|{let v=i as f32/255.;if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)}});
 let encode:[u8;4097]=std::array::from_fn(|i|{let v=i as f32/4096.;let s=if v<=0.0031308{12.92*v}else{1.055*v.powf(1./2.4)-0.055};(s*255.).round() as u8});
 let day=if light==Lighting::Day{1.}else{0.15};
 for y in 0..n{for x in 0..n{let i=(y*n+x)*4;if rgba[i+3]==0{continue}
  let px=ox+x as i64-anchor_x;let py=oy+y as i64-anchor_y;
  let ix=(px/stride)as usize;let iy=(py/stride)as usize;let fx=(px%stride)as f32/stride as f32;let fy=(py%stride)as f32/stride as f32;
  let a=blend(blend(fields[iy*gx+ix],fields[iy*gx+ix+1],fx),blend(fields[(iy+1)*gx+ix],fields[(iy+1)*gx+ix+1],fx),fy);
  let [wx,wy]=world(ox+x as i64,oy+y as i64);let mut rgb=[decode[rgba[i] as usize],decode[rgba[i+1] as usize],decode[rgba[i+2] as usize]];
  // Seasonal display grading; green-dominant source pixels approximate
  // vegetation, not a classified land-cover model. No fabricated snow-depth.
  let green=((rgb[1]-rgb[0].max(rgb[2]))*5.).clamp(0.,1.);
  match opt.season{1=>{rgb[0]*=1.-green*0.10;rgb[1]*=1.+green*0.17;},2=>{rgb[0]=mix(rgb[0],(rgb[1]*1.3).min(1.),green*0.7);rgb[1]*=1.-green*0.18;rgb[2]*=1.-green*0.25;},3=>{let snow=(0.12+green*0.52)*day;for c in 0..3{rgb[c]=mix(rgb[c],[0.83,0.88,0.94][c],snow);}},_=>{}}
  let wet=if opt.weather==3{opt.intensity as f32/100.*0.15}else{0.};
  let snow=if opt.weather==4{opt.intensity as f32/100.*(0.05+green*0.25)*day}else{0.};
  let p=precipitation(wx,wy,mpp,opt)*if opt.weather==3{0.32}else{0.63};
  for c in 0..3{
    // Attenuate only an estimated direct-light fraction; keep ambient fill.
    let base=rgb[c]*(1.-(1.-a.ground)*0.53*day)*(1.-wet);
    let snowy=mix(base,[0.81,0.87,0.92][c],snow);
    let fog=mix(snowy,[0.67,0.74,0.81][c]*day,a.fog);
    let cloud=fog*a.trans+a.radiance[c];
    let v=mix(cloud,[0.72,0.82,0.94][c]*day,p);
    rgba[i+c]=encode[(v.clamp(0.,1.)*4096.).round() as usize];
  }
 }}
 Ok(())
}
#[cfg(test)]mod tests{
 use super::*;
 fn rendered(rect:TileRect,opt:WeatherOptions)->Vec<u8>{let mut src=vec![255;rect.size()*rect.size()*4];for p in src.chunks_exact_mut(4){p[..3].copy_from_slice(&[126,163,91])}apply(rect,Camera::default(),Lighting::Day,opt,&mut src).unwrap();src}
 #[test]fn true_volume_density_vertical_and_sun_integral(){
  let opt=WeatherOptions{weather:1,intensity:100,season:0,seed:9};
  let v=CloudVolume::new(64.,opt);
  let mut found=false;
  for i in 0..64{let x=800_000.+f64::from(i)*3500.;let y=5_420_000.;let z=(v.base+v.top)*0.5;
   let d=v.density(x,y,z);
   if d<0.1{continue}
   assert_eq!(v.density(x,y,v.base),0.);assert_eq!(v.density(x,y,v.top),0.);
   assert!(v.density(x,y,z)>v.density(x,y,v.base+10.));
   let scale=mercator_scale(y);let sun=v.sun_transmission(x,y,z,scale,4);
   assert!(sun<1.);assert_eq!(v.sun_transmission(x,y,v.top,scale,4),1.);
   let mut tau=0.;let dz=(v.top-v.base)/10.;
   for j in 0..10{let h=v.base+(f64::from(j)+0.5)*dz;let delta=h*scale;
    tau+=v.density(x+SUN[0]/SUN[2]*delta,y+SUN[1]/SUN[2]*delta,h)*v.extinction*(dz/SUN[2])as f32;}
   assert!((v.sun_transmission(x,y,0.,scale,10)-(-tau).exp()).abs()<1e-6);
   let a=v.march(x,y,scale,Camera::new(45,135).unwrap(),Lighting::Day);
   if a.trans<0.99{assert!(a.radiance.iter().all(|c|*c>0.));found=true;break;}
  }
  assert!(found,"test must sample a real cloud interior");
 }
 #[test]fn clear_identity_and_nodata_coverage(){
  let rect=TileRect::new(18,136480,95584,1).unwrap().with_halo(32).unwrap();
  let mut src=vec![0;rect.size()*rect.size()*4];
  for (i,p) in src.chunks_exact_mut(4).enumerate(){p.copy_from_slice(&[42,139,92,if i%3==0{0}else if i%3==1{127}else{255}]);}
  let before=src.clone();apply(rect,Camera::default(),Lighting::Day,WeatherOptions::default(),&mut src).unwrap();assert_eq!(src,before);
  apply(rect,Camera::default(),Lighting::Day,WeatherOptions{weather:1,intensity:100,season:0,seed:7},&mut src).unwrap();
  for(a,b)in src.chunks_exact(4).zip(before.chunks_exact(4)){assert_eq!(a[3],b[3]);if a[3]==0{assert_eq!(a,b)}}
 }
 #[test]fn halo_not_aligned_to_global_lattice_is_seam_safe(){
  let z=18;let opt=WeatherOptions{weather:1,intensity:100,season:0,seed:14};
  assert_ne!(32%cloud_stride(metres_per_pixel(z)),0);
  let big=rendered(TileRect::new(z,136480,95584,2).unwrap().with_halo(32).unwrap(),opt);
  let small=rendered(TileRect::new(z,136481,95585,1).unwrap().with_halo(32).unwrap(),opt);
  for y in 0..256{let start=((y+288)*576+288)*4;let c=((y+32)*320+32)*4;assert_eq!(&big[start..start+1024],&small[c..c+1024]);}
 }
 #[test]fn modes_and_seed_affect_real_samples(){let rect=TileRect::new(17,65000,65000,1).unwrap();let orig=rendered(rect,WeatherOptions::default());let mut different=vec![];for weather in 1..=4{different.push(rendered(rect,WeatherOptions{weather,intensity:85,season:0,seed:5}))}for i in 0..different.len(){assert_ne!(orig,different[i]);for j in 0..i{assert_ne!(different[i],different[j]);}}assert_ne!(different[0],rendered(rect,WeatherOptions{weather:1,intensity:85,season:0,seed:55}));}
 #[test]fn independently_rendered_siblings_equal_metatile(){let z=18;let opt=WeatherOptions{weather:3,intensity:100,season:2,seed:99};let big=rendered(TileRect::new(z,120000,120000,2).unwrap(),opt);
 for dy in 0..2{for dx in 0..2{let small=rendered(TileRect::new(z,120000+dx,120000+dy,1).unwrap(),opt);for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big[start..start+1024],&small[y*1024..(y+1)*1024])}}}}
 #[test]fn regional_refinement_halo_seam_exact(){
  let z=10;let opt=WeatherOptions{weather:1,intensity:90,season:0,seed:5};
  let big=rendered(TileRect::new(z,532,358,2).unwrap().with_halo(32).unwrap(),opt);
  let small=rendered(TileRect::new(z,533,359,1).unwrap().with_halo(64).unwrap(),opt);
  for y in 0..256{let start=((y+288)*576+288)*4;let c=((y+64)*384+64)*4;assert_eq!(&big[start..start+1024],&small[c..c+1024]);}
 }
 #[test]fn low_zoom_cloud_field_is_nonuniform(){let r=TileRect::new(3,3,3,1).unwrap();let v=rendered(r,WeatherOptions{weather:1,intensity:100,season:0,seed:3});assert!(v.chunks_exact(4).any(|p|p!=&v[..4]));}
}
