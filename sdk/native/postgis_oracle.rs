use anyhow::{ensure,Result};
use map_tile_render_gpu::sdk::{self,Backend,BlendMode,Style,Tile,PostgisSnapshot,PostgisSpec,LocalSource,LocalCompositeLayer,VectorScene,CompositeLayer};
#[tokio::main(flavor="current_thread")]
async fn main()->Result<()>{
    let prefix=std::env::args().nth(1).ok_or_else(||anyhow::anyhow!("output prefix required"))?;
    let dsn=std::env::var("RUSTMAP_POSTGIS_DSN")?;
    let spec:PostgisSpec=serde_json::from_str(include_str!("postgis_fixture.json"))?;
    let snapshot=PostgisSnapshot::load(&dsn,&spec).await?;
    ensure!(snapshot.coverage()==spec.bbox);
    let meta=snapshot.metadata();
    ensure!(meta.feature_count==3 && meta.point_parts==1&&meta.line_parts==1&&meta.polygon_parts==1,"typed SQL filter/source geometry mismatch");
    let style:Style=serde_json::from_str(include_str!("postgis_style.json"))?;
    let tile=Tile::new(12,2476,1311)?;
    let high=Tile::new(22,2535456,1342939)?;
    let row=[LocalCompositeLayer{source:LocalSource::Postgis{snapshot:&snapshot,style:&style},opacity:1.,blend_mode:BlendMode::Normal}];
    let png=sdk::render_local_png(tile,&row,Backend::Cpu)?;
    let rgba=sdk::render_local_rgba(tile,&row,Backend::Cpu)?;
    ensure!(image::load_from_memory(&png)?.into_rgba8().as_raw()==&rgba);
    ensure!(rgba.chunks_exact(4).filter(|p|p[3]>0).count()>1000);
    ensure!(rgba.chunks_exact(4).any(|p|p==[255,0,0,255]));
    // Independent hand-authored oracle of the three expected visible
    // features, not a reconstruction from fetched SQL rows.
    let expected=VectorScene::from_geojson(r#"{"type":"FeatureCollection","features":[
      {"type":"Feature","properties":{"id":1,"kind":"visible"},"geometry":{"type":"Polygon","coordinates":[[[37.59,54.17],[37.65,54.17],[37.65,54.21],[37.59,54.21],[37.59,54.17]]]}},
      {"type":"Feature","properties":{"id":2,"kind":"visible"},"geometry":{"type":"LineString","coordinates":[[37.58,54.20],[37.62,54.19],[37.66,54.18]]}},
      {"type":"Feature","properties":{"id":3,"kind":"visible"},"geometry":{"type":"Point","coordinates":[37.62,54.19]}}]}"#)?;
    let expected_rgba=sdk::render_composite_rgba(tile,&[CompositeLayer{scene:&expected,style:&style,opacity:1.,blend_mode:BlendMode::Normal}],Backend::Cpu)?;
    ensure!(rgba==expected_rgba,"native PostGIS pixels differ from independent expected geometry");
    ensure!(sdk::render_local_png(tile,&row,Backend::Cpu)?==png);
    let z22=sdk::render_local_png(high,&row,Backend::Cpu)?;
    ensure!(image::load_from_memory(&z22)?.into_rgba8().pixels().any(|p|p.0==[255,0,0,255]));
    let blue=Style{point:[0.1,0.2,0.9,1.],..style.clone()};
    let recolor=[LocalCompositeLayer{source:LocalSource::Postgis{snapshot:&snapshot,style:&blue},opacity:1.,blend_mode:BlendMode::Normal}];
    let repaint=sdk::render_local_png(tile,&recolor,Backend::Cpu)?;
    ensure!(repaint!=png && snapshot.render_png(Tile::new(0,0,0)?,&style,Backend::Cpu).is_err());
    // Bad connection parameters must never be echoed to application errors.
    let err=PostgisSnapshot::load("password=SDK_SECRET_MUST_NOT_LEAK bogus_key=1",&spec).await.err().ok_or_else(||anyhow::anyhow!("bad DSN accepted"))?;
    ensure!(!format!("{err:#}").contains("SDK_SECRET_MUST_NOT_LEAK"));
    std::fs::write(format!("{prefix}.postgis.png"),png)?;
    std::fs::write(format!("{prefix}.postgis.rgba"),rgba)?;
    std::fs::write(format!("{prefix}.postgis.z22.png"),z22)?;
    std::fs::write(format!("{prefix}.postgis.repaint.png"),repaint)?;
    println!("RUST_NATIVE_POSTGIS_SNAPSHOT_OK");
    Ok(())
}
