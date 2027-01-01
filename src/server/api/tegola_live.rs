//! Opt-in activation of one compiler-authorized, immutable Tegola project
//! generation. Ordinary PostGIS rendering never falls back to the old
//! vector path once this generation is selected. External rasters/archives
//! retain their existing source paths.
use super::*;
use anyhow::ensure;
use map_tile_render_gpu::{tegola_project_cache::{TegolaProjectCache,TegolaProjectTile,CacheFault,CacheFaultClass,OriginalPageSelection},mvt_decode::{shared_physical_anchor,MvtLayerSpec,parse_membership,MEMBER_FIELD}};
use serde::Deserialize;
use map_tile_render_gpu::sdk::{NativeOverlayProfile,mvt_native_split_overlay_profile,mvt_native_shared_base_style};
use serde_json::Value;
use super::live_projects::tegola_compile::{SourceZoomPolicy,source_zoom_policy,source_visibility_mask,project_source_visibility_mask,mask_source_fields,server_mask_paint_style,member_for_filter,coverage_contract,original_coverage_contract,scheduled_original_coverage_contract,SCHEDULED_ORIGINAL_HALO_PX,regular_geometry_coverage_supported,PointDomain,point_coverage_contract,managed_point_domain,covering_point_domain};
use std::{collections::{BTreeMap,BTreeSet,HashMap},path::{Path,PathBuf},io::Read,time::{Instant,Duration}};
use tokio::sync::OnceCell;

#[derive(Clone,Debug,Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct Active{
    format:String,project:String,map:String,style_revision:String,data_revision:String,
    #[serde(default)] offline_only:bool,
    #[serde(default)] preview_binding:Option<String>,
}
#[derive(Clone,Debug,Deserialize)]
#[serde(deny_unknown_fields)]
struct Leaf{
    source_layer:String,source_identity:String,filter_identity:String,
    #[serde(default)] member:Option<String>,
    #[serde(default)] overlay_profile:Option<NativeOverlayProfile>,
}
#[derive(Clone,Debug,Deserialize)]
#[serde(deny_unknown_fields)]
struct Bindings{
    format:String,project:String,map:String,style_revision:String,data_revision:String,
    leaves:BTreeMap<String,Leaf>,
    #[serde(default)] maplibre_unsupported:Vec<String>,
    #[serde(default)] native_unsupported:Vec<String>,
    #[serde(default)] native_fidelity_issues:Vec<Value>,
    #[serde(default)] preview_issues:BTreeMap<String,String>,
    #[serde(default)] retained_native_subset:bool,
}
pub(super) struct Runtime{
    active:Active,pointer:PathBuf,bindings_dir:PathBuf,cache:TegolaProjectCache,bindings:BTreeMap<usize,Leaf>,
    mask_profile:bool,maplibre_unsupported:bool,retained_native_subset:bool,native_fidelity_issues:Vec<Value>,omitted_layers:BTreeMap<usize,String>,zoom_policies:BTreeMap<usize,SourceZoomPolicy>,point_domains:BTreeMap<usize,PointDomain>,managed_layer:Option<usize>,external_source:Option<String>,decode_pool:VerifiedDecodePool,portable_preview:std::sync::OnceLock<PortablePreview>,
}
fn hex(bytes:&[u8])->String{bytes.iter().map(|b|format!("{b:02x}")).collect()}
fn safe(v:&str)->bool{!v.is_empty()&&v.len()<=128&&v.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-'|b'.'))&&v!="."&&v!=".."}
fn map_key(v:&str)->bool{v.strip_prefix("rms_").is_some_and(|s|s.len()==24&&s.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')))}
fn read_json<T:serde::de::DeserializeOwned>(path:&Path,max:usize)->Result<T>{
    let before=std::fs::symlink_metadata(path)?;ensure!(before.is_file()&&!before.file_type().is_symlink()&&before.len()>0&&before.len()<=max as u64,"invalid Tegola generation metadata");
    let mut bytes=Vec::new();std::fs::File::open(path)?.take(max as u64+1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64==before.len()&&std::fs::symlink_metadata(path)?.modified()?==before.modified()?,"Tegola generation metadata changed");
    Ok(serde_json::from_slice(&bytes)?)
}
fn local_child(root:&Path,parts:&[&str])->Result<PathBuf>{
    let mut p=root.to_owned();
    for part in parts{ensure!(safe(part),"invalid Tegola private path component");p.push(part);
        match std::fs::symlink_metadata(&p){Ok(m)=>ensure!(!m.file_type().is_symlink(),"Tegola private path must not be a symlink"),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>(),Err(e)=>return Err(e.into())}}
    Ok(p)
}
fn bind_runtime(app:&App,revision:Option<&str>)->Result<Option<Arc<Runtime>>>{bind_runtime_at(app,revision,false)}
fn bind_runtime_at(app:&App,revision:Option<&str>,preview:bool)->Result<Option<Arc<Runtime>>>{
    ensure!(!preview||!super::request_guard::public_viewer_enabled(),"private partial preview unavailable");
    let Some(project)=app.project_slug.as_deref() else{return Ok(None);};
    let Some(root)=std::env::var_os("MAP_TEGOLA_PROJECT_EXPORT_ROOT") else{return Ok(None);};
    ensure!(safe(project),"invalid Tegola project scope");
    let root=PathBuf::from(root).canonicalize()?;
    let pointer=local_child(&root,&[project,if preview{"preview.json"}else{"active.json"}])?;
    match std::fs::symlink_metadata(&pointer){Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(e.into()),Ok(_)=>()}
    let active:Active=read_json(&pointer,4096)?;
    ensure!(active.format=="rms-tegola-active-v1"&&active.project==project&&map_key(&active.map)&&safe(&active.data_revision)&&safe(&active.style_revision)&&revision==Some(active.style_revision.as_str()),"Tegola active generation or saved revision mismatch");
    let bindings_dir=local_child(&root,&[project,&active.map,"bindings"])?;
    ensure!(preview==active.preview_binding.is_some(),"Tegola pointer purpose differs");
    let file=if let Some(id)=&active.preview_binding{ensure!(id.len()==64&&id.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')),"invalid preview binding identity");format!("{id}.preview.json")}else{format!("{}.json",active.style_revision)};
    let bindings_path=local_child(&bindings_dir,&[&file])?;
    if let Some(id)=&active.preview_binding{
        let doc:Value=read_json(&bindings_path,256*1024)?;
        ensure!(super::live_projects::tegola_compile::digest(&doc)?==*id,"operator preview binding digest differs");
    }
    let b:Bindings=read_json(&bindings_path,256*1024)?;
    ensure!(b.format=="rms-tegola-bindings-v1"&&b.project==project&&b.map==active.map&&b.style_revision==active.style_revision&&b.data_revision==active.data_revision,"Tegola project binding mismatch");
    ensure!(preview||b.native_unsupported.is_empty()&&b.preview_issues.is_empty(),"complete Tegola binding contains unsupported layers");
    let omitted_ids=b.native_unsupported.iter().cloned().collect::<BTreeSet<_>>();
    ensure!(omitted_ids.len()==b.native_unsupported.len()&&omitted_ids==b.preview_issues.keys().cloned().collect::<BTreeSet<_>>(),"operator preview omission manifest differs");
    let mut omitted_layers=BTreeMap::new();
    for(id,reason) in &b.preview_issues{ensure!(super::diagnostics::valid_id(reason),"invalid preview issue code");let idx=*app.ids.get(id).context("unknown omitted layer")?;ensure!(!b.leaves.contains_key(id),"omitted layer remains bound");omitted_layers.insert(idx,reason.clone());}
    for l in &app.layers{
        ensure!(omitted_ids.contains(&l.cfg.id)||!l.cfg.style.spatial_mask.as_ref().is_some_and(|mask|mask.sources.iter().any(|src|omitted_ids.contains(&src.layer_id))),"operator preview mask dependency not omitted");
    }
    let manifest=local_child(&root,&[project,&active.map,"export.json"])?;
    let cache_root=PathBuf::from(std::env::var_os("MAP_TEGOLA_CACHE_ROOT").context("Tegola cache root required")?);
    let ipc_root=PathBuf::from(std::env::var_os("MAP_TEGOLA_IPC_ROOT").context("Tegola IPC root required")?).canonicalize()?;
    let socket=local_child(&ipc_root,&[&format!("{}.sock",active.map)])?;
    let cache=TegolaProjectCache::open(&manifest,&cache_root,&socket)?;
    ensure!(cache.map()==active.map&&cache.project()==active.project&&cache.data_revision()==active.data_revision,"Tegola manifest generation mismatch");
    let manifest_doc:Value=read_json(&manifest,256*1024)?;
    let encoded_groups=manifest_doc["source_manifest"]["layers"].as_array().context("missing Tegola manifest source groups")?;
    let mask_profile=manifest_doc["source_manifest"]["native_mask_profile"]=="zero_buffer_managed_v1";
    ensure!(!mask_profile||cache.group_shards_enabled(),"managed mask requires group cache");

    let mut bindings=BTreeMap::new();let mut zoom_policies=BTreeMap::new();let mut point_domains=BTreeMap::new();let mut managed_layer=None;let mut external_source:Option<String>=None;
    let mut groups=BTreeSet::new();let mut bound_members=BTreeSet::new();
    for (idx,l) in app.layers.iter().enumerate(){
        if l.dsn.is_none()||omitted_layers.contains_key(&idx){continue;}
        ensure!((l.catalog_leaf.is_some()||l.query.is_some())&&l.overlay.is_none(),"Tegola active source requires supported authorized catalog leaf");
        let leaf=b.leaves.get(&l.cfg.id).context("Tegola active generation missing vector leaf")?;
        let identity=app.source_identities[idx].context("missing authorized source identity")?;
        ensure!(leaf.source_identity==hex(&identity.source)&&leaf.filter_identity==hex(&identity.filter),"Tegola source authorization identity differs");
        let plain=server_mask_paint_style(app,idx,&l.cfg.style,mask_profile)?;
        let fields=cache.verify_native_style(&leaf.source_layer,&plain)?;
        ensure!(mask_source_fields(app,idx,mask_profile).iter().all(|f|fields.fields.contains_key(f)),"managed mask source field not selected");
        if let Some(contract)=cache.memberships(&leaf.source_layer){
            ensure!(source_cache::managed_regional_generation(l).is_some(),"managed source membership authorization changed");
            let expected=member_for_filter(l.catalog_leaf.as_ref().unwrap().filter.as_ref())?;
            ensure!(leaf.member.as_deref()==Some(expected.as_str())&&contract.contains_key(&expected),"Tegola logical membership differs from saved filter");
            bound_members.insert((leaf.source_layer.clone(),expected));
        }else{ensure!(leaf.member.is_none(),"unbound Tegola logical membership");}
        let spec=cache.specs().iter().find(|s|s.layer.name==leaf.source_layer).context("missing source specification")?;
        let encoded=encoded_groups.iter().find(|g|g["name"]==leaf.source_layer).context("missing source policy group")?;
        let policy:Option<SourceZoomPolicy>=encoded.get("source_zoom_policy").map(|p|serde_json::from_value(p.clone())).transpose()?;
        let original=cache.original_geometry_source(&leaf.source_layer);let effective_kind=original.unwrap_or(spec.geometry_kind);
        ensure!(source_zoom_policy(l,&l.cfg.style,effective_kind,cache.maxzoom())?==policy,"Tegola source zoom schedule differs");
        if let Some(mask)=cache.source_visibility(&leaf.source_layer,leaf.member.as_deref())?{
            let required=project_source_visibility_mask(app,idx,cache.maxzoom(),mask_profile);
            ensure!(mask&required==required,"Tegola saved source visibility differs; recompile source");
        }

        if original.is_some(){
            ensure!(cache.group_shards_enabled()&&source_cache::managed_regional_generation(l).as_deref()==Some(active.data_revision.as_str())&&leaf.overlay_profile.is_none()&&(if policy.is_some(){scheduled_original_coverage_contract(l,&plain,cache.maxzoom()).is_ok()}else{original_coverage_contract(l,&plain).is_ok()}),"complete geometry source/profile differs from authorized saved source");
        }else if cache.exact_point_source(&leaf.source_layer){
            let generation=source_cache::managed_regional_generation(l).context("exact Point source authorization changed")?;
            ensure!(generation==active.data_revision&&leaf.overlay_profile==Some(NativeOverlayProfile::ExactPoint),"exact Point source/profile not bound");
            let domain:Option<PointDomain>=encoded.get("native_point_domain").map(|v|serde_json::from_value(v.clone())).transpose()?;
            if let Some(domain)=domain.as_ref(){
                ensure!(managed_point_domain(&generation).as_ref()==Some(domain),"attested Point source domain changed");
            }
            ensure!(point_coverage_contract(l,&l.cfg.style,spec.geometry_kind,policy.is_some(),cache.maxzoom(),domain.as_ref())==Ok(NativeOverlayProfile::ExactPoint),"exact Point overlay profile differs from authorized source/style");
            if let Some(domain)=domain{point_domains.insert(idx,domain);}
        }else if let Some(profile)=leaf.overlay_profile{
            ensure!(coverage_contract(l,&l.cfg.style,spec.geometry_kind,cache.is_measured(&leaf.source_layer),policy.is_some(),cache.maxzoom(),true)==Ok(Some(profile)),"Tegola overlay profile differs from authorized measured source/style");
        }
        if let Some(policy)=policy{zoom_policies.insert(idx,policy);}
        // Activation includes hidden leaves. They can become visible without
        // regenerating a source layer; all raw data was explicitly authorized.
        groups.insert(leaf.source_layer.clone());bindings.insert(idx,leaf.clone());
        if source_cache::managed_regional_candidate(l){
            ensure!(source_cache::managed_regional_generation(l).as_deref()==Some(active.data_revision.as_str()),"Tegola managed source generation changed");
            managed_layer=Some(idx);
        }else{
            // A restarted operator can revoke a public-field policy. An old
            // immutable bundle must not continue exposing revoked columns.
            let policy=super::live_projects::tegola_compile::public_fields()?;
            let spec=cache.specs().iter().find(|s|s.layer.name==leaf.source_layer).context("Tegola source layer missing")?;
            ensure!(spec.layer.fields.is_empty()||policy.get(&format!("project/{project}/{}",l.cfg.id)).is_some_and(|a|spec.layer.fields.keys().all(|f|a.contains(f))),"Tegola external field policy changed");
            let source=if let Some(query)=&l.query{ensure!(query.verify_saved_revision()&&query.data_revision==active.data_revision,"saved query source revision changed");query.source_id()}else{l.catalog_leaf.as_ref().context("missing catalog binding")?.source_id()};
            ensure!(external_source.as_deref().is_none_or(|v|v==source),"Tegola external source scope changed");
            external_source=Some(source.to_owned());
        }
    }
    ensure!(!bindings.is_empty()&&bindings.len()==b.leaves.len(),"Tegola generation includes missing source data");
    let declared=cache.specs().iter().flat_map(|s|cache.memberships(&s.layer.name).into_iter().flat_map(|m|m.keys().map(|k|(s.layer.name.clone(),k.clone())))).collect::<BTreeSet<_>>();
    if b.retained_native_subset{
        ensure!(!preview&&managed_layer.is_some()&&external_source.is_none()&&bound_members.is_subset(&declared),"unverified retained native source subset");
    }else{
        ensure!(groups.len()==cache.specs().len(),"Tegola generation includes unbound source data");
        ensure!(declared==bound_members,"Tegola generation includes unbound logical memberships");
    }
    // Older subset revisions recorded a synthetic "project" incompatibility.
    // Ignore only that synthetic marker when no real saved layer owns the
    // same ID; all actual native-only incompatibilities remain authoritative.
    let maplibre_unsupported=preview||b.maplibre_unsupported.iter().any(|id|!(b.retained_native_subset&&id=="project"&&!app.ids.contains_key("project")));
    let rt=Arc::new(Runtime{active,pointer,bindings_dir,cache,bindings,mask_profile,maplibre_unsupported,retained_native_subset:b.retained_native_subset,native_fidelity_issues:b.native_fidelity_issues,omitted_layers,zoom_policies,point_domains,managed_layer,external_source,decode_pool:VerifiedDecodePool::default(),portable_preview:std::sync::OnceLock::new()});
    rt.verify(app)?;
    Ok(Some(rt))
}
/// Called only while a newly built project snapshot is uniquely owned.
pub(super) fn bind(app:&mut Shared,revision:Option<&str>){
    let Some(owned)=Arc::get_mut(app)else{return;};
    if owned.direct_sql||!owned.layers.iter().any(|layer|layer.dsn.is_some()){owned.tegola=None;owned.tegola_activation_error=false;return;}
    match bind_runtime(owned,revision){
        Ok(rt)=>{owned.tegola=rt;owned.tegola_activation_error=false;}
        Err(_)=>{owned.tegola=None;owned.tegola_activation_error=true;tracing::warn!(target:"map_tile_render_gpu::tegola","active Tegola generation unavailable; refusing old vector-source fallback");}
    }
}
pub(super) fn bind_preview(app:&mut Shared,revision:Option<&str>)->Result<()>{
    let owned=Arc::get_mut(app).context("shared preview snapshot")?;
    ensure!(!owned.direct_sql,"direct SQL mode does not admit a Tegola preview");
    owned.tegola=Some(bind_runtime_at(owned,revision,true)?.context("operator preview generation missing")?);
    owned.tegola_activation_error=false;
    Ok(())
}
pub(super) fn selected(app:&App)->bool{!app.direct_sql&&(app.tegola.is_some()||app.tegola_activation_error)}
pub(super) fn required(app:&App,layer:&Layer)->bool{!app.direct_sql&&(selected(app)||source_cache::requires_tegola(layer))}
pub(super) fn unavailable()->ApiError{ApiErrorData::typed(StatusCode::SERVICE_UNAVAILABLE,"Tegola project generation unavailable; rebuild or activate its saved revision","tegola_generation_unavailable",true).at("tegola_source",None)}
pub(super) fn active(app:&App)->ApiResult<&Arc<Runtime>>{app.tegola.as_ref().ok_or_else(unavailable)}
/// One safe mapping for PNG, split overlay, independent vector and PBF
/// requests. Preserve physical source identity and precise budget cause
/// without emitting SQL, credentials, source rows, filesystem paths or IPC
/// tokens. The user can distinguish a rejected immutable tile from busy work.
pub(super) fn source_error(app:&App,idx:Option<usize>,target:Tile,error:anyhow::Error)->ApiError{
    let fault=CacheFault::from_error(&error,"server_source",None);
    let anchor=fault.anchor.unwrap_or(target);
    let rt=app.tegola.as_ref();
    let map=rt.map_or("none",|r|r.map());
    let layer=idx.and_then(|i|app.layers.get(i)).map(|l|l.cfg.id.as_str());
    let sqlstate=fault.sqlstate.and_then(|v|String::from_utf8(v.to_vec()).ok());
    tracing::warn!(target:"map_observability",message="tegola_source_fault",request_id=observability::request_id(),
        map=map,layer=observability::safe_id(layer.unwrap_or("none")),phase=fault.phase,cause=fault.cause,
        class=?fault.class,target_z=target.z,target_x=target.x,target_y=target.y,
        source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,source_anchor_known=fault.anchor.is_some(),
        encoded_bytes=?fault.encoded_bytes,expanded_bytes=?fault.expanded_bytes,sqlstate=?sqlstate,
        compressed_limit=map_tile_render_gpu::mvt_decode::MAX_COMPRESSED_BYTES,expanded_limit=map_tile_render_gpu::mvt_decode::MAX_EXPANDED_BYTES);
    let (status,code,message,retryable)=match fault.class{
        CacheFaultClass::Budget=>(StatusCode::UNPROCESSABLE_ENTITY,"tegola_feature_budget","Tegola physical source tile exceeds the bounded native cache profile",false),
        CacheFaultClass::InvalidData=>(StatusCode::UNPROCESSABLE_ENTITY,"tegola_source_invalid","Tegola physical source tile failed strict validation; inspect source fault diagnostics",false),
        CacheFaultClass::Busy=>(StatusCode::SERVICE_UNAVAILABLE,"tegola_source_busy","Tegola source worker or queue is busy; retry",true),
        CacheFaultClass::Coverage if fault.cause=="metatile_multiple_keys"=>(StatusCode::UNPROCESSABLE_ENTITY,"tegola_metatile_multiple_keys","Expanded metatile spans multiple active physical source keys",false),
        CacheFaultClass::Coverage=>(StatusCode::UNPROCESSABLE_ENTITY,"tegola_coverage","Tegola physical source does not cover this style search",false),
        CacheFaultClass::Style=>(StatusCode::UNPROCESSABLE_ENTITY,"tegola_style","Tegola saved style or source profile changed; recompile",false),
        CacheFaultClass::Unavailable=>(StatusCode::SERVICE_UNAVAILABLE,"tegola_source_unavailable","Tegola cache/source generation unavailable; retry or rebuild the saved generation",true),
    };
    let mut detail=format!("{message}; {} / {}",fault.phase,fault.cause);
    if fault.anchor.is_some(){detail.push_str(&format!("; source {}/{}/{}",anchor.z,anchor.x,anchor.y));}
    if let Some(n)=fault.encoded_bytes{detail.push_str(&format!("; compressed {n} bytes"));}
    if let Some(n)=fault.expanded_bytes{detail.push_str(&format!("; expanded at least {n} bytes"));}
    if let Some(state)=sqlstate{detail.push_str(&format!("; SQLSTATE {state}"));}
    ApiErrorData::typed(status,&detail,code,retryable).at("tegola_source",layer)
}
/// A physical fault is recoverable only when it is a bounded, typed
/// source-local failure. Generation replacement, unknown protocol or shared
/// worker failure must still abort the tile instead of inventing omissions.
pub(in crate::server) fn recoverable_tegola_fault(fault:&CacheFault)->Option<map_tile_render_gpu::source_failure::SourceFailureKind>{
    use map_tile_render_gpu::source_failure::SourceFailureKind::*;
    if let Some(state)=fault.sqlstate{
        match &state{
            b"42P01"|b"42703"|b"3F000"=>return Some(MissingRelation),
            b"42501"=>return Some(TegolaPermissionDenied),
            b"57014"|b"55P03"=>return Some(QueryTimeout),
            _=>{}
        }
    }
    match fault.class{
        CacheFaultClass::Budget if !matches!(fault.cause,"request_anchor_count"|"request_membership_bytes"|"request_decoded_bytes")=>Some(FeatureBudget),
        CacheFaultClass::Coverage=>Some(TegolaCoverage),
        CacheFaultClass::Style=>Some(TegolaStyle),
        CacheFaultClass::InvalidData if fault.cause.starts_with("native_")||fault.cause.starts_with("membership_")||fault.cause.starts_with("measured_")||fault.cause.starts_with("exact_point_")||matches!(fault.cause,"source_visibility_invalid"|"cache_proof_mismatch"|"producer_cache_integrity"|"producer_query_data_or_config"|"producer_invalid_gzip"|"producer_group_frame_or_budget")=>Some(TegolaSourceInvalid),
        _=>None,
    }
}
pub(super) fn omission_failure(reason:&str)->map_tile_render_gpu::source_failure::SourceFailureKind{
    use map_tile_render_gpu::source_failure::SourceFailureKind::*;
    match reason{
        "catalog_relation_or_geometry_missing"|"tegola_query_relation_or_column_missing"=>MissingRelation,
        "catalog_metadata_timeout"|"tegola_query_preflight_timeout"=>QueryTimeout,
        "catalog_connection_unavailable"=>ConnectionUnavailable,
        "catalog_permission_denied"|"tegola_query_permission_denied"=>TegolaPermissionDenied,
        "projected_field_budget"=>FeatureBudget,
        "typed_catalog_predicate_unsupported"|"typed_catalog_predicate_or_measured_profile_unsupported"=>InvalidFilter,
        _=>TegolaStyle,
    }
}
pub(super) fn source_failure(app:&App,idx:usize,target:Tile,error:anyhow::Error,memo:Option<&RequestMemo>)->super::diagnostics::SourceRenderFailure{
    let fault=CacheFault::from_error(&error,"server_source",Some(target));
    let strict=source_error(app,Some(idx),target,error);
    let isolated=app.tegola.as_ref().is_some_and(|rt|rt.cache.group_shards_enabled()||rt.cache.specs().len()==1);
    let kind=if isolated&&memo.is_some_and(RequestMemo::recovery_enabled){recoverable_tegola_fault(&fault)}else{None};
    if let Some(kind)=kind{super::diagnostics::SourceRenderFailure::Recoverable{kind,source_idx:idx,strict}}
    else{super::diagnostics::SourceRenderFailure::Fatal(strict)}
}
/// A homogeneous simple solid polygon/line can neither emit shared point
/// marks nor labels. Only the exact composite halo generated by our own
/// renderer may be tightened; explicit caller extents and expanded viewports
/// retain their original coverage contract. Complex/full-feature styles stay
/// fail-closed until adequate encoded geometry/overlay coverage is available.
/// Complete original source geometry is independent of the encoded
/// marker's scale. Select the finest single source key covering the exact
/// requested bounds, including any native label collision neighborhood.
/// Complete line/polygon scenes cannot contribute point marks. With no
/// active text at this actual zoom, the shared overlay collector is empty.
/// Only the internally-generated composite search rectangle may be narrowed;
/// explicit caller bounding boxes and expanded viewports are unchanged.
pub(in crate::server) fn original_request_bbox(target:Tile,bbox:[f64;4],style:&Style)->[f64;4]{
    if !target.is_metatile()&&!style.label.as_ref().is_some_and(|label|label.active(target.z))
        &&bbox==super::source_cache::saved_composite_bbox(style,target){
        target.lonlat_bounds(style.query_padding_for_zoom(target.z))
    }else{bbox}
}
pub(in crate::server) fn original_source_anchor(target:Tile,cap:u8,bbox:[f64;4])->Result<Tile>{
    ensure!(bbox.iter().all(|v|v.is_finite())&&bbox[0]<=bbox[2]&&bbox[1]<=bbox[3],"invalid complete geometry search extent");
    let first=Tile::new(target.z,target.x,target.y)?;
    for z in (0..=target.z.min(cap)).rev(){
        let anchor=map_tile_render_gpu::mvt_decode::ancestor_tile(first,z)?;
        let coverage=anchor.lonlat_bounds(sources::MVT_BUFFER_PX);
        if bbox[0]>=coverage[0]&&bbox[1]>=coverage[1]&&bbox[2]<=coverage[2]&&bbox[3]<=coverage[3]{return Ok(anchor)}
    }
    anyhow::bail!("Tegola encoded parent does not cover this style search buffer")
}
/// Complete simplified originals use the actual source XYZ and fixed
/// scheduled halo. A parent would silently change its simplification rule.
pub(in crate::server) fn original_profile_anchor(target:Tile,cap:u8,bbox:[f64;4],scheduled:bool)->Result<Tile>{
 if !scheduled{return original_source_anchor(target,cap,bbox)}
 ensure!(!target.is_metatile()&&target.z<=cap,"scheduled original geometry requires actual XYZ");
 let coverage=target.lonlat_bounds(SCHEDULED_ORIGINAL_HALO_PX as f64);
 ensure!(bbox.iter().all(|v|v.is_finite())&&bbox[0]<=bbox[2]&&bbox[1]<=bbox[3]&&bbox[0]>=coverage[0]&&bbox[1]>=coverage[1]&&bbox[2]<=coverage[2]&&bbox[3]<=coverage[3],"Tegola encoded parent does not cover this style search buffer");
 Ok(target)
}
fn is_oblique_halo_fault(error:&anyhow::Error,target:Tile)->bool{
    let fault=CacheFault::from_error(error,"oblique_source",Some(target));
    fault.class==CacheFaultClass::Coverage&&fault.cause=="source_halo_not_covered"
}
fn source_coverage_bbox(target:Tile,bbox:[f64;4],style:&Style,kind:map_tile_render_gpu::mvt_decode::MvtGeometryKind,source_simplification:bool,circle_halo:Option<f64>)->[f64;4]{
    if !target.is_metatile()&&bbox==super::source_cache::saved_composite_bbox(style,target){
        if regular_geometry_coverage_supported(style,kind,target.z)||super::live_projects::tegola_compile::scheduled_geometry_only(style,kind,target.z,source_simplification){
            return target.lonlat_bounds(style.query_padding_for_zoom(target.z));
        }
        // Plain standard MVT Point sources can use the same one-hop shared
        // circle proof as the exact-point profile. The memo comes only from
        // the actual composite's full selected style set (including draft
        // overrides and collision buffer), never an arbitrary caller bbox.
        // Without that request-wide proof retain the conservative halo.
        if kind==map_tile_render_gpu::mvt_decode::MvtGeometryKind::Point
            &&style.spatial_mask.is_none()&&style.mvt_supported(target.z){
            if let Some(padding)=circle_halo.filter(|p|p.is_finite()&&*p<=map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING){
                if map_tile_render_gpu::shared_overlay::simple_circle_halo([style],target.z,0.).is_some_and(|minimum|padding>=minimum){
                    return target.lonlat_bounds(style.query_padding_for_zoom(target.z).max(padding));
                }
            }
        }
    }
    bbox
}
impl Runtime{
    pub(super) fn map(&self)->&str{&self.active.map}
    pub(super) fn preview_binding(&self)->Option<&str>{self.active.preview_binding.as_deref()}
    pub(super) fn style_revision(&self)->&str{&self.active.style_revision}
    pub(super) fn omitted_reason(&self,idx:usize)->Option<&str>{self.omitted_layers.get(&idx).map(String::as_str)}
    pub(super) fn split_overlay_enabled(&self)->bool{self.bindings.values().any(|v|v.overlay_profile.is_some())}
    pub(super) fn exact_point_overlay_enabled(&self)->bool{self.bindings.values().any(|v|v.overlay_profile==Some(NativeOverlayProfile::ExactPoint))}
    pub(super) fn oblique_complete_geometry(&self,idx:usize)->bool{self.bindings.get(&idx).is_some_and(|leaf|self.cache.original_geometry_source(&leaf.source_layer).is_some())}
    pub(super) fn verify(&self,app:&App)->Result<()>{
        ensure!(self.active.preview_binding.is_none()||!super::request_guard::public_viewer_enabled(),"private partial preview unavailable");
        let current:Active=read_json(&self.pointer,4096)?;
        ensure!(current==self.active,"Tegola generation replaced");
        if let Some(idx)=self.managed_layer{ensure!(source_cache::managed_regional_generation(&app.layers[idx]).as_deref()==Some(self.active.data_revision.as_str()),"Tegola managed data generation replaced");}
        if let Some(source)=&self.external_source{
            let raw=std::env::var("MAP_TEGOLA_EXTERNAL_REVISIONS_JSON").context("Tegola external data revision policy unavailable")?;
            ensure!(raw.len()<=16*1024,"Tegola external revision policy too large");
            let revisions:BTreeMap<String,String>=serde_json::from_str(&raw)?;
            ensure!(revisions.get(source)==Some(&self.active.data_revision),"Tegola external data revision replaced");
        }
        Ok(())
    }
    pub(super) fn verify_stamp(&self,app:&App)->Result<()> {self.verify(app)}
    pub(super) fn binding_name(&self,idx:usize)->Option<&str>{self.bindings.get(&idx).map(|v|v.source_layer.as_str())}
    pub(super) fn original_page_capable(&self,idx:usize)->bool{self.bindings.get(&idx).is_some_and(|v|self.cache.original_paged_source(&v.source_layer))}
    pub(super) fn any_original_page_capable(&self)->bool{self.bindings.values().any(|v|self.cache.original_paged_source(&v.source_layer))}
    pub(super) fn maxzoom(&self)->u8{self.cache.maxzoom()}
    fn verify_style(&self,app:&App,idx:usize,style:&Style)->Result<&MvtLayerSpec>{
        let name=self.binding_name(idx).context("Tegola active layer not bound")?;
        let plain=server_mask_paint_style(app,idx,style,self.mask_profile)?;
        if let Some(mask)=&style.spatial_mask{
            for src in &mask.sources{
                let source_idx=*app.ids.get(&src.layer_id).context("unknown mask source")?;
                let group=self.binding_name(source_idx).context("unbound mask source")?;
                let spec=self.cache.specs().iter().find(|s|s.layer.name==group).context("missing mask source specification")?;
                ensure!(self.cache.original_geometry_source(group).unwrap_or(spec.geometry_kind)==map_tile_render_gpu::mvt_decode::MvtGeometryKind::Polygon&&src.filter.as_ref().is_none_or(|f|spec.layer.fields.contains_key(&f.field)),"managed mask source uses unselected field or geometry");
            }
        }
        self.cache.verify_native_style(name,&plain)
    }
    fn public_groups(&self,app:&App,z:u8)->BTreeSet<String>{
        self.bindings.iter().filter(|(idx,leaf)|self.cache.original_geometry_source(&leaf.source_layer).is_none()&&source_visibility_mask(&app.layers[**idx],self.cache.maxzoom())&(1u32<<z)!=0).map(|(_,leaf)|leaf.source_layer.clone()).collect()
    }
    fn public_subset_profiles(&self,app:&App,groups:&BTreeSet<String>)->Result<BTreeMap<String,map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset>>{
        self.subset_profiles(app,groups,false)
    }
    fn archive_subset_profiles(&self,app:&App,groups:&BTreeSet<String>)->Result<BTreeMap<String,map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset>>{
        self.subset_profiles(app,groups,true)
    }
    fn subset_profiles(&self,app:&App,groups:&BTreeSet<String>,archive:bool)->Result<BTreeMap<String,map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset>>{
        use map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset;
        let policy=super::live_projects::tegola_compile::public_fields()?;
        let mut out=BTreeMap::<String,PublicMvtLayerSubset>::new();
        for (idx,leaf) in &self.bindings{
            if !groups.contains(&leaf.source_layer){continue;}
            ensure!(archive||self.cache.original_geometry_source(&leaf.source_layer).is_none(),"private geometry cannot be exposed in a browser subset");
            let spec=self.cache.specs().iter().find(|s|s.layer.name==leaf.source_layer).context("missing subset source specification")?;
            let entry=out.entry(leaf.source_layer.clone()).or_insert_with(||PublicMvtLayerSubset{
                fields:BTreeSet::new(),memberships:self.cache.memberships(&leaf.source_layer).map(|contract|(contract.keys().cloned().collect(),BTreeSet::new()))
            });
            match (&mut entry.memberships,&leaf.member){
                (Some((declared,selected)),Some(member))=>{ensure!(declared.contains(member),"unknown bound subset membership");selected.insert(member.clone());},
                (None,None)=>{},_=>anyhow::bail!("subset membership differs from verified binding"),
            }
            let l=&app.layers[*idx];
            // Browser paint only consumes categorical fill; an operator's
            // archive may need the *current* native style fields too (labels,
            // masks, etc.). Both are bounded by the authenticated projection.
            // Never disclose another deleted leaf's projected fields.
            if archive{
                let plain=server_mask_paint_style(app,*idx,&l.cfg.style,self.mask_profile)?;
                let r=map_tile_render_gpu::sdk::mvt_native_requirements(&plain)?;
                entry.fields.extend(r.direct.into_iter().chain(r.optional_direct).chain(r.managed_tags.into_iter().map(|k|format!("tags.{k}"))).chain(mask_source_fields(app,*idx,self.mask_profile)).filter(|f|spec.layer.fields.contains_key(f)&&!f.starts_with("__rms_")));
            }else if let Some(fill)=&l.cfg.style.feature_fill{if spec.layer.fields.contains_key(&fill.field){entry.fields.insert(fill.field.clone());}}
            if let Some(fields)=policy.get(&format!("project/{}/{}",self.active.project,l.cfg.id)){
                entry.fields.extend(fields.iter().filter(|f|spec.layer.fields.contains_key(*f)&&!f.starts_with("__rms_")).cloned());
            }
        }
        ensure!(out.len()==groups.len(),"unbound public source group selection");Ok(out)
    }
    fn filter_subset_tilejson(&self,app:&App,doc:&mut Value)->Result<()>{
        if !self.retained_native_subset{return Ok(())}
        let groups=self.bindings.values().filter(|leaf|self.cache.original_geometry_source(&leaf.source_layer).is_none()).map(|l|l.source_layer.clone()).collect::<BTreeSet<_>>();
        let profiles=self.public_subset_profiles(app,&groups)?;
        let layers=doc["vector_layers"].as_array_mut().context("missing subset TileJSON layers")?;
        layers.retain(|v|v["id"].as_str().is_some_and(|id|profiles.contains_key(id)));
        for layer in layers{
            let profile=&profiles[layer["id"].as_str().context("missing subset TileJSON layer id")?];
            layer["fields"].as_object_mut().context("missing subset TileJSON fields")?.retain(|key,_|if key==MEMBER_FIELD{profile.memberships.is_some()}else{profile.fields.contains(key)&&!key.starts_with("__rms_")});
        }Ok(())
    }
    async fn acquire(&self,app:&App,target:Tile)->Result<TegolaProjectTile>{
        self.acquire_selected(app,target,None).await
    }
    async fn acquire_selected(&self,app:&App,target:Tile,groups:Option<&BTreeSet<String>>)->Result<TegolaProjectTile>{
        let anchor=map_tile_render_gpu::mvt_decode::ancestor_tile(target,target.z.min(self.cache.maxzoom())).ok();
        self.acquire_inner(app,target,groups).await.map_err(|e|CacheFault::at(e,"cache_acquire",anchor,None))
    }
    async fn acquire_inner(&self,app:&App,target:Tile,groups:Option<&BTreeSet<String>>)->Result<TegolaProjectTile>{
        self.verify(app)?;
        if super::admission::is_prefetch()||self.active.offline_only{
            let ready=if let Some(groups)=groups{self.cache.read_ready_groups_async(target,groups).await?}else{self.cache.read_ready_async(target).await?};
            let tile=ready.context("offline/speculative Tegola parent is not ready")?;
            self.verify(app)?;return Ok(tile)
        }
        #[cfg(target_os="linux")]
        let tile=if std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()==Ok("1"){
            let project=self.active.project.clone();let map=self.active.map.clone();let cap=self.cache.maxzoom();
            let style_revision=self.active.style_revision.clone();let data_revision=self.active.data_revision.clone();
            let dsn=self.bindings.keys().find_map(|i|app.layers[*i].dsn.clone()).context("saved source unavailable")?;
            let preview=self.active.preview_binding.clone();
            let ensure=move||async move{
                super::live_projects::tegola_compile::manager::ensure_active_worker(&project,&map,cap,&dsn,&style_revision,&data_revision,preview.as_deref()).await
            };
            if let Some(groups)=groups{self.cache.acquire_groups_with(target,groups,ensure).await?}
            else{self.cache.acquire_with(target,ensure).await?}
        }else{if let Some(groups)=groups{self.cache.acquire_groups_with(target,groups,||async{Ok(())}).await?}else{self.cache.acquire(target).await?}};
        #[cfg(all(unix,not(target_os="linux")))]let tile=if let Some(groups)=groups{self.cache.acquire_groups_with(target,groups,||async{Ok(())}).await?}else{self.cache.acquire(target).await?};
        #[cfg(not(unix))]let tile=if let Some(groups)=groups{self.cache.read_ready_groups_async(target,groups).await?}else{self.cache.read_ready_async(target).await?}.context("Tegola producer IPC currently requires Unix; read ready cache only")?;
        self.verify(app)?;Ok(tile)
    }
    async fn prepare(&self,app:&App,target:Tile,members:&RequestMemo,groups:Option<&BTreeSet<String>>)->Result<Arc<PreparedParent>>{
        let acquire_start=Instant::now();
        let raw=self.acquire_selected(app,target,groups).await?;let anchor=raw.encoded().anchor;
        let acquire_ms=acquire_start.elapsed().as_secs_f64()*1000.;
        // Every request has already verified the published bytes and source
        // generation, including ready-only/offline paths. The digest is on
        // those exact bytes; no key based solely on tile address.
        use sha2::{Digest,Sha256};
        let digest:[u8;32]=Sha256::digest(&raw.encoded().bytes).into();
        let key=VerifiedDecodeKey{anchor,groups:groups.map(|v|v.iter().cloned().collect()).unwrap_or_default(),digest};
        let (slot,shared)=self.decode_pool.slot(key)?;
        self.prepare_parent(app,anchor,members,PreparedInput::Encoded(raw),slot,shared,acquire_ms).await
    }
    async fn prepare_parent(&self,app:&App,anchor:Tile,members:&RequestMemo,input:PreparedInput,slot:Arc<VerifiedDecodeSlot>,shared:bool,acquire_ms:f64)->Result<Arc<PreparedParent>>{
        let cache=self.cache.clone();let map=self.active.map.clone();
        let decode_start=Instant::now();
        let decoded=slot.get_or_try_init(||async move{
          tokio::task::spawn_blocking(move||->Result<Arc<VerifiedDecodedParent>>{
            let raw=match input{PreparedInput::Encoded(raw)=>raw.into_validated(&cache)?,PreparedInput::Paged(raw)=>raw};let decoded_bytes=raw.decoded_budget_bytes();let dense_decode_reservation=raw.decode_reservation();let mut result=BTreeMap::new();let mut index_bytes=0usize;
            for layer in raw.into_layers(){let name=layer.name().to_owned();let mut indices=BTreeMap::new();
                // Index each validated membership once per physical source;
                // subsequent native thematic paints clone only their rows.
                if let Some(allowed)=layer.membership_keys(){
                    for token in allowed{indices.insert(token.clone(),Vec::<usize>::new());}
                    let geojson::GeoJson::FeatureCollection(fc)=layer.json() else{anyhow::bail!("invalid managed membership source")};
                    for (i,f) in fc.features.iter().enumerate(){let props=f.properties.as_ref().context("missing managed membership")?;
                        for token in parse_membership(props.get(MEMBER_FIELD).context("missing managed membership")?,allowed)?{
                            index_bytes=index_bytes.saturating_add(std::mem::size_of::<usize>());ensure!(index_bytes<=8*1024*1024,"managed membership index budget exceeded");
                            indices.get_mut(token).context("unknown managed membership")?.push(i);
                        }
                    }
                }
                let (json,measures)=layer.into_native_parts();result.insert(name,VerifiedDecodedLayer{json:Arc::new(json),measures:measures.map(Arc::new),indices:Arc::new(indices.into_iter().map(|(k,v)|(k,Arc::new(v))).collect())});
            }
            Ok(Arc::new(VerifiedDecodedParent{layers:result,decoded_bytes,_dense_decode_reservation:dense_decode_reservation}))
          }).await?
        }).await?;
        if members.recovery_enabled(){
            use std::sync::atomic::Ordering;
            let bytes=decoded.decoded_bytes;
            members.partial_decoded_bytes.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(bytes).filter(|v|*v<=3*map_tile_render_gpu::mvt_decode::MAX_PROJECT_DECODED_BYTES)).map_err(|_|anyhow::anyhow!("Tegola partial preview decoded request budget exceeded"))?;
        }
        let decode_ms=decode_start.elapsed().as_secs_f64()*1000.;
        self.verify(app)?;
        tracing::debug!(target:"map_observability",message="tegola_verified_decode",request_id=observability::request_id(),source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,shared,acquire_ms,decode_ms);
        let layers=decoded.layers.iter().map(|(name,l)|(name.clone(),PreparedLayer{json:l.json.clone(),measures:l.measures.clone(),scene:OnceCell::new(),indices:l.indices.clone(),member_scenes:std::sync::Mutex::new(BTreeMap::new())})).collect();
        Ok(Arc::new(PreparedParent{map,anchor,layers,_verified_decode:slot,member_bytes:members.member_bytes.clone(),member_builds:members.member_builds.clone()}))
    }
    async fn prepare_paged(&self,app:&App,anchor:Tile,name:&str,selection:OriginalPageSelection,memo:&RequestMemo)->Result<Arc<PreparedParent>>{
        self.verify(app)?;
        let acquire_start=Instant::now();
        let raw=if super::admission::is_prefetch()||self.active.offline_only{
            self.cache.read_ready_paged_group_selection_async(anchor,name,selection.clone()).await?.context("offline/speculative Tegola paged parent is not ready")?
        }else{
            #[cfg(target_os="linux")]
            let raw=if std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()==Ok("1"){
                let project=self.active.project.clone();let map=self.active.map.clone();let cap=self.cache.maxzoom();
                let style_revision=self.active.style_revision.clone();let data_revision=self.active.data_revision.clone();
                let dsn=self.bindings.keys().find_map(|i|app.layers[*i].dsn.clone()).context("saved source unavailable")?;
                let preview=self.active.preview_binding.clone();
                self.cache.acquire_paged_group_selection(anchor,name,selection.clone(),move||async move{super::live_projects::tegola_compile::manager::ensure_active_worker(&project,&map,cap,&dsn,&style_revision,&data_revision,preview.as_deref()).await}).await?
            }else{self.cache.acquire_paged_group_selection(anchor,name,selection.clone(),||async{Ok(())}).await?};
            #[cfg(all(unix,not(target_os="linux")))]
            let raw=self.cache.acquire_paged_group_selection(anchor,name,selection.clone(),||async{Ok(())}).await?;
            #[cfg(not(unix))]
            let raw=self.cache.read_ready_paged_group_selection_async(anchor,name,selection.clone()).await?.context("Tegola paged producer requires Unix")?;
            raw
        };
        self.verify(app)?;
        // A paged result is a bbox-specific validated subset, never put it in the encoded digest pool.
        self.prepare_parent(app,anchor,memo,PreparedInput::Paged(raw),Arc::new(OnceCell::new()),false,acquire_start.elapsed().as_secs_f64()*1000.).await
    }
    async fn page_parent(&self,app:&App,anchor:Tile,name:&str,member:Option<&str>,bbox:[f64;4],memo:&RequestMemo)->Result<Arc<PreparedParent>>{
        let selection=if self.cache.original_paged_scheduled_source(name){OriginalPageSelection::all(bbox)}else{memo.page_selection(anchor,name,member,bbox)};
        let slot=memo.slot_paged(anchor,name,&selection)?;
        let result=slot.get_or_init(||async{
            self.prepare_paged(app,anchor,name,selection,memo).await.map_err(|e|CacheFault::from_error(&e,"native_page",Some(anchor)))
        }).await;
        result.as_ref().map(Arc::clone).map_err(|e|anyhow::Error::new(*e))
    }
    async fn paged_preferred(&self,anchor:Tile,target:Tile,name:&str,single_group:bool)->Result<bool>{
        if !self.cache.original_paged_source(name){return Ok(false)}
        if self.cache.has_ready_paged_parent_async(anchor,name).await?{return Ok(true)}
        if self.active.offline_only||super::admission::is_prefetch(){return Ok(false)}
        // Keep the existing dense lower-anchor policy. New adaptive direct
        // acquisition preserves the one-query ordinary batch for multiple
        // groups, and never tries to supersede its published representation.
        if anchor.z<14&&target.z>anchor.z{return Ok(true)}
        if single_group&&anchor.z>=12&&self.cache.original_adaptive_xyz_source(name){
            return Ok(!self.cache.has_ordinary_group_proof_async(anchor,name).await?)
        }
        Ok(false)
    }
    fn checked_source_anchor(&self,app:&App,idx:usize,target:Tile,bbox:[f64;4],style:&Style,circle_halo:Option<f64>)->Result<(&MvtLayerSpec,Tile)>{
        let spec=self.verify_style(app,idx,style)?;
        let wire_kind=self.cache.specs().iter().find(|s|s.layer.name==spec.name).context("missing source zoom specification")?.geometry_kind;
        let original=self.cache.original_geometry_source(&spec.name);let kind=original.unwrap_or(wire_kind);
        ensure!(source_zoom_policy(&app.layers[idx],style,kind,self.cache.maxzoom())?.as_ref()==self.zoom_policies.get(&idx),"Tegola source zoom schedule changed; recompile source");
        ensure!(!self.zoom_policies.contains_key(&idx)||target.z<=self.cache.maxzoom(),"Tegola source simplification requires actual XYZ");
        if original.is_some(){
            ensure!(self.cache.group_shards_enabled(),"complete geometry source policy differs");
            return Ok((spec,original_profile_anchor(target,self.cache.maxzoom(),original_request_bbox(target,bbox,style),self.zoom_policies.contains_key(&idx))?));
        }
        let anchor=shared_physical_anchor(target,self.cache.maxzoom())?;
        let coverage=anchor.lonlat_bounds(sources::MVT_BUFFER_PX);
        let plain=server_mask_paint_style(app,idx,style,self.mask_profile)?;
        let bbox=if style.spatial_mask.is_some()&&bbox==super::source_cache::saved_composite_bbox(style,target){source_coverage_bbox(target,super::source_cache::saved_composite_bbox(&plain,target),&plain,kind,self.zoom_policies.contains_key(&idx),None)}else{source_coverage_bbox(target,bbox,style,kind,self.zoom_policies.contains_key(&idx),circle_halo)};
        ensure!(bbox[0]>=coverage[0]&&bbox[1]>=coverage[1]&&bbox[2]<=coverage[2]&&bbox[3]<=coverage[3],"Tegola encoded parent does not cover this style search buffer");
        Ok((spec,anchor))
    }
    /// 3D projection has a larger geometric search than 2D MVT buffers.
    /// Only an online, immutable managed catalog may read its authorized
    /// SQL geometry for an actual source-anchor coverage failure. Never
    /// retry corrupt/missing/busy/stale cache data or an arbitrary query.
    pub(super) fn authorize_oblique_halo_sql(&self,app:&App,idx:usize,target:Tile,bbox:[f64;4],style:&Style,error:&anyhow::Error)->Result<bool>{
        if self.active.offline_only||super::request_guard::public_viewer_enabled()||super::admission::is_prefetch()||self.active.preview_binding.is_some()||target.is_metatile(){return Ok(false)}
        let layer=&app.layers[idx];
        if layer.query.is_some()||layer.catalog_leaf.is_none()||layer.overlay.is_some()||source_cache::managed_regional_generation(layer).as_deref()!=Some(self.active.data_revision.as_str()){return Ok(false)}
        if !is_oblique_halo_fault(error,target){return Ok(false)}
        self.verify(app)?;
        self.verify_style(app,idx,style)?;
        // Prove the fault occurs in pre-acquisition geometric coverage, not
        // a provider error that merely has a coverage-class diagnostic.
        Ok(self.checked_source_anchor(app,idx,target,bbox,style,None).is_err_and(|e|is_oblique_halo_fault(&e,target)))
    }
    /// Reject a multi-key or uncovered expanded request before any vector
    /// read/cold build. The metatile remains a single shared label/geometry
    /// render, never a stitch of independently clipped child images.
    pub(super) fn preflight_metatile(&self,app:&App,idx:usize,target:Tile,bbox:[f64;4],style:&Style)->ApiResult<()>{
        self.verify(app).map_err(|_|unavailable())?;
        self.checked_source_anchor(app,idx,target,bbox,style,None).map(|_|()).map_err(|error|{
            let reason=error.to_string();
            let (code,message)=if reason.contains("spans multiple active physical source keys"){
                ("tegola_metatile_multiple_keys","Expanded metatile spans multiple physical Tegola keys; exact shared geometry/label coverage is not yet available")
            }else if reason.contains("does not cover this style search buffer"){
                ("tegola_coverage","Tegola encoded coverage is insufficient for the full expanded style search; use a covered viewport")
            }else{("tegola_style","Tegola active style or source zoom schedule does not support this expanded viewport")};
            ApiErrorData::typed(StatusCode::UNPROCESSABLE_ENTITY,message,code,false).at("tegola_source",Some(&app.layers[idx].cfg.id))
        })
    }
    fn mask_anchor(&self,app:&App,idx:usize,target:Tile,src:&map_tile_render_gpu::spatial_mask::MaskSource)->Result<(&str,Tile)>{
        ensure!(self.mask_profile&&src.buffer_m==0.&&source_cache::managed_regional_generation(&app.layers[idx]).as_deref()==Some(self.active.data_revision.as_str())&&!self.zoom_policies.contains_key(&idx),"managed mask source profile differs");
        let name=self.binding_name(idx).context("unbound managed mask source")?;
        let spec=self.cache.specs().iter().find(|s|s.layer.name==name).context("missing managed mask source specification")?;
        let original=self.cache.original_geometry_source(name);
        ensure!(original.unwrap_or(spec.geometry_kind)==map_tile_render_gpu::mvt_decode::MvtGeometryKind::Polygon&&src.filter.as_ref().is_none_or(|f|spec.layer.fields.contains_key(&f.field)),"managed mask source uses unselected field or geometry");
        let needed=target.lonlat_bounds(src.padding(target.z));
        let anchor=if original.is_some(){original_profile_anchor(target,self.cache.maxzoom(),needed,self.zoom_policies.contains_key(&idx))?}else{shared_physical_anchor(target,self.cache.maxzoom())?};let available=anchor.lonlat_bounds(sources::MVT_BUFFER_PX);
        ensure!(needed[0]>=available[0]&&needed[1]>=available[1]&&needed[2]<=available[2]&&needed[3]<=available[3],"Tegola encoded parent does not cover this style search buffer");
        Ok((name,anchor))
    }
    pub(super) async fn mask_source(&self,app:&App,idx:usize,target:Tile,src:&map_tile_render_gpu::spatial_mask::MaskSource,memo:Option<&RequestMemo>)->Result<Arc<Scene>>{
        self.verify(app)?;
        let (name,anchor)=self.mask_anchor(app,idx,target,src)?;
        let scene=self.prepared_at(app,idx,name,anchor,target,target.lonlat_bounds(src.padding(target.z)),memo).await?.scene;
        self.verify(app)?;Ok(scene)
    }
    fn exact_point_anchor(&self,idx:usize,target:Tile,padding:f64)->Result<Option<Tile>>{
        if let Some(domain)=self.point_domains.get(&idx){covering_point_domain(target,self.cache.maxzoom(),sources::MVT_BUFFER_PX,padding,domain)}
        else{Ok(Some(map_tile_render_gpu::mvt_decode::covering_ancestor(target,self.cache.maxzoom(),sources::MVT_BUFFER_PX,padding)?))}
    }
    /// Group all actual selected source requests by their exact physical
    /// coverage anchor before fanout. Reuse the same helper as execution;
    /// unsupported/custom requests still fail at their ordinary typed stage.
    pub(super) fn plan_composite_groups<'a>(&self,app:&App,target:Tile,styles:impl IntoIterator<Item=(usize,&'a Style)>,memo:&RequestMemo){
        if !self.cache.group_shards_enabled(){return}
        let mut planned=HashMap::<Tile,BTreeSet<String>>::new();
        let mut pages=HashMap::<(Tile,String),OriginalPageSelection>::new();
        for (idx,style) in styles{
            if self.mask_profile{if let Some(mask)=&style.spatial_mask{
                for src in mask.sources.iter().filter(|v|v.active(target.z)){if let Some(source_idx)=app.ids.get(&src.layer_id){
                    if let Ok((name,anchor))=self.mask_anchor(app,*source_idx,target,src){
                        planned.entry(anchor).or_default().insert(name.to_owned());
                        if self.cache.original_paged_source(name){
                            let member=self.bindings.get(source_idx).and_then(|b|b.member.as_deref());let bbox=target.lonlat_bounds(src.padding(target.z));
                            pages.entry((anchor,name.to_owned())).and_modify(|p|p.include(member,bbox)).or_insert_with(||OriginalPageSelection::one(member,bbox));
                        }
                    }
                }}
            }}
            let Some(binding)=self.bindings.get(&idx)else{continue};
            let bbox=super::source_cache::saved_composite_bbox(style,target);
            let anchors:Result<Vec<Tile>>=if !target.is_metatile()&&binding.overlay_profile==Some(NativeOverlayProfile::ExactPoint){
                let padding=style.query_padding_for_zoom(target.z).max(memo.circle_halo().unwrap_or(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING));
                self.exact_point_anchor(idx,target,padding).map(|a|a.into_iter().collect())
            }else if !target.is_metatile()&&binding.overlay_profile==Some(NativeOverlayProfile::MeasuredTangent){
                split_anchors(target,self.cache.maxzoom(),style).map(|(base,label)|std::iter::once(base).chain(label).collect())
            }else{self.checked_source_anchor(app,idx,target,bbox,style,memo.circle_halo()).map(|(_,anchor)|vec![anchor])};
            if let Ok(anchors)=anchors{for anchor in anchors{
                // Do not batch a source masked out at this physical key; its
                // actual path returns an explicit coverage/recompile error.
                if self.cache.source_visibility(&binding.source_layer,binding.member.as_deref()).is_ok_and(|mask|mask.is_none_or(|m|m&(1u32<<anchor.z)!=0)){
                    planned.entry(anchor).or_default().insert(binding.source_layer.clone());
                    if self.cache.original_paged_source(&binding.source_layer){
                        let member=binding.member.as_deref();let needed=original_request_bbox(target,bbox,style);
                        pages.entry((anchor,binding.source_layer.clone())).and_modify(|p|p.include(member,needed)).or_insert_with(||OriginalPageSelection::one(member,needed));
                    }
                }
            }}
        }
        let _=memo.planned_groups.set(planned);let _=memo.planned_pages.set(pages);
    }
    async fn exact_point_at(&self,app:&App,idx:usize,target:Tile,style:&Style,padding:f64,memo:Option<&RequestMemo>)->Result<PreparedMember>{
        self.verify(app)?;
        let spec=self.verify_style(app,idx,style)?;
        let kind=self.cache.specs().iter().find(|s|s.layer.name==spec.name).context("missing exact Point specification")?.geometry_kind;
        ensure!(self.cache.exact_point_source(&spec.name)&&point_coverage_contract(&app.layers[idx],style,kind,self.zoom_policies.contains_key(&idx),self.cache.maxzoom(),self.point_domains.get(&idx))==Ok(NativeOverlayProfile::ExactPoint),"Tegola exact Point overlay profile changed");
        let anchor=self.exact_point_anchor(idx,target,padding)?;
        let result=if let Some(anchor)=anchor{self.prepared_at(app,idx,&spec.name,anchor,target,target.lonlat_bounds(padding),memo).await?}else{
            // Exact attested source extent proves no points in this entire
            // candidate neighborhood. Do not fetch an unrelated cache key.
            let json=Arc::new(geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:Vec::new(),foreign_members:None}));
            PreparedMember{scene:Arc::new(Scene::new((*json).clone())?),json}
        };
        self.verify(app)?;Ok(result)
    }
    pub(super) async fn source(&self,app:&App,idx:usize,target:Tile,bbox:[f64;4],style:&Style,memo:Option<&RequestMemo>)->Result<super::scene_cache::FetchedVector>{
        // Independent ordinary layer render: use the exact internally-derived
        // source padding only. Explicit caller bbox/expanded viewport keep
        // their original strict coverage contract.
        if !target.is_metatile()&&self.bindings.get(&idx).and_then(|b|b.overlay_profile)==Some(NativeOverlayProfile::ExactPoint){
            let padding=style.query_padding_for_zoom(target.z);
            if bbox==target.lonlat_bounds(padding){
                let prepared=self.exact_point_at(app,idx,target,style,padding,memo).await?;
                return Ok(super::scene_cache::FetchedVector::prepared(prepared.scene,prepared.json));
            }
        }
        let (spec,anchor)=self.checked_source_anchor(app,idx,target,bbox,style,memo.and_then(RequestMemo::circle_halo))?;
        let needed=if self.cache.original_geometry_source(&spec.name).is_some(){original_request_bbox(target,bbox,style)}else{bbox};
        let prepared=self.prepared_at(app,idx,&spec.name,anchor,target,needed,memo).await?;
        Ok(super::scene_cache::FetchedVector::prepared(prepared.scene,prepared.json))
    }
    /// Explicit composite-only split. A missing or invalid coverage key is a
    /// failure, never a request to revert to clipped geometry or direct SQL.
    pub(super) async fn split_scene(&self,app:&App,idx:usize,target:Tile,bbox:[f64;4],style:&Style,memo:Option<&RequestMemo>)->Result<Option<(Arc<Scene>,Option<Arc<Scene>>)>>{
        let Some(profile)=self.bindings.get(&idx).and_then(|b|b.overlay_profile)else{return Ok(None);};
        self.verify(app)?;
        let spec=self.verify_style(app,idx,style)?;
        let kind=self.cache.specs().iter().find(|s|s.layer.name==spec.name).context("missing split overlay source specification")?.geometry_kind;
        // Preserve the existing strict expanded source path and explicit
        // caller extents. Only ordinary internal composite viewport may split.
        if target.is_metatile()||bbox!=super::source_cache::saved_composite_bbox(style,target){return Ok(None);}
        if profile==NativeOverlayProfile::ExactPoint{
            let padding=style.query_padding_for_zoom(target.z).max(memo.and_then(RequestMemo::circle_halo).unwrap_or(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING));
            let scene=self.exact_point_at(app,idx,target,style,padding,memo).await?.scene;
            // Composite already clears point paint from the base pass. All
            // marker and label candidates use this exact restored point scene,
            // not a second high-detail source or approximate collision source.
            return Ok(Some((scene,None)))
        }
        ensure!(!self.zoom_policies.contains_key(&idx)&&mvt_native_split_overlay_profile(style,kind,self.cache.is_measured(&spec.name))==Some(profile),"Tegola split overlay style/profile changed");
        let (base_anchor,label_anchor)=split_anchors(target,self.cache.maxzoom(),style)?;
        let local=RequestMemo::default();let memo=Some(memo.unwrap_or(&local));
        let base=self.prepared_at(app,idx,&spec.name,base_anchor,target,target.lonlat_bounds(mvt_native_shared_base_style(style).query_padding_for_zoom(target.z)),memo).await?.scene;
        let overlay=match label_anchor{
            Some(anchor) if anchor!=base_anchor=>Some(self.prepared_at(app,idx,&spec.name,anchor,target,bbox,memo).await?.scene),
            _=>None,
        };
        self.verify(app)?;
        Ok(Some((base,overlay)))
    }
    async fn prepared_at(&self,app:&App,idx:usize,name:&str,anchor:Tile,target:Tile,bbox:[f64;4],memo:Option<&RequestMemo>)->Result<PreparedMember>{
        self.prepared_at_inner(app,idx,name,anchor,target,bbox,memo).await.map_err(|e|CacheFault::at(e,"native_scene",Some(anchor),None))
    }
    // A selected aggregate is a batching optimization, not a second cache.
    // Retry only independently verified physical shards on size admission.
    // Normal requests split only on precise admission or paged-ready faults.
    // Explicit operator recovery can isolate a typed local failure; the
    // strict source/export path never treats that failure as complete.
    async fn prepare_native_groups(&self,app:&App,anchor:Tile,target:Tile,name:&str,member:Option<&str>,bbox:[f64;4],memo:&RequestMemo)->Result<Arc<PreparedParent>>{
        let capable=self.cache.original_paged_source(name);
        let single_group=memo.groups_for(anchor,name).len()==1;
        let mut force_single=false;
        if capable&&(memo.page_fallback(anchor,name)?||self.paged_preferred(anchor,target,name,single_group).await?){
            match self.page_parent(app,anchor,name,member,bbox,memo).await{
                Ok(parent)=>return Ok(parent),
                Err(e) if page_fault(&e,anchor,"ordinary_group_parent_ready")=>force_single=true,
                Err(e)=>return Err(e)
            }
        }
        let mut planned=self.cache.group_shards_enabled().then(||if force_single{BTreeSet::from([name.to_owned()])}else{memo.groups_for(anchor,name)});
        if let Some(groups)=&mut planned{
            let mut selected=BTreeSet::new();
            for candidate in groups.iter(){if candidate==name||!(memo.page_fallback(anchor,candidate)?||self.paged_preferred(anchor,target,candidate,false).await?){selected.insert(candidate.clone());}}
            *groups=selected;
        }
        if planned.as_ref().is_some_and(|g|g.len()>1)&&!memo.batch_overflowed(anchor)?{
            let slot=memo.slot_groups(anchor,planned.as_ref())?;
            let result=slot.get_or_init(||async{
                self.prepare(app,anchor,memo,planned.as_ref()).await.map_err(|e|CacheFault::from_error(&e,"native_scene",Some(anchor)))
            }).await;
            match result{
                Ok(parent)=>return Ok(parent.clone()),
                Err(fault) if native_group_batch_fault(fault)||fault.cause=="original_page_parent_ready"||memo.recovery_enabled()&&recoverable_tegola_fault(fault).is_some()=>memo.mark_batch_overflow(anchor)?,
                Err(fault)=>return Err(anyhow::Error::new(*fault)),
            }
        }
        let single=planned.as_ref().map(|_|BTreeSet::from([name.to_owned()]));
        let slot=memo.slot_groups(anchor,single.as_ref())?;
        let result=slot.get_or_init(||async{
            self.prepare(app,anchor,memo,single.as_ref()).await.map_err(|e|CacheFault::from_error(&e,"native_scene",Some(anchor)))
        }).await;
        match result{
            Ok(parent)=>Ok(parent.clone()),
            Err(fault) if capable&&!force_single&&(native_group_batch_fault(fault)||matches!(fault.cause,"native_layer_bytes"|"native_vertex_count"|"original_page_parent_ready"))=>{
                memo.mark_page_fallback(anchor,name)?;
                self.page_parent(app,anchor,name,member,bbox,memo).await
            },
            Err(fault)=>Err(anyhow::Error::new(*fault)),
        }
    }
    async fn prepared_at_inner(&self,app:&App,idx:usize,name:&str,anchor:Tile,target:Tile,bbox:[f64;4],memo:Option<&RequestMemo>)->Result<PreparedMember>{
        if let Some(mask)=self.cache.source_visibility(name,self.bindings.get(&idx).and_then(|b|b.member.as_deref()))?{
            ensure!(mask&(1u32<<anchor.z)!=0,"Tegola physical source visibility excludes overlay anchor; recompile required");
        }
        let local=RequestMemo::default();let memo=memo.unwrap_or(&local);
        let member=self.bindings.get(&idx).and_then(|b|b.member.as_deref());
        let parent=self.prepare_native_groups(app,anchor,target,name,member,bbox,memo).await?;
        ensure!(parent.map==self.active.map&&parent.anchor==anchor,"Tegola request attempted to reuse another anchor");
        let layer=parent.layers.get(name).context("Tegola decoded source layer absent")?;
        if let Some(member)=self.bindings.get(&idx).and_then(|leaf|leaf.member.as_deref()){
            let indices=layer.indices.get(member).context("Tegola source membership index absent")?.clone();
            let slot={let mut slots=layer.member_scenes.lock().map_err(|_|anyhow::anyhow!("Tegola membership scene coordination unavailable"))?;slots.entry(member.to_owned()).or_insert_with(||Arc::new(OnceCell::new())).clone()};
            let prepared=slot.get_or_try_init(||{let json=layer.json.clone();let builds=parent.member_builds.clone();let budget=parent.member_bytes.clone();async move{
                let permit=builds.acquire_owned().await?;
                tokio::task::spawn_blocking(move||->Result<PreparedMember>{
                    let _permit=permit;let geojson::GeoJson::FeatureCollection(fc)=json.as_ref()else{anyhow::bail!("invalid membership collection")};
                    let mut features=Vec::with_capacity(indices.len());for i in indices.iter(){let mut f=fc.features.get(*i).context("invalid membership row index")?.clone();f.properties.as_mut().context("missing membership properties")?.remove(MEMBER_FIELD);features.push(f);}
                    let json=Arc::new(geojson::GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features,foreign_members:None}));
                    let scene=Arc::new(Scene::new((*json).clone())?);
                    // Request-local native scene memory only, never another
                    // persistent vector cache. Bound overlapping selections.
                    let bytes=scene.cache_allocation_upper_bound().saturating_add(serde_json::to_vec(json.as_ref())?.len().saturating_mul(3));
                    use std::sync::atomic::Ordering;
                    budget.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(bytes).filter(|v|*v<=128*1024*1024)).map_err(|_|anyhow::anyhow!("Tegola derived membership scene budget exceeded"))?;
                    Ok(PreparedMember{json,scene})
                }).await?
            }}).await?;
            return Ok(PreparedMember{scene:prepared.scene.clone(),json:prepared.json.clone()})
        }
        let scene=layer.scene.get_or_try_init(||{let json=layer.json.clone();let measures=layer.measures.clone();async move{
            tokio::task::spawn_blocking(move||match measures{Some(v)=>Scene::new_measured((*json).clone(),(*v).clone()).map(Arc::new),None=>Scene::new((*json).clone()).map(Arc::new)}).await?
        }}).await?.clone();
        Ok(PreparedMember{scene,json:layer.json.clone()})
    }
}
pub(in crate::server) fn native_group_batch_budget(error:&anyhow::Error,anchor:Tile)->bool{
 let fault=CacheFault::from_error(error,"native_group_batch",Some(anchor));
 native_group_batch_fault(&fault)
}
fn native_group_batch_fault(fault:&CacheFault)->bool{
 // A wire tile may fit the larger transport profile but still exhaust
 // the restored original geometry admission. Split the exact group batch,
 // then use its existing authorized pages if available; do not relax any
 // per-feature, decoded-memory or request bbox bound.
 fault.class==CacheFaultClass::Budget&&matches!(fault.cause,"producer_compressed_bytes"|"producer_group_compressed_budget"|"producer_expanded_bytes"|"encoded_bytes"|"native_expanded_bytes"|"native_aggregate_bytes"|"native_feature_count"|"native_tag_count"|"native_command_count"|"native_original_geometry_budget")
}
// Weak, request-owned coordination only. Once the final overlapping renderer
// drops its parent, there is no retained decoded payload or dense permit.
#[derive(Clone,Debug,Hash,PartialEq,Eq)]
struct VerifiedDecodeKey{anchor:Tile,groups:Vec<String>,digest:[u8;32]}
struct VerifiedDecodedLayer{json:Arc<geojson::GeoJson>,measures:Option<Arc<Vec<map_tile_render_gpu::mvt_decode::NativeLineMeasure>>>,indices:Arc<BTreeMap<String,Arc<Vec<usize>>>>}
struct VerifiedDecodedParent{layers:BTreeMap<String,VerifiedDecodedLayer>,decoded_bytes:usize,_dense_decode_reservation:Option<Arc<map_tile_render_gpu::mvt_decode::ProjectDecodeReservation>>}
type VerifiedDecodeSlot=OnceCell<Arc<VerifiedDecodedParent>>;
#[derive(Default)]
struct VerifiedDecodePool{slots:std::sync::Mutex<HashMap<VerifiedDecodeKey,std::sync::Weak<VerifiedDecodeSlot>>>}
impl VerifiedDecodePool{
    fn slot(&self,key:VerifiedDecodeKey)->Result<(Arc<VerifiedDecodeSlot>,bool)>{
        let mut slots=self.slots.lock().map_err(|_|anyhow::anyhow!("Tegola verified decode coordination unavailable"))?;
        slots.retain(|_,v|v.strong_count()>0);
        if let Some(slot)=slots.get(&key).and_then(|v|v.upgrade()){return Ok((slot,true));}
        let slot=Arc::new(OnceCell::new());
        // Saturation never increases the active request limit or blocks an
        // unrelated source. It falls back to existing request-local decode.
        if slots.len()<32{slots.insert(key,Arc::downgrade(&slot));}
        Ok((slot,false))
    }
}
fn page_fault(error:&anyhow::Error,anchor:Tile,cause:&str)->bool{CacheFault::from_error(error,"native_page",Some(anchor)).cause==cause}
pub(in crate::server) fn native_single_page_budget(error:&anyhow::Error,anchor:Tile)->bool{
 native_group_batch_budget(error,anchor)||matches!(CacheFault::from_error(error,"native_page",Some(anchor)).cause,"native_layer_bytes"|"native_vertex_count")
}
enum PreparedInput{Encoded(TegolaProjectTile),Paged(map_tile_render_gpu::mvt_decode::ValidatedMvtTile)}
struct PreparedMember{json:Arc<geojson::GeoJson>,scene:Arc<Scene>}
struct PreparedLayer{json:Arc<geojson::GeoJson>,measures:Option<Arc<Vec<map_tile_render_gpu::mvt_decode::NativeLineMeasure>>>,scene:OnceCell<Arc<Scene>>,indices:Arc<BTreeMap<String,Arc<Vec<usize>>>>,member_scenes:std::sync::Mutex<BTreeMap<String,Arc<OnceCell<PreparedMember>>>>}
struct PreparedParent{map:String,anchor:Tile,layers:BTreeMap<String,PreparedLayer>,_verified_decode:Arc<OnceCell<Arc<VerifiedDecodedParent>>>,member_bytes:Arc<std::sync::atomic::AtomicUsize>,member_builds:Arc<tokio::sync::Semaphore>}
/// Per-composite shared parent decode/index; not a second disk cache. Dropping
/// the request drops the source scene once no renderer retains it.
pub(super) struct RequestMemo{
    circle_halo:std::sync::OnceLock<f64>,
    planned_groups:std::sync::OnceLock<HashMap<Tile,BTreeSet<String>>>,
    planned_pages:std::sync::OnceLock<HashMap<(Tile,String),OriginalPageSelection>>,
    batch_overflow:std::sync::Mutex<std::collections::HashSet<Tile>>,
    paged_fallbacks:std::sync::Mutex<std::collections::HashSet<(Tile,String)>>,
    parents:std::sync::Mutex<std::collections::HashMap<(Tile,Vec<String>,Option<Vec<(String,[u64;4])>>),Arc<OnceCell<std::result::Result<Arc<PreparedParent>,CacheFault>>>>>,
    recovery:std::sync::atomic::AtomicBool,partial_decoded_bytes:Arc<std::sync::atomic::AtomicUsize>,
    member_bytes:Arc<std::sync::atomic::AtomicUsize>,member_builds:Arc<tokio::sync::Semaphore>,
}
impl Default for RequestMemo{
    fn default()->Self{Self{circle_halo:Default::default(),planned_groups:Default::default(),planned_pages:Default::default(),batch_overflow:Default::default(),paged_fallbacks:Default::default(),parents:Default::default(),recovery:Default::default(),partial_decoded_bytes:Default::default(),member_bytes:Arc::new(std::sync::atomic::AtomicUsize::new(0)),member_builds:Arc::new(tokio::sync::Semaphore::new(2))}}
}
impl RequestMemo{
    pub(super) fn enable_recovery(&self){self.recovery.store(true,std::sync::atomic::Ordering::Release);}
    pub(super) fn recovery_enabled(&self)->bool{self.recovery.load(std::sync::atomic::Ordering::Acquire)}
    pub(super) fn set_circle_halo(&self,padding:f64){let _=self.circle_halo.set(padding);}
    fn circle_halo(&self)->Option<f64>{self.circle_halo.get().copied()}
    fn batch_overflowed(&self,anchor:Tile)->Result<bool>{Ok(self.batch_overflow.lock().map_err(|_|anyhow::anyhow!("Tegola request batch coordination unavailable"))?.contains(&anchor))}
    fn mark_batch_overflow(&self,anchor:Tile)->Result<()>{self.batch_overflow.lock().map_err(|_|anyhow::anyhow!("Tegola request batch coordination unavailable"))?.insert(anchor);Ok(())}
    fn page_fallback(&self,anchor:Tile,name:&str)->Result<bool>{Ok(self.paged_fallbacks.lock().map_err(|_|anyhow::anyhow!("Tegola page coordination unavailable"))?.contains(&(anchor,name.to_owned())))}
    fn mark_page_fallback(&self,anchor:Tile,name:&str)->Result<()>{self.paged_fallbacks.lock().map_err(|_|anyhow::anyhow!("Tegola page coordination unavailable"))?.insert((anchor,name.to_owned()));Ok(())}
    fn groups_for(&self,anchor:Tile,name:&str)->BTreeSet<String>{
        self.planned_groups.get().and_then(|v|v.get(&anchor)).filter(|g|g.contains(name)).cloned().unwrap_or_else(||BTreeSet::from([name.to_owned()]))
    }
    fn slot(&self,anchor:Tile)->Result<Arc<OnceCell<std::result::Result<Arc<PreparedParent>,CacheFault>>>>{self.slot_groups(anchor,None)}
    fn slot_groups(&self,anchor:Tile,groups:Option<&BTreeSet<String>>)->Result<Arc<OnceCell<std::result::Result<Arc<PreparedParent>,CacheFault>>>>{
        self.slot_key(anchor,groups.map(|v|v.iter().cloned().collect()).unwrap_or_default(),None)
    }
    fn page_selection(&self,anchor:Tile,name:&str,member:Option<&str>,bbox:[f64;4])->OriginalPageSelection{
        self.planned_pages.get().and_then(|m|m.get(&(anchor,name.to_owned()))).filter(|p|p.covers(member,bbox)).cloned().unwrap_or_else(||OriginalPageSelection::one(member,bbox))
    }
    fn slot_paged(&self,anchor:Tile,name:&str,selection:&OriginalPageSelection)->Result<Arc<OnceCell<std::result::Result<Arc<PreparedParent>,CacheFault>>>>{self.slot_key(anchor,vec![name.to_owned()],Some(selection.identity()))}
    fn slot_key(&self,anchor:Tile,groups:Vec<String>,bbox:Option<Vec<(String,[u64;4])>>)->Result<Arc<OnceCell<std::result::Result<Arc<PreparedParent>,CacheFault>>>>{
        let mut parents=self.parents.lock().map_err(|_|anyhow::anyhow!("Tegola request anchor coordination unavailable"))?;
        let key=(anchor,groups,bbox);
        if let Some(p)=parents.get(&key){return Ok(p.clone());}
        // One detailed geometry key, plus at most two overlay halo tiers.
        // Each parent already has independent strict decode and scene budgets.
        let existing_anchor=parents.keys().any(|(tile,_,_)|*tile==anchor);
        let anchors=parents.keys().map(|(tile,_,_)|*tile).collect::<std::collections::HashSet<_>>();
        ensure!((existing_anchor||anchors.len()<3)&&parents.len()<3+3*map_tile_render_gpu::tegola_project_cache::MAX_PROJECT_GROUPS,"Tegola request physical anchor budget exceeded");
        let p=Arc::new(OnceCell::new());parents.insert(key,p.clone());Ok(p)
    }
}
fn split_anchors(target:Tile,cap:u8,style:&Style)->Result<(Tile,Option<Tile>)>{
    ensure!(!target.is_metatile(),"Tegola split requires ordinary XYZ");
    let base=shared_physical_anchor(target,cap)?;
    let needed=target.lonlat_bounds(mvt_native_shared_base_style(style).query_padding_for_zoom(target.z));
    let coverage=base.lonlat_bounds(sources::MVT_BUFFER_PX);
    ensure!(needed[0]>=coverage[0]&&needed[1]>=coverage[1]&&needed[2]<=coverage[2]&&needed[3]<=coverage[3],"Tegola encoded parent does not cover this style search buffer");
    let label=if style.label.as_ref().is_some_and(|l|l.active(target.z)){
        Some(map_tile_render_gpu::mvt_decode::covering_ancestor(target,cap,sources::MVT_BUFFER_PX,style.query_padding_for_zoom(target.z).max(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING))?)
    }else{None};
    Ok((base,label))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TileQuery{map:String,rev:String,#[serde(default)] preview:bool}
fn verify_query(rt:&Runtime,q:&TileQuery)->ApiResult<()>{
    if q.map!=rt.active.map||q.rev!=rt.active.style_revision{return Err(ApiErrorData::typed(StatusCode::CONFLICT,"Tegola browser generation changed; refresh saved project style","tegola_revision_changed",false));}
    Ok(())
}
fn viewer_allowed(rt:&Runtime)->ApiResult<()>{
    if rt.maplibre_unsupported{return Err(bad("saved project contains paint unsupported by the Tegola MapLibre profile"));}
    if super::request_guard::public_viewer_enabled()&&rt.cache.specs().iter().any(|s|!s.layer.fields.is_empty()){
        return Err(ApiError(StatusCode::FORBIDDEN,"public vector viewer does not expose projected source attributes".into()));
    }Ok(())
}
// Operator-only best-effort browser view: reuse the existing verified
// generation, immutable membership contract and portable archive encoder.
// No second persistent cache and no new SQL route are introduced.
struct PortablePreview {
 layers:Vec<Value>,issues:Vec<Value>,
 profiles:BTreeMap<String,map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset>,
}
fn preview_allowed(rt:&Runtime)->ApiResult<()>{
 if super::request_guard::public_viewer_enabled()||rt.active.preview_binding.is_some(){
  return Err(ApiError(StatusCode::FORBIDDEN,"approximate vector preview requires an authorized saved project".into()));
 }
 Ok(())
}
fn preview_plan<'a>(app:&App,rt:&'a Runtime)->Result<&'a PortablePreview>{
 use map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset;
 if let Some(plan)=rt.portable_preview.get(){return Ok(plan)}
 let bound=rt.bindings.values().map(|leaf|leaf.source_layer.clone()).collect::<BTreeSet<_>>();
 let groups=rt.cache.specs().iter().filter(|s|{
  let name=&s.layer.name;
  let original=rt.cache.original_geometry_source(name).is_some();
  bound.contains(name)&&(!original||rt.cache.group_shards_enabled()&&super::native_mvt::available())&&
   archive_membership_authorized(rt.cache.memberships(name).map(|m|m.keys().map(String::as_str).collect()),
    rt.bindings.values().filter(|l|l.source_layer==*name).map(|l|l.member.as_deref()).collect(),
    rt.retained_native_subset&&!original)
 }).map(|s|s.layer.name.clone()).collect::<BTreeSet<_>>();
 let authorized=rt.archive_subset_profiles(app,&groups)?;
 let mut layers=vec![serde_json::json!({"id":"background","type":"background","paint":{"background-color":"#f5f2e7"}})];
 let mut issues=Vec::new();
 let mut profiles=BTreeMap::<String,PublicMvtLayerSubset>::new();
 for (idx,l) in app.layers.iter().enumerate(){
  if !l.cfg.visible{continue;}
  let issue=|reason:&str|serde_json::json!({"id":l.cfg.id,"title":l.cfg.title,"reason":reason});
  let Some(leaf)=rt.bindings.get(&idx).filter(|leaf|groups.contains(&leaf.source_layer))else{issues.push(issue("source_not_portable"));continue};
  let spec=rt.cache.specs().iter().find(|s|s.layer.name==leaf.source_layer).context("missing preview source")?;
  let kind=rt.cache.original_geometry_source(&leaf.source_layer).unwrap_or(spec.geometry_kind);
  let profile=&authorized[&leaf.source_layer];
  let (paint,notes)=super::live_projects::tegola_compile::maplibre_style::preview_paint(l,&leaf.source_layer,kind,leaf.member.as_deref(),&profile.fields);
  issues.extend(notes.into_iter().map(issue));
  if paint.is_empty(){continue;}
  if rt.cache.original_geometry_source(&leaf.source_layer).is_some(){issues.push(issue("native_geometry_quantized"));}
  layers.extend(paint);
  let entry=profiles.entry(leaf.source_layer.clone()).or_insert_with(||PublicMvtLayerSubset{fields:BTreeSet::new(),memberships:profile.memberships.as_ref().map(|(declared,_)|(declared.clone(),BTreeSet::new()))});
  // Only portable paint properties, never raw native geometry, private
  // transports or the fields of omitted/removed leaves.
  let s=&l.cfg.style;
  for field in s.feature_fill.as_ref().map(|f|&f.field).into_iter().chain(s.feature_zoom.as_ref().map(|f|&f.field)).chain(s.label.as_ref().map(|f|&f.field)){
   if profile.fields.contains(field){entry.fields.insert(field.clone());}
  }
  if let (Some((_,selected)),Some(member))=(&mut entry.memberships,&leaf.member){selected.insert(member.clone());}
 }
 let _=rt.portable_preview.set(PortablePreview{layers,issues,profiles});
 Ok(rt.portable_preview.get().expect("preview plan initialized"))
}
fn preview_document(app:&Shared,rt:&Runtime,headers:&axum::http::HeaderMap,style:bool)->ApiResult<Response>{
 preview_allowed(rt)?;
 rt.verify(app).map_err(|_|unavailable())?;
 let plan=preview_plan(app,rt).map_err(|_|unavailable())?;
 let origin=discovery::origin(headers)?;
 let url=format!("{origin}/api/projects/{}/tegola/tiles/{{z}}/{{x}}/{{y}}.pbf?map={}&rev={}&preview=true",rt.active.project,rt.active.map,rt.active.style_revision);
 let cap=rt.maxzoom();
 let vector_layers=rt.cache.specs().iter().filter_map(|s|{
  let profile=plan.profiles.get(&s.layer.name)?;
  let fields=s.layer.fields.iter().filter(|(k,_)|if k.as_str()==MEMBER_FIELD{profile.memberships.is_some()}else{profile.fields.contains(*k)}).collect::<BTreeMap<_,_>>();
  Some(serde_json::json!({"id":s.layer.name,"fields":fields,"minzoom":0,"maxzoom":cap}))
 }).collect::<Vec<_>>();
 let tilejson=serde_json::json!({"tilejson":"3.0.0","scheme":"xyz","tiles":[url],"tileSize":256,"minzoom":0,"maxzoom":cap,"vector_layers":vector_layers});
 let doc=if style{
  let encoded=serde_json::to_vec(&tilejson).map_err(|_|bad("Tegola TileJSON encoding unavailable"))?;
  let mut data=String::from("data:application/json,");
  for b in encoded{if b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'|b'~'){data.push(b as char)}else{use std::fmt::Write;write!(&mut data,"%{b:02X}").map_err(|_|bad("Tegola TileJSON encoding unavailable"))?;}}
  serde_json::json!({"version":8,"name":"RustMap Studio · PBF preview","metadata":{"rustmap:profile":"portable MVT preview","rustmap:xyz-tile-size":256,"rustmap:camera-offset":-1,"rustmap:physical-maxzoom":cap,"rustmap:maplibre-style-compatible":false,"rustmap:limitations":plan.issues},"sources":{"map-data":{"type":"vector","url":data}},"layers":plan.layers})
 }else{tilejson};
 rt.verify(app).map_err(|_|unavailable())?;
 Ok(([(header::CACHE_CONTROL,"no-store")],Json(doc)).into_response())
}
/// Operator-only portable export of the same verified source bytes as the
/// MapLibre producer. Exact coordinate and measure scalar transports are
/// removed. Original geometry can be clipped and encoded explicitly using
/// the existing native MVT encoder; never emit synthetic WKB packet points.
fn archive_membership_authorized<'a>(declared:Option<BTreeSet<&'a str>>,current:Vec<Option<&'a str>>,retained_standard_subset:bool)->bool{
    if current.is_empty(){return false}
    match declared{
        Some(declared)=>{
            if !current.iter().all(Option::is_some){return false}
            let current=current.into_iter().flatten().collect::<BTreeSet<_>>();
            if retained_standard_subset{current.is_subset(&declared)}else{current==declared}
        },
        None=>current.iter().all(Option::is_none),
    }
}
#[cfg(test)]
#[test]
fn archive_memberships_must_match_or_be_a_verified_standard_subset(){
    let declared=||Some(BTreeSet::from(["old","retained"]));
    assert!(archive_membership_authorized(declared(),vec![Some("old"),Some("retained"),Some("retained")],false));
    assert!(!archive_membership_authorized(declared(),vec![Some("retained")],false));
    assert!(archive_membership_authorized(declared(),vec![Some("retained")],true));
    assert!(!archive_membership_authorized(declared(),vec![Some("retained"),Some("old"),Some("new")],true));
    assert!(!archive_membership_authorized(declared(),vec![Some("retained"),None],true));
    assert!(!archive_membership_authorized(declared(),vec![],true));
    assert!(!archive_membership_authorized(None,vec![],false));
    assert!(archive_membership_authorized(None,vec![None,None],false));
    assert!(!archive_membership_authorized(None,vec![Some("retained")],true));
}
pub(super) fn mbtiles_profile(app:&App,revision:&str,lo:u8,hi:u8,allow_subset:bool)->Result<(Value,BTreeSet<String>)>{
    ensure!(!super::request_guard::public_viewer_enabled()&&super::mvt::enabled(),"vector export disabled");
    let rt=app.tegola.as_ref().context("activate a Tegola generation first")?;
    ensure!(rt.active.preview_binding.is_none()&&rt.active.style_revision==revision&&lo<=hi&&hi<=rt.maxzoom(),"saved Tegola generation or physical zoom changed");
    rt.verify(app)?;
    let needed=rt.bindings.iter().filter(|(idx,_)|(lo..=hi).any(|z|source_visibility_mask(&app.layers[**idx],rt.maxzoom())&(1u32<<z)!=0)).map(|(_,l)|l.source_layer.clone()).collect::<BTreeSet<_>>();
    let original_encode=super::native_mvt::available()&&!allow_subset;
    // A paint/subset rebind may retain immutable cache groups and member
    // rows belonging to deleted logical leaves. A portable archive is data
    // disclosure, not native per-member rendering: prove that every group
    // and every member is still authorized by the current saved binding.
    let bound=rt.bindings.values().map(|leaf|leaf.source_layer.clone()).collect::<BTreeSet<_>>();
    let authorized=|name:&str|->bool{
        if !bound.contains(name){return false}
        let current=rt.bindings.values().filter(|l|l.source_layer==name).map(|l|l.member.as_deref()).collect::<Vec<_>>();
        let declared=rt.cache.memberships(name).map(|m|m.keys().map(String::as_str).collect::<BTreeSet<_>>());
        archive_membership_authorized(declared,current,rt.retained_native_subset&&rt.cache.original_geometry_source(name).is_none())
    };
    let groups=rt.cache.specs().iter().filter(|s|authorized(&s.layer.name)&&(needed.contains(&s.layer.name)||!rt.cache.group_shards_enabled()&&!rt.retained_native_subset)&&(rt.cache.original_geometry_source(&s.layer.name).is_none()||original_encode)).map(|s|s.layer.name.clone()).collect::<BTreeSet<_>>();
    ensure!(!groups.is_empty(),"no authorized portable MVT source groups at these zooms");
    // A retained managed aggregate is narrowed by the same verified wire
    // projection as the browser. The legacy non-subset path stays unchanged;
    // private original packets are never carried through as browser points.
    ensure!(rt.cache.group_shards_enabled()||rt.retained_native_subset&&rt.cache.specs().iter().all(|s|rt.cache.original_geometry_source(&s.layer.name).is_none())||rt.cache.specs().iter().all(|s|groups.contains(&s.layer.name)&&rt.cache.original_geometry_source(&s.layer.name).is_none()),"legacy aggregate has unbound, unauthorized or private source groups; regenerate before export");
    let excluded=rt.bindings.iter().filter(|(_,l)|needed.contains(&l.source_layer)&&!groups.contains(&l.source_layer)).map(|(idx,_)|app.layers[*idx].cfg.id.clone()).collect::<Vec<_>>();
    ensure!(excluded.is_empty()||allow_subset,"retained source membership or native MVT clipping unavailable; regenerate authorized groups, install GEOS, or choose explicit subset export");
    let converted=groups.iter().filter(|name|rt.cache.original_geometry_source(name).is_some()).cloned().collect::<Vec<_>>();
    let profiles=rt.retained_native_subset.then(||rt.archive_subset_profiles(app,&groups)).transpose()?;
    let vector_layers=rt.cache.specs().iter().filter(|s|groups.contains(&s.layer.name)).map(|s|{
        let mut fields=s.layer.fields.clone();
        if let Some(profiles)=&profiles{
            let profile=&profiles[&s.layer.name];
            fields.retain(|key,_|if key==MEMBER_FIELD{profile.memberships.is_some()}else{profile.fields.contains(key)&&!key.starts_with("__rms_")});
        }
        fields.remove(map_tile_render_gpu::mvt_decode::NATIVE_MEASURE_FIELD);
        fields.remove(map_tile_render_gpu::mvt_decode::NATIVE_POINT_COORDINATE_FIELD);
        fields.remove("__rms_full_geometry");
        serde_json::json!({"id":s.layer.name,"fields":fields,"minzoom":lo,"maxzoom":hi})
    }).collect::<Vec<_>>();
    ensure!(vector_layers.len()<=64,"MBTiles layer budget exceeded");
    let profile=serde_json::json!({"map":rt.active.map,"revision":revision,"data_revision":rt.active.data_revision,"vector_layers":vector_layers,"omitted_layers":excluded,"native_lossless":false,"maplibre_style_compatible":!rt.maplibre_unsupported,"converted_original_groups":converted});
    Ok((profile,groups))
}
pub(super) async fn mbtiles_bytes(app:&Shared,t:Tile,groups:&BTreeSet<String>)->Result<Vec<u8>>{
    portable_bytes(app,t,groups,None).await
}
async fn portable_bytes(app:&Shared,t:Tile,groups:&BTreeSet<String>,preview:Option<&BTreeMap<String,map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset>>)->Result<Vec<u8>>{
    let rt=app.tegola.as_ref().context("Tegola generation unavailable")?;
    rt.verify(app)?;
    let selected=rt.public_groups(app,t.z).intersection(groups).cloned().collect::<BTreeSet<_>>();
    let bytes=if (preview.is_some()||rt.cache.group_shards_enabled()||rt.retained_native_subset)&&selected.is_empty(){Vec::new()}
        else if rt.cache.group_shards_enabled(){rt.acquire_selected(app,t,Some(&selected)).await?.into_encoded().bytes}
        else{rt.acquire(app,t).await?.into_encoded().bytes};
    rt.verify(app)?;
    let portable=if let Some(preview)=preview{
        let profiles=preview.iter().filter(|(k,_)|selected.contains(*k)).map(|(k,v)|(k.clone(),v.clone())).collect::<BTreeMap<_,_>>();
        tokio::task::spawn_blocking(move||map_tile_render_gpu::mvt_decode::public_cache_mvt_subset(&bytes,&profiles)).await??
    }else if bytes.is_empty(){bytes}else if rt.retained_native_subset{
        let profiles=rt.archive_subset_profiles(app,&selected)?;
        tokio::task::spawn_blocking(move||map_tile_render_gpu::mvt_decode::archive_cache_mvt_subset(&bytes,&profiles)).await??
    }else{tokio::task::spawn_blocking(move||map_tile_render_gpu::mvt_decode::portable_cache_mvt(&bytes)).await??};
    rt.verify(app)?;
    let originals=rt.bindings.iter().filter(|(idx,leaf)|groups.contains(&leaf.source_layer)&&rt.cache.original_geometry_source(&leaf.source_layer).is_some()&&source_visibility_mask(&app.layers[**idx],rt.cache.maxzoom())&(1u32<<t.z)!=0).map(|(_,leaf)|leaf.source_layer.clone()).collect::<BTreeSet<_>>();
    if originals.is_empty(){return Ok(portable)}
    // Decode the ordinary subset, then append converted full geometry
    // groups. Work in a request-local bounded encoder, not another cache,
    // database query, public HTTP path or style-dependent name mapping.
    use geozero::mvt::{Message,Tile as MvtTile};
    let mut output=if portable.is_empty(){Vec::new()}else{
        let mut raw=Vec::new();
        flate2::read::GzDecoder::new(portable.as_slice()).take((map_tile_render_gpu::mvt_decode::MAX_EXPANDED_BYTES+1) as u64).read_to_end(&mut raw)?;
        ensure!(raw.len()<=map_tile_render_gpu::mvt_decode::MAX_EXPANDED_BYTES,"portable MVT expanded budget");
        MvtTile::decode(raw.as_slice())?.layers
    };
    let bbox=t.lonlat_bounds(sources::MVT_BUFFER_PX);
    let mut budget=super::native_mvt::Budget::default();
    let deadline=Instant::now()+Duration::from_secs(60);
    for name in originals{
        ensure!(Instant::now()<deadline,"portable MVT conversion deadline exceeded");
        let memo=RequestMemo::default();
        let parent=rt.prepare_native_groups(app,t,t,&name,None,bbox,&memo).await?;
        let source=parent.layers.get(&name).context("verified original MVT source group missing")?.json.clone();
        let profiles=(preview.is_none()&&rt.retained_native_subset).then(||rt.archive_subset_profiles(app,&BTreeSet::from([name.clone()]))).transpose()?;
        let profile=preview.or(profiles.as_ref()).and_then(|profiles|profiles.get(&name));
        let fields=rt.cache.specs().iter().find(|s|s.layer.name==name).context("missing original group fields")?.layer.fields.keys().filter(|k|k.as_str()!="__rms_full_geometry"&&profile.is_none_or(|profile|{
            if k.as_str()==MEMBER_FIELD{profile.memberships.is_some()}else{profile.fields.contains(*k)&&!k.starts_with("__rms_")}
        })).cloned().collect::<Vec<_>>();
        let (encoded,next)=tokio::task::spawn_blocking(move||->Result<_>{
            let scene=Scene::new((*source).clone())?;
            let style=Style{generalize:false,..Default::default()};
            let geometry=scene.mvt_geometry_projected(t,&style,&fields)?;
            let encoded=super::native_mvt::encode_layer(&name,t,geometry,&mut budget,deadline)?;
            Ok((encoded,budget))
        }).await??;
        output.push(encoded);budget=next;
        rt.verify(app)?;
    }
    let raw=super::native_mvt::encode_tile(output)?;
    let result=if let Some(preview)=preview{
        let profiles=preview.clone();
        tokio::task::spawn_blocking(move||map_tile_render_gpu::mvt_decode::public_cache_mvt_subset(&raw,&profiles)).await??
    }else{map_tile_render_gpu::mvt_decode::portable_cache_mvt(&raw)?};
    rt.verify(app)?;Ok(result)
}

// Only the explicitly approximate, authorized Studio preview may recover
// from a typed, source-local failure. Strict vector tiles and MBTiles remain
// all-or-error; generation/worker/transport uncertainty never becomes empty data.
fn portable_preview_local_fault(error:&anyhow::Error,t:Tile)->Option<CacheFault>{
    let fault=CacheFault::from_error(error,"portable_preview",Some(t));
    if matches!(fault.cause,"portable_geometry_invalid")||recoverable_tegola_fault(&fault).is_some(){
        Some(fault)
    }else{None}
}
fn note_preview_omission(t:Tile,name:&str,fault:&CacheFault){
    tracing::warn!(target:"map_observability",message="tegola_pbf_preview_group_omitted",
        request_id=observability::request_id(),source_z=t.z,source_x=t.x,source_y=t.y,
        group=name,phase=fault.phase,cause=fault.cause,class=?fault.class);
}
async fn portable_preview_bytes(app:&Shared,t:Tile,groups:&BTreeSet<String>,profiles:&BTreeMap<String,map_tile_render_gpu::mvt_decode::PublicMvtLayerSubset>)->Result<(Vec<u8>,usize)>{
    // Large protobuf materialization happens outside the native source decode
    // permits; independently bound concurrent preview conversion.
    static PREVIEW_CONVERSIONS:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(4);
    let _permit=tokio::time::timeout(Duration::from_secs(2),PREVIEW_CONVERSIONS.acquire()).await.context("Tegola portable preview workers busy")??;
    let rt=app.tegola.as_ref().context("Tegola generation unavailable")?;
    let deadline=Instant::now()+Duration::from_secs(60);
    let initial=match portable_bytes(app,t,groups,Some(profiles)).await{
        Ok(bytes)=>return Ok((bytes,0)),
        Err(error)=>{
            if !rt.cache.group_shards_enabled()||portable_preview_local_fault(&error,t).is_none(){return Err(CacheFault::at(error,"portable_preview",Some(t),None))}
            error
        }
    };
    rt.verify(app)?;
    // The full aggregate could be over budget because of a single group, or
    // because several individually valid groups exceed the aggregate budget.
    // Retry once per active, independently authorized group. Original geometry
    // groups already use the native adaptive/paged parent path where eligible.
    let active=rt.bindings.iter().filter(|(idx,leaf)|groups.contains(&leaf.source_layer)&&
        source_visibility_mask(&app.layers[**idx],rt.cache.maxzoom())&(1u32<<t.z)!=0)
        .map(|(_,leaf)|leaf.source_layer.clone()).collect::<BTreeSet<_>>();
    let mut retained=Vec::<(String,Vec<u8>)>::new();
    let mut retained_bytes=0usize;
    let mut omitted=0usize;
    for name in active{
        ensure!(Instant::now()<deadline,"portable MVT conversion deadline exceeded");
        let selected=BTreeSet::from([name.clone()]);
        let bytes=match portable_bytes(app,t,&selected,Some(profiles)).await{
            Ok(bytes)=>bytes,
            Err(error)=>{
                let Some(fault)=portable_preview_local_fault(&error,t)else{return Err(CacheFault::at(error,"portable_preview",Some(t),None))};
                note_preview_omission(t,&name,&fault);omitted+=1;continue;
            }
        };
        let raw=tokio::task::spawn_blocking(move||->Result<Vec<u8>>{
            if bytes.is_empty(){return Ok(Vec::new())}
            let cap=map_tile_render_gpu::mvt_decode::MAX_EXPANDED_BYTES;
            let mut raw=Vec::new();
            flate2::read::GzDecoder::new(bytes.as_slice()).take((cap+1) as u64).read_to_end(&mut raw)?;
            ensure!(raw.len()<=cap,"portable MVT expanded budget");
            Ok(raw)
        }).await??;
        if retained_bytes.saturating_add(raw.len())>map_tile_render_gpu::mvt_decode::MAX_EXPANDED_BYTES{
            let error=anyhow::anyhow!("portable MVT expanded budget");
            let fault=CacheFault::from_error(&error,"portable_preview",Some(t));
            note_preview_omission(t,&name,&fault);omitted+=1;continue;
        }
        retained_bytes+=raw.len();
        retained.push((name,raw));
        rt.verify(app)?;
    }
    // Never call a total failure a valid empty tile. An actually empty source
    // group is a successful verified source, and can legitimately contain 0 rows.
    if retained.is_empty()||(retained_bytes==0&&omitted>0){return Err(CacheFault::at(initial,"portable_preview",Some(t),None))}
    loop{
        let mut raw=Vec::with_capacity(retained_bytes);
        for (_,frame) in &retained{raw.extend_from_slice(frame);}
        let profiles=profiles.clone();
        let result=tokio::task::spawn_blocking(move||map_tile_render_gpu::mvt_decode::public_cache_mvt_subset(&raw,&profiles)).await?;
        match result{
            Ok(bytes)=>{rt.verify(app)?;return Ok((bytes,omitted))}
            Err(error)=>{
                let Some(fault)=portable_preview_local_fault(&error,t)else{return Err(CacheFault::at(error,"portable_preview",Some(t),None))};
                if fault.class!=CacheFaultClass::Budget||retained.len()<=1{return Err(CacheFault::at(error,"portable_preview",Some(t),None))}
                // The aggregate still exceeds a hard wire count/size budget.
                // Discard the largest complete source deterministically, never
                // truncate an encoded geometry or partial protobuf frame.
                let i=retained.iter().enumerate().max_by_key(|(_,(_,raw))|raw.len()).map(|(i,_)|i).expect("nonempty retained groups");
                let (name,raw)=retained.remove(i);retained_bytes-=raw.len();
                note_preview_omission(t,&name,&fault);omitted+=1;
            }
        }
    }
}

#[cfg(test)]
#[test]
fn portable_preview_recovers_only_typed_group_faults(){
    let t=Tile::new(13,5188,3033).unwrap();
    for message in ["portable MVT compressed budget","aggregate MVT input coordinate budget exceeded","MVT ring collapsed at quantization","public MVT subset expanded budget"]{
        let fault=portable_preview_local_fault(&anyhow::anyhow!(message),t).expect("known local fault");
        assert_eq!(fault.anchor,Some(t));
    }
    for message in ["portable MVT conversion deadline exceeded","Tegola generation replaced","unknown IPC failure","Tegola cold cache queue busy"]{
        assert!(portable_preview_local_fault(&anyhow::anyhow!(message),t).is_none());
    }
}

pub(super) async fn tile(app:&Shared,z:u8,x:u32,y:&str,query:TileQuery)->ApiResult<Response>{
    if !super::mvt::enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"vector tiles disabled by operator".into()));}
    let rt=active(app)?;
    verify_query(rt,&query)?;if query.preview{preview_allowed(rt)?;}else{viewer_allowed(rt)?;}
    let y=y.strip_suffix(".pbf").ok_or_else(||bad("Tegola tile must end with .pbf"))?.parse::<u32>().map_err(bad)?;
    let t=Tile::new(z,x,y).map_err(bad)?;
    if z>rt.maxzoom(){return Err(bad("request the actual Tegola source XYZ at or below its maxzoom; MapLibre overzooms locally"));}
    if query.preview{
        let plan=preview_plan(app,rt).map_err(|e|source_error(app,None,t,e))?;
        let groups=plan.profiles.keys().cloned().collect::<BTreeSet<_>>();
        let (bytes,omitted)=portable_preview_bytes(app,t,&groups,&plan.profiles).await.map_err(|e|source_error(app,None,t,CacheFault::at(e,"portable_preview",Some(t),None)))?;
        rt.verify(app).map_err(|e|source_error(app,None,t,e))?;
        let mut response=([(header::CONTENT_TYPE,"application/vnd.mapbox-vector-tile"),(header::CONTENT_ENCODING,"gzip"),(header::CACHE_CONTROL,"no-store")],bytes).into_response();
        if omitted>0{
            response.headers_mut().insert("x-map-pbf-partial",header::HeaderValue::from_str(&omitted.to_string()).map_err(|e|fail(e.into()))?);
        }
        return Ok(response);
    }
    let groups=rt.public_groups(app,t.z);
    if groups.is_empty()&&(rt.cache.group_shards_enabled()||rt.retained_native_subset){
        rt.verify(app).map_err(|e|source_error(app,None,t,e))?;
        let bytes=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast()).finish().map_err(|e|fail(e.into()))?;
        rt.verify(app).map_err(|e|source_error(app,None,t,e))?;
        return Ok(([(header::CONTENT_TYPE,"application/vnd.mapbox-vector-tile"),(header::CONTENT_ENCODING,"gzip"),(header::CACHE_CONTROL,"no-store")],bytes).into_response());
    }
    let raw=if rt.cache.group_shards_enabled(){rt.acquire_selected(app,t,Some(&groups)).await}
        else{rt.acquire(app,t).await}.map_err(|e|source_error(app,None,t,e))?.into_encoded();
    let bytes=if rt.retained_native_subset{
        let profiles=rt.public_subset_profiles(app,&groups).map_err(|e|source_error(app,None,t,e))?;
        let bytes=tokio::task::spawn_blocking(move||map_tile_render_gpu::mvt_decode::public_cache_mvt_subset(&raw.bytes,&profiles)).await.map_err(|e|fail(e.into()))?.map_err(|e|source_error(app,None,t,e))?;
        rt.verify(app).map_err(|e|source_error(app,None,t,e))?;bytes
    }else{raw.bytes};
    let gzip=bytes.starts_with(&[0x1f,0x8b]);
    let mut response=( [(header::CONTENT_TYPE,"application/vnd.mapbox-vector-tile"),(header::CACHE_CONTROL,"no-store")],bytes).into_response();
    if gzip{response.headers_mut().insert(header::CONTENT_ENCODING,header::HeaderValue::from_static("gzip"));}
    Ok(response)
}

fn resolve_tiles(doc:&mut serde_json::Value,rt:&Runtime,origin:&str,style:bool)->ApiResult<()>{
    let expected=format!("/api/projects/{}/tegola/tiles/{{z}}/{{x}}/{{y}}.pbf?map={}&rev={}",rt.active.project,rt.active.map,rt.active.style_revision);
    let list=if style{doc.get_mut("sources").and_then(|v|v.get_mut("map-data")).and_then(|v|v.get_mut("tiles"))}else{doc.get_mut("tiles")};
    let list=list.and_then(|v|v.as_array_mut()).ok_or_else(||bad("invalid compiled Tegola tile template"))?;
    if list.len()!=1||list[0].as_str()!=Some(expected.as_str()){return Err(bad("compiled Tegola tile template does not match active source"));}
    list[0]=serde_json::Value::String(format!("{origin}{expected}"));Ok(())
}
pub(super) fn document(app:&Shared,headers:&axum::http::HeaderMap,query:TileQuery,style:bool)->ApiResult<Response>{
    if !super::mvt::enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"vector tiles disabled by operator".into()));}
    let rt=active(app)?;verify_query(rt,&query)?;if query.preview{return preview_document(app,rt,headers,style)}viewer_allowed(rt)?;rt.verify(app).map_err(|_|unavailable())?;
    let suffix=if style{"style"}else{"tilejson"};
    let path=local_child(&rt.bindings_dir,&[&format!("{}.{suffix}.json",rt.active.style_revision)]).map_err(|_|unavailable())?;
    let mut doc:serde_json::Value=read_json(&path,1024*1024).map_err(|_|unavailable())?;
    if rt.retained_native_subset{
        if style{doc["metadata"]["rustmap:maplibre-style-compatible"]=Value::Bool(true);}
        else{rt.filter_subset_tilejson(app,&mut doc).map_err(|_|unavailable())?;}
    }
    let origin=discovery::origin(headers)?;
    resolve_tiles(&mut doc,rt,&origin,style)?;
    if style{
        // Native XYZ tiles are 256px while MapLibre cameras use 512px
        // world tiles. Inline vector options cannot declare tileSize=256;
        // load the exact compiled TileJSON through a self-contained data URL.
        let path=local_child(&rt.bindings_dir,&[&format!("{}.tilejson.json",rt.active.style_revision)]).map_err(|_|unavailable())?;
        let mut tilejson:serde_json::Value=read_json(&path,1024*1024).map_err(|_|unavailable())?;
        rt.filter_subset_tilejson(app,&mut tilejson).map_err(|_|unavailable())?;
        resolve_tiles(&mut tilejson,rt,&origin,false)?;
        if tilejson["tileSize"].as_u64()!=Some(256)||tilejson["maxzoom"].as_u64()!=Some(rt.maxzoom() as u64)||doc["sources"]["map-data"]["tiles"]!=tilejson["tiles"]{return Err(bad("compiled Tegola XYZ source metadata differs"));}
        let encoded=serde_json::to_vec(&tilejson).map_err(|_|bad("Tegola TileJSON encoding unavailable"))?;
        let mut data=String::from("data:application/json,");
        for b in encoded{if b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'|b'~'){data.push(b as char)}else{use std::fmt::Write;write!(&mut data,"%{b:02X}").map_err(|_|bad("Tegola TileJSON encoding unavailable"))?;}}
        let source=doc["sources"]["map-data"].as_object_mut().ok_or_else(||bad("compiled Tegola style source missing"))?;
        source.remove("tiles");source.insert("url".into(),serde_json::Value::String(data));
    }
    rt.verify(app).map_err(|_|unavailable())?;
    Ok(([(header::CACHE_CONTROL,"no-store")],Json(doc)).into_response())
}

// Only potential volume from complete geometry exempts an active clipped
// source from the source-area cap. Local paper/backgrounds and complete lines
// are not a promise of 3D objects; no DB probe or per-health geometry scan.
fn live3d_volume_source(rt:&Runtime,idx:usize,l:&Layer)->bool{
    use map_tile_render_gpu::{engine::oblique_scene::Role,mvt_decode::MvtGeometryKind};
    let hint=super::oblique::building_hint(&l.cfg.id);
    if let Some(scene)=&l.scene{return scene.oblique_volume_capable(&l.cfg.style,hint);}
    let Some(kind)=rt.binding_name(idx).and_then(|name|rt.cache.original_geometry_source(name))else{return false;};
    if kind!=MvtGeometryKind::Polygon{return false;}
    let opts=l.cfg.style.scene3d.as_ref();
    let role=opts.map_or(Role::Auto,|v|v.role);
    role==Role::Building||role!=Role::Omit&&opts.is_some_and(|v|v.assets.is_some())||
       role==Role::Auto&&(hint||rt.binding_name(idx).and_then(|name|rt.cache.specs().iter().find(|s|s.layer.name==name)).is_some_and(|spec|spec.layer.fields.keys().any(|name|matches!(name.as_str(),"building"|"building:part"|"tags"|"tags.building"|"tags.building:part"|"kind"))))
}
pub(super) fn status(app:&App)->serde_json::Value{
    if app.direct_sql{return serde_json::json!({"activation_enabled":false,"selected":false,"available":false,"direct_sql":true,"required":false});}
    // The PNG client must distinguish a managed or saved-query source from
    // an ordinary external PostGIS source that the native renderer may read.
    let required=app.layers.iter().any(source_cache::requires_tegola);
    let activation_enabled=cfg!(target_os="linux")&&std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()==Ok("1")&&!super::request_guard::public_viewer_enabled();
    match &app.tegola{
        Some(rt)=>serde_json::json!({"activation_enabled":activation_enabled,"required":required,"selected":true,"available":rt.verify(app).is_ok(),"map":rt.map(),"maxzoom":rt.maxzoom(),"style_revision":rt.active.style_revision,"data_revision":rt.active.data_revision,"native_lossless":false,"live3d_volume_source_ids":app.layers.iter().enumerate().filter(|(idx,l)|live3d_volume_source(rt,*idx,l)).map(|(_,l)|l.cfg.id.as_str()).collect::<Vec<_>>(),"live3d_clipped_source_ids":app.layers.iter().enumerate().filter(|(idx,l)|l.scene.is_none()&&rt.binding_name(*idx).is_some()&&!rt.oblique_complete_geometry(*idx)&&l.cfg.style.scene3d.as_ref().is_none_or(|v|v.role!=map_tile_render_gpu::engine::oblique_scene::Role::Omit)).map(|(_,l)|l.cfg.id.as_str()).collect::<Vec<_>>(),"native_fidelity_issues":rt.native_fidelity_issues,"maplibre_unsupported":rt.maplibre_unsupported,"maplibre_preview_available":preview_allowed(rt).is_ok()}),
        None=>serde_json::json!({"activation_enabled":activation_enabled,"required":required,"selected":app.tegola_activation_error,"available":false,"activation_error":app.tegola_activation_error}),
    }
}

#[cfg(test)]
mod coverage_tests{
 #[test]fn oblique_halo_fault_is_precise(){
  let target=Tile::new(11,1280,740).unwrap();
  let bbox=target.lonlat_bounds(128.);
  let encoded=target.lonlat_bounds(sources::MVT_BUFFER_PX);
  assert!(bbox[0]<encoded[0]&&bbox[1]<encoded[1]&&bbox[2]>encoded[2]&&bbox[3]>encoded[3]);
  assert!(is_oblique_halo_fault(&anyhow::anyhow!("Tegola encoded parent does not cover this style search buffer"),target));
  for e in ["offline/speculative Tegola parent is not ready","Tegola generation replaced","Tegola publication proof mismatch","Tegola native cache workers busy","Tegola metatile spans multiple active physical source keys","native measure decoded layer budget exceeded","Tegola source zoom schedule changed; recompile source"] {
   assert!(!is_oblique_halo_fault(&anyhow::anyhow!(e),target),"{e}");
  }
 }
 use super::*;
 use map_tile_render_gpu::mvt_decode::MvtGeometryKind;
 #[test]fn solid_homogeneous_regular_bbox_keeps_actual_required_padding(){
  let target=Tile::new(22,1280131,1280131).unwrap();
  let style:Style=serde_json::from_value(serde_json::json!({"generalize":false,"fill":[0.7,0.2,0.5,1],"stroke":[0,0,0,0],"width":0,"point":[0,0,0,0],"radius":0})).unwrap();
  let shared=super::super::source_cache::saved_composite_bbox(&style,target);
  let exact=source_coverage_bbox(target,shared,&style,MvtGeometryKind::Polygon,false,None);
  assert_eq!(exact,target.lonlat_bounds(style.query_padding_for_zoom(22)));
  let cap=target.lonlat_bounds(sources::MVT_BUFFER_PX);
  let inside=|b:[f64;4]|b[0]>=cap[0]&&b[1]>=cap[1]&&b[2]<=cap[2]&&b[3]<=cap[3];
  assert!(!inside(shared)&&inside(exact));
  assert_eq!(source_coverage_bbox(target,shared,&style,MvtGeometryKind::Point,false,None),shared);
  let user=target.lonlat_bounds(100.);assert_eq!(source_coverage_bbox(target,user,&style,MvtGeometryKind::Polygon,false,None),user);
  let expanded=Tile::metatile(22,1280130,1280130,2).unwrap();let b=super::super::source_cache::saved_composite_bbox(&style,expanded);assert_eq!(source_coverage_bbox(expanded,b,&style,MvtGeometryKind::Polygon,false,None),b);
  let mut complex=style.clone();complex.generalize=true;assert_eq!(source_coverage_bbox(target,shared,&complex,MvtGeometryKind::Polygon,false,None),shared);
  // An attested source simplification is a per-XYZ source policy. A
  // homogeneous polygon scene with inactive labels has no shared
  // candidates, even when native generalize/feature rules are enabled.
  assert_eq!(source_coverage_bbox(target,shared,&complex,MvtGeometryKind::Polygon,true,None),target.lonlat_bounds(complex.query_padding_for_zoom(22)));
  assert_eq!(source_coverage_bbox(target,shared,&complex,MvtGeometryKind::Point,true,None),shared);
  let mut labeled=complex.clone();labeled.label=Some(serde_json::from_value(serde_json::json!({"field":"name","placement":"auto"})).unwrap());
  assert!(labeled.label.as_ref().unwrap().active(22));
  let label_bounds=super::super::source_cache::saved_composite_bbox(&labeled,target);
  assert_eq!(source_coverage_bbox(target,label_bounds,&labeled,MvtGeometryKind::Polygon,true,None),label_bounds);
  assert_eq!(source_coverage_bbox(target,user,&complex,MvtGeometryKind::Polygon,true,None),user);
  let b=super::super::source_cache::saved_composite_bbox(&complex,expanded);
  assert_eq!(source_coverage_bbox(expanded,b,&complex,MvtGeometryKind::Polygon,true,None),b);
 }
 #[test]fn standard_point_bbox_uses_only_request_wide_simple_circle_proof(){
  let target=Tile::new(14,5000,5000).unwrap();
  let point:Style=serde_json::from_value(serde_json::json!({"generalize":false,"fill":[0,0,0,0],"stroke":[0,0,0,0],"width":0,"point":[1,0,0,1],"radius":5})).unwrap();
  let mut other=point.clone();other.radius=8.;
  let shared=super::super::source_cache::saved_composite_bbox(&point,target);
  let halo=map_tile_render_gpu::shared_overlay::simple_circle_halo([&point,&other],14,4.).unwrap();
  assert_eq!(halo,30.);
  let narrow=source_coverage_bbox(target,shared,&point,MvtGeometryKind::Point,false,Some(halo));
  assert_eq!(narrow,target.lonlat_bounds(point.query_padding_for_zoom(14).max(halo)));
  let cap=target.lonlat_bounds(sources::MVT_BUFFER_PX);
  assert!(narrow[0]>=cap[0]&&narrow[1]>=cap[1]&&narrow[2]<=cap[2]&&narrow[3]<=cap[3]);
  assert_eq!(source_coverage_bbox(target,shared,&point,MvtGeometryKind::Point,false,None),shared);
  assert_eq!(source_coverage_bbox(target,shared,&point,MvtGeometryKind::Point,false,Some(1.)),shared);
  let user=target.lonlat_bounds(100.);assert_eq!(source_coverage_bbox(target,user,&point,MvtGeometryKind::Point,false,Some(halo)),user);
  let expanded=Tile::metatile(14,5000,5000,2).unwrap();let b=super::super::source_cache::saved_composite_bbox(&point,expanded);
  assert_eq!(source_coverage_bbox(expanded,b,&point,MvtGeometryKind::Point,false,Some(halo)),b);
  let mut labeled=point.clone();labeled.label=Some(serde_json::from_value(serde_json::json!({"field":"name","placement":"point"})).unwrap());
  let b=super::super::source_cache::saved_composite_bbox(&labeled,target);
  assert_eq!(source_coverage_bbox(target,b,&labeled,MvtGeometryKind::Point,false,Some(halo)),b);
 }
 #[test]fn scheduled_original_never_substitutes_a_coarser_source_key(){
  let target=Tile::new(9,309,163).unwrap();let bbox=target.lonlat_bounds(SCHEDULED_ORIGINAL_HALO_PX as f64);
  assert_eq!(original_profile_anchor(target,14,bbox,true).unwrap(),target);
  assert!(original_profile_anchor(target,8,bbox,true).is_err());
  assert!(original_profile_anchor(target,14,target.lonlat_bounds(1201.),true).is_err());
  assert!(original_profile_anchor(Tile::metatile(9,308,162,2).unwrap(),14,bbox,true).is_err());
 }
 #[test]fn paged_request_memo_never_reuses_another_bbox_or_encoded_parent(){
  let memo=RequestMemo::default();let anchor=Tile::new(12,2000,1500).unwrap();
  let selected=BTreeSet::from(["g_test".to_owned()]);
  let full=memo.slot_groups(anchor,Some(&selected)).unwrap();
  let a=memo.slot_paged(anchor,"g_test",&OriginalPageSelection::all([1.,2.,3.,4.])).unwrap();
  let b=memo.slot_paged(anchor,"g_test",&OriginalPageSelection::all([1.,2.,3.,4.000001])).unwrap();
  let again=memo.slot_paged(anchor,"g_test",&OriginalPageSelection::all([1.,2.,3.,4.])).unwrap();
  assert!(!Arc::ptr_eq(&full,&a)&&!Arc::ptr_eq(&a,&b)&&Arc::ptr_eq(&a,&again));
 }
 #[test]fn native_group_batch_fallback_retains_per_anchor_budget_and_typed_failure(){
  let anchor=Tile::new(11,1238,655).unwrap();let memo=RequestMemo::default();
  let selected=BTreeSet::from(["a".to_owned(),"b".to_owned()]);
  assert!(!memo.batch_overflowed(anchor).unwrap());memo.slot_groups(anchor,Some(&selected)).unwrap();
  let err=anyhow::anyhow!("assembled group compressed budget exceeded");
  assert!(native_group_batch_budget(&err,anchor));
  assert!(!native_group_batch_budget(&anyhow::anyhow!("invalid MVT ring length"),anchor));
  memo.mark_batch_overflow(anchor).unwrap();assert!(memo.batch_overflowed(anchor).unwrap());
  for name in selected{memo.slot_groups(anchor,Some(&BTreeSet::from([name]))).unwrap();}
  memo.slot(Tile::new(11,1237,655).unwrap()).unwrap();memo.slot(Tile::new(11,1236,655).unwrap()).unwrap();
  assert!(memo.slot(Tile::new(11,1235,655).unwrap()).is_err());
 }
 #[test]fn restored_original_budget_routes_to_existing_safe_batch_and_paged_fallback(){
  let anchor=Tile::new(11,1238,655).unwrap();let memo=RequestMemo::default();
  // Same typed failure emitted by the real Tula composite after a larger
  // ordinary wire tile passed admission. The bad staged batch is aborted
  // by the cache validator before this routing decision.
  for message in ["original packet admission exceeded","original geometry aggregate admission exceeded","original geometry layer admission exceeded","original geometry vertex admission exceeded","WKB vertex budget"]{
   let err=CacheFault::at(anyhow::anyhow!(message),"original_geometry_validate",Some(anchor),Some(6_276_174));
   let fault=CacheFault::from_error(&err,"native_scene",None);
   assert_eq!((fault.class,fault.cause,fault.anchor,fault.encoded_bytes),(CacheFaultClass::Budget,"native_original_geometry_budget",Some(anchor),Some(6_276_174)));
   assert!(native_group_batch_fault(&fault));
   assert!(native_group_batch_budget(&err,anchor));
   assert!(native_single_page_budget(&err,anchor));
  }
  memo.mark_batch_overflow(anchor).unwrap();
  assert!(memo.batch_overflowed(anchor).unwrap());
  memo.mark_page_fallback(anchor,"l_landuse").unwrap();
  assert!(memo.page_fallback(anchor,"l_landuse").unwrap());
  assert!(!memo.page_fallback(anchor,"l_other").unwrap());
  assert!(!memo.page_fallback(Tile::new(11,1239,655).unwrap(),"l_landuse").unwrap());
  // Integrity, authorization and shared admission failures remain fatal
  // for strict requests; a failed paged selection is never papered over.
  for message in ["original page digest mismatch","original geometry feature outside declared data predicate","Tegola generation replaced","Tegola dense decode admission busy","selected original page scratch budget exceeded"]{
   let err=CacheFault::at(anyhow::anyhow!(message),"original_geometry_validate",Some(anchor),None);
   assert!(!native_group_batch_budget(&err,anchor));
   assert!(!native_single_page_budget(&err,anchor));
  }
 }
 #[test]fn measured_split_keeps_detail_and_bounded_distinct_request_keys(){
  let target=Tile::new(22,1280255,1280128).unwrap();
  let mut style:Style=serde_json::from_value(serde_json::json!({"generalize":false,"fill":[0,0,0,0],"stroke":[1,1,1,1],"width":2.,"point":[0,0,0,0],"radius":0.,"label":{"field":"name","placement":"line","line_layout":"tangent"}})).unwrap();
  assert_eq!(mvt_native_split_overlay_profile(&style,MvtGeometryKind::Line,true),Some(NativeOverlayProfile::MeasuredTangent));
  assert!(mvt_native_split_overlay_profile(&style,MvtGeometryKind::Line,false).is_none());
  assert!(mvt_native_split_overlay_profile(&style,MvtGeometryKind::Polygon,true).is_none());
  let (base,label)=split_anchors(target,22,&style).unwrap();let label=label.unwrap();
  assert_eq!(base,target);assert!(label.z<=18&&label.z<base.z);
  let bbox=label.lonlat_bounds(sources::MVT_BUFFER_PX);let search=super::super::source_cache::saved_composite_bbox(&style,target);
  assert!(search[0]>=bbox[0]&&search[1]>=bbox[1]&&search[2]<=bbox[2]&&search[3]<=bbox[3]);
  let memo=RequestMemo::default();let a=memo.slot(base).unwrap();let b=memo.slot(label).unwrap();
  assert!(!Arc::ptr_eq(&a,&b));assert!(Arc::ptr_eq(&a,&memo.slot(base).unwrap()));
  assert!(memo.slot(Tile::new(22,target.x+1,target.y).unwrap()).is_ok());
  assert!(memo.slot(Tile::new(22,target.x+2,target.y).unwrap()).is_err());
  style.label.as_mut().unwrap().max_zoom=21;assert_eq!(split_anchors(target,22,&style).unwrap(),(target,None));
  assert!(split_anchors(Tile::new(0,0,0).unwrap(),22,&style).is_err());
 }

}

#[cfg(test)]
#[tokio::test]
async fn verified_parent_decode_singleflight_has_no_idle_payload(){
 use std::sync::atomic::{AtomicUsize,Ordering};
 let pool=VerifiedDecodePool::default();let key=VerifiedDecodeKey{anchor:Tile::new(14,5000,5000).unwrap(),groups:vec!["layer".into()],digest:[1;32]};
 let (a,shared)=pool.slot(key.clone()).unwrap();assert!(!shared);
 let (b,shared)=pool.slot(key.clone()).unwrap();assert!(shared&&Arc::ptr_eq(&a,&b));
 let builds=AtomicUsize::new(0);
 let build=||async{builds.fetch_add(1,Ordering::SeqCst);tokio::task::yield_now().await;Ok::<_,anyhow::Error>(Arc::new(VerifiedDecodedParent{layers:BTreeMap::new(),decoded_bytes:0,_dense_decode_reservation:None}))};
 let (x,y)=tokio::join!(a.get_or_try_init(build),b.get_or_try_init(build));assert!(Arc::ptr_eq(x.unwrap(),y.unwrap()));assert_eq!(builds.load(Ordering::SeqCst),1);
 let changed=VerifiedDecodeKey{digest:[2;32],..key.clone()};let (c,shared)=pool.slot(changed).unwrap();assert!(!shared&&!Arc::ptr_eq(&a,&c));
 let weak=Arc::downgrade(&a);drop(a);drop(b);assert!(weak.upgrade().is_none());
 let (_,shared)=pool.slot(key).unwrap();assert!(!shared,"sequential request must not retain an idle payload");
}
