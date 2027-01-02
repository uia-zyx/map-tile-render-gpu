//! Persisted, explicitly activated project scope. Trusted operator service, not
//! multi-user authorization. Configured data aliases are shared read-only;
//! render snapshots and cache namespaces are independent per project.
use super::*;
use anyhow::{anyhow,ensure};
use axum::extract::Form;
use map_tile_render_gpu::{
    catalog::FilterExpr,
    project::{ProjectDraft, ProjectNode, ProjectSource, ProjectStore, ProjectView,DrawingGeometry,valid_drawing_id,RevisionConflict,expected_header,valid_revision,project_history_enabled},
};
use serde_json::{json, Value};
use std::io::Read;
use tokio::sync::Mutex as AsyncMutex;
#[path = "tegola_compile.rs"]
pub(super) mod tegola_compile;
use map_tile_render_gpu::data::saved_select;
#[path = "saved_select_api.rs"]
pub(in crate::server) mod saved_select_api;

const RESIDENT: usize = 4;
const ASSET_MAX: u64 = 8 * 1024 * 1024;
type Service = Arc<Projects>;
struct Projects {
    base: Shared,
    store: ProjectStore,
    snapshots: AsyncMutex<LruCache<String, Shared>>,
    cache_budget: Arc<CacheBudget>,
    default_project: Option<String>,
}
fn slug(k: &str) -> ApiResult<()> {
    if k.is_empty()
        || k.len() > 80
        || k == "status"
        || !k
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(bad("invalid project slug"));
    }
    Ok(())
}
fn unavailable() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "project storage disabled".into(),
    )
}
fn unknown() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "unknown active project".into())
}
fn no_store(mut resp: Response) -> Response {
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    resp
}
fn combine(mut filters: Vec<FilterExpr>) -> Result<Option<FilterExpr>> {
    let filter = match filters.len() {
        0 => None,
        1 => filters.pop(),
        _ => Some(FilterExpr::And { children: filters }),
    };
    if let Some(f) = &filter {
        f.validate()?
    }
    Ok(filter)
}
pub(super) fn config_from_base(base: &Shared, title: String) -> ProjectDraft {
    ProjectDraft {
        title,
        direct_sql: false,
        shared_dem:None,
        style_library: Vec::new(),
        palettes: Vec::new(),
        view: base.view.map(|v| ProjectView {
            lon: v.lon,
            lat: v.lat,
            zoom: v.zoom,
        }),
        sources: base
            .layers
            .iter()
            .filter(|l|!external_mbtiles::registered(&l.cfg.id))
            .map(|l| ProjectSource::Configured {
                id: l.cfg.id.clone(),
                layer_id: l.cfg.id.clone(),
            })
            .collect(),
        nodes: base
            .layers
            .iter()
            .filter(|l|!external_mbtiles::registered(&l.cfg.id))
            .map(|l| {
                let c = &l.cfg;
                ProjectNode::Layer {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    source_id: c.id.clone(),
                    style_ref: None,
                    style: {
                        let mut style = c.style.clone();
                        style.pattern = None;
                        style.point_asset = None;
                        style
                    },
                    hillshade: c.hillshade.clone(),
                    raster_display:c.raster_display.clone(),
                    filter: None,
                    visible: c.visible,
                    opacity: c.opacity,
                    blend_mode: c.blend_mode,
                    min_zoom: c.min_zoom,
                    max_zoom: c.max_zoom,
                    min_scale_denominator: c.min_scale_denominator,
                    max_scale_denominator: c.max_scale_denominator,
                }
            })
            .collect(),
    }
}
enum Source {
    Configured(usize),
    Catalog(String, String),
    Query(saved_select_api::SavedQueryBinding,String),
    Local(Arc<Scene>),
    Drawing(Arc<Scene>,DrawingGeometry),
    Raster(PathBuf, Kind, Option<vector_mbtiles::RasterMetadata>),
    SharedVector(PathBuf, vector_mbtiles::Settings),
    SharedFgb(PathBuf,map_tile_render_gpu::data::native_store::SourceStoreConfig),
}
fn local_scene(store: &ProjectStore, k: &str, path: &str, budget: &mut u64) -> Result<Arc<Scene>> {
    // Limit this first slice to GeoJSON decoded directly (no GDAL / VSI / external drivers).
    anyhow::ensure!(
        (path.starts_with("data/")||path.starts_with("store:")) && path.to_ascii_lowercase().ends_with(".geojson"),
        "active local assets must be data/*.geojson"
    );
    let file = store.resolve_asset(k, path)?;
    let f = std::fs::File::open(file)?;
    let size = f.metadata()?.len();
    anyhow::ensure!(
        size <= *budget,
        "project local assets exceed aggregate size limit"
    );
    let mut data = String::new();
    f.take(ASSET_MAX + 1).read_to_string(&mut data)?;
    anyhow::ensure!(
        data.len() as u64 <= *budget,
        "project local assets exceed aggregate size limit"
    );
    *budget -= data.len() as u64;
    let geo = data.parse::<geojson::GeoJson>()?;
    Ok(Arc::new(Scene::new(geo)?))
}
fn build(
    base: &Shared,
    store: &ProjectStore,
    k: &str,
    draft: &ProjectDraft,
    cache_budget: Arc<CacheBudget>,
) -> Result<Shared> {
    draft.validate()?;
    ensure!(!draft.direct_sql||!request_guard::public_viewer_enabled(),"direct SQL mode is private; public viewer requires the configured cache policy");
    let mut src = HashMap::new();
    let mut overlays:HashMap<&str,(Arc<Scene>,DrawingGeometry)>=HashMap::new();
    let mut budget = ASSET_MAX;
    let mut local_scenes: HashMap<String, Arc<Scene>> = HashMap::new();
    let mut local_rasters: HashMap<String, PathBuf> = HashMap::new();
    let mut shared_mbtiles:HashMap<String,vector_mbtiles::RasterMetadata>=HashMap::new();
    let mut shared_vectors:HashMap<String,Vec<vector_mbtiles::Settings>>=HashMap::new();
    let mut raster_budget = 256 * 1024 * 1024u64;
    let mut shared_store_files=Vec::new();
    if let Some(dem)=&draft.shared_dem{shared_store_files.push(map_tile_render_gpu::project::SharedFileIdentity::from_token(&dem.path)?);}
    for x in &draft.sources {
        let (id, source) = match x {
            ProjectSource::Configured { id, layer_id } => {
                let idx = *base
                    .ids
                    .get(layer_id)
                    .context("unknown configured layer alias")?;
                (id, Source::Configured(idx))
            }
            ProjectSource::Catalog {
                id,
                source_id,
                table_id,
            } => {
                base.catalog.project_binding(source_id, table_id, None)?;
                (id, Source::Catalog(source_id.clone(), table_id.clone()))
            }
            ProjectSource::Query{id,source_id,sql,geometry,source_fingerprint,data_revision}=>{
                let request=saved_select_api::ValidateRequest{source_id:source_id.clone(),sql:sql.clone(),geometry:geometry.clone()};
                let (dsn,_,revision)=saved_select_api::resolve_authority_mode(base,&request,draft.direct_sql).map_err(|_|anyhow!("saved query authority unavailable"))?;
                anyhow::ensure!(data_revision.as_deref()==Some(revision.as_str()),"saved query revision differs");
                let fingerprint=source_fingerprint.clone().context("saved query metadata fingerprint required")?;
                let binding=saved_select_api::SavedQueryBinding{request,fingerprint,data_revision:revision,filter:None};
                anyhow::ensure!(binding.verify_mode(draft.direct_sql),"saved SELECT authority does not match project data mode");
                (id,Source::Query(binding,dsn))
            }
            ProjectSource::Drawing { id, geometry, revision,host_layer_id } => {
                let package=store.drawing_path(k,false)?;
                let value=drawings::invoke(&package,&json!({"op":"read","id":id,"geometry":geometry,"revision":revision}))?;
                let data=serde_json::to_vec(&value)?;
                anyhow::ensure!(data.len() as u64<=budget,"drawing snapshot exceeds project budget");
                budget-=data.len() as u64;
                let parsed=String::from_utf8(data)?.parse::<geojson::GeoJson>()?;
                let scene=Arc::new(Scene::new(parsed)?);
                if let Some(host)=host_layer_id{overlays.insert(host,(scene.clone(),*geometry));}
                (id,Source::Drawing(scene,*geometry))
            }
            ProjectSource::Asset { id, path, elevation, vector_layer } => {
                let ext = path.to_ascii_lowercase();
                let shared=path.starts_with("store:");
                let identity=if shared{Some(map_tile_render_gpu::project::SharedFileIdentity::from_token(path)?)}else{None};
                if let Some(identity)=identity.as_ref(){if !shared_store_files.contains(identity){shared_store_files.push(identity.clone());}}
                if let Some(selected)=vector_layer{
                    let file=store.resolve_asset(k,path)?;
                    if !shared_vectors.contains_key(path){
                        let vector_mbtiles::ArchiveDiscovery::Vector{layers,..}=vector_mbtiles::discover_shared(&file)? else{anyhow::bail!("selected archive is not vector MBTiles")};
                        shared_vectors.insert(path.clone(),layers);
                    }
                    let mut matches=shared_vectors[path].iter().filter(|s|&s.layer==selected);
                    let settings=matches.next().context("selected vector MBTiles layer missing")?.clone();
                    ensure!(matches.next().is_none(),"ambiguous vector MBTiles layer");
                    (id,Source::SharedVector(file,settings))
                } else if shared&&ext.ends_with(".fgb"){
                    let file=store.resolve_asset(k,path)?;
                    (id,Source::SharedFgb(file,map_tile_render_gpu::data::native_store::SourceStoreConfig::shared_fgb(path)?))
                } else if (path.starts_with("images/") || path.starts_with("data/") || shared)
                    && (ext.ends_with(".tif") || ext.ends_with(".tiff")
                        || ((path.starts_with("images/uploads/")||shared) && ext.ends_with(".mbtiles")))
                {
                    let file = if let Some(file) = local_rasters.get(path) {
                        file.clone()
                    } else {
                        let file = if path.starts_with("images/dem/") {
                            store.resolve_dem_asset(k, path)?
                        } else {
                            store.resolve_asset(k, path)?
                        };
                        let size = std::fs::metadata(&file)?.len();
                        // Shared physical TIFFs are read by the native bounded-window
                        // renderer, not copied/decoded into project asset memory.
                        if !shared{
                            anyhow::ensure!(size <= 32 * 1024 * 1024 && size <= raster_budget,"project raster asset size limit exceeded");
                            raster_budget -= size;
                        }
                        local_rasters.insert(path.clone(), file.clone());
                        file
                    };
                    let archive=if shared&&ext.ends_with(".mbtiles"){
                        if let Some(meta)=shared_mbtiles.get(path){Some(meta.clone())}else{
                            let meta=vector_mbtiles::discover_shared_raster(&file)?;
                            shared_mbtiles.insert(path.clone(),meta.clone());Some(meta)
                        }
                    }else{None};
                    (id, Source::Raster(file, if path.starts_with("images/dem/") || elevation.is_some() { Kind::Hillshade } else { Kind::Raster },archive))
                } else {
                    let scene = if let Some(scene) = local_scenes.get(path) {
                        scene.clone()
                    } else {
                        let scene = local_scene(store, k, path, &mut budget)?;
                        local_scenes.insert(path.clone(), scene.clone());
                        scene
                    };
                    (id, Source::Local(scene))
                }
            }
        };
        src.insert(id.as_str(), source);
    }
    let mut layers = Vec::new();
    fn visit(
        base: &Shared,
        src: &HashMap<&str, Source>,
        overlays:&HashMap<&str,(Arc<Scene>,DrawingGeometry)>,
        nodes: &[ProjectNode],
        ancestors: &[FilterExpr],
        scales: super::scale_visibility::ScaleRange,
        zooms: (u8,u8),
        query_group: Option<&str>,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        for node in nodes {
            match node {
                ProjectNode::Group {
                    id, query_source_id, filter,
                    children,
                    min_zoom,max_zoom,
                    min_scale_denominator,
                    max_scale_denominator,
                    ..
                } => {
                    if let Some(alias)=query_source_id {
                        let input=src.get(alias.as_str()).context("unknown query group source")?;
                        anyhow::ensure!(matches!(input,Source::Catalog(..)|Source::Query(..))||matches!(input,Source::Configured(i) if base.layers[*i].catalog_leaf.is_some()),"query group requires a catalog-bound PostGIS source");
                    }
                    let mut next = ancestors.to_vec();
                    if let Some(f) = filter {
                        next.push(f.clone())
                    }
                    visit(
                        base,
                        src,
                        overlays,
                        children,
                        &next,
                        scales.intersect(super::scale_visibility::ScaleRange::new(
                            *min_scale_denominator,
                            *max_scale_denominator,
                        )),
                        (zooms.0.max(min_zoom.unwrap_or(0)),zooms.1.min(max_zoom.unwrap_or(map_tile_render_gpu::tile::MAX_ZOOM))),
                        query_source_id.as_ref().map(|_|id.as_str()).or(query_group),
                        out,
                    )?;
                }
                ProjectNode::Layer {
                    id,
                    title,
                    source_id,
                    style,
                    style_ref,
                    hillshade,
                    raster_display,
                    filter,
                    visible,
                    opacity,
                    blend_mode,
                    min_zoom,
                    max_zoom,
                    min_scale_denominator,
                    max_scale_denominator,
                } => {
                    let mut effective = scales.intersect(super::scale_visibility::ScaleRange::new(
                        *min_scale_denominator,
                        *max_scale_denominator,
                    ));
                    let mut inherited = ancestors.to_vec();
                    if let Some(f) = filter {
                        inherited.push(f.clone())
                    }
                    let input = src
                        .get(source_id.as_str())
                        .context("unknown project source")?;
                    let mut query=None;let mut source_store=None;
                    let (kind, path, dsn, table, geometry_column, catalog_leaf, mut scene, vector_mbtiles) = match input
                    {
                        Source::Configured(i) => {
                            let l = &base.layers[*i];
                            if !source_zoom_editable(l){effective = effective.intersect(l.cfg.scale_range());}
                            let vector_mbtiles=if let Some(mut settings)=l.cfg.vector_mbtiles.clone(){
                                let mut filters=inherited.clone();if let Some(f)=settings.filter.take(){filters.insert(0,f);}
                                settings.filter=combine(filters)?;settings.validate_filter()?;Some(settings)
                            }else{None};
                            if let Some(mut store)=l.cfg.source_store.clone(){
                                let mut filters=inherited.clone();if let Some(f)=store.filter.take(){filters.insert(0,f);}
                                store.filter=combine(filters)?;source_store=Some(store);
                            }
                            let binding = if let Some(mut b) = l.catalog_leaf.clone() {
                                if let Some(f) = b.filter.take() {
                                    inherited.insert(0, f)
                                }
                                b.filter = combine(inherited)?;
                                Some(b)
                            } else {
                                anyhow::ensure!(
                                    inherited.is_empty()||vector_mbtiles.is_some()||source_store.is_some(),
                                    "filters require a catalog-bound PostGIS, configured native source or vector MBTiles source"
                                );
                                None
                            };
                            // Dynamic local sources are editable only under explicit
                            // server policy; fixed tile coverage is never widened.
                            let (source_min,source_max)=project_source_zoom_bounds(l);
                            anyhow::ensure!(
                                *min_zoom >= source_min && *max_zoom <= source_max,
                                "configured alias cannot widen source zoom limits"
                            );
                            (
                                l.cfg.kind,
                                l.cfg.path.clone(),
                                l.dsn.clone(),
                                l.cfg.table.clone(),
                                l.cfg.geometry_column.clone(),
                                binding,
                                l.scene.clone(),
                                vector_mbtiles,
                            )
                        }
                        Source::Catalog(s, t) => {
                            let binding =
                                base.catalog.project_binding(s, t, combine(inherited)?)?;
                            let dsn = base.catalog.leaf_dsn(&binding)?;
                            (
                                Kind::Postgis,
                                None,
                                Some(dsn),
                                None,
                                None,
                                Some(binding),
                                None,
                                None,
                            )
                        }
                        Source::Query(binding,dsn)=>{
                            let mut binding=binding.clone();binding.filter=combine(inherited)?;
                            query=Some(binding);
                            (Kind::Postgis,None,Some(dsn.clone()),None,None,None,None,None)
                        }
                        Source::SharedVector(path,settings)=>{
                            let mut settings=settings.clone();
                            settings.filter=combine(inherited)?;
                            settings.validate_filter()?;
                            (Kind::Vector,Some(path.clone()),None,None,None,None,None,Some(settings))
                        }
                        Source::SharedFgb(path,settings)=>{
                            let mut settings=settings.clone();settings.filter=combine(inherited)?;source_store=Some(settings);
                            (Kind::Vector,Some(path.clone()),None,None,None,None,None,None)
                        }
                        Source::Raster(path, kind, _) => {
                            anyhow::ensure!(
                                inherited.is_empty(),
                                "local raster filters are not supported"
                            );
                            (
                                *kind,
                                Some(path.clone()),
                                None,
                                None,
                                None,
                                None,
                                None,
                                None,
                            )
                        }
                        Source::Local(scene) | Source::Drawing(scene,_) => {
                            anyhow::ensure!(
                                inherited.is_empty(),
                                "local GeoJSON filters are not yet supported"
                            );
                            (
                                Kind::Geojson,
                                None,
                                None,
                                None,
                                None,
                                None,
                                Some(scene.clone()),
                                None,
                            )
                        }
                    };
                    let overlay=overlays.get(id.as_str()).cloned();
                    if let Some((local,geometry))=&overlay {
                        anyhow::ensure!(!matches!(kind,Kind::Raster|Kind::Hillshade) && vector_mbtiles.is_none() && (scene.is_some()||catalog_leaf.is_some()),"local additions require a configured vector or catalog source");
                        anyhow::ensure!(catalog_leaf.as_ref().is_none_or(|b|b.filter.is_none()) && style.spatial_mask.is_none(),"local additions do not support source filters or spatial masks");
                        if let Some(base_scene)=&scene{scene=Some(Arc::new(base_scene.joined_drawing(local,super::drawing_geometry_name(*geometry))?));}
                        anyhow::ensure!(*geometry!=DrawingGeometry::Point||style.symbol_passes.is_none(),"symbol passes do not support points");
                    }
                    anyhow::ensure!(style.symbol_passes.is_none() ||
                        (!matches!(input,Source::Drawing(_,DrawingGeometry::Point)) && !matches!(kind,Kind::Raster|Kind::Hillshade)&&scene.as_ref().is_none_or(|v|v.metadata().point_parts==0)),
                        "symbol passes require line/polygon geometry without point parts");
                    anyhow::ensure!(
                        style_ref.is_none() || !matches!(kind, Kind::Raster | Kind::Hillshade),
                        "linked styles require a vector layer"
                    );
                    anyhow::ensure!(
                        hillshade.is_none() || matches!(kind, Kind::Hillshade),
                        "hillshade settings require a hillshade source"
                    );
                    anyhow::ensure!(raster_display.is_none()||matches!(kind,Kind::Raster),"raster display settings require a raster source");
                    let effective_raster_display=raster_display.clone().or_else(|| if let Source::Configured(i)=input{base.layers[*i].cfg.raster_display.clone()}else{None});
                    let raster_mbtiles=match input{Source::Configured(i)=>base.layers[*i].cfg.raster_mbtiles.clone(),Source::Raster(_,_,archive)=>archive.clone(),_=>None};
                    if raster_mbtiles.is_some(){anyhow::ensure!(effective_raster_display.as_ref().is_none_or(|v|v.black>=0.&&v.white<=255.&&v.bands.is_none_or(|b|b.iter().all(|n|(1..=3).contains(n)))),"mounted raster MBTiles supports RGB bands 1..3");}
                    let native_min=raster_mbtiles.as_ref().map(|m|m.min_zoom).or_else(||vector_mbtiles.as_ref().filter(|_|matches!(input,Source::SharedVector(..))).and_then(|s|s.metadata.as_ref()).map(|m|m.min_zoom)).unwrap_or(0);
                    let native_max=raster_mbtiles.as_ref().map(|m|m.max_zoom).or_else(||vector_mbtiles.as_ref().filter(|_|matches!(input,Source::SharedVector(..))).and_then(|s|s.metadata.as_ref()).map(|m|m.max_zoom)).unwrap_or(map_tile_render_gpu::tile::MAX_ZOOM);
                    // An absent override inherits the operator's configured values.
                    // Each activation creates a fresh scoped tile cache.
                    let effective_hillshade = hillshade.clone().or_else(|| {
                        if let Source::Configured(i) = input {
                            base.layers[*i].cfg.hillshade.clone()
                        } else if matches!(kind, Kind::Hillshade) {
                            Some(HillshadeSettings::default())
                        } else {
                            None
                        }
                    });
                    out.push(Layer {
                        cfg: LayerConfig {
                            id: id.clone(),
                            title: title.clone(),
                            kind,
                            path,
                            dsn_env: None,
                            table,
                            geometry_column,
                            vector_mbtiles,
                            raster_mbtiles,
                            source_store,
                            postgis_simplify_m: if let Source::Configured(i) = input {
                                base.layers[*i].cfg.postgis_simplify_m
                            } else {
                                None
                            },
                            visible: *visible,
                            opacity: *opacity,
                            blend_mode: *blend_mode,
                            // Disjoint valid group/leaf ranges are intentionally
                            // empty: no renderer path can satisfy both bounds.
                            min_zoom: zooms.0.max(*min_zoom).max(native_min),
                            max_zoom: zooms.1.min(*max_zoom).min(native_max),
                            min_scale_denominator: effective.min,
                            max_scale_denominator: effective.max,
                            style: style.clone(),
                            hillshade: effective_hillshade,
                            raster_display:effective_raster_display,
                        },
                        scene,
                        overlay,
                        dsn,
                        catalog_leaf,
                        query,
                        cache_source_alias: source_id.clone(),
                        query_group: query_group.map(str::to_owned),
                    });
                }
            }
        }
        Ok(())
    }
    visit(
        base,
        &src,
        &overlays,
        &draft.nodes,
        &[],
        Default::default(),
        (0,map_tile_render_gpu::tile::MAX_ZOOM),
        None,
        &mut layers,
    )?;
    let patterns = match store.optional_pattern_root(k)? {
        Some(path) => PatternStore::at(&path)?,
        None => PatternStore::disabled(),
    };
    draft.validate_library_assets(&patterns)?;
    for layer in &layers {
        let style = &layer.cfg.style;
        if style.pattern.is_some() || style.point_asset.is_some() || style.civil_symbols || style.polygon_fills.is_some() {
            anyhow::ensure!(
                !matches!(layer.cfg.kind, Kind::Raster | Kind::Hillshade),
                "image symbols require vector layers"
            );
        }
        if let Some(p) = &style.pattern {
            patterns
                .get(&p.asset_id)
                .context("project pattern asset unavailable")?;
        }
        if let Some(p) = &style.point_asset {
            patterns
                .get(&p.asset_id)
                .context("project point asset unavailable")?;
        }
    }
    let ids = layers
        .iter()
        .enumerate()
        .map(|(i, l)| (l.cfg.id.clone(), i))
        .collect();
    masks::validate_layers(&layers, &ids)?;
    let view = draft
        .view
        .as_ref()
        .map(|v| View {
            lon: v.lon,
            lat: v.lat,
            zoom: v.zoom,
        })
        .or(base.view);
    // Shared device and global admission budgets are intentional. Each snapshot
    // has its OWN private LRU: equal layer identifiers cannot leak tile bytes.
    ensure!(shared_store_files.iter().all(|f|f.unchanged()),"shared dataset changed during project activation");
    let source_identities = source_cache::source_identities(&layers)?;
    let source_cache=base.source_cache.fork();
    Ok(Arc::new(App {
        disk_cache:base.disk_cache.clone(),
        disk_write_only:base.disk_write_only,
        disk_tiles:None,
        oblique_disk_tiles:None,
        source_cache,
        source_identities,
        diagnostics:diagnostics::DiagnosticStore::default(),
        tegola:None,
        tegola_activation_error:false,
        project_slug: Some(k.to_owned()),
        shared_store_files,
        shared_dem:draft.shared_dem.clone(),
        project_revision: None,
        direct_sql:draft.direct_sql,
        view,
        attribution: base.attribution.clone(),
        layers,
        catalog: base.catalog.clone(),
        ids,
        gpu: base.gpu.clone(),
        backend: base.backend.clone(),
        adapter: base.adapter.clone(),
        software: base.software,
        hardware_confirmed: base.hardware_confirmed,
        permits: base.permits.clone(),
        wms_permits: base.wms_permits.clone(),
        export_permits: base.export_permits.clone(),
        ai: base.ai.clone(),
        patterns,
        cache: Mutex::new(TilePngCache::new(
            tile_cache::PROJECT_ENTRIES,
            tile_cache::PROJECT_BYTES,
            cache_budget,
        )),
    }))
}
fn bind_disk_tiles(app:&mut Shared,draft:&ProjectDraft,revision:Option<&str>){
    if let Some(owned)=Arc::get_mut(app){
        owned.project_revision=revision.map(str::to_owned);
        let cache=owned.disk_cache.clone();
        owned.disk_tiles=if owned.direct_sql {None}else{cache.and_then(|cache|cache.bind(owned,draft,revision))};
    }
    super::tegola_live::bind(app,revision);
}
fn preview_snapshot_key(key:&str)->String{format!("partial-preview:{key}")}
/// Validate each declared DEM before a new project snapshot is admitted,
/// including after restart or replacement of a shared file. Do not treat
/// arbitrary RGB TIFFs as elevations on the strength of a stale declaration.
async fn validate_shared_elevations(draft:&ProjectDraft)->ApiResult<Vec<map_tile_render_gpu::project::SharedFileIdentity>>{
    draft.validate().map_err(bad)?;
    let mut identities=Vec::new();
    for selection in draft.shared_dem.iter().chain(draft.sources.iter().filter_map(|s|match s{ProjectSource::Asset{elevation:Some(dem),..}=>Some(dem),_=>None})){
        selection.validate().map_err(bad)?;
        let identity=map_tile_render_gpu::project::SharedFileIdentity::from_token(&selection.path).map_err(|_|bad("shared elevation unavailable"))?;
        terrain::validate_shared_dem(selection).await.map_err(ApiError::from)?;
        if !identity.unchanged(){return Err(bad("shared elevation changed during validation"))}
        if !identities.contains(&identity){identities.push(identity);}
    }
    Ok(identities)
}
fn verify_shared_elevations(app:&Shared,identities:&[map_tile_render_gpu::project::SharedFileIdentity])->ApiResult<()>{
    if identities.iter().all(|i|i.unchanged()&&app.shared_store_files.contains(i)){Ok(())}else{Err(bad("shared elevation changed during project activation"))}
}

impl Projects {
    async fn get_partial_preview(&self,key:&str,binding:&str)->ApiResult<Shared>{
        slug(key)?;
        if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"operator partial preview disabled".into()));}
        if binding.len()!=64||!binding.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')){return Err(bad("operator preview binding required"));}
        let revision=self.store.active_revision(key).map_err(fail)?.ok_or_else(unknown)?;
        let cache_key=preview_snapshot_key(key);
        let mut cache=self.snapshots.lock().await;
        if let Some(app)=cache.get(&cache_key){
            if app.tegola.as_ref().is_some_and(|rt|rt.preview_binding()==Some(binding)&&rt.style_revision()==revision&&rt.verify(app).is_ok())&&app.shared_store_files.iter().all(|f|f.unchanged()){return Ok(app.clone())}
        }
        cache.pop(&cache_key);
        let base=self.base.clone();let store=self.store.clone();let k=key.to_owned();let budget=self.cache_budget.clone();let expected=binding.to_owned();
        let (draft,current)=store.read_active_revision(&k).map_err(fail)?.ok_or_else(unknown)?;
        if current.as_deref()!=Some(revision.as_str()){return Err(revision_conflict());}
        let identities=validate_shared_elevations(&draft).await?;
        let app=tokio::task::spawn_blocking(move||{
            let mut app=build(&base,&store,&k,&draft,budget).map_err(fail)?;
            verify_shared_elevations(&app,&identities)?;
            // No persistent finished tile cache binding. The same verified
            // Tegola physical generation supplies only this private view.
            super::tegola_live::bind_preview(&mut app,current.as_deref()).map_err(|_|revision_conflict())?;
            if !app.tegola.as_ref().is_some_and(|rt|rt.preview_binding()==Some(expected.as_str())){return Err(revision_conflict());}
            Ok::<_,ApiError>(app)
        }).await.map_err(|e|fail(e.into()))??;
        cache.put(cache_key,app.clone());Ok(app)
    }
    async fn get(&self, key: &str) -> ApiResult<Shared> {
        slug(key)?;
        if !self.store.enabled() {
            return Err(unavailable());
        }
        let mut cache = self.snapshots.lock().await;
        if let Some(app) = cache.get(key) {
            if app.shared_store_files.iter().all(|f|f.unchanged()){return Ok(app.clone());}
        }
        cache.pop(key);
        let base = self.base.clone();
        let store = self.store.clone();
        let k = key.to_owned();
        let cache_budget = self.cache_budget.clone();
        let (draft,revision) = if base.disk_cache.is_some()||std::env::var_os("MAP_TEGOLA_PROJECT_EXPORT_ROOT").is_some(){
            store.read_active_revision(&k).map_err(fail)?.ok_or_else(unknown)?
        }else{(store.read_active(&k).map_err(fail)?.ok_or_else(unknown)?,None)};
        let identities=validate_shared_elevations(&draft).await?;
        let app = tokio::task::spawn_blocking(move || {
            // A saved configured alias can cease to exist when an operator
            // deliberately changes the imported source set (for example DEM
            // disabled). Preserve the saved project, surface its exact missing
            // binding in the trusted local studio and never substitute data.
            for source in &draft.sources {
                if let ProjectSource::Configured{layer_id,..}=source {
                    if !base.ids.contains_key(layer_id) {
                        let message=if request_guard::public_viewer_enabled(){
                            "Saved project data source unavailable".to_owned()
                        }else{
                            format!("Configured source {} is unavailable; restore it or edit project data bindings",observability::safe_id(layer_id))
                        };
                        return Err(ApiErrorData::typed(StatusCode::CONFLICT,&message,"configured_source_unavailable",false).at("catalog",None));
                    }
                }
            }
            let mut app=build(&base, &store, &k, &draft, cache_budget).map_err(fail)?;
            verify_shared_elevations(&app,&identities)?;
            bind_disk_tiles(&mut app,&draft,revision.as_deref());
            Ok::<_,ApiError>(app)
        })
        .await
        .map_err(|e| fail(e.into()))??;
        cache.put(key.to_owned(), app.clone());
        Ok(app)
    }
    async fn activate(
        &self,key:&str,draft:ProjectDraft,create:bool,preset:Option<builtin::Preset>,
    )->ApiResult<Value>{
        self.activate_checked(key,draft,create,preset,None,None).await
    }
    async fn activate_checked(
        &self,
        key: &str,
        mut draft: ProjectDraft,
        create: bool,
        preset: Option<builtin::Preset>,
        expected: Option<String>,
        rollback: Option<String>,
    ) -> ApiResult<Value> {
        slug(key)?;
        if !self.store.enabled() {
            return Err(unavailable());
        }
        if draft.sources.iter().filter(|v|matches!(v,ProjectSource::Query{..})).count()>8{return Err(bad("saved SELECT source budget exceeded"))}
        // All caller-supplied stamps are replaced by actual read-only DB metadata.
        tokio::time::timeout(std::time::Duration::from_secs(20),async{
         for source in &mut draft.sources{if let ProjectSource::Query{source_id,sql,geometry,source_fingerprint,data_revision,..}=source{
            let request=saved_select_api::ValidateRequest{source_id:source_id.clone(),sql:sql.clone(),geometry:geometry.clone()};
            let checked=saved_select_api::verify_request_mode(&self.base,&request,draft.direct_sql).await?;
            *source_fingerprint=Some(checked.verified.source_fingerprint);*data_revision=Some(checked.verified.data_revision);
         }}Ok::<(),ApiError>(())
        }).await.map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"saved SELECT metadata deadline exceeded".into()))??;
        draft.materialize_linked_styles().map_err(bad)?;
        let elevation_identities=validate_shared_elevations(&draft).await?;
        let action=if create{"create"}else if rollback.is_some(){"rollback"}else if preset.is_some(){"preset"}else{"save"};
        let mut cache = self.snapshots.lock().await;
        let base = self.base.clone();
        let store = self.store.clone();
        let k = key.to_owned();
        let cache_budget = self.cache_budget.clone();
        let (app,value)=tokio::task::spawn_blocking(move|| -> ApiResult<(Shared,Value)> {
            let existing=store.read_active(&k).map_err(fail)?.is_some();
            if create&&existing{return Err(ApiError(StatusCode::CONFLICT,"project already exists".into()))}
            if !create&&!existing{return Err(unknown())}
            if let Some(expected)=expected.as_deref(){
                if store.active_revision(&k).map_err(fail)?.as_deref()!=Some(expected){
                    return Err(revision_conflict());
                }
            }
            // Validate and build before any persistent mutation. Errors are
            // sanitized; filesystem/DB secrets must not reach HTTP clients.
            let mut app=build(&base,&store,&k,&draft,cache_budget.clone()).map_err(|_e|{
                tracing::warn!(target: "map_tile_render_gpu::live_projects", "project activation invalid");
                if draft.sources.iter().any(|s|matches!(s,ProjectSource::Asset{path,..} if path.starts_with("store:")&&path.to_ascii_lowercase().ends_with(".mbtiles"))){bad("invalid active project: shared MBTiles requires an indexed raster PNG/JPEG/WebP archive or an explicit valid vector layer; check file and layer settings")}else if draft.sources.iter().any(|s|matches!(s,ProjectSource::Asset{path,..} if path.starts_with("store:")&&path.to_ascii_lowercase().ends_with(".fgb"))){bad("invalid active project: shared FlatGeobuf requires an indexed physical file with 2D geometry and EPSG:4326 or EPSG:3857")}else{bad("invalid active project: check configured aliases, local GeoJSON/GeoTIFF, project symbol assets, filters and zoom limits")}
            })?;
            if create && !app.patterns.enabled() {
                let root=store.prepare_pattern_root(&k).map_err(fail)?;
                PatternStore::at(&root).map_err(fail)?;
                app=build(&base,&store,&k,&draft,cache_budget.clone()).map_err(fail)?;
            }
            if let Some(preset)=preset {
                // The primitive draft was validated before creating the store.
                // Only trusted packaged bytes can now enter this local scope.
                builtin::install(&app.patterns).map_err(fail)?;
                builtin::apply_draft(preset,&mut draft,&base).map_err(fail)?;
                app=build(&base,&store,&k,&draft,cache_budget.clone()).map_err(fail)?;
            }
            verify_shared_elevations(&app,&elevation_identities)?;
            let revision=store.write_active_versioned(&k,&draft,expected.as_deref(),rollback.as_deref()).map_err(history_error)?;
            if !app.direct_sql&&tegola_compile::manager::rebind_paint(&app,revision.as_deref()).is_err(){
                tracing::warn!(target:"map_tile_render_gpu::tegola","paint rebind not available; explicit activation required");
            }
            bind_disk_tiles(&mut app,&draft,revision.as_deref());
            Ok((app,json!({"id":k,"active":draft,"applied":true,"revision":revision})))
        }).await.map_err(|e|fail(e.into()))??;
        let mut app=app;
        if !create {
            if let Some(previous)=cache.peek(key) {
                if let Some(owned)=Arc::get_mut(&mut app) {
                    if owned.direct_sql==previous.direct_sql{owned.source_cache=previous.source_cache.clone();}
                }
            }
        }
        if tracing::enabled!(target:super::observability::TARGET,tracing::Level::DEBUG){
            let previous_scope_id=cache.peek(key).and_then(|a|a.disk_tiles.as_ref()).map_or(0,|d|d.diagnostic_scope());
            let scope_id=app.disk_tiles.as_ref().map_or(0,|d|d.diagnostic_scope());
            let project_id=super::observability::opaque_cache_key(&Some(key));
            tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),project_id,previous_scope_id,scope_id,action,scope_changed=previous_scope_id!=scope_id,"project_activation");
        }
        cache.put(key.to_owned(), app);
        Ok(value)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateDrawing {
    id:String, title:String, geometry:DrawingGeometry, expected_revision:String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppendDrawing {
    expected_revision:String, expected_data_revision:u32, feature:Value,
    #[serde(default)] name:String, #[serde(default)] note:String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnableLocalDrawing { id:String,layer_id:String,geometry:DrawingGeometry,expected_revision:String }
enum DrawingChange { Create(CreateDrawing), Append(String,AppendDrawing), Enable(EnableLocalDrawing) }
fn host_layer<'a>(nodes:&'a [ProjectNode],id:&str)->Option<&'a ProjectNode>{for n in nodes {match n{ProjectNode::Layer{id:key,..} if key==id=>return Some(n),ProjectNode::Group{children,..}=>if let Some(found)=host_layer(children,id){return Some(found)},_=>{}}}None}
fn known_drawing_geometry(s:&str)->Option<DrawingGeometry>{match s.to_ascii_lowercase().as_str(){"point"|"multipoint"=>Some(DrawingGeometry::Point),"linestring"|"multilinestring"=>Some(DrawingGeometry::Line),"polygon"|"multipolygon"=>Some(DrawingGeometry::Polygon),_=>None}}

fn drawing_error(error:anyhow::Error)->ApiError {
    match error.downcast_ref::<drawings::DrawingError>().map(|e|e.0) {
        Some(2)=>bad("invalid drawing geometry, title, attributes or drawing size limit"),
        Some(3)=>ApiError(StatusCode::CONFLICT,"drawing revision conflict; reload project or retry the prepared edit".into()),
        Some(4)=>ApiError(StatusCode::NOT_FOUND,"unknown managed drawing".into()),
        _=>{tracing::warn!(target: "map_tile_render_gpu::live_projects", "managed drawing storage unavailable");ApiError(StatusCode::SERVICE_UNAVAILABLE,"editable layer storage unavailable; check server logs".into())}
    }
}
async fn change_drawing(s:Service,k:String,change:DrawingChange)->ApiResult<Json<Value>>{
    slug(&k)?;
    if !s.store.enabled() || request_guard::public_viewer_enabled(){return Err(unavailable());}
    let mut cache=s.snapshots.lock().await;
    let base=s.base.clone();
    let store=s.store.clone();
    let budget=s.cache_budget.clone();
    let key=k.clone();
    let (app,value)=tokio::task::spawn_blocking(move||->ApiResult<(Shared,Value)>{
        let (mut draft,head)=store.read_active_revision(&key).map_err(fail)?.ok_or_else(unknown)?;
        let expected=match &change{DrawingChange::Create(r)=>&r.expected_revision,DrawingChange::Append(_,r)=>&r.expected_revision,DrawingChange::Enable(r)=>&r.expected_revision};
        if !valid_revision(expected){return Err(bad("valid project revision required"));}
        if head.as_deref()!=Some(expected.as_str()){return Err(revision_conflict());}
        let (request,id,create)=match change{
            DrawingChange::Create(r)=>{
                if !valid_drawing_id(&r.id){return Err(bad("invalid drawing identifier"));}
                let id=r.id.clone();
                draft.sources.push(ProjectSource::Drawing{id:id.clone(),geometry:r.geometry,revision:0,host_layer_id:None});
                draft.nodes.push(ProjectNode::Layer{id:id.clone(),title:r.title.clone(),source_id:id.clone(),
                    style:Style::default(),style_ref:None,hillshade:None,raster_display:None,filter:None,visible:true,opacity:1.,
                    blend_mode:Default::default(),min_zoom:0,max_zoom:map_tile_render_gpu::tile::MAX_ZOOM,
                    min_scale_denominator:None,max_scale_denominator:None});
                (json!({"op":"create","id":id,"geometry":r.geometry,"title":r.title}),id,true)
            }
            DrawingChange::Enable(r)=>{
                if !valid_drawing_id(&r.id){return Err(bad("invalid drawing identifier"));}
                let Some(ProjectNode::Layer{title,..})=host_layer(&draft.nodes,&r.layer_id) else{return Err(ApiError(StatusCode::NOT_FOUND,"unknown layer".into()));};
                let title=title.clone(); let id=r.id.clone();
                draft.sources.push(ProjectSource::Drawing{id:id.clone(),geometry:r.geometry,revision:0,host_layer_id:Some(r.layer_id)});
                (json!({"op":"create","id":id,"geometry":r.geometry,"title":title}),id,true)
            }
            DrawingChange::Append(id,r)=>{
                if !valid_drawing_id(&id){return Err(bad("invalid drawing identifier"));}
                if draft.sources.iter().any(|source|matches!(source,ProjectSource::Drawing{id:source_id,host_layer_id:Some(host),..} if source_id==&id && host_layer(&draft.nodes,host).is_none())){return Err(ApiError(StatusCode::NOT_FOUND,"local additions layer no longer exists".into()));}
                let source=draft.sources.iter_mut().find(|source|matches!(source,ProjectSource::Drawing{id:source_id,..} if source_id==&id)).ok_or_else(||ApiError(StatusCode::NOT_FOUND,"unknown managed drawing".into()))?;
                let ProjectSource::Drawing{geometry,revision,..}=source else{unreachable!()};
                if *revision!=r.expected_data_revision || *revision>=500{return Err(ApiError(StatusCode::CONFLICT,"drawing revision is stale or full".into()));}
                let request=json!({"op":"append","id":id,"geometry":geometry,"revision":*revision,"feature":r.feature,"name":r.name,"note":r.note});
                *revision+=1;
                (request,id,false)
            }
        };
        // Validate complete project settings before touching the local package.
        draft.materialize_linked_styles().map_err(bad)?;
        draft.validate().map_err(bad)?;
        let package=store.drawing_path(&key,create).map_err(drawing_error)?;
        drawings::invoke(&package,&request).map_err(drawing_error)?;
        // The native renderer sees only this immutable feature revision. Old
        // in-flight App snapshots cannot publish into the new revision namespace.
        let mut app=build(&base,&store,&key,&draft,budget).map_err(|_|bad("drawing cannot be rendered with the current project settings"))?;
        let revision=store.write_active_versioned(&key,&draft,head.as_deref(),None).map_err(history_error)?;
        bind_disk_tiles(&mut app,&draft,revision.as_deref());
        Ok((app,json!({"id":key,"active":draft,"applied":true,"revision":revision,"drawing_id":id})))
    }).await.map_err(|e|fail(e.into()))??;
    // Drawing data and project/PNG revisions are freshly built above. Only
    // immutable PostGIS query/parent data can cross this local drawing edit.
    let mut app=app;
    if let Some(previous)=cache.peek(&k){if let Some(owned)=Arc::get_mut(&mut app){if owned.direct_sql==previous.direct_sql{owned.source_cache=previous.source_cache.clone();}}}
    cache.put(k,app);
    Ok(Json(value))
}
async fn enable_local_drawing(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<EnableLocalDrawing>)->ApiResult<Json<Value>>{
    slug(&k)?;if !s.store.enabled()||request_guard::public_viewer_enabled(){return Err(unavailable());}
    let app=s.get(&k).await?;
    let layer=app.ids.get(&r.layer_id).and_then(|i|app.layers.get(*i)).ok_or_else(||ApiError(StatusCode::NOT_FOUND,"unknown layer".into()))?;
    if layer.overlay.is_some()||layer.cfg.vector_mbtiles.is_some()||layer.cfg.style.spatial_mask.is_some()||app.layers.iter().any(|l|l.cfg.style.spatial_mask.as_ref().is_some_and(|m|m.sources.iter().any(|m|m.layer_id==r.layer_id))){return Err(bad("layer already has local additions or is involved in a spatial mask"));}
    let geometry=if let Some(scene)=&layer.scene{known_drawing_geometry(scene.metadata().geometry_type)}else if let Some(binding)=&layer.catalog_leaf{
        if binding.filter.is_some(){return Err(bad("local additions do not support source filters"));}
        let meta=catalog::project_metadata(&app.catalog,binding.source_id(),&binding.table.id).await.map_err(|(status,msg)|ApiError(status,msg))?;
        meta["geometry_type"].as_str().and_then(known_drawing_geometry)
    }else{None};
    if geometry!=Some(r.geometry){return Err(bad("local additions require one declared point, line or polygon geometry type"));}
    change_drawing(s,k,DrawingChange::Enable(r)).await
}
async fn create_drawing(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<CreateDrawing>)->ApiResult<Json<Value>>{
    change_drawing(s,k,DrawingChange::Create(r)).await
}
async fn append_drawing(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>,Json(r):Json<AppendDrawing>)->ApiResult<Json<Value>>{
    change_drawing(s,k,DrawingChange::Append(id,r)).await
}
async fn list(State(s): State<Service>) -> ApiResult<Json<Value>> {
    if !s.store.enabled() {
        return Ok(Json(json!({"enabled":false,"projects":[]})));
    }
    let store = s.store.clone();
    let items = tokio::task::spawn_blocking(move || store.active_projects())
        .await
        .map_err(|e| fail(e.into()))?
        .map_err(fail)?;
    // Default navigation is advertised only for a verified current binding.
    // Merely saving a project, or opting into the worker, is not readiness.
    let default_project=if let Some(key)=s.default_project.as_ref(){
        match s.get(key).await{
            Ok(app) if app.direct_sql||compatible_tegola_ready(&app)=>Some(key.clone()),_=>None,
        }
    }else{None};
    Ok(Json(json!({"enabled":true,"projects":items.into_iter().map(|(id,title)|json!({"id":id,"title":title})).collect::<Vec<_>>(),"presets":builtin::available(&s.base),"default_project":default_project})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    title: String,
    #[serde(default = "yes")]
    clone_configured: bool,
    #[serde(default)]
    preset: Option<builtin::Preset>,
}
async fn create(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    Json(req): Json<Create>,
) -> ApiResult<Json<Value>> {
    let draft = if let Some(preset) = req.preset {
        builtin::project_draft(preset, &s.base, req.title).map_err(bad)?
    } else if req.clone_configured {
        config_from_base(&s.base, req.title)
    } else {
        ProjectDraft {
            title: req.title,
            direct_sql: false,
            view: None,
            shared_dem:None,
            sources: vec![],
            nodes: vec![],
            style_library: vec![],
            palettes: vec![],
        }
    };
    Ok(Json(s.activate(&k, draft, true, req.preset).await?))
}
async fn activate(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    headers: axum::http::HeaderMap,
    Json(draft): Json<ProjectDraft>,
) -> ApiResult<Json<Value>> {
    let expected=headers.get(header::IF_MATCH).map(|h|{
        h.to_str().ok().and_then(expected_header).map(str::to_owned).ok_or_else(||bad("invalid project revision"))
    }).transpose()?;
    Ok(Json(s.activate_checked(&k,draft,false,None,expected,None).await?))
}
async fn active(State(s): State<Service>, AxPath(k): AxPath<String>) -> ApiResult<Json<Value>> {
    slug(&k)?;
    if !s.store.enabled() {
        return Err(unavailable());
    }
    let store = s.store.clone();
    let project_id=super::observability::opaque_cache_key(&Some(k.as_str()));
    let value = tokio::task::spawn_blocking(move || -> ApiResult<Value> {
        let (d,revision)=store.read_active_revision(&k).map_err(fail)?.ok_or_else(unknown)?;
        Ok(json!({"id":k,"active":d,"applied":true,"revision":revision}))
    })
    .await
    .map_err(|e| fail(e.into()))??;
    if tracing::enabled!(target:super::observability::TARGET,tracing::Level::DEBUG){
        let revision_id=super::observability::opaque_cache_key(&value["revision"].as_str());
        tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),project_id,revision_id,"project_read");
    }
    Ok(Json(value))
}
fn revision_conflict()->ApiError{
    ApiError(StatusCode::CONFLICT,"project changed on server; refresh project history".into())
}
fn history_error(e:anyhow::Error)->ApiError{
    if e.downcast_ref::<RevisionConflict>().is_some(){revision_conflict()}else{fail(e)}
}
fn history_guard()->ApiResult<()>{
    if project_history_enabled(){Ok(())}else{
        Err(ApiError(StatusCode::FORBIDDEN,"project history is available only in the trusted local studio".into()))
    }
}
async fn revision_list(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>> {
    history_guard()?;slug(&k)?;
    if !s.store.enabled(){return Err(unavailable());}
    let store=s.store.clone();
    let value=tokio::task::spawn_blocking(move||store.revision_list(&k).map_err(fail)?.ok_or_else(unknown))
        .await.map_err(|e|fail(e.into()))??;
    Ok(Json(value))
}
fn revision_missing()->ApiError{ApiError(StatusCode::NOT_FOUND,"unknown project revision".into())}
async fn revision_diff(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>)->ApiResult<Json<Value>>{
    history_guard()?;slug(&k)?;
    if !s.store.enabled(){return Err(unavailable());}
    if !valid_revision(&id){return Err(bad("invalid project revision"));}
    let store=s.store.clone();
    let value=tokio::task::spawn_blocking(move||store.revision_diff(&k,&id).map_err(fail)?.ok_or_else(revision_missing))
        .await.map_err(|e|fail(e.into()))??;
    Ok(Json(value))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rollback { expected_revision:String }
async fn revision_rollback(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>,Json(req):Json<Rollback>)->ApiResult<Json<Value>>{
    history_guard()?;slug(&k)?;
    if !s.store.enabled(){return Err(unavailable());}
    if !valid_revision(&id)||!valid_revision(&req.expected_revision){return Err(bad("invalid project revision"));}
    let store=s.store.clone();let key=k.clone();let target=id.clone();
    let draft=tokio::task::spawn_blocking(move||store.revision_draft(&key,&target).map_err(fail)?.ok_or_else(revision_missing))
        .await.map_err(|e|fail(e.into()))??;
    let applied=s.activate_checked(&k,draft,false,None,Some(req.expected_revision),Some(id)).await?;
    Ok(Json(json!({"id":k,"applied":true,"revision":applied["revision"]})))
}

async fn scoped_sources(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
) -> ApiResult<Json<Value>> {
    let active = active(State(s), AxPath(k)).await?.0;
    Ok(Json(json!({"sources":active["active"]["sources"]})))
}
/// A private deployment may choose to treat configured dynamic layers'
/// scale/zoom values as editable defaults rather than read-only service limits.
/// Never widen a fixed vector/raster tile pyramid; its native coverage remains.
fn source_zoom_editable(layer:&Layer)->bool {
    std::env::var("MAP_PROJECT_EDITABLE_SOURCE_ZOOM").as_deref()==Ok("1")
        && (layer.cfg.vector_mbtiles.as_ref().and_then(|v|v.metadata.as_ref()).is_some()
            || layer.cfg.raster_mbtiles.is_some()
            || layer.cfg.source_store.as_ref().is_some_and(|s|s.is_shared_fgb())
            || matches!(layer.cfg.kind,Kind::Postgis|Kind::Clickhouse|Kind::Geoparquet)
            || (matches!(layer.cfg.kind,Kind::Geojson|Kind::Vector) && layer.scene.is_some() && layer.cfg.vector_mbtiles.is_none())
            || (matches!(layer.cfg.kind,Kind::Raster|Kind::Hillshade)
                && layer.cfg.path.as_ref().and_then(|p|p.extension()).and_then(|e|e.to_str())
                    .is_some_and(|e|matches!(e.to_ascii_lowercase().as_str(),"tif"|"tiff"))))
}
fn project_source_zoom_bounds(layer:&Layer)->(u8,u8) {
    if source_zoom_editable(layer){
        // Native vector tile coverage remains authoritative even when the
        // operator allows project users to change the saved default range.
        if let Some(meta)=layer.cfg.vector_mbtiles.as_ref().and_then(|v|v.metadata.as_ref()){
            (meta.min_zoom,meta.max_zoom)
        }else if let Some(meta)=&layer.cfg.raster_mbtiles{(meta.min_zoom,meta.max_zoom)}else{(0,map_tile_render_gpu::tile::MAX_ZOOM)}
    }else{(layer.cfg.min_zoom,layer.cfg.max_zoom)}
}
/// Presentation identity only, never a cache/SQL identity. The stock paper
/// source is distinguished by its exact bounded payload and known aliases,
/// not a loose name or geometry heuristic.
fn is_stock_paper(c:&LayerConfig,path:&Path)->bool {
    if !matches!(c.kind,Kind::Geojson)||!matches!(c.id.as_str(),"paper-color"|"paper-background")||path.file_name().and_then(|f|f.to_str())!=Some("paper-background.geojson"){return false;}
    const PAPER:&[u8]=b"{\"type\":\"FeatureCollection\",\"features\":[{\"type\":\"Feature\",\"properties\":{\"name\":\"White cartographic background (not geographic data)\"},\"geometry\":{\"type\":\"Polygon\",\"coordinates\":[[[-180,-85.0511287798066],[180,-85.0511287798066],[180,85.0511287798066],[-180,85.0511287798066],[-180,-85.0511287798066]]]}}]}\n";
    let mut bytes=Vec::new();std::fs::File::open(path).and_then(|f|f.take(PAPER.len() as u64+1).read_to_end(&mut bytes)).is_ok()&&bytes.as_slice()==PAPER
}
fn configured_data_identity(configured:&mut [Value],layers:&[Layer]){
    // All incoming aliases are already authorized by this project's available
    // sources endpoint. Do not emit path, DSN, SQL, filter or global hash.
    let mut files=std::collections::HashMap::<PathBuf,usize>::new();
    let mut resolved=std::collections::HashMap::<PathBuf,PathBuf>::new();
    for (value,l) in configured.iter_mut().zip(layers){
        if l.cfg.source_store.as_ref().is_some_and(|s|!s.is_shared_fgb()){value["data_source_key"]=json!(format!("source-{}",l.cfg.id));value["data_source_kind"]=json!(if matches!(l.cfg.kind,Kind::Clickhouse){"clickhouse"}else{"geoparquet"});value["data_source_name"]=json!(l.cfg.title);continue;}
        if l.catalog_leaf.is_some(){continue;}
        let Some(path)=l.cfg.path.as_ref() else {continue};
        let identity=resolved.entry(path.clone()).or_insert_with(||std::fs::canonicalize(path).unwrap_or_else(|_|path.clone())).clone();
        let next=files.len();let id=*files.entry(identity).or_insert(next);
        value["data_source_key"]=json!(format!("file-{id}"));
        value["data_source_kind"]=json!(if is_stock_paper(&l.cfg,path){"generated"}else{"file"});
        if let Some(name)=path.file_name().and_then(|f|f.to_str()){value["data_source_name"]=json!(name);}
    }
}
async fn available_sources(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
) -> ApiResult<Json<Value>> {
    if let Err(error)=s.get(&k).await{
        // A trusted operator may examine already-authorized choices to repair
        // a missing saved alias. No render, new source grant or silent rebind.
        if request_guard::public_viewer_enabled()||!error.2.as_ref().is_some_and(|d|d.code=="configured_source_unavailable"){
            return Err(error);
        }
    }
    let mut configured = super::layers(State(s.base.clone())).await.0;
    for (value,layer) in configured.iter_mut().zip(&s.base.layers) {
        let (lo,hi)=project_source_zoom_bounds(layer);
        value["project_zoom_bounds"]=json!([lo,hi]);
        value["project_zoom_editable"]=json!(source_zoom_editable(layer));
    }
    if !request_guard::public_viewer_enabled(){configured_data_identity(&mut configured,&s.base.layers);}
    Ok(Json(
        json!({"configured":configured,"catalog":s.base.catalog.public_manifest(),"manual_sql":manual_sql_enabled()}),
    ))
}
async fn scoped_metadata(
    State(s): State<Service>,
    AxPath((k, sid, tid)): AxPath<(String, String, String)>,
) -> ApiResult<Json<Value>> {
    s.get(&k).await?;
    let m = catalog::project_metadata(&s.base.catalog, &sid, &tid)
        .await
        .map_err(|(status, msg)| ApiError(status, msg))?;
    Ok(Json(m))
}
fn manual_sql_enabled()->bool{
    !request_guard::public_viewer_enabled()&&std::env::var("MAP_MANUAL_SQL").as_deref()==Ok("1")
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManualQueryRequest{source_alias:String,sql:String}
async fn scoped_manual_query(State(s):State<Service>,AxPath(k):AxPath<String>,Json(req):Json<ManualQueryRequest>)->ApiResult<Response>{
    if !manual_sql_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"manual SQL-WHERE editor disabled".into()));}
    s.get(&k).await?;
    let draft=s.store.read_active(&k).map_err(fail)?.ok_or_else(unknown)?;
    let source=draft.sources.iter().find(|source|match source{
        ProjectSource::Catalog{id,..}|ProjectSource::Configured{id,..}=>id==&req.source_alias,_=>false
    }).ok_or_else(||bad("unknown project PostGIS source alias"))?;
    let binding=match source{
        ProjectSource::Catalog{source_id,table_id,..}=>s.base.catalog.project_binding(source_id,table_id,None).map_err(|_|bad("unknown configured PostGIS table"))?,
        ProjectSource::Configured{layer_id,..}=>s.base.ids.get(layer_id).and_then(|i|s.base.layers[*i].catalog_leaf.clone()).ok_or_else(||bad("selected project source has no PostGIS catalog binding"))?,
        _=>return Err(bad("selected project source has no PostGIS catalog binding")),
    };
    let value=catalog::project_manual_query(&s.base.catalog,&binding,&req.sql).await.map_err(|(status,msg)|ApiError(status,msg))?;
    Ok(no_store(Json(value).into_response()))
}
async fn scoped_query_preview(
    State(s): State<Service>,
    AxPath((k, id)): AxPath<(String, String)>,
    Json(req): Json<catalog::PreviewRequest>,
) -> ApiResult<Response> {
    let app = s.get(&k).await?;
    let layer = app
        .ids
        .get(&id)
        .and_then(|i| app.layers.get(*i))
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "unknown project layer".into()))?;
    let binding = layer
        .catalog_leaf
        .as_ref()
        .ok_or_else(|| bad("selected project layer has no PostGIS catalog binding"))?;
    let value = catalog::project_query_preview(&app.catalog, binding, req)
        .await
        .map_err(|(status, msg)| ApiError(status, msg))?;
    Ok(no_store(Json(value).into_response()))
}
async fn scoped_health(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
) -> ApiResult<Json<Value>> {
    let app=s.get(&k).await?;
    let mut health=super::health(State(app.clone())).await.0;
    Ok(Json(health))
}
async fn scoped_disk_cache_clear(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Response>{
    if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"disk cache management disabled".into()));}
    let app=s.get(&k).await?;
    let binding=app.disk_tiles.as_ref().ok_or_else(||ApiError(StatusCode::CONFLICT,"persistent project cache unavailable".into()))?;
    let (removed,failed)=binding.clear().await.ok_or_else(||fail(anyhow::anyhow!("persistent cache clear failed")))?;
    binding.clear_l1(&app.cache);
    Ok(no_store(Json(json!({"removed":removed,"failed":failed,"complete":failed==0})).into_response()))
}
async fn scoped_layers(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
) -> ApiResult<Json<Vec<Value>>> {
    Ok(super::layers(State(s.get(&k).await?)).await)
}
async fn scoped_tilejson(
    State(s): State<Service>,
    AxPath((k, id)): AxPath<(String, String)>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Response> {
    let app = s.get(&k).await?;
    Ok(no_store(
        discovery::metadata(&app, &id, &format!("/api/projects/{k}"), &headers)?.into_response(),
    ))
}
async fn scoped_legend(State(s): State<Service>, AxPath(k): AxPath<String>) -> ApiResult<Response> {
    Ok(no_store(
        discovery::legend(s.get(&k).await?).await.into_response(),
    ))
}
async fn scoped_tile(
    State(s): State<Service>,
    AxPath((k, id, z, x, y)): AxPath<(String, String, u8, u32, String)>,
    Query(q): Query<TileQuery>,
) -> ApiResult<Response> {
    Ok(no_store(
        super::tile(State(s.get(&k).await?), AxPath((id, z, x, y)), Query(q)).await?,
    ))
}
async fn scoped_raster_mbtiles_tilejson(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>,headers:axum::http::HeaderMap)->ApiResult<Response>{
 let app=s.get(&k).await?;Ok(no_store(raster_mbtiles::metadata(&app,&id,&format!("/api/projects/{k}"),&headers)?))
}
async fn scoped_raster_mbtiles(State(s):State<Service>,AxPath((k,id,z,x,y)):AxPath<(String,String,u8,u32,String)>)->ApiResult<Response>{
 Ok(no_store(raster_mbtiles::tile(State(s.get(&k).await?),AxPath((id,z,x,y))).await?))
}
async fn scoped_mvt_tilejson(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>,headers:axum::http::HeaderMap)->ApiResult<Response>{
    let app=s.get(&k).await?;
    Ok(no_store(mvt::vector_metadata(&app,&id,&format!("/api/projects/{k}"),&headers)?.into_response()))
}
async fn scoped_mvt(
    State(s): State<Service>,
    AxPath((k, id, z, x, y)): AxPath<(String, String, u8, u32, String)>,
) -> ApiResult<Response> {
    Ok(no_store(
        mvt::tile(State(s.get(&k).await?), AxPath((id, z, x, y))).await?,
    ))
}
async fn scoped_aggregate_mvt(
    State(s):State<Service>,AxPath((k,z,x,y)):AxPath<(String,u8,u32,String)>,Query(q):Query<mvt::AggregateQuery>,
)->ApiResult<Response>{Ok(no_store(mvt::aggregate(State(s.get(&k).await?),AxPath((z,x,y)),Query(q)).await?))}
async fn scoped_composite(
    State(s): State<Service>,
    AxPath((k, z, x, y)): AxPath<(String, u8, u32, String)>,
    Query(q): Query<composite::CompositeQuery>,
) -> ApiResult<Response> {
    Ok(no_store(
        composite::composite_xyz(State(s.get(&k).await?), AxPath((z, x, y)), Query(q)).await?,
    ))
}
async fn scoped_oblique(State(s):State<Service>,AxPath((k,z,x,y)):AxPath<(String,u8,u32,String)>,axum::extract::ConnectInfo(peer):axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap,Query(q):Query<super::oblique::Params>)->ApiResult<Response>{
    Ok(no_store(super::oblique::tile(State(s.get(&k).await?),AxPath((z,x,y)),axum::extract::ConnectInfo(peer),headers,Query(q)).await?))
}
async fn scoped_viewport3d(State(s):State<Service>,AxPath((k,z)):AxPath<(String,u8)>,peer:axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap,Query(q):Query<super::oblique::Params>)->ApiResult<Response>{
    Ok(no_store(super::oblique::viewport(State(s.get(&k).await?),AxPath(z),peer,headers,Query(q)).await?))
}
async fn scoped_live3d(State(s):State<Service>,AxPath((k,z,x,y,file)):AxPath<(String,u8,u32,u32,String)>,Query(q):Query<super::oblique::Params>)->ApiResult<Response>{
    Ok(no_store(super::oblique::live(State(s.get(&k).await?),AxPath((z,x,y,file)),Query(q)).await?))
}
async fn scoped_blender_caps(AxPath(k):AxPath<String>,axum::extract::ConnectInfo(peer):axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap)->ApiResult<Response>{slug(&k)?;Ok(super::blender::capabilities(&headers,peer))}
async fn scoped_blender_start(State(s):State<Service>,AxPath(k):AxPath<String>,axum::extract::ConnectInfo(peer):axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap,Json(q):Json<super::blender::Request>)->ApiResult<Response>{
    super::blender::check_operator(&headers,peer,true)?;
    super::blender::start(&k,&headers,peer,s.get(&k).await?,q).await
}
async fn scoped_blender_status(AxPath((k,id)):AxPath<(String,String)>,axum::extract::ConnectInfo(peer):axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap)->ApiResult<Response>{slug(&k)?;super::blender::status(&k,&id,&headers,peer)}
async fn scoped_blender_cancel(AxPath((k,id)):AxPath<(String,String)>,axum::extract::ConnectInfo(peer):axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap)->ApiResult<Response>{slug(&k)?;super::blender::cancel(&k,&id,&headers,peer)}
async fn scoped_blender_image(AxPath((k,id)):AxPath<(String,String)>,axum::extract::ConnectInfo(peer):axum::extract::ConnectInfo<std::net::SocketAddr>,headers:axum::http::HeaderMap)->ApiResult<Response>{slug(&k)?;super::blender::image(&k,&id,&headers,peer).await}
async fn scoped_metatile_caps(State(s): State<Service>, AxPath(k): AxPath<String>) -> ApiResult<Json<Value>> {
    s.get(&k).await?;
    Ok(super::metatile::capabilities().await)
}
async fn scoped_metatile(
    State(s): State<Service>,
    AxPath((k,z,x,y)): AxPath<(String,u8,u32,String)>,
    Query(q): Query<super::metatile::QuerySpec>,
) -> ApiResult<Response> {
    Ok(no_store(super::metatile::render(State(s.get(&k).await?),AxPath((z,x,y)),Query(q)).await?))
}
async fn scoped_composite_preview(
    State(s): State<Service>,
    AxPath((k, z, x, y)): AxPath<(String, u8, u32, String)>,
    req: Result<Json<composite::CompositePreview>,axum::extract::rejection::JsonRejection>,
) -> ApiResult<Response> {
    Ok(no_store(
        composite::composite_preview(State(s.get(&k).await?), AxPath((z, x, y)), req).await?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialPreviewQuery {binding:String}
async fn scoped_partial_preview(
 State(s):State<Service>,AxPath((k,z,x,y)):AxPath<(String,u8,u32,String)>,Query(q):Query<PartialPreviewQuery>,
 req:Result<Json<composite::CompositePreview>,axum::extract::rejection::JsonRejection>,
)->ApiResult<Response>{
 let Json(req)=req.map_err(|e|ApiError(e.status(),"invalid operator preview body".into()))?;
 if !req.is_operator_partial_preview(){return Err(bad("operator partial preview requires explicit recovery without SQL refresh"));}
 let app=s.get_partial_preview(&k,&q.binding).await?;
 let revision=app.tegola.as_ref().ok_or_else(unavailable)?.style_revision().to_owned();
 let mut response=composite::composite_preview(State(app),AxPath((z,x,y)),Ok(Json(req))).await?;
 if s.store.active_revision(&k).map_err(fail)?.as_deref()!=Some(revision.as_str()){return Err(revision_conflict());}
 response.headers_mut().insert("x-map-preview",header::HeaderValue::from_static("partial"));
 Ok(no_store(response))
}
async fn scoped_partial_receipt(State(s):State<Service>,AxPath((k,receipt)):AxPath<(String,String)>,Query(q):Query<PartialPreviewQuery>)->ApiResult<Response>{
 diagnostics::receipt(s.get_partial_preview(&k,&q.binding).await?,receipt).await
}
async fn scoped_receipt(State(s):State<Service>,AxPath((k,receipt)):AxPath<(String,String)>)->ApiResult<Response>{diagnostics::receipt(s.get(&k).await?,receipt).await}
async fn scoped_attributes(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>,Query(q):Query<inspector::Page>)->ApiResult<Response>{inspector::page(s.get(&k).await?,id,q).await}
async fn scoped_wms_projections(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>>{
    s.get(&k).await?;wms::projections().await
}
async fn scoped_wms_plan(State(s):State<Service>,AxPath(k):AxPath<String>,Json(req):Json<wms::ExtentRequest>)->ApiResult<Json<Value>>{
    s.get(&k).await?;wms::extent_plan(Json(req)).await
}
async fn scoped_wms_caps(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>>{
    s.get(&k).await?;
    Ok(wms::large_capabilities().await)
}
async fn scoped_wmts(State(s):State<Service>,AxPath(k):AxPath<String>,headers:axum::http::HeaderMap,q:wmts::Kvp)->Response{
    match s.get(&k).await {
        Ok(app)=>no_store(wmts::wmts_at(app,q,&headers,&format!("/api/projects/{k}")).await),
        Err(err)=>wmts::scope_wmts_error(err)
    }
}
async fn scoped_ogc_landing(State(s):State<Service>,AxPath(k):AxPath<String>,headers:axum::http::HeaderMap,axum::extract::RawQuery(q):axum::extract::RawQuery)->Response{
    match s.get(&k).await{
        Ok(app)=>no_store(wmts::ogc_at(app,"",&headers,&format!("/api/projects/{k}"),q.as_deref()).await),
        Err(err)=>wmts::scope_ogc_error(err)
    }
}
async fn scoped_ogc_path(State(s):State<Service>,AxPath((k,path)):AxPath<(String,String)>,headers:axum::http::HeaderMap,axum::extract::RawQuery(q):axum::extract::RawQuery)->Response{
    match s.get(&k).await {
        Ok(app)=>no_store(wmts::ogc_at(app,&path,&headers,&format!("/api/projects/{k}"),q.as_deref()).await),
        Err(err)=>wmts::scope_ogc_error(err)
    }
}
async fn scoped_wms(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    Ok(no_store(
        wms::wms_at(s.get(&k).await?, q, &format!("/api/projects/{k}/wms")).await?,
    ))
}
async fn scoped_sheet_caps(State(s): State<Service>, AxPath(k): AxPath<String>) -> ApiResult<Json<Value>> {
    s.get(&k).await?;
    Ok(sheets::capabilities().await)
}
async fn scoped_sheet_plan(State(s): State<Service>, AxPath(k): AxPath<String>, Json(req):Json<sheets::Request>) -> ApiResult<Json<Value>> {
    sheets::plan(State(s.get(&k).await?),Json(req)).await
}
async fn scoped_sheet_download(State(s): State<Service>, AxPath(k): AxPath<String>, Json(req):Json<sheets::Request>) -> ApiResult<Response> {
    sheets::download_scoped(s.get(&k).await?,req,&k).await
}
async fn scoped_sheet_progress(State(s):State<Service>,AxPath(k):AxPath<String>,Query(req):Query<sheets::JobRequest>)->ApiResult<Response>{
    s.get(&k).await?;sheets::progress_scoped(&k,req)
}
async fn scoped_sheet_cancel(State(s):State<Service>,AxPath(k):AxPath<String>,Json(req):Json<sheets::JobRequest>)->ApiResult<Json<Value>>{
    s.get(&k).await?;sheets::cancel_scoped(&k,req)
}
async fn scoped_caps(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
) -> ApiResult<Json<Value>> {
    s.get(&k).await?;
    Ok(export::capabilities().await)
}
async fn scoped_export(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    Json(req): Json<export::ExportRequest>,
) -> ApiResult<Response> {
    export::download_json(State(s.get(&k).await?), Json(req)).await
}
async fn scoped_export_form(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    Form(req): Form<export::ExportForm>,
) -> ApiResult<Response> {
    export::download_form(State(s.get(&k).await?), Form(req)).await
}
async fn scoped_builtin_symbols(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
) -> ApiResult<Json<Value>> {
    super::builtin_symbols(State(s.get(&k).await?)).await
}
async fn scoped_pattern_import(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    headers: axum::http::HeaderMap,
    data: axum::body::Bytes,
) -> ApiResult<Response> {
    Ok(pattern::import(State(s.get(&k).await?.patterns.clone()), headers, data).await)
}
async fn scoped_pattern_preview(
    State(s): State<Service>,
    AxPath((k, id)): AxPath<(String, String)>,
) -> ApiResult<Response> {
    Ok(no_store(
        pattern::preview(State(s.get(&k).await?.patterns.clone()), AxPath(id)).await,
    ))
}
async fn scoped_ai_status(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
) -> ApiResult<Json<Value>> {
    Ok(ai::status(State(s.get(&k).await?)).await)
}
async fn scoped_ai_generate(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ai::GenerateRequest>,
) -> ApiResult<Json<Value>> {
    ai::generate(State(s.get(&k).await?), headers, Json(req)).await
}
async fn scoped_ai_chat(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ai_chat::ChatRequest>,
) -> ApiResult<Json<Value>> {
    ai_chat::chat(State(s.get(&k).await?), headers, Json(req)).await
}
async fn scoped_ai_project(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    headers: axum::http::HeaderMap,
    Json(req): Json<super::ai_project::Request>,
) -> ApiResult<Json<Value>> {
    super::ai_project::generate(State(s.get(&k).await?), headers, Json(req)).await
}
async fn scoped_ai_agent(
    State(s): State<Service>,
    AxPath(k): AxPath<String>,
    headers: axum::http::HeaderMap,
    Json(req): Json<super::ai_agent::AgentRequest>,
) -> ApiResult<Json<Value>> {
    let app=s.get(&k).await?;
    // Serialize the saved tree from the same project while the activation
    // lock prevents replacement of the effective snapshot. No lock is held
    // during provider calls or model-selected tools.
    let cache=s.snapshots.lock().await;
    if !cache.peek(&k).is_some_and(|active|Arc::ptr_eq(active,&app)){
        return Err(ApiError(StatusCode::CONFLICT,"active project changed; refresh GIS agent scope".into()));
    }
    let store=s.store.clone();let key=k.clone();
    let draft=tokio::task::spawn_blocking(move||store.read_active(&key))
        .await.map_err(|e|fail(e.into()))?.map_err(fail)?.ok_or_else(unknown)?;
    drop(cache);
    super::ai_agent::run_scoped(app,headers,req,draft).await
}
/// Get an immutable renderer snapshot and the corresponding saved revision
/// while activation is serialized by the same snapshot lock. No draft style
/// substitution or cross-project token lookup is allowed.
async fn qa_snapshot(s:&Service,k:&str,expected:&str)->ApiResult<Shared>{
    if !valid_revision(expected){return Err(bad("valid saved project revision required"));}
    let app=s.get(k).await?;
    let cache=s.snapshots.lock().await;
    if cache.peek(k).is_none_or(|current|!Arc::ptr_eq(current,&app)){return Err(revision_conflict());}
    let store=s.store.clone();let key=k.to_owned();
    let current=tokio::task::spawn_blocking(move||store.active_revision(&key).map_err(fail)).await.map_err(|e|fail(e.into()))??;
    if current.as_deref()!=Some(expected){return Err(revision_conflict());}
    drop(cache);Ok(app)
}
async fn scoped_map_vision_preview(State(s):State<Service>,AxPath(k):AxPath<String>,headers:axum::http::HeaderMap,Json(req):Json<super::ai_map_vision::PreviewRequest>)->ApiResult<Response>{
    if !super::ai_map_vision::configured()||!ai_chat::same_origin(&headers){return Err(ApiError(StatusCode::FORBIDDEN,"map vision requires server opt-in and same-origin project access".into()));}
    let app=qa_snapshot(&s,&k,&req.expected_revision).await?;
    Ok(no_store(super::ai_map_vision::preview(app,k,headers,req).await?.into_response()))
}
async fn scoped_map_vision_analyze(State(s):State<Service>,AxPath(k):AxPath<String>,headers:axum::http::HeaderMap,Json(req):Json<super::ai_map_vision::AnalyzeRequest>)->ApiResult<Response>{
    if !super::ai_map_vision::configured()||!ai_chat::same_origin(&headers){return Err(ApiError(StatusCode::FORBIDDEN,"map vision requires server opt-in and same-origin project access".into()));}
    let app=qa_snapshot(&s,&k,&req.expected_revision).await?;
    Ok(no_store(super::ai_map_vision::analyze(app,k,headers,req).await?.into_response()))
}
// Paint releases are independent of imports and active project revisions.
// A trusted stock template supplies appearance only; user source aliases,
// filters, tree order, custom layers, DEM, view and linked styles stay intact.
#[path = "builtin_style_refresh.rs"]
mod builtin_style_refresh;
pub(super) use builtin_style_refresh::refresh_existing_builtin_styles;
/// Operator-enabled regional example provisioning. The existing project API
/// validates each draft, installs its own symbols, and writes active.json.
pub(super) async fn seed_example_presets(store: ProjectStore, base: Shared) -> Result<()> {
    anyhow::ensure!(store.enabled(), "example presets require project storage");
    let service = Projects {
        store,
        base,
        snapshots: AsyncMutex::new(LruCache::new(NonZeroUsize::new(RESIDENT).unwrap())),
        cache_budget: CacheBudget::new(tile_cache::ALL_PROJECT_BYTES),
        default_project: None,
    };
    // For an attested regional example, pre-create all nine existing
    // cartographic families in addition to the comprehensive 3D catalog.
    // Generic/external catalogues keep the historical four seed contract.
    let scenes=builtin::regional_scene_drafts(&service.base,true,true,true);
    let managed_region=scenes.as_ref().is_ok_and(|drafts|!drafts.is_empty());
    let presets=if managed_region{&builtin::Preset::ALL[..]}else{&builtin::Preset::LEGACY[..]};
    for &preset in presets {
        let key = format!("example-{}", preset.slug());
        if let Some((mut existing,revision)) = service.store.read_active_revision(&key)? {
            if tegola_example_enabled(){continue;}
            // Refresh only the known example's immutable bundled catalog.
            // Legacy digest references and custom project styles remain intact.
            if let Some(path) = service.store.optional_pattern_root(&key)? {
                builtin::install(&PatternStore::at(&path)?)?;
            }
            let mut changed=preset==builtin::Preset::RussianTopo
                && builtin::upgrade_russian_road_masks(&mut existing)?;
            let mut mark=false;
            let needs_curve=match service.store.stock_curve_upgrade_done(&key){
                Ok(done)=>!done,
                Err(_)=>{tracing::warn!(target: "map_tile_render_gpu::live_projects", project=observability::safe_id(&key),"stock label marker unreadable; skipped migration");false}
            };
            if needs_curve{
                // Materialize the exact stock appearance, including font
                // roles and configured zoom limits. Comparing just a name or
                // a paint color would overwrite user-tailored labels.
                let stock=builtin::project_draft(preset,&service.base,existing.title.clone())
                    .and_then(|mut d|{builtin::apply_draft(preset,&mut d,&service.base)?;Ok(d)});
                match stock{
                    Ok(stock)=>{changed|=builtin::upgrade_stock_curve_labels(&mut existing,&stock)?;mark=true;}
                    Err(_)=>tracing::warn!(target: "map_tile_render_gpu::live_projects", project=observability::safe_id(&key),"stock label comparison unavailable; kept existing labels"),
                }
            }
            if changed{
                match service.activate_checked(&key,existing,false,None,revision,None).await{
                    Ok(_) => tracing::info!(target: "map_tile_render_gpu::live_projects", project=%key,"unchanged default road/stream appearance upgraded"),
                    Err(ApiErrorData(_, _message, _)) => {
                        tracing::warn!(target: "map_tile_render_gpu::live_projects", project=observability::safe_id(&key),"kept existing project unchanged");
                        mark=false;
                    }
                }
            }
            if mark&&service.store.mark_stock_curve_upgrade(&key).is_err(){
                tracing::warn!(target: "map_tile_render_gpu::live_projects", project=observability::safe_id(&key),"stock label migration marker unavailable");
            }
            continue;
        }
        let draft = match builtin::project_draft(preset, &service.base, preset.title().into()) {
            Ok(draft)=>draft,
            Err(_) if !builtin::Preset::LEGACY.contains(&preset)=>{
                tracing::warn!(target:"map_tile_render_gpu::live_projects",project=%key,"regional cartographic preset unavailable; existing projects retained");
                continue;
            },
            Err(error)=>return Err(error),
        };
        match service.activate(&key, draft, true, Some(preset)).await {
            Ok(_) => {
                if service.store.mark_stock_curve_upgrade(&key).is_err(){tracing::warn!(target: "map_tile_render_gpu::live_projects", project=%key,"stock label migration marker unavailable");}
                tracing::info!(target: "map_tile_render_gpu::live_projects", project=%key, "example style provisioned");
            },
            Err(ApiErrorData(StatusCode::CONFLICT, _, _)) => {
                // A concurrent create won; never overwrite it.
            }
            Err(ApiErrorData(_, _, _)) if !builtin::Preset::LEGACY.contains(&preset)=>{
                tracing::warn!(target:"map_tile_render_gpu::live_projects",project=%key,"regional cartographic preset not provisioned; existing projects retained");
            },
            Err(ApiErrorData(_, message, _)) => bail!("cannot provision example project {key}: {message}"),
        }
    }
    // Existing scene paint is refreshed separately at every renderer startup.
    // Seeding creates missing projects only; importing data is not a style update.
    match scenes {
        Ok(drafts)=>for (key,draft) in drafts {
            if service.store.read_active(&key)?.is_some(){continue;}
            match service.activate(&key,draft,true,None).await {
                Ok(_)=>tracing::info!(target:"map_tile_render_gpu::live_projects",project=%key,"regional synthetic scene provisioned"),
                Err(ApiErrorData(StatusCode::CONFLICT,_,_))=>{},
                Err(_)=>tracing::warn!(target:"map_tile_render_gpu::live_projects",project=%key,"regional synthetic scene not provisioned; existing projects retained"),
            }
        },
        Err(_)=>tracing::warn!(target:"map_tile_render_gpu::live_projects","regional synthetic scene materials unavailable; ordinary map projects retained"),
    }
    Ok(())
}

// Fresh regional installations get a deliberately named basic vector map,
// not an approximation silently substituted for the full topographic styles.
const TEGOLA_EXAMPLE_PROJECT:&str="example-tegola-base";
fn tegola_example_enabled()->bool{std::env::var("MAP_TEGOLA_EXAMPLE_BOOTSTRAP").as_deref()==Ok("1")}
fn compatible_tegola_status(status:&Value)->bool{
    // Runtime status is a boolean, unlike the compiler plan's array of issues.
    // Missing or malformed capability is NOT an affirmative readiness proof.
    status["selected"].as_bool()==Some(true)&&status["available"].as_bool()==Some(true)
        &&status["maplibre_unsupported"].as_bool()==Some(false)
}
fn compatible_tegola_ready(app:&Shared)->bool{compatible_tegola_status(&super::tegola_live::status(app))}
fn example_stage_failure(stage:&'static str,reason:&'static str)->anyhow::Error{
    tracing::warn!(target:"map_tile_render_gpu::live_projects",stage,reason,"Tegola example readiness stage failed");
    anyhow!("Tegola example readiness stage failed")
}
fn example_status_failure(stage:&'static str,status:StatusCode)->anyhow::Error{
    let (code,_)=status_code(status);
    tracing::warn!(target:"map_tile_render_gpu::live_projects",stage,http_status=status.as_u16(),code,"Tegola example readiness stage failed");
    anyhow!("Tegola example readiness stage failed")
}
fn example_api_failure(stage:&'static str,error:ApiError)->anyhow::Error{
    // Use only typed static fields. Never log the dynamic message, DSN, SQL,
    // project paths, source contents or layer names.
    let (status,_,detail)= (error.0,error.1,error.2);
    let code=detail.as_ref().map_or_else(||status_code(status).0,|v|v.code);
    let render_stage=detail.as_ref().and_then(|v|v.stage).unwrap_or("not_reported");
    tracing::warn!(target:"map_tile_render_gpu::live_projects",stage,http_status=status.as_u16(),code,render_stage,"Tegola example readiness stage failed");
    anyhow!("Tegola example readiness stage failed")
}
#[cfg(test)]
#[test]
fn example_default_requires_verified_runtime_boolean_capability(){
    let okay=json!({"selected":true,"available":true,"maplibre_unsupported":false});
    assert!(compatible_tegola_status(&okay));
    for wrong in [json!([]),json!(true),json!("false"),Value::Null,json!(0)]{
        let mut status=okay.clone();status["maplibre_unsupported"]=wrong;
        assert!(!compatible_tegola_status(&status));
    }
    let mut missing=okay.clone();missing.as_object_mut().unwrap().remove("maplibre_unsupported");assert!(!compatible_tegola_status(&missing));
    for field in ["selected","available"]{let mut status=okay.clone();status[field]=json!(false);assert!(!compatible_tegola_status(&status));}
}
fn tegola_example_draft(base:&Shared)->Result<ProjectDraft>{
    // A finite documented profile, not all stock style leaves. Retain the
    // original bound SQL predicates, source zoom ranges/order, and source
    // type. No point assets, labels, masks, terrain or hidden paint conversion.
    const IDS:&[&str]=&["overview-landuse","landuse","rural-settlement","overview-green","green","overview-forest","forest","overview-water","water","overview-coastline","coastline","buildings","minor-roads","paths","overview-secondary-roads","secondary-roads","overview-major-roads","major-roads","overview-railways","railways","overview-streams","streams","overview-places","places"];
    let mut sources=Vec::new();let mut nodes=Vec::new();
    for layer in &base.layers{
        let c=&layer.cfg;if !IDS.contains(&c.id.as_str()){continue;}
        ensure!(source_cache::managed_regional_generation(layer).is_some(),"example source is not an attested managed regional table");
        let binding=layer.catalog_leaf.as_ref().context("missing configured regional source")?;
        let mut style=Style{generalize:false,fill:[0.;4],stroke:[0.;4],point:[0.;4],width:0.,radius:0.,..Default::default()};
        match binding.table.table.as_str(){
            "planet_osm_polygon"=>{style.fill=match c.id.as_str(){"landuse"|"overview-landuse"=>[0.91,0.87,0.76,1.],"rural-settlement"=>[0.91,0.84,0.69,1.],"buildings"=>[0.36,0.34,0.31,1.],"forest"|"overview-forest"=>[0.48,0.69,0.44,1.],"water"|"overview-water"=>[0.53,0.78,0.88,1.],_=>[0.68,0.80,0.54,1.]};}
            "planet_osm_line"=>{style.stroke=match c.id.as_str(){"overview-major-roads"|"major-roads"=>[0.95,0.57,0.27,1.],"overview-secondary-roads"|"secondary-roads"=>[0.94,0.72,0.38,1.],"overview-coastline"|"coastline"|"overview-streams"|"streams"=>[0.27,0.58,0.73,1.],"overview-railways"|"railways"=>[0.32,0.32,0.32,1.],_=>[0.64,0.58,0.49,1.]};style.width=match c.id.as_str(){"overview-major-roads"|"major-roads"=>2.8,"overview-secondary-roads"|"secondary-roads"=>2.,_=>1.2};}
            "planet_osm_point"=>{style.point=[0.35,0.24,0.20,1.];style.radius=3.;}
            _=>bail!("unexpected regional geometry table"),
        }
        sources.push(ProjectSource::Configured{id:c.id.clone(),layer_id:c.id.clone()});
        nodes.push(ProjectNode::Layer{id:c.id.clone(),title:c.title.clone(),source_id:c.id.clone(),style,style_ref:None,hillshade:None,raster_display:None,filter:None,visible:true,opacity:1.,blend_mode:BlendMode::default(),min_zoom:c.min_zoom,max_zoom:c.max_zoom,min_scale_denominator:c.min_scale_denominator,max_scale_denominator:c.max_scale_denominator});
    }
    ensure!(nodes.len()==IDS.len(),"configured regional catalogue lacks required basic vector leaves");
    let base_view=base.view.context("regional source view required")?;
    let draft=ProjectDraft{direct_sql:false,shared_dem:None,title:"Tegola · Базовая векторная карта / Basic vector map".into(),view:Some(ProjectView{lon:base_view.lon,lat:base_view.lat,zoom:base_view.zoom.clamp(14,17)}),sources,nodes,style_library:vec![],palettes:vec![]};
    draft.validate()?;Ok(draft)
}
fn stock_example_same_source_and_style(stock:&ProjectDraft,saved:&ProjectDraft)->bool{
    // The title and camera view are not cache/source identity. Preserve
    // both as saved, and compare every other field exactly.
    serde_json::to_value(stock).ok().zip(serde_json::to_value(saved).ok()).is_some_and(|(mut a,mut b)|{
        for doc in [&mut a,&mut b]{if let Some(obj)=doc.as_object_mut(){obj.remove("view");obj.remove("title");}}
        a==b
    })
}
#[cfg(test)]
#[test]
fn stock_online_cache_recovery_preserves_camera_title_and_rejects_source_edits(){
    let mut stock=ProjectDraft{title:"stock".into(),direct_sql:false,shared_dem:None,
        view:Some(ProjectView{lon:1.,lat:2.,zoom:14}),sources:vec![],nodes:vec![],style_library:vec![],palettes:vec![]};
    let mut saved=stock.clone();saved.title="renamed".into();saved.view=Some(ProjectView{lon:3.,lat:4.,zoom:17});
    assert!(stock_example_same_source_and_style(&stock,&saved));
    saved.direct_sql=true;assert!(!stock_example_same_source_and_style(&stock,&saved));
    saved.direct_sql=false;stock.sources.push(ProjectSource::Configured{id:"a".into(),layer_id:"a".into()});
    assert!(!stock_example_same_source_and_style(&stock,&saved));
}
fn tegola_example_probe(view:&ProjectView)->Result<Tile>{
    let xy=map_tile_render_gpu::tile::project(&[view.lon,view.lat])?;let origin=map_tile_render_gpu::tile::ORIGIN;
    let z=view.zoom.clamp(14,17);let n=(1u32<<z) as f64;
    Tile::new(z,(((xy[0]+origin)/(2.*origin)*n).floor().clamp(0.,n-1.)) as u32,(((origin-xy[1])/(2.*origin)*n).floor().clamp(0.,n-1.)) as u32)
}
/// Native startup, after imported generation attestation and ordinary project
/// setup, before serving default navigation. No HTTP-to-self, shell polling,
/// SQL fallback, or reimport. A pre-existing saved project is never changed.
pub(super) async fn seed_tegola_example(store:ProjectStore,base:Shared)->Option<String>{
    if !tegola_example_enabled()||!store.enabled()||request_guard::public_viewer_enabled(){return None;}
    async fn attempt(store:ProjectStore,base:Shared)->Result<Option<String>>{
        let key=TEGOLA_EXAMPLE_PROJECT;
        let service=Arc::new(Projects{store,base,snapshots:AsyncMutex::new(LruCache::new(NonZeroUsize::new(RESIDENT).unwrap())),cache_budget:CacheBudget::new(tile_cache::ALL_PROJECT_BYTES),default_project:None});
        let (draft,revision)=if let Some((existing,revision))=service.store.read_active_revision(key)?{
            // Saved user data is never rewritten. A generated basic style
            // can revalidate an absent or obsolete online cache generation.
            let app=service.get(key).await.map_err(|e|example_api_failure("saved_binding",e))?;
            let revision=revision.context("saved example revision required")?;
            if !compatible_tegola_ready(&app){
                let stock=tegola_example_draft(&service.base).ok();
                let unchanged=stock.as_ref().is_some_and(|d|stock_example_same_source_and_style(d,&existing));
                if !unchanged{
                    let _=example_stage_failure("saved_binding","stock_source_or_style_modified");return Ok(None);
                }
                if !tegola_compile::manager::example_online_recovery(&app).unwrap_or(false){
                    let _=example_stage_failure("saved_binding","online_generation_recovery_not_authorized");return Ok(None);
                }
                let probe=tegola_example_probe(stock.as_ref().and_then(|d|d.view.as_ref()).context("example viewport")?)?;
                let request=tegola_compile::manager::ActivateRequest{revision:revision.clone(),cache_maxzoom:22,probe:Some([u32::from(probe.z),probe.x,probe.y]),allow_quantized_preview:true,offline_only:false,operator_partial_preview:false,automatic:false};
                let response=tegola_compile::manager::activate(State(service.clone()),AxPath(key.into()),Json(request)).await.map_err(|e|example_api_failure("regional_online_generation_recovery",e))?;
                if !response.status().is_success(){return Err(example_status_failure("regional_online_generation_recovery",response.status()));}
            }
            (existing,revision)
        }else{
            ensure!(cfg!(target_os="linux")&&std::env::var("MAP_TEGOLA_ACTIVATION").as_deref()==Ok("1"),"Tegola example worker not enabled");
            let draft=tegola_example_draft(&service.base).map_err(|_|example_stage_failure("draft_profile","invalid_configured_profile"))?;let value=service.activate(key,draft.clone(),true,None).await.map_err(|e|example_api_failure("project_save",e))?;
            let revision=value["revision"].as_str().context("example project revision unavailable")?.to_owned();
            let probe=tegola_example_probe(draft.view.as_ref().context("example viewport")?)?;
            let request=tegola_compile::manager::ActivateRequest{revision:revision.clone(),cache_maxzoom:22,probe:Some([u32::from(probe.z),probe.x,probe.y]),allow_quantized_preview:true,offline_only:false,operator_partial_preview:false,automatic:false};
            let response=tegola_compile::manager::activate(State(service.clone()),AxPath(key.into()),Json(request)).await.map_err(|e|example_api_failure("vector_activation",e))?;
            if !response.status().is_success(){return Err(example_status_failure("vector_activation",response.status()));}
            (draft,revision)
        };
        let app=service.get(key).await.map_err(|e|example_api_failure("active_binding",e))?;
        if !compatible_tegola_ready(&app)||service.store.active_revision(key)?.as_deref()!=Some(revision.as_str()){return Err(example_stage_failure("active_binding","generation_or_maplibre_capability_not_verified"));}
        let probe=tegola_example_probe(draft.view.as_ref().context("example viewport")?)?;
        let ids=app.layers.iter().filter(|l|l.cfg.visible&&l.cfg.opacity>0.).map(|l|l.cfg.id.clone()).collect::<Vec<_>>();
        let opt=composite::SharedOptions::parse(ids.len(),None,None).map_err(|_|anyhow!("example layer budget"))?;
        let (png,_)=tokio::time::timeout(std::time::Duration::from_secs(30),composite::saved_composite_png(&app,probe,&ids,&opt,app.use_gpu(None).map_err(|e|example_api_failure("renderer_selection",e))?)).await.map_err(|_|example_stage_failure("png_readiness","deadline"))?.map_err(|e|example_api_failure("png_readiness",e))?;
        if !png.starts_with(b"\x89PNG\r\n\x1a\n"){return Err(example_stage_failure("png_readiness","invalid_png_signature"));}
        tracing::info!(target:"map_tile_render_gpu::live_projects",project=key,zoom=probe.z,layer_count=ids.len(),"verified fresh Tegola example PNG and vector cache");
        Ok(Some(key.into()))
    }
    match attempt(store,base).await{
        Ok(v)=>v,
        Err(_)=>{tracing::warn!(target:"map_tile_render_gpu::live_projects","Tegola example startup readiness failed; no default project advertised; saved data preserved");None}
    }
}

async fn scoped_dem_import(
    State(s): State<Service>,
    AxPath(key): AxPath<String>,
    Query(query): Query<terrain::ProjectDemUpload>,
    req: axum::extract::Request,
) -> ApiResult<Json<Value>> {
    // The active project must already exist; an import only creates assets.
    s.get(&key).await?;
    terrain::import_project_dem(s.store.clone(),key,query,req).await.map_err(Into::into)
}
async fn scoped_terrain_derive(
    State(s): State<Service>,
    AxPath(key): AxPath<String>,
    Json(request): Json<terrain::ProjectTerrainRequest>,
) -> ApiResult<Json<Value>> {
    s.get(&key).await?;
    terrain::derive_project_dem(s.store.clone(),key,request).await.map_err(Into::into)
}

async fn full_snapshot_plan(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<full_vector_snapshot::Request>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    let app=s.get(&k).await?;Ok(Json(full_vector_snapshot::estimate(&app,&r).await.map_err(|_|bad("snapshot plan failed: source, storage or budget unavailable"))?))
}
async fn full_snapshot_start(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<full_vector_snapshot::Request>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    slug(&k)?;let store=s.store.clone();let base=s.base.clone();let budget=s.cache_budget.clone();let key=k.clone();let expected=r.revision.clone();
    let (app,draft)=tokio::task::spawn_blocking(move||{
        let (draft,revision)=store.read_active_revision(&key).map_err(fail)?.ok_or_else(unknown)?;
        if revision.as_deref()!=Some(expected.as_str()){return Err(revision_conflict());}
        let app=build(&base,&store,&key,&draft,budget).map_err(fail)?;
        Ok::<_,ApiError>((app,draft))
    }).await.map_err(|e|fail(e.into()))??;
    Ok(Json(full_vector_snapshot::start(app,s.store.clone(),k,draft,r).map_err(|_|bad("snapshot start failed: saved source, storage, revision or budget unavailable"))?))
}
async fn full_snapshot_status(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    s.get(&k).await?;Ok(Json(full_vector_snapshot::status(&k)))
}
async fn full_snapshot_cancel(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    s.get(&k).await?;Ok(Json(full_vector_snapshot::cancel(&k).map_err(bad)?))
}

async fn mbtiles_export_status(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    let app=s.get(&k).await?;Ok(Json(mbtiles_export::status(&app,&k).map_err(|_|bad("MBTiles export storage unavailable"))?))
}
async fn mbtiles_export_plan(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<mbtiles_export::Request>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    let app=s.get(&k).await?;Ok(Json(mbtiles_export::plan(&app,&r).map_err(|e|bad(e.to_string()))?))
}
async fn mbtiles_export_start(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<mbtiles_export::Request>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    let app=s.get(&k).await?;Ok(Json(mbtiles_export::start(app,s.store.clone(),k,r).map_err(|_|bad("MBTiles export unavailable; check current generation, bounds, disk and archive limits"))?))
}
async fn mbtiles_export_cancel(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Json<Value>>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    s.get(&k).await?;Ok(Json(mbtiles_export::cancel(&k).map_err(bad)?))
}
async fn mbtiles_export_download(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>)->ApiResult<Response>{
    if request_guard::public_viewer_enabled(){return Err(unavailable());}
    s.get(&k).await?;mbtiles_export::download(&k,&id).await
}

async fn scoped_tegola_status(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Response>{
    let app=s.get(&k).await?;Ok(no_store(Json(super::tegola_live::status(&app)).into_response()))
}
async fn scoped_tegola_tile(State(s):State<Service>,AxPath((k,z,x,y)):AxPath<(String,u8,u32,String)>,Query(q):Query<super::tegola_live::TileQuery>)->ApiResult<Response>{
    let app=s.get(&k).await?;super::tegola_live::tile(&app,z,x,&y,q).await
}
async fn scoped_tegola_style(State(s):State<Service>,AxPath(k):AxPath<String>,headers:axum::http::HeaderMap,Query(q):Query<super::tegola_live::TileQuery>)->ApiResult<Response>{
    let app=s.get(&k).await?;super::tegola_live::document(&app,&headers,q,true)
}
async fn scoped_tegola_tilejson(State(s):State<Service>,AxPath(k):AxPath<String>,headers:axum::http::HeaderMap,Query(q):Query<super::tegola_live::TileQuery>)->ApiResult<Response>{
    let app=s.get(&k).await?;super::tegola_live::document(&app,&headers,q,false)
}

pub(super) fn router(store: ProjectStore, base: Shared) -> Router {
    router_with_default(store,base,None)
}
pub(super) fn router_with_default(store:ProjectStore,base:Shared,default_project:Option<String>)->Router{
    let s = Arc::new(Projects {
        store,
        base,
        snapshots: AsyncMutex::new(LruCache::new(NonZeroUsize::new(RESIDENT).unwrap())),
        cache_budget: CacheBudget::new(tile_cache::ALL_PROJECT_BYTES),
        default_project,
    });
    Router::new()
        .route("/api/projects", get(list))
        .route(
            "/api/projects/{slug}",
            get(active)
                .post(create)
                .put(activate)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/api/projects/{slug}/drawings",post(create_drawing).layer(DefaultBodyLimit::max(4096)))
        .route("/api/projects/{slug}/drawings/overlay",post(enable_local_drawing).layer(DefaultBodyLimit::max(4096)))
        .route("/api/projects/{slug}/drawings/{id}/features",post(append_drawing).layer(DefaultBodyLimit::max(128*1024)))
        .route("/api/projects/{slug}/history",get(revision_list))
        .route("/api/projects/{slug}/builtin-style",get(builtin_style_refresh::status).post(builtin_style_refresh::apply).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/history/{revision}/diff",get(revision_diff))
        .route("/api/projects/{slug}/history/{revision}/rollback",post(revision_rollback).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/terrain/dem/import", post(scoped_dem_import))
        .route("/api/projects/{slug}/terrain/derive", post(scoped_terrain_derive).layer(DefaultBodyLimit::max(4096)))
        .route("/api/projects/{slug}/tegola/status",get(scoped_tegola_status))
        .route("/api/projects/{slug}/tegola/plan",post(tegola_compile::plan).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/tegola/prepare",post(tegola_compile::prepare).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/tegola/activate",post(tegola_compile::manager::activate).layer(DefaultBodyLimit::max(2048)))
        .route("/api/projects/{slug}/tegola/preview/composite/{z}/{x}/{y}",post(scoped_partial_preview).layer(DefaultBodyLimit::max(256*1024)))
        .route("/api/projects/{slug}/tegola/preview/diagnostics/{receipt}",get(scoped_partial_receipt))
        .route("/api/projects/{slug}/tegola/tiles/{z}/{x}/{y}",get(scoped_tegola_tile))
        .route("/api/projects/{slug}/tegola/style.json",get(scoped_tegola_style))
        .route("/api/projects/{slug}/tegola/tilejson.json",get(scoped_tegola_tilejson))
        .route("/api/projects/{slug}/mbtiles/export",get(mbtiles_export_status).post(mbtiles_export_start).layer(DefaultBodyLimit::max(2048)))
        .route("/api/projects/{slug}/mbtiles/export/plan",post(mbtiles_export_plan).layer(DefaultBodyLimit::max(2048)))
        .route("/api/projects/{slug}/mbtiles/export/cancel",post(mbtiles_export_cancel))
        .route("/api/projects/{slug}/mbtiles/export/{id}",get(mbtiles_export_download))
        .route("/api/projects/{slug}/vector-snapshot/plan",post(full_snapshot_plan).layer(DefaultBodyLimit::max(16*1024)))
        .route("/api/projects/{slug}/vector-snapshot",get(full_snapshot_status).post(full_snapshot_start).layer(DefaultBodyLimit::max(16*1024)))
        .route("/api/projects/{slug}/vector-snapshot/cancel",post(full_snapshot_cancel))
        .route("/api/projects/{slug}/healthz", get(scoped_health))
        .route("/api/projects/{slug}/cache/clear", post(scoped_disk_cache_clear))
        .route("/api/projects/{slug}/sources", get(scoped_sources))
        .route(
            "/api/projects/{slug}/available-sources",
            get(available_sources),
        )
        .route(
            "/api/projects/{slug}/catalog/{sid}/{tid}",
            get(scoped_metadata),
        )
        .route("/api/projects/{slug}/manual-query/validate", post(scoped_manual_query).layer(DefaultBodyLimit::max(16*1024)))
        .route("/api/projects/{slug}/saved-select/validate",post(saved_select_api::validate).layer(DefaultBodyLimit::max(32*1024)))
        .route("/api/projects/{slug}/layers", get(scoped_layers))
        .route("/api/projects/{slug}/tilejson/{id}", get(scoped_tilejson))
        .route("/api/projects/{slug}/legend", get(scoped_legend))
        .route(
            "/api/projects/{slug}/layers/{id}/query-preview",
            post(scoped_query_preview).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/api/projects/{slug}/tiles/{id}/{z}/{x}/{y}",
            get(scoped_tile),
        )
        .route("/api/projects/{slug}/mvt/{id}/{z}/{x}/{y}", get(scoped_mvt))
        .route("/api/projects/{slug}/mvt-tilejson/{id}", get(scoped_mvt_tilejson))
        .route("/api/projects/{slug}/raster-mbtiles/{id}/{z}/{x}/{y}", get(scoped_raster_mbtiles))
        .route("/api/projects/{slug}/raster-mbtiles-tilejson/{id}", get(scoped_raster_mbtiles_tilejson))
        .route("/api/projects/{slug}/mvt-composite/{z}/{x}/{y}", get(scoped_aggregate_mvt))
        .route("/api/projects/{slug}/tiles3d/capabilities",get(super::oblique::capabilities))
        .route("/api/projects/{slug}/tiles3d/{z}/{x}/{y}",get(scoped_oblique))
        .route("/api/projects/{slug}/viewport3d/{z}",get(scoped_viewport3d))
        .route("/api/projects/{slug}/scene3d/{z}/{x}/{y}/{file}",get(scoped_live3d))
        .route("/api/projects/{slug}/blender/capabilities",get(scoped_blender_caps))
        .route("/api/projects/{slug}/blender/jobs",post(scoped_blender_start).layer(DefaultBodyLimit::max(32*1024)))
        .route("/api/projects/{slug}/blender/jobs/{id}",get(scoped_blender_status))
        .route("/api/projects/{slug}/blender/jobs/{id}/cancel",post(scoped_blender_cancel))
        .route("/api/projects/{slug}/blender/jobs/{id}/image",get(scoped_blender_image))
        .route("/api/projects/{slug}/metatiles/capabilities", get(scoped_metatile_caps))
        .route("/api/projects/{slug}/metatiles/{z}/{x}/{y}", get(scoped_metatile))
        .route("/api/projects/{slug}/wms", get(scoped_wms))
        .route("/api/projects/{slug}/wmts", get(scoped_wmts))
        .route("/api/projects/{slug}/ogc", get(scoped_ogc_landing))
        .route("/api/projects/{slug}/ogc/{*path}", get(scoped_ogc_path))
        .route("/api/projects/{slug}/layers/{id}/attributes",get(scoped_attributes))
        .route("/api/projects/{slug}/diagnostics/{receipt}",get(scoped_receipt))
        .route("/api/projects/{slug}/wms/capabilities",get(scoped_wms_caps))
        .route("/api/projects/{slug}/wms/projections",get(scoped_wms_projections))
        .route("/api/projects/{slug}/wms/plan",post(scoped_wms_plan).layer(DefaultBodyLimit::max(16 * 1024)))
        .route(
            "/api/projects/{slug}/builtin-symbols",
            get(scoped_builtin_symbols),
        )
        .route(
            "/api/projects/{slug}/composite/{z}/{x}/{y}",
            get(scoped_composite)
                .post(scoped_composite_preview)
                .layer(DefaultBodyLimit::max(composite::PREVIEW_BODY_BYTES)),
        )
        .route(
            "/api/projects/{slug}/patterns",
            post(scoped_pattern_import).layer(DefaultBodyLimit::max(pattern::MAX_UPLOAD)),
        )
        .route(
            "/api/projects/{slug}/patterns/{id}",
            get(scoped_pattern_preview),
        )
        .route(
            "/api/projects/{slug}/ai/style/status",
            get(scoped_ai_status),
        )
        .route(
            "/api/projects/{slug}/ai/style/generate",
            post(scoped_ai_generate).layer(DefaultBodyLimit::max(ai::REQUEST_BYTES)),
        )
        .route(
            "/api/projects/{slug}/ai/agent",
            post(scoped_ai_agent).layer(DefaultBodyLimit::max(super::ai_agent::BODY_BYTES)),
        )
        .route(
            "/api/projects/{slug}/ai/chat",
            post(scoped_ai_chat).layer(DefaultBodyLimit::max(ai_chat::chat_body_limit())),
        )
        .route("/api/projects/{slug}/ai/map-vision/preview",post(scoped_map_vision_preview).layer(DefaultBodyLimit::max(super::ai_map_vision::BODY_BYTES)))
        .route("/api/projects/{slug}/ai/map-vision/analyze",post(scoped_map_vision_analyze).layer(DefaultBodyLimit::max(super::ai_map_vision::BODY_BYTES)))
        .route(
            "/api/projects/{slug}/ai/project-style",
            post(scoped_ai_project).layer(DefaultBodyLimit::max(super::ai_project::BODY_BYTES)),
        )
        .route("/api/projects/{slug}/exports/sheets/capabilities", get(scoped_sheet_caps))
        .route("/api/projects/{slug}/exports/sheets/progress",get(scoped_sheet_progress))
        .route("/api/projects/{slug}/exports/sheets/cancel",post(scoped_sheet_cancel).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/exports/sheets/plan", post(scoped_sheet_plan).layer(DefaultBodyLimit::max(32 * 1024)))
        .route("/api/projects/{slug}/exports/sheets", post(scoped_sheet_download).layer(DefaultBodyLimit::max(32 * 1024)))
        .route(
            "/api/projects/{slug}/exports/xyz/capabilities",
            get(scoped_caps),
        )
        .route(
            "/api/projects/{slug}/exports/xyz",
            post(scoped_export).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/api/projects/{slug}/exports/xyz/download",
            post(scoped_export_form).layer(DefaultBodyLimit::max(96 * 1024)),
        )
        .with_state(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tempfile::TempDir;
    use tower::ServiceExt;
    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Vec<u8>) {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(body.map(|b| Body::from(b.to_string())).unwrap_or_default())
                    .unwrap(),
            )
            .await
            .unwrap();
        (
            res.status(),
            to_bytes(res.into_body(), 8 * 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
    }
    fn value(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }
    fn rgba(bytes: &[u8]) -> [u8; 4] {
        image::load_from_memory(bytes)
            .unwrap()
            .to_rgba8()
            .get_pixel(128, 128)
            .0
    }
    fn zip_member<'a>(b: &'a [u8], name: &str) -> &'a [u8] {
        let mut i = 0;
        while b.get(i..i + 4) == Some(b"PK\x03\x04".as_slice()) {
            let size = u32::from_le_bytes(b[i + 18..i + 22].try_into().unwrap()) as usize;
            let name_len = u16::from_le_bytes(b[i + 26..i + 28].try_into().unwrap()) as usize;
            let extra = u16::from_le_bytes(b[i + 28..i + 30].try_into().unwrap()) as usize;
            let start = i + 30 + name_len + extra;
            let filename = &b[i + 30..i + 30 + name_len];
            let data = &b[start..start + size];
            if filename == name.as_bytes() {
                let crc = u32::from_le_bytes(b[i + 14..i + 18].try_into().unwrap());
                assert_eq!(crc32fast::hash(data), crc);
                return data;
            }
            i = start + size;
        }
        panic!("ZIP member not found: {name}")
    }
    fn polygon() -> Value {
        json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"A"},"geometry":{"type":"Polygon","coordinates":[[[-20,-20],[20,-20],[20,20],[-20,20],[-20,-20]]]}}]})
    }
    async fn setup(dir: &TempDir) -> Shared {
        let d = dir.path();
        std::fs::write(d.join("data.geojson"), polygon().to_string()).unwrap();
        std::fs::write(d.join("config.json"),json!({"renderer":"cpu","layers":[{"id":"same","title":"Same","kind":"geojson","path":"data.geojson","style":{"fill":[0.,1.,0.,1.]}}]}).to_string()).unwrap();
        Arc::new(App::new(&d.join("config.json")).await.unwrap())
    }
    fn create_body(title: &str) -> Value {
        json!({"title":title,"clone_configured":true})
    }
    async fn get_active(app: &Router, key: &str) -> Value {
        value(
            &call(app, "GET", &format!("/api/projects/{key}"), None)
                .await
                .1,
        )["active"]
            .clone()
    }
    async fn style(app: &Router, key: &str, color: [f32; 4]) {
        let mut d = get_active(app, key).await;
        d["nodes"][0]["style"]["fill"] = json!(color);
        let (st, b) = call(app, "PUT", &format!("/api/projects/{key}"), Some(d)).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    }
    async fn read_tile(app: &Router, key: &str) -> [u8; 4] {
        let (st, b) = call(
            app,
            "GET",
            &format!("/api/projects/{key}/tiles/same/0/0/0.png?renderer=cpu"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        rgba(&b)
    }
    #[tokio::test]
    async fn project_direct_mode_bypasses_even_local_tile_and_composite_cache() {
        let dir=tempfile::tempdir().unwrap();
        let base=setup(&dir).await;
        let root=dir.path().join("projects");
        let routes=router(ProjectStore::new(Some(root.clone())).unwrap(),base.clone());
        let scope="/api/projects/direct";
        assert_eq!(call(&routes,"POST",scope,Some(create_body("Direct"))).await.0,StatusCode::OK);
        let mut draft=get_active(&routes,"direct").await;
        assert!(draft.get("direct_sql").is_none());
        draft["direct_sql"]=json!(true);
        assert_eq!(call(&routes,"PUT",scope,Some(draft)).await.0,StatusCode::OK);
        let cfg=get_active(&routes,"direct").await;assert_eq!(cfg["direct_sql"],true);
        let uri=format!("{scope}/composite/0/0/0.png?layers=same&renderer=cpu");
        for _ in 0..2 {
            let response=routes.clone().oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(response.status(),StatusCode::OK);
            assert_eq!(response.headers()["x-map-cache"],"MISS");
            assert_eq!(response.headers()["cache-control"],"no-store");
            let png=to_bytes(response.into_body(),1024*1024).await.unwrap();
            assert_eq!(rgba(&png),[0,255,0,255]);
        }
        let reopened=router(ProjectStore::new(Some(root)).unwrap(),base);
        assert_eq!(get_active(&reopened,"direct").await,cfg);
        assert_eq!(read_tile(&reopened,"direct").await,[0,255,0,255]);
    }

    #[tokio::test]
    async fn scale_denominator_projects_wms_source_cache_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let n = super::scale_visibility::xyz(0);
        std::fs::write(dir.path().join("data.geojson"), polygon().to_string()).unwrap();
        std::fs::write(dir.path().join("scale-config.json"),json!({"renderer":"cpu","layers":[{"id":"same","title":"Same","kind":"geojson","path":"data.geojson","style":{"fill":[0.,1.,0.,1.]},"min_scale_denominator":n*0.7,"max_scale_denominator":n*0.95}]}).to_string()).unwrap();
        let base = Arc::new(
            App::new(&dir.path().join("scale-config.json"))
                .await
                .unwrap(),
        );
        let root = dir.path().join("projects");
        let store = ProjectStore::new(Some(root.clone())).unwrap();
        let routes = router(store, base.clone());
        assert_eq!(
            call(
                &routes,
                "POST",
                "/api/projects/scale",
                Some(create_body("Scale"))
            )
            .await
            .0,
            StatusCode::OK
        );
        let mut d = get_active(&routes, "scale").await;
        let mut leaf = d["nodes"][0].clone();
        leaf["min_scale_denominator"] = json!(n * 0.6);
        d["nodes"] = json!([{"kind":"group","id":"limits","title":"Limits","max_scale_denominator":n*0.9,"children":[leaf]}]);
        let (st, b) = call(&routes, "PUT", "/api/projects/scale", Some(d)).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
        let meta = value(
            &call(&routes, "GET", "/api/projects/scale/layers", None)
                .await
                .1,
        );
        let same_scale =
            |v: &Value, expected: f64| assert!((v.as_f64().unwrap() / expected - 1.).abs() < 1e-12);
        // The leaf attempts a broader range, but the source min and group max win.
        same_scale(&meta[0]["min_scale_denominator"], n * 0.7);
        same_scale(&meta[0]["max_scale_denominator"], n * 0.9);
        let mut rejected = get_active(&routes, "scale").await;
        rejected["nodes"][0]["max_scale_denominator"] = json!(-1.);
        assert_eq!(
            call(&routes, "PUT", "/api/projects/scale", Some(rejected))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let xyz = "/api/projects/scale/tiles/same/1/0/0.png?renderer=cpu";
        let fully_transparent = |b: &[u8]| {
            image::load_from_memory(b)
                .unwrap()
                .to_rgba8()
                .pixels()
                .all(|p| p[3] == 0)
        };
        let (st, b) = call(&routes, "GET", xyz, None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(fully_transparent(&b)); // hidden XYZ must not cache blank for the WMS
        assert_eq!(read_tile(&routes, "scale").await[3], 0);
        let preview_path = "/api/projects/scale/composite/1/0/0.png";
        let preview_body = json!({"layers":[{"id":"same","opacity":0.5}],"renderer":"cpu","buffer":4,"priorities":[0]});
        let (st, hidden_preview) =
            call(&routes, "POST", preview_path, Some(preview_body.clone())).await;
        assert_eq!(
            st,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&hidden_preview)
        );
        assert!(fully_transparent(&hidden_preview));
        let shared_path = "/api/projects/scale/composite/1/0/0.png?renderer=cpu&layers=same";
        let (st, hidden_saved) = call(&routes, "GET", shared_path, None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(fully_transparent(&hidden_saved));

        let wms = |size| {
            format!("/api/projects/scale/wms?SERVICE=WMS&REQUEST=GetMap&VERSION=1.1.1&SRS=EPSG:3857&BBOX=-20037508.34,-20037508.34,20037508.34,20037508.34&WIDTH={size}&HEIGHT={size}&LAYERS=same&FORMAT=image/png&STYLES=&TRANSPARENT=TRUE&renderer=cpu")
        };
        // Source z1 nominal denominator is outside the leaf range, but the
        // 320x320 output denominator is 0.8*z0, within the project range.
        let (st, b) = call(&routes, "GET", &wms(320), None).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
        assert_eq!(
            image::load_from_memory(&b)
                .unwrap()
                .to_rgba8()
                .get_pixel(160, 160)
                .0,
            [0, 255, 0, 255]
        );
        let (st, shared) = call(
            &routes,
            "GET",
            &format!("{}&DECLUTTER=shared", wms(320)),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&shared));
        assert_eq!(
            image::load_from_memory(&shared)
                .unwrap()
                .to_rgba8()
                .get_pixel(160, 160)
                .0,
            [0, 255, 0, 255]
        );
        let (st, b) = call(&routes, "GET", xyz, None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(fully_transparent(&b)); // no cache leak
        let (st, hidden_saved) = call(&routes, "GET", shared_path, None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(fully_transparent(&hidden_saved));
        let (st, hidden_preview) = call(&routes, "POST", preview_path, Some(preview_body)).await;
        assert_eq!(st, StatusCode::OK);
        assert!(fully_transparent(&hidden_preview));

        for size in [256, 512] {
            let (st, b) = call(&routes, "GET", &wms(size), None).await;
            assert_eq!(st, StatusCode::OK);
            assert!(fully_transparent(&b));
        }
        let (st,_)=call(&routes,"POST","/api/projects/scale/exports/xyz",Some(json!({"zoom":1,"tile_range":{"x_min":0,"x_max":0,"y_min":0,"y_max":0},"layers":[{"id":"same"}],"renderer":"cpu"}))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let fresh = router(ProjectStore::new(Some(root)).unwrap(), base);
        let stored = get_active(&fresh, "scale").await;
        same_scale(&stored["nodes"][0]["max_scale_denominator"], n * 0.9);
        same_scale(
            &stored["nodes"][0]["children"][0]["min_scale_denominator"],
            n * 0.6,
        );
        assert_eq!(read_tile(&fresh, "scale").await[3], 0);
    }
    #[tokio::test]
    async fn trusted_presets_materialize_scoped_symbols_and_render() {
        let dir = tempfile::tempdir().unwrap();
        let template: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/regional/config.json")).unwrap();
        let tile = Tile::new(18, 131072, 131072).unwrap();
        let [a, b, c, d] = tile.bounds();
        let point = map_tile_render_gpu::tile::unproject([(a + c) / 2., (b + d) / 2.]);
        std::fs::write(dir.path().join("poi.geojson"),json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"Civil test","category":"hospital"},"geometry":{"type":"Point","coordinates":point}}]}).to_string()).unwrap();
        // Real renderer and project API with the exact preset aliases but a
        // minimal local feature fixture, independent of external PostGIS.
        let layers: Vec<_> = template["layers"].as_array().unwrap().iter().map(|l| {
            let raster = matches!(l["kind"].as_str(), Some("raster" | "hillshade"));
            let path = if raster {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/regional").join(l["path"].as_str().unwrap()).to_string_lossy().to_string()
            } else { "poi.geojson".into() };
            json!({"id":l["id"],"title":l["title"],"kind":if raster {l["kind"].as_str().unwrap()} else {"geojson"},"path":path,"min_zoom":l["min_zoom"].as_u64().unwrap_or(0),"max_zoom":l["max_zoom"].as_u64().unwrap_or(22)})
        }).collect();
        std::fs::write(dir.path().join("preset-base.json"),json!({"renderer":"cpu","view":{"lon":point[0],"lat":point[1],"zoom":18},"layers":layers}).to_string()).unwrap();
        let base = Arc::new(
            App::new(&dir.path().join("preset-base.json"))
                .await
                .unwrap(),
        );
        let seeded = ProjectStore::new(Some(dir.path().join("seeded"))).unwrap();
        seed_example_presets(seeded.clone(), base.clone())
            .await
            .unwrap();
        assert_eq!(seeded.active_projects().unwrap().len(), 4);
        // Simulate an existing pre-curve seed, and a user-tailored label.
        fn label_mut<'a>(nodes:&'a mut [ProjectNode],key:&str)->Option<&'a mut labels::LabelStyle>{
            for node in nodes{match node{
                ProjectNode::Group{children,..}=>{if let Some(l)=label_mut(children,key){return Some(l);}}
                ProjectNode::Layer{id,style,..} if id==key=>return style.label.as_mut(),
                _=>{}
            }}None
        }
        let key="example-russian-topo";
        let mut old=seeded.read_active(key).unwrap().unwrap();
        for id in ["minor-roads","secondary-roads","streams"]{
            let l=label_mut(&mut old.nodes,id).unwrap();
            assert_eq!(l.line_layout,labels::LineLabelLayout::FollowCurve);
            l.line_layout=labels::LineLabelLayout::Tangent;l.max_turn_deg=None;
        }
        label_mut(&mut old.nodes,"secondary-roads").unwrap().size=19.;
        seeded.write_active(key,&old).unwrap();
        std::fs::remove_file(dir.path().join("seeded").join(key).join("stock-curved-labels-v1.json")).unwrap();
        seed_example_presets(seeded.clone(),base.clone()).await.unwrap();
        let mut upgraded=seeded.read_active(key).unwrap().unwrap();
        assert_eq!(label_mut(&mut upgraded.nodes,"minor-roads").unwrap().line_layout,labels::LineLabelLayout::FollowCurve);
        assert_eq!(label_mut(&mut upgraded.nodes,"streams").unwrap().line_layout,labels::LineLabelLayout::FollowCurve);
        let custom=label_mut(&mut upgraded.nodes,"secondary-roads").unwrap();
        assert_eq!(custom.line_layout,labels::LineLabelLayout::Tangent);assert_eq!(custom.size,19.);
        // After migration a user can explicitly choose the old tangent
        // controls and the next startup must not reset them.
        let opted_out=label_mut(&mut upgraded.nodes,"minor-roads").unwrap();
        opted_out.line_layout=labels::LineLabelLayout::Tangent;opted_out.max_turn_deg=None;
        seeded.write_active(key,&upgraded).unwrap();
        seed_example_presets(seeded.clone(),base.clone()).await.unwrap();
        let mut retained=seeded.read_active(key).unwrap().unwrap();
        assert_eq!(label_mut(&mut retained.nodes,"minor-roads").unwrap().line_layout,labels::LineLabelLayout::Tangent);
        // A style release requires no importer and does not replace project data.
        let style_routes=router(seeded.clone(),base.clone());
        let key="example-russian-topo";
        let (st,body)=call(&style_routes,"GET",&format!("/api/projects/{key}/builtin-style"),None).await;
        assert_eq!(st,StatusCode::OK,"{}",String::from_utf8_lossy(&body));
        let preview=value(&body);assert_eq!(preview["available"],true);assert_eq!(preview["update_available"],true);
        let before=seeded.read_active(key).unwrap().unwrap();
        let (st,_)=call(&style_routes,"POST",&format!("/api/projects/{key}/builtin-style"),Some(json!({"expected_revision":"stale","release":preview["release"]}))).await;
        assert_eq!(st,StatusCode::CONFLICT);
        let (st,body)=call(&style_routes,"POST",&format!("/api/projects/{key}/builtin-style"),Some(json!({"expected_revision":preview["revision"],"release":preview["release"]}))).await;
        assert_eq!(st,StatusCode::OK,"{}",String::from_utf8_lossy(&body));assert_eq!(value(&body)["applied"],true);
        let after=seeded.read_active(key).unwrap().unwrap();
        assert_eq!(serde_json::to_value(&before.sources).unwrap(),serde_json::to_value(&after.sources).unwrap());
        assert_eq!(serde_json::to_value(&before.view).unwrap(),serde_json::to_value(&after.view).unwrap());
        assert_ne!(serde_json::to_value(&before.nodes).unwrap(),serde_json::to_value(&after.nodes).unwrap());
        assert_eq!(seeded.revision_list(key).unwrap().unwrap()["current_revision"],value(&body)["revision"]);
        refresh_existing_builtin_styles(seeded.clone(),base.clone()).await;
        assert_eq!(seeded.active_revision(key).unwrap().as_deref(),value(&body)["revision"].as_str());
        for preset in builtin::Preset::LEGACY {
            let key = format!("example-{}", preset.slug());
            let mut active = seeded.read_active(&key).unwrap().unwrap();
            assert_eq!(active.title, preset.title());
            active.title = format!("Edited {}", preset.slug());
            seeded.write_active(&key, &active).unwrap();
        }
        seed_example_presets(seeded.clone(), base.clone())
            .await
            .unwrap();
        for preset in builtin::Preset::LEGACY {
            let key = format!("example-{}", preset.slug());
            assert_eq!(
                seeded.read_active(&key).unwrap().unwrap().title,
                format!("Edited {}", preset.slug())
            );
        }
        let root = dir.path().join("projects");
        let routes = router(ProjectStore::new(Some(root.clone())).unwrap(), base.clone());
        let list = value(&call(&routes, "GET", "/api/projects", None).await.1);
        assert_eq!(list["presets"].as_array().unwrap().len(), 4);
        for (key, preset) in [("ru", "russian-topo"), ("osm", "osm-overview")] {
            let (st, b) = call(
                &routes,
                "POST",
                &format!("/api/projects/{key}"),
                Some(json!({"title":key,"preset":preset})),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
            let data = value(
                &call(
                    &routes,
                    "GET",
                    &format!("/api/projects/{key}/builtin-symbols"),
                    None,
                )
                .await
                .1,
            );
            assert_eq!(data["symbols"].as_array().unwrap().len(), 84);
        }
        assert_eq!(
            call(
                &routes,
                "POST",
                "/api/projects/plain",
                Some(create_body("plain"))
            )
            .await
            .0,
            StatusCode::OK
        );
        assert!(value(
            &call(&routes, "GET", "/api/projects/plain/builtin-symbols", None)
                .await
                .1
        )["symbols"]
            .as_array()
            .unwrap()
            .is_empty());
        let all = value(
            &call(&routes, "GET", "/api/projects/ru/layers", None)
                .await
                .1,
        );
        let relief = all
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == "hillshade")
            .unwrap();
        assert_eq!(relief["hillshade"]["blend"], "overlay");
        let poi = all
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == "poi")
            .unwrap();
        assert_eq!(poi["style"]["civil_symbols"], true);
        assert_eq!(poi["style"]["point_asset"], Value::Null);
        let assets = value(
            &call(&routes, "GET", "/api/projects/ru/builtin-symbols", None)
                .await
                .1,
        );
        let id = assets["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "hospital")
            .unwrap()["asset_id"]
            .as_str()
            .unwrap();
        assert_eq!(
            call(
                &routes,
                "GET",
                &format!("/api/projects/plain/patterns/{id}"),
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let ru = "/api/projects/ru/tiles/poi/18/131072/131072.png?renderer=cpu";
        let osm = "/api/projects/osm/tiles/poi/18/131072/131072.png?renderer=cpu";
        let (st, first) = call(&routes, "GET", ru, None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, second) = call(&routes, "GET", osm, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_ne!(first, second);
        assert!(image::load_from_memory(&first)
            .unwrap()
            .to_rgba8()
            .pixels()
            .any(|p| p[3] > 0));
        let restarted = router(ProjectStore::new(Some(root)).unwrap(), base);
        assert_eq!(call(&restarted, "GET", ru, None).await.1, first);
    }
    #[tokio::test]
    async fn normalized_image_symbols_remain_project_local() {
        let dir = tempfile::tempdir().unwrap();
        let base = setup(&dir).await;
        let root = dir.path().join("projects");
        let store = ProjectStore::new(Some(root.clone())).unwrap();
        let routes = router(store.clone(), base.clone());
        for k in ["one", "two"] {
            assert_eq!(
                call(
                    &routes,
                    "POST",
                    &format!("/api/projects/{k}"),
                    Some(create_body(k))
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="blue"/></svg>"#;
        let resp = routes
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/projects/one/patterns")
                    .header("content-type", "image/svg+xml")
                    .body(Body::from(svg.as_slice()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = to_bytes(resp.into_body(), 1024).await.unwrap();
        let meta = value(&bytes);
        let id = meta["asset_id"].as_str().unwrap();
        assert_eq!(
            call(
                &routes,
                "GET",
                &format!("/api/projects/one/patterns/{id}"),
                None
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(
                &routes,
                "GET",
                &format!("/api/projects/two/patterns/{id}"),
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let mut one = get_active(&routes, "one").await;
        one["nodes"][0]["style"]["pattern"] =
            json!({"asset_id":id,"size":8,"gap":0,"angle":0,"opacity":1});
        let before = call(
            &routes,
            "GET",
            "/api/projects/one/tiles/same/0/0/0.png?renderer=cpu",
            None,
        )
        .await
        .1;
        assert_eq!(
            call(&routes, "PUT", "/api/projects/one", Some(one)).await.0,
            StatusCode::OK
        );
        let after = call(
            &routes,
            "GET",
            "/api/projects/one/tiles/same/0/0/0.png?renderer=cpu",
            None,
        )
        .await;
        assert_eq!(after.0, StatusCode::OK);
        assert_ne!(after.1, before);
        let mut two = get_active(&routes, "two").await;
        two["nodes"][0]["style"]["pattern"] =
            json!({"asset_id":id,"size":8,"gap":0,"angle":0,"opacity":1});
        assert_eq!(
            call(&routes, "PUT", "/api/projects/two", Some(two)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert!(root
            .join("one/.patterns")
            .join(format!("{id}.png"))
            .is_file());
        assert!(!root
            .join("two/.patterns")
            .join(format!("{id}.png"))
            .exists());
        let restarted = router(ProjectStore::new(Some(root)).unwrap(), base);
        assert_eq!(
            call(
                &restarted,
                "GET",
                &format!("/api/projects/one/patterns/{id}"),
                None
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    #[tokio::test]
    async fn isolated_active_styles_tiles_wms_zip_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let base = setup(&dir).await;
        let root = dir.path().join("projects");
        let store = ProjectStore::new(Some(root.clone())).unwrap();
        let routes = router(store.clone(), base.clone())
            .merge(map_tile_render_gpu::project::active_storage_router(store));
        for key in ["one", "two"] {
            assert_eq!(
                call(
                    &routes,
                    "POST",
                    &format!("/api/projects/{key}"),
                    Some(create_body(key))
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        assert_eq!(
            call(
                &routes,
                "POST",
                "/api/projects/one",
                Some(create_body("Duplicate"))
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        assert_eq!(read_tile(&routes, "one").await, [0, 255, 0, 255]);
        style(&routes, "one", [1., 0., 0., 1.]).await;
        style(&routes, "two", [0., 0., 1., 1.]).await;
        assert_eq!(read_tile(&routes, "one").await, [255, 0, 0, 255]);
        assert_eq!(read_tile(&routes, "two").await, [0, 0, 255, 255]);
        assert_eq!(
            call(&routes, "GET", "/api/projects/one/sources", None)
                .await
                .0,
            StatusCode::OK
        );
        let legend = value(
            &call(&routes, "GET", "/api/projects/two/legend", None)
                .await
                .1,
        );
        assert_eq!(legend[0]["style"]["fill"], json!([0.0, 0.0, 1.0, 1.0]));
        let response = routes
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/projects/two/tilejson/same")
                    .header("Host", "localhost:8080")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let metadata = value(
            &axum::body::to_bytes(response.into_body(), 8192)
                .await
                .unwrap(),
        );
        assert_eq!(metadata["tilejson"], "3.0.0");
        assert!(metadata["tiles"][0]
            .as_str()
            .unwrap()
            .ends_with("/api/projects/two/tiles/same/{z}/{x}/{y}.png"));
        let (st, available) =
            call(&routes, "GET", "/api/projects/one/available-sources", None).await;
        assert_eq!(st, StatusCode::OK);
        let available = value(&available);
        assert_eq!(available["configured"][0]["id"], "same");
        assert!(!available.to_string().contains("dsn_env"));
        assert_eq!(
            call(
                &routes,
                "GET",
                "/api/projects/one/catalog/unknown/table",
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(
                &routes,
                "GET",
                "/api/projects/missing/available-sources",
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let style_template = json!({"title":"Red","style":{"fill":[1,0,0,1]}});
        assert_eq!(
            call(
                &routes,
                "PUT",
                "/api/projects/one/styles/red",
                Some(style_template)
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&routes, "GET", "/api/projects/two/styles/red", None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&routes, "GET", "/api/projects/missing/assets", None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        let mut d = get_active(&routes, "one").await;
        d["nodes"][0]["style"]["fill"] = json!([0, 1, 0, 1]);
        assert_eq!(
            call(&routes, "PUT", "/api/projects/one/draft", Some(d))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(read_tile(&routes, "one").await, [255, 0, 0, 255]);
        let (st, b) = call(
            &routes,
            "GET",
            "/api/projects/one/wms?SERVICE=WMS&REQUEST=GetCapabilities",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(String::from_utf8(b)
            .unwrap()
            .contains("/api/projects/one/wms?"));
        let wms="/api/projects/one/wms?SERVICE=WMS&REQUEST=GetMap&VERSION=1.1.1&SRS=EPSG:3857&BBOX=-20037508.34,-20037508.34,20037508.34,20037508.34&WIDTH=256&HEIGHT=256&LAYERS=same&FORMAT=image/png&STYLES=&TRANSPARENT=TRUE&renderer=cpu";
        let (st, b) = call(&routes, "GET", wms, None).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
        assert_eq!(rgba(&b), [255, 0, 0, 255]);
        let (st,b)=call(&routes,"POST","/api/projects/two/exports/xyz",Some(json!({"zoom":0,"tile_range":{"x_min":0,"x_max":0,"y_min":0,"y_max":0},"layers":[{"id":"same"}],"renderer":"cpu"}))).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
        assert_eq!(&b[..4], b"PK\x03\x04");
        assert_eq!(rgba(zip_member(&b, "same/0/0/0.png")), [0, 0, 255, 255]);
        let manifest = value(zip_member(&b, "manifest.json"));
        assert_eq!(manifest["project"], "two");
        assert_eq!(manifest["complete"], true);
        let tile = base
            .tile(0, Tile::new(0, 0, 0).unwrap(), None, false)
            .await
            .unwrap_or_else(|_| panic!("legacy tile"));
        assert_eq!(rgba(&tile), [0, 255, 0, 255]);
        let fresh = router(ProjectStore::new(Some(root)).unwrap(), base);
        assert_eq!(
            value(&call(&fresh, "GET", "/api/projects", None).await.1)["projects"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(read_tile(&fresh, "one").await, [255, 0, 0, 255]);
        assert_eq!(read_tile(&fresh, "two").await, [0, 0, 255, 255]);
        assert_eq!(
            call(&fresh, "GET", "/api/projects/missing/layers", None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(
                &fresh,
                "GET",
                "/api/projects/one/tiles/other/0/0/0.png",
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let mut rejected = get_active(&fresh, "one").await;
        rejected["sources"][0]["layer_id"] = json!("not-configured");
        assert_eq!(
            call(&fresh, "PUT", "/api/projects/one", Some(rejected))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(read_tile(&fresh, "one").await, [255, 0, 0, 255]);
    }
    #[tokio::test]
    async fn local_asset_scope_rejects_escape_and_unsupported_filters() {
        let dir = tempfile::tempdir().unwrap();
        let base = setup(&dir).await;
        let root = dir.path().join("projects");
        let store = ProjectStore::new(Some(root.clone())).unwrap();
        let app = router(store, base);
        for key in ["a", "b"] {
            assert_eq!(
                call(
                    &app,
                    "POST",
                    &format!("/api/projects/{key}"),
                    Some(json!({"title":key,"clone_configured":false}))
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        let data = root.join("a/assets/data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("polygon.geojson"), polygon().to_string()).unwrap();
        let active = json!({"title":"local","sources":[{"kind":"asset","id":"s","path":"data/polygon.geojson"}],"nodes":[{"kind":"layer","id":"same","title":"local","source_id":"s","style":{"fill":[1,0,0,1]}}]});
        assert_eq!(
            call(&app, "PUT", "/api/projects/a", Some(active.clone()))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(read_tile(&app, "a").await, [255, 0, 0, 255]);
        assert_eq!(
            call(&app, "PUT", "/api/projects/b", Some(active.clone()))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        // Same relative filename in two projects resolves only the selected
        // physical asset. A symlink pointing to another project is refused.
        let other = root.join("b/assets/data");
        std::fs::create_dir_all(&other).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(data.join("polygon.geojson"), other.join("polygon.geojson"))
                .unwrap();
            assert_eq!(
                call(&app, "PUT", "/api/projects/b", Some(active.clone()))
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
            std::fs::remove_file(other.join("polygon.geojson")).unwrap();
        }
        let empty = json!({"type":"FeatureCollection","features":[]});
        std::fs::write(other.join("polygon.geojson"), empty.to_string()).unwrap();
        assert_eq!(
            call(&app, "PUT", "/api/projects/b", Some(active.clone()))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(read_tile(&app, "b").await, [0, 0, 0, 0]);
        assert_eq!(read_tile(&app, "a").await, [255, 0, 0, 255]);
        let store = ProjectStore::new(Some(root.clone())).unwrap();
        assert_ne!(
            store.pattern_root("a").unwrap(),
            store.pattern_root("b").unwrap()
        );
        assert!(store.pattern_root("../a").is_err());
        #[cfg(unix)]
        {
            // The live project's validated PatternStore now creates both directories.
            // Replace only the empty disposable test directory with the hostile symlink.
            std::fs::create_dir_all(root.join("a/.patterns")).unwrap();
            std::fs::remove_dir(root.join("b/.patterns")).unwrap();
            std::os::unix::fs::symlink(root.join("a/.patterns"), root.join("b/.patterns")).unwrap();
            assert!(store.pattern_root("b").is_err());
        }
        let mut escape = active.clone();
        escape["sources"][0]["path"] = json!("data/../../../a/assets/data/polygon.geojson");
        assert_eq!(
            call(&app, "PUT", "/api/projects/b", Some(escape)).await.0,
            StatusCode::BAD_REQUEST
        );
        let mut bad = active;
        bad["nodes"][0]["filter"] = json!({"op":"eq","column":"name","value":"A"});
        assert_eq!(
            call(&app, "PUT", "/api/projects/a", Some(bad)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(read_tile(&app, "a").await, [255, 0, 0, 255]);
    }

    #[tokio::test]
    async fn project_catalog_real_readonly_fixture_if_configured() {
        if std::env::var("MAP_TILE_TEST_POSTGIS_DSN").is_err() {
            eprintln!("No MAP_TILE_TEST_POSTGIS_DSN: real project PostGIS check skipped");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        std::fs::write(&config,json!({
            "renderer":"cpu","layers":[],
            "catalog":{"sources":[{"id":"fixture","title":"Read-only fixture","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN",
            "tables":[{"id":"places","schema":"map_tile_test","table":"places","geometry_column":"geom"}]}]}
        }).to_string()).unwrap();
        let base = Arc::new(App::new(&config).await.unwrap());
        let root = dir.path().join("projects");
        let routes = router(ProjectStore::new(Some(root)).unwrap(), base);
        fn pixel(lon: f64, lat: f64) -> (u32, u32) {
            let r = lat.to_radians();
            (
                ((lon + 180.) / 360. * 256.).round() as u32,
                (((1. - (r.tan() + 1. / r.cos()).ln() / std::f64::consts::PI) / 2.) * 256.).round()
                    as u32,
            )
        }
        let a = pixel(37.6, 55.7);
        let b = pixel(12.4, 41.9);
        for (slug, group_filter, leaf_filter, color, present, absent) in [
            (
                "group-a",
                json!({"op":"eq","column":"id","value":"A"}),
                json!({"op":"ne","column":"id","value":"nobody"}),
                [1, 0, 0, 1],
                a,
                b,
            ),
            (
                "leaf-b",
                json!({"op":"ne","column":"id","value":"nobody"}),
                json!({"op":"eq","column":"id","value":"B"}),
                [0, 0, 1, 1],
                b,
                a,
            ),
        ] {
            let path = format!("/api/projects/{slug}");
            assert_eq!(
                call(
                    &routes,
                    "POST",
                    &path,
                    Some(json!({"title":slug,"clone_configured":false}))
                )
                .await
                .0,
                StatusCode::OK
            );
            let d = json!({"title":slug,"sources":[{"kind":"catalog","id":"source","source_id":"fixture","table_id":"places"}],
                "nodes":[{"kind":"group","id":"g","title":"Filter group","filter":group_filter,"children":[
                    {"kind":"layer","id":"same","title":"Places","source_id":"source","filter":leaf_filter,
                    "style":{"point":color,"radius":6}}]}]});
            assert_eq!(call(&routes, "PUT", &path, Some(d)).await.0, StatusCode::OK);
            let (st, metadata) = call(
                &routes,
                "GET",
                &format!("{path}/catalog/fixture/places"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert!(value(&metadata)["columns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == "id"));
            let preview_path = format!("{path}/layers/same/query-preview");
            let (st, preview) =
                call(&routes, "POST", &preview_path, Some(json!({"limit":7}))).await;
            assert_eq!(st, StatusCode::OK);
            let preview = value(&preview);
            assert_eq!(preview["executed"], false);
            assert_eq!(preview["parameters"].as_array().unwrap().len(), 3);
            assert!(preview["sql"].as_str().unwrap().contains(" AND "));
            let (st, preview) = call(&routes, "POST", &preview_path, Some(json!({"limit":7,"filter":{"op":"ne","column":"id","value":"literal-not-displayed"}}))).await;
            assert_eq!(st, StatusCode::OK);
            let preview = value(&preview);
            assert_eq!(preview["parameters"].as_array().unwrap().len(), 4);
            assert!(!preview.to_string().contains("literal-not-displayed"));
            let active_before = get_active(&routes, slug).await;
            let (st, preview)=call(&routes,"POST",&preview_path,Some(json!({"limit":7,"columns":["id"],"filter":{"op":"or","children":[{"op":"eq","column":"id","value":"literal-not-displayed"},{"op":"ne","column":"id","value":"hidden-parameter"}]}}))).await;
            assert_eq!(st, StatusCode::OK);
            let preview = value(&preview);
            assert_eq!(preview["executed"], false);
            assert_eq!(preview["parameters"].as_array().unwrap().len(), 5);
            assert!(preview["sql"]
                .as_str()
                .unwrap()
                .starts_with("SELECT t.\"id\" FROM "));
            assert!(preview["sql"].as_str().unwrap().contains(" OR "));
            assert!(preview["sql"].as_str().unwrap().contains(" AND "));
            assert!(!preview.to_string().contains("literal-not-displayed"));
            assert!(!preview.to_string().contains("hidden-parameter"));
            assert_eq!(get_active(&routes, slug).await, active_before);
            for invalid in [
                json!({"columns":["geom"]}),
                json!({"columns":["id","id"]}),
                json!({"columns":["id;DROP TABLE x"]}),
            ] {
                assert_eq!(
                    call(&routes, "POST", &preview_path, Some(invalid)).await.0,
                    StatusCode::BAD_REQUEST
                );
            }
            assert_eq!(
                call(
                    &routes,
                    "POST",
                    &format!("{path}/layers/not-this-layer/query-preview"),
                    Some(json!({"limit":7}))
                )
                .await
                .0,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                call(&routes, "POST", &preview_path, Some(json!({"limit":1001})))
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
            let (st, tile) = call(
                &routes,
                "GET",
                &format!("{path}/tiles/same/0/0/0.png?renderer=cpu"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&tile));
            let img = image::load_from_memory(&tile).unwrap().to_rgba8();
            assert!(img.get_pixel(present.0, present.1).0[3] > 0);
            assert_eq!(img.get_pixel(absent.0, absent.1).0[3], 0);

            // The visual tree must also be activated and executed by the
            // existing read-only renderer, not merely serialized as a hint.
            // OR with an impossible alternative leaves the original leaf
            // selection intact, and ancestor filters still exclude the other row.
            let mut nested = active_before.clone();
            let original = nested["nodes"][0]["children"][0]["filter"].clone();
            nested["nodes"][0]["children"][0]["filter"] = json!({
                "op":"and","children":[
                    {"op":"or","children":[original,{"op":"eq","column":"id","value":"impossible-row"}]},
                    {"op":"is_not_null","column":"id"}
                ]
            });
            assert_eq!(
                call(&routes, "PUT", &path, Some(nested.clone())).await.0,
                StatusCode::OK
            );
            assert_eq!(get_active(&routes, slug).await, nested);
            let (st, nested_tile) = call(
                &routes,
                "GET",
                &format!("{path}/tiles/same/0/0/0.png?renderer=cpu"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert_eq!(
                image::load_from_memory(&nested_tile).unwrap().to_rgba8(),
                img
            );
        }
    }
}
