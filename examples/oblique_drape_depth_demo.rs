//! Native comparative proof for DEM drape ordering.
use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial},oblique_raster::{Camera, Lighting, Mesh, TileRect},oblique_terrain::TerrainGrid};
use std::path::PathBuf;
fn make_mesh(overlays:bool)->Result<Mesh>{
    let mut elevations=Vec::new();for y in 0..65{for x in 0..65{
        let xf=-620.+x as f64*20.;let yf=-620.+y as f64*20.;
        elevations.push(Some(32.+xf*0.02+yf*0.015+4.*(xf*0.022).sin()*(yf*0.019).cos()));
    }}
    let dem=TerrainGrid::from_meters([-620.,-620.],20.,65,65,elevations,0.)?;
    let mut mesh=Mesh::default();dem.append(&mut mesh,[175,159,132])?;
    let mut work=0u64;
    let quad=|m:&mut Mesh,xa:f64,ya:f64,xb:f64,yb:f64,c,order|m.quad([xa,ya,0.],[xb,ya,0.],[xb,yb,0.],[xa,yb,0.],c,order,false);
    if overlays{
        // Arbitrary triangulation and different layer sizes over same terrain.
        let start=mesh.triangles().len();quad(&mut mesh,-578.,-552.,606.,611.,[165,155,126],1)?;dem.drape(&mut mesh,start,&mut work)?;
        let start=mesh.triangles().len();
        for row in 0..5{for col in 0..5{let x=-555.+col as f64*220.;let y=-540.+row as f64*218.;quad(&mut mesh,x,y,x+220.,y+218.,[173,161,137],2)?;}}
        dem.drape(&mut mesh,start,&mut work)?;
    }
    let start=mesh.triangles().len();let ring=[[-590.,-580.],[602.,-580.],[602.,615.],[-590.,615.]];
    let q=[ring[0],ring[1],ring[2],ring[3]];
    mesh.triangle([[q[0][0],q[0][1],0.],[q[1][0],q[1][1],0.],[q[3][0],q[3][1],0.]],[43,82,103],3,false)?;
    mesh.triangle([[q[1][0],q[1][1],0.],[q[2][0],q[2][1],0.],[q[3][0],q[3][1],0.]],[43,82,103],3,false)?;
    dem.drape(&mut mesh,start,&mut work)?;
    let start=mesh.triangles().len();let ring=vec![[-38.,-31.],[12.,-31.],[12.,20.],[-38.,20.]];mesh.prism(&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring],42.,[199,146,101],4)?;dem.ground_building(&mut mesh,start,[-10.,-5.])?;
    Ok(mesh)
}
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-drape-depth-proof".into()));std::fs::create_dir_all(&out)?;
    let mut pal=MaterialPalette::new();for n in 0..4{pal.insert(n,PbrMaterial::preset(MaterialKind::Unlit));}pal.insert(4,PbrMaterial::preset(MaterialKind::Masonry));
    let full=make_mesh(true)?;let refmesh=make_mesh(false)?;
    let mut gpu=GpuPbrRenderer::new(false).await?;println!("adapter={:?} full_triangles={} reference_triangles={}",gpu.adapter,full.triangles().len(),refmesh.triangles().len());
    let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2)?;
    for angle in [0u8,30,45,60]{
        let camera=Camera::new(angle,135)?;
        let a=gpu.render_with_terrain_shadows(&full,rect,camera,[137,155,122],Lighting::Day,&pal,false,false)?;
        let b=gpu.render_with_terrain_shadows(&refmesh,rect,camera,[137,155,122],Lighting::Day,&pal,false,false)?;
        image::save_buffer(out.join(format!("overlay-{angle}.png")),&a.rgba,a.size as u32,a.size as u32,image::ColorType::Rgba8)?;
        image::save_buffer(out.join(format!("reference-{angle}.png")),&b.rgba,b.size as u32,b.size as u32,image::ColorType::Rgba8)?;
        let changed=a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).filter(|(a,b)|a!=b).count();
        let lower=[[175,159,132,255],[165,155,126,255],[173,161,137,255]];
        let is_terrain=|p:&[u8]|lower.iter().any(|c|p==c)||p==[43,82,103,255];
        let leak=a.rgba.chunks_exact(4).filter(|x|lower.iter().any(|c|*x==c)).count();
        let raised_mismatch=a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).filter(|(a,b)|(!is_terrain(a)||!is_terrain(b))&&a!=b).count();
        println!("angle={angle} differing_pixels={changed} lower_layer_leak_pixels={leak} raised_mismatch={raised_mismatch}");
        anyhow::ensure!(leak<=32&&raised_mismatch==0,"coincident lower terrain layer leaked through top surface");
    }
    Ok(())
}
