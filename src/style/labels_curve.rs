//! Opt-in shaped text along an immutable world-pixel path. Independent
//! implementation: retain complete Unicode visual runs and cluster offsets,
//! then bend clusters using local path tangents. No feature or text mutation.
use super::{font, frozen_font_data, blend, HaloKernel, LabelStyle, MAX_HEIGHT, MAX_TEXT_CHARS, MAX_WIDTH};
use anyhow::Result;
use rstar::AABB;
use std::collections::BTreeMap;
use unicode_bidi::BidiInfo;
use unicode_script::{Script,UnicodeScript};

const MAX_SHAPED_GLYPHS:usize=MAX_TEXT_CHARS*2;
const MAX_LINE_POINTS:usize=100_000;
const MAX_CURVE_WORK:usize=12_000_000;
#[derive(Clone,Debug)]
struct RunGlyph{id:u16,cluster:f64,offset:[f64;2],size:[usize;2]}
#[derive(Clone,Debug)]
pub(crate) struct CurveRun{glyphs:Vec<RunGlyph>,pub width:i32,pub height:i32,pub size:f32}

// Common punctuation and combining marks stay with their neighboring script;
// bidi visual order is resolved before shaping, including mixed-direction text.
fn script_runs(text:&str)->Vec<std::ops::Range<usize>>{
    let mut ranges=Vec::new();let mut start=0;let mut script=None;
    for (at,ch) in text.char_indices(){let next=ch.script();
        if matches!(next,Script::Common|Script::Inherited|Script::Unknown){continue;}
        if let Some(old)=script{if old!=next {ranges.push(start..at);start=at;}}
        script=Some(next);
    }
    if start<text.len(){ranges.push(start..text.len());}ranges
}
impl CurveRun{
    pub(crate) fn glyph_count(&self)->usize{self.glyphs.len()}
    pub(crate) fn shape(text:&str,s:&LabelStyle,size:f32)->Result<Option<Self>>{
        if text.is_empty()||text.contains('\n')||text.chars().count()>MAX_TEXT_CHARS{return Ok(None);}
        let data=frozen_font_data(s.face())?;
        let face=rustybuzz::Face::from_slice(data,0).ok_or_else(||anyhow::anyhow!("cannot shape configured font"))?;
        let font=font(s.face())?;let scale=size as f64/face.units_per_em() as f64;
        let bidi=BidiInfo::new(text,None);if bidi.paragraphs.len()!=1{return Ok(None);}
        let para=&bidi.paragraphs[0];let (levels,visual)=bidi.visual_runs(para,para.range.clone());
        let mut glyphs=Vec::new();let mut pen=0.;let mut lo=[0.,f64::INFINITY];let mut hi=[0.,f64::NEG_INFINITY];let mut shaped=0;
        for range in visual{
            let rtl=levels[range.start].is_rtl();let part=&text[range];let mut scripts=script_runs(part);if rtl{scripts.reverse();}
            for run in scripts {
                let mut buf=rustybuzz::UnicodeBuffer::new();buf.push_str(&part[run]);
                buf.set_direction(if rtl{rustybuzz::Direction::RightToLeft}else{rustybuzz::Direction::LeftToRight});buf.guess_segment_properties();
                let shaped_run=rustybuzz::shape(&face,&[],buf);let infos=shaped_run.glyph_infos();let pos=shaped_run.glyph_positions();
                shaped+=infos.len();if shaped>MAX_SHAPED_GLYPHS{return Ok(None);}
                // The horizontal shaping convention advances visual glyphs
                // left-to-right even when the logical run was RTL. No manual
                // reversing of characters or splitting combining clusters.
                let mut i=0;
                while i<infos.len(){let mut end=i+1;while end<infos.len()&&infos[end].cluster==infos[i].cluster{end+=1;}
                    let advance=pos[i..end].iter().map(|p|p.x_advance as f64*scale).sum::<f64>();
                    if !advance.is_finite()||advance< -0.001{return Ok(None);}
                    let cluster=pen+advance/2.;
                    for n in i..end{
                        let Ok(id)=u16::try_from(infos[n].glyph_id)else{return Ok(None);};if id==0{return Ok(None);} // missing glyph: omit, never tofu
                        let m=font.metrics_indexed(id,size);
                        if m.width>0&&m.height>0 {
                            let cx=pen+pos[n].x_offset as f64*scale+m.xmin as f64+m.width as f64/2.;
                            let cy=-pos[n].y_offset as f64*scale-m.ymin as f64-m.height as f64/2.;
                            lo[0]=lo[0].min(cx-m.width as f64/2.);hi[0]=hi[0].max(cx+m.width as f64/2.);
                            lo[1]=lo[1].min(cy-m.height as f64/2.);hi[1]=hi[1].max(cy+m.height as f64/2.);
                            glyphs.push(RunGlyph{id,cluster,offset:[cx-cluster,cy],size:[m.width,m.height]});
                        }
                        pen+=pos[n].x_advance as f64*scale;
                    }
                    i=end;
                }
            }
        }
        if glyphs.is_empty()||!pen.is_finite(){return Ok(None);}
        hi[0]=hi[0].max(pen);let center=[(hi[0]+lo[0])/2.,(hi[1]+lo[1])/2.];
        let pad=s.halo_width.ceil() as i32+2;let width=(hi[0]-lo[0]).ceil() as i32+2*pad;let height=(hi[1]-lo[1]).ceil() as i32+2*pad;
        if !(1..=MAX_WIDTH).contains(&width)||!(1..=MAX_HEIGHT).contains(&height){return Ok(None);}
        for g in &mut glyphs{g.cluster-=center[0];g.offset[1]-=center[1];}
        Ok(Some(Self{glyphs,width,height,size}))
    }
}
#[derive(Debug)]
pub(crate) struct CurvePath{points:Vec<[f64;2]>,lengths:Vec<f64>}
impl CurvePath{
    pub(crate) fn new(points:&[[f64;2]],z:u8)->Option<Self>{
        if points.len()<2||points.len()>MAX_LINE_POINTS{return None;}
        let mut p=Vec::with_capacity(points.len());let mut d=Vec::with_capacity(points.len());
        for c in points{let c=super::world_pixel(z,*c);if let Some(&v)=p.last(){let v:[f64;2]=v;let len=(c[0]-v[0]).hypot(c[1]-v[1]);if len<1e-8{continue;}d.push(d.last().copied().unwrap_or(0.)+len);}else{d.push(0.);}p.push(c);}
        if p.len()<2||!d.last()?.is_finite(){return None;}Some(Self{points:p,lengths:d})
    }
    fn total(&self)->f64{*self.lengths.last().unwrap()}
    fn at(&self,t:f64)->[f64;2]{let t=t.clamp(0.,self.total());let i=self.lengths.partition_point(|d|*d<=t).saturating_sub(1).min(self.points.len()-2);let u=(t-self.lengths[i])/(self.lengths[i+1]-self.lengths[i]);let a=self.points[i];let b=self.points[i+1];[a[0]+u*(b[0]-a[0]),a[1]+u*(b[1]-a[1])]}
    pub(crate) fn place(&self,run:&CurveRun,t:f64,s:&LabelStyle)->Option<CurvePlacement>{
        let half=run.width as f64/2.;if t-half<0.||t+half>self.total(){return None;}
        let a=self.at(t-half);let b=self.at(t+half);let dx=b[0]-a[0];let dy=b[1]-a[1];if dx.hypot(dy)<half{return None;}
        let direction=if dx<0.||dx.abs()<1e-8&&dy<0.{-1.}else{1.};let overall=(direction*dy).atan2(direction*dx);
        let mut placed=Vec::with_capacity(run.glyphs.len());let mut lo=[f64::INFINITY;2];let mut hi=[f64::NEG_INFINITY;2];let mut last=None::<(f64,f64)>;
        let max_turn=s.max_turn_deg.unwrap_or(25.).to_radians();let pad=s.halo_width.ceil() as usize+2;
        for g in &run.glyphs{
            let distance=t+direction*g.cluster;let center=self.at(distance);let a=self.at(distance-2.);let b=self.at(distance+2.);
            let dx=direction*(b[0]-a[0]);let dy=direction*(b[1]-a[1]);if dx.hypot(dy)<1e-7{return None;}
            let angle=dy.atan2(dx);
            let delta=|a:f64,b:f64|(a-b+std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)-std::f64::consts::PI;
            if delta(angle,overall).abs()>80f64.to_radians(){return None;}
            if let Some((cluster,previous))=last {if cluster!=g.cluster&&delta(angle,previous).abs()>max_turn{return None;}}
            last=Some((g.cluster,angle));let (sin,cos)=angle.sin_cos();
            // Every glyph in the same shaped cluster has the same tangent:
            // kerning, offsets and combining marks remain coherent.
            let p=[center[0]+cos*g.offset[0]-sin*g.offset[1]+s.offset_px[0],center[1]+sin*g.offset[0]+cos*g.offset[1]+s.offset_px[1]].map(|x|(x*4.).round()/4.);
            let w=(g.size[0]+2*pad) as f64/2.;let h=(g.size[1]+2*pad) as f64/2.;
            let ext=[cos.abs()*w+sin.abs()*h+1.,sin.abs()*w+cos.abs()*h+1.];
            let bound=[p[0]-ext[0],p[1]-ext[1],p[0]+ext[0],p[1]+ext[1]];
            for i in 0..2{lo[i]=lo[i].min(bound[i]);hi[i]=hi[i].max(bound[i+2]);}
            placed.push(PlacedGlyph{id:g.id,center:p,angle,bound});
        }
        if !lo[0].is_finite(){return None;}
        Some(CurvePlacement{glyphs:placed,bounds:AABB::from_corners(lo,hi),anchor:s.displaced(self.at(t)),angle:overall})
    }
}
#[derive(Clone,Debug)]
struct PlacedGlyph{id:u16,center:[f64;2],angle:f64,bound:[f64;4]}
#[derive(Clone,Debug)]
pub(crate) struct CurvePlacement{glyphs:Vec<PlacedGlyph>,pub bounds:AABB<[f64;2]>,pub anchor:[f64;2],pub angle:f64}
struct Mask{w:usize,h:usize,text:Vec<u8>,halo:Vec<u8>}
#[derive(Default)]
pub(crate) struct CurveMaskCache{masks:BTreeMap<(u16,u32),Mask>,work:usize}
impl CurveMaskCache{
    fn get(&mut self,id:u16,size:f32,s:&LabelStyle,kernel:Option<&HaloKernel>)->Result<&Mask>{
        let key=(id,size.to_bits());if !self.masks.contains_key(&key){
            if self.masks.len()>=4096{return Err(crate::render_failure::RenderWorkLimit("label_budget","curved label glyph cache budget exceeded").into());}
            let (m,pixels)=font(s.face())?.rasterize_indexed(id,size);let pad=s.halo_width.ceil() as usize+2;
            let w=m.width+2*pad;let h=m.height+2*pad;if w*h>16384{return Err(crate::render_failure::RenderWorkLimit("label_budget","curved glyph mask too large").into());}
            let mut text=vec![0;w*h];for y in 0..m.height{text[(y+pad)*w+pad..(y+pad)*w+pad+m.width].copy_from_slice(&pixels[y*m.width..(y+1)*m.width]);}
            let halo=kernel.map_or_else(||vec![0;text.len()],|k|k.dilate(&text,w,h));self.masks.insert(key,Mask{w,h,text,halo});
        }Ok(&self.masks[&key])
    }
}
impl CurvePlacement{
    pub(super) fn paint(&self,size:f32,s:&LabelStyle,origin:[f64;2],width:usize,height:usize,rgba:&mut[u8],cache:&mut CurveMaskCache,kernel:Option<&HaloKernel>)->Result<()>{
        let limit=|v:f64,axis:usize,upper:bool|{let v=v-origin[axis];let v=if upper{v.ceil()}else{v.floor()};v.clamp(0.,if axis==0{width}else{height}as f64)as usize};
        let lo=self.bounds.lower();let hi=self.bounds.upper();let x0=limit(lo[0],0,false);let y0=limit(lo[1],1,false);let x1=limit(hi[0],0,true);let y1=limit(hi[1],1,true);if x0>=x1||y0>=y1{return Ok(());}
        let w=x1-x0;let h=y1-y0;let mut ink=vec![0u8;w*h];let mut halo=vec![0u8;w*h];
        for g in &self.glyphs{
            let gx0=limit(g.bound[0],0,false).max(x0);let gy0=limit(g.bound[1],1,false).max(y0);let gx1=limit(g.bound[2],0,true).min(x1);let gy1=limit(g.bound[3],1,true).min(y1);if gx0>=gx1||gy0>=gy1{continue;}
            cache.work=cache.work.saturating_add((gx1-gx0)*(gy1-gy0));if cache.work>MAX_CURVE_WORK{return Err(crate::render_failure::RenderWorkLimit("label_budget","curved label paint budget exceeded").into());}
            let m=cache.get(g.id,size,s,kernel)?;let (sin,cos)=g.angle.sin_cos();
            for y in gy0..gy1{for x in gx0..gx1{
                let dx=origin[0]+x as f64+0.5-g.center[0];let dy=origin[1]+y as f64+0.5-g.center[1];
                let u=cos*dx+sin*dy+m.w as f64/2.-0.5;let v=-sin*dx+cos*dy+m.h as f64/2.-0.5;
                let ix=u.floor()as i32;let iy=v.floor()as i32;let tx=(u-u.floor())as f32;let ty=(v-v.floor())as f32;
                let sample=|mask:&[u8]|->u8{let at=|x:i32,y:i32|if x>=0&&y>=0&&x<m.w as i32&&y<m.h as i32{mask[y as usize*m.w+x as usize]as f32}else{0.};((at(ix,iy)*(1.-tx)+at(ix+1,iy)*tx)*(1.-ty)+(at(ix,iy+1)*(1.-tx)+at(ix+1,iy+1)*tx)*ty).round()as u8};
                let n=(y-y0)*w+x-x0;ink[n]=ink[n].max(sample(&m.text));halo[n]=halo[n].max(sample(&m.halo));
            }}
        }
        // Composite the union of all glyph halo masks first, then text. This
        // prevents one character's halo from erasing neighboring glyph ink.
        for y in 0..h{for x in 0..w{let n=y*w+x;let i=((y+y0)*width+x+x0)*4;blend(&mut rgba[i..i+4],s.halo,halo[n]as f32/255.);blend(&mut rgba[i..i+4],s.color,ink[n]as f32/255.);}}
        Ok(())
    }
}


/// Proof-only measured curve fragment. The existing Tangent source
/// profile carries absolute path measures; FollowCurve additionally needs
/// every shaped cluster and its tangent sample on the same contiguous
/// source fragment. Never clamp a missing interior fragment to an endpoint.
/// The compiler must separately prove sufficient physical source halo and
/// original-vs-quantized fidelity before this can become an active profile.
#[cfg(test)]
struct MeasuredCurveFragment{path:CurvePath,start:f64,end:f64,total:f64}
#[cfg(test)]
impl MeasuredCurveFragment{
    fn new_world_pixels(points:Vec<[f64;2]>,absolute:Vec<f64>,total:f64)->Result<Self>{
        anyhow::ensure!((2..=MAX_LINE_POINTS).contains(&points.len())&&absolute.len()==points.len(),"invalid measured curve fragment size");
        anyhow::ensure!(points.iter().flatten().all(|v|v.is_finite())&&total.is_finite()&&total>0.&&absolute.iter().all(|d|d.is_finite())&&absolute.windows(2).all(|p|p[0]<p[1]),"invalid measured curve fragment order");
        let start=absolute[0];let end=*absolute.last().unwrap();
        anyhow::ensure!(start>=0.&&end<=total,"measured curve fragment outside source distance");
        let lengths=absolute.into_iter().map(|d|d-start).collect();
        Ok(Self{path:CurvePath{points,lengths},start,end,total})
    }
    fn place_global(&self,run:&CurveRun,t:f64,s:&LabelStyle)->Result<Option<CurvePlacement>>{
        anyhow::ensure!(t.is_finite(),"invalid measured curve label distance");
        let half=run.width as f64/2.;
        if t-half<0.||t+half>self.total{return Ok(None);}
        // A shape can place a glyph cluster just beyond the nominal text
        // width. Cover the actual cluster offsets and ±2 px derivative
        // samples, irrespective of label reading direction.
        let radius=run.glyphs.iter().map(|g|g.cluster.abs()+2.).fold(half,f64::max);
        let lo=(t-radius).max(0.);let hi=(t+radius).min(self.total);
        anyhow::ensure!(lo>=self.start&&hi<=self.end,"measured curved label path coverage incomplete");
        Ok(self.path.place(run,t-self.start,s))
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn style()->LabelStyle{LabelStyle{placement:super::super::Placement::Line,line_layout:super::super::LineLabelLayout::FollowCurve,max_turn_deg:Some(35.),..Default::default()}}
    fn path(points:Vec<[f64;2]>)->CurvePath{let mut lengths=vec![0.];for pair in points.windows(2){let [a,b]=pair else{unreachable!()};lengths.push(lengths.last().unwrap()+(b[0]-a[0]).hypot(b[1]-a[1]));}CurvePath{points,lengths}}
    #[test]
    fn shaped_curves_preserve_visual_runs_and_clusters(){
        let s=style();s.validate().unwrap();
        let a=CurveRun::shape("Тулица",&s,14.).unwrap().unwrap();assert_eq!(a.glyphs.len(),6);
        let rtl=CurveRun::shape("نهر",&s,18.).unwrap().unwrap();assert_eq!(rtl.glyphs.len(),3);
        let f=font(s.face()).unwrap();let nominal="نهر".chars().map(|c|f.lookup_glyph_index(c)).collect::<Vec<_>>();
        assert_ne!(rtl.glyphs.iter().map(|g|g.id).collect::<Vec<_>>(),nominal,"Arabic contextual shaping must not use isolated character sequence");
        let mixed=CurveRun::shape("River نهر Тула",&s,14.).unwrap().unwrap();assert!(mixed.glyphs.len()>8);
        let combining=CurveRun::shape("A\u{301}ffi",&s,14.).unwrap().unwrap();assert!(combining.glyphs.len()<=5);
        assert!(CurveRun::shape("\n",&s,14.).unwrap().is_none());
    }
    #[test]
    fn curved_paint_work_limit_is_typed_not_an_internal_failure(){
        let s=style();let run=CurveRun::shape("Дорога",&s,16.).unwrap().unwrap();
        let p=path(vec![[5.,105.],[85.,107.],[120.,117.],[158.,136.],[205.,143.],[250.,145.]]);
        let placed=p.place(&run,p.lengths[3],&s).unwrap();
        let mut target=vec![0;256*256*4];
        let mut cache=CurveMaskCache{work:MAX_CURVE_WORK,..Default::default()};
        let err=placed.paint(16.,&s,[0.,0.],256,256,&mut target,&mut cache,None).unwrap_err();
        assert_eq!(err.downcast_ref::<crate::render_failure::RenderWorkLimit>(),
                   Some(&crate::render_failure::RenderWorkLimit("label_budget","curved label paint budget exceeded")));
    }
    #[test]
    fn overlapping_curved_road_names_respect_priority_without_double_paint(){
        let s=style();
        let p=path(vec![[5.,105.],[85.,107.],[120.,117.],[158.,136.],[205.,143.],[250.,145.]]);
        let run=CurveRun::shape("Длинная улица",&s,16.).unwrap().unwrap();
        let lower=CurveRun::shape("Другая улица",&s,16.).unwrap().unwrap();
        let t=p.lengths[3];
        let high=p.place(&run,t,&s).unwrap();
        let low=p.place(&lower,t,&s).unwrap();
        let make_high=||super::super::Candidate::new_curve(high.clone(),"Длинная улица".into(),10.,1,&run);
        let make_low=||super::super::Candidate::new_curve(low.clone(),"Другая улица".into(),1.,2,&lower);
        let mut expected=vec![0;256*256*4];let mut actual=expected.clone();let mut lower_only=expected.clone();
        super::super::paint_candidates(vec![make_high()],&s,[0.,0.],256,256,&mut expected).unwrap();
        super::super::paint_candidates(vec![make_low(),make_high()],&s,[0.,0.],256,256,&mut actual).unwrap();
        super::super::paint_candidates(vec![make_low()],&s,[0.,0.],256,256,&mut lower_only).unwrap();
        assert!(expected.chunks_exact(4).any(|p|p[3]>0));
        assert_ne!(expected,lower_only);assert_eq!(actual,expected);
    }
    #[test]
    fn bent_glyph_path_is_byte_exact_across_adjacent_targets_and_rejects_sharp_turn(){
        let s=style();let run=CurveRun::shape("Северная река",&s,16.).unwrap().unwrap();
        let p=path(vec![[100.,80.],[192.,85.],[228.,95.],[256.,110.],[280.,128.],[320.,135.],[400.,139.]]);
        let t=p.lengths[3];let c=p.place(&run,t,&s).unwrap();
        let min=c.glyphs.iter().map(|g|g.angle).fold(f64::INFINITY,f64::min);let max=c.glyphs.iter().map(|g|g.angle).fold(f64::NEG_INFINITY,f64::max);assert!(max-min>0.15,"glyphs must have distinct tangents");
        let make=||super::super::Candidate::new_curve(c.clone(),"Северная река".into(),1.,1,&run);
        let mut a=vec![0;256*256*4];let mut b=a.clone();let mut wide=vec![0;512*256*4];
        super::super::paint_candidates(vec![make()],&s,[0.,0.],256,256,&mut a).unwrap();
        super::super::paint_candidates(vec![make()],&s,[256.,0.],256,256,&mut b).unwrap();
        super::super::paint_candidates(vec![make()],&s,[0.,0.],512,256,&mut wide).unwrap();
        assert!(a.chunks_exact(4).any(|p|p[3]>0)&&b.chunks_exact(4).any(|p|p[3]>0));
        for y in 0..256{assert_eq!(&wide[y*512*4..(y*512+256)*4],&a[y*256*4..(y+1)*256*4]);assert_eq!(&wide[(y*512+256)*4..(y+1)*512*4],&b[y*256*4..(y+1)*256*4]);}
        let sharp=path(vec![[100.,100.],[256.,100.],[256.,240.]]);let mut strict=s.clone();strict.max_turn_deg=Some(5.);assert!(sharp.place(&run,sharp.lengths[1],&strict).is_none());
    }
    #[test]
    fn measured_curves_use_complete_global_glyph_window_across_fragments()->Result<()>{
        let s=style();let run=CurveRun::shape("Северная река نهر",&s,16.)?.unwrap();
        let full=path(vec![[5.,80.],[90.,82.],[170.,85.],[210.,95.],[235.,105.],[256.,110.],[280.,125.],[310.,135.],[360.,137.],[450.,140.],[520.,150.]]);
        let total=full.total();let t=full.lengths[5];
        let reference=full.place(&run,t,&s).unwrap();
        let fragment=|lo:f64,hi:f64|->Result<MeasuredCurveFragment>{
            let mut pts=vec![full.at(lo)];let mut distances=vec![lo];
            for (p,d) in full.points.iter().zip(&full.lengths){if *d>lo&&*d<hi{pts.push(*p);distances.push(*d);}}
            pts.push(full.at(hi));distances.push(hi);
            MeasuredCurveFragment::new_world_pixels(pts,distances,total)
        };
        // Same complete source phase, different physical clip boundaries
        // (including interpolation inside source segments).
        let left=fragment(full.lengths[1]+3.,full.lengths[9]-7.)?;
        let right=fragment(full.lengths[2]+2.,full.lengths[8]-5.)?;
        let a=left.place_global(&run,t,&s)?.unwrap();let b=right.place_global(&run,t,&s)?.unwrap();
        assert_eq!(a.glyphs.len(),reference.glyphs.len());assert_eq!(b.glyphs.len(),reference.glyphs.len());
        let make=|curve:CurvePlacement|super::super::Candidate::new_curve(curve,"Северная река نهر".into(),1.,7,&run);
        let mut wide=vec![0;512*256*4];let mut l=vec![0;256*256*4];let mut r=l.clone();
        super::super::paint_candidates(vec![make(reference)],&s,[0.,0.],512,256,&mut wide)?;
        super::super::paint_candidates(vec![make(a)],&s,[0.,0.],256,256,&mut l)?;
        super::super::paint_candidates(vec![make(b)],&s,[256.,0.],256,256,&mut r)?;
        assert!(l.chunks_exact(4).any(|p|p[3]>0)&&r.chunks_exact(4).any(|p|p[3]>0));
        for y in 0..256{assert_eq!(&wide[y*512*4..(y*512+256)*4],&l[y*256*4..(y+1)*256*4]);assert_eq!(&wide[(y*512+256)*4..(y+1)*512*4],&r[y*256*4..(y+1)*256*4]);}
        let incomplete=fragment(t-5.,total)?;
        let error=incomplete.place_global(&run,t,&s).err().unwrap();
        assert_eq!(error.to_string(),"measured curved label path coverage incomplete");
        // True source endpoints remain normal insufficient-label skips,
        // never confused with a lossy interior-fragment acceptance.
        assert!(left.place_global(&run,0.,&s)?.is_none());
        assert!(right.place_global(&run,total,&s)?.is_none());
        assert!(MeasuredCurveFragment::new_world_pixels(vec![[0.,0.],[1.,1.]],vec![5.,5.],10.).is_err());
        println!("TEGOLA_MEASURED_CURVE_GLOBAL_FRAGMENT_RGBA_PASS");
        Ok(())
    }

    #[test]
    fn actual_postgis_measured_curve_fragments_match_original_full_path()->Result<()>{
        use base64::{engine::general_purpose::STANDARD,Engine};
        use crate::mvt_decode::{MvtLayerSpec,ProjectMvtLayerSpec,MvtGeometryKind,NATIVE_MEASURE_FIELD,validate_measured_project_bytes};
        use crate::tile::{Tile,project};
        use std::collections::{BTreeMap,BTreeSet};
        let original:geojson::GeoJson=include_str!("../../tests/fixtures/tegola-measured-curve-original.geojson").parse()?;
        let geojson::GeoJson::FeatureCollection(fc)=original else{anyhow::bail!("curve reference collection")};
        let f=&fc.features[0];let geojson::Value::LineString(coords)=&f.geometry.as_ref().unwrap().value else{anyhow::bail!("curve reference path")};
        let text=f.properties.as_ref().unwrap()["name"].as_str().unwrap();
        let style=style();let run=CurveRun::shape(text,&style,16.)?.unwrap();
        let points=coords.iter().map(|p|project(p)).collect::<Result<Vec<_>>>()?;
        let full=CurvePath::new(&points,22).unwrap();let reference=full.place(&run,full.total()*0.5,&style).unwrap();
        let make=|curve:CurvePlacement|super::super::Candidate::new_curve(curve,text.into(),1.,7,&run);
        let left=Tile::new(22,1280255,1280128)?;
        let origin=[left.x as f64*256.,left.y as f64*256.];
        let mut wide=vec![0;512*256*4];
        super::super::paint_candidates(vec![make(reference)],&style,origin,512,256,&mut wide)?;
        let fixtures=[(Tile::new(17,40007,40004)?,include_str!("../../tests/fixtures/tegola-measured-curve-left.b64")),
                      (Tile::new(17,40008,40004)?,include_str!("../../tests/fixtures/tegola-measured-curve-right.b64"))];
        let scale=crate::generalization::metres_per_px(22);
        for (i,(anchor,raw)) in fixtures.into_iter().enumerate(){
            let spec=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:"paths".into(),fields:BTreeMap::from([("name".into(),"String".into()),(NATIVE_MEASURE_FIELD.into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Line};
            let bytes=STANDARD.decode(raw.trim())?;
            let layer=validate_measured_project_bytes(anchor,&bytes,&[spec],&BTreeSet::from(["paths".into()]))?.into_layers().pop().unwrap();
            let geojson::GeoJson::FeatureCollection(fc)=layer.json()else{anyhow::bail!("measured curve collection")};
            let geojson::Value::LineString(c)=&fc.features[0].geometry.as_ref().unwrap().value else{anyhow::bail!("measured curve path")};
            let m=&layer.line_measures.as_ref().unwrap()[0];let points=c.iter().map(|p|project(p).map(|p|super::super::world_pixel(22,p))).collect::<Result<Vec<_>>>()?;
            let fragment=MeasuredCurveFragment::new_world_pixels(points,m.distances().iter().map(|d|d/scale).collect(),m.total()/scale)?;
            let placed=fragment.place_global(&run,m.total()/scale*0.5,&style)?.unwrap();
            let mut half=vec![0;256*256*4];super::super::paint_candidates(vec![make(placed)],&style,[origin[0]+i as f64*256.,origin[1]],256,256,&mut half)?;
            assert!(half.chunks_exact(4).any(|p|p[3]>0));
            for y in 0..256{assert_eq!(&wide[(y*512+i*256)*4..(y*512+(i+1)*256)*4],&half[y*256*4..(y+1)*256*4],"actual measured curved glyph seam differs");}
        }
        println!("ACTUAL_POSTGIS_MEASURED_CURVE_SOURCE_RGBA_PASS");Ok(())
    }

}
