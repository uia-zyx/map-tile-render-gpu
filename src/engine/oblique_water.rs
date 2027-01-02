//! Synthetic optical surface water. A visible source shoreline is a material
//! transition, NOT a measurement of depth, substrate, currents or water quality.
//! The CPU approximation uses a bounded world-space ripple field and geometric
//! shore proximity, leaving source polygon coverage and elevation untouched.
const FAR:f32=1.0e6;
pub const SHORE_HALO_PX:u8=32;
const MAX_SHORE_PX:f32=24.;
const SHORE_METRES:f64=64.;
/// Exact for the deterministic 8-neighbour chamfer metric on a rectangle.
/// Seed only visible water pixels adjacent to a geometrically valid land
/// surface; pixels at image edges are not shoreline. The admitted halo is
/// larger than the maximum influence radius, so independent tile crops agree.
pub fn shore_distances(water:&[bool], land:&[bool], width:usize, height:usize)->Vec<f32>{
    assert_eq!(water.len(),width*height);assert_eq!(land.len(),width*height);
    let mut d=vec![FAR;water.len()];
    let inside=|x:i32,y:i32|x>=0&&y>=0&&(x as usize)<width&&(y as usize)<height;
    let index=|x:i32,y:i32|y as usize*width+x as usize;
    for y in 0..height{for x in 0..width{
        let i=y*width+x;if !water[i]{continue}
        if [(1,0),(-1,0),(0,1),(0,-1)].iter().any(|&(dx,dy)|{
            let (xx,yy)=(x as i32+dx,y as i32+dy);inside(xx,yy)&&land[index(xx,yy)]
        }){d[i]=0.5;}
    }}
    let diagonal=std::f32::consts::SQRT_2;
    for reverse in [false,true]{
        let neighbors=if reverse{[(1,0,1.),(0,1,1.),(1,1,diagonal),(-1,1,diagonal)]}
            else{[(-1,0,1.),(0,-1,1.),(-1,-1,diagonal),(1,-1,diagonal)]};
        for j in 0..d.len(){let i=if reverse{d.len()-1-j}else{j};let x=(i%width)as i32;let y=(i/width)as i32;
            for (dx,dy,cost) in neighbors{let(xx,yy)=(x+dx,y+dy);if inside(xx,yy){let v=d[index(xx,yy)]+cost;if v<d[i]&&v<=MAX_SHORE_PX{d[i]=v;}}}
        }
    }
    d
}
fn smooth(v:f64)->f64{let t=v.clamp(0.,1.);t*t*(3.-2.*t)}
/// Relative optical littoral tint. Shore width is capped by the halo, and no
/// artificial depth value, transparency, or terrain displacement is produced.
pub fn shore_factor(distance_px:f32, projected_m_per_px:f64, north:f64)->f64{
    let mercator=(north/6378137.).cosh().max(1.);
    let m=(projected_m_per_px/mercator).max(1e-6);
    let radius=(SHORE_METRES/m).min(f64::from(MAX_SHORE_PX));
    1.-smooth(f64::from(distance_px)/radius)
}
/// Four different propagation directions plus broad turbidity-like modulation.
/// Wavelengths are in projected metres; fade below the pixel footprint.
fn ripple(x:f64,y:f64,footprint:f64)->(f64,f64,f64){
    let mut height=0.;let mut dx=0.;let mut dy=0.;
    for (period,a,angle,phase) in [(12.,0.32,0.27,0.8),(33.,0.27,1.76,2.4),(108.,0.24,2.65,0.1),(420.,0.17,0.92,1.1)]{
        let atten=1.-smooth((footprint/period-0.18)/0.28);
        let k=std::f64::consts::TAU/period;
        let (s,c)=f64::sin_cos(angle);let q=k*(c*x+s*y)+phase;
        height+=a*q.sin()*atten;dx+=a*k*c*q.cos()*atten;dy+=a*k*s*q.cos()*atten;
    }
    (height,dx,dy)
}
fn normalize(v:[f64;3])->[f64;3]{let l=v[0].hypot(v[1]).hypot(v[2]).max(1e-12);v.map(|a|a/l)}
fn dot(a:[f64;3],b:[f64;3])->f64{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
/// Fast optical approximation in sRGB. Reflection varies with the actual
/// light/view configuration, roughness and normal strength; not a full BSDF.
pub fn shade(base:[u8;3],world:[f64;3],footprint:f64,shore:f64,roughness:f32,normal_strength:f32,sun:[f64;3],view:[f64;3],daylight:bool)->[u8;3]{
    let (wave,dx,dy)=ripple(world[0],world[1],footprint);
    let bump=f64::from(normal_strength.clamp(0.,4.));let rough=f64::from(roughness.clamp(0.,1.));
    let normal=normalize([-dx*bump*0.8,-dy*bump*0.8,1.]);
    let half=normalize(std::array::from_fn(|i|sun[i]+view[i]));
    let glint=if daylight{let nh=dot(normal,half).max(0.);let nv=dot(normal,view).clamp(0.,1.);
        let fresnel=0.02+0.98*(1.-nv).powi(5);
        // Keep nadir water dark except near actual glint direction.
        nh.powf(12.+90.*(1.-rough).powi(2))*fresnel*(1.-0.65*rough)*52.
    }else{0.};
    let sun_scale=if daylight{1.}else{0.22};
    let shore=shore.clamp(0.,1.)*sun_scale;
    let deep=[24.,52.,64.];let littoral=[75.,151.,142.];
    std::array::from_fn(|i|{
        let p=f64::from(base[i]);
        let offshore=0.72*p+0.15*deep[i]*sun_scale;
        let coastal=0.62*p+0.38*littoral[i]*sun_scale;
        let color=offshore*(1.-shore)+coastal*shore;
        (color*(1.+wave*0.10*(0.35+0.65*bump.min(1.)))+glint).round().clamp(0.,255.)as u8
    })
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn shoreline_and_offshore_not_bathymetry(){
        let w=128;let h=96;let water=(0..w*h).map(|i|i%w>=40).collect::<Vec<_>>();let land=water.iter().map(|v|!*v).collect::<Vec<_>>();
        let d=shore_distances(&water,&land,w,h);assert_eq!(d[48*w+40],0.5);assert!(d[48*w+50]>10.);
        let s=|x|shore_factor(d[48*w+x],4.,0.);assert!(s(40)>0.98);assert!(s(50)<s(40)&&s(50)>0.);assert_eq!(s(80),0.);
        // All-water crops must not invent a shoreline around tile borders.
        let all=vec![true;w*h];let no=vec![false;w*h];assert!(shore_distances(&all,&no,w,h).iter().all(|v|*v==FAR));
        let p=[12345.,6789.,0.];let f=|q|shade([52,94,110],p,4.,q,0.12,0.5,[0.,0.,1.],[0.,0.,1.],true);
        assert!(f(1.)[1]>f(0.)[1]+15);assert_eq!(f(0.),f(0.));
    }
    #[test]fn independent_crop_matches_shore_distance_and_world_ripples(){
        let width=160;let height=96;let water=(0..width*height).map(|i|(i%width) as i32+(i/width)as i32/4>=52).collect::<Vec<_>>();let land=water.iter().map(|v|!*v).collect::<Vec<_>>();
        let d=shore_distances(&water,&land,width,height);let cw=96;let x0=32;let wh=(0..height).flat_map(|y|water[y*width+x0..y*width+x0+cw].iter().copied()).collect::<Vec<_>>();let lh=wh.iter().map(|v|!*v).collect::<Vec<_>>();let c=shore_distances(&wh,&lh,cw,height);
        for y in 32..height-32{for x in 32..cw-32{assert_eq!(d[y*width+x+x0],c[y*cw+x]);}}
        let p=[500123.,-200456.,0.];assert_ne!(shade([52,94,110],p,0.5,0.,0.12,0.,[0.4,0.,0.9],[0.,0.,1.],true),shade([52,94,110],p,0.5,0.,0.12,4.,[0.4,0.,0.9],[0.,0.,1.],true));
    }
}
