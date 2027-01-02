//! Independent experimental XYZ PNG scene endpoint. Saved source authority,
//! cache lineage and admission are reused; the actual painter never calls the
//! legacy 2D renderer. A project can switch modes without changing its map.
use super::*;
use map_tile_render_gpu::engine::{oblique_raster as r,oblique_scene::{Role,SceneStats},oblique_pbr::{GpuPbrRenderer,MaterialKind,MaterialPalette,PbrMaterial}};
use std::time::{Duration,Instant};
use map_tile_render_gpu::engine::oblique_sensor::{self,Sensor};
use map_tile_render_gpu::engine::oblique_lighting::{self,LightingOptions};
use map_tile_render_gpu::engine::oblique_weather::{self,WeatherOptions,CloudType};
use map_tile_render_gpu::engine::oblique_displacement::{self,ReliefReport};
#[derive(Deserialize)]
#[serde(default,deny_unknown_fields)]
pub(super) struct Params { water_style:Option<String>,water_roughness:Option<u16>,water_waves:Option<u16>,water_shelf_m:Option<u16>,water_shallow_mix:Option<u16>,renderer:String,blender_device:Option<String>,blender_samples:Option<u16>,blender_denoise:bool,blender_advanced:Option<String>,blender_light:String,sun_azimuth:Option<u16>,sun_elevation:Option<u8>,sun_strength:u16,artificial_light:u16,sky_model:String,sky_strength:u16,sky_air:u16,sky_dust:u16,ray_relief:u16,geometry_relief_cm:u8,tilt:u8,azimuth:u16,lighting:String,fallback_height:u16,layers:Option<String>,dem:Option<String>,mesh_revision:Option<String>,sensor:String,gsd_cm:u16,blur:u8,haze:u8,noise:u8,noise_kind:u8,imagery:Option<String>,imagery_opacity:u8,imagery_blend:String,imagery_roofs:bool,quality:String,light_quality:u8,ambient:u8,ao:u8,shadow:u8,shadow_softness:u8,motion:u8,motion_angle:u16,weather:String,cloud_type:String,weather_intensity:u8,fog_height_m:u16,fog_visibility_m:u16,weather_anisotropy:u8,season:String,weather_seed:u32,gsd_latitude:Option<f64>,contrast:u16,exposure:i16,saturation:u16,gamma:u16,shadows:i16,highlights:i16,viewport_bbox:Option<String>,viewport_width:Option<u32>,viewport_height:Option<u32> }
impl Default for Params{fn default()->Self {Self{water_style:None,water_roughness:None,water_waves:None,water_shelf_m:None,water_shallow_mix:None,renderer:"auto".into(),blender_device:None,blender_samples:None,blender_denoise:false,blender_advanced:None,blender_light:"preset".into(),sun_azimuth:None,sun_elevation:None,sun_strength:100,artificial_light:100,sky_model:"uniform".into(),sky_strength:100,sky_air:100,sky_dust:100,ray_relief:100,geometry_relief_cm:0,tilt:45,azimuth:135,lighting:"day".into(),fallback_height:10,layers:None,dem:None,mesh_revision:None,sensor:"none".into(),gsd_cm:100,blur:2,haze:8,noise:3,noise_kind:1,imagery:None,imagery_opacity:100,imagery_blend:"normal".into(),imagery_roofs:false,quality:"auto".into(),light_quality:0,ambient:50,ao:60,shadow:70,shadow_softness:2,motion:0,motion_angle:0,weather:"clear".into(),cloud_type:"auto".into(),weather_intensity:50,fog_height_m:100,fog_visibility_m:160,weather_anisotropy:35,season:"summer".into(),weather_seed:1,gsd_latitude:None,contrast:100,exposure:0,saturation:100,gamma:100,shadows:0,highlights:0,viewport_bbox:None,viewport_width:None,viewport_height:None}}}
/// Global, request-local optical water styles for Blender only. Fixed-point
/// parameters avoid NaN/float ambiguity, and never edit saved layer styles.
pub(super) const WATER_STYLES:[&str;7]=["source","calm","breeze","wind","coastal","offshore","custom"];
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct WaterOverride{style:&'static str, roughness:u16,waves:u16,shelf_m:u16,shallow_mix:u16}
impl WaterOverride{
 fn apply(self,mut material:PbrMaterial)->PbrMaterial{
  if material.kind==MaterialKind::Water{
   material.roughness=f32::from(self.roughness)/100.;
   material.normal_strength=f32::from(self.waves)/100.;
   material.water_shelf_m=Some(f32::from(self.shelf_m));
   material.water_shallow_mix=Some(f32::from(self.shallow_mix)/100.);
  }
  material
 }
}
impl Params{
 fn has_water_settings(&self)->bool{self.water_style.is_some()||self.water_roughness.is_some()||self.water_waves.is_some()||self.water_shelf_m.is_some()||self.water_shallow_mix.is_some()}
 fn water_override(&self)->ApiResult<Option<WaterOverride>>{
  let manual=[self.water_roughness,self.water_waves,self.water_shelf_m,self.water_shallow_mix];
  let style=self.water_style.as_deref().unwrap_or("source");
  let (style,roughness,waves,shelf_m,shallow_mix)=match style{
   "source" if manual.iter().all(Option::is_none)=>return Ok(None),
   "calm" if manual.iter().all(Option::is_none)=>("calm",8,0,520,100),
   "breeze" if manual.iter().all(Option::is_none)=>("breeze",12,32,520,100),
   "wind" if manual.iter().all(Option::is_none)=>("wind",23,100,520,90),
   "coastal" if manual.iter().all(Option::is_none)=>("coastal",18,42,1200,100),
   "offshore" if manual.iter().all(Option::is_none)=>("offshore",22,70,0,0),
   "custom"=>match manual{
    [Some(r),Some(w),Some(s),Some(m)] if r<=100&&w<=400&&s<=2000&&m<=100=>("custom",r,w,s,m),
    _=>return Err(bad("Custom water requires roughness 0..100, waves 0..400, optical shelf 0..2000m and shallow mix 0..100")),
   },
   _=>return Err(bad("Invalid water style; manual fields are allowed only with water_style=custom")),
  };
  Ok(Some(WaterOverride{style,roughness,waves,shelf_m,shallow_mix}))
 }
}
static COLD:std::sync::OnceLock<tokio::sync::Mutex<()>>=std::sync::OnceLock::new();
const VERSION:u8=19;
#[derive(Clone)]
enum Backend{Cpu,RayCpu,Gpu{device:Arc<std::sync::Mutex<GpuPbrRenderer>>,identity:wgpu::AdapterInfo}}
impl Backend{
 fn label(&self)->&'static str{match self{
  Self::Cpu=>"cpu-reference",Self::RayCpu=>"cpu-bvh-raytrace",Self::Gpu{identity,..}=>match (identity.backend,map_tile_render_gpu::gpu::is_hardware(identity)){
   (wgpu::Backend::Vulkan,true)=>"wgpu-vulkan-hardware",(wgpu::Backend::Vulkan,false)=>"wgpu-vulkan-software",
   (wgpu::Backend::Gl,true)=>"wgpu-gl-hardware",(wgpu::Backend::Gl,false)=>"wgpu-gl-software",
   (_,true)=>"wgpu-hardware",(_,false)=>"wgpu-software"
  }
 }}
 fn material_identity(&self,app:&App,ids:&[usize])->anyhow::Result<[u8;32]>{
  use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(b"3d-engine-material-v12");h.update(self.label().as_bytes());
  if let Self::Gpu{identity,..}=self{h.update(format!("{identity:?}").as_bytes());}
  // Scope also includes the saved project revision; explicit material/style
  // lineage ensures no accidental CPU/GPU or material cache aliases.
  for i in ids{let cfg=&app.layers[*i].cfg;h.update((*i as u64).to_le_bytes());h.update(serde_json::to_vec(&cfg.style)?);
   if cfg.style.scene3d.as_ref().and_then(|s|s.assets.as_ref()).is_some_and(|a|matches!(a.asset,map_tile_render_gpu::engine::scene_assets::Asset::ForestMix|map_tile_render_gpu::engine::scene_assets::Asset::Oak|map_tile_render_gpu::engine::scene_assets::Asset::Broadleaf|map_tile_render_gpu::engine::scene_assets::Asset::Bush|map_tile_render_gpu::engine::scene_assets::Asset::MeadowMix)){h.update(b"rounded-cutout-canopy-v1");}if cfg.style.scene3d.as_ref().and_then(|s|s.assets.as_ref()).is_some_and(|a|matches!(a.asset,map_tile_render_gpu::engine::scene_assets::Asset::ForestMix)){h.update(b"continuous-world-canopy-v1");}
   if cfg.style.scene3d.as_ref().and_then(|s|s.assets.as_ref()).is_some_and(|a|a.asset==map_tile_render_gpu::engine::scene_assets::Asset::Streetlight){h.update(b"streetlight-full-model-v1");}
  }
  Ok(h.finalize().into())
 }
}
// CUDA compute is not a graphics API. It keeps strict 2D hardware
// rendering while allowing an explicit auto/CPU 3D policy.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum ObliquePolicy{Cpu,Auto{fallback:bool},Wgpu}
fn oblique_policy(mode:&str,strict:bool,cuda:bool)->anyhow::Result<ObliquePolicy>{
 match mode{
   "cpu" if !strict||cuda=>Ok(ObliquePolicy::Cpu),
   "cpu"=>Err(anyhow::anyhow!("CPU 3D rendering is forbidden by strict hardware GPU policy")),
   "auto"=>Ok(ObliquePolicy::Auto{fallback:!strict||cuda}),
   "wgpu"=>Ok(ObliquePolicy::Wgpu),
   _=>Err(anyhow::anyhow!("MAP_OBLIQUE_BACKEND must be cpu, auto or wgpu"))
 }
}
static BACKEND:tokio::sync::OnceCell<std::result::Result<Backend,()>>=tokio::sync::OnceCell::const_new();
async fn init_backend()->anyhow::Result<Backend>{
 let mode=std::env::var("MAP_OBLIQUE_BACKEND").unwrap_or_else(|_|"auto".into());
 let strict=map_tile_render_gpu::gpu::hardware_required()?;
 let cuda=std::env::var("MAP_RENDERER").as_deref()==Ok("cuda");
 let policy=oblique_policy(&mode,strict,cuda)?;
 if policy==ObliquePolicy::Cpu{return Ok(Backend::Cpu)}
 // Invalid operator configuration is not an adapter failure.
 if !matches!(std::env::var("MAP_GPU_BACKEND").as_deref(),Ok("auto"|"vulkan"|"gl")|Err(_)){return Err(anyhow::anyhow!("MAP_GPU_BACKEND must be auto, vulkan or gl"))}
 if !matches!(std::env::var("MAP_GPU_VENDOR").as_deref(),Ok("any"|"nvidia"|"amd"|"intel")|Err(_)){return Err(anyhow::anyhow!("MAP_GPU_VENDOR must be any, nvidia, amd or intel"))}
 let hardware_only=matches!(policy,ObliquePolicy::Auto{..});
 match GpuPbrRenderer::new(hardware_only).await{
   Ok(renderer)=>{let identity=renderer.adapter.clone();Ok(Backend::Gpu{device:Arc::new(std::sync::Mutex::new(renderer)),identity})},
   Err(e) if matches!(policy,ObliquePolicy::Auto{fallback:true})=>{
     tracing::warn!(target:"map_tile_render_gpu::oblique",error=%format!("{e:#}"),cuda,strict,
       "3D graphics unavailable; using CPU reference (2D renderer unchanged)");
     Ok(Backend::Cpu)
   },
   Err(e)=>Err(e)
 }
}
async fn backend()->ApiResult<Backend>{
 // Cache success and failure for this process. A missing graphics driver
 // must not trigger pipeline initialization from every viewport tile request.
 BACKEND.get_or_init(||async{
   match init_backend().await{
     Ok(backend)=>Ok(backend),
     Err(e)=>{tracing::warn!(target:"map_tile_render_gpu::oblique",error=%format!("{e:#}"),
       "3D GPU initialization failed; check graphics exposure, then restart renderer");Err(())}
   }
 }).await.as_ref().cloned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"requested 3D backend unavailable; inspect renderer logs and restart after correcting graphics configuration".into()))
}

fn disabled()->ApiError{ApiError(StatusCode::FORBIDDEN,"Experimental 3D rendering is disabled in public viewer".into())}
fn work_limit(e:impl ToString)->ApiError{ApiError(StatusCode::UNPROCESSABLE_ENTITY,e.to_string())}
/// Only locally authored native geometry work/allocator errors are classified.
/// Unknown errors retain the previous non-retryable response; no drivers or
/// user source text are interpreted as resource errors.
fn native_work_class(message:&str)->Option<(&'static str,&'static str,StatusCode,bool)>{
 if message.contains("3D triangle byte allocation failed"){Some(("mesh_memory_unavailable","mesh_build",StatusCode::SERVICE_UNAVAILABLE,true))}
 else if message.contains("3D triangle budget exceeded")||message.contains("3D triangle byte budget exceeded"){Some(("mesh_resource_budget","mesh_build",StatusCode::UNPROCESSABLE_ENTITY,false))}
 else if message.contains("projected GLB allocation failed")||message.contains("projected GLB memory capacity unavailable"){Some(("mesh_memory_unavailable","glb_export",StatusCode::SERVICE_UNAVAILABLE,true))}
 else if message.contains("projected GLB")&&message.contains("byte budget exceeded"){Some(("mesh_resource_budget","glb_export",StatusCode::UNPROCESSABLE_ENTITY,false))}
 else if message.contains("DEM overlay clipping budget exceeded"){Some(("dem_clip_work_budget","mesh_build",StatusCode::UNPROCESSABLE_ENTITY,false))}
 else if message.contains("3D AA raster work budget exceeded")||message.contains("3D raster work budget exceeded"){Some(("raster_work_budget","cpu_raster",StatusCode::UNPROCESSABLE_ENTITY,false))}
 else if message.contains("geometry lighting raster work budget exceeded")||message.contains("3D shadow map budget exceeded"){Some(("lighting_work_budget","geometry_lighting",StatusCode::UNPROCESSABLE_ENTITY,false))}
 else{None}
}
fn native_worker_error(error:anyhow::Error)->ApiError{
 let message=error.to_string();
 if let Some((code,stage,status,retryable))=native_work_class(&message){return ApiErrorData::typed(status,&message,code,retryable).at(stage,None)}
 work_limit(message)
}
fn cancelled()->ApiError{ApiErrorData::typed(StatusCode::SERVICE_UNAVAILABLE,"3D request cancelled by disconnected client","render_cancelled",true)}
fn checkpoint()->ApiResult<()>{if admission::client_cancelled(){Err(cancelled())}else{Ok(())}}
fn native_checkpoint(token:Option<&admission::ClientCancellation>)->anyhow::Result<()>{
 if token.is_some_and(admission::ClientCancellation::is_cancelled){anyhow::bail!("3D client disconnected")};Ok(())
}
// Cancellation is safe for lock/semaphore acquisition only. Never drop a
// running terrain, source or native worker future to release a lease early.
async fn cold_guard()->ApiResult<tokio::sync::MutexGuard<'static,()>>{
 admission::client_wait(tokio::time::timeout(Duration::from_secs(30),COLD.get_or_init(||tokio::sync::Mutex::new(())).lock())).await
  .ok_or_else(cancelled)?.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"3D renderer busy".into()))
}
async fn render_permit(app:&Shared)->ApiResult<tokio::sync::OwnedSemaphorePermit>{
 admission::client_wait(app.permits.clone().acquire_owned()).await.ok_or_else(cancelled)?
  .map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"3D renderer stopped".into()))
}
fn reply(bytes:Arc<Vec<u8>>,hit:bool,elapsed:Duration,backend:&Backend,sensor:Sensor,terrain_kind:&str,terrain_surface:&str,terrain_grounding:&str,real_imagery:bool,z:u8,aa_requested:u32,aa_actual:Option<u32>,detail_profile:Option<&str>,geometry_relief_cm:u8,relief:Option<ReliefReport>,cloud_type:&str,planar_coverage:bool)->Response{
 let mut response=( [(header::CONTENT_TYPE,"image/png"),(header::CACHE_CONTROL,"no-store")],(*bytes).clone()).into_response();
 response.headers_mut().insert("x-map-3d-cache",if hit{"hit"}else{"rendered"}.parse().unwrap());
 response.headers_mut().insert("x-map-3d-terrain",terrain_kind.parse().unwrap());
 response.headers_mut().insert("x-map-3d-cloud-type",cloud_type.parse().unwrap());
 if planar_coverage{response.headers_mut().insert("x-map-3d-coverage","conservative-planar-v1".parse().unwrap());}
 response.headers_mut().insert("x-map-3d-terrain-surface",terrain_surface.parse().unwrap());
 response.headers_mut().insert("x-map-3d-terrain-grounding",terrain_grounding.parse().unwrap());
 response.headers_mut().insert("x-map-3d-backend",backend.label().parse().unwrap());
 if matches!(backend,Backend::RayCpu){response.headers_mut().insert("x-map-3d-raytrace","cpu-bvh-pbr-primary-shadow-rough-reflection-volume".parse().unwrap());}
 response.headers_mut().insert("x-map-3d-material-profile",if matches!(backend,Backend::Gpu{..}){"photoscan-pbr"}else if matches!(backend,Backend::RayCpu){"photoscan-pbr-cpu"}else{"reference-semantic"}.parse().unwrap());
 response.headers_mut().insert("x-map-3d-aa-requested",aa_requested.to_string().parse().unwrap());
 if let Some(samples)=aa_actual{response.headers_mut().insert("x-map-3d-aa-samples",samples.to_string().parse().unwrap());}
 if let Some(detail)=detail_profile{response.headers_mut().insert("x-map-3d-detail-profile",detail.parse().unwrap());}
 if geometry_relief_cm>0{
  let desc=if z<19{"inactive-below-z19".to_string()}else if let Some(r)=relief{format!("synthetic-roof-only;requested-cm={geometry_relief_cm};source-faces={};added-triangles={}",r.source_faces,r.added_triangles)}else{format!("synthetic-roof-only;requested-cm={geometry_relief_cm};cached-counts-unavailable")};
  response.headers_mut().insert("x-map-3d-geometry-relief",desc.parse().unwrap());
 }
 if matches!(sensor.mode,1|2|3){
  let g=sensor.sampling(z,sensor.required_halo(z));
  for (key,value) in [("x-map-3d-gsd-requested-m",g.requested_ground_m),("x-map-3d-gsd-effective-ground-m",g.effective_ground_m),("x-map-3d-gsd-effective-projected-m",g.effective_projected_m),("x-map-3d-gsd-source-ground-m",g.source_ground_m)]{response.headers_mut().insert(key,format!("{value:.4}").parse().unwrap());}
  response.headers_mut().insert("x-map-3d-gsd-limit",g.limited.parse().unwrap());
  response.headers_mut().insert("x-map-3d-gsd-reference-latitude",format!("{:.6}",f64::from(sensor.reference_lat_e6)/1e6).parse().unwrap());
 }

 if real_imagery||sensor.mode!=0{response.headers_mut().insert("x-map-imagery",match(real_imagery,sensor.mode!=0){(true,true)=>"georeferenced-raster-drape-with-simulated-sensor",(true,false)=>"georeferenced-raster-drape",_=>"synthetic-scene-not-satellite"}.parse().unwrap());}
 if let Ok(t)=format!("oblique;dur={:.3}",elapsed.as_secs_f64()*1000.).parse(){response.headers_mut().insert("server-timing",t);}
 response
}
pub(super) async fn capabilities()->ApiResult<Json<serde_json::Value>>{
 let enabled=!request_guard::public_viewer_enabled();
 let selected=if enabled{Some(backend().await?)}else{None};
 let pbr=matches!(&selected,Some(Backend::Gpu{..}));let raytrace=enabled&&!map_tile_render_gpu::gpu::hardware_required().map_err(fail)?;
 let adapter=match &selected{Some(Backend::Gpu{identity,..})=>Some(serde_json::json!({"backend":format!("{:?}",identity.backend),"name":identity.name,"vendor":identity.vendor,"device_type":format!("{:?}",identity.device_type),"hardware":map_tile_render_gpu::gpu::is_hardware(identity)})),_=>None};
 Ok(Json(serde_json::json!({"enabled":enabled,"experimental":true,"renderer":selected.as_ref().map(Backend::label).unwrap_or("disabled"),"adapter":adapter,"pbr":pbr,"raytrace":{"available":raytrace,"query":"renderer=raytrace","backend":"cpu-bvh","primary_rays":true,"secondary_sun_shadow_rays":true,"hardware":false,"reflections":"one_bounce_rough_scattered_water_metal_glass","path_tracing":false,"samples":[1,4],"material":"cc0_photoscan_ggx_pbr","diffuse":true,"normal":true,"roughness":true,"metallic":true,"ao":true,"height_parallax":true,"ray_relief":[0,200],"soft_shadow_samples":[1,2,4],"geometry_displacement":"measured-dem-plus-opt-in-synthetic-roof-relief","geometry_relief_cm":[0,30],"geometry_relief_zoom":[19,22],"volume_atmosphere":"hit_depth_cloud_fog_cpu_geometry_visibility","requires_geometry_light_quality_zero":true},"material_maps":{"diffuse":pbr,"normal":pbr,"roughness":pbr,"ao":pbr,"height_parallax":pbr,"geometry_displacement":"optional-supplied-roof-height-pinned-edges","geometry_relief_cm":[0,30],"geometry_relief_zoom":[19,22],"cpu_reference":"semantic_approximation","profiles":["aerial_grass_rock","forest_ground_04","roof_tiles","aerial_asphalt_01","concrete_wall_005"]},"projection":"ground_registered_orthographic","maxzoom":22,"tilt":(0u8..=60).collect::<Vec<_>>(),"azimuth":(0u16..360).collect::<Vec<_>>(),"camera_angles":{"tilt_range":[0,60],"azimuth_range":[0,359],"step_degrees":1,"azimuth_semantics":"camera_position_clockwise_from_north","tilt_presets":[0,30,45,60],"azimuth_presets":[0,45,90,135,180,225,270,315]},"lighting":["day","bright","dawn","sunset","night"],"solar_profiles":{"synthetic":true,"water_haze":"localized_visible_water_geometry","directional_shadows":true},"tile_size":256,"height_fallback":"explicit_estimate","terrain_source":"project_shared_or_registered_dem","imagery":{"source":"saved-local-geotiff-cog","selector":["none","auto","layer-id"],"max_layers":4,"opacity":[0,100],"blend":["normal","multiply"],"requires_dem":true,"georeferenced":true,"roof_projection":true,"roof_projection_default":false,"roof_projection_live":"bounded"},"dem_selectors":["auto","off","project:<asset>","project-dtm:<asset>","project-dsm:<asset>","project-dsm-approx:<asset>","registry:<id>"],"terrain_surface_kinds":["unknown","dtm","dsm"],"obj_upload":false,"sensor":{"synthetic":true,"modes":["none","optical","pan","pixel","mono"],"gsd_cm":[10,1000],"blur":[0,8],"haze":[0,60],"noise":[0,20],"noise_kind":[0,1,2,3],"motion":[0,8],"motion_angle":[0,359],"contrast":[0,200],"exposure":[-100,100],"saturation":[0,200],"gamma":[50,200],"shadows":[-100,100],"highlights":[-100,100],"gsd_reference":"fixed_ground_latitude"},"quality":["auto","performance","high"],"geometry_lighting":{"quality":[0,1,2,3],"ambient":[0,100],"ao":[0,100],"shadow":[0,100],"shadow_softness":[0,8],"model":"geometry_depth_pcf_and_visible_horizon_ao"},"weather":{"modes":["clear","cloudy","fog","rain","snow"],"cloud_types":["auto","cumulus","stratus","cirrus","cumulonimbus"],"seasons":["spring","summer","autumn","winter"],"intensity":[0,100],"synthetic":true,"cloud_model":"world_space_warped_continuous_weather_field_dual_phase_diffuse_approximation","cloud_render_backend":"cpu_raymarch_adaptive_grid","cloud_shadows":"same_density_reference_plane_transmission","raytrace_volume_light":"local_geometry_visibility_and_same_density_optical_depth","streetlamp_fog":"bounded_single_scattering_from_marked_apertures_shared_cpu_visibility","not_observed_weather":true},"version":VERSION})))
}
fn layer_ids(app:&App,p:&Params,z:u8)->ApiResult<Vec<usize>>{
 let mut ids=Vec::new();
 if let Some(raw)=p.layers.as_ref(){
  if raw.len()>8192{return Err(bad("3D layer selection too long"));}
  for id in raw.split(',').filter(|v|!v.is_empty()){
    let idx=*app.ids.get(id).ok_or_else(||bad("unknown 3D layer"))?;
    if ids.contains(&idx){return Err(bad("duplicate 3D layer"))}ids.push(idx);
  }
 }else{ids.extend(app.layers.iter().enumerate().filter(|(_,l)|l.cfg.visible).map(|(i,_)|i));}
 if ids.len()>128{return Err(bad("3D supports at most 128 selected layers"));}
 ids.retain(|&i|{let c=&app.layers[i].cfg;c.opacity>0.&&(c.style.scene3d.as_ref().is_some_and(|s|s.source_detail)||((c.min_zoom..=c.max_zoom).contains(&z)&&c.scale_range().includes(super::scale_visibility::xyz(z))))
  &&!matches!(c.kind,Kind::Raster|Kind::Hillshade)&&c.vector_mbtiles.is_none()&&c.style.scene3d.as_ref().is_none_or(|s|s.role!=Role::Omit)});
 Ok(ids)
}
fn key(tile:Tile,ids:&[usize],camera:r::Camera,night:bool,fallback:u16,render_stamp:[u8;32],stamp:Option<[u8;32]>)->tile_cache::Key{
 tile_cache::Key::Oblique{version:VERSION,tile,layers:ids.to_vec(),tilt:camera.tilt,azimuth:camera.azimuth,night,fallback,render_stamp,source_stamp:stamp}
}
fn reduced_stamp(base:[u8;32])->[u8;32]{use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(base);h.update(b"reduced-decoration-v1");h.finalize().into()}
fn flat_preview_stamp(base:[u8;32])->[u8;32]{use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(base);h.update(b"dem-no-measured-facets-vector-preview-v3-physical-source");h.finalize().into()}
fn update_terrain_stamp(h:&mut sha2::Sha256,dem:Option<&[u8;32]>){use sha2::Digest;if let Some(d)=dem{h.update(d)}else{h.update(b"flat");h.update(b"flat-road-upward-winding-v1")}}
async fn cached_with_detail(app:&Shared,full:&tile_cache::Key,reduced:&tile_cache::Key)->Option<(Arc<Vec<u8>>,&'static str)>{
 if let Some(hit)=cached(app,full).await{return Some((hit,"full"))}
 cached(app,reduced).await.map(|hit|(hit,"reduced-decoration"))
}
// Legacy cartographic layers retain only map geometry without a measured
// facet. Explicit complete-source scenes retain source heights and selected
// illustrative models, with no measured terrain datum or invented relief.
fn flat_preview_style(style:&mut map_tile_render_gpu::engine::geometry::Style,building_hint:&mut bool){
 // A missing DEM facet is not a missing vector source. Original-source
 // optical projects retain authorized structure heights, road widths and
 // vegetation on an explicitly flat (unmeasured) datum. The full-detail
 // SQL path rejects clipped Tegola generations before arriving here.
 // Leave the conservative flattening of ordinary/cartographic layers intact.
 if style.scene3d.as_ref().is_some_and(|s|s.source_detail){return}
 *building_hint=false;
 let mut opts=style.scene3d.take().unwrap_or_default();
 opts.role=Role::Ground;opts.assets=None;opts.building_appearance=None;opts.fixed_height_m=None;if let Some(road)=&mut opts.road_appearance{road.illustrative_vehicles_per_km=None;}opts.material=Some(PbrMaterial::preset(MaterialKind::Unlit));style.scene3d=Some(opts);
}
fn disk_binding(app:&Shared)->Option<&disk_tile_cache::Binding>{app.disk_tiles.as_ref().or(app.oblique_disk_tiles.as_ref())}
async fn cached(app:&Shared,key:&tile_cache::Key)->Option<Arc<Vec<u8>>>{
 if app.disk_write_only||disk_binding(app).is_some_and(|d|d.write_only()){return None}
 if let Some(disk)=disk_binding(app){return disk.lookup_l1(key,&app.cache).await.0}
 app.cache.lock().unwrap().get_fresh(key)
}
pub(super) fn building_hint(id:&str)->bool{id=="building"||id=="buildings"||id.starts_with("building-")||id.ends_with("-buildings")}
type PreparedScenes=Vec<(Arc<map_tile_render_gpu::engine::geometry::Scene>,map_tile_render_gpu::engine::geometry::Style,bool,u32)>;
async fn prepare_scenes(app:&Shared,view:Tile,pad:f64,ids:&[usize],has_measured_coverage:bool,flat_preview:bool,terrain:Option<&map_tile_render_gpu::engine::oblique_terrain::TerrainGrid>)->ApiResult<(PreparedScenes,usize,usize)>{
 let z=view.z;
 let bbox=view.lonlat_bounds(pad);
 let mut scenes=Vec::new();let mut flat_clipped=0usize;let mut sql_halo_fallbacks=0usize;
 let memo=source_cache::FailureMemo::default();
 for (rank,&idx) in ids.iter().enumerate().filter(|_|has_measured_coverage){
  checkpoint()?;
  let layer=&app.layers[idx];let mut style=layer.cfg.style.clone();
  let mut hint=building_hint(&layer.cfg.id);
  let scene=if let Some(scene)=layer.scene.clone(){scene}else if layer.dsn.is_some()||layer.cfg.source_store.is_some(){
    let clipped=if tegola_live::required(&app,layer){!tegola_live::active(&app)?.oblique_complete_geometry(idx)}else{false};
    // Fetch with ORIGINAL saved style signature (3D-only paint never changes
    // compiler authorization). The enlarged bbox is an explicit requirement.
    let (raw,used_sql)=source_cache::fetch_oblique_vector(&app,idx,bbox,view,&memo,terrain).await.map_err(diagnostics::SourceRenderFailure::strict)?;
    checkpoint()?;
    sql_halo_fallbacks+=usize::from(used_sql);
    // A native clipped MVT polygon has artificial tile-edge rings, not real
    // facades. Only the explicitly authorized whole-feature SQL halo fallback
    // may retain original volumetric roles for a formerly clipped layer.
    if clipped&&!used_sql&&style.scene3d.as_ref().is_none_or(|v|v.role==Role::Auto||v.role==Role::Building){
      if !flat_preview&&style.scene3d.as_ref().is_some_and(|v|v.role==Role::Building){return Err(work_limit("3D building layer requires retained full geometry in Tegola"));}
      let mut opts=style.scene3d.clone().unwrap_or_default();opts.role=Role::Ground;style.scene3d=Some(opts);hint=false;flat_clipped+=1;
    }
    raw.prepare().map_err(fail)?.0
  }else{continue};
  checkpoint()?;
  let prepared=if let Some((overlay,kind))=&layer.overlay{Arc::new(scene.joined_drawing(overlay,drawing_geometry_name(*kind)).map_err(fail)?)}else{scene};
  scenes.push((prepared,style,hint,(rank+1) as u32));
 }
 checkpoint()?;
 Ok((scenes,flat_clipped,sql_halo_fallbacks))
}
pub(super) async fn viewport(State(app):State<Shared>,AxPath(z):AxPath<u8>,peer:axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap,Query(p):Query<Params>)->ApiResult<Response>{
 if p.viewport_bbox.is_none()||p.viewport_width.is_none()||p.viewport_height.is_none(){return Err(bad("3D viewport requires bbox, width and height"));}
 tile(State(app),AxPath((z,0,"0.png".into())),peer,headers,Query(p)).await
}
pub(super) async fn tile(State(app):State<Shared>,AxPath((z,x,y)):AxPath<(u8,u32,String)>,axum::extract::ConnectInfo(peer):axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap,Query(mut p):Query<Params>)->ApiResult<Response>{
 if request_guard::public_viewer_enabled(){return Err(disabled())}
 checkpoint()?;
 let y=y.strip_suffix(".png").ok_or_else(||bad("3D tile must end with .png"))?.parse::<u32>().map_err(bad)?;
 let t=Tile::new(z,x,y).map_err(bad)?;
 let viewport=match (&p.viewport_bbox,p.viewport_width,p.viewport_height){
  (None,None,None)=>None,
  (Some(b),Some(w),Some(h))=>Some(super::blender::ViewportWindow::new(z,b,w,h)?),
  _=>return Err(bad("3D viewport requires bbox, width and height together"))
 };
 let camera=r::Camera::new(p.tilt,p.azimuth).map_err(bad)?;
 if p.renderer=="auto"{p.renderer=if super::blender::configured(){"cycles"}else{"raster"}.into();}
 if matches!(p.renderer.as_str(),"cycles"|"eevee"){
  super::blender::check_operator(&headers,peer,false)?;
  let t=viewport.as_ref().map_or(t,|v|v.tile);
  return blender_tile(app,t,p,camera,&headers,peer,viewport).await;
 }
 if p.has_water_settings(){return Err(bad("Global water styles require Blender Cycles or Eevee"));}
 if p.blender_advanced.is_some(){return Err(bad("Blender advanced settings require Blender renderer"));}
 if viewport.is_some(){return Err(bad("Whole-screen 3D rendering requires Blender"));
 }
 let light=r::Lighting::from_name(&p.lighting).map_err(bad)?;
 if !(1..=300).contains(&p.fallback_height){return Err(bad("estimated building height must be 1..300 m"))}
 let reference_lat=p.gsd_latitude.or(app.view.map(|v|v.lat)).unwrap_or(0.);
 if !reference_lat.is_finite()||reference_lat.abs()>85.051129{return Err(bad("3D sensor reference latitude outside Mercator"))}
 let sensor=Sensor{mode:match p.sensor.as_str(){"none"=>0,"optical"=>1,"pan"=>2,"pixel"=>3,"mono"=>4,_=>return Err(bad("invalid synthetic sensor mode"))},gsd_cm:p.gsd_cm,blur:p.blur,haze:p.haze,noise:p.noise,noise_kind:p.noise_kind,motion:p.motion,motion_angle:p.motion_angle,reference_lat_e6:(reference_lat*1e6).round() as i32,context_margin:if p.light_quality!=0{10}else{0},contrast:p.contrast,exposure:p.exposure,saturation:p.saturation,gamma:p.gamma,shadows:p.shadows,highlights:p.highlights}.validate().map_err(bad)?;
 let aa_samples:u32=match p.quality.as_str(){"auto"=>0,"performance"=>1,"high"=>4,_=>return Err(bad("invalid 3D quality"))};
 let light_options=LightingOptions{quality:p.light_quality,ambient:p.ambient,ao:p.ao,shadow:p.shadow,softness:p.shadow_softness}.validate().map_err(bad)?;
 let raytrace=match p.renderer.as_str(){"raster"=>false,"raytrace"=>true,_=>return Err(bad("3D renderer must be raster or raytrace"))};
 if raytrace&&map_tile_render_gpu::gpu::hardware_required().map_err(fail)?{return Err(work_limit("CPU ray tracing unavailable under strict hardware GPU policy"));}
 if p.ray_relief>200{return Err(bad("3D ray relief must be 0..200"))}
 if p.geometry_relief_cm>oblique_displacement::MAX_RELIEF_CM{return Err(bad("geometry_relief_cm must be 0..30"))}
 let geometry_relief_cm=if z>=19{p.geometry_relief_cm}else{0};
 let requested_geometry_relief=p.geometry_relief_cm;
 if raytrace&&p.light_quality!=0{return Err(bad("CPU ray tracing includes traced shadows; set light_quality=0 (raster AO/PCF is not supported with raytrace)"));}
 let weather=WeatherOptions::from_names(&p.weather,p.weather_intensity,&p.season,p.weather_seed).map_err(bad)?;
 let cloud_type=CloudType::from_name(&p.cloud_type).map_err(bad)?;

 let start=Instant::now();let ids=layer_ids(&app,&p,z)?;
 let imagery=oblique_imagery::select(&app,p.imagery.as_deref(),p.imagery_opacity,&p.imagery_blend,z)?;
 let real_imagery=!imagery.empty();
 let backend=if raytrace{Backend::RayCpu}else{backend().await?};
 checkpoint()?;
 // New solar profiles require physically oriented shadows instead of baked
 // legacy flat shadows. CPU raster selects minimum geometry quality automatically.
 let light_options=if !light.is_legacy()&&matches!(backend,Backend::Cpu)&&light_options.quality==0{LightingOptions{quality:1,..light_options}}else{light_options};
 let water_optics=!real_imagery&&matches!(backend,Backend::Cpu)&&ids.iter().any(|&i|app.layers[i].cfg.style.scene3d.as_ref().and_then(|s|s.material).is_some_and(|m|m.kind==MaterialKind::Water));
 let lighting_halo=if water_optics{map_tile_render_gpu::engine::oblique_water::SHORE_HALO_PX}else if light_options.quality!=0||light.solar().water_haze>0.{32}else{0};
 let extra_halo=f64::from(sensor.required_halo(z).max(lighting_halo));
 let material_stamp=backend.material_identity(&app,&ids).map_err(fail)?;
 let local_lamps=light==r::Lighting::Night&&z>=map_tile_render_gpu::engine::oblique_raytrace::STREET_LIGHT_MIN_ZOOM&&ids.iter().any(|&i|app.layers[i].cfg.style.scene3d.as_ref().and_then(|s|s.assets.as_ref()).is_some_and(|a|a.asset==map_tile_render_gpu::engine::scene_assets::Asset::Streetlight&&z>=a.min_zoom));
 let full_source=ids.iter().any(|&i|app.layers[i].cfg.style.scene3d.as_ref().is_some_and(|s|s.source_detail));
 // Only complete-source synthetic material scenes have the face semantics
 // required for classified seasonal albedo. Real imagery and legacy
 // render modes retain their existing contract.
 let mapped_season=full_source&&!real_imagery&&weather.season!=0;
 let dem=tokio::task::spawn_blocking({let project=app.project_slug.clone();let shared=app.shared_dem.clone();let choice=p.dem.clone();move||terrain::select_oblique_dem(project.as_deref(),shared.as_ref(),choice.as_deref())}).await.map_err(|e|fail(e.into()))?.map_err(|_|bad("invalid or unavailable 3D DEM selector"))?;
 let profile=if let Some(d)=&dem{Some(terrain::oblique_dem_profile(d).await?)}else{None};
 // CPU raster lighting and terrain use fixed pixel/per-feature scratch.
 // Keep BVH/local lamps, GPU, GLB and transactional roof displacement on
 // their existing separately tested mesh contract.
 let expanded_cpu=full_source&&geometry_relief_cm==0&&!local_lamps&&matches!(backend,Backend::Cpu);

 checkpoint()?;
 // Deliberately narrow analytic coverage: original complete-source,
 // flat, nadir CPU reference without geometry-dependent lighting/imagery.
 // Other cameras and backends keep their previous sampling semantics.
 let planar_coverage=full_source&&dem.is_none()&&!real_imagery&&camera.tilt==0&&z<=13
     &&aa_samples==4&&geometry_relief_cm==0&&!local_lamps&&light.is_legacy()
     &&light_options.quality==0&&matches!(backend,Backend::Cpu);
 let terrain_kind=if dem.is_some(){"dem"}else{"flat"};
 let terrain_surface=dem.as_ref().map(terrain::ObliqueDem::surface_kind).unwrap_or("none");
 let terrain_grounding=dem.as_ref().map(terrain::ObliqueDem::grounding_mode).unwrap_or("flat");
 if real_imagery&&dem.is_none(){return Err(work_limit("3D georeferenced imagery requires a measured DEM"));}
 let render_stamp={use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(b"physical-dem-v2-flat-preview");h.update(material_stamp);if light==r::Lighting::Night{h.update(b"facade-window-emission-v1");}if local_lamps{h.update(b"street-lamp-direct-v1");if weather.weather==2&&weather.intensity>0{h.update(b"street-lamp-single-scattering-v1");}}if full_source{h.update(b"coarse-canopy-v1-source-reserved-single-tile");h.update(b"full-source-physical-highway-v1");h.update(b"full-source-forest-transaction-v2");h.update(b"mapped-ground-reflectance-v3-soil-settlement-backdrop-wetland");if expanded_cpu{h.update(b"full-source-cpu-physical-work-v2");}}if !light.is_legacy(){h.update(b"solar-directional-water-haze-v1");h.update(p.lighting.as_bytes());}if raytrace{h.update(b"cpu-bvh-photoscan-pbr-v3-foliage-transmission");if light==r::Lighting::Night{h.update(b"ray-night-direct-tint-v1");}h.update([p.shadow,p.shadow_softness,p.ambient]);h.update(p.ray_relief.to_le_bytes());}if real_imagery{h.update(imagery.stamp(&app).map_err(fail)?);if p.imagery_roofs{h.update(b"roof-source-projection-v1");}}
 if geometry_relief_cm>0{h.update(b"supplied-roof-pinned-geometry-relief-v1");h.update([geometry_relief_cm]);h.update(include_bytes!("../../engine/material_assets/roof_tiles-height-ao.png"));h.update(include_bytes!("../../engine/material_assets/concrete_wall_005-height-ao.png"));}
 if water_optics{h.update(b"cpu-synthetic-optical-shelf-aperiodic-v2");} if planar_coverage{h.update(b"conservative-planar-pixel-area-v1");} update_terrain_stamp(&mut h,dem.as_ref().map(|d|&d.identity));if let Some(profile)=profile{h.update(b"dem-projection-reference-v1");h.update(profile.reference_m.to_bits().to_le_bytes());h.update(profile.reference_method.as_bytes());}if sensor.mode!=0{h.update(b"synthetic-optical-v5");h.update(sensor.bytes());}h.update(aa_samples.to_le_bytes());if light_options.quality!=0{h.update(b"geometry-lighting-v1");h.update(light_options.bytes());}if mapped_season{h.update(b"mapped-season-albedo-v2-crown-faces");}if weather.active(){h.update(b"volumetric-cloud-v9-continuous-lod-warp");h.update(weather.bytes());h.update([cloud_type as u8]);}let result:[u8;32]=h.finalize().into();result};
 let policy=if imagery.versioned(){composite::final_source_stamp(&app,t,&ids).ok()}else{None};
 let night=light==r::Lighting::Night;let cache_key=key(t,&ids,camera,night,p.fallback_height,render_stamp,policy.and_then(|v|v.stamp));
 let reduced_key=key(t,&ids,camera,night,p.fallback_height,reduced_stamp(render_stamp),policy.and_then(|v|v.stamp));
 let preview_key=key(t,&ids,camera,night,p.fallback_height,flat_preview_stamp(render_stamp),policy.and_then(|v|v.stamp));
 let source_generation=app.source_cache.final_cache_generation();
 let current=||app.source_cache.final_cache_generation()==source_generation&&composite::final_source_stamp(&app,t,&ids).ok()==policy&&dem.as_ref().is_none_or(|d|d.unchanged())&&(!real_imagery||imagery.current());
 if policy.is_some(){let hit=if geometry_relief_cm>0{cached(&app,&cache_key).await.map(|h|(h,"full"))}else{cached_with_detail(&app,&cache_key,&reduced_key).await};if let Some((hit,detail))=hit.filter(|_|current()){return Ok(reply(hit,true,start.elapsed(),&backend,sensor,terrain_kind,terrain_surface,terrain_grounding,real_imagery,z,aa_samples,None,Some(detail),requested_geometry_relief,None,&p.cloud_type,planar_coverage));}
  if geometry_relief_cm==0&&dem.is_some()&&!real_imagery{if let Some(hit)=cached(&app,&preview_key).await.filter(|_|current()){return Ok(reply(hit,true,start.elapsed(),&backend,sensor,"flat-preview","none","no-measured-facets",false,z,aa_samples,None,Some("flat-vector-preview"),requested_geometry_relief,None,&p.cloud_type,planar_coverage));}}
 }
 // Bound all experimental cold render work process-wide.
 let _flight=cold_guard().await?;
 checkpoint()?;
 if policy.is_some(){let hit=if geometry_relief_cm>0{cached(&app,&cache_key).await.map(|h|(h,"full"))}else{cached_with_detail(&app,&cache_key,&reduced_key).await};if let Some((hit,detail))=hit.filter(|_|current()){return Ok(reply(hit,true,start.elapsed(),&backend,sensor,terrain_kind,terrain_surface,terrain_grounding,real_imagery,z,aa_samples,None,Some(detail),requested_geometry_relief,None,&p.cloud_type,planar_coverage));}
  if geometry_relief_cm==0&&dem.is_some()&&!real_imagery{if let Some(hit)=cached(&app,&preview_key).await.filter(|_|current()){return Ok(reply(hit,true,start.elapsed(),&backend,sensor,"flat-preview","none","no-measured-facets",false,z,aa_samples,None,Some("flat-vector-preview"),requested_geometry_relief,None,&p.cloud_type,planar_coverage));}}
 }
 // Capture the disk invalidation ticket before terrain/source preparation.
 // A cache clear during a cold render must not readmit older in-flight work.
 let disk_ticket=disk_binding(&app).map(|d|d.generation());
 let permit=render_permit(&app).await?;
 checkpoint()?;
 let managed=ids.iter().any(|&i|app.layers[i].dsn.is_some()&&tegola_live::required(&app,&app.layers[i]));
 // The ordinary frozen Tegola generation may have exact-XYZ-only schedules;
 // do not manufacture a metatile query that its declared coverage cannot serve.
 // Local immutable vectors use 2x2 geographic tiles, encoding all four crops.
 let view=if policy.is_some()&&z>0&&!managed&&!(full_source&&z<=15)&&!(raytrace&&aa_samples==4){Tile::metatile(z,x&!1,y&!1,2).map_err(bad)?}else{t};
 let bounds=view.bounds();let max_lat_scale=r::mercator_height(r::MAX_HEIGHT_M,bounds[1].abs().max(bounds[3].abs())+10_000.);
 checkpoint()?;
 let lamp_margin=if local_lamps{map_tile_render_gpu::engine::oblique_raytrace::street_light_margin_px(z,bounds[1].abs().max(bounds[3].abs())+10_000.,camera)}else{0.};
 let pad=(if let Some(profile)=profile{(profile.max_relative_projected_m+profile.max_structure_projected_m)*(f64::from(camera.tilt).to_radians().tan()+if !light.is_legacy(){light.shadow_slope()*2.}else if light_options.quality!=0||raytrace{1.54}else{0.})/r::metres_per_pixel(z)+128.}else{if light.is_legacy(){camera.query_pad_px(z,max_lat_scale)}else{camera.query_pad_px_with_light(z,max_lat_scale,light)}})+extra_halo+lamp_margin;if pad>50_000.{return Err(work_limit("3D source buffer too large at this zoom/latitude"));}
 let terrain_grid=if let (Some(d),Some(profile))=(&dem,profile){{let mut grid=terrain::oblique_dem_grid(d,profile,view,pad).await?;grid.set_visibility_with_light(r::TileRect::new(z,view.x,view.y,view.span()).map_err(bad)?,camera,extra_halo+lamp_margin,light);Some(grid)}}else{None};
 let flat_preview=terrain_grid.as_ref().is_some_and(|g|!g.has_faces());
 if geometry_relief_cm>0&&flat_preview{return Err(work_limit("synthetic roof geometry relief requires a valid selected terrain region, or choose flat mode explicitly"))}
 // Regional DEM cells can be much smaller than the global overview grid
 // spacing. Never claim measured terrain for this render, and never drape
 // real imagery onto fabricated height. Actual vector sources remain usable.
 if flat_preview&&real_imagery{return Err(work_limit("selected DEM provides no measured terrain facets at this tile scale; zoom in or turn off imagery"));}
 let terrain_grid=terrain_grid.filter(|g|g.has_faces());
 checkpoint()?;
 let image_grid=imagery.warp(&app,view.padded_bounds(pad),z).await?;
 checkpoint()?;
 let (mut scenes,flat_clipped,sql_halo_fallbacks)=prepare_scenes(&app,view,pad,&ids,true,flat_preview,terrain_grid.as_ref()).await?;
 if flat_preview{for (_,style,hint,_) in &mut scenes{flat_preview_style(style,hint);}}
 let (terrain_kind,terrain_surface,terrain_grounding)=if flat_preview{("flat-preview","none","no-measured-facets")}else{(terrain_kind,terrain_surface,terrain_grounding)};
 let fallback=p.fallback_height;let roof_imagery=p.imagery_roofs;let ray_relief=p.ray_relief;let worker_backend=backend.clone();
 checkpoint()?;
 // Cold mutex and render permit remain held through the native worker.
 // Account for actual available RAM after all source/DEM preparation,
 // including grounding/drape scratch and the fixed CPU lighting G-buffer.
 let mesh_budget=if expanded_cpu{admission::full_source_raster_mesh_bytes()}else{0};
 let request_id=observability::request_id();
 let worker_cancel=admission::client_cancellation();
 let worker=tokio::task::spawn_blocking(move||->anyhow::Result<_>{
    let _permit=permit;
    native_checkpoint(worker_cancel.as_deref())?;
    let build_mesh=|reduced:bool|->anyhow::Result<_>{
        let mut mesh=r::Mesh::for_full_source_raster(mesh_budget);if geometry_relief_cm>0{mesh.enable_roof_relief();}let mut stats=SceneStats::default();let mut palette=MaterialPalette::new();
        if let Some(im)=image_grid.as_ref(){mesh.set_imagery(im.clone());mesh.set_imagery_roofs(roof_imagery);}
        let terrain_faces=if let Some(d)=&terrain_grid{palette.insert(0,PbrMaterial::preset(MaterialKind::Ground));d.append_with_occluders(&mut mesh,[166,170,144],(light_options.quality!=0||raytrace||!light.is_legacy())&&light_options.shadow!=0&&light.is_daylight())?}else{0};
        for (scene,style,hint,order) in &scenes{
          native_checkpoint(worker_cancel.as_deref())?;
          let mut reduced_style;
          let style=if reduced{reduced_style=style.clone();if let Some(opts)=&mut reduced_style.scene3d{
             if let Some(appearance)=&mut opts.building_appearance{appearance.facade_windows=false;appearance.roof_texture=false;}
             // Keep every mapped model and placement. Select cheaper existing
             // model LOD where representable, never suppress measured positions.
             // Keep woodland surface metadata even when optional model decoration is reduced.
             if let Some(assets)=&mut opts.assets{assets.detail_zoom=22;}
             // Optional illustrative traffic may be omitted on a reduced
             // budget retry; real mapped road features remain unchanged.
             if let Some(road)=&mut opts.road_appearance{road.illustrative_vehicles_per_km=None;}
          }&reduced_style}else{style};
          if let Some(opts)=&style.scene3d{
           if let Some(mat)=opts.material{palette.insert(*order,mat);}
           else if matches!(opts.role,Role::Building|Role::Tree|Role::Ground){
             palette.insert(*order,PbrMaterial::preset(match opts.role{Role::Building=>MaterialKind::Masonry,Role::Tree=>MaterialKind::Grass,_=>MaterialKind::Ground}));
           }
          }
          if let Err(error)=scene.append_oblique_mesh_with_terrain(view,pad,style,*hint,fallback as f64,*order,&mut mesh,&mut stats,terrain_grid.as_ref()){
              if let Some((code,stage,_,_))=native_work_class(&error.to_string()){
                 tracing::warn!(target:"map_tile_render_gpu::oblique",request_id,stage,code,layer_order=order,triangles=mesh.triangles().len(),mesh_triangle_limit=mesh.triangle_limit(),mesh_reserved_bytes=mesh.reserved_triangle_bytes(),mesh_budget_bytes=mesh_budget,reduced,"native 3D geometry work admission exhausted");
              }
              return Err(error)
          }
        }
        Ok((mesh,stats,palette,terrain_faces))
    };
    let ((mut mesh,stats,palette,terrain_faces),detail_profile)=match build_mesh(false){
      Ok(v)=>{let detail=if flat_preview{"flat-vector-preview"}else if v.1.canopy_plain_fallback!=0||v.1.forest_model_limited_layers!=0||v.1.illustrative_vehicle_limited_layers!=0{"reduced-decoration"}else{"full"};(v,detail)},
      Err(e) if geometry_relief_cm==0&&!flat_preview&&native_work_class(&e.to_string()).is_some_and(|(code,_,_,_)|matches!(code,"mesh_resource_budget"|"dem_clip_work_budget"))=>{
        let code=native_work_class(&e.to_string()).map(|v|v.0).unwrap_or("mesh_resource_budget");
        tracing::debug!(target:"map_tile_render_gpu::oblique",request_id,code,mesh_budget_bytes=mesh_budget,"retry with reduced illustrative mesh decoration");
        (build_mesh(true)?,"reduced-decoration")
      },
      Err(e)=>return Err(e)
    };
    native_checkpoint(worker_cancel.as_deref())?;
    // Keep the legacy weather/sensor atmosphere, but replace its global
    // green-pixel season grading for classified synthetic scenes. All
    // CPU/WGPU/ray paths consume the same recoloured material mesh.
    let mut weather=weather;
    if mapped_season{
      let changed=mesh.apply_mapped_season(weather.season,|order|palette.get(&order).is_some_and(|m|matches!(m.kind,MaterialKind::Water|MaterialKind::Asphalt|MaterialKind::Unlit)));
      weather.season=0;
      tracing::debug!(target:"map_tile_render_gpu::oblique",request_id,changed,"classified synthetic seasonal albedo applied");
    }
    let relief_report=if geometry_relief_cm>0{oblique_displacement::apply(&mut mesh,z,geometry_relief_cm)?}else{ReliefReport::default()};
    native_checkpoint(worker_cancel.as_deref())?;
    let render_started=Instant::now();let rect=r::TileRect::new(z,view.x,view.y,view.span())?.with_halo(extra_halo as u8)?;if light_options.quality!=0||!light.is_legacy(){mesh.clear_flat_shadow_geometry();}
    let mut coverage_report=None;
    let (mut rgba_source,size,triangles,submitted,tested,uploaded,actual_samples)=match &worker_backend{
     Backend::RayCpu=>{use map_tile_render_gpu::engine::oblique_raytrace::{self,RayOptions,RayMaterial};
       let material=|order:u32|palette.get(&order).map(|p|RayMaterial{kind:p.kind as u32,roughness:f64::from(p.roughness),metallic:f64::from(p.metallic),ao:f64::from(p.ao),normal_strength:f64::from(p.normal_strength),emissive:p.emissive.map(f64::from)});
       let options=RayOptions{shadow:light_options.shadow,softness:light_options.softness,ambient:light_options.ambient,relief:ray_relief};
       let atmosphere=oblique_weather::RayAtmosphere::new_with_cloud_type(rect,camera,light,weather,cloud_type)?;
       let output=if weather.weather!=0&&weather.intensity!=0&&light.is_daylight(){
          oblique_raytrace::render_pbr_with_volume_visibility(&mesh,rect,camera,[229,231,211],light,aa_samples,options,&material,&|point,rgb,visible|atmosphere.shade_with_visibility(point,rgb,visible))?
       }else{oblique_raytrace::render_pbr(&mesh,rect,camera,[229,231,211],light,aa_samples,options,&material,&|point,rgb|atmosphere.shade(point,rgb))?};(output.rgba,output.size,output.triangles,None,Some(output.tested_samples),None,output.aa_samples)},
     Backend::Cpu=>{let mut output=r::render_with_quality(&mesh,rect,camera,[229,231,211],light,aa_samples)?;
       if planar_coverage{let started=Instant::now();let report=r::resolve_flat_nadir_coverage(&mesh,rect,camera,[229,231,211],light,&mut output);
          tracing::debug!(target:"map_tile_render_gpu::oblique",elapsed_ms=started.elapsed().as_secs_f64()*1000.,candidates=report.candidates,resolved=report.resolved,conservative=report.conservative,exhausted=report.exhausted,"conservative planar pixel coverage");coverage_report=Some(report);}
       (output.rgba,output.size,output.triangles,None,Some(output.tested_samples),None,output.aa_samples)},
     Backend::Gpu{device,..}=>{let output=device.lock().map_err(|_|anyhow::anyhow!("3D GPU lock poisoned"))?.render_with_quality_and_shadows(&mesh,rect,camera,[229,231,211],light,&palette,true,light_options.quality==0,aa_samples)?;(output.rgba,output.size,output.triangles,Some(output.submitted_triangles),None,Some(output.upload_bytes),output.aa_samples)}
    };
    native_checkpoint(worker_cancel.as_deref())?;
    if light_options.quality!=0||light.solar().water_haze>0.||water_optics{let t=Instant::now();
       let water_orders=palette.iter().filter_map(|(order,mat)|(mat.kind==MaterialKind::Water).then_some(*order)).collect::<Vec<_>>();
       let m=oblique_lighting::apply_with_water_materials(&mesh,rect,camera,light,light_options,&water_orders,water_optics.then_some(&palette),&mut rgba_source)?;tracing::debug!(target:"map_tile_render_gpu::oblique",elapsed_ms=t.elapsed().as_secs_f64()*1000.,quality=light_options.quality,raster_samples=m.raster_samples,shadow_samples=m.shadow_samples,shaded_pixels=m.shaded_pixels,"geometry lighting pass");}
    native_checkpoint(worker_cancel.as_deref())?;
    if local_lamps&&!matches!(worker_backend,Backend::RayCpu){
       let started=Instant::now();
       let m=map_tile_render_gpu::engine::oblique_raytrace::apply_street_lighting(&mesh,rect,camera,light,&mut rgba_source)?;
       tracing::debug!(target:"map_tile_render_gpu::oblique",elapsed_ms=started.elapsed().as_secs_f64()*1000.,lamps=m.lamps,receiver_rays=m.receiver_rays,visibility_rays=m.visibility_rays,illuminated_pixels=m.illuminated_pixels,tested_work=m.tested_work,"local street-lamp direct illumination");
    }
    native_checkpoint(worker_cancel.as_deref())?;
    if !matches!(worker_backend,Backend::RayCpu){oblique_weather::apply_with_cloud_type(rect,camera,light,weather,cloud_type,&mut rgba_source)?;}
    if local_lamps&&weather.weather==2&&weather.intensity!=0{
       let started=Instant::now();let m=map_tile_render_gpu::engine::oblique_raytrace::apply_street_fog(&mesh,rect,camera,light,weather,&mut rgba_source)?;
       tracing::debug!(target:"map_tile_render_gpu::oblique",elapsed_ms=started.elapsed().as_secs_f64()*1000.,backend=worker_backend.label(),lamps=m.lamps,view_rays=m.view_rays,scatter_samples=m.scatter_samples,visibility_rays=m.visibility_rays,illuminated_pixels=m.illuminated_pixels,tested_work=m.tested_work,"local street-lamp fog single scattering");
    }
    native_checkpoint(worker_cancel.as_deref())?;
    let (rgba_source,size)=if sensor.mode!=0{(oblique_sensor::apply_with_night(&rgba_source,rect,sensor,!light.is_daylight())?,256*view.span() as usize)}else if rect.halo!=0{
       let core=256*view.span() as usize;let halo=rect.halo as usize;let mut crop=Vec::with_capacity(core*core*4);
       for y in 0..core{let start=((y+halo)*size+halo)*4;crop.extend_from_slice(&rgba_source[start..start+core*4]);}(crop,core)
    }else{(rgba_source,size)};
    let mut result=Vec::new();
    for dy in 0..u32::from(view.span()){for dx in 0..u32::from(view.span()){
        native_checkpoint(worker_cancel.as_deref())?;
        let mut rgba=Vec::with_capacity(256*256*4);for iy in 0..256{let offset=((dy as usize*256+iy)*size+dx as usize*256)*4;rgba.extend_from_slice(&rgba_source[offset..offset+1024]);}
        result.push((Tile::new(z,view.x+dx,view.y+dy)?,Arc::new(png(&rgba)?)));
    }}
    tracing::debug!(target:"map_tile_render_gpu::oblique",elapsed_ms=render_started.elapsed().as_secs_f64()*1000.,backend=worker_backend.label(),triangles,mesh_triangle_limit=mesh.triangle_limit(),mesh_reserved_bytes=mesh.reserved_triangle_bytes(),?submitted,?tested,?uploaded,buildings=stats.buildings,trees=stats.trees,supplied_height=stats.supplied_height,estimated_height=stats.estimated_height,inferred_levels=stats.inferred_levels,height_capped=stats.height_capped,terrain_faces,terrain_skipped=stats.terrain_skipped,road_width_tagged=stats.road_width_tagged,road_width_lanes=stats.road_width_lanes,road_width_estimated=stats.road_width_estimated,road_marking_segments=stats.road_marking_segments,asset_instances=stats.asset_instances,illustrative_vehicles=stats.illustrative_vehicles,illustrative_vehicle_limited_layers=stats.illustrative_vehicle_limited_layers,streetlight_models=stats.streetlight_models,canopy_aggregated=stats.canopy_aggregated,canopy_plain_fallback=stats.canopy_plain_fallback,forest_model_limited_layers=stats.forest_model_limited_layers,flat_clipped,actual_samples,visibility_culled_features=stats.visibility_culled_features,visibility_culled_assets=stats.visibility_culled_assets,shadow_only_buildings=stats.shadow_only_buildings,geometry_relief_faces=relief_report.source_faces,geometry_relief_added=relief_report.added_triangles,detail_profile,"oblique 3D render");Ok((result,actual_samples,detail_profile,relief_report,coverage_report))
 }).await;
 checkpoint()?;
 let (outputs,actual_samples,detail_profile,relief_report,coverage_report)=worker.map_err(|_|work_limit("3D worker failed"))?.map_err(native_worker_error)?;
 let result=outputs.iter().find(|(child,_)|*child==t).map(|(_,png)|png.clone()).ok_or_else(||work_limit("missing 3D tile crop"))?;
 if sql_halo_fallbacks>0{tegola_live::active(&app)?.verify_stamp(&app).map_err(fail)?;}
 // The SQL fallback uses full non-quantized geometry, not the native
 // MVT provenance. Do not write it under the namespace of an encoded tile.
 if sql_halo_fallbacks==0&&policy.is_some()&&current(){for(child,png) in outputs{
    checkpoint()?;
    let stamp=match detail_profile{"reduced-decoration"=>reduced_stamp(render_stamp),"flat-vector-preview"=>flat_preview_stamp(render_stamp),_=>render_stamp};let k=key(child,&ids,camera,night,fallback,stamp,policy.and_then(|p|p.stamp));
    if let Some(d)=disk_binding(&app){if let Some(ticket)=disk_ticket{d.store_l1_with_age_diagnostic(&k,ticket,png,None,&app.cache).await;}}else{app.cache.lock().unwrap().put(k,png);}
 }}
 let mut response=reply(result,false,start.elapsed(),&backend,sensor,terrain_kind,terrain_surface,terrain_grounding,real_imagery,z,aa_samples,Some(actual_samples),Some(detail_profile),requested_geometry_relief,Some(relief_report),&p.cloud_type,planar_coverage);
 if let Some(report)=coverage_report{
  response.headers_mut().insert("x-map-3d-coverage-resolved",report.resolved.to_string().parse().unwrap());
  response.headers_mut().insert("x-map-3d-coverage-fallback",report.conservative.to_string().parse().unwrap());
  response.headers_mut().insert("x-map-3d-coverage-exhausted",report.exhausted.to_string().parse().unwrap());
 }
 if sql_halo_fallbacks>0{
  response.headers_mut().insert("x-map-3d-source-fallback","managed-sql-halo".parse().unwrap());
  response.headers_mut().insert("x-map-3d-source-fallback-layers",sql_halo_fallbacks.to_string().parse().unwrap());
 }
 Ok(response)
}

/// Same saved layers and authorized source geometry as PNG, not a tilted raster.
/// Native source/export and Blender rendering use separate worker leases.
async fn blender_tile(app:Shared,t:Tile,mut p:Params,camera:r::Camera,headers:&axum::http::HeaderMap,peer:std::net::SocketAddr,viewport:Option<super::blender::ViewportWindow>)->ApiResult<Response>{
 let water_override=p.water_override()?;
 let light=r::Lighting::from_name(&p.lighting).map_err(bad)?;
 if p.geometry_relief_cm>oblique_displacement::MAX_RELIEF_CM{return Err(bad("geometry_relief_cm must be 0..30"))}
 let reference_lat=p.gsd_latitude.or(app.view.map(|v|v.lat)).unwrap_or(0.);
 if !reference_lat.is_finite()||reference_lat.abs()>85.051129{return Err(bad("3D sensor reference latitude outside Mercator"))}
 let sensor=Sensor{mode:match p.sensor.as_str(){"none"=>0,"optical"=>1,"pan"=>2,"pixel"=>3,"mono"=>4,_=>return Err(bad("invalid synthetic sensor mode"))},gsd_cm:p.gsd_cm,blur:p.blur,haze:p.haze,noise:p.noise,noise_kind:p.noise_kind,motion:p.motion,motion_angle:p.motion_angle,reference_lat_e6:(reference_lat*1e6).round() as i32,context_margin:0,contrast:p.contrast,exposure:p.exposure,saturation:p.saturation,gamma:p.gamma,shadows:p.shadows,highlights:p.highlights}.validate().map_err(bad)?;
 let mut weather=WeatherOptions::from_names(&p.weather,p.weather_intensity,&p.season,p.weather_seed).map_err(bad)?;
 let cloud=CloudType::from_name(&p.cloud_type).map_err(bad)?;
 let ids=layer_ids(&app,&p,t.z)?;
 let imagery=oblique_imagery::select(&app,p.imagery.as_deref(),p.imagery_opacity,&p.imagery_blend,t.z)?;
 if water_override.is_some()&&!imagery.empty(){return Err(bad("Global water styles require synthetic surfaces without measured imagery"));}
 let mapped_season=if weather.season!=0&&imagery.empty()&&ids.iter().any(|&i|app.layers[i].cfg.style.scene3d.as_ref().is_some_and(|s|s.source_detail)){let season=weather.season;weather.season=0;season}else{0};
 let rect=r::TileRect::new(t.z,t.x,t.y,t.span()).map_err(bad)?.with_halo(sensor.required_halo(t.z)).map_err(bad)?;
 let lighting=LightingOptions{quality:p.light_quality,ambient:p.ambient,ao:p.ao,shadow:p.shadow,softness:p.shadow_softness}.validate().map_err(bad)?;
 let illumination=super::blender::BlenderIllumination::validated(light,&p.blender_light,p.sun_azimuth,p.sun_elevation,p.sun_strength,p.artificial_light)?;
 let settings=super::blender::xyz_settings(headers,peer,&p.renderer,p.blender_device.as_deref(),p.blender_samples,p.blender_denoise,p.quality.as_str(),camera,light,rect,sensor,weather,cloud,lighting,p.fog_height_m,p.fog_visibility_m,p.weather_anisotropy,illumination,p.blender_advanced.as_deref(),&p.sky_model,p.sky_strength,p.sky_air,p.sky_dust)?;
 let generation=app.source_cache.final_cache_generation();
 let stamp=composite::final_source_stamp(&app,t,&ids).ok();
 // Acquire Blender admission before preparing its large independent scene;
 // native render_permit/cold guard release when live_impl returns.
 let _external=super::blender::xyz_slot(&settings).await?;
 checkpoint()?;
 p.renderer="raster".into();p.blender_advanced=None;
 let response=live_impl(app.clone(),t.z,t.x,t.y,"model.glb".into(),p,Some((camera,light,rect.halo,mapped_season,illumination)),Some(t)).await?;
 checkpoint()?;
 let mut output=super::blender::xyz_render(&app,t,ids.clone(),response,&settings).await?;
 output.headers_mut().insert("x-map-3d-water-style",water_override.map_or("source",|w|w.style).parse().unwrap());
 if generation!=app.source_cache.final_cache_generation()||stamp!=composite::final_source_stamp(&app,t,&ids).ok(){return Err(ApiError(StatusCode::CONFLICT,"3D source revised; retry tile".into()))}
 if let Some(window)=viewport{super::blender::crop_viewport(output,window).await}else{Ok(output)}
}

pub(super) async fn live(State(app):State<Shared>,AxPath((z,x,y,file)):AxPath<(u8,u32,u32,String)>,Query(p):Query<Params>)->ApiResult<Response>{
 live_impl(app,z,x,y,file,p,None,None).await
}
async fn live_impl(app:Shared,z:u8,x:u32,y:u32,file:String,p:Params,projected:Option<(r::Camera,r::Lighting,u8,u8,super::blender::BlenderIllumination)>,projected_view:Option<Tile>)->ApiResult<Response>{
 if request_guard::public_viewer_enabled(){return Err(disabled())}
 checkpoint()?;
 if !matches!(p.renderer.as_str(),"raster"|"auto"){return Err(bad("external or ray renderers are available only for server PNG tiles, not live GLB"));}
 if projected.is_none()&&p.has_water_settings(){return Err(bad("Global water styles require projected Blender PNG, not Live 3D"));}
 let water_override=p.water_override()?;
 if p.geometry_relief_cm!=0&&projected.is_none(){return Err(bad("experimental synthetic geometry relief is available only for server PNG tiles"));}
 if p.cloud_type!="auto"&&projected.is_none(){return Err(bad("explicit cloud type is available only for server PNG tiles"));}
 if !matches!(file.as_str(),"model.glb"|"tileset.json"){return Err(bad("unknown live 3D resource"))}
 if !(if projected.is_some(){10..=22}else{11..=22}).contains(&z){return Err(bad("unsupported 3D export zoom"))}
 if !(1..=300).contains(&p.fallback_height){return Err(bad("estimated building height must be 1..300 m"))}
 let view=match projected_view{Some(t)=>t,None=>Tile::new(z,x,y).map_err(bad)?};let ids=layer_ids(&app,&p,z)?;
 let imagery=oblique_imagery::select(&app,p.imagery.as_deref(),p.imagery_opacity,&p.imagery_blend,z)?;
 let _flight=cold_guard().await?;
 checkpoint()?;
 let permit=render_permit(&app).await?;
 checkpoint()?;
 let dem=tokio::task::spawn_blocking({let project=app.project_slug.clone();let shared=app.shared_dem.clone();let choice=p.dem.clone();move||terrain::select_oblique_dem(project.as_deref(),shared.as_ref(),choice.as_deref())}).await.map_err(|e|fail(e.into()))?.map_err(|_|bad("invalid or unavailable 3D DEM selector"))?;
 checkpoint()?;
 let profile=if let Some(d)=&dem{Some(terrain::oblique_dem_profile(d).await?)}else{None};
 checkpoint()?;
 let pad=if let Some((camera,_light,halo,_,illumination))=projected{
  let b=view.bounds();let max_h=r::mercator_height(r::MAX_HEIGHT_M,b[1].abs().max(b[3].abs())+10_000.);
  // Nadir geometry never shifts horizontally with height. A mountain in
  // a different part of a regional DEM therefore must not expand an urban
  // tile into a multi-kilometre query. Use an explicitly local shadow
  // horizon (1000 ground metres, or full bounded structure projection if
  // greater); very distant terrain shadows are an approximation.
  let water_shelf=ids.iter().filter_map(|&i|app.layers[i].cfg.style.scene3d.as_ref().and_then(|s|s.material)).filter(|m|m.kind==MaterialKind::Water).map(|m|water_override.map_or(m,|w|w.apply(m))).filter(|m|m.shallow_mix()>0.).map(|m|m.optical_shelf_m()).fold(0.,f64::max);
  let local_shadow=r::mercator_height(1000f64.max(water_shelf),b[1].abs().max(b[3].abs())+10_000.);
  let direction=illumination.shadow_direction();let slope=direction[0].hypot(direction[1])/direction[2];
  (if camera.tilt==0{(local_shadow.max(max_h*slope)/r::metres_per_pixel(z))+32.}else if let Some(profile)=profile{(profile.max_relative_projected_m+profile.max_structure_projected_m)*(f64::from(camera.tilt).to_radians().tan()+slope.max(1.54)*2.)/r::metres_per_pixel(z)+128.}else{max_h*(f64::from(camera.tilt).to_radians().tan()+slope)/r::metres_per_pixel(z)+256.})+f64::from(halo)
 }else{32.};
 // Projected Blender footprints are geographic: a fixed number of pixels
 // becomes a tiny physical distance at z21–22. Admit the full conservative
 // footprint and let measured source/mesh/output capacities govern work.
 // Legacy Live3D retains its existing bound. Reject nonphysical extents.
 if !pad.is_finite()||pad<0.||(projected.is_none()&&pad>50_000.)||(projected.is_some()&&pad*r::metres_per_pixel(z)>2.*r::WORLD){return Err(work_limit("3D source halo exceeds supported physical extent"));}
 // The same DEM coverage rule as PNG: no measured facets never means
 // inventing relief or suppressing otherwise valid source vectors.
 if !imagery.empty()&&dem.is_none(){return Err(work_limit("3D georeferenced imagery requires a measured DEM"));}
 let terrain_grid=if let (Some(d),Some(profile))=(&dem,profile){Some(terrain::oblique_dem_grid(d,profile,view,pad).await?)}else{None};
 checkpoint()?;
 let flat_preview=terrain_grid.as_ref().is_some_and(|g|!g.has_faces());
 if flat_preview&&!imagery.empty(){return Err(work_limit("selected DEM provides no measured terrain facets at this tile scale; zoom in or turn off imagery"));}
 let mut terrain_grid=terrain_grid.filter(|g|g.has_faces());
 if let (Some((camera,_light,halo,_,illumination)),Some(grid))=(projected,terrain_grid.as_mut()){
  let b=view.bounds();let lamp_margin=if illumination.fixtures(){r::mercator_height(45.,b[1].abs().max(b[3].abs()))/r::metres_per_pixel(z)}else{0.};
  grid.set_projected_visibility_direction(r::TileRect::new(z,view.x,view.y,view.span()).map_err(bad)?,camera,f64::from(halo)+lamp_margin,illumination.shadow_direction());
 }
 let reference=if flat_preview{0.}else{profile.map(|p|p.reference_m).unwrap_or(0.)};
 let image_grid=imagery.warp(&app,view.padded_bounds(pad),z).await?;
 checkpoint()?;
 let (mut scenes,flat_clipped,sql_halo_fallbacks)=prepare_scenes(&app,view,pad,&ids,true,flat_preview,terrain_grid.as_ref()).await?;
 if flat_preview{for (_,style,hint,_) in &mut scenes{flat_preview_style(style,hint);}}
 // The selected immutable source remains authoritative. Explicitly authorized
 // SQL halo fallback uses whole features, never artificial tile-edge rings.
 let source_maxzoom=if !app.direct_sql&&ids.iter().any(|&i|app.layers[i].scene.is_none()&&tegola_live::required(&app,&app.layers[i])){app.tegola.as_ref().map(|rt|rt.maxzoom())}else{None};
 let fallback=p.fallback_height;let roof_imagery=p.imagery_roofs;let geometry_relief=if z>=19{p.geometry_relief_cm}else{0};
 let mut uri=if p.layers.is_none(){format!("model.glb?fallback_height={fallback}")}else{format!("model.glb?fallback_height={fallback}&layers={}",percent_encode_layers(p.layers.as_deref().unwrap_or_default()))};
 if let Some(d)=&p.dem{uri.push_str(&format!("&dem={}",percent_encode_layers(d)));}
 if let Some(i)=&p.imagery{uri.push_str(&format!("&imagery={}&imagery_opacity={}&imagery_blend={}",percent_encode_layers(i),p.imagery_opacity,percent_encode_layers(&p.imagery_blend)));if roof_imagery{uri.push_str("&imagery_roofs=true");}}
 checkpoint()?;
 let worker_cancel=admission::client_cancellation();
 let capacity=projected.map(|_|map_tile_render_gpu::engine::live_scene::projected_capacity());
 let request_id=observability::request_id();
 let layer_names=ids.iter().map(|&i|app.layers[i].cfg.id.clone()).collect::<Vec<_>>();
 let worker=tokio::task::spawn_blocking(move||->anyhow::Result<_>{
  let _permit=permit;
  native_checkpoint(worker_cancel.as_deref())?;
  let mut mesh=capacity.map_or_else(r::Mesh::default,|c|r::Mesh::for_full_source_raster(c.mesh_bytes));
  if let Some(c)=capacity{tracing::debug!(target:"map_tile_render_gpu::blender",request_id,zoom=z,pad,mesh_triangle_limit=mesh.triangle_limit(),mesh_budget_bytes=c.mesh_bytes,glb_budget_bytes=c.glb_bytes,"Blender source preparation capacity");}
  // Only projected Blender receives physical woodland proxy placement. Do not duplicate strict DSM surfaces.
  if let Some((_,_,_,season,illumination))=projected{mesh.set_blender_night_fixtures(illumination.fixtures()&&image_grid.is_none()&&terrain_grid.as_ref().is_none_or(|d|d.allows_grounding()));if image_grid.is_none()&&terrain_grid.as_ref().is_none_or(|d|d.allows_grounding()){mesh.set_blender_forest_proxies(season);}}
  if let Some(im)=image_grid{mesh.set_imagery(im);mesh.set_imagery_roofs(roof_imagery);}
  let mut stats=SceneStats::default();
  // Keep the entire bounded DEM query as Blender shadow occluders, even
  // where it does not intersect the viewport. Only material overlays are
  // clipped to camera-visible faces; distant hills beyond horizon remain
  // explicitly approximate.
  if let Some(d)=&terrain_grid{d.append_with_occluders(&mut mesh,[166,170,144],projected.is_some())?;}
  let mut material_palette=MaterialPalette::new();
  if terrain_grid.is_some(){material_palette.insert(0,PbrMaterial::preset(MaterialKind::Ground));}
  for (_,style,_,order) in &scenes{
   if let Some(opts)=&style.scene3d{
    if let Some(m)=opts.material{material_palette.insert(*order,water_override.map_or(m,|w|w.apply(m)));}
    else if matches!(opts.role,Role::Building|Role::Tree|Role::Ground){
     material_palette.insert(*order,PbrMaterial::preset(match opts.role{Role::Building=>MaterialKind::Masonry,Role::Tree=>MaterialKind::Grass,_=>MaterialKind::Ground}));
    }
   }
  }
  let protected= scenes.iter().filter_map(|(_,style,_,order)|style.scene3d.as_ref().and_then(|o|o.material).filter(|m|matches!(m.kind,MaterialKind::Water|MaterialKind::Asphalt|MaterialKind::Unlit)).map(|_|*order)).collect::<std::collections::BTreeSet<_>>();
  for(scene,style,hint,order)in scenes{
   native_checkpoint(worker_cancel.as_deref())?;
   if let Err(e)=scene.append_oblique_mesh_with_terrain(view,pad,&style,hint,fallback as f64,order,&mut mesh,&mut stats,terrain_grid.as_ref()){
    let layer=layer_names.get(order.saturating_sub(1) as usize).map(String::as_str).unwrap_or("unknown");
    tracing::warn!(target:"map_tile_render_gpu::blender",request_id,stage="mesh_build",layer,triangles=mesh.triangles().len(),triangle_limit=mesh.triangle_limit(),error=%e,"3D source mesh failed");
    return Err(anyhow::anyhow!("{e} (layer {layer})"))
   }
  }
  native_checkpoint(worker_cancel.as_deref())?;
  if let Some((_,_,_,season,_))=projected{if season!=0{mesh.apply_mapped_season(season,|o|protected.contains(&o));}if geometry_relief!=0{oblique_displacement::apply(&mut mesh,z,geometry_relief)?;}}
  if let Some(c)=capacity{
   let result=map_tile_render_gpu::engine::live_scene::export_mercator_with_materials(&mesh,view.bounds(),view.padded_bounds(pad),reference,c,&material_palette);
   match &result{
    Ok(out)=>tracing::debug!(target:"map_tile_render_gpu::blender",request_id,stage="glb_export",mesh_triangles=mesh.triangles().len(),exported_faces=out.triangles,glb_bytes=out.glb.len(),buildings=stats.buildings,trees=stats.trees,asset_instances=stats.asset_instances,visibility_culled_features=stats.visibility_culled_features,visibility_culled_assets=stats.visibility_culled_assets,mesh_reserved_bytes=mesh.reserved_triangle_bytes(),glb_budget_bytes=c.glb_bytes,"Blender source mesh exported"),
    Err(e)=>tracing::warn!(target:"map_tile_render_gpu::blender",request_id,stage="glb_export",mesh_triangles=mesh.triangles().len(),glb_budget_bytes=c.glb_bytes,error=%e,"Blender source export failed")
   }
   result
  }else{map_tile_render_gpu::engine::live_scene::export_with_reference_materials(&mesh,view.bounds(),&uri,reference,&material_palette)}
 }).await;
 checkpoint()?;
 let mut result=worker.map_err(|_|work_limit("live 3D worker failed"))?.map_err(native_worker_error)?;
 if (!imagery.empty()&&imagery.versioned()&&!imagery.current())||dem.as_ref().is_some_and(|d|!d.unchanged()){return Err(ApiError(StatusCode::CONFLICT,"3D DEM revised; reload tileset".into()))}
 if sql_halo_fallbacks>0{tegola_live::active(&app)?.verify_stamp(&app).map_err(fail)?;}
 // No GLB cache is written until a revision-aware cache is introduced; bind
 // the standard tileset to exact content so a changed source cannot silently
 // produce geometry under stale bounds. Clients may access fresh GLBs directly.
 use sha2::{Digest,Sha256};let hash=Sha256::digest(&result.glb).iter().map(|b|format!("{b:02x}")).collect::<String>();
 if p.mesh_revision.as_ref().is_some_and(|v|v!=&hash){return Err(ApiError(StatusCode::CONFLICT,"3D mesh revised; reload tileset".into()))}
 if file=="tileset.json"{if let Some(original)=result.tileset["root"]["content"]["uri"].as_str(){result.tileset["root"]["content"]["uri"]=serde_json::Value::String(format!("{original}&mesh_revision={hash}"));}}
 let surface=if flat_preview{"none"}else{dem.as_ref().map(terrain::ObliqueDem::surface_kind).unwrap_or("none")};
 let grounding=if flat_preview{"no-measured-facets"}else{dem.as_ref().map(terrain::ObliqueDem::grounding_mode).unwrap_or("flat")};
 result.tileset["asset"]["extras"]["rustmap_terrain"]=serde_json::json!({"surface_kind":surface,"grounding_mode":grounding,"reference_m":if flat_preview{None}else{profile.map(|v|v.reference_m)},"reference_method":if flat_preview{None}else{profile.map(|v|v.reference_method)}});
 result.tileset["asset"]["extras"]["rustmap_source"]=serde_json::json!({"requested_xyz_zoom":z,"tegola_maxzoom":source_maxzoom,"flat_clipped_layers":flat_clipped,"managed_sql_halo_layers":sql_halo_fallbacks});
 let glb_size=result.glb.len();
 let (mime,bytes)=if file=="model.glb"{("model/gltf-binary",result.glb)}else{("application/json",serde_json::to_vec(&result.tileset).map_err(|e|fail(e.into()))?)};
 let mut response=([(header::CONTENT_TYPE,mime),(header::CACHE_CONTROL,"no-store")],bytes).into_response();
 response.headers_mut().insert("x-map-3d-source-faces",result.triangles.to_string().parse().unwrap());
 if projected.is_some(){response.headers_mut().insert("x-map-3d-projected-glb-bytes",glb_size.to_string().parse().unwrap());}
 if !imagery.empty(){response.headers_mut().insert("x-map-imagery","georeferenced-raster-drape".parse().unwrap());}
 response.headers_mut().insert("x-map-3d-terrain-surface",surface.parse().unwrap());
 response.headers_mut().insert("x-map-3d-terrain-grounding",grounding.parse().unwrap());
 if !flat_preview{if let Some(profile)=profile{response.headers_mut().insert("x-map-3d-reference-method",profile.reference_method.parse().unwrap());response.headers_mut().insert("x-map-3d-reference-m",format!("{:.3}",profile.reference_m).parse().unwrap());}}
 if let Some(cap)=source_maxzoom{response.headers_mut().insert("x-map-3d-source-maxzoom",cap.to_string().parse().unwrap());}
 response.headers_mut().insert("x-map-3d-flat-clipped-layers",flat_clipped.to_string().parse().unwrap());
 if sql_halo_fallbacks>0{response.headers_mut().insert("x-map-3d-source-fallback","managed-sql-halo".parse().unwrap());response.headers_mut().insert("x-map-3d-source-fallback-layers",sql_halo_fallbacks.to_string().parse().unwrap());}
 Ok(response)
}
fn percent_encode_layers(s:&str)->String{let mut o=String::new();for b in s.bytes(){if b.is_ascii_alphanumeric()||b"-_.~".contains(&b){o.push(b as char)}else{o.push_str(&format!("%{b:02X}"))}}o}

#[cfg(test)]
mod overview_coverage_tests{
 use super::*;
 #[test]fn water_styles_validate_and_override_only_water(){
  assert!(Params::default().water_override().ok().flatten().is_none());
  for (style,expected) in [("calm",[8,0,520,100]),("breeze",[12,32,520,100]),("wind",[23,100,520,90]),("coastal",[18,42,1200,100]),("offshore",[22,70,0,0])]{
   let p=Params{water_style:Some(style.into()),..Default::default()};
   let w=p.water_override().ok().flatten().expect("valid preset");
   assert_eq!([w.roughness,w.waves,w.shelf_m,w.shallow_mix],expected);
   let water=w.apply(PbrMaterial::preset(MaterialKind::Water));assert!(water.validate().is_ok());
   assert_eq!(water.water_shelf_m,Some(f32::from(expected[2])));
   assert_eq!(water.normal_strength,f32::from(expected[1])/100.);
   let land=PbrMaterial::preset(MaterialKind::Ground);
   assert_eq!(serde_json::to_value(w.apply(land)).unwrap(),serde_json::to_value(land).unwrap());
  }
  let custom=Params{water_style:Some("custom".into()),water_roughness:Some(0),water_waves:Some(400),water_shelf_m:Some(2000),water_shallow_mix:Some(0),..Default::default()};
  let w=custom.water_override().ok().flatten().unwrap();
  assert_eq!([w.roughness,w.waves,w.shelf_m,w.shallow_mix],[0,400,2000,0]);
  assert!(Params{water_style:Some("custom".into()),..Default::default()}.water_override().is_err());
  assert!(Params{water_style:Some("wind".into()),water_waves:Some(9),..Default::default()}.water_override().is_err());
  assert!(Params{water_waves:Some(9),..Default::default()}.water_override().is_err());
  assert!(Params{water_style:Some("bogus".into()),..Default::default()}.water_override().is_err());
  assert!(Params{water_style:Some("custom".into()),water_roughness:Some(101),water_waves:Some(1),water_shelf_m:Some(1),water_shallow_mix:Some(1),..Default::default()}.water_override().is_err());
 }

 #[test]fn cuda_compute_does_not_imply_3d_graphics(){
  for strict in [false,true]{
   for cuda in [false,true]{
    assert_eq!(oblique_policy("auto",strict,cuda).unwrap(),ObliquePolicy::Auto{fallback:!strict||cuda});
    assert_eq!(oblique_policy("wgpu",strict,cuda).unwrap(),ObliquePolicy::Wgpu);
    assert_eq!(oblique_policy("cpu",strict,cuda).is_ok(),!strict||cuda);
    assert!(oblique_policy("invalid",strict,cuda).is_err());
   }
  }
 }
 #[test]fn no_measured_facets_preview_is_flat_and_cache_isolated(){
  use map_tile_render_gpu::engine::{geometry::Style,oblique_scene::SceneStyle,scene_assets::AssetPlacement,building_appearance::BuildingAppearance};
  let mut style=Style{scene3d:Some(SceneStyle{role:Role::Building,fixed_height_m:Some(20.),assets:Some(AssetPlacement::default()),building_appearance:Some(BuildingAppearance::default()),..Default::default()}),..Default::default()};
  let mut hint=true;flat_preview_style(&mut style,&mut hint);assert!(!hint);
  let opts=style.scene3d.unwrap();assert_eq!(opts.role,Role::Ground);assert!(opts.assets.is_none()&&opts.building_appearance.is_none()&&opts.fixed_height_m.is_none());
  assert_eq!(opts.material.unwrap().kind,MaterialKind::Unlit);
  let stamp=[19;32];assert_ne!(flat_preview_stamp(stamp),stamp);assert_ne!(flat_preview_stamp(stamp),reduced_stamp(stamp));
 }
 #[test]fn no_measured_facets_retains_authorized_physical_source_detail(){
  use map_tile_render_gpu::engine::{geometry::{Scene,Style},oblique_scene::SceneStyle,oblique_road::RoadAppearance,scene_assets::{Asset,AssetPlacement,Placement}};
  let feature=|category:&str,geometry:serde_json::Value|serde_json::json!({"type":"Feature","properties":{"category":category,"highway":category,"height":"8","width":"5"},"geometry":geometry});
  let polygon=serde_json::json!({"type":"Polygon","coordinates":[[[0.0001,0.0001],[0.001,0.0001],[0.001,0.001],[0.0001,0.001],[0.0001,0.0001]]]});
  let line=serde_json::json!({"type":"LineString","coordinates":[[-0.001,0.0003],[0.001,0.0003]]});
  let point=serde_json::json!({"type":"Point","coordinates":[0.0002,0.0002]});
  let cases=[
   (feature("building",polygon.clone()),SceneStyle{role:Role::Building,source_detail:true,fixed_height_m:Some(9.),..Default::default()},true),
   (feature("residential",line.clone()),SceneStyle{role:Role::Ground,source_detail:true,road_appearance:Some(RoadAppearance::default()),..Default::default()},false),
   (feature("tree",point),SceneStyle{role:Role::Tree,source_detail:true,assets:Some(AssetPlacement{asset:Asset::Oak,placement:Placement::Points,min_zoom:17,detail_zoom:18,..Default::default()}),..Default::default()},false),
   (feature("footway",line),SceneStyle{role:Role::Ground,source_detail:true,road_appearance:Some(RoadAppearance::default()),..Default::default()},false),
   (feature("forest",polygon),SceneStyle{role:Role::Ground,source_detail:true,assets:Some(AssetPlacement{asset:Asset::ForestMix,placement:Placement::Scatter,min_zoom:15,detail_zoom:18,..Default::default()}),..Default::default()},false),
  ];
  for z in 10..=13{
   let tile=Tile::new(z,1<<(z-1),(1<<(z-1))-1).unwrap();
   let mut stats=SceneStats::default();let mut mesh=r::Mesh::default();
   for (raw,opts,building) in &cases{
    let scene=Scene::new(serde_json::from_value(raw.clone()).unwrap()).unwrap();
    let original:Style=serde_json::from_value(serde_json::json!({"width":1.,"fill":[0.6,0.5,0.4,1.],"stroke":[0.5,0.4,0.3,1.],"generalize":true,"feature_zoom":{"field":"category","default_range":[21,22],"categories":{}},"scene3d":opts})).unwrap();
    let mut fallback=original.clone();let mut hint=*building;flat_preview_style(&mut fallback,&mut hint);
    assert_eq!(hint,*building);assert_eq!(serde_json::to_value(&fallback).unwrap(),serde_json::to_value(&original).unwrap());
    let a=scene.vertices(tile,&fallback).unwrap();let b=scene.vertices(tile,&original).unwrap();assert_eq!(bytemuck::cast_slice::<_,u8>(&a),bytemuck::cast_slice::<_,u8>(&b));
    scene.append_oblique_mesh(tile,32.,&fallback,hint,10.,1,&mut mesh,&mut stats).unwrap();
   }
   assert_eq!(stats.buildings,1,"z{z}");assert_eq!(stats.roads,2,"z{z}");assert_eq!(stats.road_width_tagged,2,"z{z}");assert_eq!(stats.trees+stats.asset_instances,1,"z{z}");assert_eq!(stats.surfaces,1,"z{z}");
   assert!(mesh.triangles().iter().any(|t|!t.shadow&&t.vertices.iter().any(|p|p[2]>0.)),"z{z} source heights lost");
  }
 }
 #[test]fn road_winding_revisions_only_invalidate_flat_and_fallback_tiles(){
  use sha2::{Digest,Sha256};
  let dem=[37;32];let seed=b"example-render-identity";
  let mut old=Sha256::new();old.update(seed);old.update(dem);
  let mut current=Sha256::new();current.update(seed);update_terrain_stamp(&mut current,Some(&dem));
  let measured:[u8;32]=old.finalize().into();assert_eq!(measured,<[u8;32]>::from(current.finalize()));
  let mut old=Sha256::new();old.update(seed);old.update(b"flat");
  let mut current=Sha256::new();current.update(seed);update_terrain_stamp(&mut current,None);
  assert_ne!(old.finalize(),current.finalize());
  let mut old=Sha256::new();old.update(measured);old.update(b"dem-no-measured-facets-vector-preview-v1");
  assert_ne!(<[u8;32]>::from(old.finalize()),flat_preview_stamp(measured));
  assert_ne!(measured,flat_preview_stamp(measured));
 }
 #[test]fn regional_source_at_coarse_and_fine_zoom_never_invents_coverage(){
  use map_tile_render_gpu::engine::oblique_terrain::TerrainGrid;
  // Simulated known 2km regional source with actual values only inside
  // its extent. A coarse XYZ lattice may hit no complete facet; a fine
  // one must retain the measured surface, and a disjoint window is empty.
  let bounds=[-1000.,-1000.,1000.,1000.];
  for z in 5..=20{
   let step=r::metres_per_pixel(z)*8.;let origin=[-step*2.,-step*2.];
   let samples=(0..25).map(|i|{let x=origin[0]+step*(i%5)as f64;let y=origin[1]+step*(i/5)as f64;(x>=bounds[0]&&x<=bounds[2]&&y>=bounds[1]&&y<=bounds[3]).then_some(100.+x*0.01+y*0.005)}).collect();
   let grid=TerrainGrid::from_meters(origin,step,5,5,samples,100.).unwrap();
   assert_eq!(grid.has_faces(),step<=1000.,"z{z}");
   let missing=TerrainGrid::from_meters([10000.,10000.],step,5,5,vec![None;25],100.).unwrap();
   assert!(!missing.has_faces(),"z{z}");
  }
 }
}
