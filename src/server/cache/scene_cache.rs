//! Per-request native scene payload. Tegola owns the only generated vector cache.
use geojson::GeoJson;
use map_tile_render_gpu::{geometry::Scene,sources};
use std::sync::Arc;
pub(super) struct FetchedVector{json:Option<GeoJson>,reservation:Option<Arc<sources::LargeTileBudget>>,shared_scene:Option<Arc<Scene>>,shared_json:Option<Arc<GeoJson>>}
impl FetchedVector{
 pub(super) fn plain(json:GeoJson)->Self{Self{json:Some(json),reservation:None,shared_scene:None,shared_json:None}}
 pub(super) fn reserved(json:GeoJson,reservation:Arc<sources::LargeTileBudget>)->Self{Self{json:Some(json),reservation:Some(reservation),shared_scene:None,shared_json:None}}
 pub(super) fn prepared(scene:Arc<Scene>,json:Arc<GeoJson>)->Self{Self{json:None,reservation:None,shared_scene:Some(scene),shared_json:Some(json)}}
 pub(super) fn into_json(self)->anyhow::Result<GeoJson>{anyhow::ensure!(self.reservation.is_none(),"large render payload requires native scene");if let Some(j)=self.shared_json{return Ok((*j).clone());}self.json.ok_or_else(||anyhow::anyhow!("missing native vector payload"))}
 pub(super) fn prepare(mut self)->anyhow::Result<(Arc<Scene>,&'static str)>{if let Some(scene)=self.shared_scene.take(){return Ok((scene,"tegola_parent_scene"));}let reservation=self.reservation.take();Ok((Arc::new(Scene::new_reserved(self.into_json()?,reservation)?),"direct_uncached"))}
}
