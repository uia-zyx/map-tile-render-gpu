use map_tile_render_gpu::{geometry::{Scene,Style,PolygonFill},gpu::{cpu,cpu_viewport},tile::{Tile,unproject,ORIGIN}};
fn fixture()->Scene{
    let span=2.*ORIGIN/4.;
    let ll=|x:f64,y:f64|unproject([x/256.*span,-y/256.*span]);
    Scene::new(serde_json::json!({"type":"Polygon","coordinates":[[
        ll(180.,40.),ll(380.,40.),ll(380.,200.),ll(180.,200.),ll(180.,40.)
    ],[
        ll(240.,100.),ll(240.,140.),ll(280.,140.),ll(280.,100.),ll(240.,100.)
    ]]}).to_string().parse().unwrap()).unwrap()
}
fn paint()->Style{
    Style{fill:[0.;4],width:0.,generalize:false,polygon_fills:Some(vec![
        PolygonFill::Linear{start:[1.,0.,0.,1.],end:[0.,0.,1.,1.],angle:0.,length_px:256.},
        PolygonFill::Solid{color:[0.,1.,0.,0.25]},
    ]),..Style::default()}
}
fn px(img:&[u8],size:usize,x:usize,y:usize)->&[u8]{&img[(y*size+x)*4..][..4]}
#[test]
fn polygon_fill_stack_actual_pixels_holes_and_native_phase(){
    let scene=fixture();let style=paint();
    let left=cpu(&scene.vertices(Tile::new(2,2,2).unwrap(),&style).unwrap());
    let right=cpu(&scene.vertices(Tile::new(2,3,2).unwrap(),&style).unwrap());
    assert_eq!(px(&left,256,250,120)[3],0);
    assert_eq!(px(&right,256,10,120)[3],0);
    let a=px(&left,256,190,80);let b=px(&left,256,230,80);assert_eq!(a[3],255);assert_eq!(b[3],255);
    assert!((a[1] as i32-64).abs()<=1 && (b[1] as i32-64).abs()<=1);
    assert!(a[0]>b[0]+15 && b[2]>a[2]+15,"gradient must visibly change: {a:?} {b:?}");
    let seam_left=px(&left,256,255,80);let seam_right=px(&right,256,0,80);
    for (a,b) in seam_left.iter().zip(seam_right){assert!((*a as i32-*b as i32).abs()<=2);}
    let wide=cpu_viewport(&scene.vertices(Tile::metatile(2,2,2,2).unwrap(),&style).unwrap(),512).unwrap();
    // Exact aggregate native crop at representative interior pixels including
    // both sides of the seam, as well as hole/outside. Raster edges can have
    // different subpixel ownership for differently clipped triangles.
    for y in [50,80,120,190,240] {for x in [20,185,190,230,250,255,256,266,280,300,370,400] {
        assert_eq!(px(&wide,512,x,y),if x<256{px(&left,256,x,y)}else{px(&right,256,x-256,y)},"{x},{y}");
    }}
    let mut reversed=style.clone();reversed.polygon_fills.as_mut().unwrap().reverse();
    let changed=cpu(&scene.vertices(Tile::new(2,2,2).unwrap(),&reversed).unwrap());
    assert_eq!(px(&changed,256,190,80)[1],0,"opaque gradient atop solid must hide it");
    assert!(!style.mvt_supported(2));assert!(!scene.inspection_possible(&style,2,false));
}
#[test]
fn polygon_fill_stack_validation(){
    let mut s=paint();assert!(s.validate().is_ok());
    s.polygon_fills=Some(vec![]);assert!(s.validate().is_err());
    s.polygon_fills=Some(vec![PolygonFill::Linear{start:[1.;4],end:[0.;4],angle:0.,length_px:64.}]);assert!(s.validate().is_err());
    s=paint();s.hatch=Some(map_tile_render_gpu::geometry::HatchStyle{color:[1.;4],spacing:9.,width:1.,angle:45.});
    assert!(s.validate().is_err());
}
