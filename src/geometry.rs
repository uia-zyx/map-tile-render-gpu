pub use crate::labels::LabelStyle;
use crate::labels::{self, Candidate, Placement, TextLayout, LABEL_QUERY_PADDING, MAX_CANDIDATES};
use crate::tile::{project, Tile, SIZE};
use anyhow::{bail, Result};
use geojson::{GeoJson, Geometry, Value};
use rstar::{RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<LabelStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<[f64; 2]>,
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
            label: None,
            dash: None,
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
        if let Some(label) = &self.label {
            label.validate()?;
        }
        if self.dash.is_some_and(|d| {
            d.into_iter()
                .any(|v| !v.is_finite() || !(0.5..=256.).contains(&v))
        }) {
            bail!("dash on/off lengths must be 0.5..256 px");
        }
        Ok(())
    }
    /// Source-query halo must match the renderer's label collision neighborhood.
    pub fn query_padding(&self) -> f64 {
        if self.label.is_some() {
            LABEL_QUERY_PADDING
        } else {
            self.radius.max(self.width / 2.) + 6.
        }
    }
    pub fn query_padding_for_zoom(&self, z: u8) -> f64 {
        if self.label.as_ref().is_some_and(|s| s.active(z)) {
            LABEL_QUERY_PADDING
        } else {
            self.radius.max(self.width / 2.) + 6.
        }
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
    properties: Arc<geojson::JsonObject>,
    stable_key: u64,
    polygon_anchor: Option<[f64; 2]>,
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
        let mut push =
            |g: Geometry, building: bool, properties: geojson::JsonObject| -> Result<()> {
                let begin = shapes.len();
                add(g, &mut shapes)?;
                flags.extend(std::iter::repeat_n(
                    (building, Arc::new(properties)),
                    shapes.len() - begin,
                ));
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
            GeoJson::Geometry(g) => push(g, false, geojson::JsonObject::new())?,
            GeoJson::Feature(f) => {
                let b = is_building(&f);
                if let Some(g) = f.geometry {
                    push(g, b, f.properties.unwrap_or_default())?
                }
            }
            GeoJson::FeatureCollection(fc) => {
                for f in fc.features {
                    let b = is_building(&f);
                    if let Some(g) = f.geometry {
                        push(g, b, f.properties.unwrap_or_default())?
                    }
                }
            }
        }
        let mut count = 0usize;
        let mut items = Vec::with_capacity(shapes.len());
        for (order, (shape, (building, properties))) in shapes.into_iter().zip(flags).enumerate() {
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            let mut stable_key = 0xcbf29ce484222325u64;
            let mut visit = |p: &[f64; 2]| {
                count += 1;
                for v in p {
                    stable_key = hash_bytes(stable_key, &v.to_bits().to_le_bytes());
                }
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
                let polygon_anchor = match &shape {
                    Shape::Polygon { rings, tri } => interior_centroid(rings, tri),
                    _ => None,
                };
                items.push(Item {
                    order,
                    building,
                    shape,
                    bounds: AABB::from_corners(lo, hi),
                    properties,
                    stable_key,
                    polygon_anchor,
                })
            }
        }
        Ok(Self {
            tree: RTree::bulk_load(items),
        })
    }
    pub fn vertices(&self, tile: Tile, style: &Style) -> Result<Vec<Vertex>> {
        style.validate()?;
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
                    if style.generalize && style.dash.is_none() && l.len() > 3 {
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
    /// Composite glyphs onto a straight-RGBA CPU or GPU tile. Both
    /// backends share exactly the same label placement/rasterizer.
    pub fn paint_labels(&self, tile: Tile, style: &Style, rgba: &mut [u8]) -> Result<usize> {
        let Some(s) = style.label.as_ref().filter(|s| s.active(tile.z)) else {
            return Ok(0);
        };
        s.validate()?;
        let candidates = self.label_candidates(tile, style)?;
        labels::paint_candidates(
            candidates,
            s,
            labels::tile_origin(tile),
            SIZE as usize,
            SIZE as usize,
            rgba,
        )
    }
    fn label_candidates(&self, tile: Tile, style: &Style) -> Result<Vec<Candidate>> {
        let Some(s) = style.label.as_ref().filter(|s| s.active(tile.z)) else {
            return Ok(Vec::new());
        };
        let [a, b, c, d] = tile.padded_bounds(LABEL_QUERY_PADDING);
        let bounds = AABB::from_corners([a, b], [c, d]);
        let search = labels::tile_search_rect(tile);
        let mut candidates = Vec::new();
        // Keep only a tile-local bounded layout cache. Layout doesn't depend
        // on which tile was requested; shared multiparts reuse text metrics.
        let mut layouts = BTreeMap::<String, Option<Arc<TextLayout>>>::new();
        let mut inspected = 0usize;
        for item in self.tree.locate_in_envelope_intersecting(&bounds) {
            inspected += 1;
            if inspected > 100_000 {
                bail!("label feature budget exceeded");
            }
            let kind = match &item.shape {
                Shape::Point(_) => Placement::Point,
                Shape::Line(_) => Placement::Line,
                Shape::Polygon { .. } => Placement::Polygon,
            };
            if s.placement != Placement::Auto && s.placement != kind {
                continue;
            }
            let Some(text) = item.properties.get(&s.field).and_then(|v| s.text(v)) else {
                continue;
            };
            if !layouts.contains_key(&text) {
                if layouts.len() >= MAX_CANDIDATES {
                    bail!("label text budget exceeded");
                }
                layouts.insert(
                    text.clone(),
                    TextLayout::new(&text, s.size, s.halo_width)?.map(Arc::new),
                );
            }
            let Some(layout) = layouts[&text].clone() else {
                continue;
            };
            let priority = s
                .priority_field
                .as_ref()
                .and_then(|key| item.properties.get(key))
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .unwrap_or(0.);
            let key = hash_bytes(item.stable_key, text.as_bytes());
            let mut add = |anchor: [f64; 2], angle: f64, part: u64| -> Result<()> {
                if labels::point_in_rect(anchor, search) {
                    if candidates.len() >= MAX_CANDIDATES {
                        bail!("label candidate budget exceeded");
                    }
                    candidates.push(Candidate::new(
                        anchor,
                        angle,
                        text.clone(),
                        priority,
                        hash_bytes(key, &part.to_le_bytes()),
                        layout.clone(),
                    ));
                }
                Ok(())
            };
            match &item.shape {
                Shape::Point(p) => {
                    let mut p = labels::world_pixel(tile.z, *p);
                    p[1] -= style.radius + 3. + layout.height as f64 / 2.;
                    add(p, 0., 0)?;
                }
                Shape::Polygon { .. } => {
                    if let Some(p) = item.polygon_anchor {
                        add(labels::world_pixel(tile.z, p), 0., 0)?;
                    }
                }
                Shape::Line(points) => {
                    line_label_anchors(
                        points,
                        tile.z,
                        search,
                        layout.width as f64,
                        s.repeat_distance,
                        &mut add,
                    )?;
                }
            }
        }
        Ok(candidates)
    }
}
fn hash_bytes(mut key: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        key = (key ^ *b as u64).wrapping_mul(0x100000001b3);
    }
    key
}
fn interior_centroid(rings: &[Vec<[f64; 2]>], tri: &[[f64; 2]]) -> Option<[f64; 2]> {
    // Use a translated origin to preserve sub-metre precision in EPSG:3857.
    let origin = *tri.first()?;
    let mut total = 0.;
    let mut sum = [0., 0.];
    let mut best = (0., origin);
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    for t in tri.chunks_exact(3) {
        let area = cross(t[0], t[1], t[2]).abs();
        if area <= 0. {
            continue;
        }
        let center = [
            (t[0][0] + t[1][0] + t[2][0]) / 3.,
            (t[0][1] + t[1][1] + t[2][1]) / 3.,
        ];
        if area > best.0 {
            best = (area, center);
        }
        sum[0] += (center[0] - origin[0]) * area;
        sum[1] += (center[1] - origin[1]) * area;
        total += area;
    }
    if total <= 0. {
        return None;
    }
    let center = [origin[0] + sum[0] / total, origin[1] + sum[1] / total];
    // Centroid of a concave shape or a polygon with holes can be outside.
    // The existing earcut triangles represent the real filled interior.
    let contains = |ring: &[[f64; 2]]| {
        let mut inside = false;
        for seg in ring.windows(2) {
            let a = seg[0];
            let b = seg[1];
            if (a[1] > center[1]) != (b[1] > center[1])
                && center[0] < (b[0] - a[0]) * (center[1] - a[1]) / (b[1] - a[1]) + a[0]
            {
                inside = !inside;
            }
        }
        inside
    };
    let inside =
        rings.first().is_some_and(|r| contains(r)) && !rings.iter().skip(1).any(|r| contains(r));
    Some(if inside { center } else { best.1 })
}
fn clip_rect(a: [f64; 2], b: [f64; 2], r: [f64; 4]) -> Option<(f64, f64)> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let (mut lo, mut hi): (f64, f64) = (0., 1.);
    for (p, q) in [
        (-dx, a[0] - r[0]),
        (dx, r[2] - a[0]),
        (-dy, a[1] - r[1]),
        (dy, r[3] - a[1]),
    ] {
        if p == 0. {
            if q < 0. {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0. {
                lo = lo.max(t);
            } else {
                hi = hi.min(t);
            }
            if lo > hi {
                return None;
            }
        }
    }
    Some((lo, hi))
}
fn line_label_anchors<F>(
    points: &[[f64; 2]],
    z: u8,
    search: [f64; 4],
    text_width: f64,
    repeat: f64,
    add: &mut F,
) -> Result<()>
where
    F: FnMut([f64; 2], f64, u64) -> Result<()>,
{
    let length = |p: &[[f64; 2]]| {
        let a = labels::world_pixel(z, p[0]);
        let b = labels::world_pixel(z, p[1]);
        (b[0] - a[0]).hypot(b[1] - a[1])
    };
    let total = points.windows(2).map(length).sum::<f64>();
    if total < text_width + 8. {
        return Ok(());
    }
    let spacing = repeat.max(text_width + 16.);
    let repeated = repeat > 0. && total > spacing * 1.25;
    // Fixed phase from the full feature, not from its clipped tile portion.
    let first = if repeated { spacing * 0.5 } else { total * 0.5 };
    let mut distance = 0.;
    for seg in points.windows(2) {
        let a = labels::world_pixel(z, seg[0]);
        let b = labels::world_pixel(z, seg[1]);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let d = dx.hypot(dy);
        if d < 1e-8 {
            continue;
        }
        if let Some((lo, hi)) = clip_rect(a, b, search) {
            let begin = distance + lo * d;
            let end = distance + hi * d;
            let (mut n, last) = if repeated {
                (
                    ((begin - first) / spacing).ceil().max(0.) as u64,
                    ((end - first) / spacing).floor().max(-1.) as i64,
                )
            } else {
                (0, 0)
            };
            let mut angle = dy.atan2(dx);
            if angle > std::f64::consts::FRAC_PI_2 {
                angle -= std::f64::consts::PI;
            }
            if angle < -std::f64::consts::FRAC_PI_2 {
                angle += std::f64::consts::PI;
            }
            while (n as i64) <= last {
                let t = if repeated {
                    first + n as f64 * spacing
                } else {
                    first
                };
                // Half-open segments ensure a repeated anchor at a vertex is
                // emitted once, with always the same tangent.
                if t >= begin
                    && t <= end
                    && t >= distance
                    && t < distance + d
                    && t + text_width / 2. < total
                    && t > text_width / 2.
                {
                    let u = (t - distance) / d;
                    add([a[0] + u * dx, a[1] + u * dy], angle, n)?;
                }
                n += 1;
                if !repeated {
                    break;
                }
            }
        }
        distance += d;
    }
    Ok(())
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
    if let Some(dash) = s.dash {
        dashed_line(out, p, tile, s, dash);
        return;
    }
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
fn dashed_line(out: &mut Vec<Vertex>, p: &[[f64; 2]], tile: Tile, s: &Style, dash: [f64; 2]) {
    let r = s.width / 2.;
    let period = dash[0] + dash[1];
    let origin = labels::tile_origin(tile);
    let search = [-r - 1., -r - 1., SIZE as f64 + r + 1., SIZE as f64 + r + 1.];
    let mut distance = 0.;
    for seg in p.windows(2) {
        let to_local = |p| {
            let p = labels::world_pixel(tile.z, p);
            [p[0] - origin[0], p[1] - origin[1]]
        };
        let a = to_local(seg[0]);
        let b = to_local(seg[1]);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let length = dx.hypot(dy);
        if length < 1e-8 {
            continue;
        }
        if let Some((lo, hi)) = clip_rect(a, b, search) {
            let mut t = lo * length;
            let end = hi * length;
            let n = [-dy * r / length, dx * r / length];
            while t < end - 1e-7 {
                let phase = (distance + t).rem_euclid(period);
                let on = phase < dash[0];
                let remain = if on { dash[0] - phase } else { period - phase };
                let stop = (t + remain.max(1e-7)).min(end);
                if on {
                    let at = |s: f64| [a[0] + dx * s / length, a[1] + dy * s / length];
                    let aa = at(t);
                    let bb = at(stop);
                    let al = [aa[0] + n[0], aa[1] + n[1]];
                    let ar = [aa[0] - n[0], aa[1] - n[1]];
                    let bl = [bb[0] + n[0], bb[1] + n[1]];
                    let br = [bb[0] - n[0], bb[1] - n[1]];
                    triangle(out, al, ar, bl, s.stroke);
                    triangle(out, ar, br, bl, s.stroke);
                }
                t = stop;
                // The caller subsequently reports the existing mesh budget.
                if out.len() > MAX_VERTICES {
                    return;
                }
            }
        }
        distance += length;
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

#[cfg(test)]
mod label_seam_tests {
    use super::*;
    use crate::{
        gpu::cpu,
        tile::{unproject, ORIGIN},
    };
    use serde_json::json;
    const Z: u8 = 8;
    const BOUNDARY: f64 = 128. * 256.;
    const Y: f64 = 100. * 256. + 128.;
    fn ll(x: f64, y: f64) -> [f64; 2] {
        let scale = 2. * ORIGIN / ((1u64 << Z) as f64 * 256.);
        unproject([x * scale - ORIGIN, ORIGIN - y * scale])
    }
    fn scene(features: Vec<serde_json::Value>) -> Scene {
        Scene::new(
            json!({"type":"FeatureCollection","features":features})
                .to_string()
                .parse()
                .unwrap(),
        )
        .unwrap()
    }
    fn point(x: f64, y: f64, name: &str, priority: i32) -> serde_json::Value {
        json!({"type":"Feature","geometry":{"type":"Point","coordinates":ll(x,y)},"properties":{"name":name,"priority":priority}})
    }
    fn style() -> Style {
        Style {
            fill: [0.; 4],
            stroke: [0.; 4],
            point: [0.; 4],
            radius: 0.,
            width: 0.,
            label: Some(LabelStyle {
                priority_field: Some("priority".into()),
                ..LabelStyle::default()
            }),
            ..Style::default()
        }
    }
    fn tiles() -> (Tile, Tile) {
        (
            Tile::new(Z, 127, 100).unwrap(),
            Tile::new(Z, 128, 100).unwrap(),
        )
    }
    fn render(s: &Scene, tile: Tile, style: &Style) -> Vec<u8> {
        let mut rgba = cpu(&s.vertices(tile, style).unwrap());
        s.paint_labels(tile, style, &mut rgba).unwrap();
        rgba
    }
    fn stitched(s: &Scene, style: &Style) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let (left, right) = tiles();
        let a = render(s, left, style);
        let b = render(s, right, style);
        let mut merged = Vec::with_capacity(2 * a.len());
        for y in 0..SIZE as usize {
            let i = y * SIZE as usize * 4;
            let end = i + SIZE as usize * 4;
            merged.extend_from_slice(&a[i..end]);
            merged.extend_from_slice(&b[i..end]);
        }
        (a, b, merged)
    }
    #[test]
    fn cyrillic_label_crosses_seam_byte_exact_against_global_render() {
        let text = "Северо-Восточная набережная реки";
        let s = scene(vec![
            point(BOUNDARY, Y, text, 10),
            point(BOUNDARY + 870., Y, "далеко", 5),
        ]);
        let style = style();
        let (a, b, merged) = stitched(&s, &style);
        let (left, right) = tiles();
        assert_ne!(
            s.label_candidates(left, &style).unwrap().len(),
            s.label_candidates(right, &style).unwrap().len()
        );
        assert!(a.chunks_exact(4).any(|p| p[3] > 0) && b.chunks_exact(4).any(|p| p[3] > 0));
        let mut wide = vec![0; SIZE as usize * SIZE as usize * 8];
        labels::paint_candidates(
            s.label_candidates(left, &style).unwrap(),
            style.label.as_ref().unwrap(),
            labels::tile_origin(left),
            2 * SIZE as usize,
            SIZE as usize,
            &mut wide,
        )
        .unwrap();
        assert_eq!(merged, wide);
        // Same pixels regardless of tile request order.
        assert_eq!(render(&s, right, &style), b);
        assert_eq!(render(&s, left, &style), a);
    }
    #[test]
    fn label_crosses_four_tile_corner_without_partial_loss() {
        let style = style();
        let label = style.label.as_ref().unwrap();
        let text = "Перекрёсток мировых тайлов";
        let layout = TextLayout::new(text, label.size, label.halo_width)
            .unwrap()
            .unwrap();
        let corner_y = 101. * 256.;
        // The text anchor (after point offset) lies at both tile boundaries.
        let s = scene(vec![point(
            BOUNDARY,
            corner_y + 3. + layout.height as f64 / 2.,
            text,
            1,
        )]);
        let tiles = [
            Tile::new(Z, 127, 100).unwrap(),
            Tile::new(Z, 128, 100).unwrap(),
            Tile::new(Z, 127, 101).unwrap(),
            Tile::new(Z, 128, 101).unwrap(),
        ];
        let images = tiles.map(|t| render(&s, t, &style));
        assert!(images.iter().all(|i| i.chunks_exact(4).any(|p| p[3] > 0)));
        let mut merged = Vec::new();
        for row in 0..2 {
            for y in 0..SIZE as usize {
                let i = y * SIZE as usize * 4;
                let end = i + SIZE as usize * 4;
                merged.extend_from_slice(&images[row * 2][i..end]);
                merged.extend_from_slice(&images[row * 2 + 1][i..end]);
            }
        }
        let mut reference = vec![0; SIZE as usize * SIZE as usize * 16];
        labels::paint_candidates(
            s.label_candidates(tiles[0], &style).unwrap(),
            label,
            labels::tile_origin(tiles[0]),
            2 * SIZE as usize,
            2 * SIZE as usize,
            &mut reference,
        )
        .unwrap();
        assert_eq!(merged, reference);
    }

    #[test]
    fn priority_collision_ignores_feature_input_order_and_is_seam_safe() {
        let high = point(BOUNDARY, Y, "Главная улица", 50);
        let low = point(BOUNDARY + 1., Y, "Низкий приоритет", 1);
        let style = style();
        let a = stitched(&scene(vec![high.clone(), low.clone()]), &style).2;
        let b = stitched(&scene(vec![low, high.clone()]), &style).2;
        let expected = stitched(&scene(vec![high]), &style).2;
        assert_eq!(a, b);
        assert_eq!(a, expected);
    }
    #[test]
    fn polygon_center_and_hole_anchor_are_inside() {
        let outer = vec![[0., 0.], [8., 0.], [8., 8.], [0., 8.], [0., 0.]];
        let tri = vec![[0., 0.], [8., 0.], [8., 8.], [0., 0.], [8., 8.], [0., 8.]];
        assert_eq!(interior_centroid(&[outer.clone()], &tri), Some([4., 4.]));
        let hole = vec![[2., 2.], [2., 6.], [6., 6.], [6., 2.], [2., 2.]];
        let s = scene(vec![json!({"type":"Feature","geometry":{"type":"Polygon",
          "coordinates":[outer.iter().map(|p|ll(BOUNDARY+p[0]*10.,Y+p[1]*10.)).collect::<Vec<_>>(),
                          hole.iter().map(|p|ll(BOUNDARY+p[0]*10.,Y+p[1]*10.)).collect::<Vec<_>>()]},
          "properties":{"name":"Полигон"}})]);
        let item = s.tree.iter().next().unwrap();
        let p = labels::world_pixel(Z, item.polygon_anchor.unwrap());
        assert!(p[0] > BOUNDARY && p[0] < BOUNDARY + 80. && p[1] > Y && p[1] < Y + 80.);
        assert!(
            !(p[0] > BOUNDARY + 20. && p[0] < BOUNDARY + 60. && p[1] > Y + 20. && p[1] < Y + 60.)
        );
    }
    #[test]
    fn contour_numeric_elevation_repeats_and_stitches() {
        let s = scene(vec![
            json!({"type":"Feature","geometry":{"type":"LineString",
          "coordinates":[ll(BOUNDARY-128.,Y),ll(BOUNDARY+640.,Y)]},"properties":{"elevation":135}}),
        ]);
        let mut style = style();
        style.label = Some(LabelStyle {
            field: "elevation".into(),
            suffix: " м".into(),
            repeat_distance: 256.,
            ..LabelStyle::default()
        });
        let (left, right) = tiles();
        let candidates = s.label_candidates(left, &style).unwrap();
        assert_eq!(candidates.len(), 3);
        assert!(candidates
            .iter()
            .all(|c| c.text == "135 м" && c.angle.abs() < 1e-8));
        let (a, b, merged) = stitched(&s, &style);
        assert!(a.chunks_exact(4).any(|p| p[3] > 0) && b.chunks_exact(4).any(|p| p[3] > 0));
        let mut wide = vec![0; SIZE as usize * SIZE as usize * 8];
        labels::paint_candidates(
            candidates,
            style.label.as_ref().unwrap(),
            labels::tile_origin(left),
            2 * SIZE as usize,
            SIZE as usize,
            &mut wide,
        )
        .unwrap();
        assert_eq!(merged, wide);
        assert!(!s.label_candidates(right, &style).unwrap().is_empty());
    }
    #[test]
    fn dashed_line_phase_is_continuous_across_xyz_boundary() {
        let s = scene(vec![
            json!({"type":"Feature","geometry":{"type":"LineString",
            "coordinates":[ll(BOUNDARY-101.,Y+0.5),ll(BOUNDARY+140.,Y+0.5)]},"properties":{}}),
        ]);
        let style = Style {
            width: 3.,
            stroke: [0.1, 0.2, 0.3, 1.],
            dash: Some([7., 5.]),
            ..Style::default()
        };
        let (a, b) = tiles();
        let l = cpu(&s.vertices(a, &style).unwrap());
        let r = cpu(&s.vertices(b, &style).unwrap());
        let at = |buf: &[u8], x: usize| buf[(128 * SIZE as usize + x) * 4 + 3];
        assert_eq!(at(&l, 255), 255);
        assert_eq!(at(&r, 0), 255);
        assert_eq!(at(&r, 1), 255);
        assert_eq!(at(&r, 2), 0);
        assert_eq!(at(&r, 6), 0);
        assert_eq!(at(&r, 7), 255);
    }
    #[test]
    fn style_defaults_and_invalid_label_values() {
        let json = serde_json::to_value(Style::default()).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 6);
        let mut style = Style::default();
        style.label = Some(LabelStyle {
            size: 33.,
            ..LabelStyle::default()
        });
        assert!(style.validate().is_err());
        style.label = Some(LabelStyle::default());
        style.dash = Some([0., 5.]);
        assert!(style.validate().is_err());
        style.dash = Some([3., 5.]);
        assert!(style.validate().is_ok());
    }
}
