//! Explicit scale-dependent building footprint aggregation. This is a
//! deterministic cell-union approximation, not a geographic polygon union.
use crate::{
    generalization::metres_per_px,
    tile::{MAX_ZOOM, SIZE},
};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BuildingAggregation {
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub cell_px: f64,
    /// Maximum approximate gap closure, quantized to 2-cell increments.
    pub gap_px: f64,
    pub max_footprint_px: f64,
    /// Only same-layer recognized roads/water are barriers; 0 disables.
    pub barrier_width_px: f64,
    /// Optional nominal OGC 0.28mm pixel scale denominator at fixed latitude.
    pub min_scale_denominator: Option<f64>,
    pub reference_latitude: f64,
    /// Explicit opt-in: aggregate recognized FeatureFill classes separately.
    /// Mixed neighborhoods retain their individual footprints.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub separate_feature_fill: bool,
}
impl Default for BuildingAggregation {
    fn default() -> Self {
        Self {
            min_zoom: 0,
            max_zoom: 13,
            cell_px: 1.,
            gap_px: 2.,
            max_footprint_px: 8.,
            barrier_width_px: 1.5,
            min_scale_denominator: None,
            reference_latitude: 0.,
            separate_feature_fill: false,
        }
    }
}
impl BuildingAggregation {
    pub fn validate(&self) -> Result<()> {
        if self.min_zoom > self.max_zoom
            || self.max_zoom > MAX_ZOOM
            || ![0.5, 1., 2.].contains(&self.cell_px)
            || !self.gap_px.is_finite()
            || !(0. ..=4.).contains(&self.gap_px)
            || !self.max_footprint_px.is_finite()
            || !(2. ..=16.).contains(&self.max_footprint_px)
            || !self.barrier_width_px.is_finite()
            || !(0. ..=8.).contains(&self.barrier_width_px)
            || !self.reference_latitude.is_finite()
            || !(-85. ..=85.).contains(&self.reference_latitude)
            || self
                .min_scale_denominator
                .is_some_and(|s| !s.is_finite() || !(100. ..=500_000_000.).contains(&s))
        {
            bail!("invalid building aggregation scale, cell, gap, footprint or barrier");
        }
        Ok(())
    }
    pub fn nominal_scale(&self, z: u8) -> f64 {
        metres_per_px(z) * self.reference_latitude.to_radians().cos() / 0.00028
    }
    pub fn active(&self, z: u8) -> bool {
        (self.min_zoom..=self.max_zoom).contains(&z)
            && self
                .min_scale_denominator
                .is_none_or(|s| self.nominal_scale(z) >= s)
    }
    pub fn halo(&self, stroke: f64) -> f64 {
        3. * self.gap_px
            + 2. * self.max_footprint_px
            + 4. * self.cell_px
            + stroke / 2.
            + self.barrier_width_px
            + 6.
    }
}

/// Occupancy grid with identical phase for 0.5/1/2px cells, because all
/// permitted sizes divide XYZ's tile width. The padded bounds exceed both
/// morphology operations and contour stroke support.
pub(crate) struct Grid {
    n: usize,
    offset: i32,
    cell: f64,
    radius: usize,
    base: Vec<u8>,
    barrier: Vec<u8>,
    work: usize,
}
const MAX_MASK_WORK: usize = 4_000_000;
impl Grid {
    pub fn new(rule: &BuildingAggregation, stroke: f64) -> Self {
        let radius = (rule.gap_px / (2. * rule.cell_px)).floor() as usize;
        let offset =
            (2. * rule.gap_px + stroke / 2. + rule.barrier_width_px + 2. * rule.cell_px + 2.)
                .div_euclid(rule.cell_px)
                .ceil() as i32
                + 1;
        let n = (SIZE as f64 / rule.cell_px) as usize + 2 * offset as usize;
        Self {
            n,
            offset,
            cell: rule.cell_px,
            radius,
            base: vec![0; n * n],
            barrier: vec![0; n * n],
            work: 0,
        }
    }
    fn bounds(&self, low: [f64; 2], high: [f64; 2]) -> (usize, usize, usize, usize) {
        let at = |p: f64| p / self.cell + self.offset as f64;
        let lo = |p: f64| at(p).floor().clamp(0., self.n as f64) as usize;
        let hi = |p: f64| at(p).ceil().clamp(0., self.n as f64) as usize;
        (lo(low[0]), lo(low[1]), hi(high[0]), hi(high[1]))
    }
    fn center(&self, x: usize, y: usize) -> [f64; 2] {
        [
            (x as f64 - self.offset as f64 + 0.5) * self.cell,
            (y as f64 - self.offset as f64 + 0.5) * self.cell,
        ]
    }
    pub fn triangle(&mut self, t: [[f64; 2]; 3], barrier: bool) -> Result<()> {
        let cross =
            (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0]);
        if cross.abs() < 1e-14 {
            return Ok(());
        }
        let lo = [
            t[0][0].min(t[1][0]).min(t[2][0]),
            t[0][1].min(t[1][1]).min(t[2][1]),
        ];
        let hi = [
            t[0][0].max(t[1][0]).max(t[2][0]),
            t[0][1].max(t[1][1]).max(t[2][1]),
        ];
        let (x0, y0, x1, y1) = self.bounds(lo, hi);
        let half = self.cell / 2.;
        for y in y0..y1 {
            for x in x0..x1 {
                self.work += 1;
                if self.work > MAX_MASK_WORK {
                    bail!("building aggregation mask budget exceeded");
                }
                let center = self.center(x, y);
                let mut inside = true;
                // x/y axes already constrained by candidate rectangle. Triangle
                // edge axes complete the convex triangle-vs-square SAT test.
                for k in 0..3 {
                    let a = t[k];
                    let b = t[(k + 1) % 3];
                    let nx = b[1] - a[1];
                    let ny = a[0] - b[0];
                    let dot = |p: [f64; 2]| (p[0] - center[0]) * nx + (p[1] - center[1]) * ny;
                    let v0 = dot(t[0]);
                    let v1 = dot(t[1]);
                    let v2 = dot(t[2]);
                    let r = half * (nx.abs() + ny.abs());
                    if v0.min(v1).min(v2) >= r || v0.max(v1).max(v2) <= -r {
                        inside = false;
                        break;
                    }
                }
                if inside {
                    if barrier {
                        self.barrier[y * self.n + x] = 1;
                    } else {
                        self.base[y * self.n + x] = 1;
                    }
                }
            }
        }
        Ok(())
    }
    pub fn line_barrier(&mut self, a: [f64; 2], b: [f64; 2], width: f64) -> Result<()> {
        let radius = width / 2. + self.cell * std::f64::consts::SQRT_2 / 2.;
        let lo = [a[0].min(b[0]) - radius, a[1].min(b[1]) - radius];
        let hi = [a[0].max(b[0]) + radius, a[1].max(b[1]) + radius];
        let (x0, y0, x1, y1) = self.bounds(lo, hi);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let l = dx * dx + dy * dy;
        for y in y0..y1 {
            for x in x0..x1 {
                self.work += 1;
                if self.work > MAX_MASK_WORK {
                    bail!("building aggregation barrier budget exceeded");
                }
                let p = self.center(x, y);
                let t = if l > 0. {
                    ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l
                } else {
                    0.
                }
                .clamp(0., 1.);
                if (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy) <= radius {
                    self.barrier[y * self.n + x] = 1;
                }
            }
        }
        Ok(())
    }
    fn box_pass(data: &[u8], n: usize, r: usize, x_axis: bool, dilate: bool) -> Vec<u8> {
        if r == 0 {
            return data.to_vec();
        }
        let mut out = vec![0; n * n];
        let width = 2 * r + 1;
        for line in 0..n {
            let idx = |i: usize| if x_axis { line * n + i } else { i * n + line };
            let mut sum = (0..=r.min(n - 1))
                .map(|i| data[idx(i)] as usize)
                .sum::<usize>();
            for i in 0..n {
                out[idx(i)] = u8::from(if dilate { sum > 0 } else { sum == width });
                if i >= r {
                    sum -= data[idx(i - r)] as usize;
                }
                if i + r + 1 < n {
                    sum += data[idx(i + r + 1)] as usize;
                }
            }
        }
        out
    }
    fn close(&self) -> Vec<u8> {
        let n = self.n;
        let r = self.radius;
        let d = Self::box_pass(&self.base, n, r, true, true);
        let d = Self::box_pass(&d, n, r, false, true);
        let e = Self::box_pass(&d, n, r, true, false);
        let e = Self::box_pass(&e, n, r, false, false);
        e.into_iter()
            .zip(&self.base)
            .zip(&self.barrier)
            .map(|((v, b), bar)| u8::from(*b > 0 || v > 0 && *bar == 0))
            .collect()
    }
    fn loc(&self, x: usize, y: usize) -> [f64; 2] {
        [
            (x as f64 - self.offset as f64) * self.cell,
            (y as f64 - self.offset as f64) * self.cell,
        ]
    }
    /// Emits merged row strips and maximal collinear exposed boundary segments.
    /// Interior cell edges are never stroked. The grid border is outside view.
    pub fn contours(&self) -> (Vec<[f64; 4]>, Vec<[[f64; 2]; 2]>) {
        let mask = self.close();
        let n = self.n;
        let get = |x: usize, y: usize| mask[y * n + x] > 0;
        let mut fills = Vec::new();
        let mut edges = Vec::new();
        for y in 0..n {
            let mut x = 0;
            while x < n {
                if !get(x, y) {
                    x += 1;
                    continue;
                }
                let a = x;
                while x < n && get(x, y) {
                    x += 1;
                }
                let lo = self.loc(a, y);
                let hi = self.loc(x, y + 1);
                fills.push([lo[0], lo[1], hi[0], hi[1]]);
            }
        }
        for y in 0..=n {
            let mut x = 0;
            while x < n {
                let edge = |x: usize| (y > 0 && get(x, y - 1)) != (y < n && get(x, y));
                if !edge(x) {
                    x += 1;
                    continue;
                }
                let a = x;
                while x < n && edge(x) {
                    x += 1;
                }
                edges.push([self.loc(a, y), self.loc(x, y)]);
            }
        }
        for x in 0..=n {
            let mut y = 0;
            while y < n {
                let edge = |y: usize| (x > 0 && get(x - 1, y)) != (x < n && get(x, y));
                if !edge(y) {
                    y += 1;
                    continue;
                }
                let a = y;
                while y < n && edge(y) {
                    y += 1;
                }
                edges.push([self.loc(x, a), self.loc(x, y)]);
            }
        }
        (fills, edges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(g: &mut Grid, x: f64, y: f64, w: f64, h: f64) {
        g.triangle([[x, y], [x + w, y], [x, y + h]], false).unwrap();
        g.triangle([[x + w, y], [x + w, y + h], [x, y + h]], false)
            .unwrap();
    }
    #[test]
    fn gap_closed_but_l_shape_not_bbox_and_barrier_preserved() {
        let rule = BuildingAggregation::default();
        let mut g = Grid::new(&rule, 0.);
        rect(&mut g, 10., 10., 4., 4.);
        rect(&mut g, 16., 10., 4., 4.);
        rect(&mut g, 10., 16., 4., 4.);
        let sample = |m: &[u8], g: &Grid, x: usize, y: usize| {
            m[(y + g.offset as usize) * g.n + x + g.offset as usize]
        };
        let mask = g.close();
        assert_eq!(sample(&mask, &g, 15, 12), 1);
        assert_eq!(sample(&mask, &g, 18, 18), 0);
        g.line_barrier([15., 0.], [15., 30.], 1.).unwrap();
        let blocked = g.close();
        assert_eq!(sample(&blocked, &g, 15, 12), 0);
        assert_eq!(sample(&blocked, &g, 12, 12), 1);
    }
    #[test]
    fn physical_scale_is_fixed_not_tile_latitude() {
        let mut r = BuildingAggregation {
            reference_latitude: 43.7384,
            min_scale_denominator: Some(95_000.),
            ..BuildingAggregation::default()
        };
        assert!(r.active(12));
        assert!(!r.active(13));
        r.min_scale_denominator = Some(100_000.);
        assert!(!r.active(12));
        assert!(r.active(11));
    }
}

#[cfg(test)]
mod seam_test {
    use super::*;
    #[test]
    fn grid_phase_identical_across_a_seam() {
        let rule = BuildingAggregation::default();
        let make = |shift: f64| {
            let mut g = Grid::new(&rule, 1.);
            for [x, y, w, h] in [
                [250.1, 10.1, 4., 4.],
                [256.1, 10.1, 4., 4.],
                [250.1, 16.1, 4., 4.],
            ] {
                let a = x - shift;
                g.triangle([[a, y], [a + w, y], [a, y + h]], false).unwrap();
                g.triangle([[a + w, y], [a + w, y + h], [a, y + h]], false)
                    .unwrap();
            }
            g.line_barrier([255.5 - shift, 0.], [255.5 - shift, 30.], 1.)
                .unwrap();
            let m = g.close();
            (g, m)
        };
        let (left, l) = make(0.);
        let (right, r) = make(256.);
        let (reference, w) = make(128.);
        let at = |g: &Grid, m: &[u8], x: i32, y: i32| {
            m[(y + g.offset) as usize * g.n + (x + g.offset) as usize]
        };
        for y in 0..30 {
            for x in 244..268 {
                let side = if x < 256 {
                    at(&left, &l, x, y)
                } else {
                    at(&right, &r, x - 256, y)
                };
                assert_eq!(side, at(&reference, &w, x - 128, y), "{x},{y}");
            }
        }
    }
}
