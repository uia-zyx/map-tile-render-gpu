//! Project-local spatial conditions, resolved once per unique definition and tile.
//! Only configured vector aliases may be read. Source display style, visibility
//! and scale do not affect its mask; the mask has its own explicit scale gate.
use super::*;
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
        !matches!(layers[target].cfg.kind, Kind::Raster | Kind::Hillshade),
        "spatial mask requires a vector target"
    );
    for src in &mask.sources {
        let i = *ids
            .get(&src.layer_id)
            .context("unknown spatial mask source layer")?;
        anyhow::ensure!(
            i != target && !matches!(layers[i].cfg.kind, Kind::Raster | Kind::Hillshade),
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
    ) -> ApiResult<u32> {
        let Some(mask) = mask else {
            return Ok(0);
        };
        check_sources(&app.layers, &app.ids, target, mask).map_err(bad)?;
        let definition = mask.definition();
        if let Some(i) = self.definitions.iter().position(|v| v == &definition) {
            return Ok(i as u32 + 1);
        }
        if self.definitions.len() >= MAX_MASKS {
            return Err(bad("tile exceeds eight distinct spatial masks"));
        }
        let mut includes = vec![0u8; (SIZE * SIZE) as usize];
        let mut excludes = includes.clone();
        for src in mask.sources.iter().filter(|s| s.active(tile.z)) {
            let idx = app.ids[&src.layer_id];
            let samples = source_samples(app, idx, tile, src, wait).await?;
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
) -> ApiResult<Vec<u8>> {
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
    let local = layer.scene.clone();
    let dynamic = if local.is_none() {
        let bbox = tile.lonlat_bounds(src.padding(tile.z));
        let dsn = layer
            .dsn
            .as_ref()
            .ok_or_else(|| bad("mask vector source unavailable"))?;
        let data = if let Some(binding) = &layer.catalog_leaf {
            sources::postgis_geojson_filtered(dsn, &binding.table, bbox, binding.filter.as_ref())
                .await
        } else {
            sources::postgis_geojson(
                dsn,
                layer
                    .cfg
                    .table
                    .as_deref()
                    .ok_or_else(|| bad("missing mask table"))?,
                layer
                    .cfg
                    .geometry_column
                    .as_deref()
                    .ok_or_else(|| bad("missing mask geometry column"))?,
                bbox,
            )
            .await
        }
        .map_err(fail)?;
        Some(data)
    } else {
        None
    };
    let src = src.clone();
    tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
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
    .map_err(fail)
}
