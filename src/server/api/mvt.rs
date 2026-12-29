//! Read-only, opt-in geometry-only Mapbox Vector Tile endpoint. Basic saved
//! styles only; server-side masks/symbol selection are not silently bypassed.
use super::*;

pub(super) fn enabled() -> bool {
    std::env::var("MAP_MVT_ENABLE").as_deref() == Ok("1")
}
pub(super) fn supported(l: &Layer) -> bool {
    if l.overlay.is_some(){return false;}
    enabled()
        && !matches!(l.cfg.kind, Kind::Raster | Kind::Hillshade)
        && l.cfg.vector_mbtiles.as_ref().is_none_or(|m|!m.full_features&&super::native_mvt::available())
        && l.cfg.visible
        && l.cfg.opacity > 0.
        && l.cfg.blend_mode.is_normal()
        && l.cfg.style.mvt_supported(l.cfg.min_zoom)
}

fn ordinary_archive(l:&Layer)->bool{l.cfg.vector_mbtiles.as_ref().is_some_and(|s|!s.full_features)}
async fn archive_data(l:&Layer,t:Tile)->ApiResult<geojson::GeoJson>{
 let settings=l.cfg.vector_mbtiles.as_ref().ok_or_else(||bad("missing vector MBTiles source"))?;
 let path=l.cfg.path.as_ref().ok_or_else(||bad("missing vector MBTiles source"))?;
 vector_mbtiles::fetch(path,settings,t,t.lonlat_bounds(sources::MVT_BUFFER_PX),l.cfg.style.feature_zoom.as_ref()).await.map_err(fail)
}
fn archive_revision(l:&Layer)->ApiResult<()>{
 if ordinary_archive(l){
  let settings=l.cfg.vector_mbtiles.as_ref().expect("checked archive");
  let path=l.cfg.path.as_ref().ok_or_else(||bad("missing vector MBTiles source"))?;
  vector_mbtiles::verify_revision(path,settings).map_err(fail)?;
 }
 Ok(())
}

pub(super) fn vector_metadata(s:&Shared,id:&str,prefix:&str,headers:&axum::http::HeaderMap)->ApiResult<Json<serde_json::Value>>{
 let idx=*s.ids.get(id).ok_or_else(||ApiError(StatusCode::NOT_FOUND,"unknown layer".into()))?;
 let l=&s.layers[idx];if !ordinary_archive(l)||!supported(l){return Err(bad("vector MBTiles native MVT profile unavailable"));}
 archive_revision(l)?;
 let cfg=&l.cfg;let meta=cfg.vector_mbtiles.as_ref().and_then(|v|v.metadata.as_ref()).ok_or_else(||bad("missing vector MBTiles metadata"))?;
 let origin=discovery::origin(headers)?;
 let mut doc=serde_json::json!({"tilejson":"3.0.0","scheme":"xyz","format":"pbf","name":cfg.title,"tiles":[format!("{origin}{prefix}/mvt/{id}/{{z}}/{{x}}/{{y}}.pbf")],"tileSize":256,"minzoom":cfg.min_zoom,"maxzoom":cfg.max_zoom,"vector_layers":[{"id":"data","fields":{},"minzoom":cfg.min_zoom,"maxzoom":cfg.max_zoom}],"attribution":s.attribution.as_deref().unwrap_or("")});
 if let Some(bounds)=meta.bounds{doc["bounds"]=serde_json::json!(bounds);}
 Ok(Json(doc))
}
pub(super) async fn vector_tilejson(State(s):State<Shared>,AxPath(id):AxPath<String>,headers:axum::http::HeaderMap)->ApiResult<Response>{Ok(([(header::CACHE_CONTROL,"no-store")],vector_metadata(&s,&id,"",&headers)?).into_response())}

fn response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/vnd.mapbox-vector-tile"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response()
}

pub(super) async fn tile(
    State(app): State<Shared>,
    AxPath((id, z, x, y)): AxPath<(String, u8, u32, String)>,
) -> ApiResult<Response> {
    if !enabled() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "geometry-only MVT disabled by operator".into(),
        ));
    }
    let y = y
        .strip_suffix(".pbf")
        .ok_or_else(|| bad("MVT tile must end with .pbf"))?
        .parse::<u32>()
        .map_err(bad)?;
    let t = Tile::new(z, x, y).map_err(bad)?;
    let idx = *app
        .ids
        .get(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "unknown layer".into()))?;
    let layer = &app.layers[idx];
    if layer.dsn.is_some()&&super::tegola_live::selected(&app){return Err(bad("active Tegola project uses its common raw MVT endpoint; do not re-encode child tiles"));}
    if !supported(layer) {
        return Err(bad("layer is not supported by the geometry-only MVT profile; use PNG or a compatible saved style"));
    }
    if z < layer.cfg.min_zoom
        || z > layer.cfg.max_zoom
        || !layer
            .cfg
            .scale_range()
            .includes(super::scale_visibility::xyz(z))
    {
        return Ok(response(Vec::new()));
    }
    // Share existing global render admission; keep the permit across source,
    // parsing and encoder work. In-flight blocking parsing owns its permit
    // even if the request is canceled.
    let permit = app.permits.clone().try_acquire_owned().map_err(|_| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "renderer busy; retry".into(),
        )
    })?;
    if ordinary_archive(layer){
        let data=archive_data(layer,t).await?;
        let style=layer.cfg.style.clone();let deadline=Instant::now()+Duration::from_secs(12);
        // Keep the existing individual geometry-only "data" layer contract,
        // with no feature IDs/attributes and no GDAL staging process.
        let bytes=tokio::task::spawn_blocking(move||->Result<_>{
            let _permit=permit;
            let scene=Scene::new(data)?;
            let projected=scene.mvt_geometry_projected(t,&style,&[])?;
            let mut budget=super::native_mvt::Budget::default();
            let encoded=super::native_mvt::encode_layer("data",t,projected,&mut budget,deadline)?;
            super::native_mvt::encode_tile(vec![encoded])
        }).await.map_err(|e|fail(e.into()))?.map_err(|_|bad("vector MBTiles MVT geometry or encoding budget exceeded; use PNG"))?;
        archive_revision(layer)?;
        return Ok(response(bytes));
    }
    let local = layer.scene.clone();
    let dynamic = if local.is_none() {
        let bbox = t.lonlat_bounds(sources::MVT_BUFFER_PX);
        Some(
            source_cache::fetch_with_tile(
                &app,
                idx,
                bbox,
                layer.cfg.style.feature_zoom.as_ref().map(|r| (r, z)),
                None,t,
            )
            .await?,
        )
    } else {
        None
    };
    let style = layer.cfg.style.clone();
    let (geojson, _permit) = tokio::task::spawn_blocking(move || -> Result<_> {
        let scene = match local {
            Some(scene) => scene,
            None => Arc::new(Scene::new(dynamic.context("missing dynamic MVT source")?)?),
        };
        let geometry = scene.mvt_geometry(t, &style)?;
        Ok((geometry, permit))
    })
    .await
    .map_err(|e| fail(e.into()))?
    .map_err(fail)?;
    let bytes = sources::encode_mvt(t, &geojson).await.map_err(fail)?;
    Ok(response(bytes))
}


const MAX_AGGREGATE_LAYERS:usize=16;
use std::{collections::{BTreeMap,BTreeSet},time::{Duration,Instant}};
type AllowedFields=BTreeMap<String,Vec<String>>;
static FIELD_CONFIG:OnceLock<Option<AllowedFields>>=OnceLock::new();
fn allowed_fields()->Option<&'static AllowedFields>{
    FIELD_CONFIG.get_or_init(||{
        let text=std::env::var("MAP_MVT_AGGREGATE_FIELDS_JSON").ok().filter(|v|!v.trim().is_empty()).unwrap_or_else(||"{}".into());
        if text.len()>16*1024{return None;}
        let map:AllowedFields=serde_json::from_str(&text).ok()?;
        let valid=|s:&str|!s.is_empty()&&s.len()<=128&&!s.chars().any(char::is_control);
        let scoped=|id:&str|{let parts=id.split('/').collect::<Vec<_>>();match parts.as_slice(){["global",layer]=>valid(layer),["project",project,layer]=>valid(project)&&valid(layer),_=>false}};
        if map.len()>128||map.iter().any(|(id,fields)|!scoped(id)||fields.len()>32||fields.iter().any(|f|!valid(f))||fields.iter().collect::<BTreeSet<_>>().len()!=fields.len()){return None;}
        Some(map)
    }).as_ref()
}
pub(super) fn aggregate_enabled()->bool{enabled()&&super::native_mvt::available()&&allowed_fields().is_some()}
pub(super) fn aggregate_supported(l:&Layer)->bool{
    aggregate_enabled()&&supported(l)&&(l.cfg.min_zoom..=l.cfg.max_zoom).all(|z|l.cfg.style.query_padding_for_zoom(z)<=sources::MVT_BUFFER_PX)
}
fn source_layer(id:&str)->String{
    use std::fmt::Write;let mut result=String::from("l_");
    for byte in id.bytes(){let _=write!(result,"{byte:02x}");}result
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AggregateQuery{layers:String,rev:Option<String>}
// `rev` is only a browser URL identity for source refresh. It must never enter
// source selection, SQL, authorization, geometry, or server cache keys.
fn valid_client_revision(rev:&str)->bool{
    !rev.is_empty()&&rev.len()<=128&&rev.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b':'|b'-'|b'_'|b'.'))
}
pub(super) async fn aggregate(
    State(app):State<Shared>,
    AxPath((z,x,y)):AxPath<(u8,u32,String)>,
    Query(query):Query<AggregateQuery>,
)->ApiResult<Response>{
    if !enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"aggregate MVT disabled by operator".into()));}
    if !aggregate_enabled(){return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE,"native aggregate MVT unavailable".into()));}
    let y=y.strip_suffix(".pbf").ok_or_else(||bad("MVT tile must end with .pbf"))?.parse::<u32>().map_err(bad)?;
    let t=Tile::new(z,x,y).map_err(bad)?;
    if query.rev.as_deref().is_some_and(|rev|!valid_client_revision(rev)){return Err(bad("invalid aggregate MVT client revision"));}
    if query.layers.len()>4096{return Err(bad("aggregate MVT layer selection too large"));}
    let ids=query.layers.split(',').collect::<Vec<_>>();
    if ids.is_empty()||ids.len()>MAX_AGGREGATE_LAYERS||ids.iter().any(|v|v.is_empty())||ids.iter().collect::<BTreeSet<_>>().len()!=ids.len(){return Err(bad("select 1–16 distinct aggregate MVT layers"));}
    let indices=ids.iter().map(|id|app.ids.get(*id).copied().ok_or_else(||ApiError(StatusCode::NOT_FOUND,"unknown aggregate MVT layer".into()))).collect::<ApiResult<Vec<_>>>()?;
    if super::tegola_live::selected(&app)&&indices.iter().any(|&i|app.layers[i].dsn.is_some()){return Err(bad("active Tegola project uses its common raw MVT endpoint; do not re-encode child tiles"));}
    for &idx in &indices{if !aggregate_supported(&app.layers[idx]){return Err(bad(format!("selected layer {} is not supported by aggregate MVT; use PNG or a compatible saved style",app.layers[idx].cfg.id)));}}
    let permit=Arc::new(app.permits.clone().try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"renderer busy; retry".into()))?);
    let deadline=Instant::now()+Duration::from_secs(12);
    type Key=([u8;32],[u8;32],Option<u64>,Option<sources::ZoomSelection>);
    let key=|idx:usize|if ordinary_archive(&app.layers[idx]){None}else{app.source_identities[idx].map(|v|(v.source,v.filter,app.layers[idx].cfg.postgis_simplify_m.map(f64::to_bits),sources::zoom_selection(app.layers[idx].cfg.style.feature_zoom.as_ref().map(|r|(r,z)))))};
    let mut remaining:HashMap<Key,usize>=HashMap::new();
    for &idx in &indices{if let Some(k)=key(idx){*remaining.entry(k).or_default()+=1;}}
    let mut scenes:HashMap<Key,Arc<Scene>>=HashMap::new();
    let mut output=Vec::new();let mut budget=super::native_mvt::Budget::default();
    for &idx in &indices{
        if Instant::now()>=deadline{return Err(bad("aggregate MVT deadline exceeded"));}
        let layer=&app.layers[idx];let name=source_layer(&layer.cfg.id);
        // Keep named empty layers so source-layer identity and order remain
        // stable on zoom/scale changes. No unsupported selected layer is
        // silently omitted; only ordinary saved visibility gates apply.
        if !(layer.cfg.min_zoom..=layer.cfg.max_zoom).contains(&z)||!layer.cfg.scale_range().includes(super::scale_visibility::xyz(z)){
            output.push(geozero::mvt::tile::Layer{version:2,name,features:Vec::new(),keys:Vec::new(),values:Vec::new(),extent:Some(4096)});continue;
        }
        let k=key(idx);
        let scene=if let Some(local)=&layer.scene{local.clone()}else if let Some(existing)=k.as_ref().and_then(|k|scenes.get(k)){existing.clone()}else{
            let bbox=t.lonlat_bounds(sources::MVT_BUFFER_PX);
            let data=if ordinary_archive(layer){archive_data(layer,t).await?}else{source_cache::fetch_with_tile(&app,idx,bbox,layer.cfg.style.feature_zoom.as_ref().map(|r|(r,z)),None,t).await?};
            let lease=permit.clone();
            let built=tokio::task::spawn_blocking(move||{let _lease=lease;Scene::new(data).map(Arc::new)}).await.map_err(|e|fail(e.into()))?.map_err(fail)?;
            if let Some(k)=k.as_ref(){if remaining.get(k).copied().unwrap_or(0)>1{scenes.insert(k.clone(),built.clone());}}
            built
        };
        if let Some(k)=k{if let Some(n)=remaining.get_mut(&k){*n-=1;if *n==0{scenes.remove(&k);}}}
        let style=layer.cfg.style.clone();
        let scope=app.project_slug.as_ref().map(|p|format!("project/{p}/{}",layer.cfg.id)).unwrap_or_else(||format!("global/{}",layer.cfg.id));
        let mut fields=if request_guard::public_viewer_enabled(){Vec::new()}else{allowed_fields().and_then(|m|m.get(&scope)).cloned().unwrap_or_default()};
        if let Some(settings)=&layer.cfg.vector_mbtiles{fields.retain(|key|settings.fields.contains(key));}
        let lease=permit.clone();
        let result=tokio::task::spawn_blocking(move||->Result<_>{
            let _lease=lease;
            let data=scene.mvt_geometry_projected(t,&style,&fields)?;
            let l=super::native_mvt::encode_layer(&name,t,data,&mut budget,deadline)?;
            Ok((l,budget))
        }).await.map_err(|e|fail(e.into()))?.map_err(|_|bad("aggregate MVT geometry, attribute or encoding budget exceeded; use PNG or zoom in"))?;
        archive_revision(layer)?;
        output.push(result.0);budget=result.1;
    }
    let bytes=super::native_mvt::encode_tile(output).map_err(|_|bad("aggregate MVT output exceeds byte budget"))?;
    // Check every participating archive once more after assembling the
    // complete response so a change during another layer's encode cannot
    // publish a mixed-revision aggregate.
    for idx in indices{
        let l=&app.layers[idx];
        if (l.cfg.min_zoom..=l.cfg.max_zoom).contains(&z)&&l.cfg.scale_range().includes(super::scale_visibility::xyz(z)){archive_revision(l)?;}
    }
    Ok(response(bytes))
}
