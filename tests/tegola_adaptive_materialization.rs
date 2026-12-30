//! Real public-source benchmark-only witness. Normal project routes and
//! MapLibre style compatibility are deliberately untouched.
#[path="../src/server/api/native_mvt.rs"]
mod native_mvt;
use anyhow::{ensure,Context,Result};
use geojson::GeoJson;
use map_tile_render_gpu::{geometry::{Scene,Style},tegola_project_cache::TegolaProjectCache,tile::Tile,sources::MVT_BUFFER_PX};
use serde_json::Value;
use std::{path::{Path,PathBuf},time::{Duration,Instant}};
use geozero::mvt::{Message,Tile as MvtTile};

fn read(path:&Path)->Result<Value>{Ok(serde_json::from_slice(&std::fs::read(path)?)?)}
fn tile(v:&Value)->Result<Tile>{
 let a=v.as_array().filter(|a|a.len()==3).context("fixture XYZ")?;
 Tile::new(u8::try_from(a[0].as_u64().context("z")?)?,u32::try_from(a[1].as_u64().context("x")?)?,u32::try_from(a[2].as_u64().context("y")?)?)
}
fn materialize(scene:&Scene,t:Tile,group:&str,fields:&[String])->Result<Vec<u8>>{
 let style=Style{generalize:false,..Style::default()};
 ensure!(style.mvt_supported(t.z),"unsupported simple materialization style");
 let projected=scene.mvt_geometry_projected(t,&style,fields)?;
 let mut budget=native_mvt::Budget::default();
 let layer=native_mvt::encode_layer(group,t,projected,&mut budget,Instant::now()+Duration::from_secs(8))?;
 native_mvt::encode_tile(vec![layer])
}
#[tokio::test]
async fn actual_cached_original_materializes_standard_pbf_without_sql()->Result<()>{
 let Some(result)=std::env::var_os("RMS_ADAPTIVE_MATERIALIZATION_RESULT") else{return Ok(())};
 let result=PathBuf::from(result);
 let store=PathBuf::from(std::env::var_os("RMS_ADAPTIVE_MATERIALIZATION_STORE").context("fixture cache store")?);
 ensure!(native_mvt::available(),"native standard MVT encoder unavailable");
 let cases=read(&result.join("cases.json"))?;
 let cases=cases.as_array().context("fixture cases")?;
 let mut total=0usize;let mut nonempty=0usize;let mut rejected=0usize;
 for round in ["1","2"]{
   let mode=format!("{round}-xyz");
   let folder=result.join(&mode);
   for case in cases{
     let name=case["name"].as_str().context("fixture name")?;
     let parent=tile(&case["parent"])?;
     let info=read(&folder.join(name).join("meta.json"))?;
     let map=info["map"].as_str().context("map")?;
     let group=info["group"].as_str().context("group")?;
     let cache_root=store.join(&mode).join("cache").join("tegola");
     let manifest=cache_root.join("export").join(format!("adaptive-page-{name}")).join(map).join("export.json");
     // Nonexistent socket is deliberate. Neither read_ready nor the existing
     // native standard MVT encoder needs a live PostgreSQL/Tegola process.
     let cache=TegolaProjectCache::open(&manifest,&cache_root.join("cache"),&cache_root.join("unused-fixture.sock"))?;
     ensure!(cache.original_paged_source(group),"missing actual original parent");
     let fields=vec!["name".to_owned(),"label_priority".to_owned()];
     let oracle:GeoJson=serde_json::from_slice(&std::fs::read(folder.join(name).join("oracle.geojson"))?)?;
     let reference=Scene::new(oracle)?;
     let cohorts=read(&folder.join(name).join("initial-cohorts.json"))?;
     let out=folder.join(name).join("standard-materialization");
     std::fs::create_dir_all(&out)?;
     let mut case_nonempty=0usize;let mut case_rejected=0usize;
     for c in cohorts.as_array().context("cohorts")?{
       for row in c["rows"].as_array().context("cohort rows")?{
         let target=tile(&row["tile"])?;
         let t0=Instant::now();
         let item=cache.read_ready_paged_group_async(parent,group,target.lonlat_bounds(MVT_BUFFER_PX)).await?.context("offline original page missing")?;
         let layer=item.layers().iter().find(|l|l.name()==group).context("cached source layer")?;
         let scene=Scene::new(layer.json().clone())?;
         let cached=materialize(&scene,target,group,&fields);
         let elapsed=t0.elapsed().as_secs_f64()*1000.;
         let independent=materialize(&reference,target,group,&fields);
         match (cached,independent){
           (Ok(a),Ok(b))=>{
              ensure!(a==b,"standard MVT materialization differs from independent complete source");
              let decoded=MvtTile::decode(&*a)?;
              ensure!(decoded.layers.len()==1&&decoded.layers[0].name==group,"derived standard layer identity mismatch");
              let l=&decoded.layers[0];ensure!(l.version==2&&l.extent==Some(4096),"invalid standard MVT schema");
              ensure!(l.keys.iter().all(|k|fields.contains(k)),"private source property leaked to standard MVT");
              total+=1;if !l.features.is_empty(){nonempty+=1;case_nonempty+=1;}
              std::fs::write(out.join(format!("{}-{}-{}.pbf",target.z,target.x,target.y)),&a)?;
              println!("ADAPTIVE_STANDARD_FROM_CANONICAL_OK mode={mode} case={name} z={} x={} y={} features={} bytes={} ms={elapsed:.3}",target.z,target.x,target.y,l.features.len(),a.len());
           }
           (Err(a),Err(b))=>{
              // Existing supported geometry-only encoder intentionally
              // fails closed for invalid/collapsed geometry. Both paths
              // must have the same reason; never hide a parity mismatch.
              ensure!(a.to_string()==b.to_string(),"standard MVT materialization failure differs");
              rejected+=1;case_rejected+=1;
              println!("ADAPTIVE_STANDARD_FROM_CANONICAL_UNSUPPORTED mode={mode} case={name} z={} x={} y={} reason={}",target.z,target.x,target.y,a);
           }
           _=>anyhow::bail!("standard MVT materialization availability differs"),
         }
       }
     }
     println!("ADAPTIVE_STANDARD_FROM_CANONICAL_CASE mode={mode} case={name} nonempty={case_nonempty} rejected={case_rejected}");
   }
 }
 ensure!(total>0&&nonempty>0,"no actual nonempty standard MVT materialization witness");
 println!("ADAPTIVE_STANDARD_FROM_CANONICAL_PASS exact={total} nonempty={nonempty} symmetric_unsupported={rejected} offline_producer_unavailable=true");
 Ok(())
}
