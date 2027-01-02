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
    // Number of adjacent native XYZ tiles on each axis. Ordinary Tiles
    // always have span=1; an expanded viewport preserves their zoom/scale.
    span: u8,
}
impl Tile {
    pub fn new(z: u8, x: u32, y: u32) -> Result<Self> {
        if z > MAX_ZOOM || x >= 1u32 << z || y >= 1u32 << z {
            bail!("XYZ outside supported range")
        }
        Ok(Self { z, x, y, span: 1 })
    }
    /// An aligned square native metatile. This is not a zoom change or a
    /// HiDPI tile: each 256px crop covers exactly its ordinary XYZ footprint.
    pub fn metatile(z: u8, x: u32, y: u32, span: u8) -> Result<Self> {
        let single = Self::new(z, x, y)?;
        if !matches!(span, 1 | 2 | 4) {
            bail!("metatile span must be 1, 2 or 4")
        }
        let side = u32::from(span);
        let world = 1u32 << z;
        if x % side != 0 || y % side != 0
            || x.checked_add(side).is_none_or(|v| v > world)
            || y.checked_add(side).is_none_or(|v| v > world) {
            bail!("metatile origin must be aligned and fit the native XYZ world")
        }
        Ok(Self { span, ..single })
    }
    /// Internal square footprint for a viewport. Unlike a cached metatile,
    /// its anchor need not align to its span; its native source scale is unchanged.
    pub fn viewport(z:u8,x:u32,y:u32,span:u8)->Result<Self>{
        let single=Self::new(z,x,y)?;
        let side=u32::from(span);let world=1u32<<z;
        if !(1..=16).contains(&span)||x.checked_add(side).is_none_or(|v|v>world)||y.checked_add(side).is_none_or(|v|v>world){bail!("viewport footprint outside native XYZ world")}
        Ok(Self{span,..single})
    }
    pub fn span(self) -> u8 { self.span }
    pub fn size(self) -> u32 { SIZE * u32::from(self.span) }
    pub fn is_metatile(self) -> bool { self.span != 1 }
    fn anchor_tile(self) -> Self { Self { span: 1, ..self } }
    pub fn bounds(self) -> [f64; 4] {
        let span = 2.0 * ORIGIN / (1u32 << self.z) as f64;
        let x = -ORIGIN + self.x as f64 * span;
        let y = ORIGIN - self.y as f64 * span;
        let viewport = span * f64::from(self.span);
        [x, y - viewport, x + viewport, y]
    }
    pub fn padded_bounds(self, px: f64) -> [f64; 4] {
        let [a, b, c, d] = self.bounds();
        let [left, _, right, _] = self.anchor_tile().bounds();
        let pad = (right - left) * px / SIZE as f64;
        [a - pad, b - pad, c + pad, d + pad]
    }
    pub fn lonlat_bounds(self, px: f64) -> [f64; 4] {
        let [a, b, c, d] = self.padded_bounds(px);
        let p = unproject([a, b]);
        let q = unproject([c, d]);
        [p[0].max(-180.), p[1], q[0].min(180.), q[1]]
    }
    /// Reuse native anchor bounds for a geometry's repeated projections.
    /// Keep the original division then multiply; reciprocal substitution or
    /// expanded metatile bounds would alter floating-point geometry.
    pub(crate) fn pixel_projection(self) -> PixelProjection {
        let [a,b,c,d]=self.anchor_tile().bounds();
        PixelProjection{left:a,top:d,width:c-a,height:d-b}
    }
    pub fn pixel(self, p: [f64; 2]) -> [f64; 2] {
        // Retain the native 256px coordinate conversion. A metatile
        // merely allows coordinates beyond its north-west native tile.
        let [a, b, c, d] = self.anchor_tile().bounds();
        [
            (p[0] - a) / (c - a) * SIZE as f64,
            (d - p[1]) / (d - b) * SIZE as f64,
        ]
    }
}
#[derive(Clone,Copy)]
pub(crate) struct PixelProjection{left:f64,top:f64,width:f64,height:f64}
impl PixelProjection{
    #[inline]
    pub(crate) fn pixel(self,p:[f64;2])->[f64;2]{
        [(p[0]-self.left)/self.width*SIZE as f64,(self.top-p[1])/self.height*SIZE as f64]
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
    fn native_metatile_has_same_zoom_pixel_grid_and_bounded_alignment() {
        let t=Tile::metatile(4,4,6,2).unwrap();
        let a=Tile::new(4,4,6).unwrap();
        let b=Tile::new(4,5,7).unwrap();
        assert_eq!(t.size(),512);
        assert_eq!(t.z,a.z);
        assert_ne!(t,a);
        let [x0,_,_,y1]=a.bounds();
        let [_,y0,x1,_]=b.bounds();
        for (actual,expected) in t.bounds().into_iter().zip([x0,y0,x1,y1]) {
            assert!((actual-expected).abs()<1e-8);
        }
        let p=[x1,y0];let pixel=t.pixel(p);
        assert!((pixel[0]-512.).abs()<1e-6 && (pixel[1]-512.).abs()<1e-6);
        let pad=t.padded_bounds(10.);
        let single=a.padded_bounds(10.);
        assert_eq!(pad[0],single[0]);assert_eq!(pad[3],single[3]);
        assert!(Tile::metatile(0,0,0,2).is_err());
        assert!(Tile::metatile(4,5,6,2).is_err());
        assert!(Tile::metatile(4,12,12,8).is_err());
        assert_eq!(Tile::metatile(4,5,7,1).unwrap(),b);
    }
    #[test]
    fn reused_native_projection_is_bit_exact(){
        for z in 0..=MAX_ZOOM{
            let n=1u32<<z;
            for (x,y) in [(0,0),(n/2,n/2),(n-1,n-1)]{
                let t=Tile::new(z,x,y).unwrap();
                for tile in [Some(t),Tile::metatile(z,x,y,2).ok(),Tile::metatile(z,x,y,4).ok()].into_iter().flatten(){
                    let [a,b,c,d]=tile.bounds();
                    for p in [[a,b],[c,d],[(a+c)/2.,(b+d)/2.],[a-1e-10,d+1e-10],[c+1e-9,b-1e-9],[0.,-0.]]{
                        assert_eq!(tile.pixel(p).map(f64::to_bits),tile.pixel_projection().pixel(p).map(f64::to_bits));
                    }
                }
            }
        }
    }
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
