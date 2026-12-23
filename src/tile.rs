//! EPSG:3857 XYZ tile addressing (top-left origin), double precision.
use anyhow::{bail, Result};
pub const ORIGIN: f64 = 20_037_508.342789244;
pub const SIZE: u32 = 256;
pub const MAX_ZOOM: u8 = 22;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}
impl Tile {
    pub fn new(z: u8, x: u32, y: u32) -> Result<Self> {
        if z > MAX_ZOOM || x >= 1u32 << z || y >= 1u32 << z {
            bail!("XYZ outside supported range")
        }
        Ok(Self { z, x, y })
    }
    pub fn bounds(self) -> [f64; 4] {
        let span = 2.0 * ORIGIN / (1u32 << self.z) as f64;
        let x = -ORIGIN + self.x as f64 * span;
        let y = ORIGIN - self.y as f64 * span;
        [x, y - span, x + span, y]
    }
    pub fn padded_bounds(self, px: f64) -> [f64; 4] {
        let [a, b, c, d] = self.bounds();
        let pad = (c - a) * px / SIZE as f64;
        [a - pad, b - pad, c + pad, d + pad]
    }
    pub fn lonlat_bounds(self, px: f64) -> [f64; 4] {
        let [a, b, c, d] = self.padded_bounds(px);
        let p = unproject([a, b]);
        let q = unproject([c, d]);
        [p[0].max(-180.), p[1], q[0].min(180.), q[1]]
    }
    pub fn pixel(self, p: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d] = self.bounds();
        [
            (p[0] - a) / (c - a) * SIZE as f64,
            (d - p[1]) / (d - b) * SIZE as f64,
        ]
    }
}
pub fn project(p: &[f64]) -> Result<[f64; 2]> {
    if p.len() < 2
        || !p[0].is_finite()
        || !p[1].is_finite()
        || p[0].abs() > 180.
        || p[1].abs() > 90.
    {
        bail!("invalid lon/lat")
    }
    let lat = p[1].clamp(-85.0511287798066, 85.0511287798066).to_radians();
    Ok([
        ORIGIN * p[0] / 180.,
        ORIGIN * (std::f64::consts::FRAC_PI_4 + lat / 2.).tan().ln() / std::f64::consts::PI,
    ])
}
pub fn unproject(p: [f64; 2]) -> [f64; 2] {
    [
        p[0] / ORIGIN * 180.,
        (p[1] * std::f64::consts::PI / ORIGIN)
            .sinh()
            .atan()
            .to_degrees(),
    ]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xyz_bounds() {
        let t = Tile::new(0, 0, 0).unwrap();
        assert_eq!(t.bounds(), [-ORIGIN, -ORIGIN, ORIGIN, ORIGIN]);
        assert!(Tile::new(23, 0, 0).is_err());
        assert!(Tile::new(2, 4, 0).is_err());
        let p = project(&[37.6, 55.75]).unwrap();
        let q = unproject(p);
        assert!((q[1] - 55.75).abs() < 1e-10);
        assert!((q[0] - 37.6).abs() < 1e-10);
        let a = Tile::new(22, 4000, 4000).unwrap();
        assert!((a.pixel([a.bounds()[0], a.bounds()[3]])[0]).abs() < 1e-6);
    }
}
