//! Read-only local operator feature inspection; no arbitrary source selectors.
use super::*;
use geojson::Feature;
use serde_json::{json,Value};

const DEFAULT_COLUMNS:&str="name,category,class,kind,ref,osm_id,ele,ELEV,highway,building,natural,waterway";
fn columns()->Vec<String>{
    let raw=std::env::var("MAP_FEATURE_INFO_COLUMNS").unwrap_or_else(|_|DEFAULT_COLUMNS.into());
    if raw.len()>1024{return vec![];}
    let mut out=Vec::new();for c in raw.split(',').map(str::trim).filter(|c|!c.is_empty()){
        let mut chars=c.chars();if !matches!(chars.next(),Some(x) if x.is_ascii_alphabetic()||x=='_')||c.len()>63||!chars.all(|x|x.is_ascii_alphanumeric()||x=='_') {return vec![];}
        if !out.iter().any(|a|a==c){out.push(c.to_owned());}if out.len()>16{return vec![];}
    }out
}
fn base_queryable(l:&Layer)->bool{
    !request_guard::public_viewer_enabled() && !columns().is_empty() && l.cfg.visible && l.cfg.opacity>0.
      && !matches!(l.cfg.kind,Kind::Raster|Kind::Hillshade) && l.cfg.style.spatial_mask.is_none()
}
pub(super) fn attributes_queryable(l:&Layer)->bool{base_queryable(l)&&(l.scene.is_some()||l.catalog_leaf.is_some()&&l.overlay.is_none())}
fn possible(l:&Layer,z:u8,shared:bool)->bool{l.scene.as_ref().map_or_else(||l.cfg.style.inspection_possible(z,None,shared),|s|s.inspection_possible(&l.cfg.style,z,shared))}
pub(super) fn queryable(l:&Layer)->bool{
    base_queryable(l) && (l.scene.is_some()||l.dsn.is_some()||l.cfg.source_store.is_some()) && (l.cfg.min_zoom..=l.cfg.max_zoom).any(|z|possible(l,z,false))
}
fn available(l:&Layer,z:u8,scale:f64,shared:bool)->bool{queryable(l)&&(l.cfg.min_zoom..=l.cfg.max_zoom).contains(&z)&&l.cfg.scale_range().includes(scale)&&possible(l,z,shared)}
fn feature(l:&Layer,mut item:Feature)->Value{
    item.id=None;item.foreign_members=None;let mut value=serde_json::to_value(item).unwrap_or_else(|_|json!({"type":"Feature","geometry":null,"properties":{}}));
    value["layer_id"]=json!(l.cfg.id);value["layer_title"]=json!(l.cfg.title);value
}
fn response(value:Value,format:&str)->ApiResult<Response>{
    let data=serde_json::to_vec(&value).map_err(|_|bad("invalid inspector response"))?;
    if data.len()>2*1024*1024{return Err(bad("inspector response exceeds byte budget; reduce feature count"));}
    Ok(([(header::CONTENT_TYPE,if format=="application/geo+json"{"application/geo+json"}else{"application/json"}),(header::CACHE_CONTROL,"no-store")],data).into_response())
}
#[allow(clippy::too_many_arguments)]
pub(super) async fn hit(app:&Shared,ids:&[String],z:u8,scale:f64,xy:[f64;2],resolution:[f64;2],tolerance:f64,limit:usize,shared:bool,format:&str)->ApiResult<Response>{
    if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"feature information is disabled in public viewer".into()));}
    if !xy.iter().all(|v|v.is_finite()&&v.abs()<=map_tile_render_gpu::tile::ORIGIN+0.001)||!resolution.iter().all(|v|v.is_finite()&&*v>0.){return Err(bad("invalid map pixel"));}
    let mut permit=app.permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"renderer busy; retry".into()))?;
    let cols=columns();let mut result=Vec::new();let mut skipped=Vec::new();
    for id in ids.iter().rev(){
        let idx=*app.ids.get(id).ok_or_else(||bad("unknown query layer"))?;let l=&app.layers[idx];
        if !available(l,z,scale,shared){skipped.push(id.clone());continue;}
        let style=l.cfg.style.clone();let local=l.scene.clone();let overlay=l.overlay.clone();let dynamic=if local.is_some(){None}else{
            // Same indexed bbox predicate and saved filter as the render path;
            // no caller SQL or table name. Bounded query around pointer only.
            let padding=map_tile_render_gpu::generalization::metres_per_px(z)*128.;
            let [x,y]=xy;let dx=resolution[0]*tolerance+padding;let dy=resolution[1]*tolerance+padding;
            let o=map_tile_render_gpu::tile::ORIGIN;
            let lo=map_tile_render_gpu::tile::unproject([(x-dx).max(-o),(y-dy).max(-o)]);let hi=map_tile_render_gpu::tile::unproject([(x+dx).min(o),(y+dy).min(o)]);
            let bbox=[lo[0].max(-180.),lo[1].max(-85.05112878),hi[0].min(180.),hi[1].min(85.05112878)];
            Some(source_cache::fetch(app,idx,bbox,style.feature_zoom.as_ref().map(|r|(r,z)),None).await?)
        };
        let remaining=limit-result.len();let c=cols.clone();
        let (hits,returned)=tokio::task::spawn_blocking(move||->Result<_>{let scene=match local{Some(scene)=>scene,None=>Arc::new(super::merge_drawing_scene(Scene::new(dynamic.context("missing inspector source")?)?,overlay.as_ref())?)};let hits=scene.inspect_at(&style,z,xy,resolution,tolerance,&c,remaining,shared)?;Ok((hits,permit))}).await.map_err(|e|fail(e.into()))?.map_err(fail)?;permit=returned;
        result.extend(hits.into_iter().map(|f|feature(l,f)));if result.len()>=limit{break;}
    }
    response(json!({"type":"FeatureCollection","features":result,"skipped_layers":skipped,"query_mode":"geometry","coordinate_crs":"EPSG:4326","source_zoom":z,"columns":cols,"shared_points_excluded":shared}),format)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Page{#[serde(default)]offset:u32,#[serde(default="default_limit")]limit:u32}
fn default_limit()->u32{20}
pub(super) async fn page(app:Shared,id:String,q:Page)->ApiResult<Response>{
    if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"attribute table is disabled in public viewer".into()));}
    if q.offset>10_000 || !(1..=50).contains(&q.limit){return Err(bad("page must have offset 0..10000 and limit 1..50"));}
    let idx=*app.ids.get(&id).ok_or_else(||ApiError(StatusCode::NOT_FOUND,"unknown layer".into()))?;let l=&app.layers[idx];
    if !attributes_queryable(l){return Err(bad("layer attributes are not queryable"));}let cols=columns();
    let _permit=app.permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"renderer busy; retry".into()))?;
    let (items,has_more)=if let Some(scene)=&l.scene{let scene=scene.clone();let cols=cols.clone();let offset=q.offset as usize;let limit=q.limit as usize;tokio::task::spawn_blocking(move||{let _permit=_permit;scene.inspect_page(&cols,offset,limit)}).await.map_err(|e|fail(e.into()))?.map_err(fail)?}
    else if let Some(binding)=&l.catalog_leaf{catalog::inspect_page(&app.catalog,binding,&cols,q.offset,q.limit).await.map_err(fail)?}else{return Err(bad("attribute pagination requires a configured catalog source"));};
    response(json!({"type":"FeatureCollection","features":items.into_iter().map(|f|feature(l,f)).collect::<Vec<_>>(),"columns":cols,"offset":q.offset,"limit":q.limit,"has_more":has_more,"scope":"saved_layer_filter_all_scales","coordinate_crs":"EPSG:4326"}),"application/json")
}
pub(super) async fn root_page(State(app):State<Shared>,AxPath(id):AxPath<String>,Query(q):Query<Page>)->ApiResult<Response>{page(app,id,q).await}
