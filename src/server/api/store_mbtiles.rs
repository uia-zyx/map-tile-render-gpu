//! Inspect only the explicitly selected authorized shared archive; never browse
//! SQLite metadata for every file or accept raw host paths from HTTP.
use super::*;
use serde_json::json;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InspectQuery{path:String}
pub(super) async fn inspect(method:axum::http::Method,headers:axum::http::HeaderMap,Query(query):Query<InspectQuery>)->ApiResult<Response>{
    if request_guard::public_viewer_enabled()||!request_guard::same_origin(&headers){return Err(ApiError(StatusCode::FORBIDDEN,"shared archive inspection is local operator only".into()))}
    if method!=axum::http::Method::GET{return Err(ApiError(StatusCode::METHOD_NOT_ALLOWED,"select a shared archive".into()))}
    if query.path.len()>1030||!query.path.to_ascii_lowercase().ends_with(".mbtiles"){return Err(bad("select a shared MBTiles file"))}
    let path=map_tile_render_gpu::project::resolve_shared_store_layer(&query.path).map_err(|_|bad("shared MBTiles file unavailable"))?;
    let result=vector_mbtiles::discover(&path).await.map_err(|_|bad("invalid or unsupported indexed MBTiles archive"))?;
    let payload=match result{
        vector_mbtiles::ArchiveDiscovery::Raster{metadata:m,..}=>json!({"kind":"raster","format":m.format,"tile_size":m.tile_size,"min_zoom":m.min_zoom,"max_zoom":m.max_zoom,"bounds":m.bounds}),
        vector_mbtiles::ArchiveDiscovery::Vector{layers,..}=>{
            let mut ids=std::collections::BTreeSet::new();
            let mut result=Vec::new();
            for s in layers{
                if !ids.insert(s.layer.clone()){return Err(bad("ambiguous vector MBTiles layer names"))}
                let m=s.metadata.ok_or_else(||bad("missing vector MBTiles metadata"))?;
                result.push(json!({"id":s.layer,"fields":m.fields,"min_zoom":m.min_zoom,"max_zoom":m.max_zoom,"bounds":m.bounds}));
            }
            json!({"kind":"vector","layers":result})
        }
    };
    Ok(([(header::CACHE_CONTROL,"no-store")],Json(payload)).into_response())
}
