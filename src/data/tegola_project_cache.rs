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


/** Bounded, non-secret failure receipt. Never attach raw database errors,
 * filesystem paths, SQL, tokens, properties or arbitrary upstream strings
 * to public HTTP or tracing. Detached flight joiners receive the same receipt. */
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct CacheFault{
    pub phase:&'static str,pub cause:&'static str,pub class:CacheFaultClass,
    pub anchor:Option<Tile>,pub encoded_bytes:Option<usize>,pub expanded_bytes:Option<usize>,pub sqlstate:Option<[u8;5]>,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum CacheFaultClass{Budget,InvalidData,Busy,Unavailable,Coverage,Style}
impl std::fmt::Display for CacheFault{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"Tegola {}: {}",self.phase,self.cause)}
}
impl std::error::Error for CacheFault{}
impl CacheFault{
    pub fn from_error(error:&anyhow::Error,phase:&'static str,anchor:Option<Tile>)->Self{
        if let Some(value)=error.downcast_ref::<Self>(){let mut result=*value;if result.anchor.is_none(){result.anchor=anchor;}return result;}
        use CacheFaultClass::*;
        // Match only known, static error contracts. Output is always an
        // allowlisted constant, never a substring or raw upstream message.
        let mut result=Self{phase,cause:"unclassified_failure",class:Unavailable,anchor,encoded_bytes:None,expanded_bytes:None,sqlstate:None};
        for e in error.chain(){
            let s=e.to_string();
            let mapped=match s.as_str(){
              "original paged parent already ready"=>("original_page_parent_ready",Coverage),
              "conflicting original parent representations"=>("original_parent_representation_conflict",InvalidData),
              "selected original page aggregate budget exceeded"=>("native_original_selected_bytes",Budget),
              "selected original page scratch budget exceeded"=>("native_original_selected_scratch_bytes",Budget),
              "selected original page feature budget exceeded"=>("native_original_selected_features",Budget),
              "selected original page geometry budget exceeded"=>("native_original_selected_vertices",Budget),
              "original parent feature budget exceeded"=>("native_original_parent_features",Budget),
              "original parent page staging budget exceeded"=>("native_original_parent_staging_bytes",Budget),
              "original page digest mismatch"|"original page stage digest mismatch"|"original page parent receipt mismatch"|"original page decoded admission differs from receipt"|"duplicate original feature across parent pages"|"duplicate original feature across selected pages"=>("original_page_integrity",InvalidData),
              "excessive MVT features"=>("native_feature_count",Budget),
              "excessive MVT values"=>("native_value_count",Budget),
              "excessive MVT tags"=>("native_tag_count",Budget),
              "excessive MVT geometry commands"=>("native_command_count",Budget),
              "MVT vertex budget exceeded"=>("native_vertex_count",Budget),
              "invalid MVT ring length"=>("native_ring_length",InvalidData),
              "invalid MVT string"=>("native_invalid_string",InvalidData),
              "invalid MVT scalar"|"invalid MVT scalar range"=>("native_invalid_scalar",InvalidData),
              "MVT property type mismatch"=>("native_property_type_mismatch",InvalidData),
              "unused MVT project value could expose unselected data"=>("native_unused_dictionary_value",InvalidData),
              "unexpected MVT project attribute"=>("native_unselected_attribute",InvalidData),
              "unexpected MVT project source layer"|"duplicate or invalid MVT layer"=>("native_layer_identity",InvalidData),
              "unexpected MVT project feature identity"=>("native_feature_identity",InvalidData),
              "MVT project geometry kind differs from manifest"|"invalid MVT geometry kind"|"unsupported MVT geometry"=>("native_geometry_type_mismatch",InvalidData),
              "invalid MVT project tags"|"invalid MVT project key index"|"invalid MVT project value index"|"malformed MVT tags"|"invalid MVT key index"|"invalid MVT value index"|"duplicate MVT feature key"=>("native_dictionary_index",InvalidData),
              "duplicate or invalid MVT key"=>("native_dictionary_key",InvalidData),
              "MVT project contains row outside declared data predicate"=>("native_predicate_mismatch",InvalidData),
              "degenerate MVT ring"=>("native_degenerate_ring",InvalidData),
              "MVT hole without exterior"=>("native_unbound_hole",InvalidData),
              "MVT buffer exceeds one tile"|"MVT buffered wrap unsupported"=>("native_coordinate_range",InvalidData),
              "invalid MVT geometry command"|"missing MVT command"|"unexpected MVT point commands"|"missing MVT geometry"|"empty MVT line"|"empty MVT polygon"|"invalid MVT line"=>("native_geometry_command",InvalidData),
              "invalid MVT packed array"|"invalid MVT layer framing"|"invalid MVT Tile message"|"unexpected MVT project tile field"|"unexpected MVT project feature field"|"unexpected MVT project layer field"=>("native_wire_format",InvalidData),
              "vector MBTiles decoded budget exceeded"=>("native_layer_bytes",Budget),
              "MVT project decoded aggregate budget exceeded"|"native measure aggregate budget exceeded"|"native MVT aggregate projection budget exceeded"=>("native_aggregate_bytes",Budget),
              "native measure decoded layer budget exceeded"|"native MVT restored layer budget exceeded"|"native restored properties exceed layer budget"=>("native_layer_bytes",Budget),
              "gzip tile exceeds budget or has trailing data"=>("native_expanded_or_trailing_data",InvalidData),
              "invalid vector tile size"|"cache file exceeds byte limit"|"group compressed budget exceeded"|"assembled group compressed budget exceeded"|"group compressed budget overflow"=>("encoded_bytes",Budget),
              "group expanded budget exceeded"|"MVT expanded bytes budget exceeded"|"portable MVT expanded budget"|"public MVT subset expanded budget"=>("native_expanded_bytes",Budget),
              "portable MVT compressed budget"|"public MVT subset compressed budget"=>("encoded_bytes",Budget),
              "aggregate MVT input coordinate budget exceeded"|"aggregate MVT feature/geometry budget exceeded"|"aggregate MVT attribute byte budget exceeded"|"aggregate MVT output byte budget exceeded"|"MVT clipping geometry exceeds byte budget"|"MVT clipped geometry exceeds byte limit"=>("portable_geometry_budget",Budget),
              "MVT line collapsed at quantization"|"MVT ring collapsed at quantization"|"MVT polygon topology invalid after quantization"|"invalid source MVT geometry"|"MVT clipping failed"|"MVT clipping geometry invalid"|"invalid MVT clipping geometry"=>("portable_geometry_invalid",InvalidData),
              "portable MVT conversion deadline exceeded"|"aggregate MVT encode exceeded deadline"=>("portable_conversion_timeout",Busy),
              "Tegola portable preview workers busy"=>("portable_preview_busy",Busy),
              "Tegola group publication not complete"=>("producer_group_pending",Busy),
              "Tegola request physical anchor budget exceeded"=>("request_anchor_count",Budget),
              "managed membership index budget exceeded"|"Tegola derived membership scene budget exceeded"=>("request_membership_bytes",Budget),
              "Tegola partial preview decoded request budget exceeded"=>("request_decoded_bytes",Budget),
              "original packet admission exceeded"|"original geometry aggregate admission exceeded"|"original geometry layer admission exceeded"|"original geometry vertex admission exceeded"|"WKB vertex budget"=>("native_original_geometry_budget",Budget),
              "native measured feature lacks metadata"=>("measured_metadata_missing",InvalidData),
              "native measured encoded vertex order differs"|"native measured path vertex count differs"|"native measured path collapsed"=>("measured_encoding_mismatch",InvalidData),
              "native measured segment length differs from encoded geometry"|"native measured source fragments overlap or disagree"|"invalid ordered native line measures"=>("measured_order_or_length",InvalidData),
              "missing exact point coordinate scalar"=>("exact_point_metadata_missing",InvalidData),
              "exact point coordinates differ from encoded geometry grid"=>("exact_point_grid_mismatch",InvalidData),
              "exact point outside encoded source buffer"|"invalid exact point coordinate range"=>("exact_point_outside_buffer",InvalidData),
              "exact native point profile rejects MultiPoint"=>("exact_point_multipoint",InvalidData),
              "MVT membership disagrees with projected predicate"=>("membership_predicate_mismatch",InvalidData),
              "MVT membership outside physical source visibility"|"MVT features outside physical source visibility"=>("source_visibility_invalid",InvalidData),
              "Tegola physical source visibility excludes overlay anchor; recompile required"=>("source_visibility_changed",Style),
              "unknown requested MVT source membership"|"missing membership field"|"invalid, unknown or duplicate MVT membership token"=>("membership_invalid",InvalidData),
              "Tegola publication proof mismatch"|"Tegola publication proof without tile"|"Tegola published tile digest mismatch"|"Tegola pending digest mismatch"|"Tegola committed bytes differ from validated staging"=>("cache_proof_mismatch",InvalidData),
              "Tegola native cache workers busy"=>("native_validation_workers_busy",Busy),
              "Tegola cold cache queue busy"=>("cold_source_queue_wait",Busy),
              "Tegola cold cache queue full"=>("cold_source_queue_full",Busy),
              "Tegola dense decode admission busy"=>("native_dense_decode_busy",Busy),
              "Tegola IPC request timed out"=>("ipc_timeout",Busy),
              "offline/speculative Tegola parent is not ready"=>("ready_cache_missing",Unavailable),
              "Tegola IPC path is not a local socket"=>("ipc_unavailable",Unavailable),
              "Tegola encoded parent does not cover this style search buffer"|"no MVT source ancestor covers required native label search"|"no MVT source ancestor covers attested point search"=>("source_halo_not_covered",Coverage),
              "Tegola metatile spans multiple active physical source keys"=>("metatile_multiple_keys",Coverage),
              "Tegola exact Point overlay profile changed"|"Tegola split overlay style/profile changed"|"Tegola source zoom schedule changed; recompile source"|"Tegola saved style uses an unselected field"|"Tegola native source column unavailable; recompile source"=>("saved_profile_changed",Style),
              "Tegola generation replaced"|"Tegola managed data generation replaced"|"Tegola external data revision replaced"=>("source_revision_changed",Unavailable),
              _=>continue,
            };
            result.cause=mapped.0;result.class=mapped.1;return result;
        }
        // A known validation phase establishes invalid data even when a
        // future third-party decoder returns an opaque error.
        if matches!(phase,"native_decode"|"membership_validate"|"exact_point_validate"|"line_measure_validate"|"property_validate"|"original_geometry_validate"){
            result.class=InvalidData;result.cause="native_payload_rejected";
        }else if phase=="producer_start"{result.cause="producer_start_failed";}
        result
    }
    pub fn at(error:anyhow::Error,phase:&'static str,anchor:Option<Tile>,encoded_bytes:Option<usize>)->anyhow::Error{
        let mut value=Self::from_error(&error,phase,anchor);
        if value.encoded_bytes.is_none(){value.encoded_bytes=encoded_bytes;}
        // Preserve the internal source chain for SDK debugging, but the
        // top-level display and all structured logs remain sanitized.
        error.context(value)
    }
}
#[path="tegola_group_cache.rs"]
mod group_cache;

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
    root:PathBuf,socket:PathBuf,map:String,project:String,data_revision:String,cap:u8,group_layout:bool,decoded_layer_allowance:usize,specs:Vec<ProjectMvtLayerSpec>,native_projections:BTreeMap<String,NativeMvtProjection>,measured_layers:BTreeSet<String>,compact_measured_layers:BTreeSet<String>,exact_point_layers:BTreeSet<String>,original_geometry_layers:BTreeMap<String,(MvtGeometryKind,usize)>,original_page_groups:BTreeMap<String,bool>,original_page_xyz_groups:BTreeSet<String>,member_contracts:BTreeMap<String,BTreeMap<String,Option<crate::catalog::FilterExpr>>>,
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
    groups:Option<BTreeSet<String>>,
    group_raw_sha:Option<String>,
    validated:Option<ValidatedMvtTile>,
}
impl TegolaProjectTile{
    pub fn is_native_prevalidated(&self)->bool{self.validated.is_some()}
    pub fn encoded(&self)->&TegolaCacheTile{&self.encoded}
    pub fn into_encoded(self)->TegolaCacheTile{self.encoded}
    pub fn into_validated(self,cache:&TegolaProjectCache)->Result<ValidatedMvtTile>{
        ensure!(self.map==cache.map,"Tegola validated tile belongs to another project generation");
        match self.validated{Some(v)=>Ok(v),None=>cache.validate_native_for(self.encoded.anchor,&self.encoded.bytes,self.groups.as_ref())}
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
        let group_layout=match source.get("cache_layout"){None=>false,Some(v) if v.as_str()==Some("group_shards_v1")=>true,_=>bail!("unsupported Tegola cache layout")};
        let decoded_layer_allowance=Self::validate_limits(&source["consumer_limits"])?;
        let layers=source["layers"].as_array().filter(|v|(1..=MAX_PROJECT_GROUPS).contains(&v.len())).context("invalid Tegola project layers")?;
        let mut unique=BTreeSet::new();let mut specs=Vec::with_capacity(layers.len());let mut native_projections=BTreeMap::new();let mut measured_layers=BTreeSet::new();let mut compact_measured_layers=BTreeSet::new();let mut exact_point_layers=BTreeSet::new();let mut original_geometry_layers=BTreeMap::new();let mut original_page_groups=BTreeMap::new();let mut original_page_xyz_groups=BTreeSet::new();let mut member_contracts=BTreeMap::new();let mut visibility=BTreeMap::new();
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
            if let Some(encoding)=v.get("native_original_wkb_encoding"){
                ensure!(group_layout&&encoding.as_str()==Some("rmsw1")&&v["geometry_type"]=="Point"
                    &&!exact_point_layers.contains(&layer.name)&&!measured_layers.contains(&layer.name)
                    &&layer.fields.len()<=32&&layer.fields.get(crate::data::postgis_wkb::ORIGINAL_WKB_FIELD).is_some_and(|t|t=="String"),"invalid original geometry generation profile");
                let kind=match v["original_geometry_type"].as_str(){
                    Some("LineString"|"MultiLineString")=>MvtGeometryKind::Line,
                    Some("Polygon"|"MultiPolygon")=>MvtGeometryKind::Polygon,
                    _=>bail!("unsupported original geometry type"),
                };
                let feature_limit=match v.get("native_original_wkb_max_bytes"){
                    None=>crate::data::postgis_wkb::LEGACY_ORIGINAL_FEATURE_WKB,
                    Some(n) if decoded_layer_allowance==mvt_decode::MAX_PROJECT_DECODED_BYTES&&n.as_u64()==Some(crate::data::postgis_wkb::PREVIOUS_ORIGINAL_FEATURE_WKB as u64)=>crate::data::postgis_wkb::PREVIOUS_ORIGINAL_FEATURE_WKB,
                    Some(n) if decoded_layer_allowance==mvt_decode::MAX_PROJECT_DECODED_BYTES&&n.as_u64()==Some(crate::data::postgis_wkb::MAX_ORIGINAL_FEATURE_WKB as u64)=>crate::data::postgis_wkb::MAX_ORIGINAL_FEATURE_WKB,
                    _=>bail!("unsupported original geometry maximum feature admission"),
                };
                original_geometry_layers.insert(layer.name.clone(),(kind,feature_limit));
            }else{ensure!(!layer.fields.contains_key(crate::data::postgis_wkb::ORIGINAL_WKB_FIELD)&&v.get("original_geometry_type").is_none()&&v.get("native_original_wkb_max_bytes").is_none(),"unbound original geometry transport");}
            if v.get("native_original_page_sql").is_some()||v.get("native_original_page_profile").is_some(){
                ensure!(group_layout&&original_geometry_layers.contains_key(&layer.name)&&v["native_original_page_profile"]=="rms-pages-v1"&&v["native_original_page_sql"].as_str().is_some_and(|s|!s.is_empty()&&s.len()<=256*1024),"invalid original page generation contract");
                original_page_groups.insert(layer.name.clone(),v.get("source_zoom_policy").is_some());
                if v["native_original_page_sql"].as_str().is_some_and(|sql|sql.starts_with("/*rms_go_spatial_xyz_hybrid_v1*/")){ensure!(v.get("source_zoom_policy").is_none(),"adaptive XYZ does not support scheduled original geometry");original_page_xyz_groups.insert(layer.name.clone());}
            }
            specs.push(ProjectMvtLayerSpec{layer,geometry_kind});
        }
        let root=root.canonicalize()?;ensure!(root.is_dir(),"Tegola cache root unavailable");
        ensure!(socket.is_absolute(),"Tegola IPC socket path must be absolute");
        Ok(Self{root,socket:socket.to_owned(),map,project,data_revision,cap,group_layout,decoded_layer_allowance,specs,native_projections,measured_layers,compact_measured_layers,exact_point_layers,original_geometry_layers,original_page_groups,original_page_xyz_groups,member_contracts,visibility})
    }
    fn validate_limits(limits:&Value)->Result<usize>{
        let decoded_layer_allowance=limits["decoded_layer_bytes"].as_u64().filter(|v|matches!(*v,8388608|33554432)).context("Tegola project consumer limits mismatch")?;
        ensure!(limits.as_object().is_some_and(|v|v.len()==8),"Tegola project consumer limits mismatch");
        // Accept the complete historical tuple or the complete current tuple, never
        // a mixture or arbitrary manifest-supplied memory limits.
        let legacy=limits["compressed_bytes"].as_u64()==Some(2097152);
        let wire=if legacy{(2097152,8388608,20000,750000,500000)}else{
            (mvt_decode::MAX_COMPRESSED_BYTES as u64,mvt_decode::MAX_EXPANDED_BYTES as u64,mvt_decode::MAX_WIRE_FEATURES as u64,mvt_decode::MAX_WIRE_COMMANDS as u64,mvt_decode::MAX_WIRE_TAGS as u64)};
        for (name,value) in [("compressed_bytes",wire.0),("expanded_bytes",wire.1),("features",wire.2),("vertices_per_layer",250000),("command_varints",wire.3),("tags",wire.4),("decoded_layer_bytes",decoded_layer_allowance),("decoded_project_bytes",33554432)]{
            ensure!(limits[name].as_u64()==Some(value),"Tegola project consumer limits mismatch");
        }Ok(decoded_layer_allowance as usize)
    }
    pub fn map(&self)->&str{&self.map}
    pub fn project(&self)->&str{&self.project}
    pub fn data_revision(&self)->&str{&self.data_revision}
    pub fn maxzoom(&self)->u8{self.cap}
    pub fn group_shards_enabled(&self)->bool{self.group_layout}
    pub fn specs(&self)->&[ProjectMvtLayerSpec]{&self.specs}
    pub fn original_paged_source(&self,name:&str)->bool{self.original_page_groups.contains_key(name)}
    /// Immutable generation opted into the bounded single-query adaptive XYZ profile.
    pub fn original_adaptive_xyz_source(&self,name:&str)->bool{self.original_page_xyz_groups.contains(name)}
    pub fn original_geometry_source(&self,name:&str)->Option<MvtGeometryKind>{self.original_geometry_layers.get(name).map(|v|v.0)}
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
        let mut paint_spec=spec.clone();paint_spec.fields.remove(mvt_decode::MEMBER_FIELD);paint_spec.fields.remove(mvt_decode::NATIVE_MEASURE_FIELD);paint_spec.fields.remove(mvt_decode::NATIVE_POINT_COORDINATE_FIELD);paint_spec.fields.remove(crate::data::postgis_wkb::ORIGINAL_WKB_FIELD);
        if let Some(p)=self.native_projections.get(name){p.supports(&paint_spec,style)?;}else{
            for field in crate::sdk::mvt_required_fields(style)?{ensure!(paint_spec.fields.contains_key(&field),"Tegola saved style uses an unselected field");}
        }Ok(spec)
    }
    fn validate_native(&self,anchor:Tile,bytes:&[u8])->Result<ValidatedMvtTile>{self.validate_native_for(anchor,bytes,None)}
    fn validate_native_for(&self,anchor:Tile,bytes:&[u8],selected:Option<&BTreeSet<String>>)->Result<ValidatedMvtTile>{self.validate_native_for_with_reservation(anchor,bytes,selected,None)}
    fn validate_native_for_with_reservation(&self,anchor:Tile,bytes:&[u8],selected:Option<&BTreeSet<String>>,reservation:mvt_decode::DecodeReservation)->Result<ValidatedMvtTile>{
        let choose=|name:&str|selected.is_none_or(|v|v.contains(name));
        let mut specs=self.specs.iter().filter(|v|choose(&v.layer.name)).cloned().collect::<Vec<_>>();
        let originals=specs.iter_mut().filter_map(|s|self.original_geometry_layers.get(&s.layer.name).map(|(kind,limit)|(s.layer.name.clone(),(*kind,*limit,s.layer.filter.take())))).collect::<BTreeMap<_,_>>();
        ensure!(selected.is_none_or(|v|v.len()==specs.len()),"unknown native source group selection");
        let exact_points=self.exact_point_layers.iter().filter(|v|choose(v)).cloned().collect::<BTreeSet<_>>();
        let measured=self.measured_layers.iter().filter(|v|choose(v)).cloned().collect::<BTreeSet<_>>();
        let compact=self.compact_measured_layers.iter().filter(|v|choose(v)).cloned().collect::<BTreeSet<_>>();
        let fault=|phase:&'static str|move|e:anyhow::Error|CacheFault::at(e,phase,Some(anchor),Some(bytes.len()));
        let mut validated=mvt_decode::validate_project_bytes_with_reservation(anchor,bytes,&specs,self.decoded_layer_allowance,reservation).map_err(fault("native_decode"))?;
        validated.restore_original_geometries(&originals).map_err(fault("original_geometry_validate"))?;
        validated.validate_memberships_at_zoom(&self.member_contracts,&self.visibility).map_err(fault("membership_validate"))?;
        validated.restore_exact_points(&exact_points).map_err(fault("exact_point_validate"))?;
        validated.restore_line_measures(&measured,Some(&compact)).map_err(fault("line_measure_validate"))?;
        validated.restore_native_properties(&self.native_projections).map_err(fault("property_validate"))?;Ok(validated)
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
        if self.group_layout{return self.read_ready_groups(target,&self.all_groups());}
        let anchor=self.anchor(target)?;
        let Some(proof)=self.proof(anchor)? else{return Ok(None);};
        let cached=TegolaCacheTile::read(&self.root,&self.map,target,anchor.z)?.context("Tegola publication proof without tile")?;
        ensure!(cached.bytes.len()==proof.bytes&&hash(&cached.bytes)==proof.sha256,"Tegola published tile digest mismatch");
        ensure!(self.proof(anchor)?.as_ref()==Some(&proof),"Tegola publication changed during read");
        Ok(Some(TegolaProjectTile{encoded:cached,map:self.map.clone(),groups:None,group_raw_sha:None,validated:None}))
    }
    /// Bounded, nonblocking ready-only path; never contacts IPC or cold permits.
    pub async fn read_ready_async(&self,target:Tile)->Result<Option<TegolaProjectTile>>{
        let permit=permit().await?;
        let local=self.clone();tokio::task::spawn_blocking(move||{let _permit=permit;local.read_ready(target)}).await?
    }
}
#[derive(Clone,Debug,Deserialize)]
struct GroupSizeDiagnostic{group:String,compressed_bytes:usize,expanded_bytes:usize,#[serde(default)] features:usize}
#[derive(Clone,Debug,Deserialize)]
struct PageStageDiagnostic{reason:String,page_id:i64,features:i64,wkb_bytes:i64,expanded_bytes:usize,compressed_bytes:usize,completed_pages:usize,staged_bytes:usize,#[serde(default)] largest_feature_wkb:i64,#[serde(default)] oversize_features:i64,#[serde(default)] missing_features:i64}
#[derive(Clone,Debug,Deserialize)]
struct Reply{
    ok:bool,#[serde(default)] error:Option<String>,
    #[serde(default)] z:Option<u8>,#[serde(default)] x:Option<u32>,#[serde(default)] y:Option<u32>,
    #[serde(default)] key:Option<String>,#[serde(default)] hit:bool,#[serde(default)] bytes:Option<usize>,
    #[serde(default)] sha256:Option<String>,#[serde(default)] prepared:bool,
    #[serde(default)] token:Option<String>,#[serde(default)] staging_key:Option<String>,
    #[serde(default)] sqlstate:Option<String>,#[serde(default)] expanded_bytes:Option<usize>,
    #[serde(default)] page_phase:Option<String>,#[serde(default)] page_rows:Option<u32>,
    #[serde(default)] page_stage:Option<PageStageDiagnostic>,
    #[serde(default)] aggregate_sha256:Option<String>,#[serde(default)] groups:Vec<mvt_decode::GroupReceipt>,
    #[serde(default)] group_sizes:Vec<GroupSizeDiagnostic>,
}
impl Reply{
    fn verify(&self,map:&str,anchor:Tile,phase:&'static str)->Result<()>{
        if !self.ok{
            use CacheFaultClass::*;
            let (mut cause,mut class)=match self.error.as_deref(){
                Some("encoded_budget")=>("producer_encoded_budget",Budget),
                Some("compressed_budget")=>("producer_compressed_bytes",Budget),
                Some("expanded_budget")=>("producer_expanded_bytes",Budget),
                Some("feature_budget")=>("producer_feature_budget",Budget),
                Some("busy"|"group_pending")=>("producer_busy",Busy),
                Some("group_frame_or_budget")=>("producer_group_frame_or_budget",InvalidData),
                Some("group_compressed_budget")=>("producer_group_compressed_budget",Budget),
                Some("page_staging_budget")=>("producer_page_staging_budget",Budget),
                Some("paged_parent_ready")=>("original_page_parent_ready",Coverage),
                Some("ordinary_group_ready")=>("ordinary_group_parent_ready",Coverage),
                Some("page_query_failed")=>("producer_page_query_failed",Unavailable),
                Some("page_frame_invalid"|"page_admission_invalid")=>("producer_page_invalid",InvalidData),
                Some("invalid_group_selection")=>("producer_group_selection",InvalidData),
                Some("pending_budget"|"root_pending_budget")=>("producer_pending_budget",Busy),
                Some("deadline"|"encode_timeout")=>("producer_deadline",Busy),
                Some("query_failed")=>("producer_query_failed",Unavailable),
                Some("tegola_encode_failed")=>("producer_encode_failed",Unavailable),
                Some("cache_file_invalid"|"cache_format_invalid"|"cache_corrupt"|"cache_proof_mismatch"|"cache_proof_without_file"|"stage_hash_mismatch"|"cache_proof_collision")=>("producer_cache_integrity",InvalidData),
                Some("cache_path_invalid"|"cache_read_failed"|"stage_read_failed"|"stage_file_invalid")=>("producer_cache_read",Unavailable),
                Some("cache_write_failed"|"stage_write_failed"|"cache_sync_failed"|"cache_proof_publish_failed"|"cache_temp_collision")=>("producer_cache_write",Unavailable),
                Some("pending_expired"|"stale_token")=>("producer_pending_expired",Busy),
                Some("validation_required"|"invalid_request"|"invalid_operation"|"xyz_required"|"xyz_out_of_range"|"invalid_token")=>("producer_protocol",InvalidData),
                Some("invalid_gzip")=>("producer_invalid_gzip",InvalidData),
                _=>("producer_rejected",Unavailable)
            };
            let sqlstate=self.sqlstate.as_deref().and_then(|v|{
                let b:[u8;5]=v.as_bytes().try_into().ok()?;
                b.iter().all(|c|c.is_ascii_digit()||c.is_ascii_uppercase()).then_some(b)
            });
            if matches!(cause,"producer_query_failed"|"producer_page_query_failed"){if let Some(state)=sqlstate{
                if matches!(&state,b"57014"|b"55P03"|b"40001"|b"40P01"){cause="producer_query_busy";class=Busy;}
                else if &state[..2]==b"22"||&state[..2]==b"42"{cause="producer_query_data_or_config";class=InvalidData;}
            }}
            let phase=match self.page_phase.as_deref(){
                Some("config")=>"producer_page_config",Some("connect")=>"producer_page_connect",Some("begin")=>"producer_page_begin",
                Some("query")=>"producer_page_query",Some("rows")=>"producer_page_rows",Some("scan")=>"producer_page_scan",
                Some("commit")=>"producer_page_commit",Some("stage")=>"producer_page_stage",_=>phase,
            };
            if self.page_phase.as_deref()==Some("scan"){class=InvalidData;}
            if let Some(p)=&self.page_stage{
                let (stage_cause,stage_class)=match p.reason.as_str(){
                    "parent_page_count"=>("producer_parent_page_count",Budget),
                    "parent_staging_bytes"=>("producer_parent_staging_bytes",Budget),
                    "page_feature_count"=>("producer_page_feature_count",Budget),
                    "page_wkb_bytes"=>("producer_page_wkb_bytes",Budget),
                    "page_expanded_bytes"=>("producer_page_expanded_bytes",Budget),
                    "page_compressed_bytes"=>("producer_page_compressed_bytes",Budget),
                    "page_missing_payload"=>("producer_page_missing_payload",Budget),
                    "page_feature_wkb_budget"=>("producer_page_feature_wkb_budget",Budget),
                    "page_missing_geometry"=>("producer_page_missing_geometry",InvalidData),
                    "page_mvt_absent"=>("producer_page_mvt_absent",InvalidData),
                    "invalid_page_id"|"invalid_page_bounds"|"page_frame_invalid"|"page_order"=>("producer_page_invalid",InvalidData),
                    "page_encode_failed"=>("producer_page_encode_failed",Unavailable),
                    _=>("producer_page_stage_unknown",Unavailable),
                };
                cause=stage_cause;class=stage_class;
                tracing::warn!(target:"map_observability",message="tegola_page_stage_fault",cause,source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,page_id=p.page_id,features=p.features,wkb_bytes=p.wkb_bytes,expanded_bytes=p.expanded_bytes,compressed_bytes=p.compressed_bytes,completed_pages=p.completed_pages,staged_bytes=p.staged_bytes,largest_feature_wkb=p.largest_feature_wkb,oversize_features=p.oversize_features,missing_features=p.missing_features);
            }
            if self.page_phase.is_some(){
                tracing::warn!(target:"map_observability",message="tegola_page_query_fault",phase,cause,source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,page_rows=self.page_rows.unwrap_or(0),sqlstate=?sqlstate.map(|s|String::from_utf8_lossy(&s).into_owned()));
            }
            return Err(CacheFault{phase,cause,class,anchor:Some(anchor),encoded_bytes:self.bytes,expanded_bytes:self.expanded_bytes,sqlstate}.into());
        }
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
// Only abandon a private queued waiter before the producer starts. A
// live sibling has its own queue entry and acquires the same key lock; a
// publication already admitted retains its lease and completes atomically.
#[cfg(unix)]
async fn wait_for_live_caller<T,V>(sender:&mut tokio::sync::oneshot::Sender<T>,wait:impl std::future::Future<Output=Result<V>>)->Result<V>{
    tokio::select!{
        biased;
        _=sender.closed()=>bail!("Tegola cold cache waiter cancelled before producer admission"),
        result=wait=>result,
    }
}
#[cfg(all(unix,test))]
#[tokio::test]
async fn cancelled_private_waiter_releases_pending_admission(){
    let (mut tx,rx)=tokio::sync::oneshot::channel::<()>();
    drop(rx);
    let permit=Arc::new(tokio::sync::Semaphore::new(1));
    let attempt=wait_for_live_caller(&mut tx,async{Ok(permit.clone().acquire_owned().await?)}).await;
    assert!(attempt.is_err());
    assert_eq!(permit.available_permits(),1);
    let (mut tx,_rx)=tokio::sync::oneshot::channel::<()>();
    let acquired=wait_for_live_caller(&mut tx,async{Ok(permit.clone().acquire_owned().await?)}).await.unwrap();
    assert_eq!(permit.available_permits(),0);
    drop(acquired);
    assert_eq!(permit.available_permits(),1);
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
type FlightResult=std::result::Result<Arc<Publication>,CacheFault>;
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
        let mut bytes=serde_json::to_vec(&request)?;ensure!(bytes.len()<16*1024,"Tegola IPC request exceeds limit");bytes.push(b'\n');
        tokio::time::timeout(Duration::from_secs(35),async{
            let mut socket=tokio::net::UnixStream::connect(&self.socket).await?;
            socket.write_all(&bytes).await?;
            let buf=tokio::io::BufReader::new(socket);let mut limited=buf.take(16*1024+1);let mut line=Vec::new();
            limited.read_until(b'\n',&mut line).await?;
            ensure!(line.len()<=16*1024&&line.last()==Some(&b'\n'),"Tegola IPC response exceeds limit or incomplete");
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
        if self.group_layout{return self.acquire_groups_with(target,&self.all_groups(),cold_prepare).await;}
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
                    let _producer_lease=cold_prepare().await.map_err(|e|CacheFault::at(e,"producer_start",Some(anchor),None))?;
                    COLD_STARTED.fetch_add(1,Relaxed);
                    local.acquire_cold(target).await
                }.await.map(|tile|Arc::new(Publication{digest:hash(&tile.encoded.bytes),size:tile.encoded.bytes.len(),first:std::sync::Mutex::new(Some(tile))})).map_err(|e:anyhow::Error|CacheFault::from_error(&e,"cold_build",Some(anchor)));
                tx.send_replace(Some(result));
            });
        }
        let mut rx=flight.result.clone();
        let publication=loop{
            if let Some(result)=rx.borrow_and_update().clone(){break result.map_err(anyhow::Error::from)?;}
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
        let reply=self.rpc(serde_json::json!({"op":"prepare","z":target.z,"x":target.x,"y":target.y})).await.map_err(|e|CacheFault::at(e,"ipc_prepare",Some(anchor),None))?;
        reply.verify(&self.map,anchor,"producer_prepare")?;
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
        let committed=self.rpc(serde_json::json!({"op":"commit","token":token,"sha256":digest})).await.map_err(|e|CacheFault::at(e,"ipc_commit",Some(anchor),Some(bytes.len())))?;
        committed.verify(&self.map,anchor,"producer_commit")?;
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
        let cache=TegolaProjectCache{root:root.clone(),socket:root.join("never-contact.sock"),map:map.clone(),project:"fixture".into(),data_revision:"fixture".into(),cap:14,group_layout:false,decoded_layer_allowance:8388608,specs:Vec::new(),native_projections:BTreeMap::new(),measured_layers:BTreeSet::new(),compact_measured_layers:BTreeSet::new(),exact_point_layers:BTreeSet::new(),original_geometry_layers:BTreeMap::new(),original_page_groups:BTreeMap::new(),original_page_xyz_groups:BTreeSet::new(),member_contracts:BTreeMap::new(),visibility:BTreeMap::new()};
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
        let cache=TegolaProjectCache{root:root.clone(),socket:root.join("never-contact.sock"),map:"rms_0123456789abcdef01234567".into(),project:"fixture".into(),data_revision:"fixture".into(),cap:14,group_layout:false,decoded_layer_allowance:8388608,specs:Vec::new(),native_projections:BTreeMap::new(),measured_layers:BTreeSet::new(),compact_measured_layers:BTreeSet::new(),exact_point_layers:BTreeSet::new(),original_geometry_layers:BTreeMap::new(),original_page_groups:BTreeMap::new(),original_page_xyz_groups:BTreeSet::new(),member_contracts:BTreeMap::new(),visibility:BTreeMap::new()};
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
        for task in tasks{assert!(task.await.unwrap().contains("producer_start_failed"));}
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

#[cfg(test)]
mod fault_tests{
    use super::*;
    #[test]fn immutable_wire_profile_accepts_old_and_current_but_rejects_mixed_limits(){
        let old=serde_json::json!({"compressed_bytes":2097152,"expanded_bytes":8388608,"features":20000,"vertices_per_layer":250000,"command_varints":750000,"tags":500000,"decoded_layer_bytes":8388608,"decoded_project_bytes":33554432});
        assert_eq!(TegolaProjectCache::validate_limits(&old).unwrap(),8388608);
        let mut current=old.clone();
        current["compressed_bytes"]=serde_json::json!(mvt_decode::MAX_COMPRESSED_BYTES);
        assert!(TegolaProjectCache::validate_limits(&current).is_err());
        current["expanded_bytes"]=serde_json::json!(mvt_decode::MAX_EXPANDED_BYTES);
        current["features"]=serde_json::json!(mvt_decode::MAX_WIRE_FEATURES);
        current["command_varints"]=serde_json::json!(mvt_decode::MAX_WIRE_COMMANDS);
        current["tags"]=serde_json::json!(mvt_decode::MAX_WIRE_TAGS);
        assert_eq!(TegolaProjectCache::validate_limits(&current).unwrap(),8388608);
        current["decoded_layer_bytes"]=serde_json::json!(mvt_decode::MAX_EXPANDED_BYTES+1);
        assert!(TegolaProjectCache::validate_limits(&current).is_err());
    }
    #[test]fn safe_receipts_keep_budget_and_anchor_without_arbitrary_details(){
        let anchor=Tile::new(9,321,187).unwrap();
        let reply:Reply=serde_json::from_value(serde_json::json!({"ok":false,"error":"expanded_budget","bytes":12345,"expanded_bytes":8388609})).unwrap();
        let err=reply.verify("rms_0123456789abcdef01234567",anchor,"producer_prepare").unwrap_err();
        let f=CacheFault::from_error(&err,"server_source",None);
        assert_eq!((f.phase,f.cause,f.class,f.anchor,f.encoded_bytes,f.expanded_bytes),("producer_prepare","producer_expanded_bytes",CacheFaultClass::Budget,Some(anchor),Some(12345),Some(8388609)));
        let reply:Reply=serde_json::from_value(serde_json::json!({"ok":false,"error":"query_failed","sqlstate":"57014"})).unwrap();
        let f=CacheFault::from_error(&reply.verify("rms_0123456789abcdef01234567",anchor,"producer_prepare").unwrap_err(),"server_source",None);
        assert_eq!(f.sqlstate,Some(*b"57014"));
        let reply:Reply=serde_json::from_value(serde_json::json!({"ok":false,"error":"private-source=secret","sqlstate":"secret"})).unwrap();
        let err=reply.verify("rms_0123456789abcdef01234567",anchor,"producer_prepare").unwrap_err();
        let f=CacheFault::from_error(&err,"server_source",None);
        assert_eq!(f.cause,"producer_rejected");assert!(f.sqlstate.is_none());assert!(!err.to_string().contains("secret"));
    }
    #[test]fn safe_native_failures_distinguish_dictionary_and_geometry_without_raw_data(){
        for (msg,cause) in [("unused MVT project value could expose unselected data","native_unused_dictionary_value"),("degenerate MVT ring","native_degenerate_ring"),("invalid MVT string","native_invalid_string"),("MVT project geometry kind differs from manifest","native_geometry_type_mismatch"),("unexpected MVT project attribute","native_unselected_attribute")]{let e=anyhow::anyhow!(msg);assert_eq!(CacheFault::from_error(&e,"native_decode",None).cause,cause);}
        let e=anyhow::anyhow!("unknown private attribute content");let f=CacheFault::from_error(&e,"native_decode",None);
        assert_eq!(f.cause,"native_payload_rejected");assert!(!f.to_string().contains("private"));
    }
    #[test]fn actual_sparse_mvt_distinct_values_classified_before_native_allocation(){
        use geozero::mvt::{Tile as MvtTile,Message,tile};
        let anchor=Tile::new(14,5000,5000).unwrap();
        let count=60_001usize;
        assert!(count<mvt_decode::MAX_WIRE_FEATURES);
        let mut features=Vec::with_capacity(count);
        let mut values=Vec::with_capacity(2*count+1);
        values.push(tile::Value{bool_value:Some(true),..Default::default()});
        for i in 0..count {
            let name=values.len() as u32;
            values.push(tile::Value{string_value:Some(format!("point-{i}")),..Default::default()});
            let rank=values.len() as u32;
            values.push(tile::Value{int_value:Some(i as i64),..Default::default()});
            features.push(tile::Feature{id:None,tags:vec![0,0,1,name,2,rank],r#type:Some(1),geometry:vec![9,0,0]});
        }
        assert!(values.len()>mvt_decode::MAX_WIRE_FEATURES);
        let layer=tile::Layer{version:2,name:"points".into(),features,keys:vec!["active".into(),"name".into(),"rank".into()],values,extent:Some(4096)};
        let bytes=MvtTile{layers:vec![layer]}.encode_to_vec();
        let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"points".into(),fields:BTreeMap::from([("active".into(),"Boolean".into()),("name".into(),"String".into()),("rank".into(),"Number".into())]),filter:None},geometry_kind:MvtGeometryKind::Point};
        let error=mvt_decode::validate_project_bytes(anchor,&bytes,&[spec]).err().expect("over-limit dictionary must be refused");
        let fault=CacheFault::from_error(&error,"native_decode",Some(anchor));
        assert_eq!((fault.cause,fault.class,fault.anchor),("native_value_count",CacheFaultClass::Budget,Some(anchor)));
    }
    #[test]fn actual_excessive_mvt_features_classified_before_native_allocation(){
        use geozero::mvt::{Tile as MvtTile,Message,tile};
        let anchor=Tile::new(9,321,187).unwrap();
        let feature=tile::Feature{id:None,tags:vec![],r#type:Some(1),geometry:vec![9,0,0]};
        let layer=tile::Layer{version:2,name:"points".into(),features:vec![feature;mvt_decode::MAX_WIRE_FEATURES+1],keys:vec![],values:vec![],extent:Some(4096)};
        let bytes=MvtTile{layers:vec![layer]}.encode_to_vec();
        let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"points".into(),fields:BTreeMap::new(),filter:None},geometry_kind:MvtGeometryKind::Point};
        let err=mvt_decode::validate_project_bytes(anchor,&bytes,&[spec]).err().expect("must reject over wire feature cap");
        let fault=CacheFault::from_error(&err,"native_decode",Some(anchor));
        assert_eq!(fault.cause,"native_feature_count");assert_eq!(fault.class,CacheFaultClass::Budget);assert_eq!(fault.anchor,Some(anchor));
        println!("TEGOLA_FAULT_BUDGET_PASS source=9/321/187 count_over_wire_limit encoded_bytes={} cause={}",bytes.len(),fault.cause);
    }
}

#[cfg(test)]
mod public_fixture_decode_diagnosis{
 use super::*;
 #[test]
 fn public_mvt_fixture_decode_diagnosis()->Result<()>{
    let Ok(manifest)=std::env::var("RUSTMAP_DIAG_MANIFEST")else{return Ok(())};
    let raw=std::env::var("RUSTMAP_DIAG_RAW")?;
    let anchor_string=std::env::var("RUSTMAP_DIAG_ANCHOR")?;
    let nums=anchor_string.split('/').map(str::parse::<u32>).collect::<std::result::Result<Vec<_>,_>>()?;
    ensure!(nums.len()==3,"expected fixture XYZ");
    let anchor=Tile::new(u8::try_from(nums[0])?,nums[1],nums[2])?;
    let root=tempfile::tempdir()?;
    let cache=TegolaProjectCache::open(Path::new(&manifest),root.path(),&root.path().join("no-producer.sock"))?;
    let mut bytes=Vec::new();std::fs::File::open(raw)?.take(mvt_decode::MAX_COMPRESSED_BYTES as u64+1).read_to_end(&mut bytes)?;
    ensure!(bytes.len()<=mvt_decode::MAX_COMPRESSED_BYTES,"fixture encoded input too large");
    let groups=std::env::var("RUSTMAP_DIAG_GROUP").ok().map(|name|BTreeSet::from([name]));
    match cache.validate_native_for(anchor,&bytes,groups.as_ref()){
        Ok(tile)=>{println!("TEGOLA_PUBLIC_FIXTURE_NATIVE_OK estimated={} encoded={}",tile.decoded_budget_bytes(),bytes.len());}
        Err(error)=>{let fault=CacheFault::from_error(&error,"fixture_native",Some(anchor));
            // Never print arbitrary SQL/attribute/source data. This
            // reproducer reports only exact allowlisted static codes.
            println!("TEGOLA_PUBLIC_FIXTURE_NATIVE_REJECT phase={} cause={} class={:?} encoded={}",fault.phase,fault.cause,fault.class,bytes.len());
        }
    }
    Ok(())
 }
}

#[path="tegola_page_cache.rs"]
mod original_pages;
pub use original_pages::OriginalPageSelection;
