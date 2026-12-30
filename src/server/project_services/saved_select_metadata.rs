//! Read-only PostgreSQL authority and output contract for a lowered saved SELECT.
//! No caller SQL is executed by metadata inspection. PREPARE describes the
//! canonical query, while relation/function provenance is checked first.
use super::{GeometryContract,ScalarType,SelectContract};
use anyhow::{ensure,Context,Result};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::collections::BTreeMap;
#[cfg(test)] use std::collections::BTreeSet;
use tokio_postgres::Client;

#[derive(Clone,Debug)]
pub struct VerifiedSelect{
    /// Data generation supplied by trusted source configuration.
    pub data_revision:String,
    /// Canonical source fingerprint, including source revision and registered
    /// relation/output schema. Paint-only settings are deliberately absent.
    pub source_fingerprint:String,
    pub fields:BTreeMap<String,ScalarType>,
    pub geometry_oid:u32,
    /// PostgreSQL built-in scalar type name for exact typed predicates.
    pub column_types:BTreeMap<String,String>,
    pub postgis_schema:String,
}
fn safe_id(s:&str)->bool{!s.is_empty()&&s.len()<=63&&s.bytes().next().is_some_and(|c|c.is_ascii_alphabetic()||c==b'_')&&s.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_')}
fn safe_revision(s:&str)->bool{!s.is_empty()&&s.len()<=128&&s.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-'|b'.'|b':'))}
fn digest(v:&Value)->Result<String>{Ok(Sha256::digest(serde_json::to_vec(v)?).iter().map(|b|format!("{b:02x}")).collect())}
fn field_type(typ:&str)->Option<ScalarType>{match typ{
    "text"|"varchar"|"bpchar"|"name"|"uuid"=>Some(ScalarType::String),
    "int2"|"int4"|"int8"|"float4"|"float8"=>Some(ScalarType::Number),
    "bool"=>Some(ScalarType::Boolean),_=>None,
}}
pub async fn verify_select(client:&mut Client,select:&SelectContract,geometry:&GeometryContract,source_scope:&str,data_revision:&str,postgis_schema:&str)->Result<VerifiedSelect>{
    geometry.validate()?;ensure!(select.postgis_schema==postgis_schema,"query PostGIS authority differs from compiled contract");
    ensure!(safe_revision(source_scope)&&safe_revision(data_revision)&&safe_id(postgis_schema)&&!postgis_schema.starts_with("pg_")&&postgis_schema!="information_schema","invalid saved SELECT source identity");
    ensure!(!select.relations.is_empty()&&select.relations.len()<=128&&select.functions.len()<=128,"saved SELECT authority budget");
    let tx=client.build_transaction().read_only(true).start().await.context("read-only query metadata transaction unavailable")?;
    tx.batch_execute(&format!("SET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='2s'; SET LOCAL work_mem='4MB'; SET LOCAL standard_conforming_strings=on; SET LOCAL search_path=pg_catalog,\"{postgis_schema}\";")).await.context("query metadata sandbox unavailable")?;
    let role=tx.query_one("SELECT NOT (rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls) AND current_setting('transaction_read_only')='on' FROM pg_catalog.pg_roles WHERE rolname=current_user",&[]).await.context("query source role metadata unavailable")?;
    ensure!(role.try_get::<_,bool>(0)?,"saved SELECT requires restricted read-only source role");
    // All overloads in the trusted namespace must be extension members or
    // original pg_catalog OIDs, not user-defined shadow overloads.
    let ext=tx.query_one("SELECT e.oid::bigint,n.nspname::text,NOT pg_catalog.has_schema_privilege(n.oid,'CREATE') FROM pg_catalog.pg_extension e JOIN pg_catalog.pg_namespace n ON n.oid=e.extnamespace WHERE e.extname='postgis'",&[]).await.context("trusted PostGIS extension unavailable")?;
    let ext_oid:i64=ext.try_get(0)?;let actual_schema:String=ext.try_get(1)?;
    ensure!(actual_schema==postgis_schema&&ext.try_get::<_,bool>(2)?,"query role may modify trusted PostGIS namespace");
    for (schema,function) in &select.functions{
        ensure!(safe_id(schema)&&safe_id(function)&&(schema=="pg_catalog"||schema==postgis_schema),"untrusted query function namespace");
        let row=tx.query_one(r#"SELECT count(*),coalesce(bool_and(NOT p.prosecdef AND p.provolatile<>'v' AND
(n.nspname='pg_catalog' AND p.oid<16384 OR n.nspname=$3 AND EXISTS(
 SELECT 1 FROM pg_catalog.pg_depend d WHERE d.classid='pg_catalog.pg_proc'::regclass
 AND d.objid=p.oid AND d.deptype='e' AND d.refclassid='pg_catalog.pg_extension'::regclass AND d.refobjid::bigint=$4))),false)
FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace
WHERE n.nspname=$1 AND p.proname=$2"#,&[schema,function,&postgis_schema,&ext_oid]).await.context("query function provenance unavailable")?;
        ensure!(row.try_get::<_,i64>(0)?>0&&row.try_get::<_,bool>(1)?,"query function is not trusted deterministic PostgreSQL/PostGIS");
    }
    let mut relations=Vec::new();
    for (schema,table) in &select.relations{
        ensure!(safe_id(schema)&&safe_id(table)&&!schema.starts_with("pg_")&&schema!="information_schema","invalid query relation identity");
        let row=tx.query_one(r#"SELECT c.oid::bigint,c.relkind::text,
pg_catalog.has_table_privilege(c.oid,'SELECT') AND NOT pg_catalog.has_table_privilege(c.oid,'INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER')
AND NOT pg_catalog.has_any_column_privilege(c.oid,'INSERT,UPDATE') AND NOT pg_catalog.has_schema_privilege(n.oid,'CREATE')
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
WHERE n.nspname=$1 AND c.relname=$2"#,&[schema,table]).await.context("approved query relation metadata unavailable")?;
        let oid:i64=row.try_get(0)?;let kind:String=row.try_get(1)?;
        ensure!(matches!(kind.as_str(),"r"|"p"|"m")&&row.try_get::<_,bool>(2)?,"saved SELECT relation requires read-only ordinary/partitioned/materialized source");
        // Reject foreign partitions/user-defined types before the query is
        // ever described. Bounded recursive catalog walk, not a row scan.
        let children=tx.query(r#"WITH RECURSIVE tree(oid) AS (
SELECT $1::bigint::oid UNION SELECT i.inhrelid FROM pg_catalog.pg_inherits i JOIN tree t ON t.oid=i.inhparent)
SELECT c.oid::bigint,c.relkind::text,n.nspname::text,c.relname::text,
NOT pg_catalog.has_schema_privilege(n.oid,'CREATE')
FROM tree JOIN pg_catalog.pg_class c ON c.oid=tree.oid JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
ORDER BY c.oid LIMIT 257"#,&[&oid]).await.context("query partition metadata unavailable")?;
        ensure!((1..=256).contains(&children.len()),"saved query partition metadata budget");
        let mut children_schema=Vec::new();
        for child in children{
            let child_oid:i64=child.try_get(0)?;let child_kind:String=child.try_get(1)?;
            ensure!(matches!(child_kind.as_str(),"r"|"p"|"m")&&child.try_get::<_,bool>(4)?,"foreign or writable query partition namespace");
            let columns=tx.query(r#"SELECT a.attname::text,a.atttypid::bigint,a.atttypmod,a.attnotnull,
pg_catalog.format_type(a.atttypid,a.atttypmod),
(n.nspname='pg_catalog' AND ty.oid<16384 OR n.nspname=$2 AND EXISTS(
 SELECT 1 FROM pg_catalog.pg_depend d WHERE d.classid='pg_catalog.pg_type'::regclass AND d.objid=ty.oid
 AND d.deptype='e' AND d.refclassid='pg_catalog.pg_extension'::regclass AND d.refobjid::bigint=$3))
FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_type ty ON ty.oid=a.atttypid
JOIN pg_catalog.pg_namespace n ON n.oid=ty.typnamespace
WHERE a.attrelid=$1::bigint::oid AND a.attnum>0 AND NOT a.attisdropped ORDER BY a.attnum LIMIT 257"#,&[&child_oid,&postgis_schema,&ext_oid]).await.context("query relation column schema unavailable")?;
            ensure!((1..=256).contains(&columns.len()),"query column schema exceeds metadata budget");
            let mut field_schema=Vec::new();for col in columns{
                ensure!(col.try_get::<_,bool>(5)?,"query relation contains an untrusted custom SQL type");
                field_schema.push(json!([col.try_get::<_,String>(0)?,col.try_get::<_,i64>(1)?,col.try_get::<_,i32>(2)?,col.try_get::<_,bool>(3)?,col.try_get::<_,String>(4)?]));
            }
            children_schema.push(json!({"oid":child_oid,"kind":child_kind,"schema":child.try_get::<_,String>(2)?,"table":child.try_get::<_,String>(3)?,"columns":field_schema}));
        }
        relations.push(json!({"oid":oid,"schema":schema,"table":table,"partitions":children_schema}));
    }
    // Describe only the canonical SELECT; no row query, no EXPLAIN ANALYZE.
    let prepared=tx.prepare(&format!("SELECT * FROM ({}) AS q LIMIT 0",select.sql)).await.context("saved query output metadata unavailable")?;
    ensure!(prepared.params().is_empty()&&(1..=128).contains(&prepared.columns().len()),"query output metadata exceeds profile");
    let geom_oid:i64=tx.query_one("SELECT t.oid::bigint FROM pg_catalog.pg_type t JOIN pg_catalog.pg_namespace n ON n.oid=t.typnamespace WHERE n.nspname=$1 AND t.typname='geometry' AND EXISTS(SELECT 1 FROM pg_catalog.pg_depend d WHERE d.classid='pg_catalog.pg_type'::regclass AND d.objid=t.oid AND d.deptype='e' AND d.refclassid='pg_catalog.pg_extension'::regclass AND d.refobjid::bigint=$2)",&[&postgis_schema,&ext_oid]).await.context("trusted geometry type unavailable")?.try_get(0)?;
    let geom_oid=u32::try_from(geom_oid)?;
    let mut columns=BTreeMap::new();for col in prepared.columns(){ensure!(safe_id(col.name())&&columns.insert(col.name().to_owned(),col.type_().clone()).is_none(),"query output columns must have unique safe aliases");}
    ensure!(columns.get(&geometry.column).is_some_and(|t|t.oid()==geom_oid),"declared query geometry column is not PostGIS geometry");
    for (field,kind) in &geometry.fields{
        let typ=columns.get(field).context("declared query field is absent")?;
        ensure!(typ.schema()=="pg_catalog"&&typ.oid()<16384&&field_type(typ.name()).as_ref()==Some(kind),"declared scalar output type differs from query");
    }
    let output=columns.iter().map(|(n,t)|json!([n,t.oid(),t.schema(),t.name()])).collect::<Vec<_>>();
    let fields=geometry.fields.iter().map(|(n,t)|(n.clone(),format!("{t:?}"))).collect::<BTreeMap<_,_>>();
    let fingerprint=digest(&json!({"format":"rms-saved-select-v1","source_scope":source_scope,"data_revision":data_revision,"canonical_query":select.sql,"relations":relations,"output_schema":output,"functions":select.functions,"postgis_schema":postgis_schema,"geometry":{"column":geometry.column,"srid":geometry.srid,"type":geometry.geometry_type},"fields":fields}))?;
    let column_types=geometry.fields.keys().map(|name|(name.clone(),columns[name].name().to_owned())).collect();
    tx.commit().await.context("query metadata transaction completion failed")?;
    Ok(VerifiedSelect{data_revision:data_revision.into(),source_fingerprint:fingerprint,fields:geometry.fields.clone(),geometry_oid:geom_oid,column_types,postgis_schema:postgis_schema.into()})
}

#[cfg(test)]
mod tests{
 use super::*;
 #[tokio::test]
 async fn actual_saved_query_metadata_identity()->Result<()>{
    let Ok(dsn)=std::env::var("RMS_SELECT_TEST_DSN") else{return Ok(())};
    let (mut client,conn)=tokio_postgres::connect(&dsn,tokio_postgres::NoTls).await?;
    let task=tokio::spawn(conn);
    let allowed=BTreeSet::from([("map_tile_test".into(),"tegola_points".into()),("map_tile_test".into(),"tegola_polygons".into())]);
    let query="SELECT p.geom AS shape, upper(p.name) AS title, p.rank * 2 AS score FROM map_tile_test.tegola_points p JOIN map_tile_test.tegola_polygons a ON ST_Intersects(p.geom,a.geom) WHERE p.active AND a.active";
    let compiled=super::super::compile_select(query,&allowed,"public")?;
    let g=GeometryContract{column:"shape".into(),srid:3857,geometry_type:"Point".into(),fields:BTreeMap::from([("title".into(),ScalarType::String),("score".into(),ScalarType::Number)])};
    let first=verify_select(&mut client,&compiled,&g,"fixture-source","fixture-v1","public").await?;
    let same=verify_select(&mut client,&compiled,&g,"fixture-source","fixture-v1","public").await?;
    assert_eq!(first.source_fingerprint,same.source_fingerprint);
    let native=g.read_native(&mut client,&compiled,&first,None,[-180.,-85.,180.,85.]).await?;
    let filtered=g.read_native(&mut client,&compiled,&first,Some(&serde_json::from_value(json!({"op":"eq","column":"title","value":"THIS NAME CANNOT MATCH THE TEST FIXTURE"}))?),[-180.,-85.,180.,85.]).await?;
    let geojson::GeoJson::FeatureCollection(native)=native.geojson else{panic!("native saved query result")};
    let geojson::GeoJson::FeatureCollection(filtered)=filtered.geojson else{panic!("native saved query result")};
    assert!(!native.features.is_empty()&&filtered.features.is_empty());
    assert!(native.features.iter().all(|f| f.properties.as_ref().is_some_and(|p|p.get("title").is_some_and(|v|v.is_string())&&p.get("score").is_some_and(|v|v.is_number()))));
    let changed=verify_select(&mut client,&compiled,&g,"fixture-source","fixture-v2","public").await?;
    assert_ne!(first.source_fingerprint,changed.source_fingerprint);
    let newer=super::super::compile_select(&query.replace("p.rank * 2","p.rank * 3"),&allowed,"public")?;
    assert_ne!(first.source_fingerprint,verify_select(&mut client,&newer,&g,"fixture-source","fixture-v1","public").await?.source_fingerprint);
    let mut wrong=g.clone();wrong.fields.insert("score".into(),ScalarType::String);
    assert!(verify_select(&mut client,&compiled,&wrong,"fixture-source","fixture-v1","public").await.is_err());
    wrong=g.clone();wrong.fields.insert("missing".into(),ScalarType::String);
    assert!(verify_select(&mut client,&compiled,&wrong,"fixture-source","fixture-v1","public").await.is_err());
    println!("SAVED_SELECT_REAL_METADATA_PASS fingerprint={} geometry_oid={} fields={:?}",first.source_fingerprint,first.geometry_oid,first.fields);
    drop(client);task.await??;Ok(())
 }
}
