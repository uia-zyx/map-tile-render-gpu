//! Reusable geometric marker components positioned on complete source paths.
//! The phase and tangent use global projected pixels, never the clipped tile
//! path. Only anchors near the exact output rectangle are enumerated.
use super::{labels,clip_rect,point_shape_rotated,SymbolComponent,Tile,Vertex,MAX_VERTICES};
use anyhow::{ensure,Result};
use serde::{Deserialize,Serialize};

const MAX_ANCHORS:usize=4096;
const MAX_SEGMENTS:usize=4_000_000;
#[derive(Clone,Copy,Debug,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum MarkerPlacement{Interval,Start,End,Vertices,Interior}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub enum MarkerOrientation{Screen,Tangent,Perpendicular}
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryMarkers{
    pub placement:MarkerPlacement,
    pub orientation:MarkerOrientation,
    pub spacing_px:f64,
    pub phase_px:f64,
    pub min_zoom:u8,
    pub max_zoom:u8,
    pub components:Vec<SymbolComponent>,
}
impl GeometryMarkers{
    pub(super) fn validate(&self)->Result<()>{
        ensure!((8. ..=512.).contains(&self.spacing_px)&&(-2048. ..=2048.).contains(&self.phase_px)
            &&self.min_zoom<=self.max_zoom&&self.max_zoom<=22
            &&(1..=8).contains(&self.components.len()),"invalid geometry marker spacing, phase, scale range or component count");
        ensure!(self.placement!=MarkerPlacement::Interior||self.orientation==MarkerOrientation::Screen,
            "interior marker orientation must be screen");
        for component in &self.components{component.validate()?;}
        Ok(())
    }
    pub(super) fn active(&self,z:u8)->bool{
        (self.min_zoom..=self.max_zoom).contains(&z)&&self.components.iter().any(|c|c.color[3]>0.)
    }
    /// Rotation-invariant support radius of all component geometry and offsets.
    pub(super) fn extent(&self)->f64{
        self.components.iter().filter(|c|c.color[3]>0.)
            .map(|c|c.offset[0].hypot(c.offset[1])+c.extent())
            .fold(0.,f64::max)
    }
    fn angle(&self,tangent:f64)->f64{match self.orientation{
        MarkerOrientation::Screen=>0.,MarkerOrientation::Tangent=>tangent,
        MarkerOrientation::Perpendicular=>tangent+90.,
    }}
    fn anchors<F>(&self,points:&[[f64;2]],tile:Tile,budget:&mut MarkerBudget,mut emit:F)->Result<()>
    where F:FnMut([f64;2],f64)->Result<()>{
        if !self.active(tile.z)||self.placement==MarkerPlacement::Interior||points.len()<2{return Ok(());}
        budget.segments=budget.segments.saturating_add(points.len()-1);
        ensure!(budget.segments<=MAX_SEGMENTS,"geometry marker path budget exceeded");
        let search=labels::tile_search_rect(tile,self.extent()+2.);
        let mut visible=|p:[f64;2],tangent:f64|->Result<()>{
            if p[0]>=search[0]&&p[0]<=search[2]&&p[1]>=search[1]&&p[1]<=search[3]{
                budget.anchor()?;emit(p,self.angle(tangent))?;
            }Ok(())
        };
        let spacing=self.spacing_px;
        let phase=self.phase_px.rem_euclid(spacing);
        let mut distance=0.;
        let mut last_segment=None;
        let closed=points.first()==points.last();
        for seg in points.windows(2){
            let a=labels::world_pixel(tile.z,seg[0]);let b=labels::world_pixel(tile.z,seg[1]);
            let dx=b[0]-a[0];let dy=b[1]-a[1];let d=dx.hypot(dy);
            if d<1e-8{continue;}
            let tangent=dy.atan2(dx).to_degrees();
            match self.placement{
                MarkerPlacement::Start=>{visible(a,tangent)?;return Ok(());}
                MarkerPlacement::End=>{}
                MarkerPlacement::Vertices=>visible(a,tangent)?,
                MarkerPlacement::Interval=>{
                    if let Some((lo,hi))=clip_rect(a,b,search){
                        let begin=distance+lo*d;let end=distance+hi*d;
                        let first=((begin-phase)/spacing).ceil().max(0.) as u64;
                        let last=((end-phase)/spacing).floor().max(-1.) as i64;
                        for n in first..=(last.max(0) as u64){
                            if last<0{break;}
                            let at=phase+n as f64*spacing;
                            // Half-open segments: at a common vertex, the
                            // outgoing tangent owns the single anchor.
                            if at<begin||at>end||at<distance||at>=distance+d{continue;}
                            let u=(at-distance)/d;
                            visible([a[0]+u*dx,a[1]+u*dy],tangent)?;
                        }
                    }
                }
                MarkerPlacement::Interior=>unreachable!(),
            }
            distance+=d;
            last_segment=Some((b,tangent));
        }
        if let Some((p,tangent))=last_segment{
            if self.placement==MarkerPlacement::End||(self.placement==MarkerPlacement::Vertices&&!closed){visible(p,tangent)?;}
        }
        Ok(())
    }
    fn draw_anchor(&self,out:&mut Vec<Vertex>,tile:Tile,world:[f64;2],angle:f64)->Result<()>{
        let origin=labels::tile_origin(tile);let p=[world[0]-origin[0],world[1]-origin[1]];
        let (sin,cos)=angle.to_radians().sin_cos();
        for c in self.components.iter().filter(|c|c.color[3]>0.){
            let center=[p[0]+c.offset[0]*cos-c.offset[1]*sin,p[1]+c.offset[0]*sin+c.offset[1]*cos];
            let extent=c.extent();let edge=tile.size() as f64;
            if center[0]< -extent||center[0]>edge+extent||center[1]< -extent||center[1]>edge+extent{continue;}
            point_shape_rotated(out,center,c.radius,c.shape,c.color,tile.size(),c.angle+angle);
            ensure!(out.len()<=MAX_VERTICES,"geometry marker vertex budget exceeded");
        }
        Ok(())
    }
    pub(super) fn draw_path(&self,out:&mut Vec<Vertex>,tile:Tile,points:&[[f64;2]],budget:&mut MarkerBudget)->Result<()>{
        self.anchors(points,tile,budget,|p,a|self.draw_anchor(out,tile,p,a))
    }
    pub(super) fn draw_interior(&self,out:&mut Vec<Vertex>,tile:Tile,anchor:Option<[f64;2]>,budget:&mut MarkerBudget)->Result<()>{
        if self.placement!=MarkerPlacement::Interior||!self.active(tile.z){return Ok(());}
        let Some(p)=anchor.map(|p|labels::world_pixel(tile.z,p))else{return Ok(());};
        let r=labels::tile_search_rect(tile,self.extent()+2.);
        if p[0]>=r[0]&&p[0]<=r[2]&&p[1]>=r[1]&&p[1]<=r[3]{
            budget.anchor()?;self.draw_anchor(out,tile,p,0.)?;
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct MarkerBudget{anchors:usize,segments:usize}
impl MarkerBudget{
    fn anchor(&mut self)->Result<()>{self.anchors+=1;ensure!(self.anchors<=MAX_ANCHORS,"geometry marker anchor budget exceeded");Ok(())}
}

#[cfg(test)]
mod tests{
    use super::*;
    use super::super::SymbolShape;
    use crate::tile::{ORIGIN,SIZE};
    fn world(z:u8,p:[f64;2])->[f64;2]{
        let n=(1u64<<z) as f64*SIZE as f64/(2.*ORIGIN);
        [p[0]/n-ORIGIN,ORIGIN-p[1]/n]
    }
    fn marker(placement:MarkerPlacement,orientation:MarkerOrientation)->GeometryMarkers{
        GeometryMarkers{placement,orientation,spacing_px:32.,phase_px:16.,min_zoom:0,max_zoom:22,
            components:vec![SymbolComponent{shape:SymbolShape::Triangle,radius:5.,color:[1.,0.,0.,1.],offset:[8.,0.],angle:90.}]}
    }
    fn anchors(m:&GeometryMarkers,tile:Tile,points:&[[f64;2]])->Vec<([f64;2],f64)>{
        let mut found=Vec::new();m.anchors(points,tile,&mut MarkerBudget::default(),|p,a|{found.push((p,a));Ok(())}).unwrap();found
    }
    #[test]fn phase_tangent_clip_and_geometry_modes(){
        let z=4;let x=8;let y=6;let origin=[x as f64*256.,y as f64*256.];
        let p=|dx,dy|world(z,[origin[0]+dx,origin[1]+dy]);
        let points=[p(-48.,100.),p(112.,100.),p(112.,100.),p(272.,100.),p(272.,228.),p(370.,228.)];
        let left=Tile::new(z,x,y).unwrap();let right=Tile::new(z,x+1,y).unwrap();
        let m=marker(MarkerPlacement::Interval,MarkerOrientation::Tangent);
        let a=anchors(&m,left,&points);let b=anchors(&m,right,&points);
        assert!(a.len()>5&&b.len()>3);
        // The global phase emits the seam-neighbor symbol exactly once in
        // each tile's padded support with an identical world anchor/tangent.
        let overlap=a.iter().filter(|v|b.contains(v)).collect::<Vec<_>>();
        assert!(!overlap.is_empty(),"same anchor on two adjacent contexts");
        assert!(a.iter().any(|(p,angle)|(p[0]-(origin[0]+0.)).abs()<1e-6&&angle.abs()<1e-6));
        assert!(b.iter().any(|(_,angle)|(*angle-90.).abs()<1e-6));
        let v=anchors(&marker(MarkerPlacement::Vertices,MarkerOrientation::Perpendicular),left,&points);
        assert_eq!(v.iter().filter(|(p,_)|(p[0]-(origin[0]+112.)).abs()<1e-6).count(),1);
        assert!(v.iter().any(|(p,a)|(p[0]-(origin[0]+112.)).abs()<1e-6&&(*a-90.).abs()<1e-6));
        assert!(v.iter().any(|(p,a)|(p[0]-(origin[0]+272.)).abs()<1e-6&&(*a-180.).abs()<1e-6));
        assert_eq!(anchors(&marker(MarkerPlacement::Start,MarkerOrientation::Screen),left,&points).len(),0);
        assert_eq!(anchors(&marker(MarkerPlacement::End,MarkerOrientation::Screen),right,&points).len(),1);
        let ring=[p(20.,20.),p(60.,20.),p(60.,60.),p(20.,20.)];
        assert_eq!(anchors(&marker(MarkerPlacement::Vertices,MarkerOrientation::Screen),left,&ring).len(),3);
    }
    #[test]fn marker_limits_and_rejection(){
        let mut m=marker(MarkerPlacement::Interval,MarkerOrientation::Tangent);
        assert!(m.validate().is_ok());m.spacing_px=7.;assert!(m.validate().is_err());m.spacing_px=32.;
        m.phase_px=f64::NAN;assert!(m.validate().is_err());m.phase_px=0.;
        m.placement=MarkerPlacement::Interior;assert!(m.validate().is_err());
        m.orientation=MarkerOrientation::Screen;assert!(m.validate().is_ok());
        m.min_zoom=20;m.max_zoom=19;assert!(m.validate().is_err());
        let mut budget=MarkerBudget{anchors:MAX_ANCHORS,segments:0};assert!(budget.anchor().is_err());
    }
}
