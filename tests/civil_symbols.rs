use map_tile_render_gpu::{
    geometry::{Scene, Style},
    gpu::{cpu, Gpu},
    tile::{Tile, SIZE},
};
use serde_json::Value;

#[test]
fn civil_demo_preset_parses_and_validates() {
    let v: Value = serde_json::from_str(include_str!("../config.civil.example.json")).unwrap();
    for layer in v["layers"].as_array().unwrap() {
        let s: Style = serde_json::from_value(layer["style"].clone()).unwrap();
        s.validate().unwrap();
    }
}

#[tokio::test]
async fn gpu_cpu_civil_symbols_representative_pixels() {
    if std::env::var("MAP_TEST_GPU").as_deref() != Ok("1") {
        eprintln!("GPU test opt-in: MAP_TEST_GPU=1");
        return;
    }
    let scene=Scene::new(r#"{"type":"FeatureCollection","features":[
      {"type":"Feature","geometry":{"type":"Polygon","coordinates":[[[-90,-65],[90,-65],[90,65],[-90,65],[-90,-65]],[[-20,-20],[-20,20],[20,20],[20,-20],[-20,-20]]]}},
      {"type":"Feature","geometry":{"type":"LineString","coordinates":[[-130,-72],[130,-72]]}},
      {"type":"Feature","geometry":{"type":"Point","coordinates":[-150,0]}}
    ]}"#.parse().unwrap()).unwrap();
    let style:Style=serde_json::from_str(r#"{"fill":[0.8,0.9,0.7,1],"stroke":[1,1,0,1],"width":4,"radius":8,"point":[0.8,0.2,0.1,1],"casing":{"color":[0.1,0.1,0.1,1],"width":8},"symbol":{"shape":"square","anchor":"bottom"},"hatch":{"color":[0.2,0.5,0.2,1],"spacing":12,"width":4,"angle":0}}"#).unwrap();
    let mesh = scene.vertices(Tile::new(0, 0, 0).unwrap(), &style).unwrap();
    let reference = cpu(&mesh);
    let mut gpu = Gpu::new().await.expect("GPU explicitly requested");
    let actual = gpu.render(&mesh).unwrap();
    let px = |buf: &[u8], x: usize, y: usize| {
        let i = (y * SIZE as usize + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    };
    // Interior sample points away from AA boundaries, including transparent hole.
    for (x, y) in [
        (128, 128),
        (80, 120),
        (80, 126),
        (80, 132),
        (21, 120),
        (128, 202),
        (128, 200),
    ] {
        let (a, b) = (px(&reference, x, y), px(&actual, x, y));
        assert!(
            a.into_iter()
                .zip(b)
                .all(|(u, v)| (u as i32 - v as i32).abs() <= 3),
            "pixel {x},{y}: {a:?} != {b:?}"
        );
    }
}
