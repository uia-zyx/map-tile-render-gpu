use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial}, oblique_raster::{Camera, Lighting, Mesh, TileRect, metres_per_pixel},oblique_imagery::{ImageryGrid,ImageryWindow,ImageryBlend}};
use std::{path::PathBuf,time::Instant};
fn mesh(with_image:bool,blend:ImageryBlend,opacity:u8)->Result<Mesh>{
    let mut m=Mesh::default();m.set_dem_surface(true);
    m.quad([-170.,-170.,0.],[170.,-170.,0.],[170.,170.,0.],[-170.,170.,0.],[140,150,130],0,true)?;
    // Raised roof and walls untagged, not affected by source drape.
    let r=vec![[-10.,-10.],[10.,-10.],[10.,10.],[-10.,10.]];m.prism(&[r[0],r[1],r[2],r[0],r[2],r[3]],&[r],30.,[217,181,154],2)?;
    if with_image{
        let mut bytes=Vec::new();for y in 0..16{for x in 0..16{bytes.extend(if y<8&&x<8{[240,20,20,255]}else if y<8{[0,0,0,0]}else if x<8{[20,240,20,255]}else{[20,20,240,255]});}}
        let grid=ImageryGrid::new(ImageryWindow{bounds:[-75.,-75.,75.,75.],size:16},bytes,opacity,blend)?;m.set_imagery(grid);
    }
    Ok(m)
}
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-gpu-imagery-proof".into()));std::fs::create_dir_all(&out)?;
    let mut gpu=GpuPbrRenderer::new(false).await?;let mut pal=MaterialPalette::new();pal.insert(0,PbrMaterial::preset(MaterialKind::Unlit));pal.insert(2,PbrMaterial::preset(MaterialKind::Unlit));
    let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2)?;let m=metres_per_pixel(18);
    let at=|rgba:&[u8],x:f64,y:f64|->Vec<u8>{let px=(256.+x/m).floor()as usize;let py=(256.-y/m).floor()as usize;rgba[(py*512+px)*4..][..4].to_vec()};
    let scenes=[("no-imagery",mesh(false,ImageryBlend::Normal,100)?),("normal",mesh(true,ImageryBlend::Normal,100)?),("multiply",mesh(true,ImageryBlend::Multiply,50)?)];
    let mut ref_rgba=Vec::new();
    for (name,scene) in &scenes{
        let start=Instant::now();let r=gpu.render_with_quality_and_shadows(scene,rect,Camera::new(0,0)?,[0;3],Lighting::Day,&pal,true,false,4)?;
        image::save_buffer(out.join(format!("{name}.png")),&r.rgba,r.size as u32,r.size as u32,image::ColorType::Rgba8)?;
        let nw=at(&r.rgba,-40.,40.);let ne=at(&r.rgba,40.,40.);let sw=at(&r.rgba,-40.,-40.);let se=at(&r.rgba,40.,-40.);let outside=at(&r.rgba,100.,100.);let roof=at(&r.rgba,0.,0.);
        println!("{name}: NW={nw:?} NE(mask)={ne:?} SW={sw:?} SE={se:?} outside={outside:?} roof={roof:?} aa={} ms={:.1}",r.aa_samples,start.elapsed().as_secs_f64()*1000.);
        if *name=="no-imagery"{ref_rgba=r.rgba.clone();}
        if *name=="normal"{
            anyhow::ensure!(nw[0]>230&&nw[1]<30&&sw[1]>230&&se[2]>230,"imagery georeferencing/texture not rendered");
            anyhow::ensure!(ne==at(&ref_rgba,40.,40.)&&outside==at(&ref_rgba,100.,100.)&&roof==at(&ref_rgba,0.,0.),"source mask or raised building changed");
        }
        if *name=="multiply"{anyhow::ensure!(nw[0]>100&&nw[0]<145&&nw[1]<150,"multiply opacity not rendered");}
    }
    let scene=&scenes[1].1;let r=gpu.render_with_quality_and_shadows(scene,rect,Camera::new(45,135)?,[0;3],Lighting::Day,&pal,true,false,4)?;
    image::save_buffer(out.join("oblique-imagery.png"),&r.rgba,r.size as u32,r.size as u32,image::ColorType::Rgba8)?;
    // Remove imagery and check previous texture isn't retained on new scene.
    let r=gpu.render_with_quality_and_shadows(&scenes[0].1,rect,Camera::new(0,0)?,[0;3],Lighting::Day,&pal,true,false,4)?;
    anyhow::ensure!(r.rgba==ref_rgba,"GPU imagery persisted into unrelated mesh");
    println!("Actual texture, blend, source mask and geometry select PASS");
    Ok(())
}
