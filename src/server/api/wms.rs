//! WMS 1.1.1 / 1.3.0 PNG map service on top of the same XYZ source renderer.
//! CRS is EPSG:3857 only. Arbitrary BBOX is mapped to a bounded tile mosaic
//! using pixel-centre coordinates, then sampled with premultiplied alpha.
use super::{ApiResult, Shared};
use axum::{
    body::{Body, Bytes},
    Json,
    extract::{Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder, Rgba, RgbaImage};
use map_tile_render_gpu::{
    blend::BlendMode,
    tile::{Tile, MAX_ZOOM, ORIGIN, SIZE},
};
use std::{collections::HashMap, io::{self, Seek, Write}, path::Path, time::Duration};
use futures_util::{stream, StreamExt};
use serde_json::{json, Value};
use serde::{Deserialize,Serialize};
use tokio::sync::OnceCell;
use tokio::io::AsyncReadExt;

pub(crate) const SMALL_MAX_DIM: u32 = 2048;
const MAX_DIM: u32 = 10000;
const MAX_LARGE_TILES: usize = 4096;
const MAX_LARGE_LAYER_TILES: usize = 65536;
const MAX_LARGE_SECONDS: u64 = 1800;
// All large exports share one raw RGBA mosaic. Its maximum size is fixed
// by the validated native tile budget, not the compressibility of the map.
const MAX_NATIVE_MOSAIC_BYTES: u64 = MAX_LARGE_TILES as u64 * SIZE as u64 * SIZE as u64 * 4;
const MOSAIC_STRIP_TILES: u32 = 32;
const MAX_LARGE_PNG_BYTES: u64 = 450 * 1024 * 1024;
const MAX_TILES: usize = 128;
const MAX_LAYERS: usize = 32;
const MAX_WMS_TILE_WORKERS: usize = 4;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct WorkerCounts { small:usize, large:usize }
static WMS_WORKERS: std::sync::OnceLock<WorkerCounts> = std::sync::OnceLock::new();
fn resolve_workers(value:&str, available:usize)->Result<WorkerCounts,&'static str>{
    if value.trim().eq_ignore_ascii_case("auto"){
        let n=available.clamp(1,MAX_WMS_TILE_WORKERS);
        return Ok(WorkerCounts{small:n,large:n.min(2)});
    }
    let n=value.trim().parse::<usize>().ok().filter(|n|(1..=MAX_WMS_TILE_WORKERS).contains(n))
        .ok_or("MAP_WMS_TILE_WORKERS must be auto or an integer from 1 to 4")?;
    Ok(WorkerCounts{small:n,large:n})
}
fn available_workers()->usize{
    std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1)
}
pub(super) fn configure_workers()->anyhow::Result<()> {
    let value=match std::env::var("MAP_WMS_TILE_WORKERS"){
        Ok(value)=>value,
        Err(std::env::VarError::NotPresent)=>"auto".to_owned(),
        Err(e)=>return Err(e.into()),
    };
    let counts=resolve_workers(&value,available_workers()).map_err(anyhow::Error::msg)?;
    WMS_WORKERS.set(counts).map_err(|_|anyhow::anyhow!("WMS tile workers already configured"))?;
    tracing::info!(target: "map_tile_render_gpu::wms", small=counts.small,large=counts.large,"configured WMS tile workers");
    Ok(())
}
fn workers()->WorkerCounts {
    *WMS_WORKERS.get_or_init(||resolve_workers("auto",available_workers()).expect("valid automatic WMS worker count"))
}
// Dense original-page source scenes retain bounded decode reservations
// until their tile's full composite finishes. Parallel WMS tiles can each
// retain one reservation while requesting another, producing avoidable
// Busy failures. Keep tile order/paint exact, but process this WMS request
// one spatial tile at a time when selected active sources may page.
// Ordinary/raster WMS and independent map tile concurrency stay unchanged.
fn bounded_tile_workers(configured:usize,uses_original_pages:bool)->usize{if uses_original_pages{1}else{configured}}
fn wms_tile_workers(s:&Shared,layers:&[(usize,f32)],z:u8,scale:f64,configured:usize)->usize{
    let uses_original_pages=s.tegola.as_ref().is_some_and(|rt|layers.iter().any(|(idx,opacity)|{
        let cfg=&s.layers[*idx].cfg;
        *opacity>0.&&z>=cfg.min_zoom&&z<=cfg.max_zoom&&cfg.scale_range().includes(scale)
            &&(rt.original_page_capable(*idx)||(cfg.style.spatial_mask.is_some()&&rt.any_original_page_capable()))
    }));
    bounded_tile_workers(configured,uses_original_pages)
}
fn worker_header(n:usize)->header::HeaderValue {
    header::HeaderValue::from_static(match n {1=>"1",2=>"2",3=>"3",4=>"4",_=>unreachable!("bounded WMS worker count")})
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn xml_response(body: String, status: StatusCode) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/xml; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}
pub(crate) fn exception(version: &str, code: &str, text: &str, status: StatusCode) -> Response {
    let v = if version == "1.1.1" { "1.1.1" } else { "1.3.0" };
    let ns = if v == "1.3.0" {
        r#" xmlns="http://www.opengis.net/ogc""#
    } else {
        ""
    };
    xml_response(
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><ServiceExceptionReport version="{v}"{ns}><ServiceException code="{}">{}</ServiceException></ServiceExceptionReport>"#,
            xml(code),
            xml(text)
        ),
        status,
    )
}
// Internal-only response metadata: WMS retains its XML exception contract,
// while in-process map vision can distinguish actual admission pressure from
// a source that is unavailable. Never classify arbitrary exception text.
#[derive(Clone,Copy)]
pub(super) struct WmsAdmissionBusy;
fn render_exception(version:&str,e:super::ApiError)->Response {
    let busy=e.0==StatusCode::SERVICE_UNAVAILABLE && match &e.2 {
        Some(detail)=>matches!(detail.code,"render_queue_full"|"render_queue_timeout"|"wms_admission_busy"),
        None=>e.1=="WMS renderer busy; retry",
    };
    let mut response=exception(version,"NoApplicableCode",&e.1,e.0);
    if busy{response.extensions_mut().insert(WmsAdmissionBusy);}
    response
}
fn capabilities(s: &Shared, v: &str, path: &str, large:bool,projections:&[String]) -> Response {
    let old = v == "1.1.1";
    let root = if old {
        "WMT_MS_Capabilities"
    } else {
        "WMS_Capabilities"
    };
    let namespace = if old {
        ""
    } else {
        r#" xmlns="http://www.opengis.net/wms""#
    };
    let crs = if old { "SRS" } else { "CRS" };
    let name = if old { "OGC:WMS" } else { "WMS" };
    let geographic = if old {
        r#"<LatLonBoundingBox minx="-180" miny="-85.05112878" maxx="180" maxy="85.05112878"/>"#
    } else {
        r#"<EX_GeographicBoundingBox><westBoundLongitude>-180</westBoundLongitude><eastBoundLongitude>180</eastBoundLongitude><southBoundLatitude>-85.05112878</southBoundLatitude><northBoundLatitude>85.05112878</northBoundLatitude></EX_GeographicBoundingBox>"#
    };
    let bounds = format!(
        r#"<BoundingBox {crs}="EPSG:3857" minx="{}" miny="{}" maxx="{}" maxy="{}"/>"#,
        -ORIGIN, -ORIGIN, ORIGIN, ORIGIN
    );
    let attribution = s
        .attribution
        .as_ref()
        .map(|t| format!("<Attribution><Title>{}</Title></Attribution>", xml(t)))
        .unwrap_or_default();
    let mut list = String::new();
    for l in &s.layers {
        list.push_str(&format!(r#"<Layer queryable="{}"><Name>{}</Name><Title>{}</Title><Style><Name>default</Name><Title>Configured style</Title></Style></Layer>"#,u8::from(super::inspector::queryable(l)),xml(&l.cfg.id),xml(&l.cfg.title)));
    }
    let path = xml(path);
    let endpoint = format!(
        r#"<DCPType><HTTP><Get><OnlineResource xlink:type="simple" xlink:href="{path}?"/></Get></HTTP></DCPType>"#
    );
    let info=if s.layers.iter().any(super::inspector::queryable){format!("<GetFeatureInfo><Format>application/json</Format><Format>application/geo+json</Format>{endpoint}</GetFeatureInfo>")}else{String::new()};
    let max_dim=if large {MAX_DIM} else {SMALL_MAX_DIM};
    let dimensions=if old {String::new()} else {format!("<MaxWidth>{max_dim}</MaxWidth><MaxHeight>{max_dim}</MaxHeight>")};
    let projection_tags=projections.iter().map(|p|format!("<{crs}>{}</{crs}>",xml(p))).collect::<Vec<_>>().join("");
    let format = if old {
        "application/vnd.ogc.wms_xml"
    } else {
        "text/xml"
    };
    let exception_format = if old {
        "application/vnd.ogc.se_xml"
    } else {
        "XML"
    };
    xml_response(
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<{root}{namespace} xmlns:xlink="http://www.w3.org/1999/xlink" version="{v}">
<Service><Name>{name}</Name><Title>Map Tile Render GPU</Title><OnlineResource xlink:type="simple" xlink:href="{path}?"/><Fees>none</Fees><AccessConstraints>none</AccessConstraints>{dimensions}</Service>
<Capability><Request><GetCapabilities><Format>{format}</Format>{endpoint}</GetCapabilities><GetMap><Format>image/png</Format>{endpoint}</GetMap>{info}</Request><Exception><Format>{exception_format}</Format></Exception>
<Layer queryable="0"><Title>Configured layers</Title>{projection_tags}{geographic}{bounds}{attribution}{list}</Layer></Capability></{root}>"#
        ),
        StatusCode::OK,
    )
}

#[derive(Debug)]
struct MapRequest {
    crs:u32,
    bbox: [f64; 4],
    width: u32,
    height: u32,
    layers: Vec<String>,
    transparent: bool,
    background: [u8; 3],
    shared: Option<super::composite::SharedOptions>,
}
fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .or_else(|| s.strip_prefix('#'))
        .unwrap_or(s);
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    Some([
        u8::from_str_radix(&s[..2], 16).ok()?,
        u8::from_str_radix(&s[2..4], 16).ok()?,
        u8::from_str_radix(&s[4..], 16).ok()?,
    ])
}
fn parse_supported_crs(s:&str)->Option<u32>{
    let code=s.strip_prefix("EPSG:")?.parse::<u32>().ok()?;
    (code==3857 || (28404..=28432).contains(&code) || (20904..=20932).contains(&code) || (32601..=32660).contains(&code) || (32701..=32760).contains(&code) || (25828..=25838).contains(&code) || (26901..=26923).contains(&code)).then_some(code)
}
fn north_east(code:u32)->bool{(28404..=28432).contains(&code)||(20904..=20932).contains(&code)}
fn parse_map(
    q: &HashMap<String, String>,
    version: &str,
) -> Result<MapRequest, (&'static str, &'static str)> {
    let err = |s| ("InvalidParameterValue", s);
    let crs_name=q.get(if version=="1.1.1"{"SRS"}else{"CRS"}).map(String::as_str);
    let Some(crs)=crs_name.and_then(parse_supported_crs) else {return Err((if version=="1.1.1"{"InvalidSRS"}else{"InvalidCRS"},"unsupported projected EPSG CRS"));};
    if q.get("FORMAT").map(|v| v.to_ascii_lowercase()).as_deref() != Some("image/png") {
        return Err(("InvalidFormat", "only image/png is supported"));
    }
    let vals = q
        .get("BBOX")
        .ok_or(err("BBOX is required"))?
        .split(',')
        .map(|s| s.trim().parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| err("BBOX must contain four numbers"))?;
    let bbox: [f64; 4] = vals
        .try_into()
        .map_err(|_| err("BBOX must contain four numbers"))?;
    // WMS 1.3.0 follows the EPSG axis order. The GK definitions are
    // northing,easting; 1.1.1 uses conventional projected x,y.
    let bbox=if version=="1.3.0" && north_east(crs){[bbox[1],bbox[0],bbox[3],bbox[2]]}else{bbox};
    let [a,b,c,d]=bbox;
    let limit=if crs==3857{ORIGIN+0.001}else{1e9};
    if !bbox.iter().all(|v|v.is_finite()&&v.abs()<=limit)||a>=c||b>=d{return Err(err("BBOX must be ordered in the requested projected CRS"));}
    let bbox=if crs==3857{bbox.map(|v|v.clamp(-ORIGIN,ORIGIN))}else{bbox};
    if bbox[0]>=bbox[2]||bbox[1]>=bbox[3]{return Err(err("BBOX has zero area"));}
    let dim = |key: &str| {
        q.get(key)
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v > 0 && *v <= MAX_DIM)
            .ok_or(err("WIDTH and HEIGHT must be 1..10000"))
    };
    let width = dim("WIDTH")?;
    let height = dim("HEIGHT")?;
    let layers = q
        .get("LAYERS")
        .ok_or(err("LAYERS is required"))?
        .split(',')
        .map(|s| s.trim().to_owned())
        .collect::<Vec<_>>();
    if layers.is_empty() || layers.len() > MAX_LAYERS || layers.iter().any(|s| s.is_empty()) {
        return Err(err("LAYERS must contain 1..32 configured layer IDs"));
    }
    let styles = q.get("STYLES").map(String::as_str).unwrap_or("");
    if !styles.is_empty() {
        let values = styles.split(',').collect::<Vec<_>>();
        if values.len() != layers.len() || values.iter().any(|s| !s.is_empty() && *s != "default") {
            return Err((
                "StyleNotDefined",
                "only the configured default style is supported",
            ));
        }
    }
    let transparent = match q
        .get("TRANSPARENT")
        .map(|v| v.to_ascii_lowercase())
        .as_deref()
    {
        None | Some("false") => false,
        Some("true") => true,
        _ => return Err(err("TRANSPARENT must be TRUE or FALSE")),
    };
    let background = match q.get("BGCOLOR") {
        None => [255; 3],
        Some(v) => parse_hex(v).ok_or(err("BGCOLOR must be 0xRRGGBB"))?,
    };
    let shared = match q.get("DECLUTTER").map(String::as_str) {
        None => {
            if q.contains_key("BUFFER") || q.contains_key("PRIORITIES") {
                return Err(err("BUFFER/PRIORITIES require DECLUTTER=shared"));
            }
            None
        }
        Some(v) if v.eq_ignore_ascii_case("shared") => Some(
            super::composite::SharedOptions::parse(
                layers.len(),
                q.get("BUFFER").map(String::as_str),
                q.get("PRIORITIES").map(String::as_str),
            )
            .map_err(err)?,
        ),
        _ => return Err(err("DECLUTTER must be shared when supplied")),
    };
    Ok(MapRequest {
        crs,
        bbox,
        width,
        height,
        layers,
        transparent,
        background,
        shared,
    })
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    z: u8,
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
}
impl Plan {
    fn count(self) -> usize {
        ((self.x1 - self.x0 + 1) as usize) * ((self.y1 - self.y0 + 1) as usize)
    }
    fn span(self) -> f64 {
        2. * ORIGIN / (1u32 << self.z) as f64
    }
    fn bounds(self) -> [f64; 4] {
        let span = self.span();
        [
            -ORIGIN + self.x0 as f64 * span,
            ORIGIN - (self.y1 + 1) as f64 * span,
            -ORIGIN + (self.x1 + 1) as f64 * span,
            ORIGIN - self.y0 as f64 * span,
        ]
    }
}
// A BBOX produced from exact XYZ tile extents can be a few ulps off
// after JSON/text conversion and subtracting the Mercator origin. Don't
// unnecessarily advance a full zoom or request a neighboring zero-area tile.
fn near_integer(v: f64) -> f64 {
    if (v - v.round()).abs() <= 1e-8 {
        v.round()
    } else {
        v
    }
}
fn plan(req: &MapRequest) -> Plan {
    let [a, b, c, d] = req.bbox;
    // Choose nearest resolution at or finer than the requested map pixels.
    let resolution = ((c - a) / req.width as f64).min((d - b) / req.height as f64);
    let mut z = (near_integer((2. * ORIGIN / (SIZE as f64 * resolution)).log2())
        .ceil()
        .max(0.) as u8)
        .min(MAX_ZOOM);
    // If the request has an extreme aspect ratio, reduce intermediate resolution
    // until the operation budget is met; don't issue unlimited tile work.
    loop {
        let n = 1u32 << z;
        let span = 2. * ORIGIN / n as f64;
        let index = |raw: f64| raw.clamp(0., (n - 1) as f64) as u32;
        let x0 = index(near_integer((a + ORIGIN) / span).floor());
        let x1 = index((near_integer((c + ORIGIN) / span).ceil() - 1.).max(x0 as f64));
        let y0 = index(near_integer((ORIGIN - d) / span).floor());
        let y1 = index((near_integer((ORIGIN - b) / span).ceil() - 1.).max(y0 as f64));
        let p = Plan { z, x0, x1, y0, y1 };
        if p.count() * req.layers.len() <= MAX_TILES || z == 0 {
            return p;
        }
        z -= 1
    }
}

fn composite(dst: &mut Rgba<u8>, src: Rgba<u8>, opacity: f32) {
    BlendMode::Normal.pixel(&mut dst.0, &src.0, opacity);
}
#[derive(Clone, Copy)]
struct AxisSample {
    lo: u32,
    hi: u32,
    fraction: f32,
}
impl AxisSample {
    fn new(coordinate: f64, size: u32) -> Self {
        let v = coordinate.clamp(0., (size - 1) as f64);
        let lo = v.floor() as u32;
        Self { lo, hi: (lo + 1).min(size - 1), fraction: (v - lo as f64) as f32 }
    }
}
#[cfg(test)]
fn sample(img: &RgbaImage, x: f64, y: f64) -> Rgba<u8> {
    sample_axes(img, AxisSample::new(x, img.width()), AxisSample::new(y, img.height()))
}
#[inline]
fn sample_axes(img: &RgbaImage, x: AxisSample, y: AxisSample) -> Rgba<u8> {
    let (ix, jx, dx) = (x.lo, x.hi, x.fraction);
    let (iy, jy, dy) = (y.lo, y.hi, y.fraction);
    let mut p = [0f32; 4];
    for (px, w) in [
        (img.get_pixel(ix, iy), (1. - dx) * (1. - dy)),
        (img.get_pixel(jx, iy), dx * (1. - dy)),
        (img.get_pixel(ix, jy), (1. - dx) * dy),
        (img.get_pixel(jx, jy), dx * dy),
    ] {
        let a = px[3] as f32 / 255.;
        for c in 0..3 {
            p[c] += px[c] as f32 * a * w
        }
        p[3] += a * w;
    }
    let alpha = (p[3] * 255.).round() as u8;
    if alpha == 0 {
        return Rgba([0; 4]);
    }
    Rgba([
        (p[0] / p[3]).round() as u8,
        (p[1] / p[3]).round() as u8,
        (p[2] / p[3]).round() as u8,
        alpha,
    ])
}
fn map_rgba(mosaic: &RgbaImage, req: &MapRequest, p: Plan) -> RgbaImage {
    let mut dest = RgbaImage::new(req.width, req.height);
    let [left, _, _, top] = p.bounds();
    let meters_per_pixel = p.span() / SIZE as f64;
    let [minx, miny, maxx, maxy] = req.bbox;
    // The WMS coordinate transform is separable. Compute each column and
    // row once, with exactly the former f64 arithmetic, clamp, and f32
    // fraction. No change to sampling positions or bilinear alpha math.
    let xs = (0..req.width).map(|x| {
        let merc_x = minx + (x as f64 + 0.5) * (maxx - minx) / req.width as f64;
        AxisSample::new((merc_x - left) / meters_per_pixel - 0.5, mosaic.width())
    }).collect::<Vec<_>>();
    let ys = (0..req.height).map(|y| {
        let merc_y = maxy - (y as f64 + 0.5) * (maxy - miny) / req.height as f64;
        AxisSample::new((top - merc_y) / meters_per_pixel - 0.5, mosaic.height())
    }).collect::<Vec<_>>();
    for (row, y) in dest.rows_mut().zip(ys) {
        for (out, x) in row.zip(xs.iter().copied()) {
            let rgba = sample_axes(mosaic, x, y);
            if req.transparent {
                *out = rgba
            } else {
                *out = Rgba([req.background[0], req.background[1], req.background[2], 255]);
                composite(out, rgba, 1.)
            }
        }
    }
    dest
}
fn map_image(mosaic: RgbaImage, req: MapRequest, p: Plan) -> Result<Vec<u8>, image::ImageError> {
    let dest = map_rgba(&mosaic, &req, p);
    let mut data = Vec::new();
    PngEncoder::new(&mut data).write_image(
        dest.as_raw(),
        req.width,
        req.height,
        ColorType::Rgba8.into(),
    )?;
    Ok(data)
}
// Exactly the legacy single-tile composition used by both paths.
async fn render_tile_at_scale(s:&Shared,p:Plan,x:u32,y:u32,layers:&[(usize,f32)],shared:Option<&(Vec<String>,super::composite::SharedOptions)>,gpu:bool,scale:f64)->ApiResult<(u32,u32,RgbaImage)> {
                let tile = Tile::new(p.z, x, y).map_err(super::bad)?;
                if let Some(shared) = shared {
                    let out = super::composite::shared_tile_at_scale(
                        s, tile, &shared.0, &shared.1, gpu, scale,
                    )
                    .await?;
                    return Ok::<_, super::ApiError>((x, y, out));
                }
                let mut out = RgbaImage::new(SIZE, SIZE);
                let mut i = 0;
                while i < layers.len() {
                    let (idx, opacity) = layers[i];
                    let cfg = &s.layers[idx].cfg;
                    if opacity == 0.
                        || p.z < cfg.min_zoom
                        || p.z > cfg.max_zoom
                        || !cfg.scale_range().includes(scale)
                    {
                        i += 1;
                        continue;
                    }
                    let road = |j: usize| {
                        let (idx, a) = layers[j];
                        let c = &s.layers[idx].cfg;
                        a == 1.
                            && c.blend_mode.is_normal()
                            && (c.style.road_attributes || c.style.line_grade)
                            && !matches!(c.kind, super::Kind::Raster | super::Kind::Hillshade)
                    };
                    let mut end = i + 1;
                    if road(i) {
                        while end < layers.len() {
                            let (idx, a) = layers[end];
                            let c = &s.layers[idx].cfg;
                            if a == 0.
                                || p.z < c.min_zoom
                                || p.z > c.max_zoom
                                || !c.scale_range().includes(scale)
                                || road(end)
                            {
                                end += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    if end > i + 1 {
                        let ids: Vec<_> = layers[i..end]
                            .iter()
                            .map(|(idx, _)| s.layers[*idx].cfg.id.clone())
                            .collect();
                        let opts = super::composite::SharedOptions::parse(ids.len(), None, None)
                            .map_err(super::bad)?;
                        let img = super::composite::shared_tile_at_scale(
                            s, tile, &ids, &opts, gpu, scale,
                        )
                        .await?;
                        for (dst, src) in out.pixels_mut().zip(img.pixels()) {
                            composite(dst, *src, 1.);
                        }
                    } else {
                        let bytes = s.tile_wait_scale(idx, tile, gpu, scale).await?;
                        let img = image::load_from_memory(bytes.as_ref())
                            .map_err(|e| super::fail(e.into()))?
                            .to_rgba8();
                        if img.width() != SIZE || img.height() != SIZE {
                            return Err(super::bad("source tile has wrong dimensions"));
                        }
                        for (dst, src) in out.pixels_mut().zip(img.pixels()) {
                            cfg.blend_mode.pixel(&mut dst.0, &src.0, opacity);
                        }
                    }
                    i = end;
                }
                Ok::<_, super::ApiError>((x, y, out))
}

async fn render(s: Shared, req: MapRequest, gpu: bool) -> ApiResult<Response> {
    let queue=super::observability::Stage::start("wms_admission");
    let permit = s.wms_permits.clone().try_acquire_owned().map_err(|_| {
        super::ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "WMS renderer busy; retry".into(),
        )
    })?;
    queue.finish("ok");
    let p = plan(&req);
    let scale = super::scale_visibility::wms(req.bbox, req.width, req.height);
    let mut mosaic = RgbaImage::new((p.x1 - p.x0 + 1) * SIZE, (p.y1 - p.y0 + 1) * SIZE);
    // Process a bounded number of independent spatial tiles at once. Within
    // each tile, preserve requested layer order and exactly the same blend.
    // Joining out of order cannot change pixels because tile windows are disjoint.
    let layers: Vec<(usize, f32)> = req
        .layers
        .iter()
        .map(|id| {
            let idx = *s.ids.get(id).ok_or_else(|| super::bad("unknown layer"))?;
            Ok((idx, s.layers[idx].cfg.opacity))
        })
        .collect::<ApiResult<_>>()?;
    let layers = std::sync::Arc::new(layers);
    let shared = req
        .shared
        .clone()
        .map(|o| std::sync::Arc::new((req.layers.clone(), o)));
    let tile_stage=super::observability::Stage::start("wms_tiles");
    let mut positions = (p.y0..=p.y1).flat_map(|y| (p.x0..=p.x1).map(move |x| (x, y)));
    let mut jobs = tokio::task::JoinSet::new();
    let worker_count=wms_tile_workers(&s,&layers,p.z,scale,workers().small);
    loop {
        while jobs.len() < worker_count {
            let Some((x, y)) = positions.next() else {
                break;
            };
            let s = s.clone();
            let layers = layers.clone();
            let shared = shared.clone();
            jobs.spawn(super::observability::inherited(async move {render_tile_at_scale(&s,p,x,y,&layers,shared.as_deref(),gpu,scale).await}));
        }
        let Some(result) = jobs.join_next().await else {
            break;
        };
        let (x, y, img) = result.map_err(|e| super::fail(e.into()))??;
        image::imageops::replace(
            &mut mosaic,
            &img,
            ((x - p.x0) * SIZE).into(),
            ((y - p.y0) * SIZE).into(),
        );
    }
    tile_stage.finish("ok");
    let png_stage=super::observability::Stage::start("wms_resample_png");
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        map_image(mosaic, req, p)
    })
    .await
    .map_err(|e| super::fail(e.into()))?
    .map_err(|e| super::fail(e.into()))?;
    png_stage.finish("ok");
    let mut response=super::image_response(bytes);
    response.headers_mut().insert("x-map-wms-workers", worker_header(worker_count));
    Ok(response)
}

/// A large map must have native source resolution at least as fine as the
/// smallest output pixel axis. Unlike the legacy small-map budget planner,
/// this never reduces zoom to fit the budget.
fn plan_large(req:&MapRequest)->ApiResult<Plan>{
    let [a,b,c,d]=req.bbox;
    let resolution=((c-a)/req.width as f64).min((d-b)/req.height as f64);
    let z=near_integer((2.*ORIGIN/(SIZE as f64*resolution)).log2()).ceil().max(0.);
    if !z.is_finite() || z>f64::from(MAX_ZOOM){return Err(super::bad("requested resolution exceeds native XYZ zoom limit"));}
    let z=z as u8;let n=1u32<<z;let span=2.*ORIGIN/n as f64;
    let index=|v:f64|v.clamp(0.,(n-1) as f64) as u32;
    // One source pixel of adjacent data for bilinear crop; clamp at the
    // valid world edge. Does not change the requested output bbox.
    let pad=1./SIZE as f64;
    let x0=index(near_integer((a+ORIGIN)/span-pad).floor());
    let x1=index((near_integer((c+ORIGIN)/span+pad).ceil()-1.).max(x0 as f64));
    let y0=index(near_integer((ORIGIN-d)/span-pad).floor());
    let y1=index((near_integer((ORIGIN-b)/span+pad).ceil()-1.).max(y0 as f64));
    let p=Plan{z,x0,x1,y0,y1};
    if p.count()>MAX_LARGE_TILES{return Err(super::bad(format!("large WMS requires {} native tiles; limit {MAX_LARGE_TILES}",p.count())));}
    Ok(p)
}
static REGISTRY: OnceCell<Vec<Value>>=OnceCell::const_new();
async fn projection_registry()->ApiResult<&'static Vec<Value>>{
    REGISTRY.get_or_try_init(||async{
        let bytes=super::sheets::invoke("registry",&json!({}),None,Duration::from_secs(30)).await?;
        let root:Value=serde_json::from_slice(&bytes).map_err(|e|super::fail(e.into()))?;
        let arr=root["projections"].as_array().ok_or_else(||super::bad("projection registry unavailable"))?;
        let valid=arr.iter().filter(|e|e["crs"].as_str().and_then(parse_supported_crs).is_some()).cloned().collect::<Vec<_>>();
        if valid.is_empty(){return Err(super::bad("projection registry empty"));}
        Ok(valid)
    }).await
}
async fn projection_names()->Vec<String>{
    match projection_registry().await{
        Ok(v)=>v.iter().filter_map(|e|e["crs"].as_str().map(str::to_owned)).collect(),
        Err(_)=>vec!["EPSG:3857".to_owned()],
    }
}
pub async fn projections()->ApiResult<Json<Value>>{
    Ok(Json(json!({"projections":projection_registry().await?})))
}
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtentRequest{
    bbox:[f64;4],bbox_crs:String,
    #[serde(default)] target_crs:Option<String>,
    #[serde(default)] family:Option<String>,
    #[serde(default)] zone:Option<u8>,
    #[serde(default)] layer_count:Option<usize>,
    width:u32,height:u32,version:String,
}
#[derive(Deserialize)]
struct NativeProjectionPlan{source_zoom:u8,tile_count:usize,tile_range:[u32;4]}
fn checked_native_plan(v:Value)->ApiResult<Plan>{
    let n:NativeProjectionPlan=serde_json::from_value(v).map_err(|e|super::fail(e.into()))?;
    let [x0,y0,x1,y1]=n.tile_range;let z=n.source_zoom;
    Tile::new(z,x0,y0).map_err(super::bad)?;Tile::new(z,x1,y1).map_err(super::bad)?;
    if x0>x1||y0>y1{return Err(super::bad("invalid projected tile range"));}
    let p=Plan{z,x0,x1,y0,y1};
    if p.count()!=n.tile_count||p.count()>MAX_LARGE_TILES{return Err(super::bad("projected map exceeds native tile budget"));}
    Ok(p)
}
async fn projected_tile_plan(req:&MapRequest)->ApiResult<Plan>{
    let bytes=super::sheets::invoke("projected_plan",&json!({"crs":format!("EPSG:{}",req.crs),"bbox":req.bbox,"width":req.width,"height":req.height}),None,Duration::from_secs(20)).await?;
    checked_native_plan(serde_json::from_slice(&bytes).map_err(|e|super::fail(e.into()))?)
}
pub async fn extent_plan(Json(req):Json<ExtentRequest>)->ApiResult<Json<Value>>{
    if req.width==0||req.height==0||req.width>MAX_DIM||req.height>MAX_DIM||
        !matches!(req.version.as_str(),"1.1.1"|"1.3.0")||
        !matches!(req.bbox_crs.as_str(),"EPSG:3857"|"EPSG:4326")||
        req.target_crs.as_ref().is_some_and(|x|parse_supported_crs(x).is_none())||
        req.family.as_ref().is_some_and(|x|!matches!(x.as_str(),"mercator"|"sk42"|"gsk2011"|"utm_wgs84"|"etrs89"|"nad83"))||
        req.layer_count.is_some_and(|n|n==0||n>MAX_LAYERS){
        return Err(super::bad("invalid WMS extent, dimensions or projection"));
    }
    let bytes=super::sheets::invoke("wms_plan",&serde_json::to_value(&req).map_err(|e|super::fail(e.into()))?,None,Duration::from_secs(20)).await?;
    let mut result:Value=serde_json::from_slice(&bytes).map_err(|e|super::fail(e.into()))?;
    let count=req.layer_count.unwrap_or(1);
    if result["crs"]=="EPSG:3857" && req.width<=SMALL_MAX_DIM && req.height<=SMALL_MAX_DIM{
        let bbox:[f64;4]=serde_json::from_value(result["projected_bbox"].clone()).map_err(|e|super::fail(e.into()))?;
        let legacy=MapRequest{crs:3857,bbox,width:req.width,height:req.height,layers:vec!["layer".into();count],transparent:true,background:[255;3],shared:None};
        let p=plan(&legacy);
        result["source_zoom"]=json!(p.z);result["tile_count"]=json!(p.count());result["tile_range"]=json!([p.x0,p.y0,p.x1,p.y1]);
        result["scale_denominator"]=json!(super::scale_visibility::wms(bbox,req.width,req.height));
    }else{
        let p=checked_native_plan(result.clone())?;
        if p.count().saturating_mul(count)>MAX_LARGE_LAYER_TILES{
            return Err(super::bad("projected WMS plan exceeds conservative selected layer-tile budget"));
        }
    }
    Ok(Json(result))
}
pub async fn large_capabilities()->Json<Value>{
    let available=super::sheets::helper_available().await;
    let crs=if available{projection_names().await}else{vec!["EPSG:3857".into()]};
    Json(json!({"available":available,
        "max_dim":MAX_DIM,"max_pixels":100_000_000u64,"max_tiles":MAX_LARGE_TILES,
        "max_layer_tiles":MAX_LARGE_LAYER_TILES,"max_layers":MAX_LAYERS,"small_max_dim":SMALL_MAX_DIM,
        "small_max_layer_tiles":MAX_TILES,"max_seconds":MAX_LARGE_SECONDS,
        "crs":crs,"versions":["1.1.1","1.3.0"],"large_native_resolution":true,
        "format":"image/png","tile_workers":{"small":workers().small,"large":workers().large,"maximum":MAX_WMS_TILE_WORKERS}}))
}
/// Write one bounded row of a single pixel-interleaved GDAL source.
/// A strip is at most 32 tiles wide (8 MiB), even for a very wide sheet.
/// Whole-width strips need only one contiguous write, while wide mosaics
/// use checked row offsets. No intermediate PNG encoding or decoding.
fn write_native_strip(file:&mut std::fs::File, data:&[u8], full_width:u32, left:u32, top:u32, width:u32)->io::Result<()> {
    let line=width as usize*4;
    if width==0||left.checked_add(width).is_none_or(|right|right>full_width)||data.len()!=line*SIZE as usize {
        return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid native mosaic strip"));
    }
    let stride=u64::from(full_width)*4;
    file.seek(io::SeekFrom::Start(u64::from(top)*stride+u64::from(left)*4))?;
    if left==0&&width==full_width{return file.write_all(data);}
    for (row,bytes) in data.chunks_exact(line).enumerate(){
        if row>0{file.seek(io::SeekFrom::Current((stride-line as u64) as i64))?;}
        file.write_all(bytes)?;
    }
    Ok(())
}

// Copy full rows directly: avoid per-pixel GenericImage::put_pixel work
// when source and destination are known RGBA8 and the tile fits the strip.
fn copy_native_tile(strip:&mut [u8],strip_width:u32,x:u32,img:&RgbaImage)->ApiResult<()>{
    if img.dimensions()!=(SIZE,SIZE)||x.checked_add(SIZE).is_none_or(|right|right>strip_width)||
        strip.len()!=strip_width as usize*SIZE as usize*4 {
        return Err(super::bad("native composite has wrong dimensions"));
    }
    let stride=strip_width as usize*4;
    let offset=x as usize*4;
    let row_len=SIZE as usize*4;
    for (dst,src) in strip.chunks_exact_mut(stride).zip(img.as_raw().chunks_exact(row_len)){
        dst[offset..offset+row_len].copy_from_slice(src);
    }
    Ok(())
}

/// In-process large WMS single-map rendering core, also used by Atlas.
/// Internal native work remains bounded and preserves the exact saved
/// renderer/scale and existing label-placement semantics at tile boundaries.
/// The entire output is reprojected once by GDAL, from one raw mosaic.
async fn render_native_mosaic(s:&Shared,p:Plan,layers:&[(usize,f32)],shared:Option<&(Vec<String>,super::composite::SharedOptions)>,
    gpu:bool,scale:f64,dir:&Path,report:&(dyn Fn(usize)+Sync))->ApiResult<usize>{
    let native_count=p.count();
    if native_count==0||native_count>MAX_LARGE_TILES{return Err(super::bad("invalid native mosaic tile budget"));}
    let width=(p.x1-p.x0+1)*SIZE;
    let height=(p.y1-p.y0+1)*SIZE;
    let total=u64::from(width)*u64::from(height)*4;
    if total>MAX_NATIVE_MOSAIC_BYTES{return Err(super::bad("native mosaic exceeds temporary byte budget"));}
    let path=dir.join("mosaic.rgba");
    let mut file=tokio::task::spawn_blocking(move||{
        let file=std::fs::File::create(path)?;
        file.set_len(total)?;
        Ok::<_,io::Error>(file)
    }).await.map_err(|e|super::fail(e.into()))?.map_err(|e|super::fail(e.into()))?;
    let worker_count=wms_tile_workers(s,layers,p.z,scale,workers().large);
    let tile_stage=super::observability::Stage::start("large_wms_native_mosaic");
    let mut count=0usize;
    for y in p.y0..=p.y1 {
        let mut left=p.x0;
        while left<=p.x1 {
            let right=(left+MOSAIC_STRIP_TILES-1).min(p.x1);
            let strip_width=(right-left+1)*SIZE;
            let mut strip=vec![0u8;strip_width as usize*SIZE as usize*4];
            let mut rendered=stream::iter(left..=right)
                .map(|x|render_tile_at_scale(s,p,x,y,layers,shared,gpu,scale))
                .buffer_unordered(worker_count);
            while let Some(result)=rendered.next().await {
                let (x,_,img)=result?;
                copy_native_tile(&mut strip,strip_width,(x-left)*SIZE,&img)?;
                count+=1;
            }
            drop(rendered);
            let px=(left-p.x0)*SIZE;
            let py=(y-p.y0)*SIZE;
            // Each blocking write owns only this strip. Dropping the export
            // cancels all remaining spatial work rather than a detached job.
            file=tokio::task::spawn_blocking(move||{
                write_native_strip(&mut file,&strip,width,px,py,strip_width)?;
                Ok::<_,io::Error>(file)
            }).await.map_err(|e|super::fail(e.into()))?.map_err(|e|super::fail(e.into()))?;
            report(count);
            if count%100<MOSAIC_STRIP_TILES as usize||count==native_count {
                tracing::info!(target:"map_tile_render_gpu::wms",count,total=native_count,"single-map native source progress");
            }
            left=right+1;
        }
    }
    drop(file);
    if count!=native_count{return Err(super::bad("incomplete native mosaic"));}
    tile_stage.finish("ok");
    Ok(worker_count)
}

pub(super) async fn render_saved_mosaic(s:&Shared,z:u8,range:[u32;4],ids:&[String],opt:&super::composite::SharedOptions,
    gpu:bool,scale:f64,dir:&Path,report:&(dyn Fn(usize)+Sync))->ApiResult<()>{
    let [x0,y0,x1,y1]=range;
    let p=Plan{z,x0,x1,y0,y1};
    let layers=ids.iter().map(|id|{
        let idx=*s.ids.get(id).ok_or_else(||super::bad("unknown layer"))?;
        Ok((idx,s.layers[idx].cfg.opacity))
    }).collect::<ApiResult<Vec<_>>>()?;
    let shared=(ids.to_vec(),opt.clone());
    render_native_mosaic(s,p,&layers,Some(&shared),gpu,scale,dir,report).await?;
    Ok(())
}

async fn render_large(s:Shared,req:MapRequest,gpu:bool)->ApiResult<Response>{
    let p=if req.crs==3857{plan_large(&req)?}else{projected_tile_plan(&req).await?};
    let scale=super::scale_visibility::wms(req.bbox,req.width,req.height);
    let layers:Vec<(usize,f32)>=req.layers.iter().map(|id|{
        let idx=*s.ids.get(id).ok_or_else(||super::bad("unknown layer"))?;
        Ok((idx,s.layers[idx].cfg.opacity))
    }).collect::<ApiResult<_>>()?;
    let active=layers.iter().filter(|(idx,opacity)|{
        let cfg=&s.layers[*idx].cfg;
        *opacity>0. && p.z>=cfg.min_zoom && p.z<=cfg.max_zoom && cfg.scale_range().includes(scale)
    }).count().max(1);
    if p.count().saturating_mul(active)>MAX_LARGE_LAYER_TILES{
        return Err(super::bad("large WMS exceeds active layer-tile budget; reduce extent, dimensions or layers"));
    }
    if !super::sheets::helper_available().await{return Err(super::ApiError(StatusCode::SERVICE_UNAVAILABLE,"large WMS requires local Python GDAL/Pillow".into()));}
    let job=super::sheets::acquire_export_job()?;
    let project=s.export_permits.clone().try_acquire_owned().map_err(|_|super::ApiError(StatusCode::SERVICE_UNAVAILABLE,"another project export is active; retry".into()))?;
    let wms=s.wms_permits.clone().try_acquire_owned().map_err(|_|super::ApiError(StatusCode::SERVICE_UNAVAILABLE,"WMS renderer busy; retry".into()))?;
    let shared=req.shared.clone().map(|o|(req.layers.clone(),o));
    let temp=tempfile::tempdir().map_err(|e|super::fail(e.into()))?;
    let worker_count=render_native_mosaic(&s,p,&layers,shared.as_ref(),gpu,scale,temp.path(),&|_|{}).await?;
    // GDAL VRT is disk-backed; exact requested bounds and dimensions go into
    // a single native-resolution image, not a rescaled smaller WMS response.
    let wire=json!({"plan":{"source_zoom":p.z,"tile_range":[p.x0,p.y0,p.x1,p.y1],
        "crs":format!("EPSG:{}",req.crs),"projected_bbox":req.bbox,"map_rect":[0,0,req.width,req.height]},
        "tile_count":p.count(),"scale":scale,"transparent":req.transparent,"background":req.background});
    let png_stage=super::observability::Stage::start("large_wms_warp_png");
    super::sheets::invoke("wms",&wire,Some(temp.path()),Duration::from_secs(600)).await?;
    png_stage.finish("ok");
    let path=temp.path().join("map.png");
    let size=tokio::fs::metadata(&path).await.map_err(|e|super::fail(e.into()))?.len();
    if size==0 || size>MAX_LARGE_PNG_BYTES{return Err(super::bad("large WMS PNG exceeds output byte budget"));}
    let file=tokio::fs::File::open(&path).await.map_err(|e|super::fail(e.into()))?;
    let stream=stream::unfold(Some((file,temp,job,project,wms)),|state|async move{
        let (mut file,temp,job,project,wms)=state?;
        let mut buf=vec![0u8;256*1024];
        match file.read(&mut buf).await{
            Ok(0)=>None,
            Ok(n)=>{buf.truncate(n);Some((Ok::<Bytes,io::Error>(Bytes::from(buf)),Some((file,temp,job,project,wms))))},
            Err(e)=>Some((Err(e),None)),
        }
    });
    Response::builder().header(header::CONTENT_TYPE,"image/png")
        .header(header::CONTENT_LENGTH,size.to_string()).header(header::CACHE_CONTROL,"no-store")
        .header("x-map-wms-workers",worker_header(worker_count))
        .body(Body::from_stream(stream)).map_err(|e|super::fail(e.into()))
}

/// WMS pixel indices are zero-based, from the top left. The map request is
/// parsed once so CRS axes, BBOX and native source zoom match GetMap.
fn info_pixel(req:&MapRequest,q:&HashMap<String,String>,version:&str)->Result<([f64;2],[f64;2]),(&'static str,&'static str)>{
    let (a,b,other_a,other_b)=if version=="1.1.1"{("X","Y","I","J")}else{("I","J","X","Y")};
    let err=("InvalidPoint","pixel coordinates must use the requested WMS version and be inside the map");
    if q.contains_key(other_a)||q.contains_key(other_b){return Err(err);}
    let x=q.get(a).and_then(|v|v.parse::<u32>().ok()).filter(|v|*v<req.width).ok_or(err)?;
    let y=q.get(b).and_then(|v|v.parse::<u32>().ok()).filter(|v|*v<req.height).ok_or(err)?;
    let dx=(req.bbox[2]-req.bbox[0])/req.width as f64;let dy=(req.bbox[3]-req.bbox[1])/req.height as f64;
    Ok(([req.bbox[0]+(x as f64+0.5)*dx,req.bbox[3]-(y as f64+0.5)*dy],[dx,dy]))
}
async fn feature_info(s:Shared,req:MapRequest,q:&HashMap<String,String>,version:&str)->Response{
    let error=|code,msg:&str|exception(version,code,msg,StatusCode::BAD_REQUEST);
    let (point,resolution)=match info_pixel(&req,q,version){Ok(p)=>p,Err((code,msg))=>return error(code,msg)};
    let format=q.get("INFO_FORMAT").map(String::as_str).unwrap_or("");
    if !matches!(format,"application/json"|"application/geo+json"){return error("InvalidFormat","INFO_FORMAT must be application/json or application/geo+json");}
    let ids=q.get("QUERY_LAYERS").map(|v|v.split(',').map(str::trim).map(str::to_owned).collect::<Vec<_>>()).unwrap_or_default();
    if req.layers.iter().collect::<std::collections::BTreeSet<_>>().len()!=req.layers.len()||ids.is_empty()||ids.len()>MAX_LAYERS||ids.iter().any(|id|!req.layers.contains(id))||ids.iter().collect::<std::collections::BTreeSet<_>>().len()!=ids.len(){return error("LayerNotDefined","QUERY_LAYERS must be unique members of LAYERS");}
    if ids.iter().any(|id|!super::inspector::queryable(&s.layers[s.ids[id]])){return error("LayerNotQueryable","one or more requested layers cannot be inspected");}
    let limit=match q.get("FEATURE_COUNT").map(|v|v.parse::<usize>()).unwrap_or(Ok(1)){Ok(n)if (1..=50).contains(&n)=>n,_=>return error("InvalidParameterValue","FEATURE_COUNT must be 1..50")};
    let tolerance=match q.get("INFO_TOLERANCE").map(|v|v.parse::<f64>()).unwrap_or(Ok(4.)){Ok(n)if (0. ..=16.).contains(&n)=>n,_=>return error("InvalidParameterValue","INFO_TOLERANCE must be 0..16 pixels")};
    let scale=super::scale_visibility::wms(req.bbox,req.width,req.height);
    let prepared:ApiResult<(u8,[f64;2],[f64;2])>=async {
        if req.crs==3857{let p=if req.width>SMALL_MAX_DIM||req.height>SMALL_MAX_DIM{plan_large(&req)?}else{plan(&req)};Ok((p.z,point,resolution))}
        else{
            let raw=super::sheets::invoke("projected_info",&json!({"crs":format!("EPSG:{}",req.crs),"bbox":req.bbox,"width":req.width,"height":req.height,"point":point,"resolution":resolution}),None,Duration::from_secs(20)).await?;
            let v:Value=serde_json::from_slice(&raw).map_err(|e|super::fail(e.into()))?;let p=checked_native_plan(v["plan"].clone())?;
            let xy=serde_json::from_value(v["point"].clone()).map_err(|e|super::fail(e.into()))?;let res=serde_json::from_value(v["resolution"].clone()).map_err(|e|super::fail(e.into()))?;Ok((p.z,xy,res))
        }
    }.await;
    let (z,xy,res)=match prepared{Ok(v)=>v,Err(e)=>return exception(version,"NoApplicableCode",&e.1,e.0)};
    // Preserve map stack ordering; the frontmost requested layer wins first.
    let ordered=req.layers.iter().filter(|id|ids.contains(id)).cloned().collect::<Vec<_>>();
    match tokio::time::timeout(Duration::from_secs(30),super::inspector::hit(&s,&ordered,z,scale,xy,res,tolerance,limit,req.shared.is_some(),format)).await{
        Ok(Ok(response))=>response,Ok(Err(e))=>exception(version,"NoApplicableCode",&e.1,e.0),Err(_)=>exception(version,"NoApplicableCode","feature information timed out",StatusCode::GATEWAY_TIMEOUT)
    }
}
pub async fn wms(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    wms_at(s, q, "/wms").await
}
pub(super) async fn wms_at(
    s: Shared,
    q: HashMap<String, String>,
    path: &str,
) -> ApiResult<Response> {
    let mut normalized = HashMap::new();
    for (k, v) in q {
        if normalized.insert(k.to_ascii_uppercase(), v).is_some() {
            return Ok(exception(
                "1.3.0",
                "InvalidParameterValue",
                "duplicate request parameter",
                StatusCode::BAD_REQUEST,
            ));
        }
    }
    let q = normalized;
    let version = q.get("VERSION").map(String::as_str).unwrap_or("1.3.0");
    if q.get("SERVICE")
        .is_some_and(|s| !s.eq_ignore_ascii_case("WMS"))
    {
        return Ok(exception(
            version,
            "InvalidParameterValue",
            "SERVICE must be WMS",
            StatusCode::BAD_REQUEST,
        ));
    }
    let request = q
        .get("REQUEST")
        .map(String::as_str)
        .unwrap_or("GetCapabilities");
    if request.eq_ignore_ascii_case("GetCapabilities") {
        // Version negotiation: legacy 1.1 request returns 1.1.1, otherwise latest.
        let negotiated = if version.starts_with("1.1") {
            "1.1.1"
        } else {
            "1.3.0"
        };
        let large=super::sheets::helper_available().await;
        let supported=if large{projection_names().await}else{vec!["EPSG:3857".to_owned()]};
        return Ok(capabilities(&s, negotiated, path,large,&supported));
    }
    if !matches!(version, "1.1.1" | "1.3.0") {
        return Ok(exception(
            version,
            "InvalidParameterValue",
            "WMS version must be 1.1.1 or 1.3.0",
            StatusCode::BAD_REQUEST,
        ));
    }
    let info=request.eq_ignore_ascii_case("GetFeatureInfo");
    if !request.eq_ignore_ascii_case("GetMap") && !info {
        return Ok(exception(
            version,
            "OperationNotSupported",
            "only GetCapabilities, GetMap and GetFeatureInfo are supported",
            StatusCode::BAD_REQUEST,
        ));
    }
    let req = match parse_map(&q, version) {
        Ok(r) => r,
        Err((code, msg)) => return Ok(exception(version, code, msg, StatusCode::BAD_REQUEST)),
    };
    if req.layers.iter().any(|id| !s.ids.contains_key(id)) {
        return Ok(exception(
            version,
            "LayerNotDefined",
            "one or more layers are unknown",
            StatusCode::BAD_REQUEST,
        ));
    }
    if info{return Ok(feature_info(s,req,&q,version).await);}
    let gpu = match s.use_gpu(q.get("RENDERER").map(|s| s.as_str())) {
        Ok(g) => g,
        Err(e) => return Ok(exception(version, "NoApplicableCode", &e.1, e.0)),
    };
    let large=req.crs!=3857 || req.width>SMALL_MAX_DIM || req.height>SMALL_MAX_DIM;
    let limit=Duration::from_secs(if large {MAX_LARGE_SECONDS} else {60});
    let result=if large {tokio::time::timeout(limit,render_large(s,req,gpu)).await} else {tokio::time::timeout(limit,render(s,req,gpu)).await};
    match result {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(e)) => Ok(render_exception(version,e)),
        Err(_) => Ok(exception(
            version,
            "NoApplicableCode",
            "map rendering exceeded time limit",
            StatusCode::GATEWAY_TIMEOUT,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn q() -> HashMap<String, String> {
        [
            (
                "BBOX",
                format!("{},{},{},{}", -ORIGIN, -ORIGIN, ORIGIN, ORIGIN),
            ),
            ("CRS", "EPSG:3857".into()),
            ("FORMAT", "image/png".into()),
            ("LAYERS", "world".into()),
            ("WIDTH", "256".into()),
            ("HEIGHT", "256".into()),
            ("TRANSPARENT", "TRUE".into()),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v))
        .collect()
    }
    #[test]
    fn only_known_wms_admission_failure_is_busy() {
        use super::super::{ApiError,ApiErrorData};
        let marked=|e|render_exception("1.1.1",e).extensions().get::<WmsAdmissionBusy>().is_some();
        assert!(marked(ApiError(StatusCode::SERVICE_UNAVAILABLE,"WMS renderer busy; retry".into())));
        assert!(marked(ApiErrorData::typed(StatusCode::SERVICE_UNAVAILABLE,"queue pressure","render_queue_full",true)));
        assert!(!marked(ApiErrorData::typed(StatusCode::SERVICE_UNAVAILABLE,"WMS renderer busy; retry","raster_unavailable",true)));
        assert!(!marked(ApiErrorData::typed(StatusCode::SERVICE_UNAVAILABLE,"source unavailable","connection_unavailable",true)));
        assert!(!marked(ApiError(StatusCode::SERVICE_UNAVAILABLE,"another service unavailable".into())));
        assert!(!marked(ApiError(StatusCode::GATEWAY_TIMEOUT,"WMS renderer busy; retry".into())));
    }
    #[test]
    fn bounded_worker_configuration() {
        assert_eq!(resolve_workers("auto",0).unwrap(),WorkerCounts{small:1,large:1});
        assert_eq!(resolve_workers(" AUTO ",3).unwrap(),WorkerCounts{small:3,large:2});
        assert_eq!(resolve_workers("auto",64).unwrap(),WorkerCounts{small:4,large:2});
        for n in 1..=4 {
            assert_eq!(resolve_workers(&n.to_string(),1).unwrap(),WorkerCounts{small:n,large:n});
        }
        for invalid in ["","0","5","-1","1.5","9999999999999999999999","automatic"] {
            assert!(resolve_workers(invalid,4).is_err());
        }
    }
    #[test]
    fn parsing_and_budget() {
        let mut q = q();
        let req = parse_map(&q, "1.3.0").unwrap();
        let p = plan(&req);
        assert_eq!(p.count(), 1);
        assert_eq!(p.z, 0);
        q.insert("WIDTH".into(), "10001".into());
        assert!(parse_map(&q, "1.3.0").is_err());
        q.insert("WIDTH".into(), "2049".into());
        assert!(parse_map(&q, "1.3.0").is_ok());
        q.insert("WIDTH".into(), "2048".into());
        q.insert("HEIGHT".into(), "1".into());
        q.insert("LAYERS".into(), "a,b,c,d,e,f,g,h".into());
        let req = parse_map(&q, "1.3.0").unwrap();
        assert!(plan(&req).count() * req.layers.len() <= MAX_TILES);
        q.insert(
            "LAYERS".into(),
            (0..32)
                .map(|i| format!("l{i}"))
                .collect::<Vec<_>>()
                .join(","),
        );
        let req = parse_map(&q, "1.3.0").unwrap();
        assert!(plan(&req).count() * req.layers.len() <= MAX_TILES);
        q.insert(
            "LAYERS".into(),
            (0..33)
                .map(|i| format!("l{i}"))
                .collect::<Vec<_>>()
                .join(","),
        );
        assert!(parse_map(&q, "1.3.0").is_err());
        q.insert("BBOX".into(), "0,0,NaN,1".into());
        assert!(parse_map(&q, "1.3.0").is_err());
    }
    #[test]
    fn native_mosaic_strips_are_byte_exact_and_bounded() {
        use std::io::Read;
        let width=SIZE*3;
        let mut f=tempfile::tempfile().unwrap();
        f.set_len(u64::from(width)*u64::from(SIZE)*4).unwrap();
        let left=vec![17u8;(SIZE*4*SIZE) as usize];
        let right=vec![209u8;(2*SIZE*4*SIZE) as usize];
        // Non-contiguous partial strips deliberately arrive out of order.
        write_native_strip(&mut f,&right,width,SIZE,0,SIZE*2).unwrap();
        write_native_strip(&mut f,&left,width,0,0,SIZE).unwrap();
        assert!(write_native_strip(&mut f,&left,width,width,0,SIZE).is_err());
        assert!(write_native_strip(&mut f,&left[..8],width,0,0,SIZE).is_err());
        f.seek(io::SeekFrom::Start(0)).unwrap();
        let mut actual=Vec::new();f.read_to_end(&mut actual).unwrap();
        for row in actual.chunks_exact((width*4) as usize){
            assert!(row[..(SIZE*4) as usize].iter().all(|v|*v==17));
            assert!(row[(SIZE*4) as usize..].iter().all(|v|*v==209));
        }
    }
    #[test]
    fn native_tile_copy_preserves_every_rgba_byte(){
        let tile=RgbaImage::from_fn(SIZE,SIZE,|x,y|Rgba([x as u8,y as u8,(x^y) as u8,(x+y) as u8]));
        let mut strip=vec![0u8;(SIZE*2*SIZE*4) as usize];
        assert!(copy_native_tile(&mut strip,SIZE*2,SIZE,&tile).is_ok(), "valid native RGBA tile must copy");
        for (row,actual) in tile.as_raw().chunks_exact((SIZE*4) as usize).zip(strip.chunks_exact((SIZE*8) as usize)){
            assert!(actual[..(SIZE*4) as usize].iter().all(|v|*v==0));
            assert_eq!(row,&actual[(SIZE*4) as usize..]);
        }
        assert!(copy_native_tile(&mut strip,SIZE*2,SIZE+1,&tile).is_err());
    }
    #[test]
    fn aligned_xyz_bounds_do_not_request_a_finer_zoom() {
        let z = 14;
        let x = 9903;
        let y = 5122;
        let span = 2. * ORIGIN / (1u32 << z) as f64;
        let req = MapRequest {
            crs:3857,
            bbox: [
                -ORIGIN + x as f64 * span,
                ORIGIN - (y + 2) as f64 * span,
                -ORIGIN + (x + 2) as f64 * span,
                ORIGIN - y as f64 * span,
            ],
            width: 512,
            height: 512,
            layers: vec!["world".into()],
            transparent: true,
            background: [255; 3],
            shared: None,
        };
        let p = plan(&req);
        assert_eq!(
            (p.z, p.x0, p.x1, p.y0, p.y1, p.count()),
            (z, x, x + 1, y, y + 1, 4)
        );
    }
    #[test]
    fn projected_axis_conventions(){
        let mut a=q();a.insert("CRS".into(),"EPSG:20907".into());a.insert("BBOX".into(),"6000000,7410000,6001000,7411000".into());
        let v=parse_map(&a,"1.3.0").unwrap();assert_eq!(v.crs,20907);assert_eq!(v.bbox,[7410000.,6000000.,7411000.,6001000.]);
        a.insert("SRS".into(),"EPSG:28407".into());a.insert("BBOX".into(),"7410000,6000000,7411000,6001000".into());
        assert_eq!(parse_map(&a,"1.1.1").unwrap().bbox,v.bbox);
        a.insert("CRS".into(),"EPSG:32637".into());assert_eq!(parse_map(&a,"1.3.0").unwrap().bbox,v.bbox);
        a.insert("CRS".into(),"EPSG:4326".into());assert!(parse_map(&a,"1.3.0").is_err());
    }
    #[test]
    fn large_native_resolution_and_budget() {
        let z=19u8;let span=2.*ORIGIN/(1u32<<z) as f64;
        let x=317000u32;let y=167000u32;
        let mut req=MapRequest{crs:3857,bbox:[-ORIGIN+x as f64*span,ORIGIN-(y+40) as f64*span,-ORIGIN+(x+40) as f64*span,ORIGIN-y as f64*span],width:10240,height:10240,layers:vec!["world".into()],transparent:true,background:[255;3],shared:None};
        // 10000 output pixels fit the slightly wider exact native coverage;
        // planner never silently selects lower than z19.
        req.width=10000;req.height=10000;
        let p=plan_large(&req).ok().unwrap();assert_eq!(p.z,z);assert_eq!(p.count(),42*42);
        req.width=10000;req.height=10000;req.bbox=[0.,0.,1e-8,1e-8];
        assert!(plan_large(&req).is_err());
        req.bbox=[-ORIGIN,-ORIGIN,ORIGIN,ORIGIN];req.height=1;
        assert!(plan_large(&req).is_ok());
    }
    fn old_wms_sample(img: &RgbaImage, x: f64, y: f64) -> Rgba<u8> {
        let x = x.clamp(0., (img.width() - 1) as f64);
        let y = y.clamp(0., (img.height() - 1) as f64);
        let ix = x.floor() as u32;
        let iy = y.floor() as u32;
        let jx = (ix + 1).min(img.width() - 1);
        let jy = (iy + 1).min(img.height() - 1);
        let dx = (x - ix as f64) as f32;
        let dy = (y - iy as f64) as f32;
        let mut p = [0f32; 4];
        for (px, w) in [
            (img.get_pixel(ix, iy), (1. - dx) * (1. - dy)),
            (img.get_pixel(jx, iy), dx * (1. - dy)),
            (img.get_pixel(ix, jy), (1. - dx) * dy),
            (img.get_pixel(jx, jy), dx * dy),
        ] {
            let a = px[3] as f32 / 255.;
            for c in 0..3 {
                p[c] += px[c] as f32 * a * w
            }
            p[3] += a * w;
        }
        let alpha = (p[3] * 255.).round() as u8;
        if alpha == 0 {
            return Rgba([0; 4]);
        }
        Rgba([
            (p[0] / p[3]).round() as u8,
            (p[1] / p[3]).round() as u8,
            (p[2] / p[3]).round() as u8,
            alpha,
        ])
    }

    fn old_wms_map_image(mosaic: &RgbaImage, req: &MapRequest, p: Plan) -> Result<Vec<u8>, image::ImageError> {
        let mut dest = RgbaImage::new(req.width, req.height);
        let [left, _, _, top] = p.bounds();
        let meters_per_pixel = p.span() / SIZE as f64;
        let [minx, miny, maxx, maxy] = req.bbox;
        for (x, y, out) in dest.enumerate_pixels_mut() {
            let merc_x = minx + (x as f64 + 0.5) * (maxx - minx) / req.width as f64;
            let merc_y = maxy - (y as f64 + 0.5) * (maxy - miny) / req.height as f64;
            let rgba = old_wms_sample(
                mosaic,
                (merc_x - left) / meters_per_pixel - 0.5,
                (top - merc_y) / meters_per_pixel - 0.5,
            );
            if req.transparent {
                *out = rgba
            } else {
                *out = Rgba([req.background[0], req.background[1], req.background[2], 255]);
                composite(out, rgba, 1.)
            }
        }
        let mut data = Vec::new();
        PngEncoder::new(&mut data).write_image(
            dest.as_raw(),
            req.width,
            req.height,
            ColorType::Rgba8.into(),
        )?;
        Ok(data)
    }

    #[test]
    fn precomputed_axes_keep_wms_sampling_and_png_bytes_exact() {
        let p=Plan{z:14,x0:9903,x1:9904,y0:5122,y1:5123};
        let [left,bottom,right,top]=p.bounds();
        let span=p.span();
        let img=RgbaImage::from_fn(512,512,|x,y|{
            let alpha=if (x+y)%5==0{0}else if (x+y)%3==0{255}else{((x*43+y*19)&255)as u8};
            Rgba([((x*31+y*11)&255)as u8,((x*13+y*7)&255)as u8,((x*29+y*47)&255)as u8,alpha])
        });
        for (bbox,width,height) in [
            (p.bounds(),512,512),
            ([left+span*0.23,bottom+span*0.09,right-span*0.14,top-span*0.28],137,205),
            ([left-span*0.1,bottom-span*0.1,right+span*0.1,top+span*0.1],97,51),
            ([left,bottom,right,top],1,1),
        ] {
            for transparent in [true,false]{
                let req=MapRequest{crs:3857,bbox,width,height,layers:vec!["fixture".into()],transparent,background:[245,233,220],shared:None};
                let expected=old_wms_map_image(&img,&req,p).unwrap();
                let actual=map_image(img.clone(),req,p).unwrap();
                assert_eq!(actual,expected,"WMS PNG changed for {width}x{height}, transparent={transparent}");
            }
        }
        // Every possible u8 channel/alpha pair, including hidden RGB in
        // transparent pixels, exact corners and near-corner f64 fractions.
        let all=RgbaImage::from_fn(256,256,|x,y|Rgba([x as u8,255-x as u8,(x^0xa5)as u8,y as u8]));
        for y in 0..256{for x in 0..256{
            for (dx,dy) in [(0.,0.),(0.999999999,0.25),(0.125,0.999999999)]{
                let (xx,yy)=(x as f64+dx,y as f64+dy);
                assert_eq!(sample(&all,xx,yy),old_wms_sample(&all,xx,yy));
            }
        }}
        for (x,y) in [(-0.1,900.),(512.,-1.),(400.3,1e-10),(f64::NAN,0.),(511.99999999,0.5)]{
            assert_eq!(sample(&img,x,y),old_wms_sample(&img,x,y));
        }
    }

    #[test]
    fn alpha_and_crop() {
        let tiny = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([255, 0, 0, 255])
            }
        });
        assert_eq!(sample(&tiny, 1e-10, 0.), Rgba([0; 4]));
        let mut bg = Rgba([0, 0, 0, 0]);
        composite(&mut bg, Rgba([255, 0, 0, 128]), 1.);
        assert_eq!(bg, Rgba([255, 0, 0, 128]));
        composite(&mut bg, Rgba([0, 0, 255, 255]), 0.5);
        assert_eq!(bg[3], 192);
        assert!((bg[0] as i16 - 85).abs() < 2);
        assert!((bg[2] as i16 - 170).abs() < 2);
        let img = RgbaImage::from_fn(SIZE, SIZE, |x, y| Rgba([x as u8, y as u8, 0, 255]));
        let req = MapRequest {
            crs:3857,
            bbox: [0., 0., ORIGIN, ORIGIN],
            width: 2,
            height: 2,
            layers: vec!["a".into()],
            transparent: true,
            background: [255; 3],
            shared: None,
        };
        let data = map_image(
            img,
            req,
            Plan {
                z: 0,
                x0: 0,
                x1: 0,
                y0: 0,
                y1: 0,
            },
        )
        .unwrap();
        let img = image::load_from_memory(&data).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (2, 2));
        assert_eq!(*img.get_pixel(0, 0), Rgba([160, 32, 0, 255]));
        assert_eq!(*img.get_pixel(1, 1), Rgba([224, 96, 0, 255]));
    }
}

#[cfg(test)]
#[test]
fn paged_wms_fanout_preserves_ordinary_worker_counts(){
 for n in 1..=4{assert_eq!(bounded_tile_workers(n,false),n);assert_eq!(bounded_tile_workers(n,true),1);}
}
