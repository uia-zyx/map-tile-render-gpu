//! Native Rust client for the generation-private Tegola producer IPC.
//! Warm tiles read the sealed local file+proof, never contact a server.
//! Cold tiles are validated in Rust before the persistent Go worker commits
//! the official Tegola cache entry. No HTTP or per-tile process.
use anyhow::{bail,ensure,Context,Result};
use crate::{tile::Tile,data::mvt_decode::{self,MvtGeometryKind,MvtLayerSpec,ProjectMvtLayerSpec,TegolaCacheTile,ValidatedMvtTile,NativeMvtProjection}};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{path::{Path,PathBuf},collections::{BTreeMap,BTreeSet},sync::{Arc,OnceLock},time::Duration,io::Read};

const PROFILE:&str="rust-native-mvt-v1";
const PROOF_FORMAT:&str="rms-tegola-proof-v1";
const MANIFEST_FORMAT:&str="rms-tegola-cache-v2";
fn lowercase_hex(value:&str,n:usize)->bool{value.len()==n&&value.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'))}
fn hash(bytes:&[u8])->String{Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect()}
fn map_name(value:&str)->bool{value.strip_prefix("rms_").is_some_and(|s|lowercase_hex(s,24))}
fn key(map:&str,t:Tile)->String{format!("{map}/{}/{}/{}",t.z,t.x,t.y)}
#[derive(Clone,Debug)]
pub struct TegolaProjectCache{
    root:PathBuf,socket:PathBuf,map:String,project:String,data_revision:String,cap:u8,specs:Vec<ProjectMvtLayerSpec>,native_projections:BTreeMap<String,NativeMvtProjection>,measured_layers:BTreeSet<String>,
}
#[derive(Clone,Debug,Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct Proof{
    format:String,map:String,key:String,z:u8,x:u32,y:u32,bytes:usize,sha256:String,validation_profile:String,
}
/// Bytes from the exact published cache key. Cold results already own their
/// validated typed layers; warm native PNG callers decode only when needed.
pub struct TegolaProjectTile{
    encoded:TegolaCacheTile,map:String,
    validated:Option<ValidatedMvtTile>,
}
impl TegolaProjectTile{
    pub fn encoded(&self)->&TegolaCacheTile{&self.encoded}
    pub fn into_encoded(self)->TegolaCacheTile{self.encoded}
    pub fn into_validated(self,cache:&TegolaProjectCache)->Result<ValidatedMvtTile>{
        ensure!(self.map==cache.map,"Tegola validated tile belongs to another project generation");
        match self.validated{Some(v)=>Ok(v),None=>cache.validate_native(self.encoded.anchor,&self.encoded.bytes)}
    }
}
fn independently_projected(f:&crate::catalog::FilterExpr,fields:&BTreeMap<String,String>)->bool{
    use crate::catalog::FilterExpr::*;
    match f{
        And{children}|Or{children}=>children.iter().all(|c|independently_projected(c,fields)),
        Eq{column,..}|Ne{column,..}|IsNull{column}|IsNotNull{column}=>fields.contains_key(column),
        // SQL text ordering depends on database collation and cannot be
        // independently reconstructed from the scalar encoded value.
        Lt{column,..}|Lte{column,..}|Gt{column,..}|Gte{column,..}=>fields.get(column).is_some_and(|t|t=="Number"),
    }
}
impl TegolaProjectCache{
    /// Manifest path and cache root are supplied by the trusted local
    /// compiler/administrator, not by an untrusted tile request.
    pub fn open(manifest:&Path,root:&Path,socket:&Path)->Result<Self>{
        let mut bytes=Vec::new();std::fs::File::open(manifest)?.take(256*1024+1).read_to_end(&mut bytes)?;
        ensure!(bytes.len()<=256*1024,"Tegola project manifest exceeds limit");
        let value:Value=serde_json::from_slice(&bytes)?;
        ensure!(value["format"].as_str()==Some(MANIFEST_FORMAT)&&value["native_lossless"].as_bool()==Some(false),"unsupported Tegola project manifest");
        let map=value["map"].as_str().filter(|v|map_name(v)).context("invalid Tegola project map key")?.to_owned();
        let cap=value["cache_maxzoom"].as_u64().filter(|&z|z<=22).context("invalid Tegola cache zoom")? as u8;
        let source=&value["source_manifest"];
        // serde_json's default map is key-sorted; the compiler uses the
        // same exact integer/string/boolean JSON contract. Go's encoder
        // always escapes Unicode line/paragraph separators.
        let canonical=serde_json::to_string(source)?.replace('\u{2028}',"\\u2028").replace('\u{2029}',"\\u2029");
        ensure!(format!("rms_{}", &hash(canonical.as_bytes())[..24])==map,"Tegola manifest identity mismatch");
        let project=source["project"].as_str().filter(|v|!v.is_empty()&&v.len()<=128).context("invalid Tegola project identity")?.to_owned();
        let data_revision=source["data_revision"].as_str().filter(|v|!v.is_empty()&&v.len()<=128).context("invalid Tegola data revision")?.to_owned();
        ensure!(source["validation_profile"].as_str()==Some(PROFILE)&&source["cap"].as_u64()==Some(u64::from(cap)),"Tegola project validation profile mismatch");
        Self::validate_limits(&source["consumer_limits"])?;
        let layers=source["layers"].as_array().filter(|v|(1..=64).contains(&v.len())).context("invalid Tegola project layers")?;
        let mut unique=BTreeSet::new();let mut specs=Vec::with_capacity(layers.len());let mut native_projections=BTreeMap::new();let mut measured_layers=BTreeSet::new();
        for v in layers{
            let id=v["id"].as_str().context("missing Tegola project layer ID")?;
            ensure!(!id.is_empty()&&id.len()<=64,"invalid Tegola project layer ID");
            let name=v["name"].as_str().context("missing Tegola source layer")?.to_owned();
            let expected=format!("l_{}",id.as_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>());
            ensure!(name==expected&&unique.insert(name.clone()),"Tegola source layer identity mismatch");
            let fields:BTreeMap<String,String>=serde_json::from_value(v["fields"].clone())?;
            let geometry_kind=match v["geometry_type"].as_str(){
                Some("Point"|"MultiPoint")=>MvtGeometryKind::Point,
                Some("LineString"|"MultiLineString")=>MvtGeometryKind::Line,
                Some("Polygon"|"MultiPolygon")=>MvtGeometryKind::Polygon,
                _=>bail!("unsupported Tegola geometry type"),
            };
            // The producer's SQL is frozen by generation. Predicates on
            // projected scalar attributes can additionally be checked in
            // the actual raw MVT; hidden predicate-only columns stay hidden.
            let mut projected=Vec::new();
            if let Some(filters)=v.get("filters"){
                let filters=filters.as_array().context("invalid Tegola frozen predicates")?;
                ensure!(filters.len()<=32,"excessive Tegola frozen predicates");
                for f in filters{
                    let column=f["column"].as_str().context("invalid Tegola predicate column")?;
                    ensure!(f["op"].as_str()==Some("eq"),"unsupported Tegola frozen predicate");
                    if fields.contains_key(column){
                        let filter:crate::catalog::FilterExpr=serde_json::from_value(f.clone())?;
                        filter.validate()?;projected.push(filter);
                    }
                }
            }
            let filter=if let Some(value)=v.get("filter_expr").filter(|v|!v.is_null()){
                let expression:crate::catalog::FilterExpr=serde_json::from_value(value.clone())?;expression.validate()?;
                if independently_projected(&expression,&fields){Some(expression)}else{None}
            }else{match projected.len(){0=>None,1=>projected.pop(),_=>Some(crate::catalog::FilterExpr::And{children:projected})}};
            let layer=MvtLayerSpec{name,fields,filter};layer.validate()?;
            if let Some(p)=v.get("native_projection"){
                let p:NativeMvtProjection=serde_json::from_value(p.clone())?;p.validate(&layer)?;native_projections.insert(layer.name.clone(),p);
            }
            if v.get("native_line_measures").is_some(){
                ensure!(v["native_line_measures"].as_bool()==Some(true)&&geometry_kind==MvtGeometryKind::Line&&layer.fields.get(mvt_decode::NATIVE_MEASURE_FIELD).is_some_and(|t|t=="String"),"invalid measured MVT layer manifest");
                measured_layers.insert(layer.name.clone());
            }else{ensure!(!layer.fields.contains_key(mvt_decode::NATIVE_MEASURE_FIELD),"unbound measured MVT property");}
            specs.push(ProjectMvtLayerSpec{layer,geometry_kind});
        }
        let root=root.canonicalize()?;ensure!(root.is_dir(),"Tegola cache root unavailable");
        ensure!(socket.is_absolute(),"Tegola IPC socket path must be absolute");
        Ok(Self{root,socket:socket.to_owned(),map,project,data_revision,cap,specs,native_projections,measured_layers})
    }
    fn validate_limits(limits:&Value)->Result<()>{
        for (name,value) in [("compressed_bytes",2097152),("expanded_bytes",8388608),("features",20000),("vertices_per_layer",250000),("command_varints",750000),("tags",500000),("decoded_layer_bytes",8388608),("decoded_project_bytes",33554432)]{
            ensure!(limits[name].as_u64()==Some(value),"Tegola project consumer limits mismatch");
        }Ok(())
    }
    pub fn map(&self)->&str{&self.map}
    pub fn project(&self)->&str{&self.project}
    pub fn data_revision(&self)->&str{&self.data_revision}
    pub fn maxzoom(&self)->u8{self.cap}
    pub fn specs(&self)->&[ProjectMvtLayerSpec]{&self.specs}
    pub fn verify_native_style(&self,name:&str,style:&crate::geometry::Style)->Result<&MvtLayerSpec>{
        let spec=&self.specs.iter().find(|s|s.layer.name==name).context("Tegola source layer missing")?.layer;
        if self.measured_layers.contains(name){ensure!(!style.generalize&&style.label.is_none()&&(!style.road_attributes||style.road_options.as_ref().is_some_and(|o|o.arrows_min_zoom.is_none())),"native measured line profile requires unsimplified paint without labels or arrows");}
        if let Some(p)=self.native_projections.get(name){p.supports(spec,style)?;}else{
            for field in crate::sdk::mvt_required_fields(style)?{ensure!(spec.fields.contains_key(&field),"Tegola saved style uses an unselected field");}
        }Ok(spec)
    }
    fn validate_native(&self,anchor:Tile,bytes:&[u8])->Result<ValidatedMvtTile>{
        let mut validated=mvt_decode::validate_project_bytes(anchor,bytes,&self.specs)?;
        validated.restore_line_measures(&self.measured_layers)?;
        validated.restore_native_properties(&self.native_projections)?;Ok(validated)
    }
    fn anchor(&self,target:Tile)->Result<Tile>{mvt_decode::ancestor_tile(target,target.z.min(self.cap))}
    fn proof(&self,anchor:Tile)->Result<Option<Proof>>{
        let components=[self.map.clone(),anchor.z.to_string(),anchor.x.to_string(),format!("{}.rms-proof.json",anchor.y)];
        let Some(bytes)=mvt_decode::read_bounded_file(&self.root,&components,4096)? else{return Ok(None);};
        let p:Proof=serde_json::from_slice(&bytes).context("invalid Tegola publication proof")?;
        ensure!(p.format==PROOF_FORMAT&&p.validation_profile==PROFILE&&p.map==self.map&&p.key==key(&self.map,anchor)&&p.z==anchor.z&&p.x==anchor.x&&p.y==anchor.y&&lowercase_hex(&p.sha256,64)&&p.bytes>0&&p.bytes<=mvt_decode::MAX_COMPRESSED_BYTES,"Tegola publication proof mismatch");
        Ok(Some(p))
    }
    /// Ready reads work even with the Go worker and PostGIS stopped. A
    /// missing proof is not a published tile; a mismatched proof fails closed.
    pub fn read_ready(&self,target:Tile)->Result<Option<TegolaProjectTile>>{
        let anchor=self.anchor(target)?;
        let Some(proof)=self.proof(anchor)? else{return Ok(None);};
        let cached=TegolaCacheTile::read(&self.root,&self.map,target,anchor.z)?.context("Tegola publication proof without tile")?;
        ensure!(cached.bytes.len()==proof.bytes&&hash(&cached.bytes)==proof.sha256,"Tegola published tile digest mismatch");
        ensure!(self.proof(anchor)?.as_ref()==Some(&proof),"Tegola publication changed during read");
        Ok(Some(TegolaProjectTile{encoded:cached,map:self.map.clone(),validated:None}))
    }
}
#[derive(Clone,Debug,Deserialize)]
struct Reply{
    ok:bool,#[serde(default)] error:Option<String>,
    #[serde(default)] z:Option<u8>,#[serde(default)] x:Option<u32>,#[serde(default)] y:Option<u32>,
    #[serde(default)] key:Option<String>,#[serde(default)] hit:bool,#[serde(default)] bytes:Option<usize>,
    #[serde(default)] sha256:Option<String>,#[serde(default)] prepared:bool,
    #[serde(default)] token:Option<String>,#[serde(default)] staging_key:Option<String>,
}
impl Reply{
    fn verify(&self,map:&str,anchor:Tile)->Result<()>{
        if !self.ok{let code=self.error.as_deref().filter(|v|matches!(*v,"encoded_budget"|"feature_budget"|"busy"|"validation_required"|"invalid_request"|"pending_expired"|"cache_corrupt"|"query_failed"|"pending_budget"|"root_pending_budget"|"cache_proof_mismatch"|"cache_proof_without_file"|"stale_token"|"tegola_encode_failed"|"cache_read_failed"|"cache_write_failed"|"cache_proof_publish_failed"|"deadline")).unwrap_or("producer_rejected");bail!("Tegola producer rejected tile: {code}");}
        ensure!(self.z==Some(anchor.z)&&self.x==Some(anchor.x)&&self.y==Some(anchor.y)&&self.key.as_deref()==Some(key(map,anchor).as_str())&&self.bytes.is_some_and(|v|v>0&&v<=mvt_decode::MAX_COMPRESSED_BYTES)&&self.sha256.as_deref().is_some_and(|v|lowercase_hex(v,64)),"invalid Tegola IPC tile response");
        Ok(())
    }
}
static VALIDATION:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
async fn permit()->Result<Arc<tokio::sync::OwnedSemaphorePermit>>{
    Ok(Arc::new(tokio::time::timeout(Duration::from_secs(2),VALIDATION.get_or_init(||Arc::new(tokio::sync::Semaphore::new(4))).clone().acquire_owned()).await.context("Tegola native cache workers busy")??))
}
#[cfg(unix)]
impl TegolaProjectCache{
    async fn rpc(&self,request:Value)->Result<Reply>{
        use std::os::unix::fs::FileTypeExt;
        use tokio::io::{AsyncReadExt,AsyncWriteExt,AsyncBufReadExt};
        ensure!(std::fs::symlink_metadata(&self.socket)?.file_type().is_socket(),"Tegola IPC path is not a local socket");
        let mut bytes=serde_json::to_vec(&request)?;ensure!(bytes.len()<4096,"Tegola IPC request exceeds limit");bytes.push(b'\n');
        tokio::time::timeout(Duration::from_secs(35),async{
            let mut socket=tokio::net::UnixStream::connect(&self.socket).await?;
            socket.write_all(&bytes).await?;
            let buf=tokio::io::BufReader::new(socket);let mut limited=buf.take(4097);let mut line=Vec::new();
            limited.read_until(b'\n',&mut line).await?;
            ensure!(line.len()<=4096&&line.last()==Some(&b'\n'),"Tegola IPC response exceeds limit or incomplete");
            Ok::<Reply,anyhow::Error>(serde_json::from_slice(&line)?)
        }).await.context("Tegola IPC request timed out")?
    }
    async fn ready_async(&self,target:Tile,permit:Arc<tokio::sync::OwnedSemaphorePermit>)->Result<Option<TegolaProjectTile>>{
        let local=self.clone();tokio::task::spawn_blocking(move||{let _permit=permit;local.read_ready(target)}).await?
    }
    /// Native local IPC acquisition. The producer's pending token and digest
    /// bind the file to this immutable generation; only successful complete
    /// Rust validation authorizes commit. Returned warm bytes are never
    /// fetched over HTTP or parsed merely to serve MapLibre.
    pub async fn acquire(&self,target:Tile)->Result<TegolaProjectTile>{
        let _permit=permit().await?;
        if let Some(tile)=self.ready_async(target,_permit.clone()).await?{return Ok(tile);}
        let anchor=self.anchor(target)?;
        let reply=self.rpc(serde_json::json!({"op":"prepare","z":target.z,"x":target.x,"y":target.y})).await?;
        reply.verify(&self.map,anchor)?;
        let digest=reply.sha256.as_deref().unwrap().to_owned();
        if reply.hit{
            ensure!(!reply.prepared,"invalid Tegola warm response");
            let ready=self.ready_async(target,_permit.clone()).await?.context("Tegola warm response has no publication proof")?;
            ensure!(ready.encoded.bytes.len()==reply.bytes.unwrap()&&hash(&ready.encoded.bytes)==digest,"Tegola warm response digest mismatch");return Ok(ready);
        }
        ensure!(reply.prepared,"missing Tegola pending validation response");
        let token=reply.token.as_deref().filter(|v|lowercase_hex(v,32)).context("invalid Tegola pending token")?.to_owned();
        let components=[format!(".pending-{}",self.map),format!("{token}.pbf.gz")];
        ensure!(reply.staging_key.as_deref()==Some(format!("{}/{}",components[0],components[1]).as_str()),"Tegola pending path identity mismatch");
        // A joined requester may observe publication while still holding
        // the same pending token. Reuse its exact verified proof.
        if let Some(ready)=self.ready_async(target,_permit.clone()).await?{
            ensure!(hash(&ready.encoded.bytes)==digest,"Tegola concurrent publication digest mismatch");return Ok(ready);
        }
        let local=self.clone();let sha=digest.clone();let expected_bytes=reply.bytes.unwrap();let blocking_permit=_permit.clone();
        let checked=tokio::task::spawn_blocking(move||{
            let _permit=blocking_permit;
            let staged=mvt_decode::read_bounded_file(&local.root,&components,mvt_decode::MAX_COMPRESSED_BYTES)?.context("Tegola pending file unavailable")?;
            ensure!(staged.len()==expected_bytes&&hash(&staged)==sha,"Tegola pending digest mismatch");
            let validated=local.validate_native(anchor,&staged)?;
            Ok::<_,anyhow::Error>((staged,validated))
        }).await?;
        let (bytes,validated)=match checked{
            Ok(v)=>v,
            Err(e)=>{if let Some(ready)=self.ready_async(target,_permit.clone()).await?{ensure!(hash(&ready.encoded.bytes)==digest,"Tegola concurrent publication digest mismatch");return Ok(ready);}let _=self.rpc(serde_json::json!({"op":"abort","token":token,"sha256":digest})).await;return Err(e);}
        };
        let committed=self.rpc(serde_json::json!({"op":"commit","token":token,"sha256":digest})).await?;
        committed.verify(&self.map,anchor)?;
        ensure!(!committed.prepared&&committed.sha256==reply.sha256&&committed.bytes==reply.bytes,"Tegola commit identity mismatch");
        let mut ready=self.ready_async(target,_permit.clone()).await?.context("Tegola committed tile missing publication proof")?;
        ensure!(ready.encoded.bytes==bytes,"Tegola committed bytes differ from validated staging");
        ready.validated=Some(validated);
        Ok(ready)
    }
}
