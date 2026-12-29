//! Diagnostic bounded measured line extension, never a generic lossless MVT claim.
//! Encode authenticated ordered-fragment measures on an actual standard MVT
//! fixture. Compare ordinary fragment resets vs authenticated per-vertex
//! cumulative metres passed through the native renderer.
//! No claim that current PostGIS/Tegola emits this metadata, or that curve
//! labels, dynamic simplification or arbitrary quantized paths are exact.
use anyhow::{ensure,Result};
use map_tile_render_gpu::{sdk::{Backend,Style,Tile,VectorScene,MvtLayerSpec,MvtVectorScene},mvt_decode::{MvtSourceTile,validate_measured_project_bytes,ProjectMvtLayerSpec,MvtGeometryKind,NATIVE_MEASURE_FIELD,covering_ancestor},geometry::{LineOptions,DashPattern,LineCap}};
use geozero::mvt::{Tile as PbfTile,Message,tile};
use serde::{Deserialize,Serialize};
use serde_json::json;
use std::collections::{BTreeMap,BTreeSet};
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
fn pbf(pieces:&[Piece],shift:f64,zoom:u8)->Result<Vec<u8>>{pbf_named(pieces,shift,zoom,|part|format!("River {}",part+1))}
fn pbf_named(pieces:&[Piece],shift:f64,zoom:u8,name:impl Fn(usize)->String)->Result<Vec<u8>>{
    let mut features=Vec::new();let mut values=Vec::new();
    for piece in pieces{
        let mut previous=[0i32;2];let mut geometry=vec![9u32];let mut xy=Vec::new();
        for(i,p)in piece.points.iter().enumerate(){
            let q=[((p[0]-shift)*16.).round()as i32,(p[1]*16.).round()as i32];
            ensure!(i==0||q!=previous,"quantizer collapsed measured segment; no silent metadata misalignment");
            if i==1{geometry.push(((piece.points.len() as u32-1)<<3)|2);}
            geometry.extend([zz(q[0]-previous[0]),zz(q[1]-previous[1])]);previous=q;xy.push(q);
        }
        let index=values.len()as u32;
        let scale=map_tile_render_gpu::generalization::metres_per_px(zoom);
        let measure=json!({"id":format!("{:032x}",piece.measure.part+1),"part":piece.measure.part,"sequence":piece.measure.sequence,"total_m":piece.measure.total*scale,"m":piece.measure.m.iter().map(|m|m*scale).collect::<Vec<_>>(),"xy":xy});
        values.push(tile::Value{string_value:Some(serde_json::to_string(&measure)?),..Default::default()});
        values.push(tile::Value{string_value:Some(name(piece.measure.part)),..Default::default()});
        features.push(tile::Feature{id:None,tags:vec![0,index,1,index+1],r#type:Some(2),geometry});
    }
    Ok(PbfTile{layers:vec![tile::Layer{version:2,name:"paths".into(),features,keys:vec![NATIVE_MEASURE_FIELD.into(),"name".into()],values,extent:Some(4096)}]}.encode_to_vec())
}
fn tolerance_coverage(a:&[u8],b:&[u8])->f64{
    let score=|a:&[u8],b:&[u8]|{
        let mut count=0;let mut near=0;
        for y in 0..256i32{for x in 0..256i32{
            if a[(y*256+x)as usize*4+3]==0{continue;}count+=1;
            if (-1..=1).any(|dy|(-1..=1).any(|dx|{let xx=x+dx;let yy=y+dy;(0..256).contains(&xx)&&(0..256).contains(&yy)&&b[(yy*256+xx)as usize*4+3]>0})){near+=1;}
        }}
        if count==0{if b.chunks_exact(4).any(|p|p[3]>0){0.}else{1.}}else{near as f64/count as f64}
    };score(a,b).min(score(b,a))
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
    let spec=MvtLayerSpec{name:"paths".into(),fields:BTreeMap::from([(NATIVE_MEASURE_FIELD.into(),"String".into()),("name".into(),"String".into())]),filter:None};
    let mut report=Vec::new();
    for (target,shift) in [(left,0.),(right,256.)]{
        let fragments=paths.iter().enumerate().flat_map(|(part,path)|pieces(part,path,[shift-64.,-64.,shift+320.,320.])).collect::<Vec<_>>();
        let bytes=pbf(&fragments,shift,target.z)?;
        let specs=[ProjectMvtLayerSpec{layer:spec.clone(),geometry_kind:MvtGeometryKind::Line}];
        let validated=validate_measured_project_bytes(target,&bytes,&specs,&BTreeSet::from(["paths".into()]))?;
        let source=MvtSourceTile::from_bytes(target,&bytes)?;
        let baseline=MvtVectorScene::from_tile(&source,&spec)?.render_rgba(target,&style,Backend::Cpu)?;
        let expected=oracle.render_rgba(target,&style,Backend::Cpu)?;
        let scene=MvtVectorScene::from_validated_layer(validated.into_layers().pop().unwrap())?;
        let corrected=scene.render_rgba(target,&style,Backend::Cpu)?;
        let mut unsupported=style.clone();unsupported.generalize=true;
        ensure!(scene.render_rgba(target,&unsupported,Backend::Cpu).is_err(),"measured profile silently simplified");
        let mut malformed=PbfTile::decode(bytes.as_slice())?;malformed.layers[0].features[0].tags.clear();
        ensure!(validate_measured_project_bytes(target,&malformed.encode_to_vec(),&specs,&BTreeSet::from(["paths".into()])).is_err(),"missing measured metadata accepted");
        let mut no_measure=PbfTile::decode(bytes.as_slice())?;
        let layer=&mut no_measure.layers[0];
        let old=std::mem::take(&mut layer.values);let mut names=Vec::new();
        for f in &mut layer.features{let name=old[f.tags[3]as usize].clone();let index=names.len()as u32;names.push(name);f.tags=vec![1,index];}
        layer.values=names;
        ensure!(map_tile_render_gpu::mvt_decode::validate_project_bytes(target,&no_measure.encode_to_vec(),&specs).is_ok(),"authorized unused measure key should not expose values");
        ensure!(validate_measured_project_bytes(target,&no_measure.encode_to_vec(),&specs,&BTreeSet::from(["paths".into()])).is_err(),"authorized-but-absent measured property accepted");
        let max_error=fragments.iter().map(|fragment|{let a=fragment.measure.m.last().unwrap()-fragment.measure.m[0];let b=fragment.points.windows(2).map(|p|dist([(p[0][0]*16.).round()/16.,(p[0][1]*16.).round()/16.],[(p[1][0]*16.).round()/16.,(p[1][1]*16.).round()/16.])).sum::<f64>();(a-b).abs()}).fold(0.,f64::max);
        let before=iou(&expected,&baseline);let after=iou(&expected,&corrected);
        ensure!(after>before+0.10&&after>0.85,"ordered measured phase did not improve: before={before} after={after}");
        report.push(json!({"tile":[target.z,target.x,target.y],"fragments":fragments.len(),"mvt_bytes":bytes.len(),"baseline_iou":before,"measured_iou":after,"max_fragment_length_error_px":max_error}));
    }
    println!("TEGOLA_MEASURED_DASH_DIAGNOSTIC {}",json!(report));Ok(())
}


fn measured_spec()->MvtLayerSpec{
    MvtLayerSpec{name:"paths".into(),fields:BTreeMap::from([(NATIVE_MEASURE_FIELD.into(),"String".into()),("name".into(),"String".into())]),filter:None}
}
fn measured_scene(anchor:Tile,bytes:&[u8])->Result<MvtVectorScene>{
    let spec=measured_spec();let layer=validate_measured_project_bytes(anchor,bytes,&[ProjectMvtLayerSpec{layer:spec,geometry_kind:MvtGeometryKind::Line}],&BTreeSet::from(["paths".into()]))?.into_layers().pop().unwrap();
    MvtVectorScene::from_validated_layer(layer)
}
fn label_style(repeat:f64)->Style{
    let mut style=Style::default();style.generalize=false;style.width=0.;style.stroke=[0.;4];style.fill=[0.;4];style.point=[0.;4];style.radius=0.;
    style.label=Some(serde_json::from_value(json!({"field":"name","placement":"line","line_layout":"tangent","size":12,"repeat_distance":repeat,"color":[0.05,0.1,0.7,1.0],"halo":[1.0,1.0,1.0,0.9],"halo_width":0.8})).unwrap());style
}
#[test]
fn measured_tangent_labels_preserve_complete_midpoint_and_repeat()->Result<()>{
    let left=Tile::new(22,1280255,1280128)?;
    let right=Tile::new(22,left.x+1,left.y)?;
    let path=vec![[-180.,129.],[520.,129.]];
    let original=geojson::GeoJson::Feature(geojson::Feature{geometry:Some(geojson::Geometry::new(geojson::Value::LineString(path.iter().copied().map(|p|ll(left,p)).collect()))),properties:Some(serde_json::Map::from_iter([("name".into(),json!("River 1"))])),..Default::default()});
    let oracle=VectorScene::new(original)?;
    let mut report=Vec::new();
    for repeat in [0.,96.]{
        let style=label_style(repeat);
        for(target,shift)in[(left,0.),(right,256.)]{
            let fragments=pieces(0,&path,[shift-64.,-64.,shift+320.,320.]);let bytes=pbf(&fragments,shift,target.z)?;
            let baseline=MvtVectorScene::from_tile(&MvtSourceTile::from_bytes(target,&bytes)?,&measured_spec())?.render_rgba(target,&style,Backend::Cpu)?;
            let scene=measured_scene(target,&bytes)?;
            let measured=scene.render_rgba(target,&style,Backend::Cpu)?;
            let expected=oracle.render_rgba(target,&style,Backend::Cpu)?;
            let before=iou(&expected,&baseline);let after=iou(&expected,&measured);
            let within_one=tolerance_coverage(&expected,&measured);
            ensure!(after>=0.75&&within_one>=0.99,"complete path tangent label differs beyond one pixel: {after} within_one={within_one}");
            ensure!(after>before+0.15,"label measure did not improve: before={before} after={after}");
            let mut curve=style.clone();curve.label.as_mut().unwrap().line_layout=map_tile_render_gpu::labels::LineLabelLayout::FollowCurve;
            ensure!(scene.render_rgba(target,&curve,Backend::Cpu).is_err(),"curved measured label silently accepted");
            report.push(json!({"repeat":repeat,"target":target.x,"baseline_iou":before,"measured_iou":after,"within_one_pixel":within_one,"oracle_ink":expected.chunks_exact(4).filter(|p|p[3]>0).count(),"measured_ink":measured.chunks_exact(4).filter(|p|p[3]>0).count()}));
        }
    }
    println!("TEGOLA_MEASURED_TANGENT_LABEL_PASS {}",json!(report));Ok(())
}
#[test]
fn measured_label_tie_identity_stable_across_independent_physical_tiles()->Result<()>{
    let left=Tile::new(22,1280254,1280128)?;
    let right=Tile::new(22,left.x+1,left.y)?;
    let parent=Tile::new(21,left.x/2,left.y/2)?;
    // Two equal-priority, intersecting text rows. Stable original id/part
    // must choose the same winner irrespective of clipping geometry hash.
    let paths=[vec![[-96.,128.],[580.,128.]],vec![[-96.,130.],[580.,130.]]];
    let full=paths.iter().enumerate().flat_map(|(i,p)|{
        let q=p.iter().map(|v|[v[0]/2.,v[1]/2.]).collect::<Vec<_>>();pieces(i,&q,[-64.,-64.,320.,320.])
    }).collect::<Vec<_>>();
    let full_scene=measured_scene(parent,&pbf(&full,0.,parent.z)?)?;
    let style=label_style(96.);let mut report=Vec::new();
    for(target,shift)in[(left,0.),(right,256.)]{
        let fragments=paths.iter().enumerate().flat_map(|(i,p)|pieces(i,p,[shift-64.,-64.,shift+320.,320.])).collect::<Vec<_>>();
        let clipped=measured_scene(target,&pbf(&fragments,shift,target.z)?)?;
        let a=full_scene.render_rgba(target,&style,Backend::Cpu)?;let b=clipped.render_rgba(target,&style,Backend::Cpu)?;
        ensure!(iou(&a,&b)>=0.99&&a.chunks_exact(4).any(|p|p[3]>0),"measure tie winner changed between full-parent and clipped source");
        report.push(json!({"target":target.x,"iou":iou(&a,&b),"ink":b.chunks_exact(4).filter(|p|p[3]>0).count()}));
    }
    println!("TEGOLA_MEASURED_COLLISION_IDENTITY_PASS {}",json!(report));Ok(())
}

#[test]
fn same_cache_coarser_measured_label_tier_covers_long_seam_text()->Result<()>{
    let left=Tile::new(22,1280255,1280128)?;
    let right=Tile::new(22,left.x+1,left.y)?;
    let path=vec![[-1700.2,128.3],[2200.4,128.3]];
    let name="Long river designation through east-west corridor";
    let oracle=VectorScene::new(geojson::GeoJson::Feature(geojson::Feature{
        geometry:Some(geojson::Geometry::new(geojson::Value::LineString(path.iter().copied().map(|p|ll(left,p)).collect()))),
        properties:Some(serde_json::Map::from_iter([("name".into(),json!(name))])),..Default::default()
    }))?;
    let style=label_style(0.);
    let padding=style.query_padding_for_zoom(22);
    ensure!(padding>=768.,"native label complete search padding changed");
    let mut report=Vec::new();
    for target in [left,right]{
        let anchor=covering_ancestor(target,22,64.,padding)?;
        ensure!(anchor.z<=18,"unsafe physical detail anchor used for label halo");
        let zoom_scale=(1u64<<(target.z-anchor.z))as f64;
        let offset=[(left.x as f64-anchor.x as f64*zoom_scale)*256.,(left.y as f64-anchor.y as f64*zoom_scale)*256.];
        let local=path.iter().map(|p|[(p[0]+offset[0])/zoom_scale,(p[1]+offset[1])/zoom_scale]).collect::<Vec<_>>();
        let clipped=pieces(0,&local,[-64.,-64.,320.,320.]);
        let raw=pbf_named(&clipped,0.,anchor.z,|_|name.into())?;
        let source=measured_scene(anchor,&raw)?;
        let actual=source.render_rgba(target,&style,Backend::Cpu)?;
        let expected=oracle.render_rgba(target,&style,Backend::Cpu)?;
        let ink=expected.chunks_exact(4).filter(|p|p[3]>0).count();
        ensure!(ink>0&&actual.chunks_exact(4).any(|p|p[3]>0),"long seam text missing");
        let quality=iou(&expected,&actual);
        let within_one=tolerance_coverage(&expected,&actual);
        ensure!(quality>=0.75&&within_one>=0.99,"coarser measured label tier loses too much precision: {quality} within_one={within_one}");
        report.push(json!({"target":[target.x,target.y],"label_anchor":[anchor.z,anchor.x,anchor.y],"required_padding":padding,"physical_grid_target_px":zoom_scale/16.,"native_iou":quality,"within_one_pixel":within_one,"oracle_ink":ink}));
    }
    ensure!(covering_ancestor(Tile::new(0,0,0)?,0,0.,768.).is_err(),"insufficient label coverage silently accepted");
    println!("TEGOLA_SAME_CACHE_LABEL_TIER_PASS {}",json!(report));Ok(())
}

#[test]
fn actual_postgis_compact_measure_fixture()->Result<()>{
    let Ok(root)=std::env::var("RUSTMAP_TEGOLA_COMPACT_MEASURE_FIXTURE")else{return Ok(())};
    let root=std::path::PathBuf::from(root);
    let source=VectorScene::from_geojson(&std::fs::read_to_string(root.join("oracle.json"))?)?;
    let spec=MvtLayerSpec{name:"l_measured".into(),fields:BTreeMap::from([(NATIVE_MEASURE_FIELD.into(),"String".into()),("name".into(),"String".into())]),filter:None};
    let project=[ProjectMvtLayerSpec{layer:spec.clone(),geometry_kind:MvtGeometryKind::Line}];
    let measured=BTreeSet::from(["l_measured".into()]);
    let mut style=Style::default();style.generalize=false;style.width=3.0;style.stroke=[0.1,0.2,0.8,1.];
    style.line_options=Some(LineOptions{cap:LineCap::Butt,dash_pattern:Some(DashPattern{segments:vec![5.,3.],offset:1.75}),..Default::default()});
    let mut report=Vec::new();
    for x in [1280255,1280256]{
        let tile=Tile::new(22,x,1280128)?;
        let json_bytes=std::fs::read(root.join(format!("json-{x}.pbf")))?;
        let compact=std::fs::read(root.join(format!("compact-{x}.pbf")))?;
        let zero=std::fs::read(root.join(format!("zero-{x}.pbf")))?;
        ensure!(compact==zero,"exact zero-length source segment changed compact PBF");
        let a=validate_measured_project_bytes(tile,&json_bytes,&project,&measured)?.into_layers().pop().unwrap();
        let b=validate_measured_project_bytes(tile,&compact,&project,&measured)?.into_layers().pop().unwrap();
        let a=MvtVectorScene::from_validated_layer(a)?.render_rgba(tile,&style,Backend::Cpu)?;
        let b=MvtVectorScene::from_validated_layer(b)?.render_rgba(tile,&style,Backend::Cpu)?;
        let expected=source.render_rgba(tile,&style,Backend::Cpu)?;
        ensure!(a==b&&iou(&expected,&b)>=0.995,"compact measure or PostGIS optimized path changed native dash");
        let mut malformed=PbfTile::decode(compact.as_slice())?;
        let prop=malformed.layers[0].values.iter_mut().find(|v|v.string_value.as_ref().is_some_and(|s|s.starts_with("rmsm1:"))).unwrap();
        prop.string_value.as_mut().unwrap().push('!');
        ensure!(validate_measured_project_bytes(tile,&malformed.encode_to_vec(),&project,&measured).is_err(),"corrupt binary scalar passed native validation");
        report.push(json!({"x":x,"json_raw":json_bytes.len(),"compact_raw":compact.len(),"native_iou":iou(&expected,&b),"identical_rgba":true,"zero_exact_bytes":true}));
    }
    println!("TEGOLA_ACTUAL_POSTGIS_COMPACT_MEASURE_PASS {}",json!(report));Ok(())
}
#[path="../src/server/project_services/tegola_line_measure_sql.rs"]
mod measured_sql;
#[test]
fn emit_measured_producer_sql()->Result<()>{
    let Ok(path)=std::env::var("RUSTMAP_TEGOLA_MEASURE_SQL")else{return Ok(())};
    let sql=measured_sql::measured_line_sql("\"map_tile_test\".\"measured_paths\"","t.\"geom\"",
        "t.\"geom\" && b.frame AND ST_Intersects(t.\"geom\",b.frame)",&[(String::from("t.\"name\""),String::from("\"name\""))],None,"t.\"id\"");
    std::fs::write(path,sql)?;Ok(())
}
#[cfg(unix)]
#[tokio::test]
async fn actual_tegola_measured_roundtrip()->Result<()>{
    use map_tile_render_gpu::tegola_project_cache::TegolaProjectCache;
    use std::path::Path;
    let Ok(manifest)=std::env::var("RUSTMAP_TEGOLA_MEASURE_MANIFEST")else{return Ok(())};
    let cache=std::env::var("RUSTMAP_TEGOLA_MEASURE_CACHE")?;
    let socket=std::env::var("RUSTMAP_TEGOLA_MEASURE_SOCKET")?;
    let original=std::env::var("RUSTMAP_TEGOLA_MEASURE_ORACLE")?;
    let out=std::path::PathBuf::from(std::env::var("RUSTMAP_TEGOLA_MEASURE_OUT")?);
    std::fs::create_dir_all(&out)?;
    let source=TegolaProjectCache::open(Path::new(&manifest),Path::new(&cache),Path::new(&socket))?;
    let oracle=VectorScene::from_geojson(&std::fs::read_to_string(original)?)?;
    let mut style=Style::default();style.generalize=false;style.width=3.0;style.stroke=[0.1,0.2,0.8,1.];
    style.line_options=Some(LineOptions{cap:LineCap::Butt,dash_pattern:Some(DashPattern{segments:vec![5.,3.],offset:1.75}),..Default::default()});
    let mut report=Vec::new();
    for x in [1280255,1280256]{
        let tile=Tile::new(22,x,1280128)?;
        let raw=source.acquire(tile).await?;
        let source_layer=&source.specs()[0].layer;
        let baseline=MvtVectorScene::from_tile(&raw.encoded().decode()?,source_layer)?.render_rgba(tile,&style,Backend::Cpu)?;
        let bytes=raw.encoded().bytes.clone();
        let layer=raw.into_validated(&source)?.into_layers().pop().unwrap();
        let measured=MvtVectorScene::from_validated_layer(layer)?;
        let expected=oracle.render_rgba(tile,&style,Backend::Cpu)?;
        let actual=measured.render_rgba(tile,&style,Backend::Cpu)?;
        let before=iou(&expected,&baseline);let after=iou(&expected,&actual);
        ensure!(after>before+0.10&&after>0.85,"actual Tegola measured phase did not improve: before={before} after={after}");
        std::fs::write(out.join(format!("{x}.pbf.gz")),&bytes)?;
        std::fs::write(out.join(format!("{x}.png")),measured.render_png(tile,&style,Backend::Cpu)?)?;
        report.push(json!({"x":x,"baseline_iou":before,"measured_iou":after,"bytes":bytes.len()}));
    }
    println!("TEGOLA_REAL_ORDERED_MEASURE_PASS {}",json!(report));std::fs::write(out.join("report.json"),serde_json::to_string_pretty(&report)?)?;Ok(())
}

#[test]
fn split_detail_geometry_and_coarse_overlay_use_one_candidate_pass()->Result<()>{
    use map_tile_render_gpu::{geometry::Scene,shared_overlay::{self,OverlayLayer},sdk::mvt_native_shared_base_style};
    let left=Tile::new(22,1280255,1280128)?;
    let right=Tile::new(22,left.x+1,left.y)?;
    let path=vec![[-1700.2,128.3],[2200.4,128.3]];
    let name="Long river designation through east-west corridor";
    let original=geojson::GeoJson::Feature(geojson::Feature{
        geometry:Some(geojson::Geometry::new(geojson::Value::LineString(path.iter().copied().map(|p|ll(left,p)).collect()))),
        properties:Some(serde_json::Map::from_iter([("name".into(),json!(name))])),..Default::default()
    });
    let oracle=Scene::new(original)?;
    let mut style=label_style(0.);style.stroke=[0.35,0.2,0.1,1.];style.width=3.;style.dash=Some([17.,9.]);
    let base=mvt_native_shared_base_style(&style);
    let decode=|anchor:Tile|->Result<Scene>{
        let scale=(1u64<<(left.z-anchor.z))as f64;
        let offset=[(left.x as f64-anchor.x as f64*scale)*256.,(left.y as f64-anchor.y as f64*scale)*256.];
        let local=path.iter().map(|p|[(p[0]+offset[0])/scale,(p[1]+offset[1])/scale]).collect::<Vec<_>>();
        let clipped=pieces(0,&local,[-64.,-64.,320.,320.]);
        let raw=pbf_named(&clipped,0.,anchor.z,|_|name.into())?;
        let spec=ProjectMvtLayerSpec{layer:measured_spec(),geometry_kind:MvtGeometryKind::Line};
        let layer=validate_measured_project_bytes(anchor,&raw,&[spec],&BTreeSet::from(["paths".into()]))?.into_layers().pop().unwrap();
        let (json,measures)=layer.into_native_parts();Scene::new_measured(json,measures.unwrap())
    };
    let paint=|scene:&Scene,target:Tile,rgba:&mut Vec<u8>|->Result<usize>{
        shared_overlay::paint_shared(&[OverlayLayer{id:"river",priority:0,opacity:1.,style:&style,scene,marker:None}],target,0.,rgba)
    };
    let mut report=Vec::new();
    for target in [left,right]{
        let detail=decode(target)?;
        let anchor=covering_ancestor(target,22,64.,style.query_padding_for_zoom(22).max(shared_overlay::SHARED_QUERY_PADDING))?;
        let coarse=decode(anchor)?;
        let expected_base=map_tile_render_gpu::gpu::cpu(&oracle.vertices(target,&base)?);
        let actual_base=map_tile_render_gpu::gpu::cpu(&detail.vertices(target,&base)?);
        ensure!(iou(&expected_base,&actual_base)>=0.99,"detail geometry lost fidelity");
        let mut expected=expected_base.clone();let mut actual=actual_base.clone();
        let count_oracle=paint(&oracle,target,&mut expected)?;let count_actual=paint(&coarse,target,&mut actual)?;
        let mut expected_overlay=vec![0;256*256*4];let mut actual_overlay=expected_overlay.clone();
        paint(&oracle,target,&mut expected_overlay)?;paint(&coarse,target,&mut actual_overlay)?;
        ensure!(count_actual==count_oracle&&count_actual>0,"duplicate or missing shared candidates");
        let overlay_iou=iou(&expected_overlay,&actual_overlay);let within=tolerance_coverage(&expected_overlay,&actual_overlay);
        report.push(json!({"target":[target.z,target.x,target.y],"coarse":[anchor.z,anchor.x,anchor.y],"base_iou":iou(&expected_base,&actual_base),"overlay_iou":overlay_iou,"within_one":within,"composite_iou":iou(&expected,&actual),"candidates":count_actual}));
        ensure!(overlay_iou>=0.65&&within>=0.95,"coarse shared label fidelity insufficient: {overlay_iou} / {within}");
    }
    println!("TEGOLA_SPLIT_DETAIL_OVERLAY_PASS {}",json!(report));Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn actual_tegola_split_overlay_roundtrip()->Result<()>{
    use map_tile_render_gpu::{geometry::Scene,shared_overlay::{self,OverlayLayer},sdk::mvt_native_shared_base_style,tegola_project_cache::{TegolaProjectCache,TegolaProjectTile}};
    use std::path::Path;
    let Ok(manifest)=std::env::var("RUSTMAP_TEGOLA_SPLIT_MANIFEST")else{return Ok(())};
    let cache=std::env::var("RUSTMAP_TEGOLA_SPLIT_CACHE")?;
    let socket=std::env::var("RUSTMAP_TEGOLA_SPLIT_SOCKET")?;
    let original=std::env::var("RUSTMAP_TEGOLA_SPLIT_ORACLE")?;
    let out=std::path::PathBuf::from(std::env::var("RUSTMAP_TEGOLA_SPLIT_OUT")?);
    std::fs::create_dir_all(&out)?;
    let source=TegolaProjectCache::open(Path::new(&manifest),Path::new(&cache),Path::new(&socket))?;
    let oracle=Scene::new(std::fs::read_to_string(original)?.parse()?)?;
    let mut style=label_style(0.);style.stroke=[0.35,0.2,0.1,1.];style.width=3.;style.dash=Some([17.,9.]);
    let base=mvt_native_shared_base_style(&style);
    let decode=|raw:TegolaProjectTile|->Result<Scene>{
        let anchor=raw.encoded().anchor;
        std::fs::write(out.join(format!("{}-{}-{}.pbf.gz",anchor.z,anchor.x,anchor.y)),&raw.encoded().bytes)?;
        let layer=raw.into_validated(&source)?.into_layers().pop().unwrap();
        let (json,measures)=layer.into_native_parts();Scene::new_measured(json,measures.unwrap())
    };
    let paint=|scene:&Scene,target:Tile,rgba:&mut Vec<u8>|->Result<usize>{shared_overlay::paint_shared(&[OverlayLayer{id:"river",priority:0,opacity:1.,style:&style,scene,marker:None}],target,0.,rgba)};
    let mut keys=BTreeSet::new();let mut report=Vec::new();
    for x in [1280255,1280256]{
        let target=Tile::new(22,x,1280128)?;
        let anchor=covering_ancestor(target,22,64.,style.query_padding_for_zoom(22).max(shared_overlay::SHARED_QUERY_PADDING))?;
        ensure!(anchor.z==17&&anchor!=target,"fixture must exercise distinct real physical source tiers");
        keys.insert((target.z,target.x,target.y));keys.insert((anchor.z,anchor.x,anchor.y));
        let detail=decode(source.acquire(target).await?)?;let coarse=decode(source.acquire(anchor).await?)?;
        let expected_base=map_tile_render_gpu::gpu::cpu(&oracle.vertices(target,&base)?);let actual_base=map_tile_render_gpu::gpu::cpu(&detail.vertices(target,&base)?);
        ensure!(iou(&expected_base,&actual_base)>=0.99,"actual Tegola detail geometry diverged");
        let mut expected=expected_base.clone();let mut actual=actual_base.clone();
        let count_oracle=paint(&oracle,target,&mut expected)?;let count_actual=paint(&coarse,target,&mut actual)?;
        ensure!(count_actual==count_oracle&&count_actual==1,"actual Tegola overlay duplicate or missing candidate");
        let mut expected_overlay=vec![0;256*256*4];let mut actual_overlay=expected_overlay.clone();
        paint(&oracle,target,&mut expected_overlay)?;paint(&coarse,target,&mut actual_overlay)?;
        let overlay_iou=iou(&expected_overlay,&actual_overlay);let within=tolerance_coverage(&expected_overlay,&actual_overlay);
        ensure!(overlay_iou>=0.65&&within>=0.95,"actual coarse shared label fidelity insufficient: {overlay_iou}/{within}");
        report.push(json!({"target":[target.z,target.x,target.y],"coarse":[anchor.z,anchor.x,anchor.y],"base_iou":iou(&expected_base,&actual_base),"overlay_iou":overlay_iou,"within_one":within,"composite_iou":iou(&expected,&actual),"candidates":count_actual}));
        std::fs::write(out.join(format!("{x}.png")),map_tile_render_gpu::gpu::png(&actual)?)?;
        std::fs::write(out.join(format!("{x}-oracle.png")),map_tile_render_gpu::gpu::png(&expected)?)?;
    }
    ensure!(keys.len()==4,"expected two detail and two overlay physical keys");
    std::fs::write(out.join("report.json"),serde_json::to_string_pretty(&report)?)?;
    println!("TEGOLA_ACTUAL_SPLIT_DETAIL_OVERLAY_PASS keys={} {}",keys.len(),json!(report));Ok(())
}
