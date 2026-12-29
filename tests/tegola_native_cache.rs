//! Actual Tegola-generated cache file consumed in process, with independent
//! PostGIS quantized-coordinate GeoJSON oracle. No Tegola service at render time.
use anyhow::{ensure,Result};
use map_tile_render_gpu::{sdk::{Backend,MvtLayerSpec,MvtVectorScene,TegolaCacheTile,VectorScene,Style,Tile},mvt_decode::{ancestor_tile,MvtSourceTile,ProjectMvtLayerSpec,MvtGeometryKind,validate_project_bytes}};
use std::{collections::BTreeMap,path::PathBuf};
use sha2::{Digest,Sha256};
fn hex(bytes:&[u8])->String{Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect()}
#[test]
fn actual_tegola_cache_native_oracle()->Result<()>{
    let Ok(root)=std::env::var("RUSTMAP_TEGOLA_CACHE_ROOT") else{return Ok(());};
    let root=PathBuf::from(root);
    let anchor=Tile::new(14,5000,5000)?;
    let targets=[Tile::new(18,80008,80008)?,Tile::new(22,1280130,1280130)?,Tile::new(22,1280148,1280128)?];
    let map="rms_native_fixture";
    let first=TegolaCacheTile::read(&root,map,targets[0],14)?.expect("generated anchor");
    ensure!(first.anchor==anchor&&first.bytes.starts_with(&[0x1f,0x8b]),"actual Tegola gzip cache expected");
    let source=first.decode()?;
    let fields=BTreeMap::from([("kind".into(),"String".into()),("rank".into(),"Number".into()),("name".into(),"String".into()),("open".into(),"Boolean".into())]);
    let oracle:serde_json::Value=serde_json::from_slice(&std::fs::read(root.join("oracle.json"))?)?;
    let project_specs=[("l_7061726b",MvtGeometryKind::Polygon),("l_6c696e65",MvtGeometryKind::Line),("l_706f69",MvtGeometryKind::Point)].into_iter().map(|(name,geometry_kind)|ProjectMvtLayerSpec{layer:MvtLayerSpec{name:name.into(),fields:fields.clone(),filter:None},geometry_kind}).collect::<Vec<_>>();
    let validated=validate_project_bytes(anchor,&first.bytes,&project_specs)?;
    ensure!(validated.layers().len()==3&&validated.decoded_budget_bytes()>0,"complete raw project validation failed");
    let mut incomplete=project_specs.clone();incomplete[0].layer.fields.remove("name");
    ensure!(validate_project_bytes(anchor,&first.bytes,&incomplete).is_err(),"raw project exposed an unselected attribute");
    let mut wrong_type=project_specs.clone();wrong_type[0].geometry_kind=MvtGeometryKind::Point;
    ensure!(validate_project_bytes(anchor,&first.bytes,&wrong_type).is_err(),"wrong manifest geometry kind accepted");
    let mut wrong_pred=project_specs.clone();wrong_pred[0].layer.filter=Some(serde_json::from_value(serde_json::json!({"op":"eq","column":"rank","value":999}))?);
    ensure!(validate_project_bytes(anchor,&first.bytes,&wrong_pred).is_err(),"raw project contained a row outside declared data predicate");
    use std::io::Read;use geozero::mvt::{Message,Tile as PbfTile,tile};
    let mut plain=Vec::new();flate2::read::GzDecoder::new(first.bytes.as_slice()).read_to_end(&mut plain)?;
    let mut bad=plain.clone();bad.extend([8,1]);
    ensure!(validate_project_bytes(anchor,&bad,&project_specs).is_err(),"unknown raw protobuf tile field accepted");
    let mut bad=PbfTile::decode(plain.as_slice())?;bad.layers[0].features[0].id=Some(100);
    ensure!(validate_project_bytes(anchor,&bad.encode_to_vec(),&project_specs).is_err(),"unexpected raw feature ID accepted");
    let mut bad=PbfTile::decode(plain.as_slice())?;bad.layers[0].values.push(tile::Value{string_value:Some("hidden-unreferenced".into()),..Default::default()});
    ensure!(validate_project_bytes(anchor,&bad.encode_to_vec(),&project_specs).is_err(),"unused raw value could expose data");
    let mut witnesses=Vec::new();let mut visible=0usize;
    for (name,kind) in [("l_7061726b","park"),("l_6c696e65","line"),("l_706f69","poi")] {
        let filter=serde_json::from_value(serde_json::json!({"op":"eq","column":"kind","value":kind}))?;
        let spec=MvtLayerSpec{name:name.into(),fields:fields.clone(),filter:Some(filter)};
        let decoded=source.decode_layer(&spec)?;
        let geojson::GeoJson::FeatureCollection(collection)=&decoded else{panic!("collection expected")};
        ensure!(collection.features.len()==1,"selected layer must contain one authorized feature");
        let p=collection.features[0].properties.as_ref().unwrap();
        ensure!(p.get("kind").and_then(|v|v.as_str())==Some(kind)&&p.get("rank").and_then(|v|v.as_i64())==Some(7)&&p.get("open").and_then(|v|v.as_bool())==Some(true)&&p.get("name").is_some()&&!p.contains_key("secret"),"typed selected attributes differ");
        let native=MvtVectorScene::from_tile(&source,&spec)?;
        let independent=VectorScene::new(serde_json::from_value(oracle[name].clone())?)?;
        let mut style=Style::default();style.generalize=false;
        style.fill=[0.1,0.6,0.3,1.];style.stroke=[0.2,0.3,0.9,1.];style.point=[0.9,0.4,0.1,1.];style.width=2.;style.radius=5.;
        style.feature_filter=Some(serde_json::from_value(serde_json::json!({"mode":"all","conditions":[{"input":{"kind":"field","field":"open"},"op":"eq","value":true}]}))?);
        if kind=="line"{style.dash=Some([4.,3.]);}
        if kind=="poi"{style.label=Some(serde_json::from_value(serde_json::json!({"field":"name","min_zoom":0,"max_zoom":22,"size":12}))?);}
        for target in targets{
            let same=TegolaCacheTile::read(&root,map,target,14)?.expect("same ancestor cache file");
            ensure!(same.anchor==anchor&&same.bytes==first.bytes,"higher zoom used different MVT cache bytes");
            let rendered=native.render_rgba(target,&style,Backend::Cpu)?;
            let expected=independent.render_rgba(target,&style,Backend::Cpu)?;
            ensure!(rendered==expected,"native PNG geometry/paint differs from independent encoded oracle: {kind} {target:?}");
            visible+=rendered.chunks_exact(4).filter(|p|p[3]>0).count();
            witnesses.push((kind,target.z,target.x,target.y,hex(&native.render_png(target,&style,Backend::Cpu)?)));
        }
        let mut hidden=style.clone();hidden.label=Some(serde_json::from_value(serde_json::json!({"field":"secret"}))?);
        ensure!(native.render_png(targets[0],&hidden,Backend::Cpu).is_err(),"unselected label attribute accepted");
        ensure!(native.render_png(Tile::new(18,80020,80020)?,&style,Backend::Cpu).is_err(),"wrong ancestor accepted");
    }
    ensure!(visible>10000,"actual fixture should paint nonempty native outputs");
    ensure!(ancestor_tile(targets[2],14)?==anchor,"ancestor transform");
    let absent=TegolaCacheTile::read(&root,map,Tile::new(14,6001,6001)?,14)?;
    ensure!(absent.is_none(),"missing cache key confused with empty");
    let empty=TegolaCacheTile::read(&root,map,Tile::new(14,6000,6000)?,14)?.expect("generated empty ancestor");
    let empty=empty.decode()?;
    let spec=MvtLayerSpec{name:"l_7061726b".into(),fields,filter:None};
    let geojson::GeoJson::FeatureCollection(c)=empty.decode_layer(&spec)? else{panic!("collection")};
    ensure!(c.features.is_empty(),"valid Tegola empty tile is not empty");
    ensure!(TegolaCacheTile::read(&root,"../unsafe",targets[0],14).is_err(),"unsafe map key accepted");
    ensure!(MvtSourceTile::from_bytes(anchor,&[0x1f,0x8b,0]).is_err(),"invalid gzip accepted");
    println!("TEGOLA_NATIVE_CACHE_PASS bytes={} sha256={} painted_pixels={} outputs={}",first.bytes.len(),hex(&first.bytes),visible,serde_json::to_string(&witnesses)?);
    Ok(())
}
