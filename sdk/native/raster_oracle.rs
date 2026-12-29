use anyhow::{ensure,Result};
use map_tile_render_gpu::sdk::{self,Backend,BlendMode,LocalRaster,LocalSource,LocalCompositeLayer,Style,Tile,VectorScene};
fn main()->Result<()>{
    let mut args=std::env::args().skip(1);
    let raster=LocalRaster::open(args.next().ok_or_else(||anyhow::anyhow!("raster path required"))?)?;
    let prefix=args.next().ok_or_else(||anyhow::anyhow!("output prefix required"))?;
    let scene=VectorScene::from_geojson(r#"{"type":"Point","coordinates":[37.62,54.19]}"#)?;
    let style=Style{point:[1.,0.,0.,1.],radius:8.,..Default::default()};
    let tile=Tile::new(12,2476,1311)?;
    let layers=[
        LocalCompositeLayer{source:LocalSource::Raster(&raster),opacity:0.9,blend_mode:BlendMode::Normal},
        LocalCompositeLayer{source:LocalSource::Vector{scene:&scene,style:&style},opacity:1.,blend_mode:BlendMode::Normal},
    ];
    let png=sdk::render_local_png(tile,&layers,Backend::Cpu)?;
    let rgba=sdk::render_local_rgba(tile,&layers,Backend::Cpu)?;
    ensure!(image::load_from_memory(&png)?.into_rgba8().as_raw()==&rgba);
    ensure!(rgba.chunks_exact(4).filter(|p|p[3]>0).count()>10000);
    ensure!(rgba.chunks_exact(4).filter(|p|*p==[255,0,0,255]).count()>20);
    std::fs::write(format!("{prefix}.raster.png"),png)?;
    std::fs::write(format!("{prefix}.raster.rgba"),rgba)?;
    println!("RUST_NATIVE_GDAL_HYBRID_OK");
    Ok(())
}
