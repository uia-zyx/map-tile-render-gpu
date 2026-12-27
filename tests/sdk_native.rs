use anyhow::Result;
use map_tile_render_gpu::sdk::{Backend,Style,Tile,VectorScene};
#[test]
fn native_cpu_vector_style_and_validation() -> Result<()> {
    let scene = VectorScene::from_geojson(r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}}]}"#)?;
    let tile = Tile::new(0,0,0)?;
    let red = Style { point:[1.,0.,0.,1.], radius:10., ..Style::default() };
    let blue = Style { point:[0.,0.,1.,1.], ..red.clone() };
    let rgba = scene.render_rgba(tile,&red,Backend::Cpu)?;
    let center=(128*256+128)*4;
    assert_eq!(&rgba[center..center+4], &[255,0,0,255]);
    let png=scene.render_png(tile,&blue,Backend::Cpu)?;
    let decoded=image::load_from_memory(&png)?.into_rgba8();
    assert_eq!(decoded.get_pixel(128,128).0,[0,0,255,255]);
    assert_eq!(decoded.dimensions(),(256,256));
    let bad=Style { radius:f64::NAN,..red };
    assert!(scene.render_png(tile,&bad,Backend::Cpu).is_err());
    assert!(scene.render_rgba(Tile::metatile(1,0,0,2)?,&blue,Backend::Cpu).is_err());
    assert!(VectorScene::from_geojson("invalid").is_err());
    Ok(())
}
