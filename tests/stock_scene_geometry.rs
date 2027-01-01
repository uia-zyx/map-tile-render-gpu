//! 3D source/coverage oracle, deliberately independent of raster pixel size.
//! CI uses small synthetic diagnostics. An authorized local OSM extraction
//! may be tested with RUSTMAP_SCENE_COVERAGE_FIXTURE (no source downloads here).
use anyhow::Result;
use map_tile_render_gpu::{geometry::{Scene,Style},tile::Tile,engine::{oblique_raster::Mesh,oblique_scene::SceneStats}};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};

fn at(z:u8,lon:f64,lat:f64)->Result<Tile>{
 let n=(1u64<<z) as f64;
 Ok(Tile::new(z,((lon+180.)/360.*n).floor()as u32,((1.-lat.to_radians().tan().asinh()/std::f64::consts::PI)*0.5*n).floor()as u32)?)
}
fn sample(id:&str,lon:f64,lat:f64)->Value{
 let poly=|d:f64|json!({"type":"Polygon","coordinates":[[[lon-d,lat-d],[lon+d,lat-d],[lon+d,lat+d],[lon-d,lat+d],[lon-d,lat-d]]]});
 let line=||json!({"type":"LineString","coordinates":[[lon-0.00015,lat-0.0001],[lon+0.00015,lat+0.0001]]});
 let point=||json!({"type":"Point","coordinates":[lon,lat]});
 let (geometry,properties)=match id{
  "major-roads"=>(line(),json!({"highway":"primary","width":"8"})),
  "minor-roads"=>(line(),json!({"highway":"residential","width":"4"})),
  "paths"=>(line(),json!({"highway":"footway"})),
  "buildings"=>(poly(0.00004),json!({"building":"yes","height":"15"})),
  "forest"=>(poly(0.00015),json!({"natural":"wood"})),
  "water"=>(poly(0.00012),json!({"natural":"water"})),
  "trees"=>(point(),json!({"natural":"tree","height":"7"})),
  "lamps"=>(point(),json!({"highway":"street_lamp"})),
  _=>unreachable!(),
 };
 json!({"type":"FeatureCollection","features":[{"type":"Feature","geometry":geometry,"properties":properties}]})
}
fn paint(base:&Style,profile:&Value,id:&str)->Style{
 let mut style=base.clone();
 // The example Python provisioner is independently tested to change only
 // these RGB components and retain all source aliases and alpha values.
 if let Some(hex)=profile["colors"][id].as_str(){
  let rgb=[1,3,5].map(|i|u8::from_str_radix(&hex[i..i+2],16).unwrap());
  for c in [&mut style.fill,&mut style.stroke,&mut style.point]{for i in 0..3{c[i]=f32::from(rgb[i])/255.;}}
  style.scene3d.as_mut().unwrap().color=Some(rgb);
 }
 style
}
fn geometry(mesh:&Mesh)->String{
 let mut h=Sha256::new();for (i,t) in mesh.triangles().iter().enumerate(){
  for v in t.vertices.iter().flatten(){h.update(v.to_bits().to_le_bytes());}
  h.update(t.order.to_le_bytes());h.update([t.shadow as u8,t.lit as u8,mesh.is_roof(i) as u8]);
  if let Some(uv)=mesh.foliage_uv(i){h.update([1]);for f in uv.iter().flatten(){h.update(f.to_bits().to_le_bytes());}}else{h.update([0]);}
 }h.finalize().iter().map(|b|format!("{b:02x}")).collect()
}
fn coverage(real:Option<&std::path::Path>)->Result<()> {
 let template:Value=serde_json::from_str(include_str!("../examples/scene3d/style.json"))?;
 let catalog:Value=serde_json::from_str(include_str!("../examples/scene3d/scene_styles.json"))?;
 let profiles=catalog["profiles"].as_array().unwrap();assert_eq!(profiles.len(),16);
 let ids=["water","forest","major-roads","minor-roads","paths","buildings","trees","lamps"];
 let (lon,lat)=if real.is_some(){(7.4293,43.738)}else{(0.0005,0.0005)};
 let mut layers=Vec::new();for id in ids{
  let layer=template["layers"].as_array().unwrap().iter().find(|l|l["id"]==id).unwrap();
  let base:Style=serde_json::from_value(layer["style"].clone())?;assert!(base.scene3d.as_ref().unwrap().source_detail,"{id}");
  let raw=if let Some(dir)=real{serde_json::from_slice(&std::fs::read(dir.join(format!("{id}.geojson")))?)?}else{sample(id,lon,lat)};
  layers.push((id,base,Scene::new(serde_json::from_value(raw)?)?));
 }
 // Measured positions/geometry stay fixed. Only output projection/detail
 // changes with zoom; this is not a claim that subpixel roads are resolved.
 for z in [10,13,17]{
  let tile=at(z,lon,lat)?;let mut expected=None;
  for profile in profiles{
   let mut per=Vec::new();for (rank,(id,base,scene)) in layers.iter().enumerate(){
    let mut mesh=Mesh::default();let mut stats=SceneStats::default();let style=paint(base,profile,id);
    scene.append_oblique_mesh(tile,32.,&style,false,10.,rank as u32+1,&mut mesh,&mut stats)?;
    if real.is_none(){ match *id{
      "major-roads"|"minor-roads"|"paths"=>assert_eq!(stats.roads,1,"{id} z{z}"),
      "buildings"=>assert_eq!(stats.buildings,1,"z{z}"),
      "forest"=>assert_eq!(stats.surfaces,1,"z{z}"),
      "trees"=>assert_eq!(stats.trees+stats.asset_instances,1,"z{z}"),
      "lamps"=>assert_eq!(stats.asset_instances,if z>=15{1}else{0},"lamp asset LOD z{z}"),
      _=>(),
    }}else if matches!(*id,"major-roads"|"minor-roads"|"paths"){assert!(stats.roads>0,"{id} z{z}");}
    per.push((id.to_string(),mesh.triangles().len(),geometry(&mesh),serde_json::to_value(&stats)?));
   }
   if let Some(old)=&expected{assert_eq!(old,&per,"geometry varies across palette {} z{z}",profile["id"])}else{
    eprintln!("stock geometry audit z{z}: {}",serde_json::to_string(&per)?);expected=Some(per);
   }
  }
 }
 Ok(())
}
#[test]
fn canonical_stock_geometry_same_across_all_sixteen_palettes_at_z10_13_17()->Result<()>{coverage(None)}
#[test]
fn optional_local_real_osm_geometry_audit()->Result<()>{
 if let Some(dir)=std::env::var_os("RUSTMAP_SCENE_COVERAGE_FIXTURE"){coverage(Some(std::path::Path::new(&dir)))}else{Ok(())}
}
