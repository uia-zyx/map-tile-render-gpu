//! Georeferenced raster albedo. Geographic XY is sampled on the original
//! surface, never on a previously rendered screen image.
use super::oblique_raster::{Error,WORLD,metres_per_pixel};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ImageryBlend { Normal, Multiply }
#[derive(Clone,Copy,Debug)]
pub struct ImageryWindow { pub bounds:[f64;4], pub size:u32 }
impl ImageryWindow {
    /// Globally aligned square pixel lattice shared across adjacent requests.
    /// Clamp at the valid Mercator world edge and coarsen only to bound work.
    pub fn new(bounds:[f64;4],z:u8)->Result<Self,Error>{
        if z>22||bounds.iter().any(|v|!v.is_finite())||bounds[0]>=bounds[2]||bounds[1]>=bounds[3]{
            return Err(Error("invalid imagery window"))
        }
        let b=bounds.map(|v|v.clamp(-WORLD,WORLD));
        if b[0]>=b[2]||b[1]>=b[3]{return Err(Error("imagery window outside world"))}
        let mut step=metres_per_pixel(z);
        while ((b[2]-b[0]).max(b[3]-b[1])/step).ceil()+4.>1024.{step*=2.;}
        let world=(2.*WORLD/step).round() as i64;
        let size=(((b[2]-b[0]).max(b[3]-b[1])/step).ceil() as i64+4).min(world).max(1);
        let snap=|v:f64|(((v+WORLD)/step).floor()as i64-1).clamp(0,world-size);
        let x=snap(b[0]);let y=snap(b[1]);
        Ok(Self{bounds:[-WORLD+x as f64*step,-WORLD+y as f64*step,-WORLD+(x+size)as f64*step,-WORLD+(y+size)as f64*step],size:size as u32})
    }
}
#[derive(Clone,Debug)]
pub struct ImageryGrid { pub window:ImageryWindow, rgba:Vec<u8>,pub opacity:u8,pub blend:ImageryBlend }
impl ImageryGrid {
    pub fn new(window:ImageryWindow,rgba:Vec<u8>,opacity:u8,blend:ImageryBlend)->Result<Self,Error>{
        if window.size==0||window.size>1024||rgba.len()!=window.size as usize*window.size as usize*4||opacity>100||window.bounds.iter().any(|v|!v.is_finite())||window.bounds[0]>=window.bounds[2]||window.bounds[1]>=window.bounds[3]{return Err(Error("invalid imagery grid"))}
        Ok(Self{window,rgba,opacity,blend})
    }
    pub fn rgba(&self)->&[u8]{&self.rgba}
    pub fn uv(&self,x:f64,y:f64)->[f32;2]{
        let [a,b,c,d]=self.window.bounds;
        [((x-a)/(c-a)) as f32,((d-y)/(d-b)) as f32]
    }
    /// Premultiplied-alpha bilinear interpolation expressed as straight RGBA.
    /// Transparent/no-data pixels never bleed black into valid pixels.
    pub fn sample(&self,x:f64,y:f64)->[f32;4]{
        let [a,b,c,d]=self.window.bounds;
        if x<a||x>c||y<b||y>d||!x.is_finite()||!y.is_finite(){return [0.;4]}
        let n=self.window.size as usize;
        let px=((x-a)/(c-a)*n as f64-0.5).clamp(0.,(n-1)as f64);
        let py=((d-y)/(d-b)*n as f64-0.5).clamp(0.,(n-1)as f64);
        let ix=px.floor()as usize;let iy=py.floor()as usize;let fx=(px-ix as f64)as f32;let fy=(py-iy as f64)as f32;
        let mut premul=[0.;3];let mut alpha=0.;
        for (u,v,w) in [(ix,iy,(1.-fx)*(1.-fy)),((ix+1).min(n-1),iy,fx*(1.-fy)),(ix,(iy+1).min(n-1),(1.-fx)*fy),((ix+1).min(n-1),(iy+1).min(n-1),fx*fy)]{
            let p=&self.rgba[(v*n+u)*4..][..4];let f=w*p[3]as f32/255.;alpha+=f;
            for k in 0..3{premul[k]+=f*p[k]as f32/255.}
        }
        if alpha<=1e-8{return [0.;4]}
        [premul[0]/alpha,premul[1]/alpha,premul[2]/alpha,alpha]
    }
    pub fn composite_sample(&self,base:[u8;3],s:[f32;4])->[u8;3]{
        let alpha=s[3]*f32::from(self.opacity)/100.;
        std::array::from_fn(|i|{let b=base[i]as f32/255.;let src=match self.blend{ImageryBlend::Normal=>s[i],ImageryBlend::Multiply=>b*s[i]};((b+(src-b)*alpha)*255.).round().clamp(0.,255.)as u8})
    }
    pub fn composite(&self,base:[u8;3],x:f64,y:f64)->[u8;3]{self.composite_sample(base,self.sample(x,y))}
    /// Baked opaque albedo over the exact existing layer paint, for standard
    /// glTF baseColorTexture support (including multiply and source NoData).
    pub fn baked_rgb(&self,base:[u8;3])->Vec<u8>{
        let mut out=Vec::with_capacity(self.rgba.len()/4*3);
        for p in self.rgba.chunks_exact(4){out.extend(self.composite_sample(base,[p[0]as f32/255.,p[1]as f32/255.,p[2]as f32/255.,p[3]as f32/255.]));}
        out
    }
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn mask_and_blend(){
   let w=ImageryWindow{bounds:[0.,0.,2.,2.],size:2};
   let pixels=vec![200,80,40,255,0,0,0,0,200,80,40,255,0,0,0,0];
   let a=ImageryGrid::new(w,pixels.clone(),100,ImageryBlend::Normal).unwrap();
   assert_eq!(a.composite([10;3],0.5,1.5),[200,80,40]);
   assert_eq!(a.composite([10;3],1.5,1.5),[10;3]);
   assert_eq!(a.composite([10;3],1.,1.5),[105,45,25]);
   assert_eq!(a.composite([10;3],10.,1.),[10;3]);
   let b=ImageryGrid::new(w,pixels,50,ImageryBlend::Multiply).unwrap();
   assert_eq!(b.composite([100;3],0.5,1.5),[89,66,58]);
 }
 #[test]fn global_lattice_and_crs_limits(){
   let m=metres_per_pixel(16);let a=ImageryWindow::new([-1000.,-1000.,1000.,1000.],16).unwrap();let b=ImageryWindow::new([0.,-1000.,2000.,1000.],16).unwrap();
   let step=(a.bounds[2]-a.bounds[0])/a.size as f64;let step_b=(b.bounds[2]-b.bounds[0])/b.size as f64;
   assert!((step-step_b).abs()<1e-8);assert!((((b.bounds[0]-a.bounds[0])/step).round()-(b.bounds[0]-a.bounds[0])/step).abs()<1e-6);assert!(step>=m-1e-8);
   let edge=ImageryWindow::new([-WORLD-100.,-WORLD-100.,WORLD+100.,WORLD+100.],0).unwrap();
   assert_eq!(edge.bounds,[-WORLD,-WORLD,WORLD,WORLD]);
 }
}
