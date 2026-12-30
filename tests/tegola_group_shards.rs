//! Actual PostGIS/Tegola group-shard producer/cache integration. No HTTP
//! producer, no per-tile subprocess, no simulated source cache.
use anyhow::{ensure,Result};
use map_tile_render_gpu::{tegola_project_cache::TegolaProjectCache,sdk::{Tile,Style,MvtVectorScene,Backend}};
use std::{path::Path,collections::BTreeSet};
fn set(v:&[&str])->BTreeSet<String>{v.iter().map(|s|s.to_string()).collect()}
#[cfg(unix)]
#[tokio::test]
async fn actual_group_shard_overlap_and_warm_restart()->Result<()>{
    let Ok(manifest)=std::env::var("RUSTMAP_GROUP_MANIFEST")else{return Ok(())};
    let root=std::env::var("RUSTMAP_GROUP_CACHE")?;
    let socket=std::env::var("RUSTMAP_GROUP_SOCKET")?;
    let out=std::path::PathBuf::from(std::env::var("RUSTMAP_GROUP_OUTPUT")?);
    std::fs::create_dir_all(&out)?;
    let source=TegolaProjectCache::open(Path::new(&manifest),Path::new(&root),Path::new(&socket))?;
    ensure!(source.group_shards_enabled(),"fixture group layout missing");
    let a="l_7061726b";let b="l_706f69";let c="l_656d707479";
    let target=Tile::new(14,5000,5000)?;
    let left=set(&[a,b]);let right=set(&[b,c]);
    let (one,two)=tokio::join!(source.acquire_groups_with(target,&left,||async{Ok(())}),source.acquire_groups_with(target,&right,||async{Ok(())}));
    let one=one?;let two=two?;
    if std::env::var("RUSTMAP_GROUP_EXPECT_COLD").as_deref()==Ok("1"){
        ensure!(one.is_native_prevalidated()||two.is_native_prevalidated(),"exact validated cold subset was decoded twice instead of reused");
    }
    for (tile,expected) in [(one,left),(two,right)]{
        let decoded=tile.into_validated(&source)?;
        let names=decoded.layers().iter().map(|l|l.name().to_owned()).collect::<BTreeSet<_>>();
        ensure!(names==expected,"group subset scene identity differs");
    }
    let all=source.acquire(target).await?;
    let raw=all.encoded().bytes.clone();std::fs::write(out.join("aggregate.pbf.gz"),&raw)?;
    let decoded=all.into_validated(&source)?;
    ensure!(decoded.layers().len()==3,"aggregate lost declared empty group");
    let mut report=Vec::new();
    for layer in decoded.into_layers(){
        let name=layer.name().to_owned();
        let geometry=layer.json();
        let geojson::GeoJson::FeatureCollection(fc)=geometry else{anyhow::bail!("expected feature collection")};
        let count=fc.features.len();ensure!(if name==c{count==0}else{count>0},"empty/nonempty group differs");
        let mut style=Style::default();style.generalize=false;
        let scene=MvtVectorScene::from_validated_layer(layer)?;
        let rgba=scene.render_rgba(target,&style,Backend::Cpu)?;
        ensure!(rgba.chunks_exact(4).any(|p|p[3]>0)==(name!=c),"native group drawing differs");
        std::fs::write(out.join(format!("{name}.png")),scene.render_png(target,&style,Backend::Cpu)?)?;
        report.push((name,count));
    }
    let warm=source.acquire(Tile::new(22,5000<<8,5000<<8)?).await?.into_encoded();
    ensure!(warm.anchor==target&&warm.bytes==raw,"same-group overzoom changed source bytes");
    ensure!(source.acquire_groups_with(target,&set(&["l_deadbeef"]),||async{Ok(())}).await.is_err(),"unknown group accepted");
    let generation=Path::new(&root).join(source.map());ensure!(!generation.join("14/5000/5000").exists(),"persisted duplicate aggregate tile");
    for name in [a,b,c]{
        let path=generation.join(name).join("14/5000/5000");
        ensure!(path.is_file()&&path.with_file_name("5000.rms-proof.json").is_file(),"group proof or official key missing");
        std::fs::copy(&path,out.join(format!("{name}.pbf.gz")))?;
    }
    // Corruption of one independent physical group must not poison
    // unrelated ready proofs or permit a partial aggregate. Restore only
    // these disposable fixture files after the fail-closed assertions.
    let p=generation.join(b).join("14/5000/5000");let original=std::fs::read(&p)?;
    let mut broken=original.clone();broken[0]^=1;std::fs::write(&p,&broken)?;
    let bad=source.read_ready_groups_async(target,&set(&[b])).await;
    let unaffected=source.read_ready_groups_async(target,&set(&[a])).await;
    let aggregate=source.read_ready_groups_async(target,&set(&[a,b,c])).await;
    std::fs::write(&p,&original)?;
    ensure!(bad.is_err()&&aggregate.is_err()&&unaffected?.is_some(),"corrupt group proof was accepted or poisoned other group");
    let empty_proof=generation.join(c).join("14/5000/5000.rms-proof.json");
    let held=empty_proof.with_extension("test-held");std::fs::rename(&empty_proof,&held)?;
    let missing=source.read_ready_groups_async(target,&set(&[a,b,c])).await;
    let still_ready=source.read_ready_groups_async(target,&set(&[a,b])).await;
    std::fs::rename(&held,&empty_proof)?;
    ensure!(missing?.is_none()&&still_ready?.is_some(),"unpublished empty group was treated ready or blocked unrelated groups");
    println!("TEGOLA_GROUP_CORRUPTION_ISOLATION_PASS");
    std::fs::write(out.join("report.json"),serde_json::to_string(&report)?)?;
    println!("TEGOLA_ACTUAL_GROUP_SHARD_PASS {:?}",report);Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn actual_group_shard_cross_process_overlap()->Result<()>{
    let Ok(role)=std::env::var("RUSTMAP_GROUP_CROSS_ROLE")else{return Ok(())};
    let manifest=std::env::var("RUSTMAP_GROUP_MANIFEST")?;let root=std::env::var("RUSTMAP_GROUP_CACHE")?;
    let socket=std::env::var("RUSTMAP_GROUP_SOCKET")?;let barrier=std::path::PathBuf::from(std::env::var("RUSTMAP_GROUP_CROSS_BARRIER")?);
    let groups=match role.as_str(){"left"=>set(&["l_7061726b","l_706f69"]),"right"=>set(&["l_706f69","l_656d707479"]),_=>anyhow::bail!("unknown fixture role")};
    let source=TegolaProjectCache::open(Path::new(&manifest),Path::new(&root),Path::new(&socket))?;
    let target=Tile::new(14,5001,5000)?;
    std::fs::write(barrier.join(format!("{role}.ready")),b"ready")?;
    tokio::time::timeout(std::time::Duration::from_secs(30),async{
        while !barrier.join("go").is_file(){tokio::time::sleep(std::time::Duration::from_millis(10)).await;}
    }).await?;
    let tile=source.acquire_groups_with(target,&groups,||async{Ok(())}).await?;
    let decoded=tile.into_validated(&source)?;
    ensure!(decoded.layers().iter().map(|l|l.name().to_owned()).collect::<BTreeSet<_>>()==groups,"cross process source subset differs");
    println!("TEGOLA_GROUP_CROSS_PROCESS_PASS {role}");Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn actual_dense_group_old_new_generation_admission()->Result<()>{
    let Ok(manifest)=std::env::var("RUSTMAP_DENSE_MANIFEST")else{return Ok(())};
    let root=std::env::var("RUSTMAP_DENSE_CACHE")?;
    let socket=std::env::var("RUSTMAP_DENSE_SOCKET")?;
    let out=std::path::PathBuf::from(std::env::var("RUSTMAP_DENSE_OUTPUT")?);
    std::fs::create_dir_all(&out)?;
    let source=TegolaProjectCache::open(Path::new(&manifest),Path::new(&root),Path::new(&socket))?;
    let target=Tile::new(8,160,93)?;
    let groups=set(&["l_64656e7365"]);
    let result=source.acquire_groups_with(target,&groups,||async{Ok(())}).await;
    if std::env::var("RUSTMAP_DENSE_EXPECT_REJECT").as_deref()==Ok("1"){
        let fault=result.err().expect("old immutable group must reject dense decoded layer");
        let fault=map_tile_render_gpu::tegola_project_cache::CacheFault::from_error(&fault,"fixture",Some(target));
        ensure!(fault.cause=="native_layer_bytes","old dense group fault differs: {fault}");
        ensure!(!Path::new(&root).join(source.map()).join("l_64656e7365/8/160/93.rms-proof.json").exists(),"old rejection published a proof");
        println!("TEGOLA_DENSE_OLD_GENERATION_REJECT_PASS");return Ok(());
    }
    let tile=result?;
    let encoded=tile.encoded().bytes.clone();
    let raw=tile.into_validated(&source)?;
    ensure!(raw.decode_reservation().is_some()&&raw.decoded_budget_bytes()>8*1024*1024&&raw.decoded_budget_bytes()<32*1024*1024,"dense group must consume admitted existing aggregate allowance");
    let estimated=raw.decoded_budget_bytes();
    let _reservation=raw.decode_reservation();
    let layer=raw.into_layers().pop().unwrap();
    let native=MvtVectorScene::from_validated_layer(layer)?;
    let oracle_json=std::fs::read_to_string(std::env::var("RUSTMAP_DENSE_ORACLE")?)?;
    let oracle=map_tile_render_gpu::sdk::VectorScene::from_geojson(&oracle_json)?;
    ensure!(native.metadata().feature_count==5800&&oracle.metadata().feature_count==5800,"dense producer lost features");
    let mut style=Style::default();style.generalize=false;style.fill=[0.35,0.65,0.25,1.];style.stroke=[0.,0.,0.,0.];style.width=0.;
    let rgba=native.render_rgba(target,&style,Backend::Cpu)?;
    let reference=oracle.render_rgba(target,&style,Backend::Cpu)?;
    ensure!(rgba==reference&&rgba.chunks_exact(4).any(|p|p[3]>0),"dense native PNG differs from independent original geometry oracle");
    std::fs::write(out.join("dense.png"),native.render_png(target,&style,Backend::Cpu)?)?;
    std::fs::write(out.join("dense.pbf.gz"),encoded)?;
    println!("TEGOLA_DENSE_REAL_NATIVE_RGBA_PASS estimated={estimated} features=5800");Ok(())
}
