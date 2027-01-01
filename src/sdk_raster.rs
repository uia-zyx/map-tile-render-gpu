//! Optional local GDAL bridge. No CLI, temporary datasets, remote VSI, or server.
use anyhow::{anyhow, ensure, Result};
#[cfg(feature="sdk-gdal")]
use anyhow::Context;
use crate::tile::Tile;
use std::path::{Path, PathBuf};

/// A reusable, explicitly local RGB(A) Byte raster source. With the optional
/// sdk-gdal feature, each render opens the physical dataset via libGDAL and
/// warps exactly a native XYZ tile in memory. NoData and source alpha flow
/// through GDAL's native warp. Unsupported band layouts/CRS fail explicitly.
pub struct LocalRaster {
    path: PathBuf,
}
impl LocalRaster {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        #[cfg(not(feature="sdk-gdal"))]
        { let _=path; return Err(anyhow!("RustMap native raster support requires the sdk-gdal feature")); }
        #[cfg(feature="sdk-gdal")]
        {
            let path=path.as_ref().canonicalize().context("local raster path unavailable")?;
            ensure!(path.is_file(), "native raster must be a regular local file");
            let name=path.to_str().context("native raster path must be UTF-8")?;
            ensure!(!name.contains("://")&&!name.starts_with("/vsi"),"native raster requires a physical local file");
            ensure!(path.extension().and_then(|v|v.to_str()).is_some_and(|x|matches!(x.to_ascii_lowercase().as_str(),"tif"|"tiff"|"mbtiles")),
                "native raster supports GeoTIFF/COG and raster MBTiles");
            let gdal=bridge::library()?;
            gdal.validate(&path)?;
            Ok(Self{path})
        }
    }
    pub fn render_rgba(&self,tile:Tile) -> Result<Vec<u8>> {
        ensure!(Tile::new(tile.z,tile.x,tile.y)?==tile,"native raster expects ordinary XYZ tile");
        #[cfg(not(feature="sdk-gdal"))]
        {let _=&self.path; Err(anyhow!("RustMap native raster support requires the sdk-gdal feature"))}
        #[cfg(feature="sdk-gdal")]
        {bridge::library()?.render(&self.path,tile)}
    }
}

#[cfg(feature="sdk-gdal")]
mod bridge {
    use super::*;
    use libloading::Library;
    use std::{ffi::{c_void,c_char,c_int,CStr,CString},ptr,sync::{Arc,Mutex,OnceLock},time::{Duration,Instant}};
    type Handle=*mut c_void;
    type ErrorHandler=unsafe extern "C" fn(c_int,c_int,*const c_char);
    type Progress=unsafe extern "C" fn(f64,*const c_char,*mut c_void)->c_int;

    pub(super) struct Gdal {
        _lib:Library,
        open:unsafe extern "C" fn(*const c_char,u32,*const *const c_char,*const *const c_char,*const *const c_char)->Handle,
        close:unsafe extern "C" fn(Handle)->c_int,
        count:unsafe extern "C" fn(Handle)->c_int,
        xsize:unsafe extern "C" fn(Handle)->c_int,
        ysize:unsafe extern "C" fn(Handle)->c_int,
        projection:unsafe extern "C" fn(Handle)->*const c_char,
        geotransform:unsafe extern "C" fn(Handle,*mut f64)->c_int,
        band:unsafe extern "C" fn(Handle,c_int)->Handle,
        band_type:unsafe extern "C" fn(Handle)->c_int,
        color:unsafe extern "C" fn(Handle)->c_int,
        io:unsafe extern "C" fn(Handle,c_int,c_int,c_int,c_int,c_int,*mut c_void,c_int,c_int,c_int,c_int,c_int)->c_int,
        get_config:unsafe extern "C" fn(*const c_char,*const c_char)->*const c_char,
        set_config:unsafe extern "C" fn(*const c_char,*const c_char),
        network_enabled:unsafe extern "C" fn()->c_int,
        push_error:unsafe extern "C" fn(ErrorHandler),
        pop_error:unsafe extern "C" fn(),
        quiet_error:ErrorHandler,
        options_new:unsafe extern "C" fn(*mut *mut c_char,Handle)->Handle,
        options_free:unsafe extern "C" fn(Handle),
        set_progress:unsafe extern "C" fn(Handle,Progress,*mut c_void),
        warp:unsafe extern "C" fn(*const c_char,Handle,c_int,*mut Handle,Handle,*mut c_int)->Handle,
    }

    static GDAL:OnceLock<Mutex<Option<Arc<Gdal>>>>=OnceLock::new();
    pub(super) fn library()->Result<Arc<Gdal>> {
        let mut slot=GDAL.get_or_init(||Mutex::new(None)).lock().map_err(|_|anyhow!("native GDAL loader poisoned"))?;
        if let Some(value)=&*slot{return Ok(value.clone());}
        let lib=if let Some(path)=std::env::var_os("RUSTMAP_GDAL_LIBRARY"){
            unsafe{Library::new(path)}.map_err(|_|anyhow!("configured GDAL shared library could not be loaded"))?
        }else{
            #[cfg(target_os="windows")]
            let names=["gdal.dll","gdal310.dll","gdal309.dll","gdal308.dll","gdal307.dll"];
            #[cfg(target_os="macos")]
            let names=["libgdal.dylib"];
            #[cfg(not(any(target_os="windows",target_os="macos")))]
            let names=["libgdal.so","libgdal.so.38","libgdal.so.37","libgdal.so.36","libgdal.so.35","libgdal.so.34","libgdal.so.33"];
            names.iter().find_map(|name|unsafe{Library::new(name).ok()})
                .context("GDAL >=3.7 not found; configure RUSTMAP_GDAL_LIBRARY")?
        };
        let version:unsafe extern "C" fn(*const c_char)->*const c_char=unsafe{*lib.get(b"GDALVersionInfo\0")?};
        let version=unsafe{version(c"VERSION_NUM".as_ptr())};
        ensure!(!version.is_null(),"GDAL did not report version");
        let num=unsafe{CStr::from_ptr(version)}.to_str()?.parse::<u32>()?;
        ensure!(num>=3_070_000 && num<4_000_000,"native SDK requires GDAL >=3.7 and <4");
        macro_rules! sym {($name:literal)=>{unsafe{*lib.get(concat!($name,"\0").as_bytes())?}};}
        let register:unsafe extern "C" fn()=sym!("GDALAllRegister");
        let gdal=Gdal {
            open:sym!("GDALOpenEx"), close:sym!("GDALClose"), count:sym!("GDALGetRasterCount"),
            xsize:sym!("GDALGetRasterXSize"),ysize:sym!("GDALGetRasterYSize"),
            projection:sym!("GDALGetProjectionRef"),geotransform:sym!("GDALGetGeoTransform"),
            band:sym!("GDALGetRasterBand"),band_type:sym!("GDALGetRasterDataType"),color:sym!("GDALGetRasterColorInterpretation"),
            io:sym!("GDALRasterIO"),get_config:sym!("CPLGetThreadLocalConfigOption"),set_config:sym!("CPLSetThreadLocalConfigOption"),
            network_enabled:sym!("OSRGetPROJEnableNetwork"),push_error:sym!("CPLPushErrorHandler"),pop_error:sym!("CPLPopErrorHandler"),
            quiet_error:sym!("CPLQuietErrorHandler"),options_new:sym!("GDALWarpAppOptionsNew"),
            options_free:sym!("GDALWarpAppOptionsFree"),set_progress:sym!("GDALWarpAppOptionsSetProgress"),warp:sym!("GDALWarp"),
            _lib:lib,
        };
        unsafe{register();}
        let gdal=Arc::new(gdal); *slot=Some(gdal.clone()); Ok(gdal)
    }

    // Restore every caller thread option and diagnostic handler, even on error.
    struct Config<'a>{g:&'a Gdal, prior:Vec<(&'static CStr,Option<CString>)>}
    impl<'a> Config<'a> {
        fn new(g:&'a Gdal)->Result<Self>{
            ensure!(unsafe{(g.network_enabled)()}==0,"native GDAL refuses enabled PROJ networking; configure your application's PROJ offline");
            unsafe{(g.push_error)(g.quiet_error);}
            let mut cfg=Self{g,prior:Vec::new()};
            for (key,value) in [(c"PROJ_NETWORK",c"OFF"),(c"GDAL_PAM_ENABLED",c"NO"),(c"GDAL_NUM_THREADS",c"1")] {
                let old=unsafe{(g.get_config)(key.as_ptr(),ptr::null())};
                let old=(!old.is_null()).then(||unsafe{CStr::from_ptr(old).to_owned()});
                cfg.prior.push((key,old));
                unsafe{(g.set_config)(key.as_ptr(),value.as_ptr());}
            }
            Ok(cfg)
        }
    }
    impl Drop for Config<'_>{
        fn drop(&mut self){
            for (key,value) in self.prior.iter().rev(){
                unsafe{(self.g.set_config)(key.as_ptr(),value.as_ref().map_or(ptr::null(),|v|v.as_ptr()));}
            }
            unsafe{(self.g.pop_error)();}
        }
    }
    struct Dataset<'a>{g:&'a Gdal,id:Handle}
    impl Drop for Dataset<'_>{fn drop(&mut self){unsafe{(self.g.close)(self.id);}}}
    struct Options<'a>{g:&'a Gdal,id:Handle}
    impl Drop for Options<'_>{fn drop(&mut self){unsafe{(self.g.options_free)(self.id);}}}
    unsafe extern "C" fn progress(_:f64,_:*const c_char,ctx:*mut c_void)->c_int{
        if ctx.is_null(){return 0;}
        if Instant::now()<unsafe{*(ctx.cast::<Instant>())}{1}else{0}
    }
    impl Gdal {
        fn open<'a>(&'a self,path:&Path)->Result<Dataset<'a>>{
            let path=CString::new(path.to_str().context("native raster path must be UTF-8")?)?;
            let allowed=[c"GTiff".as_ptr(),c"MBTiles".as_ptr(),ptr::null()];
            let id=unsafe{(self.open)(path.as_ptr(),2,allowed.as_ptr(),ptr::null(),ptr::null())};
            ensure!(!id.is_null(),"native GDAL could not open supported local raster");
            let ds=Dataset{g:self,id};
            let bands=unsafe{(self.count)(id)};
            ensure!(matches!(bands,3|4),"native raster requires RGB(A) Byte bands");
            ensure!(unsafe{(self.xsize)(id)}>0&&unsafe{(self.ysize)(id)}>0,"native raster has empty dimensions");
            for i in 1..=bands {
                let band=unsafe{(self.band)(id,i)};
                ensure!(!band.is_null()&&unsafe{(self.band_type)(band)}==1&&unsafe{(self.color)(band)}==i+2,
                    "native raster requires ordered Red, Green, Blue and optional Alpha Byte bands");
            }
            let proj=unsafe{(self.projection)(id)};
            ensure!(!proj.is_null()&&!unsafe{CStr::from_ptr(proj)}.to_bytes().is_empty(),"native raster requires a declared CRS");
            let mut transform=[0.;6];
            ensure!(unsafe{(self.geotransform)(id,transform.as_mut_ptr())}==0&&transform.iter().all(|v|v.is_finite())
                &&(transform[1]*transform[5]-transform[2]*transform[4]).abs()>0.,"native raster requires a valid geotransform");
            Ok(ds)
        }
        pub(super) fn validate(&self,path:&Path)->Result<()>{
            let _config=Config::new(self)?; let _source=self.open(path)?; Ok(())
        }
        pub(super) fn render(&self,path:&Path,tile:Tile)->Result<Vec<u8>>{
            let _config=Config::new(self)?;
            let source=self.open(path)?;
            let mut args=vec!["-overwrite".to_owned(),"-of".into(),"MEM".into(),"-t_srs".into(),"EPSG:3857".into(),"-te".into()];
            args.extend(tile.bounds().into_iter().map(|x|x.to_string()));
            args.extend(["-ts","256","256","-r","bilinear","-wm","64","-dstalpha"].into_iter().map(str::to_owned));
            let mut args=args.into_iter().map(|s|CString::new(s).map(CString::into_bytes_with_nul)).collect::<std::result::Result<Vec<_>,_>>()?;
            let mut ptrs=args.iter_mut().map(|v|v.as_mut_ptr().cast::<c_char>()).chain(std::iter::once(ptr::null_mut())).collect::<Vec<_>>();
            let id=unsafe{(self.options_new)(ptrs.as_mut_ptr(),ptr::null_mut())};
            ensure!(!id.is_null(),"GDAL warp options rejected");
            let opts=Options{g:self,id};
            let mut deadline=Instant::now()+Duration::from_secs(30);
            unsafe{(self.set_progress)(opts.id,progress,(&mut deadline as *mut Instant).cast());}
            let mut src=source.id;let mut usage=0;
            let out=unsafe{(self.warp)(c"".as_ptr(),ptr::null_mut(),1,&mut src,opts.id,&mut usage)};
            ensure!(!out.is_null(),"GDAL local MEM warp failed or reached cooperative deadline");
            let output=Dataset{g:self,id:out};
            ensure!(usage==0&&unsafe{(self.xsize)(out)}==256&&unsafe{(self.ysize)(out)}==256&&unsafe{(self.count)(out)}==4,
                "GDAL warp did not produce RGB(A) tile");
            let mut rgba=vec![0u8;256*256*4];
            for i in 0..4 {
                let band=unsafe{(self.band)(output.id,i+1)};
                ensure!(!band.is_null()&&unsafe{(self.band_type)(band)}==1,"unexpected GDAL warp band type");
                let dest=unsafe{rgba.as_mut_ptr().add(i as usize)};
                ensure!(unsafe{(self.io)(band,0,0,0,256,256,dest.cast(),256,256,1,4,256*4)}==0,"GDAL RGBA read failed");
            }
            // Transparent RGB has no visible color; align straight-alpha compositor contract.
            for p in rgba.chunks_exact_mut(4){if p[3]==0{p[..3].fill(0);}}
            Ok(rgba)
        }
    }
}
