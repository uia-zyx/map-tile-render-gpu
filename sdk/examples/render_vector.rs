use map_tile_render_gpu::sdk::{Backend, Style, Tile, VectorScene};

fn main() -> anyhow::Result<()> {
    let source = VectorScene::from_geojson(r#"{"type":"Point","coordinates":[0,0]}"#)?;
    let style = Style {point:[0.1,0.3,0.8,1.],radius:8.,..Style::default()};
    let bytes = source.render_png(Tile::new(0,0,0)?, &style, Backend::Cpu)?;
    std::fs::write("sdk-vector.png",bytes)?;
    Ok(())
}
