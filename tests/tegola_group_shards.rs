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
    for (tile,expected) in [(one?,left),(two?,right)]{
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
    std::fs::write(out.join("report.json"),serde_json::to_string(&report)?)?;
    println!("TEGOLA_ACTUAL_GROUP_SHARD_PASS {:?}",report);Ok(())
}
