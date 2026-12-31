//! Native GPU PBR proof on a clearly synthetic GIS-like scene. Do not treat
//! invented buildings and terrain here as measured OSM/DEM data.
use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial},oblique_raster::{Camera, Lighting, Mesh, TileRect}};
use std::{path::PathBuf,time::Instant};

fn flat(m:&mut Mesh,x:f64,y:f64,w:f64,h:f64,color:[u8;3],order:u32)->Result<()>{
    m.quad([x,y,0.],[x+w,y,0.],[x+w,y+h,0.],[x,y+h,0.],color,order,false)?;Ok(())
}
fn building(m:&mut Mesh,x:f64,y:f64,w:f64,d:f64,h:f64,color:[u8;3],order:u32)->Result<()>{
    let r=vec![[x,y],[x+w,y],[x+w,y+d],[x,y+d]];
    m.prism(&[r[0],r[1],r[2],r[0],r[2],r[3]],&[r],h,color,order)?;
    // Windows are actual flat meshes narrowly offset outside the south/east
    // walls. Their emissive material is switched on by the night preset.
    for floor in 0..(h/3.5) as usize {
        let z=1.5+floor as f64*3.5;if z+1.4>h{continue}
        for j in 0..(w/3.8) as usize {
            let xx=x+1.3+j as f64*3.8;
            m.quad([xx,y-0.06,z],[xx+1.45,y-0.06,z],[xx+1.45,y-0.06,z+1.4],[xx,y-0.06,z+1.4],[96,136,157],20,true)?;
        }
        for j in 0..(d/3.8) as usize {
            let yy=y+1.3+j as f64*3.8;
            m.quad([x+w+0.06,yy,z],[x+w+0.06,yy+1.45,z],[x+w+0.06,yy+1.45,z+1.4],[x+w+0.06,yy,z+1.4],[96,136,157],20,true)?;
        }
    }
    Ok(())
}
fn tree(m:&mut Mesh,x:f64,y:f64,h:f64)->Result<()>{
    let side=0.36;let r=vec![[x-side,y-side],[x+side,y-side],[x+side,y+side],[x-side,y+side]];
    m.prism(&[r[0],r[1],r[2],r[0],r[2],r[3]],&[r],h*0.52,[103,75,47],9)?;
    let radius=h*0.28;
    for k in 0..10 {
        let p=k as f64*std::f64::consts::TAU/10.;let q=(k+1) as f64*std::f64::consts::TAU/10.;
        let a=[x+radius*p.cos(),y+radius*p.sin(),h*0.62];let b=[x+radius*q.cos(),y+radius*q.sin(),h*0.62];
        m.triangle([a,b,[x,y,h]],[78,127,60],10,true)?;
        m.triangle([b,a,[x,y,h*0.38]],[51,102,49],10,true)?;
    } Ok(())
}
fn scene()->Result<Mesh>{
    let mut m=Mesh::default();
    flat(&mut m,-310.,-310.,620.,620.,[158,185,126],1)?;
    // Lake/onshore land use, paved streets, diverse roofs and landscaped park.
    flat(&mut m,-310.,-310.,136.,620.,[71,139,160],2)?;
    flat(&mut m,-174.,-310.,8.,620.,[189,173,136],3)?;
    for x in [-155.,-35.,85.,205.] {flat(&mut m,x-7.,-310.,14.,620.,[117,124,127],4)?;}
    for y in [-230.,-110.,10.,130.,250.] {flat(&mut m,-166.,y-7.,476.,14.,[117,124,127],4)?;}
    for x in [-108.,12.,132.,252.] {for y in [-185.,-65.,55.,175.] {
        if (x==12.||x==132.)&&y==55. {continue}
        let color=[181+(x+108.) as u8%18,152+(y+185.) as u8%22,123];
        building(&mut m,x,y,27.,22.,14.+((x+y).abs() as u32%23) as f64,color,8)?;
        building(&mut m,x+34.,y+26.,20.,29.,11.+((x-y).abs() as u32%17) as f64,[200,188,171],8)?;
        building(&mut m,x-28.,y+27.,19.,24.,16.+((x*2.+y).abs() as u32%15) as f64,[178,161,152],8)?;
        for k in 0..3{tree(&mut m,x-30.+k as f64*8.,y-9.,7.+k as f64)?;}
    }}
    flat(&mut m,-24.,22.,218.,96.,[98,151,73],5)?;
    for x in 0..11 {for y in 0..5 {if (x+y)%3!=0{tree(&mut m,-18.+x as f64*19.,30.+y as f64*18.,10.+((x*19+y)%8) as f64)?;}}}
    flat(&mut m,35.,63.,85.,6.,[183,165,129],6)?;
    flat(&mut m,75.,25.,6.,92.,[183,165,129],6)?;
    // Real tessellated patch with selectable displacement (every vertex moved).
    let mut heights=vec![];for y in 0..33{for x in 0..33{
        heights.push(4.+(x as f64*0.21).sin()*3.0+(y as f64*0.17).cos()*2.5);
    }}
    m.terrain_grid([216.,-103.],[2.5,2.5],33,33,&heights,[157,140,105],30)?;
    Ok(m)
}
fn materials(night:bool)->MaterialPalette{
    let mut p=MaterialPalette::new();
    for (order,kind) in [(1,MaterialKind::Grass),(2,MaterialKind::Water),(3,MaterialKind::Ground),(4,MaterialKind::Asphalt),(5,MaterialKind::Grass),(6,MaterialKind::Ground),(8,MaterialKind::Masonry),(9,MaterialKind::Masonry),(10,MaterialKind::Grass),(20,MaterialKind::Neutral),(30,MaterialKind::Ground)]{p.insert(order,PbrMaterial::preset(kind));}
    let mut earth=p[&30];earth.displacement_m=2.;p.insert(30,earth);
    let mut glass=p[&20];glass.roughness=0.16;glass.metallic=0.25;if night{glass.emissive=[0.78,0.34,0.07];}p.insert(20,glass);
    p
}
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-pbr-demo".into()));
    std::fs::create_dir_all(&out)?;
    let mesh=scene()?;let start=Instant::now();let mut gpu=GpuPbrRenderer::new(false).await?;
    println!("adapter={:?} init_ms={:.3}",gpu.adapter,start.elapsed().as_secs_f64()*1000.);
    let a=1<<17;let rect=TileRect::new(18,a-2,a-2,4)?;let camera=Camera::new(60,135)?;
    for (name,light,cam,night) in [("day",Lighting::Day,camera,false),("night",Lighting::Night,camera,true),("overhead",Lighting::Day,Camera::new(0,0)?,false)]{
        let p=materials(night);let mut elapsed=vec![];let mut result=None;
        for _ in 0..5{let start=Instant::now();result=Some(gpu.render(&mesh,rect,cam,[158,185,126],light,&p)?);elapsed.push(start.elapsed().as_secs_f64()*1000.);}
        elapsed.sort_by(f64::total_cmp);let r=result.unwrap();
        image::save_buffer(out.join(format!("{name}.png")),&r.rgba,r.size as u32,r.size as u32,image::ColorType::Rgba8)?;
        println!("{name}: mesh_tri={} submitted={} upload_bytes={} p50_ms={:.3} samples={elapsed:?}",r.triangles,r.submitted_triangles,r.upload_bytes,elapsed[2]);
    }
    // Actual texture-on/off comparison; identical mesh, viewpoint and shader.
    let p=materials(false);let cam=Camera::new(0,0)?;
    let mut timings=[Vec::new(),Vec::new()];let mut renders=[None,None];
    for _ in 0..3{for (i,enabled) in [false,true].into_iter().enumerate(){
        let start=Instant::now();
        renders[i]=Some(gpu.render_with_texture_details(&mesh,rect,cam,[158,185,126],Lighting::Day,&p,enabled)?);
        timings[i].push(start.elapsed().as_secs_f64()*1000.);
    }}
    let plain=renders[0].take().unwrap();let textured=renders[1].take().unwrap();
    let changed=plain.rgba.chunks_exact(4).zip(textured.rgba.chunks_exact(4)).filter(|(a,b)|a!=b).count();
    anyhow::ensure!(changed>1000,"phototexture channels did not contribute to pixels");
    image::save_buffer(out.join("overhead-procedural-only.png"),&plain.rgba,plain.size as u32,plain.size as u32,image::ColorType::Rgba8)?;
    println!("texture_enabled_changed_pixels={changed}; disabled/enabled timings_ms={timings:?}");
    // Prove real PBR material changes independently of geometry.
    let p=materials(false);let day=gpu.render(&mesh,rect,camera,[158,185,126],Lighting::Day,&p)?;
    let mut altered=p.clone();altered.insert(2,PbrMaterial::preset(MaterialKind::Unlit));let changed=gpu.render(&mesh,rect,camera,[158,185,126],Lighting::Day,&altered)?;
    let material_diff=day.rgba.chunks_exact(4).zip(changed.rgba.chunks_exact(4)).filter(|(a,b)|a!=b).count();
    anyhow::ensure!(material_diff>1000,"material shader must alter water pixels");
    println!("water_material_changed_pixels={material_diff}");
    // Verify seams on real GPU execution. Floating depth/edge precision can
    // cause adapter-dependent RGB +/-1; report exact counts, not fictitious parity.
    let mut max_diff=0;let mut pixels_diff=0usize;let mut max_pixel_diff=0usize;
    for dy in 0..4{for dx in 0..4{
        let t=gpu.render(&mesh,TileRect::new(18,a-2+dx,a-2+dy,1)?,camera,[158,185,126],Lighting::Day,&p)?;
        let mut tile_diff=0usize;
        for y in 0..256usize {for x in 0..256usize {
            let i=(y*256+x)*4;let j=((dy as usize*256+y)*1024+dx as usize*256+x)*4;
            if t.rgba[i..i+4]!=day.rgba[j..j+4]{pixels_diff+=1;tile_diff+=1;}
            for k in 0..4{max_diff=max_diff.max(t.rgba[i+k].abs_diff(day.rgba[j+k]));}
        }}max_pixel_diff=max_pixel_diff.max(tile_diff);
    }}
    println!("sibling_vs_metatile_changed_pixels={pixels_diff}/1048576 max_channel_delta={max_diff} max_tile_changed={max_pixel_diff}");
    Ok(())
}
