use map_tile_render_gpu::{
    geometry::{Scene, Style},
    gpu::{cpu, Gpu},
    tile::{unproject, Tile, ORIGIN, SIZE},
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
fn dash_bend(
    offset: f64,
) -> (
    Vec<map_tile_render_gpu::geometry::Vertex>,
    Vec<map_tile_render_gpu::geometry::Vertex>,
) {
    // Repeat the exact seam-crossing fixture in both rendering backends.
    let x = 128. * SIZE as f64;
    let y = 100. * SIZE as f64 + 128.;
    let scale = 2. * ORIGIN / (256. * SIZE as f64);
    let ll = |a: f64, b: f64| unproject([a * scale - ORIGIN, ORIGIN - b * scale]);
    let scene = Scene::new(
        serde_json::json!({"type":"LineString","coordinates":[ll(x-offset,y),ll(x,y),ll(x,y+40.)]})
            .to_string()
            .parse()
            .unwrap(),
    )
    .unwrap();
    let style = Style {
        width: 10.,
        stroke: [0.1, 0.2, 0.3, 1.],
        dash: Some([20., 10.]),
        ..Style::default()
    };
    (
        scene
            .vertices(Tile::new(8, 127, 100).unwrap(), &style)
            .unwrap(),
        scene
            .vertices(Tile::new(8, 128, 100).unwrap(), &style)
            .unwrap(),
    )
}
fn check_bend(left: &[u8], right: &[u8], on: bool, at_end: bool) {
    assert_eq!(sample(right, 1, 126)[3], if on { 255 } else { 0 });
    assert_eq!(
        sample(left, 255, 126)[3],
        if on || at_end { 255 } else { 0 }
    );
    assert_eq!(sample(right, 4, 123)[3], 0);
}
#[test]
fn cpu_actual_polygon() {
    check(&cpu(&mesh()));
    for (offset, on, at_end) in [(10., true, false), (20., false, true), (25., false, false)] {
        let (left, right) = dash_bend(offset);
        check_bend(&cpu(&left), &cpu(&right), on, at_end);
    }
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
    for (offset, on, at_end) in [(10., true, false), (20., false, true), (25., false, false)] {
        let (left, right) = dash_bend(offset);
        check_bend(
            &gpu.render(&left).unwrap(),
            &gpu.render(&right).unwrap(),
            on,
            at_end,
        );
    }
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

#[test]
fn cpu_spatial_mask_preserves_alpha_and_holes() {
    let (mesh, masks) = masked_mesh();
    check_spatial_colors(&map_tile_render_gpu::gpu::cpu_masked(&mesh, &masks));
}
fn masked_mesh() -> (
    Vec<map_tile_render_gpu::geometry::Vertex>,
    Vec<map_tile_render_gpu::spatial_mask::Coverage>,
) {
    let mut m = mesh();
    for v in &mut m {
        v.mask_id = 1;
        v.inside_color = [255, 255, 255, 255];
    }
    let mut mask = vec![0u8; (SIZE * SIZE) as usize];
    for y in 0..SIZE as usize {
        for x in 0..128 {
            mask[y * SIZE as usize + x] = 255;
        }
    }
    (m, vec![mask.into()])
}
fn check_spatial_colors(p: &[u8]) {
    let white = sample(p, 80, 128);
    let orange = sample(p, 176, 128);
    assert!(
        white[..3].iter().all(|c| *c >= 250) && (white[3] as i32 - 153).abs() <= 2,
        "{white:?}"
    );
    assert!(
        orange[0] > 190 && orange[1] < 120 && orange[2] < 70,
        "{orange:?}"
    );
    assert_eq!(sample(p, 128, 128)[3], 0);
}
#[tokio::test]
async fn gpu_spatial_mask_matches_cpu_representative_pixels() {
    if std::env::var("MAP_TEST_GPU").as_deref() != Ok("1") {
        return;
    }
    let mut gpu = Gpu::new().await.expect("GPU explicitly requested");
    let (m, masks) = masked_mesh();
    check_spatial_colors(&gpu.render_masked(&m, &masks).unwrap());
    check(&gpu.render(&mesh()).unwrap());
}
