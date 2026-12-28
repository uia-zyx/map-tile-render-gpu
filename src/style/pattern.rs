//! Bounded immutable fill symbols. SVG is accepted only as a static, local
//! vector subset; clients and tiles see normalized PNG, never uploaded XML.
use crate::{
    gpu::unpremultiply,
    tile::{Tile, SIZE},
};
use anyhow::{bail, ensure, Context, Result};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path as AxPath, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use image::{
    codecs::png::PngEncoder, ColorType, ImageEncoder, ImageFormat, ImageReader, RgbaImage,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;

pub const MAX_UPLOAD: usize = 512 * 1024;
const MAX_EDGE: u32 = 256;
const MAX_ASSETS: usize = 128;
// Immutable repository SVG generations are separate from operator uploads.
// Keep all legacy uploads/content IDs intact across a library refresh.
const TRUSTED_DIR: &str = ".trusted-builtins";
const MAX_TRUSTED_ASSETS: usize = 128;
const MAX_NORMALIZED: usize = 512 * 1024;
const MAX_SVG: usize = 64 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PatternStyle {
    pub asset_id: String,
    /// Longer image edge, in pixels, preserving its aspect ratio.
    pub size: f64,
    /// Additional gap in each repeat axis, in pixels.
    pub gap: f64,
    /// Clockwise screen angle.
    pub angle: f64,
    pub opacity: f32,
}
impl PatternStyle {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_id(&self.asset_id)
                && self.size.is_finite()
                && (2.0..=128.).contains(&self.size)
                && self.gap.is_finite()
                && (0.0..=128.).contains(&self.gap)
                && self.angle.is_finite()
                && (0.0..=360.).contains(&self.angle)
                && self.opacity.is_finite()
                && (0.0..=1.).contains(&self.opacity),
            "invalid pattern asset, size, gap, angle or opacity"
        );
        Ok(())
    }
}
fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn asset_id(png: &[u8]) -> String {
    Sha256::digest(png)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
#[derive(Debug)]
pub struct Asset {
    pub pixels: RgbaImage,
    png: Vec<u8>,
}
#[derive(Clone, Serialize)]
struct Metadata {
    asset_id: String,
    width: u32,
    height: u32,
}
impl Asset {
    fn metadata(&self) -> Metadata {
        Metadata {
            asset_id: asset_id(&self.png),
            width: self.pixels.width(),
            height: self.pixels.height(),
        }
    }
}
// A separate store root must be selected by each authorized project App. No
// user-supplied path, namespace or shared cross-project cache is accepted here.
#[derive(Clone)]
pub struct PatternStore(Option<Arc<Store>>);
struct Store {
    root: PathBuf,
    cache: Mutex<HashMap<String, Arc<Asset>>>,
    imports: Arc<Semaphore>,
}
impl PatternStore {
    pub fn disabled() -> Self {
        Self(None)
    }
    /// A trusted server-side built-in SVG uses exactly the same normalization
    /// as an explicitly uploaded symbol, with no external references.
    pub fn import_trusted_svg(&self, bytes: &[u8]) -> Result<String> {
        Ok(self.add_to("image/svg+xml", bytes, true)?.asset_id)
    }
    /// Content ID of a repository-controlled SVG after the same server normalization.
    pub fn trusted_svg_id(bytes: &[u8]) -> Result<String> {
        let pixels = decode_svg(bytes)?;
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(
            pixels.as_raw(),
            pixels.width(),
            pixels.height(),
            ColorType::Rgba8.into(),
        )?;
        Ok(asset_id(&png))
    }
    pub fn from_env() -> Result<Self> {
        match std::env::var_os("MAP_PATTERNS_DIR") {
            Some(path) if !path.is_empty() => Self::at(Path::new(&path)),
            _ => Ok(Self(None)),
        }
    }
    pub fn at(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        ensure!(
            !fs::symlink_metadata(root)?.file_type().is_symlink(),
            "pattern root may not be a symlink"
        );
        let root = root.canonicalize()?;
        ensure!(root.is_dir(), "pattern root must be a directory");
        Ok(Self(Some(Arc::new(Store {
            root,
            cache: Mutex::new(HashMap::new()),
            imports: Arc::new(Semaphore::new(1)),
        }))))
    }
    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }
    // Never follow a symlink for the server-owned child namespace.
    fn trusted_root(s: &Store, create: bool) -> Result<Option<PathBuf>> {
        let path = s.root.join(TRUSTED_DIR);
        if create {
            match fs::create_dir(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
        }
        match fs::symlink_metadata(&path) {
            Ok(m) => {
                ensure!(
                    m.is_dir() && !m.file_type().is_symlink(),
                    "invalid trusted pattern root"
                );
                Ok(Some(path))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !create => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    pub fn has_trusted_library(&self) -> Result<bool> {
        let s = self.0.as_ref().context("pattern store disabled")?;
        Ok(Self::trusted_root(s, false)?.is_some())
    }
    pub fn get(&self, id: &str) -> Result<Arc<Asset>> {
        ensure!(valid_id(id), "invalid pattern id");
        let s = self.0.as_ref().context("pattern store disabled")?;
        let mut cache = s
            .cache
            .lock()
            .map_err(|_| anyhow::anyhow!("pattern cache poisoned"))?;
        if let Some(a) = cache.get(id) {
            return Ok(a.clone());
        }
        let file = format!("{id}.png");
        let primary = s.root.join(&file);
        let (path, meta) = match fs::symlink_metadata(&primary) {
            Ok(meta) => (primary, meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let root = Self::trusted_root(s, false)?.context("pattern unavailable")?;
                let path = root.join(&file);
                let meta = fs::symlink_metadata(&path)?;
                (path, meta)
            }
            Err(e) => return Err(e.into()),
        };
        ensure!(
            meta.is_file() && meta.len() <= MAX_NORMALIZED as u64,
            "invalid pattern file"
        );
        let mut data = Vec::new();
        fs::File::open(&path)?
            .take((MAX_NORMALIZED + 1) as u64)
            .read_to_end(&mut data)?;
        ensure!(
            data.len() <= MAX_NORMALIZED && asset_id(&data) == id,
            "pattern content changed"
        );
        let pixels = decode_raster(&data, ImageFormat::Png)?;
        let a = Arc::new(Asset { pixels, png: data });
        if cache.len() >= MAX_ASSETS {
            cache.clear();
        }
        cache.insert(id.into(), a.clone());
        Ok(a)
    }
    fn add(&self, content_type: &str, data: &[u8]) -> Result<Metadata> {
        self.add_to(content_type, data, false)
    }
    fn add_to(&self, content_type: &str, data: &[u8], trusted: bool) -> Result<Metadata> {
        let s = self.0.as_ref().context("pattern store disabled")?;
        let root = if trusted {
            Self::trusted_root(s, true)?.context("trusted pattern root unavailable")?
        } else {
            s.root.clone()
        };
        ensure!(
            !data.is_empty() && data.len() <= MAX_UPLOAD,
            "invalid attachment size"
        );
        let pixels = match content_type {
            "image/png" => decode_raster(data, ImageFormat::Png)?,
            "image/jpeg" => decode_raster(data, ImageFormat::Jpeg)?,
            "image/svg+xml" => decode_svg(data)?,
            _ => bail!("only SVG, PNG and JPEG are accepted"),
        };
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(
            pixels.as_raw(),
            pixels.width(),
            pixels.height(),
            ColorType::Rgba8.into(),
        )?;
        ensure!(png.len() <= MAX_NORMALIZED, "normalized symbol too large");
        let a = Arc::new(Asset { pixels, png });
        let meta = a.metadata();
        let path = root.join(format!("{}.png", meta.asset_id));
        let mut cache = s
            .cache
            .lock()
            .map_err(|_| anyhow::anyhow!("pattern cache poisoned"))?;
        match fs::symlink_metadata(&path) {
            Ok(m) => {
                ensure!(
                    m.is_file() && m.len() <= MAX_NORMALIZED as u64,
                    "invalid pattern file"
                );
                let mut existing = Vec::new();
                fs::File::open(&path)?
                    .take((MAX_NORMALIZED + 1) as u64)
                    .read_to_end(&mut existing)?;
                ensure!(existing == a.png, "pattern file collision");
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Count all entries, including errors and unrelated names.
                // Exclude only the one real server-owned child directory from
                // the upload quota. Trusted assets keep their own finite quota.
                let cap = if trusted {
                    MAX_TRUSTED_ASSETS
                } else {
                    MAX_ASSETS
                };
                let count = fs::read_dir(&root)?
                    .filter(|entry| {
                        trusted
                            || !entry.as_ref().ok().is_some_and(|e| {
                                e.file_name() == TRUSTED_DIR
                                    && e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink())
                            })
                    })
                    .take(cap)
                    .count();
                ensure!(count < cap, "pattern asset limit reached");
                let mut tmp = tempfile::NamedTempFile::new_in(&root)?;
                tmp.write_all(&a.png)?;
                tmp.as_file().sync_all()?;
                tmp.persist_noclobber(path).map_err(|e| e.error)?;
            }
            Err(e) => return Err(e.into()),
        }
        if cache.len() >= MAX_ASSETS {
            cache.clear();
        }
        cache.insert(meta.asset_id.clone(), a);
        Ok(meta)
    }
}
fn decode_raster(data: &[u8], format: ImageFormat) -> Result<RgbaImage> {
    let mut r = ImageReader::with_format(Cursor::new(data), format);
    // Strict dimension caps before pixel allocation. Format explicitly chosen;
    // no broad auto-detection or unexpected image drivers.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(4 * 1024 * 1024);
    r.limits(limits.clone());
    // JPEG implementations may not honor allocation limits. Probe dimensions
    // before decode; the strict max edge also bounds decompression work.
    let mut probe = ImageReader::with_format(Cursor::new(data), format);
    probe.limits(limits);
    let (w, h) = probe.into_dimensions()?;
    ensure!(
        w > 0 && h > 0 && w <= MAX_EDGE && h <= MAX_EDGE,
        "symbol must be 1..256 px on each edge"
    );
    let a = r.decode()?.into_rgba8();
    ensure!(
        a.width() == w && a.height() == h,
        "invalid image dimensions"
    );
    Ok(a)
}
/// Render only the existing strict, static SVG subset for a review preview.
/// This does not register/write an asset and does not widen the SVG parser.
pub fn render_svg_preview(data:&[u8])->Result<RgbaImage>{decode_svg(data)}
pub(crate) fn decode_svg(data: &[u8]) -> Result<RgbaImage> {
    ensure!(data.len() <= MAX_SVG, "SVG too large");
    let xml = std::str::from_utf8(data)?;
    // No entity expansion, DOCTYPE, CDATA, processing instructions, XInclude,
    // foreign content, href, CSS, filters, fonts, embedded raster or networks.
    ensure!(
        !xml.contains('&') && !xml.contains("<!") && !xml.contains("<?"),
        "SVG entities/declarations are not supported"
    );
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    ensure!(
        root.tag_name().name() == "svg"
            && root.tag_name().namespace() == Some("http://www.w3.org/2000/svg"),
        "SVG root namespace required"
    );
    let mut elements = 0;
    for node in root.descendants() {
        if node.is_text() {
            ensure!(
                node.text().unwrap_or("").trim().is_empty(),
                "SVG text unsupported"
            );
            continue;
        }
        ensure!(node.is_element(), "unsupported SVG node");
        elements += 1;
        ensure!(
            elements <= 128 && node.ancestors().count() <= 10,
            "SVG complexity limit"
        );
        let tag = node.tag_name().name();
        ensure!(
            node.tag_name().namespace() == Some("http://www.w3.org/2000/svg")
                && matches!(
                    tag,
                    "svg"
                        | "g"
                        | "rect"
                        | "circle"
                        | "ellipse"
                        | "line"
                        | "polygon"
                        | "polyline"
                        | "path"
                )
                && (tag != "svg" || node == root),
            "unsupported SVG element"
        );
        for a in node.attributes() {
            ensure!(
                a.namespace().is_none() && a.value().len() <= 4096,
                "unsupported SVG attribute"
            );
            let v = a.value().trim();
            let allowed = match a.name() {
                "fill" | "stroke" => {
                    v == "none"
                        || v.starts_with('#')
                            && matches!(v.len(), 4 | 7 | 9)
                            && v[1..].bytes().all(|b| b.is_ascii_hexdigit())
                        || matches!(
                            v,
                            "black"
                                | "white"
                                | "red"
                                | "green"
                                | "blue"
                                | "gray"
                                | "grey"
                                | "yellow"
                                | "orange"
                                | "brown"
                        )
                }
                "fill-rule" => matches!(v, "nonzero" | "evenodd"),
                "stroke-linecap" => matches!(v, "butt" | "round" | "square"),
                "stroke-linejoin" => matches!(v, "miter" | "round" | "bevel"),
                "viewBox" | "points" => safe_numeric(v, false),
                "d" => tag == "path" && safe_numeric(v, true),
                "transform" => safe_transform(v),
                "width" | "height" | "x" | "y" | "x1" | "x2" | "y1" | "y2" | "cx" | "cy" | "r"
                | "rx" | "ry" | "stroke-width" | "opacity" | "fill-opacity" | "stroke-opacity" => {
                    numeric(v.strip_suffix("px").unwrap_or(v))
                }
                _ => false,
            };
            ensure!(allowed, "unsupported or invalid SVG attribute");
        }
    }
    let tree = resvg::usvg::Tree::from_str(xml, &resvg::usvg::Options::default())?;
    let dims = tree.size();
    let (w, h) = (dims.width(), dims.height());
    ensure!(
        w.is_finite() && h.is_finite() && w > 0. && h > 0. && w.max(h) <= 10000.,
        "invalid SVG size"
    );
    let scale = (MAX_EDGE as f32 / w.max(h)).min(4.0);
    let (pw, ph) = (
        (w * scale).ceil().max(1.) as u32,
        (h * scale).ceil().max(1.) as u32,
    );
    let mut pix = resvg::tiny_skia::Pixmap::new(pw, ph).context("SVG raster allocation")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pix.as_mut(),
    );
    let mut rgba = pix.take();
    unpremultiply(&mut rgba);
    RgbaImage::from_raw(pw, ph, rgba).context("invalid SVG raster")
}
fn numeric(s: &str) -> bool {
    s.parse::<f64>()
        .is_ok_and(|v| v.is_finite() && v.abs() <= 10000.)
}
fn safe_numeric(s: &str, paths: bool) -> bool {
    // Restrict all numeric values and accepted lexical alphabet, including
    // implicit minus separators, but intentionally disallow exponent syntax.
    // resvg/usvg performs actual path grammar validation.
    if s.is_empty()
        || !s.bytes().all(|b| {
            b.is_ascii_digit()
                || matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b',' | b'.' | b'-' | b'+')
                || (paths && b"MmLlHhVvCcSsQqTtAaZz".contains(&b))
        })
    {
        return false;
    }
    s.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .filter(|v| !v.is_empty())
        .all(|v| {
            let token = v.replace('-', " -").replace('+', " +");
            token.split_whitespace().all(numeric)
        })
}
fn safe_transform(s: &str) -> bool {
    let mut rest = s.trim();
    let mut count = 0;
    while !rest.is_empty() {
        let Some((name, tail)) = rest.split_once('(') else {
            return false;
        };
        let Some((args, next)) = tail.split_once(')') else {
            return false;
        };
        if !matches!(
            name.trim(),
            "matrix" | "translate" | "scale" | "rotate" | "skewX" | "skewY"
        ) || !safe_numeric(args, false)
        {
            return false;
        }
        count += 1;
        if count > 8 {
            return false;
        }
        rest = next.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    }
    count > 0
}

// A polygon-only coverage mask, from earcut triangles, is shared by GPU and
// CPU outputs. Sampling uses world pixel centers and absolute rotated phase;
// no tile-local origin and no per-feature reset. Produce premultiplied source
// over fill, with transparent pixels/holes preserved, then return straight RGBA.
pub fn fill(
    tile: Tile,
    mask: &[u8],
    base: [f32; 4],
    style: &PatternStyle,
    asset: &Asset,
) -> Vec<u8> {
    let mut out = vec![0; mask.len()];
    let (w, h) = (asset.pixels.width() as f64, asset.pixels.height() as f64);
    let scale = style.size / w.max(h);
    let (sw, sh) = (w * scale, h * scale);
    let (sx, sy) = (sw + style.gap, sh + style.gap);
    let (sin, cos) = style.angle.to_radians().sin_cos();
    let ox = tile.x as f64 * SIZE as f64;
    let oy = tile.y as f64 * SIZE as f64;
    for (i, p) in out.chunks_exact_mut(4).enumerate() {
        let coverage = mask[i * 4 + 3] as f32 / 255.;
        if coverage == 0. {
            continue;
        }
        let x = ox + (i % SIZE as usize) as f64 + 0.5;
        let y = oy + (i / SIZE as usize) as f64 + 0.5;
        let u = (cos * x + sin * y).rem_euclid(sx);
        let v = (-sin * x + cos * y).rem_euclid(sy);
        let src = if u < sw && v < sh {
            asset
                .pixels
                .get_pixel(
                    ((u / scale) as u32).min(w as u32 - 1),
                    ((v / scale) as u32).min(h as u32 - 1),
                )
                .0
        } else {
            [0; 4]
        };
        let pa = src[3] as f32 / 255. * style.opacity;
        let a = pa + base[3] * (1. - pa);
        let out_alpha = (a * coverage * 255.).round() as u8;
        if out_alpha > 0 {
            for c in 0..3 {
                p[c] = (((src[c] as f32 / 255. * pa + base[c] * base[3] * (1. - pa)) / a)
                    .clamp(0., 1.)
                    * 255.)
                    .round() as u8;
            }
            p[3] = out_alpha;
        }
    }
    out
}
/// Straight RGBA source-over, for geometry composited above pattern fill.
pub fn overlay(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let sa = s[3] as f32 / 255.;
        if sa == 0. {
            continue;
        }
        let da = d[3] as f32 / 255.;
        let a = sa + da * (1. - sa);
        for i in 0..3 {
            d[i] = ((s[i] as f32 * sa + d[i] as f32 * da * (1. - sa)) / a).round() as u8;
        }
        d[3] = (a * 255.).round() as u8;
    }
}

fn error(code: StatusCode, msg: &str) -> Response {
    (code, Json(serde_json::json!({"error":msg}))).into_response()
}
pub fn router(store: PatternStore) -> Router {
    Router::new()
        .route(
            "/patterns",
            post(import).layer(DefaultBodyLimit::max(MAX_UPLOAD)),
        )
        .route("/patterns/{id}", get(preview))
        .with_state(store)
}
pub async fn import(State(s): State<PatternStore>, headers: HeaderMap, data: Bytes) -> Response {
    let Some(st) = s.0.as_ref() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "pattern store disabled");
    };
    let Some(kind) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST, "content type required");
    };
    let Ok(permit) = st.imports.clone().try_acquire_owned() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "pattern importer busy");
    };
    match tokio::task::spawn_blocking(move || {
        let _p = permit;
        s.add(&kind, &data)
    })
    .await
    {
        Ok(Ok(meta)) => Json(meta).into_response(),
        Ok(Err(_e)) => {
            tracing::warn!(target: "map_tile_render_gpu::pattern", "pattern import rejected");
            error(
                StatusCode::BAD_REQUEST,
                "invalid, unsupported or oversized pattern",
            )
        }
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "pattern import failed"),
    }
}
pub async fn preview(State(s): State<PatternStore>, AxPath(id): AxPath<String>) -> Response {
    match tokio::task::spawn_blocking(move || s.get(&id)).await {
        Ok(Ok(a)) => (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "private,max-age=31536000,immutable"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            a.png.clone(),
        )
            .into_response(),
        _ => error(StatusCode::NOT_FOUND, "pattern not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geometry::Scene, gpu::cpu, tile::unproject};
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32" viewBox="0 0 64 32"><g transform="translate(1 1)"><rect x="1" y="1" width="15" height="12" fill="#148047"/><path d="M20 5 L30 5 L30 20 Z" fill="#fa0000"/><circle cx="40" cy="15" r="8" fill="none" stroke="#000000" stroke-width="2"/></g></svg>"##;
    fn svg_asset() -> Asset {
        let pixels = decode_svg(SVG.as_bytes()).unwrap();
        Asset {
            pixels,
            png: Vec::new(),
        }
    }
    #[test]
    fn static_svg_render_and_unsafe_input_rejected() {
        let a = svg_asset();
        assert_eq!(a.pixels.dimensions(), (256, 128));
        assert!(a.pixels.pixels().any(|p| p[1] > 100 && p[3] > 200));
        assert!(a.pixels.pixels().any(|p| p[3] == 0));
        for bad in [
            "<script>alert(1)</script>",
            "<image href='https://invalid.example/file'/>",
            "<foreignObject/>",
            "<rect width='10000' height='1' fill='url(http://example.com)'/>",
            "<rect x='1' fill='#000' onclick='foo'/>",
            "<style/>",
            "<g><use href='#abc'/></g>",
            "<rect x='0' y='10000000000' />",
            "<path d='M1e100 0' />",
        ] {
            let xml = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'>{bad}</svg>"
            );
            assert!(decode_svg(xml.as_bytes()).is_err(), "{bad}");
        }
        assert!(decode_svg(b"<!DOCTYPE svg [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><svg xmlns='http://www.w3.org/2000/svg'>&x;</svg>").is_err());
        assert!(decode_svg(b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><g xmlns='http://example.org'/></svg>").is_err());
    }
    #[test]
    fn png_and_jpeg_bounded_and_scope_isolated() {
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let a = PatternStore::at(one.path()).unwrap();
        let b = PatternStore::at(two.path()).unwrap();
        let rgba = RgbaImage::from_pixel(19, 13, image::Rgba([12, 90, 120, 128]));
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(rgba.as_raw(), 19, 13, ColorType::Rgba8.into())
            .unwrap();
        let p = a.add("image/png", &png).unwrap();
        assert_eq!((p.width, p.height), (19, 13));
        assert_eq!(a.get(&p.asset_id).unwrap().pixels, rgba);
        assert!(b.get(&p.asset_id).is_err());
        assert!(a.get("../bad").is_err());
        let a2 = PatternStore::at(one.path()).unwrap();
        assert_eq!(a2.get(&p.asset_id).unwrap().pixels, rgba);
        assert_eq!(a2.add("image/png", &png).unwrap().asset_id, p.asset_id);
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpg)
            .encode(&vec![128; 17 * 21 * 3], 17, 21, ColorType::Rgb8.into())
            .unwrap();
        assert_eq!(a.add("image/jpeg", &jpg).unwrap().width, 17);
        assert!(a.add("image/png", &jpg).is_err());
        assert!(a.add("image/svg+xml", &jpg).is_err());
        let mut big = Vec::new();
        PngEncoder::new(&mut big)
            .write_image(&vec![0; 257 * 4], 257, 1, ColorType::Rgba8.into())
            .unwrap();
        assert!(a.add("image/png", &big).is_err());
        assert!(a.add("image/png", &vec![0; MAX_UPLOAD + 1]).is_err());
    }
    #[test]
    fn trusted_namespace_has_separate_quota_and_uploads_cannot_fill_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = PatternStore::at(dir.path()).unwrap();
        for index in 0..MAX_ASSETS {
            std::fs::write(dir.path().join(format!("legacy-{index}")), b"legacy").unwrap();
        }
        assert!(store.add("image/svg+xml", SVG.as_bytes()).is_err());
        let hash = store.import_trusted_svg(SVG.as_bytes()).unwrap();
        assert!(store.get(&hash).is_ok());
        assert!(dir
            .path()
            .join(TRUSTED_DIR)
            .join(format!("{hash}.png"))
            .is_file());
        assert!(!dir.path().join(format!("{hash}.png")).exists());
        assert!(store.add("image/svg+xml", SVG.as_bytes()).is_err());
        let reopened = PatternStore::at(dir.path()).unwrap();
        assert!(reopened.get(&hash).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn trusted_child_symlink_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let store = PatternStore::at(dir.path()).unwrap();
        std::os::unix::fs::symlink(other.path(), dir.path().join(TRUSTED_DIR)).unwrap();
        assert!(store.import_trusted_svg(SVG.as_bytes()).is_err());
        assert!(!store.has_trusted_library().is_ok());
        assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0);
    }
    #[cfg(unix)]
    #[test]
    fn symlink_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let a = PatternStore::at(dir.path()).unwrap();
        let other = tempfile::NamedTempFile::new().unwrap();
        let id = "a".repeat(64);
        std::os::unix::fs::symlink(other.path(), dir.path().join(format!("{id}.png"))).unwrap();
        assert!(a.get(&id).is_err());
    }
    #[tokio::test]
    async fn actual_http_normalized_preview() {
        let dir = tempfile::tempdir().unwrap();
        let store = PatternStore::at(dir.path()).unwrap();
        let app = router(store);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/patterns")
                    .header("content-type", "image/svg+xml")
                    .body(Body::from(SVG))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let v: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap()).unwrap();
        let id = v["asset_id"].as_str().unwrap();
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/patterns/{id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.headers()["content-type"], "image/png");
        assert_eq!(
            &to_bytes(r.into_body(), MAX_NORMALIZED).await.unwrap()[0..8],
            b"\x89PNG\r\n\x1a\n"
        );
        let r = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/patterns")
                    .header("content-type", "text/html")
                    .body(Body::from("<svg/>"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }
    #[test]
    fn adjacent_tiles_global_phase_and_polygon_hole() {
        let a = Tile::new(14, 1000, 1000).unwrap();
        let b = Tile::new(14, 1001, 1000).unwrap();
        let bounds = a.bounds();
        let step = (bounds[2] - bounds[0]) / 256.;
        let p = |x: f64, y: f64| unproject([bounds[0] + x * step, bounds[3] - y * step]);
        let outer = vec![
            p(10., 10.),
            p(500., 10.),
            p(500., 240.),
            p(10., 240.),
            p(10., 10.),
        ];
        let hole = vec![
            p(230., 100.),
            p(230., 160.),
            p(280., 160.),
            p(280., 100.),
            p(230., 100.),
        ];
        let scene=Scene::new(serde_json::json!({"type":"Feature","geometry":{"type":"Polygon","coordinates":[outer,hole]}}).to_string().parse().unwrap()).unwrap();
        let mask_a = cpu(&scene.polygon_coverage(a).unwrap());
        let mask_b = cpu(&scene.polygon_coverage(b).unwrap());
        let asset = Asset {
            pixels: RgbaImage::from_fn(2, 2, |x, y| {
                image::Rgba([
                    if x == 0 { 255 } else { 0 },
                    if y == 0 { 255 } else { 0 },
                    0,
                    255,
                ])
            }),
            png: vec![],
        };
        let at = |im: &[u8], x: usize, y: usize| -> [u8; 4] {
            im[(y * 256 + x) * 4..(y * 256 + x) * 4 + 4]
                .try_into()
                .unwrap()
        };
        for angle in [0., 37., 90., 135.] {
            let s = PatternStyle {
                asset_id: "a".repeat(64),
                size: 11.5,
                gap: 3.25,
                angle,
                opacity: 1.,
            };
            let x = fill(a, &mask_a, [0.; 4], &s, &asset);
            let y = fill(b, &mask_b, [0.; 4], &s, &asset);
            assert_eq!(at(&x, 250, 130)[3], 0);
            assert_eq!(at(&y, 10, 130)[3], 0);
            assert_eq!(at(&x, 5, 50)[3], 0);
            let (sin, cos) = angle.to_radians().sin_cos();
            for i in 200..310 {
                for j in 35..85 {
                    let xx = 1000. * 256. + i as f64 + 0.5;
                    let yy = 1000. * 256. + j as f64 + 0.5;
                    let u = (cos * xx + sin * yy).rem_euclid(14.75);
                    let v = (-sin * xx + cos * yy).rem_euclid(14.75);
                    let expected = if u < 11.5 && v < 11.5 {
                        asset
                            .pixels
                            .get_pixel((u / 5.75) as u32, (v / 5.75) as u32)
                            .0
                    } else {
                        [0; 4]
                    };
                    let actual = if i < 256 {
                        at(&x, i, j)
                    } else {
                        at(&y, i - 256, j)
                    };
                    assert_eq!(expected, actual, "{angle} {i} {j}");
                }
            }
        }
    }
}
