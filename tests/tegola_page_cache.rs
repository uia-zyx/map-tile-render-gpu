#![cfg(unix)]
use anyhow::{Context,Result};
use map_tile_render_gpu::{tegola_project_cache::TegolaProjectCache,sdk::{Tile,VectorScene,Style,Backend}};
use std::path::PathBuf;

#[tokio::test]
async fn actual_complete_parent_page_cache()->Result<()>{
    let Some(manifest)=std::env::var_os("RUSTMAP_PAGE_MANIFEST")else{return Ok(())};
    let cache=TegolaProjectCache::open(&PathBuf::from(manifest),&PathBuf::from(std::env::var_os("RUSTMAP_PAGE_CACHE").context("cache")?),&PathBuf::from(std::env::var_os("RUSTMAP_PAGE_SOCKET").context("socket")?))?;
    let group=std::env::var("RUSTMAP_PAGE_GROUP")?;
    let anchor=Tile::new(14,5000,5000)?;let target=Tile::new(22,1280131,1280126)?;let bbox=target.lonlat_bounds(1200.);
    assert!(cache.original_paged_source(&group));
    let cold=std::env::var("RUSTMAP_PAGE_COLD")?=="1";
    if cold{assert!(cache.read_ready_paged_group_async(anchor,&group,bbox).await?.is_none());}
    let mut tile=if cold{let (a,b)=tokio::join!(cache.acquire_paged_group(anchor,&group,bbox,||async{Ok(())}),cache.acquire_paged_group(anchor,&group,bbox,||async{Ok(())}));let a=a?;let b=b?;assert_eq!(a.layers()[0].json(),b.layers()[0].json());a}else{cache.read_ready_paged_group_async(anchor,&group,bbox).await?.context("offline complete page parent missing")?};
    let mut style=Style::default();style.generalize=true;style.fill=[0.;4];style.stroke=[0.1,0.2,0.7,1.];style.width=2.;style.point=[0.;4];
    let reference=VectorScene::new(include_str!("fixtures/tegola-original-page-child.geojson").parse()?)?;
    for labels in [false,true]{
        if labels{style.label=Some(map_tile_render_gpu::labels::LabelStyle{field:"category".into(),repeat_distance:0.,size:12.,..Default::default()});}
        let layer=tile.into_layers().pop().context("missing merged original page layer")?;
        let native=VectorScene::new(layer.into_json())?;
        let actual=native.render_rgba(target,&style,Backend::Cpu)?;let expected=reference.render_rgba(target,&style,Backend::Cpu)?;
        assert_eq!(actual,expected,"paged complete source differs from independent original geometry");assert!(actual.chunks_exact(4).any(|p|p[3]>0));
        tile=cache.read_ready_paged_group_async(anchor,&group,bbox).await?.context("complete page parent missing after commit")?;
    }
    if !cold{
        let path=PathBuf::from(std::env::var_os("RUSTMAP_PAGE_CACHE").unwrap()).join(cache.map()).join(format!("{group}_p_0000001e")).join("14/5000/5000");
        let raw=std::fs::read(&path)?;let mut corrupt=raw.clone();corrupt[0]^=1;std::fs::write(&path,&corrupt)?;
        let failed=cache.read_ready_paged_group_async(anchor,&group,bbox).await.is_err();std::fs::write(&path,&raw)?;assert!(failed,"corrupt selected page must fail closed");
    }
    println!("ACTUAL_COMPLETE_PAGE_NATIVE_RGBA_PASS cold={cold}");Ok(())
}
