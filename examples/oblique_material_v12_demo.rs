use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial}, oblique_raster::{Camera, Lighting, Mesh, TileRect}, building_appearance::{self, BuildingAppearance, Hints, RoofShape},building_material::BuildingMaterial};
use std::{path::PathBuf,time::Instant};
fn scene()->Result<Mesh>{
    let mut m=Mesh::default();let flat=|m:&mut Mesh,x:f64,y:f64,w:f64,h:f64,color,order|m.quad([x,y,0.],[x+w,y,0.],[x+w,y+h,0.],[x,y+h,0.],color,order,false);
    flat(&mut m,-320.,-320.,640.,640.,[148,173,110],1)?;
    flat(&mut m,-320.,-320.,152.,640.,[63,135,156],2)?;
    flat(&mut m,-168.,-320.,20.,640.,[172,154,121],3)?;
    for x in [-110.,25.,160.]{flat(&mut m,x-10.,-320.,20.,640.,[116,115,111],4)?;}
    for y in [-120.,135.]{flat(&mut m,-150.,y-6.,470.,12.,[116,115,111],4)?;}
    let kinds=[BuildingMaterial::Tiles,BuildingMaterial::Concrete,BuildingMaterial::Metal,BuildingMaterial::Bitumen,BuildingMaterial::Copper,BuildingMaterial::Vegetation];
    for i in 0..6{let x=-75.+(i%3)as f64*95.;let y=-85.+(i/3)as f64*150.;
        let ring=vec![[x,y],[x+40.,y],[x+40.,y+35.],[x,y+35.]];
        building_appearance::append(&mut m,&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring],26.+(i%3) as f64*7.,5+i as u32,20,BuildingAppearance{roof_shape:if i==0{RoofShape::Gabled}else{RoofShape::Flat},roof_material:kinds[i],wall_material:[BuildingMaterial::Stucco,BuildingMaterial::Concrete,BuildingMaterial::Metal,BuildingMaterial::Brick,BuildingMaterial::Glass,BuildingMaterial::Wood][i],detail_zoom:18,..Default::default()},Hints::default(),None)?;
    }
    let mut heights=vec![];for y in 0..25{for x in 0..25{heights.push(1.+((x as f64*0.25).sin()*(y as f64*0.2).cos()+1.)*3.);}}
    m.terrain_grid([100.,-165.],[2.,2.],25,25,&heights,[157,140,110],20)?;
    Ok(m)
}
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-material-v12-proof".into()));std::fs::create_dir_all(&out)?;
    let mesh=scene()?;let mut p=MaterialPalette::new();
    for (order,kind) in [(1,MaterialKind::Grass),(2,MaterialKind::Water),(3,MaterialKind::Ground),(4,MaterialKind::Asphalt),(20,MaterialKind::Ground)]{p.insert(order,PbrMaterial::preset(kind));}
    for order in 5..11{p.insert(order,PbrMaterial::preset(MaterialKind::Masonry));}
    let mut gpu=GpuPbrRenderer::new(false).await?;println!("adapter={:?} anisotropy={} samples={}",gpu.adapter,gpu.anisotropy,gpu.max_sample_count);
    let far=TileRect::new(18,(1<<17)-1,(1<<17)-1,2)?;let close=TileRect::new(20,(1<<19)-1,(1<<19)-1,2)?;
    for (name,rect,cam,lighting) in [("city",far,Camera::new(45,135)?,Lighting::Day),("closer",close,Camera::new(60,135)?,Lighting::Day),("night",far,Camera::new(45,135)?,Lighting::Night)]{
        let mut results=vec![];
        for enabled in [false,true]{
            let t=Instant::now();let r=gpu.render_with_quality_and_shadows(&mesh,rect,cam,[148,173,110],lighting,&p,enabled,false,4)?;
            image::save_buffer(out.join(format!("{name}-{enabled}.png")),&r.rgba,r.size as u32,r.size as u32,image::ColorType::Rgba8)?;
            println!("{name} textures={enabled}: {:.1}ms count={} samples={}",t.elapsed().as_secs_f64()*1000.,r.submitted_triangles,r.aa_samples);results.push(r.rgba);
        }
        let count=results[0].chunks_exact(4).zip(results[1].chunks_exact(4)).filter(|(a,b)|a!=b).count();
        println!("{name}: actual photo/ao/height texture contribution changed={count}");anyhow::ensure!(count>1000,"material texture contribution missing");
    }
    Ok(())
}
