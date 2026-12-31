//! Bounded XYZ mesh export as glTF 2.0 and an OGC 3D Tiles 1.1 leaf. Geometry
//! is clipped in Web Mercator before conversion to WGS84 ECEF/ENU metres.
//! Elevation is the scene's existing relative height; orthometric DEM heights
//! are not independently corrected to ellipsoid heights by this exporter.
use super::oblique_raster::{Mesh,Point3};
use serde_json::{json,Value};
use anyhow::{bail,Result};
const R:f64=6_378_137.;
const E2:f64=0.0066943799901413165;
const MAX_VERTICES:usize=900_000;

fn to_lonlat(x:f64,y:f64)->(f64,f64){(x/R,(y/R).sinh().atan())}
fn ecef(lon:f64,lat:f64,h:f64)->Point3{
 let (s,c)=lat.sin_cos(); let (sl,cl)=lon.sin_cos();let n=R/(1.-E2*s*s).sqrt();
 [(n+h)*c*cl,(n+h)*c*sl,(n*(1.-E2)+h)*s]
}
fn dot(a:Point3,b:Point3)->f64{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
fn minus(a:Point3,b:Point3)->Point3{[a[0]-b[0],a[1]-b[1],a[2]-b[2]]}
struct Frame {origin:Point3,e:Point3,n:Point3,u:Point3}
impl Frame{
 fn new(b:[f64;4])->Self{
  let (lon,lat)=to_lonlat((b[0]+b[2])*0.5,(b[1]+b[3])*0.5); let (sl,cl)=lon.sin_cos();let(s,c)=lat.sin_cos();
  Self{origin:ecef(lon,lat,0.),e:[-sl,cl,0.],n:[-s*cl,-s*sl,c],u:[c*cl,c*sl,s]}
 }
 fn point(&self,p:Point3)->Point3{let(lon,lat)=to_lonlat(p[0],p[1]);let v=minus(ecef(lon,lat,p[2]*lat.cos()),self.origin);[dot(v,self.e),dot(v,self.u),-dot(v,self.n)]}
 fn transform(&self)->[f64;16]{let [a,b,c]=self.e;let [d,e,f]=self.n;let [g,h,i]=self.u;let[x,y,z]=self.origin;[a,b,c,0.,d,e,f,0.,g,h,i,0.,x,y,z,1.]}
}
fn clip(v:[Point3;3],b:[f64;4])->Vec<Point3>{
 let mut poly=v.to_vec();for(axis,edge,sign)in [(0,b[0],1.),(0,b[2],-1.),(1,b[1],1.),(1,b[3],-1.)]{
  let mut out=Vec::new();if poly.is_empty(){break}let mut a=*poly.last().unwrap();let mut ai=(a[axis]-edge)*sign>=0.;
  for p in poly{let pi=(p[axis]-edge)*sign>=0.;if ai!=pi{let f=(edge-a[axis])/(p[axis]-a[axis]);let mut q=[0.;3];for j in 0..3{q[j]=a[j]+(p[j]-a[j])*f}q[axis]=edge;out.push(q)}if pi{out.push(p)}a=p;ai=pi;}poly=out;
 }poly
}
fn normal(v:[Point3;3])->Option<Point3>{let a=minus(v[1],v[0]);let b=minus(v[2],v[0]);let n=[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];let l=dot(n,n).sqrt();(l>1e-10).then(||n.map(|x|x/l))}
fn linear(v:u8)->f32{let s=v as f32/255.;if s<=0.04045{s/12.92}else{((s+0.055)/1.055).powf(2.4)}}
fn align(b:&mut Vec<u8>,pad:u8){while b.len()%4!=0{b.push(pad)}}
fn push32(b:&mut Vec<u8>,n:u32){b.extend_from_slice(&n.to_le_bytes())}
pub struct Export {pub glb:Vec<u8>,pub tileset:Value,pub triangles:usize}
pub fn export(mesh:&Mesh,bounds:[f64;4],content_uri:&str)->Result<Export>{export_with_reference(mesh,bounds,content_uri,0.)}
pub fn export_with_reference(mesh:&Mesh,bounds:[f64;4],content_uri:&str,reference_m:f64)->Result<Export>{
 if bounds.iter().any(|v|!v.is_finite())||bounds[0]>=bounds[2]||bounds[1]>=bounds[3]||(bounds[2]-bounds[0])>50_000.||(bounds[3]-bounds[1])>50_000.{bail!("invalid or oversized live 3D region")}
 let frame=Frame::new(bounds);
 if !reference_m.is_finite(){bail!("invalid scene reference elevation")}
 // Restore source-wide physical reference in the geospatial transform,
 // retaining local relative vertices and their precision. No geoid correction.
 let mut transform=frame.transform();for i in 0..3{transform[12+i]+=frame.u[i]*reference_m;}let mut pos=Vec::new();let mut norms=Vec::new();let mut colors=Vec::new();let(mut lo,mut hi)=([f64::INFINITY;3],[f64::NEG_INFINITY;3]);
 for t in mesh.triangles().iter().filter(|t|!t.shadow){let p=clip(t.vertices,bounds);for i in 1..p.len().saturating_sub(1){let mut v=[frame.point(p[0]),frame.point(p[i]),frame.point(p[i+1])];
  // Match renderer layering for coplanar, unlit cartographic fills and road
  // strips. Offset only those display surfaces (max 2.56 m for 128 layers);
  // lit building/terrain geometry retains its measured height. A tiny offset
  // avoids depth ambiguity in standards-compliant 3D Tiles clients.
  if !t.lit{for q in &mut v{q[1]+=f64::from(t.order.min(128))*0.02;}}
  let Some(n)=normal(v)else{continue};
  if pos.len()/12+3>MAX_VERTICES{bail!("live 3D vertex budget exceeded; zoom in")}
  for xyz in v{for j in 0..3{let f=xyz[j] as f32;lo[j]=lo[j].min(f as f64);hi[j]=hi[j].max(f as f64);pos.extend(f.to_le_bytes());norms.extend((n[j]as f32).to_le_bytes());colors.extend(linear(t.color[j]).to_le_bytes());}}
 }}
 let count=pos.len()/12;if count==0{bail!("region has no supported 3D geometry")}
 let offset_n=pos.len();let offset_c=offset_n+norms.len();pos.extend(norms);pos.extend(colors);
 let root=json!({"asset":{"version":"2.0","generator":"RustMap Studio · live experimental 3D"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"COLOR_0":2},"material":0}]}],"materials":[{"doubleSided":true,"pbrMetallicRoughness":{"baseColorFactor":[1,1,1,1],"metallicFactor":0,"roughnessFactor":0.9}}],"buffers":[{"byteLength":pos.len()}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":offset_n,"target":34962},{"buffer":0,"byteOffset":offset_n,"byteLength":offset_c-offset_n,"target":34962},{"buffer":0,"byteOffset":offset_c,"byteLength":pos.len()-offset_c,"target":34962}],"accessors":[{"bufferView":0,"componentType":5126,"count":count,"type":"VEC3","min":lo,"max":hi},{"bufferView":1,"componentType":5126,"count":count,"type":"VEC3"},{"bufferView":2,"componentType":5126,"count":count,"type":"VEC3"}],"extras":{"verticalReference":"source-relative vertices, source elevation reference restored in tileset; no independent ellipsoid datum correction","referenceMetres":reference_m}});
 let mut metadata=serde_json::to_vec(&root)?;align(&mut metadata,b' ');align(&mut pos,0);let mut glb=Vec::with_capacity(28+metadata.len()+pos.len());glb.extend(b"glTF");push32(&mut glb,2);push32(&mut glb,(28+metadata.len()+pos.len())as u32);push32(&mut glb,metadata.len()as u32);glb.extend(b"JSON");glb.extend(metadata);push32(&mut glb,pos.len()as u32);glb.extend(b"BIN\0");glb.extend(pos);
 // glTF Y-up -> 3D Tiles Z-up rotates local South into negative North.
 let center=[(hi[0]+lo[0])*0.5,-(hi[2]+lo[2])*0.5,(hi[1]+lo[1])*0.5];let half=[(hi[0]-lo[0])*0.5,(hi[2]-lo[2])*0.5,(hi[1]-lo[1])*0.5].map(|v|v.max(0.01));
 let tileset=json!({"asset":{"version":"1.1"},"geometricError":0,"root":{"boundingVolume":{"box":[center[0],center[1],center[2],half[0],0,0,0,half[1],0,0,0,half[2]]},"transform":transform,"geometricError":0,"refine":"REPLACE","content":{"uri":content_uri}}});
 Ok(Export{glb,tileset,triangles:count/3})
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn clips_and_exports_valid_glb(){let mut m=Mesh::default();m.triangle([[-10.,0.,0.],[8.,0.,0.],[0.,12.,4.]],[180,120,0],1,true).unwrap();let a=export(&m,[-5.,-5.,5.,5.],"model.glb").unwrap();assert_eq!(&a.glb[..4],b"glTF");assert_eq!(u32::from_le_bytes(a.glb[8..12].try_into().unwrap())as usize,a.glb.len());assert!(a.triangles>=2);assert_eq!(a.tileset["asset"]["version"],"1.1");assert_eq!(a.tileset["root"]["transform"][12],R);assert!(export(&m,[-1e6,-1e6,1e6,1e6],"model.glb").is_err());}
 #[test]fn height_in_metres_at_latitude(){let y=R*(45f64.to_radians().tan().asinh());let f=Frame::new([-10.,y-10.,10.,y+10.]);let p=f.point([0.,y,100./45f64.to_radians().cos()]);assert!((p[1]-100.).abs()<1e-6);assert!(p[0].abs()<1e-6&&p[2].abs()<1e-6);}
}
