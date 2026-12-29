#![cfg(feature="sdk-gdal")]
use anyhow::{ensure,Context,Result};
use map_tile_render_gpu::{sdk::{LocalRaster,Tile,Backend,Style,VectorScene,LocalSource,LocalCompositeLayer,BlendMode,render_local_rgba},sources};
use sha2::{Sha256,Digest};
use std::path::{Path,PathBuf};
fn clean(mut rgba:Vec<u8>)->Vec<u8>{for p in rgba.chunks_exact_mut(4){if p[3]==0{p[..3].fill(0);}}rgba}
async fn verify(path:&Path,tile:Tile)->Result<Vec<u8>>{
    let before=Sha256::digest(std::fs::read(path)?);
    let source=LocalRaster::open(path)?;
    let result=source.render_rgba(tile)?;
    // Independent existing service source path uses GDAL CLI, GTiff warp,
    // PNG encoding; the product library above uses MEM and no CLI.
    let reference=image::load_from_memory(&sources::raster_tile(path,tile.bounds(),256).await?)?.into_rgba8().into_raw();
    assert_eq!(result,clean(reference),"direct GDAL pixels differ from existing CLI path");
    assert_eq!(Sha256::digest(std::fs::read(path)?),before,"source changed");
    assert_eq!(source.render_rgba(tile)?,result,"repeated native read drift");
    Ok(result)
}
#[tokio::test]
async fn native_gdal_georeference_alpha_nodata_and_local_composition()->Result<()>{
    let tile=Tile::new(12,2476,1311)?;
    let base=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/regional/data/test-relief.tif");
    let rgba=verify(&base,tile).await?;
    ensure!(rgba.chunks_exact(4).any(|p|p[3]==0)&&rgba.chunks_exact(4).any(|p|p[3]==255),"fixture must contain both coverage and transparent pixels");
    let dir=PathBuf::from(std::env::var("SDK_GDAL_FIXTURE_DIR").context("generate alpha and NoData fixtures with sdk/native/gdal_fixtures.py")?);
    let alpha=verify(&dir.join("alpha.tif"),tile).await?;
    ensure!((1..=254).contains(&alpha[(128*256+96)*4+3]),"native warp lost partial source alpha");
    let cog=verify(&dir.join("alpha.cog.tif"),tile).await?;
    assert_eq!(cog,alpha,"lossless COG source must preserve exact RGBA");
    let mbtiles=verify(&dir.join("raster.mbtiles"),tile).await?;
    ensure!((1..=254).contains(&mbtiles[(128*256+96)*4+3]),"native raster MBTiles lost source alpha");
    let nodata=verify(&dir.join("nodata.tif"),tile).await?;
    assert_eq!(nodata[(128*256+64)*4+3],0);
    assert_eq!(nodata[(128*256+200)*4+3],255);
    let dem=base.with_file_name("test-dem.tif");
    assert!(LocalRaster::open(dem).is_err(),"unsupported DEM must fail, not coerce");
    assert!(LocalRaster::open(dir.join("missing.tif")).is_err());
    let ras=LocalRaster::open(base)?;
    let scene=VectorScene::from_geojson(r#"{"type":"Point","coordinates":[37.62,54.19]}"#)?;
    let style=Style{point:[1.,0.,0.,1.],radius:8.,..Default::default()};
    let hybrid=render_local_rgba(tile,&[
        LocalCompositeLayer{source:LocalSource::Raster(&ras),opacity:1.,blend_mode:BlendMode::Normal},
        LocalCompositeLayer{source:LocalSource::Vector{scene:&scene,style:&style},opacity:1.,blend_mode:BlendMode::Normal},
    ],Backend::Cpu)?;
    assert_eq!(hybrid.len(),rgba.len());
    assert!(hybrid.chunks_exact(4).zip(rgba.chunks_exact(4)).filter(|(a,b)|a!=b).count()>20);
    Ok(())
}
