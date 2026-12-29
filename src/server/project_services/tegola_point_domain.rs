//! Compile-time, generation-fenced point extent attestation for the managed
//! regional importer. Does not read the user's selected REGION_BBOX or infer
//! bounds from an external data source. No database scans or per-tile reads.
use anyhow::{ensure,Context,Result};
use map_tile_render_gpu::tile::Tile;
use serde::{Deserialize,Serialize};
use serde_json::Value;
use std::{fs,path::Path,io::Read};
const IMPORT_METHOD:&str="osm2pgsql 2.1.1 Flex / PostGIS (direct three tables)";
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PointDomain {
    pub generation:String,
    pub source_sha256:String,
    pub bounds:[f64;4],
}
fn lowercase_hex(value:&str,n:usize)->bool{
    value.len()==n&&value.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'))
}
/// The importer verifies actual node extent of the complete staged PBF
/// snapshot, and Flex planet_osm_point is type=node only. The render bbox can
/// be an arbitrary operator override and is intentionally not consulted.
pub fn from_provenance(generation:&str,digest:&str,source:&Value,manifest:&Value)->Result<PointDomain>{
    ensure!(lowercase_hex(generation,16)&&lowercase_hex(digest,64),"invalid immutable managed identity");
    ensure!(manifest["generation"]==generation&&manifest["render_mode"]=="direct"&&manifest["snapshot"]["sha256"]==digest
        &&source["sha256"]==digest&&source["source_id"]=="regional"&&source["import_method"]==IMPORT_METHOD,"managed point provenance differs from active generation");
    ensure!(source["actual_node_bbox"]==manifest["snapshot"]["actual_node_bbox"],"verified node extent disagreement");
    let bounds:[f64;4]=serde_json::from_value(source["actual_node_bbox"].clone())?;
    // Conservative strict Mercator latitude limits with tiny numeric safety
    // margin. Polar/out-of-domain data is not silently discarded.
    ensure!(bounds.iter().all(|v|v.is_finite())&&bounds[0]>=-180.&&bounds[2]<=180.&&bounds[1]>-85.0511287&&bounds[3]<85.0511287&&bounds[0]<=bounds[2]&&bounds[1]<=bounds[3],"actual node extent outside supported Mercator point domain");
    let schema=format!("map_region_{generation}");
    ensure!(manifest["inventory"]["relations"].as_array().is_some_and(|rows|rows.iter().any(|r|r.as_array().is_some_and(|v|v.len()==3&&v[0]==schema&&v[1]=="planet_osm_point"&&v[2]=="r"))),"managed point table not in attested inventory");
    Ok(PointDomain{generation:generation.into(),source_sha256:digest.into(),bounds})
}
fn read_regular(path:&Path,max:usize)->Result<Vec<u8>>{
    let meta=fs::symlink_metadata(path)?;ensure!(meta.is_file()&&!meta.file_type().is_symlink()&&meta.len()<=max as u64&&path.canonicalize()?==path,"invalid managed provenance file");
    let mut bytes=Vec::new();fs::File::open(path)?.take(max as u64+1).read_to_end(&mut bytes)?;
    let after=fs::symlink_metadata(path)?;ensure!(bytes.len() as u64==meta.len()&&after.len()==meta.len()&&after.modified()?==meta.modified()?&&!after.file_type().is_symlink(),"managed provenance changed while reading");
    Ok(bytes)
}
/// The renderer entrypoint already validates these committed generation
/// files against the snapshot provenance. Require the exact pointer-relative
/// source path and matching immutable manifest, not an arbitrary supplied
/// source.json. Caller separately verifies the registered managed layer scope.
pub fn read_attested_domain(generation:&str,digest:&str,pointer:&Path,source_path:&Path)->Result<PointDomain>{
    ensure!(lowercase_hex(generation,16)&&lowercase_hex(digest,64)&&pointer.is_absolute(),"invalid managed point domain scope");
    let first=read_regular(pointer,32)?;ensure!(std::str::from_utf8(&first)?.trim()==generation,"managed generation changed");
    let parent=pointer.parent().context("missing managed pointer parent")?.join(generation);
    ensure!(source_path==parent.join("source.json")&&parent.canonicalize()?==parent,"source provenance is not committed generation-local source.json");
    let source=serde_json::from_slice(&read_regular(source_path,8192)?)?;
    let manifest=serde_json::from_slice(&read_regular(&parent.join("manifest.json"),16*1024*1024)?)?;
    let domain=from_provenance(generation,digest,&source,&manifest)?;
    ensure!(read_regular(pointer,32)?==first,"managed generation changed during attest");
    Ok(domain)
}
/// Use the finest actual ancestor covering the entire candidate neighborhood
/// intersected with trusted source-domain bounds. None means a provably empty
/// search. An untrusted/external source must use the ordinary covering helper.
pub fn covering_point_domain(target:Tile,cap:u8,source_buffer:f64,required_padding:f64,domain:&PointDomain)->Result<Option<Tile>>{
    ensure!(!target.is_metatile()&&cap<=22&&source_buffer.is_finite()&&(0. ..=256.).contains(&source_buffer)&&required_padding.is_finite()&&(0. ..=4096.).contains(&required_padding),"invalid point coverage request");
    let b=target.lonlat_bounds(required_padding);let d=domain.bounds;
    let needed=[b[0].max(d[0]),b[1].max(d[1]),b[2].min(d[2]),b[3].min(d[3])];
    if needed[0]>needed[2]||needed[1]>needed[3]{return Ok(None)}
    for z in (0..=target.z.min(cap)).rev(){
        let anchor=map_tile_render_gpu::mvt_decode::ancestor_tile(target,z)?;let available=anchor.lonlat_bounds(source_buffer);
        if needed[0]>=available[0]&&needed[1]>=available[1]&&needed[2]<=available[2]&&needed[3]<=available[3]{return Ok(Some(anchor));}
    }
    anyhow::bail!("no MVT source ancestor covers attested point search")
}
#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn proven_managed_node_bounds_allow_world_coverage_but_not_untrusted_override()->Result<()>{
        let generation="0123456789abcdef";let digest="a".repeat(64);let source=json!({"source_id":"regional","sha256":digest,"import_method":IMPORT_METHOD,"actual_node_bbox":[29.26,48.79,47.67,59.65],"selected_render_bbox":[5.,5.,6.,6.]});
        let manifest=json!({"generation":generation,"render_mode":"direct","snapshot":{"sha256":digest,"actual_node_bbox":[29.26,48.79,47.67,59.65]},"inventory":{"relations":[["map_region_0123456789abcdef","planet_osm_point","r"]]}});
        let file=tempfile::tempdir()?;let root=file.path().canonicalize()?;let dir=root.join(generation);fs::create_dir(&dir)?;
        let pointer=root.join("active");let source_path=dir.join("source.json");fs::write(&pointer,generation)?;fs::write(&source_path,serde_json::to_vec(&source)?)?;fs::write(dir.join("manifest.json"),serde_json::to_vec(&manifest)?)?;
        let domain=read_attested_domain(generation,&digest,&pointer,&source_path)?;
        assert_eq!(domain.bounds,[29.26,48.79,47.67,59.65]);
        // Global z0 needs the full point source, no artificial out-of-world
        // halo. Native ordinary helper cannot cover this raw padding.
        let t=Tile::new(0,0,0)?;
        assert!(map_tile_render_gpu::mvt_decode::covering_ancestor(t,22,64.,1200.).is_err());
        assert_eq!(covering_point_domain(t,22,64.,1200.,&domain)?,Some(t));
        // Actual target away from importer source extent is provably empty.
        let outside=Tile::new(18,100,100)?;
        assert_eq!(covering_point_domain(outside,22,64.,1200.,&domain)?,None);
        // No domain proof on selected override, generation mismatch,
        // external source or polar actual extent.
        let mut bad=source.clone();bad["actual_node_bbox"]=json!([29.,48.,48.,86.]);let mut wrong=manifest.clone();wrong["snapshot"]["actual_node_bbox"]=bad["actual_node_bbox"].clone();
        assert!(from_provenance(generation,&digest,&bad,&wrong).is_err());
        bad=source.clone();bad["source_id"]=json!("external");assert!(from_provenance(generation,&digest,&bad,&manifest).is_err());
        assert!(read_attested_domain(generation,&digest,&pointer,&root.join("source.json")).is_err());
        fs::write(&pointer,"ffffffffffffffff")?;assert!(read_attested_domain(generation,&digest,&pointer,&source_path).is_err());
        Ok(())
    }
}
