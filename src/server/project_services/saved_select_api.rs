//! Private, bounded metadata preflight for a user-authored spatial SELECT.
//! This endpoint does not register a source until the immutable query binding
//! and cache compiler are connected; the response explicitly reports that.
use super::*;
use super::saved_select::{self,GeometryContract};
use std::collections::{BTreeMap,BTreeSet};
use sha2::{Sha256,Digest};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ValidateRequest{
    source_id:String,
    sql:String,
    geometry:GeometryContract,
}
pub(super) fn enabled()->bool{
    !request_guard::public_viewer_enabled()&&std::env::var("MAP_SAVED_SQL").as_deref()==Ok("1")
}
pub(super) async fn validate(State(s):State<Service>,AxPath(k):AxPath<String>,Json(req):Json<ValidateRequest>)->ApiResult<Response>{
    if !enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"saved SELECT validation disabled".into()));}
    let app=s.get(&k).await?;
    // Only the catalog's registered connection/table aliases are authorized.
    // Never use a caller-provided DSN, role, schema or arbitrary relation.
    let catalog=app.catalog.public_manifest();
    let source=catalog["sources"].as_array().and_then(|rows|rows.iter().find(|r|r["id"].as_str()==Some(req.source_id.as_str()))).ok_or_else(||bad("unknown registered query source"))?;
    let tables:Vec<catalog::TableRef>=serde_json::from_value(source["tables"].clone()).map_err(|_|bad("registered table metadata unavailable"))?;
    let first=tables.first().ok_or_else(||bad("query source has no registered tables"))?;
    let binding=app.catalog.project_binding(&req.source_id,&first.id,None).map_err(|_|bad("invalid query source authority"))?;
    let dsn=app.catalog.leaf_dsn(&binding).map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"query source connection unavailable".into()))?;
    let allowed=tables.iter().map(|t|(t.schema.clone(),t.table.clone())).collect::<BTreeSet<_>>();
    // Source revisions are operator attestations, never supplied by this API.
    let mut revision=None;
    for l in &app.layers{
        if l.catalog_leaf.as_ref().is_some_and(|b|b.source_id()==req.source_id)&&source_cache::managed_regional_candidate(l){
            let generation=source_cache::managed_regional_generation(l).ok_or_else(||bad("managed source generation is stale or unverified"))?;
            if revision.as_ref().is_some_and(|r|r!=&generation){return Err(bad("ambiguous managed source generation"))}
            revision=Some(generation);
        }
    }
    let raw=std::env::var("MAP_TEGOLA_EXTERNAL_REVISIONS_JSON").unwrap_or_else(|_|"{}".into());
    if raw.len()>16*1024{return Err(bad("invalid source revision policy"))}
    let revisions:BTreeMap<String,String>=serde_json::from_str(&raw).map_err(|_|bad("invalid source revision policy"))?;
    let revision=revision.or_else(||revisions.get(&req.source_id).cloned()).ok_or_else(||bad("immutable source revision required"))?;
    let contract=saved_select::compile_select(&req.sql,&allowed,"public").map_err(|_|bad("SELECT is outside the authorized read-only spatial query profile"))?;
    req.geometry.validate().map_err(|_|bad("invalid geometry or scalar output contract"))?;
    let hash=Sha256::digest(serde_json::to_vec(&(&req.source_id,&dsn)).map_err(|_|bad("query source identity unavailable"))?);
    let scope=hash.iter().map(|v|format!("{v:02x}")).collect::<String>();
    let result=tokio::time::timeout(std::time::Duration::from_secs(8),async{
        let (mut client,connection)=tokio_postgres::connect(&dsn,tokio_postgres::NoTls).await?;
        let task=tokio::spawn(connection);
        struct Stop(tokio::task::JoinHandle<std::result::Result<(),tokio_postgres::Error>>);
        impl Drop for Stop{fn drop(&mut self){self.0.abort();}}
        let _stop=Stop(task);
        let value=saved_select::metadata::verify_select(&mut client,&contract,&req.geometry,&scope,&revision,"public").await?;
        // Compile the actual Tegola token-safe wrapper now, but do not
        // submit a row query or expose SQL text in this preflight response.
        req.geometry.tile_sql(&contract,&value.postgis_schema)?;
        Ok::<_,anyhow::Error>(value)
    }).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"query metadata deadline exceeded".into()))?
       .map_err(|_|bad("query metadata, source role, or typed output could not be verified"))?;
    Ok(no_store(Json(json!({"validated":true,"saved":false,"render_ready":false,"source_id":req.source_id,
        "source_fingerprint":result.source_fingerprint,"data_revision":result.data_revision,
        "geometry":req.geometry,"fields":result.fields,"profile":"readonly_spatial_select_v1",
        "next":"query_source_binding_required"})).into_response()))
}
