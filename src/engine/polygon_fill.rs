//! Ordered polygon paint components. Gradients are bounded, world-anchored
//! bands clipped from the same earcut triangles as legacy solid paint, so all
//! render backends use their existing identical flat-color vertex contract.
use super::{clipped_triangle, halfplane, hatch_triangle, triangle, HatchStyle, Vertex, MAX_VERTICES};
use crate::{labels, tile::Tile};
use anyhow::{ensure,Result};
use serde::{Deserialize,Serialize};

pub const MAX_POLYGON_FILLS:usize=4;
const LEVELS:f64=128.;
const MAX_FILL_WORK:usize=1_000_000;

#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(tag="kind",rename_all="snake_case",deny_unknown_fields)]
pub enum PolygonFill {
    Solid {color:[f32;4]},
    /// Reflected two-color gradient. Transition length is one ramp, not full
    /// cycle; phase remains fixed to world screen-pixel origin at native zoom.
    Linear {start:[f32;4],end:[f32;4],angle:f64,length_px:f64},
    Hatch {color:[f32;4],spacing:f64,width:f64,angle:f64},
}
impl PolygonFill {
    fn rgba(c:[f32;4])->bool {c.into_iter().all(|v|v.is_finite()&&(0. ..=1.).contains(&v))}
    pub(crate) fn validate(&self)->Result<()> {
        match self {
            Self::Solid{color}=>ensure!(Self::rgba(*color),"invalid polygon solid RGBA"),
            Self::Linear{start,end,angle,length_px}=>{
                ensure!(Self::rgba(*start)&&Self::rgba(*end)&&angle.is_finite()&&(0. ..=360.).contains(angle)
                    &&length_px.is_finite()&&(128. ..=4096.).contains(length_px),"invalid polygon gradient");
            }
            Self::Hatch{color,spacing,width,angle}=>{
                ensure!(Self::rgba(*color)&&(2. ..=64.).contains(spacing)&&(0.5..=8.).contains(width)
                    &&width<=spacing&&(0. ..=180.).contains(angle),"invalid polygon hatch component");
            }
        }
        Ok(())
    }
}

fn work_unit(work:&mut usize)->Result<()> {
    *work=work.saturating_add(1);
    ensure!(*work<=MAX_FILL_WORK,"polygon fill work budget exceeded; zoom in");
    Ok(())
}
pub(crate) fn draw_stack(out:&mut Vec<Vertex>,tri:&[[f64;2]],tile:Tile,components:&[PolygonFill],work:&mut usize,hatch_work:&mut usize)->Result<()> {
    for component in components {
        for q in tri.chunks_exact(3) {
            work_unit(work)?;
            let t=[tile.pixel(q[0]),tile.pixel(q[1]),tile.pixel(q[2])];
            match component {
                PolygonFill::Solid{color} if color[3]>0.=>clipped_triangle(out,t[0],t[1],t[2],*color,tile.size()),
                PolygonFill::Linear{start,end,angle,length_px} if start[3]>0.||end[3]>0.=>
                    gradient_triangle(out,t,tile,*start,*end,*angle,*length_px,work)?,
                PolygonFill::Hatch{color,spacing,width,angle} if color[3]>0.=>
                    hatch_triangle(out,t,tile,&HatchStyle{color:*color,spacing:*spacing,width:*width,angle:*angle},hatch_work)?,
                _=>{}
            }
            ensure!(out.len()<=MAX_VERTICES,"polygon fill vertex budget exceeded");
        }
    }
    Ok(())
}
fn gradient_triangle(out:&mut Vec<Vertex>,t:[[f64;2];3],tile:Tile,start:[f32;4],end:[f32;4],angle:f64,length:f64,work:&mut usize)->Result<()>{
    let mut poly=t.to_vec();
    let size=tile.size() as f64;
    for (n,c) in [([1.,0.],0.),([-1.,0.],-size),([0.,1.],0.),([0.,-1.],-size)] {
        poly=halfplane(&poly,n,c);
        if poly.len()<3 {return Ok(());}
    }
    let a=angle.to_radians();
    let n=[a.cos(),a.sin()];
    let origin=labels::tile_origin(tile);
    let dot=|p:[f64;2]|p[0]*n[0]+p[1]*n[1];
    let step=length/LEVELS;
    let phase=dot(origin).rem_euclid(length*2.);
    let lo=poly.iter().map(|&p|dot(p)).fold(f64::INFINITY,f64::min);
    let hi=poly.iter().map(|&p|dot(p)).fold(f64::NEG_INFINITY,f64::max);
    let first=((lo+phase)/step).floor() as i32;
    let last=((hi+phase)/step).ceil() as i32;
    for k in first..last {
        work_unit(work)?;
        let low=k as f64*step-phase;
        let high=(k+1) as f64*step-phase;
        let band=halfplane(&poly,n,low);
        let band=halfplane(&band,[-n[0],-n[1]],-high);
        let midpoint=(k as f64+0.5).rem_euclid(LEVELS*2.)/LEVELS;
        let t=(1.-(1.-midpoint).abs()) as f32;
        // Interpolate premultiplied stop colors to avoid a dark fringe at
        // transparent stops, then convert to straight input vertex channels.
        let alpha=start[3]+(end[3]-start[3])*t;
        if alpha<=0. {continue;}
        let color=[0,1,2].map(|i|((start[i]*start[3]*(1.-t)+end[i]*end[3]*t)/alpha).clamp(0.,1.));
        let color=[color[0],color[1],color[2],alpha.clamp(0.,1.)];
        for i in 1..band.len().saturating_sub(1) {triangle(out,band[0],band[i],band[i+1],color);}
        ensure!(out.len()<=MAX_VERTICES,"polygon gradient vertex budget exceeded");
    }
    Ok(())
}
