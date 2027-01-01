//! Saved per-layer 3D paint. Geometry ingestion is shared with the GIS reader,
//! but rendering is entirely separate from the 2D stage.
use serde::{Deserialize,Serialize};
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum Role { #[default] Auto, Ground, Building, Tree, Omit }
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(default,deny_unknown_fields)]
pub struct SceneStyle {
    pub role: Role,
    /// Original source geometry for an optical scene; ignore cartographic
    /// zoom/range and small-object generalization only in the 3D renderer.
    /// Explicit layer visibility, filters, source authority and work limits remain.
    #[serde(skip_serializing_if="std::ops::Not::not")]
    pub source_detail: bool,
    pub height_field: String,
    pub levels_field: String,
    pub level_height_m: f64,
    /// A fixed, explicitly authored height; otherwise attribute or fallback.
    pub fixed_height_m: Option<f64>,
    /// Estimated, never reported as a measured/natively supplied height.
    pub fallback_height_m: f64,
    pub color: Option<[u8;3]>,
    /// Saved procedural GPU PBR surface; CPU reference ignores it.
    #[serde(skip_serializing_if="Option::is_none")]
    pub material: Option<super::oblique_pbr::PbrMaterial>,
    /// Authored illustrative asset placement; absent leaves existing geometry unchanged.
    #[serde(skip_serializing_if="Option::is_none")]
    pub assets: Option<super::scene_assets::AssetPlacement>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub building_appearance: Option<super::building_appearance::BuildingAppearance>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub road_appearance: Option<super::oblique_road::RoadAppearance>,
}
impl Default for SceneStyle { fn default()->Self { Self{role:Role::Auto,source_detail:false,height_field:"height".into(),levels_field:"building:levels".into(),level_height_m:3.2,fixed_height_m:None,fallback_height_m:10.,color:None,material:None,assets:None,building_appearance:None,road_appearance:None} } }
impl SceneStyle {
 pub fn validate(&self)->anyhow::Result<()> {
  let field=|s:&str|!s.is_empty()&&s.len()<=128&&s.chars().all(|c|c.is_alphanumeric()||matches!(c,'_'|':'|'.'|'-'));
  anyhow::ensure!(field(&self.height_field)&&field(&self.levels_field),"invalid 3D height field");
  let height=|n:f64|n.is_finite()&&(0.5..=super::oblique_raster::MAX_HEIGHT_M).contains(&n);
  anyhow::ensure!(height(self.fallback_height_m)&&self.fixed_height_m.is_none_or(height)&&self.level_height_m.is_finite()&&(1.0..=8.0).contains(&self.level_height_m),"invalid bounded 3D height");
  if let Some(material)=self.material {material.validate()?;anyhow::ensure!(material.displacement_m==0.,"saved 3D tile sources are not yet tessellated DEM surfaces; vertex displacement is available through the native mesh API only");}
  if let Some(assets)=&self.assets{assets.validate()?;}
  if let Some(appearance)=self.building_appearance{appearance.validate()?;}
  if let Some(road)=&self.road_appearance{road.validate()?;}
  Ok(())
 }
}
#[derive(Default,Debug,Serialize)]
pub struct SceneStats { pub supplied_height:usize, pub inferred_levels:usize,pub estimated_height:usize,pub height_capped:usize,pub buildings:usize,pub trees:usize,pub surfaces:usize,pub roads:usize,pub road_width_tagged:usize,pub road_width_lanes:usize,pub road_width_estimated:usize,pub road_width_authored:usize,pub road_marking_segments:usize,pub terrain_skipped:usize,pub asset_instances:usize,pub illustrative_vehicles:usize,pub illustrative_vehicle_limited_layers:usize,pub streetlight_models:usize,pub canopy_aggregated:usize,pub canopy_plain_fallback:usize,pub forest_model_limited_layers:usize,pub visibility_culled_features:usize,pub visibility_culled_assets:usize,pub shadow_only_buildings:usize,pub building_parts:usize,pub building_raised_parts:usize,pub compound_parents_suppressed:usize,pub invalid_building_dimensions:usize }

#[cfg(test)]
mod tests {
 use super::*;
 use crate::{geometry::{Scene,Style},tile::Tile,engine::oblique_raster::Mesh};
 #[test]
 fn source_height_provenance_and_saved_style_roundtrip(){
  let polygon=|x:f64|serde_json::json!({"type":"Polygon","coordinates":[[[x,0.001],[x+0.0002,0.001],[x+0.0002,0.0012],[x,0.0012],[x,0.001]]]});
  let raw=serde_json::json!({"type":"FeatureCollection","features":[
   {"type":"Feature","properties":{"building":"yes","height":"15 m"},"geometry":polygon(0.001)},
   {"type":"Feature","properties":{"building":"yes","tags":{"building:levels":"3"}},"geometry":polygon(0.002)},
   {"type":"Feature","properties":{"building":"yes"},"geometry":polygon(0.003)}]});
  let scene=Scene::new(serde_json::from_value(raw).unwrap()).unwrap();let mut mesh=Mesh::default();let mut stats=SceneStats::default();
  let style=Style{generalize:false,scene3d:Some(SceneStyle{role:Role::Building,..Default::default()}),..Default::default()};
  let style:Style=serde_json::from_value(serde_json::to_value(&style).unwrap()).unwrap();style.validate().unwrap();
  scene.append_oblique_mesh(Tile::new(16,1<<15,(1<<15)-1).unwrap(),64.,&style,false,99.,1,&mut mesh,&mut stats).unwrap();
  assert_eq!(stats.buildings,3);assert_eq!(stats.supplied_height,1);assert_eq!(stats.inferred_levels,1);assert_eq!(stats.estimated_height,1);assert!(mesh.triangles().iter().any(|t|t.vertices.iter().any(|p|(p[2]-15.).abs()<0.001)));
  assert!(serde_json::to_value(Style::default()).unwrap().get("scene3d").is_none());
  let bad=SceneStyle{fixed_height_m:Some(301.),..Default::default()};assert!(bad.validate().is_err());
 }
 #[test]fn source_detail_retains_original_objects_across_map_zoom_ranges(){
  use crate::engine::scene_assets::{AssetPlacement,Placement,Asset};
  let polygon=serde_json::json!({"type":"Polygon","coordinates":[[[0.0001,0.0001],[0.0002,0.0001],[0.0002,0.0002],[0.0001,0.0002],[0.0001,0.0001]]]});
  let feature=|category:&str,geometry:serde_json::Value|serde_json::json!({"type":"Feature","properties":{"category":category,"height":"8"},"geometry":geometry});
  let input=|feat|Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":[feat]})).unwrap()).unwrap();
  let buildings=input(feature("building",polygon));
  let trees=input(feature("tree",serde_json::json!({"type":"Point","coordinates":[0.00015,0.00015]})));
  let paths=input(feature("footway",serde_json::json!({"type":"LineString","coordinates":[[0.0001,0.0001],[0.0002,0.0002]]})));
  let base:Style=serde_json::from_value(serde_json::json!({"width":1.,"fill":[0.6,0.5,0.4,1.],"stroke":[0.5,0.4,0.3,1.],"generalize":true,"feature_zoom":{"field":"category","default_range":[21,22],"categories":{}}})).unwrap();
  let building=SceneStyle{role:Role::Building,source_detail:true,..Default::default()};
  let tree=SceneStyle{role:Role::Tree,source_detail:true,assets:Some(AssetPlacement{asset:Asset::Oak,placement:Placement::Points,min_zoom:17,detail_zoom:18,..Default::default()}),..Default::default()};
  let ground=SceneStyle{role:Role::Ground,source_detail:true,..Default::default()};
  for z in 5..=20{
   let tile=Tile::new(z,1<< (z-1),(1<<(z-1))-1).unwrap();
   let mut mesh=Mesh::default();let mut stats=SceneStats::default();
   for (scene,opts) in [(&buildings,&building),(&trees,&tree),(&paths,&ground)] {
    scene.append_oblique_mesh(tile,32.,&Style{scene3d:Some(opts.clone()),..base.clone()},false,10.,1,&mut mesh,&mut stats).unwrap();
   }
   assert_eq!(stats.buildings,1,"z{z}");assert_eq!(stats.roads,1,"z{z}");assert_eq!(stats.trees+stats.asset_instances,1,"z{z}");assert!(!mesh.triangles().is_empty());
   let mut old_mesh=Mesh::default();let mut old_stats=SceneStats::default();
   buildings.append_oblique_mesh(tile,32.,&Style{scene3d:Some(SceneStyle{source_detail:false,..building.clone()}),..base.clone()},false,10.,1,&mut old_mesh,&mut old_stats).unwrap();
   assert_eq!(old_stats.buildings,0,"manual map range must remain z{z}");
  }
  assert!(serde_json::to_value(SceneStyle::default()).unwrap().get("source_detail").is_none());
  assert!(serde_json::from_value::<SceneStyle>(serde_json::to_value(building).unwrap()).unwrap().source_detail);
 }
 #[test]fn full_source_implicit_highway_width_is_physical_and_preserves_nonroad_style(){
   let scene=|properties|Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":[{
      "type":"Feature","properties":properties,
      "geometry":{"type":"LineString","coordinates":[[0.0001,0.0003],[0.001,0.0003]]}
   }]})).unwrap()).unwrap();
   let source=scene(serde_json::json!({"highway":"footway","width":"2.2"}));
   let railroad=scene(serde_json::json!({"railway":"rail","category":"railway"}));
   let style=Style{generalize:false,stroke:[0.3,0.3,0.3,1.],width:1.,scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,..Default::default()}),..Default::default()};
   for z in [10,17,20]{
      let tile=Tile::new(z,1<<(z-1),(1<<(z-1))-1).unwrap();
      let mut a=Mesh::default();let mut stats=SceneStats::default();
      source.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut a,&mut stats).unwrap();
      assert_eq!(stats.roads,1);assert_eq!(stats.road_width_tagged,1);
      let min=a.triangles().iter().flat_map(|t|t.vertices).map(|p|p[1]).fold(f64::INFINITY,f64::min);
      let max=a.triangles().iter().flat_map(|t|t.vertices).map(|p|p[1]).fold(f64::NEG_INFINITY,f64::max);
      assert!((max-min-2.2).abs()<0.0001,"width depends on z{z}");
      let mut explicit=style.clone();explicit.scene3d.as_mut().unwrap().road_appearance=Some(crate::engine::oblique_road::RoadAppearance::default());
      let mut b=Mesh::default();source.append_oblique_mesh(tile,32.,&explicit,false,10.,1,&mut b,&mut SceneStats::default()).unwrap();
      assert_eq!(a.triangles().iter().map(|t|t.vertices).collect::<Vec<_>>(),b.triangles().iter().map(|t|t.vertices).collect::<Vec<_>>());
      assert_eq!(crate::cpu_raster::cpu(&source.vertices(tile,&style).unwrap()),crate::cpu_raster::cpu(&source.vertices(tile,&explicit).unwrap()));
      let mut r=Mesh::default();let mut rs=SceneStats::default();
      railroad.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut r,&mut rs).unwrap();
      assert_eq!(rs.roads,1);assert_eq!(rs.road_width_tagged+rs.road_width_estimated+rs.road_width_lanes,0);
   }
 }
 #[test]fn roads_generate_only_opt_in_illustrative_models_and_leave_2d_pixels_unchanged(){
   use crate::engine::oblique_road::{RoadAppearance,vehicle_order};
   let road=Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":[{
      "type":"Feature","properties":{"highway":"residential","width":"8","lanes":"2"},
      "geometry":{"type":"LineString","coordinates":[[-0.002,0.0003],[0.002,0.0003]]}
   }]})).unwrap()).unwrap();
   let tile=Tile::new(19,1<<18,(1<<18)-1).unwrap();
   let plain=Style{generalize:false,stroke:[0.3,0.3,0.3,1.],width:3.,scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,road_appearance:Some(RoadAppearance::default()),..Default::default()}),..Default::default()};
   let mut with=plain.clone();
   with.scene3d.as_mut().unwrap().road_appearance.as_mut().unwrap().illustrative_vehicles_per_km=Some(30.);
   let mut ground=Mesh::default();let mut mesh=Mesh::default();let mut a=SceneStats::default();let mut b=SceneStats::default();
   road.append_oblique_mesh(tile,32.,&plain,false,10.,1,&mut ground,&mut a).unwrap();
   road.append_oblique_mesh(tile,32.,&with,false,10.,1,&mut mesh,&mut b).unwrap();
   assert_eq!(a.roads,b.roads);assert_eq!(a.illustrative_vehicles,0);assert!(b.illustrative_vehicles>0);
   assert!(mesh.triangles().iter().any(|f|f.order==vehicle_order(1)&&f.vertices.iter().any(|v|v[2]>0.)));
   assert_eq!(crate::cpu_raster::cpu(&road.vertices(tile,&plain).unwrap()),crate::cpu_raster::cpu(&road.vertices(tile,&with).unwrap()),"ordinary 2D pixels unchanged");
   let lamp=Scene::new(serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":[{
      "type":"Feature","properties":{"category":"street_lamp"},"geometry":{"type":"Point","coordinates":[0.0001,0.0001]}
   }]})).unwrap()).unwrap();
   use crate::engine::scene_assets::{Asset,AssetPlacement,Placement};
   let style=Style{generalize:false,fill:[0.;4],stroke:[0.;4],point:[0.;4],width:0.,radius:0.,scene3d:Some(SceneStyle{assets:Some(AssetPlacement{asset:Asset::Streetlight,placement:Placement::Points,min_zoom:17,detail_zoom:18,height_m:6.,..Default::default()}),..Default::default()}),..Default::default()};
   let mut lamps=Mesh::default();let mut stats=SceneStats::default();
   lamp.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut lamps,&mut stats).unwrap();
   assert_eq!(stats.streetlight_models,1);assert!(!lamps.triangles().is_empty());
 }
 #[test]fn complete_optical_source_accepts_more_than_old_twenty_thousand_parts(){
  use geojson::{Feature,FeatureCollection,Geometry,GeoJson,Value};
  let feature=Feature{bbox:None,geometry:Some(Geometry::new(Value::Polygon(vec![vec![vec![0.0001,0.0001],vec![0.0002,0.0001],vec![0.0001,0.0002],vec![0.0001,0.0001]]]))),id:None,properties:None,foreign_members:None};
  let scene=Scene::new(GeoJson::FeatureCollection(FeatureCollection{bbox:None,features:vec![feature;20_001],foreign_members:None})).unwrap();
  let tile=Tile::new(13,1<<12,(1<<12)-1).unwrap();
  let style=Style{fill:[0.3,0.5,0.2,1.],scene3d:Some(SceneStyle{role:Role::Ground,source_detail:true,..Default::default()}),..Default::default()};
  let mut stats=SceneStats::default();let mut mesh=Mesh::default();
  scene.append_oblique_mesh(tile,32.,&style,false,10.,1,&mut mesh,&mut stats).unwrap();
  assert_eq!(stats.surfaces,20_001);assert_eq!(mesh.triangles().len(),20_001);
  let mut manual=style;manual.scene3d.as_mut().unwrap().source_detail=false;
  assert!(scene.append_oblique_mesh(tile,32.,&manual,false,10.,1,&mut Mesh::default(),&mut SceneStats::default()).unwrap_err().to_string().contains("source part budget"));
 }
 #[test]fn s3db_parts_ground_coverage_and_real_raised_volume(){
   use crate::engine::oblique_raster::Mesh;
   let polygon=|x:f64,y:f64,w:f64,h:f64|serde_json::json!({"type":"Polygon","coordinates":[[[x,y],[x+w,y],[x+w,y+h],[x,y+h],[x,y]]]});
   let raw=serde_json::json!({"type":"FeatureCollection","features":[
      {"type":"Feature","properties":{"building":"yes","height":"12"},"geometry":polygon(0.001,0.001,0.002,0.001)},
      {"type":"Feature","properties":{"building:part":"yes","height":"15"},"geometry":polygon(0.001,0.001,0.001,0.001)},
      {"type":"Feature","properties":{"building:part":"yes","height":"18"},"geometry":polygon(0.002,0.001,0.001,0.001)},
      {"type":"Feature","properties":{"building:part":"yes","min_height":"10","height":"13"},"geometry":polygon(0.004,0.001,0.001,0.001)}
   ]});
   let scene=Scene::new(serde_json::from_value(raw).unwrap()).unwrap();let mut mesh=Mesh::default();let mut stats=SceneStats::default();
   let style=Style{generalize:false,scene3d:Some(SceneStyle{role:Role::Auto,..Default::default()}),..Default::default()};
   scene.append_oblique_mesh(Tile::new(16,1<<15,(1<<15)-1).unwrap(),64.,&style,false,99.,1,&mut mesh,&mut stats).unwrap();
   assert_eq!(stats.compound_parents_suppressed,1);assert_eq!(stats.building_parts,3);assert_eq!(stats.building_raised_parts,1);
   let raised:Vec<_>=mesh.triangles().iter().filter(|t|!t.shadow&&t.vertices.iter().all(|p|p[0]>400.)).flat_map(|t|t.vertices).collect();
   assert!(!raised.is_empty()&&raised.iter().all(|p|p[2]>=9.999&&p[2]<=13.001));
 }

}
