use map_tile_render_gpu::{
    geometry::{LabelStyle, Scene, Style},
    gpu::{cpu, Gpu},
    tile::{Tile, SIZE},
};
#[tokio::test]
async fn gpu_cpu_share_exact_label_composition() {
    let s=Scene::new(r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[0,10]},"properties":{"name":"Набережная"}}"#.parse().unwrap()).unwrap();
    let style = Style {
        point: [0.; 4],
        radius: 0.,
        fill: [0.; 4],
        stroke: [0.; 4],
        label: Some(LabelStyle::default()),
        ..Style::default()
    };
    let tile = Tile::new(1, 1, 0).unwrap();
    let mesh = s.vertices(tile, &style).unwrap();
    assert!(mesh.is_empty());
    let mut reference = cpu(&mesh);
    assert_eq!(reference.len(), (SIZE * SIZE * 4) as usize);
    assert!(s.paint_labels(tile, &style, &mut reference).unwrap() > 0);
    assert!(reference.chunks_exact(4).any(|p| p[3] > 0));
    // Test GPU if adapter is available; CPU seam regression is unconditional.
    if let Ok(mut gpu) = Gpu::new().await {
        let mut rendered = gpu.render(&mesh).unwrap();
        s.paint_labels(tile, &style, &mut rendered).unwrap();
        assert_eq!(reference, rendered);
    } else if std::env::var("MAP_TEST_REQUIRE_GPU").as_deref() == Ok("1") {
        panic!("GPU adapter required for parity check");
    }
}
