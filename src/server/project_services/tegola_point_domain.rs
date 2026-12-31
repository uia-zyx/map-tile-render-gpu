//! Compile-time, generation-fenced point extent attestation for the managed
//! regional importer. Does not read the user's selected REGION_BBOX or infer
//! bounds from an external data source. No database scans or per-tile reads.
use anyhow::{ensure,Context,Result};
use map_tile_render_gpu::tile::Tile;
use serde::{Deserialize,Serialize};
use serde_json::Value;
use std::{fs,path::Path,io::Read};
const IMPORT_METHOD:&str="osm2pgsql 2.1.1 Flex / PostGIS (direct three tables)";
const OSMIUM_IMPORT_METHOD:&str="Osmium Tool 1.18.0 / PostGIS (thematic physical partitions)";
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
/// snapshot. Flex planet_osm_point is type=node only; the exact managed
/// Osmium profile likewise materializes only node-identity Point features
/// in its verified thematic point parent. The render bbox can be an
/// arbitrary operator override and is intentionally not consulted.
pub fn from_provenance(generation:&str,digest:&str,source:&Value,manifest:&Value)->Result<PointDomain>{
    ensure!(lowercase_hex(generation,16)&&lowercase_hex(digest,64),"invalid immutable managed identity");
    ensure!(manifest["generation"]==generation&&manifest["render_mode"]=="direct"&&manifest["snapshot"]["sha256"]==digest
        &&source["sha256"]==digest&&source["source_id"]=="regional","managed point provenance differs from active generation");
    let relation_kind=match source["import_method"].as_str(){
        Some(IMPORT_METHOD)=>{
            // Older Flex snapshots did not record an explicit import profile.
            ensure!(manifest["settings"]["import_profile"].is_null()||manifest["settings"]["import_profile"]=="flex","Flex point provenance profile mismatch");
            "r"
        }
        Some(OSMIUM_IMPORT_METHOD)=>{
            // Do not infer this profile from a partitioned external table.
            // Verify exact importer/version, immutable snapshot and the
            // node-only materialization accounting emitted by the importer.
            let settings=&manifest["settings"];let osmium=&manifest["osmium"];let snapshot=&manifest["snapshot"];
            ensure!(settings["import_profile"]=="osmium"&&settings["render_mode"]=="direct"
                &&osmium["tool_version"]=="1.18.0","Osmium point provenance profile/version mismatch");
            ensure!(matches!(settings["osmium_error_policy"].as_str(),Some("report"|"fail"))
                &&osmium["export_geometry_errors"].as_u64().is_some_and(|n|settings["osmium_error_policy"]=="report"||n==0),"invalid Osmium import error policy");
            let nodes=snapshot["counts"]["nodes"].as_u64().context("missing verified Osmium source node count")?;
            let points=osmium["render_rows"]["point"].as_u64().context("missing Osmium rendered point count")?;
            let exported=osmium["exported_features"].as_u64().context("missing Osmium exported feature count")?;
            ensure!(nodes>0&&points<=nodes&&points<=exported,"Osmium point accounting exceeds actual node/export counts");
            ensure!(source["pbf_bytes"].as_u64().is_some_and(|n|n>0)&&source["pbf_bytes"]==snapshot["pbf_bytes"],"Osmium snapshot size mismatch");
            "p"
        }
        _=>anyhow::bail!("unrecognized managed point importer"),
    };
    ensure!(source["actual_node_bbox"]==manifest["snapshot"]["actual_node_bbox"],"verified node extent disagreement");
    let bounds:[f64;4]=serde_json::from_value(source["actual_node_bbox"].clone())?;
    // Conservative strict Mercator latitude limits with tiny numeric safety
    // margin. Polar/out-of-domain data is not silently discarded.
    ensure!(bounds.iter().all(|v|v.is_finite())&&bounds[0]>=-180.&&bounds[2]<=180.&&bounds[1]>-85.0511287&&bounds[3]<85.0511287&&bounds[0]<=bounds[2]&&bounds[1]<=bounds[3],"actual node extent outside supported Mercator point domain");
    let schema=format!("map_region_{generation}");
    let relations=manifest["inventory"]["relations"].as_array().context("missing managed relation inventory")?;
    let point=relations.iter().filter(|r|r.as_array().is_some_and(|v|v.len()==3&&v[0]==schema&&v[1]=="planet_osm_point")).collect::<Vec<_>>();
    ensure!(point.len()==1&&point[0][2]==relation_kind,"managed point table not in attested inventory");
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
    #[test]fn exact_osmium_profile_proves_node_only_partition_and_rejects_spoofing()->Result<()>{
        let generation="57669330a85f14c8";let digest="9f15a769c9d95ca453044715339aa6b60498ac6715c2df13e8f0036840b47249";
        let bounds=[7.2081882,43.3026367,7.6158911,43.7594835];
        // Real Monaco generation contract, trimmed to attestation fields.
        let source=json!({"source_id":"regional","sha256":digest,"import_method":OSMIUM_IMPORT_METHOD,"pbf_bytes":710270,"actual_node_bbox":bounds,"selected_render_bbox":[7.408583,43.483817,7.595671,43.75293]});
        let manifest=json!({"generation":generation,"render_mode":"direct","settings":{"import_profile":"osmium","render_mode":"direct","osmium_error_policy":"report"},"snapshot":{"sha256":digest,"actual_node_bbox":bounds,"pbf_bytes":710270,"counts":{"nodes":41973}},"osmium":{"tool_version":"1.18.0","export_geometry_errors":0,"exported_features":12819,"render_rows":{"point":4301}},"inventory":{"relations":[["map_region_57669330a85f14c8","planet_osm_point","p"],["map_region_57669330a85f14c8","osm_places","r"]]}});
        let domain=from_provenance(generation,digest,&source,&manifest)?;
        assert_eq!(domain.bounds,bounds);
        let world=Tile::new(0,0,0)?;
        assert_eq!(covering_point_domain(world,22,64.,1200.,&domain)?,Some(world));
        // Missing/mismatched profile, tool version, physical relation type,
        // count, snapshot digest/size, or extent cannot attest a domain.
        for (ptr,value) in [
            ("/settings/import_profile",json!("flex")),
            ("/settings/render_mode",json!("other")),
            ("/settings/osmium_error_policy",json!("unknown")),
            ("/osmium/tool_version",json!("1.18.1")),
            ("/osmium/render_rows/point",json!(41974)),
            ("/osmium/render_rows/point",Value::Null),
            ("/osmium/exported_features",json!(4300)),
            ("/snapshot/counts/nodes",Value::Null),
            ("/snapshot/pbf_bytes",json!(710271)),
            ("/snapshot/actual_node_bbox",json!([0.,0.,1.,1.])),
            ("/inventory/relations/0/2",json!("r")),
            ("/inventory/relations/0/0",json!("public")),
        ]{let mut bad=manifest.clone();*bad.pointer_mut(ptr).unwrap()=value;assert!(from_provenance(generation,digest,&source,&bad).is_err(),"{ptr}");}
        let mut bad=source.clone();bad["import_method"]=json!(IMPORT_METHOD);assert!(from_provenance(generation,digest,&bad,&manifest).is_err());
        bad=source.clone();bad["source_id"]=json!("external");assert!(from_provenance(generation,digest,&bad,&manifest).is_err());
        let mut bad=manifest.clone();bad["settings"]["osmium_error_policy"]=json!("fail");bad["osmium"]["export_geometry_errors"]=json!(1);assert!(from_provenance(generation,digest,&source,&bad).is_err());
        let mut duplicate=manifest.clone();duplicate["inventory"]["relations"].as_array_mut().unwrap().push(json!(["map_region_57669330a85f14c8","planet_osm_point","r"]));assert!(from_provenance(generation,digest,&source,&duplicate).is_err());
        Ok(())
    }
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
