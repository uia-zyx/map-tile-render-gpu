//! Explicit multi-layer symbol and label selection. Separate layer PNGs remain
//! independent. No greedy placement chains: higher direct neighbors block
//! even when themselves blocked, providing deterministic tile-local evaluation.
use crate::{
    blend::BlendMode,
    declutter::expanded,
    geometry::{point_symbol, point_symbol_resolved, ResolvedGeometry, Scene, Style},
    gpu::cpu_viewport,
    labels::{self, Candidate},
    marker::MarkerLayout,
    tile::Tile,
};
use anyhow::{bail, Result};
use image::RgbaImage;
use rstar::{RTree, RTreeObject, AABB};
use std::{cmp::Ordering, collections::BTreeSet};

pub const SHARED_QUERY_PADDING: f64 = 1200.;
pub const MAX_SHARED_FEATURES: usize = 16_384;
pub const MAX_SHARED_OVERLAY_LAYERS: usize = 16;
const MAX_SHARED_CHECKS: usize = 2_000_000;

/// Exact one-hop collision coverage for a request consisting solely of
/// untextured, centered circles and no other shared candidate types.
/// The shared selector blocks against every higher-ranked overlapping
/// candidate even if that candidate itself is blocked; hence dependencies
/// never propagate through a chain. A circle contributing a viewport pixel
/// has center within R; a blocking center differs by at most 2R + buffer.
/// The extra 2px conservatively covers raster/subpixel boundary rounding.
pub fn simple_circle_halo<'a>(styles: impl IntoIterator<Item=&'a Style>, z:u8, buffer:f64)->Option<f64>{
    if !buffer.is_finite() || !(0. ..=32.).contains(&buffer){return None}
    let mut r=0f64;
    for s in styles{
        if s.validate().is_err() || s.label.as_ref().is_some_and(|l|l.active(z))
            || s.civil_symbols || s.civil_symbols_historical || s.point_asset.is_some()
            || s.symbol.is_some() || s.expressions.is_some() || s.point_outline.is_some(){
            return None;
        }
        if s.point[3]>0. && s.radius>0. {r=r.max(s.radius);}
    }
    let padding=(3.*r+buffer+2.).ceil();
    if padding<=SHARED_QUERY_PADDING{Some(padding)}else{None}
}

pub(crate) struct SharedFeature {
    pub point: Option<[f64; 2]>,
    /// Copy-only resolved feature paint; no source properties retained.
    pub point_paint: Option<ResolvedGeometry>,
    pub civil_glyph: Option<&'static crate::civil_symbols::Glyph>,
    pub anchor: [f64; 2],
    pub key: u64,
    pub priority: f64,
    pub text: String,
    pub boxes: Vec<AABB<[f64; 2]>>,
    pub label: Option<Candidate>,
}
/// Prepared project-local scene/style/image; one entry per selected visible
/// vector layer, in geometry paint order. Layer priority precedes feature rank.
pub struct OverlayLayer<'a> {
    pub id: &'a str,
    pub priority: i32,
    pub opacity: f32,
    pub scene: &'a Scene,
    pub style: &'a Style,
    pub marker: Option<(&'a MarkerLayout, &'a RgbaImage)>,
}
/// Owned, bounded candidate data; no references to the original Scene are
/// retained. A caller may release a dynamic geometry source after base paint.
#[derive(Default)]
pub struct CollectedFeatures(Vec<SharedFeature>);
impl CollectedFeatures {
    pub fn collect(
        scene: &Scene,
        tile: Tile,
        style: &Style,
        marker: Option<&MarkerLayout>,
        remaining: usize,
    ) -> Result<Self> {
        style.validate()?;
        if style.point_asset.is_some() && marker.is_none() {
            bail!("point image layout required for shared selection");
        }
        let meta = scene.metadata();
        let labels = style.label.as_ref().is_some_and(|s| s.active(tile.z));
        let marks = meta.point_parts > 0
            && (style.civil_symbols
                || marker.map_or(
                    style.may_draw_points(),
                    MarkerLayout::visible,
                ));
        // Pure background layers need neither a features scan nor retention.
        if !labels && !marks {
            return Ok(Self::default());
        }
        Ok(Self(scene.shared_features(
            tile,
            style,
            marker,
            remaining.min(MAX_SHARED_FEATURES),
        )?))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
/// Paint metadata independent of the source geometry; collection is already
/// complete and the shared candidate budget has been enforced.
pub struct OverlayPaint<'a> {
    pub id: &'a str,
    pub priority: i32,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    pub style: &'a Style,
    pub marker: Option<(&'a MarkerLayout, &'a RgbaImage)>,
}
struct Ranked {
    layer: usize,
    feature: SharedFeature,
}
#[derive(Clone)]
struct Entry {
    rank: usize,
    bounds: AABB<[f64; 2]>,
}
impl RTreeObject for Entry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}
fn order(a: &Ranked, b: &Ranked, layers: &[OverlayPaint<'_>]) -> Ordering {
    layers[b.layer]
        .priority
        .cmp(&layers[a.layer].priority)
        .then_with(|| b.feature.priority.total_cmp(&a.feature.priority))
        .then_with(|| layers[a.layer].id.cmp(layers[b.layer].id))
        .then_with(|| a.feature.key.cmp(&b.feature.key))
        .then_with(|| a.feature.anchor[0].total_cmp(&b.feature.anchor[0]))
        .then_with(|| a.feature.anchor[1].total_cmp(&b.feature.anchor[1]))
        .then_with(|| a.feature.text.cmp(&b.feature.text))
}
fn select(
    mut candidates: Vec<Ranked>,
    layers: &[OverlayPaint<'_>],
    buffer: f64,
) -> Result<Vec<Ranked>> {
    if candidates.len() > MAX_SHARED_FEATURES {
        return Err(crate::render_failure::RenderWorkLimit("overlay_budget","shared overlay candidate budget exceeded").into());
    }
    candidates.sort_by(|a, b| order(a, b, layers));
    let tree = RTree::bulk_load(
        candidates
            .iter()
            .enumerate()
            .flat_map(|(rank, c)| {
                c.feature.boxes.iter().map(move |b| Entry {
                    rank,
                    bounds: expanded(*b, buffer / 2.),
                })
            })
            .collect(),
    );
    let mut checks = 0usize;
    let mut selected = BTreeSet::new();
    for (rank, c) in candidates.iter().enumerate() {
        let mut blocked = false;
        'boxes: for b in &c.feature.boxes {
            for e in tree.locate_in_envelope_intersecting(&expanded(*b, buffer / 2.)) {
                checks += 1;
                if checks > MAX_SHARED_CHECKS {
                    return Err(crate::render_failure::RenderWorkLimit("collision_budget","shared overlay collision comparison budget exceeded").into());
                }
                if e.rank < rank {
                    blocked = true;
                    break 'boxes;
                }
            }
        }
        if !blocked {
            selected.insert(rank);
        }
    }
    Ok(candidates
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| selected.contains(&i).then_some(c))
        .collect())
}
pub fn composite_rgba(dst: &mut [u8], src: &[u8], opacity: f32) {
    BlendMode::Normal.rgba(dst, src, opacity);
}
/// Paint selected bundles above already-composited ordered base geometry.
/// Same CPU overlay for CPU/GPU base. Each layer opacity applies once to its
/// own markers + labels. A point plus its actual text is retained as a bundle.
/// Nonpoint/repeated line labels enter individually with their own text bounds.
pub fn paint_shared(
    layers: &[OverlayLayer<'_>],
    tile: Tile,
    buffer: f64,
    rgba: &mut [u8],
) -> Result<usize> {
    // Existing small library API remains strict, including validation of
    // transparent layers. Server collection uses paint_collected below.
    let paint: Vec<_> = layers
        .iter()
        .map(|l| OverlayPaint {
            id: l.id,
            priority: l.priority,
            opacity: l.opacity,
            blend_mode: BlendMode::Normal,
            style: l.style,
            marker: l.marker,
        })
        .collect();
    validate_paint(&paint, tile, buffer, rgba)?;
    let mut remaining = MAX_SHARED_FEATURES;
    let mut collected = Vec::with_capacity(layers.len());
    for l in layers {
        let features = if l.opacity == 0. {
            CollectedFeatures::default()
        } else {
            CollectedFeatures::collect(l.scene, tile, l.style, l.marker.map(|m| m.0), remaining)?
        };
        remaining -= features.len();
        collected.push(features);
    }
    paint_collected(&paint, collected, tile, buffer, rgba)
}
fn validate_paint(layers: &[OverlayPaint<'_>], tile: Tile, buffer: f64, rgba: &[u8]) -> Result<()> {
    if layers.len() > MAX_SHARED_OVERLAY_LAYERS
        || !buffer.is_finite()
        || !(0. ..=32.).contains(&buffer)
        || rgba.len() != tile.size() as usize * tile.size() as usize * 4
    {
        bail!("invalid shared overlay size, buffer or layer count");
    }
    if tile.is_metatile() && layers.iter().any(|l| l.marker.is_some() || l.style.civil_symbols) {
        bail!("image and civil symbols are not supported on expanded CPU viewports")
    }
    let mut ids = BTreeSet::new();
    for l in layers {
        if !ids.insert(l.id) || !l.opacity.is_finite() || !(0. ..=1.).contains(&l.opacity) {
            bail!("invalid or duplicate shared overlay layer");
        }
    }
    Ok(())
}
pub fn paint_collected(
    layers: &[OverlayPaint<'_>],
    collected: Vec<CollectedFeatures>,
    tile: Tile,
    buffer: f64,
    rgba: &mut [u8],
) -> Result<usize> {
    validate_paint(layers, tile, buffer, rgba)?;
    if collected.len() != layers.len() {
        bail!("shared overlay metadata does not match candidates");
    }
    let mut candidates = Vec::new();
    for (layer, (l, features)) in layers.iter().zip(collected).enumerate() {
        if l.opacity == 0. {
            continue;
        }
        if features.len() > MAX_SHARED_FEATURES - candidates.len() {
            return Err(crate::render_failure::RenderWorkLimit("overlay_budget","shared overlay candidate budget exceeded").into());
        }
        candidates.extend(
            features
                .0
                .into_iter()
                .map(|feature| Ranked { layer, feature }),
        );
    }
    let selected = select(candidates, layers, buffer)?;
    let mut by_layer: Vec<Vec<SharedFeature>> = (0..layers.len()).map(|_| Vec::new()).collect();
    for c in selected {
        by_layer[c.layer].push(c.feature);
    }
    let mut count = 0;
    let mut work = 0usize;
    for (layer, features) in layers.iter().zip(by_layer) {
        if features.is_empty() {
            continue;
        }
        let mut points = Vec::new();
        let mut civil_points = Vec::new();
        let mut texts = Vec::new();
        let mut mesh = Vec::new();
        for f in features {
            if let Some(p) = f.point {
                if let Some(g) = f.civil_glyph {
                    civil_points.push((p, g));
                } else if layer.marker.is_some() {
                    points.push(p);
                } else {
                    if let Some(paint)=&f.point_paint {
                        point_symbol_resolved(&mut mesh,tile.pixel(p),layer.style,paint,tile.size());
                    } else {
                        point_symbol(&mut mesh, tile.pixel(p), layer.style,tile.size());
                    }
                    if mesh.len() > 1_000_000 {
                        return Err(crate::render_failure::RenderWorkLimit("overlay_budget","shared overlay point vertex budget exceeded").into());
                    }
                }
            }
            if let Some(c) = f.label {
                texts.push(c);
            }
        }
        let mut layer_rgba = if mesh.is_empty() {
            vec![0; tile.size() as usize * tile.size() as usize * 4]
        } else {
            cpu_viewport(&mesh, tile.size())?
        };
        if let Some((m, pixels)) = layer.marker {
            for p in points {
                if m.paint_outlined(
                    pixels,
                    labels::world_pixel(tile.z, p),
                    tile,
                    &mut layer_rgba,
                    &mut work,
                    layer.style.point_outline.as_ref(),
                )? {
                    count += 1;
                }
            }
        }
        for (p, g) in civil_points {
            if g.layout.paint_outlined(
                &g.pixels,
                labels::world_pixel(tile.z, p),
                tile,
                &mut layer_rgba,
                &mut work,
                layer.style.point_outline.as_ref(),
            )? {
                count += 1;
            }
        }
        if !mesh.is_empty() {
            count += 1;
        }
        if let Some(s) = &layer.style.label {
            count += labels::paint_candidates_with_buffer(
                texts,
                s,
                0.,
                labels::tile_origin(tile),
                tile.size() as usize,
                tile.size() as usize,
                &mut layer_rgba,
            )?;
        }
        layer.blend_mode.rgba(rgba, &layer_rgba, layer.opacity);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geometry::Style, labels::LabelStyle};
    fn point(p: [f64; 2], importance: f64, text: &str) -> Scene {
        Scene::new(serde_json::json!({"type":"Feature","properties":{"importance":importance,"name":text},"geometry":{"type":"Point","coordinates":p}}).to_string().parse().unwrap()).unwrap()
    }
    fn style(color: [f32; 4]) -> Style {
        Style {
            point: color,
            radius: 5.,
            label: Some(LabelStyle {
                priority_field: Some("importance".into()),
                color,
                ..LabelStyle::default()
            }),
            ..Style::default()
        }
    }
    #[test]
    fn exact_simple_circle_halo_keeps_cross_layer_edge_blockers(){
        let tile=Tile::new(14,10273,6004).unwrap();
        let [left,_,_,top]=tile.bounds();
        let m=crate::generalization::metres_per_px(tile.z);
        let mk=|points:&[(f64,f64)]| {
            let features=points.iter().map(|(x,y)|serde_json::json!({
                "type":"Feature","properties":{},
                "geometry":{"type":"Point","coordinates":crate::tile::unproject([left+x*m,top-y*m])}
            })).collect::<Vec<_>>();
            Scene::new(serde_json::json!({"type":"FeatureCollection","features":features}).to_string().parse().unwrap()).unwrap()
        };
        let mut a=style([1.,0.,0.,1.]);a.label=None;a.radius=3.;
        let mut b=style([0.,0.,1.,1.]);b.label=None;b.radius=6.;
        let p=simple_circle_halo([&a,&b],tile.z,4.).unwrap();assert_eq!(p,24.);
        // High priority blocker centered beyond directly drawable radius
        // still suppresses a low priority visible edge marker.
        let ap=[(-1.,80.),(257.,100.),(128.,128.),(2.,2.),(254.,254.)];
        let bp=[(-12.,80.),(268.,100.),(300.,300.),(-800.,30.),(800.,800.),(-8.,2.),(264.,254.)];
        let keep=|v:&[(f64,f64)]| v.iter().copied().filter(|(x,y)|*x>=-p&&*y>=-p&&*x<=256.+p&&*y<=256.+p).collect::<Vec<_>>();
        let render=|sa:&Scene,sb:&Scene|{
            let mut out=vec![0;256*256*4];
            paint_shared(&[
                OverlayLayer{id:"a",priority:0,opacity:1.,scene:sa,style:&a,marker:None},
                OverlayLayer{id:"b",priority:1,opacity:1.,scene:sb,style:&b,marker:None},
            ],tile,4.,&mut out).unwrap();out
        };
        let full=render(&mk(&ap),&mk(&bp));
        let bounded=render(&mk(&keep(&ap)),&mk(&keep(&bp)));
        assert_eq!(bounded,full);
        let naive=render(&mk(&ap),&mk(&[]));
        assert_ne!(naive,full,"outside blocking circles must remain");
        let text=style([0.,0.,1.,1.]);assert!(simple_circle_halo([&a,&text],tile.z,4.).is_none());
        let mut complex=b.clone();complex.civil_symbols=true;
        assert!(simple_circle_halo([&a,&complex],tile.z,4.).is_none());
    }
    #[test]
    fn expanded_shared_label_and_point_pass_matches_native_crops() {
        let expanded=Tile::metatile(5,16,10,2).unwrap();
        let [left,_,_,top]=expanded.bounds();
        let metres=crate::generalization::metres_per_px(expanded.z);
        let features=[(248.,120.,2.,"Запад"),(270.,120.,1.,"Восток"),
            (265.,273.,3.,"Юг"),(420.,420.,1.,"Лес")].into_iter().map(|(x,y,p,name)|{
            let coordinates=crate::tile::unproject([left+x*metres,top-y*metres]);
            serde_json::json!({"type":"Feature","properties":{"name":name,"importance":p},
                "geometry":{"type":"Point","coordinates":coordinates}})
        }).collect::<Vec<_>>();
        let scene=Scene::new(serde_json::json!({"type":"FeatureCollection","features":features}).to_string().parse().unwrap()).unwrap();
        let style=Style{point:[0.2,0.5,0.8,1.],radius:4.,
            symbol:Some(crate::geometry::SymbolStyle{shape:crate::geometry::SymbolShape::Square,..Default::default()}),
            label:Some(LabelStyle{priority_field:Some("importance".into()),halo_width:2.,..Default::default()}),
            ..Default::default()};
        let layers=[OverlayLayer{id:"points",priority:1,opacity:1.,scene:&scene,style:&style,marker:None}];
        let mut wide=vec![0;512*512*4];
        assert!(paint_shared(&layers,expanded,4.,&mut wide).unwrap()>0);
        for dy in 0..2usize { for dx in 0..2usize {
            let tile=Tile::new(expanded.z,expanded.x+dx as u32,expanded.y+dy as u32).unwrap();
            let mut local=vec![0;256*256*4];
            paint_shared(&layers,tile,4.,&mut local).unwrap();
            for y in 0..256 {
                let offset=((dy*256+y)*512+dx*256)*4;
                assert_eq!(&wide[offset..offset+256*4],&local[y*256*4..(y+1)*256*4],
                    "native crop {dx},{dy} row {y}");
            }
        }}
    }
    #[test]
    fn collected_budget_and_inactive_labels_are_explicit() {
        let tile = Tile::new(1, 0, 1).unwrap();
        let pts = point([-0.5, -4.], 1., "P");
        let marked = style([1., 0., 0., 1.]);
        assert!(CollectedFeatures::collect(&pts, tile, &marked, None, 0).is_err());
        assert_eq!(
            CollectedFeatures::collect(&pts, tile, &marked, None, 1)
                .unwrap()
                .len(),
            1
        );
        let line = Scene::new(serde_json::json!({"type":"Feature","properties":{"name":"L"},"geometry":{"type":"LineString","coordinates":[[-100.,-4.],[-5.,-4.]]}}).to_string().parse().unwrap()).unwrap();
        let mut no_label = marked.clone();
        no_label.label = None;
        assert!(CollectedFeatures::collect(&line, tile, &no_label, None, 0)
            .unwrap()
            .is_empty());
        let mut inactive = marked.clone();
        inactive.label.as_mut().unwrap().min_zoom = 2;
        assert!(CollectedFeatures::collect(&line, tile, &inactive, None, 0)
            .unwrap()
            .is_empty());
        assert!(!CollectedFeatures::collect(&line, tile, &marked, None, 1)
            .unwrap()
            .is_empty());
        assert!(CollectedFeatures::collect(&line, tile, &marked, None, 0).is_err());
        let distant = Tile::new(18, 0, 0).unwrap();
        assert!(CollectedFeatures::collect(&pts, distant, &marked, None, 0)
            .unwrap()
            .is_empty());
    }
    #[test]
    fn actual_shared_priority_bundles_across_edge_and_same_point() {
        let a = point([-0.5, -4.], 100., "OLD");
        let b = point([0.5, -4.], 1., "NEW");
        let red = style([1., 0., 0., 1.]);
        let blue = style([0., 0., 1., 1.]);
        let l = OverlayLayer {
            id: "a",
            priority: 0,
            opacity: 1.,
            scene: &a,
            style: &red,
            marker: None,
        };
        let h = OverlayLayer {
            id: "b",
            priority: 10,
            opacity: 1.,
            scene: &b,
            style: &blue,
            marker: None,
        };
        for tile in [Tile::new(1, 0, 1).unwrap(), Tile::new(1, 1, 1).unwrap()] {
            let mut got = vec![0; 256 * 256 * 4];
            let mut expected = got.clone();
            let mut reversed = got.clone();
            paint_shared(
                &[OverlayLayer { ..l }, OverlayLayer { ..h }],
                tile,
                8.,
                &mut got,
            )
            .unwrap();
            paint_shared(&[OverlayLayer { ..h }], tile, 8., &mut expected).unwrap();
            paint_shared(
                &[OverlayLayer { ..h }, OverlayLayer { ..l }],
                tile,
                8.,
                &mut reversed,
            )
            .unwrap();
            assert_eq!(got, expected);
            assert_eq!(got, reversed);
            assert!(got
                .chunks_exact(4)
                .all(|p| p[0] == 0 || p[3] == 0 || p[2] > 0));
        }
        // With equal layer priority, feature rank wins and input order is immaterial.
        let t = Tile::new(1, 1, 1).unwrap();
        let mut got = vec![0; 256 * 256 * 4];
        let mut expected = got.clone();
        paint_shared(
            &[OverlayLayer { priority: 0, ..h }, OverlayLayer { ..l }],
            t,
            8.,
            &mut got,
        )
        .unwrap();
        paint_shared(&[OverlayLayer { ..l }], t, 8., &mut expected).unwrap();
        assert_eq!(got, expected);
    }
    #[test]
    fn image_and_text_bundle_matches_one_wide_world_render() {
        let a = point([0.3, -4.], 100., "LOW");
        let b = point([0.5, -4.], 1., "HIGH");
        let red = style([1., 0., 0., 1.]);
        let mut blue = style([0., 0., 1., 1.]);
        let image = image::RgbaImage::from_pixel(32, 16, image::Rgba([20, 60, 220, 210]));
        let spec = crate::marker::PointAssetStyle {
            asset_id: "a".repeat(64),
            size: 32.,
            angle: 30.,
            anchor: crate::marker::MarkerAnchor::Bottom,
            ..crate::marker::PointAssetStyle::default()
        };
        let layout = MarkerLayout::new(&spec, &image).unwrap();
        blue.point_asset = Some(spec);
        let layers = [
            OverlayLayer {
                id: "low",
                priority: 0,
                opacity: 1.,
                scene: &a,
                style: &red,
                marker: None,
            },
            OverlayLayer {
                id: "high",
                priority: 1,
                opacity: 1.,
                scene: &b,
                style: &blue,
                marker: Some((&layout, &image)),
            },
        ];
        let left = Tile::new(1, 0, 1).unwrap();
        let right = Tile::new(1, 1, 1).unwrap();
        let mut wide = vec![0; 512 * 256 * 4];
        let f = b
            .shared_features(left, &blue, Some(&layout), MAX_SHARED_FEATURES)
            .unwrap()
            .remove(0);
        let anchor = f.anchor;
        let mut work = 0;
        layout
            .paint_window(&image, anchor, [0., 256.], 512, 256, &mut wide, &mut work)
            .unwrap();
        labels::paint_candidates(
            vec![f.label.unwrap()],
            blue.label.as_ref().unwrap(),
            [0., 256.],
            512,
            256,
            &mut wide,
        )
        .unwrap();
        for (x, tile) in [left, right].into_iter().enumerate() {
            let mut rgba = vec![0; 256 * 256 * 4];
            paint_shared(&layers, tile, 4., &mut rgba).unwrap();
            for y in 0..256 {
                assert_eq!(
                    &rgba[y * 1024..(y + 1) * 1024],
                    &wide[y * 2048 + x * 1024..y * 2048 + x * 1024 + 1024]
                );
            }
        }
    }
    #[test]
    fn civil_class_glyph_and_text_bundle_across_adjacent_tiles() {
        let z = 18;
        let left = Tile::new(z, 131071, 131072).unwrap();
        let right = Tile::new(z, 131072, 131072).unwrap();
        let bounds = left.bounds();
        let m = crate::generalization::metres_per_px(z);
        let pt = |dx: f64| crate::tile::unproject([bounds[2] + dx * m, bounds[3] - 128. * m]);
        let make = |rows: &[(f64, &str, &str)]| {
            Scene::new(serde_json::json!({"type":"FeatureCollection","features":rows.iter().map(|(x,cat,name)|serde_json::json!({"type":"Feature","properties":{"category":cat,"name":name},"geometry":{"type":"Point","coordinates":pt(*x)}})).collect::<Vec<_>>()}).to_string().parse().unwrap()).unwrap()
        };
        let s = make(&[
            (0., "hospital", "Hospital"),
            (2., "hotel", "Hotel"),
            (40., "unknown", "Unknown"),
        ]);
        let just = make(&[(0., "hospital", "Hospital")]);
        let mut style = Style {
            civil_symbols: true,
            label: Some(crate::labels::LabelStyle::default()),
            ..Style::default()
        };
        let feature = just
            .shared_features(left, &style, None, MAX_SHARED_FEATURES)
            .unwrap()
            .remove(0);
        let glyph = feature.civil_glyph.unwrap();
        let origin = labels::tile_origin(left);
        let mut wide = vec![0; 512 * 256 * 4];
        let mut work = 0;
        glyph
            .layout
            .paint_window(
                &glyph.pixels,
                feature.anchor,
                origin,
                512,
                256,
                &mut wide,
                &mut work,
            )
            .unwrap();
        labels::paint_candidates(
            vec![feature.label.unwrap()],
            style.label.as_ref().unwrap(),
            origin,
            512,
            256,
            &mut wide,
        )
        .unwrap();
        for (x, tile) in [left, right].into_iter().enumerate() {
            assert!(s.vertices(tile, &style).unwrap().is_empty());
            let mut shared = vec![0; 256 * 256 * 4];
            paint_shared(
                &[OverlayLayer {
                    id: "civil",
                    priority: 0,
                    opacity: 1.,
                    scene: &s,
                    style: &style,
                    marker: None,
                }],
                tile,
                4.,
                &mut shared,
            )
            .unwrap();
            let mut independent = vec![0; 256 * 256 * 4];
            s.paint_civil_symbols(tile, &style, &mut independent)
                .unwrap();
            s.paint_labels(tile, &style, &mut independent).unwrap();
            assert_eq!(shared, independent);
            for y in 0..256 {
                assert_eq!(
                    &shared[y * 1024..(y + 1) * 1024],
                    &wide[y * 2048 + x * 1024..y * 2048 + x * 1024 + 1024]
                );
            }
        }
        // Unnamed known features get signs; no icon inferred from unknown names.
        style.label = None;
        let nameless = make(&[(0., "school", ""), (40., "unknown", "hospital")]);
        let mut rgba = vec![0; 256 * 256 * 4];
        assert_eq!(
            nameless
                .paint_civil_symbols(left, &style, &mut rgba)
                .unwrap(),
            1
        );
    }
    #[test]
    fn repeated_line_labels_share_layer_rank_without_hiding_line_geometry() {
        let line = |name: &str| {
            Scene::new(serde_json::json!({"type":"Feature","properties":{"name":name},"geometry":{"type":"LineString","coordinates":[[-170,-10],[170,-10]]}}).to_string().parse().unwrap()).unwrap()
        };
        let a = line("LOWER");
        let b = line("HIGHER");
        let mut red = style([1., 0., 0., 1.]);
        let mut blue = style([0., 0., 1., 1.]);
        for style in [&mut red, &mut blue] {
            let l = style.label.as_mut().unwrap();
            l.placement = crate::labels::Placement::Line;
            l.repeat_distance = 96.;
        }
        let low = OverlayLayer {
            id: "lower",
            priority: 0,
            opacity: 1.,
            scene: &a,
            style: &red,
            marker: None,
        };
        let high = OverlayLayer {
            id: "higher",
            priority: 1,
            opacity: 1.,
            scene: &b,
            style: &blue,
            marker: None,
        };
        for tile in [Tile::new(1, 0, 1).unwrap(), Tile::new(1, 1, 1).unwrap()] {
            let mut shared = vec![0; 256 * 256 * 4];
            let mut expected = shared.clone();
            paint_shared(
                &[OverlayLayer { ..low }, OverlayLayer { ..high }],
                tile,
                4.,
                &mut shared,
            )
            .unwrap();
            paint_shared(&[OverlayLayer { ..high }], tile, 4., &mut expected).unwrap();
            assert_eq!(shared, expected);
            assert!(shared.chunks_exact(4).any(|p| p[3] > 0));
            assert!(!a.vertices(tile, &red).unwrap().is_empty());
        }
    }
}
