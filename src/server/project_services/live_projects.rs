//! Persisted, explicitly activated project scope. Trusted operator service, not
//! multi-user authorization. Configured data aliases are shared read-only;
//! render snapshots and cache namespaces are independent per project.
use super::*;
use axum::extract::Form;
use map_tile_render_gpu::{
    catalog::FilterExpr,
    project::{ProjectDraft, ProjectNode, ProjectSource, ProjectStore, ProjectView,ParentCacheMode,DrawingGeometry,valid_drawing_id,RevisionConflict,expected_header,valid_revision,project_history_enabled},
};
use serde_json::{json, Value};
use std::io::Read;
use tokio::sync::Mutex as AsyncMutex;
#[path = "tegola_compile.rs"]
pub(super) mod tegola_compile;

const RESIDENT: usize = 4;
const ASSET_MAX: u64 = 8 * 1024 * 1024;
type Service = Arc<Projects>;
struct Projects {
    base: Shared,
    store: ProjectStore,
    snapshots: AsyncMutex<LruCache<String, Shared>>,
    cache_budget: Arc<CacheBudget>,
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
    Local(Arc<Scene>),
    Drawing(Arc<Scene>,DrawingGeometry),
    Raster(PathBuf, Kind),
}
fn local_scene(store: &ProjectStore, k: &str, path: &str, budget: &mut u64) -> Result<Arc<Scene>> {
    // Limit this first slice to GeoJSON decoded directly (no GDAL / VSI / external drivers).
    anyhow::ensure!(
        path.starts_with("data/") && path.to_ascii_lowercase().ends_with(".geojson"),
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
    let mut src = HashMap::new();
    let mut overlays:HashMap<&str,(Arc<Scene>,DrawingGeometry)>=HashMap::new();
    let mut budget = ASSET_MAX;
    let mut local_scenes: HashMap<String, Arc<Scene>> = HashMap::new();
    let mut local_rasters: HashMap<String, PathBuf> = HashMap::new();
    let mut raster_budget = 256 * 1024 * 1024u64;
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
            ProjectSource::Asset { id, path } => {
                let ext = path.to_ascii_lowercase();
                if (path.starts_with("images/") || path.starts_with("data/"))
                    && (ext.ends_with(".tif") || ext.ends_with(".tiff")
                        || (path.starts_with("images/uploads/") && ext.ends_with(".mbtiles")))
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
                        anyhow::ensure!(
                            size <= 32 * 1024 * 1024 && size <= raster_budget,
                            "project raster asset size limit exceeded"
                        );
                        raster_budget -= size;
                        local_rasters.insert(path.clone(), file.clone());
                        file
                    };
                    (id, Source::Raster(file, if path.starts_with("images/dem/") { Kind::Hillshade } else { Kind::Raster }))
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
                        anyhow::ensure!(matches!(input,Source::Catalog(..))||matches!(input,Source::Configured(i) if base.layers[*i].catalog_leaf.is_some()),"query group requires a catalog-bound PostGIS source");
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
                    let (kind, path, dsn, table, geometry_column, catalog_leaf, mut scene, vector_mbtiles) = match input
                    {
                        Source::Configured(i) => {
                            let l = &base.layers[*i];
                            if !source_zoom_editable(l){effective = effective.intersect(l.cfg.scale_range());}
                            let vector_mbtiles=if let Some(mut settings)=l.cfg.vector_mbtiles.clone(){
                                let mut filters=inherited.clone();if let Some(f)=settings.filter.take(){filters.insert(0,f);}
                                settings.filter=combine(filters)?;settings.validate_filter()?;Some(settings)
                            }else{None};
                            let binding = if let Some(mut b) = l.catalog_leaf.clone() {
                                if let Some(f) = b.filter.take() {
                                    inherited.insert(0, f)
                                }
                                b.filter = combine(inherited)?;
                                Some(b)
                            } else {
                                anyhow::ensure!(
                                    inherited.is_empty()||vector_mbtiles.is_some(),
                                    "filters require a catalog-bound PostGIS or configured vector MBTiles source"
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
                        Source::Raster(path, kind) => {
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
                    if matches!(input,Source::Configured(i) if base.layers[*i].cfg.raster_mbtiles.is_some()){anyhow::ensure!(effective_raster_display.as_ref().is_none_or(|v|v.black>=0.&&v.white<=255.&&v.bands.is_none_or(|b|b.iter().all(|n|(1..=3).contains(n)))),"mounted raster MBTiles supports RGB bands 1..3");}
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
                            raster_mbtiles:if let Source::Configured(i)=input{base.layers[*i].cfg.raster_mbtiles.clone()}else{None},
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
                            min_zoom: zooms.0.max(*min_zoom),
                            max_zoom: zooms.1.min(*max_zoom),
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
    let source_identities = source_cache::source_identities(&layers)?;
    let source_cache=base.source_cache.fork();
    // A malformed local preference must not stop rendering: retain ordinary
    // raw pages and allow the operator to repair the preference in settings.
    let mode=store.parent_cache_mode(k).unwrap_or(ParentCacheMode::Standard);
    source_cache.parent.set_packed_mode(mode);
    Ok(Arc::new(App {
        disk_cache:base.disk_cache.clone(),
        disk_write_only:base.disk_write_only,
        disk_tiles:None,
        source_cache,
        source_cache_budget: base.source_cache_budget.clone(),
        source_identities,
        diagnostics:diagnostics::DiagnosticStore::default(),
        tegola:None,
        tegola_activation_error:false,
        project_slug: Some(k.to_owned()),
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
        let cache=owned.disk_cache.clone();
        owned.disk_tiles=cache.and_then(|cache|cache.bind(owned,draft,revision));
    }
    super::tegola_live::bind(app,revision);
}
impl Projects {
    async fn get(&self, key: &str) -> ApiResult<Shared> {
        slug(key)?;
        if !self.store.enabled() {
            return Err(unavailable());
        }
        let mut cache = self.snapshots.lock().await;
        if let Some(app) = cache.get(key) {
            return Ok(app.clone());
        }
        let base = self.base.clone();
        let store = self.store.clone();
        let k = key.to_owned();
        let cache_budget = self.cache_budget.clone();
        let app = tokio::task::spawn_blocking(move || {
            let (draft,revision) = if base.disk_cache.is_some()||std::env::var_os("MAP_TEGOLA_PROJECT_EXPORT_ROOT").is_some(){
                store.read_active_revision(&k).map_err(fail)?.ok_or_else(unknown)?
            }else{(store.read_active(&k).map_err(fail)?.ok_or_else(unknown)?,None)};
            let mut app=build(&base, &store, &k, &draft, cache_budget).map_err(fail)?;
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
        draft.materialize_linked_styles().map_err(bad)?;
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
                bad("invalid active project: check configured aliases, local GeoJSON/GeoTIFF, project symbol assets, filters and zoom limits")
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
            let revision=store.write_active_versioned(&k,&draft,expected.as_deref(),rollback.as_deref()).map_err(history_error)?;
            if let Err(_)=tegola_compile::manager::rebind_paint(&app,revision.as_deref()){
                tracing::warn!(target:"map_tile_render_gpu::tegola","paint rebind not available; explicit activation required");
            }
            bind_disk_tiles(&mut app,&draft,revision.as_deref());
            Ok((app,json!({"id":k,"active":draft,"applied":true,"revision":revision})))
        }).await.map_err(|e|fail(e.into()))??;
        let mut app=app;
        if !create {
            if let Some(previous)=cache.peek(key) {
                if let Some(owned)=Arc::get_mut(&mut app) {
                    owned.source_cache=previous.source_cache.clone();
                }
            }
        }
        app.source_cache.parent.reconcile(&app);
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
    if let Some(previous)=cache.peek(&k){if let Some(owned)=Arc::get_mut(&mut app){owned.source_cache=previous.source_cache.clone();}}
    app.source_cache.parent.reconcile(&app);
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
    Ok(Json(
        json!({"enabled":true,"projects":items.into_iter().map(|(id,title)|json!({"id":id,"title":title})).collect::<Vec<_>>(),"presets":builtin::available(&s.base)}),
    ))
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
            view: None,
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
            || matches!(layer.cfg.kind,Kind::Postgis)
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
    s.get(&k).await?;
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
    health["cache_mode"]=cache_mode_status(&app);
    Ok(Json(health))
}
fn cache_mode_status(app:&Shared)->Value{
    let managed=app.layers.iter().any(|l|super::source_cache::managed_regional_generation(l).is_some());
    app.source_cache.parent.packed_status(managed)
}
async fn scoped_cache_mode(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Response>{
    let app=s.get(&k).await?;
    Ok(no_store(Json(cache_mode_status(&app)).into_response()))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheModeRequest{mode:ParentCacheMode}
async fn scoped_cache_mode_set(State(s):State<Service>,AxPath(k):AxPath<String>,Json(req):Json<CacheModeRequest>)->ApiResult<Response>{
    if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"cache mode settings disabled".into()));}
    let _=s.get(&k).await?;
    // Serialize this preference change with project activation/eviction.
    let mut snapshots=s.snapshots.lock().await;
    let app=snapshots.get(&k).cloned().ok_or_else(||ApiError(StatusCode::CONFLICT,"project changed; retry".into()))?;
    if req.mode==ParentCacheMode::Compact&&cache_mode_status(&app)["available"]!=true{
        return Err(ApiError(StatusCode::CONFLICT,"packed cache requires an enabled feature and managed strict parent disk".into()));
    }
    let store=s.store.clone();let key=k.clone();let mode=req.mode;
    tokio::task::spawn_blocking(move||store.set_parent_cache_mode(&key,mode)).await.map_err(|e|fail(e.into()))?.map_err(fail)?;
    app.source_cache.parent.set_packed_mode(mode);
    Ok(no_store(Json(cache_mode_status(&app)).into_response()))
}
async fn scoped_query_cache_clear(State(s):State<Service>,AxPath((k,id)):AxPath<(String,String)>)->ApiResult<Response>{
    if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"query cache management disabled".into()));}
    let app=s.get(&k).await?;
    let idx=*app.ids.get(&id).ok_or_else(||ApiError(StatusCode::NOT_FOUND,"unknown project layer".into()))?;
    let identity=app.source_identities[idx].ok_or_else(||bad("selected layer has no PostGIS source"))?;
    let parents=app.source_cache.parent.invalidate(&app,identity).await.map_err(fail)?;
    let removed=app.source_cache.invalidate_source(identity);
    // External/mutable sources without parent lineage still use the legacy
    // scoped PNG key; a globally enabled managed-exact disk must not leave
    // those old PNGs addressable after a user-confirmed source refresh.
    if !app.source_cache.parent.enabled()&&(!app.source_cache.parent.exact_enabled()||super::source_cache::managed_regional_source(&app.layers[idx]).is_none()){
        if let Some(binding)=app.disk_tiles.as_ref(){
            let (_,failed)=binding.clear().await.ok_or_else(||ApiError(StatusCode::SERVICE_UNAVAILABLE,"persistent cache busy; retry".into()))?;
            if failed>0{return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE,"persistent cache clear incomplete; retry".into()));}
        }
    }
    Ok(no_store(Json(json!({"removed":removed,"parent_blocks_removed":parents,"complete":true})).into_response()))
}
async fn scoped_disk_cache_clear(State(s):State<Service>,AxPath(k):AxPath<String>)->ApiResult<Response>{
    if request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"disk cache management disabled".into()));}
    let app=s.get(&k).await?;
    let binding=app.disk_tiles.as_ref().ok_or_else(||ApiError(StatusCode::CONFLICT,"persistent project cache unavailable".into()))?;
    let (removed,failed)=binding.clear().await.ok_or_else(||fail(anyhow::anyhow!("persistent cache clear failed")))?;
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
    sheets::download(State(s.get(&k).await?),Json(req)).await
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
/// Operator-enabled regional example provisioning. The existing project API
/// validates each draft, installs its own symbols, and writes active.json.
pub(super) async fn seed_example_presets(store: ProjectStore, base: Shared) -> Result<()> {
    anyhow::ensure!(store.enabled(), "example presets require project storage");
    let service = Projects {
        store,
        base,
        snapshots: AsyncMutex::new(LruCache::new(NonZeroUsize::new(RESIDENT).unwrap())),
        cache_budget: CacheBudget::new(tile_cache::ALL_PROJECT_BYTES),
    };
    for preset in builtin::Preset::LEGACY {
        let key = format!("example-{}", preset.slug());
        if let Some((mut existing,revision)) = service.store.read_active_revision(&key)? {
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
        let draft = builtin::project_draft(preset, &service.base, preset.title().into())?;
        match service.activate(&key, draft, true, Some(preset)).await {
            Ok(_) => {
                if service.store.mark_stock_curve_upgrade(&key).is_err(){tracing::warn!(target: "map_tile_render_gpu::live_projects", project=%key,"stock label migration marker unavailable");}
                tracing::info!(target: "map_tile_render_gpu::live_projects", project=%key, "example style provisioned");
            },
            Err(ApiErrorData(StatusCode::CONFLICT, _, _)) => {
                // A concurrent create won; never overwrite it.
            }
            Err(ApiErrorData(_, message, _)) => bail!("cannot provision example project {key}: {message}"),
        }
    }
    Ok(())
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
    let s = Arc::new(Projects {
        store,
        base,
        snapshots: AsyncMutex::new(LruCache::new(NonZeroUsize::new(RESIDENT).unwrap())),
        cache_budget: CacheBudget::new(tile_cache::ALL_PROJECT_BYTES),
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
        .route("/api/projects/{slug}/history/{revision}/diff",get(revision_diff))
        .route("/api/projects/{slug}/history/{revision}/rollback",post(revision_rollback).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/terrain/dem/import", post(scoped_dem_import))
        .route("/api/projects/{slug}/terrain/derive", post(scoped_terrain_derive).layer(DefaultBodyLimit::max(4096)))
        .route("/api/projects/{slug}/tegola/status",get(scoped_tegola_status))
        .route("/api/projects/{slug}/tegola/plan",post(tegola_compile::plan).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/tegola/prepare",post(tegola_compile::prepare).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/tegola/activate",post(tegola_compile::manager::activate).layer(DefaultBodyLimit::max(2048)))
        .route("/api/projects/{slug}/tegola/tiles/{z}/{x}/{y}",get(scoped_tegola_tile))
        .route("/api/projects/{slug}/tegola/style.json",get(scoped_tegola_style))
        .route("/api/projects/{slug}/tegola/tilejson.json",get(scoped_tegola_tilejson))
        .route("/api/projects/{slug}/vector-snapshot/plan",post(full_snapshot_plan).layer(DefaultBodyLimit::max(16*1024)))
        .route("/api/projects/{slug}/vector-snapshot",get(full_snapshot_status).post(full_snapshot_start).layer(DefaultBodyLimit::max(16*1024)))
        .route("/api/projects/{slug}/vector-snapshot/cancel",post(full_snapshot_cancel))
        .route("/api/projects/{slug}/healthz", get(scoped_health))
        .route("/api/projects/{slug}/cache/mode",get(scoped_cache_mode).post(scoped_cache_mode_set).layer(DefaultBodyLimit::max(1024)))
        .route("/api/projects/{slug}/cache/clear", post(scoped_disk_cache_clear))
        .route("/api/projects/{slug}/query-cache/clear/{id}", post(scoped_query_cache_clear))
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
    async fn project_cache_mode_is_independent_persisted_and_capability_checked(){
        let dir=tempfile::tempdir().unwrap();
        let base=setup(&dir).await;let root=dir.path().join("projects");
        let store=ProjectStore::new(Some(root.clone())).unwrap();let routes=router(store.clone(),base.clone());
        for key in ["one","two"]{
            let path=format!("/api/projects/{key}");
            assert_eq!(call(&routes,"POST",&path,Some(json!({"title":key,"clone_configured":true}))).await.0,StatusCode::OK);
        }
        let path="/api/projects/one/cache/mode";
        let (st,raw)=call(&routes,"GET",path,None).await;assert_eq!(st,StatusCode::OK);
        let mode=value(&raw);assert_eq!(mode["requested"],"inherit");assert_eq!(mode["effective"],"standard");assert_eq!(mode["available"],false);
        assert_eq!(call(&routes,"POST",path,Some(json!({"mode":"compact"}))).await.0,StatusCode::CONFLICT);
        assert_eq!(call(&routes,"POST",path,Some(json!({"mode":"standard","surprise":1}))).await.0,StatusCode::UNPROCESSABLE_ENTITY);
        let (st,raw)=call(&routes,"POST",path,Some(json!({"mode":"standard"}))).await;assert_eq!(st,StatusCode::OK);assert_eq!(value(&raw)["requested"],"standard");
        assert_eq!(store.parent_cache_mode("one").unwrap(),ParentCacheMode::Standard);
        assert_eq!(store.parent_cache_mode("two").unwrap(),ParentCacheMode::Inherit);
        drop(routes);
        let restarted=router(ProjectStore::new(Some(root)).unwrap(),base);
        let (st,raw)=call(&restarted,"GET","/api/projects/one/healthz",None).await;assert_eq!(st,StatusCode::OK);assert_eq!(value(&raw)["cache_mode"]["requested"],"standard");
        let (st,raw)=call(&restarted,"POST",path,Some(json!({"mode":"inherit"}))).await;assert_eq!(st,StatusCode::OK);assert_eq!(value(&raw)["requested"],"inherit");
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
    async fn postgis_query_cache_real_readonly_fixture_if_configured() {
        if std::env::var("MAP_TILE_TEST_POSTGIS_DSN").is_err() {
            eprintln!("No MAP_TILE_TEST_POSTGIS_DSN: real query cache check skipped");
            return;
        }
        async fn spatial_calls(client: &Option<tokio_postgres::Client>) -> Option<i64> {
            if let Some(client) = client {
                let row=client.query_one("SELECT COALESCE(sum(calls),0)::bigint FROM public.pg_stat_statements WHERE dbid = (SELECT oid FROM pg_catalog.pg_database WHERE datname=current_database()) AND userid=(current_user::regrole)::oid AND query ~ $1 AND query LIKE $2",
                    &[&"WITH search AS (NOT )?MATERIALIZED",&"%\"map_tile_test\".\"places\"%"]).await.unwrap();
                Some(row.get(0))
            } else {
                None
            }
        }
        let stats_client = if std::env::var("MAP_TILE_TEST_PG_STAT_STATEMENTS")
            .ok()
            .as_deref()
            == Some("1")
        {
            let (client, connection) = tokio_postgres::connect(
                &std::env::var("MAP_TILE_TEST_POSTGIS_DSN").unwrap(),
                tokio_postgres::NoTls,
            )
            .await
            .unwrap();
            tokio::spawn(async move {
                let _ = connection.await;
            });
            Some(client)
        } else {
            None
        };
        let count_before = spatial_calls(&stats_client).await;
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        std::fs::write(&config,json!({
            "renderer":"cpu","layers":[],
            "catalog":{"sources":[{"id":"fixture","title":"Read-only fixture","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN",
            "tables":[{"id":"places","schema":"map_tile_test","table":"places","geometry_column":"geom"}]}]}
        }).to_string()).unwrap();
        let mut base = App::new(&config).await.unwrap();
        base.source_cache=base.source_cache.without_auto_batch_for_test();
        let base=Arc::new(base);
        assert!(!base.source_cache.ttl().is_zero());
        let routes = router(
            ProjectStore::new(Some(dir.path().join("projects"))).unwrap(),
            base,
        );
        let draft = json!({"title":"cache-test","sources":[{"kind":"catalog","id":"source","source_id":"fixture","table_id":"places"}],
            "nodes":[
            {"kind":"layer","id":"a","title":"A","source_id":"source","filter":{"op":"eq","column":"id","value":"A"},"style":{"point":[1,0,0,1],"radius":6}},
            {"kind":"layer","id":"b","title":"B","source_id":"source","filter":{"op":"eq","column":"id","value":"A"},"style":{"point":[0,1,0,1],"radius":6}},
            {"kind":"layer","id":"c","title":"C","source_id":"source","filter":{"op":"eq","column":"id","value":"B"},"style":{"point":[0,0,1,1],"radius":6}}]});
        let mut cached_pngs = Vec::new();
        for slug in ["first", "second"] {
            let scope_before = spatial_calls(&stats_client).await;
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
            assert_eq!(
                call(&routes, "PUT", &path, Some(draft.clone())).await.0,
                StatusCode::OK
            );
            let uri =
                format!("{path}/composite/0/0/0.png?layers=a,b,c&priorities=0,1,2&renderer=cpu");
            let (st, raw) = call(&routes, "GET", &uri, None).await;
            assert_eq!(st, StatusCode::OK);
            if slug == "first" {
                cached_pngs.push(raw.clone());
            }
            assert!(image::load_from_memory(&raw)
                .unwrap()
                .to_rgba8()
                .pixels()
                .any(|p| p[3] > 0));
            let (st, raw) = call(&routes, "GET", &format!("{path}/healthz"), None).await;
            assert_eq!(st, StatusCode::OK);
            let m = value(&raw)["postgis_query_cache"].clone();
            assert_eq!(m["queries_completed"], 2, "{m}");
            assert_eq!(m["queries_started"], 2, "{m}");
            assert_eq!(m["hits"], 1, "{m}");
            // Distinct composite key -> rerender through source cache, not PNG cache.
            let (st, second_png) = call(
                &routes,
                "GET",
                &format!("{path}/composite/0/0/0.png?layers=a,b,c&priorities=1,0,2&renderer=cpu"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            let (_, raw) = call(&routes, "GET", &format!("{path}/healthz"), None).await;
            let m = value(&raw)["postgis_query_cache"].clone();
            assert_eq!(m["queries_completed"], 2, "{m}");
            assert_eq!(m["hits"], 4, "{m}");
            if slug == "first" {
                cached_pngs.push(second_png);
            }
            if let Some(before) = scope_before {
                let count = spatial_calls(&stats_client).await.unwrap() - before;
                assert_eq!(
                    count, 2,
                    "actual cached spatial SELECT count for an exact query-pair"
                );
                eprintln!("pg_stat_statements cached query-pair {slug}: {count}");
            }
            eprintln!("real PostGIS query cache scope {slug}: {m}");
        }
        // A saved style revision discards PNGs, not exact source-query values.
        let path = "/api/projects/first";
        let mut styled=draft.clone();
        styled["nodes"][0]["style"]["point"]=json!([1,1,0,1]);
        assert_eq!(call(&routes,"PUT",path,Some(styled.clone())).await.0,StatusCode::OK);
        let (_,raw)=call(&routes,"GET",&format!("{path}/healthz"),None).await;
        assert_eq!(value(&raw)["postgis_query_cache"]["queries_completed"],2);
        let single=format!("{path}/composite/0/0/0.png?layers=a&renderer=cpu");
        let (st,paint)=call(&routes,"GET",&single,None).await;
        assert_eq!(st,StatusCode::OK);
        assert!(image::load_from_memory(&paint).unwrap().to_rgba8().pixels().any(|p|p.0==[255,255,0,255]));
        let (_,raw)=call(&routes,"GET",&format!("{path}/healthz"),None).await;
        let stats=value(&raw)["postgis_query_cache"].clone();
        assert_eq!(stats["queries_completed"],2,"style-only revision executed SQL: {stats}");
        assert_eq!(stats["hits"],5);
        // A new effective filter is a new query even for the same source.
        styled["nodes"][0]["filter"]=json!({"op":"eq","column":"id","value":"C"});
        assert_eq!(call(&routes,"PUT",path,Some(styled.clone())).await.0,StatusCode::OK);
        let (st,empty)=call(&routes,"GET",&single,None).await;
        assert_eq!(st,StatusCode::OK);
        assert!(image::load_from_memory(&empty).unwrap().to_rgba8().pixels().all(|p|p[3]==0));
        let (_,raw)=call(&routes,"GET",&format!("{path}/healthz"),None).await;
        assert_eq!(value(&raw)["postgis_query_cache"]["queries_completed"],3);
        // Explicit fresh must query despite a present result and preserve exact PNG.
        let (st,fresh)=call(&routes,"POST",&format!("{path}/composite/0/0/0.png"),Some(json!({"layers":[{"id":"a"}],"renderer":"cpu","recover_sources":true,"fresh":true}))).await;
        assert_eq!(st,StatusCode::OK);assert_eq!(fresh,empty);
        let (_,raw)=call(&routes,"GET",&format!("{path}/healthz"),None).await;
        assert_eq!(value(&raw)["postgis_query_cache"]["queries_completed"],4);
        // Different project source alias must not reuse bytes even for the same table.
        styled["sources"].as_array_mut().unwrap().push(json!({"kind":"catalog","id":"other","source_id":"fixture","table_id":"places"}));
        styled["nodes"][0]["source_id"]=json!("other");
        assert_eq!(call(&routes,"PUT",path,Some(styled.clone())).await.0,StatusCode::OK);
        assert_eq!(call(&routes,"GET",&single,None).await.1,empty);
        let (_,raw)=call(&routes,"GET",&format!("{path}/healthz"),None).await;
        assert_eq!(value(&raw)["postgis_query_cache"]["queries_completed"],5);
        assert_eq!(value(&raw)["postgis_query_cache"]["entries"],4);
        let (st,raw)=call(&routes,"POST",&format!("{path}/query-cache/clear/a"),Some(json!({}))).await;
        assert_eq!(st,StatusCode::OK);assert_eq!(value(&raw)["removed"],1);
        let (_,raw)=call(&routes,"GET",&format!("{path}/healthz"),None).await;
        assert_eq!(value(&raw)["postgis_query_cache"]["entries"],3);
        // Reset only PNG cache by reactivation. Other-source bytes were removed,
        // old-source and other-project query bytes remain isolated and available.
        styled["title"]=json!("after targeted query clear");
        assert_eq!(call(&routes,"PUT",path,Some(styled)).await.0,StatusCode::OK);
        assert_eq!(call(&routes,"GET",&single,None).await.1,empty);
        let (_,raw)=call(&routes,"GET",&format!("{path}/healthz"),None).await;
        assert_eq!(value(&raw)["postgis_query_cache"]["queries_completed"],6);
        let (_,raw)=call(&routes,"GET","/api/projects/second/healthz",None).await;
        assert_eq!(value(&raw)["postgis_query_cache"]["entries"],2);
        eprintln!("QUERY CACHE STYLE/REVISION/FRESH/FILTER/SOURCE INVALIDATION PASS");
        // Unknown but syntactically valid column fails at the DB metadata gate.
        // Repeat failures must make two actual attempts, not cache errors.
        let broken = "/api/projects/broken";
        assert_eq!(
            call(
                &routes,
                "POST",
                broken,
                Some(json!({"title":"broken","clone_configured":false}))
            )
            .await
            .0,
            StatusCode::OK
        );
        let mut bad = draft.clone();
        bad["nodes"][0]["filter"] = json!({"op":"eq","column":"not_existing","value":"A"});
        bad["nodes"].as_array_mut().unwrap().truncate(1);
        assert_eq!(
            call(&routes, "PUT", broken, Some(bad)).await.0,
            StatusCode::OK
        );
        for _ in 0..2 {
            assert_ne!(
                call(
                    &routes,
                    "GET",
                    &format!("{broken}/composite/0/0/0.png?layers=a&renderer=cpu"),
                    None
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        let (_, raw) = call(&routes, "GET", &format!("{broken}/healthz"), None).await;
        let m = value(&raw)["postgis_query_cache"].clone();
        assert_eq!(m["queries_started"], 2, "{m}");
        assert_eq!(m["queries_completed"], 0, "{m}");
        assert_eq!(m["query_failures"], 2, "{m}");
        assert_eq!(m["hits"], 0, "{m}");
        let cached_end = spatial_calls(&stats_client).await;
        // Exact same SQL and two distinct render keys with TTL=0, preserving the
        // normal composed-PNG cache. A real uncached request pair executes six
        // spatial queries instead of the two from the cached scope above.
        let mut no_cache = App::new(&config).await.unwrap();
        no_cache.source_cache = source_cache::SourceCache::new(
            std::time::Duration::ZERO,
            no_cache.source_cache_budget.clone(),
        );
        let disabled = router(
            ProjectStore::new(Some(dir.path().join("disabled-projects"))).unwrap(),
            Arc::new(no_cache),
        );
        let off = "/api/projects/off";
        assert_eq!(
            call(
                &disabled,
                "POST",
                off,
                Some(json!({"title":"off","clone_configured":false}))
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&disabled, "PUT", off, Some(draft.clone())).await.0,
            StatusCode::OK
        );
        for (i, priorities) in ["0,1,2", "1,0,2"].into_iter().enumerate() {
            let (st, raw) = call(
                &disabled,
                "GET",
                &format!(
                    "{off}/composite/0/0/0.png?layers=a,b,c&priorities={priorities}&renderer=cpu"
                ),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert_eq!(
                raw, cached_pngs[i],
                "cached and uncached PNG bytes must match"
            );
        }
        let (_, raw) = call(&disabled, "GET", &format!("{off}/healthz"), None).await;
        let off_stats = value(&raw)["postgis_query_cache"].clone();
        assert_eq!(off_stats["enabled"], false, "{off_stats}");
        assert_eq!(off_stats["queries_completed"], 6, "{off_stats}");
        assert_eq!(off_stats["hits"], 0, "{off_stats}");
        eprintln!("real PostGIS cache disabled exact query-pair: {off_stats}");
        if let Some(before) = count_before {
            let after = cached_end.unwrap();
            assert_eq!(
                after - before,
                8,
                "actual server spatial SELECT count (four initial, four filter/fresh/alias/clear; zero for style)"
            );
            eprintln!(
                "pg_stat_statements spatial SELECT delta: {}",
                after - before
            );
            let disabled_count = spatial_calls(&stats_client).await.unwrap() - after;
            assert_eq!(
                disabled_count, 6,
                "actual uncached spatial SELECT count (three layers per render)"
            );
            eprintln!(
                "pg_stat_statements disabled query-pair spatial SELECT delta: {disabled_count}"
            );
        }
        let write_before=spatial_calls(&stats_client).await;
        let mut write_app=App::new(&config).await.unwrap();
        write_app.source_cache=source_cache::SourceCache::write_only_for_test(std::time::Duration::from_secs(30),write_app.source_cache_budget.clone());
        let write_routes=router(ProjectStore::new(Some(dir.path().join("write-projects"))).unwrap(),Arc::new(write_app));
        let write_path="/api/projects/write";
        assert_eq!(call(&write_routes,"POST",write_path,Some(json!({"title":"write","clone_configured":false}))).await.0,StatusCode::OK);
        assert_eq!(call(&write_routes,"PUT",write_path,Some(draft)).await.0,StatusCode::OK);
        for (i,p) in ["0,1,2","1,0,2"].into_iter().enumerate(){
            let (st,raw)=call(&write_routes,"GET",&format!("{write_path}/composite/0/0/0.png?layers=a,b,c&priorities={p}&renderer=cpu"),None).await;
            assert_eq!(st,StatusCode::OK);assert_eq!(raw,cached_pngs[i]);
        }
        let (_,raw)=call(&write_routes,"GET",&format!("{write_path}/healthz"),None).await;
        let stats=value(&raw)["postgis_query_cache"].clone();
        assert_eq!(stats["mode"],"write");assert_eq!(stats["entries"],2);
        assert_eq!(stats["queries_completed"],6);assert_eq!(stats["hits"],0);
        if let Some(before)=write_before{assert_eq!(spatial_calls(&stats_client).await.unwrap()-before,6);}
        eprintln!("QUERY CACHE WRITE-ONLY SQL PASS: writes two keys, reads zero, six actual queries");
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
