//! Conservative native-geometry membership for the opt-in parent DATA cache.
//! GEOS sees original 2D EWKB, not rounded renderer GeoJSON. Prove against
//! inner/outer rectangles; uncertainty returns None and uses exact PostGIS.
use libloading::Library;
use std::{ffi::{c_char,c_int,c_void,CStr},sync::OnceLock};
type Ctx=*mut c_void;
type Geom=*mut c_void;
type Reader=*mut c_void;
pub(super) type Version=[u8;3];
const MAX_GEOM_BYTES:usize=512*1024;
const MAX_PROOFS:usize=256;
const MAX_PROOF_BYTES:usize=2*1024*1024;
// Native blocks/pages are already bounded to 8 MiB. Expand the ordinary
// proof allowance only under the existing shared large-source admission.
const EXPANDED_MAX_GEOM:usize=4*1024*1024;
const EXPANDED_MAX_PROOFS:usize=1024;
const EXPANDED_MAX_BYTES:usize=8*1024*1024;
pub(super) fn version(s:&str)->Option<Version>{
    let (release,capi)=s.split_once("-CAPI-")?;
    if !capi.starts_with("1."){return None;}
    let mut v=release.split('.');let out=[v.next()?.parse().ok()?,v.next()?.parse().ok()?,v.next()?.parse().ok()?];
    if v.next().is_some(){return None;}Some(out)
}
fn compatible_local(v:Version)->bool{v[0]==3&&(11..=14).contains(&v[1])}
// Server and renderer have different requirements: the rectangle C API
// is loaded only locally; server 3.15.1 is the real PostGIS 16-3.7 fixture.
// Both use GEOS 3 ordinary linear XY predicates, with conservative inner/
// outer bounds and exact SQL fallback. Later unknown families stay closed.
fn compatible_server(v:Version)->bool{v[0]==3&&(11..=15).contains(&v[1])}
struct Api{
    _library:Library,version:Version,
    init:unsafe extern "C" fn()->Ctx,finish:unsafe extern "C" fn(Ctx),
    reader:unsafe extern "C" fn(Ctx)->Reader,read:unsafe extern "C" fn(Ctx,Reader,*const u8,usize)->Geom,reader_free:unsafe extern "C" fn(Ctx,Reader),
    rectangle:unsafe extern "C" fn(Ctx,f64,f64,f64,f64)->Geom,free:unsafe extern "C" fn(Ctx,Geom),
    typ:unsafe extern "C" fn(Ctx,*const c_void)->c_int,srid:unsafe extern "C" fn(Ctx,*const c_void)->c_int,dimension:unsafe extern "C" fn(Ctx,*const c_void)->c_int,
    valid:unsafe extern "C" fn(Ctx,*const c_void)->c_char,empty:unsafe extern "C" fn(Ctx,*const c_void)->c_char,
    intersects:unsafe extern "C" fn(Ctx,*const c_void,*const c_void)->c_char,
}
impl Api{
    fn load()->Option<Self>{unsafe{
        // Fixed system library, not a request path or dynamic user filename.
        #[cfg(target_os="linux")]const NAME:&str="libgeos_c.so.1";
        #[cfg(target_os="macos")]const NAME:&str="libgeos_c.dylib";
        #[cfg(target_os="windows")]const NAME:&str="geos_c.dll";
        #[cfg(not(any(target_os="linux",target_os="macos",target_os="windows")))]const NAME:&str="libgeos_c.so";
        let l=Library::new(NAME).ok()?;
        let v=*l.get::<unsafe extern "C" fn()->*const c_char>(b"GEOSversion\0").ok()?;let ptr=v();if ptr.is_null(){return None;}let version=version(CStr::from_ptr(ptr).to_str().ok()?)?;if !compatible_local(version){return None;}
        macro_rules! sym{($n:literal)=>{*l.get(concat!($n,"\0").as_bytes()).ok()?}}
        Some(Self{version,init:sym!("GEOS_init_r"),finish:sym!("GEOS_finish_r"),reader:sym!("GEOSWKBReader_create_r"),read:sym!("GEOSWKBReader_read_r"),reader_free:sym!("GEOSWKBReader_destroy_r"),rectangle:sym!("GEOSGeom_createRectangle_r"),free:sym!("GEOSGeom_destroy_r"),typ:sym!("GEOSGeomTypeId_r"),srid:sym!("GEOSGetSRID_r"),dimension:sym!("GEOSGeom_getCoordinateDimension_r"),valid:sym!("GEOSisValid_r"),empty:sym!("GEOSisEmpty_r"),intersects:sym!("GEOSIntersects_r"),_library:l})
    }}
}
static API:OnceLock<Option<Api>>=OnceLock::new();
fn api()->Option<&'static Api>{API.get_or_init(Api::load).as_ref()}
pub(super) fn local_version()->Option<Version>{Some(api()?.version)}
fn ewkb_header(bytes:&[u8],srid:i32)->Option<u32>{
    // EWKB root SRID must match the original PostGIS source. No Z/M or
    // curved/collection types; subgeometry validity/dimension checked by GEOS.
    let le=match *bytes.first()?{0=>false,1=>true,_=>return None};
    let word=|at:usize|{let v:[u8;4]=bytes.get(at..at+4)?.try_into().ok()?;Some(if le{u32::from_le_bytes(v)}else{u32::from_be_bytes(v)})};
    let kind=word(1)?;let native=word(5)?;if kind&0xffff_fff0!=0x2000_0000||native!=srid as u32{return None;}
    let k=kind&15;matches!(k,2|3|4|5|6).then_some(k)
}
pub(super) struct Proof{
    api:&'static Api,ctx:Ctx,reader:Reader,inner:Geom,outer:Geom,srid:i32,count:usize,bytes:usize,
    block_bytes:usize,block_rows:usize,pre_reserved:bool,expanded:bool,reservation:Option<super::sources::LargeParentReservation>,
}
impl Proof{
    pub(super) fn new(server:Version,srid:i32,bbox:[f64;4],epsilon:f64)->Option<Self>{
        Self::new_for_block(server,srid,bbox,epsilon,0,0,false)
    }
    pub(super) fn new_for_block(server:Version,srid:i32,bbox:[f64;4],epsilon:f64,block_bytes:usize,block_rows:usize,pre_reserved:bool)->Option<Self>{
        let api=api()?;if !compatible_server(server)||server[0]!=api.version[0]||!matches!(srid,4326|3857)||!epsilon.is_finite()||epsilon<=0.{return None;}
        let [a,b,c,d]=bbox;if !bbox.iter().all(|v|v.is_finite())||a+epsilon>=c-epsilon||b+epsilon>=d-epsilon{return None;}
        unsafe{let ctx=(api.init)();if ctx.is_null(){return None;}
            let mut proof=Self{api,ctx,reader:std::ptr::null_mut(),inner:std::ptr::null_mut(),outer:std::ptr::null_mut(),srid,count:0,bytes:0,block_bytes,block_rows,pre_reserved,expanded:false,reservation:None};
            proof.reader=(api.reader)(ctx);proof.inner=(api.rectangle)(ctx,a+epsilon,b+epsilon,c-epsilon,d-epsilon);proof.outer=(api.rectangle)(ctx,a-epsilon,b-epsilon,c+epsilon,d+epsilon);
            if proof.reader.is_null()||proof.inner.is_null()||proof.outer.is_null(){return None;}Some(proof)
        }
    }
    pub(super) fn classify(&mut self,bytes:&[u8],bounds:[f64;4])->Option<bool>{self.classify_detailed(bytes,bounds).ok()}
    pub(super) fn classify_detailed(&mut self,bytes:&[u8],bounds:[f64;4])->Result<bool,&'static str>{
        let kind=ewkb_header(bytes,self.srid).ok_or("native_ewkb_unsupported")?;
        let (xmax,ymax)=if self.srid==4326{(180.,90.)}else{(1e8,1e8)};
        if !bounds.iter().all(|v|v.is_finite())||bounds[0]< -xmax||bounds[2]>xmax||bounds[1]< -ymax||bounds[3]>ymax{return Err("native_bounds_unsupported");}
        let total=self.bytes.checked_add(bytes.len()).ok_or("native_proof_work_budget")?;
        if bytes.len()>MAX_GEOM_BYTES||self.count>=MAX_PROOFS||total>MAX_PROOF_BYTES{
            // The input block is checksummed, bounded native data. A larger
            // GEOS job is allowed only within its actual page/row bound and
            // the same 512 MiB/1 GiB shared source memory admission.
            if self.block_bytes==0||self.block_bytes>EXPANDED_MAX_BYTES||bytes.len()>EXPANDED_MAX_GEOM||self.count>=EXPANDED_MAX_PROOFS.min(self.block_rows)||total>self.block_bytes.min(EXPANDED_MAX_BYTES){return Err("native_proof_work_budget");}
            if !self.expanded{
                if !self.pre_reserved{
                    let mut r=super::sources::LargeParentReservation::new();
                    r.begin_page(0,0,self.block_bytes,self.block_rows).map_err(|e|match e{super::sources::LargeParentBudgetError::Dense=>"native_proof_work_budget",super::sources::LargeParentBudgetError::Busy=>"native_proof_memory_busy"})?;
                    self.reservation=Some(r);
                }
                self.expanded=true;
            }
        }
        self.count+=1;self.bytes=total;
        let a=self.api;let ctx=self.ctx;
        unsafe{let g=(a.read)(ctx,self.reader,bytes.as_ptr(),bytes.len());if g.is_null(){return Err("native_geos_decode");}
            let result=(||{let expected=match kind{2=>1,3=>3,4=>4,5=>5,6=>6,_=>return Err("native_ewkb_unsupported")};
                if (a.typ)(ctx,g)!=expected||(a.srid)(ctx,g)!=self.srid||(a.dimension)(ctx,g)!=2||(a.empty)(ctx,g)!=0{return Err("native_geometry_unsupported");}
                if (a.valid)(ctx,g)!=1{return Err("native_geometry_invalid");}
                // The exact native query rectangle lies between these bounds.
                // A positive INNER or negative OUTER predicate is sufficient.
                // Do not guess boundary-only or GEOS-error membership.
                match (a.intersects)(ctx,g,self.inner){1=>Ok(true),0=>match (a.intersects)(ctx,g,self.outer){0=>Ok(false),1=>Err("native_boundary_uncertain"),_=>Err("native_geos_predicate")},_=>Err("native_geos_predicate")}
            })();(a.free)(ctx,g);result
        }
    }
}
impl Drop for Proof{fn drop(&mut self){unsafe{let a=self.api;if !self.inner.is_null(){(a.free)(self.ctx,self.inner);}if !self.outer.is_null(){(a.free)(self.ctx,self.outer);}if !self.reader.is_null(){(a.reader_free)(self.ctx,self.reader);}(a.finish)(self.ctx);}}}
#[cfg(test)]mod tests{
    use super::*;
    fn line(coords:&[[f64;2]])->Vec<u8>{let mut b=vec![1];b.extend(0x2000_0002u32.to_le_bytes());b.extend(3857u32.to_le_bytes());b.extend((coords.len() as u32).to_le_bytes());for p in coords{for v in p{b.extend(v.to_le_bytes());}}b}
    fn polygon(coords:&[[f64;2]])->Vec<u8>{let mut b=vec![1];b.extend(0x2000_0003u32.to_le_bytes());b.extend(3857u32.to_le_bytes());b.extend(1u32.to_le_bytes());b.extend((coords.len() as u32).to_le_bytes());for p in coords{for v in p{b.extend(v.to_le_bytes());}}b}
    #[test]fn expanded_valid_native_proof_is_bounded_and_exact(){
        let Some(v)=local_version()else{return;};
        let coords=(0..40000).map(|i|[-5.+20.*f64::from(i)/39999.,5.]).collect::<Vec<_>>();
        let wkb=line(&coords);assert!(wkb.len()>MAX_GEOM_BYTES);
        let mut old=Proof::new(v,3857,[0.,0.,10.,10.],0.001).unwrap();
        assert_eq!(old.classify_detailed(&wkb,[-5.,5.,15.,5.]),Err("native_proof_work_budget"));
        let mut expanded=Proof::new_for_block(v,3857,[0.,0.,10.,10.],0.001,wkb.len()*5+1024,5,false).unwrap();
        for _ in 0..5{assert_eq!(expanded.classify_detailed(&wkb,[-5.,5.,15.,5.]),Ok(true));}
        assert!(expanded.reservation.is_some());assert_eq!(expanded.classify_detailed(&wkb,[-5.,5.,15.,5.]),Err("native_proof_work_budget"));
    }
    #[test]fn ordinary_native_inner_outer_and_invalid(){let Some(v)=local_version()else{return};let mut p=Proof::new(v,3857,[0.,0.,10.,10.],0.001).unwrap();
        assert_eq!(p.classify(&line(&[[-2.,5.],[12.,5.]]),[-2.,5.,12.,5.]),Some(true));
        // Envelope overlaps but line passes outside the rectangle.
        assert_eq!(p.classify(&line(&[[-5.,5.],[-5.,15.],[5.,15.]]),[-5.,5.,5.,15.]),Some(false));
        assert_eq!(p.classify(&line(&[[-0.0001,0.],[-0.0001,10.]]),[-0.0001,0.,-0.0001,10.]),None);
        assert_eq!(p.classify(&polygon(&[[0.,0.],[10.,10.],[0.,10.],[10.,0.],[0.,0.]]),[0.,0.,10.,10.]),None);
        let mut wrong=line(&[[0.,0.],[10.,10.]]);wrong[5..9].copy_from_slice(&4326u32.to_le_bytes());assert_eq!(p.classify(&wrong,[0.,0.,10.,10.]),None);
        assert!(Proof::new([2,0,0],3857,[0.,0.,10.,10.],0.001).is_none());
        assert!(Proof::new([3,16,0],3857,[0.,0.,10.,10.],0.001).is_none());
        let mut current_server=Proof::new([3,15,1],3857,[0.,0.,10.,10.],0.001).unwrap();
        assert_eq!(current_server.classify(&line(&[[-2.,5.],[12.,5.]]),[-2.,5.,12.,5.]),Some(true));
    }
}
