//! Synthetic optical sensor response to rendered scene radiance, not imagery.
use super::oblique_raster::{Error,TileRect,metres_per_pixel};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Sensor { pub mode:u8,pub gsd_cm:u16,pub blur:u8,pub haze:u8,pub noise:u8,pub noise_kind:u8 }
impl Default for Sensor{fn default()->Self{Self{mode:0,gsd_cm:100,blur:2,haze:8,noise:3,noise_kind:1}}}
impl Sensor{
 pub fn validate(self)->Result<Self,Error>{if self.mode>3||!(10..=1000).contains(&self.gsd_cm)||self.blur>8||self.haze>60||self.noise>20||self.noise_kind>3{return Err(Error("sensor requires mode 0..3, GSD 10..1000 cm, blur 0..8 px, haze 0..60%, noise 0..20"))}Ok(self)}
 pub fn bytes(self)->[u8;7]{let [a,b]=self.gsd_cm.to_le_bytes();[self.mode,a,b,self.blur,self.haze,self.noise,self.noise_kind]}
 // Powers of two divide tile boundaries; no block ever straddles the halo.
 pub fn footprint(self,z:u8)->usize{let ratio=self.gsd_cm as f64/100./metres_per_pixel(z);2usize.pow(ratio.log2().round().clamp(if self.mode==3{2.}else{0.},5.) as u32)}
}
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
 let mut linear=vec![[0f32;4];n*n];for(i,p)in source.chunks_exact(4).enumerate(){
    let rgb=[p[0],p[1],p[2]].map(|v|decode[v as usize]);
    let rgb=if s.mode==2{[rgb[0]*0.2126+rgb[1]*0.7152+rgb[2]*0.0722;3]}else{rgb};let a=p[3] as f32/255.;linear[i]=[rgb[0]*a,rgb[1]*a,rgb[2]*a,a];
 }
 let mut tmp=vec![[0f32;4];n*n];
 for y in 0..n{for x in radius..n-radius{for c in 0..4{let i=y*n+x;let mut v=linear[i][c]*weights[0];for d in 1..=radius{v+=(linear[i-d][c]+linear[i+d][c])*weights[d]}tmp[i][c]=v;}}}
 let mut blurred=vec![[0f32;4];core*core];
 for y in 0..core{for x in 0..core{for c in 0..4{let i=(y+halo)*n+x+halo;let mut v=tmp[i][c]*weights[0];for d in 1..=radius{v+=(tmp[i-d*n][c]+tmp[i+d*n][c])*weights[d]}blurred[y*core+x][c]=v;}}}
 let g=s.footprint(rect.z);let mut out=vec![255u8;core*core*4];let [ox,oy]=[rect.x as i64*256,rect.y as i64*256];let haze=s.haze as f32/100.;
 for by in (0..core).step_by(g){for bx in (0..core).step_by(g){
  let mut mean=[0.;4];for y in by..by+g{for x in bx..bx+g{for c in 0..4{mean[c]+=blurred[y*core+x][c]}}}
  for c in 0..3{let v=if mean[3]>1e-8{mean[c]/mean[3]}else{0.};let v=v*(1.-haze)+[0.68,0.73,0.80][if s.mode==2{1}else{c}]*haze;
   let encoded=encode[(v.clamp(0.,1.)*4096.).round() as usize];
   let channel=if s.mode==2{0}else{c as u8};let gx=(ox+bx as i64)/g as i64;let gy=(oy+by as i64)/g as i64;
   let rand=random(gx,gy,rect.z,channel);
   let noise=match s.noise_kind{
    0=>0.,1=>(rand-0.5)*2.,2=>(rand+random(gx,gy,rect.z,channel+8)-1.)*(0.6+encoded.sqrt()),
    _=>(rand-0.5)*0.6+(random(gx,0,rect.z,channel)-0.5)*1.4
   };
   mean[c]=(encoded*255.+noise*s.noise as f32).round().clamp(0.,255.);
   if s.mode==3{mean[c]=(mean[c]/36.42857).round()*36.42857;}

  }
  for y in by..by+g{for x in bx..bx+g{let i=(y*core+x)*4;let a=source[((y+halo)*n+x+halo)*4+3];out[i+3]=a;for c in 0..3{out[i+c]=if a==0{0}else{mean[c] as u8}}}}
 }}
 Ok(out)
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn nodata_stays_transparent_with_psf(){
 let rect=TileRect::new(16,123,456,1).unwrap().with_halo(32).unwrap();
 let n=rect.size();let mut src=vec![0;n*n*4];for y in 0..n{for x in 0..n/2{let i=(y*n+x)*4;src[i..i+4].copy_from_slice(&[200,140,80,255]);}}
 let dst=apply(&src,rect,Sensor{mode:1,blur:8,..Default::default()}).unwrap();
 assert!(dst.chunks_exact(4).enumerate().all(|(i,p)|if i%256>=128{p==[0,0,0,0]}else{p[3]==255&&p[0]>160}));
 }
 #[test]fn seam_identical_and_gray(){
 let s=Sensor{mode:2,gsd_cm:1000,blur:8,..Default::default()};
 let make=|rect:TileRect|{let n=rect.size();let [ox,oy]=rect.origin();let mut src=vec![255;n*n*4];for y in 0..n{for x in 0..n{let i=(y*n+x)*4;src[i]=(ox+x as i64).rem_euclid(251) as u8;src[i+1]=(oy+y as i64).rem_euclid(243) as u8;src[i+2]=92}}apply(&src,rect,s).unwrap()};
 let big=make(TileRect::new(20,40,52,2).unwrap().with_halo(32).unwrap());
 for dy in 0..2{for dx in 0..2{let small=make(TileRect::new(20,40+dx,52+dy,1).unwrap().with_halo(32).unwrap());for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big[start..start+1024],&small[y*1024..(y+1)*1024])}assert!(small.chunks_exact(4).all(|p|p[0]==p[1]&&p[1]==p[2]));}}
 }
}
