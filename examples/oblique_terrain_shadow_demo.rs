//! Native, synthetic sloped-terrain proof. No measured terrain claim.
use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial},oblique_raster::{Camera, Lighting, Mesh, TileRect}};
use std::{path::PathBuf, time::Instant};
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-terrain-shadow-demo".into()));std::fs::create_dir_all(&out)?;
    let mut mesh=Mesh::default();mesh.set_dem_surface(true);
    let terrain_height=|x:f64,y:f64|100.+x*0.10+y*0.08+90.*((-((x+180.)/65.).powi(2)-((y+55.)/110.).powi(2)).exp());
    let mut elevations=Vec::new();for y in 0..65{for x in 0..65{elevations.push(terrain_height(-340.+x as f64*10.,-340.+y as f64*10.));}}
    mesh.terrain_grid([-340.,-340.],[10.,10.],65,65,&elevations,[145,170,114],1)?;
    // A real roof/walls mesh perched on the slope, not a projected proxy.
    let ring=[[ -70.,-80.],[ -28.,-80.],[ -28.,-32.],[ -70.,-32.]];
    let base=ring.map(|p|[p[0],p[1],terrain_height(p[0],p[1])]);
    let roof=ring.map(|p|[p[0],p[1],terrain_height(-49.,-56.)+55.]);
    for i in 0..4{let j=(i+1)%4;mesh.quad(base[i],base[j],roof[j],roof[i],[196,166,135],2,true)?;}
    mesh.quad(roof[0],roof[1],roof[2],roof[3],[177,137,109],2,true)?;
    let mut pal=MaterialPalette::new();pal.insert(1,PbrMaterial::preset(MaterialKind::Grass));pal.insert(2,PbrMaterial::preset(MaterialKind::Masonry));
    let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2)?;let camera=Camera::new(0,0)?;
    let mut gpu=GpuPbrRenderer::new(false).await?;println!("adapter={:?}",gpu.adapter);
    let mut frames=vec![];
    for (name,lighting,enabled) in [("day-no-shadow",Lighting::Day,false),("day-shadow",Lighting::Day,true),("night-no-shadow",Lighting::Night,false),("night-shadow",Lighting::Night,true)]{
        let start=Instant::now();let r=gpu.render_with_terrain_shadows(&mesh,rect,camera,[137,155,122],lighting,&pal,true,enabled)?;
        image::save_buffer(out.join(format!("{name}.png")),&r.rgba,r.size as u32,r.size as u32,image::ColorType::Rgba8)?;
        println!("{name}: {:.2}ms shadow_map_size={} shadow_triangles={} main_triangles={} upload_bytes={}",start.elapsed().as_secs_f64()*1000.,r.shadow_map_size,r.shadow_triangles,r.submitted_triangles,r.upload_bytes);
        frames.push(r.rgba);
    }
    let changes=frames[0].chunks_exact(4).zip(frames[1].chunks_exact(4)).filter(|(a,b)|a!=b).count();
    let darkened=frames[0].chunks_exact(4).zip(frames[1].chunks_exact(4)).filter(|(a,b)|a[0] as i32-b[0] as i32>12 && a[1] as i32-b[1] as i32>12).count();
    let night=frames[2]!=frames[3];println!("day_changed={changes} darkened_pixels={darkened} night_changed={night}");
    anyhow::ensure!(changes>500&&darkened>200&&!night,"actual daylight-only caster shadow not proven");
    Ok(())
}
