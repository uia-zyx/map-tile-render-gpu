//! Actual persistent Go generator integration. Test caller uses local Unix
//! IPC, validates all raw data in Rust and only then commits/publishes.
#[cfg(unix)]
#[tokio::test(flavor="multi_thread",worker_threads=8)]
async fn actual_tegola_two_phase_ipc()->anyhow::Result<()>{
    use anyhow::{ensure,Context};
    use map_tile_render_gpu::{sdk::{Backend,MvtVectorScene,Style,Tile},tegola_project_cache::TegolaProjectCache};
    use sha2::{Digest,Sha256};
    use std::{path::PathBuf,sync::Arc};
    fn sha(bytes:&[u8])->String{Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect()}
    let Ok(manifest)=std::env::var("RUSTMAP_TEGOLA_IPC_MANIFEST")else{return Ok(());};
    let root=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_CACHE")?);
    let socket=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_SOCKET")?);
    let out=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_OUTPUT")?);
    std::fs::create_dir_all(&out)?;
    let cache=Arc::new(TegolaProjectCache::open(std::path::Path::new(&manifest),&root,&socket)?);
    let anchor=Tile::new(14,5000,5000)?;
    let targets=[Tile::new(18,80008,80008)?,Tile::new(22,1280128,1280128)?];
    let warm=std::env::var("RUSTMAP_TEGOLA_IPC_WARM_ONLY").ok().as_deref()==Some("1");
    if std::env::var("RUSTMAP_TEGOLA_IPC_REJECT").ok().as_deref()==Some("1"){
        ensure!(cache.read_ready(targets[0])?.is_none(),"rejection fixture unexpectedly published");
        let err=cache.acquire(targets[0]).await.err().context("dense unvalidated source was accepted")?;
        ensure!(err.to_string().contains("excessive MVT features"),"expected native strict feature rejection, got {err}");
        ensure!(cache.read_ready(targets[0])?.is_none(),"rejected raw MVT became ready");
        let final_path=root.join(cache.map()).join("14").join("5000").join("5000");
        ensure!(!final_path.exists()&&!final_path.with_file_name("5000.rms-proof.json").exists(),"rejected raw MVT was published");
        let pending=root.join(format!(".pending-{}",cache.map()));
        if pending.is_dir(){ensure!(!std::fs::read_dir(pending)?.filter_map(Result::ok).any(|e|e.path().extension().is_some_and(|x|x=="gz")),"aborted pending tile remains");}
        println!("TEGOLA_RUST_IPC_REJECT_PASS strict native feature budget, no official file/proof/pending");
        return Ok(());
    }
    if !warm{ensure!(cache.read_ready(targets[0])?.is_none(),"test must begin with uncommitted parent");}
    let mut tasks=Vec::new();
    for i in 0..8{let c=cache.clone();let target=targets[i%2];
        tasks.push(tokio::spawn(async move{
            let tile=if warm{c.read_ready(target)?.context("missing verified warm key")?}else{c.acquire(target).await?};
            ensure!(tile.encoded().anchor==anchor,"wrong native ancestor");
            Ok::<_,anyhow::Error>(tile)
        }));
    }
    let mut results=Vec::new();for task in tasks{results.push(task.await??);}
    let bytes=results[0].encoded().bytes.clone();let digest=sha(&bytes);
    ensure!(results.iter().all(|t|t.encoded().bytes==bytes),"native IPC returned inconsistent bytes");
    let tile=results.remove(0);drop(results);
    let valid=tile.into_validated(&cache)?;
    ensure!(valid.layers().iter().all(|l|matches!(l.json(),geojson::GeoJson::FeatureCollection(c) if c.features.len()==1)),"actual native IPC selected layers differ");
    let mut visible=0usize;let mut evidence=Vec::new();
    for layer in valid.into_layers(){
        let name=layer.name().to_owned();
        let scene=MvtVectorScene::from_validated_layer(layer)?;
        let mut style=Style::default();style.generalize=false;
        if name=="l_7061726b"{style.fill=[1.,0.,1.,1.];style.stroke=[0.,0.,0.,0.];}
        else if name=="l_706f69"{style.point=[1.,1.,0.,1.];style.radius=5.;}
        style.feature_filter=Some(serde_json::from_value(serde_json::json!({"mode":"all","conditions":[{"input":{"kind":"field","field":"active"},"op":"eq","value":true}]}))?);
        for target in targets{
            let rgba=scene.render_rgba(target,&style,Backend::Cpu)?;
            visible+=rgba.chunks_exact(4).filter(|p|p[3]>0).count();
            let png=scene.render_png(target,&style,Backend::Cpu)?;
            std::fs::write(out.join(format!("{name}-z{}.png",target.z)),&png)?;
            evidence.push(serde_json::json!({"layer":name,"z":target.z,"png_sha256":sha(&png)}));
        }
    }
    ensure!(visible>0,"native test rendered no visible pixels");
    std::fs::write(out.join("validated.pbf.gz"),&bytes)?;
    let receipt=serde_json::json!({"map":cache.map(),"anchor":[14,5000,5000],"sha256":digest,"bytes":bytes.len(),"visible_pixels":visible,"outputs":evidence,"warm_only":warm});
    std::fs::write(out.join(if warm{"native-warm.json"}else{"native-cold.json"}),serde_json::to_vec_pretty(&receipt)?)?;
    println!("TEGOLA_RUST_IPC_PASS {}",receipt);
    Ok(())
}
