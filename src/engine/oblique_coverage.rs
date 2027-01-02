//! Conservative, exact planar pixel-area resolve for the CPU nadir renderer.
//! No widened geometry, depth guessing, or contribution through an occluder.
use super::{color_tables,metres_per_pixel,shade,WORLD,Camera,Lighting,Mesh,Rendered,TileRect,Triangle};

const EPS:f64=1e-12;
const MAX_PIXEL_REFERENCES:usize=24;
const MAX_FRAGMENTS:usize=32;
const MAX_PIXEL_CLIPS:usize=256;
const MAX_REFERENCES:usize=2_000_000;
const MAX_TOTAL_CLIPS:usize=8_000_000;
const MAX_BBOX_VISITS:u64=12_000_000;

#[derive(Clone,Copy,Debug,Default)]
pub struct CoverageReport {
    pub candidates:usize,
    pub resolved:usize,
    pub conservative:usize,
    pub exhausted:bool,
}

type P=[f64;2];
type Poly=Vec<P>;
#[derive(Default)]
struct Bin {indices:Vec<u32>,blocked:bool}
fn cross(a:P,b:P,c:P)->f64{(b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])}
fn signed_area(p:&[P])->f64{
    if p.len()<3{return 0.}
    (1..p.len()-1).map(|i|cross(p[0],p[i],p[i+1])).sum::<f64>()*0.5
}
fn square()->Poly{vec![[0.,0.],[1.,0.],[1.,1.],[0.,1.]]}
fn clip(poly:&[P],a:P,b:P,inside:bool)->Poly{
    if poly.is_empty(){return vec![]}
    let mut out=Vec::with_capacity(poly.len()+1);
    let distance=|p|if inside{cross(a,b,p)}else{-cross(a,b,p)};
    let mut prev=*poly.last().unwrap();let mut dprev=distance(prev);
    for &p in poly{
        let d=distance(p);
        if (d>=0.)!=(dprev>=0.){
            let t=dprev/(dprev-d);
            out.push([prev[0]+(p[0]-prev[0])*t,prev[1]+(p[1]-prev[1])*t]);
        }
        if d>=0.{out.push(p);}
        prev=p;dprev=d;
    }out
}
fn pixel_polygon(v:[P;3],gx:i64,gy:i64)->Poly{
    let mut p:Poly=v.into_iter().map(|p|[p[0]-gx as f64,p[1]-gy as f64]).collect();
    if signed_area(&p)<0.{p.reverse();}
    let s=square();
    for i in 0..4{p=clip(&p,s[i],s[(i+1)%4],true);if p.len()<3{return vec![]}}
    p
}
// Convex triangle clipped to a square has at most seven distinct vertices.
// The stack buffer deduplicates boundary vertices; if unexpected numerical
// complexity ever exceeds it, use the general clipper rather than omit area.
fn pixel_area(v:[P;3],gx:i64,gy:i64)->f64{
    let mut a=[[0.;2];16];let mut len=3;
    a[..3].copy_from_slice(&v.map(|p|[p[0]-gx as f64,p[1]-gy as f64]));
    if signed_area(&a[..len])<0.{a[..len].reverse();}
    let square=[[0.,0.],[1.,0.],[1.,1.],[0.,1.]];
    for i in 0..4{
        if len<3{return 0.}
        let mut b=[[0.;2];16];let mut n=0usize;
        let edge=|p|cross(square[i],square[(i+1)%4],p);
        let mut prev=a[len-1];let mut dprev=edge(prev);
        for &p in &a[..len]{
            let d=edge(p);
            let mut push=|q:P|{
                if n>0&&b[n-1]==q{return true}
                if n==b.len(){return false}
                b[n]=q;n+=1;true
            };
            if (d>=0.)!=(dprev>=0.){
                let t=dprev/(dprev-d);let q=[prev[0]+(p[0]-prev[0])*t,prev[1]+(p[1]-prev[1])*t];
                if !push(q){return signed_area(&pixel_polygon(v,gx,gy))}
            }
            if d>=0.&&!push(p){return signed_area(&pixel_polygon(v,gx,gy))}
            prev=p;dprev=d;
        }
        if n>1&&b[n-1]==b[0]{n-=1;}
        a=b;len=n;
    }
    signed_area(&a[..len])
}
fn thin(v:[P;3])->bool{
    let edge=|a:P,b:P|(a[0]-b[0]).hypot(a[1]-b[1]);
    let longest=edge(v[0],v[1]).max(edge(v[1],v[2])).max(edge(v[2],v[0]));
    let twice=cross(v[0],v[1],v[2]).abs();
    twice>EPS&&longest>0.&&twice/longest<0.25
}
fn constant_ground(mesh:&Mesh,index:usize,t:&Triangle)->bool{
    !t.shadow&&t.vertices.iter().all(|v|v[2]==0.)&&mesh.material_surface(index).is_none()
    &&mesh.foliage_uv(index).is_none()&&mesh.ground_profile(index)==super::super::scene_assets::GroundProfile::None&&!mesh.uses_imagery(index)
}

// Nadir has zero horizontal displacement; the same EPSG:3857 projection
// without repeating the fixed trigonometry per triangle/vertex.
fn projected(t:&Triangle,m:f64)->[P;3]{t.vertices.map(|p|[(p[0]+WORLD)/m,(WORLD-p[1])/m])}
fn bbox(v:[P;3],origin:[i64;2],size:usize)->Option<[i64;4]>{
    let extent=|axis:usize|{
        let lo=v.iter().map(|p|p[axis]).fold(f64::INFINITY,f64::min).floor()as i64;
        let hi=v.iter().map(|p|p[axis]).fold(f64::NEG_INFINITY,f64::max).ceil()as i64-1;
        (lo.max(origin[axis]),hi.min(origin[axis]+size as i64-1))
    };
    let (a,c)=extent(0);let(b,d)=extent(1);(a<=c&&b<=d).then_some([a,b,c,d])
}
fn work(bounds:[i64;4])->u64{((bounds[2]-bounds[0]+1)*(bounds[3]-bounds[1]+1))as u64}

// Each polygon is CCW in pixel coordinates. Visible area is evaluated in
// exactly the depth-tie order of the existing renderer (order, then RGB).
// Partition the remaining pixel into disjoint convex polygons; subtracting
// a convex clip from a convex fragment emits at most one outside fragment
// per clip edge. Shared edges contribute zero area, including road joins.
fn resolve_pixel(mut faces:Vec<(u32,[u8;3],Poly)>,background:[u8;3],total_ops:&mut usize)->Option<[u8;3]>{
    let (linear,srgb)=color_tables();
    // The existing flat raster initializes depth=0, order=0, color=background.
    faces.retain(|(order,color,_)|*order>0||*color>background);
    faces.sort_unstable_by(|a,b|(b.0,b.1).cmp(&(a.0,a.1)));
    let mut remaining=vec![square()];let mut sum=[0.;3];let mut ops=0;let mut total_area=0.;
    for (_,color,p) in faces{
        let mut next=Vec::new();let mut covered=0.;
        for mut fragment in remaining{
            for i in 0..p.len(){
                ops+=1;*total_ops+=1;if ops>MAX_PIXEL_CLIPS||*total_ops>MAX_TOTAL_CLIPS{return None}
                let a=p[i];let b=p[(i+1)%p.len()];
                if (b[0]-a[0]).hypot(b[1]-a[1])<EPS{continue}
                let outside=clip(&fragment,a,b,false);
                if signed_area(&outside)>EPS{
                    next.push(outside);
                    if next.len()>MAX_FRAGMENTS{return None}
                }
                fragment=clip(&fragment,a,b,true);
                if signed_area(&fragment)<=EPS{break}
            }
            covered+=signed_area(&fragment).max(0.);
        }
        total_area+=covered;for j in 0..3{sum[j]+=covered*f64::from(linear[color[j]as usize]);}
        remaining=next;if remaining.is_empty(){break}
    }
    let rest=remaining.iter().map(|p|signed_area(p).max(0.)).sum::<f64>();
    if (total_area+rest-1.).abs()>1e-8{return None}
    for j in 0..3{sum[j]+=rest*f64::from(linear[background[j]as usize]);}
    Some(sum.map(|x|srgb[x.round().clamp(0.,65535.)as usize]))
}

/// Mutates only pixels with at least one provably thin, constant ground
/// triangle and no overlapping nonconstant/elevated geometry or shadow.
/// Ambiguous pixels keep the existing AA samples. All scratch and work are
/// bounded; a global overflow leaves the whole raster unchanged.
pub fn resolve(mesh:&Mesh,rect:TileRect,camera:Camera,background:[u8;3],lighting:Lighting,image:&mut Rendered)->CoverageReport{
    let mut report=CoverageReport::default();
    if camera.tilt!=0||mesh.dem_surface()||!lighting.is_legacy()||image.size!=rect.size(){return report}
    let size=image.size;if size>512{report.exhausted=true;return report}
    let m=metres_per_pixel(rect.z);let origin=rect.origin();let n=size*size;
    let at=|x:i64,y:i64|((y-origin[1])as usize)*size+(x-origin[0])as usize;
    let mut candidates=vec![false;n];let mut visits=0u64;
    for (index,t) in mesh.triangles().iter().enumerate(){
        if !constant_ground(mesh,index,t){continue}
        let v=projected(t,m);if !thin(v){continue}
        let Some(b)=bbox(v,origin,size)else{continue};
        visits=visits.saturating_add(work(b));if visits>MAX_BBOX_VISITS{report.exhausted=true;return report}
        for y in b[1]..=b[3]{for x in b[0]..=b[2]{
            let i=at(x,y);
            if !candidates[i]&&pixel_area(v,x,y)>EPS{
                candidates[i]=true;report.candidates+=1;
            }
        }}
    }
    if report.candidates==0{return report}
    let mut bins:Vec<Bin>=(0..n).map(|_|Bin::default()).collect();let mut references=0usize;
    for (index,t) in mesh.triangles().iter().enumerate(){
        if t.shadow&&lighting!=Lighting::Day{continue}
        let v=projected(t,m);
        if cross(v[0],v[1],v[2]).abs()<=EPS{continue}
        let Some(b)=bbox(v,origin,size)else{continue};
        visits=visits.saturating_add(work(b));if visits>MAX_BBOX_VISITS{report.exhausted=true;return report}
        let constant=constant_ground(mesh,index,t);
        for y in b[1]..=b[3]{for x in b[0]..=b[2]{
            let i=at(x,y);if !candidates[i]||bins[i].blocked{continue}
            // Reject only positive-area intersections, not mere shared edges.
            if pixel_area(v,x,y)<=EPS{continue}
            let bin=&mut bins[i];
            if !constant||bin.indices.len()>=MAX_PIXEL_REFERENCES{
                bin.blocked=true;bin.indices.clear();continue
            }
            references+=1;if references>MAX_REFERENCES{report.exhausted=true;return report}
            bin.indices.push(index as u32);
        }}
    }
    let background=shade(&Triangle{vertices:[[0.;3];3],color:background,order:0,lit:false,shadow:false},lighting);
    let mut corrections=Vec::new();let mut total_ops=0;
    for (i,bin) in bins.into_iter().enumerate(){
        if !candidates[i]{continue}
        if bin.blocked{report.conservative+=1;continue}
        let x=origin[0]+(i%size)as i64;let y=origin[1]+(i/size)as i64;
        let faces=bin.indices.into_iter().map(|idx|{
            let t=&mesh.triangles()[idx as usize];
            (t.order,shade(t,lighting),pixel_polygon(projected(t,m),x,y))
        }).collect();
        if let Some(rgb)=resolve_pixel(faces,background,&mut total_ops){
            corrections.push((i,rgb));report.resolved+=1;
        }else{report.conservative+=1}
        if total_ops>MAX_TOTAL_CLIPS{report.exhausted=true;report.resolved=0;return report}
    }
    for(i,rgb)in corrections{image.rgba[4*i..4*i+3].copy_from_slice(&rgb);image.rgba[4*i+3]=255;}
    report
}

#[cfg(test)]
mod tests{
    use super::*;
    use super::super::render_with_quality;
    #[test]fn exact_area_composition_does_not_double_count_overlaps(){
        let a=vec![[0.,0.],[1.,0.],[1.,0.1],[0.,0.1]];
        let b=vec![[0.25,0.],[0.75,0.],[0.75,0.1],[0.25,0.1]];
        let (_,srgb)=color_tables();
        assert_eq!(resolve_pixel(vec![(1,[255;3],a.clone()),(1,[255;3],b.clone()) ],[0;3],&mut 0).unwrap(),[srgb[(0.1f64*65535.0).round()as usize];3]);
        assert_eq!(resolve_pixel(vec![(1,[255;3],a),(2,[0;3],b) ],[0;3],&mut 0).unwrap(),[srgb[(0.05f64*65535.0).round()as usize];3]);
    }
    #[test]fn stack_intersection_matches_general_clipping(){
        for i in 0..1000{
            let v=std::array::from_fn(|j|[((i*17+j*31)%101)as f64*0.04-1.5,((i*37+j*19)%103)as f64*0.04-1.5]);
            for x in -2..2{for y in -2..2{
                assert!((pixel_area(v,x,y)-signed_area(&pixel_polygon(v,x,y))).abs()<1e-12);
            }}
        }
    }
    #[test]fn opaque_nonthin_ground_and_order_zero_background(){
        let a=vec![[0.,0.],[1.,0.],[1.,0.1],[0.,0.1]];
        let half=vec![[0.,0.],[0.5,0.],[0.5,1.],[0.,1.]];
        let (_,srgb)=color_tables();
        assert_eq!(resolve_pixel(vec![(0,[0;3],square())],[255;3],&mut 0).unwrap(),[255;3]);
        assert_eq!(resolve_pixel(vec![(1,[0;3],square()),(2,[255;3],a),(3,[0;3],half)],[255;3],&mut 0).unwrap(),[srgb[(0.05f64*65535.0).round()as usize];3]);
    }
    #[test]fn narrow_roads_are_resolved_without_widening_or_cross_seam(){
        let z=10;let m=metres_per_pixel(z);let r=TileRect::new(z,511,511,2).unwrap();let c=Camera::new(0,0).unwrap();
        for width in [1.,2.,5.]{
            for phase in [0.07,0.42,0.81]{
                let mut mesh=Mesh::default();mesh.road(&[[-100.*m,phase*m],[100.*m,phase*m]],width,[255;3],1).unwrap();
                let mut orig=render_with_quality(&mesh,r,c,[0;3],Lighting::Day,4).unwrap();
                assert!(orig.rgba.chunks_exact(4).all(|p|p[0]==0));
                let rep=resolve(&mesh,r,c,[0;3],Lighting::Day,&mut orig);assert!(rep.resolved>=190&&!rep.exhausted, "{rep:?}");
                let (_,srgb)=color_tables();let expected=srgb[(width/m*65535.).round()as usize];
                assert_eq!(orig.rgba[(255*512+256)*4],expected);
                for dx in 0..2{
                    let child=TileRect::new(z,511+dx,511,1).unwrap();let mut got=render_with_quality(&mesh,child,c,[0;3],Lighting::Day,4).unwrap();
                    resolve(&mesh,child,c,[0;3],Lighting::Day,&mut got);
                    for y in 0..256{let start=(y*512+dx as usize*256)*4;assert_eq!(&got.rgba[y*1024..(y+1)*1024],&orig.rgba[start..start+1024]);}
                }
            }
        }
    }
    #[test]fn occluded_and_textured_pixels_keep_existing_samples(){
        let z=10;let m=metres_per_pixel(z);let r=TileRect::new(z,512,511,1).unwrap();let c=Camera::new(0,0).unwrap();
        let mut mesh=Mesh::default();mesh.road(&[[0.,0.1*m],[10.*m,0.1*m]],3.,[255;3],1).unwrap();
        mesh.triangle([[0.,0.,5.],[m*2.,0.,5.],[0.,m*2.,5.]],[173,90,30],2,false).unwrap();
        mesh.triangle([[m*3.,0.,0.],[m*5.,0.,0.],[m*3.,m*2.,0.]],[56,90,30],2,false).unwrap();
        mesh.set_canopy_surface(mesh.triangles().len()-1,true);
        mesh.shadow_triangle([[m*6.,0.,0.],[m*8.,0.,0.],[m*6.,m*2.,0.]]).unwrap();
        let mut got=render_with_quality(&mesh,r,c,[0;3],Lighting::Day,4).unwrap();let old=got.rgba.clone();
        let rep=resolve(&mesh,r,c,[0;3],Lighting::Day,&mut got);
        assert!(rep.conservative>0&&rep.resolved>0);
        for x in [0,3,6]{let i=(255*256+x)*4;assert_eq!(&got.rgba[i..i+4],&old[i..i+4],"preserve sampled elevated/canopy/shadow coverage");}
        assert_ne!(got.rgba,old);
    }
}
