use map_tile_render_gpu::{
    geometry::{Scene, Style},
    gpu::{cpu, Gpu},
    tile::{Tile, SIZE},
};
fn mesh() -> Vec<map_tile_render_gpu::geometry::Vertex> {
    let json=r#"{"type":"Polygon","coordinates":[[[-90,-65],[90,-65],[90,65],[-90,65],[-90,-65]],[[-20,-20],[-20,20],[20,20],[20,-20],[-20,-20]]]}"#.parse().unwrap();
    Scene::new(json)
        .unwrap()
        .vertices(
            Tile::new(0, 0, 0).unwrap(),
            &Style {
                fill: [0.8, 0.4, 0.2, 0.6],
                width: 0.,
                ..Style::default()
            },
        )
        .unwrap()
}
fn sample(p: &[u8], x: usize, y: usize) -> &[u8] {
    &p[(y * SIZE as usize + x) * 4..][..4]
}
fn check(p: &[u8]) {
    assert_eq!(
        sample(p, 128, 128)[3],
        0,
        "polygon hole must be transparent"
    );
    assert_eq!(sample(p, 10, 10)[3], 0, "outside transparent");
    let c = sample(p, 80, 128);
    assert!((c[3] as i32 - 153).abs() <= 2, "fill alpha {c:?}");
    assert!((c[0] as i32 - 204).abs() <= 3, "straight alpha RGB {c:?}");
}
#[test]
fn cpu_actual_polygon() {
    check(&cpu(&mesh()));
}
#[tokio::test]
async fn gpu_actual_polygon() {
    if std::env::var("MAP_TEST_GPU").as_deref() != Ok("1") {
        eprintln!("GPU test opt-in: MAP_TEST_GPU=1");
        return;
    }
    let mut gpu = Gpu::new().await.expect("GPU explicitly requested");
    eprintln!("Adapter: {:?}", gpu.adapter);
    check(&gpu.render(&mesh()).unwrap());
    check(&gpu.render(&mesh()).unwrap());
    let empty = gpu.render(&[]).unwrap();
    assert!(empty.iter().all(|v| *v == 0));
}

#[test]
fn building_generalization_is_zoom_and_style_dependent() {
    // At z0 both tiny footprints fall in the same globally aligned 4px cell.
    // They remain separate if generalization is explicitly disabled.
    let json=r#"{"type":"FeatureCollection","features":[
      {"type":"Feature","properties":{"building":"yes"},"geometry":{"type":"Polygon","coordinates":[[[0.4,-0.4],[0.8,-0.4],[0.8,-0.8],[0.4,-0.8],[0.4,-0.4]]]}},
      {"type":"Feature","properties":{"building":"yes"},"geometry":{"type":"Polygon","coordinates":[[[1.6,-1.6],[2.0,-1.6],[2.0,-2.0],[1.6,-2.0],[1.6,-1.6]]]}},
      {"type":"Feature","properties":{"building":"yes"},"geometry":{"type":"Polygon","coordinates":[[[10,-10],[10.4,-10],[10.4,-10.4],[10,-10.4],[10,-10]]]}}
    ]}"#.parse().unwrap();
    let scene = Scene::new(json).unwrap();
    let tile = Tile::new(0, 0, 0).unwrap();
    let regular = Style {
        width: 0.,
        generalize: false,
        ..Style::default()
    };
    let mut generalized = regular.clone();
    generalized.generalize = true;
    assert_eq!(scene.vertices(tile, &regular).unwrap().len(), 18);
    assert_eq!(scene.vertices(tile, &generalized).unwrap().len(), 12);
}
