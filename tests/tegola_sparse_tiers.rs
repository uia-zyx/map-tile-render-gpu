//! Actual sparse physical detail-tier benchmark inside one logical z14 region.
//! Uses production native verified Go IPC client, not direct fixture decoding.
//! The 16x16 z22 window is one z18 tile, not a whole-world or whole-z14 claim.
#[cfg(unix)]
#[tokio::test(flavor="multi_thread",worker_threads=8)]
async fn actual_sparse_detail_tiers()->anyhow::Result<()>{
    use anyhow::{ensure,Context};
    use map_tile_render_gpu::{sdk::{Backend,MvtVectorScene,Style,Tile},tegola_project_cache::{TegolaProjectCache,CacheFault,CacheFaultClass},mvt_decode::ancestor_tile};
    use sha2::{Digest,Sha256};
    use serde_json::{json,Value};
    use std::{collections::{BTreeMap,BTreeSet},path::PathBuf,sync::Arc,time::Instant};
    fn sha(bytes:&[u8])->String{Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect()}
    fn percentile(mut values:Vec<u64>,num:usize,den:usize)->f64{
        values.sort_unstable();values[(values.len()-1)*num/den] as f64/1000.
    }
    let Ok(manifest)=std::env::var("RUSTMAP_TEGOLA_IPC_MANIFEST")else{return Ok(())};
    let root=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_CACHE")?);
    let socket=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_SOCKET")?);
    let output=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_OUTPUT")?);
    std::fs::create_dir_all(&output)?;
    let cache=Arc::new(TegolaProjectCache::open(std::path::Path::new(&manifest),&root,&socket)?);
    let cap=cache.maxzoom();let warm=std::env::var("RUSTMAP_TEGOLA_SPARSE_WARM").ok().as_deref()==Some("1");
    let reject=std::env::var("RUSTMAP_TEGOLA_SPARSE_REJECT").ok().as_deref()==Some("1");
    let start=Tile::new(22,1280128,1280128)?;
    let logical=ancestor_tile(start,14)?;
    ensure!((logical.z,logical.x,logical.y)==(14,5000,5000),"wrong logical region");
    if reject{
        ensure!(cap==14&&cache.read_ready(start)?.is_none(),"dense rejection fixture begins unpublished");
        let err=cache.acquire(start).await.err().context("dense z14 physical parent accepted unexpectedly")?;
        ensure!(cache.read_ready(start)?.is_none(),"rejected dense source published");
        // Exact typed production refusal: a dense physical MVT parent
        // exceeded the native dictionary value count: 60,001 unique names plus
        // 60,001 unique ranks (and one shared boolean) exceed 100,000 values.
        // The separate shared-cache fixture exercises 100,001 feature rows
        // with constant attributes; do not conflate these two bounds.
        // Do not match the pre-typed free-form error string.
        let fault=err.downcast_ref::<CacheFault>().context("dense rejection lacks typed native admission fault")?;
        ensure!(fault.class==CacheFaultClass::Budget&&fault.cause=="native_value_count"&&fault.phase=="native_decode"&&fault.anchor==Some(logical),"unexpected dense rejection class or physical anchor: {fault}");
        let record=json!({"cap":cap,"logical_region":[14,5000,5000],"rejected":true,"reason":fault.to_string(),"cause":fault.cause,"phase":fault.phase,"class":"Budget","source_anchor":[logical.z,logical.x,logical.y]});
        std::fs::write(output.join("reject.json"),serde_json::to_vec_pretty(&record)?)?;
        println!("TEGOLA_SPARSE_DENSE_REJECT {record}");return Ok(())
    }
    ensure!([18,19,20,22].contains(&cap),"invalid comparative detail cap");
    let targets=(0..16).flat_map(|dy|(0..16).map(move|dx|Tile::new(22,start.x+dx,start.y+dy).unwrap())).collect::<Vec<_>>();
    let expected=(1usize<<(cap-18))*(1usize<<(cap-18));
    let expected_anchors=targets.iter().map(|t|ancestor_tile(*t,cap).map(|a|(a.z,a.x,a.y))).collect::<anyhow::Result<BTreeSet<_>>>()?;
    ensure!(expected_anchors.len()==expected&&targets.iter().all(|t|ancestor_tile(*t,14).ok()==Some(logical)),"unexpected sparse benchmark coverage");
    if !warm{ensure!(cache.read_ready(start)?.is_none(),"cold tier already ready");}
    let wall=Instant::now();let mut tasks=Vec::new();
    for worker in 0..8{
        let cache=cache.clone();let assigned=targets.iter().copied().enumerate().filter(|(i,_)|i%8==worker).collect::<Vec<_>>();
        tasks.push(tokio::spawn(async move{
            let mut rows=Vec::new();
            for(i,target) in assigned{
                let tick=Instant::now();
                // Normal runtime acquire; on warm run helper has been stopped.
                let tile=cache.acquire(target).await?;
                let micros=tick.elapsed().as_micros() as u64;
                let anchor=tile.encoded().anchor;
                ensure!(anchor==ancestor_tile(target,cap)?,"wrong physical anchor");
                rows.push((i,anchor.z,anchor.x,anchor.y,tile.encoded().bytes.len(),sha(&tile.encoded().bytes),micros));
            }
            Ok::<_,anyhow::Error>(rows)
        }));
    }
    let mut rows=Vec::new();for task in tasks{rows.extend(task.await??);}
    let wall_ms=wall.elapsed().as_secs_f64()*1000.;rows.sort_by_key(|r|r.0);
    ensure!(rows.len()==256,"lost target requests");
    let mut by_anchor=BTreeMap::new();
    for &(i,z,x,y,bytes,ref digest,_) in &rows{
        let key=format!("{z}/{x}/{y}");
        if let Some((old_bytes,old_digest))=by_anchor.insert(key,(bytes,digest.clone())){ensure!(old_bytes==bytes&&old_digest==*digest,"same anchor different bytes");}
        ensure!(i<targets.len(),"invalid target index");
    }
    ensure!(by_anchor.len()==expected,"unexpected physical key count");
    // Native PNG samples include actual strict typed decode and renderer,
    // separately timed from MapLibre/raw verified proof acquisition.
    let mut samples=Vec::new();let mut visible=0usize;
    for i in [0usize,15,51,85,136,170,240,255]{
        let target=targets[i];let tick=Instant::now();let tile=cache.acquire(target).await?;
        let validated=tile.into_validated(&cache)?;
        let mut pngs=Vec::new();
        for layer in validated.into_layers(){
            let name=layer.name().to_owned();let scene=MvtVectorScene::from_validated_layer(layer)?;
            let mut style=Style::default();style.generalize=false;style.point=[1.,0.4,0.1,1.];style.radius=2.;style.fill=[0.1,0.6,0.3,1.];style.stroke=[0.,0.,0.,0.];style.width=0.;
            let rgba=scene.render_rgba(target,&style,Backend::Cpu)?;visible+=rgba.chunks_exact(4).filter(|p|p[3]>0).count();
            let png=scene.render_png(target,&style,Backend::Cpu)?;
            std::fs::write(output.join(format!("sample-{i}-{name}.png")),&png)?;
            pngs.push(json!({"layer":name,"sha256":sha(&png)}));
        }
        samples.push(json!({"index":i,"target":[target.z,target.x,target.y],"decode_and_render_ms":tick.elapsed().as_secs_f64()*1000.,"png":pngs}));
    }
    ensure!(visible>0,"actual dense feature fixture rendered no native pixels");
    let latencies=rows.iter().map(|r|r.6).collect::<Vec<_>>();
    let report=json!({"cap":cap,"logical_region":[14,5000,5000],"window":"16x16 z22 children inside one z18 tile","requests":256,"concurrency":8,"warm":warm,
        "physical_keys":expected,"unique_encoded_bytes":by_anchor.values().map(|v|v.0).sum::<usize>(),
        "cold_or_warm_acquire_wall_ms":wall_ms,"request_p50_ms":percentile(latencies.clone(),50,100),"request_p95_ms":percentile(latencies,95,100),
        "anchors":by_anchor,"samples":samples,"visible_native_pixels":visible});
    if warm{
        let cold:Value=serde_json::from_slice(&std::fs::read(output.join("cold.json"))?)?;
        ensure!(cold["anchors"]==report["anchors"],"warm parent digests differ");
        let a=cold["samples"].as_array().context("cold native samples missing")?;let b=report["samples"].as_array().context("warm samples missing")?;
        ensure!(a.len()==b.len()&&a.iter().zip(b).all(|(x,y)|x["png"]==y["png"]),"warm native sample PNG differs");
    }
    std::fs::write(output.join(if warm{"warm.json"}else{"cold.json"}),serde_json::to_vec_pretty(&report)?)?;
    println!("TEGOLA_SPARSE_DETAIL_PASS cap={cap} warm={warm} keys={expected} wall_ms={wall_ms:.3} native_pixels={visible}");
    Ok(())
}
