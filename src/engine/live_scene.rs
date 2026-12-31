//! Bounded XYZ mesh export as glTF 2.0 and an OGC 3D Tiles 1.1 leaf. Geometry
//! is clipped in Web Mercator before conversion to WGS84 ECEF/ENU metres.
//! Elevation is the scene's existing relative height; orthometric DEM heights
//! are not independently corrected to ellipsoid heights by this exporter.
use super::oblique_raster::{Mesh,Point3};
use serde_json::{json,Value};
use anyhow::{bail,Result};
use std::collections::BTreeMap;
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
/// A conservative integral mask for shared normal/opaque roof textures.
/// With partial alpha, roof colors need the regular per-color baked texture;
/// never silently paint a NoData cell black. Include a small filter halo.
struct OpaqueCoverage{n:usize,bounds:[f64;4],prefix:Vec<u32>}
impl OpaqueCoverage{
 fn new(im:&super::oblique_imagery::ImageryGrid)->Self{
  let n=im.window.size as usize;let stride=n+1;let mut prefix=vec![0;stride*stride];
  for y in 0..n{let mut row=0;for x in 0..n{row+=u32::from(im.rgba()[(y*n+x)*4+3]!=255);prefix[(y+1)*stride+x+1]=prefix[y*stride+x+1]+row;}}
  Self{n,bounds:im.window.bounds,prefix}
 }
 fn covered(&self,t:&super::oblique_raster::Triangle)->bool{
  let [a,b,c,d]=self.bounds;let [mut lo,mut hi]=[[f64::INFINITY;2],[f64::NEG_INFINITY;2]];
  for p in t.vertices{let uv=[(p[0]-a)/(c-a),(d-p[1])/(d-b)];for i in 0..2{lo[i]=lo[i].min(uv[i]);hi[i]=hi[i].max(uv[i]);}}
  if lo.iter().any(|v|*v<0.)||hi.iter().any(|v|*v>1.){return false}
  let l=lo.map(|v|((v*self.n as f64).floor()as i64-4).max(0)as usize);
  let h=hi.map(|v|((v*self.n as f64).ceil()as usize+4).min(self.n));
  let stride=self.n+1;let at=|x:usize,y:usize|self.prefix[y*stride+x]as i64;
  at(h[0],h[1])-at(l[0],h[1])-at(h[0],l[1])+at(l[0],l[1])==0
 }
}
pub struct Export {pub glb:Vec<u8>,pub tileset:Value,pub triangles:usize}
pub fn export(mesh:&Mesh,bounds:[f64;4],content_uri:&str)->Result<Export>{export_with_reference(mesh,bounds,content_uri,0.)}
pub fn export_with_reference(mesh:&Mesh,bounds:[f64;4],content_uri:&str,reference_m:f64)->Result<Export>{
 if bounds.iter().any(|v|!v.is_finite())||bounds[0]>=bounds[2]||bounds[1]>=bounds[3]||(bounds[2]-bounds[0])>50_000.||(bounds[3]-bounds[1])>50_000.{bail!("invalid or oversized live 3D region")}
 let frame=Frame::new(bounds);
 if !reference_m.is_finite(){bail!("invalid scene reference elevation")}
 // Restore source-wide physical reference in the geospatial transform,
 // retaining local relative vertices and their precision. No geoid correction.
 let mut transform=frame.transform();for i in 0..3{transform[12+i]+=frame.u[i]*reference_m;}
 // Keep physical geometry in the ordinary primitive and explicitly separate
 // cartography ground layers. This avoids treating every lit primitive as a
 // physical object: DEM draping deliberately marks overlays lit for shading.
 // Standard glTF readers need no proprietary extension to retain layer order.
 let mut groups:BTreeMap<(Option<u32>,Option<[u8;3]>),Vec<_>>=BTreeMap::new();
 // Existing ground textures take precedence. Roof variants can have hundreds
 // of paint colors, so share a source texture only for genuinely opaque
 // normal imagery; otherwise preserve paint with bounded per-color textures.
 let mut texture_colors:std::collections::BTreeSet<[u8;3]>=mesh.triangles().iter().enumerate()
  .filter(|(index,t)|!t.shadow&&mesh.uses_imagery(*index)&&!mesh.is_roof(*index)).map(|(_,t)|t.color).collect();
 let coverage=mesh.imagery().filter(|im|mesh.imagery_roofs()&&im.opacity==100&&im.blend==super::oblique_imagery::ImageryBlend::Normal).map(OpaqueCoverage::new);
 let(mut roof_imagery_triangles,mut roof_budget_omitted)=(0usize,0usize);
 for (index,t) in mesh.triangles().iter().enumerate(){if !t.shadow{
  let draped=mesh.is_draped(index)||!t.lit;
  let mut image_color=mesh.uses_imagery(index).then_some(t.color);
  if mesh.is_roof(index)&&image_color.is_some(){
   // Shared normal/opaque texture is independent of fallback paint across
   // the covered roof. Masked/partial/multiply keeps its original color.
   let color=if coverage.as_ref().is_some_and(|c|c.covered(t)){[174,168,158]}else{t.color};
   if texture_colors.contains(&color)||texture_colors.len()<24{texture_colors.insert(color);image_color=Some(color);roof_imagery_triangles+=1;}
   else{image_color=None;roof_budget_omitted+=1;}
  }
  groups.entry((draped.then_some(t.order.min(128)),image_color)).or_default().push(t);
 }}
 let mut buffer=Vec::new();let mut views=Vec::new();let mut accessors=Vec::new();let mut primitives=Vec::new();let mut materials=Vec::new();let mut images=Vec::new();let mut textures=Vec::new();let mut image_by_color:BTreeMap<[u8;3],usize>=BTreeMap::new();let mut image_bytes=0usize;
 let(mut lo,mut hi)=([f64::INFINITY;3],[f64::NEG_INFINITY;3]);let mut count=0usize;
 for ((order,image_color),group) in groups{
  let mut pos=Vec::new();let mut norms=Vec::new();let mut colors=Vec::new();let mut uv=Vec::new();let(mut group_lo,mut group_hi)=([f64::INFINITY;3],[f64::NEG_INFINITY;3]);
  // Stable per saved-layer rank, not per-tile compacted rank: adjacent tiles
  // receive the same centimetre-scale display separation on shared seams.
  // Base terrain, foundations, roofs and rigid models receive no offset.
  let bias=order.map_or(0.,|o|f64::from(o)*0.02);
  for t in group{let p=clip(t.vertices,bounds);for i in 1..p.len().saturating_sub(1){
   let mut v=[frame.point(p[0]),frame.point(p[i]),frame.point(p[i+1])];
   if bias!=0.{for q in &mut v{q[1]+=bias;}}
   let Some(n)=normal(v)else{continue};
   if count+3>MAX_VERTICES{bail!("live 3D vertex budget exceeded; zoom in")};count+=3;
   for (vertex,xyz) in v.into_iter().enumerate(){if image_color.is_some(){let q=[p[0],p[i],p[i+1]][vertex];for u in mesh.imagery().expect("group texture").uv(q[0],q[1]){uv.extend(u.to_le_bytes());}}for j in 0..3{let f=xyz[j] as f32;group_lo[j]=group_lo[j].min(f as f64);group_hi[j]=group_hi[j].max(f as f64);pos.extend(f.to_le_bytes());norms.extend((n[j]as f32).to_le_bytes());colors.extend(if image_color.is_some(){1f32}else{linear(t.color[j])}.to_le_bytes());}}
  }}
  let n=pos.len()/12;if n==0{continue}
  for j in 0..3{lo[j]=lo[j].min(group_lo[j]);hi[j]=hi[j].max(group_hi[j]);}
  let first=accessors.len();
  for (i,data) in [pos,norms,colors].into_iter().enumerate(){
   let view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":data.len(),"target":34962}));buffer.extend(data);
   let mut accessor=json!({"bufferView":view,"componentType":5126,"count":n,"type":"VEC3"});
   if i==0{accessor["min"]=json!(group_lo);accessor["max"]=json!(group_hi)}accessors.push(accessor);
  }
  let mat=materials.len();let mut material=json!({"doubleSided":true,"pbrMetallicRoughness":{"baseColorFactor":[1,1,1,1],"metallicFactor":0,"roughnessFactor":0.9}});
  if let Some(o)=order{material["extras"]=json!({"rustmapDrapeOrder":o,"displayElevationBiasMetres":bias});}
  let mut attrs=json!({"POSITION":first,"NORMAL":first+1,"COLOR_0":first+2});
  if let Some(color)=image_color{
   let uv_view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":uv.len(),"target":34962}));buffer.extend(uv);
   let uv_accessor=accessors.len();accessors.push(json!({"bufferView":uv_view,"componentType":5126,"count":n,"type":"VEC2"}));attrs["TEXCOORD_0"]=json!(uv_accessor);
   let tex=if let Some(&v)=image_by_color.get(&color){v}else{
    let im=mesh.imagery().expect("group texture");
    // Opaque preblend retains the original paint under NoData and preserves
    // normal/multiply semantics without duplicate/z-fighting geometry.
    if image_by_color.len()>=24{bail!("live imagery material budget exceeded; use fewer ground paint colors")}
    let size=im.window.size;let rgb=image::RgbImage::from_raw(size,size,im.baked_rgb(color)).ok_or_else(||anyhow::anyhow!("invalid imagery texture"))?;
    let rgb=if size>512{image::imageops::resize(&rgb,512,512,image::imageops::FilterType::Triangle)}else{rgb};
    let mut encoded=Vec::new();use image::ImageEncoder;image::codecs::png::PngEncoder::new(&mut encoded).write_image(rgb.as_raw(),rgb.width(),rgb.height(),image::ExtendedColorType::Rgb8)?;
    image_bytes+=encoded.len();if image_bytes>24*1024*1024{bail!("live imagery byte budget exceeded")}
    let view=views.len();views.push(json!({"buffer":0,"byteOffset":buffer.len(),"byteLength":encoded.len()}));buffer.extend(encoded);align(&mut buffer,0);
    let tex=textures.len();images.push(json!({"bufferView":view,"mimeType":"image/png"}));textures.push(json!({"source":tex,"sampler":0}));image_by_color.insert(color,tex);tex
   };
   material["pbrMetallicRoughness"]["baseColorTexture"]=json!({"index":tex,"texCoord":0});
  }
  materials.push(material);primitives.push(json!({"attributes":attrs,"material":mat}));
 }
 if count==0{bail!("region has no supported 3D geometry")}
 let mut root=json!({"asset":{"version":"2.0","generator":"RustMap Studio · live experimental 3D"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":primitives}],"materials":materials,"buffers":[{"byteLength":buffer.len()}],"bufferViews":views,"accessors":accessors,"extras":{"verticalReference":"source-relative vertices, source elevation reference restored in tileset; no independent ellipsoid datum correction","referenceMetres":reference_m,"cartographicDisplayBias":"2 centimetres per saved layer rank; none for physical terrain and raised objects"}});
 if !textures.is_empty(){root["images"]=json!(images);root["textures"]=json!(textures);root["samplers"]=json!([{"magFilter":9729,"minFilter":9987,"wrapS":33071,"wrapT":33071}]);root["extras"]["imagery"]=json!("georeferenced raster projected on measured terrain; optional source-colored roofs; not synthetic satellite");}
 if mesh.imagery_roofs(){root["extras"]["roofImagery"]=json!({"requested":true,"texturedSourceTriangles":roof_imagery_triangles,"materialBudgetOmittedSourceTriangles":roof_budget_omitted});}
 let mut pos=buffer;
 let mut metadata=serde_json::to_vec(&root)?;align(&mut metadata,b' ');align(&mut pos,0);let mut glb=Vec::with_capacity(28+metadata.len()+pos.len());glb.extend(b"glTF");push32(&mut glb,2);push32(&mut glb,(28+metadata.len()+pos.len())as u32);push32(&mut glb,metadata.len()as u32);glb.extend(b"JSON");glb.extend(metadata);push32(&mut glb,pos.len()as u32);glb.extend(b"BIN\0");glb.extend(pos);
 // glTF Y-up -> 3D Tiles Z-up rotates local South into negative North.
 let center=[(hi[0]+lo[0])*0.5,-(hi[2]+lo[2])*0.5,(hi[1]+lo[1])*0.5];let half=[(hi[0]-lo[0])*0.5,(hi[2]-lo[2])*0.5,(hi[1]-lo[1])*0.5].map(|v|v.max(0.01));
 let tileset=json!({"asset":{"version":"1.1"},"geometricError":0,"root":{"boundingVolume":{"box":[center[0],center[1],center[2],half[0],0,0,0,half[1],0,0,0,half[2]]},"transform":transform,"geometricError":0,"refine":"REPLACE","content":{"uri":content_uri}}});
 Ok(Export{glb,tileset,triangles:count/3})
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn clips_and_exports_valid_glb(){let mut m=Mesh::default();m.triangle([[-10.,0.,0.],[8.,0.,0.],[0.,12.,4.]],[180,120,0],1,true).unwrap();let a=export(&m,[-5.,-5.,5.,5.],"model.glb").unwrap();assert_eq!(&a.glb[..4],b"glTF");assert_eq!(u32::from_le_bytes(a.glb[8..12].try_into().unwrap())as usize,a.glb.len());assert!(a.triangles>=2);assert_eq!(a.tileset["asset"]["version"],"1.1");assert_eq!(a.tileset["root"]["transform"][12],R);assert!(export(&m,[-1e6,-1e6,1e6,1e6],"model.glb").is_err());}
 #[test]fn drape_layer_order_does_not_move_physical_meshes(){
  use super::super::oblique_raster::Triangle;
  let mut m=Mesh::default();let v=[[0.,0.,4.],[1.,0.,4.],[0.,1.,4.]];
  m.triangle(v,[50;3],9,true).unwrap();
  for order in [1,8]{m.add_draped(Triangle{vertices:v,color:[90;3],order,lit:true,shadow:false}).unwrap()}
  let a=export(&m,[-2.,-2.,2.,2.],"model.glb").unwrap();
  let jlen=u32::from_le_bytes(a.glb[12..16].try_into().unwrap())as usize;let j:Value=serde_json::from_slice(&a.glb[20..20+jlen]).unwrap();
  let p=j["meshes"][0]["primitives"].as_array().unwrap();assert_eq!(p.len(),3);assert_eq!(a.triangles,3);
  let y=|i:usize|j["accessors"][p[i]["attributes"]["POSITION"].as_u64().unwrap()as usize]["max"][1].as_f64().unwrap();
  assert!((y(0)-4.).abs()<1e-5);assert!((y(1)-y(0)-0.02).abs()<1e-5);assert!((y(2)-y(0)-0.16).abs()<1e-5);
  assert!(j["materials"][0]["extras"].is_null());assert_eq!(j["materials"][2]["extras"]["rustmapDrapeOrder"],8);
  assert_eq!(m.triangles()[0].vertices,v);assert_eq!(m.triangles()[2].vertices,v);
  let bbox=&a.tileset["root"]["boundingVolume"]["box"];assert!((bbox[2].as_f64().unwrap()+bbox[11].as_f64().unwrap()-y(2)).abs()<1e-5);
 }
 #[test]fn imagery_preserves_geometry_and_exports_texture_only_for_ground(){
  use super::super::oblique_imagery::{ImageryBlend,ImageryGrid,ImageryWindow};
  let mut m=Mesh::default();m.set_dem_surface(true);
  m.triangle([[-10.,-10.,0.],[10.,-10.,0.],[0.,10.,0.]],[100;3],0,true).unwrap();
  m.triangle([[-2.,-2.,4.],[2.,-2.,4.],[0.,2.,4.]],[200;3],1,true).unwrap();
  let plain=export(&m,[-10.,-10.,10.,10.],"model.glb").unwrap();
  let grid=ImageryGrid::new(ImageryWindow{bounds:[-10.,-10.,10.,10.],size:2},vec![255;16],80,ImageryBlend::Normal).unwrap();m.set_imagery(grid);
  let textured=export(&m,[-10.,-10.,10.,10.],"model.glb").unwrap();
  assert_eq!(textured.triangles,plain.triangles);assert_eq!(textured.tileset,plain.tileset);
  let n=u32::from_le_bytes(textured.glb[12..16].try_into().unwrap())as usize;
  let j:Value=serde_json::from_slice(&textured.glb[20..20+n]).unwrap();
  assert_eq!(j["images"].as_array().unwrap().len(),1);assert_eq!(j["textures"].as_array().unwrap().len(),1);
  let p=j["meshes"][0]["primitives"].as_array().unwrap();
  assert_eq!(p.iter().filter(|v|!v["attributes"]["TEXCOORD_0"].is_null()).count(),1);
 }
 #[test]fn height_in_metres_at_latitude(){let y=R*(45f64.to_radians().tan().asinh());let f=Frame::new([-10.,y-10.,10.,y+10.]);let p=f.point([0.,y,100./45f64.to_radians().cos()]);assert!((p[1]-100.).abs()<1e-6);assert!(p[0].abs()<1e-6&&p[2].abs()<1e-6);}
}
