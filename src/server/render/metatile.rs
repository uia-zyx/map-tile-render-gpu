//! Explicit bounded CPU metatiles: one expanded native-zoom composite pass,
//! optionally cropped to a native 256px XYZ cell. Never a mosaic of
//! independently rendered tiles, and never an implicit GPU fallback.
use super::*;
use map_tile_render_gpu::gpu::png_viewport;
use serde::Deserialize;

pub(super) type MetaGuard = Arc<tokio::sync::OwnedSemaphorePermit>;
static METATILE_SLOT: OnceLock<Arc<Semaphore>> = OnceLock::new();
fn default_span() -> u8 { 2 }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct QuerySpec {
    layers: String,
    #[serde(default = "default_span")]
    span: u8,
    crop_x: Option<u8>,
    crop_y: Option<u8>,
    renderer: Option<String>,
    buffer: Option<String>,
    priorities: Option<String>,
}

pub(super) async fn capabilities() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "enabled": !request_guard::public_viewer_enabled(),
        "native_tile_size": SIZE,
        "spans": [1,2,4],
        "output_sizes": [256,512,1024],
        "same_native_zoom": true,
        "aligned_origin": true,
        "single_expanded_pass": true,
        "tegola": {"single_existing_physical_key":true,"multiple_physical_keys":false,"complete_style_coverage_required":true},
        "crop_native_tile": true,
        "hidpi_same_footprint": false,
        "renderers": ["cpu"],
        "max_layers": composite::MAX_SHARED_LAYERS,
        "max_simultaneous_expanded_requests": 1,
        "saved_composite_cache": true,
        "cache_ttl_seconds": 30,
        "draft_overrides": false,
        "unsupported_styles": ["spatial_mask","pattern","point_asset","civil_symbols","building_aggregation"]
    }))
}

pub(super) async fn render(
    State(s): State<Shared>,
    AxPath((z,x,y)): AxPath<(u8,u32,String)>,
    Query(q): Query<QuerySpec>,
) -> ApiResult<Response> {
    if request_guard::public_viewer_enabled() {
        return Err(ApiError(StatusCode::FORBIDDEN, "expanded metatiles are disabled in constrained public viewer mode".into()));
    }
    if q.renderer.as_deref().is_some_and(|r|r!="cpu") {
        return Err(bad("expanded metatiles require renderer=cpu; no implicit fallback"));
    }
    let y=y.strip_suffix(".png").ok_or_else(||bad("metatile must end with .png"))?
        .parse::<u32>().map_err(bad)?;
    let viewport=Tile::metatile(z,x,y,q.span).map_err(bad)?;
    let crop=match (q.crop_x,q.crop_y) {
        (None,None)=>None,
        (Some(cx),Some(cy)) if cx<q.span&&cy<q.span=>Some((cx,cy)),
        _=>return Err(bad("specify both crop_x and crop_y inside the native metatile span")),
    };
    let ids=q.layers.split(',').map(|s|s.trim().to_owned()).collect::<Vec<_>>();
    let opts=composite::SharedOptions::parse(ids.len(),q.buffer.as_deref(),q.priorities.as_deref()).map_err(bad)?;
    // One large (up to 64 MiB MSAA working buffer) request at a time
    // across projects. Existing render permits and timeout are still used.
    let slot=Arc::new(METATILE_SLOT.get_or_init(||Arc::new(Semaphore::new(1))).clone()
        .try_acquire_owned().map_err(|_|ApiError(StatusCode::SERVICE_UNAVAILABLE,"expanded renderer busy; retry".into()))?);
    // The slot is shared with every metatile blocking render/encode job so
    // disconnecting a client cannot admit another large allocation early.
    let (full,hit)=composite::saved_metatile_png(&s,viewport,&ids,&opts,slot.clone()).await?;
    let output=if let Some((cx,cy))=crop {
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let _slot=slot;
            let source=image::load_from_memory(full.as_ref())?.to_rgba8();
            anyhow::ensure!(source.dimensions()==(viewport.size(),viewport.size()),"cached metatile dimensions");
            let cell=image::imageops::crop_imm(&source,u32::from(cx)*SIZE,u32::from(cy)*SIZE,SIZE,SIZE).to_image();
            png_viewport(cell.as_raw(),SIZE)
        }).await.map_err(|e|fail(e.into()))?.map_err(fail)?
    } else {
        // Keep the slot in this branch until the complete response is ready.
        let _slot=slot;
        full.as_ref().clone()
    };
    let mut response=image_response(output);
    response.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));
    response.headers_mut().insert("x-map-cache",header::HeaderValue::from_static(if hit {"HIT"} else {"MISS"}));
    response.headers_mut().insert("x-map-metatile-span",header::HeaderValue::from_static(match q.span {1=>"1",2=>"2",_=>"4"}));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cancelled_request_cannot_release_active_blocking_viewport_slot() {
        let semaphore=Arc::new(Semaphore::new(1));
        let guard:MetaGuard=Arc::new(semaphore.clone().try_acquire_owned().unwrap());
        let active=guard.clone();
        let (entered, entered_rx)=tokio::sync::oneshot::channel();
        let (stop, stop_rx)=std::sync::mpsc::channel();
        let work=tokio::task::spawn_blocking(move || {
            let _slot=active;
            entered.send(()).unwrap();
            stop_rx.recv().unwrap();
        });
        entered_rx.await.unwrap();
        drop(guard); // HTTP request was cancelled while blocking work remains
        assert!(semaphore.clone().try_acquire_owned().is_err());
        stop.send(()).unwrap();
        work.await.unwrap();
        assert!(semaphore.try_acquire_owned().is_ok());
    }
}
