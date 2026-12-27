//! Deterministic native renderer geometry-profile fixtures. Scene construction
//! and CPU raster are not counted as geometry preparation. Synthetic OSM-like
//! classes and paths; no external data or user geodata.
use map_tile_render_gpu::{geometry::{Scene,Style},tile::{Tile,unproject},gpu};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::time::Instant;

fn random(s:&mut u64)->f64{
    *s=s.wrapping_mul(6364136223846793005).wrapping_add(1);
    ((*s>>11) as f64)/(1u64<<53) as f64
}
fn feature(kind:&str,coordinates:Value,props:Value)->Value{
    json!({"type":"Feature","properties":props,"geometry":{"type":kind,"coordinates":coordinates}})
}
fn fixture(tile:Tile,kind:&str)->Scene{
    let [a,b,c,d]=tile.bounds();
    let ll=|x:f64,y:f64| unproject([a+x/256.*(c-a),d-y/256.*(d-b)]);
    let mut features=Vec::new();let mut seed=13579u64;
    let points=if kind=="points"{6000}else if kind=="mixed"{800}else{0};
    for i in 0..points{
        features.push(feature("Point",json!(ll(random(&mut seed)*280.-12.,random(&mut seed)*280.-12.)),json!({"category":"poi","rank":i%17})));
    }
    let lines=match kind{"mixed"=>450,"roads"=>1250,"casing"=>1000,"dashes"=>400,"contours"=>900,_=>0};
    for i in 0..lines{
        let x=random(&mut seed)*276.-10.; let y=random(&mut seed)*276.-10.;
        let angle=random(&mut seed)*std::f64::consts::TAU;
        let (sin,cos)=angle.sin_cos(); let count=match kind{"contours"=>45,"casing"=>38,"roads"=>32,_=>20};
        let mut path=Vec::new();
        for j in 0..count{
            let u=j as f64*1.12-count as f64*0.56;
            let v=(j as f64*0.52+i as f64*0.03).sin()*(if i%3==0{3.4}else{0.65});
            path.push(ll(x+u*cos-v*sin,y+u*sin+v*cos));
        }
        let highway=["primary","secondary","residential","service","track","tertiary","motorway"][i%7];
        let props=json!({"name":format!("Road {}",i%37),"category":if kind=="roads"{highway}else{"line"},"tags":{"highway":highway,"bridge":if i%19==0{"yes"}else{"no"},"tunnel":if i%31==0{"yes"}else{"no"},"oneway":if i%4==0{"yes"}else{"no"},"surface":if i%5==0{"gravel"}else{"asphalt"},"lanes":"2","layer":if i%19==0{"1"}else{"0"}}});
        features.push(feature("LineString",json!(path),props));
    }
    let polygons=match kind{"mixed"=>260,"polygons"=>900,_=>0};
    for i in 0..polygons{
        let x=random(&mut seed)*330.-37.;let y=random(&mut seed)*330.-37.;
        let r=if i%9==0{30.+random(&mut seed)*45.}else{2.+random(&mut seed)*9.};
        let count=if i%9==0{67}else{12};let mut ring=Vec::new();
        for j in 0..count {let theta=j as f64*std::f64::consts::TAU/count as f64;let rr=r*(1.+0.16*(theta*5.).sin());ring.push(ll(x+rr*theta.cos(),y+rr*theta.sin()));}
        ring.push(ring[0]);
        let mut rings=vec![ring];
        if i%7==0 {let mut hole=Vec::new();for j in 0..8{let t=-(j as f64)*std::f64::consts::TAU/8.;hole.push(ll(x+r*0.27*t.cos(),y+r*0.27*t.sin()));}hole.push(hole[0]);rings.push(hole);}
        features.push(feature("Polygon",json!(rings),json!({"category":"surface"})));
    }
    Scene::new(json!({"type":"FeatureCollection","features":features}).to_string().parse().unwrap()).unwrap()
}
fn style(kind:&str)->Style{
    use map_tile_render_gpu::geometry::{LineOptions,LineCap,LineJoin,CasingStyle,Generalization};
    let mut value=Style{fill:[0.18,0.55,0.39,0.73],stroke:[0.13,0.22,0.30,0.83],width:1.4,point:[0.8,0.4,0.15,0.86],radius:2.4,generalize:false,..Style::default()};
    let casing=||CasingStyle{width:2.9,color:[0.14,0.13,0.12,0.9]};
    let general=|tolerance|Generalization{max_zoom:16,line_tolerance_px:tolerance,aggregate_buildings:false,..Default::default()};
    match kind{
        "roads"=>{value.road_attributes=true;value.casing=Some(casing());value.line_options=Some(LineOptions::default());value.generalize=true;value.generalization=Some(general(0.45));},
        "casing"=>{value.casing=Some(casing());value.line_options=Some(LineOptions{cap:LineCap::Round,join:LineJoin::Miter,..Default::default()});value.generalize=true;value.generalization=Some(general(0.35));},
        "dashes"=>{value.dash=Some([4.5,2.5]);value.line_options=Some(LineOptions::default());},
        "contours"=>{value.line_options=Some(LineOptions{cap:LineCap::Butt,join:LineJoin::Round,..Default::default()});},
        "polygons"=>{value.width=0.;},
        _=>{},
    }
    value
}
fn hex(bytes:&[u8])->String{bytes.iter().map(|b|format!("{b:02x}")).collect()}
fn main(){
    let loops=std::env::var("MAP_GEOMETRY_BENCH_LOOPS").ok().and_then(|v|v.parse::<usize>().ok()).unwrap_or(9).max(3);
    for kind in ["points","mixed","roads","casing","contours","dashes","polygons"]{
        let tile=Tile::new(9,309,163).unwrap();
        let scene=fixture(tile,kind);let style=style(kind);
        let sample=scene.vertices(tile,&style).unwrap();
        let mut digest=Sha256::new();
        for v in &sample{
            for scalar in v.pos.into_iter().chain(v.color){digest.update(scalar.to_bits().to_le_bytes())}
            digest.update(v.inside_color);digest.update(v.mask_id.to_le_bytes());
        }
        let hash=hex(&digest.finalize());
        let rgba=gpu::cpu(&sample);let pixel_hash=hex(&Sha256::digest(&rgba));
        let count=sample.len();drop(sample);
        let mut times=Vec::new();
        for _ in 0..loops{
            let start=Instant::now();
            let vertices=scene.vertices(tile,&style).unwrap();
            std::hint::black_box(&vertices);
            times.push(start.elapsed().as_secs_f64()*1000.);
            assert_eq!(vertices.len(),count);
        }
        times.sort_by(f64::total_cmp);
        println!("{}",json!({"workload":kind,"features":scene.metadata().feature_count,"vertex_count":count,"vertices_sha256":hash,"rgba_sha256":pixel_hash,"median_ms":times[times.len()/2],"min_ms":times[0],"p90_ms":times[(times.len()-1)*9/10],"samples":times}));
    }
}
