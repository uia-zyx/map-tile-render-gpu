use anyhow::Result;
use map_tile_render_gpu::engine::{oblique_pbr::{GpuPbrRenderer, MaterialKind, MaterialPalette, PbrMaterial}, oblique_raster::{Camera, Lighting, Mesh, TileRect, metres_per_pixel,render_with_quality},oblique_imagery::{ImageryGrid,ImageryWindow,ImageryBlend},oblique_terrain::TerrainGrid,building_appearance::{self,BuildingAppearance,Hints,RoofShape},live_scene};
use std::path::PathBuf;
fn actual_roof(m:&mut Mesh,dem:&TerrainGrid,ring:Vec<[f64;2]>,order:u32)->Result<()>{
    let start=m.triangles().len();m.building_prism(&[ring[0],ring[1],ring[2],ring[0],ring[2],ring[3]],&[ring.clone()],24.,[174,166,154],order)?;
    anyhow::ensure!(dem.ground_building(m,start,[(ring[0][0]+ring[2][0])/2.,(ring[0][1]+ring[2][1])/2.])?,"roof grounding");
    Ok(())
}
fn mesh()->Result<Mesh>{
    let mut m=Mesh::default();let dem=TerrainGrid::from_meters([-180.,-180.],360.,2,2,vec![Some(0.);4],0.)?;dem.append(&mut m,[125,135,110])?;
    actual_roof(&mut m,&dem,vec![[-70.,-25.],[-20.,-25.],[-20.,25.],[-70.,25.]],1)?;
    // Generic roof-looking prism must NOT become an imagery roof.
    let r=vec![[20.,-25.],[70.,-25.],[70.,25.],[20.,25.]];let start=m.triangles().len();m.prism(&[r[0],r[1],r[2],r[0],r[2],r[3]],&[r],24.,[174,166,154],2)?;dem.ground_rigid(&mut m,start,[45.,0.])?;
    // Gabled real building via procedural appearance: roof panels tagged;
    // gable walls, windows and synthetic details remain untagged.
    let r=vec![[-50.,40.],[-10.,40.],[-10.,70.],[-50.,70.]];let start=m.triangles().len();
    building_appearance::append(&mut m,&[r[0],r[1],r[2],r[0],r[2],r[3]],&[r],32.,3,18,BuildingAppearance{roof_shape:RoofShape::Gabled,detail_zoom:18,..Default::default()},Hints::default(),None)?;
    dem.ground_building(&mut m,start,[-30.,55.])?;
    let mut bytes=Vec::new();for y in 0..32{for _x in 0..32{bytes.extend(if y<16{[25,210,230,255]}else{[0,0,0,0]});}}
    m.set_imagery(ImageryGrid::new(ImageryWindow{bounds:[-100.,-100.,100.,100.],size:32},bytes,100,ImageryBlend::Normal)?);
    let roofs=m.triangles().iter().enumerate().filter(|(i,_)|m.is_roof(*i)).count();
    anyhow::ensure!(roofs>2&&m.triangles().iter().enumerate().all(|(i,t)|!m.is_roof(i)||t.order!=2),"roof provenance failed");
    println!("explicit roof triangles={roofs}, total={}",m.triangles().len());
    m.clear_flat_shadow_geometry();
    anyhow::ensure!(m.triangles().iter().enumerate().filter(|(i,_)|m.is_roof(*i)).count()==roofs,"roof tags lost during shadow cleanup");
    Ok(m)
}
fn pixel(rgba:&[u8],x:f64,y:f64)->[u8;4]{let m=metres_per_pixel(18);let px=(256.+x/m).floor()as usize;let py=(256.-y/m).floor()as usize;rgba[(py*512+px)*4..][..4].try_into().unwrap()}
fn save(out:&PathBuf,name:&str,rgba:&[u8],size:usize)->Result<()>{image::save_buffer(out.join(format!("{name}.png")),rgba,size as u32,size as u32,image::ColorType::Rgba8)?;Ok(())}
#[tokio::main]
async fn main()->Result<()>{
    let out=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||"oblique-roof-imagery-proof".into()));std::fs::create_dir_all(&out)?;
    let mut m=mesh()?;let rect=TileRect::new(18,(1<<17)-1,(1<<17)-1,2)?;let cam=Camera::new(0,0)?;
    let mut gpu=GpuPbrRenderer::new(false).await?;let mut pal=MaterialPalette::new();for i in 0..4{pal.insert(i,PbrMaterial::preset(MaterialKind::Unlit));}
    let mut gpu_before=Vec::new();let mut cpu_before=Vec::new();let mut live_before=0;
    for enabled in [false,true]{
        m.set_imagery_roofs(enabled);
        let r=gpu.render_with_quality_and_shadows(&m,rect,cam,[0;3],Lighting::Day,&pal,true,false,4)?;
        let c=render_with_quality(&m,rect,cam,[0;3],Lighting::Day,4)?;
        save(&out,&format!("gpu-roof-{enabled}"),&r.rgba,r.size)?;save(&out,&format!("cpu-roof-{enabled}"),&c.rgba,c.size)?;
        let live=live_scene::export(&m,[-150.,-150.,150.,150.],"model.glb")?;
        std::fs::write(out.join(format!("live-roof-{enabled}.glb")),&live.glb)?;
        let n=u32::from_le_bytes(live.glb[12..16].try_into().unwrap())as usize;let j:serde_json::Value=serde_json::from_slice(&live.glb[20..20+n])?;
        println!("enabled={enabled} GPU roof={:?} nodata={:?} generic={:?} CPU roof={:?} nodata={:?} generic={:?} live roof={:?}",pixel(&r.rgba,-45.,15.),pixel(&r.rgba,-45.,-15.),pixel(&r.rgba,45.,15.),pixel(&c.rgba,-45.,15.),pixel(&c.rgba,-45.,-15.),pixel(&c.rgba,45.,15.),j["extras"]["roofImagery"]);
        if enabled{
            anyhow::ensure!(pixel(&r.rgba,-45.,15.)==[25,210,230,255],"actual roof source texture missing");
            anyhow::ensure!(pixel(&r.rgba,-45.,-15.)==pixel(&gpu_before,-45.,-15.)&&pixel(&r.rgba,45.,15.)==pixel(&gpu_before,45.,15.),"GPU roof mask/generic geometry changed");
            anyhow::ensure!(pixel(&c.rgba,-45.,15.)!=pixel(&cpu_before,-45.,15.)&&pixel(&c.rgba,-45.,-15.)==pixel(&cpu_before,-45.,-15.)&&pixel(&c.rgba,45.,15.)==pixel(&cpu_before,45.,15.),"CPU source or mask/generic geometry incorrect");
            anyhow::ensure!(live.triangles==live_before&&j["extras"]["roofImagery"]["texturedSourceTriangles"].as_u64().unwrap_or(0)>0,"live imagery or geometry wrong");
        }else{gpu_before=r.rgba;cpu_before=c.rgba;live_before=live.triangles;}
    }
    for enabled in [false,true]{m.set_imagery_roofs(enabled);let r=gpu.render_with_quality_and_shadows(&m,rect,Camera::new(45,135)?,[0;3],Lighting::Day,&pal,true,false,4)?;save(&out,&format!("gpu-oblique-roof-{enabled}"),&r.rgba,r.size)?;}
    println!("Roof texture scope, CPU/GPU no-data, live immutable geometry PASS");
    Ok(())
}
