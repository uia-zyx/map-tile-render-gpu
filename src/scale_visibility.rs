//! MapServer interval convention (min exclusive, max inclusive), using the
//! OGC nominal 0.28mm pixel. Projected EPSG:3857 resolution, not local ground scale.
use crate::tile::{ORIGIN, SIZE};
#[derive(Clone, Copy, Default, Debug)]
pub struct ScaleRange {
    pub min: Option<f64>,
    pub max: Option<f64>,
}
impl ScaleRange {
    pub fn new(min: Option<f64>, max: Option<f64>) -> Self {
        Self { min, max }
    }
    pub fn valid(self) -> bool {
        [self.min, self.max]
            .into_iter()
            .flatten()
            .all(|v| v.is_finite() && v > 0.)
            && match (self.min, self.max) {
                (Some(a), Some(b)) => a < b,
                _ => true,
            }
    }
    pub fn includes(self, scale: f64) -> bool {
        // Treat near-equal floating values as equal at both interval edges.
        // Using the same comparator preserves the non-overlapping convention.
        let above = |v: f64| scale - v > f64::EPSILON * 8. * scale.abs().max(v.abs());
        self.min.is_none_or(above) && self.max.is_none_or(|v| !above(v))
    }
    pub fn intersect(self, other: Self) -> Self {
        Self {
            min: match (self.min, other.min) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            max: match (self.max, other.max) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
        }
    }
}
const PIXEL_METERS: f64 = 0.00028;
pub fn xyz(z: u8) -> f64 {
    (2. * ORIGIN / SIZE as f64 / 2f64.powi(z as i32)) / PIXEL_METERS
}
/// For anisotropic WMS requests use the geometric mean of X/Y projected
/// metres per output pixel (an explicit equal-area policy, analogous to
/// linear equivalence in OGC SE 1.1 section 10.2).
pub fn wms(bbox: [f64; 4], width: u32, height: u32) -> f64 {
    let x = (bbox[2] - bbox[0]) / width as f64;
    let y = (bbox[3] - bbox[1]) / height as f64;
    x.sqrt() * y.sqrt() / PIXEL_METERS
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_boundaries_and_intersection() {
        let r = ScaleRange::new(Some(10.), Some(20.));
        assert!(r.valid());
        assert!(!r.includes(9.));
        assert!(!r.includes(10.));
        assert!(r.includes(10.00001));
        assert!(r.includes(20.));
        assert!(!r.includes(20.00001));
        let narrower = r.intersect(ScaleRange::new(Some(12.), Some(18.)));
        assert!(!narrower.includes(12.));
        assert!(narrower.includes(18.));
        assert!(!r.intersect(ScaleRange::new(Some(20.), None)).includes(20.));
        assert!(!ScaleRange::new(Some(f64::INFINITY), None).valid());
        assert!(!ScaleRange::new(Some(0.), None).valid());
        assert!(!ScaleRange::new(Some(20.), Some(20.)).valid());
    }
    #[test]
    fn nominal_resolution_and_anisotropic_output() {
        let s = xyz(0);
        assert!((wms([-ORIGIN, -ORIGIN, ORIGIN, ORIGIN], SIZE, SIZE) / s - 1.).abs() < 1e-14);
        assert_eq!(xyz(7) / xyz(8), 2.);
        let w = wms([-ORIGIN, -ORIGIN, ORIGIN, ORIGIN], SIZE, SIZE);
        assert!(ScaleRange::new(None, Some(s)).includes(w));
        assert!(!ScaleRange::new(Some(s), None).includes(w));
        let anisotropic = wms([0., 0., 3., 4.], 1, 1);
        assert!((anisotropic - 12f64.sqrt() / PIXEL_METERS).abs() < 1e-9);
    }
}
