//! Project-local spatial conditions, resolved once per unique definition and tile.
//! Only configured vector aliases may be read. Source display style, visibility
//! and scale do not affect its mask; the mask has its own explicit scale gate.
use super::*;
use super::diagnostics::SourceRenderFailure;
use map_tile_render_gpu::source_failure::{SourceFailure,SourceFailureKind};
use map_tile_render_gpu::{
    gpu::mask_samples,
    spatial_mask::{Coverage, MaskDefinition, MaskOperation, MaskSource, SpatialMask, MAX_MASKS},
};

fn check_sources(
    layers: &[Layer],
    ids: &HashMap<String, usize>,
    target: usize,
    mask: &SpatialMask,
) -> Result<()> {
    mask.validate()?;
    anyhow::ensure!(
        !matches!(layers[target].cfg.kind, Kind::Raster | Kind::Hillshade) && layers[target].cfg.vector_mbtiles.is_none() && layers[target].overlay.is_none(),
        "spatial mask requires a vector target"
    );
    for src in &mask.sources {
        let i = *ids
            .get(&src.layer_id)
            .context("unknown spatial mask source layer")?;
        anyhow::ensure!(
            i != target && !matches!(layers[i].cfg.kind, Kind::Raster | Kind::Hillshade) && layers[i].cfg.vector_mbtiles.is_none() && layers[i].overlay.is_none(),
            "spatial mask requires another vector source layer"
        );
    }
    Ok(())
}
pub(super) fn validate_layers(layers: &[Layer], ids: &HashMap<String, usize>) -> Result<()> {
    for (i, l) in layers.iter().enumerate() {
        if let Some(mask) = &l.cfg.style.spatial_mask {
            check_sources(layers, ids, i, mask)
                .with_context(|| format!("invalid spatial mask in layer {}", l.cfg.id))?;
        }
    }
    Ok(())
}
#[derive(Default)]
pub(super) struct MaskAtlas {
    definitions: Vec<MaskDefinition>,
    failed:Vec<(MaskDefinition,SourceFailureKind,usize)>,
    pub coverage: Vec<Coverage>,
}
impl MaskAtlas {
    pub async fn resolve(
        &mut self,
        app: &Shared,
        target: usize,
        tile: Tile,
        mask: Option<&SpatialMask>,
        wait: bool,
        fresh:bool,
    ) -> ApiResult<u32> {
        self.resolve_diagnostic(app,target,tile,mask,wait,fresh,None).await.map_err(SourceRenderFailure::strict)
    }
    pub async fn resolve_diagnostic(&mut self,app:&Shared,target:usize,tile:Tile,mask:Option<&SpatialMask>,wait:bool,fresh:bool,memo:Option<&source_cache::FailureMemo>)->Result<u32,SourceRenderFailure>{
        let Some(mask) = mask else {
            return Ok(0);
        };
        check_sources(&app.layers, &app.ids, target, mask).map_err(bad)?;
        let definition = mask.definition();
        if let Some(i) = self.definitions.iter().position(|v| v == &definition) {
            return Ok(i as u32 + 1);
        }
        if let Some((_,kind,source_idx))=self.failed.iter().find(|(d,_,_)|d==&definition){
            return Err(SourceRenderFailure::Recoverable{kind:*kind,source_idx:*source_idx,strict:fail(SourceFailure(*kind).into())});
        }
        if self.definitions.len()+self.failed.len() >= MAX_MASKS {
            return Err(bad("tile exceeds eight distinct spatial masks").into());
        }
        let mut includes = vec![0u8; (SIZE * SIZE) as usize];
        let mut excludes = includes.clone();
        for src in mask.sources.iter().filter(|s| s.active(tile.z)) {
            let idx = app.ids[&src.layer_id];
            let samples = match source_samples(app,idx,tile,src,wait,fresh,memo).await{
                Ok(samples)=>samples,
                Err(error)=>{if let Some((kind,source_idx))=error.recoverable(){self.failed.push((definition.clone(),kind,source_idx));}return Err(error);}
            };
            let dst = if src.operation == MaskOperation::Include {
                &mut includes
            } else {
                &mut excludes
            };
            for (dst, s) in dst.iter_mut().zip(samples) {
                *dst |= s;
            }
        }
        for (p, e) in includes.iter_mut().zip(excludes) {
            let bits = *p & !e & 15;
            let bits = if mask.invert { (!bits) & 15 } else { bits };
            *p = ((bits.count_ones() * 255 + 2) / 4) as u8;
        }
        self.definitions.push(definition);
        self.coverage.push(includes.into());
        Ok(self.coverage.len() as u32)
    }
}
async fn source_samples(
    app: &Shared,
    idx: usize,
    tile: Tile,
    src: &MaskSource,
    wait: bool,
    fresh:bool,
    memo:Option<&source_cache::FailureMemo>,
) -> Result<Vec<u8>,SourceRenderFailure> {
    let busy = || {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "mask renderer busy; retry".into(),
        )
    };
    let permit = if wait {
        app.permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| busy())?
    } else {
        app.permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?
    };
    let layer = &app.layers[idx];
    let cached=layer.scene.is_none()&&layer.dsn.is_some()&&(super::tegola_live::selected(app)||source_cache::managed_regional_candidate(layer));
    let local = if let Some(scene)=layer.scene.clone(){
        Some(scene)
    }else if cached{
        // A mask is a dependency of the saved generation, not a second
        // dynamic SQL query. Resolve its own verified polygon source binding,
        // ignoring display visibility/style, and apply the original literal
        // filter only in the native scene sampler. Never fall back to SQL.
        let fatal=|status,code,message,retryable|SourceRenderFailure::Fatal(super::ApiErrorData::typed(status,message,code,retryable).at("mask_source",Some(&layer.cfg.id)));
        if src.buffer_m!=0.{return Err(fatal(StatusCode::UNPROCESSABLE_ENTITY,"tegola_mask_style","Tegola managed spatial masks currently require zero source buffer; recompile a compatible saved generation",false));}
        if fresh{return Err(fatal(StatusCode::UNPROCESSABLE_ENTITY,"tegola_frozen_source","Tegola mask source is frozen; recompile the saved generation instead of forcing SQL",false));}
        let runtime=super::tegola_live::active(app).map_err(SourceRenderFailure::Fatal)?;
        let started=std::time::Instant::now();
        let scene=runtime.mask_source(app,idx,tile,src,memo.map(source_cache::FailureMemo::tegola_memo)).await.map_err(|error|{
            let reason=error.to_string();
            // Preserve a typed local Tegola failure for an operator partial
            // preview. The target is omitted, never drawn without its mask.
            if memo.is_some_and(|m|m.tegola_memo().recovery_enabled()){
                return super::tegola_live::source_failure(app,idx,tile,error,memo.map(source_cache::FailureMemo::tegola_memo));
            }
            if reason.contains("coverage")||reason.contains("does not cover")||reason.contains("spans multiple"){
                fatal(StatusCode::UNPROCESSABLE_ENTITY,"tegola_mask_coverage","Tegola encoded coverage is insufficient for the full spatial mask; use a compatible finer source generation",false)
            }else if reason.contains("budget"){
                fatal(StatusCode::UNPROCESSABLE_ENTITY,"tegola_mask_budget","Tegola mask source exceeds its bounded native profile",false)
            }else if reason.contains("filter")||reason.contains("field")||reason.contains("binding")||reason.contains("buffer")||reason.contains("simplif")||reason.contains("polygon"){
                fatal(StatusCode::UNPROCESSABLE_ENTITY,"tegola_mask_style","Tegola saved mask dependency or property projection is incompatible; recompile the saved generation",false)
            }else{
                SourceRenderFailure::Fatal(super::tegola_live::source_error(app,Some(idx),tile,error))
            }
        })?;
        runtime.verify(app).map_err(|_|SourceRenderFailure::Fatal(super::tegola_live::unavailable()))?;
        if let Some(m)=memo{let at=std::time::Instant::now();m.record_oldest_hit(at);m.record_deadline(at,std::time::Duration::from_secs(86400));}
        super::observability::layer_stage("mask_source",&layer.cfg.id,idx,started.elapsed(),"tegola_cache");
        Some(scene)
    }else{None};
    let dynamic=if local.is_none(){
        let bbox=tile.lonlat_bounds(src.padding(tile.z));
        Some(source_cache::fetch_diagnostic_with_tile(app,idx,bbox,None,src.filter.as_ref(),fresh,memo,Some(tile)).await?)
    }else{None};
    let src = src.clone();
    let samples=tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let _permit = permit;
        let scene = match local {
            Some(s) => s,
            None => Arc::new(Scene::new(dynamic.context("missing mask vector source")?)?),
        };
        let vertices = scene.spatial_mask_vertices(tile, &src)?;
        mask_samples(&vertices)
    })
    .await
    .map_err(|e| fail(e.into()))?
    .map_err(|e|{let kind=e.downcast_ref::<SourceFailure>().map(|f|f.0);let strict=fail(e);match kind{Some(kind)=>SourceRenderFailure::Recoverable{kind,source_idx:idx,strict},None=>SourceRenderFailure::Fatal(strict)}})?;
    // Fence again after potentially costly native tessellation/sampling.
    if cached{super::tegola_live::active(app).map_err(SourceRenderFailure::Fatal)?.verify(app).map_err(|_|SourceRenderFailure::Fatal(super::tegola_live::unavailable()))?;}
    Ok(samples)
}
