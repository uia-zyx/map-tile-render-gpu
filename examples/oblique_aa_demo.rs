use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial}, oblique_raster::{Camera, Lighting, Mesh, TileRect, render_with_quality}};
use std::{path::PathBuf,time::Instant};
fn scene()->Result<Mesh>{
    let mut m=Mesh::default();m.set_dem_surface(true);
    // Single raised triangle against transparent nodata: measurable coverage.
    m.triangle([[-70.,-55.,0.],[68.,-40.,0.],[-21.,75.,0.]],[255,255,255],1,false)?;
    Ok(m)
}
fn city()->Result<Mesh>{
    let mut m=Mesh::default();m.quad([-350.,-350.,0.],[350.,-350.,0.],[350.,350.,0.],[-350.,350.,0.],[154,171,105],1,false)?;
    m.quad([-350.,-350.,0.],[-170.,-350.,0.],[-170.,350.,0.],[-350.,350.,0.],[63,119,145],2,false)?;
    for i in 0..8{let r=i as f64*28.-85.;m.road(&[[-170.,r],[230.,r+150.]],2.2,[100,100,95],3)?;}
    for i in 0..12{let x=(i%4) as f64*72.-85.;let y=(i/4) as f64*85.-135.;let ring=vec![[x,y],[x+27.,y+7.],[x+19.,y+31.],[x-8.,y+24.]];m.prism(&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring],20.+(i%4) as f64*6.,[190,164,143],4)?;}
    Ok(m)
}
fn save(out:&PathBuf,name:&str,rgba:&[u8],size:usize)->Result<()>{image::save_buffer(out.join(format!("{name}.png")),rgba,size as u32,size as u32,image::ColorType::Rgba8)?;Ok(())}
fn coverage(rgba:&[u8])->(usize, u8, u8){
    let mut partially_covered=0;let mut min=255;let mut max=0;for p in rgba.chunks_exact(4){if p[3]>0&&p[3]<255{partially_covered+=1;min=min.min(p[0]);max=max.max(p[0]);}}(partially_covered,min,max)
}
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-aa-proof".into()));std::fs::create_dir_all(&out)?;
    let edge=scene()?;let city=city()?;let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2)?;
    let mut pal=MaterialPalette::new();pal.insert(1,PbrMaterial::preset(MaterialKind::Unlit));
    let mut gpu=GpuPbrRenderer::new(false).await?;println!("adapter={:?} max_samples={} anisotropy={}",gpu.adapter,gpu.max_sample_count,gpu.anisotropy);
    for mode in [1,4]{
        let r=gpu.render_with_quality_and_shadows(&edge,rect,Camera::new(0,0)?,[0;3],Lighting::Day,&pal,false,false,mode)?;
        let c=coverage(&r.rgba);println!("gpu requested={mode} actual={} fractional_coverage={c:?}",r.aa_samples);save(&out,&format!("gpu-edge-{mode}"),&r.rgba,r.size)?;
        if mode==4&&r.aa_samples==4{anyhow::ensure!(c.0>100&&c.1>=250,"GPU AA transparent edges must be straight alpha");}
        let cpu=render_with_quality(&edge,rect,Camera::new(0,0)?,[0;3],Lighting::Day,mode)?;
        let c=coverage(&cpu.rgba);println!("cpu requested={mode} actual={} fractional_coverage={c:?}",cpu.aa_samples);save(&out,&format!("cpu-edge-{mode}"),&cpu.rgba,cpu.size)?;
        if mode==4&&cpu.aa_samples==4{anyhow::ensure!(c.0>100&&c.1==255,"CPU AA transparent edges must be straight alpha");}
    }
    for (order,kind) in [(1,MaterialKind::Grass),(2,MaterialKind::Water),(3,MaterialKind::Asphalt),(4,MaterialKind::Masonry)]{pal.insert(order,PbrMaterial::preset(kind));}
    let cam=Camera::new(60,135)?;for mode in [1,4]{
        let mut ms=vec![];let mut last=None;for _ in 0..3{let t=Instant::now();let r=gpu.render_with_quality_and_shadows(&city,rect,cam,[154,171,105],Lighting::Day,&pal,true,false,mode)?;ms.push(t.elapsed().as_secs_f64()*1000.);last=Some(r);}
        let r=last.unwrap();save(&out,&format!("gpu-city-{mode}"),&r.rgba,r.size)?;println!("gpu city requested={mode} actual={} millis={ms:?}",r.aa_samples);
        let mut ms=vec![];let mut last=None;for _ in 0..3{let t=Instant::now();let r=render_with_quality(&city,rect,cam,[154,171,105],Lighting::Day,mode)?;ms.push(t.elapsed().as_secs_f64()*1000.);last=Some(r);}
        let r=last.unwrap();save(&out,&format!("cpu-city-{mode}"),&r.rgba,r.size)?;println!("cpu city requested={mode} actual={} millis={ms:?} work={}",r.aa_samples,r.tested_samples);
    }
    // CPU sample alignment: identical parent metatile and independently rendered child.
    let m=render_with_quality(&city,rect,cam,[154,171,105],Lighting::Day,4)?;
    let child=render_with_quality(&city,TileRect::new(18,(1<<17)-1,(1<<17)-1,1)?,cam,[154,171,105],Lighting::Day,4)?;
    for y in 0..256{anyhow::ensure!(&m.rgba[y*512*4..(y*512+256)*4]==&child.rgba[y*256*4..(y+1)*256*4],"AA seam mismatch");}
    println!("CPU independent 4-sample child exact equality, actual samples parent={} child={}",m.aa_samples,child.aa_samples);
    Ok(())
}
