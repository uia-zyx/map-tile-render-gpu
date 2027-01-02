//! Globally aligned physical DEM facets. A missing sample is never assigned a
//! fabricated elevation. Ground overlays are clipped to the same triangulated
//! surface so roads and large polygons follow relief rather than floating.
use super::oblique_raster::{Error,Mesh,Point3,Triangle,TileRect,Camera,WORLD,metres_per_pixel,mercator_height};

/// Operator-declared elevation semantics. A raster's numeric type or file
/// name cannot establish bare-earth provenance.
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,serde::Deserialize,serde::Serialize)]
#[serde(rename_all="snake_case")]
pub enum SurfaceKind { #[default] Unknown, Dtm, Dsm }
impl SurfaceKind {
    pub fn as_str(self)->&'static str{match self{Self::Unknown=>"unknown",Self::Dtm=>"dtm",Self::Dsm=>"dsm"}}
    /// Unknown preserves the historical approximation; explicit DSM is strict
    /// unless the operator knowingly opts in (e.g. coarse GLO-30).
    pub fn allows_grounding(self,approximate:bool)->bool{self!=Self::Dsm||approximate}
    pub fn grounding_mode(self,approximate:bool)->&'static str{match(self,approximate){
        (Self::Dtm,_)=>"bare-earth-declared",(Self::Dsm,true)=>"approximate-dsm",
        (Self::Dsm,false)=>"surface-only",_=>"legacy-unclassified"}}
}
#[derive(Clone,Debug)]
pub struct TerrainGrid {
    origin:[f64;2], step:f64, width:usize, height:usize,
    /// Relative elevation in projected metres; reference is source-wide and
    /// constant across every tile, for stable shared boundaries.
    elevations:Vec<Option<f64>>,
    visibility:Option<Visibility>,
    // Sorted X indices of cells containing a valid camera-visible facet.
    // Avoid charging invisible/nodata DEM cells in every polygon's clip
    // envelope; no geometry approximation and no new raster sampling.
    visible_clip_cells:Option<Vec<Vec<usize>>>,
    surface_kind:SurfaceKind,
    allow_approximate_grounding:bool,
}
#[derive(Clone,Copy,Debug)]
struct Visibility { bounds:[f64;4], shadow_bounds:[f64;4], light_slope:[f64;2], dx:f64,dy:f64 }
/// Camera-visible geometry is never reduced. Offscreen geometry is retained
/// if its light projection can overlap a potential receiver in the tile.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Contribution { Visible, ShadowOnly, Outside }
const LIGHT_SLOPE:[f64;2]=[-0.48/0.794,-0.37/0.794];
fn extent_with_z(xy:[f64;4],z:[f64;2],slope:[f64;2])->[f64;4]{
    let x=[-slope[0]*z[0],-slope[0]*z[1]];let y=[-slope[1]*z[0],-slope[1]*z[1]];
    [xy[0]+x[0].min(x[1]),xy[1]+y[0].min(y[1]),xy[2]+x[0].max(x[1]),xy[3]+y[0].max(y[1])]
}
fn overlaps(a:[f64;4],b:[f64;4])->bool{a[2]>=b[0]&&a[3]>=b[1]&&a[0]<=b[2]&&a[1]<=b[3]}
impl Visibility{
    fn contains(self,face:[Point3;3])->bool{
        let mut a=[f64::INFINITY;2];let mut b=[f64::NEG_INFINITY;2];
        for p in face{let q=[p[0]-self.dx*p[2],p[1]-self.dy*p[2]];for i in 0..2{a[i]=a[i].min(q[i]);b[i]=b[i].max(q[i]);}}
        b[0]>=self.bounds[0]&&b[1]>=self.bounds[1]&&a[0]<=self.bounds[2]&&a[1]<=self.bounds[3]
    }
}
impl TerrainGrid {
    pub fn from_meters(origin:[f64;2],step:f64,width:usize,height:usize,values:Vec<Option<f64>>,reference_m:f64)->Result<Self,Error>{
        if width<2||height<2||width>160||height>160||width.checked_mul(height)!=Some(values.len())||!step.is_finite()||step<=0.||!reference_m.is_finite()||origin.iter().any(|v|!v.is_finite())||values.iter().flatten().any(|v|!(-12_000.0..=10_000.0).contains(v)){return Err(Error("invalid georeferenced DEM grid"))}
        let elevations=values.into_iter().enumerate().map(|(i,v)|v.map(|z|mercator_height(z-reference_m,origin[1]+(i/width)as f64*step))).collect();
        Ok(Self{origin,step,width,height,elevations,visibility:None,visible_clip_cells:None,surface_kind:SurfaceKind::Unknown,allow_approximate_grounding:false})
    }
    pub fn with_surface_kind(mut self,kind:SurfaceKind,allow_approximate_grounding:bool)->Result<Self,Error>{
        if allow_approximate_grounding&&kind!=SurfaceKind::Dsm{return Err(Error("approximate grounding override requires declared DSM"))}
        self.surface_kind=kind;self.allow_approximate_grounding=allow_approximate_grounding;Ok(self)
    }
    pub fn surface_kind(&self)->SurfaceKind{self.surface_kind}
    pub fn allows_grounding(&self)->bool{self.surface_kind.allows_grounding(self.allow_approximate_grounding)}
    pub fn sample_ground(&self,x:f64,y:f64)->Option<f64>{if self.allows_grounding(){self.sample(x,y)}else{None}}
    /// Keep DEM sampling and feature anchors over the complete query lattice,
    /// but discard only triangles provably outside the rendered XY rectangle
    /// after actual orthographic height projection. Halo includes sensor blur.
    pub fn set_visibility(&mut self,rect:TileRect,camera:Camera,halo_px:f64){
        self.set_visibility_with_light(rect,camera,halo_px,super::oblique_raster::Lighting::Day);
    }
    pub fn set_visibility_with_light(&mut self,rect:TileRect,camera:Camera,halo_px:f64,light:super::oblique_raster::Lighting){
        self.set_visibility_with_direction(rect,camera,halo_px,light.solar().direction);
    }
    fn set_visibility_with_direction(&mut self,rect:TileRect,camera:Camera,halo_px:f64,dir:[f64;3]){
        let light_slope=[dir[0]/dir[2],dir[1]/dir[2]];
        let m=metres_per_pixel(rect.z);let halo=(halo_px.max(0.)+2.)*m;let s=f64::from(rect.span)*256.*m;
        let x=-WORLD+f64::from(rect.x)*256.*m;let y=WORLD-f64::from(rect.y)*256.*m;
        let t=f64::from(camera.tilt).to_radians().tan();let angle=f64::from(camera.azimuth).to_radians();
        let bounds=[x-halo,y-s-halo,x+s+halo,y+halo];let dx=angle.sin()*t;let dy=angle.cos()*t;
        let mut min=f64::INFINITY;let mut max=f64::NEG_INFINITY;
        for z in self.elevations.iter().flatten(){min=min.min(*z);max=max.max(*z);}
        let shadow_bounds=if min.is_finite()&&max.is_finite(){
            // Every terrain-backed receiver lies between measured terrain
            // extrema and a capped structure above it. Use a conservative
            // 311m envelope (300m building + native displacement headroom).
            // The camera/sun project to fixed world XY charts; a receiver's
            // light XY equals camera XY + (cameraSlope - sunSlope) * Z.
            let north=self.origin[1].abs().max((self.origin[1]+(self.height-1)as f64*self.step).abs());
            let z=[min,max+mercator_height(311.,north)];
            let mut r=extent_with_z(bounds,z,[light_slope[0]-dx,light_slope[1]-dy]);
            // Native depth-map fallback can use 128 cells across the tile.
            // Allow the largest possible power-of-two texel and a generous
            // 8-texel footprint, plus post-light PCF's maximum radius.
            let span=(r[2]-r[0]).max(r[3]-r[1]);
            let coarse=(span/120.).max(m)*2.;let post=2f64.powi((rect.z as i32-18).max(0))*2.*m;
            let margin=(coarse*8.).max(post*12.)+m*2.;r[0]-=margin;r[1]-=margin;r[2]+=margin;r[3]+=margin;r
        }else{[f64::NEG_INFINITY,f64::NEG_INFINITY,f64::INFINITY,f64::INFINITY]};
        self.visibility=Some(Visibility{bounds,shadow_bounds,light_slope,dx,dy});
        self.visible_clip_cells=Some((0..self.height-1).map(|y|{
            (0..self.width-1).filter(|&x|self.faces(x,y).into_iter().flatten().any(|f|self.visible(f))).collect()
        }).collect());

    }
    /// Blender uses its own light ray tracer, not the native coarse shadow
    /// map. Restrict its receiver envelope to the actual camera footprint
    /// for an overhead shot. Local terrain and all potentially contributing
    /// original feature geometry are retained within the configured horizon.
    pub fn set_projected_visibility(&mut self,rect:TileRect,camera:Camera,halo_px:f64,light:super::oblique_raster::Lighting){
        self.set_projected_visibility_direction(rect,camera,halo_px,light.solar().direction);
    }
    pub fn set_projected_visibility_direction(&mut self,rect:TileRect,camera:Camera,halo_px:f64,direction:[f64;3]){
        self.set_visibility_with_direction(rect,camera,halo_px,direction);
        if camera.tilt!=0{return}
        if let Some(mut v)=self.visibility{
            if let Some(z)=self.height_bounds(v.bounds){
                let north=v.bounds[1].abs().max(v.bounds[3].abs());
                let mut bounds=extent_with_z(v.bounds,[z[0],z[1]+mercator_height(311.,north)],v.light_slope);
                let m=metres_per_pixel(rect.z);let margin=8.*m;
                bounds[0]-=margin;bounds[1]-=margin;bounds[2]+=margin;bounds[3]+=margin;
                v.shadow_bounds=bounds;self.visibility=Some(v);
            }
        }
    }
    /// Local measured elevation envelope. A piecewise planar sample is a
    /// convex combination of neighboring DEM vertices, so including all
    /// intersecting lattice cells (plus one for boundary epsilon) bounds
    /// every valid foundation/anchor vertex. None means unknown, not zero.
    pub fn height_bounds(&self,xy:[f64;4])->Option<[f64;2]>{
        if xy.iter().any(|v|!v.is_finite())||xy[0]>xy[2]||xy[1]>xy[3]{return None}
        let range=|axis:usize,n:usize|{
            let lo=(xy[axis]-self.origin[axis])/self.step;let hi=(xy[axis+2]-self.origin[axis])/self.step;
            if hi< -1e-8||lo>(n-1)as f64+1e-8{return None}
            let first=(lo.floor()-1.).max(0.).min((n-1)as f64)as usize;
            let last=(hi.ceil()+1.).max(0.).min((n-1)as f64)as usize;Some(first..=last)
        };
        let xs=range(0,self.width)?;let ys=range(1,self.height)?;let mut min=f64::INFINITY;let mut max=f64::NEG_INFINITY;
        for y in ys{for x in xs.clone(){if let Some(z)=self.elevations[y*self.width+x]{min=min.min(z);max=max.max(z);}}}
        (min.is_finite()&&max.is_finite()).then_some([min,max])
    }
    pub fn contribution(&self,xy:[f64;4],z:[f64;2])->Contribution{
        let Some(v)=self.visibility else{return Contribution::Visible};
        if xy.iter().chain(z.iter()).any(|x|!x.is_finite())||xy[0]>xy[2]||xy[1]>xy[3]||z[0]>z[1]{return Contribution::Visible}
        if overlaps(extent_with_z(xy,z,[v.dx,v.dy]),v.bounds){return Contribution::Visible}
        if overlaps(extent_with_z(xy,z,v.light_slope),v.shadow_bounds){Contribution::ShadowOnly}else{Contribution::Outside}
    }
    pub fn has_visibility(&self)->bool{self.visibility.is_some()}
    fn visible(&self,face:[Point3;3])->bool{self.visibility.is_none_or(|v|v.contains(face))}
    fn node(&self,x:usize,y:usize)->Option<Point3>{Some([self.origin[0]+x as f64*self.step,self.origin[1]+y as f64*self.step,self.elevations[y*self.width+x]?])}
    /// Split each cell along the same SW–NE diagonal, with CCW winding.
    fn faces(&self,x:usize,y:usize)->[Option<[Point3;3]>;2]{
        let a=self.node(x,y);let b=self.node(x+1,y);let c=self.node(x+1,y+1);let d=self.node(x,y+1);
        [a.zip(b).zip(c).map(|((a,b),c)|[a,b,c]),a.zip(c).zip(d).map(|((a,c),d)|[a,c,d])]
    }
    pub fn has_faces(&self)->bool{(0..self.height-1).any(|y|(0..self.width-1).any(|x|self.faces(x,y).iter().any(Option::is_some)))}
    pub fn face_count(&self)->usize{(0..self.height-1).map(|y|(0..self.width-1).map(|x|self.faces(x,y).iter().flatten().count()).sum::<usize>()).sum()}
    /// Exact piecewise planar height, not bilinear terrain or nearest neighbour.
    pub fn sample(&self,x:f64,y:f64)->Option<f64>{
        let cx=(x-self.origin[0])/self.step;let cy=(y-self.origin[1])/self.step;
        if !cx.is_finite()||!cy.is_finite()||cx< -1e-8||cy< -1e-8||cx>(self.width-1)as f64+1e-8||cy>(self.height-1)as f64+1e-8{return None}
        let ix=(cx.floor()as usize).min(self.width-2);let iy=(cy.floor()as usize).min(self.height-2);let p=[x,y];
        // At a valid facet's exact north/east boundary the adjoining cell
        // may be nodata; sample the measured facet instead of discarding it.
        for yy in iy.saturating_sub(1)..=(iy+1).min(self.height-2){for xx in ix.saturating_sub(1)..=(ix+1).min(self.width-2){
            if let Some(v)=self.faces(xx,yy).into_iter().flatten().find_map(|f|height_on_face(f,p)){return Some(v)}
        }}None
    }
    pub fn append(&self,mesh:&mut Mesh,color:[u8;3])->Result<usize,Error>{self.append_with_occluders(mesh,color,false)}
    /// Retain off-screen DEM source faces for directional visibility, while
    /// draped style overlays retain the existing strictly camera-visible crop.
    pub fn append_with_occluders(&self,mesh:&mut Mesh,color:[u8;3],include_offscreen:bool)->Result<usize,Error>{
        let mut count=0;mesh.set_dem_surface(true);
        for y in 0..self.height-1{for x in 0..self.width-1{for f in self.faces(x,y).into_iter().flatten(){if include_offscreen||self.visible(f){mesh.triangle(f,color,0,true)?;count+=1}}}}Ok(count)
    }
    /// Rigid placement per source feature. Omit a feature if its footprint
    /// anchor has no measured DEM coverage; suppress flat-plane shadow proxies.
    pub fn ground_rigid(&self,mesh:&mut Mesh,start:usize,anchor:[f64;2])->Result<bool,Error>{
        let Some(z)=self.sample_ground(anchor[0],anchor[1]) else{mesh.truncate(start);return Ok(false)};
        // Terrain-derived cast-shadow geometry is not yet a shadow map. Do
        // not draw the former horizontal ground proxies onto real relief.
        // Keep potential vertical shadow casters across the query buffer.
        mesh.translate_nonshadow_from(start,z)?;Ok(true)
    }
    /// Ground the full building foundation, using each base vertex's measured
    /// height and a horizontal roof above the highest sampled foundation point.
    pub fn ground_building(&self,mesh:&mut Mesh,start:usize,anchor:[f64;2])->Result<bool,Error>{
        let Some(mut roof_base)=self.sample_ground(anchor[0],anchor[1]) else{mesh.truncate(start);return Ok(false)};
        let ground=mesh.triangles()[start..].iter().filter(|t|!t.shadow).flat_map(|t|t.vertices.iter()).try_fold(roof_base,|h,p|self.sample(p[0],p[1]).map(|z|h.max(z)));
        let Some(h)=ground else{mesh.truncate(start);return Ok(false)};roof_base=h;
        let tags:Vec<_>=(start..mesh.triangles().len()).map(|i|(mesh.is_roof(i),mesh.material_surface(i).copied())).collect();
        let tail=mesh.take_tail(start);
        for (mut t,(roof,surface)) in tail.into_iter().zip(tags).filter(|(t,_)|!t.shadow){for p in &mut t.vertices{
            if p[2].abs()<1e-8{p[2]=self.sample(p[0],p[1]).expect("verified foundation sample")}
            else{p[2]+=roof_base}
        }if roof{mesh.add_roof(t)?}else{mesh.add(t)?}mesh.set_material_surface(mesh.triangles().len()-1,surface);}Ok(true)
    }
    /// Clip existing road or non-building polygon triangles to each valid
    /// terrain facet. Scope is bounded by the triangle budget and clip work.
    pub fn drape(&self,mesh:&mut Mesh,start:usize,work:&mut u64)->Result<(),Error>{
        let markers:Vec<_>=(start..mesh.triangles().len()).map(|i|mesh.ground_profile(i)).collect();
        let original=mesh.take_tail(start);
        for (t,canopy) in original.into_iter().zip(markers){
            if t.shadow{continue}
            let xy=t.vertices.map(|p|[p[0],p[1]]);
            let range=|axis:usize,n:usize|{
                let lo=(xy.iter().map(|p|p[axis]).fold(f64::INFINITY,f64::min)-self.origin[axis])/self.step;
                let hi=(xy.iter().map(|p|p[axis]).fold(f64::NEG_INFINITY,f64::max)-self.origin[axis])/self.step;
                if hi<0.||lo>(n-1)as f64{return None}
                Some((lo.floor().max(0.)as usize).min(n-2)..=(hi.floor().max(0.)as usize).min(n-2))
            };
            let (Some(xs),Some(ys))=(range(0,self.width),range(1,self.height))else{continue};
            let max_work=mesh.scaled_raster_work_limit(2_000_000);
            for y in ys{
                let mut clip_cell=|x:usize|->Result<(),Error>{
                    for face in self.faces(x,y).into_iter().flatten(){
                        if !self.visible(face){continue}
                        // Charge actual clipping operations, not irrelevant
                        // cells from a broad DEM halo. No valid facet skipped.
                        *work=work.saturating_add(1);if *work>max_work{return Err(Error("DEM overlay clipping budget exceeded; zoom in"))}
                        let poly=clip_triangle(xy,face);
                        if poly.len()<3{continue}
                        let vertex=|p:[f64;2]| [p[0],p[1],plane_height(face,p)+0.01];
                        for i in 1..poly.len()-1{
                            let [a,mut b,mut c]=[poly[0],poly[i],poly[i+1]];
                            let area=cross(a,b,c);if area.abs()<1e-10{continue}if area<0.{std::mem::swap(&mut b,&mut c)}
                            let vertices=[vertex(a),vertex(b),vertex(c)];if self.visible(vertices){mesh.add_draped(Triangle{vertices,lit:true,..t})?;mesh.set_ground_profile(mesh.triangles().len()-1,canopy);}
                        }
                    }Ok(())
                };
                if let Some(rows)=&self.visible_clip_cells{
                    let row=&rows[y];let lo=row.partition_point(|x|*x<*xs.start());let hi=row.partition_point(|x|*x<=*xs.end());
                    for &x in &row[lo..hi]{clip_cell(x)?;}
                }else{for x in xs.clone(){clip_cell(x)?;}}
            }
        }Ok(())
    }
}
fn cross(a:[f64;2],b:[f64;2],c:[f64;2])->f64{(b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])}
fn xy(p:Point3)->[f64;2]{[p[0],p[1]]}
fn plane_height(f:[Point3;3],p:[f64;2])->f64{
    let [a,b,c]=f.map(xy);let area=cross(a,b,c);
    (cross(b,c,p)*f[0][2]+cross(c,a,p)*f[1][2]+cross(a,b,p)*f[2][2])/area
}
fn height_on_face(f:[Point3;3],p:[f64;2])->Option<f64>{
    let [a,b,c]=f.map(xy);let eps=cross(a,b,c).abs()*1e-9;[cross(a,b,p),cross(b,c,p),cross(c,a,p)].into_iter().all(|v|v>= -eps).then(||plane_height(f,p))
}
fn clip_triangle(subject:[[f64;2];3],face:[Point3;3])->Vec<[f64;2]>{
    let mut poly=subject.to_vec();let f=face.map(xy);
    for e in 0..3{
        if poly.is_empty(){break}
        let a=f[e];let b=f[(e+1)%3];let input=std::mem::take(&mut poly);
        let mut prev=*input.last().unwrap();let mut pv=cross(a,b,prev);
        for cur in input{let cv=cross(a,b,cur);
            if (pv>=0.)!=(cv>=0.){let t=pv/(pv-cv);poly.push([prev[0]+(cur[0]-prev[0])*t,prev[1]+(cur[1]-prev[1])*t]);}
            if cv>=0.{poly.push(cur)}prev=cur;pv=cv;
        }
    }poly
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn visible_clip_cell_index_preserves_exact_source_faces(){
  let rect=TileRect::new(20,1<<19,1<<19,1).unwrap();
  let camera=Camera::new(0,0).unwrap();
  let mut grid=TerrainGrid::from_meters([-800.,-800.],10.,160,160,vec![Some(0.);25600],0.).unwrap();
  grid.set_visibility(rect,camera,0.);
  let indexed_cells=grid.visible_clip_cells.as_ref().unwrap().iter().map(Vec::len).sum::<usize>();
  assert!(indexed_cells<100,"small camera footprint should visit only relevant DEM cells");
  let mut oracle=grid.clone();oracle.visible_clip_cells=None;
  use super::super::scene_assets::GroundProfile;
  let profiles=[GroundProfile::None,GroundProfile::Forest,GroundProfile::Grass,GroundProfile::Scrub,GroundProfile::Sand,GroundProfile::Mineral,GroundProfile::Cropland];
  let make=||{
   let mut m=Mesh::default();m.set_dem_surface(true);
   // Broad triangles across the complete DEM: the old candidate counter
   // charged >2M invisible cells although the visible clipping work is tiny.
   for i in 0..100{
    m.triangle([[-790.,-790.,0.],[790.,-790.,0.],[790.,790.,0.]],[70,90,50],i+1,false).unwrap();
    m.set_ground_profile(i as usize,profiles[i as usize%profiles.len()]);
   }m
  };
  let mut a=make();let mut b=make();let(mut aw,mut bw)=(0,0);
  grid.drape(&mut a,0,&mut aw).unwrap();oracle.drape(&mut b,0,&mut bw).unwrap();
  assert_eq!(aw,bw);assert!(aw<10000);assert!(!a.triangles().is_empty());
  assert_eq!(a.triangles().len(),b.triangles().len());
  for (i,(x,y)) in a.triangles().iter().zip(b.triangles()).enumerate(){
   assert_eq!((x.vertices,x.color,x.order,x.lit,x.shadow),(y.vertices,y.color,y.order,y.lit,y.shadow));
   assert_eq!(a.ground_profile(i),profiles[(x.order as usize-1)%profiles.len()]);assert_eq!(a.ground_profile(i),b.ground_profile(i));assert!(a.is_draped(i)&&b.is_draped(i));
  }
  let x=super::super::oblique_raster::render(&a,rect,camera,[1;3]).unwrap();
  let y=super::super::oblique_raster::render(&b,rect,camera,[1;3]).unwrap();assert_eq!(x.rgba,y.rgba);
  eprintln!("indexed measured clip: {indexed_cells} cells, {aw} actual facet clips, {} unchanged output triangles",a.triangles().len());
 }
 #[test]fn horizontal_roof_and_measured_foundation(){
  let g=TerrainGrid::from_meters([0.,0.],10.,2,2,vec![Some(0.),Some(4.),Some(0.),Some(4.)],0.).unwrap();
  let mut m=Mesh::default();let ring=vec![[1.,1.],[9.,1.],[9.,9.],[1.,9.]];
  m.prism(&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring],3.,[100;3],2).unwrap();
  assert!(g.ground_building(&mut m,0,[5.,5.]).unwrap());
  let roof=m.triangles()[0].vertices;
  let max_ground=g.sample(9.,9.).unwrap();
  assert!(roof.iter().all(|p|(p[2]-(max_ground+3.)).abs()<1e-7));
  for t in m.triangles(){assert!(!t.shadow);for p in t.vertices{
    let base=g.sample(p[0],p[1]).unwrap();assert!((p[2]-base).abs()<1e-7||(p[2]-(max_ground+3.)).abs()<1e-7);
  }}
 }
 #[test]fn surface_semantics_preserve_measured_grid_and_grounding_contract(){
  let base=TerrainGrid::from_meters([0.,0.],10.,2,2,vec![Some(12.);4],0.).unwrap();
  let model=||{let mut m=Mesh::default();let ring=vec![[1.,1.],[9.,1.],[9.,9.],[1.,9.]];m.prism(&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring],3.,[100;3],2).unwrap();m};
  for (kind,approx,allowed,mode) in [(SurfaceKind::Dtm,false,true,"bare-earth-declared"),(SurfaceKind::Dsm,false,false,"surface-only"),(SurfaceKind::Dsm,true,true,"approximate-dsm"),(SurfaceKind::Unknown,false,true,"legacy-unclassified")]{
   let grid=base.clone().with_surface_kind(kind,approx).unwrap();
   assert_eq!(grid.surface_kind(),kind);assert_eq!(kind.grounding_mode(approx),mode);
   assert_eq!(grid.sample(5.,5.),base.sample(5.,5.));assert_eq!(grid.sample_ground(5.,5.).is_some(),allowed);
   let mut building=model();assert_eq!(grid.ground_building(&mut building,0,[5.,5.]).unwrap(),allowed);
   if allowed{assert!(building.triangles().iter().any(|t|t.vertices.iter().any(|p|(p[2]-15.).abs()<1e-6)));}else{assert!(building.triangles().is_empty())}
   let mut rigid=model();assert_eq!(grid.ground_rigid(&mut rigid,0,[5.,5.]).unwrap(),allowed);
   if !allowed{assert!(rigid.triangles().is_empty());}
   let mut measured=Mesh::default();assert_eq!(grid.append(&mut measured,[90;3]).unwrap(),2);
  }
  assert!(base.with_surface_kind(SurfaceKind::Dtm,true).is_err());
 }
 #[test]fn contribution_preserves_raised_and_offscreen_sun_occluders(){
  let mut g=TerrainGrid::from_meters([-500.,-500.],100.,11,11,vec![Some(-30.);121],0.).unwrap();
  // One z18 tile at the world origin (east/north quadrant). Ground
  // extent 153m; an elevated feature can visibly project from outside it.
  let rect=TileRect::new(18,1<<17,(1<<17)-1,1).unwrap();g.set_visibility(rect,Camera::new(60,90).unwrap(),0.);
  assert_eq!(g.contribution([200.,60.,210.,70.],[55.,60.]),Contribution::Visible);
  // Light projection of this object intersects a potential receiver but
  // the camera projection is far outside; it must retain its silhouette.
  assert_eq!(g.contribution([-90.,60.,-80.,70.],[100.,110.]),Contribution::ShadowOnly);
  assert_eq!(g.contribution([-10000.,-10000.,-9990.,-9990.],[0.,10.]),Contribution::Outside);
  // Geodesic height sampling does not depend on camera visibility.
  assert!(g.height_bounds([100.,100.,110.,110.]).unwrap()[0]< -29.);
  let g2=TerrainGrid::from_meters([0.,0.],10.,2,2,vec![Some(0.);4],0.).unwrap();
  assert_eq!(g2.contribution([1e6,1e6,1e6+1.,1e6+1.],[0.,50.]),Contribution::Visible);
 }
 #[test]fn local_elevation_envelope_contains_actual_ground_sample(){
  let g=TerrainGrid::from_meters([0.,0.],10.,4,4,(0..16).map(|i|Some(i as f64*2.-10.)).collect(),0.).unwrap();
  let b=g.height_bounds([8.,9.,23.,24.]).unwrap();
  for y in 9..25{for x in 8..24{let z=g.sample(x as f64,y as f64).unwrap();assert!(b[0]<=z&&z<=b[1]);}}
 }
 #[test]fn projection_cull_preserves_measured_sample(){
  let mut g=TerrainGrid::from_meters([0.,0.],10.,2,2,vec![Some(0.);4],0.).unwrap();
  let rect=TileRect::new(18,0,0,1).unwrap();
  g.set_visibility(rect,Camera::new(45,135).unwrap(),32.);
  assert_eq!(g.sample(5.,5.),Some(0.));let mut mesh=Mesh::default();
  assert_eq!(g.append(&mut mesh,[100;3]).unwrap(),0);assert!(mesh.dem_surface());
  let mut mesh=Mesh::default();mesh.set_dem_surface(true);
  mesh.road(&[[0.,0.],[1.,0.],[1.,0.],[1.,1.]],1.,[100;3],1).unwrap();
  assert_eq!(mesh.triangles().len(),4);
 }
 #[test]fn no_data_and_exact_facets(){
  let g=TerrainGrid::from_meters([0.,0.],10.,3,2,vec![Some(-5.),Some(0.),None,Some(0.),Some(10.),None],0.).unwrap();
  assert_eq!(g.face_count(),2);assert!(g.sample(15.,5.).is_none());assert!((g.sample(5.,5.).unwrap()-2.5).abs()<1e-8);
  let mut m=Mesh::default();assert_eq!(g.append(&mut m,[120,140,110]).unwrap(),2);let start=m.triangles().len();
  m.road(&[[0.,2.],[20.,8.]],1.,[100;3],1).unwrap();g.drape(&mut m,start,&mut 0).unwrap();
  assert!(m.triangles().len()>start);for t in &m.triangles()[start..]{for p in t.vertices{assert!((p[2]-g.sample(p[0],p[1]).unwrap()-0.01).abs()<1e-6)}}
  let start=m.triangles().len();m.triangle([[1.,1.,3.],[2.,1.,3.],[1.,2.,3.]],[0;3],2,true).unwrap();assert!(g.ground_rigid(&mut m,start,[1.,1.]).unwrap());assert!((m.triangles()[start].vertices[0][2]-(3.+g.sample(1.,1.).unwrap())).abs()<1e-8);
 }
 #[test]fn measured_foundation_preserves_building_chart(){
  use super::super::building_material::{BuildingMaterial,MaterialSurface};
  let g=TerrainGrid::from_meters([0.,0.],10.,2,2,vec![Some(0.),Some(4.),Some(0.),Some(4.)],0.).unwrap();
  let mut m=Mesh::default();let p=[[1.,1.,3.],[9.,1.,3.],[9.,9.,3.]];
  m.roof_triangle(p,[110;3],2).unwrap();
  let skin=MaterialSurface{kind:BuildingMaterial::Tiles,uv:[[0.,0.],[1.,0.],[1.,1.]],repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off};m.set_material_surface(0,Some(skin));
  assert!(g.ground_building(&mut m,0,[5.,5.]).unwrap());assert_eq!(m.material_surface(0),Some(&skin));assert!(m.is_roof(0));assert!(m.triangles()[0].vertices.iter().all(|v|v[2]>3.));
 }

 #[test]fn raised_part_keeps_relative_suspended_base_on_dem(){
  let g=TerrainGrid::from_meters([0.,0.],10.,2,2,vec![Some(0.),Some(4.),Some(0.),Some(4.)],0.).unwrap();
  let r=vec![[1.,1.],[9.,1.],[9.,9.],[1.,9.]];let roof=[r[0],r[1],r[2],r[0],r[2],r[3]];
  let mut m=Mesh::default();m.set_dem_surface(true);m.building_prism(&roof,&[r],3.,[100;3],2).unwrap();
  m.raise_building_from(0,10.,&roof,[100;3],2).unwrap();assert!(g.ground_building(&mut m,0,[5.,5.]).unwrap());
  let v=m.triangles().iter().flat_map(|t|t.vertices).collect::<Vec<_>>();
  let low=v.iter().map(|p|p[2]).fold(f64::INFINITY,f64::min);let high=v.iter().map(|p|p[2]).fold(f64::NEG_INFINITY,f64::max);
  assert!(low>13.5&&low<13.7);assert!((high-low-3.).abs()<1e-8);
  assert!(m.triangles().iter().any(|t|t.vertices.iter().all(|p|(p[2]-low).abs()<1e-8)));
 }

}
