//! Independent diagnostic: real PostGIS coarse/fine MVT carries exact
//! authorized Point coordinate scalars, preserving native point geometry
//! and collision rank without a second vector cache. Not a production
//! profile or an assertion about arbitrary MVT/MapLibre precision.
use anyhow::{ensure,Context,Result};
use geojson::{Feature,FeatureCollection,GeoJson,Geometry,Value as GeoValue};
use geozero::mvt::{Message,Tile as Pbf};
use map_tile_render_gpu::{
    geometry::{Scene,Style},mvt_decode::{covering_ancestor,validate_project_bytes,MvtGeometryKind,MvtLayerSpec,ProjectMvtLayerSpec},
    shared_overlay::{paint_shared,OverlayLayer,SHARED_QUERY_PADDING},tile::{project,Tile},
};
use serde_json::{json,Map,Value};
use std::collections::{BTreeMap,BTreeSet};
use tokio_postgres::{Client,NoTls};
const LON:&str="__rms_point_lon";
const LAT:&str="__rms_point_lat";
const COMPACT:&str="__rms_point_coordinates";
fn source_cte()->String{
    // Adversarial off-grid, equal-priority close labels, and a cross-seam
    // cluster; distant points exercise covering-neighborhood admission.
    // All coordinates are exact projected point rows in a disposable query.
    r#"WITH p(name,x,y,rank,kind,category,tag_natural) AS (VALUES
    ('North tree',250.371,44.183,10,'natural','tree','tree'),
    ('South tree',253.662,45.227,10,'natural','tree','tree'),
    ('Seam east',258.139,44.619,10,'natural','tree','tree'),
    ('Seam west',246.752,47.606,10,'natural','tree','tree'),
    ('Courtyard',78.247,128.412,6,'natural','tree','tree'),
    ('East square',392.582,181.759,7,'natural','tree','tree'),
    ('Western edge',-18.282,215.883,8,'natural','tree','tree'),
    ('Far right',657.361,201.811,9,'natural','tree','tree'),
    ('Outside label',-99.116,98.368,10,'natural','tree','tree'),
    ('Border glyph',256.149,244.371,10,'natural','tree','tree'),
    ('Border rival',255.631,243.918,10,'natural','tree','tree')),
    e AS(SELECT ST_TileEnvelope(22,1280255,1280128) box),
    src AS(SELECT name,rank,kind,category,tag_natural,
       ST_SetSRID(ST_MakePoint(ST_XMin(box)+x*(ST_XMax(box)-ST_XMin(box))/256.0,
                            ST_YMax(box)-y*(ST_YMax(box)-ST_YMin(box))/256.0),3857) geom
      FROM p CROSS JOIN e)
    "#.into()
}
fn spec(compact:bool)->ProjectMvtLayerSpec{
    let mut fields=BTreeMap::from([("name".into(),"String".into()),("rank".into(),"Number".into()),("kind".into(),"String".into()),("category".into(),"String".into()),("natural".into(),"String".into())]);
    if compact{fields.insert(COMPACT.into(),"String".into());}else{fields.insert(LON.into(),"Number".into());fields.insert(LAT.into(),"Number".into());}
    ProjectMvtLayerSpec{geometry_kind:MvtGeometryKind::Point,layer:MvtLayerSpec{name:"points".into(),filter:None,fields}}
}
fn collections(features:Vec<Feature>)->GeoJson{GeoJson::FeatureCollection(FeatureCollection{bbox:None,features,foreign_members:None})}
fn feature(props:Map<String,Value>,ll:Vec<f64>)->Feature{Feature{geometry:Some(Geometry::new(GeoValue::Point(ll))),properties:Some(props),..Default::default()}}
fn wkb_point(w:&[u8])->Result<Vec<f64>>{
    ensure!(w.len()==21&&w[0]==1&&u32::from_le_bytes(w[1..5].try_into()?)==1,"independent WKB is not a little-endian 2D Point");
    Ok(vec![f64::from_le_bytes(w[5..13].try_into()?),f64::from_le_bytes(w[13..21].try_into()?)])
}
async fn original(client:&Client)->Result<(GeoJson,GeoJson)>{
    let sql=format!("{}SELECT name,rank,kind,category,tag_natural,ST_AsBinary(ST_Transform(geom,4326),'NDR'),ST_AsGeoJSON(ST_Transform(geom,4326),9,0) FROM src ORDER BY ST_X(geom),ST_Y(geom),name",source_cte());
    let mut exact=Vec::new();let mut legacy=Vec::new();
    for row in client.query(&sql,&[]).await?{
        let name:String=row.get(0);let rank:i32=row.get(1);let kind:String=row.get(2);let category:String=row.get(3);let natural:String=row.get(4);
        let props=Map::from_iter([("name".into(),json!(name)),("rank".into(),json!(rank)),("kind".into(),json!(kind)),("category".into(),json!(category)),("natural".into(),json!(natural))]);
        let wkb:Vec<u8>=row.get(5);let ll=wkb_point(&wkb)?;let gj:String=row.get(6);let geo:Geometry=serde_json::from_str(&gj)?;
        let GeoValue::Point(approx)=geo.value else{anyhow::bail!("legacy Point oracle")};
        exact.push(feature(props.clone(),ll));legacy.push(feature(props,approx));
    }
    Ok((collections(exact),collections(legacy)))
}
async fn native_tile(client:&Client,anchor:Tile,compact:bool)->Result<Vec<u8>>{native_tile_variant(client,anchor,if compact{2}else{0}).await}
async fn native_tile_variant(client:&Client,anchor:Tile,mode:u8)->Result<Vec<u8>>{
    let e=format!("ST_TileEnvelope({},{},{})",anchor.z,anchor.x,anchor.y);
    let [a,_,b,_]=anchor.bounds();let padding=(b-a)/256.*64.;
    let scalars=match mode{
        2=>format!("('rmspt1:'||encode(substring(ST_AsBinary(ST_Transform(geom,4326),'XDR') from 6 for 16),'hex')) AS \"{COMPACT}\""),
        1=>format!("('rmspt1:'||encode(float8send(ST_X(ST_Transform(geom,4326)))||float8send(ST_Y(ST_Transform(geom,4326))),'hex')) AS \"{COMPACT}\""),
        _=>format!("ST_X(ST_Transform(geom,4326))::float8 AS \"{LON}\",ST_Y(ST_Transform(geom,4326))::float8 AS \"{LAT}\"")};
    let sql=format!("{} SELECT ST_AsMVT(q,'points',4096,'geom',NULL) FROM (SELECT ST_AsMVTGeom(geom,{e},4096,1024,true) geom,name,rank,kind,category,tag_natural AS \"natural\",{scalars} FROM src WHERE geom && ST_Expand({e},{padding}) ORDER BY ST_X(geom),ST_Y(geom),name) q",source_cte());
    Ok(client.query_one(&sql,&[]).await?.get(0))
}
fn verify_original_double(bytes:&[u8])->Result<()>{
    let p=Pbf::decode(bytes)?;ensure!(p.layers.len()==1,"unexpected point source layers");
    let l=&p.layers[0];ensure!(l.extent==Some(4096),"unexpected producer extent");
    let selected:BTreeSet<_> = l.keys.iter().enumerate().filter(|(_,name)|name.as_str()==LON||name.as_str()==LAT).map(|(i,_)|i).collect();
    ensure!(selected.len()==2,"missing selected point scalars");
    for f in &l.features{
        let mut got=BTreeSet::new();
        for t in f.tags.chunks_exact(2){if selected.contains(&(t[0] as usize)){
            let v=&l.values[t[1] as usize];ensure!(v.double_value.is_some()&&v.float_value.is_none(),"point source scalar must be actual MVT double");got.insert(t[0] as usize);
        }}
        ensure!(got==selected,"incomplete actual point coordinate attestation");
    }
    Ok(())
}
/// Test-only candidate strict restoration; production wiring is deliberately
/// gated on this independent actual data proof and a separate manifest policy.
fn restore(anchor:Tile,mut source:GeoJson)->Result<GeoJson>{
    let GeoJson::FeatureCollection(fc)=&mut source else{anyhow::bail!("not point collection")};
    // EPSG3857 native tile grid is 1/16 CSS px; half-cell + bounded
    // numerical precision tolerance. No substitution of distant geometry.
    let limit=256./4096./2.+0.0001;
    for f in &mut fc.features{
        let p=f.properties.as_mut().context("missing point props")?;
        let (lon,lat)=if let Some(value)=p.remove(COMPACT){
            ensure!(!p.contains_key(LON)&&!p.contains_key(LAT),"unexpected duplicate point representation");
            let h=value.as_str().and_then(|s|s.strip_prefix("rmspt1:")).context("invalid compact point scalar")?;
            ensure!(h.len()==32&&h.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')),"invalid compact point scalar encoding");
            (f64::from_bits(u64::from_str_radix(&h[..16],16)?),f64::from_bits(u64::from_str_radix(&h[16..],16)?))
        }else{(p.remove(LON).and_then(|v|v.as_f64()).context("missing original longitude")?,p.remove(LAT).and_then(|v|v.as_f64()).context("missing original latitude")?)};
        ensure!(lon.is_finite()&&lat.is_finite()&&lon.abs()<=180.&&lat.abs()<=85.0511287798066,"invalid point scalar extent");
        let g=f.geometry.as_mut().context("missing point geometry")?;
        let GeoValue::Point(quant)=&g.value else{anyhow::bail!("exact Point profile refuses multipoints")};
        let native=[lon,lat];let a=anchor.pixel(project(&native)?);let b=anchor.pixel(project(quant)?);
        ensure!(a.into_iter().zip(b).all(|(x,y)|(x-y).abs()<=limit),"original position differs from encoded point grid");
        ensure!(a.into_iter().all(|v|v>=-64.-0.0001&&v<=320.+0.0001),"original point outside source buffer");
        g.value=GeoValue::Point(native.to_vec());
    }
    Ok(source)
}
fn coords(source:&GeoJson)->BTreeMap<String,[u64;2]>{
    let GeoJson::FeatureCollection(fc)=source else{panic!("collection")};
    fc.features.iter().map(|f|{let GeoValue::Point(v)=&f.geometry.as_ref().unwrap().value else{panic!("Point")};(f.property("name").unwrap().as_str().unwrap().to_owned(),[v[0].to_bits(),v[1].to_bits()])}).collect()
}
fn draw(scene:&Scene,target:Tile,style:&Style)->Result<(usize,Vec<u8>)>{
    let mut rgba=vec![0;256*256*4];let count=paint_shared(&[OverlayLayer{id:"points",priority:0,opacity:1.,scene,style,marker:None}],target,4.,&mut rgba)?;
    Ok((count,rgba))
}
fn style(mode:&str)->Style{
    let label=json!({"field":"name","placement":"point","size":15,"halo_width":1,"color":[0.05,0.07,0.8,1],"halo":[1,1,1,1],"priority_field":"rank","min_zoom":0,"max_zoom":22});
    let mut value=json!({"generalize":true,"fill":[0,0,0,0],"stroke":[0,0,0,0],"width":0,"point":[0.8,0.18,0.15,1],"radius":6,
        "point_declutter":{"priority_field":"rank","min_zoom":0,"max_zoom":22}});
    if mode!="marker"{value["label"]=label;}
    if mode=="label"{value["point"]=json!([0,0,0,0]);value["radius"]=json!(0);}
    if mode=="historical"{value["civil_symbols"]=json!(true);value["civil_symbols_historical"]=json!(true);value["civil_symbols_monochrome"]=json!(true);value["civil_symbols_fallback"]=json!(false);}
    serde_json::from_value(value).expect("fixture point style")
}
#[tokio::test]
async fn actual_point_coordinate_candidate_preserves_native_markers_text_and_collision()->Result<()>{
    let Ok(dsn)=std::env::var("RUSTMAP_TEGOLA_POINT_DSN") else{println!("point fixture explicitly gated; no database");return Ok(())};
    let (client,conn)=tokio_postgres::connect(&dsn,NoTls).await?;let driver=tokio::spawn(async move{conn.await});
    client.batch_execute("SET default_transaction_read_only=on; SET statement_timeout='5s'").await?;
    let (original,legacy)=original(&client).await?;let reference_coords=coords(&original);let exact=Scene::new(original)?;let legacy=Scene::new(legacy)?;
    let left=Tile::new(22,1280255,1280128)?;let right=Tile::new(22,left.x+1,left.y)?;
    let mut report=Vec::new();let mut changed=0usize;let mut legacy_changed=0usize;
    for target in [left,right]{
        let ancestor=covering_ancestor(target,22,64.,SHARED_QUERY_PADDING)?;
        ensure!(ancestor.z<target.z,"diagnostic did not test a coarse overlay key");
        let raw=native_tile(&client,ancestor,false).await?;verify_original_double(&raw)?;
        let validated=validate_project_bytes(ancestor,&raw,&[spec(false)])?;
        let quantized=validated.into_layers().pop().unwrap().into_json();
        ensure!(coords(&quantized).len()==reference_coords.len(),"point fixture coverage incomplete");
        let restored=restore(ancestor,quantized.clone())?;
        ensure!(coords(&restored)==reference_coords,"source exact binary lon/lat bits changed across MVT coordinate scalar transport");
        let compact=native_tile(&client,ancestor,true).await?;
        let pair=native_tile_variant(&client,ancestor,1).await?;ensure!(compact==pair,"one-transform WKB payload differs from independent float8send pair");
        let compact_pbf=Pbf::decode(compact.as_slice())?;
        let double_pbf=Pbf::decode(raw.as_slice())?;
        let compact_quantized=validate_project_bytes(ancestor,&compact,&[spec(true)])?.into_layers().pop().unwrap().into_json();
        let compact_restored=restore(ancestor,compact_quantized)?;
        // The independent test-local oracle above remains separate from the
        // reusable production parser. The actual validated layer must match.
        let mut production=validate_project_bytes(ancestor,&compact,&[spec(true)])?;
        production.restore_exact_points(&BTreeSet::from(["points".into()]))?;
        let native_layer=production.into_layers().pop().unwrap();
        ensure!(native_layer.json()==&compact_restored,"production exact point restoration differs from independent diagnostic");
        ensure!(!native_layer.json().to_string().contains(COMPACT),"transport field leaked into native paint properties");
        let mut bad_raw=compact.clone();let at=bad_raw.windows(7).position(|w|w==b"rmspt1:").context("missing transport scalar")?;bad_raw[at+5]=b'2';
        let mut bad_decoded=validate_project_bytes(ancestor,&bad_raw,&[spec(true)])?;
        ensure!(bad_decoded.restore_exact_points(&BTreeSet::from(["points".into()])).is_err(),"production decoder accepted invalid exact point transport prefix");


        ensure!(coords(&compact_restored)==reference_coords,"compact exact point scalar transport lost original binary coordinates");
        ensure!(compact_restored==restored,"compact and double point restoration differ");
        let vals=|p:&Pbf|p.layers.iter().map(|l|l.values.len()).sum::<usize>();
        ensure!(vals(&compact_pbf)<vals(&double_pbf),"compact representation did not reduce MVT dictionary values");
        let mut bad=compact_restored.clone();let GeoJson::FeatureCollection(fc)=&mut bad else{unreachable!()};
        fc.features[0].properties.as_mut().unwrap().insert(COMPACT.into(),json!("rmspt1:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"));ensure!(restore(ancestor,bad).is_err(),"corrupt compact point value accepted");
        // Negative tests fail closed on missing or displaced coordinate.
        let mut corrupt=quantized.clone();let GeoJson::FeatureCollection(fc)=&mut corrupt else{unreachable!()};
        let p=fc.features[0].properties.as_mut().unwrap();p.insert(LON.into(),json!(p[LON].as_f64().unwrap()+0.01));
        ensure!(restore(ancestor,corrupt).is_err(),"displaced coordinates accepted");
        let mut missing=quantized.clone();let GeoJson::FeatureCollection(fc)=&mut missing else{unreachable!()};
        fc.features[0].properties.as_mut().unwrap().remove(LAT);
        ensure!(restore(ancestor,missing).is_err(),"missing coordinates accepted");
        let native=Scene::new(restored)?;let snapped=Scene::new(quantized)?;
        // The fine source can render exact point markers alone (the complete
        // text-collision halo still comes from coarse), no second point read
        // is needed once original coordinate transport is verified.
        let fine=native_tile(&client,target,true).await?;
        let fine_points=restore(target,validate_project_bytes(target,&fine,&[spec(true)])?.into_layers().pop().unwrap().into_json())?;
        let fine_scene=Scene::new(fine_points)?;
        for mode in ["marker","label","marker_and_label","historical"]{
            let style=style(mode);let (n_expected,expected)=draw(&exact,target,&style)?;
            if let Some(out)=std::env::var_os("RUSTMAP_TEGOLA_POINT_OUT"){let path=std::path::PathBuf::from(out);std::fs::create_dir_all(&path)?;std::fs::write(path.join(format!("expected-{}-{mode}.rgba",target.x)),&expected)?;}
            ensure!(expected.chunks_exact(4).any(|p|p[3]>0),"fixture has no {mode} ink");
            let (n_after,after)=draw(&native,target,&style)?;
            ensure!(n_after==n_expected&&after==expected,"exact restored point {mode} collision/geometry differs from independent WKB at {:?}",target);
            let (_,before)=draw(&snapped,target,&style)?;
            let (_,approx)=draw(&legacy,target,&style)?;
            if before!=expected{changed+=1;}if approx!=expected{legacy_changed+=1;}
            let delta=|a:&[u8],b:&[u8]|a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x,y)|x!=y).count();
            if mode=="marker"{let (_,pixels)=draw(&fine_scene,target,&style)?;ensure!(pixels==expected,"fine point marker oracle differs");}
            report.push(json!({"target":[target.z,target.x,target.y],"ancestor":[ancestor.z,ancestor.x,ancestor.y],"mode":mode,"selected":n_expected,"mvt_bytes":raw.len(),"compact_mvt_bytes":compact.len(),"double_dictionary_values":vals(&double_pbf),"compact_dictionary_values":vals(&compact_pbf),"fine_mvt_bytes":fine.len(),"coarse_snapped_changed_pixels":delta(&before,&expected),"legacy_9dec_changed_pixels":delta(&approx,&expected),"restored_changed_pixels":delta(&after,&expected)}));
        }
    }
    ensure!(changed>0,"diagnostic did not expose actual quantization/collision loss");
    println!("TEGOLA_EXACT_POINT_COORDINATE_PROOF {} legacy_changed_modes={legacy_changed}",json!(report));drop(client);driver.await??;Ok(())
}

/// A float bbox && match is only a conservative index candidate. PostGIS
/// may round an original Point just outside the buffer onto the valid MVT
/// boundary (observed in real Tula at 10/618/328). The exact producer must
/// not admit it, and must retain unchanged inside/on-boundary coordinates.
#[tokio::test]
async fn actual_exact_point_closed_buffer_keeps_edges_and_rejects_outside()->Result<()>{
    let Ok(dsn)=std::env::var("RUSTMAP_TEGOLA_POINT_DSN") else{println!("point fixture explicitly gated; no database");return Ok(())};
    let (client,conn)=tokio_postgres::connect(&dsn,NoTls).await?;let driver=tokio::spawn(async move{conn.await});
    client.batch_execute("SET default_transaction_read_only=on; SET statement_timeout='5s'").await?;
    let spec=ProjectMvtLayerSpec{geometry_kind:MvtGeometryKind::Point,layer:MvtLayerSpec{name:"points".into(),filter:None,
        fields:BTreeMap::from([("id".into(),"String".into()),(COMPACT.into(),"String".into())])}};
    let layers=BTreeSet::from(["points".into()]);
    for anchor in [Tile::new(10,618,328)?,Tile::new(22,1280255,1280128)?]{
        let frame=format!("ST_TileEnvelope({},{},{})",anchor.z,anchor.x,anchor.y);
        let exact=format!("ST_Expand({frame},(ST_XMax({frame})-ST_XMin({frame}))/4.0)");
        let [a,b,c,d]=anchor.bounds();
        // Actual Tegola mvt_postgis token formatting uses 8 decimal places.
        let token=format!("ST_MakeEnvelope({a:.8},{b:.8},{c:.8},{d:.8},3857)");
        let px=(c-a)/256.;let delta=if anchor.z==10{0.1}else{(c-a)/32768.};
        let fixture=format!(r#"WITH p AS (
          SELECT side||':'||sgn AS id,sgn,
          ST_SetSRID(ST_MakePoint(
            CASE side WHEN 'west' THEN ST_XMin(box)-sgn*{delta}
                      WHEN 'east' THEN ST_XMax(box)+sgn*{delta} ELSE (ST_XMin(box)+ST_XMax(box))/2 END,
            CASE side WHEN 'south' THEN ST_YMin(box)-sgn*{delta}
                      WHEN 'north' THEN ST_YMax(box)+sgn*{delta} ELSE (ST_YMin(box)+ST_YMax(box))/2 END),3857) geom
          FROM (SELECT {exact} box) frame CROSS JOIN unnest(ARRAY['west','east','south','north']) side
            CROSS JOIN unnest(ARRAY[-1,0,1]) sgn)"#);
        let encode=|predicate:&str|format!(r#"{fixture} SELECT ST_AsMVT(q,'points',4096,'geom',NULL) FROM (
            SELECT id,ST_AsMVTGeom(geom,{frame},4096,1024,true) geom,
              ('rmspt1:'||encode(substring(ST_AsBinary(ST_Transform(geom,4326),'XDR') from 6 for 16),'hex')) AS "{COMPACT}"
            FROM p WHERE {predicate} ORDER BY id) q"#);
        if anchor.z==10{
            let old_sql=encode(&format!("geom && ST_Expand({token},{px:.8}*64)"));
            let old:Vec<u8>=client.query_one(&old_sql,&[]).await?.get(0);
            let mut decoded=validate_project_bytes(anchor,&old,&[spec.clone()])?;
            ensure!(decoded.restore_exact_points(&layers).unwrap_err().to_string()=="exact point outside encoded source buffer","outside original was not caught by strict validator");
        }
        let fixed_sql=encode(&format!("geom && ST_Envelope(ST_Collect({token},{exact})) AND ST_Intersects(geom,{exact})"));
        let fixed:Vec<u8>=client.query_one(&fixed_sql,&[]).await?.get(0);
        let mut decoded=validate_project_bytes(anchor,&fixed,&[spec.clone()])?;
        decoded.restore_exact_points(&layers)?;
        let native=decoded.into_layers().pop().unwrap().into_json();
        let GeoJson::FeatureCollection(fc)=native else{anyhow::bail!("Point fixture collection")};
        let actual:BTreeMap<String,[u64;2]>=fc.features.iter().map(|f|{
            let GeoValue::Point(ll)=&f.geometry.as_ref().unwrap().value else{panic!("Point")};
            (f.property("id").unwrap().as_str().unwrap().to_owned(),[ll[0].to_bits(),ll[1].to_bits()])
        }).collect();
        let mut expected=BTreeMap::new();
        for row in client.query(&format!("{fixture} SELECT id,ST_AsBinary(ST_Transform(geom,4326),'NDR') FROM p WHERE sgn<=0"),&[]).await?{
            let id:String=row.get(0);let wkb:Vec<u8>=row.get(1);let ll=wkb_point(&wkb)?;
            expected.insert(id,[ll[0].to_bits(),ll[1].to_bits()]);
        }
        ensure!(actual.len()==8&&actual==expected,"inside/on-edge point ID or original f64 coordinates changed at {:?}",anchor);
    }
    println!("TEGOLA_EXACT_POINT_CLOSED_BUFFER_PASS old rejected, all four edges exact at z10 and z22");
    drop(client);driver.await??;Ok(())
}
