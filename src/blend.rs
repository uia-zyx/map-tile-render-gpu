//! Straight-alpha, separable W3C-style blend functions in the existing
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
}

impl BlendMode {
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
        }
    }

    /// Source-over, with blending only in the overlapping alpha region. The
    /// uncovered source colour is preserved on a transparent backdrop.
    /// Layer opacity scales source alpha once, not its RGB.
    pub fn pixel(self, dst: &mut [u8], src: &[u8], opacity: f32) {
        // Full-strength compositing is the common path for both the CPU
        // and hardware-rasterized geometry, raster and overlay planes. The
        // alpha-edge cases do not overlap, or are opaque normal source-over.
        // Preserve canonical transparent black, including hidden RGB.
        // Fractional opacity and partially overlapping pixels below retain
        // the original floating-point operations and quantization.
        if opacity == 1. {
            if src[3] == 0 {
                if dst[3] == 0 { dst.fill(0); }
                return;
            }
            if dst[3] == 0 || (self.is_normal() && src[3] == 255) {
                dst.copy_from_slice(src);
                return;
            }
        }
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
            for c in 0..3 {
                let cb = f32::from(dst[c]) / 255.;
                let cs = f32::from(src[c]) / 255.;
                let mixed = self.channel(cb, cs);
                let premul = (1. - sa) * da * cb + (1. - da) * sa * cs + da * sa * mixed;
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
    const MODES: [BlendMode; 7] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::Darken,
        BlendMode::Lighten,
    ];

    // Frozen pre-optimization arithmetic, used as the independent oracle.
    fn reference(mode: BlendMode, dst: &mut [u8], src: &[u8], opacity: f32) {
        let sa = f32::from(src[3]) / 255. * opacity;
        let da = f32::from(dst[3]) / 255.;
        if sa <= 0. {
            if da == 0. { dst.fill(0); }
            return;
        }
        if mode.is_normal() && sa == 1. {
            dst.copy_from_slice(src);
            return;
        }
        let alpha = sa + da * (1. - sa);
        let q = |v: f32| v.round().clamp(0., 255.) as u8;
        if mode.is_normal() {
            for c in 0..3 {
                dst[c] = q((f32::from(src[c]) * sa + f32::from(dst[c]) * da * (1. - sa)) / alpha);
            }
        } else {
            for c in 0..3 {
                let cb = f32::from(dst[c]) / 255.;
                let cs = f32::from(src[c]) / 255.;
                let mixed = mode.channel(cb, cs);
                let premul = (1. - sa) * da * cb + (1. - da) * sa * cs + da * sa * mixed;
                dst[c] = q(255. * premul / alpha);
            }
        }
        dst[3] = q(255. * alpha);
        if dst[3] == 0 { dst.fill(0); }
    }

    #[test]
    fn alpha_edge_exhaustive_and_mixed_reference_parity() {
        for mode in MODES {
            // Cover every source channel and alpha byte, incl. hidden RGB.
            for a in 0..=255u8 {
                for c in 0..=255u8 {
                    let src = [c,255-c,c/2,a];
                    let old=[231,32,144,0];
                    let (mut expected,mut actual)=(old,old);
                    reference(mode,&mut expected,&src,1.);
                    mode.pixel(&mut actual,&src,1.);
                    assert_eq!(actual,expected,"transparent destination {mode:?} {c} {a}");
                }
            }
            let mut rng=0x9e3779b9u32;
            for _ in 0..20_000 {
                let mut next=|| {rng=rng.wrapping_mul(1664525).wrapping_add(1013904223); (rng>>24) as u8};
                let old=[next(),next(),next(),next()];
                let src=[next(),next(),next(),next()];
                for opacity in [0.,1./255.,0.35,0.5,0.99999,1.] {
                    let (mut expected,mut actual)=(old,old);
                    reference(mode,&mut expected,&src,opacity);
                    mode.pixel(&mut actual,&src,opacity);
                    assert_eq!(actual,expected,"mixed alpha {mode:?} opacity={opacity}");
                }
            }
        }
    }

    #[test]
    #[ignore = "release paired microbenchmark, no timing threshold"]
    fn alpha_edge_release_profile() {
        use std::{hint::black_box,time::Instant};
        fn summary(mut v:Vec<f64>)->(f64,f64) {
            v.sort_by(f64::total_cmp);
            (v[v.len()/2],v[(v.len()*95).div_ceil(100).saturating_sub(1)])
        }
        let pixels=256*256;
        for fixture in ["transparent-base","sparse-opaque","partial-overlap"] {
            let mut src=vec![0u8;pixels*4];
            let mut dst=vec![0u8;pixels*4];
            for i in 0..pixels {
                let a=match fixture {
                    "sparse-opaque" => if i%7==0 {255} else if i%13==0 {127} else {0},
                    _ => (i.wrapping_mul(17)%256) as u8
                };
                src[i*4..i*4+4].copy_from_slice(&[i as u8,126,217,a]);
                let da=if fixture=="transparent-base" {0} else if fixture=="sparse-opaque" {255} else {127};
                dst[i*4..i*4+4].copy_from_slice(&[89,30,17,da]);
            }
            for mode in [BlendMode::Normal,BlendMode::Multiply] {
                let mut old=dst.clone();let mut new=dst.clone();
                let mut legacy_times=vec![]; let mut candidate_times=vec![];
                for repeat in 0..21 {
                    old.copy_from_slice(&dst); new.copy_from_slice(&dst);
                    for optimized in [repeat%2==0,repeat%2!=0] {
                        let t=Instant::now();
                        if optimized {
                            mode.rgba(black_box(&mut new),black_box(&src),1.);
                            candidate_times.push(t.elapsed().as_secs_f64()*1000.);
                        } else {
                            for (d,s) in black_box(&mut old).chunks_exact_mut(4).zip(black_box(&src).chunks_exact(4)) {
                                reference(mode,d,s,1.);
                            }
                            legacy_times.push(t.elapsed().as_secs_f64()*1000.);
                        }
                    }
                    assert_eq!(new,old);
                }
                let (old50,old95)=summary(legacy_times);let (new50,new95)=summary(candidate_times);
                eprintln!("BLEND_PAIR {fixture} {mode:?} n=21 old_p50_ms={old50:.4} old_p95_ms={old95:.4} new_p50_ms={new50:.4} new_p95_ms={new95:.4} exact=true");
            }
        }
    }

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
