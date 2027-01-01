//! Experimental deterministic CPU ray tracer for the same ground-registered
//! orthographic XYZ projection. BVH ray/triangle intersections for primary
//! visibility and secondary sun shadows. Not hardware RT, path tracing, or
//! the native GPU PBR shader pipeline. No synthetic height or NoData fill.
use super::oblique_raster::{Mesh,Point3,Camera,TileRect,Lighting,Rendered,Error,WORLD,metres_per_pixel};
const SUN:Point3=[-0.48,-0.37,0.794];
const MAX_WORK:u64=160_000_000;
const EPS:f64=0.00001;
const LEAF:usize=8;
type V=Point3;
fn add(a:V,b:V)->V{std::array::from_fn(|i|a[i]+b[i])}
fn sub(a:V,b:V)->V{std::array::from_fn(|i|a[i]-b[i])}
fn mul(a:V,b:f64)->V{a.map(|x|x*b)}
fn dot(a:V,b:V)->f64{(0..3).map(|i|a[i]*b[i]).sum()}
fn cross(a:V,b:V)->V{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn unit(a:V)->V{mul(a,1./dot(a,a).sqrt().max(1e-20))}
#[derive(Clone,Copy)]struct Ray{origin:V,dir:V}
impl Ray{fn at(self,t:f64)->V{add(self.origin,mul(self.dir,t))}}
#[derive(Clone,Copy)]struct Bounds{lo:V,hi:V}
impl Bounds{
 fn empty()->Self{Self{lo:[f64::INFINITY;3],hi:[f64::NEG_INFINITY;3]}}
 fn add(self,p:V)->Self{Self{lo:std::array::from_fn(|i|self.lo[i].min(p[i])),hi:std::array::from_fn(|i|self.hi[i].max(p[i]))}}
 fn merge(self,b:Self)->Self{self.add(b.lo).add(b.hi)}
 // Slab interval starts at the positive ray epsilon and is clipped to
 // current maximum distance. Precomputed reciprocal avoids three divisions
 // per visited node, including shadow rays. Parallel axes retain exact
 // conservative bounds checks and never multiply infinity by zero.
 fn entry(self,ray:Ray,inv:V,mut lo:f64,mut hi:f64)->Option<f64>{
  for i in 0..3{
   if inv[i]==0.{if ray.origin[i]<self.lo[i]-EPS||ray.origin[i]>self.hi[i]+EPS{return None}}
   else{let a=(self.lo[i]-ray.origin[i]-EPS)*inv[i];let b=(self.hi[i]-ray.origin[i]+EPS)*inv[i];lo=lo.max(a.min(b));hi=hi.min(a.max(b));if lo>hi{return None}}
  }Some(lo)
 }
}
#[derive(Clone,Copy)]struct BuildFace{index:usize,bounds:Bounds,center:V,normal:V,leaf_mip:usize,uv_footprint:f64}
// Traversal leaves are contiguous. Bounds and centroids are construction-only;
// store exact precomputed edge vectors instead of reloading source triangles
// and subtracting the same endpoints for every ray.
#[derive(Clone,Copy)]struct Face{index:usize,v0:V,e1:V,e2:V}
#[derive(Clone,Copy)]struct FaceMeta{normal:V,leaf_mip:usize,uv_footprint:f64}
// A compact 64-byte node: nonzero len denotes a leaf, otherwise children.
// Total node count is bounded by 2*MAX_TRIANGLES, well below u32::MAX.
#[derive(Clone,Copy)]struct Node{bounds:Bounds,left:u32,right:u32,start:u32,len:u32}
struct Bvh<'a>{mesh:&'a Mesh,faces:Vec<Face>,meta:Vec<FaceMeta>,nodes:Vec<Node>}
#[derive(Clone,Copy,Debug)]struct Hit{index:usize,t:f64,w:[f64;3],normal:V,leaf_mip:usize,uv_footprint:f64}
fn intersection(ray:Ray,f:&Face)->Option<(f64,[f64;3])>{
 let p=cross(ray.dir,f.e2);let det=dot(f.e1,p);
 if det.abs()<1e-12{return None}
 let inv=det.recip();let s=sub(ray.origin,f.v0);let u=dot(s,p)*inv;
 let q=cross(s,f.e1);let w=dot(ray.dir,q)*inv;let t=dot(f.e2,q)*inv;
 (u>=-1e-10&&w>=-1e-10&&u+w<=1.+1e-10&&t>=EPS&&t.is_finite()).then_some((t,[1.-u-w,u,w]))
}
fn camera_dir(camera:Camera)->V{let a=f64::from(camera.azimuth).to_radians();let t=f64::from(camera.tilt).to_radians();[-a.sin()*t.sin(),-a.cos()*t.sin(),-t.cos()]}
fn screen(v:V,camera:Camera,m:f64)->[f64;2]{let d=camera_dir(camera);[(v[0]-d[0]/d[2]*v[2])/m,-(v[1]-d[1]/d[2]*v[2])/m]}
fn uv_gradient(v:[[f64;2];3],uv:[[f32;2];3])->f64{
 let x1=v[1][0]-v[0][0];let y1=v[1][1]-v[0][1];let x2=v[2][0]-v[0][0];let y2=v[2][1]-v[0][1];let d=x1*y2-y1*x2;
 if d.abs()<1e-12{return f64::INFINITY}
 let g=|i:usize|{let a=f64::from(uv[1][i]-uv[0][i]);let b=f64::from(uv[2][i]-uv[0][i]);[(a*y2-b*y1)/d,(x1*b-x2*a)/d]};
 let a=g(0);let b=g(1);a[0].hypot(b[0]).max(a[1].hypot(b[1]))
}
const BINS:usize=12;
fn area(b:Bounds)->f64{
 let x=(b.hi[0]-b.lo[0]).max(0.);let y=(b.hi[1]-b.lo[1]).max(0.);let z=(b.hi[2]-b.lo[2]).max(0.);2.*(x*y+y*z+z*x)
}
#[derive(Clone,Copy)]struct Bin{bounds:Bounds,count:usize}
impl Bin{
 fn empty()->Self{Self{bounds:Bounds::empty(),count:0}}
 fn append(self,b:Self)->Self{if b.count==0{self}else if self.count==0{b}else{Self{bounds:self.bounds.merge(b.bounds),count:self.count+b.count}}}
}
fn bin_at(center:f64,lo:f64,scale:f64)->usize{(((center-lo)*scale)as usize).min(BINS-1)}
/// Bounded binned surface-area heuristic. Keep each side at least a
/// quarter of the primitives, so a pathological overlapping scene cannot
/// exhaust the fixed traversal-stack depth. A median remains the fallback.
fn sah_partition(faces:&mut[BuildFace],bounds:Bounds)->usize{
 let len=faces.len();let center=faces.iter().fold(Bounds::empty(),|b,f|b.add(f.center));
 let minimum=(len/4).max(1);let mut best:Option<(f64,usize,usize,f64,f64)>=None;
 if len>=LEAF*2{for axis in 0..3{
  let lo=center.lo[axis];let width=center.hi[axis]-lo;
  if !width.is_finite()||width<=EPS{continue}
  let scale=BINS as f64/width;let mut bins=[Bin::empty();BINS];
  for f in faces.iter(){let i=bin_at(f.center[axis],lo,scale);bins[i]=bins[i].append(Bin{bounds:f.bounds,count:1});}
  let mut prefix=[Bin::empty();BINS];let mut suffix=[Bin::empty();BINS];let mut a=Bin::empty();let mut b=Bin::empty();
  for i in 0..BINS{a=a.append(bins[i]);prefix[i]=a;b=b.append(bins[BINS-1-i]);suffix[BINS-1-i]=b;}
  for i in 0..BINS-1{let used=prefix[i];let rest=suffix[i+1];
   if used.count<minimum||rest.count<minimum{continue}
   let cost=area(used.bounds)*used.count as f64+area(rest.bounds)*rest.count as f64;
   if best.is_none_or(|v|cost<v.0){best=Some((cost,axis,i,lo,scale));}
  }
 }}
 if let Some((_,axis,split,lo,scale))=best{
  let mut i=0;let mut j=len;
  while i<j{if bin_at(faces[i].center[axis],lo,scale)<=split{i+=1}else{j-=1;faces.swap(i,j);}}
  if i>=minimum&&len-i>=minimum{return i}
 }
 let axis=(0..3).max_by(|a,b|(bounds.hi[*a]-bounds.lo[*a]).total_cmp(&(bounds.hi[*b]-bounds.lo[*b]))).unwrap();
 let mid=len/2;faces.select_nth_unstable_by(mid,|a,b|a.center[axis].total_cmp(&b.center[axis]).then(a.index.cmp(&b.index)));mid
}
impl<'a>Bvh<'a>{
 fn new(mesh:&'a Mesh,camera:Camera,m:f64)->Self{
  let mut build_faces=Vec::new();
  for (index,t) in mesh.triangles().iter().enumerate(){if t.shadow{continue}
   let bounds=t.vertices.into_iter().fold(Bounds::empty(),Bounds::add);
   let normal=unit(cross(sub(t.vertices[1],t.vertices[0]),sub(t.vertices[2],t.vertices[0])));
   if dot(normal,normal)<0.5{continue}
   let projected=t.vertices.map(|v|screen(v,camera,m));
   let leaf_mip=mesh.foliage_uv(index).map_or(0,|uv|super::scene_assets::leaf_mip_for_projection(projected,uv));
   let uv_footprint=mesh.material_surface(index).map_or(0.,|s|uv_gradient(projected,s.uv));
   build_faces.push(BuildFace{index,bounds,center:mul(add(bounds.lo,bounds.hi),0.5),normal,leaf_mip,uv_footprint});
  }
  let mut nodes=Vec::new();
  let count=build_faces.len();if count>0{Self::build(&mut build_faces,&mut nodes,0,count);}
  let mut faces=Vec::with_capacity(count);let mut meta=Vec::with_capacity(count);
  for f in build_faces{let v=mesh.triangles()[f.index].vertices;faces.push(Face{index:f.index,v0:v[0],e1:sub(v[1],v[0]),e2:sub(v[2],v[0])});meta.push(FaceMeta{normal:f.normal,leaf_mip:f.leaf_mip,uv_footprint:f.uv_footprint});}
  Self{mesh,faces,meta,nodes}
 }
 fn build(faces:&mut[BuildFace],nodes:&mut Vec<Node>,start:usize,len:usize)->u32{
  let bounds=faces[start..start+len].iter().fold(Bounds::empty(),|b,f|b.merge(f.bounds));
  let index=nodes.len();nodes.push(Node{bounds,left:0,right:0,start:start as u32,len:len as u32});
  if len>LEAF{
   let mid=sah_partition(&mut faces[start..start+len],bounds);
   let l=Self::build(faces,nodes,start,mid);let r=Self::build(faces,nodes,start+mid,len-mid);nodes[index].left=l;nodes[index].right=r;nodes[index].len=0;
  }index as u32
 }
 fn trace(&self,ray:Ray,max_t:f64,ignore:Option<usize>,shadow:bool,work:&mut u64)->Result<Option<Hit>,Error>{
  if self.nodes.is_empty(){return Ok(None)}
  let inv=ray.dir.map(|d|if d.abs()<1e-15{0.}else{d.recip()});
  let charge=|work:&mut u64,n:u64|->Result<(),Error>{*work+=n;if *work>MAX_WORK{Err(Error("3D CPU ray tracing work budget exceeded; zoom in or switch to raster"))}else{Ok(())}};
  charge(work,1)?;
  let Some(entry)=self.nodes[0].bounds.entry(ray,inv,EPS,max_t)else{return Ok(None)};
  // Entry distances are calculated once on push. Pop nearest child first
  // so the closest hit can discard farther queued nodes without retesting
  // their AABB. AABB tests and primitive tests remain individually budgeted.
  let mut stack=[(0u32,0f64);64];stack[0]=(0,entry);let mut len=1;let mut best:Option<Hit>=None;
  while len>0{
   len-=1;let(index,entry)=stack[len];
   let limit=best.map_or(max_t,|h|(h.t+EPS).min(max_t));
   if entry>limit{continue}
   let node=&self.nodes[index as usize];
   if node.len==0{
    charge(work,2)?;
    let a=self.nodes[node.left as usize].bounds.entry(ray,inv,EPS,limit);let b=self.nodes[node.right as usize].bounds.entry(ray,inv,EPS,limit);
    match(a,b){
     (Some(a),Some(b))=>{let (first,second)=if a<b{((node.left,a),(node.right,b))}else{((node.right,b),(node.left,a))};stack[len]=second;stack[len+1]=first;len+=2;},
     (Some(a),None)=>{stack[len]=(node.left,a);len+=1;},(None,Some(b))=>{stack[len]=(node.right,b);len+=1;},(None,None)=>{}
    }continue
   }
   for fi in node.start as usize..(node.start+node.len)as usize{let f=&self.faces[fi];
    charge(work,1)?;
    if ignore==Some(f.index){continue}
    let Some((dist,w))=intersection(ray,f)else{continue};
    if dist>limit{continue}
    let t=&self.mesh.triangles()[f.index];let meta=&self.meta[fi];
    if let Some(uv)=self.mesh.foliage_uv(f.index){
     let leaf=super::scene_assets::leaf_sample(super::scene_assets::leaf_uv_at(uv,w),meta.leaf_mip);
     if leaf[3]<super::scene_assets::LEAF_ALPHA_CUTOFF{continue}
    }
    let h=Hit{index:f.index,t:dist,w,normal:meta.normal,leaf_mip:meta.leaf_mip,uv_footprint:meta.uv_footprint};
    if shadow{return Ok(Some(h))}
    let replace=best.is_none_or(|old|dist<old.t-EPS||((dist-old.t).abs()<=EPS&&(t.order,t.color,f.index)>(self.mesh.triangles()[old.index].order,self.mesh.triangles()[old.index].color,old.index)));
    if replace{best=Some(h)}
   }
  }Ok(best)
 }
}
fn base_color(mesh:&Mesh,h:Hit,p:V)->[u8;3]{
 let t=&mesh.triangles()[h.index];
 let mut c=t.color;
 if let Some(s)=mesh.material_surface(h.index){
  let uv=std::array::from_fn(|i|(0..3).map(|j|h.w[j]*f64::from(s.uv[j][i])).sum());
  c=super::building_material::shade_albedo(c,s,uv,h.uv_footprint);
 }
 if let Some(uv)=mesh.foliage_uv(h.index){
  let leaf=super::scene_assets::leaf_sample(super::scene_assets::leaf_uv_at(uv,h.w),h.leaf_mip);
  c=std::array::from_fn(|i|(f32::from(c[i])*leaf[i]).round().clamp(0.,255.)as u8);
 }else if mesh.uses_imagery(h.index){if let Some(im)=mesh.imagery(){c=im.composite(c,p[0],p[1]);}}
 c
}
fn linear(c:u8)->f64{let x=f64::from(c)/255.;if x<0.04045{x/12.92}else{((x+0.055)/1.055).powf(2.4)}}
fn srgb(x:f64)->u8{let v=if x<0.0031308{12.92*x}else{1.055*x.powf(1./2.4)-0.055};(v.clamp(0.,1.)*255.).round() as u8}
/// Actual primary and shadow rays against scene triangles. One sample/pixel,
/// deterministic 2x2 subpixel option. Dark/no-data pixels remain transparent
/// unless an explicit flat preview is selected by the caller.
pub fn render(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],light:Lighting,samples:u32)->Result<Rendered,Error>{
 render_with_materials(mesh,rect,camera,background,light,samples,100,&|_|0.)
}
/// One additional deterministic mirror ray for explicitly reflective
/// materials; roughness lobes, multibounce energy transport and GI are absent.
pub fn render_with_materials(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],light:Lighting,samples:u32,shadow_strength:u8,reflectivity:&dyn Fn(usize)->f64)->Result<Rendered,Error>{
 if shadow_strength>100{return Err(Error("invalid ray tracing shadow strength"))}
 Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;
 if !matches!(samples,0|1|4){return Err(Error("invalid ray tracing sample count"))}
 let m=metres_per_pixel(rect.z);let bvh=Bvh::new(mesh,camera,m);let dir=camera_dir(camera);let sun=unit(light.solar().direction);
 // Fixed above-tile world plane; identical ray lines for sibling tiles.
 let top=200_000.;let size=rect.size();let (ox,oy)=(rect.origin()[0],rect.origin()[1]);
 let samples=if samples==4{4}else{1};let offsets:&[[f64;2]]=if samples==4{&[[0.25,0.25],[0.75,0.25],[0.25,0.75],[0.75,0.75]]}else{&[[0.5,0.5]]};
 let mut rgba=Vec::with_capacity(size*size*4);let mut work=0u64;
 for y in 0..size{for x in 0..size{
  let mut sum=[0.;3];let mut covered=0u32;
  for offset in offsets{
   let p=[((ox+x as i64)as f64+offset[0])*m-WORLD,WORLD-((oy+y as i64)as f64+offset[1])*m,0.];
   let ray=Ray{origin:add(p,mul(dir,top/dir[2])),dir};
   let limit=if mesh.dem_surface(){f64::INFINITY}else{-top/dir[2]+EPS};
   let hit=bvh.trace(ray,limit,None,false,&mut work)?;
   let (point,mut normal,mut color,lit,ignore)=if let Some(h)=hit{
    let t=&mesh.triangles()[h.index];let point=ray.at(h.t);
    (point,h.normal,base_color(mesh,h,point),t.lit,Some(h.index))
   }else if mesh.dem_surface(){continue}else{(p,[0.,0.,1.],background,false,None)};
   if dot(normal,dir)>0.{normal=mul(normal,-1.);}
   let mut shade=if lit{0.42+0.58*dot(normal,sun).max(0.)}else{1.};
   if light.is_daylight()&&shadow_strength>0&&dot(normal,sun)>0.{
    let origin=add(point,mul(sun,EPS*8.));
    if bvh.trace(Ray{origin,dir:sun},f64::INFINITY,ignore,true,&mut work)?.is_some(){shade*=1.-0.48*f64::from(shadow_strength)/100.;}
   }else if light==Lighting::Night{shade*=0.42;color[2]=color[2].saturating_add(12);}
   let mut rgb=color.map(|v|linear(v)*shade);
   if let Some(index)=ignore{
    let f0=reflectivity(index).clamp(0.,0.9);
    if f0>0.{
     let cos=(-dot(dir,normal)).clamp(0.,1.);let fresnel=(f0+(1.-f0)*(1.-cos).powi(5)).min(0.9);
     let reflected=unit(sub(dir,mul(normal,2.*dot(dir,normal))));
     let ray=Ray{origin:add(point,mul(reflected,EPS*8.)),dir:reflected};
     let reflected=if let Some(h)=bvh.trace(ray,f64::INFINITY,Some(index),false,&mut work)?{
      let c=base_color(mesh,h,ray.at(h.t));let normal=if dot(h.normal,reflected)>0.{mul(h.normal,-1.)}else{h.normal};
      let factor=if light==Lighting::Night{0.42}else{0.42+0.58*dot(normal,sun).max(0.)};let e=mesh.material_surface(h.index).map_or([0.;3],|s|s.night_emission.radiance(light==Lighting::Night));
      std::array::from_fn(|i|linear(c[i])*factor+f64::from(e[i]))
     }else{(if light.is_daylight(){[155,183,213]}else{[20,30,50]}).map(linear)};
     for i in 0..3{rgb[i]=rgb[i]*(1.-fresnel)+reflected[i]*fresnel;}
    }
   }
   if let Some(s)=ignore.and_then(|i|mesh.material_surface(i)){for (channel,value) in rgb.iter_mut().zip(s.night_emission.radiance(light==Lighting::Night)){*channel+=f64::from(value);}}
   for i in 0..3{sum[i]+=rgb[i];}covered+=1;
  }
  if covered==0{rgba.extend([0,0,0,0]);}else{rgba.extend(sum.map(|x|srgb(x/f64::from(covered))));rgba.push(((covered*255+samples/2)/samples)as u8);}
 }}
 Ok(Rendered{rgba,size,triangles:bvh.faces.len(),tested_samples:work,aa_samples:samples})
}
/// Material coefficients from the saved server PBR palette. Kind numbers
/// correspond to the existing stable MaterialKind discriminants.
#[derive(Clone,Copy,Debug)]pub struct RayMaterial{
 pub kind:u32,pub roughness:f64,pub metallic:f64,pub ao:f64,pub normal_strength:f64,pub emissive:[f64;3],
}
impl Default for RayMaterial{fn default()->Self{Self{kind:0,roughness:0.78,metallic:0.,ao:1.,normal_strength:0.5,emissive:[0.;3]}}}
#[derive(Clone,Copy,Debug)]pub struct RayOptions{
 pub shadow:u8,pub softness:u8,pub ambient:u8,pub relief:u16,
}
impl Default for RayOptions{fn default()->Self{Self{shadow:70,softness:2,ambient:50,relief:100}}}
#[derive(Clone,Copy)]struct Surface{base:V,n:V,rough:f64,metal:f64,ao:f64,emissive:V,kind:u32,leaf:bool}
fn blend(a:f64,b:f64,w:f64)->f64{a+(b-a)*w}
fn rgb_mix(a:V,b:V,w:f64)->V{std::array::from_fn(|i|blend(a[i],b[i],w))}
fn mul_rgb(a:V,b:V)->V{std::array::from_fn(|i|a[i]*b[i])}
fn frame(n:V,vertices:[V;3],uv:[[f32;2];3])->[V;2]{
 let a=sub(vertices[1],vertices[0]);let b=sub(vertices[2],vertices[0]);
 let q=[f64::from(uv[1][0]-uv[0][0]),f64::from(uv[1][1]-uv[0][1])];let r=[f64::from(uv[2][0]-uv[0][0]),f64::from(uv[2][1]-uv[0][1])];let d=q[0]*r[1]-q[1]*r[0];
 let (t,b)=if d.abs()>1e-12{(mul(sub(mul(a,r[1]),mul(b,q[1])),1./d),mul(sub(mul(b,q[0]),mul(a,r[0])),1./d))}else{([1.,0.,0.],[0.,1.,0.])};
 let t=unit(sub(t,mul(n,dot(n,t))));let b=unit(sub(sub(b,mul(n,dot(n,b))),mul(t,dot(t,b))));
 if dot(t,t)>0.5&&dot(b,b)>0.5{[t,b]}else{basis(n)}
}
fn basis(n:V)->[V;2]{let t=unit(cross(if n[2].abs()>0.9{[0.,1.,0.]}else{[0.,0.,1.]},n));[t,unit(cross(n,t))]}
fn uv_on_hit(uv:[[f32;2];3],w:[f64;3])->[f64;2]{std::array::from_fn(|i|(0..3).map(|j|w[j]*f64::from(uv[j][i])).sum())}
fn texture_profile(kind:u32,normal:V,semantic:Option<u32>)->Option<(usize,f64,V,f64)>{
 let k=semantic.unwrap_or(0);
 let grass=(0,16.,[0.169675,0.121652,0.025995],0.035);
 let ground=(1,8.,[0.147853,0.104576,0.059753],0.08);
 let tiles=(2,4.,[0.433306,0.277922,0.159368],0.025);
 let asphalt=(3,4.,[0.136191,0.122689,0.138122],0.008);
 let concrete=(4,4.,[0.139068,0.117233,0.095116],0.012);
 if k!=0{return match k{1=>Some(tiles),4|6|8|9=>Some(concrete),5=>Some(asphalt),7=>Some(grass),_=>None}}
 match kind{2 if normal[2]>0.65=>Some(grass),3 if normal[2]>0.65=>Some(ground),5 if normal[2]>0.65=>Some(asphalt),4=>Some(if normal[2]>0.65{tiles}else{concrete}),_=>None}
}
/// Bounded parallax occlusion in the original face's material chart. This
/// changes texture hit position, not world geometry, silhouettes or surveyed
/// heights. Eight steps + linear crossing refinement, capped UV excursion.
fn parallax(atlas:&super::material_assets::CpuAtlas,layer:usize,uv:[f64;2],lod:f64,view:V,repeat:f64,relief:f64)->[f64;2]{
 if relief<=0.||view[2]<=0.25||lod>4.{return uv}
 let fade=(1.-(lod/4.).clamp(0.,1.))*relief/repeat.max(0.1);
 let shift=[(view[0]/view[2]*fade).clamp(-0.04,0.04),(view[1]/view[2]*fade).clamp(-0.04,0.04)];
 let at=|d:f64|[uv[0]-shift[0]*d,uv[1]-shift[1]*d];
 let mut old=0.;let mut last=-(1.-atlas.height(layer,uv,lod));
 for i in 1..=8{let d=i as f64/8.;let v=d-(1.-atlas.height(layer,at(d),lod));if v>=0.{let f=(-last/(v-last).max(1e-9)).clamp(0.,1.);return at(blend(old,d,f))}old=d;last=v;}at(1.)
}
fn hit_surface(mesh:&Mesh,h:Hit,p:V,dir:V,m:f64,light:Lighting,options:RayOptions,material:&dyn Fn(u32)->Option<RayMaterial>,atlas:&super::material_assets::CpuAtlas)->Surface{
 let t=&mesh.triangles()[h.index];let mut mat=material(t.order).unwrap_or_else(||RayMaterial{kind:if t.lit{0}else{6},..RayMaterial::default()});
 let geom=if dot(h.normal,dir)>0.{mul(h.normal,-1.)}else{h.normal};
 let mut n=geom;let mut c=t.color.map(linear);let mut rough=mat.roughness;let mut metal=mat.metallic;let mut ao=mat.ao;
 let surface_tag=mesh.material_surface(h.index);let semantic=surface_tag.filter(|s|s.kind!=super::building_material::BuildingMaterial::Auto);let leaf=mesh.foliage_uv(h.index);
 if let Some(s)=surface_tag{let emission=s.night_emission.radiance(light==Lighting::Night);if mat.kind==6&&emission!=[0.;3]{mat.kind=7;}for (channel,value) in mat.emissive.iter_mut().zip(emission){*channel+=f64::from(value);}}
 let image=if mesh.uses_imagery(h.index){mesh.imagery().map(|im|(im,im.sample(p[0],p[1])))}else{None};
 let img_fade=1.-0.65*image.map_or(0.,|(im,s)|f64::from(s[3])*f64::from(im.opacity)/100.);
 if let Some(s)=semantic{match s.kind as u32{2|3=>{metal=metal.max(0.75);rough*=0.52;},11=>{metal=metal.max(0.1);rough*=0.28;},10=>rough*=1.07,5|7=>rough=rough.max(0.85),_=>{}}}
 if let Some(uv)=leaf{
  let sample=super::scene_assets::leaf_sample(super::scene_assets::leaf_uv_at(uv,h.w),h.leaf_mip);
  c=mul_rgb(c,std::array::from_fn(|i|linear((sample[i]*255.).round().clamp(0.,255.)as u8)));mat.kind=2;
 }else if !matches!(mat.kind,6|7){
  if let Some((layer,default_repeat,mean,relief))=texture_profile(mat.kind,n,semantic.map(|s|s.kind as u32)){
   let (uv,axes,repeat,foot,strength)=if let Some(s)=semantic{
    (uv_on_hit(s.uv,h.w),frame(n,t.vertices,s.uv),f64::from(s.repeat_m),h.uv_footprint,f64::from(s.strength))
   }else{
    // Match existing GPU globally repeated projected-metre charts. These
    // are illustrative texture scales, not measured object dimensions.
    let repeat=default_repeat;
    let axis=if mat.kind==4&&n[2]<=0.65{if n[0].abs()>=n[1].abs(){[1,2]}else{[0,2]}}else{[0,1]};
    let uv=[p[axis[0]]/repeat,p[axis[1]]/repeat];
    let axes=frame(n,t.vertices,t.vertices.map(|v|[ ((v[axis[0]]-t.vertices[0][axis[0]])/repeat)as f32,((v[axis[1]]-t.vertices[0][axis[1]])/repeat)as f32]));
    // Screen foreshortening adds a conservative footprint for oblique
    // surfaces; source material sidecars use the exact projected gradients.
    let foot=(m/repeat)/dot(n,mul(dir,-1.)).abs().max(0.08);
    (uv,axes,repeat,foot,1.)
   };
   let lod=(foot*256.).max(1.).log2().clamp(0.,8.);let weight=(1.-((lod-5.5)/2.5).clamp(0.,1.))*strength;
   if weight>0.{
    let eye=mul(dir,-1.);let view=[dot(eye,axes[0]),dot(eye,axes[1]),dot(eye,n)];
    let uv=parallax(atlas,layer,uv,lod,view,repeat,relief*f64::from(options.relief)/100.*img_fade*strength);
    let s=atlas.sample(layer,uv,lod);
    c=mul_rgb(c,std::array::from_fn(|i|blend(1.,(s.albedo[i]/mean[i]).clamp(0.45,1.75),weight*0.42)));
    rough=blend(rough,s.roughness,weight*0.45);ao*=blend(1.,s.ao,weight*0.58);
    let d=unit(add(add(mul(axes[0],s.normal[0]),mul(axes[1],s.normal[1])),mul(n,s.normal[2])));
    n=unit(rgb_mix(n,d,(mat.normal_strength*weight*0.64*img_fade).clamp(0.,0.65)));
   }
  }else if let Some(s)=semantic{
   let uv=uv_on_hit(s.uv,h.w);c=super::building_material::shade_albedo(t.color,s,uv,h.uv_footprint).map(linear);
  }
 }
 if let Some((im,s))=image{
  // Preserve actual source albedo (including alpha/multiply/NoData).
  let a=f64::from(s[3])*f64::from(im.opacity)/100.;
  let src=std::array::from_fn(|i|linear((s[i]*255.).round().clamp(0.,255.)as u8));
  c=if im.blend==super::oblique_imagery::ImageryBlend::Normal&&a>=1.-1e-8{src}else{rgb_mix(c,if im.blend==super::oblique_imagery::ImageryBlend::Multiply{mul_rgb(c,src)}else{src},a)};
 }
 Surface{base:c,n,rough:rough.clamp(0.08,1.),metal:metal.clamp(0.,1.),ao:ao.clamp(0.,1.),emissive:mat.emissive,kind:mat.kind,leaf:leaf.is_some()}
}
fn fresnel(c:f64,f0:V)->V{f0.map(|v|v+(1.-v)*(1.-c.clamp(0.,1.)).powi(5))}
fn f0(s:Surface)->V{rgb_mix([if s.kind==1{0.02}else{0.04};3],s.base,s.metal)}
fn environment(light:Lighting)->V{match light{Lighting::Night=>[0.018,0.032,0.075],Lighting::Dawn=>[0.52,0.36,0.38],Lighting::Sunset=>[0.63,0.27,0.17],_=>[0.37,0.53,0.74]}}
/// Energy-conserving microfacet direct light and hemispheric approximation,
/// with actual ray-computed visibility. Not a bounced-light GI solution.
fn radiance(s:Surface,eye:V,sun:V,light:Lighting,visibility:f64,ambient:f64)->V{
 if matches!(s.kind,6|7){let base=if light==Lighting::Night{mul_rgb(s.base,[0.16,0.23,0.39])}else{s.base};return if s.kind==7{add(base,s.emissive)}else{base}}
 let n=s.n;let nv=dot(n,eye).max(0.001);let cosine=dot(n,sun);
 // The existing raster PBR shader allows a small, bounded direct
 // backlight term only on explicit two-sided cutout leaf cards.
 let nl=cosine.max(if s.leaf{0.16*(-cosine).max(0.)}else{0.});let h=unit(add(sun,eye));
 let nh=dot(n,h).max(0.);let vh=dot(eye,h).max(0.);let a=s.rough.powi(2);let a2=a*a;
 let d=a2/(std::f64::consts::PI*(nh*nh*(a2-1.)+1.).powi(2)).max(1e-7);
 let g1=|x:f64|{let k=(s.rough+1.).powi(2)/8.;x/(x*(1.-k)+k).max(1e-6)};
 let f=fresnel(vh,f0(s));let spec=d*g1(nv)*g1(nl)/(4.*nv*nl).max(0.001);
 let hemi=0.28+0.72*(n[2]*0.5+0.5).clamp(0.,1.);let solar=light.solar();
 // Match the existing raster PBR Night incident-light tint, rather than
 // white daytime-like highlights. Ambient sky, emission and legacy Day
 // are unchanged; apply this only to the direct term (including reflections).
 let direct_color=if light==Lighting::Night{[0.34,0.48,1.]}else{solar.direct_rgb};
 std::array::from_fn(|i|{
  let direct=((1.-f[i])*(1.-s.metal)*s.base[i]/std::f64::consts::PI+spec*f[i])*nl*visibility*f64::from(solar.intensity)*f64::from(direct_color[i]);
  let indirect=s.base[i]*s.ao*hemi*ambient*f64::from(solar.ambient_rgb[i])*(1.-s.metal*0.65);
  (direct+indirect+s.emissive[i]).max(0.)
 })
}
fn hash(mut h:u64)->f64{h=(h^(h>>30)).wrapping_mul(0xbf58476d1ce4e5b9);h=(h^(h>>27)).wrapping_mul(0x94d049bb133111eb);((h^(h>>31))>>11)as f64/(1u64<<53)as f64}
fn cone_dir(axis:V,radius:f64,phase:f64)->V{let [a,b]=basis(axis);unit(add(axis,add(mul(a,radius*phase.cos()),mul(b,radius*phase.sin()))))}
/// Actual CPU PBR ray tracing with existing atlas maps, source geometry,
/// bounded sampled sun disc and one rough reflection ray. Atmosphere hook
/// receives linear color and actual world hit position before AA averaging.
pub fn render_pbr(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],light:Lighting,samples:u32,options:RayOptions,material:&dyn Fn(u32)->Option<RayMaterial>,atmosphere:&dyn Fn(V,V)->V)->Result<Rendered,Error>{
 render_pbr_inner(mesh,rect,camera,background,light,samples,options,material,AtmospherePass::Simple(atmosphere))
}
/// Hit-aware atmospheric scattering may request actual geometry visibility
/// from a participating-medium sample, independent of surface shadow rays.
/// The same per-render work cap applies. No callback or additional ray work
/// is performed by the ordinary clear/simple atmosphere entry point.
pub fn render_pbr_with_volume_visibility(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],light:Lighting,samples:u32,options:RayOptions,material:&dyn Fn(u32)->Option<RayMaterial>,atmosphere:&dyn Fn(V,V,&mut dyn FnMut(V,V)->Result<bool,Error>)->Result<V,Error>)->Result<Rendered,Error>{
 render_pbr_inner(mesh,rect,camera,background,light,samples,options,material,AtmospherePass::Volume(atmosphere))
}
enum AtmospherePass<'a>{
 Simple(&'a dyn Fn(V,V)->V),
 Volume(&'a dyn Fn(V,V,&mut dyn FnMut(V,V)->Result<bool,Error>)->Result<V,Error>),
}
fn render_pbr_inner(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],light:Lighting,samples:u32,options:RayOptions,material:&dyn Fn(u32)->Option<RayMaterial>,atmosphere:AtmospherePass<'_>)->Result<Rendered,Error>{
 if options.shadow>100||options.softness>8||options.ambient>100||options.relief>200||!matches!(samples,0|1|4){return Err(Error("invalid ray PBR settings"))}
 Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;
 let atlas=super::material_assets::cpu_atlas().map_err(|_|Error("built-in CPU PBR material atlas unavailable"))?;
 let m=metres_per_pixel(rect.z);let bvh=Bvh::new(mesh,camera,m);let dir=camera_dir(camera);let eye=mul(dir,-1.);let sun=unit(light.solar().direction);
 let top=200_000.;let size=rect.size();let [ox,oy]=rect.origin();let spp=if samples==4{4}else{1};
 let offsets:&[[f64;2]]=if spp==4{&[[0.25,0.25],[0.75,0.25],[0.25,0.75],[0.75,0.75]]}else{&[[0.5,0.5]]};
 let sun_samples=if options.softness==0{1}else if samples==1{2}else{4};
 let ambient=f64::from(options.ambient)/100.;
 let mut rgba=Vec::with_capacity(size*size*4);let mut work=0u64;
 for y in 0..size{for x in 0..size{
  let mut sum=[0.;3];let mut covered=0u32;
  let seed=((ox+x as i64)as u64).wrapping_mul(0x9e3779b97f4a7c15)^((oy+y as i64)as u64).rotate_left(29)^u64::from(rect.z);
  for (si,offset) in offsets.iter().enumerate(){
   let p=[((ox+x as i64)as f64+offset[0])*m-WORLD,WORLD-((oy+y as i64)as f64+offset[1])*m,0.];
   let ray=Ray{origin:add(p,mul(dir,top/dir[2])),dir};
   let limit=if mesh.dem_surface(){f64::INFINITY}else{-top/dir[2]+EPS};
   let hit=bvh.trace(ray,limit,None,false,&mut work)?;
   let (point,geom,surface,ignore)=if let Some(h)=hit{
    let point=ray.at(h.t);let geom=if dot(h.normal,dir)>0.{mul(h.normal,-1.)}else{h.normal};
    (point,geom,hit_surface(mesh,h,point,dir,m,light,options,material,atlas),Some(h.index))
   }else if mesh.dem_surface(){continue}else{(p,[0.,0.,1.],Surface{base:background.map(linear),n:[0.,0.,1.],rough:1.,metal:0.,ao:1.,emissive:[0.;3],kind:6,leaf:false},None)};
   let phase=hash(seed^si as u64)*std::f64::consts::TAU;
   let mut visibility=1.;
   // Backlit leaf transmission must use the same actual sun visibility
   // as the front face; never shine through an opaque blocker. Other
   // back-facing surfaces retain the old no-shadow-query path.
   let incidence=dot(geom,sun);
   if light!=Lighting::Night&&options.shadow>0&&(incidence>0.||(surface.leaf&&incidence<0.)){
    let mut occluded=0;
    for i in 0..sun_samples{
     let radius=if sun_samples==1{0.}else{f64::from(options.softness)*0.0045*((i as f64+0.5)/sun_samples as f64).sqrt()};
     let shadow_dir=cone_dir(sun,radius,phase+i as f64*2.399963229728653);
     let origin=add(point,mul(shadow_dir,EPS*8.));
     if bvh.trace(Ray{origin,dir:shadow_dir},f64::INFINITY,ignore,true,&mut work)?.is_some(){occluded+=1;}
    }
    visibility=1.-f64::from(options.shadow)/100.*f64::from(occluded)/f64::from(sun_samples);
   }
   let mut rgb=radiance(surface,eye,sun,light,visibility,ambient);
   if surface.kind==6&&visibility<1.{rgb=mul(rgb,blend(0.52,1.,visibility));}
   if let Some(index)=ignore{
    if !matches!(surface.kind,6|7){
     let reflect=unit(sub(dir,mul(surface.n,2.*dot(dir,surface.n))));
     let f=fresnel(dot(surface.n,eye),f0(surface));
     let reflective=surface.kind==1||surface.metal>0.08||surface.rough<0.35;
     let mut incoming=environment(light);
     if reflective&&surface.rough<0.85{
      let radius=surface.rough*surface.rough*0.45*hash(seed^0x55ab^si as u64).sqrt();
      let mut rd=cone_dir(reflect,radius,phase+1.234);
      if dot(rd,geom)<=0.{rd=unit(sub(dir,mul(geom,2.*dot(dir,geom))));}
      if dot(rd,geom)>0.{
       let rr=Ray{origin:add(point,mul(rd,EPS*8.)),dir:rd};
       if let Some(h)=bvh.trace(rr,f64::INFINITY,Some(index),false,&mut work)?{
        let s=hit_surface(mesh,h,rr.at(h.t),rd,m,light,options,material,atlas);
        // The lightweight reflected-hit estimate has no sun-visibility
        // query. Preserve its previous one-sided direct term rather than
        // adding unoccluded leaf transmission on the secondary path.
        incoming=radiance(Surface{leaf:false,..s},mul(rd,-1.),sun,light,1.,ambient);
       }
      }
     }
     rgb=add(rgb,mul(mul_rgb(f,incoming),1.-surface.rough*0.75));
    }
   }
   // Soft shoulder consistent with the GPU raster PBR path, then actual
   // hit-aware atmosphere supplied by the caller in linear color.
   if surface.kind!=6{rgb=rgb.map(|v|v/(1.+v*0.22));}
   rgb=match &atmosphere{
    AtmospherePass::Simple(shade)=>shade(point,rgb),
    AtmospherePass::Volume(shade)=>{
     let mut visible=|origin:V,direction:V|->Result<bool,Error>{
      let length2=dot(direction,direction);
      if origin.iter().any(|v|!v.is_finite())||!length2.is_finite()||length2<=1e-20{return Err(Error("invalid 3D atmospheric visibility ray"))}
      // Charge the dispatch even when the mesh is empty; trace() charges
      // each actual node/triangle test. The atmospheric integration must
      // also bound its own density/visibility sample count.
      work+=1;if work>MAX_WORK{return Err(Error("3D CPU ray tracing work budget exceeded; zoom in or switch to raster"))}
      let dir=mul(direction,length2.sqrt().recip());let origin=add(origin,mul(dir,EPS*8.));
      Ok(bvh.trace(Ray{origin,dir},f64::INFINITY,None,true,&mut work)?.is_none())
     };
     shade(point,rgb,&mut visible)?
    }
   };
   for i in 0..3{sum[i]+=rgb[i].clamp(0.,1.);}covered+=1;
  }
  if covered==0{rgba.extend([0,0,0,0]);}else{rgba.extend(sum.map(|x|srgb(x/f64::from(covered))));rgba.push(((covered*255+spp/2)/spp)as u8);}
 }}
 Ok(Rendered{rgba,size,triangles:bvh.faces.len(),tested_samples:work,aa_samples:spp})
}
#[cfg(test)]mod tests{
 use super::*;
 fn rect()->TileRect{TileRect::new(18,(1<<17)-1,(1<<17)-1,2).unwrap()}
 fn scene()->Mesh{let mut mesh=Mesh::default();mesh.quad([-100.,-100.,0.],[100.,-100.,0.],[100.,100.,0.],[-100.,100.,0.],[120;3],1,false).unwrap();mesh}
 #[test]fn night_pbr_direct_light_matches_existing_blue_night_profile(){
  // The raster PBR shader has a blue Night incident light, distinct from
  // the sky/ambient and independent emissive material. Isolate direct light
  // from these terms so a white-tinted raytrace cannot pass by accident.
  let s=Surface{base:[0.5;3],n:[0.,0.,1.],rough:0.42,metal:0.,ao:1.,emissive:[0.;3],kind:0,leaf:false};
  let direct=radiance(s,[0.,0.,1.],unit(Lighting::Night.solar().direction),Lighting::Night,1.,0.);
  assert!(direct[2]>0.001);
  assert!((direct[0]/direct[2]-0.34).abs()<1e-6,"night red / blue must match PBR shader: {direct:?}");
  assert!((direct[1]/direct[2]-0.48).abs()<1e-6);
  let emissive=[0.6,0.12,0.02];
  let e=Surface{emissive,..s};
  assert_eq!(radiance(e,[0.,0.,1.],unit(Lighting::Night.solar().direction),Lighting::Night,0.,0.),emissive);
  let day=radiance(s,[0.,0.,1.],unit(Lighting::Day.solar().direction),Lighting::Day,1.,0.);
  assert_eq!(day,[day[0];3],"legacy Day ray lighting must remain unchanged");
 }
 #[test]fn night_pbr_png_has_blue_incident_light_and_unchanged_warm_emission(){
  // Facing a low-roughness neutral metal plane exposes direct specular light;
  // a warm self-emissive patch must not receive the night tint as a postfilter.
  let mut m=Mesh::default();m.set_dem_surface(true);
  m.quad([-100.,-100.,0.],[100.,-100.,0.],[100.,100.,0.],[-100.,100.,0.],[166;3],1,true).unwrap();
  m.quad([5.,5.,1.],[15.,5.,1.],[15.,15.,1.],[5.,15.,1.],[0;3],2,true).unwrap();
  let material=|order|Some(if order==1{RayMaterial{kind:0,roughness:0.18,metallic:0.85,normal_strength:0.,..Default::default()}}else{RayMaterial{kind:0,roughness:1.,emissive:[0.65,0.18,0.015],..Default::default()}});
  let cam=Camera::new(30,45).unwrap();let r=TileRect::new(19,(1<<18)-1,(1<<18)-1,2).unwrap();
  let opt=RayOptions{shadow:0,softness:0,ambient:50,..Default::default()};
  let all=render_pbr(&m,r,cam,[0;3],Lighting::Night,1,opt,&material,&|_,rgb|rgb).unwrap();
  let at=|x:usize,y:usize|&all.rgba[((y*all.size+x)*4)..][..4];
  let metal=at(325,340);assert_eq!(metal[3],255);
  assert!(metal[2]>=metal[0]+30&&metal[2]>=metal[1]+20,"neutral metal must reflect blue incident light: {metal:?}");
  let warm=at(287,225);assert_eq!(warm[3],255);
  assert!(warm[0]>165&&warm[0]>warm[1]&&warm[1]>warm[2],"emissive panel must retain its warm color: {warm:?}");
  let child=render_pbr(&m,TileRect::new(19,r.x+1,r.y,1).unwrap(),cam,[0;3],Lighting::Night,1,opt,&material,&|_,rgb|rgb).unwrap();
  for y in 0..256{assert_eq!(&child.rgba[y*1024..(y+1)*1024],&all.rgba[y*2048+1024..(y+1)*2048]);}
 }
 #[test]fn backlit_cutout_leaf_matches_raster_transmission_and_respects_shadow(){
  // The actual bundled cutout atlas on a vertical two-sided card. Camera
  // views from the east; the existing Day sun comes from the west.
  // The shadow wall is behind the card and cannot cover its camera view.
  let mesh=|blocker:bool,leaf:bool|{
   let mut m=Mesh::default();m.set_dem_surface(true);
   let v=[[0.,-22.,4.],[0.,22.,4.],[0.,22.,42.],[0.,-22.,42.]];
   let uv=[[0.,0.],[0.5,0.],[0.5,0.5],[0.,0.5]];
   for [a,b,c] in [[0,1,2],[0,2,3]]{
    let t=super::super::oblique_raster::Triangle{vertices:[v[a],v[b],v[c]],color:[180,210,150],order:1,lit:true,shadow:false};
    if leaf{m.add_foliage(t,[uv[a],uv[b],uv[c]]).unwrap()}else{m.add(t).unwrap()}
   }
   if blocker{m.quad([-25.,-65.,20.],[-25.,65.,20.],[-25.,65.,120.],[-25.,-65.,120.],[120;3],2,true).unwrap();}
   m
  };
  let rect=TileRect::new(19,(1<<18)-1,(1<<18)-1,2).unwrap();let camera=Camera::new(45,90).unwrap();
  let mat=|order|Some(RayMaterial{kind:if order==1{2}else{0},roughness:0.91,normal_strength:0.,..Default::default()});
  let render=|m:&Mesh,shadow|render_pbr(m,rect,camera,[1;3],Lighting::Day,1,RayOptions{shadow,softness:0,ambient:25,relief:0},&mat,&|_,rgb|rgb).unwrap();
  let leaf=mesh(false,true);let wall=mesh(true,true);
  let unblocked=render(&leaf,100);let blocked=render(&wall,100);let disabled=render(&wall,0);
  let mut count=0;let mut total=0u64;let mut shadowed=0u64;
  for ((a,b),c) in unblocked.rgba.chunks_exact(4).zip(blocked.rgba.chunks_exact(4)).zip(disabled.rgba.chunks_exact(4)){
   if a[3]==0{continue}
   count+=1;assert_eq!(a,c,"wall is behind the card, and shadow strength zero retains its lighting");
   assert_eq!(b[3],a[3]);total+=u64::from(a[1]);shadowed+=u64::from(b[1]);
  }
  assert!(count>2000&&count<15000,"actual cutout coverage must leave alpha holes: {count}");
  assert!(total>shadowed+count as u64*3,"backlit cutout must receive transmitted direct light and respect occluders: mean delta {}",(total as f64-shadowed as f64)/count as f64);
  // The wide occluder blocks the full sampled sun disc. Soft rays must
  // not leak through it, and independently rendered XYZ children retain
  // the same world-space coverage, color and shadow samples.
  let soft=RayOptions{shadow:100,softness:8,ambient:25,relief:0};
  let wide=render_pbr(&wall,rect,camera,[1;3],Lighting::Day,1,soft,&mat,&|_,rgb|rgb).unwrap();
  for (p,q) in unblocked.rgba.chunks_exact(4).zip(wide.rgba.chunks_exact(4)).enumerate().filter_map(|(i,(p,q))|if p[3]>0{Some((&blocked.rgba[i*4..(i+1)*4],q))}else{None}){assert_eq!(p,q);}
  assert!(wide.tested_samples>blocked.tested_samples);
  let child=render_pbr(&wall,TileRect::new(19,rect.x,rect.y,1).unwrap(),camera,[1;3],Lighting::Day,1,soft,&mat,&|_,rgb|rgb).unwrap();
  for y in 0..256{assert_eq!(&child.rgba[y*1024..(y+1)*1024],&wide.rgba[y*2048..y*2048+1024]);}
  let opaque=mesh(false,false);let opaque_wall=mesh(true,false);
  let a=render(&opaque,100);let b=render(&opaque_wall,100);
  for (p,q) in a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)){if p[3]>0{assert_eq!(p,q,"opaque non-leaf geometry must stay one-sided");}}
 }
 #[test]fn actual_atlas_pbr_channels_and_parallax(){
  let atlas=super::super::material_assets::cpu_atlas().unwrap();
  let a=atlas.sample(2,[0.13,0.27],0.);let b=atlas.sample(2,[1.13,-0.73],0.);
  assert!((a.height-b.height).abs()<1e-10);assert!((a.ao-b.ao).abs()<1e-10);
  assert!(a.normal.iter().all(|v|v.is_finite()));assert!((0.0..=1.0).contains(&a.roughness));assert!((0.0..=1.0).contains(&a.ao));
  let p=parallax(atlas,2,[0.13,0.27],0.,[0.6,0.2,0.8],4.,0.05);
  assert_ne!(p,[0.13,0.27]);assert!((p[0]-0.13).abs()<=0.04);assert_eq!(parallax(atlas,2,[0.13,0.27],0.,[0.6,0.2,0.8],4.,0.),[0.13,0.27]);
 }
 #[test]fn pbr_texture_and_world_seam_with_actual_atlas(){
  use super::super::building_material::{BuildingMaterial,MaterialSurface};
  let r=TileRect::new(20,(1<<19)-1,(1<<19)-1,2).unwrap();let camera=Camera::new(0,0).unwrap();
  let mut m=Mesh::default();m.set_dem_surface(true);
  for (v,uv)in [([[-40.,-40.,4.],[40.,-40.,4.],[40.,40.,4.]],[[0.,0.],[20.,0.],[20.,20.]]),([[-40.,-40.,4.],[40.,40.,4.],[-40.,40.,4.]],[[0.,0.],[20.,20.],[0.,20.]])]{
   m.roof_triangle(v,[170,130,100],1).unwrap();m.set_material_surface(m.triangles().len()-1,Some(MaterialSurface{kind:BuildingMaterial::Tiles,uv,repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off}));}
  let options=RayOptions{shadow:0,softness:0,relief:200,..Default::default()};let mat=|_|Some(RayMaterial{kind:4,normal_strength:0.8,..Default::default()});
  let all=render_pbr(&m,r,camera,[1;3],Lighting::Day,1,options,&mat,&|_,rgb|rgb).unwrap();
  let child=render_pbr(&m,TileRect::new(20,r.x+1,r.y,1).unwrap(),camera,[1;3],Lighting::Day,1,options,&mat,&|_,rgb|rgb).unwrap();
  for y in 0..256{assert_eq!(&child.rgba[y*1024..(y+1)*1024],&all.rgba[y*2048+1024..(y+1)*2048]);}
  let colors=child.rgba.chunks_exact(4).collect::<std::collections::BTreeSet<_>>();assert!(colors.len()>20);
  let no_relief=render_pbr(&m,TileRect::new(20,r.x+1,r.y,1).unwrap(),Camera::default(),[1;3],Lighting::Day,1,RayOptions{relief:0,..options},&mat,&|_,rgb|rgb).unwrap();
  let raised=render_pbr(&m,TileRect::new(20,r.x+1,r.y,1).unwrap(),Camera::default(),[1;3],Lighting::Day,1,options,&mat,&|_,rgb|rgb).unwrap();
  assert_ne!(no_relief.rgba,raised.rgba);assert_eq!(no_relief.rgba.iter().skip(3).step_by(4).collect::<Vec<_>>(),raised.rgba.iter().skip(3).step_by(4).collect::<Vec<_>>());
 }
 #[test]fn pbr_soft_shadow_visibility_changes_real_footprint(){
  let mut m=scene();let cam=Camera::new(0,0).unwrap();
  let q=vec![[-10.,-10.],[10.,-10.],[10.,10.],[-10.,10.]];
  m.prism(&[q[0],q[1],q[2],q[0],q[2],q[3]],&[q],60.,[180;3],2).unwrap();
  let r=TileRect::new(19,(1<<18)-1,(1<<18)-1,1).unwrap();
  let hard=render_pbr(&m,r,cam,[120;3],Lighting::Day,1,RayOptions{shadow:100,softness:0,..Default::default()},&|_|None,&|_,rgb|rgb).unwrap();
  let soft=render_pbr(&m,r,cam,[120;3],Lighting::Day,1,RayOptions{shadow:100,softness:8,..Default::default()},&|_|None,&|_,rgb|rgb).unwrap();
  assert!(hard.rgba.chunks_exact(4).zip(soft.rgba.chunks_exact(4)).filter(|(a,b)|a!=b).count()>10);assert!(soft.tested_samples>hard.tested_samples);
 }
 #[test]fn actual_imagery_supersedes_synthetic_diffuse_and_nodata(){
  use super::super::oblique_imagery::{ImageryGrid,ImageryWindow,ImageryBlend};
  let mut m=Mesh::default();m.set_dem_surface(true);
  m.triangle([[-10.,-10.,1.],[10.,-10.,1.],[0.,10.,1.]],[130,120,110],0,true).unwrap();
  m.set_imagery(ImageryGrid::new(ImageryWindow{size:2,bounds:[-10.,-10.,10.,10.]},[30,180,90,255].repeat(4),100,ImageryBlend::Normal).unwrap());
  let d=[0.,0.,-1.];let b=Bvh::new(&m,Camera::new(0,0).unwrap(),0.15);let ray=Ray{origin:[0.,0.,20.],dir:d};
  let h=b.trace(ray,100.,None,false,&mut 0).unwrap().unwrap();
  let s=hit_surface(&m,h,ray.at(h.t),d,0.15,Lighting::Day,RayOptions::default(),&|_|Some(RayMaterial{kind:3,..Default::default()}),super::super::material_assets::cpu_atlas().unwrap());
  assert_eq!(s.base,[30,180,90].map(linear));
 }
 #[test]fn volume_visibility_uses_bvh_and_preserves_clear_path(){
  let mut m=scene();let cam=Camera::new(0,0).unwrap();
  m.triangle([[-10.,-10.,5.],[10.,-10.,5.],[0.,10.,5.]],[200;3],2,true).unwrap();
  let r=TileRect::new(18,1<<17,(1<<17)-1,1).unwrap();
  let opts=RayOptions{shadow:0,softness:0,..Default::default()};
  let a=render_pbr(&m,r,cam,[120;3],Lighting::Day,1,opts,&|_|None,&|_,rgb|rgb).unwrap();
  let clear=render_pbr_with_volume_visibility(&m,r,cam,[120;3],Lighting::Day,1,opts,&|_|None,&|_,rgb,_|Ok(rgb)).unwrap();
  assert_eq!(a.rgba,clear.rgba);assert_eq!(a.tested_samples,clear.tested_samples);
  let queries=std::cell::Cell::new(0usize);
  let volume=render_pbr_with_volume_visibility(&m,r,cam,[120;3],Lighting::Day,1,opts,&|_|None,&|point,rgb,visible|{
   if point[0].abs()<1.&&point[1].abs()<1.{
    assert!(!visible([0.,0.,1.],[0.,0.,1.])?,"real triangle blocks overhead volume sample");
    assert!(visible([30.,30.,1.],[0.,0.,2.])?,"disjoint ray is visible");
    queries.set(queries.get()+1);Ok(mul(rgb,0.5))
   }else{Ok(rgb)}
  }).unwrap();
  assert!(queries.get()>0);assert_ne!(a.rgba,volume.rgba);assert!(volume.tested_samples>a.tested_samples);
 }
 #[test]fn volume_visibility_rejects_invalid_ray_and_propagates_error(){
  let m=scene();let r=TileRect::new(18,1<<17,(1<<17)-1,1).unwrap();
  let err=render_pbr_with_volume_visibility(&m,r,Camera::default(),[120;3],Lighting::Day,1,RayOptions::default(),&|_|None,&|_,rgb,visible|{
   let _=visible([0.,0.,0.],[0.;3])?;Ok(rgb)
  }).unwrap_err();assert_eq!(err.0,"invalid 3D atmospheric visibility ray");
 }
 #[test]fn compact_nodes_and_parallel_slab_entry(){
  assert_eq!(std::mem::size_of::<Node>(),64);
  let b=Bounds{lo:[-1.,-1.,0.],hi:[1.,1.,2.]};
  let ray=Ray{origin:[0.,0.,5.],dir:[0.,0.,-1.]};let inv=[0.,0.,-1.];
  assert!((b.entry(ray,inv,EPS,100.).unwrap()-3.).abs()<EPS*1.1);
  assert!(b.entry(Ray{origin:[2.,0.,5.],..ray},inv,EPS,100.).is_none());
  assert!(b.entry(ray,inv,EPS,2.9).is_none());
 }
 #[test]fn nearer_geometry_and_equal_depth_layer_order_across_nodes(){
  let mut m=Mesh::default();
  // Multiple branches contain coplanar surfaces of different order and
  // farther geometry. Traversal ordering must not change the tie winner.
  for i in 0..24{
   let z=if i<12{0.}else{5.};
   m.triangle([[-10.,-10.,z],[10.,-10.,z],[0.,10.,z]],[i as u8;3],i,true).unwrap();
  }
  let b=Bvh::new(&m,Camera::default(),1.);let ray=Ray{origin:[0.,0.,20.],dir:[0.,0.,-1.]};
  let h=b.trace(ray,100.,None,false,&mut 0).unwrap().unwrap();assert_eq!(h.index,23);assert!((h.t-15.).abs()<1e-9);
  assert!(b.trace(ray,100.,Some(23),true,&mut 0).unwrap().is_some());
 }
 #[test]fn intersection_and_order(){
  let mut m=scene();m.triangle([[-10.,-10.,5.],[10.,-10.,5.],[0.,10.,5.]],[200;3],2,true).unwrap();
  let b=Bvh::new(&m,Camera::default(),1.);let ray=Ray{origin:[0.,0.,20.],dir:[0.,0.,-1.]};let h=b.trace(ray,100.,None,false,&mut 0).unwrap().unwrap();assert_eq!(h.index,2);assert!((h.t-15.).abs()<1e-9);assert!((h.w.iter().sum::<f64>()-1.).abs()<1e-9);
  assert!(b.trace(Ray{origin:[200.,200.,5.],dir:[0.,0.,-1.]},100.,None,false,&mut 0).unwrap().is_none());
 }
 #[test]fn hard_shadow_is_geometry_intersection(){
  let mut m=scene();let cam=Camera::new(0,0).unwrap();let r=rect();
  let plain=render(&m,r,cam,[120;3],Lighting::Day,1).unwrap();
  let sun=unit(SUN);let target=[15.,15.,0.];let pos=add(target,mul(sun,30.));
  m.quad(add(pos,[-6.,-6.,0.]),add(pos,[6.,-6.,0.]),add(pos,[6.,6.,0.]),add(pos,[-6.,6.,0.]),[255;3],2,true).unwrap();
  let traced=render(&m,r,cam,[120;3],Lighting::Day,1).unwrap();
  let x=(target[0]/metres_per_pixel(18)+256.)as usize;let y=(256.-target[1]/metres_per_pixel(18))as usize;let i=(y*512+x)*4;
  assert!(traced.rgba[i]<plain.rgba[i]);assert_eq!(traced.rgba[i+3],255);
 }
 #[test]fn mirror_reflection_intersects_actual_geometry(){
  let mut m=scene();let cam=Camera::new(45,0).unwrap();let r=rect();
  m.quad([-8.,-18.,10.],[8.,-18.,10.],[8.,-4.,10.],[-8.,-4.,10.],[255,8,8],2,true).unwrap();
  let plain=render_with_materials(&m,r,cam,[120;3],Lighting::Day,1,0,&|_|0.).unwrap();
  let mirror=render_with_materials(&m,r,cam,[120;3],Lighting::Day,1,0,&|i|if i<2{0.85}else{0.}).unwrap();
  let px=(256*512+256)*4;
  assert!(mirror.rgba[px]>plain.rgba[px]);assert!(mirror.rgba[px+1]<plain.rgba[px+1]);
 }
 #[test]fn nodata_and_leaf_hole(){
  let mut m=Mesh::default();m.set_dem_surface(true);let r=TileRect::new(18,1<<17,1<<17,1).unwrap();
  let t=[[-100.,-100.,4.],[100.,-100.,4.],[100.,100.,4.]];
  m.add_foliage(super::super::oblique_raster::Triangle{vertices:t,color:[255;3],order:1,lit:true,shadow:false},[[0.001,0.001];3]).unwrap();
  let png=render(&m,r,Camera::new(0,0).unwrap(),[1;3],Lighting::Day,1).unwrap();assert!(png.rgba.iter().all(|p|*p==0));
 }
 #[test]fn siblings_equal_metatile(){
  let mut m=scene();let q=vec![[-10.,-10.],[10.,-10.],[10.,10.],[-10.,10.]];m.prism(&[q[0],q[1],q[2],q[0],q[2],q[3]],&[q],25.,[200,70,30],2).unwrap();
  let r=rect();let all=render(&m,r,Camera::default(),[120;3],Lighting::Day,1).unwrap();
  let tile=render(&m,TileRect::new(18,r.x+1,r.y,1).unwrap(),Camera::default(),[120;3],Lighting::Day,1).unwrap();
  for y in 0..256{assert_eq!(&tile.rgba[y*1024..(y+1)*1024],&all.rgba[y*2048+1024..(y+1)*2048]);}
 }
}
