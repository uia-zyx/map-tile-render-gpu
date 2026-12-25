//! WMS 1.1.1 / 1.3.0 PNG map service on top of the same XYZ source renderer.
//! CRS is EPSG:3857 only. Arbitrary BBOX is mapped to a bounded tile mosaic
//! using pixel-centre coordinates, then sampled with premultiplied alpha.
use super::{ApiResult, Shared};
use axum::{
    extract::{Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder, Rgba, RgbaImage};
use map_tile_render_gpu::{
    blend::BlendMode,
    tile::{Tile, MAX_ZOOM, ORIGIN, SIZE},
};
use std::{collections::HashMap, time::Duration};

const MAX_DIM: u32 = 2048;
const MAX_TILES: usize = 128;
const MAX_LAYERS: usize = 32;
const WMS_TILE_WORKERS: usize = 4;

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
fn exception(version: &str, code: &str, text: &str, status: StatusCode) -> Response {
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
fn capabilities(s: &Shared, v: &str, path: &str) -> Response {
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
        list.push_str(&format!(r#"<Layer queryable="0"><Name>{}</Name><Title>{}</Title><Style><Name>default</Name><Title>Configured style</Title></Style></Layer>"#,xml(&l.cfg.id),xml(&l.cfg.title)));
    }
    let path = xml(path);
    let endpoint = format!(
        r#"<DCPType><HTTP><Get><OnlineResource xlink:type="simple" xlink:href="{path}?"/></Get></HTTP></DCPType>"#
    );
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
<Service><Name>{name}</Name><Title>Map Tile Render GPU</Title><OnlineResource xlink:type="simple" xlink:href="{path}?"/><Fees>none</Fees><AccessConstraints>none</AccessConstraints></Service>
<Capability><Request><GetCapabilities><Format>{format}</Format>{endpoint}</GetCapabilities><GetMap><Format>image/png</Format>{endpoint}</GetMap></Request><Exception><Format>{exception_format}</Format></Exception>
<Layer queryable="0"><Title>Configured layers</Title><{crs}>EPSG:3857</{crs}>{geographic}{bounds}{attribution}{list}</Layer></Capability></{root}>"#
        ),
        StatusCode::OK,
    )
}

#[derive(Debug)]
struct MapRequest {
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
fn parse_map(
    q: &HashMap<String, String>,
    version: &str,
) -> Result<MapRequest, (&'static str, &'static str)> {
    let err = |s| ("InvalidParameterValue", s);
    let crs = q
        .get(if version == "1.1.1" { "SRS" } else { "CRS" })
        .map(String::as_str);
    if crs != Some("EPSG:3857") {
        return Err((
            if version == "1.1.1" {
                "InvalidSRS"
            } else {
                "InvalidCRS"
            },
            "only EPSG:3857 is supported",
        ));
    }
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
    let [a, b, c, d] = bbox;
    if !bbox
        .iter()
        .all(|v| v.is_finite() && v.abs() <= ORIGIN + 0.001)
        || a >= c
        || b >= d
    {
        return Err(err("BBOX must be ordered and inside Web Mercator"));
    }
    let bbox = bbox.map(|v| v.clamp(-ORIGIN, ORIGIN));
    if bbox[0] >= bbox[2] || bbox[1] >= bbox[3] {
        return Err(err("BBOX has zero area"));
    }
    let dim = |key: &str| {
        q.get(key)
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v > 0 && *v <= MAX_DIM)
            .ok_or(err("WIDTH and HEIGHT must be 1..2048"))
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
fn sample(img: &RgbaImage, x: f64, y: f64) -> Rgba<u8> {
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
fn map_image(mosaic: RgbaImage, req: MapRequest, p: Plan) -> Result<Vec<u8>, image::ImageError> {
    let mut dest = RgbaImage::new(req.width, req.height);
    let [left, _, _, top] = p.bounds();
    let meters_per_pixel = p.span() / SIZE as f64;
    let [minx, miny, maxx, maxy] = req.bbox;
    for (x, y, out) in dest.enumerate_pixels_mut() {
        let merc_x = minx + (x as f64 + 0.5) * (maxx - minx) / req.width as f64;
        let merc_y = maxy - (y as f64 + 0.5) * (maxy - miny) / req.height as f64;
        let rgba = sample(
            &mosaic,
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
async fn render(s: Shared, req: MapRequest, gpu: bool) -> ApiResult<Response> {
    let permit = s.wms_permits.clone().try_acquire_owned().map_err(|_| {
        super::ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "WMS renderer busy; retry".into(),
        )
    })?;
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
    let mut positions = (p.y0..=p.y1).flat_map(|y| (p.x0..=p.x1).map(move |x| (x, y)));
    let mut jobs = tokio::task::JoinSet::new();
    loop {
        while jobs.len() < WMS_TILE_WORKERS {
            let Some((x, y)) = positions.next() else {
                break;
            };
            let s = s.clone();
            let layers = layers.clone();
            let shared = shared.clone();
            jobs.spawn(async move {
                let tile = Tile::new(p.z, x, y).map_err(super::bad)?;
                if let Some(shared) = shared {
                    let out = super::composite::shared_tile_at_scale(
                        &s, tile, &shared.0, &shared.1, gpu, scale,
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
                            && c.style.road_attributes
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
                            &s, tile, &ids, &opts, gpu, scale,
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
            });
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
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        map_image(mosaic, req, p)
    })
    .await
    .map_err(|e| super::fail(e.into()))?
    .map_err(|e| super::fail(e.into()))?;
    Ok(super::image_response(bytes))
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
        return Ok(capabilities(&s, negotiated, path));
    }
    if !matches!(version, "1.1.1" | "1.3.0") {
        return Ok(exception(
            version,
            "InvalidParameterValue",
            "WMS version must be 1.1.1 or 1.3.0",
            StatusCode::BAD_REQUEST,
        ));
    }
    if !request.eq_ignore_ascii_case("GetMap") {
        return Ok(exception(
            version,
            "OperationNotSupported",
            "only GetCapabilities and GetMap are supported",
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
    let gpu = match s.use_gpu(q.get("RENDERER").map(|s| s.as_str())) {
        Ok(g) => g,
        Err(e) => return Ok(exception(version, "NoApplicableCode", &e.1, e.0)),
    };
    match tokio::time::timeout(Duration::from_secs(60), render(s, req, gpu)).await {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(e)) => Ok(exception(version, "NoApplicableCode", &e.1, e.0)),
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
    fn parsing_and_budget() {
        let mut q = q();
        let req = parse_map(&q, "1.3.0").unwrap();
        let p = plan(&req);
        assert_eq!(p.count(), 1);
        assert_eq!(p.z, 0);
        q.insert("WIDTH".into(), "2049".into());
        assert!(parse_map(&q, "1.3.0").is_err());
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
    fn aligned_xyz_bounds_do_not_request_a_finer_zoom() {
        let z = 14;
        let x = 9903;
        let y = 5122;
        let span = 2. * ORIGIN / (1u32 << z) as f64;
        let req = MapRequest {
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
