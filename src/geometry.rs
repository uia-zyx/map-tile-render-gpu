use crate::tile::{project, Tile, SIZE};
use anyhow::{bail, Result};
use geojson::{GeoJson, Geometry, Value};
use rstar::{RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub fill: [f32; 4],
    pub stroke: [f32; 4],
    pub width: f64,
    pub point: [f32; 4],
    pub radius: f64,
    pub generalize: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            fill: [0.18, 0.55, 0.39, 0.85],
            stroke: [0.10, 0.27, 0.21, 1.],
            width: 1.6,
            point: [0.95, 0.58, 0.20, 1.],
            radius: 5.,
            generalize: true,
        }
    }
}
impl Style {
    pub fn validate(&self) -> Result<()> {
        for c in self.fill.into_iter().chain(self.stroke).chain(self.point) {
            if !c.is_finite() || !(0.0..=1.0).contains(&c) {
                bail!("RGBA components must be in [0,1]")
            }
        }
        if !self.width.is_finite()
            || !(0.0..=64.0).contains(&self.width)
            || !self.radius.is_finite()
            || !(0.0..=64.0).contains(&self.radius)
        {
            bail!("style widths/radii must be 0..64 px")
        }
        Ok(())
    }
}
#[derive(Debug)]
enum Shape {
    Point([f64; 2]),
    Line(Vec<[f64; 2]>),
    Polygon {
        rings: Vec<Vec<[f64; 2]>>,
        tri: Vec<[f64; 2]>,
    },
}
#[derive(Debug)]
struct Item {
    order: usize,
    building: bool,
    shape: Shape,
    bounds: AABB<[f64; 2]>,
}
impl RTreeObject for Item {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}
pub struct Scene {
    tree: RTree<Item>,
}
const MAX_VERTICES: usize = 4_000_000;
impl Scene {
    pub fn new(json: GeoJson) -> Result<Self> {
        let mut shapes = Vec::new();
        let mut flags = Vec::new();
        let mut push = |g: Geometry, building: bool| -> Result<()> {
            let begin = shapes.len();
            add(g, &mut shapes)?;
            flags.extend(std::iter::repeat_n(building, shapes.len() - begin));
            Ok(())
        };
        let is_building = |f: &geojson::Feature| {
            f.properties
                .as_ref()
                .and_then(|p| p.get("building"))
                .is_some_and(|v| match v {
                    serde_json::Value::Bool(b) => *b,
                    serde_json::Value::String(s) => s != "no" && s != "",
                    _ => false,
                })
        };
        match json {
            GeoJson::Geometry(g) => push(g, false)?,
            GeoJson::Feature(f) => {
                let b = is_building(&f);
                if let Some(g) = f.geometry {
                    push(g, b)?
                }
            }
            GeoJson::FeatureCollection(fc) => {
                for f in fc.features {
                    let b = is_building(&f);
                    if let Some(g) = f.geometry {
                        push(g, b)?
                    }
                }
            }
        }
        let mut count = 0usize;
        let mut items = Vec::with_capacity(shapes.len());
        for (order, (shape, building)) in shapes.into_iter().zip(flags).enumerate() {
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            let mut visit = |p: &[f64; 2]| {
                count += 1;
                for i in 0..2 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            };
            match &shape {
                Shape::Point(p) => visit(p),
                Shape::Line(l) => l.iter().for_each(&mut visit),
                Shape::Polygon { rings, .. } => rings.iter().flatten().for_each(&mut visit),
            }
            if count > MAX_VERTICES {
                bail!("source has too many vertices")
            }
            if lo[0].is_finite() {
                items.push(Item {
                    order,
                    building,
                    shape,
                    bounds: AABB::from_corners(lo, hi),
                })
            }
        }
        Ok(Self {
            tree: RTree::bulk_load(items),
        })
    }
    pub fn vertices(&self, tile: Tile, style: &Style) -> Result<Vec<Vertex>> {
        let [a, b, c, d] = tile.padded_bounds(style.radius.max(style.width / 2.) + 6.);
        let mut items: Vec<_> = self
            .tree
            .locate_in_envelope_intersecting(&AABB::from_corners([a, b], [c, d]))
            .collect();
        items.sort_unstable_by_key(|i| i.order);
        let mut mesh = Vec::new();
        // Global pixel-aligned 4px cells avoid grouping across tile boundaries.
        // Only tagged, individually tiny buildings are eligible; isolated ones keep their geometry.
        let mut groups = std::collections::BTreeMap::<(i64, i64), Vec<(&Item, [f64; 4])>>::new();
        let mut grouped = std::collections::HashSet::new();
        if style.generalize && tile.z <= 13 {
            for item in &items {
                if !item.building || !matches!(&item.shape, Shape::Polygon { .. }) {
                    continue;
                }
                let lo = tile.pixel(item.bounds.lower());
                let hi = tile.pixel(item.bounds.upper());
                let b = [lo[0], hi[1], hi[0], lo[1]];
                if b[2] - b[0] > 2.5 || b[3] - b[1] > 2.5 {
                    continue;
                }
                let cx = ((b[0] + b[2]) / 2. + tile.x as f64 * SIZE as f64) / 4.;
                let cy = ((b[1] + b[3]) / 2. + tile.y as f64 * SIZE as f64) / 4.;
                groups
                    .entry((cx.floor() as i64, cy.floor() as i64))
                    .or_default()
                    .push((item, b));
            }
            for group in groups.values() {
                if group.len() < 2 {
                    continue;
                }
                let bounds = group.iter().fold(
                    [
                        f64::INFINITY,
                        f64::INFINITY,
                        f64::NEG_INFINITY,
                        f64::NEG_INFINITY,
                    ],
                    |acc, (_, b)| {
                        [
                            acc[0].min(b[0]),
                            acc[1].min(b[1]),
                            acc[2].max(b[2]),
                            acc[3].max(b[3]),
                        ]
                    },
                );
                if bounds[2] - bounds[0] > 5. || bounds[3] - bounds[1] > 5. {
                    continue;
                }
                for (i, _) in group {
                    grouped.insert(i.order);
                }
                let [a, b, c, d] = bounds;
                if style.fill[3] > 0. {
                    triangle(&mut mesh, [a, b], [c, b], [a, d], style.fill);
                    triangle(&mut mesh, [c, b], [c, d], [a, d], style.fill);
                }
            }
        }
        for item in items {
            if grouped.contains(&item.order) {
                continue;
            }
            match &item.shape {
                Shape::Point(p) => circle(&mut mesh, tile.pixel(*p), style.radius, style.point),
                Shape::Line(l) => {
                    if style.generalize && l.len() > 3 {
                        let mut reduced = Vec::with_capacity(l.len());
                        for (i, p) in l.iter().enumerate() {
                            if reduced.last().is_none_or(|last| {
                                let a = tile.pixel(*last);
                                let b = tile.pixel(*p);
                                (a[0] - b[0]).hypot(a[1] - b[1]) >= 0.5
                            }) || i == l.len() - 1
                            {
                                reduced.push(*p)
                            }
                        }
                        line(&mut mesh, &reduced, tile, style);
                    } else {
                        line(&mut mesh, l, tile, style)
                    }
                }
                Shape::Polygon { rings, tri } => {
                    if style.fill[3] > 0. {
                        for q in tri.chunks_exact(3) {
                            clipped_triangle(
                                &mut mesh,
                                tile.pixel(q[0]),
                                tile.pixel(q[1]),
                                tile.pixel(q[2]),
                                style.fill,
                            )
                        }
                    }
                    for ring in rings {
                        line(&mut mesh, ring, tile, style)
                    }
                }
            }
            if mesh.len() > MAX_VERTICES {
                bail!("tile exceeds vertex budget")
            }
        }
        Ok(mesh)
    }
}
fn coords(c: &[Vec<f64>]) -> Result<Vec<[f64; 2]>> {
    c.iter().map(|p| project(p)).collect()
}
fn polygon(r: &[Vec<Vec<f64>>]) -> Result<Shape> {
    let mut rings = Vec::new();
    let mut flat = Vec::new();
    let mut holes = Vec::new();
    let mut pts = Vec::new();
    if r.is_empty() {
        bail!("polygon outer ring missing")
    }
    for ring in r {
        let mut p = coords(ring)?;
        if p.len() < 4 || p.first() != p.last() {
            bail!("invalid polygon ring")
        }
        p.pop();
        if !pts.is_empty() {
            holes.push(pts.len())
        }
        for q in &p {
            flat.extend_from_slice(q);
            pts.push(*q)
        }
        p.push(p[0]);
        rings.push(p);
    }
    let indices =
        earcutr::earcut(&flat, &holes, 2).map_err(|e| anyhow::anyhow!("invalid polygon: {e:?}"))?;
    let tri = indices.into_iter().map(|i| pts[i]).collect();
    Ok(Shape::Polygon { rings, tri })
}
fn add(g: Geometry, s: &mut Vec<Shape>) -> Result<()> {
    match g.value {
        Value::Point(p) => s.push(Shape::Point(project(&p)?)),
        Value::MultiPoint(ps) => {
            for p in ps {
                s.push(Shape::Point(project(&p)?))
            }
        }
        Value::LineString(l) => s.push(Shape::Line(coords(&l)?)),
        Value::MultiLineString(ls) => {
            for l in ls {
                s.push(Shape::Line(coords(&l)?))
            }
        }
        Value::Polygon(p) => s.push(polygon(&p)?),
        Value::MultiPolygon(ps) => {
            for p in ps {
                s.push(polygon(&p)?)
            }
        }
        Value::GeometryCollection(gs) => {
            for g in gs {
                add(g, s)?
            }
        }
    }
    Ok(())
}
fn v(p: [f64; 2], color: [f32; 4]) -> Vertex {
    Vertex {
        pos: [
            (p[0] / SIZE as f64 * 2. - 1.) as f32,
            (1. - p[1] / SIZE as f64 * 2.) as f32,
        ],
        color,
    }
}
fn triangle(out: &mut Vec<Vertex>, a: [f64; 2], b: [f64; 2], c: [f64; 2], color: [f32; 4]) {
    out.extend([v(a, color), v(b, color), v(c, color)])
}
// Clip large polygon triangles in f64 before converting to the GPU's f32 clip coordinates.
fn clipped_triangle(out: &mut Vec<Vertex>, a: [f64; 2], b: [f64; 2], c: [f64; 2], color: [f32; 4]) {
    let max = SIZE as f64;
    if [a, b, c]
        .iter()
        .all(|p| p[0] >= 0. && p[0] <= max && p[1] >= 0. && p[1] <= max)
    {
        triangle(out, a, b, c, color);
        return;
    }
    let mut poly = vec![a, b, c];
    let mut temp = Vec::with_capacity(8);
    for (axis, limit, increasing) in [
        (0, 0., true),
        (0, max, false),
        (1, 0., true),
        (1, max, false),
    ] {
        if poly.is_empty() {
            return;
        }
        let inside = |p: [f64; 2]| {
            if increasing {
                p[axis] >= limit
            } else {
                p[axis] <= limit
            }
        };
        let mut last = *poly.last().unwrap();
        for current in poly.iter().copied() {
            if inside(last) != inside(current) {
                let t = (limit - last[axis]) / (current[axis] - last[axis]);
                let mut p = [
                    last[0] + t * (current[0] - last[0]),
                    last[1] + t * (current[1] - last[1]),
                ];
                p[axis] = limit;
                temp.push(p);
            }
            if inside(current) {
                temp.push(current)
            }
            last = current;
        }
        std::mem::swap(&mut poly, &mut temp);
        temp.clear();
    }
    for i in 1..poly.len().saturating_sub(1) {
        triangle(out, poly[0], poly[i], poly[i + 1], color)
    }
}
fn circle(out: &mut Vec<Vertex>, p: [f64; 2], r: f64, color: [f32; 4]) {
    if r <= 0.
        || color[3] <= 0.
        || p[0] < -r
        || p[1] < -r
        || p[0] > SIZE as f64 + r
        || p[1] > SIZE as f64 + r
    {
        return;
    }
    for i in 0..16 {
        let a = i as f64 * std::f64::consts::TAU / 16.;
        let b = (i + 1) as f64 * std::f64::consts::TAU / 16.;
        triangle(
            out,
            p,
            [p[0] + r * a.cos(), p[1] + r * a.sin()],
            [p[0] + r * b.cos(), p[1] + r * b.sin()],
            color,
        )
    }
}
// Liang-Barsky clips very long line segments before conversion to f32.
fn clip(mut a: [f64; 2], mut b: [f64; 2], pad: f64) -> Option<([f64; 2], [f64; 2])> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let mut lo: f64 = 0.;
    let mut hi: f64 = 1.;
    for (p, q) in [
        (-dx, a[0] + pad),
        (dx, SIZE as f64 + pad - a[0]),
        (-dy, a[1] + pad),
        (dy, SIZE as f64 + pad - a[1]),
    ] {
        if p == 0. {
            if q < 0. {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0. {
                lo = lo.max(t)
            } else {
                hi = hi.min(t)
            }
            if lo > hi {
                return None;
            }
        }
    }
    b = [a[0] + hi * dx, a[1] + hi * dy];
    a = [a[0] + lo * dx, a[1] + lo * dy];
    Some((a, b))
}
fn line(out: &mut Vec<Vertex>, p: &[[f64; 2]], tile: Tile, s: &Style) {
    if s.width <= 0. || s.stroke[3] <= 0. {
        return;
    }
    let r = s.width / 2.;
    for seg in p.windows(2) {
        if let Some((a, b)) = clip(tile.pixel(seg[0]), tile.pixel(seg[1]), r + 1.) {
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let d = dx.hypot(dy);
            if d < 1e-9 {
                continue;
            }
            let n = [-dy * r / d, dx * r / d];
            let al = [a[0] + n[0], a[1] + n[1]];
            let ar = [a[0] - n[0], a[1] - n[1]];
            let bl = [b[0] + n[0], b[1] + n[1]];
            let br = [b[0] - n[0], b[1] - n[1]];
            triangle(out, al, ar, bl, s.stroke);
            triangle(out, ar, br, bl, s.stroke);
        }
    }
    for p in p {
        circle(out, tile.pixel(*p), r, s.stroke)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offscreen_empty() {
        let j = r#"{"type":"Point","coordinates":[10,10]}"#.parse().unwrap();
        let s = Scene::new(j).unwrap();
        assert!(s
            .vertices(Tile::new(10, 0, 0).unwrap(), &Style::default())
            .unwrap()
            .is_empty());
    }
    #[test]
    fn triangle_polygon_hole() {
        let j=r#"{"type":"Polygon","coordinates":[[[-10,-10],[10,-10],[10,10],[-10,10],[-10,-10]],[[-5,-5],[-5,5],[5,5],[5,-5],[-5,-5]]]}"#.parse().unwrap();
        let s = Scene::new(j).unwrap();
        let style = Style {
            width: 0.,
            ..Style::default()
        };
        assert_eq!(
            s.vertices(Tile::new(0, 0, 0).unwrap(), &style)
                .unwrap()
                .len(),
            24
        );
    }
}
