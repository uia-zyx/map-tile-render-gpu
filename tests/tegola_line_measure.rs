//! Diagnostic only: a clipped MVT line cannot recover complete-feature phase.
//! Encode authenticated ordered-fragment measures on an actual standard MVT
//! fixture. The renderer remains unchanged; compare ordinary fragment resets
//! vs a per-fragment corrected dash offset using the existing native renderer.
//! No claim that current PostGIS/Tegola emits this metadata, or that curve
//! labels, dynamic simplification or arbitrary quantized paths are exact.
use anyhow::{ensure,Result};
use map_tile_render_gpu::{sdk::{Backend,Style,Tile,VectorScene,MvtLayerSpec,MvtVectorScene},mvt_decode::{MvtSourceTile,validate_project_bytes,ProjectMvtLayerSpec,MvtGeometryKind},geometry::{LineOptions,DashPattern,LineCap},blend::BlendMode};
use geozero::mvt::{Tile as PbfTile,Message,tile};
use serde::{Deserialize,Serialize};
use serde_json::json;
use std::collections::BTreeMap;
type Pt=[f64;2];
#[derive(Clone,Debug,Serialize,Deserialize)]
struct Measure{part:usize,sequence:usize,total:f64,m:Vec<f64>}
#[derive(Clone,Debug)]
struct Piece{points:Vec<Pt>,measure:Measure}
fn dist(a:Pt,b:Pt)->f64{(b[0]-a[0]).hypot(b[1]-a[1])}
fn at(a:Pt,b:Pt,t:f64)->Pt{[a[0]+(b[0]-a[0])*t,a[1]+(b[1]-a[1])*t]}
fn clip(a:Pt,b:Pt,r:[f64;4])->Option<(f64,f64)>{
    // Liang-Barsky on each original ordered segment: retracing and self
    // crossings cannot alias a position on another segment.
    let mut lo=0.0f64;let mut hi=1.0f64;
    for axis in 0..2{
        let d=b[axis]-a[axis];
        if d==0.{if a[axis]<r[axis]||a[axis]>r[axis+2]{return None}continue}
        let x=(r[axis]-a[axis])/d;let y=(r[axis+2]-a[axis])/d;
        lo=lo.max(x.min(y));hi=hi.min(x.max(y));if lo>=hi{return None}
    }Some((lo,hi))
}
fn pieces(part:usize,points:&[Pt],r:[f64;4])->Vec<Piece>{
    let total=points.windows(2).map(|p|dist(p[0],p[1])).sum();
    let mut out:Vec<Piece>=Vec::new();let mut cumulative=0.0;let mut previous_end=false;
    for segment in points.windows(2){
        let a=segment[0];let b=segment[1];let d=dist(a,b);if d==0.{continue}
        if let Some((lo,hi))=clip(a,b,r){
            let first=at(a,b,lo);let last=at(a,b,hi);let m0=cumulative+lo*d;let m1=cumulative+hi*d;
            if previous_end&&lo==0.{
                let p=out.last_mut().unwrap();p.points.push(last);p.measure.m.push(m1);
            }else{
                let sequence=out.len();
                out.push(Piece{points:vec![first,last],measure:Measure{part,sequence,total,m:vec![m0,m1]}});
            }
            previous_end=hi==1.;
        }else{previous_end=false;}
        cumulative+=d;
    }out
}
fn ll(tile:Tile,p:Pt)->Vec<f64>{
    let n=(1u64<<tile.z)as f64;
    let x=(tile.x as f64+p[0]/256.)/n;let y=(tile.y as f64+p[1]/256.)/n;
    vec![360.*x-180.,(std::f64::consts::PI*(1.-2.*y)).sinh().atan().to_degrees()]
}
fn zz(v:i32)->u32{((v<<1)^(v>>31))as u32}
fn pbf(pieces:&[Piece],shift:f64)->Result<Vec<u8>>{
    let mut features=Vec::new();let mut values=Vec::new();
    for piece in pieces{
        let mut previous=[0i32;2];let mut geometry=vec![9u32];
        for(i,p)in piece.points.iter().enumerate(){
            let q=[((p[0]-shift)*16.).round()as i32,(p[1]*16.).round()as i32];
            ensure!(i==0||q!=previous,"quantizer collapsed measured segment; no silent metadata misalignment");
            if i==1{geometry.push(((piece.points.len() as u32-1)<<3)|2);}
            geometry.extend([zz(q[0]-previous[0]),zz(q[1]-previous[1])]);previous=q;
        }
        let index=values.len()as u32;
        values.push(tile::Value{string_value:Some(serde_json::to_string(&piece.measure)?),..Default::default()});
        features.push(tile::Feature{id:None,tags:vec![0,index],r#type:Some(2),geometry});
    }
    Ok(PbfTile{layers:vec![tile::Layer{version:2,name:"paths".into(),features,keys:vec!["measure".into()],values,extent:Some(4096)}]}.encode_to_vec())
}
fn iou(a:&[u8],b:&[u8])->f64{
    let mut intersection=0;let mut union=0;
    for (a,b) in a.chunks_exact(4).zip(b.chunks_exact(4)){let x=a[3]>0;let y=b[3]>0;intersection+=usize::from(x&&y);union+=usize::from(x||y);}
    if union==0{1.}else{intersection as f64/union as f64}
}
#[test]
fn ordered_measure_dash_diagnostic()->Result<()>{
    let left=Tile::new(22,1280255,1280128)?;
    let right=Tile::new(22,left.x+1,left.y)?;
    // Two distinct multipart components with bends, self-crossing and
    // retracing. Starts far outside both buffers so reset phase is wrong.
    let paths=[vec![[-180.,24.],[-75.,129.],[460.,129.],[460.,45.],[12.,45.],[400.,129.],[12.,129.],[400.,129.],[520.,249.]],
        vec![[-420.,218.],[640.,218.]]];
    let original=geojson::GeoJson::from(geojson::FeatureCollection{bbox:None,foreign_members:None,features:paths.iter().map(|p|geojson::Feature{geometry:Some(geojson::Geometry::new(geojson::Value::LineString(p.iter().copied().map(|p|ll(left,p)).collect()))),..Default::default()}).collect()});
    let oracle=VectorScene::new(original)?;
    let mut style=Style::default();style.generalize=false;style.width=3.0;style.stroke=[0.1,0.2,0.8,1.];
    style.line_options=Some(LineOptions{cap:LineCap::Butt,dash_pattern:Some(DashPattern{segments:vec![5.,3.],offset:1.75}),..Default::default()});
    let spec=MvtLayerSpec{name:"paths".into(),fields:BTreeMap::from([("measure".into(),"String".into())]),filter:None};
    let mut report=Vec::new();
    for (target,shift) in [(left,0.),(right,256.)]{
        let fragments=paths.iter().enumerate().flat_map(|(part,path)|pieces(part,path,[shift-64.,-64.,shift+320.,320.])).collect::<Vec<_>>();
        let bytes=pbf(&fragments,shift)?;
        let validated=validate_project_bytes(target,&bytes,&[ProjectMvtLayerSpec{layer:spec.clone(),geometry_kind:MvtGeometryKind::Line}])?;
        let source=MvtSourceTile::from_bytes(target,&bytes)?;
        let baseline=MvtVectorScene::from_tile(&source,&spec)?.render_rgba(target,&style,Backend::Cpu)?;
        let expected=oracle.render_rgba(target,&style,Backend::Cpu)?;
        let layer=validated.into_layers().pop().unwrap();
        let geojson::GeoJson::FeatureCollection(fc)=layer.into_json()else{panic!("collection")};
        ensure!(fc.features.len()==fragments.len(),"encoded measures changed fragment count");
        let mut corrected=vec![0u8;256*256*4];let mut max_error=0.0f64;
        for (f,fragment) in fc.features.into_iter().zip(&fragments){
            let meta:Measure=serde_json::from_str(f.properties.as_ref().unwrap()["measure"].as_str().unwrap())?;
            ensure!(meta.part==fragment.measure.part&&meta.sequence==fragment.measure.sequence&&meta.m.len()==fragment.points.len()&&meta.m.windows(2).all(|p|p[1]>p[0]),"ordered fragment metadata changed");
            let g=f.geometry.as_ref().unwrap();let geojson::Value::LineString(coords)=&g.value else{panic!("line")};
            ensure!(coords.len()==meta.m.len(),"measured quantized vertex mismatch");
            for (p,xy) in fragment.points.iter().zip(coords){let expected=ll(target,[((p[0]-shift)*16.).round()/16.,(p[1]*16.).round()/16.]);ensure!((xy[0]-expected[0]).abs()<1e-12&&(xy[1]-expected[1]).abs()<1e-12,"MVT reordered measured coordinates");}
            let mut s=style.clone();let pattern=s.line_options.as_mut().unwrap().dash_pattern.as_mut().unwrap();pattern.offset=(pattern.offset+meta.m[0]).rem_euclid(pattern.segments.iter().sum::<f64>());
            // Quantized path length still differs from original; report this
            // residual, never treat offset-only metadata as general parity.
            let expected_len=meta.m.last().unwrap()-meta.m[0];
            let encoded_len=fragment.points.windows(2).map(|p|{let a=[(p[0][0]*16.).round()/16.,(p[0][1]*16.).round()/16.];let b=[(p[1][0]*16.).round()/16.,(p[1][1]*16.).round()/16.];dist(a,b)}).sum::<f64>();
            max_error=max_error.max((encoded_len-expected_len).abs());
            let rendered=VectorScene::new(geojson::GeoJson::Feature(f))?.render_rgba(target,&s,Backend::Cpu)?;
            BlendMode::Normal.rgba(&mut corrected,&rendered,1.);
        }
        let before=iou(&expected,&baseline);let after=iou(&expected,&corrected);
        ensure!(after>before+0.10&&after>0.85,"ordered measured phase did not improve: before={before} after={after}");
        report.push(json!({"tile":[target.z,target.x,target.y],"fragments":fragments.len(),"mvt_bytes":bytes.len(),"baseline_iou":before,"measured_iou":after,"max_fragment_length_error_px":max_error}));
    }
    println!("TEGOLA_MEASURED_DASH_DIAGNOSTIC {}",json!(report));Ok(())
}
