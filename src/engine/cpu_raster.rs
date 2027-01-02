//! CPU triangle rasterizer. Preserve four-sample MSAA, sample positions,
//! top-left ownership, triangle order and premultiplied source-over.
//! Large triangle bounding boxes are classified in 8x8 blocks. Conservative
//! affine-edge extrema reject or accept a block without per-sample tests;
//! all near-boundary blocks take the original exact sample path.
use crate::{geometry::Vertex, spatial_mask::Coverage, tile::SIZE};

const BLOCK: usize = 8;
const SAMPLES: [(f32, f32); 4] = [
    (0.375, 0.125),
    (0.875, 0.375),
    (0.125, 0.625),
    (0.625, 0.875),
];

pub fn unpremultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = (((*c as u32) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}
#[inline]
fn edge(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

#[inline]
fn test(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> bool {
    let e = edge(a, b, p);
    e > 0. || (e == 0. && (b[1] < a[1] || (a[1] == b[1] && b[0] > a[0])))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockClass {
    Outside,
    Inside,
    Partial,
}

#[derive(Default, Debug)]
struct RasterWork {
    sample_tests: u64,
    extrema_tests: u64,
    outside_blocks: u64,
    inside_blocks: u64,
}

/// All sample positions are contained in the rectangle `lo..hi`.
/// The edge function is affine and monotone in each coordinate. Evaluate
/// its extrema using the same operations as the exact per-sample predicate,
/// but require a conservative margin before accepting/rejecting. This also
/// leaves zero/near-zero edges and non-finite arithmetic to the original
/// top-left path instead of relying on an epsilon to decide ownership.
#[inline]
fn classify<const TRACK: bool>(
    triangle: [[f32; 2]; 3],
    lo: [f32; 2],
    hi: [f32; 2],
    work: &mut RasterWork,
) -> BlockClass {
    let mut inside = true;
    for (a, b) in [
        (triangle[0], triangle[1]),
        (triangle[1], triangle[2]),
        (triangle[2], triangle[0]),
    ] {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let near = [
            if dy >= 0. { hi[0] } else { lo[0] },
            if dx >= 0. { lo[1] } else { hi[1] },
        ];
        let far = [
            if dy >= 0. { lo[0] } else { hi[0] },
            if dx >= 0. { hi[1] } else { lo[1] },
        ];
        let magnitude = dx.abs() * (lo[1] - a[1]).abs().max((hi[1] - a[1]).abs())
            + dy.abs() * (lo[0] - a[0]).abs().max((hi[0] - a[0]).abs());
        let margin = 8. * f32::EPSILON * magnitude + 1e-5;
        let high = edge(a, b, far);
        if TRACK {
            work.extrema_tests += 1;
        }
        if high.is_finite() && margin.is_finite() && high < -margin {
            return BlockClass::Outside;
        }
        let low = edge(a, b, near);
        if TRACK {
            work.extrema_tests += 1;
        }
        inside &= low.is_finite() && margin.is_finite() && low > margin;
    }
    if inside {
        BlockClass::Inside
    } else {
        BlockClass::Partial
    }
}

#[inline]
fn over(dst: &mut [f32; 4], src: [f32; 4]) {
    // Same channel arithmetic as the original sample painter. No mixing
    // order changes, nor a fused multiply-add that could change rounding.
    let inv = 1. - src[3];
    for j in 0..4 {
        dst[j] = src[j] + dst[j] * inv;
    }
}

// One process-wide budget for *all* raster calls, including callers running
// on the server's blocking pool. A caller waits only for its first slot and
// reserves additional available slots atomically; it never waits while holding
// a ticket for helpers. Existing per-request source/GDAL/render admission stays
// unchanged. This budget does not govern unrelated GPU or GDAL native threads.
use std::sync::{Condvar, Mutex, OnceLock};

const MAX_CPU_WORKERS: usize = 16;
const MAX_TILE_WORKERS: usize = 4;
const PARALLEL_MIN_PIXELS: u64 = 256 * 256 * 4;

fn worker_limit(detected: usize, setting: Option<&str>) -> usize {
    let available = detected.clamp(1, MAX_CPU_WORKERS);
    setting
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(available)
        .clamp(1, available)
}

struct CpuBudget {
    total: usize,
    free: Mutex<usize>,
    ready: Condvar,
}
impl CpuBudget {
    fn new(total: usize) -> Self {
        Self {
            total,
            free: Mutex::new(total),
            ready: Condvar::new(),
        }
    }

    fn acquire(&self, desired: usize) -> CpuTicket<'_> {
        let mut free = self.free.lock().unwrap();
        while *free == 0 {
            free = self.ready.wait(free).unwrap();
        }
        let count = desired.clamp(1, self.total).min(*free);
        *free -= count;
        CpuTicket { budget: self, count }
    }
}
struct CpuTicket<'a> {
    budget: &'a CpuBudget,
    count: usize,
}
impl Drop for CpuTicket<'_> {
    fn drop(&mut self) {
        let mut free = self.budget.free.lock().unwrap();
        *free += self.count;
        debug_assert!(*free <= self.budget.total);
        self.budget.ready.notify_all();
    }
}

fn cpu_budget() -> &'static CpuBudget {
    static BUDGET: OnceLock<CpuBudget> = OnceLock::new();
    BUDGET.get_or_init(|| {
        let detected = std::thread::available_parallelism()
            .map(|v| v.get())
            .unwrap_or(1);
        let setting = std::env::var("MAP_CPU_THREADS").ok();
        CpuBudget::new(worker_limit(detected, setting.as_deref()))
    })
}

/// Thread creation and re-checking triangle bboxes per band are not free.
/// Estimate work from up to 64 evenly spaced triangles; many tiny triangles
/// or small meshes stay on the original serial fast path. Worker selection
/// is only a performance heuristic and cannot change geometry coverage.
fn desired_workers(vertices: &[Vertex], budget: usize) -> usize {
    desired_workers_sized(vertices, budget, SIZE as usize)
}
fn desired_workers_sized(vertices: &[Vertex], budget: usize, target: usize) -> usize {
    let triangles = vertices.len() / 3;
    if budget < 2 || triangles < 4 {
        return 1;
    }
    let sample_count = triangles.min(64);
    let mut sampled_pixels = 0u64;
    let size = SIZE as f32;
    let limit = target as f32;
    for i in 0..sample_count {
        let at = (i * triangles / sample_count) * 3;
        let t = &vertices[at..at + 3];
        let px = |v: &Vertex| [(v.pos[0] + 1.) * size / 2., (1. - v.pos[1]) * size / 2.];
        let [a, b, c] = [px(&t[0]), px(&t[1]), px(&t[2])];
        let width = a[0].max(b[0]).max(c[0]).ceil().clamp(0., limit)
            - a[0].min(b[0]).min(c[0]).floor().clamp(0., limit);
        let height = a[1].max(b[1]).max(c[1]).ceil().clamp(0., limit)
            - a[1].min(b[1]).min(c[1]).floor().clamp(0., limit);
        sampled_pixels += (width * height) as u64;
    }
    let average = sampled_pixels / sample_count as u64;
    let estimated = average.saturating_mul(triangles as u64);
    if average < 128 || estimated < PARALLEL_MIN_PIXELS {
        return 1;
    }
    (estimated / (PARALLEL_MIN_PIXELS / 2))
        .clamp(2, budget.min(MAX_TILE_WORKERS) as u64) as usize
}

pub fn cpu(vertices: &[Vertex]) -> Vec<u8> {
    cpu_masked(vertices, &[])
}

pub fn cpu_masked(vertices: &[Vertex], masks: &[Coverage]) -> Vec<u8> {
    let budget = cpu_budget();
    let ticket = budget.acquire(desired_workers(vertices, budget.total));
    // The RAII ticket (caller + helper slots) lives through painting,
    // resolving and all scoped joins.
    raster_with_workers(vertices, masks, ticket.count)
}

/// Expanded CPU viewport; vertices retain the native 256px clip mapping,
/// so coordinates beyond that native tile are painted at the same scale.
/// Mask buffers remain native-size only and are intentionally not accepted.
pub fn cpu_viewport(vertices: &[Vertex], size: u32) -> std::io::Result<Vec<u8>> {
    if !matches!(size, 256 | 512 | 1024) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "unsupported CPU viewport size"));
    }
    if size == SIZE { return Ok(cpu(vertices)); }
    let size = size as usize;
    let budget = cpu_budget();
    let ticket = budget.acquire(desired_workers_sized(vertices, budget.total, size));
    Ok(raster_with_workers_sized(vertices, &[], ticket.count, size))
}

/// Ordered chunks paint the *same* floating-point multisample image.
/// Resolve only once: alpha blending across chunk boundaries is identical
/// to a single ordered triangle list, not composited 8-bit intermediate PNGs.
pub(crate) struct OrderedCpuRaster {
    size: usize,
    image: Vec<[f32; 4]>,
}
impl OrderedCpuRaster {
    pub(crate) fn new(size: u32) -> std::io::Result<Self> {
        if !matches!(size, 256 | 512 | 1024) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "unsupported CPU viewport size"));
        }
        let size = size as usize;
        let mut image = Vec::new();
        // Keep this module independent of server error types: the standalone
        // optimized raster oracle compiles the very same source using rustc.
        image.try_reserve_exact(size * size * 4).map_err(|_| std::io::Error::new(
            std::io::ErrorKind::OutOfMemory, "insufficient memory for ordered CPU samples"))?;
        image.resize(size * size * 4, [0.; 4]);
        Ok(Self { size, image })
    }
    pub(crate) fn paint(&mut self, vertices: &[Vertex]) {
        // Keep one CPU ticket per chunk. No extra sample buffers or helper
        // threads are needed for dense sub-pixel geometry.
        let _ticket = cpu_budget().acquire(1);
        paint_band::<false>(vertices, &[], &mut self.image, 0, self.size);
    }
    pub(crate) fn finish(self) -> Vec<u8> {
        let mut output = vec![0; self.size * self.size * 4];
        resolve_band(&self.image, &mut output);
        output
    }
}

fn raster<const TRACK: bool>(vertices: &[Vertex], masks: &[Coverage]) -> (Vec<u8>, RasterWork) {
    raster_sized::<TRACK>(vertices, masks, SIZE as usize)
}
fn raster_sized<const TRACK: bool>(vertices: &[Vertex], masks: &[Coverage], size: usize) -> (Vec<u8>, RasterWork) {
    let mut image = vec![[0f32; 4]; size * size * 4];
    let work = paint_band::<TRACK>(vertices, masks, &mut image, 0, size);
    let mut rgba = vec![0u8; size * size * 4];
    resolve_band(&image, &mut rgba);
    (rgba, work)
}

/// Disjoint row bands share the immutable triangle list/masks. Each band
/// replays triangles in original order and writes only its slice of the
/// existing multisample/RGBA allocation. Global pixel coordinates are used
/// for edge predicates and mask lookups; no extra per-band image is allocated.
fn raster_with_workers(vertices: &[Vertex], masks: &[Coverage], workers: usize) -> Vec<u8> {
    raster_with_workers_sized(vertices, masks, workers, SIZE as usize)
}
fn raster_with_workers_sized(vertices: &[Vertex], masks: &[Coverage], workers: usize, size: usize) -> Vec<u8> {
    let workers = workers.clamp(1, MAX_TILE_WORKERS.min(size));
    if workers == 1 {
        return raster_sized::<false>(vertices, masks, size).0;
    }
    let rows = size.div_ceil(workers);
    let mut image = vec![[0f32; 4]; size * size * 4];
    let mut rgba = vec![0u8; size * size * 4];
    let stride = rows * size * 4;
    let run_band = |samples: &mut [[f32; 4]], output: &mut [u8], first_y| {
        paint_band::<false>(vertices, masks, samples, first_y, size);
        resolve_band(samples, output);
    };
    let launched = std::thread::scope(|scope| {
        let mut bands = image.chunks_mut(stride).zip(rgba.chunks_mut(stride));
        let (first_samples, first_output) = bands.next().expect("nonempty tile");
        // Even when a helper fails to start (OS pressure), scope joins any
        // earlier helpers before the same buffers are reset and rendered serially.
        for (i, (samples, output)) in bands.enumerate() {
            let run = &run_band;
            if std::thread::Builder::new()
                .spawn_scoped(scope, move || run(samples, output, (i + 1) * rows))
                .is_err()
            {
                return false;
            }
        }
        run_band(first_samples, first_output, 0);
        true
    });
    if !launched {
        image.fill([0.; 4]);
        run_band(&mut image, &mut rgba, 0);
    }
    rgba
}

fn paint_band<const TRACK: bool>(
    vertices: &[Vertex],
    masks: &[Coverage],
    image: &mut [[f32; 4]],
    first_y: usize,
    size: usize,
) -> RasterWork {
    let last_y = first_y + image.len() / (size * 4);
    let mut work = RasterWork::default();
    for t in vertices.chunks_exact(3) {
        let px = |v: &Vertex| {
            [
                (v.pos[0] + 1.) * SIZE as f32 / 2.,
                (1. - v.pos[1]) * SIZE as f32 / 2.,
            ]
        };
        let a = px(&t[0]);
        let mut b = px(&t[1]);
        let mut c = px(&t[2]);
        let area = edge(a, b, c);
        if area.abs() < 1e-8 {
            continue;
        }
        if area < 0. {
            std::mem::swap(&mut b, &mut c)
        }
        let mnx = a[0].min(b[0]).min(c[0]).floor().clamp(0., size as f32) as usize;
        let mxx = a[0].max(b[0]).max(c[0]).ceil().clamp(0., size as f32) as usize;
        let mny = (a[1].min(b[1]).min(c[1]).floor().clamp(0., size as f32) as usize)
            .max(first_y);
        let mxy = (a[1].max(b[1]).max(c[1]).ceil().clamp(0., size as f32) as usize)
            .min(last_y);
        if mnx >= mxx || mny >= mxy {
            continue;
        }
        let alpha = t[0].color[3];
        let src = [
            t[0].color[0] * alpha,
            t[0].color[1] * alpha,
            t[0].color[2] * alpha,
            alpha,
        ];
        let mask = t[0]
            .mask_id
            .checked_sub(1)
            .and_then(|i| masks.get(i as usize));
        let inside = t[0].inside_color.map(|c| c as f32 / 255.);
        let inside_alpha = alpha * inside[3];
        let inside = [
            inside[0] * inside_alpha,
            inside[1] * inside_alpha,
            inside[2] * inside_alpha,
            inside_alpha,
        ];
        let blocked = mxx - mnx >= BLOCK && mxy - mny >= BLOCK
            && (mxx - mnx) * (mxy - mny) >= 256;
        let stride = if blocked { BLOCK } else { size };
        for by in (mny..mxy).step_by(stride) {
            let end_y = (by + stride).min(mxy);
            for bx in (mnx..mxx).step_by(stride) {
                let end_x = (bx + stride).min(mxx);
                let class = if blocked {
                    classify::<TRACK>(
                        [a, b, c],
                        [bx as f32 + 0.125, by as f32 + 0.125],
                        [end_x as f32 - 0.125, end_y as f32 - 0.125],
                        &mut work,
                    )
                } else {
                    BlockClass::Partial
                };
                if class == BlockClass::Outside {
                    if TRACK {
                        work.outside_blocks += 1;
                    }
                    continue;
                }
                if class == BlockClass::Inside {
                    if TRACK {
                        work.inside_blocks += 1;
                    }
                    // Whole rows of an unmasked block need no pixel/sample
                    // branch or color re-calculation.
                    if mask.is_none() {
                        for y in by..end_y {
                            let start = ((y - first_y) * size + bx) * 4;
                            let end = ((y - first_y) * size + end_x) * 4;
                            for dst in &mut image[start..end] {
                                over(dst, src);
                            }
                        }
                        continue;
                    }
                }
                for y in by..end_y {
                    let local_y = y - first_y;
                    let row = &mut image[local_y * size * 4..(local_y + 1) * size * 4];
                    for x in bx..end_x {
                        let src = if let Some(mask) = mask {
                            let f = mask[y * size + x] as f32 / 255.;
                            std::array::from_fn(|i| src[i] + (inside[i] - src[i]) * f)
                        } else {
                            src
                        };
                        for (dst, (dx, dy)) in row[x * 4..(x + 1) * 4].iter_mut().zip(SAMPLES) {
                            if class == BlockClass::Inside {
                                over(dst, src);
                            } else {
                                if TRACK {
                                    work.sample_tests += 1;
                                }
                                let p = [x as f32 + dx, y as f32 + dy];
                                if test(a, b, p) && test(b, c, p) && test(c, a, p) {
                                    over(dst, src);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    work
}

/// Sample a bounded number of pixels before resolving. Dense bands retain
/// the original branch-free inner loop; sparse bands can skip zero coverage.
fn sparse_resolve(image: &[[f32; 4]]) -> bool {
    let pixels = image.len() / 4;
    let count = pixels.min(16);
    if count == 0 {
        return false;
    }
    let stride = pixels / count;
    let empty = (0..count)
        // Vary the intra-stratum offset to avoid repeatedly sampling one x.
        .filter(|&i| {
            let at = (i * stride + (i * 13 + 7) % stride) * 4;
            image[at..at + 4] == [[0.; 4]; 4]
        })
        .count();
    empty >= count.div_ceil(4)
}

fn resolve_band(image: &[[f32; 4]], rgba: &mut [u8]) {
    if sparse_resolve(image) {
        resolve_pixels::<true>(image, rgba);
    } else {
        resolve_pixels::<false>(image, rgba);
    }
    unpremultiply(rgba);
}

#[inline]
fn resolve_pixels<const SKIP_EMPTY: bool>(image: &[[f32; 4]], rgba: &mut [u8]) {
    for (samples, pixel) in image.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        // An unpainted pixel has four exactly zero premultiplied samples.
        // Skip their four channel sums/rounds when rendering sparse labels,
        // paths and isolated features. Compare every channel, not only
        // alpha: nonzero or non-finite RGB values still use the old path.
        // Clear even an existing output buffer (e.g. serial retry after
        // partially launched band workers).
        if SKIP_EMPTY && samples == [[0.; 4]; 4] {
            pixel.fill(0);
            continue;
        }
        for i in 0..4 {
            let x = samples.iter().map(|p| p[i]).sum::<f32>() * 0.25;
            pixel[i] = (x.clamp(0., 1.) * 255.).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, time::Instant};

    #[test]
    fn transparent_resolve_shortcut_preserves_every_channel_and_resets_stale_output() {
        let cases = [
            [[0.; 4]; 4],
            [[-0.; 4]; 4],
            [[0.003, 0.006, 0.009, 0.]; 4], // alpha alone is insufficient
            [[0.32, 0.12, 0.4, 0.5], [0.; 4], [0.; 4], [0.; 4]],
            [[0.9, 0.3, 0.15, 1.]; 4],
            [[f32::NAN, 0.125, 0., 0.]; 4],
            [[f32::INFINITY, 0., 0., 0.]; 4],
        ];
        let image = cases.concat();
        assert!(sparse_resolve(&image));
        assert!(!sparse_resolve(&[[0.2, 0.3, 0.4, 1.]; 64]));
        assert!(!sparse_resolve(&[]));
        let mut expected = Vec::new();
        for samples in image.chunks_exact(4) {
            for i in 0..4 {
                let x = samples.iter().map(|p| p[i]).sum::<f32>() * 0.25;
                expected.push((x.clamp(0., 1.) * 255.).round() as u8);
            }
        }
        unpremultiply(&mut expected);
        // A failed helper launch can leave a partly-resolved old image;
        // zero coverage must still overwrite that pixel with transparent RGBA.
        let mut actual = vec![255; cases.len() * 4];
        resolve_band(&image, &mut actual);
        assert_eq!(actual, expected);
        assert_eq!(&actual[..8], &[0; 8]);
        assert_ne!(&actual[8..12], &[0; 4]);
    }

    #[test]
    fn expanded_cpu_viewport_is_native_scale_and_crop_parity() {
        let coords = [
            [[20.,20.],[490.,30.],[220.,490.]],
            [[250.,0.],[510.,250.],[250.,510.]],
            [[0.,256.],[512.,256.],[0.,512.]],
        ];
        let colors = [[0.8,0.2,0.1,0.8],[0.2,0.6,0.8,0.5],[0.4,0.7,0.2,1.]];
        let mut mesh=Vec::new();
        for (tri,color) in coords.into_iter().zip(colors) { add(&mut mesh,tri,color,0); }
        let wide=cpu_viewport(&mesh,512).unwrap();
        assert_eq!(wide.len(),512*512*4);
        assert_eq!(wide,raster_with_workers_sized(&mesh,&[],1,512));
        for dy in 0..2 {
            for dx in 0..2 {
                let mut local=Vec::new();
                for (tri,color) in coords.into_iter().zip(colors) {
                    let shifted=tri.map(|p|[p[0]-dx as f32*256.,p[1]-dy as f32*256.]);
                    add(&mut local,shifted,color,0);
                }
                let one=cpu(&local);
                for y in 0..256 {
                    let src=((dy*256+y)*512+dx*256)*4;
                    assert_eq!(&wide[src..src+256*4],&one[y*256*4..(y+1)*256*4]);
                }
            }
        }
        assert!(cpu_viewport(&[],2048).is_err());
    }

    // The existing CI command runs both ignored benchmarks. Serialize them
    // even when the Rust test harness schedules multiple tests concurrently.
    static BENCH_TIMING: std::sync::Mutex<()> = std::sync::Mutex::new(());

    // Exact original rasterizer, retained only in tests as a byte oracle.
    // The compile-time counter is disabled for timing runs.
    fn reference<const TRACK: bool>(vertices: &[Vertex], masks: &[Coverage]) -> (Vec<u8>, u64) {
        let mut sample_tests = 0u64;
        let mut image = vec![[0f32; 4]; SIZE as usize * SIZE as usize * 4];
        let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let top_left = |a: [f32; 2], b: [f32; 2]| b[1] < a[1] || (a[1] == b[1] && b[0] > a[0]);
        for t in vertices.chunks_exact(3) {
            let px = |v: &Vertex| {
                [
                    (v.pos[0] + 1.) * SIZE as f32 / 2.,
                    (1. - v.pos[1]) * SIZE as f32 / 2.,
                ]
            };
            let a = px(&t[0]);
            let mut b = px(&t[1]);
            let mut c = px(&t[2]);
            let area = edge(a, b, c);
            if area.abs() < 1e-8 {
                continue;
            }
            if area < 0. {
                std::mem::swap(&mut b, &mut c)
            }
            let mnx = a[0].min(b[0]).min(c[0]).floor().clamp(0., SIZE as f32) as usize;
            let mxx = a[0].max(b[0]).max(c[0]).ceil().clamp(0., SIZE as f32) as usize;
            let mny = a[1].min(b[1]).min(c[1]).floor().clamp(0., SIZE as f32) as usize;
            let mxy = a[1].max(b[1]).max(c[1]).ceil().clamp(0., SIZE as f32) as usize;
            let test = |a, b, p| {
                let e = edge(a, b, p);
                e > 0. || (e == 0. && top_left(a, b))
            };
            let alpha = t[0].color[3];
            let src = [
                t[0].color[0] * alpha,
                t[0].color[1] * alpha,
                t[0].color[2] * alpha,
                alpha,
            ];
            let mask = t[0]
                .mask_id
                .checked_sub(1)
                .and_then(|i| masks.get(i as usize));
            let inside = t[0].inside_color.map(|c| c as f32 / 255.);
            let inside_alpha = alpha * inside[3];
            let inside = [
                inside[0] * inside_alpha,
                inside[1] * inside_alpha,
                inside[2] * inside_alpha,
                inside_alpha,
            ];
            for y in mny..mxy {
                for x in mnx..mxx {
                    let src = if let Some(mask) = mask {
                        let f = mask[y * SIZE as usize + x] as f32 / 255.;
                        std::array::from_fn(|i| src[i] + (inside[i] - src[i]) * f)
                    } else {
                        src
                    };
                    for (k, (dx, dy)) in [
                        (0.375, 0.125),
                        (0.875, 0.375),
                        (0.125, 0.625),
                        (0.625, 0.875),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if TRACK { sample_tests += 1; }
                        let p = [x as f32 + dx, y as f32 + dy];
                        if test(a, b, p) && test(b, c, p) && test(c, a, p) {
                            let dst = &mut image[(y * SIZE as usize + x) * 4 + k];
                            for j in 0..4 {
                                dst[j] = src[j] + dst[j] * (1. - src[3])
                            }
                        }
                    }
                }
            }
        }
        let mut rgba = Vec::with_capacity(SIZE as usize * SIZE as usize * 4);
        for samples in image.chunks_exact(4) {
            for i in 0..4 {
                let x = samples.iter().map(|p| p[i]).sum::<f32>() * 0.25;
                rgba.push((x.clamp(0., 1.) * 255.).round() as u8)
            }
        }
        unpremultiply(&mut rgba);
        (rgba, sample_tests)
    }
    
    fn vertex(x: f32, y: f32, color: [f32; 4], mask_id: u32) -> Vertex {
        Vertex {
            pos: [x * 2. / SIZE as f32 - 1., 1. - y * 2. / SIZE as f32],
            color,
            inside_color: [210, 40, 185, 110],
            mask_id,
        }
    }

    fn triangle(coords: [[f32; 2]; 3], color: [f32; 4], mask_id: u32) -> [Vertex; 3] {
        coords.map(|p| vertex(p[0], p[1], color, mask_id))
    }

    fn add(mesh: &mut Vec<Vertex>, coords: [[f32; 2]; 3], color: [f32; 4], mask_id: u32) {
        mesh.extend(triangle(coords, color, mask_id));
    }

    fn masks() -> Vec<Coverage> {
        let size = SIZE as usize;
        vec![
            (0..size * size).map(|p| ((p % size + 3 * (p / size)) % 256) as u8)
                .collect::<Vec<_>>().into(),
            (0..size * size).map(|p| if (p % size) < size / 2 { 0 } else { 255 })
                .collect::<Vec<_>>().into(),
        ]
    }

    fn same(vertices: &[Vertex], masks: &[Coverage]) {
        let old = reference::<false>(vertices, masks).0;
        let new = cpu_masked(vertices, masks);
        assert_eq!(old.len(), new.len());
        let mismatch = old.iter().zip(&new).position(|(a, b)| a != b);
        assert_eq!(mismatch, None, "CPU pixel bytes differ at {mismatch:?}");
    }

    #[test]
    fn exact_boundary_winding_alpha_mask_and_clipped() {
        let mut mesh = Vec::new();
        // Full-tile opaque triangles share a diagonal, then translucent,
        // opposite-winding, partly off-tile, masked and degenerate cases.
        add(&mut mesh, [[0., 0.], [256., 0.], [0., 256.]], [0.2, 0.5, 0.8, 1.], 0);
        add(&mut mesh, [[256., 0.], [256., 256.], [0., 256.]], [0.2, 0.5, 0.8, 1.], 0);
        add(&mut mesh, [[-19., 2.], [249., 312.], [222., -40.]], [0.9, 0.1, 0.3, 0.37], 1);
        add(&mut mesh, [[20., 254.], [260., 20.], [280., 40.]], [0.6, 0.8, 0.2, 0.69], 2);
        // An edge goes through exact sample positions and block boundaries.
        add(&mut mesh, [[0.375, 0.125], [256.375, 256.125], [0.375, 256.125]], [0.8, 0.1, 0.4, 0.5], 0);
        add(&mut mesh, [[31.125, 31.625], [31.875, 31.625], [31.125, 32.375]], [0.4, 0.8, 0.5, 0.45], 2);
        add(&mut mesh, [[-50., 1.], [-49., 256.], [-40., 128.]], [0.5, 0.4, 0.3, 1.], 0);
        add(&mut mesh, [[2., 2.], [4., 4.], [6., 6.]], [0.5, 0.4, 0.3, 1.], 0);
        add(&mut mesh, [[125., 125.], [129., 125.], [128., 129.]], [0.5, 0.4, 0.3, 0.], 3);
        same(&mesh, &masks());
        // Verify geometry crossing adjacent XYZ tile bounds. Each raster
        // is compared to the exact original for that tile-local transform.
        let mut world = Vec::new();
        add(&mut world, [[200., -10.], [320., 266.], [290., 70.]], [0.21, 0.4, 0.7, 0.32], 0);
        add(&mut world, [[200., 201.], [310., 180.], [270., 1.]], [0.9, 0.2, 0.1, 0.8], 1);
        same(&world, &masks());
        for v in &mut world {
            v.pos[0] -= 2.;
        }
        same(&world, &masks());
    }

    #[test]
    fn exact_deterministic_mixed_mesh() {
        let mut state = 0x34ad_5c99u32;
        let mut rand = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as f32 / 16_777_216.
        };
        let mut mesh = Vec::new();
        for i in 0..24 {
            let coords = std::array::from_fn(|_| [rand() * 360. - 52., rand() * 360. - 52.]);
            let color = std::array::from_fn(|_| rand());
            let mut t = triangle(coords, color, i % 3);
            if i % 2 == 0 {
                t.swap(1, 2);
            }
            mesh.extend(t);
        }
        same(&mesh, &masks());
    }

    fn skinny_mesh() -> Vec<Vertex> {
        let mut mesh = Vec::new();
        for i in 0..40 {
            let d = (i % 5) as f32 * 0.25;
            let coords = if i % 2 == 0 {
                [[-3., -1. + d], [262., 255. + d], [261., 259. + d]]
            } else {
                [[-3., 255. + d], [262., 1. + d], [261., -3. + d]]
            };
            add(&mut mesh, coords, [0.3, 0.7, 0.15, 0.45], 0);
        }
        mesh
    }

    fn broad_mesh() -> Vec<Vertex> {
        let mut mesh = Vec::new();
        for i in 0..4 {
            let color = [0.12 + i as f32 * 0.17, 0.6, 0.4, if i == 0 { 1. } else { 0.32 }];
            add(&mut mesh, [[0., 0.], [256., 0.], [0., 256.]], color, 0);
            add(&mut mesh, [[256., 0.], [256., 256.], [0., 256.]], color, 0);
        }
        mesh
    }

    // Functional test uses only two representative skinny triangles and two
    // broad triangles. The full optimized benchmark is a separate CI step.
    #[test]
    fn ordered_raster_matches_independent_reference_across_chunks() {
        let mut mesh = broad_mesh();
        mesh.extend(skinny_mesh().into_iter().take(12));
        let reference = reference::<false>(&mesh, &[]).0;
        assert!(matches!(OrderedCpuRaster::new(1), Err(e) if e.kind() == std::io::ErrorKind::InvalidInput));
        for batch in [3, 6, 15, 30] {
            let mut raster = OrderedCpuRaster::new(SIZE).unwrap();
            for chunk in mesh.chunks(batch) {
                raster.paint(chunk);
            }
            assert_eq!(raster.finish(), reference);
        }
    }

    #[test]
    fn deterministic_work_reduction() {
        for (mesh, count) in [(skinny_mesh(), 6), (broad_mesh(), 6)] {
            let vertices = &mesh[..count];
            let (old, old_tests) = reference::<true>(vertices, &[]);
            let (new, work) = raster::<true>(vertices, &[]);
            assert_eq!(old, new);
            assert!(work.sample_tests * 2 < old_tests, "{work:?} vs {old_tests}");
            assert!(work.extrema_tests > 0 && work.outside_blocks > 0);
        }
    }

    #[test]
    #[ignore = "run in separate optimized same-build benchmark; no timing threshold"]
    fn cpu_block_measured_comparison() {
        let _timing = BENCH_TIMING.lock().unwrap();
        for (name, mesh) in [("skinny", skinny_mesh()), ("broad", broad_mesh())] {
            let (old, old_tests) = reference::<true>(&mesh, &[]);
            let (new, work) = raster::<true>(&mesh, &[]);
            assert_eq!(old, new);
            assert!(work.sample_tests * 2 < old_tests);
            black_box(reference::<false>(&mesh, &[]));
            black_box(raster::<false>(&mesh, &[]));
            let (mut before, mut after) = (Vec::new(), Vec::new());
            // Alternate order to limit warm-cache and scheduling bias.
            for i in 0..5 {
                let mut run_before = || {
                    let start = Instant::now();
                    black_box(reference::<false>(black_box(&mesh), &[]));
                    before.push(start.elapsed());
                };
                let mut run_after = || {
                    let start = Instant::now();
                    black_box(raster::<false>(black_box(&mesh), &[]));
                    after.push(start.elapsed());
                };
                if i % 2 == 0 {
                    run_before();
                    run_after();
                } else {
                    run_after();
                    run_before();
                }
            }
            before.sort();
            after.sort();
            let b = before[2].as_secs_f64() * 1000.;
            let a = after[2].as_secs_f64() * 1000.;
            println!(
                "CPU triangle fixture {name}: exact RGBA; baseline sample predicates {old_tests}; new sample predicates {}, extra block extrema {}, rejected {}, accepted {}; same-build optimized median 5 runs: {b:.3} ms -> {a:.3} ms",
                work.sample_tests, work.extrema_tests, work.outside_blocks, work.inside_blocks,
            );
        }
    }
    #[test]
    fn bounded_worker_configuration_and_tickets() {
        assert_eq!(worker_limit(0, None), 1);
        assert_eq!(worker_limit(48, None), MAX_CPU_WORKERS);
        assert_eq!(worker_limit(6, Some("999")), 6);
        assert_eq!(worker_limit(6, Some("1")), 1);
        assert_eq!(worker_limit(6, Some("0")), 1);
        assert_eq!(worker_limit(6, Some("auto")), 6);
        assert_eq!(worker_limit(6, Some("invalid")), 6);
        let budget = CpuBudget::new(4);
        let a = budget.acquire(3);
        // Additional helpers are granted only if immediately available.
        let b = budget.acquire(4);
        assert_eq!((a.count, b.count), (3, 1));
        assert_eq!(*budget.free.lock().unwrap(), 0);
        drop(b);
        drop(a);
        assert_eq!(*budget.free.lock().unwrap(), 4);
        // Several render callers competing for tickets must never exceed
        // the process total, including the calling thread of each render.
        use std::sync::atomic::{AtomicUsize, Ordering};
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let (budget, active, peak) = (&budget, &active, &peak);
                scope.spawn(move || {
                    let ticket = budget.acquire(3);
                    let n = active.fetch_add(ticket.count, Ordering::SeqCst) + ticket.count;
                    peak.fetch_max(n, Ordering::SeqCst);
                    assert!(n <= budget.total);
                    std::thread::yield_now();
                    active.fetch_sub(ticket.count, Ordering::SeqCst);
                    drop(ticket);
                });
            }
        });
        assert!(peak.load(Ordering::SeqCst) <= 4);
        assert_eq!(*budget.free.lock().unwrap(), 4);
        assert_eq!(desired_workers(&broad_mesh(), 1), 1);
        assert_eq!(desired_workers(&broad_mesh(), 4), 4);
        let tiny = triangle([[2., 2.], [3., 2.], [2., 3.]], [1., 0., 0., 1.], 0);
        assert_eq!(desired_workers(&tiny.repeat(2000), 4), 1);
    }

    #[test]
    fn row_bands_exact_for_mask_alpha_and_crossing_edges() {
        let mut mesh = broad_mesh();
        // Noninteger sample-aligned boundaries intersect bands of 64, 86,
        // and 128 rows. Include reversed winding, translucent overlapping
        // and global masks with both intermediate and endpoint coverage.
        add(&mut mesh, [[-7., 64.125], [265., 192.875], [80., 257.]],
            [0.2, 0.8, 0.3, 0.45], 1);
        add(&mut mesh, [[12., 128.625], [233., 85.375], [290., 244.]],
            [0.7, 0.1, 0.9, 0.6], 2);
        add(&mut mesh, [[0.375, 0.125], [256.375, 256.125], [0.375, 256.125]],
            [0.8, 0.1, 0.4, 0.5], 0);
        mesh.extend(skinny_mesh().into_iter().take(6));
        let mask = masks();
        let serial = raster_with_workers(&mesh, &mask, 1);
        assert_eq!(serial, reference::<false>(&mesh, &mask).0);
        for n in 2..=4 {
            assert_eq!(raster_with_workers(&mesh, &mask, n), serial, "{n} row workers changed RGBA");
        }
        // Tile seam: world geometry overlaps both adjacent x ranges; mask
        // coordinates remain global within each tile, not band-local.
        let mut world = Vec::new();
        add(&mut world, [[200., -10.], [320., 266.], [290., 70.]], [0.21, 0.4, 0.7, 0.32], 0);
        add(&mut world, [[200., 201.], [310., 180.], [270., 1.]], [0.9, 0.2, 0.1, 0.8], 1);
        for _ in 0..2 {
            let serial = raster_with_workers(&world, &mask, 1);
            assert_eq!(raster_with_workers(&world, &mask, 3), serial);
            for v in &mut world {
                v.pos[0] -= 2.;
            }
        }
        assert_eq!(raster_with_workers(&[], &[], 4), raster_with_workers(&[], &[], 1));
    }

    #[test]
    #[ignore = "run in separate optimized same-build benchmark; no timing threshold"]
    fn cpu_parallel_measured_comparison() {
        let _timing = BENCH_TIMING.lock().unwrap();
        let detected = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        let workers = detected.clamp(1, MAX_TILE_WORKERS);
        println!("CPU row-band benchmark: available_parallelism={detected}; workers={workers} (including caller)");
        // Repeat the same exact optimized triangle workload, so the timings
        // compare serial block raster to parallel block raster, not the
        // previous unoptimized oracle. Each iteration has one tile only.
        for (name, mesh) in [
            ("skinny", skinny_mesh().repeat(3)),
            ("broad", broad_mesh().repeat(4)),
        ] {
            let serial = raster_with_workers(&mesh, &[], 1);
            let parallel = raster_with_workers(&mesh, &[], workers);
            assert_eq!(serial, parallel);
            assert!(desired_workers(&mesh, workers) == workers);
            if workers == 1 {
                println!("CPU row-band fixture {name}: exact RGBA; single available worker, no parallel speed claim");
                continue;
            }
            black_box(raster_with_workers(&mesh, &[], 1));
            black_box(raster_with_workers(&mesh, &[], workers));
            let (mut before, mut after) = (Vec::new(), Vec::new());
            for i in 0..7 {
                let mut run_before = || {
                    let start = Instant::now();
                    black_box(raster_with_workers(black_box(&mesh), &[], 1));
                    before.push(start.elapsed());
                };
                let mut run_after = || {
                    let start = Instant::now();
                    black_box(raster_with_workers(black_box(&mesh), &[], workers));
                    after.push(start.elapsed());
                };
                if i % 2 == 0 {
                    run_before();
                    run_after();
                } else {
                    run_after();
                    run_before();
                }
            }
            before.sort();
            after.sort();
            let b = before[3].as_secs_f64() * 1000.;
            let a = after[3].as_secs_f64() * 1000.;
            println!("CPU row-band fixture {name}: exact RGBA; triangles {}; 1→{workers} workers; same-build optimized median 7 runs: {b:.3} ms -> {a:.3} ms", mesh.len()/3);
        }
    }

}
