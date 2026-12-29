//! Explicit immutable all-available-data capture, independent of mutable tile caches.
use super::*;
use anyhow::ensure;
use base64::{Engine as _,engine::general_purpose::STANDARD};
use futures_util::TryStreamExt;
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},sync::atomic::{AtomicBool,AtomicU64,Ordering},time::{Duration,SystemTime,UNIX_EPOCH},process::Stdio};
use tokio::{io::AsyncWriteExt,process::Command,time::timeout};
use tokio_postgres::{NoTls,IsolationLevel,types::ToSql};
use map_tile_render_gpu::{catalog::{BoundValue,ColumnKind,TableMetadata},project::{ProjectStore,ProjectDraft}};
const GIB:u64=1024*1024*1024;
const RESERVE:u64=5*GIB;
const MAX_ROW:usize=24*1024*1024;
#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {pub revision:String,pub layer_ids:Vec<String>,pub max_bytes:u64}
fn seconds()->u64{std::env::var("MAP_VECTOR_SNAPSHOT_MAX_SECONDS").ok().and_then(|v|v.parse::<u64>().ok()).filter(|v|(60..=604800).contains(v)).unwrap_or(21600)}
fn limit()->u64{std::env::var("MAP_VECTOR_SNAPSHOT_MAX_BYTES").ok().and_then(|v|v.parse::<u64>().ok()).filter(|v|(*v>=GIB)&&(*v<=8192*GIB)).unwrap_or(8*GIB)}
fn root()->Result<PathBuf>{
    ensure!(!request_guard::public_viewer_enabled(),"vector snapshot is disabled in public viewer");
    let p=if let Some(v)=std::env::var_os("MAP_VECTOR_SNAPSHOTS_DIR"){PathBuf::from(v)}else{
        PathBuf::from(std::env::var_os("MAP_PROJECTS_DIR").context("vector snapshot storage not configured")?).canonicalize()?.join(".vector-snapshots")
    };
    ensure!(p.is_absolute(),"snapshot storage must be an absolute path");
    if !p.exists(){std::fs::create_dir(&p)?;}
    ensure!(p.symlink_metadata()?.is_dir(),"snapshot root must be a real directory");
    Ok(p.canonicalize()?)
}
fn picked<'a>(app:&'a Shared,req:&Request)->Result<Vec<&'a Layer>> {
    ensure!(req.max_bytes>=GIB&&req.max_bytes<=limit(),"snapshot exceeds operator archive byte limit");
    ensure!(!req.layer_ids.is_empty()&&req.layer_ids.len()<=128&&req.layer_ids.iter().collect::<BTreeSet<_>>().len()==req.layer_ids.len(),"select 1–128 unique PostGIS layers");
    let found=app.layers.iter().filter(|l|req.layer_ids.contains(&l.cfg.id)).collect::<Vec<_>>();
    ensure!(found.len()==req.layer_ids.len(),"unknown snapshot layer");
    let dsn=found[0].dsn.as_ref().context("snapshot needs catalog PostGIS layers")?;
    for l in &found{
        ensure!(matches!(l.cfg.kind,Kind::Postgis)&&l.catalog_leaf.is_some()&&l.overlay.is_none()&&l.dsn.as_ref()==Some(dsn),"snapshot requires saved catalog layers from one database; raw SQL, hybrid and unbound layers unsupported");
        ensure!(l.cfg.style.spatial_mask.is_none()&&l.cfg.style.pattern.is_none()&&l.cfg.style.point_asset.is_none(),"snapshot excludes linked masks or external symbol assets");
    }Ok(found)
}
struct Driver(tokio::task::JoinHandle<()>);
impl Drop for Driver{fn drop(&mut self){self.0.abort();}}
async fn free(dir:&Path)->Result<u64>{
    let out=timeout(Duration::from_secs(5),Command::new("python3").arg("-I").arg("-c").arg(include_str!("full_vector_archive.py")).arg("free").arg(dir).kill_on_drop(true).output()).await??;
    ensure!(out.status.success(),"snapshot disk availability unknown");Ok(std::str::from_utf8(&out.stdout)?.trim().parse()?)
}
pub(super) async fn estimate(app:&Shared,req:&Request)->Result<Value>{
    let selected=picked(app,req)?;let dir=root()?;
    let available=free(&dir).await?;
    ensure!(available>RESERVE+MAX_ROW as u64*2,"snapshot disk reserve unavailable");
    // A catalog statistic, not COUNT(*) or world-scale data preparation.
    let estimate=timeout(Duration::from_secs(15),async{
        let (mut client,connection)=tokio_postgres::connect(selected[0].dsn.as_deref().context("missing DB")?,NoTls).await?;
        let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
        let tx=client.build_transaction().read_only(true).start().await?;
        let mut rows=0f64;let mut bytes=0u64;let mut seen=BTreeSet::new();let mut unsupported=Vec::new();
        for l in selected.iter(){
            let binding=l.catalog_leaf.as_ref().context("missing catalog binding")?;
            let m=catalog::inspect_table(&tx,&binding.table).await?;
            // Registered geometry dimension is catalog metadata, not a row
            // scan. Invalid layers are returned explicitly, never dropped from
            // a plan or presented as a successfully validated complete set.
            let dimension=tx.query_one("SELECT coord_dimension::integer FROM public.geometry_columns WHERE f_table_schema=$1 AND f_table_name=$2 AND f_geometry_column=$3",&[&m.schema,&m.table,&m.geometry_column]).await?.try_get::<_,i32>(0)?;
            if !matches!(m.srid,3857|4326)||dimension!=2{
                unsupported.push(json!({"id":l.cfg.id,"reason":if dimension!=2{"unsupported_dimension"}else{"unsupported_srid"}}));continue;
            }
            let relation=format!("{}.{}",ident(&m.schema),ident(&m.table));
            // Each layer can duplicate rows via different fixed filter; count
            // relation size per selected layer as a deliberately rough planning hint.
            let r=tx.query_one("SELECT GREATEST(c.reltuples,0)::float8,pg_catalog.pg_total_relation_size(c.oid)::bigint FROM pg_catalog.pg_class c WHERE c.oid=pg_catalog.to_regclass($1)",&[&relation]).await?;
            rows+=r.try_get::<_,f64>(0)?;bytes=bytes.saturating_add(r.try_get::<_,i64>(1)?.max(0) as u64);seen.insert(relation);
        }
        tx.commit().await?;Ok::<_,anyhow::Error>((rows as u64,bytes,unsupported))
    }).await;
    let (rows,bytes,unsupported)=estimate.context("snapshot metadata planning timed out")??;
    let validated=unsupported.is_empty();
    Ok(json!({"scope":"all_available_filtered_source_rows","format":"rustmap-full-vector-v1","native_zoom":[0,22],"whole_earth_claim":false,"layer_count":selected.len(),"available_bytes":available,"reserve_bytes":RESERVE,"operator_max_bytes":limit(),"requested_max_bytes":req.max_bytes,"unsupported_layers":unsupported,"source_rows_estimate":validated.then_some(rows),"source_relation_bytes_estimate":validated.then_some(bytes),"estimate_is_unfiltered_catalog_hint":true,"duration_estimate":null,"max_job_seconds":seconds()}))
}
#[derive(Clone)]
struct Job{project:String,id:String,done:Arc<AtomicU64>,bytes:Arc<AtomicU64>,cancel:Arc<AtomicBool>,state:Arc<Mutex<String>>,layers:usize,finished_layers:Arc<AtomicU64>}
static JOB:OnceLock<Mutex<Option<Job>>>=OnceLock::new();
fn jobs()->&'static Mutex<Option<Job>>{JOB.get_or_init(||Mutex::new(None))}
fn job_json(j:&Job)->Value{let status=j.state.lock().unwrap().clone();json!({"id":j.id,"state":status,"features":j.done.load(Ordering::Acquire),"raw_bytes":j.bytes.load(Ordering::Acquire),"layers":j.layers,"finished_layers":j.finished_layers.load(Ordering::Acquire),"config":if status=="complete"{Some(format!("{}/config.json",j.id))}else{None}})}
pub(super) fn status(project:&str)->Value{
    let guard=jobs().lock().unwrap();if let Some(j)=guard.as_ref().filter(|j|j.project==project){return job_json(j);}drop(guard);
    root().ok().and_then(|p|std::fs::read(p.join(format!("latest-{project}.json"))).ok()).and_then(|v|serde_json::from_slice::<Value>(&v).ok()).unwrap_or(json!({"state":"idle"}))
}
pub(super) fn cancel(project:&str)->Result<Value>{
    let guard=jobs().lock().unwrap();let j=guard.as_ref().filter(|j|j.project==project).context("no snapshot job")?;
    let state=j.state.lock().unwrap();ensure!(state.as_str()=="running","snapshot is not running");j.cancel.store(true,Ordering::Release);drop(state);Ok(job_json(j))
}
fn fence(store:&ProjectStore,key:&str,request:&Request,draft:&ProjectDraft)->Result<()>{
    let (current,revision)=store.read_active_revision(key)?.context("missing active project")?;
    ensure!(revision.as_deref()==Some(request.revision.as_str())&&serde_json::to_vec(&current)?==serde_json::to_vec(draft)?,"project revision changed; rebuild");Ok(())
}
pub(super) fn start(app:Shared,store:ProjectStore,key:String,draft:ProjectDraft,request:Request)->Result<Value>{
    picked(&app,&request)?;fence(&store,&key,&request,&draft)?;let dir=root()?;
    let mut guard=jobs().lock().unwrap();ensure!(guard.as_ref().is_none_or(|j|!matches!(j.state.lock().unwrap().as_str(),"running"|"publishing")),"another vector snapshot is running");
    let id=format!("snapshot-{:x}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos());
    let j=Job{project:key.clone(),id,done:Arc::new(0.into()),bytes:Arc::new(0.into()),cancel:Arc::new(false.into()),state:Arc::new(Mutex::new("running".into())),layers:request.layer_ids.len(),finished_layers:Arc::new(0.into())};
    let status=job_json(&j);*guard=Some(j.clone());drop(guard);
    tokio::spawn(async move{
        let result=timeout(Duration::from_secs(seconds()),generate(&app,&store,&key,&draft,&request,&j,&dir)).await;
        let terminal=match &result{Ok(Ok(()))=>"complete",_ if j.cancel.load(Ordering::Acquire)=>"cancelled",_=>"failed"};
        if terminal=="complete"{let mut receipt=job_json(&j);receipt["state"]=json!("complete");receipt["config"]=json!(format!("{}/config.json",j.id));if save_latest(&dir,&key,&receipt).is_err(){tracing::warn!("completed vector archive status could not be persisted");}}
        *j.state.lock().unwrap()=terminal.into();
        if terminal=="failed"{tracing::warn!("full vector snapshot failed closed");}
    });Ok(status)
}
fn save_latest(dir:&Path,key:&str,state:&Value)->Result<()>{
    let mut tmp=tempfile::NamedTempFile::new_in(dir)?;use std::io::Write;
    tmp.write_all(&serde_json::to_vec(state)?)?;tmp.as_file().sync_all()?;tmp.persist(dir.join(format!("latest-{key}.json")))?;Ok(())
}
fn ident(s:&str)->String{format!("\"{}\"",s.replace('"',"\"\""))}
struct LayerPlan{fields:BTreeMap<String,String>,sql:String,params:Vec<BoundValue>,id:String}
fn sql_plan(l:&Layer,m:TableMetadata)->Result<LayerPlan>{
    ensure!(matches!(m.srid,3857|4326),"snapshot requires EPSG:3857 or EPSG:4326");
    let mut fields=BTreeMap::new();let mut projection=Vec::new();
    for c in &m.columns{
        if c.name==m.geometry_column{continue;}
        let typ=match c.kind{ColumnKind::Integer|ColumnKind::Number=>"Number",ColumnKind::Boolean=>"Boolean",ColumnKind::Text|ColumnKind::Uuid=>"String",_=>"Other"};
        fields.insert(c.name.clone(),typ.to_owned());projection.push(format!("t.{}",ident(&c.name)));
    }
    ensure!(fields.len()<=128,"source attribute budget exceeded");
    let props=if projection.is_empty(){"'{}'::jsonb".to_owned()}else{format!("(SELECT to_jsonb(p.*) FROM (SELECT {}) AS p)",projection.join(","))};
    let g=format!("t.{}",ident(&m.geometry_column));let table=format!("{}.{}",ident(&m.schema),ident(&m.table));
    let binding=l.catalog_leaf.as_ref().context("missing catalog binding")?;
    let compiled=binding.filter.as_ref().map(|f|catalog::compile_filter(f,&m,1)).transpose()?;
    let predicate=compiled.as_ref().map_or_else(||"TRUE".to_owned(),|c|c.predicate.clone());
    let geometry=if let Some(t)=l.cfg.postgis_simplify_m{
        ensure!(m.srid==3857&&t.is_finite()&&(0.1..=1000.).contains(&t),"invalid source overview simplification");
        format!("public.ST_Transform(public.ST_SimplifyPreserveTopology({g},{t}),4326)")
    }else{"p.native_wgs".to_owned()};
    let sql=format!(r#"SELECT CASE WHEN public.ST_NDims({g})=2 AND public.GeometryType({g}) IN ('POINT','LINESTRING','POLYGON','MULTIPOINT','MULTILINESTRING','MULTIPOLYGON','GEOMETRYCOLLECTION') THEN public.ST_AsEWKB({g}) ELSE NULL END,
public.ST_AsGeoJSON({geometry},9,0),({props})::text,
ARRAY[public.ST_XMin(public.Box3D(p.native_wgs)),public.ST_YMin(public.Box3D(p.native_wgs)),public.ST_XMax(public.Box3D(p.native_wgs)),public.ST_YMax(public.Box3D(p.native_wgs))]::float8[]
FROM {table} AS t CROSS JOIN LATERAL (SELECT public.ST_Transform({g},4326) AS native_wgs OFFSET 0) AS p WHERE ({predicate}) AND {g} IS NOT NULL AND NOT public.ST_IsEmpty({g})"#);
    Ok(LayerPlan{fields,sql,params:compiled.map(|c|c.parameters).unwrap_or_default(),id:l.cfg.id.clone()})
}
async fn stream_line<T:Serialize>(writer:&mut tokio::process::ChildStdin,value:&T)->Result<usize>{
    let bytes=serde_json::to_vec(value)?;ensure!(bytes.len()<MAX_ROW,"feature exceeds archive row budget");writer.write_all(&bytes).await?;writer.write_all(b"\n").await?;Ok(bytes.len())
}
async fn generate(app:&Shared,store:&ProjectStore,key:&str,draft:&ProjectDraft,request:&Request,j:&Job,dir:&Path)->Result<()> {
    fence(store,key,request,draft)?;let selected=picked(app,request)?;
    ensure!(free(dir).await?>RESERVE+MAX_ROW as u64*2,"snapshot disk reserve unavailable");
    let temp=tempfile::Builder::new().prefix(".snapshot-staging-").tempdir_in(dir)?;
    let final_dir=dir.join(&j.id);ensure!(!final_dir.exists(),"snapshot target already exists");
    let file=temp.path().join("map.rmsvector");
    let (mut client,connection)=timeout(Duration::from_secs(15),tokio_postgres::connect(selected[0].dsn.as_deref().context("missing connection")?,NoTls)).await??;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    let tx=client.build_transaction().read_only(true).isolation_level(IsolationLevel::RepeatableRead).start().await?;
    tx.batch_execute(&format!("SET LOCAL statement_timeout='{}s'; SET LOCAL lock_timeout='2s'; SET LOCAL idle_in_transaction_session_timeout='60s'; SET LOCAL search_path=pg_catalog,public;",seconds())).await?;
    let mut plans=Vec::new();let mut configs=Vec::new();
    for l in selected{
        let binding=l.catalog_leaf.as_ref().context("missing catalog binding")?;
        let meta=catalog::inspect_table(&tx,&binding.table).await?;
        let lp=sql_plan(l,meta)?;
        configs.push(json!({"id":l.cfg.id,"title":l.cfg.title,"kind":"vector","path":"map.rmsvector","min_zoom":l.cfg.min_zoom,"max_zoom":l.cfg.max_zoom,
         "visible":l.cfg.visible,"opacity":l.cfg.opacity,"blend_mode":l.cfg.blend_mode,"min_scale_denominator":l.cfg.min_scale_denominator,"max_scale_denominator":l.cfg.max_scale_denominator,
         "style":l.cfg.style,"vector_mbtiles":{"layer":lp.id,"fields":lp.fields.keys().collect::<Vec<_>>(),"full_features":true,"expected_archive_id":j.id,"expected_revision":request.revision}}));
        plans.push(lp);
    }
    let metadata=plans.iter().map(|lp|json!({"id":lp.id,"fields":lp.fields})).collect::<Vec<_>>();
    let mut child=Command::new("python3").arg("-I").arg("-c").arg(include_str!("full_vector_archive.py")).arg("write").arg(&file).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    let mut writer=child.stdin.take().context("snapshot writer unavailable")?;
    stream_line(&mut writer,&json!({"revision":request.revision,"archive_id":j.id,"layers":metadata,"max_bytes":request.max_bytes,"reserve_bytes":RESERVE})).await?;
    for lp in &plans{
        let args:Vec<&(dyn ToSql+Sync)>=lp.params.iter().map(BoundValue::as_sql).collect();
        let stream=tx.query_raw(&lp.sql,args).await?;
        futures_util::pin_mut!(stream);
        loop{
            ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");
            let Some(row)=timeout(Duration::from_secs(60),stream.try_next()).await?? else{break;};
            let wkb:Option<Vec<u8>>=row.try_get(0)?;let wkb=wkb.context("unsupported source geometry")?;
            let geom:String=row.try_get(1)?;let props:String=row.try_get(2)?;let bbox:Vec<f64>=row.try_get(3)?;
            ensure!(wkb.len()+geom.len()+props.len()<MAX_ROW/2,"source feature exceeds archive row budget");
            let feature=json!({"type":"Feature","geometry":serde_json::from_str::<Value>(&geom)?,"properties":serde_json::from_str::<Value>(&props)?});
            let n=stream_line(&mut writer,&json!({"layer":lp.id,"feature":feature,"ewkb":STANDARD.encode(wkb),"bbox":bbox})).await?;
            j.done.fetch_add(1,Ordering::Release);j.bytes.fetch_add(n as u64,Ordering::Release);
        }
        j.finished_layers.fetch_add(1,Ordering::Release);
    }
    stream_line(&mut writer,&json!({"complete":true,"count":j.done.load(Ordering::Acquire)})).await?;
    writer.shutdown().await?;drop(writer);
    ensure!(child.wait().await?.success(),"snapshot archive validation or disk budget failed");
    tx.commit().await?;ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");fence(store,key,request,draft)?;
    let config=json!({"renderer":"auto","view":app.view,"attribution":app.attribution,"layers":configs});
    let config_path=temp.path().join("config.json");
    std::fs::write(&config_path,serde_json::to_vec_pretty(&config)?)?;std::fs::File::open(&config_path)?.sync_all()?;std::fs::File::open(&file)?.sync_all()?;
    for lp in &plans{let mut settings=vector_mbtiles::Settings{layer:lp.id.clone(),fields:lp.fields.keys().cloned().collect(),filter:None,metadata:None,full_features:true,expected_archive_id:Some(j.id.clone()),expected_revision:Some(request.revision.clone())};settings.inspect(&file).await?;}
    ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");fence(store,key,request,draft)?;
    let mut permissions=std::fs::metadata(&file)?.permissions();permissions.set_readonly(true);std::fs::set_permissions(&file,permissions)?;
    {let mut state=j.state.lock().unwrap();ensure!(!j.cancel.load(Ordering::Acquire),"snapshot cancelled");*state="publishing".into();}
    std::fs::File::open(temp.path())?.sync_all()?;std::fs::rename(temp.path(),&final_dir)?;std::fs::File::open(dir)?.sync_all()?;Ok(())
}
