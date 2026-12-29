//! Native Rust reference for foreign-language parity, no IPC.
use anyhow::{ensure, Result};
use map_tile_render_gpu::sdk::{self, Backend, BlendMode, CompositeLayer, Style, Tile, VectorScene};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture { layers: Vec<Layer> }
fn opaque() -> f32 { 1. }
#[derive(Deserialize)]
struct Layer {
    geojson: geojson::GeoJson,
    style: Style,
    #[serde(default = "opaque")]
    opacity: f32,
    #[serde(default)]
    blend_mode: BlendMode,
}
fn main() -> Result<()> {
    let path = std::env::args().nth(1).ok_or_else(|| anyhow::anyhow!("output prefix required"))?;
    let fixture: Fixture = serde_json::from_str(include_str!("fixture.json"))?;
    let scenes = fixture.layers.iter().map(|l| VectorScene::new(l.geojson.clone())).collect::<Result<Vec<_>>>()?;
    let layers = scenes.iter().zip(&fixture.layers).map(|(scene, layer)| CompositeLayer {
        scene, style: &layer.style, opacity: layer.opacity, blend_mode: layer.blend_mode,
    }).collect::<Vec<_>>();
    let tile = Tile::new(0,0,0)?;
    let png = sdk::render_composite_png(tile, &layers, Backend::Cpu)?;
    let rgba = sdk::render_composite_rgba(tile, &layers, Backend::Cpu)?;
    ensure!(rgba.len() == 256 * 256 * 4);
    let decoded = image::load_from_memory(&png)?.into_rgba8();
    ensure!(decoded.dimensions() == (256,256) && decoded.as_raw() == &rgba);
    ensure!(decoded.get_pixel(128,128).0 == [51,77,242,255] || decoded.get_pixel(128,128).0 == [51,76,242,255], "unexpected center point color");
    ensure!(rgba.chunks_exact(4).filter(|p| p[3] != 0).count() > 2000, "missing vector geometry");
    ensure!(decoded.get_pixel(0,0).0 == [0,0,0,0]);
    std::fs::write(format!("{path}.png"), png)?;
    std::fs::write(format!("{path}.rgba"), rgba)?;
    println!("RUST_NATIVE_ORACLE_OK");
    Ok(())
}
