//! Bounded, deterministic, whole-feature cartographic generalization.
//! All distances are in XYZ pixels converted once to EPSG:3857 metres; no
//! tile-local clipping or iteration order affects a simplification decision.
use crate::tile::{ORIGIN, SIZE};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Generalization {
    pub max_zoom: u8,
    pub line_tolerance_px: f64,
    /// Suppress features with a world-projected bounding rectangle smaller than this area.
    pub min_polygon_bbox_px2: f64,
    /// Suppress lines whose bounding rectangle diagonal is smaller than this size.
    pub min_line_extent_px: f64,
    /// At most one existing point per globally anchored square. Zero disables thinning.
    pub point_cell_px: f64,
    /// For standalone simple polygons only; never use approximate simplification on a coverage.
    pub polygon_tolerance_px: f64,
    pub aggregate_buildings: bool,
}
impl Default for Generalization {
    fn default() -> Self {
        Self {
            max_zoom: 13,
            line_tolerance_px: 0.5,
            min_polygon_bbox_px2: 0.,
            min_line_extent_px: 0.,
            point_cell_px: 0.,
            polygon_tolerance_px: 0.,
            aggregate_buildings: true,
        }
    }
}
impl Generalization {
    pub fn validate(&self) -> Result<()> {
        if self.max_zoom > crate::tile::MAX_ZOOM
            || [
                (self.line_tolerance_px, 3.),
                (self.min_polygon_bbox_px2, 64.),
                (self.min_line_extent_px, 16.),
                (self.point_cell_px, 32.),
                (self.polygon_tolerance_px, 2.),
            ]
            .into_iter()
            .any(|(v, max)| !v.is_finite() || !(0. ..=max).contains(&v))
            || (self.point_cell_px > 0. && self.point_cell_px < 2.)
        {
            bail!("invalid generalization zoom or pixel thresholds");
        }
        Ok(())
    }
}
pub fn metres_per_px(z: u8) -> f64 {
    2. * ORIGIN / (1u32 << z) as f64 / SIZE as f64
}
pub fn point_cell(p: [f64; 2], z: u8, size: f64) -> (i64, i64) {
    let scale = metres_per_px(z) * size;
    (
        ((p[0] + ORIGIN) / scale).floor() as i64,
        ((ORIGIN - p[1]) / scale).floor() as i64,
    )
}
fn distance_sq(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let d = dx * dx + dy * dy;
    let t = if d == 0. {
        0.
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / d).clamp(0., 1.)
    };
    (p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)
}
/// Iterative Douglas-Peucker. Check work is capped by input size, independent
/// of neighboring tiles/features. Pathological cases fall back exactly.
pub fn simplify_line(points: &[[f64; 2]], tolerance: f64) -> Cow<'_, [[f64; 2]]> {
    if points.len() <= 2 || tolerance <= 0. || !tolerance.is_finite() {
        return Cow::Borrowed(points);
    }
    let last = points.len() - 1;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[last] = true;
    let mut stack = vec![(0, last)];
    let mut budget = points.len().saturating_mul(32).min(1_000_000);
    let limit = tolerance * tolerance;
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let count = b - a - 1;
        if count > budget {
            return Cow::Borrowed(points);
        }
        budget -= count;
        let mut farthest = (a, limit);
        for k in a + 1..b {
            let d = distance_sq(points[k], points[a], points[b]);
            if d > farthest.1 {
                farthest = (k, d);
            }
        }
        let k = farthest.0;
        if k != a {
            keep[k] = true;
            stack.push((a, k));
            stack.push((k, b));
        }
    }
    if keep.iter().all(|v| *v) {
        return Cow::Borrowed(points);
    }
    let out: Vec<_> = points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect();
    // A closed path reduced to fewer than 3 distinct positions is unusable.
    if points.first() == points.last()
        && (out.len() < 4 || out[..out.len() - 1].windows(2).any(|p| p[0] == p[1]))
    {
        return Cow::Borrowed(points);
    }
    Cow::Owned(out)
}
fn orient(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn box_contains(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> bool {
    (0..2).all(|i| p[i] >= a[i].min(b[i]) && p[i] <= a[i].max(b[i]))
}
fn intersects(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let x = orient(a, b, c);
    let y = orient(a, b, d);
    let u = orient(c, d, a);
    let v = orient(c, d, b);
    ((x > 0. && y < 0. || x < 0. && y > 0.) && (u > 0. && v < 0. || u < 0. && v > 0.))
        || (x == 0. && box_contains(a, b, c))
        || (y == 0. && box_contains(a, b, d))
        || (u == 0. && box_contains(c, d, a))
        || (v == 0. && box_contains(c, d, b))
}
fn signed_area(ring: &[[f64; 2]]) -> f64 {
    let Some(o) = ring.first().copied() else {
        return 0.;
    };
    ring.windows(2).map(|p| orient(o, p[0], p[1])).sum::<f64>() / 2.
}
fn simple_ring(ring: &[[f64; 2]]) -> bool {
    if ring.len() < 4 || ring.first() != ring.last() || ring.len() > 257 || signed_area(ring) == 0.
    {
        return false;
    }
    let n = ring.len() - 1;
    for i in 0..n {
        let a = ring[i];
        let b = ring[i + 1];
        if a == b {
            return false;
        }
        let c = ring[(i + 2) % n];
        // Adjacent edges may share their one endpoint, never overlap/backtrack.
        if orient(a, b, c) == 0. && (box_contains(a, b, c) || box_contains(b, c, a)) {
            return false;
        }
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if intersects(a, b, ring[j], ring[j + 1]) {
                return false;
            }
        }
    }
    true
}
/// Deliberately opt-in: only short, hole-free, independently styled simple
/// polygon rings. Preserve orientation, >=90% area, and ring simplicity.
/// Coverage/shared-boundary polygons must leave tolerance zero (the default).
pub fn simplify_polygon(rings: &[Vec<[f64; 2]>], tolerance: f64) -> Option<Vec<[f64; 2]>> {
    if tolerance <= 0. || rings.len() != 1 {
        return None;
    }
    let ring = &rings[0];
    if !simple_ring(ring) {
        return None;
    }
    let Cow::Owned(reduced) = simplify_line(ring, tolerance) else {
        return None;
    };
    if !simple_ring(&reduced) {
        return None;
    }
    let before = signed_area(ring);
    let after = signed_area(&reduced);
    if before.signum() != after.signum() || ((after - before) / before).abs() > 0.1 {
        return None;
    }
    Some(reduced)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_simplification_preserves_turns_and_endpoints() {
        let p = [
            [0., 0.],
            [1., 0.04],
            [2., 0.],
            [3., 5.],
            [4., 5.04],
            [5., 5.],
        ];
        let got = simplify_line(&p, 0.1);
        assert_eq!(&*got, &[[0., 0.], [2., 0.], [3., 5.], [5., 5.]]);
        assert_eq!(&*simplify_line(&p, 0.), &p);
    }
    #[test]
    fn polygon_holes_invalid_and_degenerate_are_untouched() {
        let p = vec![[0., 0.], [2., 0.03], [4., 0.], [4., 4.], [0., 4.], [0., 0.]];
        let r = simplify_polygon(&[p.clone()], 0.1).unwrap();
        assert_eq!(r.len(), 5);
        assert!(simple_ring(&r));
        assert!(simplify_polygon(
            &[p.clone(), vec![[1., 1.], [2., 1.], [2., 2.], [1., 1.]]],
            0.1
        )
        .is_none());
        assert!(simplify_polygon(&[p], 10.).is_none());
        assert!(simplify_polygon(
            &[vec![[0., 0.], [3., 3.], [0., 3.], [3., 0.], [0., 0.]]],
            0.1
        )
        .is_none());
    }
    #[test]
    fn rejects_unbounded_configuration() {
        let mut g = Generalization::default();
        assert!(g.validate().is_ok());
        g.point_cell_px = 1.;
        assert!(g.validate().is_err());
        g.point_cell_px = f64::NAN;
        assert!(g.validate().is_err());
    }
}
