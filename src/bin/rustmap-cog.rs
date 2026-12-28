use anyhow::{ensure,Context,Result};
use map_tile_render_gpu::data::cog::{prepare_local,write_manifest,CogOptions,CogLimits,RasterKind,Compression};
use std::path::PathBuf;
#[tokio::main]
async fn main()->Result<()>{
    let mut args=std::env::args().skip(1);
    let input=PathBuf::from(args.next().context("usage: rustmap-cog INPUT.tif OUTPUT.tif [--kind imagery|dem|categorical] [--compression deflate|zstd|jpeg] [--block-size 128|256|512|1024] [--mode]")?);
    let output=PathBuf::from(args.next().context("output TIFF required")?);
    let mut opts=CogOptions::default();
    while let Some(a)=args.next(){match a.as_str(){
        "--kind"=>opts.kind=match args.next().as_deref(){Some("imagery")=>RasterKind::Imagery,Some("dem")=>RasterKind::Dem,Some("categorical")=>RasterKind::Categorical,_=>anyhow::bail!("invalid raster kind")},
        "--compression"=>opts.compression=match args.next().as_deref(){Some("deflate")=>Compression::Deflate,Some("zstd")=>Compression::Zstd,Some("jpeg")=>Compression::Jpeg,_=>anyhow::bail!("invalid compression")},
        "--block-size"=>opts.block_size=args.next().context("block size")?.parse()?,
        "--mode"=>opts.categorical_nearest=false,
        _=>anyhow::bail!("unknown option"),
    }}
    let stem=output.file_stem().and_then(|s|s.to_str()).context("output filename")?;
    let manifest=output.with_file_name(format!("{stem}-cog-manifest.json"));
    ensure!(!manifest.exists(),"manifest already exists");
    let result=prepare_local(&input,&output,opts,CogLimits::default(),|stage|eprintln!("{stage:?}")).await?;
    write_manifest(&manifest,&result)?;
    println!("{}",serde_json::to_string_pretty(&result)?);
    Ok(())
}
