use anyhow::Result;
use map_tile_render_gpu::sdk::{Backend,BlendMode,CompositeLayer,Style,Tile,VectorScene,render_composite_rgba,render_composite_png};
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

#[test]
fn native_cpu_local_composition_uses_shared_blend_and_validation() -> Result<()> {
    let scene=VectorScene::from_geojson(r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}}]}"#)?;
    let a=Style{point:[64./255.,192./255.,128./255.,1.],radius:12.,..Default::default()};
    let b=Style{point:[192./255.,64./255.,128./255.,1.],radius:12.,..Default::default()};
    let tile=Tile::new(0,0,0)?;
    let mut layers=[CompositeLayer{scene:&scene,style:&a,opacity:1.,blend_mode:BlendMode::Normal},CompositeLayer{scene:&scene,style:&b,opacity:1.,blend_mode:BlendMode::Difference}];
    let rgba=render_composite_rgba(tile,&layers,Backend::Cpu)?;
    let center=(128*256+128)*4;
    assert_eq!(&rgba[center..center+4], &[128,128,0,255]);
    assert_eq!(&rgba[0..4], &[0,0,0,0]);
    assert_eq!(image::load_from_memory(&render_composite_png(tile,&layers,Backend::Cpu)?)?.to_rgba8().into_raw(),rgba);
    layers[1].blend_mode=BlendMode::Hue;
    let hue=render_composite_rgba(tile,&layers,Backend::Cpu)?;
    assert_eq!(&hue[center..center+4], &[229,101,165,255]);
    layers[1].opacity=f32::NAN;
    assert!(render_composite_rgba(tile,&layers,Backend::Cpu).is_err());
    assert!(render_composite_rgba(tile,&[],Backend::Cpu).is_err());
    layers[1].opacity=1.;
    assert!(render_composite_rgba(Tile::metatile(1,0,0,2)?,&layers,Backend::Cpu).is_err());
    Ok(())
}


#[test]
fn universal_style_3d_only_extension_leaves_native_2d_and_mvt_requirements_unchanged() -> Result<()> {
    use map_tile_render_gpu::engine::{oblique_scene::{SceneStyle,Role},oblique_pbr::{PbrMaterial,MaterialKind}};
    use map_tile_render_gpu::sdk::mvt_required_fields;
    let scene=VectorScene::from_geojson(r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"height":28},"geometry":{"type":"Polygon","coordinates":[[[-1.0,-1.0],[1.0,-1.0],[1.0,1.0],[-1.0,1.0],[-1.0,-1.0]]]}}]}"#)?;
    let tile=Tile::new(0,0,0)?;
    let base=Style{generalize:false,fill:[0.3,0.5,0.7,1.0],..Default::default()};
    let expanded=Style{scene3d:Some(SceneStyle{role:Role::Building,fixed_height_m:Some(28.),material:Some(PbrMaterial::preset(MaterialKind::Masonry)),..Default::default()}),..base.clone()};
    assert_eq!(scene.render_png(tile,&base,Backend::Cpu)?,scene.render_png(tile,&expanded,Backend::Cpu)?);
    assert_eq!(base.mvt_supported(0),expanded.mvt_supported(0));
    assert_eq!(mvt_required_fields(&base)?,mvt_required_fields(&expanded)?);
    Ok(())
}
