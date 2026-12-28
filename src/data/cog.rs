//! Local, physical GeoTIFF -> COG preparation. No network/VRT, reprojection,
//! implicit JPEG, arbitrary GDAL options or changes to the original.
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, io::{Read, Write}, path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum RasterKind { #[default] Imagery, Dem, Categorical }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Compression { #[default] Deflate, Zstd, Jpeg }
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CogOptions {
    #[serde(default)] pub kind: RasterKind,
    #[serde(default)] pub compression: Compression,
    #[serde(default="block")] pub block_size: u16,
    #[serde(default="quality")] pub jpeg_quality: u8,
    #[serde(default="nearest")] pub categorical_nearest: bool,
}
fn block()->u16{512}
fn quality()->u8{85}
fn nearest()->bool{true}
impl Default for CogOptions { fn default()->Self{Self{kind:RasterKind::Imagery,compression:Compression::Deflate,block_size:block(),jpeg_quality:quality(),categorical_nearest:true}} }
impl CogOptions{
    pub fn validate(self)->Result<()> {
        ensure!([128,256,512,1024].contains(&self.block_size),"unsupported block size");
        ensure!((70..=95).contains(&self.jpeg_quality),"JPEG quality must be 70–95");
        ensure!(self.compression!=Compression::Jpeg||self.kind==RasterKind::Imagery,"JPEG only for explicit imagery");
        Ok(())
    }
    fn resampling(self)->&'static str{match self.kind{RasterKind::Imagery|RasterKind::Dem=>"AVERAGE",RasterKind::Categorical if self.categorical_nearest=>"NEAREST",RasterKind::Categorical=>"MODE"}}
    fn compression(self)->&'static str { match self.compression {Compression::Deflate=>"DEFLATE",Compression::Zstd=>"ZSTD",Compression::Jpeg=>"JPEG"} }
}
#[derive(Clone, Copy, Debug)]
pub struct CogLimits {
    pub max_cells:u64, pub max_input_bytes:u64, pub max_output_bytes:u64, pub max_decoded_bytes:u64,
    pub timeout:Duration, pub cache_mib:u16, pub threads:u8,
}
impl Default for CogLimits{
    fn default()->Self{Self{max_cells:1_000_000_000,max_input_bytes:16*1024*1024*1024,max_output_bytes:8*1024*1024*1024,max_decoded_bytes:32*1024*1024*1024,timeout:Duration::from_secs(1800),cache_mib:128,threads:2}}
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct CogManifest {
    pub version:u8, pub source_sha256:String, pub result_sha256:String,
    pub input_bytes:u64, pub output_bytes:u64, pub width:u64, pub height:u64,
    pub band_types:Vec<String>, pub overview_sizes:Vec<[u64;2]>,
    pub options:CogOptions, pub overview_resampling:String, pub layout:String,
    pub crs:Value, pub geotransform:Value, pub nodata:Vec<Value>, pub mask_flags:Vec<Value>,
}
#[derive(Debug,Clone,Copy)]
pub enum Stage { Inspect, Convert, Verify, Publish }
fn digest(path:&Path)->Result<String>{let mut r=fs::File::open(path)?;let mut buf=[0u8;65536];let mut h=Sha256::new();loop{let n=r.read(&mut buf)?;if n==0{break}h.update(&buf[..n]);} Ok(h.finalize().iter().map(|b|format!("{b:02x}")).collect())}
fn physical(path:&Path,limit:u64)->Result<u64>{
    let md=fs::symlink_metadata(path)?;ensure!(md.is_file()&&!md.file_type().is_symlink()&&md.len()>=4&&md.len()<=limit,"invalid physical TIFF or byte limit");
    ensure!(path.extension().and_then(|v|v.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("tif")||s.eq_ignore_ascii_case("tiff")),"GeoTIFF required");
    let mut magic=[0;4];fs::File::open(path)?.read_exact(&mut magic)?;
    ensure!([*b"II*\0",*b"MM\0*",*b"II+\0",*b"MM\0+"].contains(&magic),"physical GeoTIFF required");
    Ok(md.len())
}
fn sidecars(path:&Path)->Result<()> {
    let name=path.file_name().and_then(|v|v.to_str()).context("file name")?.to_ascii_lowercase();
    let stem=path.file_stem().and_then(|v|v.to_str()).context("file name")?.to_ascii_lowercase();
    let siblings=path.parent().context("missing parent")?;
    for (i,e) in fs::read_dir(siblings)?.enumerate(){ensure!(i<4096,"directory scan limit");let n=e?.file_name().to_string_lossy().to_ascii_lowercase();
        if n!=name&&([format!("{name}.ovr"),format!("{name}.msk"),format!("{name}.aux.xml"),format!("{stem}.tfw"),format!("{stem}.tifw"),format!("{stem}.wld"),format!("{stem}.aux.xml"),format!("{stem}.rrd")].contains(&n)){bail!("external raster sidecars are not supported; consolidate before preparation")}
    }
    Ok(())
}
fn command(program:&str,limits:CogLimits)->Command{
    let mut c=Command::new(program);
    c.kill_on_drop(true).stdin(Stdio::null()).stderr(Stdio::null())
        .env("GDAL_PAM_ENABLED","NO").env("GDAL_DISABLE_READDIR_ON_OPEN","EMPTY_DIR")
        .env("GDAL_CACHEMAX",limits.cache_mib.to_string())
        .env("GDAL_NUM_THREADS",limits.threads.to_string())
        .env("PROJ_NETWORK","OFF").env("CPL_VSIL_CURL_ALLOWED_EXTENSIONS","")
        .env("GDAL_HTTP_TIMEOUT","1");
    c
}
#[cfg(unix)]
fn limit_file(c:&mut Command,maximum:u64){
    // In addition to conservative free-space check, hard per-process file cap
    // prevents a corrupt/poorly compressing input consuming arbitrary disk.
    unsafe { c.pre_exec(move || {
        let r=libc::rlimit{rlim_cur:maximum as libc::rlim_t,rlim_max:maximum as libc::rlim_t};
        if libc::setrlimit(libc::RLIMIT_FSIZE,&r)!=0{return Err(std::io::Error::last_os_error())} Ok(())
    }); }
}
#[cfg(not(unix))]
fn limit_file(_c:&mut Command,_maximum:u64){}
#[cfg(unix)]
fn disk_check(path:&Path,needed:u64)->Result<()>{
    use std::os::unix::ffi::OsStrExt;
    let c=std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut s=std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let rc=unsafe{libc::statvfs(c.as_ptr(),s.as_mut_ptr())};ensure!(rc==0,"cannot assess disk reserve");
    let s=unsafe{s.assume_init()};ensure!((s.f_bavail as u64).saturating_mul(s.f_frsize as u64)>=needed,"insufficient free disk reserve for COG preparation");Ok(())
}
#[cfg(not(unix))]
fn disk_check(_path:&Path,_needed:u64)->Result<()>{Ok(())}
async fn info(path:&Path,limits:CogLimits)->Result<Value>{
    let mut c=command("gdalinfo",limits);c.arg("-json").args(["-if","GTiff"]).arg(path).stdout(Stdio::piped());
    let mut child=c.spawn().context("GDAL gdalinfo unavailable")?;
    let mut stdout=child.stdout.take().context("gdalinfo output")?.take(2*1024*1024+1);
    let mut bytes=Vec::new();
    timeout(limits.timeout.min(Duration::from_secs(30)),async {
        stdout.read_to_end(&mut bytes).await?;ensure!(bytes.len()<=2*1024*1024,"raster metadata limit");
        ensure!(child.wait().await?.success(),"GDAL could not inspect GeoTIFF");Ok::<_,anyhow::Error>(())
    }).await.context("GDAL metadata timeout")??;
    let v:Value=serde_json::from_slice(&bytes)?;
    ensure!(v["driverShortName"]=="GTiff","not a GeoTIFF");
    Ok(v)
}
fn size(info:&Value)->Result<[u64;2]>{
    let w=info["size"][0].as_u64().context("raster width")?;
    let h=info["size"][1].as_u64().context("raster height")?;
    ensure!(w>0&&h>0,"invalid raster dimensions");Ok([w,h])
}
fn inspect(v:&Value,opts:CogOptions,limits:CogLimits)->Result<u64>{
    let [w,h]=size(v)?;
    let bands=v["bands"].as_array().context("raster bands")?;
    ensure!((1..=16).contains(&bands.len()),"unsupported band count");
    ensure!(v["geoTransform"].as_array().is_some_and(|g|g.len()==6&&g.iter().all(|x|x.as_f64().is_some_and(f64::is_finite)))&&v["coordinateSystem"]["wkt"].as_str().is_some_and(|s|!s.is_empty()),"explicit georeferencing required");
    ensure!(v.get("gcps").is_none(),"GCP-only or auxiliary georeferencing unsupported");
    let cells=w.checked_mul(h).context("raster size overflow")?;
    ensure!(cells<=limits.max_cells,"raster cell limit");
    let mut bytes=0u64;
    for b in bands {
        let n=match b["type"].as_str(){Some("Byte"|"Int8")=>1,Some("UInt16"|"Int16")=>2,Some("UInt32"|"Int32"|"Float32")=>4,Some("UInt64"|"Int64"|"Float64")=>8,_=>bail!("unsupported band type")};
        bytes+=n;
        if opts.kind==RasterKind::Categorical{ensure!(!b["type"].as_str().unwrap_or("").starts_with("Float"),"categorical rasters must have integer bands")}
        else{ensure!(b.get("colorTable").is_none(),"indexed palette requires categorical preparation")}
        if opts.compression==Compression::Jpeg{
            ensure!(b["type"]=="Byte"&&b.get("noDataValue").is_none()&&b.get("colorTable").is_none()&&b["colorInterpretation"]!="Alpha"&&b["mask"]["flags"].as_array().is_none_or(|a|a.iter().all(|v|v=="ALL_VALID")),"JPEG only supports unmasked Byte imagery without nodata or palette");
        }
    }
    if opts.kind==RasterKind::Dem{ensure!(bands.len()==1&&bands[0].get("colorTable").is_none(),"DEM requires one numeric elevation band, not indexed imagery")}
    if opts.compression==Compression::Jpeg{ensure!(bands.len()==1||bands.len()==3,"JPEG requires one or three Byte bands")}
    let decoded=cells.checked_mul(bytes).context("decoded size overflow")?;
    ensure!(decoded<=limits.max_decoded_bytes,"decoded raster limit");
    Ok(decoded)
}
fn metadata_equal(a:&Value,b:&Value)->Result<()> {
    for k in ["size","geoTransform","coordinateSystem"]{ensure!(a[k]==b[k],"COG changed raster dimensions, georeferencing or CRS")}
    let x=a["bands"].as_array().context("bands")?;let y=b["bands"].as_array().context("bands")?;
    ensure!(x.len()==y.len(),"COG changed band count");
    for (l,r) in x.iter().zip(y){for k in ["type","noDataValue","colorInterpretation","colorTable","scale","offset","unit"]{ensure!(l[k]==r[k],"COG changed band semantics")};ensure!(l["mask"]["flags"]==r["mask"]["flags"],"COG changed band mask flags");}
    Ok(())
}
/// Produce a new atomically published TIFF. The callback reports actual stages;
/// aborting the future kills the GDAL child. The caller owns source/output paths.
pub async fn prepare_local(input:&Path,output:&Path,opts:CogOptions,limits:CogLimits,mut stage:impl FnMut(Stage))->Result<CogManifest>{
    opts.validate()?;ensure!(limits.threads>0&&limits.threads<=8&&limits.cache_mib>=16&&limits.cache_mib<=512&&limits.max_cells>0&&limits.max_output_bytes>0,"invalid COG resource limits");
    ensure!(!output.exists()&&output.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("tif")||s.eq_ignore_ascii_case("tiff")),"output already exists or is not TIFF");
    physical(input,limits.max_input_bytes)?;let input=input.canonicalize()?;let parent=output.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?;
    let output=parent.join(output.file_name().context("output file name")?);
    ensure!(!output.exists(),"output already exists");
    let input_bytes=physical(&input,limits.max_input_bytes)?;sidecars(&input)?;
    stage(Stage::Inspect);
    let a=info(&input,limits).await?;
    let decoded=inspect(&a,opts,limits)?;
    disk_check(&parent,decoded.saturating_mul(2).saturating_add(limits.max_output_bytes.min(decoded.saturating_mul(2))).saturating_add(128*1024*1024))?;
    let sha=tokio::task::spawn_blocking({let input=input.clone();move||digest(&input)}).await??;
    let temp=tempfile::Builder::new().prefix(".rustmap-cog-").tempdir_in(&parent)?;
    let file=temp.path().join("prepared.tif");
    stage(Stage::Convert);
    let mut c=command("gdal_translate",limits);
    c.env("CPL_TMPDIR",temp.path()).args(["-q","-strict","-if","GTiff","-of","COG"]);
    let options=[format!("COMPRESS={}",opts.compression()),format!("BLOCKSIZE={}",opts.block_size),
        format!("OVERVIEW_RESAMPLING={}",opts.resampling()),"OVERVIEWS=IGNORE_EXISTING".into(),
        format!("NUM_THREADS={}",limits.threads),"BIGTIFF=IF_NEEDED".into(),
        if opts.compression==Compression::Jpeg{format!("QUALITY={}",opts.jpeg_quality)}else{"PREDICTOR=YES".into()}];
    for option in options{c.arg("-co").arg(option);}
    c.arg(&input).arg(&file).stdout(Stdio::null());limit_file(&mut c,limits.max_output_bytes);
    let status=timeout(limits.timeout,c.status()).await.context("COG conversion timeout")??;
    ensure!(status.success(),"COG conversion failed within configured limits");
    stage(Stage::Verify);
    let output_bytes=physical(&file,limits.max_output_bytes)?;
    let b=info(&file,limits).await?;
    ensure!(b["metadata"]["IMAGE_STRUCTURE"]["LAYOUT"]=="COG","GDAL output is not marked COG");
    metadata_equal(&a,&b)?;
    let [width,height]=size(&b)?;
    let bands=b["bands"].as_array().context("bands")?;
    let overview_sizes=bands[0]["overviews"].as_array().map(|a|a.iter().map(size).collect::<Result<Vec<_>>>()).transpose()?.unwrap_or_default();
    if width>opts.block_size as u64||height>opts.block_size as u64{ensure!(!overview_sizes.is_empty(),"COG overviews missing")}
    for band in bands {ensure!(band["block"]==serde_json::json!([opts.block_size,opts.block_size]),"COG block mismatch");}
    let result_sha256=tokio::task::spawn_blocking({let f=file.clone();move||digest(&f)}).await??;
    let source_sha256=tokio::task::spawn_blocking({let input=input.clone();move||digest(&input)}).await??;
    ensure!(sha==source_sha256,"original raster changed during preparation");
    stage(Stage::Publish);
    // tempfile clean-up on every failure; persist_noclobber never overwrites.
    fs::File::open(&file)?.sync_all()?;
    // The temp directory is in the destination directory: hard-link is an
    // atomic no-clobber publication on the same filesystem.
    fs::hard_link(&file,&output).context("could not publish COG without overwriting")?;
    Ok(CogManifest{version:1,source_sha256,result_sha256,input_bytes,output_bytes,width,height,
        band_types:bands.iter().map(|v|v["type"].as_str().unwrap_or("").to_owned()).collect(),
        overview_sizes,options:opts,overview_resampling:opts.resampling().into(),layout:"COG".into(),
        crs:b["coordinateSystem"].clone(),geotransform:b["geoTransform"].clone(),nodata:bands.iter().map(|v|v["noDataValue"].clone()).collect(),
        mask_flags:bands.iter().map(|v|v["mask"]["flags"].clone()).collect()})
}
pub fn write_manifest(path:&Path,value:&CogManifest)->Result<()> {
    let parent=path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut tmp=tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut tmp,value)?;tmp.write_all(b"\n")?;tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|e|e.error)?;Ok(())
}
