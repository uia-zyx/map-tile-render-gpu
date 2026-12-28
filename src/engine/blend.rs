//! Straight-alpha W3C source-over blend functions in the existing
//! renderer's encoded RGB colour space (not linear-light).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    /// Stable source-over blend capability list, shared with `/healthz`.
    pub const ALL: [Self; 16] = [Self::Normal,Self::Multiply,Self::Screen,Self::Overlay,
        Self::SoftLight,Self::Darken,Self::Lighten,Self::ColorDodge,Self::ColorBurn,
        Self::HardLight,Self::Difference,Self::Exclusion,Self::Hue,Self::Saturation,
        Self::Color,Self::Luminosity];
    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    fn channel(self, backdrop: f32, source: f32) -> f32 {
        match self {
            Self::Normal => source,
            Self::Multiply => backdrop * source,
            Self::Screen => backdrop + source - backdrop * source,
            Self::Overlay if backdrop <= 0.5 => 2. * backdrop * source,
            Self::Overlay => 1. - 2. * (1. - backdrop) * (1. - source),
            Self::SoftLight if source <= 0.5 => {
                backdrop - (1. - 2. * source) * backdrop * (1. - backdrop)
            }
            Self::SoftLight => {
                let d = if backdrop <= 0.25 {
                    ((16. * backdrop - 12.) * backdrop + 4.) * backdrop
                } else {
                    backdrop.sqrt()
                };
                backdrop + (2. * source - 1.) * (d - backdrop)
            }
            Self::Darken => backdrop.min(source),
            Self::Lighten => backdrop.max(source),
            // W3C compositing-1 §10.1: explicit zero/one precedence avoids NaN.
            Self::ColorDodge if backdrop == 0. => 0.,
            Self::ColorDodge if source == 1. => 1.,
            Self::ColorDodge => (backdrop / (1. - source)).min(1.),
            Self::ColorBurn if backdrop == 1. => 1.,
            Self::ColorBurn if source == 0. => 0.,
            Self::ColorBurn => 1. - ((1. - backdrop) / source).min(1.),
            Self::HardLight if source <= 0.5 => 2. * source * backdrop,
            Self::HardLight => 1. - 2. * (1. - source) * (1. - backdrop),
            Self::Difference => (backdrop-source).abs(),
            Self::Exclusion => backdrop + source - 2. * backdrop * source,
            // Nonseparable modes are handled once per RGB vector below.
            Self::Hue | Self::Saturation | Self::Color | Self::Luminosity => unreachable!(),
        }
    }

    /// W3C compositing-1 §10.2. These modes operate on the whole encoded RGB
    /// vector, not three independent channels or HSL/HSV approximations.
    fn mixed_rgb(self, backdrop: [f32;3], source: [f32;3]) -> [f32;3] {
        fn lum(c: [f32;3]) -> f32 { 0.3*c[0] + 0.59*c[1] + 0.11*c[2] }
        fn extrema(c: [f32;3]) -> (f32,f32) { (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2])) }
        fn sat(c: [f32;3]) -> f32 { let (lo,hi)=extrema(c); hi-lo }
        fn set_lum(mut c: [f32;3], target: f32) -> [f32;3] {
            let delta=target-lum(c); for v in &mut c { *v+=delta; }
            let l=lum(c); let (lo,hi)=extrema(c);
            if lo<0. { let d=l-lo; if d>0. { for v in &mut c { *v=l+(*v-l)*l/d; } } }
            if hi>1. { let d=hi-l; if d>0. { for v in &mut c { *v=l+(*v-l)*(1.-l)/d; } } }
            c.map(|v|v.clamp(0.,1.))
        }
        fn set_sat(c: [f32;3], target: f32) -> [f32;3] {
            let (lo,hi)=extrema(c);
            // Linear rescaling gives the same sorted-channel construction
            // including equal channels, without sorting on each pixel.
            if hi>lo { let scale=target/(hi-lo); c.map(|v|(v-lo)*scale) } else { [0.;3] }
        }
        match self {
            Self::Hue => set_lum(set_sat(source,sat(backdrop)),lum(backdrop)),
            Self::Saturation => set_lum(set_sat(backdrop,sat(source)),lum(backdrop)),
            Self::Color => set_lum(source,lum(backdrop)),
            Self::Luminosity => set_lum(backdrop,lum(source)),
            _ => std::array::from_fn(|i|self.channel(backdrop[i],source[i])),
        }
    }

    /// Source-over, with blending only in the overlapping alpha region. The
    /// uncovered source colour is preserved on a transparent backdrop.
    /// Layer opacity scales source alpha once, not its RGB.
    pub fn pixel(self, dst: &mut [u8], src: &[u8], opacity: f32) {
        let sa = f32::from(src[3]) / 255. * opacity;
        let da = f32::from(dst[3]) / 255.;
        if sa <= 0. {
            if da == 0. {
                dst.fill(0);
            }
            return;
        }
        if self.is_normal() && sa == 1. {
            dst.copy_from_slice(src);
            return;
        }
        let alpha = sa + da * (1. - sa);
        let q = |v: f32| v.round().clamp(0., 255.) as u8;
        if self.is_normal() {
            // Preserve the old renderer's exact normal source-over arithmetic.
            for c in 0..3 {
                dst[c] = q((f32::from(src[c]) * sa + f32::from(dst[c]) * da * (1. - sa)) / alpha);
            }
        } else {
            let backdrop = std::array::from_fn(|i| f32::from(dst[i]) / 255.);
            let source = std::array::from_fn(|i| f32::from(src[i]) / 255.);
            let mixed = self.mixed_rgb(backdrop, source);
            for c in 0..3 {
                let premul = (1. - sa) * da * backdrop[c] + (1. - da) * sa * source[c] + da * sa * mixed[c];
                dst[c] = q(255. * premul / alpha);
            }
        }
        dst[3] = q(255. * alpha);
        if dst[3] == 0 {
            dst.fill(0);
        }
    }

    pub fn rgba(self, dst: &mut [u8], src: &[u8], opacity: f32) {
        debug_assert_eq!(dst.len(), src.len());
        debug_assert_eq!(dst.len() % 4, 0);
        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            self.pixel(d, s, opacity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MODES: [BlendMode; 16] = BlendMode::ALL;

    #[test]
    fn known_opaque_blends_and_alpha_edges() {
        let expected = [
            [192, 64, 128, 255],
            [48, 48, 64, 255],
            [208, 208, 192, 255],
            [96, 161, 128, 255],
            [96, 168, 128, 255],
            [64, 64, 128, 255],
            [192, 192, 128, 255],
            [255, 255, 255, 255], [1, 4, 2, 255], [161, 96, 128, 255],
            [128, 128, 0, 255], [160, 160, 127, 255],
            [229, 101, 165, 255], [64, 192, 128, 255], [229, 101, 165, 255], [27, 155, 91, 255],
        ];
        for (mode, expected) in MODES.into_iter().zip(expected) {
            let mut dst = [64, 192, 128, 255];
            mode.pixel(&mut dst, &[192, 64, 128, 255], 1.);
            assert_eq!(dst, expected, "{mode:?}");
            let mut empty = [33, 99, 222, 0];
            mode.pixel(&mut empty, &[12, 144, 233, 128], 0.5);
            assert_eq!(empty, [12, 144, 233, 64], "{mode:?}");
            let mut preserve = [12, 144, 233, 64];
            mode.pixel(&mut preserve, &[0, 255, 255, 0], 1.);
            assert_eq!(preserve, [12, 144, 233, 64]);
            mode.pixel(&mut preserve, &[0, 255, 255, 255], 0.);
            assert_eq!(preserve, [12, 144, 233, 64]);
        }
    }

    #[test]
    fn multiply_partial_alpha_overlap_and_round_trip() {
        let mut dst = [128, 64, 0, 128];
        BlendMode::Multiply.pixel(&mut dst, &[64, 128, 255, 128], 0.5);
        assert_eq!(dst[3], 160);
        assert!((i16::from(dst[0]) - 96).abs() <= 1);
        assert!((i16::from(dst[1]) - 70).abs() <= 1);
        assert!((i16::from(dst[2]) - 51).abs() <= 1);
        for mode in MODES {
            let encoded = serde_json::to_string(&mode).unwrap();
            assert_eq!(serde_json::from_str::<BlendMode>(&encoded).unwrap(), mode);
        }
        assert!(serde_json::from_str::<BlendMode>("\"unknown\"").is_err());
    }
}
