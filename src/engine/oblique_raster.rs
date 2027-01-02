//! Independent CPU reference for a 3D, north-up, ground-registered PNG renderer.
//! No 2D vertices, painter's-order facade overlays, or already-rendered PNGs.
//! The same global camera is sampled at integer XYZ pixel centres.

use std::fmt;
#[path = "oblique_coverage.rs"]
mod coverage;
pub use coverage::CoverageReport;
pub fn resolve_flat_nadir_coverage(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],lighting:Lighting,image:&mut Rendered)->CoverageReport{coverage::resolve(mesh,rect,camera,background,lighting,image)}
pub const WORLD: f64 = 20_037_508.342789244;
pub const MAX_TRIANGLES: usize = 180_000;
// Legacy fallback ceiling for native callers on platforms without measured
// RAM. The admitted CPU PNG path on measurable hosts derives its own ceiling
// from effective RAM and current available physical/cgroup memory instead.
// Expanded meshes must never enter BVH, GPU upload or GLB.
pub const MAX_FULL_SOURCE_RASTER_BYTES: usize = 384 * 1024 * 1024;
/// Headroom for the original-detail source, fixed pixel buffers, per-feature
/// DEM staging tails, forest decoration and transient Vec growth. The server
/// also calculates this after loading all source data under its cold permit.
pub fn full_source_cpu_mesh_byte_ceiling()->usize{
    measured_full_source_cpu_mesh_byte_ceiling().unwrap_or(MAX_FULL_SOURCE_RASTER_BYTES)
}
/// A measured budget for exclusive server admission. Unlike the native SDK
/// fallback, missing measurements never grant expanded capacity.
pub fn measured_full_source_cpu_mesh_byte_ceiling()->Option<usize>{
    let (total,available)=crate::sources::detail_memory();
    Some((total?/16).min(available?/6).saturating_mul(1024*1024))
}
const TRIANGLE_STORAGE_BYTES: usize = std::mem::size_of::<Triangle>()
    + 2 * std::mem::size_of::<bool>()
    + std::mem::size_of::<super::scene_assets::GroundProfile>()
    + std::mem::size_of::<Option<super::building_material::MaterialSurface>>()
    + std::mem::size_of::<FoliageFace>();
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
        if tilt>60||azimuth>=360{return Err(Error("unsupported 3D camera (integer tilt 0..60 and azimuth 0..359 degrees)"));}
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
    pub fn query_pad_px_with_light(self,z:u8,max_height_projected:f64,light:Lighting)->f64 {
        max_height_projected*(self.basis().1+light.shadow_slope())/metres_per_pixel(z)+128.
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileRect { pub z:u8, pub x:u32, pub y:u32, pub span:u8, pub halo:u8 }
impl TileRect {
    pub fn new(z:u8,x:u32,y:u32,span:u8)->Result<Self,Error>{
        if z>22||!(1..=16).contains(&span){return Err(Error("invalid 3D tile zoom/span"));}
        let n=1u32<<z;let s=span as u32;
        if x.checked_add(s).is_none_or(|v|v>n)||y.checked_add(s).is_none_or(|v|v>n){return Err(Error("invalid 3D tile coordinates"));}
        Ok(Self{z,x,y,span,halo:0})
    }
    pub fn with_halo(mut self,halo:u8)->Result<Self,Error>{if !matches!(halo,0|32|64|96|128){return Err(Error("invalid 3D halo"))} self.halo=halo;Ok(self)}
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
/// Reuses the existing alpha-card metadata allocation; solid vegetation
/// gets semantics without pretending to have texture UVs or extra geometry.
#[derive(Clone,Copy,Debug,Default,PartialEq)]
pub(super) enum FoliageFace {
    #[default] None,
    Card([[f32;2];3]),
    SolidBroadleaf,
    SolidEvergreen,
    SolidMixed,
    SolidGrass,
}
#[derive(Default)]
pub struct Mesh { triangles:Vec<Triangle>, draped:Vec<bool>, roofs:Vec<bool>, material_surfaces:Vec<Option<super::building_material::MaterialSurface>>, foliage:Vec<FoliageFace>, canopy:Vec<super::scene_assets::GroundProfile>, dem_surface:bool, imagery:Option<super::oblique_imagery::ImageryGrid>, imagery_roofs:bool, roof_relief_requested:bool, roof_relief_known:std::collections::BTreeMap<usize,f64>, raster_capacity_bytes:Option<usize>, blender_forest_proxies:Option<u8>, blender_night_fixtures:bool }
impl Mesh {
    /// Explicit admitted CPU raster storage (flat or measured terrain).
    /// Caller must own exclusive cold-admission and account for resident
    /// source data and auxiliary buffers. Default constructors keep the
    /// legacy triangle bound and non-raster consumers still enforce it.
    pub fn for_full_source_raster(bytes:usize)->Self{
        let bytes=bytes.min(full_source_cpu_mesh_byte_ceiling()).min(isize::MAX as usize);
        let mut mesh=Self::default();
        if bytes/TRIANGLE_STORAGE_BYTES>MAX_TRIANGLES{mesh.raster_capacity_bytes=Some(bytes);}
        mesh
    }
    pub fn triangle_limit(&self)->usize{
        self.raster_capacity_bytes.map_or(MAX_TRIANGLES,|b|b/TRIANGLE_STORAGE_BYTES)
    }
    /// These raster and clipping passes require only fixed-size pixel or
    /// per-face scratch, not a second unbounded whole-scene representation.
    /// Scale their deterministic work envelopes with actually admitted mesh
    /// capacity; the ordinary SDK/GPU/BVH/GLB contract stays at the old cap.
    pub(super) fn scaled_raster_work_limit(&self,base:u64)->u64{
        let scale=self.triangle_limit().div_ceil(MAX_TRIANGLES) as u64;
        base.saturating_mul(scale.max(1))
    }
    /// The expanded CPU storage contract does not cover GPU vertex copies,
    /// BVH nodes, or GLB expansion. Reject oversize input before allocating
    /// downstream representations even when an SDK caller constructs it.
    pub(super) fn validate_standard_triangle_budget(&self)->Result<(),Error>{
        if self.triangles.len()>MAX_TRIANGLES{return Err(Error("3D triangle budget exceeded for this renderer; reduce requested scene"));}
        Ok(())
    }
    pub fn reserved_triangle_bytes(&self)->usize{
        self.triangles.capacity()*std::mem::size_of::<Triangle>()
            + (self.draped.capacity()+self.roofs.capacity())*std::mem::size_of::<bool>()
            + self.canopy.capacity()*std::mem::size_of::<super::scene_assets::GroundProfile>()
            + self.material_surfaces.capacity()*std::mem::size_of::<Option<super::building_material::MaterialSurface>>()
            + self.foliage.capacity()*std::mem::size_of::<FoliageFace>()
    }
    fn reserve_full_source_triangle(&mut self)->Result<(),Error>{
        let Some(bytes)=self.raster_capacity_bytes else{return Ok(())};
        let len=self.triangles.len();
        if self.triangles.capacity()>len&&self.draped.capacity()>len&&self.roofs.capacity()>len
           &&self.material_surfaces.capacity()>len&&self.foliage.capacity()>len&&self.canopy.capacity()>len{return Ok(())}
        let target=(len.saturating_mul(2)).max(4096).min(self.triangle_limit());
        fn reserve<T>(v:&mut Vec<T>,target:usize)->Result<(),Error>{
            if v.capacity()<target{v.try_reserve_exact(target-v.len()).map_err(|_|Error("3D triangle byte allocation failed; reduce requested scene"))?;}
            Ok(())
        }
        reserve(&mut self.triangles,target)?;reserve(&mut self.draped,target)?;
        reserve(&mut self.roofs,target)?;reserve(&mut self.material_surfaces,target)?;
        reserve(&mut self.foliage,target)?;reserve(&mut self.canopy,target)?;
        if self.reserved_triangle_bytes()>bytes{return Err(Error("3D triangle byte budget exceeded; reduce requested scene"));}
        Ok(())
    }
    pub fn set_blender_forest_proxies(&mut self,season:u8){self.blender_forest_proxies=Some(season);}
    pub fn blender_forest_proxies(&self)->Option<u8>{self.blender_forest_proxies}
    pub fn set_blender_night_fixtures(&mut self,enabled:bool){self.blender_night_fixtures=enabled;}
    pub(super) fn blender_night_fixtures(&self)->bool{self.blender_night_fixtures}
    pub fn triangles(&self)->&[Triangle]{&self.triangles}
    pub fn dem_surface(&self)->bool{self.dem_surface}
    pub fn set_imagery(&mut self,imagery:super::oblique_imagery::ImageryGrid){self.imagery=Some(imagery)}
    pub fn imagery(&self)->Option<&super::oblique_imagery::ImageryGrid>{self.imagery.as_ref()}
    /// Explicit alpha-tested leaf cards; never inferred from vegetation color.
    pub fn foliage_uv(&self,index:usize)->Option<[[f32;2];3]>{match self.foliage_face(index){FoliageFace::Card(uv)=>Some(uv),_=>None}}
    pub(super) fn foliage_face(&self,index:usize)->FoliageFace{self.foliage.get(index).copied().unwrap_or_default()}
    pub(super) fn set_foliage_face(&mut self,index:usize,face:FoliageFace){
        if self.triangles.get(index).is_some_and(|t|!t.shadow){if let Some(tag)=self.foliage.get_mut(index){*tag=face;}}
    }
    pub(super) fn mark_solid_vegetation_from(&mut self,start:usize,face:FoliageFace){
        debug_assert!(matches!(face,FoliageFace::SolidBroadleaf|FoliageFace::SolidEvergreen|FoliageFace::SolidMixed|FoliageFace::SolidGrass));
        for i in start..self.triangles.len(){if self.foliage_face(i)==FoliageFace::None{self.set_foliage_face(i,face);}}
    }
    /// Original mapped polygon reflectance, not a trunk, road or discrete object.
    /// The repr(u8) profile retains the existing one-byte-per-triangle sidecar.
    pub fn ground_profile(&self,index:usize)->super::scene_assets::GroundProfile{self.canopy.get(index).copied().unwrap_or_default()}
    pub(super) fn set_ground_profile(&mut self,index:usize,v:super::scene_assets::GroundProfile){if let Some(tag)=self.canopy.get_mut(index){*tag=v;}}
    pub fn is_canopy_surface(&self,index:usize)->bool{self.ground_profile(index)==super::scene_assets::GroundProfile::Forest}
    pub(super) fn set_canopy_surface(&mut self,index:usize,v:bool){self.set_ground_profile(index,if v{super::scene_assets::GroundProfile::Forest}else{super::scene_assets::GroundProfile::None});}
    pub fn add_foliage(&mut self,t:Triangle,uv:[[f32;2];3])->Result<(),Error>{
        if t.shadow||uv.iter().flatten().any(|v|!v.is_finite()||!(0.0..=1.0).contains(v)){return Err(Error("invalid foliage card UV"))}
        self.add(t)?;if let Some(tag)=self.foliage.last_mut(){*tag=FoliageFace::Card(uv);}Ok(())
    }
    /// Optional orthorectified source projection on explicitly tagged actual
    /// building roofs. Defaults to ground-only; not a facade texture.
    pub fn set_imagery_roofs(&mut self,enabled:bool){self.imagery_roofs=enabled;}
    pub fn imagery_roofs(&self)->bool{self.imagery_roofs&&self.imagery.is_some()&&self.dem_surface}
    /// Optional synthetic geometry relief is collected only for explicitly
    /// supplied-height source roofs, after physical DEM grounding.
    pub fn enable_roof_relief(&mut self){self.roof_relief_requested=true;}
    pub fn roof_relief_enabled(&self)->bool{self.roof_relief_requested}
    pub fn mark_known_roof_faces(&mut self,start:usize,max_depth_m:f64){
        if !self.roof_relief_requested||!max_depth_m.is_finite()||max_depth_m<=0.{return}
        for i in start..self.triangles.len(){if self.is_roof(i)&&self.material_surface(i).is_some(){self.roof_relief_known.insert(i,max_depth_m.min(0.30));}}
    }
    pub(super) fn roof_relief_depth(&self,index:usize)->Option<f64>{self.roof_relief_known.get(&index).copied()}
    pub fn is_roof(&self,index:usize)->bool{self.roofs.get(index).copied().unwrap_or(false)}
    pub fn material_surface(&self,index:usize)->Option<&super::building_material::MaterialSurface>{self.material_surfaces.get(index).and_then(Option::as_ref)}
    pub(super) fn set_material_surface(&mut self,index:usize,surface:Option<super::building_material::MaterialSurface>){
        if self.triangles.get(index).is_some_and(|t|!t.shadow){if let Some(v)=self.material_surfaces.get_mut(index){*v=surface;}}
    }
    pub(super) fn add_roof(&mut self,t:Triangle)->Result<(),Error>{
        let n=normal(t.vertices);let len=n[0].hypot(n[1]).hypot(n[2]);
        let tagged=!t.shadow&&len>1e-14&&n[2]/len>=0.15;
        self.add(t)?;if let Some(v)=self.roofs.last_mut(){*v=tagged;}Ok(())
    }
    pub fn roof_triangle(&mut self,v:[Point3;3],color:[u8;3],order:u32)->Result<(),Error>{
        self.add_roof(Triangle{vertices:v,color,order,lit:true,shadow:false})
    }
    pub fn uses_imagery(&self,index:usize)->bool{self.imagery.is_some()&&self.dem_surface&&self.foliage_uv(index).is_none()&&self.triangles.get(index).is_some_and(|t|!t.shadow&&(t.order==0||self.is_draped(index)||(self.imagery_roofs&&self.is_roof(index))))}
    /// Apply a seasonal albedo to original, explicitly classified synthetic
    /// faces before lighting and every renderer's texture sampling. The
    /// caller excludes water, asphalt and emissive material orders. No
    /// recolouring of unclassified walls, roads, unknown ground or imagery.
    /// No change to vertices, UV, triangle order, source or saved styles.
    pub fn apply_mapped_season(&mut self,season:u8,protected_order:impl Fn(u32)->bool)->usize{
        use super::{building_material::{BuildingMaterial,NightEmission},oblique_weather::{season_albedo,SeasonSurface},scene_assets::GroundProfile};
        if !(1..=3).contains(&season)||self.imagery.is_some(){return 0}
        let mut changed=0;
        for i in 0..self.triangles.len(){
            let t=self.triangles[i];
            if t.shadow||protected_order(t.order)||self.material_surface(i).is_some_and(|s|s.night_emission!=NightEmission::Off||s.kind==BuildingMaterial::Glass){continue}
            let mut up=1.;
            let surface=match self.ground_profile(i){
                GroundProfile::Forest=>SeasonSurface::Canopy,
                GroundProfile::Grass=>SeasonSurface::Grass,
                GroundProfile::Scrub=>SeasonSurface::Scrub,
                GroundProfile::Cropland=>SeasonSurface::Cropland,
                GroundProfile::Sand|GroundProfile::Mineral|GroundProfile::BareSoil|GroundProfile::Background|GroundProfile::Settlement=>SeasonSurface::BareGround,
                GroundProfile::Wetland=>SeasonSurface::Scrub,
                GroundProfile::None if self.foliage_face(i)!=FoliageFace::None=>match self.foliage_face(i){
                    FoliageFace::SolidEvergreen=>{
                        let n=normal(t.vertices);let l=n[0].hypot(n[1]).hypot(n[2]);
                        if l<=1e-14{continue}
                        up=(n[2]/l).clamp(0.,1.);SeasonSurface::Evergreen
                    },
                    FoliageFace::SolidGrass=>SeasonSurface::Grass,
                    FoliageFace::SolidMixed=>SeasonSurface::Canopy,
                    _=>SeasonSurface::Foliage,
                },
                GroundProfile::None if self.is_roof(i)=>{
                    let n=normal(t.vertices);let l=n[0].hypot(n[1]).hypot(n[2]);
                    if l<=1e-14{continue}
                    up=(n[2]/l).clamp(0.,1.);SeasonSurface::Roof
                },
                GroundProfile::None=>continue,
            };
            let next=season_albedo(t.color,surface,season,up);
            if next!=t.color{self.triangles[i].color=next;changed+=1;}
        }
        changed
    }
    pub fn clear_flat_shadow_geometry(&mut self){
        if !self.roof_relief_known.is_empty(){
            let mut next=std::collections::BTreeMap::new();let mut j=0;
            for (i,t) in self.triangles.iter().enumerate(){if !t.shadow{if let Some(v)=self.roof_relief_known.get(&i){next.insert(j,*v);}j+=1;}}
            self.roof_relief_known=next;
        }
        let mut i=0;
        self.draped.retain(|_|{let keep=!self.triangles[i].shadow;i+=1;keep});
        let mut j=0;self.roofs.retain(|_|{let keep=!self.triangles[j].shadow;j+=1;keep});
        let mut k=0;self.material_surfaces.retain(|_|{let keep=!self.triangles[k].shadow;k+=1;keep});
        let mut l=0;self.foliage.retain(|_|{let keep=!self.triangles[l].shadow;l+=1;keep});
        let mut m=0;self.canopy.retain(|_|{let keep=!self.triangles[m].shadow;m+=1;keep});
        self.triangles.retain(|t|!t.shadow);
    }
    /// Sidecar marks geometry generated by DEM draping, not raised objects.
    pub fn is_draped(&self,index:usize)->bool{self.draped.get(index).copied().unwrap_or(false)}
    pub(super) fn add_draped(&mut self,t:Triangle)->Result<(),Error>{self.add(t)?;if let Some(v)=self.draped.last_mut(){*v=true;}Ok(())}
    pub fn set_dem_surface(&mut self,v:bool){self.dem_surface=v}
    pub(super) fn truncate(&mut self,start:usize){self.triangles.truncate(start);self.draped.truncate(start);self.roofs.truncate(start);self.material_surfaces.truncate(start);self.foliage.truncate(start);self.canopy.truncate(start);self.roof_relief_known.retain(|i,_|*i<start)}
    pub(super) fn take_tail(&mut self,start:usize)->Vec<Triangle>{self.draped.truncate(start);self.roofs.truncate(start);self.material_surfaces.truncate(start);self.foliage.truncate(start);self.canopy.truncate(start);self.roof_relief_known.retain(|i,_|*i<start);self.triangles.split_off(start)}
    pub(super) fn translate_nonshadow_from(&mut self,start:usize,dz:f64)->Result<(),Error>{
        let tags:Vec<_>=(start..self.triangles.len()).map(|i|(self.is_roof(i),self.material_surface(i).copied(),self.foliage_face(i),self.ground_profile(i),self.roof_relief_depth(i))).collect();
        let tail=self.take_tail(start);for (mut t,(roof,surface,leaf,canopy,relief)) in tail.into_iter().zip(tags).filter(|(t,_)|!t.shadow){for p in &mut t.vertices{p[2]+=dz}if let FoliageFace::Card(uv)=leaf{self.add_foliage(t,uv)?}else if roof{self.add_roof(t)?}else{self.add(t)?}self.set_foliage_face(self.triangles.len()-1,leaf);self.set_material_surface(self.triangles.len()-1,surface);self.set_ground_profile(self.triangles.len()-1,canopy);if let Some(depth)=relief{self.roof_relief_known.insert(self.triangles.len()-1,depth);}}Ok(())
    }
    pub fn add(&mut self, t:Triangle)->Result<(),Error>{
        if self.triangles.len()>=self.triangle_limit(){
            return Err(Error(if self.raster_capacity_bytes.is_some(){"3D triangle byte budget exceeded; physical CPU mesh capacity exhausted"}else{"3D triangle budget exceeded; zoom in"}));
        }
        if t.vertices.iter().flatten().any(|v|!v.is_finite()||v.abs()>WORLD*2.) {return Err(Error("invalid mesh coordinates"));}
        self.reserve_full_source_triangle()?;self.triangles.push(t);self.draped.push(false);self.roofs.push(false);self.material_surfaces.push(None);self.foliage.push(FoliageFace::None);self.canopy.push(super::scene_assets::GroundProfile::None);Ok(())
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
        self.prism_impl(roof,rings,height,color,order,false)
    }
    /// Actual building roof facets, unlike the generic prism used for tree
    /// trunks and rigid object parts.
    pub fn building_prism(&mut self,roof:&[[f64;2]],rings:&[Vec<[f64;2]>],height:f64,color:[u8;3],order:u32)->Result<(),Error>{
        self.prism_impl(roof,rings,height,color,order,true)
    }
    /// Raise an explicitly elevated source building part after its local
    /// closed-volume geometry was emitted. Flat cast-shadow proxies move
    /// along the same sun projection; roof/UV/foliage sidecars stay aligned.
    pub fn raise_building_from(&mut self,start:usize,base:f64,roof:&[[f64;2]],color:[u8;3],order:u32)->Result<(),Error>{
        if !base.is_finite()||base<0.||base>4000.||start>self.triangles.len()||roof.len()%3!=0{return Err(Error("invalid elevated building part"))}
        if base<=0.{return Ok(())}
        for t in &mut self.triangles[start..]{for p in &mut t.vertices{
            if t.shadow{p[0]-=SUN[0]*base/SUN[2];p[1]-=SUN[1]*base/SUN[2];}
            else{p[2]+=base;}
        }}
        // The underside is a real closed face at the supplied base, not an
        // extrusion to terrain or a roof/imagery plane.
        for f in roof.chunks_exact(3){let mut v=[[f[0][0],f[0][1],base],[f[1][0],f[1][1],base],[f[2][0],f[2][1],base]];if normal(v)[2]>0.{v.swap(1,2)}self.triangle(v,color.map(|c|((c as f64)*0.82).round()as u8),order,true)?;}
        Ok(())
    }
    fn prism_impl(&mut self,roof:&[[f64;2]],rings:&[Vec<[f64;2]>],height:f64,color:[u8;3],order:u32,building:bool)->Result<(),Error>{
        if roof.len()%3!=0||!height.is_finite()||height<=0.||height>4000.{return Err(Error("invalid 3D building height/triangulation"));}
        let top=|p:[f64;2]|[p[0],p[1],height];let base=|p:[f64;2]|[p[0],p[1],0.];
        let shifted=|p:[f64;2]|[p[0]-SUN[0]*height/SUN[2],p[1]-SUN[1]*height/SUN[2],0.];
        for face in roof.chunks_exact(3){
            // Triangulator winding may vary, but roof normals always point up.
            let mut v=[top(face[0]),top(face[1]),top(face[2])];if normal(v)[2]<0.{v.swap(1,2);}
            if building{self.roof_triangle(v,color,order)?;}else{self.triangle(v,color,order,true)?;}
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
            // The flat strip and its round joints are the same upward-
            // facing road surface. Keep the existing diagonal/triangle
            // order but reverse the strip winding (previously downward).
            // Otherwise directional and geometry lighting create bright
            // circles at segment starts and dark bands between them.
            let al=[a[0]+n[0],a[1]+n[1],0.];let bl=[b[0]+n[0],b[1]+n[1],0.];
            let br=[b[0]-n[0],b[1]-n[1],0.];let ar=[a[0]-n[0],a[1]-n[1],0.];
            self.triangle([al,br,bl],color,order,false)?;
            self.triangle([al,ar,br],color,order,false)?;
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
fn daylight_factor(t:&Triangle)->f64{if !t.lit{return 1.}let n=normal(t.vertices);let l=n[0].hypot(n[1]).hypot(n[2]);if l==0.{return 1.}let diffuse=((n[0]*SUN[0]+n[1]*SUN[1]+n[2]*SUN[2])/l).clamp(0.,1.);0.57+0.48*diffuse}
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
pub enum Lighting { #[default] Day, Night, Bright, Dawn, Sunset }
/// Shared world-referenced solar presets. Direction points from surface toward
/// the sun (east, north, up); RGB values are linear-light coefficients,
/// not a post-curves tint. Legacy Day and Night retain original coefficients.
#[derive(Clone,Copy,Debug)]
pub struct SolarProfile {
    pub direction:[f64;3],pub direct_rgb:[f32;3],pub ambient_rgb:[f32;3],
    pub intensity:f32,pub water_haze:f32,
}
impl Lighting {
    pub fn from_name(name:&str)->Result<Self,Error>{match name{
        "day"=>Ok(Self::Day),"night"=>Ok(Self::Night),"bright"=>Ok(Self::Bright),
        "dawn"=>Ok(Self::Dawn),"sunset"=>Ok(Self::Sunset),_=>Err(Error("invalid 3D solar profile"))}}
    pub fn is_daylight(self)->bool{self!=Self::Night}
    pub fn is_legacy(self)->bool{matches!(self,Self::Day|Self::Night)}
    pub fn solar(self)->SolarProfile{match self{
        Self::Day=>SolarProfile{direction:SUN,direct_rgb:[1.;3],ambient_rgb:[0.43,0.48,0.56],intensity:2.25,water_haze:0.},
        Self::Night=>SolarProfile{direction:SUN,direct_rgb:[1.;3],ambient_rgb:[0.045,0.075,0.16],intensity:0.20,water_haze:0.},
        Self::Bright=>SolarProfile{direction:[0.,-0.2588190451025207,0.9659258262890683],direct_rgb:[1.,0.99,0.94],ambient_rgb:[0.43,0.48,0.56],intensity:2.65,water_haze:0.},
        Self::Dawn=>SolarProfile{direction:[0.9076733711903687,0.24321034680169396,0.3420201433256687],direct_rgb:[1.,0.67,0.40],ambient_rgb:[0.32,0.36,0.48],intensity:1.65,water_haze:0.22},
        Self::Sunset=>SolarProfile{direction:[-0.9186500513499989,-0.2461515393860416,0.3090169943749474],direct_rgb:[1.,0.48,0.23],ambient_rgb:[0.30,0.29,0.43],intensity:1.45,water_haze:0.13},
    }}
    /// Maximum horizontal distance for a caster of unit projected height.
    pub fn shadow_slope(self)->f64{let s=self.solar().direction;s[0].hypot(s[1])/s[2]}
}
fn surface_factor(t:&Triangle,light:Lighting)->f64{
    if light.is_legacy(){return daylight_factor(t)}
    let n=normal(t.vertices);let l=n[0].hypot(n[1]).hypot(n[2]);
    let sun=light.solar().direction;
    if l==0.{sun[2]}else{((n[0]*sun[0]+n[1]*sun[1]+n[2]*sun[2])/l).clamp(0.,1.)}
}
fn shade(t:&Triangle,light:Lighting)->[u8;3]{shade_rgb(t.color,surface_factor(t,light),light)}
fn shade_rgb(color:[u8;3],factor:f64,light:Lighting)->[u8;3]{
    if !light.is_legacy(){
        let solar=light.solar();let (decode,encode)=color_tables();
        return std::array::from_fn(|c|{let v=f64::from(decode[color[c]as usize])*(f64::from(solar.ambient_rgb[c])+factor*f64::from(solar.intensity*solar.direct_rgb[c])*0.47);encode[v.round().clamp(0.,65535.)as usize]})
    }
    let color=color.map(|v|(v as f64*factor).round().clamp(0.,255.)as u8);match light{Lighting::Day=>color,Lighting::Night=>[
    (color[0] as f64*0.34).round() as u8,(color[1] as f64*0.43).round() as u8,(color[2] as f64*0.57+9.).round().min(255.) as u8],_=>unreachable!()
}}
/// The simple CPU reference uses its existing surface tint plus the same
/// synthetic linear emitted window radiance as both PBR renderers. Only
/// emitter faces take this new path; no day or nonwindow pixels change.
fn emit_window(color:[u8;3],emission:[f32;3])->[u8;3]{
    if emission==[0.;3]{return color}
    let (decode,encode)=color_tables();
    std::array::from_fn(|i|{let v=f64::from(decode[color[i]as usize])/65535.+f64::from(emission[i]);let mapped=v/(1.+v*0.22);encode[(mapped*65535.).round().clamp(0.,65535.)as usize]})
}
#[derive(Debug)]
pub struct Rendered { pub rgba:Vec<u8>,pub size:usize,pub triangles:usize,pub tested_samples:u64,pub aa_samples:u32 }
/// Bounded depth-buffer rasterization. Pixels are globally indexed before
/// evaluating edges/depth, so separately requested siblings render the same
/// samples as a 2x2/4x4 metatile crop when source meshes are identical.
pub fn render(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3])->Result<Rendered,Error>{render_with_light(mesh,rect,camera,background,Lighting::Day)}
pub fn render_with_light(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],lighting:Lighting)->Result<Rendered,Error>{
    render_with_quality(mesh,rect,camera,background,lighting,0)
}
/// 0=auto/high within bounded work, 1=single sample, 4=2x2 subpixel
/// coverage. If a complex tile would exceed the shared work cap, use 1x.
pub fn render_with_quality(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],lighting:Lighting,samples:u32)->Result<Rendered,Error>{
    if !matches!(samples,0|1|4){return Err(Error("3D AA samples must be auto(0), 1 or 4"))}
    Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;
    let max_work=mesh.scaled_raster_work_limit(MAX_SAMPLE_WORK);
    if samples==1||aa_work_estimate(mesh,rect,camera,lighting,max_work)>max_work/4{
        return render_sample(mesh,rect,camera,background,lighting,[0.5,0.5])
    }
    let size=rect.size();let mut accum=vec![[0u32;4];size*size];let mut total=0u64;
    let (to_linear,to_srgb)=color_tables();
    for offset in [[0.25,0.25],[0.75,0.25],[0.25,0.75],[0.75,0.75]]{
        let r=render_sample(mesh,rect,camera,background,lighting,offset)?;
        total=total.saturating_add(r.tested_samples);
        if total>max_work{return Err(Error("3D AA raster work budget exceeded; zoom in"))}
        for (sum,p) in accum.iter_mut().zip(r.rgba.chunks_exact(4)){
            if p[3]>0{for i in 0..3{sum[i]+=u32::from(to_linear[p[i] as usize]);}sum[3]+=1;}
        }
    }
    let mut rgba=Vec::with_capacity(size*size*4);
    for a in accum {if a[3]==0{rgba.extend([0,0,0,0]);}else{
        rgba.extend((0..3).map(|i|to_srgb[((a[i]+a[3]/2)/a[3]) as usize]));
        rgba.push(((a[3]*255+2)/4) as u8);
    }}
    Ok(Rendered{rgba,size,triangles:mesh.triangles.len(),tested_samples:total,aa_samples:4})
}
fn color_tables()->(&'static [u16;256],&'static [u8;65536]){
    use std::sync::OnceLock;
    static LINEAR:OnceLock<[u16;256]>=OnceLock::new();
    static SRGB:OnceLock<Box<[u8;65536]>>=OnceLock::new();
    let linear=LINEAR.get_or_init(||std::array::from_fn(|i|{let v=i as f64/255.;let u=if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)};(u*65535.).round() as u16}));
    let srgb=SRGB.get_or_init(||{
        let mut values=Box::new([0;65536]);
        for (i,p) in values.iter_mut().enumerate(){let v=i as f64/65535.;let u=if v<=0.0031308{v*12.92}else{1.055*v.powf(1./2.4)-0.055};*p=(u.clamp(0.,1.)*255.).round() as u8;}values
    });
    (linear,srgb)
}
fn aa_work_estimate(mesh:&Mesh,rect:TileRect,camera:Camera,lighting:Lighting,max_work:u64)->u64{
    let [ox,oy]=rect.origin();let size=rect.size() as i64;let mut total=0u64;
    for t in mesh.triangles.iter().filter(|t|!t.shadow||lighting==Lighting::Day){
        let v=t.vertices.map(|p|project(p,rect.z,camera).px);
        let count=|axis:usize,origin:i64|{
            let lo=(v.iter().map(|p|p[axis]).fold(f64::INFINITY,f64::min)-0.75).ceil() as i64;
            let hi=(v.iter().map(|p|p[axis]).fold(f64::NEG_INFINITY,f64::max)-0.25).floor() as i64;
            (hi.min(origin+size-1)-lo.max(origin)+1).max(0) as u64
        };
        total=total.saturating_add(count(0,ox).saturating_mul(count(1,oy)));
        if total>max_work/4{return total}
    }total
}
fn render_sample(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],lighting:Lighting,offset:[f64;2])->Result<Rendered,Error>{
    Camera::new(camera.tilt,camera.azimuth)?;TileRect::new(rect.z,rect.x,rect.y,rect.span)?.with_halo(rect.halo)?;
    let background=shade(&Triangle{vertices:[[0.;3];3],color:background,order:0,lit:false,shadow:false},lighting);
    let size=rect.size();let count=size*size;let mut rgba=vec![0;count*4];let mut depths=vec![f64::NEG_INFINITY;count];let mut orders=vec![0u32;count];let mut shadowed=vec![false;count];
    let [ox,oy]=rect.origin();
    if !mesh.dem_surface(){for i in 0..count{rgba[4*i..4*i+3].copy_from_slice(&background);rgba[i*4+3]=255;}}
    // Ground depth also covers empty background, allowing shadows onto it.
    let (u,_,sin,_)=camera.basis();let m=metres_per_pixel(rect.z);
    if !mesh.dem_surface(){for y in 0..size{for x in 0..size{let gx=(ox+x as i64) as f64+offset[0];let gy=(oy+y as i64) as f64+offset[1];depths[y*size+x]=(u[0]*(gx*m-WORLD)+u[1]*(WORLD-gy*m))*sin;}}}
    let mut work=0u64;let max_work=mesh.scaled_raster_work_limit(MAX_SAMPLE_WORK);
    for shadows in [false,true] {if shadows&&lighting!=Lighting::Day{continue}for (index,t) in mesh.triangles.iter().enumerate().filter(|(_,t)|t.shadow==shadows){
        let imagery=if mesh.uses_imagery(index){mesh.imagery()}else{None};
        let foliage=mesh.foliage_uv(index);let profile=mesh.ground_profile(index);let ground_texture=profile!=super::scene_assets::GroundProfile::None;
        let v=t.vertices.map(|p|project(p,rect.z,camera));let a=v[0].px;let b=v[1].px;let c=v[2].px;let area=edge(a,b,c);
        if area.abs()<1e-10{continue}
        // Screen-space UV gradients choose an alpha-coverage-preserving mip.
        // Derivatives are translation-invariant, so sibling tiles sample
        // exactly the same texture level even with independent render crops.
        let leaf_mip=foliage.map_or(0,|uv|super::scene_assets::leaf_mip_for_projection([a,b,c],uv));
        let minx=((a[0].min(b[0]).min(c[0])-offset[0]).ceil() as i64).max(ox);let maxx=((a[0].max(b[0]).max(c[0])-offset[0]).floor() as i64).min(ox+size as i64-1);
        let miny=((a[1].min(b[1]).min(c[1])-offset[1]).ceil() as i64).max(oy);let maxy=((a[1].max(b[1]).max(c[1])-offset[1]).floor() as i64).min(oy+size as i64-1);
        if minx>maxx||miny>maxy{continue}work=work.saturating_add(((maxx-minx+1)*(maxy-miny+1)) as u64);if work>max_work{return Err(Error("3D raster work budget exceeded; zoom in"))}
        let factor=surface_factor(t,lighting);let color=shade_rgb(t.color,factor,lighting);
        let semantic=mesh.material_surface(index);
        let emission=semantic.map_or([0.;3],|s|s.night_emission.radiance(lighting==Lighting::Night));
        let surface=semantic.filter(|s|s.strength>0.);
        let uv_footprint=surface.map(|s|{
            let x1=b[0]-a[0];let y1=b[1]-a[1];let x2=c[0]-a[0];let y2=c[1]-a[1];let det=x1*y2-y1*x2;
            let d=|axis:usize|{let u=f64::from(s.uv[1][axis]-s.uv[0][axis]);let v=f64::from(s.uv[2][axis]-s.uv[0][axis]);[(u*y2-v*y1)/det,(x1*v-x2*u)/det]};
            let x=d(0);let y=d(1);x[0].hypot(y[0]).max(x[1].hypot(y[1]))
        }).unwrap_or(0.);
        for gy in miny..=maxy{for gx in minx..=maxx{
            let p=[gx as f64+offset[0],gy as f64+offset[1]];let w0=edge(b,c,p)/area;let w1=edge(c,a,p)/area;let w2=edge(a,b,p)/area;
            if w0< -1e-12||w1< -1e-12||w2< -1e-12{continue}
            let d=w0*v[0].depth+w1*v[1].depth+w2*v[2].depth;let i=((gy-oy) as usize)*size+((gx-ox) as usize);
            let old=depths[i];let equal=(d-old).abs()<0.00001;
            if shadows {if equal&&!shadowed[i]{shadowed[i]=true;for j in 0..3{rgba[4*i+j]=(rgba[4*i+j] as u16*69/100) as u8;}}}
            else if (!equal&&d>old)||(equal&&t.order>=orders[i]){
                let base=if let Some(s)=surface{
                    let uv=std::array::from_fn(|j|w0*f64::from(s.uv[0][j])+w1*f64::from(s.uv[1][j])+w2*f64::from(s.uv[2][j]));
                    super::building_material::shade_albedo(t.color,s,uv,uv_footprint)
                }else{t.color};
                let base=if ground_texture{
                    let x=w0*t.vertices[0][0]+w1*t.vertices[1][0]+w2*t.vertices[2][0];
                    let y=w0*t.vertices[0][1]+w1*t.vertices[1][1]+w2*t.vertices[2][1];
                    super::scene_assets::shade_ground(profile,base,x,y,metres_per_pixel(rect.z))
                }else{base};
                let color=if let Some(uv)=foliage{
                    let uv=super::scene_assets::leaf_uv_at(uv,[w0,w1,w2]);
                    let leaf=super::scene_assets::leaf_sample(uv,leaf_mip);
                    if leaf[3]<super::scene_assets::LEAF_ALPHA_CUTOFF{continue}
                    shade_rgb(std::array::from_fn(|i|(f32::from(t.color[i])*leaf[i]).round().clamp(0.,255.)as u8),factor,lighting)
                }else if let Some(im)=imagery {
                    let x=w0*t.vertices[0][0]+w1*t.vertices[1][0]+w2*t.vertices[2][0];
                    let y=w0*t.vertices[0][1]+w1*t.vertices[1][1]+w2*t.vertices[2][1];
                    shade_rgb(im.composite(base,x,y),factor,lighting)
                }else if surface.is_some()||ground_texture{shade_rgb(base,factor,lighting)}else{color};
                let color=emit_window(color,emission);
                if equal&&t.order==orders[i]&&color<=rgba[4*i..4*i+3].try_into().unwrap_or([0;3]){continue}
                depths[i]=d;orders[i]=t.order;rgba[4*i..4*i+3].copy_from_slice(&color);rgba[4*i+3]=255;
            }
        }}
    }}
    Ok(Rendered{rgba,size,triangles:mesh.triangles.len(),tested_samples:work,aa_samples:1})
}

#[cfg(test)]
mod tests {
 #[test]fn classified_season_keeps_summer_geometry_water_roads_walls_and_glass(){
  use super::super::{scene_assets::GroundProfile,building_material::{BuildingMaterial,MaterialSurface,NightEmission}};
  let z=17u8;let m=metres_per_pixel(z);
  let rect=TileRect::new(z,1<<(z-1),(1<<(z-1))-1,1).unwrap();
  let camera=Camera::new(0,0).unwrap();
  let make=||{
   let mut mesh=Mesh::default();
   for (i,p) in [GroundProfile::Forest,GroundProfile::Grass,GroundProfile::Cropland,GroundProfile::Scrub,GroundProfile::Mineral,GroundProfile::None,GroundProfile::None,GroundProfile::None].into_iter().enumerate(){
    let x=m*(10.+25.*i as f64);
    mesh.triangle([[x,10.*m,0.],[x+20.*m,10.*m,0.],[x,40.*m,0.]],[61,108,76],(i+1) as u32,false).unwrap();
    mesh.set_ground_profile(i,p);
   }
   // Explicit water guard with contradictory source tags, asphalt guard
   // and unchanged unknown wall/ground are covered by entries 5..7.
   mesh.set_ground_profile(5,GroundProfile::Grass);
   mesh.set_ground_profile(6,GroundProfile::Grass);
   mesh.roof_triangle([[10.*m,70.*m,4.],[30.*m,70.*m,4.],[10.*m,90.*m,4.]],[130,77,59],12).unwrap();
   mesh.roof_triangle([[40.*m,70.*m,4.],[60.*m,70.*m,34.],[40.*m,90.*m,4.]],[130,77,59],12).unwrap();
   mesh.roof_triangle([[70.*m,70.*m,4.],[90.*m,70.*m,4.],[70.*m,90.*m,4.]],[91,153,167],12).unwrap();
   mesh.set_material_surface(10,Some(MaterialSurface{kind:BuildingMaterial::Glass,uv:[[0.;2];3],repeat_m:4.,strength:1.,night_emission:NightEmission::Off}));
   mesh.add_foliage(Triangle{vertices:[[100.*m,70.*m,4.],[120.*m,70.*m,4.],[100.*m,90.*m,4.]],color:[61,108,76],order:13,lit:true,shadow:false},[[0.,0.],[1.,0.],[0.,1.]]).unwrap();
   mesh.triangle([[140.*m,70.*m,0.],[160.*m,70.*m,0.],[140.*m,70.*m,4.]],[110,114,106],12,true).unwrap();
   mesh
  };
  let protect=|order|matches!(order,6|7);
  let mut winter=make();let mut autumn=make();
  let plain=make();
  let before=render(&plain,rect,camera,[0;3]).unwrap();
  assert_eq!(winter.apply_mapped_season(0,protect),0);
  assert_eq!(render(&winter,rect,camera,[0;3]).unwrap().rgba,before.rgba);
  assert_eq!(winter.apply_mapped_season(3,protect),8);
  assert_eq!(autumn.apply_mapped_season(2,protect),5);
  for (i,original) in plain.triangles().iter().enumerate(){
   for changed in [&winter,&autumn]{
    let t=&changed.triangles()[i];
    assert_eq!((t.vertices,t.order,t.lit,t.shadow),(original.vertices,original.order,original.lit,original.shadow));
    assert_eq!(changed.ground_profile(i),plain.ground_profile(i));
    assert_eq!(changed.is_roof(i),plain.is_roof(i));
    assert_eq!(changed.foliage_uv(i),plain.foliage_uv(i));
    assert_eq!(changed.material_surface(i),plain.material_surface(i));
   }
   if [5,6,7,10,12].contains(&i){
    assert_eq!(winter.triangles()[i].color,original.color);
    assert_eq!(autumn.triangles()[i].color,original.color);
   }
  }
  assert!(winter.triangles()[8].color[2]>winter.triangles()[9].color[2],"flatter roof catches more illustrative snow");
  assert!(autumn.triangles()[0].color[0]>autumn.triangles()[0].color[1],"autumn canopy warms");
  assert_ne!(render(&winter,rect,camera,[0;3]).unwrap().rgba,before.rgba);
 }

 use super::*;
 #[test]fn full_source_raster_capacity_is_byte_bounded_and_keeps_all_faces(){
   let limit=MAX_TRIANGLES+17;
   let bytes=limit*TRIANGLE_STORAGE_BYTES;
   let mut expanded=Mesh::for_full_source_raster(bytes);
   assert_eq!(expanded.triangle_limit(),limit);
   assert_eq!(Mesh::default().triangle_limit(),MAX_TRIANGLES);
   assert_eq!(Mesh::for_full_source_raster(1).triangle_limit(),MAX_TRIANGLES);
   let measured_ceiling=full_source_cpu_mesh_byte_ceiling();
   assert!(Mesh::for_full_source_raster(measured_ceiling).triangle_limit()*TRIANGLE_STORAGE_BYTES<=measured_ceiling.max(MAX_TRIANGLES*TRIANGLE_STORAGE_BYTES));
   let t=Triangle{vertices:[[0.,0.,0.],[1.,0.,0.],[0.,1.,0.]],color:[1,2,3],order:1,lit:false,shadow:false};
   use super::super::scene_assets::GroundProfile;
   assert_eq!(std::mem::size_of::<GroundProfile>(),1);
   for i in 0..limit{expanded.add(t).unwrap();if i%3==0{expanded.set_ground_profile(i,GroundProfile::Scrub)}}
   assert_eq!(expanded.triangles().len(),limit);
   assert!(expanded.reserved_triangle_bytes()<=bytes);
   assert_eq!(expanded.draped.len(),limit);
   assert_eq!(expanded.roofs.len(),limit);
   assert_eq!(expanded.material_surfaces.len(),limit);
   assert_eq!(expanded.foliage.len(),limit);assert_eq!(expanded.canopy.len(),limit);
   for i in 0..limit{assert_eq!(expanded.ground_profile(i),if i%3==0{GroundProfile::Scrub}else{GroundProfile::None});}
   assert!(expanded.add(t).unwrap_err().to_string().contains("triangle byte budget exceeded"));
   assert!(expanded.validate_standard_triangle_budget().is_err());
   let rect=TileRect::new(19,1<<18,(1<<18)-1,1).unwrap();
   let camera=Camera::new(0,0).unwrap();
   let bounds=[0.,0.,100.,100.];
   // Public SDK calls must reject the expanded mesh instead of allocating
   // downstream buffers that were never included in the CPU byte budget.
   assert!(super::super::live_scene::export(&expanded,bounds,"tile.glb").err().unwrap().to_string().contains("triangle budget exceeded"));
   assert!(super::super::oblique_raytrace::render(&expanded,rect,camera,[0;3],Lighting::Day,1).err().unwrap().0.contains("triangle budget exceeded"));
   let mut rgba=vec![0;rect.size()*rect.size()*4];
   assert!(super::super::oblique_raytrace::apply_street_lighting(&expanded,rect,camera,Lighting::Night,&mut rgba).unwrap_err().0.contains("triangle budget exceeded"));
   assert!(super::super::oblique_raytrace::apply_street_fog(&expanded,rect,camera,Lighting::Night,super::super::oblique_weather::WeatherOptions{weather:2,..Default::default()},&mut rgba).unwrap_err().0.contains("triangle budget exceeded"));
   expanded.truncate(MAX_TRIANGLES);
   assert!(expanded.validate_standard_triangle_budget().is_ok());

 }
 #[test]fn cpu_measured_lighting_uses_admitted_capacity_without_changing_samples(){
   use super::super::{oblique_terrain::TerrainGrid,oblique_lighting::{apply,LightingOptions}};
   let rect=TileRect::new(16,1<<15,1<<15,1).unwrap();
   let camera=Camera::new(30,135).unwrap();
   let terrain=TerrainGrid::from_meters([0.,-1000.],100.,8,12,vec![Some(15.);96],0.).unwrap();
   let make=|mut mesh:Mesh|{
     terrain.append_with_occluders(&mut mesh,[166,170,144],true).unwrap();
     let ring=vec![[20.,-100.],[60.,-100.],[60.,-60.],[20.,-60.]];
     let start=mesh.triangles().len();
     mesh.building_prism(&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring],20.,[158,95,60],1).unwrap();
     assert!(terrain.ground_building(&mut mesh,start,[40.,-80.]).unwrap());
     mesh
   };
   let a=make(Mesh::default());let b=make(Mesh::for_full_source_raster(64*1024*1024));
   assert!(b.triangle_limit()>=a.triangle_limit());
   let mut x=render_with_quality(&a,rect,camera,[0;3],Lighting::Sunset,4).unwrap();
   let mut y=render_with_quality(&b,rect,camera,[0;3],Lighting::Sunset,4).unwrap();
   assert_eq!(x.aa_samples,4);assert_eq!(x.rgba,y.rgba);
   let opt=LightingOptions{quality:3,..Default::default()};
   apply(&a,rect,camera,Lighting::Sunset,opt,&mut x.rgba).unwrap();
   apply(&b,rect,camera,Lighting::Sunset,opt,&mut y.rgba).unwrap();
   assert_eq!(x.rgba,y.rgba);
 }
 fn test_mesh()->Mesh{let mut m=Mesh::default();let ring=vec![[-120.,-60.],[120.,-60.],[120.,60.],[-120.,60.]];let roof=[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]];m.prism(&roof,&[ring],95.,[198,150,106],5).unwrap();m.road(&[[-170.,-110.],[180.,-110.]],16.,[92,93,91],3).unwrap();m}
 #[test]fn real_leaf_alpha_holes_do_not_write_depth_or_color(){
  let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2).unwrap();let camera=Camera::new(0,0).unwrap();
  let triangle=[[-55.,-55.,0.],[55.,-55.,0.],[0.,55.,0.]];
  let mut base=Mesh::default();base.triangle(triangle,[220,30,30],1,false).unwrap();
  let plain=render_with_quality(&base,rect,camera,[1;3],Lighting::Day,1).unwrap();
  let card=Triangle{vertices:triangle.map(|mut p|{p[2]+=5.;p}),color:[255;3],order:2,lit:false,shadow:false};
  base.add_foliage(card,[[0.001,0.001];3]).unwrap();
  let holes=render_with_quality(&base,rect,camera,[1;3],Lighting::Day,1).unwrap();
  assert_eq!(plain.rgba,holes.rgba);
  let tex=super::super::scene_assets::leaf_texture();let (x,y,_)=tex.enumerate_pixels().find(|(_,_,p)|p[3]==255&&p[1]>40).unwrap();
  let uv=[(x as f32+0.5)/512.,(y as f32+0.5)/512.];
  base.truncate(1);base.add_foliage(card,[uv;3]).unwrap();
  let actual=render_with_quality(&base,rect,camera,[1;3],Lighting::Day,1).unwrap();assert_ne!(actual.rgba,plain.rgba);
  assert_eq!(base.foliage_uv(1),Some([uv;3]));
  base.translate_nonshadow_from(1,7.).unwrap();assert_eq!(base.foliage_uv(1),Some([uv;3]));
  base.shadow_triangle(triangle).unwrap();base.clear_flat_shadow_geometry();assert_eq!(base.foliage.len(),base.triangles.len());
  assert_eq!(base.foliage_uv(1),Some([uv;3]));
 }
 #[test]fn subpixel_coverage_uses_straight_alpha_and_linear_resolve(){
  let mut m=Mesh::default();m.set_dem_surface(true);
  m.triangle([[-70.,-55.,0.],[68.,-40.,0.],[-21.,75.,0.]],[255;3],1,false).unwrap();
  let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2).unwrap();let camera=Camera::new(0,0).unwrap();
  let a=render_with_quality(&m,rect,camera,[0;3],Lighting::Day,1).unwrap();
  let b=render_with_quality(&m,rect,camera,[0;3],Lighting::Day,4).unwrap();
  assert_eq!(a.aa_samples,1);assert_eq!(b.aa_samples,4);
  assert!(!a.rgba.chunks_exact(4).any(|p|p[3]>0&&p[3]<255));
  let covered=b.rgba.chunks_exact(4).filter(|p|p[3]>0&&p[3]<255).collect::<Vec<_>>();
  assert!(covered.len()>100&&covered.iter().all(|p|p[..3]==[255,255,255]));
  assert!(render_with_quality(&m,rect,camera,[0;3],Lighting::Day,2).is_err());
 }
 #[test]fn arbitrary_integer_camera_angles_keep_ground_and_tile_seams(){
  for tilt in 0..=60{for azimuth in 0..360{
   let camera=Camera::new(tilt,azimuth).unwrap();
   let ground=project([18.,-9.,0.],18,camera);let overhead=project([18.,-9.,0.],18,Camera::new(0,0).unwrap());
   assert_eq!(ground.px,overhead.px);
   let (axis,tan,_,_)=camera.basis();let h=95.;let roof=project([18.,-9.,h],18,camera);
   let m=metres_per_pixel(18);
   assert!(((roof.px[0]-ground.px[0])*m+axis[0]*h*tan).abs()<1e-6);
   assert!(((roof.px[1]-ground.px[1])*m-axis[1]*h*tan).abs()<1e-6);
   assert!(camera.query_pad_px(18,h)>=h*tan/m);
  }}
  assert!(Camera::new(61,0).is_err());assert!(Camera::new(0,360).is_err());
  let mesh=test_mesh();let z=18;let a=1u32<<(z-1);let rect=TileRect::new(z,a-1,a-1,2).unwrap();
  let custom=Camera::new(37,123).unwrap();let big=render_with_quality(&mesh,rect,custom,[227,229,206],Lighting::Day,1).unwrap();
  let other=render_with_quality(&mesh,rect,Camera::new(38,124).unwrap(),[227,229,206],Lighting::Day,1).unwrap();
  assert_ne!(big.rgba,other.rgba);
  for dy in 0..2u32{for dx in 0..2u32{
   let tile=render_with_quality(&mesh,TileRect::new(z,a-1+dx,a-1+dy,1).unwrap(),custom,[227,229,206],Lighting::Day,1).unwrap();
   for y in 0..256usize{let src=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&tile.rgba[y*256*4..(y+1)*256*4],&big.rgba[src..src+256*4]);}
  }}
 }
 #[test]fn sibling_and_metatile_pixels_are_identical(){let m=test_mesh();let c=Camera::default();let z=18;let a=1u32<<(z-1);let rect=TileRect::new(z,a-1,a-1,2).unwrap();let big=render(&m,rect,c,[227,229,206]).unwrap();
  for dy in 0..2{for dx in 0..2{let small=render(&m,TileRect::new(z,a-1+dx,a-1+dy,1).unwrap(),c,[227,229,206]).unwrap();for y in 0..256{let start=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&big.rgba[start..start+1024],&small.rgba[y*1024..(y+1)*1024]);}}}
 }
 #[test]fn physical_raster_drape_changes_only_ground_albedo(){
  use super::super::oblique_imagery::{ImageryGrid,ImageryWindow,ImageryBlend};
  let mut m=Mesh::default();m.set_dem_surface(true);
  m.quad([-100.,-100.,0.],[100.,-100.,0.],[100.,100.,0.],[-100.,100.,0.],[100;3],0,false).unwrap();
  m.triangle([[-10.,-10.,10.],[10.,-10.,10.],[0.,10.,10.]],[5,240,5],1,false).unwrap();
  let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2).unwrap();let camera=Camera::new(0,0).unwrap();
  let plain=render(&m,rect,camera,[0;3]).unwrap();
  let grid=ImageryGrid::new(ImageryWindow{bounds:[-100.,-100.,100.,100.],size:2},vec![255,0,0,255,255,0,0,255,255,0,0,255,255,0,0,255],100,ImageryBlend::Normal).unwrap();m.set_imagery(grid);
  let image=render(&m,rect,camera,[0;3]).unwrap();
  assert_eq!(plain.triangles,image.triangles);assert_ne!(plain.rgba,image.rgba);
  let green=plain.rgba.chunks_exact(4).enumerate().filter(|(_,p)|*p==[5,240,5,255]).map(|(i,_)|i).collect::<Vec<_>>();assert!(!green.is_empty());
  for i in green{assert_eq!(&image.rgba[i*4..i*4+4],&[5,240,5,255])}
 }
 #[test]fn height_camera_and_depth_change_pixels(){let m=test_mesh();let a=1<<17;let rect=TileRect::new(18,a-1,a-1,2).unwrap();let top=render(&m,rect,Camera::new(0,135).unwrap(),[227,229,206]).unwrap();let tilt=render(&m,rect,Camera::default(),[227,229,206]).unwrap();assert_ne!(top.rgba,tilt.rgba);assert_ne!(tilt.rgba,render_with_light(&m,rect,Camera::default(),[227,229,206],Lighting::Night).unwrap().rgba);assert!(tilt.triangles>10);
  let mut mesh=Mesh::default();let x=[[-30.,-30.,40.],[30.,-30.,40.],[0.,30.,40.]];mesh.triangle(x,[255,0,0],1,false).unwrap();mesh.triangle(x.map(|mut p|{p[2]=0.;p}),[0,255,0],2,false).unwrap();let r=render(&mesh,rect,Camera::new(0,0).unwrap(),[0;3]).unwrap();assert_eq!(&r.rgba[(256*512+256)*4..(256*512+256)*4+3],&[255,0,0]);
 }
 #[test]fn building_roof_scope_survives_shadow_and_tail_mutations(){
  let mut m=Mesh::default();m.set_dem_surface(true);
  let r=vec![[0.,0.],[8.,0.],[8.,8.],[0.,8.]];
  m.building_prism(&[r[0],r[1],r[2],r[0],r[2],r[3]],&[r.clone()],10.,[100;3],1).unwrap();
  let start=m.triangles().len();
  m.prism(&[r[0],r[1],r[2],r[0],r[2],r[3]],&[r],4.,[50;3],2).unwrap();
  m.roof_triangle([[0.,0.,0.],[0.,2.,0.],[0.,0.,2.]],[100;3],3).unwrap();
  assert_eq!(m.triangles().iter().enumerate().filter(|(i,_)|m.is_roof(*i)).count(),2);
  assert!((start..m.triangles().len()).all(|i|!m.is_roof(i)));
  m.clear_flat_shadow_geometry();
  assert_eq!(m.triangles().iter().enumerate().filter(|(i,_)|m.is_roof(*i)).count(),2);
  let n=m.triangles().len();m.truncate(n-1);m.triangle([[0.,0.,1.],[1.,0.,1.],[0.,1.,1.]],[0;3],3,true).unwrap();
  assert!(!m.is_roof(n-1));
 }
 #[test]fn drape_sidecar_matches_mesh_mutations(){
  let mut m=Mesh::default();let v=[[0.,0.,0.],[1.,0.,0.],[0.,1.,0.]];
  m.triangle(v,[50;3],1,false).unwrap();
  m.add_draped(Triangle{vertices:v,color:[80;3],order:2,lit:true,shadow:false}).unwrap();
  assert!(!m.is_draped(0)&&m.is_draped(1)&&!m.is_draped(2));
  m.triangle(v,[90;3],3,true).unwrap();assert!(!m.is_draped(2));
  let tail=m.take_tail(2);assert_eq!(tail.len(),1);assert!(m.is_draped(1)&&!m.is_draped(2));
  m.truncate(1);m.triangle(v,[99;3],2,true).unwrap();assert!(!m.is_draped(1));
 }
 #[test]fn explicit_meshes_and_bounds(){let mut m=Mesh::default();m.terrain_grid([0.,0.],[10.,10.],2,2,&[0.,5.,8.,12.],[130,160,91],1).unwrap();m.obj("v 0 0 0\nv 5 0 0\nv 0 5 3\nf 1 2 3\n",[0.,0.,0.],1.,[200,140,110],2).unwrap();assert_eq!(m.triangles().len(),3);assert!(Camera::new(90,0).is_err());assert!(TileRect::new(23,0,0,1).is_err());assert!(m.obj("v 0 0 0\nf 1 2 3",[0.;3],1.,[0;3],1).is_err());}
 #[test]fn flat_road_strip_and_round_joint_have_consistent_upward_lighting(){
  let mut m=Mesh::default();m.road(&[[-40.,0.],[0.,0.],[45.,20.]],8.,[170,120,70],1).unwrap();
  let rect=TileRect::new(19,(1<<18)-1,(1<<18)-1,2).unwrap();let camera=Camera::new(0,0).unwrap();
  let mpp=metres_per_pixel(rect.z);let pixel=|x:f64,y:f64|(((256.-y/mpp).round()as usize)*512+(256.+x/mpp).round()as usize)*4;
  let joint=pixel(-40.,0.);let segment=pixel(-20.,0.);
  for light in [Lighting::Bright,Lighting::Dawn,Lighting::Sunset]{
   let mut a=render_with_quality(&m,rect,camera,[1;3],light,1).unwrap();
   assert_eq!(&a.rgba[joint..joint+4],&a.rgba[segment..segment+4],"same road material must not form bright circles at joints in {light:?}");
   // CPU server uses geometry-light quality >=1 for these presets.
   super::super::oblique_lighting::apply(&m,rect,camera,light,super::super::oblique_lighting::LightingOptions{quality:1,..Default::default()},&mut a.rgba).unwrap();
   assert_eq!(&a.rgba[joint..joint+4],&a.rgba[segment..segment+4],"geometry normals must also agree");
  }
  assert_eq!(m.triangles().len(),20);
  assert!(m.triangles().iter().all(|t|normal(t.vertices)[2]>0.&&!t.lit&&!t.shadow));
 }
 #[test]fn building_material_sidecar_tracks_mesh_mutations(){
  use super::super::building_material::{BuildingMaterial,MaterialSurface};
  let mut m=Mesh::default();let v=[[0.,0.,1.],[2.,0.,1.],[2.,2.,1.]];
  m.roof_triangle(v,[100;3],2).unwrap();let skin=MaterialSurface{kind:BuildingMaterial::Tiles,uv:[[0.,0.],[1.,0.],[1.,1.]],repeat_m:4.,strength:1.,night_emission:crate::engine::building_material::NightEmission::Off};m.set_material_surface(0,Some(skin));
  m.add(Triangle{vertices:v,color:[0;3],order:0,lit:false,shadow:true}).unwrap();
  m.triangle(v,[80;3],3,true).unwrap();m.set_material_surface(2,Some(skin));
  m.clear_flat_shadow_geometry();assert_eq!(m.material_surface(1),Some(&skin));assert_eq!(m.material_surface(0),Some(&skin));
  m.translate_nonshadow_from(1,4.).unwrap();assert_eq!(m.material_surface(1),Some(&skin));assert_eq!(m.triangles()[1].vertices[0][2],5.);
  m.truncate(1);assert!(m.material_surface(1).is_none());
 }

 #[test]fn material_textured_sibling_tiles_match_metatile(){
  use super::super::building_material::{self,BuildingMaterial};
  let z=19;let m=metres_per_pixel(z);let tx=1u32<<(z-1);let ty=tx-2;let rect=TileRect::new(z,tx,ty,2).unwrap();
  let west=0.;let north=512.*m;let p=[[west,north,10.],[west+512.*m,north,10.],[west+512.*m,north-512.*m,10.],[west,north-512.*m,10.]];
  let mut mesh=Mesh::default();for t in [[p[0],p[1],p[2]],[p[0],p[2],p[3]]]{let mut v=t;v.swap(1,2);mesh.roof_triangle(v,[136,109,91],3).unwrap();let skin=building_material::chart(BuildingMaterial::Tiles,v,[0.,0.],[1.,0.],1.,1.,7,1.).unwrap();mesh.set_material_surface(mesh.triangles().len()-1,Some(skin));}
  let c=Camera::new(0,135).unwrap();let full=render_with_quality(&mesh,rect,c,[200;3],Lighting::Day,1).unwrap();
  for dy in 0..2u32{for dx in 0..2u32{let tile=render_with_quality(&mesh,TileRect::new(z,tx+dx,ty+dy,1).unwrap(),c,[200;3],Lighting::Day,1).unwrap();for y in 0..256usize{let src=((dy as usize*256+y)*512+dx as usize*256)*4;assert_eq!(&tile.rgba[y*256*4..(y+1)*256*4],&full.rgba[src..src+256*4]);}}}
 }

 #[test]fn elevated_part_is_closed_above_ground_and_shadow_shifted(){
  let r=vec![[1.,1.],[9.,1.],[9.,9.],[1.,9.]];let roof=[r[0],r[1],r[2],r[0],r[2],r[3]];
  let mut m=Mesh::default();m.building_prism(&roof,&[r],3.,[100;3],2).unwrap();
  let shadow=m.triangles().iter().find(|t|t.shadow).unwrap().vertices[0];m.raise_building_from(0,10.,&roof,[100;3],2).unwrap();
  let v:Vec<_>=m.triangles().iter().filter(|t|!t.shadow).flat_map(|t|t.vertices).collect();
  assert!(v.iter().all(|p|p[2]>=10.&&p[2]<=13.));assert!(v.iter().any(|p|p[2]==13.));
  let bottom=m.triangles().iter().find(|t|t.vertices.iter().all(|p|p[2]==10.));assert!(bottom.is_some()&&normal(bottom.unwrap().vertices)[2]<0.);
  let raised=m.triangles().iter().find(|t|t.shadow).unwrap().vertices[0];assert!((raised[0]-shadow[0]+SUN[0]*10./SUN[2]).abs()<1e-10);assert_eq!(raised[2],0.);
 }

}
