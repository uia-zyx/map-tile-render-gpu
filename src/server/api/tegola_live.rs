//! Opt-in activation of one compiler-authorized, immutable Tegola project
//! generation. Ordinary PostGIS rendering never falls back to the old
//! vector path once this generation is selected. External rasters/archives
//! retain their existing source paths.
use super::*;
use anyhow::ensure;
use map_tile_render_gpu::{tegola_project_cache::{TegolaProjectCache,TegolaProjectTile,CacheFault,CacheFaultClass},mvt_decode::{shared_physical_anchor,MvtLayerSpec,parse_membership,MEMBER_FIELD}};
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
}
pub(super) struct Runtime{
    active:Active,pointer:PathBuf,bindings_dir:PathBuf,cache:TegolaProjectCache,bindings:BTreeMap<usize,Leaf>,
    mask_profile:bool,maplibre_unsupported:bool,native_fidelity_issues:Vec<Value>,zoom_policies:BTreeMap<usize,SourceZoomPolicy>,point_domains:BTreeMap<usize,PointDomain>,managed_layer:Option<usize>,external_source:Option<String>,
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
fn bind_runtime(app:&App,revision:Option<&str>)->Result<Option<Arc<Runtime>>>{
    let Some(project)=app.project_slug.as_deref() else{return Ok(None);};
    let Some(root)=std::env::var_os("MAP_TEGOLA_PROJECT_EXPORT_ROOT") else{return Ok(None);};
    ensure!(safe(project),"invalid Tegola project scope");
    let root=PathBuf::from(root).canonicalize()?;
    let pointer=local_child(&root,&[project,"active.json"])?;
    match std::fs::symlink_metadata(&pointer){Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(e.into()),Ok(_)=>()}
    let active:Active=read_json(&pointer,4096)?;
    ensure!(active.format=="rms-tegola-active-v1"&&active.project==project&&map_key(&active.map)&&safe(&active.data_revision)&&safe(&active.style_revision)&&revision==Some(active.style_revision.as_str()),"Tegola active generation or saved revision mismatch");
    let bindings_dir=local_child(&root,&[project,&active.map,"bindings"])?;
    let bindings_path=local_child(&bindings_dir,&[&format!("{}.json",active.style_revision)])?;
    let b:Bindings=read_json(&bindings_path,256*1024)?;
    ensure!(b.format=="rms-tegola-bindings-v1"&&b.project==project&&b.map==active.map&&b.style_revision==active.style_revision&&b.data_revision==active.data_revision&&b.native_unsupported.is_empty(),"Tegola project binding mismatch or unsupported native style");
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
        if l.dsn.is_none(){continue;}
        ensure!(l.catalog_leaf.is_some()&&l.overlay.is_none(),"Tegola active source requires supported authorized catalog leaf");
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
            let source=l.catalog_leaf.as_ref().context("missing catalog binding")?.source_id();
            ensure!(external_source.as_deref().is_none_or(|v|v==source),"Tegola external source scope changed");
            external_source=Some(source.to_owned());
        }
    }
    ensure!(!bindings.is_empty()&&bindings.len()==b.leaves.len()&&groups.len()==cache.specs().len(),"Tegola generation includes unbound or missing source data");
    let declared=cache.specs().iter().flat_map(|s|cache.memberships(&s.layer.name).into_iter().flat_map(|m|m.keys().map(|k|(s.layer.name.clone(),k.clone())))).collect::<BTreeSet<_>>();
    ensure!(declared==bound_members,"Tegola generation includes unbound logical memberships");
    let rt=Arc::new(Runtime{active,pointer,bindings_dir,cache,bindings,mask_profile,maplibre_unsupported:!b.maplibre_unsupported.is_empty(),native_fidelity_issues:b.native_fidelity_issues,zoom_policies,point_domains,managed_layer,external_source});
    rt.verify(app)?;
    Ok(Some(rt))
}
/// Called only while a newly built project snapshot is uniquely owned.
pub(super) fn bind(app:&mut Shared,revision:Option<&str>){
    let Some(owned)=Arc::get_mut(app)else{return;};
    match bind_runtime(owned,revision){
        Ok(rt)=>{owned.tegola=rt;owned.tegola_activation_error=false;}
        Err(_)=>{owned.tegola=None;owned.tegola_activation_error=true;tracing::warn!(target:"map_tile_render_gpu::tegola","active Tegola generation unavailable; refusing old vector-source fallback");}
    }
}
pub(super) fn selected(app:&App)->bool{app.tegola.is_some()||app.tegola_activation_error}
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
        compressed_limit=map_tile_render_gpu::mvt_decode::MAX_COMPRESSED_BYTES,expanded_limit=8usize*1024*1024);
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
fn source_coverage_bbox(target:Tile,bbox:[f64;4],style:&Style,kind:map_tile_render_gpu::mvt_decode::MvtGeometryKind,source_simplification:bool)->[f64;4]{
    if !target.is_metatile()&&(regular_geometry_coverage_supported(style,kind,target.z)
      ||super::live_projects::tegola_compile::scheduled_geometry_only(style,kind,target.z,source_simplification))
      &&bbox==super::source_cache::saved_composite_bbox(style,target){
        target.lonlat_bounds(style.query_padding_for_zoom(target.z))
    }else{bbox}
}
impl Runtime{
    pub(super) fn map(&self)->&str{&self.active.map}
    pub(super) fn split_overlay_enabled(&self)->bool{self.bindings.values().any(|v|v.overlay_profile.is_some())}
    pub(super) fn exact_point_overlay_enabled(&self)->bool{self.bindings.values().any(|v|v.overlay_profile==Some(NativeOverlayProfile::ExactPoint))}
    pub(super) fn verify(&self,app:&App)->Result<()>{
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
            let dsn=app.layers.iter().find_map(|l|l.dsn.clone()).context("saved source unavailable")?;
            let ensure=move||async move{
                super::live_projects::tegola_compile::manager::ensure_active_worker(&project,&map,cap,&dsn,&style_revision,&data_revision).await
            };
            if let Some(groups)=groups{self.cache.acquire_groups_with(target,groups,ensure).await?}
            else{self.cache.acquire_with(target,ensure).await?}
        }else{if let Some(groups)=groups{self.cache.acquire_groups_with(target,groups,||async{Ok(())}).await?}else{self.cache.acquire(target).await?}};
        #[cfg(all(unix,not(target_os="linux")))]let tile=if let Some(groups)=groups{self.cache.acquire_groups_with(target,groups,||async{Ok(())}).await?}else{self.cache.acquire(target).await?};
        #[cfg(not(unix))]let tile=if let Some(groups)=groups{self.cache.read_ready_groups_async(target,groups).await?}else{self.cache.read_ready_async(target).await?}.context("Tegola producer IPC currently requires Unix; read ready cache only")?;
        self.verify(app)?;Ok(tile)
    }
    async fn prepare(&self,app:&App,target:Tile,members:&RequestMemo,groups:Option<&BTreeSet<String>>)->Result<Arc<PreparedParent>>{
        let raw=self.acquire_selected(app,target,groups).await?;let anchor=raw.encoded().anchor;
        self.prepare_parent(anchor,members,PreparedInput::Encoded(raw)).await
    }
    async fn prepare_parent(&self,anchor:Tile,members:&RequestMemo,input:PreparedInput)->Result<Arc<PreparedParent>>{
        let cache=self.cache.clone();let map=self.active.map.clone();
        let (layers,dense_decode_reservation)=tokio::task::spawn_blocking(move||->Result<_>{
            let raw=match input{PreparedInput::Encoded(raw)=>raw.into_validated(&cache)?,PreparedInput::Paged(raw)=>raw};let dense_decode_reservation=raw.decode_reservation();let mut result=BTreeMap::new();let mut index_bytes=0usize;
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
                let (json,measures)=layer.into_native_parts();result.insert(name,PreparedLayer{json:Arc::new(json),measures:measures.map(Arc::new),scene:OnceCell::new(),indices:indices.into_iter().map(|(k,v)|(k,Arc::new(v))).collect(),member_scenes:std::sync::Mutex::new(BTreeMap::new())});
            }
            Ok((result,dense_decode_reservation))
        }).await??;
        Ok(Arc::new(PreparedParent{map,anchor,layers,_dense_decode_reservation:dense_decode_reservation,member_bytes:members.member_bytes.clone(),member_builds:members.member_builds.clone()}))
    }
    async fn prepare_paged(&self,app:&App,anchor:Tile,name:&str,bbox:[f64;4],memo:&RequestMemo)->Result<Arc<PreparedParent>>{
        self.verify(app)?;
        let raw=if super::admission::is_prefetch()||self.active.offline_only{
            self.cache.read_ready_paged_group_async(anchor,name,bbox).await?.context("offline/speculative Tegola paged parent is not ready")?
        }else{
            #[cfg(target_os="linux")]
            let raw=if std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()==Ok("1"){
                let project=self.active.project.clone();let map=self.active.map.clone();let cap=self.cache.maxzoom();
                let style_revision=self.active.style_revision.clone();let data_revision=self.active.data_revision.clone();
                let dsn=app.layers.iter().find_map(|l|l.dsn.clone()).context("saved source unavailable")?;
                self.cache.acquire_paged_group(anchor,name,bbox,move||async move{super::live_projects::tegola_compile::manager::ensure_active_worker(&project,&map,cap,&dsn,&style_revision,&data_revision).await}).await?
            }else{self.cache.acquire_paged_group(anchor,name,bbox,||async{Ok(())}).await?};
            #[cfg(all(unix,not(target_os="linux")))]
            let raw=self.cache.acquire_paged_group(anchor,name,bbox,||async{Ok(())}).await?;
            #[cfg(not(unix))]
            let raw=self.cache.read_ready_paged_group_async(anchor,name,bbox).await?.context("Tegola paged producer requires Unix")?;
            raw
        };
        self.verify(app)?;
        self.prepare_parent(anchor,memo,PreparedInput::Paged(raw)).await
    }
    async fn page_parent(&self,app:&App,anchor:Tile,name:&str,bbox:[f64;4],memo:&RequestMemo)->Result<Arc<PreparedParent>>{
        let slot=memo.slot_paged(anchor,name,bbox)?;
        Ok(slot.get_or_try_init(||self.prepare_paged(app,anchor,name,bbox,memo)).await?.clone())
    }
    async fn paged_preferred(&self,anchor:Tile,target:Tile,name:&str)->Result<bool>{
        Ok(self.cache.original_paged_source(name)&&((!self.active.offline_only&&!super::admission::is_prefetch()&&anchor.z<14&&target.z>anchor.z)||self.cache.has_ready_paged_parent_async(anchor,name).await?))
    }
    fn checked_source_anchor(&self,app:&App,idx:usize,target:Tile,bbox:[f64;4],style:&Style)->Result<(&MvtLayerSpec,Tile)>{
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
        let bbox=if style.spatial_mask.is_some()&&bbox==super::source_cache::saved_composite_bbox(style,target){source_coverage_bbox(target,super::source_cache::saved_composite_bbox(&plain,target),&plain,kind,self.zoom_policies.contains_key(&idx))}else{source_coverage_bbox(target,bbox,style,kind,self.zoom_policies.contains_key(&idx))};
        ensure!(bbox[0]>=coverage[0]&&bbox[1]>=coverage[1]&&bbox[2]<=coverage[2]&&bbox[3]<=coverage[3],"Tegola encoded parent does not cover this style search buffer");
        Ok((spec,anchor))
    }
    /// Reject a multi-key or uncovered expanded request before any vector
    /// read/cold build. The metatile remains a single shared label/geometry
    /// render, never a stitch of independently clipped child images.
    pub(super) fn preflight_metatile(&self,app:&App,idx:usize,target:Tile,bbox:[f64;4],style:&Style)->ApiResult<()>{
        self.verify(app).map_err(|_|unavailable())?;
        self.checked_source_anchor(app,idx,target,bbox,style).map(|_|()).map_err(|error|{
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
        for (idx,style) in styles{
            if self.mask_profile{if let Some(mask)=&style.spatial_mask{
                for src in mask.sources.iter().filter(|v|v.active(target.z)){if let Some(source_idx)=app.ids.get(&src.layer_id){
                    if let Ok((name,anchor))=self.mask_anchor(app,*source_idx,target,src){planned.entry(anchor).or_default().insert(name.to_owned());}
                }}
            }}
            let Some(binding)=self.bindings.get(&idx)else{continue};
            let bbox=super::source_cache::saved_composite_bbox(style,target);
            let anchors:Result<Vec<Tile>>=if !target.is_metatile()&&binding.overlay_profile==Some(NativeOverlayProfile::ExactPoint){
                let padding=style.query_padding_for_zoom(target.z).max(memo.circle_halo().unwrap_or(map_tile_render_gpu::shared_overlay::SHARED_QUERY_PADDING));
                self.exact_point_anchor(idx,target,padding).map(|a|a.into_iter().collect())
            }else if !target.is_metatile()&&binding.overlay_profile==Some(NativeOverlayProfile::MeasuredTangent){
                split_anchors(target,self.cache.maxzoom(),style).map(|(base,label)|std::iter::once(base).chain(label).collect())
            }else{self.checked_source_anchor(app,idx,target,bbox,style).map(|(_,anchor)|vec![anchor])};
            if let Ok(anchors)=anchors{for anchor in anchors{
                // Do not batch a source masked out at this physical key; its
                // actual path returns an explicit coverage/recompile error.
                if self.cache.source_visibility(&binding.source_layer,binding.member.as_deref()).is_ok_and(|mask|mask.is_none_or(|m|m&(1u32<<anchor.z)!=0)){
                    planned.entry(anchor).or_default().insert(binding.source_layer.clone());
                }
            }}
        }
        let _=memo.planned_groups.set(planned);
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
        let (spec,anchor)=self.checked_source_anchor(app,idx,target,bbox,style)?;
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
    // Authentication, source generation, coverage and corruption errors
    // must never be treated as a reason to split or ignore a source.
    async fn prepare_native_groups(&self,app:&App,anchor:Tile,target:Tile,name:&str,bbox:[f64;4],memo:&RequestMemo)->Result<Arc<PreparedParent>>{
        let capable=self.cache.original_paged_source(name);
        let mut force_single=false;
        if capable&&(memo.page_fallback(anchor,name)?||self.paged_preferred(anchor,target,name).await?){
            match self.page_parent(app,anchor,name,bbox,memo).await{
                Ok(parent)=>return Ok(parent),
                Err(e) if page_fault(&e,anchor,"ordinary_group_parent_ready")=>force_single=true,
                Err(e)=>return Err(e)
            }
        }
        let mut planned=self.cache.group_shards_enabled().then(||if force_single{BTreeSet::from([name.to_owned()])}else{memo.groups_for(anchor,name)});
        if let Some(groups)=&mut planned{
            let mut selected=BTreeSet::new();
            for candidate in groups.iter(){if candidate==name||!(memo.page_fallback(anchor,candidate)?||self.paged_preferred(anchor,target,candidate).await?){selected.insert(candidate.clone());}}
            *groups=selected;
        }
        if planned.as_ref().is_some_and(|g|g.len()>1)&&!memo.batch_overflowed(anchor)?{
            let slot=memo.slot_groups(anchor,planned.as_ref())?;
            let parent=slot.get_or_try_init(||async{
                if memo.batch_overflowed(anchor)?{anyhow::bail!("native_group_batch_split")}
                match self.prepare(app,anchor,memo,planned.as_ref()).await{
                    Ok(v)=>Ok(v),
                    Err(e)=>{if native_group_batch_budget(&e,anchor)||page_fault(&e,anchor,"original_page_parent_ready"){memo.mark_batch_overflow(anchor)?;}Err(e)}
                }
            }).await;
            match parent{Ok(v)=>return Ok(v.clone()),Err(e) if memo.batch_overflowed(anchor)?&&(native_group_batch_budget(&e,anchor)||page_fault(&e,anchor,"original_page_parent_ready")||e.to_string()=="native_group_batch_split")=>{},Err(e)=>return Err(e)}
        }
        let single=planned.as_ref().map(|_|BTreeSet::from([name.to_owned()]));
        let slot=memo.slot_groups(anchor,single.as_ref())?;
        match slot.get_or_try_init(||async{
            if capable&&!force_single&&memo.page_fallback(anchor,name)?{anyhow::bail!("native_single_page_split")}
            match self.prepare(app,anchor,memo,single.as_ref()).await{
                Ok(v)=>Ok(v),
                Err(e)=>{if capable&&(native_single_page_budget(&e,anchor)||page_fault(&e,anchor,"original_page_parent_ready")){memo.mark_page_fallback(anchor,name)?;}Err(e)}
            }
        }).await{
            Ok(v)=>Ok(v.clone()),
            Err(e) if capable&&memo.page_fallback(anchor,name)?&&(native_single_page_budget(&e,anchor)||page_fault(&e,anchor,"original_page_parent_ready")||e.to_string()=="native_single_page_split")=>self.page_parent(app,anchor,name,bbox,memo).await,
            Err(e)=>Err(e)
        }
    }
    async fn prepared_at_inner(&self,app:&App,idx:usize,name:&str,anchor:Tile,target:Tile,bbox:[f64;4],memo:Option<&RequestMemo>)->Result<PreparedMember>{
        if let Some(mask)=self.cache.source_visibility(name,self.bindings.get(&idx).and_then(|b|b.member.as_deref()))?{
            ensure!(mask&(1u32<<anchor.z)!=0,"Tegola physical source visibility excludes overlay anchor; recompile required");
        }
        let local=RequestMemo::default();let memo=memo.unwrap_or(&local);
        let parent=self.prepare_native_groups(app,anchor,target,name,bbox,memo).await?;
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
 fault.class==CacheFaultClass::Budget&&matches!(fault.cause,"producer_compressed_bytes"|"producer_group_compressed_budget"|"producer_expanded_bytes"|"encoded_bytes"|"native_expanded_bytes"|"native_aggregate_bytes"|"native_feature_count"|"native_tag_count"|"native_command_count")
}
fn page_fault(error:&anyhow::Error,anchor:Tile,cause:&str)->bool{CacheFault::from_error(error,"native_page",Some(anchor)).cause==cause}
pub(in crate::server) fn native_single_page_budget(error:&anyhow::Error,anchor:Tile)->bool{
 native_group_batch_budget(error,anchor)||matches!(CacheFault::from_error(error,"native_page",Some(anchor)).cause,"native_layer_bytes"|"native_vertex_count")
}
enum PreparedInput{Encoded(TegolaProjectTile),Paged(map_tile_render_gpu::mvt_decode::ValidatedMvtTile)}
struct PreparedMember{json:Arc<geojson::GeoJson>,scene:Arc<Scene>}
struct PreparedLayer{json:Arc<geojson::GeoJson>,measures:Option<Arc<Vec<map_tile_render_gpu::mvt_decode::NativeLineMeasure>>>,scene:OnceCell<Arc<Scene>>,indices:BTreeMap<String,Arc<Vec<usize>>>,member_scenes:std::sync::Mutex<BTreeMap<String,Arc<OnceCell<PreparedMember>>>>}
struct PreparedParent{map:String,anchor:Tile,layers:BTreeMap<String,PreparedLayer>,_dense_decode_reservation:Option<Arc<map_tile_render_gpu::mvt_decode::ProjectDecodeReservation>>,member_bytes:Arc<std::sync::atomic::AtomicUsize>,member_builds:Arc<tokio::sync::Semaphore>}
/// Per-composite shared parent decode/index; not a second disk cache. Dropping
/// the request drops the source scene once no renderer retains it.
pub(super) struct RequestMemo{
    circle_halo:std::sync::OnceLock<f64>,
    planned_groups:std::sync::OnceLock<HashMap<Tile,BTreeSet<String>>>,
    batch_overflow:std::sync::Mutex<std::collections::HashSet<Tile>>,
    paged_fallbacks:std::sync::Mutex<std::collections::HashSet<(Tile,String)>>,
    parents:std::sync::Mutex<std::collections::HashMap<(Tile,Vec<String>,Option<[u64;4]>),Arc<OnceCell<Arc<PreparedParent>>>>>,
    member_bytes:Arc<std::sync::atomic::AtomicUsize>,member_builds:Arc<tokio::sync::Semaphore>,
}
impl Default for RequestMemo{
    fn default()->Self{Self{circle_halo:Default::default(),planned_groups:Default::default(),batch_overflow:Default::default(),paged_fallbacks:Default::default(),parents:Default::default(),member_bytes:Arc::new(std::sync::atomic::AtomicUsize::new(0)),member_builds:Arc::new(tokio::sync::Semaphore::new(2))}}
}
impl RequestMemo{
    pub(super) fn set_circle_halo(&self,padding:f64){let _=self.circle_halo.set(padding);}
    fn circle_halo(&self)->Option<f64>{self.circle_halo.get().copied()}
    fn batch_overflowed(&self,anchor:Tile)->Result<bool>{Ok(self.batch_overflow.lock().map_err(|_|anyhow::anyhow!("Tegola request batch coordination unavailable"))?.contains(&anchor))}
    fn mark_batch_overflow(&self,anchor:Tile)->Result<()>{self.batch_overflow.lock().map_err(|_|anyhow::anyhow!("Tegola request batch coordination unavailable"))?.insert(anchor);Ok(())}
    fn page_fallback(&self,anchor:Tile,name:&str)->Result<bool>{Ok(self.paged_fallbacks.lock().map_err(|_|anyhow::anyhow!("Tegola page coordination unavailable"))?.contains(&(anchor,name.to_owned())))}
    fn mark_page_fallback(&self,anchor:Tile,name:&str)->Result<()>{self.paged_fallbacks.lock().map_err(|_|anyhow::anyhow!("Tegola page coordination unavailable"))?.insert((anchor,name.to_owned()));Ok(())}
    fn groups_for(&self,anchor:Tile,name:&str)->BTreeSet<String>{
        self.planned_groups.get().and_then(|v|v.get(&anchor)).filter(|g|g.contains(name)).cloned().unwrap_or_else(||BTreeSet::from([name.to_owned()]))
    }
    fn slot(&self,anchor:Tile)->Result<Arc<OnceCell<Arc<PreparedParent>>>>{self.slot_groups(anchor,None)}
    fn slot_groups(&self,anchor:Tile,groups:Option<&BTreeSet<String>>)->Result<Arc<OnceCell<Arc<PreparedParent>>>>{
        self.slot_key(anchor,groups.map(|v|v.iter().cloned().collect()).unwrap_or_default(),None)
    }
    fn slot_paged(&self,anchor:Tile,name:&str,bbox:[f64;4])->Result<Arc<OnceCell<Arc<PreparedParent>>>>{self.slot_key(anchor,vec![name.to_owned()],Some(bbox.map(f64::to_bits)))}
    fn slot_key(&self,anchor:Tile,groups:Vec<String>,bbox:Option<[u64;4]>)->Result<Arc<OnceCell<Arc<PreparedParent>>>>{
        let mut parents=self.parents.lock().map_err(|_|anyhow::anyhow!("Tegola request anchor coordination unavailable"))?;
        let key=(anchor,groups,bbox);
        if let Some(p)=parents.get(&key){return Ok(p.clone());}
        // One detailed geometry key, plus at most two overlay halo tiers.
        // Each parent already has independent strict decode and scene budgets.
        let existing_anchor=parents.keys().any(|(tile,_,_)|*tile==anchor);
        let anchors=parents.keys().map(|(tile,_,_)|*tile).collect::<std::collections::HashSet<_>>();
        ensure!((existing_anchor||anchors.len()<3)&&parents.len()<75,"Tegola request physical anchor budget exceeded");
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
pub(super) struct TileQuery{map:String,rev:String}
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
pub(super) async fn tile(app:&Shared,z:u8,x:u32,y:&str,query:TileQuery)->ApiResult<Response>{
    if !super::mvt::enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"vector tiles disabled by operator".into()));}
    let rt=active(app)?;
    verify_query(rt,&query)?;viewer_allowed(rt)?;
    let y=y.strip_suffix(".pbf").ok_or_else(||bad("Tegola tile must end with .pbf"))?.parse::<u32>().map_err(bad)?;
    let t=Tile::new(z,x,y).map_err(bad)?;
    if z>rt.maxzoom(){return Err(bad("request the actual Tegola source XYZ at or below its maxzoom; MapLibre overzooms locally"));}
    let raw=if rt.cache.group_shards_enabled(){
        let groups=rt.public_groups(app,t.z);
        if groups.is_empty(){
            rt.verify(app).map_err(|e|source_error(app,None,t,e))?;
            let bytes=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast()).finish().map_err(|e|fail(e.into()))?;
            rt.verify(app).map_err(|e|source_error(app,None,t,e))?;
            return Ok(([(header::CONTENT_TYPE,"application/vnd.mapbox-vector-tile"),(header::CONTENT_ENCODING,"gzip"),(header::CACHE_CONTROL,"no-store")],bytes).into_response());
        }
        rt.acquire_selected(app,t,Some(&groups)).await
    }else{rt.acquire(app,t).await}.map_err(|e|source_error(app,None,t,e))?.into_encoded();
    let gzip=raw.bytes.starts_with(&[0x1f,0x8b]);
    let mut response=( [(header::CONTENT_TYPE,"application/vnd.mapbox-vector-tile"),(header::CACHE_CONTROL,"no-store")],raw.bytes).into_response();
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
    let rt=active(app)?;verify_query(rt,&query)?;viewer_allowed(rt)?;rt.verify(app).map_err(|_|unavailable())?;
    let suffix=if style{"style"}else{"tilejson"};
    let path=local_child(&rt.bindings_dir,&[&format!("{}.{suffix}.json",rt.active.style_revision)]).map_err(|_|unavailable())?;
    let mut doc:serde_json::Value=read_json(&path,1024*1024).map_err(|_|unavailable())?;
    let origin=discovery::origin(headers)?;
    resolve_tiles(&mut doc,rt,&origin,style)?;
    if style{
        // Native XYZ tiles are 256px while MapLibre cameras use 512px
        // world tiles. Inline vector options cannot declare tileSize=256;
        // load the exact compiled TileJSON through a self-contained data URL.
        let path=local_child(&rt.bindings_dir,&[&format!("{}.tilejson.json",rt.active.style_revision)]).map_err(|_|unavailable())?;
        let mut tilejson:serde_json::Value=read_json(&path,1024*1024).map_err(|_|unavailable())?;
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

pub(super) fn status(app:&App)->serde_json::Value{
    let activation_enabled=cfg!(target_os="linux")&&std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()==Ok("1")&&!super::request_guard::public_viewer_enabled();
    match &app.tegola{
        Some(rt)=>serde_json::json!({"activation_enabled":activation_enabled,"selected":true,"available":rt.verify(app).is_ok(),"map":rt.map(),"maxzoom":rt.maxzoom(),"style_revision":rt.active.style_revision,"data_revision":rt.active.data_revision,"native_lossless":false,"native_fidelity_issues":rt.native_fidelity_issues,"maplibre_unsupported":rt.maplibre_unsupported}),
        None=>serde_json::json!({"activation_enabled":activation_enabled,"selected":app.tegola_activation_error,"available":false,"activation_error":app.tegola_activation_error}),
    }
}

#[cfg(test)]
mod coverage_tests{
 use super::*;
 use map_tile_render_gpu::mvt_decode::MvtGeometryKind;
 #[test]fn solid_homogeneous_regular_bbox_keeps_actual_required_padding(){
  let target=Tile::new(22,1280131,1280131).unwrap();
  let style:Style=serde_json::from_value(serde_json::json!({"generalize":false,"fill":[0.7,0.2,0.5,1],"stroke":[0,0,0,0],"width":0,"point":[0,0,0,0],"radius":0})).unwrap();
  let shared=super::super::source_cache::saved_composite_bbox(&style,target);
  let exact=source_coverage_bbox(target,shared,&style,MvtGeometryKind::Polygon,false);
  assert_eq!(exact,target.lonlat_bounds(style.query_padding_for_zoom(22)));
  let cap=target.lonlat_bounds(sources::MVT_BUFFER_PX);
  let inside=|b:[f64;4]|b[0]>=cap[0]&&b[1]>=cap[1]&&b[2]<=cap[2]&&b[3]<=cap[3];
  assert!(!inside(shared)&&inside(exact));
  assert_eq!(source_coverage_bbox(target,shared,&style,MvtGeometryKind::Point,false),shared);
  let user=target.lonlat_bounds(100.);assert_eq!(source_coverage_bbox(target,user,&style,MvtGeometryKind::Polygon,false),user);
  let expanded=Tile::metatile(22,1280130,1280130,2).unwrap();let b=super::super::source_cache::saved_composite_bbox(&style,expanded);assert_eq!(source_coverage_bbox(expanded,b,&style,MvtGeometryKind::Polygon,false),b);
  let mut complex=style.clone();complex.generalize=true;assert_eq!(source_coverage_bbox(target,shared,&complex,MvtGeometryKind::Polygon,false),shared);
  // An attested source simplification is a per-XYZ source policy. A
  // homogeneous polygon scene with inactive labels has no shared
  // candidates, even when native generalize/feature rules are enabled.
  assert_eq!(source_coverage_bbox(target,shared,&complex,MvtGeometryKind::Polygon,true),target.lonlat_bounds(complex.query_padding_for_zoom(22)));
  assert_eq!(source_coverage_bbox(target,shared,&complex,MvtGeometryKind::Point,true),shared);
  let mut labeled=complex.clone();labeled.label=Some(serde_json::from_value(serde_json::json!({"field":"name","placement":"auto"})).unwrap());
  assert!(labeled.label.as_ref().unwrap().active(22));
  let label_bounds=super::super::source_cache::saved_composite_bbox(&labeled,target);
  assert_eq!(source_coverage_bbox(target,label_bounds,&labeled,MvtGeometryKind::Polygon,true),label_bounds);
  assert_eq!(source_coverage_bbox(target,user,&complex,MvtGeometryKind::Polygon,true),user);
  let b=super::super::source_cache::saved_composite_bbox(&complex,expanded);
  assert_eq!(source_coverage_bbox(expanded,b,&complex,MvtGeometryKind::Polygon,true),b);
 }
 #[test]fn scheduled_original_never_substitutes_a_coarser_source_key(){
  let target=Tile::new(9,309,163).unwrap();let bbox=target.lonlat_bounds(SCHEDULED_ORIGINAL_HALO_PX as f64);
  assert_eq!(original_profile_anchor(target,14,bbox,true).unwrap(),target);
  assert!(original_profile_anchor(target,8,bbox,true).is_err());
  assert!(original_profile_anchor(target,14,target.lonlat_bounds(1201.),true).is_err());
  assert!(original_profile_anchor(Tile::metatile(9,308,162,2).unwrap(),14,bbox,true).is_err());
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
