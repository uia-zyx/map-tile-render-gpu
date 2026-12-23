//! Deterministic point-symbol + optional text-bundle conflict selection.
//! No greedy chains across tiles; any higher-ranked direct neighbor blocks.
use crate::tile::MAX_ZOOM;
use anyhow::{bail, Result};
use rstar::{RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// Maximum source-point distance relevant to two consecutive local checks:
// label width 384 and point offset <=128px, plus user separation up to 32px.
// This also covers a point competing with an independently placed nonpoint label.
pub const POINT_TEXT_QUERY_PADDING: f64 = 1200.;
pub const POINT_ICON_QUERY_PADDING: f64 = 320.;
const MAX_POINT_CANDIDATES: usize = 16_384;
const MAX_CHECKS: usize = 2_000_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PointDeclutter {
    pub priority_field: Option<String>,
    /// Total space between the visual bounding boxes in global XYZ pixels.
    pub buffer_px: f64,
    pub min_zoom: u8,
    pub max_zoom: u8,
}
impl Default for PointDeclutter {
    fn default() -> Self {
        Self {
            priority_field: None,
            buffer_px: 4.,
            min_zoom: 0,
            max_zoom: MAX_ZOOM,
        }
    }
}
impl PointDeclutter {
    pub fn validate(&self) -> Result<()> {
        if self.priority_field.as_ref().is_some_and(|s| {
            s.trim().is_empty() || s.len() > 128 || s.chars().any(char::is_control)
        }) || !self.buffer_px.is_finite()
            || !(0. ..=32.).contains(&self.buffer_px)
            || self.min_zoom > self.max_zoom
            || self.max_zoom > MAX_ZOOM
        {
            bail!("invalid point collision priority, buffer or zoom range");
        }
        Ok(())
    }
    pub fn active(&self, z: u8) -> bool {
        (self.min_zoom..=self.max_zoom).contains(&z)
    }
}

pub(crate) fn expanded(bounds: AABB<[f64; 2]>, half_buffer: f64) -> AABB<[f64; 2]> {
    let a = bounds.lower();
    let b = bounds.upper();
    AABB::from_corners(
        [a[0] - half_buffer, a[1] - half_buffer],
        [b[0] + half_buffer, b[1] + half_buffer],
    )
}

#[derive(Clone, Debug)]
pub(crate) struct PointCandidate {
    pub id: usize,
    pub key: u64,
    pub priority: f64,
    pub anchor: [f64; 2],
    pub text: String,
    pub boxes: Vec<AABB<[f64; 2]>>,
}
impl PointCandidate {
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        other
            .priority
            .total_cmp(&self.priority)
            .then_with(|| self.key.cmp(&other.key))
            .then_with(|| self.anchor[0].total_cmp(&other.anchor[0]))
            .then_with(|| self.anchor[1].total_cmp(&other.anchor[1]))
            .then_with(|| self.text.cmp(&other.text))
            // Exactly equal marker/text and priority are render-identical.
            .then_with(|| self.id.cmp(&other.id))
    }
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

/// Returns retained source-local identities. Each candidate contains 1–2
/// separately tested boxes (marker and label), not an artificial filled gap.
/// The half-buffer applied to each box gives the requested total separation.
pub(crate) fn select(mut candidates: Vec<PointCandidate>, buffer: f64) -> Result<BTreeSet<usize>> {
    if candidates.len() > MAX_POINT_CANDIDATES {
        bail!("point collision candidate budget exceeded");
    }
    candidates.sort_by(PointCandidate::order);
    let tree = RTree::bulk_load(
        candidates
            .iter()
            .enumerate()
            .flat_map(|(rank, c)| {
                c.boxes.iter().map(move |b| Entry {
                    rank,
                    bounds: expanded(*b, buffer / 2.),
                })
            })
            .collect(),
    );
    let mut checks = 0usize;
    let mut retained = BTreeSet::new();
    for (rank, c) in candidates.iter().enumerate() {
        let mut blocked = false;
        'boxes: for b in &c.boxes {
            for other in tree.locate_in_envelope_intersecting(&expanded(*b, buffer / 2.)) {
                checks += 1;
                if checks > MAX_CHECKS {
                    bail!("point collision comparison budget exceeded");
                }
                if other.rank < rank {
                    blocked = true;
                    break 'boxes;
                }
            }
        }
        if !blocked {
            retained.insert(c.id);
        }
    }
    Ok(retained)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(id: usize, x: f64, priority: f64, text: &str) -> PointCandidate {
        PointCandidate {
            id,
            key: if id < 3 { 0 } else { id as u64 },
            priority,
            anchor: [x, 0.],
            text: text.into(),
            boxes: vec![AABB::from_corners([x - 2., -2.], [x + 2., 2.])],
        }
    }
    #[test]
    fn conservative_priority_and_buffer() {
        let v = vec![p(0, 0., 10., "A"), p(1, 7., 5., "B"), p(2, 14., 1., "C")];
        assert_eq!(select(v.clone(), 0.).unwrap().len(), 3);
        assert_eq!(select(v.clone(), 4.).unwrap(), BTreeSet::from([0])); // C blocked by B even if B suppressed.
        let mut reverse = v;
        reverse.reverse();
        assert_eq!(select(reverse, 4.).unwrap(), BTreeSet::from([0]));
    }
    #[test]
    fn tie_break_text_not_input_order() {
        let v = vec![p(0, 0., 1., "Z"), p(1, 0., 1., "A")];
        assert_eq!(select(v, 0.).unwrap(), BTreeSet::from([1]));
    }
    #[test]
    fn explicit_box_gap_and_text_conflicts() {
        let mut a = p(0, 0., 10., "A");
        a.boxes.push(AABB::from_corners([-5., -20.], [5., -14.]));
        let mut b = p(1, 10., 1., "B");
        b.boxes = vec![AABB::from_corners([-2., -12.], [2., -5.])];
        // B is between the icon and label, allowed with empty spacing.
        assert_eq!(select(vec![a.clone(), b.clone()], 0.).unwrap().len(), 2);
        assert_eq!(select(vec![a, b], 4.).unwrap(), BTreeSet::from([0]));
    }
}
