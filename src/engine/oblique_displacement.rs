//! Optional, synthetic **geometric** material relief on supplied-height
//! building roof facets. Actual licensed height-channel samples modify mesh
//! vertices, unlike parallax shading. Every original triangle boundary is
//! pinned exactly; no displacement is applied to measured terrain, imagery,
//! alpha cards, estimated buildings, or walls. Opt-in bounded transaction.
use super::{building_material::{BuildingMaterial,MaterialSurface},oblique_raster::{Error,Mesh,Point3,Triangle,MAX_TRIANGLES}};
const MAX_ADDED_TRIANGLES:usize=48_000;
pub const MAX_RELIEF_CM:u8=30;
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct ReliefReport{pub source_faces:usize,pub added_triangles:usize,pub subdiv:usize}
type UV=[f32;2];
#[derive(Clone,Copy)]
struct Face {surface:MaterialSurface,layer:usize,amplitude:f64}
fn cross(a:Point3,b:Point3)->Point3{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn sub(a:Point3,b:Point3)->Point3{std::array::from_fn(|i|a[i]-b[i])}
fn dist2(a:Point3,b:Point3)->f64{(a[0]-b[0]).hypot(a[1]-b[1])}
fn scale(north:f64)->f64{(north/6_378_137.).cosh()}
fn subdiv_at(z:u8)->usize{match z{19=>3,20=>4,21=>6,22=>8,_=>0}}
fn face(mesh:&Mesh,i:usize,n:usize,cm:u8)->Option<Face>{
 let t=*mesh.triangles().get(i)?;
 if t.shadow||!mesh.is_roof(i)||mesh.is_draped(i)||mesh.uses_imagery(i)||mesh.foliage_uv(i).is_some(){return None}
 let depth=mesh.roof_relief_depth(i)?;
 let surface=*mesh.material_surface(i)?;
 // Use exact compatible height channels in the existing licensed CPU/GPU atlas.
 let layer=match surface.kind{BuildingMaterial::Tiles=>2,BuildingMaterial::Concrete=>4,_=>return None};
 if !surface.strength.is_finite()||surface.strength<=0.||surface.uv.iter().flatten().any(|v|!v.is_finite()){return None}
 let [a,b,c]=t.vertices;let normal=cross(sub(b,a),sub(c,a));let len=normal[0].hypot(normal[1]).hypot(normal[2]);
 if len<=1e-8||normal[2]/len<0.6{return None} // no near-vertical roofs or degenerate faces
 let longest=dist2(a,b).max(dist2(b,c)).max(dist2(c,a));if longest<=1e-8{return None}
 let latitude=scale((a[1]+b[1]+c[1])/3.);
 // Cap vertical displacement as a fraction of the smallest horizontal
 // subdivision altitude; avoids extreme slopes/folds in tiny source faces.
 let altitude=(normal[2].abs()/longest)/latitude/n as f64;
 let amplitude=(f64::from(cm)/100.).min(depth).min(altitude*0.28);
 if amplitude<0.001{return None}
 Some(Face{surface,layer,amplitude})
}
fn cmp(a:Point3,b:Point3)->std::cmp::Ordering{a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).then(a[2].total_cmp(&b[2]))}
fn bary_point(v:[Point3;3],w:[usize;3],n:usize)->Point3{
 // Exact original vertices and canonical edge arithmetic, invariant to
 // adjacent triangles' opposite winding and independent of requested XYZ.
 if let Some(i)=w.iter().position(|k|*k==n){return v[i]}
 if let Some(k)=w.iter().position(|k|*k==0){
  let(mut a,mut b)=((k+1)%3,(k+2)%3);
  if cmp(v[a],v[b]).is_gt(){std::mem::swap(&mut a,&mut b);}
  let t=w[b]as f64/n as f64;return std::array::from_fn(|i|v[a][i]+(v[b][i]-v[a][i])*t)
 }
 std::array::from_fn(|i|(0..3).map(|k|v[k][i]*w[k]as f64).sum::<f64>()/n as f64)
}
fn uv_at(uv:[UV;3],w:[usize;3],n:usize)->UV{
 if let Some(i)=w.iter().position(|k|*k==n){return uv[i]}
 std::array::from_fn(|j|((0..3).map(|k|f64::from(uv[k][j])*w[k]as f64).sum::<f64>()/n as f64)as f32)
}
fn uv_lod(uv:[UV;3],n:usize)->f64{
 let d=|a:UV,b:UV|f64::from(a[0]-b[0]).hypot(f64::from(a[1]-b[1]));
 (d(uv[0],uv[1]).max(d(uv[1],uv[2])).max(d(uv[2],uv[0]))*256./n as f64).max(1.).log2().clamp(0.,8.)
}
fn subdivide(output:&mut Mesh,t:Triangle,f:Face,n:usize,sample:&impl Fn(usize,[f64;2],f64)->f64)->Result<(),Error>{
 let lod=uv_lod(f.surface.uv,n);
 let mut grid:Vec<Vec<(Point3,UV)>>=Vec::with_capacity(n+1);
 for i in 0..=n{
  let mut row=Vec::with_capacity(n+1-i);
  for j in 0..=n-i{
   let w=[n-i-j,i,j];let mut p=bary_point(t.vertices,w,n);let uv=uv_at(f.surface.uv,w,n);
   if w.iter().all(|v|*v>0){
    // All source triangle edges remain pinned, even at T junctions or
    // different material charts. A smooth interior ramp keeps cracks closed.
    let x=((*w.iter().min().unwrap()as f64)/1.5).clamp(0.,1.);let taper=x*x*(3.-2.*x);
    let value=sample(f.layer,uv.map(f64::from),lod);if !value.is_finite(){return Err(Error("invalid licensed displacement sample"))}
    // The highest source roof elevation and vertex positions never increase.
    p[2]-=f.amplitude*scale(p[1])*(1.-value.clamp(0.,1.))*taper*f64::from(f.surface.strength.clamp(0.,1.));
   }
   row.push((p,uv));
  }grid.push(row);
 }
 let emit=|out:&mut Mesh,v:[(Point3,UV);3]|->Result<(),Error>{
  let skin=MaterialSurface{uv:v.map(|v|v.1),..f.surface};let tri=Triangle{vertices:v.map(|v|v.0),..t};
  out.add_roof(tri)?;out.set_material_surface(out.triangles().len()-1,Some(skin));Ok(())
 };
 for i in 0..n{for j in 0..n-i{
  emit(output,[grid[i][j],grid[i+1][j],grid[i][j+1]])?;
  if i+j+1<n{emit(output,[grid[i+1][j],grid[i+1][j+1],grid[i][j+1]])?;}
 }}
 Ok(())
}
fn copy_face(source:&Mesh,i:usize,out:&mut Mesh)->Result<(),Error>{
 let t=source.triangles()[i];
 if let Some(uv)=source.foliage_uv(i){out.add_foliage(t,uv)?}
 else if source.is_roof(i){out.add_roof(t)?}
 else if source.is_draped(i){out.add_draped(t)?}
 else{out.add(t)?}
 out.set_foliage_face(out.triangles().len()-1,source.foliage_face(i));out.set_material_surface(out.triangles().len()-1,source.material_surface(i).copied());out.set_ground_profile(out.triangles().len()-1,source.ground_profile(i));Ok(())
}
fn plan(mesh:&Mesh,z:u8,cm:u8)->Result<(Vec<Option<Face>>,ReliefReport),Error>{
 if z>22||cm>MAX_RELIEF_CM{return Err(Error("geometry_relief_cm must be 0..30 cm; zoom 19..22"))}
 let n=subdiv_at(z);
 if cm==0||n==0{return Ok((Vec::new(),ReliefReport::default()))}
 let faces:Vec<_>=(0..mesh.triangles().len()).map(|i|face(mesh,i,n,cm)).collect();
 let count=faces.iter().filter(|v|v.is_some()).count();let added=count.saturating_mul(n*n-1);
 if added>MAX_ADDED_TRIANGLES||mesh.triangles().len().saturating_add(added)>MAX_TRIANGLES{
  return Err(Error("synthetic roof geometry relief budget exceeded; disable geometry_relief_cm or zoom out"))
 }
 Ok((faces,ReliefReport{source_faces:count,added_triangles:added,subdiv:n}))
}
fn apply_plan(mesh:&mut Mesh,faces:Vec<Option<Face>>,report:ReliefReport,sample:&impl Fn(usize,[f64;2],f64)->f64)->Result<ReliefReport,Error>{
 if report.source_faces==0{return Ok(report)}
 // Transactional rebuild: preserve every untouched face/sidecar. Allocation
 // or sample failure cannot publish a partially displaced or reverted mesh.
 let mut out=Mesh::default();out.set_dem_surface(mesh.dem_surface());
 if let Some(im)=mesh.imagery(){out.set_imagery(im.clone());out.set_imagery_roofs(mesh.imagery_roofs());}
 for (i,skin) in faces.into_iter().enumerate(){if let Some(f)=skin{subdivide(&mut out,mesh.triangles()[i],f,report.subdiv,sample)?;}else{copy_face(mesh,i,&mut out)?}}
 *mesh=out;Ok(report)
}
/// Actual height maps from the shared licensed CC0 CPU/GPU atlas.
/// Measured elevations and source imagery are never modified.
pub fn apply(mesh:&mut Mesh,z:u8,cm:u8)->Result<ReliefReport,Error>{
 let (faces,report)=plan(mesh,z,cm)?;
 if report.source_faces==0{return Ok(report)}
 let atlas=super::material_assets::cpu_atlas().map_err(|_|Error("built-in geometry displacement atlas unavailable"))?;
 apply_plan(mesh,faces,report,&|layer,uv,lod|atlas.height(layer,uv,lod))
}
#[cfg(test)]mod tests{
 use super::*;use super::super::oblique_raster::*;
 fn face_mesh()->Mesh{
  let mut m=Mesh::default();m.enable_roof_relief();
  let r=[[0.,0.,4.],[8.,0.,4.],[8.,8.,4.],[0.,8.,4.]];let u=[[0.,0.],[2.,0.],[2.,2.],[0.,2.]];
  for inds in [[0,1,2],[0,2,3]]{m.roof_triangle(inds.map(|i|r[i]),[170,135,110],3).unwrap();let skin=MaterialSurface{kind:BuildingMaterial::Tiles,uv:inds.map(|i|u[i]),repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off};m.set_material_surface(m.triangles().len()-1,Some(skin));}
  m.mark_known_roof_faces(0,0.3);m
 }
 #[test]fn real_atlas_moves_interior_and_keeps_source_boundaries(){
  let mut m=face_mesh();let before=m.triangles().to_vec();
  let r=apply(&mut m,22,30).unwrap();assert_eq!(r.source_faces,2);assert_eq!(m.triangles().len(),2+r.added_triangles);
  let p=m.triangles().iter().flat_map(|t|t.vertices).collect::<Vec<_>>();
  assert!(p.iter().any(|v|v[2]<3.999));assert!(p.iter().all(|v|v[2]<=4.&&v[2]>=3.7));
  // Enclosing roof edges and internal diagonal remain exactly pinned.
  assert!(p.iter().filter(|v|v[0]==0.||v[0]==8.||v[1]==0.||v[1]==8.||v[0]==v[1]).all(|v|v[2]==4.));
  assert!(before.iter().flat_map(|t|t.vertices).all(|v|p.contains(&v)));
  assert!(m.triangles().iter().enumerate().all(|(i,_)|m.material_surface(i).is_some()&&m.is_roof(i)));
 }
 #[test]fn inactive_unknown_and_alpha_ground_are_preserved(){
  let mut m=face_mesh();let snapshot=m.triangles().iter().map(|t|t.vertices).collect::<Vec<_>>();
  assert_eq!(apply(&mut m,18,30).unwrap().source_faces,0);assert_eq!(apply(&mut m,22,0).unwrap().source_faces,0);
  assert_eq!(m.triangles().iter().map(|t|t.vertices).collect::<Vec<_>>(),snapshot);
  let t=Triangle{vertices:[[0.,0.,0.],[4.,0.,0.],[4.,4.,0.]],color:[80,100,60],order:1,lit:true,shadow:false};
  m.add_draped(t).unwrap();m.set_canopy_surface(m.triangles().len()-1,true);let leaf=Triangle{vertices:[[0.,0.,1.],[4.,0.,1.],[4.,4.,1.]],..t};let uv=[[0.,0.],[1.,0.],[1.,1.]];m.add_foliage(leaf,uv).unwrap();
  // Untagged estimated building should not become eligible.
  let unknown=[[20.,20.,5.],[24.,20.,5.],[24.,24.,5.]];m.roof_triangle(unknown,[100;3],4).unwrap();m.set_material_surface(4,Some(MaterialSurface{kind:BuildingMaterial::Tiles,uv,repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off}));
  apply(&mut m,22,30).unwrap();let i=m.triangles().len()-3;
  assert_eq!(m.triangles()[i].vertices,t.vertices);assert!(m.is_draped(i));assert!(m.is_canopy_surface(i));
  assert_eq!(m.triangles()[i+1].vertices,leaf.vertices);assert_eq!(m.foliage_uv(i+1),Some(uv));
  assert_eq!(m.triangles()[i+2].vertices,unknown);
 }
 #[test]fn displacement_copy_preserves_solid_crown_without_alpha_uv(){
  let mut source=Mesh::default();source.triangle([[0.,0.,1.],[4.,0.,1.],[4.,4.,1.]],[80,100,60],1,true).unwrap();
  let tag=super::super::oblique_raster::FoliageFace::SolidEvergreen;
  source.mark_solid_vegetation_from(0,tag);
  let mut output=Mesh::default();copy_face(&source,0,&mut output).unwrap();
  assert_eq!(output.foliage_face(0),tag);assert_eq!(output.foliage_uv(0),None);
  assert_eq!(output.triangles()[0].vertices,source.triangles()[0].vertices);
 }
 #[test]fn budget_and_bad_sample_leave_mesh_unchanged(){
  let mut m=Mesh::default();m.enable_roof_relief();
  let t=[[0.,0.,4.],[8.,0.,4.],[8.,8.,4.]];let uv=[[0.,0.],[2.,0.],[2.,2.]];
  for _ in 0..800{m.roof_triangle(t,[100;3],2).unwrap();m.set_material_surface(m.triangles().len()-1,Some(MaterialSurface{kind:BuildingMaterial::Tiles,uv,repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off}));}
  m.mark_known_roof_faces(0,0.3);assert!(plan(&m,22,30).is_err());assert_eq!(m.triangles().len(),800);
  let mut m=face_mesh();let (p,r)=plan(&m,22,30).unwrap();assert!(apply_plan(&mut m,p,r,&|_,_,_|f64::NAN).is_err());assert_eq!(m.triangles().len(),2);
 }
 #[test]fn measured_raster_roof_never_displaced(){
  use super::super::oblique_imagery::{ImageryGrid,ImageryWindow,ImageryBlend};
  let mut m=face_mesh();m.set_dem_surface(true);
  m.set_imagery(ImageryGrid::new(ImageryWindow{bounds:[0.,0.,8.,8.],size:1},vec![255;4],100,ImageryBlend::Normal).unwrap());m.set_imagery_roofs(true);
  assert_eq!(apply(&mut m,22,30).unwrap().source_faces,0);assert_eq!(m.triangles().len(),2);
 }
 #[test]fn displaced_roof_independent_siblings_match_and_shadows_remap(){
  let z=22;let m=metres_per_pixel(z);let tx=1u32<<(z-1);let ty=tx-2;
  let p=[[2.*m,510.*m,4.],[510.*m,510.*m,4.],[510.*m,2.*m,4.],[2.*m,2.*m,4.]];
  let mut mesh=Mesh::default();mesh.enable_roof_relief();
  mesh.add(Triangle{vertices:p[..3].try_into().unwrap(),color:[0;3],order:0,lit:false,shadow:true}).unwrap();
  for indices in [[0,2,1],[0,3,2]]{let v=indices.map(|i|p[i]);mesh.roof_triangle(v,[165,139,112],3).unwrap();mesh.set_material_surface(mesh.triangles().len()-1,Some(MaterialSurface{kind:BuildingMaterial::Tiles,uv:v.map(|p|[(p[0]/4.)as f32,(p[1]/4.)as f32]),repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off}));}
  mesh.mark_known_roof_faces(0,0.3);mesh.clear_flat_shadow_geometry();
  let report=apply(&mut mesh,z,30).unwrap();assert_eq!(report.source_faces,2);
  let c=Camera::new(0,135).unwrap();let full=render_with_quality(&mesh,TileRect::new(z,tx,ty,2).unwrap(),c,[190;3],Lighting::Day,1).unwrap();
  for dy in 0..2u32{for dx in 0..2u32{let tile=render_with_quality(&mesh,TileRect::new(z,tx+dx,ty+dy,1).unwrap(),c,[190;3],Lighting::Day,1).unwrap();for y in 0..256usize{let begin=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&tile.rgba[y*256*4..(y+1)*256*4],&full.rgba[begin..begin+256*4]);}}}
 }

}
