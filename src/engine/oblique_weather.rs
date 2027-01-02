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
/// Procedural appearance on known synthetic surfaces. These are authored
/// seasonal albedo changes, not observations of snowfall, plant species,
/// coverage, or the actual date. Unclassified surfaces stay untouched.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum SeasonSurface { Canopy,Foliage,Evergreen,Grass,Scrub,Cropland,BareGround,Roof }
pub(super) fn season_albedo(color:[u8;3],surface:SeasonSurface,season:u8,roof_up:f64)->[u8;3]{
 use SeasonSurface::*;
 let (target,weight):([u8;3],u16)=match(season,surface){
  (1,Canopy|Foliage)=>([102,143,69],68),
  (1,Evergreen)=>([71,112,65],32),
  (1,Grass|Scrub|Cropland)=>([118,156,79],74),
  (2,Canopy|Foliage)=>([148,107,49],148),
  (2,Grass|Scrub|Cropland)=>([166,137,81],125),
  (3,Canopy|Foliage)=>([239,244,251],140),
  // Procedural evergreen needles stay green in autumn. In winter, an
  // upward-facing needled crown facet catches more illustrative snow;
  // underside facets retain the original pine shade.
  (3,Evergreen)=>([239,244,251],(154.*roof_up.clamp(0.,1.)).round() as u16),
  (3,Grass|Cropland)=>([239,244,251],218),
  (3,Scrub|BareGround)=>([239,244,251],193),
  // More snow on flatter roofs. Wall faces and transparent roofs have
  // already been excluded by the mesh's explicit material semantics.
  (3,Roof)=>([239,244,251],(70.+145.*roof_up.clamp(0.,1.)).round() as u16),
  _=>return color,
 };
 std::array::from_fn(|i|((u16::from(color[i])*(255-weight)+u16::from(target[i])*weight+127)/255)as u8)
}
/// Procedural cloud morphology and bounded altitude ranges above the scene
/// reference surface. Explicit discriminants are part of the render cache.
#[repr(u8)]
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum CloudType{#[default]Auto=0,Cumulus=1,Stratus=2,Cirrus=3,Cumulonimbus=4}
impl CloudType{
 pub fn from_name(name:&str)->Result<Self,Error>{match name{
  "auto"=>Ok(Self::Auto),"cumulus"=>Ok(Self::Cumulus),"stratus"=>Ok(Self::Stratus),
  "cirrus"=>Ok(Self::Cirrus),"cumulonimbus"=>Ok(Self::Cumulonimbus),_=>Err(Error("invalid 3D cloud type"))
 }}
 pub fn bounds(self)->[f64;2]{match self{
  Self::Auto=>[500.,4600.],Self::Cumulus=>[650.,3300.],Self::Stratus=>[220.,1100.],
  Self::Cirrus=>[5200.,8500.],Self::Cumulonimbus=>[450.,6500.]
 }}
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
// A continuous weather field controls clustered cloud cover and top
// altitude. It deliberately does not place one isolated puff per lattice
// cell. Domain warp and 3D octave erosion create neighboring cloud fragments
// and connected bodies from the same world-periodic density.
#[derive(Clone,Copy)]struct WeatherField{amount:f32,storm:bool,seed:u32,profile:CloudType}
impl WeatherField{
 fn new(amount:f32,storm:bool,seed:u32,profile:CloudType)->Self{Self{amount,storm,seed,profile}}
 fn coverage(self,x:f64,y:f64)->f32{
  0.64*noise(x,y,32_000.,self.seed.wrapping_add(440))
   +0.36*noise(x,y,12_000.,self.seed.wrapping_add(441))
 }
 fn warp(self,x:f64,y:f64,z:f64)->[f64;2]{
  let u=(noise(x,y,8800.,self.seed.wrapping_add(443))as f64-0.5)*4100.;
  let v=(noise(x,y,6600.,self.seed.wrapping_add(444))as f64-0.5)*3500.;
  [x+u+z*0.52,y+v+z*0.17]
 }
 fn threshold(self,coverage:f32)->f32{
  let (t,variation)=match self.profile{
   CloudType::Stratus=>(0.62-self.amount*0.19,0.28),
   CloudType::Cirrus=>(0.70-self.amount*0.17,0.52),
   CloudType::Cumulonimbus=>(0.63-self.amount*0.17,0.44),
   _=>if self.storm{(0.56-self.amount*0.16,0.33)}else{(0.72-self.amount*0.22,0.58)}
  };t+(0.48-coverage)*variation
 }
}
// One shared field is integrated along the camera and sun rays. Density
// varies continuously in XYZ, including vertical gaps and cloud tops.
#[derive(Clone,Copy)]struct CloudVolume{
 octaves:[Octave;7],weight:f32,base:f64,top:f64,threshold:f32,extinction:f32,weather_field:WeatherField,field_mix:f32,
}
impl CloudVolume{
 fn new(mpp:f64,opt:WeatherOptions)->Self{Self::new_profile(mpp,opt,CloudType::Auto)}
 fn new_profile(mpp:f64,opt:WeatherOptions,requested:CloudType)->Self{
  let amount=opt.intensity as f32/100.;
  let rainy=matches!(opt.weather,3|4);
  let profile=if rainy&&requested==CloudType::Auto{CloudType::Cumulonimbus}else{requested};
  let [base,top]=profile.bounds();
  let coarse=(mpp/30_000.-1.).clamp(0.,1.)as f32*0.9;
  let scales=match profile{
   CloudType::Stratus=>[(180_000.,1200.,0.22),(62_000.,620.,0.23),(16_000.,400.,0.25),(6000.,230.,0.17),(1800.,120.,0.09),(450.,80.,0.04),(1_500_000.,4000.,coarse)],
   CloudType::Cirrus=>[(180_000.,6500.,0.12),(35_000.,2500.,0.22),(9000.,1800.,0.28),(3000.,700.,0.23),(900.,270.,0.10),(260.,120.,0.05),(1_500_000.,8000.,coarse)],
   CloudType::Cumulonimbus=>[(200_000.,8000.,0.13),(45_000.,4200.,0.16),(11_000.,3200.,0.29),(3800.,1800.,0.24),(1200.,650.,0.13),(310.,210.,0.05),(1_500_000.,8000.,coarse)],
   _=>[(180_000.,9000.,0.11),(38_000.,4200.,0.11),(8500.,1600.,0.28),(2800.,750.,0.25),(850.,380.,0.21),(210.,160.,0.05),(1_500_000.,8000.,coarse)]
  };
  let octaves=std::array::from_fn(|i|{
    let (s,v,w)=scales[i];let fade=((s/(mpp*1.6)-1.0)*0.55).clamp(0.,1.)as f32;
    Octave::new(s,v,w*fade,opt.seed.wrapping_add(i as u32*971))
  });
  let weight=octaves.iter().map(|o|o.weight).sum();
  let threshold=if rainy{0.56-amount*0.24}else{0.78-amount*0.29};
  let extinction=match profile{CloudType::Stratus=>0.0030,CloudType::Cirrus=>0.00083,CloudType::Cumulonimbus=>0.0040,CloudType::Auto=>0.0031,CloudType::Cumulus=>0.0036};
  let field_mix=(1.-mpp/4500.).clamp(0.,1.)as f32;
  Self{octaves,weight,base,top,threshold,extinction:extinction*amount,weather_field:WeatherField::new(amount,rainy,opt.seed,profile),field_mix}
 }
 fn density(&self,x:f64,y:f64,z:f64)->f32{
  if z<=self.base||z>=self.top||self.extinction==0.{return 0.}
  let h=((z-self.base)/(self.top-self.base))as f32;
  // Condensation envelope: thin wisps at cloud base/top, denser interior.
  let vertical=smooth(h/0.10)*smooth((1.-h)/0.15);
  let profile=self.weather_field.profile;
  // Fade the *coordinate displacement* along with the local cloud field.
  // Otherwise the first nonzero detail weight suddenly moves the broad
  // density by kilometres, even though its local contribution is tiny.
  // Preserve the established detailed field once it provides >=90% of
  // the density blend (z11+); only the mixed regional LODs are affected.
  let warp=smooth(self.field_mix/0.9) as f64;
  let [wx,mut wy]=if warp>=1.{self.weather_field.warp(x,y,z-self.base)}else if warp>0.{
   let [u,v]=self.weather_field.warp(x,y,z-self.base);
   [x+(u-x)*warp,y+(v-y)*warp]
  }else{[x,y]};
  if profile==CloudType::Cirrus{wy*=2.6;}else if profile==CloudType::Stratus{wy*=0.75;}
  let mut sum=0.;let mut detail=0.;let mut detail_weight=0.;
  for (i,o) in self.octaves.iter().enumerate(){if o.weight>0.{
   let sample=o.sample(wx,wy,z);sum+=sample*o.weight;
   if (3..=5).contains(&i){detail+=sample*o.weight;detail_weight+=o.weight;}
  }}
  let shape=if self.weight<1e-6{0.5}else{sum/self.weight};
  let detail=if detail_weight>1e-6{detail/detail_weight}else{0.5};
  let broad=smooth((shape-self.threshold)/0.085);
  if self.field_mix<=0.{return vertical*broad}
  // Large coherent weather systems vary the density threshold. The
  // irregular ceiling is correlated with the local 3D shape, so cloud
  // top altitudes are not identical spheres or fixed flat discs.
  let coverage=self.weather_field.coverage(x,y);
  let (floor,ceiling,taper,erode,edge)=match profile{
   // Auto varies local physical base (~650–1700 m) and top (~2600–4300 m)
   // coherently, with no discrete abrupt cloud-type change between cells.
   CloudType::Auto=>(0.035+0.28*(1.-coverage),0.50+coverage*0.47+(shape-0.5)*0.18,0.13,0.32,0.12),
   CloudType::Stratus=>(0.04,0.68+coverage*0.25,0.15,0.12,0.14),
   CloudType::Cirrus=>(0.10+coverage*0.22,0.60+coverage*0.30+(shape-0.5)*0.13,0.22,0.47,0.13),
   CloudType::Cumulonimbus=>(0.015,0.45+coverage*0.52+(shape-0.5)*0.24,0.10,0.27,0.09),
   CloudType::Cumulus=>(0.0,0.48+coverage*0.48+(shape-0.50)*0.43+(detail-0.50)*0.16,0.18,0.37,0.105),
  };
  let ceiling=ceiling.clamp(0.30,1.);
  let envelope=smooth((h-floor)/0.085)*smooth((ceiling-h)/taper);
  let threshold=self.weather_field.threshold(coverage);
  let erosion=(0.53-detail)*erode;
  let body=smooth((shape-threshold-erosion)/edge)*(0.65+detail*0.55);
  let local=envelope*body;
  mix(vertical*broad,local,self.field_mix)
 }
 /// Optical transmission from a point toward the top of the same slab.
 /// Sun path uses physical metres and local Mercator horizontal scale.
 fn sun_transmission(&self,x:f64,y:f64,z:f64,scale:f64,steps:u32,sun:[f64;3])->f32{
  if z>=self.top||self.extinction==0.{return 1.}
  let start=z.max(self.base);let dz=(self.top-start)/steps as f64;
  let mut tau=0.;
  for i in 0..steps{
    let h=start+(i as f64+0.5)*dz;let delta=(h-z)*scale;
    let density=self.density(x+sun[0]/sun[2]*delta,y+sun[1]/sun[2]*delta,h);
    tau+=density*self.extinction*(dz/sun[2])as f32;
    if tau>10.{return 0.}
  }
  (-tau).exp()
 }
 fn march(&self,x:f64,y:f64,scale:f64,camera:Camera,light:Lighting)->Atmospheric{
  let tilt=(camera.tilt as f64).to_radians();
  let az=(camera.azimuth as f64).to_radians();
  let ray=[az.sin()*tilt.tan()*scale,az.cos()*tilt.tan()*scale];
  let view=[az.sin()*tilt.sin(),az.cos()*tilt.sin(),tilt.cos()];
  // Two normalized Henyey-Greenstein lobes approximate forward/backward
  // scattering from water droplets; a bounded diffuse second term below
  // approximates indirect multiple scattering, not a full transfer solve.
  let solar=light.solar();let sun=solar.direction;
  let cosine=-(sun[0]*view[0]+sun[1]*view[1]+sun[2]*view[2]);
  let hg=|g:f64| ((1.-g*g)/(1.+g*g-2.*g*cosine).powf(1.5))as f32;
  let phase=0.58*hg(0.60)+0.42*hg(-0.25);
  let (ambient,direct)=cloud_lighting(light);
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
    let sun=self.sun_transmission(cx,cy,z,scale,4,sun);
    // The first term retains actual self-shadow; the weaker diffuse
    // approximation travels through a reduced optical depth.
    let scattered=0.14*sun.sqrt();
    for c in 0..3{radiance[c]+=trans*a*(ambient[c]+direct[c]*(phase*sun+scattered));}
    trans*=1.-a;
    if trans<0.015{break}
  }
  let ground=self.sun_transmission(x,y,0.,scale,10,sun);
  Atmospheric{trans,radiance,ground,fog:0.}
 }
 /// Integrate from the top of the cloud slab down to the actual geometry
 /// intersection, which may be below, within, or above the volume.
 fn march_surface(&self,point:[f64;3],scale:f64,ray:[f64;2],view_cos:f64,phase:f32,light:Lighting,with_ground:bool)->Atmospheric{
  self.march_surface_visible(point,scale,ray,view_cos,phase,light,with_ground,&mut |_,_|Ok(true)).expect("unoccluded weather ray")
 }
 fn march_surface_visible(&self,point:[f64;3],scale:f64,ray:[f64;2],view_cos:f64,phase:f32,light:Lighting,with_ground:bool,visible:&mut dyn FnMut([f64;3],[f64;3])->Result<bool,Error>)->Result<Atmospheric,Error>{
  let surface=point[2]/scale;
  if surface>=self.top{return Ok(Atmospheric::default())}
  let near=self.base.max(surface);let steps=12;
  let dz=(self.top-near)/steps as f64;
  let step_length=(dz/view_cos)as f32;
  let day=light.is_daylight();
  let (ambient,direct)=cloud_lighting(light);
  let mut trans=1.;let mut radiance=[0.;3];
  for i in 0..steps{
   let z=self.top-(i as f64+0.5)*dz;let delta=(z-surface)*scale;
   let cx=point[0]+ray[0]*delta;let cy=point[1]+ray[1]*delta;
   let rho=self.density(cx,cy,z);
   if rho<1e-5{continue}
   let a=1.-(-rho*self.extinction*step_length).exp();
   let direction=light.solar().direction;
   let sun=self.sun_transmission(cx,cy,z,scale,4,direction);
   let geometry=if day&&sun>0.005&&a>0.001&&!visible([cx,cy,z*scale],direction)?{0.}else{1.};
   // Fully shadowed direct scattering vanishes, but indirect skylight
   // and a bounded diffuse approximation still illuminate the volume.
   let scattered=0.14*sun.sqrt()*(0.30+0.70*geometry);
   for c in 0..3{radiance[c]+=trans*a*(ambient[c]+direct[c]*(phase*sun*geometry+scattered));}
   trans*=1.-a;
   if trans<0.015{break}
  }
  let ground=if day&&with_ground{self.sun_transmission(point[0],point[1],surface,scale,8,light.solar().direction)}else{1.};
  Ok(Atmospheric{trans,radiance,ground,fog:0.})
 }

}
#[cfg(test)]const SUN:[f64;3]=[-0.48,-0.37,0.794];
fn cloud_lighting(light:Lighting)->([f32;3],[f32;3]){
 let mut ambient=if light.is_daylight(){[0.10,0.13,0.19]}else{[0.012,0.022,0.042]};
 let mut direct=if light.is_daylight(){[1.04,1.02,0.96]}else{[0.075,0.095,0.15]};
 if !light.is_legacy(){let solar=light.solar();
  for c in 0..3{ambient[c]*=solar.ambient_rgb[c]/[0.43,0.48,0.56][c];direct[c]*=solar.direct_rgb[c]*solar.intensity/2.25;}
 }(ambient,direct)
}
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

/// Prepared hit-aware atmosphere for the CPU BVH ray tracer. Geometry
/// coordinates are the renderer's Web Mercator metres (Z is projected).
/// All vertical distances are converted to local physical metres. Calls
/// shade the actual hit in linear light before antialiasing resolve.
/// This is bounded volume ray integration, not a screen-space overlay.
/// No data holes are filled because the caller invokes it only on hits.
pub struct RayAtmosphere{
 opt:WeatherOptions,light:Lighting,volume:Option<CloudVolume>,mpp:f64,
 ray:[f64;2],view_cos:f64,phase:f32,cloud_step:f64,sun:[f64;3],
 view_cache:std::cell::RefCell<std::collections::HashMap<(i64,i64,bool),Atmospheric>>,
 sun_cache:std::cell::RefCell<std::collections::HashMap<(i64,i64),f32>>,
 geometry_cache:std::cell::RefCell<std::collections::HashMap<(i64,i64,i64),bool>>,
}
impl RayAtmosphere{
 pub fn new(rect:TileRect,camera:Camera,light:Lighting,opt:WeatherOptions)->Result<Self,Error>{
  Self::new_with_cloud_type(rect,camera,light,opt,CloudType::Auto)
 }
 pub fn new_with_cloud_type(rect:TileRect,camera:Camera,light:Lighting,opt:WeatherOptions,cloud_type:CloudType)->Result<Self,Error>{
  let opt=opt.validate()?;Camera::new(camera.tilt,camera.azimuth)?;
  TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;
  let mpp=metres_per_pixel(rect.z);
  let tilt=(camera.tilt as f64).to_radians();let az=(camera.azimuth as f64).to_radians();
  let ray=[az.sin()*tilt.tan(),az.cos()*tilt.tan()];
  let view=[az.sin()*tilt.sin(),az.cos()*tilt.sin(),tilt.cos()];
  let solar=light.solar();let sun=solar.direction;
  let cosine=-(sun[0]*view[0]+sun[1]*view[1]+sun[2]*view[2]);
  let hg=|g:f64| ((1.-g*g)/(1.+g*g-2.*g*cosine).powf(1.5))as f32;
  let phase=0.58*hg(0.60)+0.42*hg(-0.25);
  // Same global zoom-dependent field footprint as the raster volume.
  // Finer per-hit sampling should not change the large weather field.
  let footprint=mpp*cloud_stride(mpp)as f64/if (20.0..=5000.).contains(&mpp){2.}else{1.};
  let volume=if opt.intensity!=0&&matches!(opt.weather,1|3|4){Some(CloudVolume::new_profile(footprint,opt,cloud_type))}else{None};
  let cloud_step=mpp*((cloud_stride(mpp)/4).max(2))as f64;
  Ok(Self{opt,light,volume,mpp,ray,view_cos:tilt.cos(),phase,cloud_step,sun,
   view_cache:Default::default(),sun_cache:Default::default(),geometry_cache:Default::default()})
 }
 pub fn active(&self)->bool{self.opt.active()}
 fn cell(&self,x:f64,y:f64)->(i64,i64,f32,f32){
  let x=(x+WORLD)/self.cloud_step;let y=(y+WORLD)/self.cloud_step;
  (x.floor()as i64,y.floor()as i64,(x-x.floor())as f32,(y-y.floor())as f32)
 }
 fn world(&self,x:i64,y:i64)->[f64;2]{[x as f64*self.cloud_step-WORLD,y as f64*self.cloud_step-WORLD]}
 // The geometry visibility lattice is aligned in world XYZ, and
 // samples its cell centre rather than whichever ray happens to need it
 // first. Thus reordering or splitting requests cannot change visibility
 // when the same geometry is supplied. Fine local Z retains low fog shafts.
 fn geometry_visible(&self,p:[f64;3],direction:[f64;3],trace:&mut dyn FnMut([f64;3],[f64;3])->Result<bool,Error>)->Result<bool,Error>{
  let xy=(self.mpp*1.5).max(0.35);let z=(self.mpp*0.75).clamp(0.2,8.);
  let key=(((p[0]+WORLD)/xy).floor()as i64,((p[1]+WORLD)/xy).floor()as i64,(p[2]/z).floor()as i64);
  if let Some(v)=self.geometry_cache.borrow().get(&key).copied(){return Ok(v)}
  let sample=[(key.0 as f64+0.5)*xy-WORLD,(key.1 as f64+0.5)*xy-WORLD,(key.2 as f64+0.5)*z];
  let v=trace(sample,direction)?;
  let mut cache=self.geometry_cache.borrow_mut();if cache.len()>=65536{cache.clear();}cache.insert(key,v);Ok(v)
 }
 fn cloud_sun(&self,point:[f64;3],scale:f64)->f32{
  let Some(c)=self.volume.as_ref()else{return 1.};
  if !self.light.is_daylight(){return 1.}
  let surface=point[2]/scale;
  if surface>=c.base{return c.sun_transmission(point[0],point[1],surface,scale,8,self.sun)}
  let sx=point[0]-self.sun[0]/self.sun[2]*point[2];let sy=point[1]-self.sun[1]/self.sun[2]*point[2];
  let (ix,iy,fx,fy)=self.cell(sx,sy);
  let sample=|x:i64,y:i64|{
   let key=(x,y);
   if let Some(v)=self.sun_cache.borrow().get(&key).copied(){return v}
   let [wx,wy]=self.world(x,y);
   let v=c.sun_transmission(wx,wy,0.,mercator_scale(wy),8,self.sun);
   let mut cache=self.sun_cache.borrow_mut();if cache.len()>=32768{cache.clear();}cache.insert(key,v);v
  };
  mix(mix(sample(ix,iy),sample(ix+1,iy),fx),mix(sample(ix,iy+1),sample(ix+1,iy+1),fx),fy)
 }
 fn cloud_integral(&self,point:[f64;3],scale:f64)->Atmospheric{
  self.cloud_integral_visible(point,scale,false,&mut |_,_|Ok(true)).expect("unoccluded weather ray")
 }
 fn cloud_integral_visible(&self,point:[f64;3],scale:f64,geometry:bool,visible:&mut dyn FnMut([f64;3],[f64;3])->Result<bool,Error>)->Result<Atmospheric,Error>{
  let Some(c)=self.volume.as_ref()else{return Ok(Atmospheric::default())};
  let surface=point[2]/scale;
  if surface>=c.base{return c.march_surface_visible(point,scale,self.ray,self.view_cos,self.phase,self.light,true,visible)}
  // View and sun ray integrals remain distinct. The view cache
  // segregates real geometry occlusion from the approximate path.
  let x0=point[0]-self.ray[0]*point[2];let y0=point[1]-self.ray[1]*point[2];
  let (ix,iy,fx,fy)=self.cell(x0,y0);
  let mut sample=|x:i64,y:i64|->Result<Atmospheric,Error>{
   let key=(x,y,geometry);
   if let Some(v)=self.view_cache.borrow().get(&key).copied(){return Ok(v)}
   let [wx,wy]=self.world(x,y);
   let v=c.march_surface_visible([wx,wy,0.],mercator_scale(wy),self.ray,self.view_cos,self.phase,self.light,false,visible)?;
   let mut cache=self.view_cache.borrow_mut();if cache.len()>=32768{cache.clear();}cache.insert(key,v);Ok(v)
  };
  let mut a=blend(blend(sample(ix,iy)?,sample(ix+1,iy)?,fx),blend(sample(ix,iy+1)?,sample(ix+1,iy+1)?,fx),fy);
  a.ground=self.cloud_sun(point,scale);
  Ok(a)
 }
 fn fog_integral(&self,point:[f64;3],scale:f64)->(f32,[f32;3]){
  self.fog_integral_visible(point,scale,false,&mut |_,_|Ok(true)).expect("unoccluded fog ray")
 }
 fn fog_integral_visible(&self,point:[f64;3],scale:f64,geometry:bool,visible:&mut dyn FnMut([f64;3],[f64;3])->Result<bool,Error>)->Result<(f32,[f32;3]),Error>{
  let strength=self.opt.intensity as f32/100.;
  // Ground fog is stratified: a dense boundary layer (35 m scale)
  // plus a thinner atmospheric layer. Concentrate the eight samples
  // toward the lower endpoint, where real street/building shadows occur.
  let extinction=match self.opt.weather{2=>0.0080,3|4=>0.00135,1=>0.00018,_=>0.}*strength;
  let surface=point[2]/scale;let top=1600.;
  if extinction<=0.||surface>=top{return Ok((1.,[0.;3]))}
  let near=surface.max(-500.);let steps=8;
  let mut trans=1.;let mut radiance=[0.;3];
  let day=self.light.is_daylight();
  let mut direct=if day{[1.15,1.10,1.02]}else{[0.016,0.025,0.047]};
  let mut ambient=if day{[0.055,0.080,0.12]}else{[0.007,0.012,0.023]};
  if !self.light.is_legacy(){let solar=self.light.solar();
   for c in 0..3{direct[c]*=solar.direct_rgb[c]*solar.intensity/2.25;ambient[c]*=solar.ambient_rgb[c]/[0.43,0.48,0.56][c];}
  }
  // Integrate front-to-back from the fog ceiling, cubic nonuniform
  // intervals produce ~3,25,84 m lower bins over a 1600 m slab.
  for i in (0..steps).rev(){
   let lo=near+(top-near)*(i as f64/steps as f64).powi(3);
   let hi=near+(top-near)*((i+1)as f64/steps as f64).powi(3);
   let h=(lo+hi)*0.5;let ds=((hi-lo)/self.view_cos)as f32;let delta=(h-surface)*scale;
   let x=point[0]+self.ray[0]*delta;let y=point[1]+self.ray[1]*delta;
   let horizontal=0.50+noise(x,y,3200.,self.opt.seed.wrapping_add(51));
   let low=(-h.max(0.)/35.).exp()as f32;let high=(-h.max(0.)/260.).exp()as f32;
   let vertical=(0.85*low+0.15*high)*smooth(((top-h)/280.)as f32);
   let a=1.-(-extinction*horizontal*vertical*ds).exp();
   let above=extinction*horizontal*(0.85*35.*low+0.15*260.*high)/self.sun[2]as f32;
   let physical=[x,y,h*scale];
   let sun=(-above).exp()*self.cloud_sun(physical,scale);
   // Near-ground geometry context is intentionally bounded to 600 m
   // of physical vertical distance from the hit. Above it, the fog
   // still attenuates and scatters sunlight but does not request
   // arbitrary distant terrain geometry at very fine zooms.
   let geom=if day&&geometry&&(h-surface)<=600.&&sun>0.004&&a>0.001&&!visible(physical,self.sun)?{0.}else{1.};
   // Geometry extinction changes only direct fog radiance, not view
   // optical depth. Shadowed fog still has ambient scattered light.
   for c in 0..3{radiance[c]+=trans*a*(ambient[c]+direct[c]*sun*geom);}
   trans*=1.-a;
   if trans<0.005{break}
  }
  Ok((trans,radiance))
 }
 /// point is an actual covered BVH hit or the explicit flat preview plane.
 /// Input/output RGB are linear. The exact clear-summer path is identity.
 pub fn shade(&self,point:[f64;3],rgb:[f64;3])->[f64;3]{
  self.shade_internal(point,rgb,false,&mut |_,_|Ok(true)).expect("unoccluded atmosphere")
 }
 /// Actual geometry visibility from the CPU BVH for direct scattered
 /// sunlight at volume samples. Errors propagate the shared BVH budget.
 pub fn shade_with_visibility(&self,point:[f64;3],rgb:[f64;3],trace:&mut dyn FnMut([f64;3],[f64;3])->Result<bool,Error>)->Result<[f64;3],Error>{
  self.shade_internal(point,rgb,true,&mut |p,d|self.geometry_visible(p,d,trace))
 }
 fn shade_internal(&self,point:[f64;3],rgb:[f64;3],geometry:bool,visible:&mut dyn FnMut([f64;3],[f64;3])->Result<bool,Error>)->Result<[f64;3],Error>{
  if !self.active(){return Ok(rgb)}
  let opt=self.opt;let day=if self.light.is_daylight(){1.}else{0.15};
  let scale=mercator_scale(point[1]);
  let cloud=self.cloud_integral_visible(point,scale,geometry,visible)?;
  let (fog_trans,fog_light)=self.fog_integral_visible(point,scale,geometry,visible)?;
  let mut rgb=rgb.map(|c|c as f32);
  let green=((rgb[1]-rgb[0].max(rgb[2]))*5.).clamp(0.,1.);
  match opt.season{1=>{rgb[0]*=1.-green*0.10;rgb[1]*=1.+green*0.17;},2=>{rgb[0]=mix(rgb[0],(rgb[1]*1.3).min(1.),green*0.7);rgb[1]*=1.-green*0.18;rgb[2]*=1.-green*0.25;},3=>{let snow=(0.12+green*0.52)*day;for c in 0..3{rgb[c]=mix(rgb[c],[0.83,0.88,0.94][c],snow);}},_=>{}}
  let wet=if opt.weather==3{opt.intensity as f32/100.*0.15}else{0.};
  let snow=if opt.weather==4{opt.intensity as f32/100.*(0.05+green*0.25)*day}else{0.};
  let p=precipitation(point[0],point[1],self.mpp,opt)*if opt.weather==3{0.32}else{0.63};
  Ok(std::array::from_fn(|c|{
   let base=rgb[c]*(1.-(1.-cloud.ground)*0.53*day)*(1.-wet);
   let snowy=mix(base,[0.81,0.87,0.92][c],snow);
   // Fog is below the cloud layer in the ordinary case; overlap in
   // rainy/storm modes is approximated by this ordered compositing.
   let fog=snowy*fog_trans+fog_light[c];
   let cloud=fog*cloud.trans+cloud.radiance[c];
   mix(cloud,[0.72,0.82,0.94][c]*day,p).clamp(0.,1.)as f64
  }))
 }
}
/// Extinction in the same synthetic low atmospheric layer used by the
/// hit-aware weather integrator. Per-metre coefficient and local vertical
/// column above the sample; horizontal density is held locally constant
/// along the column (not a measured atmospheric profile).
pub(super) fn local_fog_coefficients(point:[f64;3],scale:f64,opt:WeatherOptions)->(f64,f64){
 if opt.weather!=2||opt.intensity==0{return (0.,0.)}
 let h=(point[2]/scale).max(0.);if h>=1600.{return (0.,0.)}
 let horizontal=f64::from(0.5+noise(point[0],point[1],3200.,opt.seed.wrapping_add(51)));
 let k=0.008*f64::from(opt.intensity)/100.*horizontal;
 let low=(-h/35.).exp();let high=(-h/260.).exp();
 let taper=f64::from(smooth(((1600.-h)/280.)as f32));
 (k*(0.85*low+0.15*high)*taper,k*(0.85*35.*low+0.15*260.*high)*taper)
}
/// Remaining camera-visible precipitation for Blender participating media.
/// Fog, cloud shading and seasonal grading are already part of the 3D
/// scene; applying them here would double the atmosphere. Wet/snow surface
/// tint is not inferred from an already clouded RGB image.
pub fn apply_precipitation_only(rect:TileRect,light:Lighting,opt:WeatherOptions,rgba:&mut[u8])->Result<(),Error>{
 let opt=opt.validate()?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;let n=rect.size();if rgba.len()!=n*n*4{return Err(Error("invalid weather image dimensions"))}
 let mpp=metres_per_pixel(rect.z);
 if !matches!(opt.weather,3|4)||opt.intensity==0||mpp>4.{return Ok(())}
 let [ox,oy]=rect.origin();let day=if light.is_daylight(){1.}else{0.15};
 let decode:[f32;256]=std::array::from_fn(|i|{let v=i as f32/255.;if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)}});
 let encode:[u8;4097]=std::array::from_fn(|i|{let v=i as f32/4096.;let s=if v<=0.0031308{12.92*v}else{1.055*v.powf(1./2.4)-0.055};(s*255.).round() as u8});
 for y in 0..n{for x in 0..n{let i=(y*n+x)*4;if rgba[i+3]==0{continue}
  let wx=((ox+x as i64)as f64+0.5)*mpp-WORLD;let wy=WORLD-((oy+y as i64)as f64+0.5)*mpp;
  let p=precipitation(wx,wy,mpp,opt)*if opt.weather==3{0.32}else{0.63};
  if p==0.{continue}
  for c in 0..3{let v=mix(decode[rgba[i+c]as usize],[0.72,0.82,0.94][c]*day,p);rgba[i+c]=encode[(v.clamp(0.,1.)*4096.).round()as usize];}
 }}
 Ok(())
}
/// Apply after geometry lighting and before the sensor. Native CPU
/// volume is evaluated on a globally anchored, scale-aware lattice and
/// interpolated. No-data/coverage alpha is untouched. The ground projection
/// is onto the scene reference plane rather than a per-pixel height buffer.
pub fn apply(rect:TileRect,camera:Camera,light:Lighting,opt:WeatherOptions,rgba:&mut[u8])->Result<(),Error>{
 apply_with_cloud_type(rect,camera,light,opt,CloudType::Auto,rgba)
}
pub fn apply_with_cloud_type(rect:TileRect,camera:Camera,light:Lighting,opt:WeatherOptions,cloud_type:CloudType,rgba:&mut[u8])->Result<(),Error>{
 let opt=opt.validate()?;Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;let n=rect.size();if rgba.len()!=n*n*4{return Err(Error("invalid weather image dimensions"))}if !opt.active(){return Ok(())}
 let [ox,oy]=rect.origin();let mpp=metres_per_pixel(rect.z);let stride=cloud_stride(mpp)as i64;
 let anchor_x=ox.div_euclid(stride)*stride;let anchor_y=oy.div_euclid(stride)*stride;
 let gx=((ox+n as i64-1-anchor_x)/stride+2)as usize;let gy=((oy+n as i64-1-anchor_y)/stride+2)as usize;
 let world=|x:i64,y:i64|[((x as f64+0.5)*mpp)-WORLD,WORLD-(y as f64+0.5)*mpp];
 let active=opt.weather!=0&&opt.intensity!=0;
 let refine=active&&matches!(opt.weather,1|3|4)&&(20.0..=5000.).contains(&mpp);
 let volume=if active&&matches!(opt.weather,1|3|4){Some(CloudVolume::new_profile(mpp*stride as f64/if refine{2.}else{1.},opt,cloud_type))}else{None};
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
 let day=if light.is_daylight(){1.}else{0.15};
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
 #[test]fn blender_precipitation_does_not_duplicate_cloud_fog_or_season(){
  let rect=TileRect::new(19,262144,262144,1).unwrap();let original=vec![173u8;rect.size()*rect.size()*4];
  for weather in 0..=2{let mut rgba=original.clone();apply_precipitation_only(rect,Lighting::Day,WeatherOptions{weather,intensity:100,season:3,seed:1},&mut rgba).unwrap();assert_eq!(rgba,original);}
  for weather in 3..=4{let mut rgba=original.clone();apply_precipitation_only(rect,Lighting::Day,WeatherOptions{weather,intensity:100,season:0,seed:1},&mut rgba).unwrap();assert_ne!(rgba,original);assert!(rgba.chunks_exact(4).all(|p|p[3]==173));}
 }
 #[test]fn true_volume_density_vertical_and_sun_integral(){
  let opt=WeatherOptions{weather:1,intensity:100,season:0,seed:9};
  let v=CloudVolume::new(64.,opt);
  let mut found=false;
  for i in 0..64{let x=800_000.+f64::from(i)*3500.;let y=5_420_000.;let z=(v.base+v.top)*0.5;
   let d=v.density(x,y,z);
   if d<0.1{continue}
   assert_eq!(v.density(x,y,v.base),0.);assert_eq!(v.density(x,y,v.top),0.);
   assert!(v.density(x,y,z)>v.density(x,y,v.base+10.));
   let scale=mercator_scale(y);let sun=v.sun_transmission(x,y,z,scale,4,SUN);
   assert!(sun<1.);assert_eq!(v.sun_transmission(x,y,v.top,scale,4,SUN),1.);
   let mut tau=0.;let dz=(v.top-v.base)/10.;
   for j in 0..10{let h=v.base+(f64::from(j)+0.5)*dz;let delta=h*scale;
    tau+=v.density(x+SUN[0]/SUN[2]*delta,y+SUN[1]/SUN[2]*delta,h)*v.extinction*(dz/SUN[2])as f32;}
   assert!((v.sun_transmission(x,y,0.,scale,10,SUN)-(-tau).exp()).abs()<1e-6);
   let a=v.march(x,y,scale,Camera::new(45,135).unwrap(),Lighting::Day);
   if a.trans<0.99{assert!(a.radiance.iter().all(|c|*c>0.));found=true;break;}
  }
  assert!(found,"test must sample a real cloud interior");
 }
 #[test]fn cloud_lod_transition_does_not_jump_when_domain_warp_activates(){
  // Just below/above the blend boundary, all other octave weights change
  // continuously. A zero-weight local field must not shift the broad field.
  for profile in [CloudType::Auto,CloudType::Cumulus,CloudType::Stratus,CloudType::Cirrus,CloudType::Cumulonimbus]{
   let opt=WeatherOptions{weather:1,intensity:95,season:0,seed:9};
   let coarse=CloudVolume::new_profile(4500.001,opt,profile);
   let detail=CloudVolume::new_profile(4499.999,opt,profile);
   assert_eq!(coarse.field_mix,0.);assert!(detail.field_mix>0.);
   let mut max_diff=0f32;let mut max_density=0f32;
   for iy in 0..24{for ix in 0..24{for iz in 1..5{
    let x=822000.+ix as f64*2700.;let y=5420000.+iy as f64*2500.;
    let z=coarse.base+(coarse.top-coarse.base)*iz as f64/5.;
    let a=coarse.density(x,y,z);let b=detail.density(x,y,z);
    max_diff=max_diff.max((a-b).abs());max_density=max_density.max(a);
   }}}
   assert!(max_density>0.1,"nontrivial cloud fixture for {profile:?}");
   assert!(max_diff<0.0001,"cloud LOD density discontinuity {profile:?}: {max_diff}");
   // The actual view and sun integrals must also converge, not merely
   // individual density samples. The profile's optical depth and radiance
   // are evaluated at the same world positions on either side of the LOD.
   let mut max_optical=0f32;let mut min_trans=1f32;
   for iy in 0..8{for ix in 0..8{
    let x=822000.+ix as f64*8500.;let y=5420000.+iy as f64*8500.;
    let scale=mercator_scale(y);let camera=Camera::new(45,135).unwrap();
    let a=coarse.march(x,y,scale,camera,Lighting::Bright);
    let b=detail.march(x,y,scale,camera,Lighting::Bright);
    min_trans=min_trans.min(a.trans);
    max_optical=max_optical.max((a.trans-b.trans).abs()).max((a.ground-b.ground).abs());
    for c in 0..3{max_optical=max_optical.max((a.radiance[c]-b.radiance[c]).abs());}
   }}
   assert!(min_trans<0.9,"nontrivial optical fixture for {profile:?}");
   assert!(max_optical<0.0001,"cloud LOD optical discontinuity {profile:?}: {max_optical}");
  }
 }
 #[test]fn weather_coverage_warp_and_density_are_seeded_periodic(){
  let opt=WeatherOptions{weather:1,intensity:90,season:0,seed:5};
  let v=CloudVolume::new(150.,opt);let storm=CloudVolume::new(150.,WeatherOptions{weather:3,..opt});
  let mut min=1.;let mut max=0.;let mut changed=0;
  for i in 0..120{let x=822000.+i as f64*283.;let y=5_420_000.+i as f64*177.;
   let a=v.density(x,y,1700.);let b=v.density(x+2.*WORLD,y,1700.);
   assert!((a-b).abs()<0.0001,"wrapped weather field must be seamless");
   if (a-storm.density(x,y,1700.)).abs()>0.05{changed+=1;}
   min=f32::min(min,a);max=f32::max(max,a);
  }
  assert!(min<0.05 && max>0.3 && changed>30);
 }
 #[test]fn ray_atmosphere_actual_surface_height_clips_fog_and_cloud(){
  let rect=TileRect::new(14,8528,5972,1).unwrap();let camera=Camera::new(45,135).unwrap();
  let raw=[0.13,0.24,0.08];let xy=[826000.,5430000.];let scale=mercator_scale(xy[1]);
  let clear=RayAtmosphere::new(rect,camera,Lighting::Day,WeatherOptions::default()).unwrap();
  assert_eq!(clear.shade([xy[0],xy[1],0.],raw),raw);
  let fog=RayAtmosphere::new(rect,camera,Lighting::Day,WeatherOptions{weather:2,intensity:100,season:0,seed:42}).unwrap();
  let low=fog.shade([xy[0],xy[1],0.],raw);let high=fog.shade([xy[0],xy[1],2000.*scale],raw);
  assert!(low[0]>raw[0]+0.1);assert!((high[0]-raw[0]).abs()<1e-6);
  let (low_t,_)=fog.fog_integral([xy[0],xy[1],0.],scale);
  let (mid_t,_)=fog.fog_integral([xy[0],xy[1],900.*scale],scale);
  assert!(low_t<mid_t&&mid_t<1.);
  let cloud=RayAtmosphere::new(rect,camera,Lighting::Day,WeatherOptions{weather:1,intensity:100,season:0,seed:5}).unwrap();
  let vol=cloud.volume.as_ref().unwrap();
  let mut found=false;
  for i in 0..100{let x=xy[0]+i as f64*700.;
   let p=[x,xy[1],0.];let a=vol.march_surface(p,scale,cloud.ray,cloud.view_cos,cloud.phase,Lighting::Day,true);
   let top=vol.march_surface([x,xy[1],6000.*scale],scale,cloud.ray,cloud.view_cos,cloud.phase,Lighting::Day,true);
   assert_eq!(top.trans,1.);assert_eq!(top.ground,1.);assert_eq!(top.radiance,[0.;3]);
   if a.trans<0.70{assert!(a.radiance.iter().all(|c|*c>0.));found=true;break;}
  }
  assert!(found);
 }
 #[test]fn hit_ray_cache_is_world_aligned_and_solar_direction_changes_shadow(){
  let rect=TileRect::new(11,1066,746,1).unwrap();let sibling=TileRect::new(11,1067,746,1).unwrap().with_halo(32).unwrap();
  let camera=Camera::new(45,135).unwrap();let opt=WeatherOptions{weather:1,intensity:90,season:0,seed:5};
  let a=RayAtmosphere::new(rect,camera,Lighting::Day,opt).unwrap();
  let b=RayAtmosphere::new(sibling,camera,Lighting::Day,opt).unwrap();
  let dawn=RayAtmosphere::new(rect,camera,Lighting::Dawn,opt).unwrap();
  let sunset=RayAtmosphere::new(rect,camera,Lighting::Sunset,opt).unwrap();
  let mut changed=false;
  for i in 0..15{
   let point=[825000.+i as f64*1200.,5430000.,0.];
   let scale=mercator_scale(point[1]);
   let p=a.cloud_integral(point,scale);let q=b.cloud_integral(point,scale);
   assert_eq!(p.trans,q.trans);assert_eq!(p.radiance,q.radiance);assert_eq!(p.ground,q.ground);
   let h=400.*scale;
   let raised=[point[0]+a.ray[0]*h,point[1]+a.ray[1]*h,h];
   let r=a.cloud_integral(raised,mercator_scale(raised[1]));
   assert!((r.trans-p.trans).abs()<1e-5,"same view line below cloud must have same integrated opacity");
   let d=dawn.cloud_integral(point,scale);let e=sunset.cloud_integral(point,scale);
   if (d.ground-e.ground).abs()>0.05{changed=true;}
  }
  assert!(changed,"different sun directions must give different projected optical shadows");
 }
 #[test]fn full_optical_cache_eviction_preserves_deterministic_samples(){
  let rect=TileRect::new(11,1066,746,2).unwrap();let camera=Camera::new(0,135).unwrap();
  let opt=WeatherOptions{weather:1,intensity:85,season:0,seed:5};
  let a=RayAtmosphere::new(rect,camera,Lighting::Day,opt).unwrap();
  let b=RayAtmosphere::new(rect,camera,Lighting::Day,opt).unwrap();
  // Fill synthetic old keys outside the viewed region. A full request
  // cache must not disable memoization for every following ray.
  for i in 0..32768{
   a.view_cache.borrow_mut().insert((-1-i,-1,false),Atmospheric::default());
   a.sun_cache.borrow_mut().insert((-1-i,-1),1.);
  }
  let point=[826000.,5430000.,0.];let scale=mercator_scale(point[1]);
  let expected=b.cloud_integral(point,scale);let actual=a.cloud_integral(point,scale);
  assert_eq!(actual.trans,expected.trans);assert_eq!(actual.radiance,expected.radiance);
  assert_eq!(actual.ground,expected.ground);
  assert!(a.view_cache.borrow().len()<10&&a.sun_cache.borrow().len()<10);
 }
 #[test]fn true_geometry_visibility_modulates_fog_radiance_not_extinction(){
  let rect=TileRect::new(18,136480,95584,1).unwrap();let camera=Camera::new(45,135).unwrap();
  let opt=WeatherOptions{weather:2,intensity:95,season:0,seed:5};
  let a=RayAtmosphere::new(rect,camera,Lighting::Day,opt).unwrap();
  let point=[826000.,5430000.,0.];let scale=mercator_scale(point[1]);
  let raw=[0.1,0.15,0.09];
  let mut calls=0;
  let lit=a.shade_with_visibility(point,raw,&mut |p,d|{calls+=1;assert!(p[2]>0.);assert_eq!(d,a.sun);Ok(true)}).unwrap();
  assert!(calls>0);
  let b=RayAtmosphere::new(rect,camera,Lighting::Day,opt).unwrap();
  let shadow=b.shade_with_visibility(point,raw,&mut |_,_|Ok(false)).unwrap();
  assert!(lit[0]>shadow[0]+0.10);assert!(shadow[0]>0.);
  let unblocked=a.fog_integral_visible(point,scale,true,&mut |_,_|Ok(true)).unwrap();
  let blocked=b.fog_integral_visible(point,scale,true,&mut |_,_|Ok(false)).unwrap();
  assert_eq!(unblocked.0,blocked.0);
  assert!(blocked.1[0]>0. && blocked.1[0]<unblocked.1[0]);
  let clear=RayAtmosphere::new(rect,camera,Lighting::Day,WeatherOptions::default()).unwrap();
  assert_eq!(clear.shade_with_visibility(point,raw,&mut |_,_|panic!("clear ray geometry query")).unwrap(),raw);
  let c=RayAtmosphere::new(rect,camera,Lighting::Day,opt).unwrap();
  assert!(c.shade_with_visibility(point,raw,&mut |_,_|Err(Error("budget"))).is_err());
 }
 #[test]fn cloud_profiles_have_distinct_physical_height_and_extinction(){
  let opt=WeatherOptions{weather:1,intensity:85,season:0,seed:42};
  assert!(CloudType::from_name("bad").is_err());
  let low=CloudVolume::new_profile(100.,opt,CloudType::Stratus);
  let high=CloudVolume::new_profile(100.,opt,CloudType::Cirrus);
  assert!(low.top<high.base&&high.extinction<low.extinction);
  assert_eq!(low.density(822000.,5430000.,6000.),0.);
  assert_eq!(high.density(822000.,5430000.,600.),0.);
  let storm=CloudVolume::new_profile(100.,opt,CloudType::Cumulonimbus);
  assert!(storm.top>low.top&&storm.extinction>low.extinction);
  let rect=TileRect::new(11,1066,745,1).unwrap();let camera=Camera::new(0,135).unwrap();
  let mut outputs=Vec::new();
  for kind in [CloudType::Cumulus,CloudType::Stratus,CloudType::Cirrus,CloudType::Cumulonimbus]{
   let mut rgba=[140,155,130,255].repeat(256*256);
   apply_with_cloud_type(rect,camera,Lighting::Day,opt,kind,&mut rgba).unwrap();
   for prior in &outputs{assert_ne!(&rgba,prior);}
   outputs.push(rgba);
  }
  let raw=[0.1,0.15,0.09];
  let clear=RayAtmosphere::new_with_cloud_type(rect,camera,Lighting::Day,WeatherOptions::default(),CloudType::Cirrus).unwrap();
  assert_eq!(clear.shade([822000.,5430000.,0.],raw),raw);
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
 #[test]fn regional_warp_activation_sibling_seam_exact(){
  // z8 is the first raster zoom with a nonzero local cloud field.
  let z=8;let opt=WeatherOptions{weather:1,intensity:85,season:0,seed:3};
  let big_rect=TileRect::new(z,158,86,2).unwrap();
  let render=|rect:TileRect|{
   let mut src=[101,132,88,255].repeat(rect.size()*rect.size());
   apply_with_cloud_type(rect,Camera::new(0,0).unwrap(),Lighting::Bright,opt,CloudType::Cumulus,&mut src).unwrap();src
  };
  let big=render(big_rect);
  for dy in 0..2{for dx in 0..2{
   let child=render(TileRect::new(z,big_rect.x+dx,big_rect.y+dy,1).unwrap());
   for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;
    assert_eq!(&big[start..start+1024],&child[y*1024..(y+1)*1024]);
   }
  }}
 }
 #[test]fn regional_refinement_halo_seam_exact(){
  let z=10;let opt=WeatherOptions{weather:1,intensity:90,season:0,seed:5};
  let big=rendered(TileRect::new(z,532,358,2).unwrap().with_halo(32).unwrap(),opt);
  let small=rendered(TileRect::new(z,533,359,1).unwrap().with_halo(64).unwrap(),opt);
  for y in 0..256{let start=((y+288)*576+288)*4;let c=((y+64)*384+64)*4;assert_eq!(&big[start..start+1024],&small[c..c+1024]);}
 }
 #[test]fn low_zoom_cloud_field_is_nonuniform(){let r=TileRect::new(3,3,3,1).unwrap();let v=rendered(r,WeatherOptions{weather:1,intensity:100,season:0,seed:3});assert!(v.chunks_exact(4).any(|p|p!=&v[..4]));}
}
