//! Independent CPU reference for a 3D, north-up, ground-registered PNG renderer.
//! No 2D vertices, painter's-order facade overlays, or already-rendered PNGs.
//! The same global camera is sampled at integer XYZ pixel centres.

use std::fmt;
pub const WORLD: f64 = 20_037_508.342789244;
pub const MAX_TRIANGLES: usize = 180_000;
const MAX_SAMPLE_WORK: u64 = 40_000_000;
const SUN: [f64; 3] = [-0.48, -0.37, 0.794]; // east/north/up, directional, fixed world coordinates
pub const MAX_HEIGHT_M: f64 = 300.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Degrees away from nadir. 0 is overhead, 90 is horizontal.
    pub tilt: u8,
    /// Camera's horizontal position clockwise from north. Map itself stays north-up.
    pub azimuth: u16,
}
impl Default for Camera { fn default() -> Self { Self { tilt: 45, azimuth: 135 } } }
impl Camera {
    pub fn new(tilt:u8, azimuth:u16)->Result<Self, Error> {
        if !matches!(tilt,0|30|45|60)||azimuth>=360||azimuth%45!=0{return Err(Error("unsupported 3D camera (tilt 0/30/45/60 and azimuth 0..315 step 45)"));}
        Ok(Self{tilt,azimuth})
    }
    fn basis(self)->([f64;2],f64,f64,f64){
        let t=(self.tilt as f64).to_radians();let a=(self.azimuth as f64).to_radians();
        ([a.sin(),a.cos()],t.tan(),t.sin(),t.cos())
    }
    /// Conservative required geographic buffer for full geometry. Height and
    /// shadow displacement are both bounded; do not generate walls from clipped fragments.
    pub fn query_pad_px(self, z:u8, max_height_projected:f64)->f64 {
        let displacement=max_height_projected*(self.basis().1 + SUN[0].hypot(SUN[1])/SUN[2]);
        displacement/metres_per_pixel(z)+128.
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileRect { pub z:u8, pub x:u32, pub y:u32, pub span:u8, pub halo:u8 }
impl TileRect {
    pub fn new(z:u8,x:u32,y:u32,span:u8)->Result<Self,Error>{
        if z>22||!matches!(span,1|2|4){return Err(Error("invalid 3D tile zoom/span"));}
        let n=1u32<<z;let s=span as u32;
        if x.checked_add(s).is_none_or(|v|v>n)||y.checked_add(s).is_none_or(|v|v>n){return Err(Error("invalid 3D tile coordinates"));}
        Ok(Self{z,x,y,span,halo:0})
    }
    pub fn with_halo(mut self,halo:u8)->Result<Self,Error>{if !matches!(halo,0|32){return Err(Error("invalid 3D halo"))} self.halo=halo;Ok(self)}
    pub fn size(self)->usize{256*self.span as usize+2*self.halo as usize}
    pub fn origin(self)->[i64;2]{[self.x as i64*256-self.halo as i64,self.y as i64*256-self.halo as i64]}
}
pub fn metres_per_pixel(z:u8)->f64{2.*WORLD/(256.*(1u64<<z) as f64)}
pub fn mercator_height(height_real_m:f64, northing:f64)->f64 {
    height_real_m * (northing / 6_378_137.).cosh()
}
#[derive(Clone,Copy,Debug)]
pub struct Error(pub &'static str);
impl fmt::Display for Error{fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str(self.0)}}
impl std::error::Error for Error{}

/// x/y = EPSG:3857 meters, z = local real-world elevation converted to
/// Mercator scale (both input and result use coherent units). Ground is z=0
/// unless an explicit terrain mesh is supplied. No synthetic measured heights.
pub type Point3=[f64;3];
#[derive(Clone, Copy, Debug)]
pub struct Triangle {
    pub vertices:[Point3;3],pub color:[u8;3],pub order:u32,pub lit:bool,
    /// Shadow geometry is ground-plane, evaluated only against visible ground.
    pub shadow:bool,
}
#[derive(Default)]
pub struct Mesh { triangles:Vec<Triangle>, dem_surface:bool }
impl Mesh {
    pub fn triangles(&self)->&[Triangle]{&self.triangles}
    pub fn dem_surface(&self)->bool{self.dem_surface}
    pub fn set_dem_surface(&mut self,v:bool){self.dem_surface=v}
    pub(super) fn truncate(&mut self,start:usize){self.triangles.truncate(start)}
    pub(super) fn take_tail(&mut self,start:usize)->Vec<Triangle>{self.triangles.split_off(start)}
    pub(super) fn translate_nonshadow_from(&mut self,start:usize,dz:f64)->Result<(),Error>{
        let tail=self.take_tail(start);for mut t in tail.into_iter().filter(|t|!t.shadow){for p in &mut t.vertices{p[2]+=dz}self.add(t)?}Ok(())
    }
    pub fn add(&mut self, t:Triangle)->Result<(),Error>{
        if self.triangles.len()>=MAX_TRIANGLES{return Err(Error("3D triangle budget exceeded; zoom in"));}
        if t.vertices.iter().flatten().any(|v|!v.is_finite()||v.abs()>WORLD*2.) {return Err(Error("invalid mesh coordinates"));}
        self.triangles.push(t);Ok(())
    }
    pub fn triangle(&mut self, v:[Point3;3], color:[u8;3], order:u32,lit:bool)->Result<(),Error>{self.add(Triangle{vertices:v,color,order,lit,shadow:false})}
    pub fn quad(&mut self, a:Point3,b:Point3,c:Point3,d:Point3,color:[u8;3],order:u32,lit:bool)->Result<(),Error>{
        self.triangle([a,b,c],color,order,lit)?;self.triangle([a,c,d],color,order,lit)
    }
    fn shadow_triangle(&mut self,v:[Point3;3])->Result<(),Error>{self.add(Triangle{vertices:v,color:[0;3],order:0,lit:false,shadow:true})}
    /// Directional cast shadows on a flat ground. Roof triangulation is from
    /// the actual polygon (including holes); vertical edges make the swept silhouette.
    pub fn prism(&mut self, roof:&[[f64;2]], rings:&[Vec<[f64;2]>],
        height:f64, color:[u8;3],order:u32)->Result<(),Error>{
        if roof.len()%3!=0||!height.is_finite()||height<=0.||height>4000.{return Err(Error("invalid 3D building height/triangulation"));}
        let top=|p:[f64;2]|[p[0],p[1],height];let base=|p:[f64;2]|[p[0],p[1],0.];
        let shifted=|p:[f64;2]|[p[0]-SUN[0]*height/SUN[2],p[1]-SUN[1]*height/SUN[2],0.];
        for face in roof.chunks_exact(3){
            // Triangulator winding may vary, but roof normals always point up.
            let mut v=[top(face[0]),top(face[1]),top(face[2])];if normal(v)[2]<0.{v.swap(1,2);}
            self.triangle(v,color,order,true)?;
            self.shadow_triangle([shifted(face[0]),shifted(face[1]),shifted(face[2])])?;
        }
        let wall=color.map(|v|((v as f64)*0.84).round() as u8);
        for (ring_idx,ring) in rings.iter().enumerate(){
            if ring.len()<3{continue}
            let anchor=ring[0];
            let mut area=0.;for i in 0..ring.len(){let a=ring[i];let b=ring[(i+1)%ring.len()];area+=(a[0]-anchor[0])*(b[1]-anchor[1])-(b[0]-anchor[0])*(a[1]-anchor[1]);}
            for i in 0..ring.len(){let mut a=ring[i];let mut b=ring[(i+1)%ring.len()];if a==b{continue}
                // For CCW external outlines and CW holes, normal faces out of solid.
                if (area<0.) != (ring_idx>0){std::mem::swap(&mut a,&mut b)}
                self.quad(base(a),base(b),top(b),top(a),wall,order,true)?;
                self.shadow_triangle([base(a),base(b),shifted(b)])?;
                self.shadow_triangle([base(a),shifted(b),shifted(a)])?;
            }
        }
        Ok(())
    }
    /// Flat road strip. Width in projected metres; complete source lines are
    /// consumed, not the pixels of the existing 2D renderer.
    pub fn road(&mut self, points:&[[f64;2]],width:f64,color:[u8;3],order:u32)->Result<(),Error>{
        if !width.is_finite()||width<=0.{return Ok(())}
        if self.dem_surface(){
            // Continuous bounded miter strip before clipping to DEM facets.
            // Avoid8 round-joint triangles for every source segment: the
            // separately draped strip keeps bends joined with two triangles.
            let mut line=points.to_vec();line.dedup_by(|a,b|*a==*b);
            if line.len()<2{return Ok(())}
            let radius=width*0.5;
            let normals:Vec<_>=line.windows(2).map(|p|{
                let d=[p[1][0]-p[0][0],p[1][1]-p[0][1]];
                let len=d[0].hypot(d[1]);[-d[1]/len,d[0]/len]
            }).collect();
            let edges:Vec<_>=line.iter().enumerate().map(|(i,p)|{
                let n=if i==0{normals[0]}else if i==line.len()-1{normals[i-1]}else{
                    let a=normals[i-1];let b=normals[i];let sum=[a[0]+b[0],a[1]+b[1]];
                    let len=sum[0].hypot(sum[1]);
                    if len<1e-8{b}else{
                        let m=[sum[0]/len,sum[1]/len];let f=(1./(m[0]*b[0]+m[1]*b[1]).max(0.5)).min(2.);
                        [m[0]*f,m[1]*f]
                    }
                };
                [[p[0]+radius*n[0],p[1]+radius*n[1],0.],[p[0]-radius*n[0],p[1]-radius*n[1],0.]]
            }).collect();
            for p in edges.windows(2){self.quad(p[0][0],p[1][0],p[1][1],p[0][1],color,order,false)?;}
            return Ok(())
        }
        for p in points.windows(2){let a=p[0];let b=p[1];let d=[b[0]-a[0],b[1]-a[1]];let l=d[0].hypot(d[1]);if l==0.{continue}
            let n=[-d[1]*width*0.5/l,d[0]*width*0.5/l];
            self.quad([a[0]+n[0],a[1]+n[1],0.],[b[0]+n[0],b[1]+n[1],0.],[b[0]-n[0],b[1]-n[1],0.],[a[0]-n[0],a[1]-n[1],0.],color,order,false)?;
            // A bounded 8-gon joint prevents open cracks at bends.
            let r=width*0.5;for k in 0..8{let p1=k as f64*std::f64::consts::TAU/8.;let p2=(k+1) as f64*std::f64::consts::TAU/8.;
                self.triangle([[a[0],a[1],0.],[a[0]+r*p1.cos(),a[1]+r*p1.sin(),0.],[a[0]+r*p2.cos(),a[1]+r*p2.sin(),0.]],color,order,false)?;
            }
        }
        Ok(())
    }
    /// Explicit DEM samples (row-major south to north), converted to projected
    /// elevations by the caller. Missing data must be handled before this API.
    /// A physical terrain mesh is supported by the raster engine; attaching
    /// objects to DEM elevations and server GDAL sampling are future adapters.
    pub fn terrain_grid(&mut self, origin:[f64;2],step:[f64;2],width:usize,height:usize,elevations:&[f64],color:[u8;3],order:u32)->Result<(),Error>{
        if width<2||height<2||width.checked_mul(height)!=Some(elevations.len())||width>256||height>256||step.iter().any(|v|!v.is_finite()||*v<=0.){return Err(Error("invalid terrain grid"));}
        let p=|x:usize,y:usize|[origin[0]+x as f64*step[0],origin[1]+y as f64*step[1],elevations[y*width+x]];
        for y in 0..height-1{for x in 0..width-1{self.quad(p(x,y),p(x+1,y),p(x+1,y+1),p(x,y+1),color,order,true)?;}}
        Ok(())
    }
    /// Bounded local OBJ mesh adapter: vertices in metres, triangulated faces
    /// only, optional v/vt/vn references. No material files, textures or URLs.
    /// The caller controls placement and scale; no HTTP-supplied path is accepted.
    pub fn obj(&mut self, text:&str,origin:Point3,scale:f64,color:[u8;3],order:u32)->Result<(),Error>{
        if text.len()>2*1024*1024||!scale.is_finite()||scale<=0.||scale>1000.{return Err(Error("invalid/oversized model"));}
        let mut vertices:Vec<Point3>=Vec::new();
        for line in text.lines(){let mut words=line.split('#').next().unwrap_or("").split_whitespace();match words.next(){
            Some("v")=>{let mut p=[0.;3];for i in 0..3{p[i]=words.next().and_then(|v|v.parse::<f64>().ok()).filter(|v|v.is_finite()).ok_or(Error("invalid OBJ vertex"))?*scale+origin[i];}
                if words.next().is_some()||vertices.len()>=50_000{return Err(Error("OBJ vertex budget/format"));}vertices.push(p);},
            Some("f")=>{let mut indices=[0;3];for i in &mut indices{*i=words.next().and_then(|v|v.split('/').next()).and_then(|v|v.parse::<usize>().ok()).filter(|v|*v>0&&*v<=vertices.len()).ok_or(Error("invalid OBJ triangle reference"))?-1;}
                if words.next().is_some(){return Err(Error("OBJ faces must be triangulated"));}self.triangle(indices.map(|i|vertices[i]),color,order,true)?;},
            Some("vn"|"vt"|"o"|"g"|"s"|"usemtl"|"mtllib")|None=>{},_=>return Err(Error("unsupported OBJ statement")),
        }}Ok(())
    }
}
fn normal(v:[Point3;3])->Point3{let a=[v[1][0]-v[0][0],v[1][1]-v[0][1],v[1][2]-v[0][2]];let b=[v[2][0]-v[0][0],v[2][1]-v[0][1],v[2][2]-v[0][2]];
    [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn daylight_shade(t:&Triangle)->[u8;3]{if !t.lit{return t.color}let n=normal(t.vertices);let l=n[0].hypot(n[1]).hypot(n[2]);if l==0.{return t.color}let diffuse=((n[0]*SUN[0]+n[1]*SUN[1]+n[2]*SUN[2])/l).clamp(0.,1.);let factor=0.57+0.48*diffuse;t.color.map(|v|(v as f64*factor).round().clamp(0.,255.) as u8)}
#[derive(Clone,Copy)]
struct Screen { px:[f64;2], depth:f64 }
/// Orthographic camera followed by inverse ground foreshortening. This keeps
/// z=0 ground coordinates EXACTLY registered to existing EPSG:3857 XYZ.
/// It is not a perspective screenshot, nor standard camera pitch in MapLibre.
fn project(p:Point3,z:u8,camera:Camera)->Screen{
    let (u,tan,sin,cos)=camera.basis();let x=p[0]-u[0]*p[2]*tan;let y=p[1]-u[1]*p[2]*tan;let m=metres_per_pixel(z);
    Screen{px:[(x+WORLD)/m,(WORLD-y)/m],depth:(u[0]*p[0]+u[1]*p[1])*sin+p[2]*cos}
}
fn edge(a:[f64;2],b:[f64;2],p:[f64;2])->f64{(b[0]-a[0])*(p[1]-a[1])-(b[1]-a[1])*(p[0]-a[0])}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Lighting { #[default] Day, Night }
fn shade(t:&Triangle,light:Lighting)->[u8;3]{let color=daylight_shade(t);match light{Lighting::Day=>color,Lighting::Night=>[
    (color[0] as f64*0.34).round() as u8,(color[1] as f64*0.43).round() as u8,(color[2] as f64*0.57+9.).round().min(255.) as u8]
}}
#[derive(Debug)]
pub struct Rendered { pub rgba:Vec<u8>,pub size:usize,pub triangles:usize,pub tested_samples:u64 }
/// Bounded depth-buffer rasterization. Pixels are globally indexed before
/// evaluating edges/depth, so separately requested siblings render the same
/// samples as a 2x2/4x4 metatile crop when source meshes are identical.
pub fn render(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3])->Result<Rendered,Error>{render_with_light(mesh,rect,camera,background,Lighting::Day)}
pub fn render_with_light(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],lighting:Lighting)->Result<Rendered,Error>{
    Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;
    let background=shade(&Triangle{vertices:[[0.;3];3],color:background,order:0,lit:false,shadow:false},lighting);
    let size=rect.size();let count=size*size;let mut rgba=vec![0;count*4];let mut depths=vec![f64::NEG_INFINITY;count];let mut orders=vec![0u32;count];let mut shadowed=vec![false;count];
    let [ox,oy]=rect.origin();
    if !mesh.dem_surface(){for i in 0..count{rgba[4*i..4*i+3].copy_from_slice(&background);rgba[i*4+3]=255;}}
    // Ground depth also covers empty background, allowing shadows onto it.
    let (u,_,sin,_)=camera.basis();let m=metres_per_pixel(rect.z);
    if !mesh.dem_surface(){for y in 0..size{for x in 0..size{let gx=(ox+x as i64) as f64+0.5;let gy=(oy+y as i64) as f64+0.5;depths[y*size+x]=(u[0]*(gx*m-WORLD)+u[1]*(WORLD-gy*m))*sin;}}}
    let mut work=0u64;
    for shadows in [false,true] {if shadows&&lighting==Lighting::Night{continue}for t in mesh.triangles.iter().filter(|t|t.shadow==shadows){
        let v=t.vertices.map(|p|project(p,rect.z,camera));let a=v[0].px;let b=v[1].px;let c=v[2].px;let area=edge(a,b,c);
        if area.abs()<1e-10{continue}
        let minx=((a[0].min(b[0]).min(c[0])-0.5).ceil() as i64).max(ox);let maxx=((a[0].max(b[0]).max(c[0])-0.5).floor() as i64).min(ox+size as i64-1);
        let miny=((a[1].min(b[1]).min(c[1])-0.5).ceil() as i64).max(oy);let maxy=((a[1].max(b[1]).max(c[1])-0.5).floor() as i64).min(oy+size as i64-1);
        if minx>maxx||miny>maxy{continue}work=work.saturating_add(((maxx-minx+1)*(maxy-miny+1)) as u64);if work>MAX_SAMPLE_WORK{return Err(Error("3D raster work budget exceeded; zoom in"))}
        let color=shade(t,lighting);
        for gy in miny..=maxy{for gx in minx..=maxx{
            let p=[gx as f64+0.5,gy as f64+0.5];let w0=edge(b,c,p)/area;let w1=edge(c,a,p)/area;let w2=edge(a,b,p)/area;
            if w0< -1e-12||w1< -1e-12||w2< -1e-12{continue}
            let d=w0*v[0].depth+w1*v[1].depth+w2*v[2].depth;let i=((gy-oy) as usize)*size+((gx-ox) as usize);
            let old=depths[i];let equal=(d-old).abs()<0.00001;
            if shadows {if equal&&!shadowed[i]{shadowed[i]=true;for j in 0..3{rgba[4*i+j]=(rgba[4*i+j] as u16*69/100) as u8;}}}
            else if (!equal&&d>old)||(equal&&(t.order>orders[i]||(t.order==orders[i]&&color>rgba[4*i..4*i+3].try_into().unwrap_or([0;3])))){
                depths[i]=d;orders[i]=t.order;rgba[4*i..4*i+3].copy_from_slice(&color);rgba[4*i+3]=255;
            }
        }}
    }}
    Ok(Rendered{rgba,size,triangles:mesh.triangles.len(),tested_samples:work})
}

#[cfg(test)]
mod tests {
 use super::*;
 fn test_mesh()->Mesh{let mut m=Mesh::default();let ring=vec![[-120.,-60.],[120.,-60.],[120.,60.],[-120.,60.]];let roof=[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]];m.prism(&roof,&[ring],95.,[198,150,106],5).unwrap();m.road(&[[-170.,-110.],[180.,-110.]],16.,[92,93,91],3).unwrap();m}
 #[test]fn sibling_and_metatile_pixels_are_identical(){let m=test_mesh();let c=Camera::default();let z=18;let a=1u32<<(z-1);let rect=TileRect::new(z,a-1,a-1,2).unwrap();let big=render(&m,rect,c,[227,229,206]).unwrap();
  for dy in 0..2{for dx in 0..2{let small=render(&m,TileRect::new(z,a-1+dx,a-1+dy,1).unwrap(),c,[227,229,206]).unwrap();for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big.rgba[start..start+1024],&small.rgba[y*1024..(y+1)*1024]);}}}
 }
 #[test]fn height_camera_and_depth_change_pixels(){let m=test_mesh();let a=1<<17;let rect=TileRect::new(18,a-1,a-1,2).unwrap();let top=render(&m,rect,Camera::new(0,135).unwrap(),[227,229,206]).unwrap();let tilt=render(&m,rect,Camera::default(),[227,229,206]).unwrap();assert_ne!(top.rgba,tilt.rgba);assert_ne!(tilt.rgba,render_with_light(&m,rect,Camera::default(),[227,229,206],Lighting::Night).unwrap().rgba);assert!(tilt.triangles>10);
  let mut mesh=Mesh::default();let x=[[-30.,-30.,40.],[30.,-30.,40.],[0.,30.,40.]];mesh.triangle(x,[255,0,0],1,false).unwrap();mesh.triangle(x.map(|mut p|{p[2]=0.;p}),[0,255,0],2,false).unwrap();let r=render(&mesh,rect,Camera::new(0,0).unwrap(),[0;3]).unwrap();assert_eq!(&r.rgba[(256*512+256)*4..(256*512+256)*4+3],&[255,0,0]);
 }
 #[test]fn explicit_meshes_and_bounds(){let mut m=Mesh::default();m.terrain_grid([0.,0.],[10.,10.],2,2,&[0.,5.,8.,12.],[130,160,91],1).unwrap();m.obj("v 0 0 0\nv 5 0 0\nv 0 5 3\nf 1 2 3\n",[0.,0.,0.],1.,[200,140,110],2).unwrap();assert_eq!(m.triangles().len(),3);assert!(Camera::new(90,0).is_err());assert!(TileRect::new(23,0,0,1).is_err());assert!(m.obj("v 0 0 0\nf 1 2 3",[0.;3],1.,[0;3],1).is_err());}
}
