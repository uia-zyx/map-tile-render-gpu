//! Trusted-operator streaming inbox. No project copy, archive extraction, URL
//! opening, shell interpolation or automatic PBF import. Only checked files
//! leave a private same-filesystem temporary name.
use super::{shared_store,ApiError,Reply};
use axum::{extract::{Query,Request},http::{header,StatusCode},Json};
use futures_util::StreamExt;
use ring::digest::{Context,SHA256};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{fs::{self,File},io::{self,BufReader,Read,Seek,SeekFrom},path::{Path,PathBuf},time::Duration};
use tokio::{io::{AsyncReadExt,AsyncWriteExt},sync::Semaphore,time::timeout};

const MIB:u64=1024*1024;
const DISK_CHECK_BYTES:u64=8*MIB;
const IDLE_TIMEOUT:Duration=Duration::from_secs(60);
const GDAL_OUTPUT_MAX:u64=MIB;
static UPLOAD:Semaphore=Semaphore::const_new(1);
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UploadQuery{name:String}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Format{Tiff,Pbf,Geojson,Mbtiles,FlatGeobuf}
impl Format{
    fn name(self)->&'static str{match self{Self::Tiff=>"tif",Self::Pbf=>"osm.pbf",Self::Geojson=>"geojson",Self::Mbtiles=>"mbtiles",Self::FlatGeobuf=>"fgb"}}
}
fn bad(msg:&'static str)->ApiError{ApiError(StatusCode::UNPROCESSABLE_ENTITY,msg)}
fn disk_error()->ApiError{ApiError(StatusCode::INSUFFICIENT_STORAGE,"Shared store has insufficient writable disk space or reserve cannot be determined")}
fn internal()->ApiError{ApiError(StatusCode::INTERNAL_SERVER_ERROR,"Shared store upload failed")}
fn unavailable()->ApiError{ApiError(StatusCode::SERVICE_UNAVAILABLE,"Shared store data directory is unavailable")}
fn validate_name(name:&str)->Result<(String,Format),ApiError>{
    if name.is_empty()||name.len()>240||name.starts_with('.')||name.ends_with('.')||name.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|':')){
        return Err(bad("Supply one ordinary filename, not a path"));
    }
    let lower=name.to_ascii_lowercase();
    let (stem,kind)=if lower.ends_with(".osm.pbf"){(&name[..name.len()-8],Format::Pbf)}
        else if lower.ends_with(".pbf"){(&name[..name.len()-4],Format::Pbf)}
        else if lower.ends_with(".tiff"){(&name[..name.len()-5],Format::Tiff)}
        else if lower.ends_with(".tif"){(&name[..name.len()-4],Format::Tiff)}
        else if lower.ends_with(".geojson"){(&name[..name.len()-8],Format::Geojson)}
        else if lower.ends_with(".mbtiles"){(&name[..name.len()-8],Format::Mbtiles)}
        else if lower.ends_with(".fgb"){(&name[..name.len()-4],Format::FlatGeobuf)}
        else{return Err(ApiError(StatusCode::UNSUPPORTED_MEDIA_TYPE,"Shared upload supports GeoJSON, GeoTIFF/COG, raw OpenStreetMap PBF, physical MBTiles and FlatGeobuf"))};
    let sanitized=stem.chars().take(64).map(|c|if c.is_ascii_alphanumeric()||c=='-'||c=='_'{c}else{'_'}).collect::<String>();
    let stem=sanitized.trim_matches('_');
    Ok((if stem.is_empty(){"dataset".into()}else{stem.into()},kind))
}
fn checked_data_dir(root:&Path)->Result<PathBuf,ApiError>{
    let data=root.join("data");
    let meta=fs::symlink_metadata(&data).map_err(|_|unavailable())?;
    if !meta.file_type().is_dir()||data.canonicalize().map_err(|_|unavailable())?!=data{return Err(unavailable())}
    Ok(data)
}
fn reserve_bytes()->u64{
    std::env::var("MAP_SHARED_STORE_RESERVE_MIB").ok().and_then(|v|v.parse::<u64>().ok()).filter(|v|(64..=1_048_576).contains(v)).unwrap_or(512)*MIB
}
fn check_disk(path:&Path,bytes:u64,reserve:u64)->Result<(),ApiError>{
    let available=super::online_data::available_bytes(path).map_err(|_|disk_error())?;
    if available.checked_sub(reserve).is_none_or(|v|v<bytes){Err(disk_error())}else{Ok(())}
}
fn hash_hex(hash:&[u8])->String{hash.iter().map(|b|format!("{b:02x}")).collect()}
fn check_existing(path:&Path,size:u64,digest:&[u8])->Result<(),ApiError>{
    let m=fs::symlink_metadata(path).map_err(|_|internal())?;
    if !m.file_type().is_file()||m.len()!=size{return Err(ApiError(StatusCode::CONFLICT,"Shared filename conflict; no file was overwritten"))}
    let mut options=fs::OpenOptions::new();options.read(true);
    #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;options.custom_flags(libc::O_NOFOLLOW);}
    let mut f=options.open(path).map_err(|_|internal())?;
    let mut h=Context::new(&SHA256);let mut buffer=vec![0u8;MIB as usize];let mut bytes=0u64;
    loop{let n=f.read(&mut buffer).map_err(|_|internal())?;if n==0{break}bytes=bytes.checked_add(n as u64).ok_or_else(internal)?;
        if bytes>size{return Err(ApiError(StatusCode::CONFLICT,"Shared filename conflict; no file was overwritten"))}h.update(&buffer[..n]);}
    if bytes!=size||h.finish().as_ref()!=digest{return Err(ApiError(StatusCode::CONFLICT,"Shared filename conflict; no file was overwritten"))}
    Ok(())
}

/// The filename is not a trusted format claim. This parser checks the framed
/// root OSM header and complete block boundaries (not decompressing OSMData).
/// OSM-binary spec: BlobHeader <64 KiB, uncompressed Blob <32 MiB.
/// https://github.com/openstreetmap/OSM-binary/tree/master/osmpbf
fn varint(bytes:&mut &[u8])->io::Result<u64>{
    let mut v=0u64;for i in 0..10{let Some((&b,rest))=bytes.split_first()else{return Err(invalid_pbf())};*bytes=rest;
        if i==9&&b>1{return Err(invalid_pbf())}v|=u64::from(b&127)<<(i*7);if b&128==0{return Ok(v)}}Err(invalid_pbf())
}
fn take<'a>(bytes:&mut &'a[u8],len:u64)->io::Result<&'a[u8]>{
    let n=usize::try_from(len).map_err(|_|invalid_pbf())?;let (v,r)=bytes.split_at_checked(n).ok_or_else(invalid_pbf)?;*bytes=r;Ok(v)
}
fn invalid_pbf()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"invalid OSM PBF framing or header")}
enum Field<'a>{Var(u64),Bytes(&'a[u8]),Other}
fn field<'a>(bytes:&mut &'a[u8])->io::Result<(u64,Field<'a>)>{
    let key=varint(bytes)?;let no=key>>3;if no==0||no>0x1fffffff{return Err(invalid_pbf())}
    let v=match key&7{0=>Field::Var(varint(bytes)?),1=>{take(bytes,8)?;Field::Other},2=>{let len=varint(bytes)?;Field::Bytes(take(bytes,len)?)},5=>{take(bytes,4)?;Field::Other},_=>return Err(invalid_pbf())};Ok((no,v))
}
fn blob_header(mut bytes:&[u8])->io::Result<(&[u8],u64)>{
    let(mut kind,mut size)=(None,None);
    while !bytes.is_empty(){match field(&mut bytes)?{(1,Field::Bytes(v)) if kind.is_none()=>kind=Some(v),(3,Field::Var(v)) if size.is_none()=>size=Some(v),(1|3,_)=>return Err(invalid_pbf()),_=>{}}}
    let size=size.filter(|v|*v>0&&*v<=33*MIB).ok_or_else(invalid_pbf)?;Ok((kind.ok_or_else(invalid_pbf)?,size))
}
fn validate_osm_header(mut bytes:&[u8])->io::Result<()>{
    let(mut raw,mut compressed,mut declared)=(None,None,None);
    while !bytes.is_empty(){match field(&mut bytes)?{
        (1,Field::Bytes(v)) if raw.is_none()&&compressed.is_none()=>raw=Some(v),
        (3,Field::Bytes(v)) if raw.is_none()&&compressed.is_none()=>compressed=Some(v),
        (2,Field::Var(v)) if declared.is_none()=>declared=Some(v),
        // Header with unsupported compression is refused; import remains a
        // separate pipeline and can implement other optional codecs later.
        (1..=7,_)=>return Err(invalid_pbf()),_=>{}}}
    let out=if let Some(source)=compressed{
        let n=declared.filter(|v|*v>0&&*v<=MIB).ok_or_else(invalid_pbf)?;
        let mut output=Vec::new();flate2::read::ZlibDecoder::new(source).take(n+1).read_to_end(&mut output)?;
        if output.len() as u64!=n{return Err(invalid_pbf())}output
    }else{let source=raw.filter(|v|!v.is_empty()&&v.len() as u64<=MIB).ok_or_else(invalid_pbf)?;
        if declared.is_some_and(|n|n!=source.len() as u64){return Err(invalid_pbf())}source.to_vec()};
    let mut payload=out.as_slice();let mut schema=false;
    while !payload.is_empty(){match field(&mut payload)?{(4,Field::Bytes(v))=>{if v==b"OsmSchema-V0.6"{schema=true}},(4,_)=>return Err(invalid_pbf()),_=>{}}}
    if schema{Ok(())}else{Err(invalid_pbf())}
}
fn validate_pbf(path:&Path,size:u64)->io::Result<()>{
    let mut f=BufReader::new(File::open(path)?);let(mut pos,mut count)=(0u64,0u64);let mut has_data=false;
    let mut header=Vec::new();
    while pos<size{
        let mut len=[0u8;4];f.read_exact(&mut len)?;let n=u32::from_be_bytes(len) as usize;
        if n==0||n>=64*1024{return Err(invalid_pbf())}
        header.resize(n,0);f.read_exact(&mut header)?;let(kind,bsize)=blob_header(&header)?;
        let end=pos.checked_add(4+n as u64).and_then(|v|v.checked_add(bsize)).filter(|v|*v<=size).ok_or_else(invalid_pbf)?;
        if count==0{if kind!=b"OSMHeader"||bsize>MIB{return Err(invalid_pbf())}let mut payload=vec![0u8;bsize as usize];f.read_exact(&mut payload)?;validate_osm_header(&payload)?;}
        else if kind==b"OSMData"{has_data=true;}
        // Unknown framed blocks are allowed by the specification; their
        // payload is never interpreted here. Full feature validation/import
        // is not performed by this storage endpoint.
        f.seek(SeekFrom::Start(end))?;pos=end;count+=1;
    }
    if count>=2&&has_data{Ok(())}else{Err(invalid_pbf())}
}

async fn validate_tiff(path:&Path)->Result<(),ApiError>{
    let mut f=tokio::fs::File::open(path).await.map_err(|_|internal())?;let mut magic=[0u8;4];
    f.read_exact(&mut magic).await.map_err(|_|bad("Not a readable physical GeoTIFF"))?;
    if ![b"II*\0",b"MM\0*",b"II+\0",b"MM\0+"].iter().any(|m|magic==**m){return Err(bad("Not a readable physical GeoTIFF"))}
    drop(f);
    let mut command=tokio::process::Command::new("gdalinfo");let parent=path.parent().ok_or_else(internal)?;
    command.args(["-json","-nomd","-norat","-noct","-nogcp","-if","GTiff"]).arg(path).env_clear()
        .env("PATH",std::env::var_os("PATH").unwrap_or_else(||"/usr/local/bin:/usr/bin:/bin".into()))
        .env("HOME",parent).env("CPL_TMPDIR",parent).env("TMPDIR",parent).env("GDAL_CONFIG_FILE",parent.join(".disabled-gdal.conf"))
        .env("GDAL_DRIVER_PATH","disable").env("GDAL_CACHEMAX","64").env("GDAL_NUM_THREADS","1").env("OPENBLAS_NUM_THREADS","1")
        .env("GDAL_PAM_ENABLED","NO").env("GDAL_DISABLE_READDIR_ON_OPEN","EMPTY_DIR").env("PROJ_NETWORK","OFF")
        .env("CPL_VSIL_CURL_ALLOWED_EXTENSIONS",".unsupported").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    unsafe{command.pre_exec(||{
        let address=libc::rlimit{rlim_cur:1024*MIB,rlim_max:1024*MIB};let cpu=libc::rlimit{rlim_cur:20,rlim_max:20};
        if libc::setrlimit(libc::RLIMIT_AS,&address)!=0||libc::setrlimit(libc::RLIMIT_CPU,&cpu)!=0{return Err(io::Error::last_os_error())}Ok(())});}
    let mut child=command.spawn().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"GeoTIFF metadata reader unavailable"))?;
    let stdout=child.stdout.take().ok_or_else(internal)?;let mut output=Vec::new();
    let status=timeout(Duration::from_secs(30),async{stdout.take(GDAL_OUTPUT_MAX+1).read_to_end(&mut output).await?;
        if output.len() as u64>GDAL_OUTPUT_MAX{return Err(io::Error::new(io::ErrorKind::InvalidData,"metadata too large"))}child.wait().await}).await
        .map_err(|_|ApiError(StatusCode::GATEWAY_TIMEOUT,"GeoTIFF metadata inspection timed out"))?.map_err(|_|bad("GeoTIFF metadata exceeds bounded inspection"))?;
    if !status.success(){return Err(bad("Not a readable physical GeoTIFF"))}
    let meta:Value=serde_json::from_slice(&output).map_err(|_|bad("Invalid GeoTIFF metadata"))?;
    let (w,h)=(meta["size"][0].as_u64().unwrap_or(0),meta["size"][1].as_u64().unwrap_or(0));
    if meta["driverShortName"]!="GTiff"||w==0||h==0||w.checked_mul(h).is_none(){return Err(bad("Invalid GeoTIFF dimensions"))}
    if !meta["coordinateSystem"]["wkt"].as_str().is_some_and(|v|!v.is_empty()){return Err(bad("GeoTIFF has no embedded coordinate reference system"))}
    let g:[f64;6]=serde_json::from_value(meta["geoTransform"].clone()).map_err(|_|bad("Invalid GeoTIFF geotransform"))?;
    let det=g[1]*g[5]-g[2]*g[4];if !g.iter().all(|v|v.is_finite())||!det.is_finite()||det==0.0{return Err(bad("Invalid GeoTIFF geotransform"))}
    let bands=meta["bands"].as_array().ok_or_else(||bad("Missing GeoTIFF bands"))?;
    let image=(1..=4).contains(&bands.len())&&bands.iter().all(|b|b["type"]=="Byte");
    let numeric=bands.len()==1&&bands[0]["type"].as_str().is_some_and(|v|matches!(v,"UInt16"|"Int16"|"UInt32"|"Int32"|"Float32"|"Float64"))
        &&bands[0]["colorInterpretation"].as_str().is_some_and(|v|matches!(v,"Gray"|"Undefined"));
    if !image&&!numeric{return Err(bad("GeoTIFF needs 1–4 Byte imagery channels or one numeric elevation-candidate channel"))}
    // Numeric sample type does not establish metres, DEM or full decode.
    // Explicit project binding applies its own elevation/window constraints.
    let ring=meta["wgs84Extent"]["coordinates"][0].as_array().ok_or_else(||bad("GeoTIFF extent cannot be mapped to WGS84"))?;
    if ring.len()<4||ring.iter().any(|p|p[0].as_f64().is_none_or(|v|!v.is_finite()||v.abs()>180.0)||p[1].as_f64().is_none_or(|v|!v.is_finite()||v.abs()>90.0)){
        return Err(bad("GeoTIFF extent cannot be mapped to WGS84"))}
    Ok(())
}

pub(super) async fn upload(Query(query):Query<UploadQuery>,req:Request)->Reply<Value>{
    if req.headers().get(header::CONTENT_TYPE).and_then(|v|v.to_str().ok())!=Some("application/octet-stream"){
        return Err(ApiError(StatusCode::UNSUPPORTED_MEDIA_TYPE,"Use application/octet-stream"));
    }
    let (stem,format)=validate_name(&query.name)?;
    let permit=UPLOAD.try_acquire().map_err(|_|ApiError(StatusCode::TOO_MANY_REQUESTS,"Shared store upload busy"))?;
    let root=shared_store::root().map_err(|_|unavailable())?;let dir=checked_data_dir(&root)?;let reserve=reserve_bytes();
    let expected=req.headers().get(header::CONTENT_LENGTH).map(|v|v.to_str().ok().and_then(|v|v.parse::<u64>().ok()).ok_or_else(||bad("Invalid Content-Length"))).transpose()?;
    if expected==Some(0){return Err(bad("Empty upload"))}
    if format==Format::Geojson&&expected.is_some_and(|v|v>shared_store::GEOJSON_BYTES){return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE,"GeoJSON exceeds direct vector limit of 8 MiB"))}check_disk(&dir,expected.unwrap_or(1),reserve)?;
    // Unique private directory: GDAL is not allowed to read any uploaded
    // sidecars or neighbouring files during validation. Catalog skips dots.
    let private=tempfile::Builder::new().prefix(".upload-").tempdir_in(&dir).map_err(|_|disk_error())?;
    let temp=tempfile::Builder::new().prefix("source-").suffix(match format{Format::Tiff=>".tif",Format::Pbf=>".osm.pbf",Format::Geojson=>".geojson",Format::Mbtiles=>".mbtiles",Format::FlatGeobuf=>".fgb"}).tempfile_in(private.path()).map_err(|_|disk_error())?;
    let f=temp.reopen().map_err(|_|internal())?;let mut output=tokio::fs::File::from_std(f);let mut stream=req.into_body().into_data_stream();
    let mut hash=Context::new(&SHA256);let mut bytes=0u64;let mut until_check=0u64;
    while let Some(chunk)=timeout(IDLE_TIMEOUT,stream.next()).await.map_err(|_|ApiError(StatusCode::REQUEST_TIMEOUT,"Upload stalled"))?{
        let chunk=chunk.map_err(|_|bad("Incomplete upload"))?;if chunk.is_empty(){continue}
        let n=chunk.len() as u64;let next=bytes.checked_add(n).ok_or_else(disk_error)?;
        if expected.is_some_and(|v|next>v){return Err(bad("Upload length mismatch"))}
        if format==Format::Geojson&&next>shared_store::GEOJSON_BYTES{return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE,"GeoJSON exceeds direct vector limit of 8 MiB"))}
        // Recheck actual host free space periodically, not just client length.
        // No fixed tiny per-file limit; another process may still write the
        // disk, so any write/flush failure also aborts publication.
        if n>until_check{check_disk(&dir,n.max(DISK_CHECK_BYTES),reserve)?;until_check=DISK_CHECK_BYTES;}
        until_check=until_check.saturating_sub(n);hash.update(&chunk);
        output.write_all(&chunk).await.map_err(|_|disk_error())?;bytes=next;
    }
    if bytes==0||expected.is_some_and(|v|v!=bytes){return Err(bad("Empty or incomplete upload"))}
    output.flush().await.map_err(|_|disk_error())?;output.sync_all().await.map_err(|_|disk_error())?;drop(output);
    check_disk(&dir,0,reserve)?;let content_hash=hash.finish();let hex=hash_hex(content_hash.as_ref());
    // Keep both the upload permit and temporary file alive while a blocking
    // validation runs even if the request is cancelled; never allow abandoned
    // large PBF scans to accumulate behind a stream of disconnects.
    let (temp,permit)=match format{
        Format::Tiff=>{validate_tiff(temp.path()).await?;(temp,permit)},
        // Store is an inbox, not an SQLite executor. Native project activation
        // performs indexed schema, metadata and real raster sample validation.
        Format::Mbtiles=>{
            let mut file=tokio::fs::File::open(temp.path()).await.map_err(|_|internal())?;
            let mut magic=[0u8;16];file.read_exact(&mut magic).await.map_err(|_|bad("Invalid physical MBTiles header"))?;
            if bytes<100||&magic!=b"SQLite format 3\0"{return Err(bad("Invalid physical MBTiles header"))}
            (temp,permit)
        },
        Format::FlatGeobuf=>{
            let mut file=tokio::fs::File::open(temp.path()).await.map_err(|_|internal())?;
            let mut magic=[0u8;8];file.read_exact(&mut magic).await.map_err(|_|bad("Invalid physical FlatGeobuf header"))?;
            if bytes<12||&magic!=b"fgb\x03fgb\x01"{return Err(bad("Invalid physical FlatGeobuf header"))}
            (temp,permit)
        },
        Format::Geojson=>{
            let data=tokio::fs::read(temp.path()).await.map_err(|_|internal())?;
            if data.len() as u64!=bytes{return Err(bad("Incomplete GeoJSON upload"))}
            super::project_upload::validate(super::project_upload::Format::Geojson,data.into()).await.map_err(|_|bad("GeoJSON exceeds geometry limits or is not valid WGS84 GeoJSON"))?;
            (temp,permit)
        },
        Format::Pbf=>tokio::task::spawn_blocking(move||{
            validate_pbf(temp.path(),bytes).map_err(|_|bad("Invalid or incomplete OSM PBF header or block framing"))?;
            Ok::<_,ApiError>((temp,permit))
        }).await.map_err(|_|internal())??,
    };
    let name=format!("{stem}-{hex}.{}",format.name());let token=format!("store:data/{name}");
    // No implicit asset/path registration. The catalog descriptor is checked
    // before publication under an ordinary path token and a physical file.
    let metadata=shared_store::describe(&token,temp.path()).map_err(|_|bad("Shared dataset metadata is not eligible"))?;
    let target=dir.join(name);let checked_root=shared_store::root().map_err(|_|unavailable())?;
    if checked_root!=root||checked_data_dir(&checked_root)?!=dir{return Err(unavailable())}
    let mut created=true;
    let _permit=match temp.persist_noclobber(&target){Ok(file)=>{drop(file);permit},Err(e) if e.error.kind()==io::ErrorKind::AlreadyExists=>{
        drop(e.file);let path=target.clone();let digest=content_hash.as_ref().to_vec();
        let retained=tokio::task::spawn_blocking(move||{check_existing(&path,bytes,&digest)?;Ok::<_,ApiError>(permit)}).await.map_err(|_|internal())??;created=false;retained
    },Err(_)=>return Err(disk_error())};
    #[cfg(unix)]
    {let _=File::open(&dir).and_then(|file|file.sync_all());}
    let mut value=serde_json::to_value(metadata).map_err(|_|internal())?;
    if let Some(obj)=value.as_object_mut(){obj.insert("created".into(),json!(created));obj.insert("sha256".into(),json!(hex));}
    Ok(Json(value))
}
