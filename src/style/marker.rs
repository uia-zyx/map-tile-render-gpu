//! CPU composition of validated, normalized image assets on the global XYZ
//! pixel grid. The same overlay follows either CPU or GPU vector geometry.
use crate::tile::{Tile, SIZE};
use anyhow::{bail, Result};
use image::RgbaImage;
use rstar::AABB;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerUnit {
    #[default]
    Px,
    Mm,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerAnchor {
    #[default]
    Center,
    Bottom,
}
/// Screen-pixel halo around the rendered symbol's alpha silhouette.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointOutline {
    pub color: [f32; 4],
    pub width: f64,
}
impl PointOutline {
    pub fn validate(&self) -> Result<()> {
        if !self.width.is_finite()
            || !(0. ..=4.).contains(&self.width)
            || self
                .color
                .iter()
                .any(|c| !c.is_finite() || !(0. ..=1.).contains(c))
        {
            bail!("invalid point outline: width 0..4 px and RGBA 0..1 required");
        }
        Ok(())
    }
    pub fn extent(&self) -> f64 {
        if self.width > 0. && self.color[3] > 0. {
            self.width
        } else {
            0.
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PointAssetStyle {
    pub asset_id: String,
    /// Longer edge of the source image, maintaining aspect ratio.
    pub size: f64,
    pub unit: MarkerUnit,
    /// Explicit conversion used only for mm, not inferred monitor DPI.
    pub dpi: f64,
    pub anchor: MarkerAnchor,
    /// Clockwise screen rotation around the feature's anchor.
    pub angle: f64,
    pub opacity: f32,
}
impl Default for PointAssetStyle {
    fn default() -> Self {
        Self {
            asset_id: String::new(),
            size: 20.,
            unit: MarkerUnit::Px,
            dpi: 96.,
            anchor: MarkerAnchor::Center,
            angle: 0.,
            opacity: 1.,
        }
    }
}
impl PointAssetStyle {
    pub fn pixels(&self) -> f64 {
        match self.unit {
            MarkerUnit::Px => self.size,
            MarkerUnit::Mm => self.size * self.dpi / 25.4,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.asset_id.len() != 64
            || !self
                .asset_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !self.dpi.is_finite()
            || !(48. ..=1200.).contains(&self.dpi)
            || !self.size.is_finite()
            || !(2. ..=128.).contains(&self.pixels())
            || !self.angle.is_finite()
            || !(0. ..=360.).contains(&self.angle)
            || !self.opacity.is_finite()
            || !(0. ..=1.).contains(&self.opacity)
        {
            bail!("invalid point image asset, nominal size (2..128px), DPI, angle or opacity");
        }
        Ok(())
    }
    /// Worst-case rotated extent for the source query, before actual aspect is known.
    pub fn query_extent(&self) -> f64 {
        self.pixels()
            * if matches!(self.anchor, MarkerAnchor::Bottom) {
                1.25
            } else {
                std::f64::consts::FRAC_1_SQRT_2
            }
            + 2.
    }
}

#[derive(Clone, Debug)]
pub struct MarkerLayout {
    w: f64,
    h: f64,
    offset_y: f64,
    sin: f64,
    cos: f64,
    opacity: f32,
    rect: [f64; 4],
    source: [u32; 2],
}
impl MarkerLayout {
    pub fn new(style: &PointAssetStyle, pixels: &RgbaImage) -> Result<Self> {
        style.validate()?;
        let sw = pixels.width();
        let sh = pixels.height();
        if sw == 0 || sh == 0 || sw > 256 || sh > 256 {
            bail!("invalid normalized point image dimensions");
        }
        let scale = style.pixels() / sw.max(sh) as f64;
        let w = sw as f64 * scale;
        let h = sh as f64 * scale;
        let offset_y = if matches!(style.anchor, MarkerAnchor::Bottom) {
            -h
        } else {
            -h / 2.
        };
        let (sin, cos) = style.angle.to_radians().sin_cos();
        let mut rect = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for [x, y] in [
            [-w / 2., offset_y],
            [w / 2., offset_y],
            [-w / 2., offset_y + h],
            [w / 2., offset_y + h],
        ] {
            let rx = cos * x - sin * y;
            let ry = sin * x + cos * y;
            rect = [
                rect[0].min(rx),
                rect[1].min(ry),
                rect[2].max(rx),
                rect[3].max(ry),
            ];
        }
        Ok(Self {
            w,
            h,
            offset_y,
            sin,
            cos,
            opacity: style.opacity,
            rect,
            source: [sw, sh],
        })
    }
    pub fn visible(&self) -> bool {
        self.opacity > 0.
    }
    pub fn top(&self) -> f64 {
        self.rect[1]
    }
    pub fn bounds(&self, anchor: [f64; 2]) -> AABB<[f64; 2]> {
        AABB::from_corners(
            [anchor[0] + self.rect[0], anchor[1] + self.rect[1]],
            [anchor[0] + self.rect[2], anchor[1] + self.rect[3]],
        )
    }
    pub fn outlined_bounds(
        &self,
        anchor: [f64; 2],
        outline: Option<&PointOutline>,
    ) -> AABB<[f64; 2]> {
        let b = self.bounds(anchor);
        let r = outline.map_or(0., PointOutline::extent);
        let lo = b.lower();
        let hi = b.upper();
        AABB::from_corners([lo[0] - r, lo[1] - r], [hi[0] + r, hi[1] + r])
    }
    fn sample_screen(&self, pixels: &RgbaImage, dx: f64, dy: f64) -> [f32; 4] {
        let u = self.cos * dx + self.sin * dy;
        let v = -self.sin * dx + self.cos * dy;
        if u < -self.w / 2. || u > self.w / 2. || v < self.offset_y || v > self.offset_y + self.h {
            [0.; 4]
        } else {
            self.sample(pixels, u, v)
        }
    }
    /// Sample premultiplied RGBA before interpolating, to avoid dark/color
    /// fringes from transparent texels. Return straight RGB only at blend time.
    fn sample(&self, pixels: &RgbaImage, x: f64, y: f64) -> [f32; 4] {
        let x = (x + self.w / 2.) / self.w * self.source[0] as f64 - 0.5;
        let y = (y - self.offset_y) / self.h * self.source[1] as f64 - 0.5;
        let ix = x.floor() as i32;
        let iy = y.floor() as i32;
        let tx = (x - x.floor()) as f32;
        let ty = (y - y.floor()) as f32;
        let mut out = [0f32; 4];
        for (xx, yy, k) in [
            (ix, iy, (1. - tx) * (1. - ty)),
            (ix + 1, iy, tx * (1. - ty)),
            (ix, iy + 1, (1. - tx) * ty),
            (ix + 1, iy + 1, tx * ty),
        ] {
            if xx < 0 || yy < 0 || xx >= self.source[0] as i32 || yy >= self.source[1] as i32 {
                continue;
            }
            let p = pixels.get_pixel(xx as u32, yy as u32).0;
            let a = p[3] as f32 / 255.;
            out[3] += a * k;
            for i in 0..3 {
                out[i] += p[i] as f32 / 255. * a * k;
            }
        }
        out.map(|v| v * self.opacity)
    }
    pub fn paint(
        &self,
        pixels: &RgbaImage,
        anchor: [f64; 2],
        tile: Tile,
        rgba: &mut [u8],
        work: &mut usize,
    ) -> Result<bool> {
        self.paint_window(
            pixels,
            anchor,
            crate::labels::tile_origin(tile),
            SIZE as usize,
            SIZE as usize,
            rgba,
            work,
        )
    }
    /// Optional outline is applied at render time, not baked into the SVG/PNG.
    pub fn paint_outlined(
        &self,
        pixels: &RgbaImage,
        anchor: [f64; 2],
        tile: Tile,
        rgba: &mut [u8],
        work: &mut usize,
        outline: Option<&PointOutline>,
    ) -> Result<bool> {
        self.paint_window_outlined(
            pixels,
            anchor,
            crate::labels::tile_origin(tile),
            SIZE as usize,
            SIZE as usize,
            rgba,
            work,
            outline,
        )
    }
    pub(crate) fn paint_window(
        &self,
        pixels: &RgbaImage,
        anchor: [f64; 2],
        origin: [f64; 2],
        width: usize,
        height: usize,
        rgba: &mut [u8],
        work: &mut usize,
    ) -> Result<bool> {
        self.paint_window_outlined(pixels, anchor, origin, width, height, rgba, work, None)
    }
    pub(crate) fn paint_window_outlined(
        &self,
        pixels: &RgbaImage,
        anchor: [f64; 2],
        origin: [f64; 2],
        width: usize,
        height: usize,
        rgba: &mut [u8],
        work: &mut usize,
        outline: Option<&PointOutline>,
    ) -> Result<bool> {
        if let Some(o) = outline {
            o.validate()?;
        }
        let outline = outline.filter(|o| o.extent() > 0.);
        // Sample the alpha silhouette on the global pixel grid. The disk's
        // fractional coverage makes the thickness continuous without changing
        // original icon pixels, including transparent SVG/PNG holes.
        let mut kernel = Vec::new();
        if let Some(o) = outline {
            let radius = o.width.ceil() as i32;
            for x in -radius..=radius {
                for y in -radius..=radius {
                    let a = (o.width + 1. - (x as f64).hypot(y as f64)).clamp(0., 1.) as f32;
                    if a > 0. {
                        kernel.push((x, y, a));
                    }
                }
            }
        }
        if pixels.dimensions() != (self.source[0], self.source[1])
            || width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(rgba.len())
        {
            bail!("invalid point image or tile target");
        }
        if !self.visible() {
            return Ok(false);
        }
        // Sample actual output pixel centres on the shared global grid; never
        // rotate/resize each clipped tile independently. A one-pixel guard
        // allows bilinear edge coverage for high-resolution PNG assets.
        let bound = self.outlined_bounds(anchor, outline);
        let lo = bound.lower();
        let hi = bound.upper();
        let x0 = (lo[0] - origin[0] - 1.).floor().clamp(0., width as f64) as usize;
        let x1 = (hi[0] - origin[0] + 1.).ceil().clamp(0., width as f64) as usize;
        let y0 = (lo[1] - origin[1] - 1.).floor().clamp(0., height as f64) as usize;
        let y1 = (hi[1] - origin[1] + 1.).ceil().clamp(0., height as f64) as usize;
        *work = work.saturating_add(((x1 - x0) * (y1 - y0)).saturating_mul(1 + kernel.len()));
        if *work > 4_000_000 {
            bail!("point image pixel work budget exceeded");
        }
        // A single bilinear sampling pass supplies both icon and halo.
        // Include neighboring pixels outside the tile so dilation has no seams.
        let pad = outline.map_or(0, |o| o.width.ceil() as usize);
        let sample_width = x1 - x0 + pad * 2;
        let mut samples = Vec::new();
        if outline.is_some() && x0 < x1 && y0 < y1 {
            samples.reserve(sample_width * (y1 - y0 + pad * 2));
            for sy in 0..y1 - y0 + pad * 2 {
                for sx in 0..sample_width {
                    let dx = origin[0] + x0 as f64 + sx as f64 - pad as f64 + 0.5 - anchor[0];
                    let dy = origin[1] + y0 as f64 + sy as f64 - pad as f64 + 0.5 - anchor[1];
                    samples.push(self.sample_screen(pixels, dx, dy));
                }
            }
        }
        let mut painted = false;
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = origin[0] + x as f64 + 0.5 - anchor[0];
                let dy = origin[1] + y as f64 + 0.5 - anchor[1];
                let sx = x - x0 + pad;
                let sy = y - y0 + pad;
                let mut src = if outline.is_some() {
                    samples[sy * sample_width + sx]
                } else {
                    self.sample_screen(pixels, dx, dy)
                };
                if let Some(o) = outline {
                    if src[3] < 1. {
                        let halo = kernel.iter().fold(0f32, |acc, &(kx, ky, w)| {
                            let ix = (sx as i32 + kx) as usize;
                            let iy = (sy as i32 + ky) as usize;
                            acc.max(samples[iy * sample_width + ix][3] * w)
                        }) * o.color[3]
                            * (1. - src[3]);
                        for i in 0..3 {
                            src[i] += o.color[i] * halo;
                        }
                        src[3] += halo;
                    }
                }
                let sa = src[3].clamp(0., 1.);
                if sa <= 0. {
                    continue;
                }
                let dst = &mut rgba[(y * width + x) * 4..][..4];
                let da = dst[3] as f32 / 255.;
                let alpha = sa + da * (1. - sa);
                let alpha_byte = (alpha * 255.).round().clamp(0., 255.) as u8;
                // Keep fully transparent pixels canonical across both native
                // single-layer and shared-overlay composition.
                if alpha_byte == 0 {
                    dst.fill(0);
                    continue;
                }
                for i in 0..3 {
                    dst[i] = ((src[i] + dst[i] as f32 / 255. * da * (1. - sa)) / alpha * 255.)
                        .round()
                        .clamp(0., 255.) as u8;
                }
                dst[3] = alpha_byte;
                painted |= dst[3] > 0;
            }
        }
        Ok(painted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn style() -> PointAssetStyle {
        PointAssetStyle {
            asset_id: "a".repeat(64),
            size: 32.,
            ..PointAssetStyle::default()
        }
    }
    #[test]
    fn rotated_bottom_anchor_aspect_and_nominal_mm() {
        let mut s = style();
        s.unit = MarkerUnit::Mm;
        s.size = 8.4666666667;
        s.dpi = 96.;
        s.anchor = MarkerAnchor::Bottom;
        s.angle = 90.;
        let a = RgbaImage::from_pixel(32, 16, image::Rgba([255, 0, 0, 255]));
        let l = MarkerLayout::new(&s, &a).unwrap();
        let b = l.bounds([100., 100.]);
        assert!((b.lower()[0] - 100.).abs() < 1e-6);
        assert!((b.upper()[0] - 116.).abs() < 1e-6);
        assert!((b.lower()[1] - 84.).abs() < 1e-6);
        assert!((b.upper()[1] - 116.).abs() < 1e-6);
        assert!((s.pixels() - 32.).abs() < 1e-6);
        s.size = 100.;
        assert!(s.validate().is_err());
    }
    #[test]
    fn outline_is_rendered_around_alpha_and_has_identical_tile_seams() {
        let mut image = RgbaImage::new(16, 16);
        for (x, y, p) in image.enumerate_pixels_mut() {
            if (5..11).contains(&x) && (2..14).contains(&y) {
                *p = image::Rgba([0, 0, 0, 255]);
            }
        }
        let layout = MarkerLayout::new(&style(), &image).unwrap();
        let outline = PointOutline {
            width: 1.25,
            color: [1., 1., 1., 1.],
        };
        let anchor = [256., 300.];
        let mut left = vec![0; 256 * 256 * 4];
        let mut right = left.clone();
        let mut wide = vec![0; 512 * 256 * 4];
        let mut no_outline = wide.clone();
        let mut work = 0;
        layout
            .paint_outlined(
                &image,
                anchor,
                Tile::new(1, 0, 1).unwrap(),
                &mut left,
                &mut work,
                Some(&outline),
            )
            .unwrap();
        layout
            .paint_outlined(
                &image,
                anchor,
                Tile::new(1, 1, 1).unwrap(),
                &mut right,
                &mut work,
                Some(&outline),
            )
            .unwrap();
        layout
            .paint_window_outlined(
                &image,
                anchor,
                [0., 256.],
                512,
                256,
                &mut wide,
                &mut work,
                Some(&outline),
            )
            .unwrap();
        layout
            .paint_window(
                &image,
                anchor,
                [0., 256.],
                512,
                256,
                &mut no_outline,
                &mut work,
            )
            .unwrap();
        for y in 0..256 {
            assert_eq!(
                &left[y * 1024..(y + 1) * 1024],
                &wide[y * 2048..y * 2048 + 1024]
            );
            assert_eq!(
                &right[y * 1024..(y + 1) * 1024],
                &wide[y * 2048 + 1024..(y + 1) * 2048]
            );
        }
        assert!(wide
            .chunks_exact(4)
            .zip(no_outline.chunks_exact(4))
            .any(|(a, b)| a[0] > 200 && a[3] > 0 && b[3] == 0));
        assert_eq!(&wide[(44 * 512 + 256) * 4..][..4], &[0, 0, 0, 255]);
        assert!(PointOutline {
            width: 4.1,
            ..outline
        }
        .validate()
        .is_err());
    }
    #[test]
    fn rotated_sprite_is_byte_exact_across_adjacent_tiles() {
        let mut image = RgbaImage::new(32, 16);
        for (x, y, p) in image.enumerate_pixels_mut() {
            if x > 2 && x < 28 && y > 2 && y < 13 {
                *p = image::Rgba([180, x as u8 * 6, 20, if y < 6 { 128 } else { 255 }]);
            }
        }
        let mut s = style();
        s.angle = 37.;
        s.anchor = MarkerAnchor::Bottom;
        s.opacity = 0.8;
        let l = MarkerLayout::new(&s, &image).unwrap();
        let anchor = [255.7, 300.2];
        let mut left = vec![0; 256 * 256 * 4];
        let mut right = left.clone();
        let mut wide = vec![0; 512 * 256 * 4];
        let mut work = 0;
        assert!(l
            .paint(
                &image,
                anchor,
                Tile::new(1, 0, 1).unwrap(),
                &mut left,
                &mut work
            )
            .unwrap());
        assert!(l
            .paint(
                &image,
                anchor,
                Tile::new(1, 1, 1).unwrap(),
                &mut right,
                &mut work
            )
            .unwrap());
        l.paint_window(&image, anchor, [0., 256.], 512, 256, &mut wide, &mut work)
            .unwrap();
        for y in 0..256 {
            assert_eq!(
                &left[y * 1024..(y + 1) * 1024],
                &wide[y * 2048..y * 2048 + 1024]
            );
            assert_eq!(
                &right[y * 1024..(y + 1) * 1024],
                &wide[y * 2048 + 1024..(y + 1) * 2048]
            );
        }
        assert!(wide.chunks_exact(4).any(|p| p[3] > 0 && p[3] <= 204));
    }
}

#[cfg(test)]
mod civil_asset_diagnostic {
    use super::*;
    #[test]
    fn actual_normalized_civil_svg_asset_optional() {
        let Ok(path) = std::env::var("MAP_CIVIL_MARKER_PNG") else {
            eprintln!("normalized civil PNG diagnostic opt-in");
            return;
        };
        let png = image::open(path).unwrap().to_rgba8();
        let style = PointAssetStyle {
            asset_id: "587aad99544ee6931f1af6fd649a05d284f3d2eabe666f36785f43ebd38d763b".into(),
            size: 64.,
            angle: 30.,
            anchor: MarkerAnchor::Bottom,
            ..PointAssetStyle::default()
        };
        let l = MarkerLayout::new(&style, &png).unwrap();
        let anchor = [255.5, 340.];
        let mut left = vec![0; 256 * 256 * 4];
        let mut right = left.clone();
        let mut wide = vec![0; 512 * 256 * 4];
        let mut work = 0;
        assert!(l
            .paint(
                &png,
                anchor,
                Tile::new(1, 0, 1).unwrap(),
                &mut left,
                &mut work
            )
            .unwrap());
        assert!(l
            .paint(
                &png,
                anchor,
                Tile::new(1, 1, 1).unwrap(),
                &mut right,
                &mut work
            )
            .unwrap());
        l.paint_window(&png, anchor, [0., 256.], 512, 256, &mut wide, &mut work)
            .unwrap();
        for y in 0..256 {
            assert_eq!(
                &left[y * 1024..(y + 1) * 1024],
                &wide[y * 2048..y * 2048 + 1024]
            );
            assert_eq!(
                &right[y * 1024..(y + 1) * 1024],
                &wide[y * 2048 + 1024..(y + 1) * 2048]
            );
        }
        let marked = wide.chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(marked > 200);
        eprintln!("actual normalized civil viewpoint PNG {}×{} → {} visible pixels; identical adjacent/wide",png.width(),png.height(),marked);
        if let Ok(out) = std::env::var("MAP_CIVIL_MARKER_DIAGNOSTIC_OUT") {
            image::RgbaImage::from_raw(512, 256, wide)
                .unwrap()
                .save(out)
                .unwrap();
        }
    }
}
