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
        let fault=map_tile_render_gpu::tegola_project_cache::CacheFault::from_error(&err,"test",None);
        ensure!(fault.cause=="native_feature_count"&&fault.class==map_tile_render_gpu::tegola_project_cache::CacheFaultClass::Budget,"expected native strict feature rejection, got {err}");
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

/// Actual PostgreSQL cold queries are blocked by a held table lock while
/// these clients prove that already published warm keys still complete.
/// The Python fixture releases the lock only after observing the warm receipt.
#[cfg(unix)]
#[tokio::test(flavor="multi_thread",worker_threads=8)]
async fn actual_tegola_mixed_cold_warm()->anyhow::Result<()>{
    use anyhow::{ensure,Context};
    use map_tile_render_gpu::{sdk::Tile,tegola_project_cache::{TegolaProjectCache,acquisition_counters}};
    use sha2::{Digest,Sha256};
    use std::{path::PathBuf,sync::Arc,time::{Instant,Duration}};
    let Ok(n)=std::env::var("RUSTMAP_TEGOLA_IPC_MIXED_CLIENTS")else{return Ok(());};
    let n:usize=n.parse()?;ensure!([1,2,4,8,16].contains(&n),"invalid client fixture count");
    let manifest=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_MANIFEST")?);
    let root=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_CACHE")?);
    let socket=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_SOCKET")?);
    let out=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_OUTPUT")?);
    std::fs::create_dir_all(&out)?;
    let cache=Arc::new(TegolaProjectCache::open(&manifest,&root,&socket)?);
    let warm=Tile::new(18,80008,80008)?;
    let expected=cache.read_ready(warm)?.context("missing initial warm fixture")?.encoded().bytes.clone();
    let before=acquisition_counters();
    let mut cold=Vec::new();
    for i in 0..n{
        let target=Tile::new(14,5100+n as u32*16+i as u32,5000)?;
        ensure!(cache.read_ready(target)?.is_none(),"cold fixture already cached");
        for _ in 0..2{
            let c=cache.clone();
            cold.push(tokio::spawn(async move{
                let start=Instant::now();let tile=c.acquire(target).await?;
                ensure!(tile.encoded().anchor==target,"wrong cold anchor");
                let digest=Sha256::digest(&tile.encoded().bytes).iter().map(|b|format!("{b:02x}")).collect::<String>();
                Ok::<_,anyhow::Error>((i,start.elapsed().as_secs_f64()*1000.,digest))
            }));
        }
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut hits=Vec::new();
    for _ in 0..n{
        let c=cache.clone();let expected=expected.clone();
        hits.push(tokio::spawn(async move{
            let start=Instant::now();let tile=c.acquire(warm).await?;
            ensure!(tile.encoded().bytes==expected,"warm bytes changed while cold SQL blocked");
            Ok::<_,anyhow::Error>(start.elapsed().as_secs_f64()*1000.)
        }));
    }
    let mut warm_ms=Vec::new();for task in hits{warm_ms.push(task.await??);}
    // All duplicate waiters must have joined before releasing the real
    // table lock. At capacity, a seventeenth distinct key fails fast and
    // reserves no producer slot. Cancel the first caller; the detached
    // leader and its other waiter must still validate/publish once.
    let until=Instant::now()+Duration::from_secs(3);
    while acquisition_counters().cold_joined-before.cold_joined<n as u64&&Instant::now()<until{
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    ensure!(acquisition_counters().cold_joined-before.cold_joined==n as u64,"cold duplicate waiters did not all join");
    if n==16{
        let overflow=Tile::new(14,5500,5000)?;
        let error=cache.acquire(overflow).await.err().context("seventeenth cold key was accepted")?;
        ensure!(error.to_string().contains("queue full"),"unexpected cold saturation error {error}");
        ensure!(cache.read_ready(overflow)?.is_none(),"rejected key published");
    }
    let canceled=cold.remove(0);canceled.abort();
    ensure!(canceled.await.err().is_some_and(|e|e.is_cancelled()),"first waiter cancellation was not observed");
    // The test supervisor checks this receipt while it still holds the SQL
    // table lock, then releases the actual cold queries.
    std::fs::write(out.join("warm-done.json"),serde_json::to_vec(&warm_ms)?)?;
    let mut cold_ms=Vec::new();let mut hashes=std::collections::BTreeMap::new();
    for task in cold{
        let (i,ms,digest)=task.await??;cold_ms.push(ms);
        if let Some(prior)=hashes.insert(i,digest.clone()){ensure!(prior==digest,"same-key flight bytes differ");}
    }
    let after=acquisition_counters();
    ensure!(after.cold_started-before.cold_started==n as u64,"unexpected cold SQL leaders");
    ensure!(after.cold_validated-before.cold_validated==n as u64,"duplicate Rust publication validation");
    ensure!(after.cold_joined-before.cold_joined==n as u64,"same-key waiter did not coalesce");
    ensure!(after.warm_hits-before.warm_hits==n as u64,"warm path did not complete as expected");
    let report=serde_json::json!({"clients":n,"distinct_cold_keys":n,"cold_requests":2*n,"cancelled_waiters":1,"capacity_rejected":n==16,"warm_requests":n,"warm_ms":warm_ms,"cold_ms":cold_ms,"cold_started":after.cold_started-before.cold_started,"cold_validated":after.cold_validated-before.cold_validated,"cold_joined":after.cold_joined-before.cold_joined,"warm_hits":after.warm_hits-before.warm_hits});
    std::fs::write(out.join("mixed.json"),serde_json::to_vec_pretty(&report)?)?;
    println!("TEGOLA_MIXED_WARM_COLD_PASS {}",report);Ok(())
}

// Independent unquantized PostGIS fidelity diagnostic, not an encoded
// round-trip oracle. The private Go staging snapshot is never published
// before Rust's actual validation; rejected snapshots are diagnostic-only.
#[cfg(unix)]
#[tokio::test(flavor="multi_thread",worker_threads=4)]
async fn actual_tegola_unquantized_fidelity()->anyhow::Result<()>{
    use anyhow::{ensure,Context};
    use map_tile_render_gpu::{sdk::{Backend,MvtSourceTile,MvtVectorScene,Style,Tile,VectorScene},tegola_project_cache::TegolaProjectCache,mvt_decode::ancestor_tile};
    use sha2::{Digest,Sha256};
    use serde_json::{Value,json};
    use geojson::{GeoJson,Feature,FeatureCollection};
    use std::{collections::BTreeMap,path::{Path,PathBuf},time::Duration};
    use tokio::io::{AsyncReadExt,AsyncWriteExt,AsyncBufReadExt};
    fn sha(bytes:&[u8])->String{Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect()}
    fn features(g:&GeoJson)->anyhow::Result<&[Feature]>{match g{GeoJson::FeatureCollection(c)=>Ok(&c.features),_=>anyhow::bail!("expected feature collection")}}
    fn feature_key(f:&Feature)->anyhow::Result<&str>{f.properties.as_ref().and_then(|p|p.get("feature_key")).and_then(Value::as_str).context("missing typed feature key")}
    fn collection(rows:Vec<Feature>)->GeoJson{GeoJson::FeatureCollection(FeatureCollection{bbox:None,features:rows,foreign_members:None})}
    fn dimension(f:&Feature)->&'static str{use geojson::Value::*;match f.geometry.as_ref().map(|g|&g.value){
        Some(Point(_)|MultiPoint(_))=>"point",Some(LineString(_)|MultiLineString(_))=>"line",Some(Polygon(_)|MultiPolygon(_))=>"polygon",_=>"other"}}
    fn mask(pixels:&[u8])->Vec<bool>{pixels.chunks_exact(4).map(|p|p[3]>0).collect()}
    fn metrics(a:&[bool],b:&[bool])->Value{
        let original=a.iter().filter(|v|**v).count();let encoded=b.iter().filter(|v|**v).count();
        let intersection=a.iter().zip(b).filter(|(x,y)|**x&&**y).count();
        let union=original+encoded-intersection;
        json!({"original_pixels":original,"encoded_pixels":encoded,"intersection":intersection,"union":union,
            "alpha_iou":if union==0{None}else{Some(intersection as f64/union as f64)}})
    }
    fn safe_id(s:&str)->String{s.as_bytes().iter().map(|b|format!("{b:02x}")).collect()}
    async fn private_prepare(socket:&Path,root:&Path,map:&str,target:Tile,anchor:Tile)->anyhow::Result<Vec<u8>>{
        let reply=tokio::time::timeout(Duration::from_secs(30),async{
            let mut socket=tokio::net::UnixStream::connect(socket).await?;
            let mut req=serde_json::to_vec(&json!({"op":"prepare","z":target.z,"x":target.x,"y":target.y}))?;req.push(b'\n');
            socket.write_all(&req).await?;
            let mut reader=tokio::io::BufReader::new(socket).take(4097);let mut line=Vec::new();reader.read_until(b'\n',&mut line).await?;
            ensure!(line.len()<=4096&&line.last()==Some(&b'\n'),"invalid prepare response");
            Ok::<Value,anyhow::Error>(serde_json::from_slice(&line)?)
        }).await??;
        ensure!(reply["ok"].as_bool()==Some(true)&&reply["z"].as_u64()==Some(u64::from(anchor.z))&&reply["x"].as_u64()==Some(u64::from(anchor.x))&&reply["y"].as_u64()==Some(u64::from(anchor.y)),"precision fixture prepare failed");
        let p=if reply["hit"].as_bool()==Some(true){root.join(map).join(anchor.z.to_string()).join(anchor.x.to_string()).join(anchor.y.to_string())}else{
            ensure!(reply["prepared"].as_bool()==Some(true),"fixture expected private staging");
            let token=reply["token"].as_str().context("missing pending token")?;
            ensure!(token.len()==32&&token.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')),"invalid fixture token");
            let key=format!(".pending-{map}/{token}.pbf.gz");
            ensure!(reply["staging_key"].as_str()==Some(key.as_str()),"fixture staged key differs");
            root.join(key)
        };
        let m=std::fs::symlink_metadata(&p)?;ensure!(m.is_file()&&m.len()>0&&m.len()<=2097152,"invalid fixture staged file");
        let raw=std::fs::read(&p)?;
        ensure!(reply["sha256"].as_str()==Some(sha(&raw).as_str()),"fixture staged digest differs");
        Ok(raw)
    }
    let Ok(oracle_path)=std::env::var("RUSTMAP_TEGOLA_FIDELITY_ORACLE")else{return Ok(());};
    let manifest=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_MANIFEST")?);
    let root=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_CACHE")?);
    let socket=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_SOCKET")?);
    let output=PathBuf::from(std::env::var("RUSTMAP_TEGOLA_IPC_OUTPUT")?);
    std::fs::create_dir_all(&output)?;
    let input:Value=serde_json::from_slice(&std::fs::read(oracle_path)?)?;
    let cache=TegolaProjectCache::open(&manifest,&root,&socket)?;
    let cap=cache.maxzoom();
    let targets=input["targets"].as_array().context("missing precision targets")?.iter().map(|r|Tile::new(r[0].as_u64().unwrap() as u8,r[1].as_u64().unwrap() as u32,r[2].as_u64().unwrap() as u32)).collect::<Result<Vec<_>,_>>()?;
    ensure!(targets.len()==2&&targets[0].z==22&&targets[1].z==22&&targets[0].x+1==targets[1].x&&targets[0].y==targets[1].y,"precision fixture must straddle adjacent z22 targets");
    let warm=std::env::var("RUSTMAP_TEGOLA_IPC_WARM_ONLY").ok().as_deref()==Some("1");
    let mut report=Vec::new();
    let mut masks=BTreeMap::<(usize,String,String,String),(Vec<bool>,Vec<bool>)>::new();
    let mut original_visible=0usize;
    for (index,target) in targets.iter().copied().enumerate(){
        let anchor=ancestor_tile(target,target.z.min(cap))?;
        let (raw,published,rejection)=if warm{
            match cache.read_ready(target)?{
                Some(tile)=>(tile.encoded().bytes.clone(),true,None),
                None=>{report.push(json!({"target":[target.z,target.x,target.y],"anchor":[anchor.z,anchor.x,anchor.y],"published":false,"warm_unavailable":true}));continue;}
            }
        }else{
            // The test alone records private staged bytes to diagnose a
            // rejected quantization result. The ordinary Rust client still
            // validates and commits, or aborts, the exact same pending tile.
            let raw=private_prepare(&socket,&root,cache.map(),target,anchor).await?;
            match cache.acquire(target).await{
                Ok(tile)=>{ensure!(tile.encoded().bytes==raw,"published bytes differ from private diagnostic");(raw,true,None)}
                Err(error)=>{ensure!(cache.read_ready(target)?.is_none(),"rejected precision output was published");(raw,false,Some(error.to_string()))}
            }
        };
        let prefix=format!("target-{index}");
        std::fs::write(output.join(format!("{prefix}-{}.pbf.gz",if published{"verified"}else{"private-rejected"})),&raw)?;
        let parsed=MvtSourceTile::from_bytes(anchor,&raw)?;
        let mut layer_reports=Vec::new();
        for project_spec in cache.specs(){
            let spec=&project_spec.layer;let name=&spec.name;
            let source:GeoJson=serde_json::from_value(input["layers"][name.as_str()].clone())?;
            let encoded=parsed.decode_layer(spec)?;
            let originals=features(&source)?;let actuals=features(&encoded)?;
            let mut by_key=Vec::new();
            for original in originals{
                let key=feature_key(original)?;
                let matching=actuals.iter().filter(|f|feature_key(f).ok()==Some(key)).cloned().collect::<Vec<_>>();
                let props_match=!matching.is_empty()&&matching.iter().all(|f|f.properties==original.properties);
                let kinds=matching.iter().map(dimension).collect::<Vec<_>>();
                let mut selected=spec.clone();
                selected.filter=Some(serde_json::from_value(json!({"op":"eq","column":"feature_key","value":key}))?);
                let encoded_scene=MvtVectorScene::from_tile(&parsed,&selected)?;
                let original_scene=VectorScene::new(collection(vec![original.clone()]))?;
                let kind=dimension(original);
                let mut base=Style::default();base.generalize=false;
                base.fill=if kind=="polygon"{[0.1,0.65,0.8,1.]}else{[0.;4]};
                base.stroke=if kind=="line"{[0.9,0.2,0.15,1.]}else{[0.;4]};
                base.width=if kind=="line"{1.5}else{0.};
                base.point=if kind=="point"{[0.95,0.7,0.1,1.]}else{[0.;4]};
                base.radius=if kind=="point"{3.}else{0.};
                let mut modes=vec![("geometry",base.clone())];
                if kind=="line"||kind=="point"{
                    let mut styled=base;
                    if kind=="line"{styled.dash=Some([3.,2.]);}
                    styled.label=Some(serde_json::from_value(json!({"field":"name","min_zoom":0,"max_zoom":22,"size":12}))?);
                    modes.push(("label_dash",styled));
                }
                let mut comparisons=Vec::new();
                for (mode,style) in modes{
                    let reference=original_scene.render_rgba(target,&style,Backend::Cpu)?;
                    let raster=encoded_scene.render_rgba(target,&style,Backend::Cpu)?;
                    let a=mask(&reference);let b=mask(&raster);
                    if mode=="geometry"{original_visible+=a.iter().filter(|v|**v).count();}
                    let data=metrics(&a,&b);
                    let base_name=format!("{prefix}-{}-{}-{mode}",safe_id(name),safe_id(key));
                    std::fs::write(output.join(format!("{base_name}-original.png")),original_scene.render_png(target,&style,Backend::Cpu)?)?;
                    std::fs::write(output.join(format!("{base_name}-mvt.png")),encoded_scene.render_png(target,&style,Backend::Cpu)?)?;
                    masks.insert((index,name.to_string(),key.to_owned(),mode.to_owned()),(a,b));
                    comparisons.push(json!({"mode":mode,"pixels":data}));
                }
                by_key.push(json!({"feature_key":key,"original_kind":kind,"encoded_kinds":kinds,"encoded_count":matching.len(),"typed_properties_equal":props_match,"comparisons":comparisons}));
            }
            layer_reports.push(json!({"layer":name,"original_count":originals.len(),"encoded_count":actuals.len(),"features":by_key}));
        }
        report.push(json!({"target":[target.z,target.x,target.y],"anchor":[anchor.z,anchor.x,anchor.y],"published":published,"diagnostic_only":!published,"rejection":rejection,"sha256":sha(&raw),"bytes":raw.len(),"layers":layer_reports}));
    }
    ensure!(warm||original_visible>0,"independent native reference rendered no visible pixels");
    let mut seams=Vec::new();
    for ((index,layer,key,mode),(a0,b0))in &masks{
        if *index!=0{continue;}
        if let Some((a1,b1))=masks.get(&(1,layer.clone(),key.clone(),mode.clone())){
            let original_break=(0..256).filter(|&y|a0[y*256+255]!=a1[y*256]).count();
            let encoded_break=(0..256).filter(|&y|b0[y*256+255]!=b1[y*256]).count();
            let edge_change=(0..256).filter(|&y|a0[y*256+255]!=b0[y*256+255]||a1[y*256]!=b1[y*256]).count();
            seams.push(json!({"layer":layer,"feature_key":key,"mode":mode,"original_break_rows":original_break,"encoded_break_rows":encoded_break,"changed_edge_rows":edge_change}));
        }
    }
    let mut parallel=Vec::new();
    for ((i,layer,key,mode),(a,b)) in &masks{
        if !key.contains("parallel-a")||mode!="geometry"{continue;}
        let other=key.replace("parallel-a","parallel-b");
        if let Some((oa,ob))=masks.get(&(*i,layer.clone(),other.clone(),mode.clone())){
            parallel.push(json!({"target_index":i,"feature_a":key,"feature_b":other,"original_pair_overlap":metrics(a,oa),"encoded_pair_overlap":metrics(b,ob)}));
        }
    }
    let evidence=json!({"profile":"unquantized-postgis-native-fidelity","cap":cap,"warm_only":warm,"original_visible_pixels":original_visible,"targets":report,"seams":seams,"parallel":parallel});
    std::fs::write(output.join(if warm{"native-fidelity-warm.json"}else{"native-fidelity.json"}),serde_json::to_vec_pretty(&evidence)?)?;
    println!("TEGOLA_UNQUANTIZED_FIDELITY {}",evidence);
    Ok(())
}
