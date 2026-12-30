//! Private, bounded metadata preflight for a user-authored spatial SELECT.
//! This endpoint does not register a source until the immutable query binding
//! and cache compiler are connected; the response explicitly reports that.
use super::*;
use super::saved_select::{self,GeometryContract};
use std::collections::{BTreeMap,BTreeSet};
use sha2::{Sha256,Digest};
use serde::Deserialize;

#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ValidateRequest{
    pub(in crate::server) source_id:String,
    pub(in crate::server) sql:String,
    pub(in crate::server) geometry:GeometryContract,
}
pub(super) fn enabled()->bool{
    !request_guard::public_viewer_enabled()&&std::env::var("MAP_SAVED_SQL").as_deref()==Ok("1")
}
pub(super) async fn validate(State(s):State<Service>,AxPath(k):AxPath<String>,Json(req):Json<ValidateRequest>)->ApiResult<Response>{
    if !enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"saved SELECT validation disabled".into()));}
    let app=s.get(&k).await?;
    let result=verify_request(&app,&req).await?;
    Ok(no_store(Json(json!({"validated":true,"saved":false,"render_ready":false,"source_id":req.source_id,
        "source_fingerprint":result.verified.source_fingerprint,"data_revision":result.verified.data_revision,
        "geometry":req.geometry,"fields":result.verified.fields,"profile":"readonly_spatial_select_v1",
        "next":"query_source_binding_required"})).into_response()))
}
pub(super) struct VerifiedQuery {
 pub(super) verified:saved_select::metadata::VerifiedSelect,
 pub(super) contract:saved_select::SelectContract,
 pub(super) dsn:String,
}
pub(super) async fn verify_request(app:&App,req:&ValidateRequest)->ApiResult<VerifiedQuery>{
    verify_request_mode(app,req,app.direct_sql).await
}
pub(super) async fn verify_request_mode(app:&App,req:&ValidateRequest,direct_sql:bool)->ApiResult<VerifiedQuery>{
    if !enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"saved SELECT validation disabled".into()));}
    let (dsn,contract,revision)=resolve_authority_mode(app,req,direct_sql)?;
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
    Ok(VerifiedQuery{verified:result,contract,dsn})
}

// This marker attests only a metadata-verified live SQL binding, never a
// reusable cache generation. Both saved cache verification and the producer
// compiler reject it even if entered into an operator revision map.
const LIVE_QUERY_REVISION:&str="direct-live-v1";
pub(super) fn resolve_authority_mode(app:&App,req:&ValidateRequest,direct_sql:bool)->ApiResult<(String,saved_select::SelectContract,String)>{
    if !enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"saved SELECT validation disabled".into()));}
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
    for l in app.layers.iter().filter(|_|!direct_sql){
        if l.catalog_leaf.as_ref().is_some_and(|b|b.source_id()==req.source_id)&&source_cache::managed_regional_candidate(l){
            let generation=source_cache::managed_regional_generation(l).ok_or_else(||bad("managed source generation is stale or unverified"))?;
            if revision.as_ref().is_some_and(|r|r!=&generation){return Err(bad("ambiguous managed source generation"))}
            revision=Some(generation);
        }
    }
    let raw=std::env::var("MAP_TEGOLA_EXTERNAL_REVISIONS_JSON").unwrap_or_else(|_|"{}".into());
    if raw.len()>16*1024{return Err(bad("invalid source revision policy"))}
    let revisions:BTreeMap<String,String>=serde_json::from_str(&raw).map_err(|_|bad("invalid source revision policy"))?;
    let revision=revision.or_else(||revisions.get(&req.source_id).cloned().filter(|r|r!=LIVE_QUERY_REVISION))
        .or_else(||direct_sql.then(||LIVE_QUERY_REVISION.to_owned())).ok_or_else(||bad("immutable source revision required in cached Tegola mode"))?;
    let contract=saved_select::compile_select(&req.sql,&allowed,"public").map_err(|_|bad("SELECT is outside the authorized read-only spatial query profile"))?;
    req.geometry.validate().map_err(|_|bad("invalid geometry or scalar output contract"))?;
    Ok((dsn,contract,revision))
}

#[derive(Clone)]
pub(in crate::server) struct SavedQueryBinding{
 pub(in crate::server) request:ValidateRequest,
 pub(in crate::server) fingerprint:String,
 pub(in crate::server) data_revision:String,
 pub(in crate::server) filter:Option<FilterExpr>,
}
impl SavedQueryBinding{
 pub(in crate::server) fn source_id(&self)->&str{&self.request.source_id}
 pub(in crate::server) fn verify_saved_revision(&self)->bool{
  enabled()&&self.data_revision!=LIVE_QUERY_REVISION&&tegola_compile::external_revisions().ok().and_then(|v|v.get(self.source_id()).cloned()).as_deref()==Some(self.data_revision.as_str())
 }
 pub(in crate::server) fn verify_mode(&self,direct_sql:bool)->bool{
  self.verify_saved_revision()||(direct_sql&&enabled()&&self.data_revision==LIVE_QUERY_REVISION)
 }
}

/// Re-verify the registered read-only authority before each direct saved-query
/// fetch. No user-authored raw SQL is sent, and no data/cache generation is
/// created by this request.
pub(in crate::server) async fn direct_fetch(app:&App,binding:&SavedQueryBinding,bbox:[f64;4])->Result<sources::PostgisTileData>{
    use map_tile_render_gpu::source_failure::{SourceFailure,SourceFailureKind,DriverPhase,driver_failure};
    ensure!(app.direct_sql&&binding.verify_mode(true),"direct query authority unavailable");
    let (dsn,contract,revision)=resolve_authority_mode(app,&binding.request,true).map_err(|_|anyhow!("direct query authority unavailable"))?;
    ensure!(revision==binding.data_revision,"saved query source revision differs");
    let scope=Sha256::digest(serde_json::to_vec(&(&binding.request.source_id,&dsn))?).iter().map(|b|format!("{b:02x}")).collect::<String>();
    tokio::time::timeout(std::time::Duration::from_secs(14),async{
        let (mut client,connection)=tokio_postgres::connect(&dsn,tokio_postgres::NoTls).await.map_err(|e|driver_failure(e,DriverPhase::Connect,"direct query connection unavailable"))?;
        let task=tokio::spawn(connection);
        struct Stop(tokio::task::JoinHandle<std::result::Result<(),tokio_postgres::Error>>);
        impl Drop for Stop{fn drop(&mut self){self.0.abort();}}
        let _stop=Stop(task);
        let verified=saved_select::metadata::verify_select(&mut client,&contract,&binding.request.geometry,&scope,&revision,"public").await.map_err(|_|anyhow!("saved query metadata, source role, or typed output could not be verified"))?;
        ensure!(verified.source_fingerprint==binding.fingerprint&&binding.verify_mode(true),"saved query metadata or authorization changed");
        binding.request.geometry.read_native(&mut client,&contract,&verified,binding.filter.as_ref(),bbox).await
    }).await.map_err(|_|anyhow!(SourceFailure(SourceFailureKind::QueryTimeout)))?
}
