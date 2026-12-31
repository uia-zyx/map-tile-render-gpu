use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial},oblique_raster::{Camera, Lighting, Mesh, TileRect, Triangle},scene_assets::{leaf_texture,LEAF_ALPHA_CUTOFF}};
use std::path::PathBuf;
fn scene(mode:u8)->Result<Mesh>{
    let mut m=Mesh::default();m.set_dem_surface(true);
    m.quad([-170.,-170.,0.],[170.,-170.,0.],[170.,170.,0.],[-170.,170.,0.],[166,174,132],0,true)?;
    if mode==0{return Ok(m)}
    let pts=[[-45.,-42.,35.],[45.,-42.,35.],[45.,42.,35.],[-45.,42.,35.]];
    let transparent=[0.0001,0.0001];
    let uv0=match mode{1=>[transparent;4],2=>[[0.02,0.02],[0.48,0.02],[0.48,0.48],[0.02,0.48]],_=>[[0.,0.];4]};
    for ids in [[0,1,2],[0,2,3]]{
        let t=Triangle{vertices:ids.map(|i|pts[i]),color:[240,245,230],order:1,lit:true,shadow:false};
        if mode==3{m.add(t)?;}else{m.add_foliage(t,ids.map(|i|uv0[i]))?;}
    }
    Ok(m)
}
fn diff(a:&[u8],b:&[u8])->usize{a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a,b)|a!=b).count()}
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-gpu-foliage-proof".into()));std::fs::create_dir_all(&out)?;
    let source=leaf_texture();anyhow::ensure!(source.get_pixel(0,0)[3]as f32/255.<LEAF_ALPHA_CUTOFF,"test transparent atlas edge changed");
    let mut gpu=GpuPbrRenderer::new(false).await?;let mut pal=MaterialPalette::new();pal.insert(0,PbrMaterial::preset(MaterialKind::Ground));pal.insert(1,PbrMaterial::preset(MaterialKind::Grass));
    let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2)?;let cam=Camera::new(0,0)?;
    let mut daylight=vec![];let mut unshadowed=vec![];
    for (mode,name) in [(0,"ground"),(1,"transparent-card"),(2,"cutout-card"),(3,"solid-card")]{
        let mesh=scene(mode)?;
        let a=gpu.render_with_quality_and_shadows(&mesh,rect,cam,[0;3],Lighting::Day,&pal,true,true,4)?;
        let b=gpu.render_with_quality_and_shadows(&mesh,rect,cam,[0;3],Lighting::Day,&pal,true,false,4)?;
        image::save_buffer(out.join(format!("{name}-shadow.png")),&a.rgba,a.size as u32,a.size as u32,image::ColorType::Rgba8)?;
        image::save_buffer(out.join(format!("{name}-no-shadow.png")),&b.rgba,b.size as u32,b.size as u32,image::ColorType::Rgba8)?;
        println!("{name}: actual shadow_map={} casters={} shadow_changed={}",a.shadow_map_size,a.shadow_triangles,diff(&a.rgba,&b.rgba));
        daylight.push(a.rgba);unshadowed.push(b.rgba);
    }
    let visible=diff(&unshadowed[0],&unshadowed[2]);let solid=diff(&unshadowed[0],&unshadowed[3]);
    let cutshadow=diff(&daylight[2],&unshadowed[2]);let solidshadow=diff(&daylight[3],&unshadowed[3]);
    println!("transparent visible={} transparent with depth/shadow={} actual leaf pixels={} solid card pixels={} cutout shadow pixels={} solid-card shadow pixels={}",diff(&unshadowed[0],&unshadowed[1]),diff(&daylight[0],&daylight[1]),visible,solid,cutshadow,solidshadow);
    // Compare transparency against same actual scene; identical light-space
    // bounds include a transparent card and could slightly change shadow
    // sampling on other geometry, but a flat plane has no self-shadow.
    anyhow::ensure!(daylight[0]==daylight[1]&&unshadowed[0]==unshadowed[1],"transparent leaf card occluded ground or cast a solid shadow");
    anyhow::ensure!(visible>100&&visible<solid/2,"actual cutout silhouette absent or solid");
    anyhow::ensure!(cutshadow>100&&cutshadow<solidshadow,"actual native directional cutout shadow absent or solid");
    let m=scene(1)?;let disabled=gpu.render_with_quality_and_shadows(&m,rect,cam,[0;3],Lighting::Day,&pal,false,true,4)?;
    let ref_off=gpu.render_with_quality_and_shadows(&scene(0)?,rect,cam,[0;3],Lighting::Day,&pal,false,true,4)?;
    anyhow::ensure!(disabled.rgba==ref_off.rgba,"disabling material textures disabled leaf visibility mask");
    println!("Actual GPU cutout visibility + shadow + texture-disabled mask PASS");Ok(())
}
