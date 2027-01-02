//! Bounded geometry lighting for both native PNG backends. Rasterizes source
//! mesh positions/normals, then evaluates directional depth-map PCF and local
//! visible-surface horizon occlusion. No ray-traced bounce or RGB edge guessing.
use super::oblique_raster::{Camera,Error,Lighting,Mesh,TileRect,WORLD,metres_per_pixel};
use super::{oblique_pbr::{MaterialKind,MaterialPalette},oblique_water};
const MAX_WORK:u64=40_000_000;
const MAX_LIGHT_SAMPLES:usize=2_000_000;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct LightingOptions {pub quality:u8,pub ambient:u8,pub ao:u8,pub shadow:u8,pub softness:u8}
impl Default for LightingOptions{fn default()->Self{Self{quality:0,ambient:50,ao:60,shadow:70,softness:2}}}
impl LightingOptions{
 pub fn validate(self)->Result<Self,Error>{if self.quality>3||self.ambient>100||self.ao>100||self.shadow>100||self.softness>8{return Err(Error("3D lighting quality 0..3, ambient/AO/shadow 0..100, softness 0..8"))}Ok(self)}
 pub fn bytes(self)->[u8;5]{[self.quality,self.ambient,self.ao,self.shadow,self.softness]}
}
#[derive(Clone,Copy)]struct Surface{z:f64,depth:f64,n:[f32;3],order:u32,water:bool}
fn normal(v:[[f64;3];3])->[f32;3]{let a=[v[1][0]-v[0][0],v[1][1]-v[0][1],v[1][2]-v[0][2]];let b=[v[2][0]-v[0][0],v[2][1]-v[0][1],v[2][2]-v[0][2]];let n=[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];let l=n[0].hypot(n[1]).hypot(n[2]);if l<1e-14{[0.,0.,1.]}else{n.map(|x|(x/l) as f32)}}
fn edge(a:[f64;2],b:[f64;2],p:[f64;2])->f64{(b[0]-a[0])*(p[1]-a[1])-(b[1]-a[1])*(p[0]-a[0])}
fn raster(v:[[f64;3];3],origin:[i64;2],size:[usize;2],work:&mut u64,max_work:u64,foliage:Option<[[f32;2];3]>,mut write:impl FnMut(usize,[f64;3]))->Result<(),Error>{
 let a=[v[0][0],v[0][1]];let b=[v[1][0],v[1][1]];let c=[v[2][0],v[2][1]];let area=edge(a,b,c);if area.abs()<1e-12{return Ok(())}
 let leaf_mip=foliage.map_or(0,|uv|super::scene_assets::leaf_mip_for_projection([a,b,c],uv));
 let min_x=((a[0].min(b[0]).min(c[0])-0.5).ceil() as i64).max(origin[0]);let max_x=((a[0].max(b[0]).max(c[0])-0.5).floor() as i64).min(origin[0]+size[0] as i64-1);
 let min_y=((a[1].min(b[1]).min(c[1])-0.5).ceil() as i64).max(origin[1]);let max_y=((a[1].max(b[1]).max(c[1])-0.5).floor() as i64).min(origin[1]+size[1] as i64-1);
 if max_x<min_x||max_y<min_y{return Ok(())}
 *work=work.saturating_add(((max_x-min_x+1)*(max_y-min_y+1)) as u64);if *work>max_work{return Err(Error("geometry lighting raster work budget exceeded; reduce quality or zoom in"))}
 for y in min_y..=max_y{for x in min_x..=max_x{let p=[x as f64+0.5,y as f64+0.5];let inv=area.recip();let w=[edge(b,c,p)*inv,edge(c,a,p)*inv,edge(a,b,p)*inv];if w.iter().all(|w|*w>=-1e-12){
   if let Some(uv)=foliage{let alpha=super::scene_assets::leaf_sample(super::scene_assets::leaf_uv_at(uv,w),leaf_mip)[3];if alpha<super::scene_assets::LEAF_ALPHA_CUTOFF{continue}}
   write((y-origin[1]) as usize*size[0]+(x-origin[0]) as usize,w)
  }}}Ok(())
}
#[derive(Clone,Copy)]struct Frame{u:[f64;2],tan:f64,sin:f64,cos:f64,m:f64,origin:[i64;2],size:usize}
impl Frame{
 fn new(rect:TileRect,camera:Camera)->Self{let a=(camera.azimuth as f64).to_radians();let t=(camera.tilt as f64).to_radians();Self{u:[a.sin(),a.cos()],tan:t.tan(),sin:t.sin(),cos:t.cos(),m:metres_per_pixel(rect.z),origin:rect.origin(),size:rect.size()}}
 fn project(self,p:[f64;3])->[f64;3]{[(p[0]-self.u[0]*p[2]*self.tan+WORLD)/self.m,(WORLD-p[1]+self.u[1]*p[2]*self.tan)/self.m,(self.u[0]*p[0]+self.u[1]*p[1])*self.sin+p[2]*self.cos]}
 fn world(self,x:usize,y:usize,z:f64)->[f64;3]{[((self.origin[0]+x as i64) as f64+0.5)*self.m-WORLD+self.u[0]*z*self.tan,WORLD-((self.origin[1]+y as i64) as f64+0.5)*self.m+self.u[1]*z*self.tan,z]}
}
fn light_xy(p:[f64;3],m:f64,sun:[f64;3])->[f64;2]{[(p[0]-sun[0]/sun[2]*p[2]+WORLD)/m,(WORLD-p[1]+sun[1]/sun[2]*p[2])/m]}
pub struct LightingMetrics {pub raster_samples:u64,pub shadow_samples:usize,pub shaded_pixels:usize}
/// Bounded source mesh G-buffer. The source raster already has its own depth;
/// this pass is opt-in and deliberately independent of GPU texture/MSAA format.
pub fn apply(mesh:&Mesh,rect:TileRect,camera:Camera,light:Lighting,opt:LightingOptions,rgba:&mut[u8])->Result<LightingMetrics,Error>{
 apply_with_water(mesh,rect,camera,light,opt,&[],rgba)
}
/// Local synthetic mist uses visible water geometry, actual elevation,
/// and bounded nearest-water distance, not a global image tint.
pub fn apply_with_water(mesh:&Mesh,rect:TileRect,camera:Camera,light:Lighting,opt:LightingOptions,water_orders:&[u32],rgba:&mut[u8])->Result<LightingMetrics,Error>{
 apply_with_water_materials(mesh,rect,camera,light,opt,water_orders,None,rgba)
}
/// The native CPU reference lacks the GPU wave/normal shader. Reuse this
/// existing depth pass to apply synthetic water optics only on visible faces
/// with an explicitly authored Water PBR material. No real imagery altered.
pub fn apply_with_water_materials(mesh:&Mesh,rect:TileRect,camera:Camera,light:Lighting,opt:LightingOptions,water_orders:&[u32],water_materials:Option<&MaterialPalette>,rgba:&mut[u8])->Result<LightingMetrics,Error>{
 let opt=opt.validate()?;let solar=light.solar();let sun=solar.direction;
 let f=Frame::new(rect,camera);let n=f.size;
 let mist=solar.water_haze>0.&&!water_orders.is_empty();
 if rgba.len()!=n*n*4{return Err(Error("invalid 3D lighting buffer"))}
 let optical=water_materials.is_some_and(|p|p.values().any(|m|m.kind==MaterialKind::Water));
 if opt.quality==0&&!mist&&!optical{return Ok(LightingMetrics{raster_samples:0,shadow_samples:0,shaded_pixels:0})}
 let mut g=vec![Surface{z:0.,depth:f64::NEG_INFINITY,n:[0.,0.,1.],order:0,water:false};n*n];let mut work=0;let max_work=mesh.scaled_raster_work_limit(MAX_WORK);
 // A separate bit mask keeps ordinary daytime G-buffer memory unchanged.
 let mut emitters=if light==Lighting::Night{vec![false;n*n]}else{Vec::new()};
 if !mesh.dem_surface(){for y in 0..n{for x in 0..n{let p=f.world(x,y,0.);g[y*n+x].depth=(f.u[0]*p[0]+f.u[1]*p[1])*f.sin;}}}
 for (index,t) in mesh.triangles().iter().enumerate().filter(|(_,t)|!t.shadow){
  let v=t.vertices.map(|p|f.project(p));let norm=normal(t.vertices);
  // A classified wetland/soil/forest polygon may share the water layer
  // order. Do not treat it, imported imagery, or explicit emissive surfaces
  // as open water. Ground-profile None is the authoritative default.
  let is_water=optical&&mesh.ground_profile(index)==super::scene_assets::GroundProfile::None&&!mesh.uses_imagery(index)&&water_materials.and_then(|p|p.get(&t.order)).is_some_and(|m|m.kind==MaterialKind::Water);
  let self_emissive=light==Lighting::Night&&mesh.material_surface(index).is_some_and(|s|s.night_emission!=super::building_material::NightEmission::Off);
  raster(v,f.origin,[n,n],&mut work,max_work,mesh.foliage_uv(index),|i,w|{let d=w[0]*v[0][2]+w[1]*v[1][2]+w[2]*v[2][2];let z=w[0]*t.vertices[0][2]+w[1]*t.vertices[1][2]+w[2]*t.vertices[2][2];let old=g[i];if d>old.depth+1e-5||((d-old.depth).abs()<1e-5&&t.order>=old.order){g[i]=Surface{z,depth:d,n:norm,order:t.order,water:is_water};if let Some(tag)=emitters.get_mut(i){*tag=self_emissive;}}})?;
 }
 // Fixed globally aligned light grid; quality and zoom determine texel size
 // independently of metatile extent or triangle density.
 let step_px=(if opt.quality==1{2.}else{1.})*2f64.powi((rect.z as i32-18).max(0));let mut lm=f.m*step_px;
 let mut lo=[i64::MAX;2];let mut hi=[i64::MIN;2];
 let active_shadow=opt.quality>0&&opt.shadow>0&&light.is_daylight();
 let pad=opt.softness as i64+3;
 if active_shadow{loop {
  lo=[i64::MAX;2];hi=[i64::MIN;2];
  for y in 0..n{for x in 0..n{let s=g[y*n+x];if !s.depth.is_finite(){continue}let p=light_xy(f.world(x,y,s.z),lm,sun);for k in 0..2{let q=p[k].floor() as i64;lo[k]=lo[k].min(q-pad);hi[k]=hi[k].max(q+pad);}}}
  if light.is_legacy()||lo[0]>hi[0]||(hi[0]-lo[0]+1).saturating_mul(hi[1]-lo[1]+1)<=MAX_LIGHT_SAMPLES as i64{break}
  lm*=2.;
 }}
 let mut map=Vec::new();let mut dims=[0usize;2];
 if active_shadow&&lo[0]<=hi[0] {
  dims=[(hi[0]-lo[0]+1) as usize,(hi[1]-lo[1]+1) as usize];let count=dims[0].checked_mul(dims[1]).ok_or(Error("3D light map overflow"))?;if count>MAX_LIGHT_SAMPLES{return Err(Error("3D shadow map budget exceeded; reduce quality or zoom out"))}
  map=vec![f32::NEG_INFINITY;count];for (index,t) in mesh.triangles().iter().enumerate().filter(|(_,t)|!t.shadow){
   let v=t.vertices.map(|p|{let q=light_xy(p,lm,sun);[q[0],q[1],p[2]]});
   raster(v,lo,dims,&mut work,max_work,mesh.foliage_uv(index),|i,w|{let z=(w[0]*v[0][2]+w[1]*v[1][2]+w[2]*v[2][2]) as f32;map[i]=map[i].max(z)})?;
  }
 }
 let decode:[f32;256]=std::array::from_fn(|i|{let v=i as f32/255.;if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)}});
 let encode:[u8;4097]=std::array::from_fn(|i|{let v=i as f32/4096.;let s=if v<=0.0031308{12.92*v}else{1.055*v.powf(1./2.4)-0.055};(s*255.).round() as u8});
 let mut shaded=0;let directions=[[-1,0],[1,0],[0,-1],[0,1],[-1,-1],[1,-1],[-1,1],[1,1]];
 let radii:&[i32]=match opt.quality{1=>&[3],2=>&[2,6],_=>&[2,5,10]};
 let query_shadow=|p:[f64;3],normal:[f32;3]|->f32{
  if map.is_empty(){return 1.}let q=light_xy(p,lm,sun);let ix=q[0].floor() as i64;let iy=q[1].floor() as i64;
  let incidence=(normal[0] as f64*sun[0]+normal[1] as f64*sun[1]+normal[2] as f64*sun[2]).abs().max(0.2);let bias=(lm*(0.6+0.6*(1.-incidence)/incidence)).max(0.05);
  let sample=|x:i64,y:i64|{let a=x-lo[0];let b=y-lo[1];if a<0||b<0||a>=dims[0] as i64||b>=dims[1] as i64{return 1.}if f64::from(map[b as usize*dims[0]+a as usize])>p[2]+bias{0.}else{1.}};
  if opt.softness==0{return sample(ix,iy)}
  let r=opt.softness as i64;let mut vis=sample(ix,iy);let mut count=1.;
  for [dx,dy] in directions.iter().take(if opt.quality==1{4}else{8}){vis+=sample(ix+*dx as i64*r,iy+*dy as i64*r);count+=1.;}
  if opt.quality==3&&r>1{for [dx,dy] in directions{vis+=sample(ix+dx as i64*(r/2),iy+dy as i64*(r/2));count+=1.;}}
  vis/count
 };
 if opt.quality>0{for y in 0..n{for x in 0..n{
  let i=y*n+x;let s=g[i];if !s.depth.is_finite()||rgba[i*4+3]==0||emitters.get(i).copied().unwrap_or(false){continue}
  let p=f.world(x,y,s.z);let mut obsc=0f32;let mut samples=0f32;
  if opt.ao>0{for [dx,dy] in directions.iter().take(if opt.quality==1{4}else{8}){let mut horizon=0f64;for rad in radii{
   let nx=x as i32+dx*rad;let ny=y as i32+dy*rad;if nx<0||ny<0||nx>=n as i32||ny>=n as i32{continue}
   let q=g[ny as usize*n+nx as usize];if !q.depth.is_finite(){continue}
   let dz=q.z-s.z;let d=[f64::from(dx*rad)*f.m+f.u[0]*dz*f.tan,-f64::from(dy*rad)*f.m+f.u[1]*dz*f.tan,dz];let l=(d[0]*d[0]+d[1]*d[1]+d[2]*d[2]).sqrt();let dot=(d[0]*s.n[0] as f64+d[1]*s.n[1] as f64+d[2]*s.n[2] as f64-f.m*0.2)/l.max(1e-6);
   // Reject far surfaces; fixed local screen radius plus world-space distance.
   let falloff=(1.-l/(f.m*20.)).clamp(0.,1.);horizon=horizon.max(dot.max(0.)*falloff);
  }obsc+=horizon as f32;samples+=1.;}}
  let ao=1.-(opt.ao as f32/100.)*(obsc/samples.max(1.)).min(1.)*0.85;
  let visibility=query_shadow(p,s.n);let sun=1.-(1.-visibility)*(opt.shadow as f32/100.)*0.72;
  let hemi=(s.n[2]*0.5+0.5).clamp(0.,1.);let factor=opt.ambient as f32/100.;
  // Analytic hemisphere contribution: blue sky, warm ground. This is a
  // modest approximate ambient lift, not multi-bounce GI.
  for c in 0..3{let base=decode[rgba[i*4+c] as usize];let sky=[0.060,0.080,0.11][c];let ground=[0.065,0.052,0.038][c];let ambient=if light==Lighting::Night{0.25}else{1.};let v=(base*sun+base*factor*ambient*(sky*hemi+ground*(1.-hemi)))*ao;rgba[i*4+c]=encode[(v.clamp(0.,1.)*4096.).round() as usize];}
  shaded+=1;
 }}}
 if let Some(materials)=water_materials.filter(|_|optical){apply_water_optics(&g,f,solar,light,materials,rgba);}
 if mist{apply_water_haze(&g,f,solar,water_orders,rgba);}
 Ok(LightingMetrics{raster_samples:work,shadow_samples:map.len(),shaded_pixels:shaded})
}
fn apply_water_optics(g:&[Surface],f:Frame,solar:super::oblique_raster::SolarProfile,light:Lighting,materials:&MaterialPalette,rgba:&mut[u8]){
 let n=f.size;
 let water=g.iter().enumerate().map(|(i,s)|s.water&&s.depth.is_finite()&&rgba[i*4+3]!=0).collect::<Vec<_>>();
 if !water.iter().any(|v|*v){return}
 // Shore proximity to visible non-water surfaces only; not a measured
 // bottom or inferred lake depth. Ignore vertical walls as shore seeds.
 let land=g.iter().enumerate().map(|(i,s)|!s.water&&s.depth.is_finite()&&s.n[2].abs()>0.35&&rgba[i*4+3]!=0).collect::<Vec<_>>();
 let distance=oblique_water::shore_distances(&water,&land,n,n);
 let view=[f.u[0]*f.sin,f.u[1]*f.sin,f.cos];
 for (i,s) in g.iter().enumerate(){if !water[i]{continue}let Some(mat)=materials.get(&s.order)else{continue};
   let p=f.world(i%n,i/n,s.z);
   let shore=oblique_water::shore_factor_with_width(distance[i],f.m,p[1],mat.optical_shelf_m())*mat.shallow_mix();
   let rgb=rgba[i*4..i*4+3].try_into().unwrap_or([0;3]);
   let color=oblique_water::shade(rgb,p,f.m,shore,mat.roughness,mat.normal_strength,solar.direction,view,light.is_daylight());
   rgba[i*4..i*4+3].copy_from_slice(&color);
 }
}
fn apply_water_haze(g:&[Surface],f:Frame,solar:super::oblique_raster::SolarProfile,water_orders:&[u32],rgba:&mut[u8]){
 let n=f.size;let mut nearest=vec![None::<(u16,u16)>;n*n];
 for (i,s) in g.iter().enumerate(){if s.depth.is_finite()&&water_orders.contains(&s.order)&&rgba[i*4+3]!=0{nearest[i]=Some(((i%n)as u16,(i/n)as u16));}}
 let distance=|x:usize,y:usize,p:(u16,u16)|{let dx=x as i32-i32::from(p.0);let dy=y as i32-i32::from(p.1);dx*dx+dy*dy};
 // Two directional sweeps of a bounded nearest-site transform. Halo=32
 // encloses the complete influence radius, including independently cropped tiles.
 for reverse in [false,true]{
    for j in 0..n*n{let i=if reverse{n*n-1-j}else{j};let x=i%n;let y=i/n;
       let neighbors=if reverse{[(1,0),(-1,1),(0,1),(1,1)]}else{[(-1,0),(-1,-1),(0,-1),(1,-1)]};
       let mut best=nearest[i].map_or(1025,|p|distance(x,y,p));
       for (dx,dy) in neighbors{let nx=x as i32+dx;let ny=y as i32+dy;if nx<0||ny<0||nx>=n as i32||ny>=n as i32{continue}
           if let Some(p)=nearest[ny as usize*n+nx as usize]{let d=distance(x,y,p);if d<best&&d<=1024{best=d;nearest[i]=Some(p)}}
       }
    }
 }
 for (i,p) in nearest.into_iter().enumerate(){let Some(p)=p else{continue};if rgba[i*4+3]==0||!g[i].depth.is_finite(){continue}
    let x=i%n;let y=i/n;let d=(distance(x,y,p)as f64).sqrt();let water=g[p.1 as usize*n+p.0 as usize];
    let world=f.world(x,y,g[i].z);let scale=(world[1]/6378137.).cosh();let real_distance=d*f.m/scale;
    let rise=(g[i].z-water.z).max(0.)/scale;
    let a=f64::from(solar.water_haze)*(1.-d/32.).max(0.)*(1.-real_distance/40.).max(0.)*(1.-rise/18.).max(0.);
    let tint=std::array::from_fn::<_,3,_>(|c|f64::from(solar.ambient_rgb[c])*140.+f64::from(solar.direct_rgb[c])*115.+30.);
    for c in 0..3{rgba[i*4+c]=(f64::from(rgba[i*4+c])*(1.-a)+tint[c]*a).round().clamp(0.,255.)as u8;}
 }
}
#[cfg(test)]mod tests{
 use super::*;use crate::engine::oblique_raster as r;
 fn fixture()->Mesh{let mut m=Mesh::default();for (dx,dy) in [(0.,0.),(45.,30.)]{
 let ring=vec![[-30.+dx,-20.+dy],[30.+dx,-20.+dy],[30.+dx,20.+dy],[-30.+dx,20.+dy]];
 let roof=[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]];m.prism(&roof,&[ring],35.,[190,145,100],5).unwrap();
 }m.clear_flat_shadow_geometry();m}
 fn draw(m:&Mesh,rect:TileRect,opt:LightingOptions)->Vec<u8>{let rect=rect.with_halo(32).unwrap();let camera=Camera::new(30,135).unwrap();let mut out=r::render(m,rect,camera,[227,229,206]).unwrap().rgba;apply(m,rect,camera,Lighting::Day,opt,&mut out).unwrap();let n=rect.size();let core=n-64;let mut crop=Vec::new();for y in 0..core{let i=((y+32)*n+32)*4;crop.extend_from_slice(&out[i..i+core*4]);}crop}
 #[test]fn explicit_water_optics_keep_geometry_mask_and_shore_tint(){
  use super::super::oblique_pbr::{PbrMaterial,MaterialKind,MaterialPalette};
  let mut m=Mesh::default();
  let rect=TileRect::new(14,1<<13,(1<<13)-1,1).unwrap().with_halo(oblique_water::SHORE_HALO_PX).unwrap();
  let f=Frame::new(rect,Camera::new(0,135).unwrap());
  let n=rect.size();let p=|x:usize,y:usize|f.world(x,y,0.);
  let v=[p(80,0),p(n-1,0),p(n-1,n-1),p(80,n-1)];
  for tri in [[v[0],v[1],v[2]],[v[0],v[2],v[3]]]{m.triangle(tri,[55,95,115],2,true).unwrap();}
  let cam=Camera::new(0,135).unwrap();let orig=r::render(&m,rect,cam,[180,160,110]).unwrap().rgba;
  let mut out=orig.clone();let palette=MaterialPalette::from([(2,PbrMaterial::preset(MaterialKind::Water))]);
  apply_with_water_materials(&m,rect,cam,Lighting::Day,LightingOptions::default(),&[2],Some(&palette),&mut out).unwrap();
  let pixel=|x:usize,y:usize|4*(y*n+x);
  let ground=pixel(20,100);assert_eq!(&out[ground..ground+4],&orig[ground..ground+4]);
  let coastal=pixel(81,100);let offshore=pixel(200,100);assert!(out[coastal+1]>out[offshore+1]+10);
  assert_ne!(&out[offshore..offshore+3],&orig[offshore..offshore+3]);
  assert!(out.chunks_exact(4).zip(orig.chunks_exact(4)).all(|(a,b)|a[3]==b[3]));
 }
 #[test]fn leaf_alpha_holes_do_not_occlude_secondary_depth_or_shadows(){
  use super::super::oblique_raster::Triangle;
  let v=[[-30.,-30.,40.],[30.,-30.,40.],[0.,30.,40.]];
  let mut hole=fixture();let card=Triangle{vertices:v,color:[255;3],order:9,lit:false,shadow:false};hole.add_foliage(card,[[0.001,0.001];3]).unwrap();
  let plain=fixture();let rect=TileRect::new(19,(1<<18)-1,(1<<18)-1,2).unwrap();
  let opt=LightingOptions{quality:3,ambient:40,ao:90,shadow:90,softness:2};
  assert_eq!(draw(&plain,rect,opt),draw(&hole,rect,opt));
  let p=super::super::scene_assets::leaf_texture().enumerate_pixels().find(|(_,_,p)|p[3]==255&&p[1]>40).unwrap();
  let uv=[(p.0 as f32+0.5)/512.,(p.1 as f32+0.5)/512.];
  let mut opaque=fixture();opaque.add_foliage(card,[uv;3]).unwrap();assert_ne!(draw(&plain,rect,opt),draw(&opaque,rect,opt));
 }
 #[test]fn dawn_and_sunset_have_opposite_physical_shadows_and_local_water_only(){
  let mut m=Mesh::default();let ground=[[-500.,-500.],[500.,-500.],[500.,500.],[-500.,500.]];
  for v in [[ground[0],ground[1],ground[2]],[ground[0],ground[2],ground[3]]]{m.triangle(v.map(|p|[p[0],p[1],0.]),[180;3],1,true).unwrap();}
  let water=[[-140.,-90.],[-30.,-90.],[-30.,90.],[-140.,90.]];
  for v in [[water[0],water[1],water[2]],[water[0],water[2],water[3]]]{m.triangle(v.map(|p|[p[0],p[1],0.]),[60,100,140],2,true).unwrap();}
  let ring=vec![[-10.,-10.],[10.,-10.],[10.,10.],[-10.,10.]];let roof=[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]];
  m.prism(&roof,&[ring],20.,[180;3],3).unwrap();m.clear_flat_shadow_geometry();
  let rect=TileRect::new(19,(1<<18)-1,(1<<18)-1,2).unwrap().with_halo(32).unwrap();
  let cam=Camera::new(0,0).unwrap();let center=rect.size()/2;
  for light in [Lighting::Dawn,Lighting::Sunset]{
    let base=r::render_with_quality(&m,rect,cam,[180;3],light,1).unwrap().rgba;
    let mut shadow=base.clone();let opt=LightingOptions{quality:1,ambient:0,ao:0,shadow:100,softness:0};
    apply(&m,rect,cam,light,opt,&mut shadow).unwrap();
    let mpp=metres_per_pixel(rect.z);let x=((center as f64-light.solar().direction[0]/light.solar().direction[2]*10./mpp).round())as usize;
    let y=((center as f64+light.solar().direction[1]/light.solar().direction[2]*10./mpp).round())as usize;
    let i=(y*rect.size()+x)*4;assert!(shadow[i]<base[i],"shadow must follow selected direction");
    let mut mist=base.clone();apply_with_water(&m,rect,cam,light,LightingOptions::default(),&[2],&mut mist).unwrap();
    let mut no=base.clone();apply_with_water(&m,rect,cam,light,LightingOptions::default(),&[99],&mut no).unwrap();assert_eq!(no,base);
    let far=(center*rect.size()+center+150)*4;assert_eq!(&mist[far..far+4],&base[far..far+4]);assert_ne!(mist,base);
  }
  assert!(Lighting::Bright.solar().direction[2]>Lighting::Day.solar().direction[2]);
  assert!(Lighting::Dawn.solar().direction[0]*Lighting::Sunset.solar().direction[0]<0.);
  assert!(Lighting::from_name("bad").is_err());
 }
 #[test]fn real_occluders_and_pcf_change_render(){
 let m=fixture();let a=1<<18;let rect=TileRect::new(19,a-1,a-1,2).unwrap();
 let base=draw(&m,rect,LightingOptions{quality:1,ambient:0,ao:0,shadow:0,softness:0});
 let hard=draw(&m,rect,LightingOptions{quality:3,ambient:0,ao:0,shadow:100,softness:0});
 let soft=draw(&m,rect,LightingOptions{quality:3,ambient:0,ao:0,shadow:100,softness:4});
 let ao=draw(&m,rect,LightingOptions{quality:3,ambient:0,ao:100,shadow:0,softness:0});
 assert_ne!(base,hard);assert_ne!(hard,soft);assert_ne!(base,ao);
 let dark=|v:&Vec<u8>|base.chunks_exact(4).zip(v.chunks_exact(4)).filter(|(a,b)|b[0]+5<a[0]).count();
 assert!(dark(&hard)>100);assert!(dark(&ao)>10);
 }
 #[test]fn independently_rendered_siblings_match_lighting_metatile(){
 let m=fixture();let a=1<<18;let opt=LightingOptions{quality:2,ambient:70,ao:90,shadow:80,softness:3};let big=draw(&m,TileRect::new(19,a-1,a-1,2).unwrap(),opt);
 for dy in 0..2{for dx in 0..2{let small=draw(&m,TileRect::new(19,a-1+dx,a-1+dy,1).unwrap(),opt);for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big[start..start+1024],&small[y*1024..(y+1)*1024])}}}
 }
}
