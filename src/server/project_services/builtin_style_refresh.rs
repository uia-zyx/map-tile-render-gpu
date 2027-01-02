//! Repository-owned paint release applied without a data import or source change.
use super::*;

fn template(base:&Shared,key:&str)->Result<Option<ProjectDraft>>{
    if let Some(preset)=builtin::Preset::ALL.into_iter().find(|p|key==format!("example-{}",p.slug())){
        let mut d=builtin::project_draft(preset,base,preset.title().into())?;
        builtin::apply_draft(preset,&mut d,base)?;
        return Ok(Some(d));
    }
    if key.starts_with("scene-"){
        return Ok(builtin::regional_scene_drafts(base,true,true,true)?.into_iter().find(|(id,_)|id==key).map(|(_,d)|d));
    }
    Ok(None)
}
fn collect<'a>(nodes:&'a [ProjectNode],out:&mut HashMap<&'a str,&'a ProjectNode>){
    for node in nodes{match node{ProjectNode::Layer{id,..}=>{out.insert(id,node);},ProjectNode::Group{id,children,..}=>{out.insert(id,node);collect(children,out);}}}
}
fn aliases(d:&ProjectDraft)->HashMap<&str,&str>{
    d.sources.iter().filter_map(|s|match s{ProjectSource::Configured{id,layer_id}=>Some((id.as_str(),layer_id.as_str())),_=>None}).collect()
}
fn same<T:Serialize>(a:&T,b:&T)->bool{matches!((serde_json::to_value(a),serde_json::to_value(b)),(Ok(a),Ok(b)) if a==b)}
#[derive(Default,Serialize)]
struct Changes{updated:usize,added:usize,customized:usize}
impl Changes{fn changed(&self)->bool{self.updated+self.added>0}}
/// Auto: compare each field with prior stock, not full project identity or
/// import timestamps. Manual: update matching independent stock appearances.
fn merge(current:&mut ProjectDraft,latest:&ProjectDraft,previous:&[&ProjectDraft],manual:bool)->Changes{
    let source_alias=aliases(current).into_iter().map(|(k,v)|(k.to_owned(),v.to_owned())).collect::<HashMap<_,_>>();
    let latest_alias=aliases(latest);
    let mut latest_nodes=HashMap::new();collect(&latest.nodes,&mut latest_nodes);
    let previous_nodes=previous.iter().map(|p|{let mut map=HashMap::new();collect(&p.nodes,&mut map);map}).collect::<Vec<_>>();
    let mut changes=Changes::default();
    fn visit(nodes:&mut [ProjectNode],latest:&HashMap<&str,&ProjectNode>,old:&[HashMap<&str,&ProjectNode>],sources:&HashMap<String,String>,stock_sources:&HashMap<&str,&str>,manual:bool,c:&mut Changes){
        for node in nodes{match node{
            ProjectNode::Group{children,..}=>visit(children,latest,old,sources,stock_sources,manual,c),
            ProjectNode::Layer{id,source_id,style_ref,style,visible,..}=>{
                let Some(ProjectNode::Layer{source_id:stock_source,style:stock_style,visible:stock_visible,..})=latest.get(id.as_str()).copied() else{continue};
                // Never repaint a different data binding merely because its layer id matches.
                if sources.get(source_id).map(String::as_str)!=stock_sources.get(stock_source.as_str()).copied()||!sources.contains_key(source_id)||style_ref.is_some(){c.customized+=1;continue;}
                let eligible=manual||old.iter().any(|m|matches!(m.get(id.as_str()).copied(),Some(ProjectNode::Layer{style:prior,..}) if same(style,prior)));
                let vis_eligible=manual||old.iter().any(|m|matches!(m.get(id.as_str()).copied(),Some(ProjectNode::Layer{visible:prior,..}) if visible==prior));
                let mut changed=false;
                if !same(style,stock_style){if eligible{*style=stock_style.clone();changed=true;}else{c.customized+=1;}}
                if visible!=stock_visible&&vis_eligible{*visible=*stock_visible;changed=true;}
                if changed{c.updated+=1;}
            }
        }}
    }
    visit(&mut current.nodes,&latest_nodes,&previous_nodes,&source_alias,&latest_alias,manual,&mut changes);
    // Only newly published layers on already attached configured aliases;
    // never resurrect a user-deleted previously published layer on auto refresh.
    let mut all=HashMap::new();collect(&current.nodes,&mut all);
    let additions=latest.nodes.iter().filter(|n|match n{
        ProjectNode::Layer{id,source_id,..}=>!all.contains_key(id.as_str())&&
            (manual||(!previous_nodes.is_empty()&&previous_nodes.iter().all(|p|!p.contains_key(id.as_str()))))&&
            source_alias.get(source_id).map(String::as_str)==latest_alias.get(source_id.as_str()).copied()&&source_alias.contains_key(source_id),
        _=>false,
    }).cloned().collect::<Vec<_>>();
    changes.added=additions.len();current.nodes.extend(additions);
    changes
}
fn install_assets(s:&Projects,key:&str)->Result<()>{
    if key.starts_with("example-"){
        let root=s.store.prepare_pattern_root(key)?;
        builtin::install(&PatternStore::at(&root)?)?;
    }
    Ok(())
}
fn release()->String{
    use sha2::{Digest,Sha256};
    // The catalog version is a fingerprint of bundled paint definitions,
    // not of the imported source inventory, date, viewport or saved draft.
    let mut hash=Sha256::new();
    for bytes in [include_bytes!("builtin.rs").as_slice(),include_bytes!("builtin_regional_scene.rs"),
        include_bytes!("builtin_urban_style.rs"),include_bytes!("builtin_heritage_style.rs"),include_bytes!("builtin_historical_catalog.rs"),include_bytes!("builtin_global_topo.rs"),
        include_bytes!("../../../examples/scene3d/scene_styles.json"),include_bytes!("../../../examples/scene3d/style.json"),
        include_bytes!("../../../examples/presets/russian-topo.json"),include_bytes!("../../../examples/presets/osm-overview.json"),
        include_bytes!("../../../examples/presets/usgs-civil.json"),include_bytes!("../../../examples/presets/european-topo.json"),
        include_bytes!("../../../examples/presets/historical-civil-catalog.json")]{
        hash.update((bytes.len() as u64).to_le_bytes());hash.update(bytes);
    }
    for (name,bytes) in builtin::bundled_symbols(){hash.update(name.as_bytes());hash.update((bytes.len() as u64).to_le_bytes());hash.update(bytes);}
    hash.finalize().iter().take(6).map(|b|format!("{b:02x}")).collect()
}
fn preview(s:&Projects,key:&str)->ApiResult<Option<(ProjectDraft,ProjectDraft,String,Changes)>>{
    slug(key)?;if !s.store.enabled(){return Err(unavailable());}
    let Ok(Some(stock))=template(&s.base,key) else{return Ok(None)};
    let (mut current,rev)=s.store.read_active_revision(key).map_err(fail)?.ok_or_else(unknown)?;
    let revision=rev.ok_or_else(||bad("saved revision required"))?;
    let changes=merge(&mut current,&stock,&[],true);
    Ok(Some((current,stock,revision,changes)))
}
pub(super) async fn status(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>>{
    history_guard()?;
    let Some((_,_stock,revision,changes))=preview(&s,&k)? else{return Ok(Json(json!({"available":false})))};
    Ok(Json(json!({"available":true,"release":release(),"revision":revision,"changes":changes,"update_available":changes.changed()})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Apply{expected_revision:String,release:String}
pub(super) async fn apply(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<Apply>)->ApiResult<Json<Value>>{
    history_guard()?;
    let Some((draft,stock,revision,changes))=preview(&s,&k)? else{return Err(bad("no bundled style for project"))};
    if r.expected_revision!=revision||r.release!=release(){return Err(revision_conflict());}
    if !changes.changed(){return Ok(Json(json!({"applied":false,"revision":revision})));}
    install_assets(&s,&k).map_err(fail)?;
    let applied=s.activate_checked(&k,draft,false,None,Some(revision),None).await?;
    if s.store.write_builtin_style_baseline(&k,&stock).is_err(){tracing::warn!("builtin style baseline could not be saved");}
    Ok(Json(json!({"applied":true,"revision":applied["revision"],"changes":changes})))
}
/// Always run on rendering-service startup, regardless of the seed/import flag.
/// No new projects are created here. An unrecognized older customized style is
/// kept intact and can be explicitly refreshed from the history dialog.
pub(in crate::server) async fn refresh_existing_builtin_styles(store:ProjectStore,base:Shared){
    if !store.enabled()||!project_history_enabled()||request_guard::public_viewer_enabled(){return;}
    let service=Projects{store,base,snapshots:AsyncMutex::new(LruCache::new(NonZeroUsize::new(RESIDENT).unwrap())),cache_budget:CacheBudget::new(tile_cache::ALL_PROJECT_BYTES),default_project:None};
    let Ok(items)=service.store.active_projects() else{return};
    let legacy=[(false,false,false),(true,false,false),(true,true,false)].into_iter().filter_map(|(a,b,c)|builtin::regional_scene_drafts(&service.base,a,b,c).ok()).collect::<Vec<_>>();
    for (key,_) in items{
        let Ok(Some(stock))=template(&service.base,&key) else{continue};
        let Ok(Some((mut current,Some(revision))))=service.store.read_active_revision(&key) else{continue};
        let baseline=match service.store.builtin_style_baseline(&key){Ok(b)=>b,Err(_)=>{tracing::warn!("builtin style baseline unreadable; skipped automatic refresh");continue;}};
        let old=if let Some(b)=baseline.as_ref(){vec![b]}else if revision.starts_with("1-"){legacy.iter().filter_map(|c|c.iter().find(|(id,_)|id==&key).map(|(_,d)|d)).collect()}else{vec![]};
        // Revision #1 with the exact repository-owned name is the original
        // seeded default, not a subsequent user save. Adopt old default paint
        // even if its release predates the finite legacy templates. Matching
        // configured bindings are still required; custom sources are untouched.
        let initial_stock=baseline.is_none()&&revision.starts_with("1-")&&current.title==stock.title;
        let changes=merge(&mut current,&stock,&old,initial_stock);
        if changes.changed(){
            if install_assets(&service,&key).is_err()||service.activate_checked(&key,current,false,None,Some(revision),None).await.is_err(){tracing::warn!(project=%key,"builtin style update skipped; prior project retained");continue;}
            tracing::info!(project=%key,updated=changes.updated,added=changes.added,"builtin paint updated without importing data");
        }
        if baseline.as_ref().is_none_or(|b|!same(&b.nodes,&stock.nodes))&&service.store.write_builtin_style_baseline(&key,&stock).is_err(){tracing::warn!(project=%key,"builtin style baseline could not be saved");}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn draft(color:[f32;4])->ProjectDraft{
        serde_json::from_value(json!({"title":"Synthetic scene","sources":[{"kind":"configured","id":"forest","layer_id":"forest"},{"kind":"configured","id":"roads","layer_id":"roads"}],"nodes":[{"kind":"layer","id":"forest","title":"Forest","source_id":"forest","style":{"fill":color}},{"kind":"layer","id":"roads","title":"Roads","source_id":"roads","style":{"fill":color}}]})).unwrap()
    }
    fn paint(d:&ProjectDraft,i:usize)->[f32;4]{match &d.nodes[i]{ProjectNode::Layer{style,..}=>style.fill,_=>panic!()}}
    #[test]
    fn auto_refresh_independent_of_data_view_and_custom_paint(){
        let old=draft([0.1,0.2,0.3,1.]);let latest=draft([0.2,0.4,0.6,1.]);let mut current=old.clone();
        current.title="Edited title".into();current.direct_sql=true;current.view=Some(ProjectView{lon:12.,lat:50.,zoom:16});
        current.shared_dem=Some(map_tile_render_gpu::project::SharedDem{path:"elevation.tif".into(),units:"metres".into(),surface_kind:map_tile_render_gpu::engine::oblique_terrain::SurfaceKind::Dtm,allow_approximate_grounding:false});
        current.sources.push(ProjectSource::Asset{id:"custom".into(),path:"store:custom.geojson".into(),elevation:None,vector_layer:None});
        if let ProjectNode::Layer{style,..}=&mut current.nodes[1]{style.fill=[0.8,0.7,0.6,1.];}
        let before=serde_json::to_value(&current).unwrap();let changes=merge(&mut current,&latest,&[&old],false);
        assert_eq!(changes.updated,1);assert_eq!(changes.customized,1);assert_eq!(paint(&current,0),paint(&latest,0));assert_eq!(paint(&current,1),[0.8,0.7,0.6,1.]);
        let after=serde_json::to_value(&current).unwrap();for key in ["title","view","direct_sql","shared_dem","sources"]{assert_eq!(before[key],after[key]);}
        assert!(!merge(&mut current,&latest,&[&latest],false).changed());
        assert_eq!(merge(&mut current,&latest,&[],true).updated,1);
        assert_eq!(paint(&current,1),paint(&latest,1));
    }
    #[test]
    fn custom_rebinding_removed_layer_and_linked_styles_are_protected(){
        let old=draft([0.1,0.2,0.3,1.]);let latest=draft([0.2,0.4,0.6,1.]);let mut current=old.clone();
        current.nodes.remove(1);current.sources[0]=ProjectSource::Configured{id:"forest".into(),layer_id:"another-forest".into()};
        assert!(!merge(&mut current,&latest,&[&old],false).changed());assert_eq!(current.nodes.len(),1);
        assert_eq!(merge(&mut current,&latest,&[],true).added,1);assert_eq!(paint(&current,0),paint(&old,0));
        current.sources[0]=old.sources[0].clone();if let ProjectNode::Layer{style_ref,..}=&mut current.nodes[0]{*style_ref=Some("user-style".into());}
        assert!(!merge(&mut current,&latest,&[],true).changed());
    }
}
