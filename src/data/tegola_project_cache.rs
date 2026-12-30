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
pub const MAX_PROJECT_GROUPS:usize=24;
#[derive(Clone,Debug)]
pub struct TegolaProjectCache{
    root:PathBuf,socket:PathBuf,map:String,project:String,data_revision:String,cap:u8,specs:Vec<ProjectMvtLayerSpec>,native_projections:BTreeMap<String,NativeMvtProjection>,measured_layers:BTreeSet<String>,compact_measured_layers:BTreeSet<String>,exact_point_layers:BTreeSet<String>,member_contracts:BTreeMap<String,BTreeMap<String,Option<crate::catalog::FilterExpr>>>,
    visibility:BTreeMap<String,BTreeMap<String,u32>>,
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
        if let Some(policy)=source.get("anchor_policy"){
            ensure!(cap>=14&&policy.as_object().is_some_and(|p|p.len()==3)&&policy["logical_region_zoom"].as_u64()==Some(14)&&policy["physical_maxzoom"].as_u64()==Some(u64::from(cap))&&policy["addressing"].as_str()==Some("sparse_actual_xyz"),"Tegola project anchor policy mismatch");
        }
        Self::validate_limits(&source["consumer_limits"])?;
        let layers=source["layers"].as_array().filter(|v|(1..=MAX_PROJECT_GROUPS).contains(&v.len())).context("invalid Tegola project layers")?;
        let mut unique=BTreeSet::new();let mut specs=Vec::with_capacity(layers.len());let mut native_projections=BTreeMap::new();let mut measured_layers=BTreeSet::new();let mut compact_measured_layers=BTreeSet::new();let mut exact_point_layers=BTreeSet::new();let mut member_contracts=BTreeMap::new();let mut visibility=BTreeMap::new();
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
            if let Some(value)=v.get("members"){
                let members:BTreeMap<String,Option<crate::catalog::FilterExpr>>=serde_json::from_value(value.clone())?;
                ensure!((2..=mvt_decode::MAX_MEMBERS).contains(&members.len())&&layer.fields.get(mvt_decode::MEMBER_FIELD).is_some_and(|v|v=="String")&&layer.filter.is_none(),"invalid managed MVT membership manifest");
                for (token,predicate) in &members{if let Some(f)=predicate{f.validate()?;}ensure!(*token==mvt_decode::membership_token(predicate)?,"MVT membership identity mismatch");}
                member_contracts.insert(layer.name.clone(),members);
            }else{ensure!(!layer.fields.contains_key(mvt_decode::MEMBER_FIELD),"unbound MVT membership field");}
            if let Some(value)=v.get("source_visibility"){
                let schedule:BTreeMap<String,u32>=serde_json::from_value(value.clone())?;
                let frozen:Option<crate::catalog::FilterExpr>=serde_json::from_value(v.get("filter_expr").context("missing scheduled frozen filter")?.clone())?;
                let expected=member_contracts.get(&layer.name).map(|c|c.keys().cloned().collect::<BTreeSet<_>>()).unwrap_or(BTreeSet::from([mvt_decode::membership_token(&frozen)?]));
                let total=(1u32<<(u32::from(cap)+1))-1;
                ensure!(schedule.keys().cloned().collect::<BTreeSet<_>>()==expected&&schedule.values().all(|m|*m!=0&&m&!total==0),"invalid MVT source visibility contract");
                visibility.insert(layer.name.clone(),schedule);
            }

            if let Some(p)=v.get("native_projection"){
                let p:NativeMvtProjection=serde_json::from_value(p.clone())?;p.validate(&layer)?;native_projections.insert(layer.name.clone(),p);
            }
            if v.get("native_line_measures").is_some(){
                ensure!(!member_contracts.contains_key(&layer.name),"measured source membership unsupported");
                ensure!(v["native_line_measures"].as_bool()==Some(true)&&geometry_kind==MvtGeometryKind::Line&&layer.fields.get(mvt_decode::NATIVE_MEASURE_FIELD).is_some_and(|t|t=="String"),"invalid measured MVT layer manifest");
                if let Some(encoding)=v.get("native_line_measure_encoding"){
                    ensure!(encoding.as_str()==Some("rmsm1"),"unsupported measured line encoding");compact_measured_layers.insert(layer.name.clone());
                }
                measured_layers.insert(layer.name.clone());
            }else{ensure!(!layer.fields.contains_key(mvt_decode::NATIVE_MEASURE_FIELD)&&v.get("native_line_measure_encoding").is_none(),"unbound measured MVT property");}
            if let Some(encoding)=v.get("native_point_coordinates"){
                ensure!(encoding.as_str()==Some(mvt_decode::NATIVE_POINT_COORDINATE_ENCODING)&&geometry_kind==MvtGeometryKind::Point
                    &&v["geometry_type"]=="Point"&&v.get("source_zoom_policy").is_none()&&!measured_layers.contains(&layer.name)
                    &&layer.fields.get(mvt_decode::NATIVE_POINT_COORDINATE_FIELD).is_some_and(|t|t=="String"),"invalid exact point generation profile");
                if let Some(domain)=v.get("native_point_domain"){
                    let bounds:[f64;4]=serde_json::from_value(domain["bounds"].clone())?;
                    ensure!(domain.as_object().is_some_and(|o|o.len()==3)&&domain["generation"]==data_revision&&domain["source_sha256"].as_str().is_some_and(|v|lowercase_hex(v,64))
                        &&bounds.iter().all(|v|v.is_finite())&&bounds[0]>=-180.&&bounds[2]<=180.&&bounds[1]>-85.0511287&&bounds[3]<85.0511287&&bounds[0]<=bounds[2]&&bounds[1]<=bounds[3],"invalid exact Point domain attestation");
                }
                exact_point_layers.insert(layer.name.clone());
            }else{ensure!(!layer.fields.contains_key(mvt_decode::NATIVE_POINT_COORDINATE_FIELD)&&v.get("native_point_domain").is_none(),"unbound exact point transport or domain");}
            specs.push(ProjectMvtLayerSpec{layer,geometry_kind});
        }
        let root=root.canonicalize()?;ensure!(root.is_dir(),"Tegola cache root unavailable");
        ensure!(socket.is_absolute(),"Tegola IPC socket path must be absolute");
        Ok(Self{root,socket:socket.to_owned(),map,project,data_revision,cap,specs,native_projections,measured_layers,compact_measured_layers,exact_point_layers,member_contracts,visibility})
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
    pub fn exact_point_source(&self,name:&str)->bool{self.exact_point_layers.contains(name)}
    pub fn is_measured(&self,name:&str)->bool{self.measured_layers.contains(name)}
    pub fn memberships(&self,name:&str)->Option<&BTreeMap<String,Option<crate::catalog::FilterExpr>>>{self.member_contracts.get(name)}
    pub fn source_visibility(&self,name:&str,member:Option<&str>)->Result<Option<u32>>{
        let Some(schedule)=self.visibility.get(name)else{return Ok(None)};
        if let Some(member)=member{Ok(Some(*schedule.get(member).context("unknown scheduled member")?))}
        else{ensure!(schedule.len()==1,"missing scheduled member");Ok(schedule.values().next().copied())}
    }

    pub fn verify_native_style(&self,name:&str,style:&crate::geometry::Style)->Result<&MvtLayerSpec>{
        let spec=&self.specs.iter().find(|s|s.layer.name==name).context("Tegola source layer missing")?.layer;
        if self.measured_layers.contains(name){mvt_decode::validate_native_measured_style(style)?;}
        // A membership token is a transport-only field; it is never an
        // authored native input even though the raw MVT manifest lists it.
        let mut paint_spec=spec.clone();paint_spec.fields.remove(mvt_decode::MEMBER_FIELD);paint_spec.fields.remove(mvt_decode::NATIVE_MEASURE_FIELD);paint_spec.fields.remove(mvt_decode::NATIVE_POINT_COORDINATE_FIELD);
        if let Some(p)=self.native_projections.get(name){p.supports(&paint_spec,style)?;}else{
            for field in crate::sdk::mvt_required_fields(style)?{ensure!(paint_spec.fields.contains_key(&field),"Tegola saved style uses an unselected field");}
        }Ok(spec)
    }
    fn validate_native(&self,anchor:Tile,bytes:&[u8])->Result<ValidatedMvtTile>{
        let mut validated=mvt_decode::validate_project_bytes(anchor,bytes,&self.specs)?;
        validated.validate_memberships_at_zoom(&self.member_contracts,&self.visibility)?;
        validated.restore_exact_points(&self.exact_point_layers)?;
        validated.restore_line_measures(&self.measured_layers,Some(&self.compact_measured_layers))?;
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
    /// Bounded, nonblocking ready-only path; never contacts IPC or cold permits.
    pub async fn read_ready_async(&self,target:Tile)->Result<Option<TegolaProjectTile>>{
        let permit=permit().await?;
        let local=self.clone();tokio::task::spawn_blocking(move||{let _permit=permit;local.read_ready(target)}).await?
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
// Separate short disk/validation work from slow SQL/IPC. Cold requests
// never retain a read permit while queued or awaiting the producer.
static VALIDATION:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
#[cfg(unix)] static COLD_BUILDS:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
#[cfg(unix)] const MAX_COLD_FLIGHTS:usize=16;
async fn permit()->Result<Arc<tokio::sync::OwnedSemaphorePermit>>{
    Ok(Arc::new(tokio::time::timeout(Duration::from_secs(2),VALIDATION.get_or_init(||Arc::new(tokio::sync::Semaphore::new(4))).clone().acquire_owned()).await.context("Tegola native cache workers busy")??))
}
#[cfg(unix)]
async fn cold_permit()->Result<tokio::sync::OwnedSemaphorePermit>{
    Ok(tokio::time::timeout(Duration::from_secs(20),COLD_BUILDS.get_or_init(||Arc::new(tokio::sync::Semaphore::new(2))).clone().acquire_owned()).await.context("Tegola cold cache queue busy")??)
}
#[cfg(unix)]
#[derive(Clone,Debug,Hash,PartialEq,Eq)]
struct FlightKey{root:PathBuf,map:String,anchor:Tile}
#[cfg(unix)]
struct Publication{
    digest:String,size:usize,first:std::sync::Mutex<Option<TegolaProjectTile>>,
}
#[cfg(unix)]
type FlightResult=std::result::Result<Arc<Publication>,Arc<str>>;
#[cfg(unix)]
struct Flight{result:tokio::sync::watch::Receiver<Option<FlightResult>>}
#[cfg(unix)]
static FLIGHTS:OnceLock<std::sync::Mutex<std::collections::HashMap<FlightKey,std::sync::Weak<Flight>>>>=OnceLock::new();
#[cfg(unix)]
static COLD_STARTED:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
#[cfg(unix)]
static COLD_JOINED:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
#[cfg(unix)]
static COLD_VALIDATED:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
#[cfg(unix)]
static WARM_HITS:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
/// Process-wide counters, independent of project identifiers and secrets.
/// A validation is counted only after a staged tile passes the native gate.
#[cfg(unix)]
#[derive(Clone,Copy,Debug,serde::Serialize)]
pub struct TegolaAcquisitionCounters{pub cold_started:u64,pub cold_joined:u64,pub cold_validated:u64,pub warm_hits:u64}
#[cfg(unix)]
pub fn acquisition_counters()->TegolaAcquisitionCounters{
    use std::sync::atomic::Ordering::Relaxed;
    TegolaAcquisitionCounters{cold_started:COLD_STARTED.load(Relaxed),cold_joined:COLD_JOINED.load(Relaxed),cold_validated:COLD_VALIDATED.load(Relaxed),warm_hits:WARM_HITS.load(Relaxed)}
}
#[cfg(unix)]
fn join_flight(key:FlightKey)->Result<(Arc<Flight>,Option<tokio::sync::watch::Sender<Option<FlightResult>>>)>{
    let mut flights=FLIGHTS.get_or_init(||std::sync::Mutex::new(std::collections::HashMap::new())).lock().map_err(|_|anyhow::anyhow!("Tegola cold cache coordination unavailable"))?;
    flights.retain(|_,f|f.strong_count()>0);
    if let Some(f)=flights.get(&key).and_then(std::sync::Weak::upgrade){
        COLD_JOINED.fetch_add(1,std::sync::atomic::Ordering::Relaxed);return Ok((f,None));
    }
    ensure!(flights.len()<MAX_COLD_FLIGHTS,"Tegola cold cache queue full");
    let (tx,rx)=tokio::sync::watch::channel(None);let flight=Arc::new(Flight{result:rx});
    flights.insert(key,Arc::downgrade(&flight));Ok((flight,Some(tx)))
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
    /// Native local IPC acquisition. Warm reads never wait on a cold build.
    /// The detached same-key leader owns the publication; cancellation of
    /// any caller cannot invalidate another caller's complete cache build.
    /// No reusable raw RAM cache: joiners re-read the exact published file
    /// and compare its digest to the shared, short-lived publication receipt.
    pub async fn acquire(&self,target:Tile)->Result<TegolaProjectTile>{
        self.acquire_with(target,||async{Ok(())}).await
    }
    /// Prepare a persistent producer only if this caller becomes the cold
    /// flight leader and the durable file is still absent after admission.
    /// No startup/handshake for warm or joined requests.
    pub async fn acquire_with<F,Fut,Lease>(&self,target:Tile,cold_prepare:F)->Result<TegolaProjectTile>
    where F:FnOnce()->Fut+Send+'static,Fut:std::future::Future<Output=Result<Lease>>+Send+'static,Lease:Send+'static{
        use std::sync::atomic::Ordering::Relaxed;
        if let Some(tile)=self.read_ready_async(target).await?{WARM_HITS.fetch_add(1,Relaxed);return Ok(tile);}
        let anchor=self.anchor(target)?;
        let (flight,leader)=join_flight(FlightKey{root:self.root.clone(),map:self.map.clone(),anchor})?;
        if let Some(tx)=leader{
            let local=self.clone();let keep=flight.clone();
            tokio::spawn(async move{
                let _keep=keep;
                let result=async{
                    let _cold=cold_permit().await?;
                    // Another process may have published while queued.
                    if let Some(tile)=local.read_ready_async(target).await?{return Ok(tile);}
                    // The producer lease lives through validation and atomic
                    // publication; an idle-worker eviction cannot interrupt
                    // a detached build or any of its joined callers.
                    let _producer_lease=cold_prepare().await?;
                    COLD_STARTED.fetch_add(1,Relaxed);
                    local.acquire_cold(target).await
                }.await.map(|tile|Arc::new(Publication{digest:hash(&tile.encoded.bytes),size:tile.encoded.bytes.len(),first:std::sync::Mutex::new(Some(tile))})).map_err(|e:anyhow::Error|Arc::<str>::from(e.to_string()));
                tx.send_replace(Some(result));
            });
        }
        let mut rx=flight.result.clone();
        let publication=loop{
            if let Some(result)=rx.borrow_and_update().clone(){break result.map_err(|e|anyhow::anyhow!(e.to_string()))?;}
            rx.changed().await.context("Tegola cold cache leader interrupted")?;
        };
        // Every waiter, including the first, rechecks the durable proof.
        // The shared receipt is not a cache hit on its own: a missing or
        // replaced file must still fail closed. One caller can retain the
        // leader's already validated native data only for those exact bytes.
        let mut ready=self.read_ready_async(target).await?.context("Tegola shared publication disappeared")?;
        ensure!(ready.encoded.bytes.len()==publication.size&&hash(&ready.encoded.bytes)==publication.digest,"Tegola shared publication digest mismatch");
        let first=publication.first.lock().map_err(|_|anyhow::anyhow!("Tegola publication unavailable"))?.take();
        if let Some(tile)=first{
            ensure!(tile.encoded.bytes==ready.encoded.bytes,"Tegola shared publication bytes changed");
            ready.validated=tile.validated;
        }
        Ok(ready)
    }
    async fn acquire_cold(&self,target:Tile)->Result<TegolaProjectTile>{
        use std::sync::atomic::Ordering::Relaxed;
        let anchor=self.anchor(target)?;
        let reply=self.rpc(serde_json::json!({"op":"prepare","z":target.z,"x":target.x,"y":target.y})).await?;
        reply.verify(&self.map,anchor)?;
        let digest=reply.sha256.as_deref().unwrap().to_owned();
        if reply.hit{
            ensure!(!reply.prepared,"invalid Tegola warm response");
            let ready=self.read_ready_async(target).await?.context("Tegola warm response has no publication proof")?;
            ensure!(ready.encoded.bytes.len()==reply.bytes.unwrap()&&hash(&ready.encoded.bytes)==digest,"Tegola warm response digest mismatch");return Ok(ready);
        }
        ensure!(reply.prepared,"missing Tegola pending validation response");
        let token=reply.token.as_deref().filter(|v|lowercase_hex(v,32)).context("invalid Tegola pending token")?.to_owned();
        let components=[format!(".pending-{}",self.map),format!("{token}.pbf.gz")];
        ensure!(reply.staging_key.as_deref()==Some(format!("{}/{}",components[0],components[1]).as_str()),"Tegola pending path identity mismatch");
        // A joined requester may observe publication while still holding
        // the same pending token. Reuse its exact verified proof.
        if let Some(ready)=self.read_ready_async(target).await?{
            ensure!(hash(&ready.encoded.bytes)==digest,"Tegola concurrent publication digest mismatch");return Ok(ready);
        }
        let local=self.clone();let sha=digest.clone();let expected_bytes=reply.bytes.unwrap();let blocking_permit=permit().await?;
        let checked=tokio::task::spawn_blocking(move||{
            let _permit=blocking_permit;
            let staged=mvt_decode::read_bounded_file(&local.root,&components,mvt_decode::MAX_COMPRESSED_BYTES)?.context("Tegola pending file unavailable")?;
            ensure!(staged.len()==expected_bytes&&hash(&staged)==sha,"Tegola pending digest mismatch");
            let validated=local.validate_native(anchor,&staged)?;
            COLD_VALIDATED.fetch_add(1,Relaxed);
            Ok::<_,anyhow::Error>((staged,validated))
        }).await?;
        let (bytes,validated)=match checked{
            Ok(v)=>v,
            Err(e)=>{if let Some(ready)=self.read_ready_async(target).await?{ensure!(hash(&ready.encoded.bytes)==digest,"Tegola concurrent publication digest mismatch");return Ok(ready);}let _=self.rpc(serde_json::json!({"op":"abort","token":token,"sha256":digest})).await;return Err(e);}
        };
        let committed=self.rpc(serde_json::json!({"op":"commit","token":token,"sha256":digest})).await?;
        committed.verify(&self.map,anchor)?;
        ensure!(!committed.prepared&&committed.sha256==reply.sha256&&committed.bytes==reply.bytes,"Tegola commit identity mismatch");
        let mut ready=self.read_ready_async(target).await?.context("Tegola committed tile missing publication proof")?;
        ensure!(ready.encoded.bytes==bytes,"Tegola committed bytes differ from validated staging");
        ready.validated=Some(validated);
        Ok(ready)
    }
}

#[cfg(all(test,unix))]
mod flight_tests{
    use super::*;
    static SERIAL:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
    #[tokio::test]
    async fn warm_proof_read_bypasses_saturated_cold_build_permits(){
        let _serial=SERIAL.lock().await;
        use std::io::Write;
        let temp=tempfile::tempdir().unwrap();
        let root=temp.path().canonicalize().unwrap();
        let map="rms_0123456789abcdef01234567".to_owned();
        let target=Tile::new(18,80008,80008).unwrap();
        let anchor=Tile::new(14,5000,5000).unwrap();
        let cache=TegolaProjectCache{root:root.clone(),socket:root.join("never-contact.sock"),map:map.clone(),project:"fixture".into(),data_revision:"fixture".into(),cap:14,specs:Vec::new(),native_projections:BTreeMap::new(),measured_layers:BTreeSet::new(),compact_measured_layers:BTreeSet::new(),exact_point_layers:BTreeSet::new(),member_contracts:BTreeMap::new(),visibility:BTreeMap::new()};
        let dir=root.join(&map).join("14").join("5000");
        std::fs::create_dir_all(&dir).unwrap();
        // An encoded, independently witnessed empty MVT, with the exact
        // publication proof contract used by the local producer.
        let mut gz=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());
        gz.write_all(&[]).unwrap();let bytes=gz.finish().unwrap();
        std::fs::write(dir.join("5000"),&bytes).unwrap();
        let proof=serde_json::json!({"format":PROOF_FORMAT,"map":map,"key":key(&cache.map,anchor),"z":14,"x":5000,"y":5000,"bytes":bytes.len(),"sha256":hash(&bytes),"validation_profile":PROFILE});
        std::fs::write(dir.join("5000.rms-proof.json"),serde_json::to_vec(&proof).unwrap()).unwrap();
        // Hold both global cold SQL permits. The warm read must not acquire
        // either, require a Unix socket or enter the cold coordination map.
        let first=cold_permit().await.unwrap();let second=cold_permit().await.unwrap();
        let tile=tokio::time::timeout(Duration::from_secs(1),cache.acquire_with(target,||async{Err::<(),_>(anyhow::anyhow!("warm proof started cold manager"))})).await.unwrap().unwrap();
        assert_eq!(tile.encoded.anchor,anchor);assert_eq!(tile.encoded.bytes,bytes);
        let mut corrupt=bytes.clone();corrupt[0]^=1;std::fs::write(dir.join("5000"),corrupt).unwrap();
        let error=tokio::time::timeout(Duration::from_secs(1),cache.acquire(target)).await.unwrap().err().unwrap();
        assert!(error.to_string().contains("digest mismatch"));
        drop(first);drop(second);
    }
    #[tokio::test]
    async fn cold_manager_callback_is_singleflight_and_failure_reaches_joiners(){
        let _serial=SERIAL.lock().await;
        use std::sync::atomic::{AtomicUsize,Ordering};
        let temp=tempfile::tempdir().unwrap();
        let root=temp.path().canonicalize().unwrap();
        let cache=TegolaProjectCache{root:root.clone(),socket:root.join("never-contact.sock"),map:"rms_0123456789abcdef01234567".into(),project:"fixture".into(),data_revision:"fixture".into(),cap:14,specs:Vec::new(),native_projections:BTreeMap::new(),measured_layers:BTreeSet::new(),compact_measured_layers:BTreeSet::new(),exact_point_layers:BTreeSet::new(),member_contracts:BTreeMap::new(),visibility:BTreeMap::new()};
        let target=Tile::new(18,80008,80008).unwrap();
        let calls=Arc::new(AtomicUsize::new(0));
        let barrier=Arc::new(tokio::sync::Barrier::new(8));
        let mut tasks=Vec::new();
        for _ in 0..8{
            let cache=cache.clone();let counter=calls.clone();let barrier=barrier.clone();
            tasks.push(tokio::spawn(async move{
                barrier.wait().await;
                cache.acquire_with(target,move||async move{
                    counter.fetch_add(1,Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    Err::<(),_>(anyhow::anyhow!("fixture worker unavailable"))
                }).await.err().unwrap().to_string()
            }));
        }
        for task in tasks{assert!(task.await.unwrap().contains("fixture worker unavailable"));}
        assert_eq!(calls.load(Ordering::SeqCst),1);
    }
    #[tokio::test]
    async fn bounded_flights_coalesce_and_cancelled_waiter_cannot_drop_leader(){
        let _serial=SERIAL.lock().await;
        // No cache files, DB or process are required for the coordination
        // contract. The real PG integration separately proves publication.
        let root=PathBuf::from("/tegola-flight-test-only");
        let key=|i:u32|FlightKey{root:root.clone(),map:"rms_flight_unit_test".into(),anchor:Tile::new(14,i,0).unwrap()};
        let (first,tx)=join_flight(key(0)).unwrap();
        let tx=tx.unwrap();
        // This is the strong keep-alive held by the detached cold task.
        let leader=first.clone();
        let (waiter,other)=join_flight(key(0)).unwrap();
        assert!(other.is_none()&&Arc::ptr_eq(&leader,&waiter));
        drop(first);drop(waiter);
        let (next,other)=join_flight(key(0)).unwrap();
        assert!(other.is_none()&&Arc::ptr_eq(&leader,&next));
        let mut occupied=Vec::new();
        for i in 1..MAX_COLD_FLIGHTS{
            let (f,tx)=join_flight(key(i as u32)).unwrap();
            occupied.push((f,tx.unwrap()));
        }
        assert!(join_flight(key(MAX_COLD_FLIGHTS as u32)).err().unwrap().to_string().contains("queue full"));
        // Loss of the sender is visible to a joined waiter, not a forever
        // pending result. When the task and waiters release the weak entry,
        // new work can be admitted without retaining completed requests.
        let mut receiver=next.result.clone();drop(tx);
        assert!(receiver.changed().await.is_err());
        drop(receiver);drop(next);drop(leader);
        let (replacement,tx)=join_flight(key(MAX_COLD_FLIGHTS as u32)).unwrap();
        assert!(tx.is_some());
        drop(replacement);drop(tx);drop(occupied);
    }
}
