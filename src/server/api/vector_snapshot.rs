//! Optional explicit immutable MBTiles export. All selected layers share one
//! repeatable-read transaction; never reuse final PNG/scene caches or geometry-only MVT.
use super::*;
use anyhow::ensure;
use base64::{Engine as _,engine::general_purpose::STANDARD};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},sync::atomic::{AtomicBool,AtomicU64,Ordering},time::{Duration,SystemTime,UNIX_EPOCH},process::Stdio};
use tokio::{io::AsyncWriteExt,process::Command,time::timeout};
use tokio_postgres::{NoTls,IsolationLevel,types::ToSql};
use map_tile_render_gpu::{catalog::{self,BoundValue,ColumnKind,TableMetadata},project::{ProjectStore,ProjectDraft}};
const MAX_TILES:u64=100_000;const MAX_LAYERS:usize=64;const MAX_FEATURES:i64=20_000;
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {pub revision:String,pub bounds:[f64;4],pub min_zoom:u8,pub max_zoom:u8,pub layer_ids:Vec<String>}
#[derive(Clone,Debug,Serialize)]
struct Plan {bounds:[f64;4],min_zoom:u8,max_zoom:u8,ranges:Vec<[u32;5]>,tile_count:u64,layer_count:usize,maximum_estimated_bytes:u64}
fn plan(req:&Request)->Result<Plan>{
    let [west,south,east,north]=req.bounds;
    ensure!(req.bounds.iter().all(|v|v.is_finite())&&west>-180.&&east<180.&&west<east&&south>-85.05112878&&north<85.05112878&&south<north,"snapshot requires non-wrapping Web Mercator bounds");
    ensure!(req.min_zoom<=req.max_zoom&&req.max_zoom<=22,"invalid contiguous snapshot zoom band");
    ensure!(!req.layer_ids.is_empty()&&req.layer_ids.len()<=MAX_LAYERS&&req.layer_ids.iter().collect::<BTreeSet<_>>().len()==req.layer_ids.len(),"select 1–64 unique vector layers");
    let (mut ranges,mut total)=(Vec::new(),0u64);
    for z in req.min_zoom..=req.max_zoom{let n=1u32<<z;let x=|v:f64|((v+180.)/360.*f64::from(n));let y=|v:f64|((1.-v.to_radians().tan().asinh()/std::f64::consts::PI)/2.*f64::from(n));
        let inclusive=|v:f64|v.floor().clamp(0.,f64::from(n-1)) as u32;
        let exclusive=|v:f64|(v.ceil()-1.).clamp(0.,f64::from(n-1)) as u32;
        let r=[u32::from(z),inclusive(x(west)),exclusive(x(east)),inclusive(y(north)),exclusive(y(south))];
        ensure!(r[1]<=r[2]&&r[3]<=r[4],"empty tile extent");
        total=total.checked_add(u64::from(r[2]-r[1]+1)*u64::from(r[4]-r[3]+1)).context("snapshot count overflow")?;
        ensure!(total<=MAX_TILES,"snapshot exceeds tile count; choose smaller extent or zoom band");ranges.push(r);
    }
    Ok(Plan{bounds:req.bounds,min_zoom:req.min_zoom,max_zoom:req.max_zoom,ranges,tile_count:total,layer_count:req.layer_ids.len(),maximum_estimated_bytes:(total*2*1024*1024).min(8*1024*1024*1024)})
}
fn root()->Result<PathBuf>{
    let p=PathBuf::from(std::env::var("MAP_VECTOR_SNAPSHOTS_DIR").context("vector snapshot storage not configured")?);
    ensure!(p.is_absolute()&&p.symlink_metadata()?.is_dir(),"snapshot root must be an existing absolute real directory");Ok(p.canonicalize()?)
}
fn picked<'a>(app:&'a Shared,req:&Request)->Result<Vec<&'a Layer>> {
    let found=app.layers.iter().filter(|l|req.layer_ids.contains(&l.cfg.id)).collect::<Vec<_>>();
    ensure!(found.len()==req.layer_ids.len(),"unknown snapshot layer");
    let dsn=found[0].dsn.as_ref().context("snapshot needs catalog PostGIS layers")?;
    for l in &found{
        ensure!(matches!(l.cfg.kind,Kind::Postgis)&&l.catalog_leaf.is_some()&&l.overlay.is_none()&&l.dsn.as_ref()==Some(dsn),"snapshot requires catalog layers from one database; raster, hybrid and unbound layers unsupported");
        ensure!(l.cfg.style.spatial_mask.is_none()&&l.cfg.style.pattern.is_none()&&l.cfg.style.point_asset.is_none(),"snapshot excludes linked masks or external symbol assets");
        ensure!(l.cfg.min_zoom.max(req.min_zoom)<=l.cfg.max_zoom.min(req.max_zoom),"selected layer does not intersect snapshot zoom band");
    }Ok(found)
}
pub(super) fn estimate(app:&Shared,req:&Request)->Result<Value>{let p=plan(req)?;picked(app,req)?;Ok(json!({"plan":p,"enabled":root().is_ok(),"format":"pbf","extent":4096,"buffer":1024,"exact_native_levels_only":true,"max_archive_bytes":8u64*1024*1024*1024,"reserve_bytes":5120u64*1024*1024}))}
#[derive(Clone)]
struct Job{project:String,id:String,total:u64,done:Arc<AtomicU64>,cancel:Arc<AtomicBool>,state:Arc<Mutex<String>>}
static JOB:OnceLock<Mutex<Option<Job>>>=OnceLock::new();
fn jobs()->&'static Mutex<Option<Job>>{JOB.get_or_init(||Mutex::new(None))}
fn job_json(j:&Job)->Value{let status=j.state.lock().unwrap().clone();json!({"id":j.id,"state":status,"done":j.done.load(Ordering::Acquire),"total":j.total,"config":if status=="complete"{Some(format!("{}/config.json",j.id))}else{None}})}
pub(super) fn status(project:&str)->Value{let guard=jobs().lock().unwrap();guard.as_ref().filter(|j|j.project==project).map(job_json).unwrap_or(json!({"state":"idle"}))}
pub(super) fn cancel(project:&str)->Result<Value>{let guard=jobs().lock().unwrap();let j=guard.as_ref().filter(|j|j.project==project).context("no snapshot job")?;j.cancel.store(true,Ordering::Release);Ok(job_json(j))}
fn fence(store:&ProjectStore,key:&str,request:&Request,draft:&ProjectDraft)->Result<()>{
    let (current,revision)=store.read_active_revision(key)?.context("missing active project")?;
    ensure!(revision.as_deref()==Some(request.revision.as_str())&&serde_json::to_vec(&current)?==serde_json::to_vec(draft)?,"project revision changed; rebuild");Ok(())
}
pub(super) fn start(app:Shared,store:ProjectStore,key:String,draft:ProjectDraft,request:Request)->Result<Value>{
    let p=plan(&request)?;picked(&app,&request)?;fence(&store,&key,&request,&draft)?;let dir=root().map_err(|_|anyhow::anyhow!("snapshot storage is unavailable or not configured"))?;
    let mut guard=jobs().lock().unwrap();ensure!(guard.as_ref().is_none_or(|j|j.state.lock().unwrap().as_str()!="running"),"another vector snapshot is running");
    let id=format!("snapshot-{:x}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos());
    let j=Job{project:key.clone(),id,total:p.tile_count,done:Arc::new(0.into()),cancel:Arc::new(false.into()),state:Arc::new(Mutex::new("running".into()))};
    let status=job_json(&j);*guard=Some(j.clone());drop(guard);
    tokio::spawn(async move{
        let result=timeout(Duration::from_secs(3600),generate(&app,&store,&key,&draft,&request,&p,&j,&dir)).await;
        *j.state.lock().unwrap()=match &result{Ok(Ok(()))=>"complete",_ if j.cancel.load(Ordering::Acquire)=>"cancelled",_=>"failed"}.into();
        if let Ok(Err(_))=result{tracing::warn!("vector snapshot failed closed");}
    });Ok(status)
}
struct LayerPlan{fields:BTreeMap<String,String>,omitted:Vec<String>,sql:String,params:Vec<BoundValue>,min:u8,max:u8,id:String}
fn fields_used(value:&Value,out:&mut BTreeSet<String>){match value{Value::Object(m)=>{for(k,v)in m{if k=="field"||k.ends_with("_field"){if let Some(s)=v.as_str(){if !s.is_empty(){out.insert(s.into());}}}fields_used(v,out);}},Value::Array(a)=>for v in a{fields_used(v,out);},_=>{}}}
fn sql_plan(l:&Layer,m:TableMetadata,req:&Request)->Result<LayerPlan>{
    let mut fields=BTreeMap::new();let mut projection=Vec::new();let mut omitted=Vec::new();let mut refs=BTreeSet::new();fields_used(&serde_json::to_value(&l.cfg.style)?,&mut refs);
    for c in &m.columns {
        ensure!(!matches!(c.name.as_str(),"_snapshot_id"|"_snapshot_geom"|"_snapshot_dimension"),"source uses reserved snapshot field");
        let (typ,cast)=match c.kind{ColumnKind::Integer=>("Number","bigint"),ColumnKind::Number=>("Number","float8"),ColumnKind::Boolean=>("Boolean","boolean"),ColumnKind::Text|ColumnKind::Uuid=>("String","text"),ColumnKind::Geometry=>continue,_=>{omitted.push(c.name.clone());continue;}};
        fields.insert(c.name.clone(),typ.to_owned());projection.push(format!("t.\"{}\"::{cast} AS \"{}\"",c.name,c.name));
    }
    ensure!(refs.iter().all(|f|fields.contains_key(f)),"snapshot style requires an unsupported non-scalar field");
    fields.insert("_snapshot_id".into(),"String".into());ensure!(fields.len()<=128,"snapshot field budget exceeded");
    // All supported catalog scalar fields are retained for offline restyling;
    // row identity uses physical tuple identity only inside this MVCC snapshot.
    let g=format!("t.\"{}\"",m.geometry_column);let table=format!("\"{}\".\"{}\"",m.schema,m.table);
    let binding=l.catalog_leaf.as_ref().context("missing catalog binding")?;
    let compiled=binding.filter.as_ref().map(|f|catalog::compile_filter(f,&m,5)).transpose()?;
    let predicate=compiled.as_ref().map_or_else(||"TRUE".to_owned(),|c|c.predicate.clone());
    let attrs=if projection.is_empty(){String::new()}else{format!("{},",projection.join(","))};
    let names=fields.keys().map(|f|format!("\"{f}\"")).collect::<Vec<_>>().join(",");
    let srid=m.srid;
    let sql=format!(r#"WITH b AS (SELECT public.ST_TileEnvelope($1,$2,$3) AS box, public.ST_TileEnvelope($1,$2,$3,margin=>0.25) AS expanded),
candidates AS MATERIALIZED(SELECT {attrs}(t.tableoid::text||':'||t.ctid::text) AS "_snapshot_id",public.ST_Dimension({g}) AS "_snapshot_dimension",public.ST_AsMVTGeom(public.ST_Transform({g},3857),b.box,4096,1024,true) AS "_snapshot_geom"
 FROM {table} AS t CROSS JOIN b WHERE {g} && public.ST_Transform(b.expanded,{srid}) AND public.ST_Intersects({g},public.ST_Transform(b.expanded,{srid})) AND ({predicate}) LIMIT 20001),
valid AS MATERIALIZED(SELECT {names},"_snapshot_geom" FROM candidates WHERE "_snapshot_geom" IS NOT NULL AND NOT public.ST_IsEmpty("_snapshot_geom") AND public.ST_Dimension("_snapshot_geom")="_snapshot_dimension" AND public.GeometryType("_snapshot_geom") IN ('POINT','MULTIPOINT','LINESTRING','MULTILINESTRING','POLYGON','MULTIPOLYGON'))
SELECT (SELECT count(*) FROM candidates), (SELECT count(*) FROM valid),
COALESCE((SELECT sum(public.ST_NPoints("_snapshot_geom")) FROM valid),0)::bigint,
 CASE WHEN (SELECT count(*) FROM candidates)<=20000 AND (SELECT count(*) FROM valid)=(SELECT count(*) FROM candidates) AND COALESCE((SELECT sum(public.ST_NPoints("_snapshot_geom")) FROM valid),0)<=250000 THEN COALESCE((SELECT public.ST_AsMVT(valid,$4,4096,'_snapshot_geom') FROM valid),''::bytea) ELSE ''::bytea END"#);
    Ok(LayerPlan{fields,omitted,sql,params:compiled.map(|c|c.parameters).unwrap_or_default(),min:l.cfg.min_zoom.max(req.min_zoom),max:l.cfg.max_zoom.min(req.max_zoom),id:l.cfg.id.clone()})
}
struct Driver(tokio::task::JoinHandle<()>);
impl Drop for Driver{fn drop(&mut self){self.0.abort();}}
async fn stream_line<T:Serialize>(writer:&mut tokio::process::ChildStdin,value:&T)->Result<()> {
    let bytes=serde_json::to_vec(value)?;writer.write_all(&bytes).await?;writer.write_all(b"\n").await?;Ok(())
}
async fn generate(app:&Shared,store:&ProjectStore,key:&str,draft:&ProjectDraft,request:&Request,p:&Plan,j:&Job,dir:&Path)->Result<()> {
    fence(store,key,request,draft)?;let selected=picked(app,request)?;
    let temp=tempfile::Builder::new().prefix(".snapshot-staging-").tempdir_in(dir)?;
    let final_dir=dir.join(&j.id);ensure!(!final_dir.exists(),"snapshot target already exists");
    let file=temp.path().join("map.mbtiles");let final_file=final_dir.join("map.mbtiles");
    let (mut client,connection)=timeout(Duration::from_secs(15),tokio_postgres::connect(selected[0].dsn.as_deref().context("missing connection")?,NoTls)).await??;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    let tx=client.build_transaction().read_only(true).isolation_level(IsolationLevel::RepeatableRead).start().await?;
    tx.batch_execute("SET LOCAL statement_timeout='30s'; SET LOCAL lock_timeout='2s'; SET LOCAL idle_in_transaction_session_timeout='60s'; SET LOCAL search_path=pg_catalog,public;").await?;
    let mut plans=Vec::new();let mut configs=Vec::new();
    for l in selected {
        let binding=l.catalog_leaf.as_ref().context("missing catalog binding")?;
        let meta=catalog::inspect_table(&tx,&binding.table).await?;
        let lp=sql_plan(l,meta,request)?;
        configs.push(json!({"id":l.cfg.id,"title":l.cfg.title,"kind":"vector","path":final_file,"min_zoom":lp.min,"max_zoom":lp.max,
         "visible":l.cfg.visible,"opacity":l.cfg.opacity,"blend_mode":l.cfg.blend_mode,"min_scale_denominator":l.cfg.min_scale_denominator,"max_scale_denominator":l.cfg.max_scale_denominator,
         "style":l.cfg.style,"vector_mbtiles":{"layer":lp.id,"fields":lp.fields.keys().collect::<Vec<_>>()}}));
        plans.push(lp);
    }
    let metadata=plans.iter().map(|lp|json!({"id":lp.id,"fields":lp.fields,"minzoom":lp.min,"maxzoom":lp.max,"rustmap_omitted_non_scalar_fields":lp.omitted})).collect::<Vec<_>>();
    // Standard-library SQLite writer reuses the *same* bounded MVT decoder
    // as render-time reads; no unreviewed archive is published.
    let reader=include_str!("vector_mbtiles.py").split("if __name__=='__main__':").next().context("reader")?;
    let script=format!("{reader}\n{}\nwrite_snapshot(sys.argv[1])",include_str!("vector_snapshot_writer.py"));
    let mut child=Command::new("python3").arg("-I").arg("-c").arg(script).arg(&file).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    let mut writer=child.stdin.take().context("snapshot writer unavailable")?;
    stream_line(&mut writer,&json!({"tiles":p.tile_count,"bounds":p.bounds,"name":draft.title,"min_zoom":p.min_zoom,"max_zoom":p.max_zoom,"ranges":p.ranges,"revision":request.revision,"layers":metadata})).await?;
    for [z,x0,x1,y0,y1] in &p.ranges{
        for y in *y0..=*y1{for x in *x0..=*x1{
            ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");
            let zi=*z as i32;let xi=x as i32;let yi=y as i32;let mut data=Vec::new();let mut counts=BTreeMap::new();
            for lp in &plans{
                ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");
                if (*z as u8)<lp.min||(*z as u8)>lp.max{counts.insert(lp.id.clone(),0);continue;}
                let mut args:Vec<&(dyn ToSql+Sync)>=vec![&zi,&xi,&yi,&lp.id];
                args.extend(lp.params.iter().map(BoundValue::as_sql));
                let row=tx.query_one(&lp.sql,&args).await?;
                let count:i64=row.try_get(0)?;let valid:i64=row.try_get(1)?;let vertices:i64=row.try_get(2)?;
                ensure!(count<=MAX_FEATURES&&count==valid&&vertices<=250_000,"snapshot tile exceeds feature/geometry budget or loses geometry during quantization");
                let bytes:Vec<u8>=row.try_get(3)?;ensure!(data.len()+bytes.len()<=8*1024*1024,"snapshot tile exceeds byte budget");data.extend(bytes);counts.insert(lp.id.clone(),count);
            }
            stream_line(&mut writer,&json!({"z":z,"x":x,"y":y,"pbf":STANDARD.encode(data),"counts":counts})).await?;
            j.done.fetch_add(1,Ordering::Release);
        }}
    }
    writer.shutdown().await?;drop(writer);
    ensure!(child.wait().await?.success(),"snapshot archive validation or disk budget failed");
    tx.commit().await?;ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");
    fence(store,key,request,draft)?;
    let [west,south,east,north]=p.bounds;
    let config=json!({"renderer":"auto","view":{"lon":(west+east)/2.,"lat":(south+north)/2.,"zoom":p.max_zoom},"attribution":app.attribution,"layers":configs});
    let config_path=temp.path().join("config.json");
    std::fs::write(&config_path,serde_json::to_vec_pretty(&config)?)?;std::fs::File::open(&config_path)?.sync_all()?;
    // Verify actual reader metadata, path and layer coverage before making
    // the directory discoverable. Config paths point to the atomic final dir.
    for lp in &plans{let mut settings=vector_mbtiles::Settings{layer:lp.id.clone(),fields:lp.fields.keys().cloned().collect(),filter:None,metadata:None};settings.inspect(&file).await?;ensure!(settings.metadata.as_ref().is_some_and(|m|m.sealed),"incomplete snapshot");}
    ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");fence(store,key,request,draft)?;
    std::fs::File::open(temp.path())?.sync_all()?;std::fs::rename(temp.path(),&final_dir)?;std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn bounded_contiguous_plan(){let r=Request{revision:"x".into(),bounds:[37.,54.,37.1,54.1],min_zoom:10,max_zoom:14,layer_ids:vec!["water".into()]};let p=plan(&r).unwrap();assert_eq!(p.ranges.len(),5);assert!(p.tile_count>5);let mut invalid=r.clone();invalid.bounds=[-179.,-80.,179.,80.];assert!(plan(&invalid).is_err());invalid.bounds=[170.,0.,-170.,10.];assert!(plan(&invalid).is_err());}
}
