//! Synthetic optical surface water. A visible source shoreline is a material
//! transition, NOT a measurement of depth, substrate, currents or water quality.
//! The CPU approximation uses a bounded world-space ripple field and geometric
//! shore proximity, leaving source polygon coverage and elevation untouched.
const FAR:f32=1.0e6;
pub const SHORE_HALO_PX:u8=96;
const MAX_SHORE_PX:f32=80.;
const SHORE_METRES:f64=520.;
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
    shore_factor_with_width(distance_px,projected_m_per_px,north,SHORE_METRES)
}
pub fn shore_factor_with_width(distance_px:f32, projected_m_per_px:f64, north:f64, width_ground_m:f64)->f64{
    if width_ground_m<=0.{return 0.}
    let mercator=(north/6378137.).cosh().max(1.);
    let m=(projected_m_per_px/mercator).max(1e-6);
    let radius=(width_ground_m/m).min(f64::from(MAX_SHORE_PX));
    1.-smooth(f64::from(distance_px)/radius)
}
/// A seeded nonperiodic value field and its analytical gradients. The
/// lattice is global in Mercator metres, not a phase-locked sine texture.
fn lattice(ix:i64,iy:i64,seed:u64)->f64{
    let mut h=(ix as u64).wrapping_mul(0x9e3779b97f4a7c15)^(iy as u64).wrapping_mul(0xd6e8feb86659fd93)^seed;
    h=(h^(h>>30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h=(h^(h>>27)).wrapping_mul(0x94d049bb133111eb);
    let u=(h^(h>>31))>>11;
    u as f64/(1u64<<53) as f64-0.5
}
fn noise(x:f64,y:f64,period:f64,seed:u64)->(f64,f64,f64){
    let x=x/period;let y=y/period;
    let ix=x.floor() as i64;let iy=y.floor() as i64;
    let fx=x-x.floor();let fy=y-y.floor();let u=smooth(fx);let v=smooth(fy);
    let a=lattice(ix,iy,seed);let b=lattice(ix+1,iy,seed);let c=lattice(ix,iy+1,seed);let d=lattice(ix+1,iy+1,seed);
    let ab=a+(b-a)*u;let cd=c+(d-c)*u;
    (ab+(cd-ab)*v,((b-a)+(d-c-b+a)*v)*6.*fx*(1.-fx)/period,(cd-ab)*6.*fy*(1.-fy)/period)
}
fn spectrum(x:f64,y:f64,footprint:f64)->(f64,f64,f64){
    // Colour comes only from very subdued, irregular broad modulation.
    // Micro ripples change the normal rather than creating bright bands.
    let (a,_,_)=noise(x,y,1150.,13);let (b,_,_)=noise(x,y,330.,47);
    let broad=a*0.07*(1.-smooth((footprint/1150.-0.16)/0.28))+b*0.035*(1.-smooth((footprint/330.-0.16)/0.28));
    let mut dx=0.;let mut dy=0.;
    for(period,amount,seed)in [(17.,0.75,23),(46.,0.25,81)]{
        let atten=1.-smooth((footprint/period-0.16)/0.28);
        let(_,gx,gy)=noise(x,y,period,seed);
        dx+=gx*amount*atten;dy+=gy*amount*atten;
    }
    (broad,dx,dy)
}
fn normalize(v:[f64;3])->[f64;3]{let l=v[0].hypot(v[1]).hypot(v[2]).max(1e-12);v.map(|a|a/l)}
fn dot(a:[f64;3],b:[f64;3])->f64{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
/// Fast optical approximation in sRGB. Reflection varies with the actual
/// light/view configuration, roughness and normal strength; not a full BSDF.
pub fn shade(base:[u8;3],world:[f64;3],footprint:f64,shore:f64,roughness:f32,normal_strength:f32,sun:[f64;3],view:[f64;3],daylight:bool)->[u8;3]{
    let (broad,dx,dy)=spectrum(world[0],world[1],footprint);
    let bump=f64::from(normal_strength.clamp(0.,4.));let rough=f64::from(roughness.clamp(0.,1.));
    let normal=normalize([-dx*bump*0.22,-dy*bump*0.22,1.]);
    let half=normalize(std::array::from_fn(|i|sun[i]+view[i]));
    let glint=if daylight{let nh=dot(normal,half).max(0.);let nv=dot(normal,view).clamp(0.,1.);
        let fresnel=0.02+0.98*(1.-nv).powi(5);
        // Keep nadir water dark except near actual glint direction.
        nh.powf(12.+90.*(1.-rough).powi(2))*fresnel*(1.-0.65*rough)*52.
    }else{0.};
    let sun_scale=if daylight{1.}else{0.22};
    let shore=shore.clamp(0.,1.);
    let deep=[23.,49.,58.];let littoral=[71.,142.,126.];let shoal=[117.,145.,110.];
    std::array::from_fn(|i|{
        let p=f64::from(base[i]);
        let offshore=0.72*p+0.15*deep[i]*sun_scale;
        let coastal=littoral[i]*sun_scale;
        let color=offshore*(1.-shore*0.47)+coastal*shore*0.47;
        let shallow=shore.powi(7)*0.23;
        let color=color*(1.-shallow)+shoal[i]*sun_scale*shallow;
        (color*(1.+broad)+glint).round().clamp(0.,255.)as u8
    })
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn aperiodic_colour_has_no_repeating_wave_bands(){
        // Large-water optical colour cannot periodically repeat at the old
        // wavelengths. At coarse footprint normals are filtered completely.
        let base=spectrum(12345.,6789.,30.);
        assert_eq!(base.1,0.);assert_eq!(base.2,0.);
        for offset in [132.,437.,420.]{
            let other=spectrum(12345.+offset,6789.,30.);
            assert!((base.0-other.0).abs()>1.0e-6);
        }
        let (a,dx,dy)=spectrum(12345.,6789.,0.1);
        assert!(a.abs()<0.053&&dx.is_finite()&&dy.is_finite());
    }
    #[test]fn shoreline_and_offshore_not_bathymetry(){
        let w=200;let h=96;let water=(0..w*h).map(|i|i%w>=40).collect::<Vec<_>>();let land=water.iter().map(|v|!*v).collect::<Vec<_>>();
        let d=shore_distances(&water,&land,w,h);assert_eq!(d[48*w+40],0.5);assert!(d[48*w+50]>10.);
        assert_eq!(shore_factor_with_width(0.5,4.,0.,0.),0.);assert!(shore_factor_with_width(5.,4.,0.,150.)<shore_factor_with_width(5.,4.,0.,800.));
        let s=|x|shore_factor(d[48*w+x],4.,0.);assert!(s(40)>0.98);assert!(s(50)<s(40)&&s(50)>0.);assert_eq!(s(130),0.);
        // All-water crops must not invent a shoreline around tile borders.
        let all=vec![true;w*h];let no=vec![false;w*h];assert!(shore_distances(&all,&no,w,h).iter().all(|v|*v==FAR));
        let p=[12345.,6789.,0.];let f=|q|shade([52,94,110],p,4.,q,0.12,0.5,[0.,0.,1.],[0.,0.,1.],true);
        assert!(f(1.)[1]>f(0.)[1]+15);assert_eq!(f(0.),f(0.));
    }
    #[test]fn independent_crop_matches_shore_distance_and_world_ripples(){
        let width=320;let height=240;let water=(0..width*height).map(|i|(i%width) as i32+(i/width)as i32/4>=175).collect::<Vec<_>>();let land=water.iter().map(|v|!*v).collect::<Vec<_>>();
        let d=shore_distances(&water,&land,width,height);let cw=256;let x0=32;let wh=(0..height).flat_map(|y|water[y*width+x0..y*width+x0+cw].iter().copied()).collect::<Vec<_>>();let lh=wh.iter().map(|v|!*v).collect::<Vec<_>>();let c=shore_distances(&wh,&lh,cw,height);
        let mut tested_near=false;for y in 96..height-96{for x in 96..cw-96{let full=d[y*width+x+x0];assert_eq!(full,c[y*cw+x]);tested_near|=full<MAX_SHORE_PX;}}assert!(tested_near);
        assert!((0..256).any(|i|{let p=[500123.+f64::from(i),-200456.,0.];shade([52,94,110],p,0.5,0.,0.12,0.,[-0.98,0.,0.2],[0.98,0.,0.2],true)!=shade([52,94,110],p,0.5,0.,0.12,4.,[-0.98,0.,0.2],[0.98,0.,0.2],true)}));
    }
}
