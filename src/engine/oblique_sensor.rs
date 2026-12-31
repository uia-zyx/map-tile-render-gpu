//! Synthetic optical sensor response to rendered scene radiance, not imagery.
use super::oblique_raster::{Error,TileRect,metres_per_pixel};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Sensor { pub mode:u8,pub gsd_cm:u16,pub blur:u8,pub haze:u8,pub noise:u8,pub noise_kind:u8,pub motion:u8,pub motion_angle:u16,pub reference_lat_e6:i32,pub context_margin:u8,pub contrast:u16,pub exposure:i16,pub saturation:u16 }
impl Default for Sensor{fn default()->Self{Self{mode:0,gsd_cm:100,blur:2,haze:8,noise:3,noise_kind:1,motion:0,motion_angle:0,reference_lat_e6:0,context_margin:0,contrast:100,exposure:0,saturation:100}}}
impl Sensor{
 pub fn validate(self)->Result<Self,Error>{if self.mode>4||!(10..=1000).contains(&self.gsd_cm)||self.blur>8||self.haze>60||self.noise>20||self.noise_kind>3||self.motion>8||self.motion_angle>=360||self.reference_lat_e6.abs_diff(0)>85_051_129||self.context_margin>10||self.contrast>200||self.exposure.abs_diff(0)>100||self.saturation>200{return Err(Error("sensor requires mode 0..4, GSD 10..1000 cm, blur 0..8 px, haze 0..60%, noise 0..20, motion 0..8 px and motion angle 0..359, reference latitude within Mercator, contrast/saturation 0..200 and exposure -100..100"))}Ok(self)}
 pub fn bytes(self)->[u8;21]{let [a,b]=self.gsd_cm.to_le_bytes();let [c,d]=self.motion_angle.to_le_bytes();let [e,f,g,h]=self.reference_lat_e6.to_le_bytes();let [i,j]=self.contrast.to_le_bytes();let [k,l]=self.exposure.to_le_bytes();let [m,n]=self.saturation.to_le_bytes();[self.mode,a,b,self.blur,self.haze,self.noise,self.noise_kind,self.motion,c,d,e,f,g,h,self.context_margin,i,j,k,l,m,n]}
 fn ground_mpp(self,z:u8)->f64{metres_per_pixel(z)*(self.reference_lat_e6 as f64/1e6).to_radians().cos()}
 fn requested_step(self,z:u8)->f64{(self.gsd_cm as f64/100./self.ground_mpp(z)).max(if self.mode==3{4.}else{1.})}
 fn margin(self)->usize{self.blur as usize+self.motion as usize+1+self.context_margin as usize}
 // A bilinear footprint can reach 1.5 detector periods outside the core.
 fn reach(self)->f64{if self.mode==3{1.0}else{1.5}}
 pub fn required_halo(self,z:u8)->u8{if self.mode==0{return 0}if self.mode==4{return 32}let needed=(self.requested_step(z)*self.reach()).ceil() as usize+self.margin()+2;
   (needed.div_ceil(32)*32).clamp(32,128) as u8}
 pub fn sampling(self,z:u8,halo:u8)->Sampling{
  let nominal=self.gsd_cm as f64/100.;let projected=metres_per_pixel(z);let source=self.ground_mpp(z);
  let min_step=if self.mode==3{4.}else{1.};
  let asked=nominal/source;
  let max_step=((halo as usize).saturating_sub(self.margin()+2) as f64/self.reach()).max(min_step);
  let effective=asked.clamp(min_step,max_step);
  // Fixed-point 1/65536 pixel globally, even numerator so centers are exact.
  let step_q=((effective*Q as f64/2.).round() as i64*2).max(Q);
  let step=step_q as f64/Q as f64;
  let limited=if asked<min_step{if self.mode==3{"pixel-art-minimum"}else{"source-resolution"}}else if asked>max_step{"halo-budget"}else{"none"};
  Sampling{step_px:step,requested_ground_m:nominal,effective_ground_m:step*source,effective_projected_m:step*projected,source_ground_m:source,limited,step_q}
 }
 /// Nominal diagnostic at the automatically selected halo.
 pub fn footprint(self,z:u8)->f64{if self.mode==4{1.}else{self.sampling(z,self.required_halo(z)).step_px}}

}
const Q:i64=65_536;
#[derive(Clone,Copy,Debug)]pub struct Sampling{pub step_px:f64,pub requested_ground_m:f64,pub effective_ground_m:f64,pub effective_projected_m:f64,pub source_ground_m:f64,pub limited:&'static str,step_q:i64}
fn random(x:i64,y:i64,z:u8,c:u8)->f32{
 let mut h=(x as u64).wrapping_mul(0x9E3779B185EBCA87)^(y as u64).wrapping_mul(0xC2B2AE3D27D4EB4F)^(z as u64)<<48^(c as u64)<<32;
 h=(h^(h>>30)).wrapping_mul(0xBF58476D1CE4E5B9);h=(h^(h>>27)).wrapping_mul(0x94D049BB133111EB);((h^(h>>31))>>40) as f32/16777215.
}
/// Applies full Gaussian PSF on real scene overscan, then globally aligned
/// square sensor footprints, haze and stable detector noise. Returns core.
pub fn apply(source:&[u8],rect:TileRect,sensor:Sensor)->Result<Vec<u8>,Error>{
 let s=sensor.validate()?;let n=rect.size();let core=256*rect.span as usize;let halo=rect.halo as usize;
 if s.mode==0{return Ok(source.to_vec())}
 if halo<32||source.len()!=n*n*4{return Err(Error("sensor requires scene overscan"))}
 let radius=s.blur as usize;
 let sigma=(radius as f32/2.).max(0.5);
 let mut weights:Vec<_>=(0..=radius).map(|d|(-((d*d) as f32)/(2.*sigma*sigma)).exp()).collect();
 let sum=weights[0]+2.*weights.iter().skip(1).sum::<f32>();for w in &mut weights{*w/=sum}
 let decode:[f32;256]=std::array::from_fn(|i|{let v=i as f32/255.;if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)}});
 let encode:[f32;4097]=std::array::from_fn(|i|{let v=i as f32/4096.;if v<=0.0031308{12.92*v}else{1.055*v.powf(1./2.4)-0.055}});
 let exposure=2f32.powf(s.exposure as f32/100.);
 let contrast=s.contrast as f32/100.;let saturation=s.saturation as f32/100.;
 let tone=|mut rgb:[f32;3],mono:bool|->[f32;3]{
    if !mono&&s.saturation!=100{let lum=0.2126*rgb[0]+0.7152*rgb[1]+0.0722*rgb[2];rgb=rgb.map(|v|lum+(v-lum)*saturation);}
    // Linear display exposure and contrast around middle gray; not HDR
    // radiance capture. Defaults are the exact identity.
    if s.exposure!=0||s.contrast!=100{rgb=rgb.map(|v|((v*exposure-0.18)*contrast+0.18).clamp(0.,1.));}
    rgb
 };
 // Mode 4 is clean luminance conversion, independent of optics and GSD.
 if s.mode==4{let mut result=vec![0;core*core*4];for y in 0..core{for x in 0..core{let i=((y+halo)*n+x+halo)*4;let c=&source[i..i+4];let lum=0.2126*decode[c[0] as usize]+0.7152*decode[c[1] as usize]+0.0722*decode[c[2] as usize];let lum=tone([lum;3],true)[0];let v=(encode[(lum*4096.).round().clamp(0.,4096.) as usize]*255.).round() as u8;let j=(y*core+x)*4;let v=if c[3]>0{v}else{0};result[j..j+4].copy_from_slice(&[v,v,v,c[3]]);}}return Ok(result)}
 let mut linear=vec![[0f32;4];n*n];for(i,p)in source.chunks_exact(4).enumerate(){
    let rgb=[p[0],p[1],p[2]].map(|v|decode[v as usize]);
    let rgb=if s.mode==2{[rgb[0]*0.2126+rgb[1]*0.7152+rgb[2]*0.0722;3]}else{rgb};let a=p[3] as f32/255.;linear[i]=[rgb[0]*a,rgb[1]*a,rgb[2]*a,a];
 }
 // Symmetric directional exposure PSF, in continuous pixel coordinates.
 // All offsets/weights are independent of tile address. The real 32 px
 // halo covers ±8 px motion + ±8 px optical PSF; adjacent tiles agree.
 if s.motion>0 {
  let a=(s.motion_angle as f64).to_radians();
  let taps=(s.motion as i32*2+1) as f32;
  let offsets:Vec<_>=(-(s.motion as i32)..=s.motion as i32).map(|d|{
   let dx=d as f64*a.cos();let dy=d as f64*a.sin();
   let ix=dx.floor() as isize;let iy=dy.floor() as isize;
   (ix,iy,(dx-ix as f64) as f32,(dy-iy as f64) as f32)
  }).collect();
  let mut motion=vec![[0f32;4];n*n];
  for y in 0..n{for x in 0..n{
   let mut acc=[0.;4];for &(ix,iy,fx,fy) in &offsets{
    let lx=(x as isize+ix).clamp(0,n as isize-1) as usize;let ly=(y as isize+iy).clamp(0,n as isize-1) as usize;
    let rx=(x as isize+ix+1).clamp(0,n as isize-1) as usize;let ry=(y as isize+iy+1).clamp(0,n as isize-1) as usize;
    for c in 0..4{let top=linear[ly*n+lx][c]*(1.-fx)+linear[ly*n+rx][c]*fx;let bottom=linear[ry*n+lx][c]*(1.-fx)+linear[ry*n+rx][c]*fx;acc[c]+=top*(1.-fy)+bottom*fy;}
   }for v in &mut acc{*v/=taps}motion[y*n+x]=acc;
  }}linear=motion;
 }
 // The PSF is evaluated over the true halo. Detector cells never
 // sample its invalid edge because required_halo/sampling reserve the margin.
 // A zero-radius Gaussian is exactly [1]. Otherwise accumulate all four
 // channels together, preserving each channel's original tap order.
 let blurred=if radius==0{linear}else{
  let mut tmp=vec![[0f32;4];n*n];
  for (row,dst) in linear.chunks_exact(n).zip(tmp.chunks_exact_mut(n)){
   for x in radius..n-radius{
    let mut v=row[x].map(|c|c*weights[0]);
    for (d,&w) in weights.iter().enumerate().skip(1){let l=row[x-d];let r=row[x+d];for c in 0..4{v[c]+=(l[c]+r[c])*w;}}
    dst[x]=v;
   }
  }
  let mut blurred=vec![[0f32;4];n*n];
  for y in radius..n-radius{for x in radius..n-radius{
   let i=y*n+x;let mut v=tmp[i].map(|c|c*weights[0]);
   for (d,&w) in weights.iter().enumerate().skip(1){let l=tmp[i-d*n];let r=tmp[i+d*n];for c in 0..4{v[c]+=(l[c]+r[c])*w;}}
   blurred[i]=v;
  }}
  blurred
 };
 let sampling=s.sampling(rect.z,rect.halo);let step=sampling.step_q;
 if step as f64/Q as f64*s.reach()+s.margin() as f64>halo as f64{return Err(Error("sensor detector footprint exceeds rendered halo"))}
 let [ox,oy]=[rect.x as i64*256,rect.y as i64*256];let [sx,sy]=rect.origin();
 // For every core sample, determine the two global detector centers
 // bracketing it. Pixel art instead uses the containing detector cell.
 let axis=|p:i64|->(i64,f32){let q=p*Q+Q/2;if s.mode==3{(q.div_euclid(step),0.)}else{let q=q-step/2;(q.div_euclid(step),q.rem_euclid(step) as f32/step as f32)}};
 let xaxis:Vec<_>=(0..core).map(|x|axis(ox+x as i64)).collect();let yaxis:Vec<_>=(0..core).map(|y|axis(oy+y as i64)).collect();
 let kx=xaxis[0].0;let ky=yaxis[0].0;
 let cols=(xaxis[core-1].0-kx+if s.mode==3{1}else{2}) as usize;
 let rows=(yaxis[core-1].0-ky+if s.mode==3{1}else{2}) as usize;
 let mut detector=vec![[0f32;4];cols*rows];let haze=s.haze as f32/100.;
 // Exact area overlap of source pixel squares with fractional detector cells.
 // Every detector is processed in ascending global y/x order independent of
 // the request tile; no summed-area floating cancellation from different origins.
 for by in 0..rows{for bx in 0..cols{
  let dx=kx+bx as i64;let dy=ky+by as i64;
  let x0=dx*step;let x1=x0+step;let y0=dy*step;let y1=y0+step;
  let mut mean=[0f64;4];
  for gy in y0.div_euclid(Q)..=(y1-1).div_euclid(Q){
   let wy=(y1.min((gy+1)*Q)-y0.max(gy*Q)) as f64/Q as f64;
   for gx in x0.div_euclid(Q)..=(x1-1).div_euclid(Q){
    let wx=(x1.min((gx+1)*Q)-x0.max(gx*Q)) as f64/Q as f64;
    let lx=gx-sx;let ly=gy-sy;if lx<0||ly<0||lx>=n as i64||ly>=n as i64{return Err(Error("detector cell outside rendered overscan"))}
    let w=wx*wy;let p=blurred[ly as usize*n+lx as usize];for c in 0..4{mean[c]+=p[c] as f64*w;}
   }
  }
  let area=sampling.step_px*sampling.step_px;
  let alpha=(mean[3]/area).clamp(0.,1.) as f32;
  let mut cell=[0f32;4];cell[3]=alpha;
  let rgb=tone(std::array::from_fn(|c|{let v=if mean[3]>1e-8{(mean[c]/mean[3]) as f32}else{0.};v*(1.-haze)+[0.68,0.73,0.80][if s.mode==2{1}else{c}]*haze}),s.mode==2);
  for c in 0..3{
    let encoded=encode[(rgb[c].clamp(0.,1.)*4096.).round() as usize];
    let channel=if s.mode==2{0}else{c as u8};let rand=random(dx,dy,rect.z,channel);
    let noise=match s.noise_kind{0=>0.,1=>(rand-0.5)*2.,2=>(rand+random(dx,dy,rect.z,channel+8)-1.)*(0.6+encoded.sqrt()),_=>(rand-0.5)*0.6+(random(dx,0,rect.z,channel)-0.5)*1.4};
    let mut value=(encoded*255.+noise*s.noise as f32).round().clamp(0.,255.) as u8;
    if s.mode==3{value=((value as f32/36.42857).round()*36.42857).round() as u8;}
    // Reconstruct optical sample in linear premultiplied space, thus no
    // black/no-data fringe and no gamma-darker interpolation.
    cell[c]=decode[value as usize]*alpha;
  }
  detector[by*cols+bx]=cell;
 }}
 let mix=|a:[f32;4],b:[f32;4],t:f32|std::array::from_fn(|c|a[c]*(1.-t)+b[c]*t);
 let mut out=vec![0u8;core*core*4];
 for y in 0..core{for x in 0..core{
  let (dx,fx)=xaxis[x];let (dy,fy)=yaxis[y];let bx=(dx-kx) as usize;let by=(dy-ky) as usize;
  let cell=if s.mode==3{detector[by*cols+bx]}else{mix(mix(detector[by*cols+bx],detector[by*cols+bx+1],fx),mix(detector[(by+1)*cols+bx],detector[(by+1)*cols+bx+1],fx),fy)};
  let a=source[((y+halo)*n+x+halo)*4+3];let i=(y*core+x)*4;out[i+3]=a;
  if a>0&&cell[3]>1e-8{for c in 0..3{let v=(cell[c]/cell[3]).clamp(0.,1.);out[i+c]=(encode[(v*4096.).round() as usize]*255.).round() as u8;}}
 }}

 Ok(out)
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn zero_radius_unit_detector_preserves_rgb_and_coverage(){
  let rect=TileRect::new(18,123,456,1).unwrap().with_halo(32).unwrap();let n=rect.size();
  let source:Vec<u8>=(0..n*n).flat_map(|i|{let v=i as u8;[v,255-v,v.wrapping_mul(17),(i/n)as u8]}).collect();
  let sensor=Sensor{mode:1,gsd_cm:10,blur:0,haze:0,noise:0,motion:0,..Default::default()};
  assert_eq!(sensor.sampling(rect.z,rect.halo).step_px,1.);
  let dst=apply(&source,rect,sensor).unwrap();
  for y in 0..256{for x in 0..256{let i=((y+32)*n+x+32)*4;let j=(y*256+x)*4;
   if source[i+3]==0{assert_eq!(&dst[j..j+4],&[0,0,0,0]);}else{assert_eq!(&dst[j..j+4],&source[i..i+4]);}
  }}
 }
 #[test]fn nodata_stays_transparent_with_psf(){
 let rect=TileRect::new(16,123,456,1).unwrap().with_halo(32).unwrap();
 let n=rect.size();let mut src=vec![0;n*n*4];for y in 0..n{for x in 0..n/2{let i=(y*n+x)*4;src[i..i+4].copy_from_slice(&[200,140,80,255]);}}
 let dst=apply(&src,rect,Sensor{mode:1,blur:8,..Default::default()}).unwrap();
 assert!(dst.chunks_exact(4).enumerate().all(|(i,p)|if i%256>=128{p==[0,0,0,0]}else{p[3]==255&&p[0]>160}));
 }
 #[test]fn seam_identical_and_gray(){
 let s=Sensor{mode:2,gsd_cm:1000,blur:8,motion:5,motion_angle:37,..Default::default()};
 let make=|rect:TileRect|{let n=rect.size();let [ox,oy]=rect.origin();let mut src=vec![255;n*n*4];for y in 0..n{for x in 0..n{let i=(y*n+x)*4;src[i]=(ox+x as i64).rem_euclid(251) as u8;src[i+1]=(oy+y as i64).rem_euclid(243) as u8;src[i+2]=92}}apply(&src,rect,s).unwrap()};
 let big=make(TileRect::new(20,40,52,2).unwrap().with_halo(32).unwrap());
 for dy in 0..2{for dx in 0..2{let small=make(TileRect::new(20,40+dx,52+dy,1).unwrap().with_halo(32).unwrap());for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big[start..start+1024],&small[y*1024..(y+1)*1024])}assert!(small.chunks_exact(4).all(|p|p[0]==p[1]&&p[1]==p[2]));}}
 }
 #[test]fn pure_mono_ignores_sensor_noise_preserves_alpha(){
  let rect=TileRect::new(18,1,1,1).unwrap().with_halo(32).unwrap();
  let n=rect.size();let src=[140,40,230,127].repeat(n*n);
  let a=apply(&src,rect,Sensor{mode:4,motion:8,gsd_cm:1000,noise:20,..Default::default()}).unwrap();
  let b=apply(&src,rect,Sensor{mode:4,blur:0,haze:0,noise:0,..Default::default()}).unwrap();
  assert_eq!(a,b);assert!(a.chunks_exact(4).all(|p|p[0]==p[1]&&p[1]==p[2]&&p[3]==127));
 }
 #[test]fn motion_reduces_directional_detail(){
  let rect=TileRect::new(19,1,1,1).unwrap().with_halo(32).unwrap();let n=rect.size();
  let mut src=vec![255;n*n*4];for y in 0..n{for x in 0..n{let v=if (x/2)%2==0{0}else{255};let i=(y*n+x)*4;src[i..i+3].fill(v);}}
  let s=Sensor{mode:2,gsd_cm:10,blur:0,haze:0,noise:0,motion:5,..Default::default()};
  let horizontal=apply(&src,rect,s).unwrap();let vertical=apply(&src,rect,Sensor{motion_angle:90,..s}).unwrap();
  let edge=|a:&[u8]|->u64{a.chunks_exact(4).take(255).zip(a.chunks_exact(4).skip(1)).map(|(a,b)|a[0].abs_diff(b[0]) as u64).sum()};
  assert!(edge(&horizontal)*4<edge(&vertical));
 }

 #[test]fn ground_gsd_at_reference_latitude_and_explicit_limits(){
  let s=Sensor{mode:1,gsd_cm:70,reference_lat_e6:55_746_000,context_margin:10,motion:8,blur:8,..Default::default()};
  let halo=s.required_halo(22);assert!(matches!(halo,64|96|128));let p=s.sampling(22,halo);
  assert!((p.effective_ground_m-0.7).abs()<0.00001&&p.limited=="none");assert!(p.step_px>1.&&p.step_px.fract()>0.01);
  assert!((p.effective_projected_m*p.source_ground_m/metres_per_pixel(22)-0.7).abs()<0.00001);
  let too_coarse=Sensor{gsd_cm:1000,..s};let p=too_coarse.sampling(22,too_coarse.required_halo(22));assert_eq!(p.limited,"halo-budget");assert!(p.effective_ground_m<10.);
  let too_fine=Sensor{gsd_cm:10,..s};let p=too_fine.sampling(16,too_fine.required_halo(16));assert_eq!(p.limited,"source-resolution");assert_eq!(p.step_px,1.);
 }
 #[test]fn fractional_area_and_bilinear_not_pixel_blocks(){
  let s=Sensor{mode:1,gsd_cm:70,reference_lat_e6:55_746_000,blur:0,haze:0,noise:0,..Default::default()};
  let z=20;let halo=s.required_halo(z);let rect=TileRect::new(z,615003,311011,1).unwrap().with_halo(halo).unwrap();let [ox,oy]=rect.origin();let n=rect.size();
  let src:Vec<u8>=(0..n*n).flat_map(|i|{let x=ox+(i%n) as i64;let y=oy+(i/n) as i64;let v=if (x+y).rem_euclid(21)<10{0}else{255};[v,v,v,255]}).collect();
  let optical=apply(&src,rect,s).unwrap();let pixel=apply(&src,rect,Sensor{mode:3,..s}).unwrap();
  assert_ne!(optical,pixel);let levels=|img:&[u8]|img.chunks_exact(4).map(|p|p[0]).collect::<std::collections::BTreeSet<_>>().len();
  assert!(levels(&optical)>20&&levels(&pixel)<=8);
  let plan=s.sampling(z,halo);assert!((plan.effective_ground_m-0.7).abs()<0.00001);
 }
 #[test]fn fractional_70cm_high_zoom_seams_and_tone(){
  let s=Sensor{mode:2,gsd_cm:70,reference_lat_e6:55_746_000,blur:2,haze:4,noise:3,motion:4,motion_angle:22,contrast:125,exposure:15,saturation:0,context_margin:10,..Default::default()};
  let z=22;let halo=s.required_halo(z);assert!(halo>=64);
  let make=|rect:TileRect|{let n=rect.size();let [ox,oy]=rect.origin();let mut src=vec![255;n*n*4];for y in 0..n{for x in 0..n{let gx=ox+x as i64;let gy=oy+y as i64;let i=(y*n+x)*4;src[i]=gx.rem_euclid(251) as u8;src[i+1]=gy.rem_euclid(243) as u8;src[i+2]=92;if (gx+gy).rem_euclid(109)==0{src[i+3]=0;}}}apply(&src,rect,s).unwrap()};
  let x=2_536_010;let y=1_317_280;let big=make(TileRect::new(z,x,y,2).unwrap().with_halo(halo).unwrap());
  for dy in 0..2{for dx in 0..2{let small=make(TileRect::new(z,x+dx,y+dy,1).unwrap().with_halo(halo).unwrap());for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big[start..start+1024],&small[y*1024..(y+1)*1024])}assert!(small.chunks_exact(4).all(|p|p[0]==p[1]&&p[1]==p[2]));}}
 }
 #[test]fn tone_controls_are_bounded_and_mono_stays_gray(){
  let rect=TileRect::new(20,1,1,1).unwrap().with_halo(32).unwrap();let src=[140,40,230,127].repeat(rect.size()*rect.size());
  let s=Sensor{mode:4,..Default::default()};let base=apply(&src,rect,s).unwrap();
  let bright=apply(&src,rect,Sensor{exposure:100,contrast:130,saturation:0,..s}).unwrap();
  assert_ne!(base,bright);assert!(bright.chunks_exact(4).all(|p|p[0]==p[1]&&p[1]==p[2]&&p[3]==127));
  assert!(Sensor{contrast:201,..s}.validate().is_err());assert!(Sensor{exposure:-101,..s}.validate().is_err());
 }

}
