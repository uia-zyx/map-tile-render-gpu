//! Independent experimental XYZ PNG scene endpoint. Saved source authority,
//! cache lineage and admission are reused; the actual painter never calls the
//! legacy 2D renderer. A project can switch modes without changing its map.
use super::*;
use map_tile_render_gpu::engine::{oblique_raster as r,oblique_scene::{Role,SceneStats},oblique_pbr::{GpuPbrRenderer,MaterialKind,MaterialPalette,PbrMaterial}};
use std::time::{Duration,Instant};
use map_tile_render_gpu::engine::oblique_sensor::{self,Sensor};
use map_tile_render_gpu::engine::oblique_lighting::{self,LightingOptions};
use map_tile_render_gpu::engine::oblique_weather::{self,WeatherOptions};
#[derive(Deserialize)]
#[serde(default,deny_unknown_fields)]
pub(super) struct Params { tilt:u8,azimuth:u16,lighting:String,fallback_height:u16,layers:Option<String>,dem:Option<String>,mesh_revision:Option<String>,sensor:String,gsd_cm:u16,blur:u8,haze:u8,noise:u8,noise_kind:u8,imagery:Option<String>,imagery_opacity:u8,imagery_blend:String,imagery_roofs:bool,quality:String,light_quality:u8,ambient:u8,ao:u8,shadow:u8,shadow_softness:u8,motion:u8,motion_angle:u16,weather:String,weather_intensity:u8,season:String,weather_seed:u32,gsd_latitude:Option<f64>,contrast:u16,exposure:i16,saturation:u16 }
impl Default for Params{fn default()->Self {Self{tilt:45,azimuth:135,lighting:"day".into(),fallback_height:10,layers:None,dem:None,mesh_revision:None,sensor:"none".into(),gsd_cm:100,blur:2,haze:8,noise:3,noise_kind:1,imagery:None,imagery_opacity:100,imagery_blend:"normal".into(),imagery_roofs:false,quality:"auto".into(),light_quality:0,ambient:50,ao:60,shadow:70,shadow_softness:2,motion:0,motion_angle:0,weather:"clear".into(),weather_intensity:50,season:"summer".into(),weather_seed:1,gsd_latitude:None,contrast:100,exposure:0,saturation:100}}}
static COLD:std::sync::OnceLock<tokio::sync::Mutex<()>>=std::sync::OnceLock::new();
const VERSION:u8=11;
#[derive(Clone)]
enum Backend{Cpu,Gpu{device:Arc<std::sync::Mutex<GpuPbrRenderer>>,identity:wgpu::AdapterInfo}}
impl Backend{
 fn label(&self)->&'static str{match self{
  Self::Cpu=>"cpu-reference",Self::Gpu{identity,..}=>match (identity.backend,map_tile_render_gpu::gpu::is_hardware(identity)){
   (wgpu::Backend::Vulkan,true)=>"wgpu-vulkan-hardware",(wgpu::Backend::Vulkan,false)=>"wgpu-vulkan-software",
   (wgpu::Backend::Gl,true)=>"wgpu-gl-hardware",(wgpu::Backend::Gl,false)=>"wgpu-gl-software",
   (_,true)=>"wgpu-hardware",(_,false)=>"wgpu-software"
  }
 }}
 fn material_identity(&self,app:&App,ids:&[usize])->anyhow::Result<[u8;32]>{
  use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(b"3d-engine-material-v11");h.update(self.label().as_bytes());
  if let Self::Gpu{identity,..}=self{h.update(format!("{identity:?}").as_bytes());}
  // Scope also includes the saved project revision; explicit material/style
  // lineage ensures no accidental CPU/GPU or material cache aliases.
  for i in ids{let cfg=&app.layers[*i].cfg;h.update((*i as u64).to_le_bytes());h.update(serde_json::to_vec(&cfg.style)?);}
  Ok(h.finalize().into())
 }
}
static BACKEND:tokio::sync::OnceCell<Backend>=tokio::sync::OnceCell::const_new();
async fn backend()->ApiResult<Backend>{
 BACKEND.get_or_try_init(||async{
   let mode=std::env::var("MAP_OBLIQUE_BACKEND").unwrap_or_else(|_|"auto".into());
   if mode=="cpu"{return Ok(Backend::Cpu)}
   if !matches!(mode.as_str(),"auto"|"wgpu"){return Err(anyhow::anyhow!("MAP_OBLIQUE_BACKEND must be cpu, auto or wgpu"))}
   let strict=map_tile_render_gpu::gpu::hardware_required()?;
   match GpuPbrRenderer::new(mode=="auto").await{
    Ok(renderer)=>{let identity=renderer.adapter.clone();Ok(Backend::Gpu{device:Arc::new(std::sync::Mutex::new(renderer)),identity})},
    Err(_) if mode=="auto"&&!strict=>{tracing::info!(target:"map_tile_render_gpu::oblique","no physical 3D graphics adapter; explicit CPU reference fallback");Ok(Backend::Cpu)},
    Err(e)=>Err(e)
   }
 }).await.cloned().map_err(|_e|{tracing::warn!(target:"map_tile_render_gpu::oblique","3D GPU initialization failed");ApiError(StatusCode::SERVICE_UNAVAILABLE,"requested 3D backend unavailable".into())})
}

fn disabled()->ApiError{ApiError(StatusCode::FORBIDDEN,"Experimental 3D rendering is disabled in public viewer".into())}
fn work_limit(e:impl ToString)->ApiError{ApiError(StatusCode::UNPROCESSABLE_ENTITY,e.to_string())}
fn reply(bytes:Arc<Vec<u8>>,hit:bool,elapsed:Duration,backend:&Backend,sensor:Sensor,terrain_kind:&str,real_imagery:bool,z:u8,aa_requested:u32,aa_actual:Option<u32>,detail_profile:Option<&str>)->Response{
 let mut response=( [(header::CONTENT_TYPE,"image/png"),(header::CACHE_CONTROL,"no-store")],(*bytes).clone()).into_response();
 response.headers_mut().insert("x-map-3d-cache",if hit{"hit"}else{"rendered"}.parse().unwrap());
 response.headers_mut().insert("x-map-3d-terrain",terrain_kind.parse().unwrap());
 response.headers_mut().insert("x-map-3d-backend",backend.label().parse().unwrap());
 response.headers_mut().insert("x-map-3d-aa-requested",aa_requested.to_string().parse().unwrap());
 if let Some(samples)=aa_actual{response.headers_mut().insert("x-map-3d-aa-samples",samples.to_string().parse().unwrap());}
 if let Some(detail)=detail_profile{response.headers_mut().insert("x-map-3d-detail-profile",detail.parse().unwrap());}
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
 let adapter=match &selected{Some(Backend::Gpu{identity,..})=>Some(serde_json::json!({"backend":format!("{:?}",identity.backend),"name":identity.name,"vendor":identity.vendor,"device_type":format!("{:?}",identity.device_type),"hardware":map_tile_render_gpu::gpu::is_hardware(identity)})),_=>None};
 Ok(Json(serde_json::json!({"enabled":enabled,"experimental":true,"renderer":selected.as_ref().map(Backend::label).unwrap_or("disabled"),"adapter":adapter,"pbr":matches!(&selected,Some(Backend::Gpu{..})),"projection":"ground_registered_orthographic","maxzoom":22,"tilt":[0,30,45,60],"azimuth":[0,45,90,135,180,225,270,315],"lighting":["day","night"],"tile_size":256,"height_fallback":"explicit_estimate","terrain_source":"project_or_registered_dem","imagery":{"source":"saved-local-geotiff-cog","selector":["none","auto","layer-id"],"max_layers":4,"opacity":[0,100],"blend":["normal","multiply"],"requires_dem":true,"georeferenced":true,"roof_projection":true,"roof_projection_default":false,"roof_projection_live":"bounded"},"dem_selectors":["auto","off","project:<asset>","registry:<id>"],"obj_upload":false,"sensor":{"synthetic":true,"modes":["none","optical","pan","pixel","mono"],"gsd_cm":[10,1000],"blur":[0,8],"haze":[0,60],"noise":[0,20],"noise_kind":[0,1,2,3],"motion":[0,8],"motion_angle":[0,359],"contrast":[0,200],"exposure":[-100,100],"saturation":[0,200],"gsd_reference":"fixed_ground_latitude"},"quality":["auto","performance","high"],"geometry_lighting":{"quality":[0,1,2,3],"ambient":[0,100],"ao":[0,100],"shadow":[0,100],"shadow_softness":[0,8],"model":"geometry_depth_pcf_and_visible_horizon_ao"},"weather":{"modes":["clear","cloudy","fog","rain","snow"],"seasons":["spring","summer","autumn","winter"],"intensity":[0,100],"synthetic":true},"version":VERSION})))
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
 ids.retain(|&i|{let c=&app.layers[i].cfg;c.opacity>0.&&(c.min_zoom..=c.max_zoom).contains(&z)&&c.scale_range().includes(super::scale_visibility::xyz(z))
  &&!matches!(c.kind,Kind::Raster|Kind::Hillshade)&&c.vector_mbtiles.is_none()&&c.style.scene3d.as_ref().is_none_or(|s|s.role!=Role::Omit)});
 Ok(ids)
}
fn key(tile:Tile,ids:&[usize],camera:r::Camera,night:bool,fallback:u16,render_stamp:[u8;32],stamp:Option<[u8;32]>)->tile_cache::Key{
 tile_cache::Key::Oblique{version:VERSION,tile,layers:ids.to_vec(),tilt:camera.tilt,azimuth:camera.azimuth,night,fallback,render_stamp,source_stamp:stamp}
}
fn reduced_stamp(base:[u8;32])->[u8;32]{use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(base);h.update(b"reduced-decoration-v1");h.finalize().into()}
async fn cached_with_detail(app:&Shared,full:&tile_cache::Key,reduced:&tile_cache::Key)->Option<(Arc<Vec<u8>>,&'static str)>{
 if let Some(hit)=cached(app,full).await{return Some((hit,"full"))}
 cached(app,reduced).await.map(|hit|(hit,"reduced-decoration"))
}
fn disk_binding(app:&Shared)->Option<&disk_tile_cache::Binding>{app.disk_tiles.as_ref().or(app.oblique_disk_tiles.as_ref())}
async fn cached(app:&Shared,key:&tile_cache::Key)->Option<Arc<Vec<u8>>>{
 if app.disk_write_only||disk_binding(app).is_some_and(|d|d.write_only()){return None}
 if let Some(hit)=app.cache.lock().unwrap().get_fresh(key){return Some(hit)}
 if let Some(disk)=disk_binding(app){if !disk.write_only(){let v=disk.lookup(key).await?;app.cache.lock().unwrap().put(key.clone(),v.clone());return Some(v)}}None
}
fn building_hint(id:&str)->bool{id=="building"||id=="buildings"||id.starts_with("building-")||id.ends_with("-buildings")}
type PreparedScenes=Vec<(Arc<map_tile_render_gpu::engine::geometry::Scene>,map_tile_render_gpu::engine::geometry::Style,bool,u32)>;
async fn prepare_scenes(app:&Shared,view:Tile,pad:f64,ids:&[usize],has_measured_coverage:bool)->ApiResult<(PreparedScenes,usize)>{
 let z=view.z;
 let bbox=view.lonlat_bounds(pad);
 let mut scenes=Vec::new();let mut flat_clipped=0usize;
 let memo=source_cache::FailureMemo::default();
 for (rank,&idx) in ids.iter().enumerate().filter(|_|has_measured_coverage){
  let layer=&app.layers[idx];let mut style=layer.cfg.style.clone();
  let mut hint=building_hint(&layer.cfg.id);
  let scene=if let Some(scene)=layer.scene.clone(){scene}else if layer.dsn.is_some(){
    if tegola_live::required(&app,layer){let rt=tegola_live::active(&app)?;
      if !rt.oblique_complete_geometry(idx)&&style.scene3d.as_ref().is_none_or(|v|v.role==Role::Auto||v.role==Role::Building){
        // A clipped MVT polygon has artificial tile-edge rings, not actual
        // building facades. Render it flat; explicit extrusion asks for
        // complete geometry and therefore fails closed instead.
        if style.scene3d.as_ref().is_some_and(|v|v.role==Role::Building){return Err(work_limit("3D building layer requires retained full geometry in Tegola"));}
        let mut opts=style.scene3d.clone().unwrap_or_default();opts.role=Role::Ground;style.scene3d=Some(opts);hint=false;flat_clipped+=1;
      }
    }
    // Fetch with ORIGINAL saved style signature (3D-only paint never changes
    // compiler authorization). The enlarged bbox is an explicit requirement.
    let raw=source_cache::fetch_vector_diagnostic_with_tile(&app,idx,bbox,layer.cfg.style.feature_zoom.as_ref().map(|v|(v,z)),None,false,Some(&memo),Some(view),None,None).await.map_err(diagnostics::SourceRenderFailure::strict)?;
    raw.prepare().map_err(fail)?.0
  }else{continue};
  let prepared=if let Some((overlay,kind))=&layer.overlay{Arc::new(scene.joined_drawing(overlay,drawing_geometry_name(*kind)).map_err(fail)?)}else{scene};
  scenes.push((prepared,style,hint,(rank+1) as u32));
 }
 Ok((scenes,flat_clipped))
}
pub(super) async fn tile(State(app):State<Shared>,AxPath((z,x,y)):AxPath<(u8,u32,String)>,Query(p):Query<Params>)->ApiResult<Response>{
 if request_guard::public_viewer_enabled(){return Err(disabled())}
 let y=y.strip_suffix(".png").ok_or_else(||bad("3D tile must end with .png"))?.parse::<u32>().map_err(bad)?;
 let t=Tile::new(z,x,y).map_err(bad)?;let camera=r::Camera::new(p.tilt,p.azimuth).map_err(bad)?;
 let light=match p.lighting.as_str(){"day"=>r::Lighting::Day,"night"=>r::Lighting::Night,_=>return Err(bad("invalid 3D lighting"))};
 if !(1..=300).contains(&p.fallback_height){return Err(bad("estimated building height must be 1..300 m"))}
 let reference_lat=p.gsd_latitude.or(app.view.map(|v|v.lat)).unwrap_or(0.);
 if !reference_lat.is_finite()||reference_lat.abs()>85.051129{return Err(bad("3D sensor reference latitude outside Mercator"))}
 let sensor=Sensor{mode:match p.sensor.as_str(){"none"=>0,"optical"=>1,"pan"=>2,"pixel"=>3,"mono"=>4,_=>return Err(bad("invalid synthetic sensor mode"))},gsd_cm:p.gsd_cm,blur:p.blur,haze:p.haze,noise:p.noise,noise_kind:p.noise_kind,motion:p.motion,motion_angle:p.motion_angle,reference_lat_e6:(reference_lat*1e6).round() as i32,context_margin:if p.light_quality!=0{10}else{0},contrast:p.contrast,exposure:p.exposure,saturation:p.saturation}.validate().map_err(bad)?;
 let aa_samples:u32=match p.quality.as_str(){"auto"=>0,"performance"=>1,"high"=>4,_=>return Err(bad("invalid 3D quality"))};
 let light_options=LightingOptions{quality:p.light_quality,ambient:p.ambient,ao:p.ao,shadow:p.shadow,softness:p.shadow_softness}.validate().map_err(bad)?;
 let weather=WeatherOptions::from_names(&p.weather,p.weather_intensity,&p.season,p.weather_seed).map_err(bad)?;
 let extra_halo=f64::from(sensor.required_halo(z).max(if light_options.quality!=0{32}else{0}));
 let start=Instant::now();let ids=layer_ids(&app,&p,z)?;
 let imagery=oblique_imagery::select(&app,p.imagery.as_deref(),p.imagery_opacity,&p.imagery_blend,z)?;
 let real_imagery=!imagery.empty();
 let backend=backend().await?;
 let material_stamp=backend.material_identity(&app,&ids).map_err(fail)?;
 let dem=tokio::task::spawn_blocking({let project=app.project_slug.clone();let choice=p.dem.clone();move||terrain::select_oblique_dem(project.as_deref(),choice.as_deref())}).await.map_err(|e|fail(e.into()))?.map_err(|_|bad("invalid or unavailable 3D DEM selector"))?;
 let terrain_kind=if dem.is_some(){"dem"}else{"flat"};
 if real_imagery&&dem.is_none(){return Err(work_limit("3D georeferenced imagery requires a measured DEM"));}
 let render_stamp={use sha2::{Digest,Sha256};let mut h=Sha256::new();h.update(b"physical-dem-v1");h.update(material_stamp);if real_imagery{h.update(imagery.stamp(&app).map_err(fail)?);if p.imagery_roofs{h.update(b"roof-source-projection-v1");}}
 if let Some(d)=&dem{h.update(d.identity)}else{h.update(b"flat")}if sensor.mode!=0{h.update(b"synthetic-optical-v5");h.update(sensor.bytes());}h.update(aa_samples.to_le_bytes());if light_options.quality!=0{h.update(b"geometry-lighting-v1");h.update(light_options.bytes());}if weather.active(){h.update(b"procedural-atmosphere-v1");h.update(weather.bytes());}let result:[u8;32]=h.finalize().into();result};
 let policy=if imagery.versioned(){composite::final_source_stamp(&app,t,&ids).ok()}else{None};
 let night=light==r::Lighting::Night;let cache_key=key(t,&ids,camera,night,p.fallback_height,render_stamp,policy.and_then(|v|v.stamp));
 let reduced_key=key(t,&ids,camera,night,p.fallback_height,reduced_stamp(render_stamp),policy.and_then(|v|v.stamp));
 let current=||composite::final_source_stamp(&app,t,&ids).ok()==policy&&dem.as_ref().is_none_or(|d|d.unchanged())&&(!real_imagery||imagery.current());
 if policy.is_some(){if let Some((hit,detail))=cached_with_detail(&app,&cache_key,&reduced_key).await.filter(|_|current()){return Ok(reply(hit,true,start.elapsed(),&backend,sensor,terrain_kind,real_imagery,z,aa_samples,None,Some(detail)));}}
 // Bound all experimental cold render work process-wide.
 let _flight=tokio::time::timeout(Duration::from_secs(30),COLD.get_or_init(||tokio::sync::Mutex::new(())).lock()).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"3D renderer busy".into()))?;
 if policy.is_some(){if let Some((hit,detail))=cached_with_detail(&app,&cache_key,&reduced_key).await.filter(|_|current()){return Ok(reply(hit,true,start.elapsed(),&backend,sensor,terrain_kind,real_imagery,z,aa_samples,None,Some(detail)));}}
 let permit=app.permits.clone().acquire_owned().await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"3D renderer stopped".into()))?;
 let managed=ids.iter().any(|&i|app.layers[i].dsn.is_some()&&tegola_live::required(&app,&app.layers[i]));
 // The ordinary frozen Tegola generation may have exact-XYZ-only schedules;
 // do not manufacture a metatile query that its declared coverage cannot serve.
 // Local immutable vectors use 2x2 geographic tiles, encoding all four crops.
 let view=if policy.is_some()&&z>0&&!managed{Tile::metatile(z,x&!1,y&!1,2).map_err(bad)?}else{t};
 let bounds=view.bounds();let max_lat_scale=r::mercator_height(r::MAX_HEIGHT_M,bounds[1].abs().max(bounds[3].abs())+10_000.);
 let profile=if let Some(d)=&dem{Some(terrain::oblique_dem_profile(d).await?)}else{None};
 let pad=(if let Some(profile)=profile{(profile.max_relative_projected_m+profile.max_structure_projected_m)*(f64::from(camera.tilt).to_radians().tan()+if light_options.quality!=0{1.54}else{0.})/r::metres_per_pixel(z)+128.}else{camera.query_pad_px(z,max_lat_scale)})+extra_halo;if pad>50_000.{return Err(work_limit("3D source buffer too large at this zoom/latitude"));}
 let terrain_grid=if let (Some(d),Some(profile))=(&dem,profile){{let mut grid=terrain::oblique_dem_grid(d,profile,view,pad).await?;grid.set_visibility(r::TileRect::new(z,view.x,view.y,view.span()).map_err(bad)?,camera,extra_halo);Some(grid)}}else{None};
 let image_grid=imagery.warp(&app,view.padded_bounds(pad),z).await?;
 let (scenes,flat_clipped)=prepare_scenes(&app,view,pad,&ids,terrain_grid.as_ref().is_none_or(|g|g.has_faces())).await?;
 let disk_ticket=disk_binding(&app).map(|d|d.generation());let fallback=p.fallback_height;let roof_imagery=p.imagery_roofs;let worker_backend=backend.clone();
 let (outputs,actual_samples,detail_profile)=tokio::task::spawn_blocking(move||->anyhow::Result<_>{
    let _permit=permit;
    let build_mesh=|reduced:bool|->anyhow::Result<_>{
        let mut mesh=r::Mesh::default();let mut stats=SceneStats::default();let mut palette=MaterialPalette::new();
        if let Some(im)=image_grid.as_ref(){mesh.set_imagery(im.clone());mesh.set_imagery_roofs(roof_imagery);}
        let terrain_faces=if let Some(d)=&terrain_grid{palette.insert(0,PbrMaterial::preset(MaterialKind::Ground));d.append_with_occluders(&mut mesh,[166,170,144],light_options.quality!=0&&light_options.shadow!=0&&light==r::Lighting::Day)?}else{0};
        for (scene,style,hint,order) in &scenes{
          let mut reduced_style;
          let style=if reduced{reduced_style=style.clone();if let Some(opts)=&mut reduced_style.scene3d{
             if let Some(appearance)=&mut opts.building_appearance{appearance.facade_windows=false;appearance.roof_texture=false;}
             // Keep every mapped model and placement. Select cheaper existing
             // model LOD where representable, never suppress measured positions.
             if let Some(assets)=&mut opts.assets{assets.detail_zoom=22;}
          }&reduced_style}else{style};
          if let Some(opts)=&style.scene3d{
           if let Some(mat)=opts.material{palette.insert(*order,mat);}
           else if matches!(opts.role,Role::Building|Role::Tree|Role::Ground){
             palette.insert(*order,PbrMaterial::preset(match opts.role{Role::Building=>MaterialKind::Masonry,Role::Tree=>MaterialKind::Grass,_=>MaterialKind::Ground}));
           }
          }
          scene.append_oblique_mesh_with_terrain(view,pad,style,*hint,fallback as f64,*order,&mut mesh,&mut stats,terrain_grid.as_ref())?;
        }
        Ok((mesh,stats,palette,terrain_faces))
    };
    let ((mut mesh,stats,palette,terrain_faces),detail_profile)=match build_mesh(false){
      Ok(v)=>(v,"full"),
      Err(e) if e.to_string().contains("3D triangle budget exceeded")=>{
        tracing::debug!(target:"map_tile_render_gpu::oblique","retry with reduced illustrative mesh decoration");
        (build_mesh(true)?,"reduced-decoration")
      },
      Err(e)=>return Err(e)
    };
    let render_started=Instant::now();let rect=r::TileRect::new(z,view.x,view.y,view.span())?.with_halo(extra_halo as u8)?;if light_options.quality!=0{mesh.clear_flat_shadow_geometry();}
    let (mut rgba_source,size,triangles,submitted,tested,uploaded,actual_samples)=match &worker_backend{
     Backend::Cpu=>{let output=r::render_with_quality(&mesh,rect,camera,[229,231,211],light,aa_samples)?;(output.rgba,output.size,output.triangles,None,Some(output.tested_samples),None,output.aa_samples)},
     Backend::Gpu{device,..}=>{let output=device.lock().map_err(|_|anyhow::anyhow!("3D GPU lock poisoned"))?.render_with_quality_and_shadows(&mesh,rect,camera,[229,231,211],light,&palette,true,light_options.quality==0,aa_samples)?;(output.rgba,output.size,output.triangles,Some(output.submitted_triangles),None,Some(output.upload_bytes),output.aa_samples)}
    };
    if light_options.quality!=0{let t=Instant::now();let m=oblique_lighting::apply(&mesh,rect,camera,light,light_options,&mut rgba_source)?;tracing::debug!(target:"map_tile_render_gpu::oblique",elapsed_ms=t.elapsed().as_secs_f64()*1000.,quality=light_options.quality,raster_samples=m.raster_samples,shadow_samples=m.shadow_samples,shaded_pixels=m.shaded_pixels,"geometry lighting pass");}
    oblique_weather::apply(rect,camera,light,weather,&mut rgba_source)?;
    let (rgba_source,size)=if sensor.mode!=0{(oblique_sensor::apply(&rgba_source,rect,sensor)?,256*view.span() as usize)}else if rect.halo!=0{
       let core=256*view.span() as usize;let halo=rect.halo as usize;let mut crop=Vec::with_capacity(core*core*4);
       for y in 0..core{let start=((y+halo)*size+halo)*4;crop.extend_from_slice(&rgba_source[start..start+core*4]);}(crop,core)
    }else{(rgba_source,size)};
    let mut result=Vec::new();
    for dy in 0..u32::from(view.span()){for dx in 0..u32::from(view.span()){
        let mut rgba=Vec::with_capacity(256*256*4);for iy in 0..256{let offset=((dy as usize*256+iy)*size+dx as usize*256)*4;rgba.extend_from_slice(&rgba_source[offset..offset+1024]);}
        result.push((Tile::new(z,view.x+dx,view.y+dy)?,Arc::new(png(&rgba)?)));
    }}
    tracing::debug!(target:"map_tile_render_gpu::oblique",elapsed_ms=render_started.elapsed().as_secs_f64()*1000.,backend=worker_backend.label(),triangles,?submitted,?tested,?uploaded,buildings=stats.buildings,trees=stats.trees,supplied_height=stats.supplied_height,estimated_height=stats.estimated_height,inferred_levels=stats.inferred_levels,height_capped=stats.height_capped,terrain_faces,terrain_skipped=stats.terrain_skipped,road_width_tagged=stats.road_width_tagged,road_width_lanes=stats.road_width_lanes,road_width_estimated=stats.road_width_estimated,road_marking_segments=stats.road_marking_segments,asset_instances=stats.asset_instances,flat_clipped,actual_samples,visibility_culled_features=stats.visibility_culled_features,visibility_culled_assets=stats.visibility_culled_assets,shadow_only_buildings=stats.shadow_only_buildings,detail_profile,"oblique 3D render");Ok((result,actual_samples,detail_profile))
 }).await.map_err(|_|work_limit("3D worker failed"))?.map_err(|e|work_limit(e.to_string()))?;
 let result=outputs.iter().find(|(child,_)|*child==t).map(|(_,png)|png.clone()).ok_or_else(||work_limit("missing 3D tile crop"))?;
 if policy.is_some()&&current(){for(child,png) in outputs{
    let stamp=if detail_profile=="reduced-decoration"{reduced_stamp(render_stamp)}else{render_stamp};let k=key(child,&ids,camera,night,fallback,stamp,policy.and_then(|p|p.stamp));
    app.cache.lock().unwrap().put(k.clone(),png.clone());if let (Some(d),Some(ticket))=(disk_binding(&app),disk_ticket){d.store_with_age(&k,ticket,png,None).await;}
 }}
 Ok(reply(result,false,start.elapsed(),&backend,sensor,terrain_kind,real_imagery,z,aa_samples,Some(actual_samples),Some(detail_profile)))
}

/// Same saved layers and authorized source geometry as PNG, not a tilted raster.
pub(super) async fn live(State(app):State<Shared>,AxPath((z,x,y,file)):AxPath<(u8,u32,u32,String)>,Query(p):Query<Params>)->ApiResult<Response>{
 if request_guard::public_viewer_enabled(){return Err(disabled())}
 if !matches!(file.as_str(),"model.glb"|"tileset.json"){return Err(bad("unknown live 3D resource"))}
 if !(11..=22).contains(&z){return Err(bad("live 3D requires zoom 11–22"))}
 if !(1..=300).contains(&p.fallback_height){return Err(bad("estimated building height must be 1..300 m"))}
 let view=Tile::new(z,x,y).map_err(bad)?;let ids=layer_ids(&app,&p,z)?;
 let imagery=oblique_imagery::select(&app,p.imagery.as_deref(),p.imagery_opacity,&p.imagery_blend,z)?;
 let _flight=tokio::time::timeout(Duration::from_secs(30),COLD.get_or_init(||tokio::sync::Mutex::new(())).lock()).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"3D renderer busy".into()))?;
 let permit=app.permits.clone().acquire_owned().await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"3D renderer stopped".into()))?;
 let pad=32.;
 let dem=tokio::task::spawn_blocking({let project=app.project_slug.clone();let choice=p.dem.clone();move||terrain::select_oblique_dem(project.as_deref(),choice.as_deref())}).await.map_err(|e|fail(e.into()))?.map_err(|_|bad("invalid or unavailable 3D DEM selector"))?;
 let profile=if let Some(d)=&dem{Some(terrain::oblique_dem_profile(d).await?)}else{None};
 let reference=profile.map(|p|p.reference_m).unwrap_or(0.);
 if !imagery.empty()&&dem.is_none(){return Err(work_limit("3D georeferenced imagery requires a measured DEM"));}
 let terrain_grid=if let (Some(d),Some(profile))=(&dem,profile){Some(terrain::oblique_dem_grid(d,profile,view,pad).await?)}else{None};
 let image_grid=imagery.warp(&app,view.padded_bounds(pad),z).await?;
 let (scenes,_)=prepare_scenes(&app,view,pad,&ids,terrain_grid.as_ref().is_none_or(|g|g.has_faces())).await?;let fallback=p.fallback_height;let roof_imagery=p.imagery_roofs;
 let mut uri=if p.layers.is_none(){format!("model.glb?fallback_height={fallback}")}else{format!("model.glb?fallback_height={fallback}&layers={}",percent_encode_layers(p.layers.as_deref().unwrap_or_default()))};
 if let Some(d)=&p.dem{uri.push_str(&format!("&dem={}",percent_encode_layers(d)));}
 if let Some(i)=&p.imagery{uri.push_str(&format!("&imagery={}&imagery_opacity={}&imagery_blend={}",percent_encode_layers(i),p.imagery_opacity,percent_encode_layers(&p.imagery_blend)));if roof_imagery{uri.push_str("&imagery_roofs=true");}}
 let mut result=tokio::task::spawn_blocking(move||->anyhow::Result<_>{let _permit=permit;let mut mesh=r::Mesh::default();if let Some(im)=image_grid{mesh.set_imagery(im);mesh.set_imagery_roofs(roof_imagery);}let mut stats=SceneStats::default();if let Some(d)=&terrain_grid{d.append(&mut mesh,[166,170,144])?;}for(scene,style,hint,order)in scenes{scene.append_oblique_mesh_with_terrain(view,pad,&style,hint,fallback as f64,order,&mut mesh,&mut stats,terrain_grid.as_ref())?;}map_tile_render_gpu::engine::live_scene::export_with_reference(&mesh,view.bounds(),&uri,reference)}).await.map_err(|_|work_limit("live 3D worker failed"))?.map_err(|e|work_limit(e.to_string()))?;
 if (!imagery.empty()&&imagery.versioned()&&!imagery.current())||dem.as_ref().is_some_and(|d|!d.unchanged()){return Err(ApiError(StatusCode::CONFLICT,"3D DEM revised; reload tileset".into()))}
 // No GLB cache is written until a revision-aware cache is introduced; bind
 // the standard tileset to exact content so a changed source cannot silently
 // produce geometry under stale bounds. Clients may access fresh GLBs directly.
 use sha2::{Digest,Sha256};let hash=Sha256::digest(&result.glb).iter().map(|b|format!("{b:02x}")).collect::<String>();
 if p.mesh_revision.as_ref().is_some_and(|v|v!=&hash){return Err(ApiError(StatusCode::CONFLICT,"3D mesh revised; reload tileset".into()))}
 if file=="tileset.json"{if let Some(original)=result.tileset["root"]["content"]["uri"].as_str(){result.tileset["root"]["content"]["uri"]=serde_json::Value::String(format!("{original}&mesh_revision={hash}"));}}
 let (mime,bytes)=if file=="model.glb"{("model/gltf-binary",result.glb)}else{("application/json",serde_json::to_vec(&result.tileset).map_err(|e|fail(e.into()))?)};
 Ok(([(header::CONTENT_TYPE,mime),(header::CACHE_CONTROL,"no-store")],bytes).into_response())
}
fn percent_encode_layers(s:&str)->String{let mut o=String::new();for b in s.bytes(){if b.is_ascii_alphanumeric()||b"-_.~".contains(&b){o.push(b as char)}else{o.push_str(&format!("%{b:02X}"))}}o}
