//! Opt-in bounded raw PostGIS parent blocks. Native envelope proof only: a
//! child intersecting an ambiguous feature uses native EWKB inner/outer proof or exact SQL.
//! No rounded lon/lat clipping, no simplified data, no partial parent entries.
use super::{sources,tile_cache::{ByteCache,CacheBudget,MIB},Shared,parent_vector_disk::{self,ParentDisk,BlockState},source_cache::SourceIdentity};
use map_tile_render_gpu::{tile::{Tile,ORIGIN},project::ParentCacheMode};
use geojson::{GeoJson,Feature};
use std::{collections::{HashMap,HashSet,VecDeque},sync::{Arc,Mutex,Weak,OnceLock,atomic::{AtomicU64,AtomicUsize,AtomicU8,Ordering}},time::{Duration,Instant}};
use tokio::sync::Mutex as AsyncMutex;
use super::parent_native_geos;
use base64::{engine::general_purpose::STANDARD,Engine};
use lru::LruCache;
use sha2::{Digest,Sha256};
use std::num::NonZeroUsize;
use map_tile_render_gpu::source_failure::{SourceFailure,SourceFailureKind};
const PADDING:f64=1200.;
const MAX_ENTRIES:usize=32;
const MAX_BYTES:usize=16*MIB;
const BLOCK_BYTES:usize=8*MIB;
const COOLDOWN:Duration=Duration::from_secs(10);
const DENSITY_COOLDOWN:Duration=Duration::from_secs(120);
const BACKGROUND_ONE:Duration=Duration::from_millis(1500);
// Bounded recent visible demand, not a bulk database warming job. A burst can
// finish all distinct eligible layers after rendering traffic subsides.
const BACKGROUND_PENDING:usize=32;
const BACKGROUND_ATTEMPTS:usize=64;
// Separate bounded lane for already-rejected immediate child volumes. It
// cannot consume the existing parent-refinement budget or extend the demand
// lifetime. One idle worker/permit, never a parallel foreground workload.
const BACKGROUND_EXACT_ATTEMPTS:usize=16;
const BACKGROUND_AGE:Duration=Duration::from_secs(45);
const BACKGROUND_IDLE_GRACE:Duration=Duration::from_millis(100);
const BACKGROUND_POLL:Duration=Duration::from_millis(25);
const MAX_COOLDOWNS:usize=256;
const PREFETCH_BUDGET:Duration=Duration::from_secs(8);
const PREFETCH_ONE:Duration=Duration::from_secs(2);
const COARSE_PROBE_BUDGET:Duration=Duration::from_secs(2);
// Ready-only coverage search: hash at most 64 candidates and load at most two
// existing blocks. Never expand a foreground SQL query or scan disk contents.
const REGION_KEYS:usize=64;
const REGION_READS:usize=2;
// One native covering shard, never a union of overlapping feature rows.
// A foreground request still attempts at most one new subdivision; subsequent
// visible/idle demand can advance deeper after an actual persisted rejection.
const MANAGED_SPLITS:usize=8;
// Detailed immutable regions only: at most this many indexed/rejection
// probes per idle slice. Existing per-demand SQL attempt/age limits still
// bound actual writes. No union of overlapping native rows is admitted.
const DESCENDANT_MIN_ZOOM:u8=14;
// 384px at a detailed parent contains the full 1200px halos of every
// z+2 descendant (300px projected at the parent); 256px serves z+3+.
// Only use these after a full child volume was proven dense.
const COMPACT_HALOS:[u16;2]=[384,256];
const DESCENDANT_INSPECTIONS:usize=BACKGROUND_ATTEMPTS*4;
const MANAGED_READY_KEYS:usize=32;
const DENSITY_MARKER:&[u8;5]=b"DENS1";

// Payload v2: native SRID tag, server GEOS version (3 bytes), count.
// Each row: native envelope, full renderer JSON offset/length, native EWKB
// offset/length, server-valid 2D linear flag and three reserved bytes.
const HEADER:usize=8;
const ROW:usize=52;
#[derive(Clone,Copy,Debug)]
pub(super) struct Settings{pub parent:u8,pub max:u8,pub ttl:Duration,bands:u32,background:bool,strict:bool,strict_anchor:u8,strict_min:u8,strict_managed_only:bool,regional_auto:Option<&'static str>}
impl Settings {
    fn parse(value:&str,max:u8,ttl:Duration)->anyhow::Result<Self>{
        let mut bands=0u32;let mut previous=None;
        for token in value.split(','){
            let z=token.parse::<u8>().map_err(|_|anyhow::anyhow!("MAP_POSTGIS_PARENT_ZOOM must be off or ascending comma-separated starts in 1..20"))?;
            anyhow::ensure!((1..=20).contains(&z)&&previous.is_none_or(|p|z>p),"parent band starts must be distinct and ascending in 1..20");
            bands|=1u32<<z;previous=Some(z);
        }
        let last=previous.ok_or_else(||anyhow::anyhow!("empty parent bands"))?;
        anyhow::ensure!(max>=last&&max<=22&&(1..=86400).contains(&ttl.as_secs()),"invalid PostGIS parent cache band or TTL (1..86400 seconds)");
        Ok(Self{parent:bands.trailing_zeros() as u8,max,ttl,bands,background:false,strict:false,strict_anchor:14,strict_min:15,strict_managed_only:false,regional_auto:None})
    }
    fn compatible_strict(self,anchor:u8,min:u8)->bool{(1..=20).contains(&anchor)&&self.is_start(anchor)&&min>anchor&&min<=self.max}
    fn regional_default(mut self,anchor:u8,min:u8,managed:bool,unlimited:bool)->Self{
        self.background=true;
        self.regional_auto=Some(if !managed{"no_managed_generation"}else if !unlimited{"finite_disk_legacy"}else if !self.compatible_strict(anchor,min){"anchor_incompatible"}else{"strict_managed"});
        if self.regional_auto==Some("strict_managed"){
            self.strict=true;self.strict_managed_only=true;self.strict_anchor=anchor;self.strict_min=min;
        }
        self
    }
    fn for_source(mut self,managed:bool)->Self{if self.strict_managed_only&&!managed{self.strict=false;}self}
    fn strict_for(self,z:u8)->bool{self.strict&&z>=self.strict_min}
    fn requested_start(self,z:u8)->Option<u8>{if self.strict_for(z){(z<=self.max).then_some(self.strict_anchor)}else{self.start(z)}}
    // Queue consumes the newest entry first. Offer coarse to fine and
    // never descend from a visible tile or cross the strict anchor.
    fn viewport(self,tile:Tile)->impl Iterator<Item=Tile>{
        let top=self.requested_start(tile.z);
        (self.parent..=top.unwrap_or(0)).filter(move |&z|self.is_start(z))
            .filter_map(move |z|ancestor(tile,z))
    }
    fn multiband(self)->bool{self.bands.count_ones()>1}
    fn is_start(self,z:u8)->bool{z<=self.max&&self.bands&(1u32<<z)!=0}
    fn start(self,z:u8)->Option<u8>{
        if z>self.max||z<self.parent{return None;}
        (self.parent..=z).rev().find(|z|self.is_start(*z))
    }
    fn end(self,z:u8)->Option<u8>{
        self.start(z)?;
        Some(((z+1)..=self.max).find(|z|self.is_start(*z)).map_or(self.max,|v|v-1))
    }
    /// The historical single band retains the shared 1200px halo. At low
    /// zoom that halo could cover most of Earth, so multi-band parent probes
    /// use a fixed smaller region and require exact bbox containment before
    /// any active source request. Dense split blocks have smaller halos too.
    fn padding(self,z:u8,split:bool)->u16{
        if !self.multiband(){return PADDING as u16;}
        if split{return self.padding(z,false).min(256);}
        match z{0..=3=>32,4..=7=>128,8..=13=>256,_=>PADDING as u16}
    }
    fn band_report(self)->Vec<serde_json::Value>{
        (self.parent..=self.max).filter(|z|self.is_start(*z)).map(|z|serde_json::json!({"min_zoom":z,"max_zoom":self.end(z),"padding_px":self.padding(z,false)})).collect()
    }
}
pub(super) fn settings()->anyhow::Result<Option<Settings>>{
    let p=match std::env::var("MAP_POSTGIS_PARENT_ZOOM"){Ok(v)=>v,Err(std::env::VarError::NotPresent)=>"off".into(),Err(e)=>return Err(e.into())};
    if p=="off"{anyhow::ensure!(std::env::var("MAP_POSTGIS_PARENT_INTERACTIVE_POLICY").as_deref()!=Ok("strict"),"strict parent mode cannot be disabled");return Ok(None);}
    let max=std::env::var("MAP_POSTGIS_PARENT_MAX_ZOOM").unwrap_or_else(|_|"22".into()).parse::<u8>()?;
    let ttl=std::env::var("MAP_POSTGIS_PARENT_TTL_SECS").unwrap_or_else(|_|"300".into()).parse::<u64>()?;
    let mut settings=Settings::parse(&p,max,Duration::from_secs(ttl))?;
    let policy=std::env::var("MAP_POSTGIS_PARENT_INTERACTIVE_POLICY").unwrap_or_else(|_|"eager".into());
    settings.background=match policy.as_str(){"background"|"regional-auto"=>true,"strict"=>{settings.strict=true;true},"eager"=>false,_=>anyhow::bail!("MAP_POSTGIS_PARENT_INTERACTIVE_POLICY must be background, eager, strict or regional-auto")};
    if settings.strict||policy=="regional-auto"{
        let anchor=std::env::var("MAP_POSTGIS_STRICT_PARENT_ZOOM").unwrap_or_else(|_|"14".into()).parse()?;
        let min=std::env::var("MAP_POSTGIS_STRICT_MIN_ZOOM").unwrap_or_else(|_|"15".into()).parse()?;
        if policy=="regional-auto"{
            // The regional launcher validates and sets this immutable
            // generation. A stale pointer is rejected at source read time;
            // it must not silently switch a managed source to child SQL.
            let managed=std::env::var("MAP_POSTGIS_FINAL_STATIC_GENERATION").is_ok_and(|g|g.len()==16&&g.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')));
            let unlimited=std::env::var("MAP_POSTGIS_PARENT_DISK_MAX_MIB").as_deref()==Ok("unlimited");
            settings=settings.regional_default(anchor,min,managed,unlimited);
        }else{
            anyhow::ensure!(settings.compatible_strict(anchor,min),"strict requires configured anchor band below minimum request zoom");
            settings.strict_anchor=anchor;settings.strict_min=min;
        }
    }
    Ok(Some(settings))
}
#[derive(Clone,Debug,Eq,PartialEq,Hash)]
struct Key{prefix:String,name:String,revision:u64,parent:Tile,padding:u16,simplification:Option<u64>}
impl Key{
    fn bbox(&self)->[f64;4]{self.parent.lonlat_bounds(f64::from(self.padding))}
}
#[derive(Default)]struct ManagedPath{query:Vec<Key>,ready:Vec<Key>}
fn contains(a:[f64;4],b:[f64;4])->bool{a[0]<=b[0]&&a[1]<=b[1]&&a[2]>=b[2]&&a[3]>=b[3]}
fn ancestor(tile:Tile,z:u8)->Option<Tile>{
    if tile.z<z{return None;}
    let shift=tile.z-z;let x=tile.x>>shift;let y=tile.y>>shift;
    if ((tile.x+u32::from(tile.span())-1)>>shift)!=x||((tile.y+u32::from(tile.span())-1)>>shift)!=y{return None;}
    Tile::new(z,x,y).ok()
}
/// Four disjoint XYZ cores. Prefer the quadrant that contains the latest
/// viewed child, then its siblings. Each raw block retains its own full
/// renderer halo; no overlap is counted as a complete sibling.
fn descendant_tiles(parent:Tile,target:Tile,max:u8)->Vec<Tile>{
    if parent.z>=max{return Vec::new();}
    let z=parent.z+1;
    let mut children=(0..4).filter_map(|i|Tile::new(z,parent.x*2+i%2,parent.y*2+i/2).ok()).collect::<Vec<_>>();
    let preferred=ancestor(target,z);
    children.sort_by_key(|child|Some(*child)!=preferred);
    children
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum RegionOrigin{Neighbor,Ancestor}
/// Existing complete block candidates only. The previous band's base or
/// deterministic split may already contain the higher-zoom child. Same-band
/// neighbors use the exact same halo; simplified blocks never cross bands.
fn region_tiles(c:Settings,tile:Tile,primary:&Key,split:Option<&Key>,bbox:[f64;4])->Vec<(Tile,u16,bool,RegionOrigin)>{
    let mut out=Vec::new();
    let mut seen=HashSet::new();
    seen.insert((primary.parent,primary.padding));
    if let Some(split)=split{seen.insert((split.parent,split.padding));}
    let mut add=|parent:Tile,pad:u16,split:bool,origin:RegionOrigin|{
        if out.len()<REGION_KEYS&&seen.insert((parent,pad))&&contains(parent.lonlat_bounds(f64::from(pad)),bbox){
            out.push((parent,pad,split,origin));
        }
    };
    let neighbors=|parent:Tile|{
        [(1,0),(-1,0),(0,1),(0,-1),(1,1),(1,-1),(-1,1),(-1,-1)].into_iter().filter_map(move |(dx,dy)|{
            let x=i64::from(parent.x)+dx;let y=i64::from(parent.y)+dy;
            Tile::new(parent.z,u32::try_from(x).ok()?,u32::try_from(y).ok()?).ok()
        })
    };
    // A complete reduced raw volume on this same band is useful to finer
    // tiles only if its independently stored halo actually contains them.
    // Probe these before speculative older/neighbor variants.
    if primary.simplification.is_none()&&primary.name.ends_with(".managed.bin")&&primary.parent.z>=DESCENDANT_MIN_ZOOM{
        for pad in COMPACT_HALOS{add(primary.parent,pad,true,RegionOrigin::Ancestor);}
    }
    // A prior z+1 density subdivision in the current band can cover
    // a later descendant too, even though its normal split key is z+2.
    if c.multiband()&&tile.z>primary.parent.z+1{
        if let Some(parent)=ancestor(tile,primary.parent.z+1){add(parent,c.padding(parent.z,true),true,RegionOrigin::Ancestor);}
    }
    if primary.simplification.is_none()&&c.multiband(){
        // Search deterministic ancestors from nearest band first. Earlier
        // raw blocks can answer finer requests only if exact coverage holds.
        let mut nearest=None;
        for start in (c.parent..primary.parent.z).rev().filter(|z|c.is_start(*z)){
            if let Some(parent)=ancestor(tile,start){
                let pad=c.padding(start,false);add(parent,pad,false,RegionOrigin::Ancestor);
                if nearest.is_none(){nearest=Some((parent,pad));}
            }
            if let Some(end)=c.end(start){
                for split_z in ((start+1)..=(start+2).min(end)).rev(){
                    if let Some(parent)=ancestor(tile,split_z){add(parent,c.padding(split_z,true),true,RegionOrigin::Ancestor);}
                }
            }
        }
        // Old configurations and density splits can persist a complete raw
        // block at ANY previous depth, including a wider halo. Check normal
        // ancestor identities before wider variants (no directory scan).
        // A previous block can answer only after exact BBOX/native proof.
        if primary.name.ends_with(".managed.bin"){
            for z in (c.parent..primary.parent.z).rev(){
                if let Some(parent)=ancestor(tile,z){
                    add(parent,c.padding(z,false),false,RegionOrigin::Ancestor);
                    add(parent,c.padding(z,true),true,RegionOrigin::Ancestor);
                    if z>=DESCENDANT_MIN_ZOOM{for pad in COMPACT_HALOS{add(parent,pad,true,RegionOrigin::Ancestor);}}
                }
            }
        }
        // Only the nearest previous band's neighboring halos, not a world
        // grid or a search of every file on disk.
        if let Some((parent,pad))=nearest{for p in neighbors(parent){add(p,pad,false,RegionOrigin::Ancestor);}}
        if primary.name.ends_with(".managed.bin"){
            for z in (c.parent..primary.parent.z).rev(){
                if let Some(parent)=ancestor(tile,z){
                    for pad in [512,1024,1200]{add(parent,pad,true,RegionOrigin::Ancestor);}
                }
            }
        }
    }
    for p in neighbors(primary.parent){add(p,primary.padding,false,RegionOrigin::Neighbor);}
    if let Some(split)=split{for p in neighbors(split.parent){add(p,split.padding,true,RegionOrigin::Neighbor);}}
    out
}
pub(super) fn native_bbox(bounds:[f64;4],srid:u8)->Option<([f64;4],f64)>{
    if srid==1{return Some((bounds,1e-9));}
    // Same analytic spherical Mercator as PROJ, but require a conservative
    // 1 mm clearance at every boundary before trusting the local test.
    if srid!=2||bounds[1]<= -89.||bounds[3]>=89.{return None;}
    let y=|lat:f64|ORIGIN*(std::f64::consts::FRAC_PI_4+lat.to_radians()/2.).tan().ln()/std::f64::consts::PI;
    Some(([ORIGIN*bounds[0]/180.,y(bounds[1]),ORIGIN*bounds[2]/180.,y(bounds[3])],0.001))
}
fn feature_bytes(f:&Feature)->Vec<u8>{serde_json::to_vec(f).expect("parsed finite GeoJSON serializes")}
pub(super) fn canonicalize(j:&mut GeoJson){if let GeoJson::FeatureCollection(c)=j{c.features.sort_by_cached_key(feature_bytes);}}
fn build(mut data:sources::PostgisTileData,at:u64)->Option<Vec<u8>>{
    let srid=match data.native_srid{4326=>1,3857=>2,_=>return None};
    let geos=data.native_geos.as_deref().and_then(parent_native_geos::version).unwrap_or([0;3]);
    let GeoJson::FeatureCollection(c)=&mut data.geojson else{return None};if c.features.len()>8000{return None;}
    let mut rows=Vec::with_capacity(c.features.len());
    for mut feature in c.features.drain(..){
        let meta=feature.foreign_members.take()?;
        let bounds:[f64;4]=serde_json::from_value(meta.get("_native_bounds")?.clone()).ok()?;
        if !bounds.iter().all(|v|v.is_finite())||bounds[0]>bounds[2]||bounds[1]>bounds[3]||feature.geometry.is_none(){return None;}
        let valid=meta.get("_native_valid")?.as_bool()?;
        let ewkb=match meta.get("_native_ewkb")?{serde_json::Value::Null=>Vec::new(),serde_json::Value::String(raw)=>STANDARD.decode(raw).ok()?,_=>return None};
        rows.push((bounds,feature_bytes(&feature),ewkb,valid));
    }
    rows.sort_unstable_by(|a,b|a.0[0].total_cmp(&b.0[0]));
    let mut block=Vec::new();block.extend(at.to_le_bytes());block.push(srid);block.extend(geos);block.extend((rows.len() as u32).to_le_bytes());
    let mut offset=HEADER+ROW*rows.len();
    for (bbox,feature,ewkb,valid) in &rows{for v in bbox{block.extend(v.to_le_bytes());}
        block.extend((offset as u32).to_le_bytes());block.extend((feature.len() as u32).to_le_bytes());offset=offset.checked_add(feature.len())?;
        block.extend((offset as u32).to_le_bytes());block.extend((ewkb.len() as u32).to_le_bytes());offset=offset.checked_add(ewkb.len())?;
        block.extend([u8::from(*valid),0,0,0]);if offset>BLOCK_BYTES{return None;}
    }
    block.reserve_exact(offset+8-block.len());for(_,feature,ewkb,_)in rows{block.extend(feature);block.extend(ewkb);}Some(block)
}
fn feature_visible(f:&Feature,selection:Option<&sources::ZoomSelection>)->bool{
    let Some(s)=selection else{return true;};
    let property=f.properties.as_ref().and_then(|props|{
        if let Some(v)=props.get(&s.field){return Some(v);}
        let mut keys=s.field.split('.');let mut v=props.get(keys.next()?)?;
        for (depth,k) in keys.enumerate(){if depth>=3||k.is_empty(){return None;}v=v.as_object()?.get(k)?;}Some(v)
    });
    let exception=property.and_then(|v|v.as_str()).is_some_and(|v|s.exceptions.iter().any(|e|e==v));
    s.default!=exception
}
fn read_rows_detailed<'a>(block:&'a [u8],bbox:[f64;4],complete:bool,selection:Option<&sources::ZoomSelection>,pre_reserved:bool)->Result<(Vec<(&'a [u8],Feature)>,usize),&'static str>{
    let tag=*block.first().ok_or("native_block_invalid")?;
    let (b,e)=native_bbox(bbox,tag).ok_or("native_bbox_unsupported")?;
    let srid=if tag==1{4326}else{3857};let server:[u8;3]=block.get(1..4).and_then(|x|x.try_into().ok()).ok_or("native_block_invalid")?;
    let count=u32::from_le_bytes(block.get(4..8).and_then(|x|x.try_into().ok()).ok_or("native_block_invalid")?) as usize;if count>8000{return Err("native_block_invalid");}
    let row_at=|i:usize|block.get(HEADER+i*ROW..HEADER+(i+1)*ROW);
    let coord=|row:&[u8],i:usize|f64::from_le_bytes(row[i*8..i*8+8].try_into().unwrap());
    let word=|row:&[u8],at:usize|u32::from_le_bytes(row[at..at+4].try_into().unwrap()) as usize;
    let slice=|start:usize,len:usize|block.get(start..start.checked_add(len)?);
    let end=if complete{count}else{let(mut lo,mut hi)=(0,count);while lo<hi{let mid=(lo+hi)/2;if coord(row_at(mid).ok_or("native_block_invalid")?,0)<=b[2]+e{lo=mid+1;}else{hi=mid;}}lo};
    let mut encoded=Vec::new();let mut proof=None;let mut proven=0;
    for i in 0..end{let row=row_at(i).ok_or("native_block_invalid")?;let a=[coord(row,0),coord(row,1),coord(row,2),coord(row,3)];
        if !complete&&(a[2]<b[0]-e||a[3]<b[1]-e||a[1]>b[3]+e){continue;}
        let bytes=slice(word(row,32),word(row,36)).ok_or("native_block_invalid")?;
        let feature=if selection.is_some(){let f:Feature=serde_json::from_slice(bytes).map_err(|_|"native_feature_decode")?;if !feature_visible(&f,selection){continue;}Some(f)}else{None};
        if !complete{
            // Preserve the server-valid ordinary native geometry contract.
            if row[48]!=1{return Err("native_invalid_or_unsupported");}
            if !(a[0]>b[0]+e&&a[1]>b[1]+e&&a[2]<b[2]-e&&a[3]<b[3]-e){
                let ewkb=slice(word(row,40),word(row,44)).ok_or("native_block_invalid")?;
                if ewkb.is_empty(){return Err("native_ewkb_missing_boundary");}
                if proof.is_none(){proof=Some(parent_native_geos::Proof::new_for_block(server,srid,b,e,block.len(),count,pre_reserved).ok_or("native_geos_unavailable_or_incompatible")?);}
                let intersects=proof.as_mut().ok_or("native_geos_unavailable_or_incompatible")?.classify_detailed(ewkb,a)?;proven+=1;if !intersects{continue;}
            }
        }
        let f=match feature{Some(f)=>f,None=>serde_json::from_slice(bytes).map_err(|_|"native_feature_decode")?};
        encoded.push((bytes,f));
    }
    Ok((encoded,proven))
}
fn log_membership_error(reason:&'static str,block_bytes:usize){
    // Exception only, no source coordinates, SQL, property values or paths.
    tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),reason,block_bytes,"parent_membership_rejected");
}
fn read_rows<'a>(block:&'a [u8],bbox:[f64;4],complete:bool,selection:Option<&sources::ZoomSelection>)->Option<(Vec<(&'a [u8],Feature)>,usize)>{
    match read_rows_detailed(block,bbox,complete,selection,false){Ok(v)=>Some(v),Err(reason)=>{log_membership_error(reason,block.len());None}}
}
fn read_result(block:&[u8],bbox:[f64;4],complete:bool,selection:Option<&sources::ZoomSelection>)->Result<(GeoJson,usize),&'static str>{
    let (mut encoded,proven)=read_rows_detailed(block,bbox,complete,selection,false)?;
    encoded.sort_unstable_by(|a,b|a.0.cmp(b.0));
    Ok((GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:encoded.into_iter().map(|(_,f)|f).collect(),foreign_members:None}),proven))
}
fn read(block:&[u8],bbox:[f64;4],complete:bool,selection:Option<&sources::ZoomSelection>)->Option<(GeoJson,usize)>{
    match read_result(block,bbox,complete,selection){Ok(v)=>Some(v),Err(reason)=>{log_membership_error(reason,block.len());None}}
}
const PAGED_MAGIC:&[u8;6]=b"PGV001";
const PAGED_MAX_PAGES:usize=32;
const PAGED_MAX_BYTES:usize=64*MIB;
// Existing normal scene/JSON path thresholds; larger exact selections use
// the shared native large-render admission and never become a scene-cache entry.
const PAGED_NORMAL_ROWS:usize=20_000;
const PAGED_NORMAL_BYTES:usize=32*MIB;
#[derive(Clone,Debug,serde::Serialize,serde::Deserialize)]
struct PagedEntry { bounds:[f64;4], rows:u32, bytes:u32, digest:[u8;32] }
#[derive(Clone,Debug,serde::Serialize,serde::Deserialize)]
struct PagedManifest { tag:u8, pages:Vec<PagedEntry> }
fn paged_manifest_key(base:&Key)->Option<Key>{
    let mut key=base.clone();key.name=parent_vector_disk::page_manifest_name(&base.prefix,&base.name)?;Some(key)
}
fn page_entry(raw:&[u8])->Option<(u8,PagedEntry)>{
    let b=raw.get(8..)?;let tag=*b.first()?;if !matches!(tag,1|2){return None;}
    let n=u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    if n==0||n>8000||raw.len()>BLOCK_BYTES+8{return None;}
    let mut bounds=[f64::INFINITY,f64::INFINITY,f64::NEG_INFINITY,f64::NEG_INFINITY];
    for i in 0..n{let row=b.get(HEADER+i*ROW..HEADER+(i+1)*ROW)?;
        let coord=|k:usize|f64::from_le_bytes(row[k*8..k*8+8].try_into().unwrap());
        let a=[coord(0),coord(1),coord(2),coord(3)];
        if !a.iter().all(|v|v.is_finite())||a[0]>a[2]||a[1]>a[3]{return None;}
        bounds=[bounds[0].min(a[0]),bounds[1].min(a[1]),bounds[2].max(a[2]),bounds[3].max(a[3])];
    }
    let digest: [u8;32]=Sha256::digest(raw).into();
    Some((tag,PagedEntry{bounds,rows:n as u32,bytes:raw.len().try_into().ok()?,digest}))
}
fn parse_paged_manifest(raw:&[u8])->Option<PagedManifest>{
    if raw.get(8..14)!=Some(PAGED_MAGIC.as_slice())||raw.len()>32*1024{return None;}
    let m: PagedManifest=serde_json::from_slice(raw.get(14..)?).ok()?;
    if !matches!(m.tag,1|2)||m.pages.len()>PAGED_MAX_PAGES{return None;}
    let mut rows=0usize;let mut bytes=0usize;
    for p in &m.pages{
        if p.rows==0||p.rows>8000||p.bytes as usize>BLOCK_BYTES+8||p.bytes<16||!p.bounds.iter().all(|v|v.is_finite())||p.bounds[0]>p.bounds[2]||p.bounds[1]>p.bounds[3]{return None;}
        rows=rows.checked_add(p.rows as usize)?;bytes=bytes.checked_add(p.bytes as usize)?;
    }
    if rows>100_000||bytes>PAGED_MAX_BYTES{return None;}Some(m)
}
#[cfg(feature="packed-parent-cache")]
fn packed_page_worthwhile(page:&PagedEntry,b:[f64;4],e:f64,tile_zoom:u8)->bool{
    if tile_zoom<20{return false;}
    if page.bytes<256*1024{return false;}
    let a=page.bounds;
    let overlap=|lo:f64,hi:f64,qlo:f64,qhi:f64|{
        let span=hi-lo;if span<=e{return 1.;}
        ((hi.min(qhi+e)-lo.max(qlo-e)).max(0.)/span).clamp(0.,1.)
    };
    overlap(a[0],a[2],b[0],b[2])*overlap(a[1],a[3],b[1],b[3])<=0.35
}
fn verify_paged_entry(raw:&[u8],expected:&PagedEntry,tag:u8,at:u64)->bool{
    if parent_vector_disk::source_timestamp(raw)!=Some(at)||raw.len()!=expected.bytes as usize{return false;}
    page_entry(raw).is_some_and(|(actual,p)|actual==tag&&p.rows==expected.rows&&p.bounds==expected.bounds&&p.digest==expected.digest)
}
#[derive(Clone)]struct CoverageRow{id:String,key:Option<Key>,status:&'static str,reason:Option<&'static str>,source_ms:Option<u64>}
#[derive(Clone)]struct Coverage{tile:Tile,rows:Vec<CoverageRow>,at:Instant}
#[derive(Clone,Copy)]struct Rejected{until:Instant,reason:&'static str}
struct Cooldowns{entries:LruCache<Key,Rejected>}
impl Cooldowns{
    fn new()->Self{Self{entries:LruCache::new(NonZeroUsize::new(MAX_COOLDOWNS).unwrap())}}
    fn get(&self,k:&Key)->Option<&'static str>{let r=self.entries.peek(k)?;(Instant::now()<r.until).then_some(r.reason)}
    fn reject(&mut self,k:&Key,reason:&'static str){self.entries.put(k.clone(),Rejected{until:Instant::now()+if matches!(reason,"feature_budget"|"unsupported_or_block_budget"){DENSITY_COOLDOWN}else{COOLDOWN},reason});}
    fn accept(&mut self,k:&Key){self.entries.pop(k);}
    fn clear(&mut self,prefix:&str){let keys=self.entries.iter().filter(|(k,_)|k.prefix==prefix).map(|(k,_)|k.clone()).collect::<Vec<_>>();for key in keys{self.entries.pop(&key);}}
}
fn failure_reason(error:&anyhow::Error)->&'static str{match error.downcast_ref::<SourceFailure>().map(|e|e.0){Some(SourceFailureKind::FeatureBudget)=>"feature_budget",Some(SourceFailureKind::ConnectionUnavailable)=>"connection_unavailable",Some(SourceFailureKind::QueryTimeout)=>"query_timeout",Some(SourceFailureKind::MissingRelation)=>"missing_relation",Some(SourceFailureKind::InvalidFilter)=>"invalid_filter",_=>"unsupported_or_source_error"}}
pub(super) struct ExactTicket{prefix:String,revision:u64,parent_revision:u64,name:String,managed:String,pub(super) ttl:Duration}
struct BackgroundDemand{
    ancestor_only:bool,
    app:Weak<super::App>,band:Tile,tile:Tile,requested:Instant,attempts:usize,visited:HashSet<Key>,exact_attempts:usize,exact_visited:HashSet<String>,
}
impl BackgroundDemand{
    fn same(&self,other:&Self)->bool{self.band==other.band&&self.app.ptr_eq(&other.app)}
    fn expired(&self)->bool{self.requested.elapsed()>=BACKGROUND_AGE||self.app.strong_count()==0||(self.attempts>=BACKGROUND_ATTEMPTS&&self.exact_attempts>=BACKGROUND_EXACT_ATTEMPTS)}
}
#[derive(Default)]struct BackgroundQueue{pending:VecDeque<BackgroundDemand>,running:bool,generation:u64}
impl BackgroundQueue{
    /// A later visible request updates its existing region rather than
    /// issuing an additional SQL task. Newest demand wins a bounded queue.
    fn offer(&mut self,mut demand:BackgroundDemand)->(bool,bool){
        self.pending.retain(|d|!d.expired());
        let mut merged=false;
        if let Some(i)=self.pending.iter().position(|d|d.same(&demand)){
            let old=self.pending.remove(i).unwrap();
            // A speculative ancestor must not erase a real child refinement.
            if demand.ancestor_only&&!old.ancestor_only{demand.tile=old.tile;demand.ancestor_only=false;}
            demand.attempts=old.attempts;demand.visited=old.visited;demand.exact_attempts=old.exact_attempts;demand.exact_visited=old.exact_visited;merged=true;
        }
        let dropped=self.pending.len()>=BACKGROUND_PENDING;
        if dropped{self.pending.pop_front();}
        self.pending.push_back(demand);(merged,dropped)
    }
    fn resume(&mut self,mut demand:BackgroundDemand){
        if demand.expired(){return;}
        if let Some(i)=self.pending.iter().position(|d|d.same(&demand)){
            let mut latest=self.pending.remove(i).unwrap();
            if latest.ancestor_only&&!demand.ancestor_only{latest.tile=demand.tile;latest.ancestor_only=false;}
            latest.attempts=latest.attempts.max(demand.attempts);latest.visited.extend(demand.visited.drain());latest.exact_attempts=latest.exact_attempts.max(demand.exact_attempts);let remaining=(BACKGROUND_EXACT_ATTEMPTS*4).saturating_sub(latest.exact_visited.len());latest.exact_visited.extend(demand.exact_visited.drain().take(remaining));
            if !latest.expired(){self.pending.push_back(latest);}
        }else if self.pending.len()<BACKGROUND_PENDING{self.pending.push_front(demand);}
    }
}
struct BackgroundWorkerGuard(u64);
impl Drop for BackgroundWorkerGuard{
    fn drop(&mut self){let mut queue=background_queue().lock().unwrap_or_else(|e|e.into_inner());if queue.generation==self.0{queue.running=false;}}
}
fn background_queue()->&'static Mutex<BackgroundQueue>{static QUEUE:OnceLock<Mutex<BackgroundQueue>>=OnceLock::new();QUEUE.get_or_init(||Mutex::new(BackgroundQueue::default()))}
#[derive(PartialEq,Eq)]enum BackgroundStep{Attempted,Retry,Done}

const STRICT_COMPACT_HALOS:[u16;7]=[128,256,384,512,768,1024,1200];
const STRICT_WORKERS:usize=2;
const STRICT_LIMIT:u64=64;
const STRICT_TIMEOUT:Duration=Duration::from_secs(12);
static STRICT_PENDING:AtomicU64=AtomicU64::new(0);
fn strict_workers()->&'static Arc<tokio::sync::Semaphore>{static S:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();S.get_or_init(||Arc::new(tokio::sync::Semaphore::new(STRICT_WORKERS)))}
struct StrictPending;
impl StrictPending{fn enter()->Option<Self>{STRICT_PENDING.fetch_update(Ordering::AcqRel,Ordering::Relaxed,|n|(n<STRICT_LIMIT).then_some(n+1)).ok()?;Some(Self)}}
impl Drop for StrictPending{fn drop(&mut self){STRICT_PENDING.fetch_sub(1,Ordering::Release);}}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum StrictParentError{Ineligible,Uncovered,Dense,Ambiguous,Busy,Timeout,Unavailable,Cancelled}
impl StrictParentError{
    pub(super) fn code(self)->&'static str{match self{Self::Ineligible=>"strict_parent_ineligible",Self::Uncovered=>"strict_parent_uncovered",Self::Dense=>"strict_parent_density",Self::Ambiguous=>"strict_parent_membership",Self::Busy=>"strict_parent_queue",Self::Timeout=>"strict_parent_timeout",Self::Unavailable=>"strict_parent_unavailable",Self::Cancelled=>"strict_parent_cancelled"}}
    pub(super) fn retryable(self)->bool{matches!(self,Self::Busy|Self::Timeout|Self::Unavailable|Self::Cancelled)}
    pub(super) fn message(self)->&'static str{match self{Self::Ineligible=>"Strict parent mode requires an immutable managed source and supported layer; no child SQL executed",Self::Uncovered=>"Configured parent or bounded internal shards cannot cover this query; no child SQL executed",Self::Dense=>"Parent and bounded internal shards exceed geometry capacity; simplify source or increase anchor zoom; no child SQL executed",Self::Ambiguous=>"Exact native membership cannot be proven from parent geometry; no child SQL executed",Self::Busy=>"Parent preparation queue is full; retry",Self::Timeout=>"Parent preparation deadline exceeded; retry",Self::Unavailable=>"Parent preparation failed or persistent cache unavailable; retry",Self::Cancelled=>"Parent preparation cancelled"}}
}
type StrictResult=Result<Arc<Vec<u8>>,StrictParentError>;
pub(super) type StrictSelection=(GeoJson,Instant,Arc<Vec<u8>>,Option<Arc<sources::LargeTileBudget>>);
fn budget_failure(e:sources::LargeParentBudgetError)->StrictParentError{match e{sources::LargeParentBudgetError::Dense=>StrictParentError::Dense,sources::LargeParentBudgetError::Busy=>StrictParentError::Busy}}
fn membership_failure(reason:&'static str,bytes:usize)->StrictParentError{
    log_membership_error(reason,bytes);
    match reason{"native_proof_work_budget"=>StrictParentError::Dense,"native_proof_memory_busy"=>StrictParentError::Busy,"native_block_invalid"|"native_feature_decode"=>StrictParentError::Unavailable,_=>StrictParentError::Ambiguous}
}
struct StrictFlight{result:tokio::sync::watch::Sender<Option<StrictResult>>}
impl StrictFlight{fn new()->Self{let(result,_)=tokio::sync::watch::channel(None);Self{result}}}
fn strict_trace()->bool{std::env::var("MAP_POSTGIS_PARENT_TRACE").as_deref()==Ok("1")}
pub(super) struct ParentCache{
    packed_mode:AtomicU8,
    config:Option<Settings>,disk:Option<Arc<ParentDisk>>,exact_disk:Option<Arc<ParentDisk>>,blocks:Mutex<ByteCache<Key>>,inflight:Mutex<HashMap<Key,Weak<AsyncMutex<()>>>>,
    strict_flights:Mutex<HashMap<Key,Weak<StrictFlight>>>,strict_builds:AtomicU64,strict_joined:AtomicU64,strict_served:AtomicU64,strict_failed:AtomicU64,
    coverage:Mutex<Option<Coverage>>,coverage_owner:AtomicUsize,background_target:Mutex<Option<(usize,Tile)>>,cooldown:Mutex<Cooldowns>,cursor:Mutex<LruCache<Tile,usize>>,
    exact_hits:AtomicU64,exact_misses:AtomicU64,exact_writes:AtomicU64,exact_skips:AtomicU64,
    hits:AtomicU64,ram_hits:AtomicU64,loads:AtomicU64,complete:AtomicU64,fallback:AtomicU64,prefetch:AtomicU64,cooldown_skips:AtomicU64,geometry_proofs:AtomicU64,adaptive_loads:AtomicU64,adaptive_hits:AtomicU64,uncovered_fallbacks:AtomicU64,probe_timeouts:AtomicU64,background_started:AtomicU64,background_completed:AtomicU64,background_finished:AtomicU64,background_skipped:AtomicU64,foreground_exact_fallbacks:AtomicU64,
    region_candidates:AtomicU64,region_hits:AtomicU64,ancestor_hits:AtomicU64,
    background_enqueued:AtomicU64,background_coalesced:AtomicU64,background_evicted:AtomicU64,background_preempted:AtomicU64,background_drained:AtomicU64,
    density_ledger_hits:AtomicU64,density_ledger_writes:AtomicU64,managed_shard_candidates:AtomicU64,
    background_exact_started:AtomicU64,background_exact_completed:AtomicU64,background_exact_finished:AtomicU64,
}
impl ParentCache{
    pub(super) fn configured(budget:Arc<CacheBudget>,public:bool)->anyhow::Result<Self>{
        let config=if public{None}else{settings()?};
        let disk=if let Some(c)=config{
            let epoch=std::env::var("MAP_POSTGIS_QUERY_CACHE_EPOCH").unwrap_or_default();
            anyhow::ensure!(!epoch.is_empty(),"persistent parent blocks require MAP_POSTGIS_QUERY_CACHE_EPOCH (source revision)");
            ParentDisk::configured(c.ttl,c.strict)?
        }else{None};
        if config.is_some_and(|c|c.strict){anyhow::ensure!(disk.as_ref().is_some_and(|d|d.managed_unlimited()),"strict parent policy requires managed unlimited disk");}
        if !public&&std::env::var("MAP_POSTGIS_PARENT_PACKED").as_deref()==Ok("1"){anyhow::ensure!(cfg!(feature="packed-parent-cache")&&config.is_some_and(|c|c.strict)&&disk.as_ref().is_some_and(|d|d.packed_enabled()),"experimental packed pages require feature, strict policy and managed unlimited disk");}
        let exact_disk=if !public{ParentDisk::configured_exact()?}else{None};Ok(Self::new(budget,config,disk,exact_disk))
    }
    pub(super) fn disabled(budget:Arc<CacheBudget>)->Self{Self::new(budget,None,None,None)}
    fn new(budget:Arc<CacheBudget>,config:Option<Settings>,disk:Option<Arc<ParentDisk>>,exact_disk:Option<Arc<ParentDisk>>)->Self{
        Self{packed_mode:AtomicU8::new(0),config,disk,exact_disk,blocks:Mutex::new(ByteCache::with_ttl(MAX_ENTRIES,MAX_BYTES.max((budget.limit()/8).min(128*MIB)),budget,config.map_or(Duration::ZERO,|c|c.ttl))),inflight:Mutex::new(HashMap::new()),strict_flights:Mutex::new(HashMap::new()),strict_builds:0.into(),strict_joined:0.into(),strict_served:0.into(),strict_failed:0.into(),coverage:Mutex::new(None),coverage_owner:AtomicUsize::new(0),background_target:Mutex::new(None),cooldown:Mutex::new(Cooldowns::new()),cursor:Mutex::new(LruCache::new(NonZeroUsize::new(MAX_ENTRIES).unwrap())),exact_hits:0.into(),exact_misses:0.into(),exact_writes:0.into(),exact_skips:0.into(),hits:AtomicU64::new(0),ram_hits:AtomicU64::new(0),loads:AtomicU64::new(0),complete:AtomicU64::new(0),fallback:AtomicU64::new(0),prefetch:AtomicU64::new(0),cooldown_skips:AtomicU64::new(0),geometry_proofs:AtomicU64::new(0),adaptive_loads:AtomicU64::new(0),adaptive_hits:AtomicU64::new(0),uncovered_fallbacks:AtomicU64::new(0),probe_timeouts:AtomicU64::new(0),background_started:0.into(),background_completed:0.into(),background_finished:0.into(),background_skipped:0.into(),foreground_exact_fallbacks:0.into(),region_candidates:0.into(),region_hits:0.into(),ancestor_hits:0.into(),background_enqueued:0.into(),background_coalesced:0.into(),background_evicted:0.into(),background_preempted:0.into(),background_drained:0.into(),density_ledger_hits:0.into(),density_ledger_writes:0.into(),managed_shard_candidates:0.into(),background_exact_started:0.into(),background_exact_completed:0.into(),background_exact_finished:0.into()}
    }
    pub(super) fn fork(&self,budget:Arc<CacheBudget>)->Self{Self::new(budget,self.config,self.disk.clone(),self.exact_disk.clone())}
    pub(super) fn set_packed_mode(&self,mode:ParentCacheMode){self.packed_mode.store(mode as u8,Ordering::Release);}
    fn packed_mode(&self)->ParentCacheMode{match self.packed_mode.load(Ordering::Acquire){1=>ParentCacheMode::Standard,2=>ParentCacheMode::Compact,_=>ParentCacheMode::Inherit}}
    pub(super) fn packed_capable(&self)->bool{cfg!(feature="packed-parent-cache")&&self.config.is_some_and(|c|c.strict)&&self.disk.as_ref().is_some_and(|d|d.packed_enabled())}
    fn packed_active(&self)->bool{self.packed_capable()&&self.packed_mode()!=ParentCacheMode::Standard}
    pub(super) fn packed_status(&self,managed:bool)->serde_json::Value{
        let capable=self.packed_capable()&&managed;
        serde_json::json!({"requested":self.packed_mode(),"effective":if capable&&self.packed_active(){ParentCacheMode::Compact}else{ParentCacheMode::Standard},"available":capable,"compiled":cfg!(feature="packed-parent-cache"),"managed":managed,"min_zoom":20})
    }
    pub(super) fn enabled(&self)->bool{self.config.is_some()}
    pub(super) fn ttl(&self)->Duration{self.config.map_or(Duration::ZERO,|c|c.ttl)}
    pub(super) fn final_policy(&self)->Option<serde_json::Value>{self.config.map(|c|if c.strict{serde_json::json!([c.parent,c.max,c.bands,c.ttl.as_secs(),c.background,c.strict_anchor,c.strict_min,c.strict_managed_only])}else{serde_json::json!([c.parent,c.max,c.bands,c.ttl.as_secs(),c.background])})}
    pub(super) fn strict_for_source(&self,z:u8,managed:bool)->bool{self.config.is_some_and(|c|c.for_source(managed).strict_for(z))}
    pub(super) fn final_source_revision(&self,app:&Shared,identity:SourceIdentity)->Option<u64>{
        let prefix=parent_vector_disk::source_prefix(app.project_slug.as_deref(),&identity.source);
        self.disk.as_ref().or(self.exact_disk.as_ref())?.revision(&prefix)
    }
    fn exact_parent_revision(&self,prefix:&str)->u64{self.disk.as_ref().and_then(|d|d.revision(prefix)).unwrap_or(u64::MAX)}
    pub(super) fn final_exact_revision(&self,app:&Shared,identity:SourceIdentity)->Option<u64>{
        let prefix=parent_vector_disk::source_prefix(app.project_slug.as_deref(),&identity.source);self.exact_disk.as_ref()?.revision(&prefix)
    }
    pub(super) fn exact_ttl(&self)->Duration{self.exact_disk.as_ref().map_or(Duration::ZERO,|d|d.ttl())}
    pub(super) fn exact_enabled(&self)->bool{
        self.exact_disk.is_some()
    }
    pub(super) fn exact_stats(&self)->serde_json::Value{
        serde_json::json!({"enabled":self.exact_enabled(),"max_entry_bytes":32*1024*1024,"disk":self.exact_disk.as_ref().map(|d|d.stats()),"hits":self.exact_hits.load(Ordering::Relaxed),"misses":self.exact_misses.load(Ordering::Relaxed),"writes":self.exact_writes.load(Ordering::Relaxed),"skipped":self.exact_skips.load(Ordering::Relaxed)})
    }
    pub(super) fn exact_ticket(&self,app:&Shared,idx:usize,identity:SourceIdentity,key:&[u8])->Option<ExactTicket>{
        if !self.exact_enabled(){return None;}
        let managed=super::source_cache::managed_regional_generation(&app.layers[idx])?;
        let prefix=parent_vector_disk::source_prefix(app.project_slug.as_deref(),&identity.source);
        let disk=self.exact_disk.as_ref()?;let revision=disk.revision(&prefix)?;
        let parent_revision=self.exact_parent_revision(&prefix);
        let mut fenced=parent_revision.to_le_bytes().to_vec();fenced.extend_from_slice(key);
        let name=parent_vector_disk::exact_name(&prefix,revision,&managed,&fenced);
        Some(ExactTicket{prefix,revision,parent_revision,name,managed,ttl:disk.ttl()})
    }
    /// Disk first after an ordinary RAM miss; checksum, age, pointer and
    /// revision must all still match. No stale fallback if online SQL fails.
    pub(super) async fn exact_lookup(&self,app:&Shared,idx:usize,ticket:&ExactTicket)->Option<(Arc<Vec<u8>>,Instant,GeoJson)>{
        let result=async{
            let disk=self.exact_disk.as_ref()?;
            if self.exact_parent_revision(&ticket.prefix)!=ticket.parent_revision||super::source_cache::managed_regional_generation(&app.layers[idx]).as_deref()!=Some(ticket.managed.as_str()){return None;}
            let raw=disk.lookup_exact(ticket.prefix.clone(),ticket.revision,ticket.name.clone()).await?;
            let at=parent_vector_disk::source_age(&raw,ticket.ttl)?;
            let ms=parent_vector_disk::source_timestamp(&raw)?;
            let payload=raw.get(8..)?;
            // Decode once before handing bytes to the render/cache path; a
            // malformed result with a valid file envelope is never returned.
            let json=sources::parse_postgis_tile(payload).ok()?;
            if disk.current(&ticket.prefix,ticket.revision,&ticket.name,ms,false)!=BlockState::Current||self.exact_parent_revision(&ticket.prefix)!=ticket.parent_revision||super::source_cache::managed_regional_generation(&app.layers[idx]).as_deref()!=Some(ticket.managed.as_str()){return None;}
            Some((Arc::new(payload.to_vec()),at,json))
        }.await;
        if result.is_some(){self.exact_hits.fetch_add(1,Ordering::Relaxed);}else{self.exact_misses.fetch_add(1,Ordering::Relaxed);}result
    }
    pub(super) async fn exact_store(&self,app:&Shared,idx:usize,ticket:&ExactTicket,bytes:Arc<Vec<u8>>,at:Instant){
        let Some(disk)=self.exact_disk.as_ref()else{return;};
        let now=parent_vector_disk::now_ms();
        let age=at.elapsed();
        if bytes.len()>32*MIB||age>=ticket.ttl||self.exact_parent_revision(&ticket.prefix)!=ticket.parent_revision||super::source_cache::managed_regional_generation(&app.layers[idx]).as_deref()!=Some(ticket.managed.as_str()){
            self.exact_skips.fetch_add(1,Ordering::Relaxed);return;
        }
        let Some(timestamp)=now.and_then(|n|n.checked_sub(age.as_millis().try_into().ok()?))else{return;};
        let mut raw=Vec::with_capacity(bytes.len()+8);raw.extend_from_slice(&timestamp.to_le_bytes());raw.extend_from_slice(&bytes);
        if disk.store_exact(ticket.prefix.clone(),ticket.revision,ticket.name.clone(),Arc::new(raw)).await{self.exact_writes.fetch_add(1,Ordering::Relaxed);}else{self.exact_skips.fetch_add(1,Ordering::Relaxed);}
    }
    pub(super) fn background(&self)->bool{self.config.is_some_and(|c|c.background)}
    /// A pure raster/local/drawing project has no parent source age lineage.
    /// Preserve its regular derived PNG cache; mixed PostGIS projects remain
    /// conservative until all renderer/mask source ages are propagated.
    pub(super) fn affects_render(&self,app:&Shared)->bool{self.enabled()&&app.layers.iter().any(|layer|layer.dsn.is_some())}
    fn current(&self,k:&Key,ms:u64,touch:bool)->BlockState{self.disk.as_ref().map_or(BlockState::Unavailable,|d|d.current(&k.prefix,k.revision,&k.name,ms,touch))}
    fn live_row(&self,row:&CoverageRow)->(&'static str,Option<&'static str>){
        if let Some(k)=&row.key{match self.disk.as_ref().and_then(|d|d.revision(&k.prefix)){Some(r)if r==k.revision=>{},Some(_)=>return ("pending",Some("source_refreshed")),None=>return ("pending",Some("disk_unavailable"))}}
        if row.status=="ready"{let state=match (&row.key,row.source_ms){(Some(k),Some(ms))=>self.current(k,ms,false),_=>BlockState::Missing};if let Some(reason)=state.reason(){return ("pending",Some(reason));}}
        if row.status=="fallback"{if let Some(k)=&row.key{if let Some(reason)=self.cooldown.lock().unwrap().get(k){return ("fallback",Some(reason));}return ("pending",Some("retry_available"));}}
        (row.status,row.reason)
    }
    pub(super) fn stats(&self)->serde_json::Value{
        let (ram_entries,ram_bytes)={let blocks=self.blocks.lock().unwrap();(blocks.len(),blocks.bytes())};let coverage=self.coverage.lock().unwrap().clone();
        let plan=coverage.as_ref().map(|plan|{let rows=plan.rows.iter().map(|r|{let(status,reason)=self.live_row(r);(status,serde_json::json!({"id":r.id,"status":status,"reason":reason}))}).collect::<Vec<_>>();serde_json::json!({"tile":[u32::from(plan.tile.z),plan.tile.x,plan.tile.y],"checked_seconds_ago":plan.at.elapsed().as_secs(),"complete":!rows.is_empty()&&rows.iter().all(|(status,_)|*status=="ready"),"layers":rows.into_iter().map(|(_,j)|j).collect::<Vec<_>>()})});
        let mut result=serde_json::json!({"enabled":self.enabled(),"interactive_policy":if self.config.is_some_and(|c|c.strict){"strict"}else if self.background(){"background"}else{"eager"},"foreground_exact_fallbacks":self.foreground_exact_fallbacks.load(Ordering::Relaxed),"region_reuse_candidates":self.region_candidates.load(Ordering::Relaxed),"region_reuse_hits":self.region_hits.load(Ordering::Relaxed),"ancestor_reuse_hits":self.ancestor_hits.load(Ordering::Relaxed),"background_started":self.background_started.load(Ordering::Relaxed),"background_completed":self.background_completed.load(Ordering::Relaxed),"background_finished":self.background_finished.load(Ordering::Relaxed),"background_skipped":self.background_skipped.load(Ordering::Relaxed),"density_cooldown_seconds":DENSITY_COOLDOWN.as_secs(),"parent_zoom":self.config.map(|x|x.parent),"max_zoom":self.config.map(|x|x.max),"bands":self.config.map(|x|x.band_report()).unwrap_or_default(),"adaptive_loads":self.adaptive_loads.load(Ordering::Relaxed),"adaptive_hits":self.adaptive_hits.load(Ordering::Relaxed),"uncovered_fallbacks":self.uncovered_fallbacks.load(Ordering::Relaxed),"probe_timeouts":self.probe_timeouts.load(Ordering::Relaxed),"ttl_seconds":self.config.map(|x|x.ttl.as_secs()),"hits":self.hits.load(Ordering::Relaxed),"ram_hits":self.ram_hits.load(Ordering::Relaxed),"loads_started":self.loads.load(Ordering::Relaxed),"complete_blocks":self.complete.load(Ordering::Relaxed),"fallbacks":self.fallback.load(Ordering::Relaxed),"prefetch_sources":self.prefetch.load(Ordering::Relaxed),"cooldown_skips":self.cooldown_skips.load(Ordering::Relaxed),"cooldown_seconds":COOLDOWN.as_secs(),"native_geometry_proofs":self.geometry_proofs.load(Ordering::Relaxed),"local_geos_version":parent_native_geos::local_version(),"ram_entries":ram_entries,"ram_bytes":ram_bytes,"max_bytes_per_scope":MAX_BYTES.max((self.blocks.lock().unwrap().max_bytes()).min(128*MIB)),"max_entries_per_scope":MAX_ENTRIES,"disk":self.disk.as_ref().map(|d|d.stats()).unwrap_or_else(||serde_json::json!({"available":false})),"coverage":plan});
        let strict=serde_json::json!({"strict_anchor":self.config.filter(|c|c.strict).map(|c|c.strict_anchor),"strict_min_zoom":self.config.filter(|c|c.strict).map(|c|c.strict_min),"strict_managed_only":self.config.is_some_and(|c|c.strict_managed_only),"regional_auto":self.config.and_then(|c|c.regional_auto),"strict_build_leaders":self.strict_builds.load(Ordering::Relaxed),"strict_joined":self.strict_joined.load(Ordering::Relaxed),"strict_served":self.strict_served.load(Ordering::Relaxed),"strict_failed":self.strict_failed.load(Ordering::Relaxed),"strict_build_pending":STRICT_PENDING.load(Ordering::Relaxed),"strict_build_workers":STRICT_WORKERS,"strict_build_limit":STRICT_LIMIT});
        result.as_object_mut().unwrap().extend(strict.as_object().unwrap().clone());
        let scheduler=serde_json::json!({"background_enqueued":self.background_enqueued.load(Ordering::Relaxed),"background_coalesced":self.background_coalesced.load(Ordering::Relaxed),"background_evicted":self.background_evicted.load(Ordering::Relaxed),"background_preempted":self.background_preempted.load(Ordering::Relaxed),"background_drained":self.background_drained.load(Ordering::Relaxed),"background_queue_limit":BACKGROUND_PENDING,"background_attempt_limit":BACKGROUND_ATTEMPTS,"background_exact_attempt_limit":BACKGROUND_EXACT_ATTEMPTS,"background_exact_started":self.background_exact_started.load(Ordering::Relaxed),"background_exact_completed":self.background_exact_completed.load(Ordering::Relaxed),"background_exact_finished":self.background_exact_finished.load(Ordering::Relaxed),"background_demand_seconds":BACKGROUND_AGE.as_secs(),"density_ledger_hits":self.density_ledger_hits.load(Ordering::Relaxed),"density_ledger_writes":self.density_ledger_writes.load(Ordering::Relaxed),"managed_shard_candidates":self.managed_shard_candidates.load(Ordering::Relaxed),"managed_shard_candidate_limit":MANAGED_READY_KEYS,"managed_shard_query_path_limit":MANAGED_SPLITS});
        result.as_object_mut().unwrap().extend(scheduler.as_object().unwrap().clone());result
    }
    fn join(&self,k:&Key)->Arc<AsyncMutex<()>>{let mut map=self.inflight.lock().unwrap();map.retain(|_,v|v.strong_count()>0);if let Some(lock)=map.get(k).and_then(Weak::upgrade){return lock;}let lock=Arc::new(AsyncMutex::new(()));map.insert(k.clone(),Arc::downgrade(&lock));lock}
    fn ram(&self,k:&Key)->Option<Arc<Vec<u8>>>{let b=self.blocks.lock().unwrap().get_fresh(k)?;let ms=parent_vector_disk::source_timestamp(&b)?;if self.current(k,ms,true)!=BlockState::Current{self.blocks.lock().unwrap().remove(k);return None;}self.ram_hits.fetch_add(1,Ordering::Relaxed);Some(b)}
    /// Check again after insertion so a concurrent generation refresh/eviction
    /// cannot leave an addressable old RAM block after it has removed disk data.
    fn insert_ram(&self,k:&Key,b:Arc<Vec<u8>>)->Option<Arc<Vec<u8>>>{let ms=parent_vector_disk::source_timestamp(&b)?;if self.current(k,ms,false)!=BlockState::Current{return None;}{let mut blocks=self.blocks.lock().unwrap();if !blocks.get_fresh(k).is_some_and(|prior|Arc::ptr_eq(&prior,&b)){blocks.put(k.clone(),b.clone());}}if self.current(k,ms,false)!=BlockState::Current{self.blocks.lock().unwrap().remove(k);return None;}Some(b)}
    async fn lookup(&self,k:&Key)->Option<Arc<Vec<u8>>>{let disk=self.disk.as_ref()?;if disk.revision(&k.prefix)?!=k.revision{return None;}if let Some(b)=self.ram(k){return Some(b);}let b=disk.lookup_for_parent_admission(k.prefix.clone(),k.revision,k.name.clone()).await?;self.insert_ram(k,b)}
    fn make_key(&self,app:&Shared,idx:usize,tile:Tile,z:u8,split:bool)->Option<Key>{
        let c=self.config?.for_source(super::source_cache::managed_regional_source(&app.layers[idx]).is_some());let band=c.requested_start(tile.z)?;if z<band||z>tile.z{return None;}
        let l=&app.layers[idx];
        // A managed source whose active-generation attestation was revoked
        // is not an ordinary cache source. Only the foreground low-zoom
        // exact fallback may query it; no speculative parent key may exist.
        let managed=super::source_cache::managed_regional_source(l);
        let attested=super::source_cache::managed_regional_generation(l);
        if managed.is_some()&&managed!=attested{return None;}
        // An overview projection changes output geometry, not native spatial
        // membership. Only a configured catalog overview layer wholly below
        // the detailed band may use it, and its bit-exact tolerance is part
        // of the block identity. Legacy numeric bands remain raw-only.
        let simplification=match l.cfg.postgis_simplify_m {
            Some(m) if c.multiband()&&z<14&&l.cfg.max_zoom<14&&l.catalog_leaf.is_some()=>Some(m.to_bits()),
            Some(_)=>return None,None=>None,
        };
        let dsn=l.dsn.as_deref()?;let config:tokio_postgres::Config=dsn.parse().ok()?;config.get_user()?;
        let identity=app.source_identities[idx]?;let parent=ancestor(tile,z)?;
        let padding=c.padding(z,split);
        let prefix=parent_vector_disk::source_prefix(app.project_slug.as_deref(),&identity.source);let revision=self.disk.as_ref()?.revision(&prefix)?;
        let mut name=parent_vector_disk::block_name_variant(&prefix,&identity.filter,&app.source_cache.source_epoch(),revision,parent,padding,simplification);
        // Only a validated immutable import receives the durable parent
        // contract. Mutable/external blocks retain the configured short TTL.
        if self.disk.as_ref()?.managed_unlimited()&&attested.is_some(){name.truncate(name.len()-4);name.push_str(".managed.bin");}
        Some(Key{prefix,name,revision,parent,padding,simplification})
    }
    fn key(&self,app:&Shared,idx:usize,tile:Tile)->Option<Key>{
        let c=self.config?.for_source(super::source_cache::managed_regional_source(&app.layers[idx]).is_some());self.make_key(app,idx,tile,c.requested_start(tile.z)?,false)
    }
    fn split_key(&self,app:&Shared,idx:usize,tile:Tile)->Option<Key>{
        let c=self.config?.for_source(super::source_cache::managed_regional_source(&app.layers[idx]).is_some());if !c.multiband(){return None;}
        let start=c.requested_start(tile.z)?;
        if tile.z<=start{return None;}
        // One deterministic subdivision along the requested path. Further
        // descendants in the same band choose the same z+2 subdivision.
        self.make_key(app,idx,tile,(start+2).min(tile.z),true)
    }
    /// Compute a bounded deterministic path of finer managed shards. The
    /// first is the historical z+2 split where it actually covers the child;
    /// otherwise choose the minimum discrete native halo containing the
    /// requested BBOX. Never enumerate all children of a large parent.
    fn managed_splits(&self,app:&Shared,idx:usize,tile:Tile,key:&Key,bbox:[f64;4])->ManagedPath{
        let Some(c)=self.config else{return ManagedPath::default()};
        if !key.name.ends_with(".managed.bin")||tile.z<=key.parent.z{return ManagedPath::default();}
        let first=(key.parent.z+2).min(tile.z);
        let mut zooms=(first..=tile.z).take(MANAGED_SPLITS).collect::<Vec<_>>();
        if zooms.last().copied()!=Some(tile.z){zooms.pop();zooms.push(tile.z);}
        // A z+1 shard could have been completed when that child was visibly
        // requested previously. Check it as ready-only on deeper zooms;
        // don't issue a new coarser speculative query for it.
        if key.parent.z+1<first{zooms.insert(0,key.parent.z+1);}
        let Some(identity)=app.source_identities[idx]else{return ManagedPath::default()};let epoch=app.source_cache.source_epoch();
        let mut out=ManagedPath::default();let mut wider=Vec::new();
        for z in zooms{if z>=14&&key.simplification.is_some(){continue;}
            let Some(parent)=ancestor(tile,z)else{continue;};let base=c.padding(z,true).min(256);
            let mut last=None;let mut minimum=true;
            for padding in [base,256,512,1024,1200]{
                if last==Some(padding)||!contains(parent.lonlat_bounds(f64::from(padding)),bbox){continue;}last=Some(padding);
                let mut name=parent_vector_disk::block_name_variant(&key.prefix,&identity.filter,&epoch,key.revision,parent,padding,key.simplification);
                name.truncate(name.len()-4);name.push_str(".managed.bin");
                let shard=Key{prefix:key.prefix.clone(),name,revision:key.revision,parent,padding,simplification:key.simplification};
                // Query only the smallest halo per depth. Ready-only lookup
                // also tries larger compatible halos made for earlier children.
                if minimum&&z>=first{out.query.push(shard);}else{wider.push(shard);}minimum=false;
            }
        }
        // Every possible query key must remain addressable even when the
        // extra ready-only wider variants hit the metadata search bound.
        out.ready=out.query.clone();let extra=MANAGED_READY_KEYS.saturating_sub(out.ready.len());out.ready.extend(wider.into_iter().take(extra));
        self.managed_shard_candidates.fetch_add(out.ready.len() as u64,Ordering::Relaxed);out
    }
    /// Deterministic complete configured-parent volumes for lower managed
    /// demand. Keep source/filter/epoch/revision/tolerance identical, prefer
    /// the nearest eligible configured ancestor and minimum covering halo.
    /// No directory scan; each configured start has at most six variants.
    fn managed_demand_keys(&self,app:&Shared,idx:usize,c:Settings,tile:Tile,key:&Key,bbox:[f64;4])->Vec<Key>{
        let Some(identity)=app.source_identities[idx]else{return Vec::new()};
        let epoch=app.source_cache.source_epoch();let mut out=Vec::new();
        for z in (c.parent..=key.parent.z).rev().filter(|z|c.is_start(*z)){
            if z!=key.parent.z&&key.simplification.is_some(){continue;}
            let Some(parent)=ancestor(tile,z)else{continue;};
            let mut previous=None;
            for padding in [c.padding(z,false),128,256,512,1024,1200]{
                if previous.is_some_and(|p|padding<=p){continue;}previous=Some(padding);
                if !contains(parent.lonlat_bounds(f64::from(padding)),bbox){continue;}
                let mut name=parent_vector_disk::block_name_variant(&key.prefix,&identity.filter,&epoch,key.revision,parent,padding,key.simplification);
                name.truncate(name.len()-4);name.push_str(".managed.bin");
                out.push(Key{prefix:key.prefix.clone(),name,revision:key.revision,parent,padding,simplification:key.simplification});
                if out.len()>=REGION_KEYS{return out;}
            }
        }
        out
    }
    async fn density_rejected(&self,key:&Key)->bool{
        let Some(disk)=self.disk.as_ref().filter(|d|d.managed_unlimited())else{return false;};
        let Some(name)=parent_vector_disk::density_marker_name(&key.prefix,&key.name)else{return false;};
        let Some(marker)=disk.lookup(key.prefix.clone(),key.revision,name).await else{return false;};
        if marker.get(8..)!=Some(DENSITY_MARKER.as_slice()){return false;}
        self.density_ledger_hits.fetch_add(1,Ordering::Relaxed);self.reject(key,"feature_budget");true
    }
    async fn record_density(&self,key:&Key){
        let Some(disk)=self.disk.as_ref().filter(|d|d.managed_unlimited())else{return;};
        let Some(name)=parent_vector_disk::density_marker_name(&key.prefix,&key.name)else{return;};
        let Some(ms)=parent_vector_disk::now_ms()else{return;};let mut raw=ms.to_le_bytes().to_vec();raw.extend(DENSITY_MARKER);
        if disk.store(key.prefix.clone(),key.revision,name,Arc::new(raw)).await{self.density_ledger_writes.fetch_add(1,Ordering::Relaxed);}
    }
    /// Read at most two complete covering candidates. The bool says a full
    /// raw shard exists, not that child membership is locally provable. Idle
    /// background callers only verify the raw file; no GeoJSON or GEOS work.
    async fn managed_ready(&self,splits:&[Key],bbox:[f64;4],selection:Option<&sources::ZoomSelection>,prove:bool)->(Option<(GeoJson,Instant,Arc<Vec<u8>>)>,bool){
        let Some(first)=splits.first()else{return (None,false)};let Some(disk)=self.disk.as_ref()else{return (None,false)};
        let names=disk.indexed_candidates(&first.prefix,first.revision,splits.iter().map(|k|k.name.as_str()));
        let mut complete=false;
        for k in splits.iter().filter(|k|names.contains(&k.name.as_str())).take(REGION_READS){
            if !contains(k.bbox(),bbox){continue;}
            if let Some(block)=self.lookup(k).await{
                complete=true;if !prove{return (None,true);}
                if let Some(value)=self.selected(k,block,bbox,selection,true){self.region_hits.fetch_add(1,Ordering::Relaxed);return (Some(value),true);}
            }
        }
        (None,complete)
    }
    fn status(&self,k:&Key,status:&'static str,reason:Option<&'static str>,source_ms:Option<u64>){if let Some(plan)=self.coverage.lock().unwrap().as_mut(){if plan.tile==k.parent{for row in &mut plan.rows{if row.key.as_ref()==Some(k){row.status=status;row.reason=reason;row.source_ms=source_ms;}}}}}
    fn reject(&self,k:&Key,reason:&'static str){if self.disk.as_ref().and_then(|d|d.revision(&k.prefix))!=Some(k.revision){return;}self.cooldown.lock().unwrap().reject(k,reason);self.status(k,"fallback",Some(reason),None);}
    fn cooled(&self,k:&Key)->bool{let reason=self.cooldown.lock().unwrap().get(k);if let Some(reason)=reason{self.cooldown_skips.fetch_add(1,Ordering::Relaxed);self.status(k,"fallback",Some(reason),None);true}else{false}}
    fn ready(&self,k:&Key,b:&[u8],reason:Option<&'static str>)->Option<Instant>{let ms=parent_vector_disk::source_timestamp(b)?;let state=self.current(k,ms,false);if let Some(reason)=state.reason(){self.status(k,"pending",Some(reason),None);return None;}let at=parent_vector_disk::source_age(b,self.disk.as_ref()?.ttl_for_name(&k.name))?;self.cooldown.lock().unwrap().accept(k);self.status(k,"ready",reason,Some(ms));Some(at)}
    pub(super) async fn invalidate(&self,app:&Shared,identity:SourceIdentity)->anyhow::Result<usize>{
        if !self.enabled()&&!self.exact_enabled(){return Ok(0);}let prefix=parent_vector_disk::source_prefix(app.project_slug.as_deref(),&identity.source);
        // Exact storage has its own generation tombstone and remains available
        // when speculative parent coverage is disabled or unavailable.
        let mut removed=0usize;
        if let Some(disk)=&self.disk{removed=removed.saturating_add(disk.refresh(prefix.clone()).await?);}
        if let Some(exact)=&self.exact_disk{removed=removed.saturating_add(exact.refresh(prefix.clone()).await?);}
        anyhow::ensure!(self.disk.is_some()||self.exact_disk.is_some(),"persistent vector cache unavailable; refresh not committed");self.blocks.lock().unwrap().remove_where(|k|k.prefix==prefix);self.cooldown.lock().unwrap().clear(&prefix);
        if let Some(plan)=self.coverage.lock().unwrap().as_mut(){for row in &mut plan.rows{if row.key.as_ref().is_some_and(|k|k.prefix==prefix){row.status="pending";row.reason=Some("source_refreshed");row.source_ms=None;}}}Ok(removed)
    }
    async fn obtain(&self,app:&Shared,idx:usize,key:&Key)->Option<Arc<Vec<u8>>>{
        let l=&app.layers[idx];let managed=super::source_cache::managed_regional_source(l);
        let current=||managed.is_none()||super::source_cache::managed_regional_generation(l)==managed;
        if !current(){return None;}
        if let Some(b)=self.lookup(key).await{return current().then_some(b);}if self.cooled(key){return None;}let lock=self.join(key);let _guard=lock.lock().await;
        if let Some(b)=self.lookup(key).await{return current().then_some(b);}if self.cooled(key)||self.density_rejected(key).await||!current(){return None;}
        let disk=self.disk.as_ref()?;if disk.revision(&key.prefix)?!=key.revision{return None;}
        let dsn=l.dsn.as_deref()?;let at=parent_vector_disk::now_ms()?;
        self.loads.fetch_add(1,Ordering::Relaxed);
        let bbox=key.bbox();
        let data=if let Some(binding)=&l.catalog_leaf{
            let relation=format!("{}.{}",binding.table.schema,binding.table.table);
            if let Some(tolerance)=key.simplification{
                sources::postgis_parent_simplified_data(dsn,&binding.table,bbox,binding.filter.as_ref(),f64::from_bits(tolerance)).await
            }else{
                sources::postgis_parent_data(dsn,&relation,&binding.table.geometry_column,bbox,Some((&binding.table,binding.filter.as_ref()))).await
            }
        }else{sources::postgis_parent_data(dsn,l.cfg.table.as_deref()?,l.cfg.geometry_column.as_deref()?,bbox,None).await};
        let data=match data{Ok(d)=>d,Err(error)=>{let reason=failure_reason(&error);self.reject(key,reason);if reason=="feature_budget"&&super::source_cache::managed_regional_generation(l).is_some(){self.record_density(key).await;}tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&l.cfg.id),parent_zoom=key.parent.z,outcome=reason,"parent_block_rejected");return None;}};
        if !current(){return None;}
        let Some(raw)=build(data,at)else{self.reject(key,"unsupported_or_block_budget");return None;};let block=Arc::new(raw);
        // Persist first. A failed disk write cannot create a RAM-only block.
        if !current(){return None;}
        if !disk.store(key.prefix.clone(),key.revision,key.name.clone(),block.clone()).await{self.reject(key,"disk_unavailable_or_expired");return None;}
        if !current(){return None;}
        let b=self.insert_ram(key,block)?;self.cooldown.lock().unwrap().accept(key);self.complete.fetch_add(1,Ordering::Relaxed);Some(b)
    }
    fn selected(&self,key:&Key,block:Arc<Vec<u8>>,bbox:[f64;4],selection:Option<&sources::ZoomSelection>,split:bool)->Option<(GeoJson,Instant,Arc<Vec<u8>>)>{
        let coverage=key.bbox();
        let result=block.get(8..).and_then(|b|read(b,bbox,coverage==bbox,selection));
        let at=self.ready(key,&block,if result.is_none(){Some("child_exact_query")}else{None});
        let result=result.zip(at).map(|((j,count),at)|{self.geometry_proofs.fetch_add(count as u64,Ordering::Relaxed);(j,at,block)});
        if result.is_some(){self.hits.fetch_add(1,Ordering::Relaxed);if split{self.adaptive_hits.fetch_add(1,Ordering::Relaxed);}}
        else{self.fallback.fetch_add(1,Ordering::Relaxed);}
        result
    }
    fn selected_strict(&self,key:&Key,block:Arc<Vec<u8>>,bbox:[f64;4],selection:Option<&sources::ZoomSelection>,split:bool)->Result<StrictSelection,StrictParentError>{
        let result=block.get(8..).ok_or("native_block_invalid").and_then(|b|read_result(b,bbox,key.bbox()==bbox,selection));
        let at=self.ready(key,&block,if result.is_err(){Some("native_membership_unproven")}else{None}).ok_or(StrictParentError::Unavailable)?;
        match result{
            Ok((j,count))=>{self.geometry_proofs.fetch_add(count as u64,Ordering::Relaxed);self.hits.fetch_add(1,Ordering::Relaxed);if split{self.adaptive_hits.fetch_add(1,Ordering::Relaxed);}Ok((j,at,block,None))}
            Err(reason)=>{self.fallback.fetch_add(1,Ordering::Relaxed);Err(membership_failure(reason,block.len()))}
        }
    }
    async fn ready_strict_raw(&self,keys:&[Key],bbox:[f64;4],selection:Option<&sources::ZoomSelection>)->Option<Result<StrictSelection,StrictParentError>>{
        let first=keys.first()?;let disk=self.disk.as_ref()?;
        let names=disk.indexed_candidates(&first.prefix,first.revision,keys.iter().map(|k|k.name.as_str()));
        let mut failure=None;
        for key in keys.iter().filter(|k|names.contains(&k.name.as_str())).take(REGION_READS){
            if !contains(key.bbox(),bbox){continue;}
            if let Some(raw)=self.lookup(key).await{
                match self.selected_strict(key,raw,bbox,selection,true){Ok(v)=>{self.region_hits.fetch_add(1,Ordering::Relaxed);return Some(Ok(v));},Err(e)=>failure=Some(e)}
            }
        }
        failure.map(Err)
    }
    async fn probe(&self,app:&Shared,idx:usize,key:&Key,deadline:Option<tokio::time::Instant>)->Option<Arc<Vec<u8>>>{
        if let Some(deadline)=deadline{
            match tokio::time::timeout_at(deadline,self.obtain(app,idx,key)).await{
                Ok(result)=>result,
                Err(_)=>{self.probe_timeouts.fetch_add(1,Ordering::Relaxed);self.reject(key,"parent_probe_timeout");None}
            }
        }else{self.obtain(app,idx,key).await}
    }
    async fn reuse_ready(&self,candidates:&[(Key,bool,RegionOrigin)],bbox:[f64;4],selection:Option<&sources::ZoomSelection>)->Option<(GeoJson,Instant,Arc<Vec<u8>>)>{
        let first=&candidates.first()?.0;
        let disk=self.disk.as_ref()?;
        // Negative index probes are cheap; hold no disk lock across I/O and
        // revalidate every positive with the existing lookup and native proof.
        let ready=disk.indexed_candidates(&first.prefix,first.revision,candidates.iter().map(|(k,_,_)|k.name.as_str()));
        self.region_candidates.fetch_add(ready.len() as u64,Ordering::Relaxed);
        for (k,split,origin) in candidates.iter().filter(|(k,_,_)|ready.contains(&k.name.as_str())).take(REGION_READS){
            if k.prefix!=first.prefix||k.revision!=first.revision||!contains(k.bbox(),bbox){continue;}
            if let Some(block)=self.lookup(k).await{
                if let Some(value)=self.selected(k,block,bbox,selection,*split){
                    self.region_hits.fetch_add(1,Ordering::Relaxed);
                    if *origin==RegionOrigin::Ancestor{self.ancestor_hits.fetch_add(1,Ordering::Relaxed);}
                    tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),parent_zoom=k.parent.z,origin=if *origin==RegionOrigin::Ancestor{"ancestor"}else{"neighbor"},"parent_region_reuse");
                    return Some(value);
                }
            }
        }
        None
    }
    fn reusable_region_candidates(&self,app:&Shared,idx:usize,c:Settings,tile:Tile,key:&Key,split:Option<&Key>,bbox:[f64;4])->Option<Vec<(Key,bool,RegionOrigin)>>{
        if !self.disk.as_ref()?.indexed_source(&key.prefix,key.revision){return None;}
        let identity=app.source_identities[idx]?;
        let epoch=app.source_cache.source_epoch();
        Some(region_tiles(c,tile,key,split,bbox).into_iter().map(|(parent,padding,split,origin)|{
            let mut name=parent_vector_disk::block_name_variant(&key.prefix,&identity.filter,&epoch,key.revision,parent,padding,key.simplification);
            if key.name.ends_with(".managed.bin"){name.truncate(name.len()-4);name.push_str(".managed.bin");}
            (Key{prefix:key.prefix.clone(),name,revision:key.revision,parent,padding,simplification:key.simplification},split,origin)
        }).collect::<Vec<_>>())
    }
    async fn reuse_regions(&self,app:&Shared,idx:usize,c:Settings,tile:Tile,key:&Key,split:Option<&Key>,bbox:[f64;4],selection:Option<&sources::ZoomSelection>)->Option<(GeoJson,Instant,Arc<Vec<u8>>)>{
        let candidates=self.reusable_region_candidates(app,idx,c,tile,key,split,bbox)?;
        self.reuse_ready(&candidates,bbox,selection).await
    }

    /// Atomic completeness publication for dense immutable parent pages.
    /// Each page uses the existing checksum/revision/fsync machinery. The
    /// deterministic slots are bounded, so canceled builds cannot grow an
    /// unbounded orphan directory. Until the final manifest exists, none of
    /// these pages is an admissible cached parent.
    async fn obtain_paged(&self,app:&Shared,idx:usize,base:&Key,manifest:&Key)->Option<Arc<Vec<u8>>>{
        let l=&app.layers[idx];let generation=super::source_cache::managed_regional_generation(l)?;
        let current=||super::source_cache::managed_regional_generation(l).as_deref()==Some(generation.as_str());
        if let Some(raw)=self.lookup(manifest).await{return current().then_some(raw);}
        let lock=self.join(manifest);let _guard=lock.lock().await;
        if let Some(raw)=self.lookup(manifest).await{return current().then_some(raw);}
        if self.cooled(manifest)||self.density_rejected(manifest).await||!current(){return None;}
        let disk=self.disk.as_ref()?.clone();let binding=l.catalog_leaf.as_ref()?;
        if disk.revision(&manifest.prefix)?!=manifest.revision||base.simplification.is_some(){return None;}
        let dsn=l.dsn.as_deref()?;let at=parent_vector_disk::now_ms()?;
        let pages=Arc::new(Mutex::new((None::<u8>,Vec::<PagedEntry>::new(),0usize)));
        let sink=pages.clone();let store=disk.clone();let prefix=manifest.prefix.clone();let name=manifest.name.clone();let revision=manifest.revision;
        self.loads.fetch_add(1,Ordering::Relaxed);
        #[cfg(feature="packed-parent-cache")] let packed=self.packed_active();
        let result=sources::postgis_parent_pages(dsn,&binding.table,base.bbox(),binding.filter.as_ref(),move|data|{
            let sink=sink.clone();let store=store.clone();let prefix=prefix.clone();let name=name.clone();
            async move{
                let budget=||anyhow::Error::new(SourceFailure(SourceFailureKind::FeatureBudget));
                let raw=Arc::new(build(data,at).ok_or_else(budget)?);
                let (tag,entry)=page_entry(&raw).ok_or_else(budget)?;
                let ordinal={
                    let state=sink.lock().unwrap();
                    if state.0.is_some_and(|t|t!=tag)||state.1.len()>=PAGED_MAX_PAGES||state.2.saturating_add(raw.len())>PAGED_MAX_BYTES{return Err(budget());}
                    state.1.len() as u32
                };
                let page=parent_vector_disk::page_payload_name(&prefix,&name,ordinal).ok_or_else(||anyhow::anyhow!("invalid parent page key"))?;
                #[cfg(feature="packed-parent-cache")] let sidecar=(prefix.clone(),page.clone(),raw.clone());
                anyhow::ensure!(store.store(prefix,revision,page,raw).await,"parent page persistence failed");
                #[cfg(feature="packed-parent-cache")] if packed{store.store_packed_page(sidecar.0,revision,sidecar.1,entry.digest,sidecar.2).await;}
                let mut state=sink.lock().unwrap();
                anyhow::ensure!(state.1.len()==ordinal as usize,"parent page ordinal changed");
                state.0=Some(tag);state.2+=entry.bytes as usize;state.1.push(entry);Ok(())
            }
        }).await;
        let summary=match result{Ok(summary)=>summary,Err(e)=>{let reason=failure_reason(&e);self.reject(manifest,reason);
            if reason=="feature_budget"{self.record_density(manifest).await;}
            if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&l.cfg.id),parent_zoom=base.parent.z,reason,"strict_parent_paged_rejected");}
            return None;
        }};
        let (page_tag,entries,_)=Arc::try_unwrap(pages).ok()?.into_inner().ok()?;
        if super::source_cache::managed_regional_generation(l).as_deref()!=Some(generation.as_str())||disk.revision(&manifest.prefix)!=Some(manifest.revision){return None;}
        // A successful summary is issued only after the authoritative readonly
        // transaction commits. Empty pages mean covered-empty iff the source
        // explicitly confirms zero rows in the supported native SRID.
        let tag=match summary.native_srid{4326=>1,3857=>2,_=>return None};
        let count=entries.iter().try_fold(0usize,|sum,p|sum.checked_add(p.rows as usize))?;
        if count!=summary.rows||page_tag.is_some_and(|t|t!=tag)||page_tag.is_none()!=entries.is_empty()||(summary.rows==0&&summary.wire_bytes!=0){return None;}
        let mut raw=at.to_le_bytes().to_vec();raw.extend(PAGED_MAGIC);
        let manifest_data=PagedManifest{tag,pages:entries};raw.extend(serde_json::to_vec(&manifest_data).ok()?);
        parse_paged_manifest(&raw)?;
        let raw=Arc::new(raw);
        if !disk.store(manifest.prefix.clone(),manifest.revision,manifest.name.clone(),raw.clone()).await{self.reject(manifest,"disk_unavailable_or_expired");return None;}
        if super::source_cache::managed_regional_generation(l).as_deref()!=Some(&generation){return None;}
        let result=self.insert_ram(manifest,raw)?;
        self.cooldown.lock().unwrap().accept(manifest);self.complete.fetch_add(1,Ordering::Relaxed);
        if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&l.cfg.id),parent_zoom=base.parent.z,padding=base.padding,pages=manifest_data.pages.len(),rows=summary.rows,wire_bytes=summary.wire_bytes,bytes=manifest_data.pages.iter().map(|p|u64::from(p.bytes)).sum::<u64>(),"strict_parent_paged_published");}
        Some(result)
    }
    async fn selected_paged(&self,key:&Key,raw:Arc<Vec<u8>>,bbox:[f64;4],selection:Option<&sources::ZoomSelection>,_tile_zoom:u8)->Result<StrictSelection,StrictParentError>{
        if !contains(key.bbox(),bbox){return Err(StrictParentError::Uncovered);}
        let m=parse_paged_manifest(&raw).ok_or(StrictParentError::Unavailable)?;
        let at=parent_vector_disk::source_timestamp(&raw).ok_or(StrictParentError::Unavailable)?;
        let disk=self.disk.as_ref().ok_or(StrictParentError::Unavailable)?;
        let (b,e)=native_bbox(bbox,m.tag).ok_or(StrictParentError::Ambiguous)?;
        let complete=key.bbox()==bbox;
        let names=(0..m.pages.len()).map(|i|parent_vector_disk::page_payload_name(&key.prefix,&key.name,i as u32)).collect::<Option<Vec<_>>>().ok_or(StrictParentError::Unavailable)?;
        // The entire manifest must have all ordinal files still addressable.
        // Only native-envelope candidate pages are loaded/decompressed.
        if disk.indexed_candidates(&key.prefix,key.revision,names.iter().map(String::as_str)).len()!=names.len(){return Err(StrictParentError::Unavailable);}
        let mut rows=Vec::new();let mut bytes=0usize;let mut proofs=0usize;let mut read_pages=0usize;
        let mut reservation=sources::LargeParentReservation::new();
        let trace=strict_trace();let mut disk_time=Duration::ZERO;let mut verify_time=Duration::ZERO;let mut selection_time=Duration::ZERO;let mut read_bytes=0usize;let mut packed_pages=0usize;
        for (page,name) in m.pages.iter().zip(names){
            let a=page.bounds;
            if !complete&&(a[0]>b[2]+e||a[2]<b[0]-e||a[1]>b[3]+e||a[3]<b[1]-e){continue;}
            if let Err(e)=reservation.begin_page(bytes,rows.len(),page.bytes as usize,page.rows as usize){
                let error=budget_failure(e);if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),parent_zoom=key.parent.z,selected_rows=rows.len(),selected_bytes=bytes,page_bytes=page.bytes,reserved_mib=reservation.mib(),reason=error.code(),"strict_parent_selected_budget");}return Err(error);
            }
            // Only selective native-envelope requests benefit from an
            // indexed sidecar. Broad queries retain raw sequential reads.
            // A sidecar is optional, never a reason to run child SQL.
            #[allow(unused_mut)] let mut packed:Option<(Vec<(Vec<u8>,Feature)>,usize,usize)>=None;
            #[cfg(feature="packed-parent-cache")]
            if !complete&&self.packed_active()&&packed_page_worthwhile(page,b,e,_tile_zoom){
                let tick=trace.then(Instant::now);
                let candidate=disk.lookup_packed_page(key.prefix.clone(),key.revision,name.clone(),page.digest,page.bytes,at,bbox,complete).await;
                if let Some(t)=tick{disk_time+=t.elapsed();}
                if let Some(candidate)=candidate{
                    let tick=trace.then(Instant::now);
                    if let Some((selected,n))=candidate.raw.get(8..).and_then(|raw|read_rows_detailed(raw,bbox,complete,selection,true).ok()){
                        let owned=selected.into_iter().map(|(bytes,f)|(bytes.to_vec(),f)).collect();
                        if let Some(t)=tick{selection_time+=t.elapsed();}
                        let tick=trace.then(Instant::now);
                        if disk.packed_current(&key.prefix,key.revision,&name,&candidate){
                            disk.packed_hit();packed=Some((owned,n,candidate.read_bytes as usize));
                        }
                        if let Some(t)=tick{verify_time+=t.elapsed();}
                    }
                }
            }
            let (selected,n,read_size)=if let Some(result)=packed{packed_pages+=1;result}else{
                let tick=trace.then(Instant::now);
                let block=disk.lookup(key.prefix.clone(),key.revision,name).await.ok_or(StrictParentError::Unavailable)?;
                if let Some(t)=tick{disk_time+=t.elapsed();}
                let tick=trace.then(Instant::now);
                if !verify_paged_entry(&block,page,m.tag,at){return Err(StrictParentError::Unavailable);}
                if let Some(t)=tick{verify_time+=t.elapsed();}
                let tick=trace.then(Instant::now);
                let (selected,n)=read_rows_detailed(block.get(8..).ok_or(StrictParentError::Unavailable)?,bbox,complete,selection,true).map_err(|reason|membership_failure(reason,block.len()))?;
                let owned=selected.into_iter().map(|(bytes,f)|(bytes.to_vec(),f)).collect::<Vec<_>>();
                if let Some(t)=tick{selection_time+=t.elapsed();}
                (owned,n,block.len())
            };
            proofs=proofs.saturating_add(n);read_pages+=1;read_bytes=read_bytes.saturating_add(read_size);
            let selected_bytes=selected.iter().try_fold(0usize,|sum,(encoded,_)|sum.checked_add(encoded.len())).ok_or(StrictParentError::Dense)?;
            let next_bytes=bytes.checked_add(selected_bytes).ok_or(StrictParentError::Dense)?;
            let next_rows=rows.len().checked_add(selected.len()).ok_or(StrictParentError::Dense)?;
            // Whole-page scratch is already reserved; converting to retained
            // budget before moving rows guarantees no retained over-admission.
            if let Err(e)=reservation.retain(next_bytes,next_rows){
                let error=budget_failure(e);if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),parent_zoom=key.parent.z,selected_rows=next_rows,selected_bytes=next_bytes,reserved_mib=reservation.mib(),reason=error.code(),"strict_parent_selected_budget");}return Err(error);
            }
            bytes=next_bytes;rows.extend(selected);
        }
        // Every source row belongs to exactly one cursor page. Do not
        // deduplicate identical legitimate rows; canonical global sort is
        // bit-identical to the ordinary full-source path.
        let tick=trace.then(Instant::now);rows.sort_unstable_by(|a,b|a.0.cmp(&b.0));
        let order_time=tick.map(|t|t.elapsed()).unwrap_or_default();
        let selected_rows=rows.len();let reserved_mib=reservation.mib();
        let j=GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:rows.into_iter().map(|(_,f)|f).collect(),foreign_members:None});
        let budget=if selected_rows>PAGED_NORMAL_ROWS||bytes>PAGED_NORMAL_BYTES{Some(reservation.finish().map_err(budget_failure)?)}else{None};
        let age=self.ready(key,&raw,None).ok_or(StrictParentError::Unavailable)?;
        self.geometry_proofs.fetch_add(proofs as u64,Ordering::Relaxed);self.hits.fetch_add(1,Ordering::Relaxed);
        if trace{tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),parent_zoom=key.parent.z,padding=key.padding,pages=m.pages.len(),read_pages,packed_pages,selected_rows,reserved_mib,bytes,read_bytes,disk_ms=super::observability::milliseconds(disk_time),verify_ms=super::observability::milliseconds(verify_time),selection_ms=super::observability::milliseconds(selection_time),order_ms=super::observability::milliseconds(order_time),"strict_parent_paged_selected");}
        Ok((j,age,raw,budget))
    }
    async fn ready_paged(&self,base:&[Key],bbox:[f64;4],selection:Option<&sources::ZoomSelection>,tile_zoom:u8)->Option<Result<StrictSelection,StrictParentError>>{
        let keys=base.iter().filter_map(paged_manifest_key).collect::<Vec<_>>();let first=keys.first()?;let disk=self.disk.as_ref()?;
        let names=disk.indexed_candidates(&first.prefix,first.revision,keys.iter().map(|k|k.name.as_str()));
        let mut failure=None;
        for key in keys.iter().filter(|k|names.contains(&k.name.as_str())).take(REGION_READS){
            if let Some(raw)=self.lookup(key).await{match self.selected_paged(key,raw,bbox,selection,tile_zoom).await{Ok(v)=>return Some(Ok(v)),Err(e)=>failure=Some(e)}}
        }
        failure.map(Err)
    }
    fn strict_failure_for(&self,key:&Key)->StrictParentError{
        match self.cooldown.lock().unwrap().get(key){Some("feature_budget"|"unsupported_or_block_budget")=>StrictParentError::Dense,Some("query_timeout"|"parent_probe_timeout")=>StrictParentError::Timeout,_=>StrictParentError::Unavailable}
    }
    async fn strict_obtain(&self,app:&Shared,idx:usize,key:&Key)->StrictResult{self.strict_obtain_mode(app,idx,key,None).await}
    async fn strict_obtain_mode(&self,app:&Shared,idx:usize,key:&Key,paged_base:Option<&Key>)->StrictResult{
        if let Some(raw)=self.lookup(key).await{return Ok(raw);}
        if self.cooled(key)||self.density_rejected(key).await{return Err(self.strict_failure_for(key));}
        let (flight,leader)={
            let mut flights=self.strict_flights.lock().unwrap();
            flights.retain(|_,f|f.strong_count()>0);
            if let Some(f)=flights.get(key).and_then(Weak::upgrade){(f,false)}
            else{let f=Arc::new(StrictFlight::new());flights.insert(key.clone(),Arc::downgrade(&f));(f,true)}
        };
        let mut rx=flight.result.subscribe();
        if leader{
            let app=app.clone();let key=key.clone();let flight=flight.clone();let paged_base=paged_base.cloned();
            let request_id=super::observability::request_id();
            self.strict_builds.fetch_add(1,Ordering::Relaxed);
            tokio::spawn(super::observability::inherited(async move{
                let p=&app.source_cache.parent;
                let start=Instant::now();
                let result=async{
                    let Some(_pending)=StrictPending::enter()else{return Err(StrictParentError::Busy);};
                    let _permit=tokio::time::timeout(STRICT_TIMEOUT,strict_workers().clone().acquire_owned()).await.map_err(|_|StrictParentError::Timeout)?.map_err(|_|StrictParentError::Unavailable)?;
                    if flight.result.receiver_count()==0{return Err(StrictParentError::Cancelled);}
                    let queue_ms=super::observability::milliseconds(start.elapsed());
                    // Match the bounded page transaction plus manifest publication.
                    // Queue wait and ordinary blocks keep their shorter limits.
                    let build_timeout=if paged_base.is_some(){Duration::from_secs(32)}else{STRICT_TIMEOUT};
                    let raw=tokio::time::timeout(build_timeout,async{if let Some(base)=paged_base.as_ref(){p.obtain_paged(&app,idx,base,&key).await}else{p.obtain(&app,idx,&key).await}}).await.map_err(|_|StrictParentError::Timeout)?.ok_or_else(||p.strict_failure_for(&key))?;
                    if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id,parent_zoom=key.parent.z,parent_x=key.parent.x,parent_y=key.parent.y,padding=key.padding,key_id=super::observability::opaque_cache_key(&key),queue_ms,elapsed_ms=super::observability::milliseconds(start.elapsed()),outcome="persisted","strict_parent_build");}
                    Ok(raw)
                }.await;
                if strict_trace(){if let Err(e)=&result{tracing::debug!(target:super::observability::TARGET,request_id,parent_zoom=key.parent.z,key_id=super::observability::opaque_cache_key(&key),elapsed_ms=super::observability::milliseconds(start.elapsed()),reason=e.code(),"strict_parent_build_failed");}}
                flight.result.send_replace(Some(result));
            }));
        }else{self.strict_joined.fetch_add(1,Ordering::Relaxed);}
        loop{let snapshot={rx.borrow().clone()};if let Some(result)=snapshot{return result;}rx.changed().await.map_err(|_|StrictParentError::Unavailable)?;}
    }
    /// Smaller complete halo around the *same* logical parent anchor.
    /// The chosen variant must contain the entire requested native search,
    /// not merely the child core. Wider ready blocks can serve later calls.
    fn strict_compact(&self,app:&Shared,idx:usize,key:&Key,bbox:[f64;4])->Vec<Key>{
        let Some(identity)=app.source_identities[idx]else{return Vec::new();};
        let epoch=app.source_cache.source_epoch();
        STRICT_COMPACT_HALOS.into_iter().filter(|padding|*padding<key.padding&&contains(key.parent.lonlat_bounds(f64::from(*padding)),bbox)).map(|padding|{
            let mut name=parent_vector_disk::block_name_variant(&key.prefix,&identity.filter,&epoch,key.revision,key.parent,padding,key.simplification);
            name.truncate(name.len()-4);name.push_str(".managed.bin");
            Key{prefix:key.prefix.clone(),name,revision:key.revision,parent:key.parent,padding,simplification:key.simplification}
        }).collect()
    }
    pub(super) async fn fetch_strict(&self,app:&Shared,idx:usize,tile:Tile,bbox:[f64;4],selection:Option<&sources::ZoomSelection>)->Result<StrictSelection,StrictParentError>{
        let start=Instant::now();
        let result=async{
            self.config.filter(|c|c.strict_for(tile.z)).ok_or(StrictParentError::Ineligible)?;
            if tile.is_metatile()||super::source_cache::managed_regional_generation(&app.layers[idx]).is_none(){return Err(StrictParentError::Ineligible);}
            let key=self.key(app,idx,tile).ok_or(StrictParentError::Ineligible)?;
            if !key.name.ends_with(".managed.bin")||key.simplification.is_some(){return Err(StrictParentError::Ineligible);}
            if !contains(key.bbox(),bbox){return Err(StrictParentError::Uncovered);}
            if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&app.layers[idx].cfg.id),tile_zoom=tile.z,parent_zoom=key.parent.z,parent_x=key.parent.x,parent_y=key.parent.y,key_id=super::observability::opaque_cache_key(&key),"strict_parent_lookup");}
            // Try every bounded eligible ready representation before SQL.
            // A failed proof on one representation does not hide a successful
            // proof on another; if all existing complete data fails, stop
            // rather than query a child or guess missing geometry.
            let mut ready_failure=None;
            if let Some(raw)=self.lookup(&key).await{match self.selected_strict(&key,raw,bbox,selection,false){Ok(v)=>return Ok(v),Err(e)=>ready_failure=Some(e)}}
            let compact=self.strict_compact(app,idx,&key,bbox);
            if let Some(result)=self.ready_strict_raw(&compact,bbox,selection).await{match result{Ok(v)=>return Ok(v),Err(e)=>{ready_failure.get_or_insert(e);}}}
            let mut paged=compact.clone();paged.push(key.clone());
            if let Some(result)=self.ready_paged(&paged,bbox,selection,tile.z).await{match result{Ok(v)=>return Ok(v),Err(e)=>{ready_failure.get_or_insert(e);}}}
            let splits=self.managed_splits(app,idx,tile,&key,bbox);
            let mut ready=splits.ready.iter().filter(|k|k.parent.z<tile.z).cloned().collect::<Vec<_>>();
            ready.sort_by_key(|k|(std::cmp::Reverse(k.parent.z),k.padding));
            if let Some(result)=self.ready_strict_raw(&ready,bbox,selection).await{match result{Ok(v)=>return Ok(v),Err(e)=>{ready_failure.get_or_insert(e);}}}
            if let Some(result)=self.ready_paged(&ready,bbox,selection,tile.z).await{match result{Ok(v)=>return Ok(v),Err(e)=>{ready_failure.get_or_insert(e);}}}
            if let Some(e)=ready_failure{return Err(e);}
            // True cold miss: one complete streaming data query for the
            // configured logical parent, not a capped raw probe followed by
            // another compact probe and then the same paged query.
            let manifest=paged_manifest_key(&key).ok_or(StrictParentError::Ineligible)?;
            match self.strict_obtain_mode(app,idx,&manifest,Some(&key)).await{
                Ok(raw)=>return self.selected_paged(&manifest,raw,bbox,selection,tile.z).await,
                Err(StrictParentError::Dense)=>{},
                Err(e)=>return Err(e),
            }
            // Only a proven dense full anchor permits a second covering
            // query. Prefer a compact same-anchor halo covering all strict
            // descendant zooms, not just the current viewport, when possible.
            let compact=self.strict_compact(app,idx,&key,bbox);
            let mut ready_failure=None;
            if let Some(result)=self.ready_strict_raw(&compact,bbox,selection).await{match result{Ok(v)=>return Ok(v),Err(e)=>ready_failure=Some(e)}}
            if let Some(result)=self.ready_paged(&compact,bbox,selection,tile.z).await{match result{Ok(v)=>return Ok(v),Err(e)=>{ready_failure.get_or_insert(e);}}}
            if let Some(e)=ready_failure{return Err(e);}
            let c=self.config.ok_or(StrictParentError::Ineligible)?;
            let halo=(PADDING/2f64.powi(i32::from(c.strict_min.saturating_sub(c.strict_anchor)))).ceil() as u16;
            let canonical=compact.iter().find(|k|k.padding>=halo).or_else(||compact.first());
            let mut tried=None;
            if let Some(base)=canonical{
                tried=Some(base.clone());
                let manifest=paged_manifest_key(base).ok_or(StrictParentError::Ineligible)?;
                if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&app.layers[idx].cfg.id),tile_zoom=tile.z,parent_zoom=base.parent.z,padding=base.padding,key_id=super::observability::opaque_cache_key(base),"strict_parent_compact");}
                match self.strict_obtain_mode(app,idx,&manifest,Some(base)).await{
                    Ok(raw)=>return self.selected_paged(&manifest,raw,bbox,selection,tile.z).await,
                    Err(StrictParentError::Dense)=>{},
                    Err(e)=>return Err(e),
                }
            }
            if let Some(base)=compact.first().filter(|k|tried.as_ref()!=Some(*k)){
                let manifest=paged_manifest_key(base).ok_or(StrictParentError::Ineligible)?;
                match self.strict_obtain_mode(app,idx,&manifest,Some(base)).await{
                    Ok(raw)=>return self.selected_paged(&manifest,raw,bbox,selection,tile.z).await,
                    Err(StrictParentError::Dense)=>{},
                    Err(e)=>return Err(e),
                }
            }
            let splits=self.managed_splits(app,idx,tile,&key,bbox);
            let ready=splits.ready.iter().filter(|k|k.parent.z<tile.z).cloned().collect::<Vec<_>>();
            if let Some(result)=self.ready_strict_raw(&ready,bbox,selection).await{return result;}
            if let Some(result)=self.ready_paged(&ready,bbox,selection,tile.z).await{return result;}
            // Internal complete covering subdivisions only, never child SQL.
            for shard in splits.query.into_iter().filter(|k|k.parent.z<tile.z&&contains(k.bbox(),bbox)).take(3){
                let manifest=paged_manifest_key(&shard).ok_or(StrictParentError::Ineligible)?;
                match self.strict_obtain_mode(app,idx,&manifest,Some(&shard)).await{
                    Ok(raw)=>return self.selected_paged(&manifest,raw,bbox,selection,tile.z).await,
                    Err(StrictParentError::Dense)=>{},
                    Err(e)=>return Err(e),
                }
            }
            Err(StrictParentError::Dense)
        }.await;
        if result.is_ok(){self.strict_served.fetch_add(1,Ordering::Relaxed);}else{self.strict_failed.fetch_add(1,Ordering::Relaxed);}
        if strict_trace(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),layer=super::observability::safe_id(&app.layers[idx].cfg.id),tile_zoom=tile.z,elapsed_ms=super::observability::milliseconds(start.elapsed()),outcome=result.as_ref().err().map(|e|e.code()).unwrap_or("served_parent"),"strict_parent_result");}
        result
    }
    pub(super) async fn fetch(&self,app:&Shared,idx:usize,tile:Tile,bbox:[f64;4],selection:Option<&sources::ZoomSelection>)->Option<(GeoJson,Instant,Arc<Vec<u8>>)>{
        let c=self.config?.for_source(super::source_cache::managed_regional_source(&app.layers[idx]).is_some());
        let key=self.key(app,idx,tile)?;
        // Stock regional (or explicit strict) managed sources must start
        // their eligible lower-band work on the visible demand, not query
        // an exact child and then repeat a parent probe in the idle lane.
        // Explicit background policy and speculative requests stay read-only.
        let demand_managed=c.strict&&!c.strict_for(tile.z)&&key.name.ends_with(".managed.bin")&&!super::admission::is_prefetch();
        if (c.background&&!demand_managed)||super::admission::is_prefetch(){
            // Background-policy foreground and speculative PNG paths never
            // start additional speculative parent SQL. A ready raw
            // block can still answer the exact native membership query.
            if contains(key.bbox(),bbox){if let Some(block)=self.lookup(&key).await{if let Some(value)=self.selected(&key,block,bbox,selection,false){return Some(value);}}}
            let managed_splits=self.managed_splits(app,idx,tile,&key,bbox);
            if let (Some(value),_)=self.managed_ready(&managed_splits.ready,bbox,selection,true).await{return Some(value);}
            let split=self.split_key(app,idx,tile);
            if let Some(split)=split.as_ref().filter(|k|contains(k.bbox(),bbox)&&!managed_splits.ready.contains(k)){if let Some(block)=self.lookup(split).await{if let Some(value)=self.selected(split,block,bbox,selection,true){return Some(value);}}}
            if let Some(value)=self.reuse_regions(app,idx,c,tile,&key,split.as_ref(),bbox,selection).await{return Some(value);}
            self.foreground_exact_fallbacks.fetch_add(1,Ordering::Relaxed);self.fallback.fetch_add(1,Ordering::Relaxed);return None;
        }
        if key.name.ends_with(".managed.bin"){
            let covered=contains(key.bbox(),bbox);
            // Read a proof-complete persisted covering block before any new
            // speculative SQL. A ready shard with ambiguous membership
            // falls through to exact child SQL, never a partial union.
            let mut primary_complete=false;
            if covered{if let Some(block)=self.lookup(&key).await{primary_complete=true;if let Some(value)=self.selected(&key,block,bbox,selection,false){return Some(value);}}}
            let managed_splits=self.managed_splits(app,idx,tile,&key,bbox);
            let (ready,complete)=self.managed_ready(&managed_splits.ready,bbox,selection,true).await;
            if ready.is_some(){return ready;}
            let split=self.split_key(app,idx,tile);
            let demand_keys=if demand_managed{self.managed_demand_keys(app,idx,c,tile,&key,bbox)}else{Vec::new()};
            if demand_managed{
                let (ready,demand_complete)=self.managed_ready(&demand_keys,bbox,selection,true).await;
                if ready.is_some(){return ready;}
                if demand_complete{self.fallback.fetch_add(1,Ordering::Relaxed);return None;}
            }
            if let Some(value)=self.reuse_regions(app,idx,c,tile,&key,split.as_ref(),bbox,selection).await{return Some(value);}
            if complete||primary_complete{self.fallback.fetch_add(1,Ordering::Relaxed);return None;}
            if demand_managed{
                // One nearest covering configured parent, smallest eligible
                // halo. The existing native budget, cooldown and deadline
                // remain hard; no child SQL on the successful persisted path.
                if let Some(parent)=demand_keys.first(){
                    let deadline=(parent.parent.z<14).then(||tokio::time::Instant::now()+COARSE_PROBE_BUDGET);
                    if let Some(block)=self.probe(app,idx,parent,deadline).await{
                        let value=self.selected(parent,block,bbox,selection,parent!=&key);
                        if value.is_some(){tracing::debug!(target:super::observability::TARGET,request_id=super::observability::request_id(),parent_zoom=parent.parent.z,padding=parent.padding,"parent_demand_served");}
                        return value;
                    }
                }
                self.fallback.fetch_add(1,Ordering::Relaxed);return None;
            }
            if !covered&&managed_splits.query.is_empty(){self.uncovered_fallbacks.fetch_add(1,Ordering::Relaxed);self.fallback.fetch_add(1,Ordering::Relaxed);return None;}
            let deadline=(key.parent.z<14).then(||tokio::time::Instant::now()+COARSE_PROBE_BUDGET);
            if covered{if let Some(block)=self.probe(app,idx,&key,deadline).await{return self.selected(&key,block,bbox,selection,false);}}
            let reason=self.cooldown.lock().unwrap().get(&key);
            if !covered||matches!(reason,Some("feature_budget"|"unsupported_or_block_budget"|"prefetch_timeout"|"parent_probe_timeout")){
                let end=deadline.unwrap_or_else(||tokio::time::Instant::now()+COARSE_PROBE_BUDGET);
                for shard in managed_splits.query{
                    if tokio::time::Instant::now()>=end{break;}
                    if self.cooled(&shard)||self.density_rejected(&shard).await{continue;}
                    self.adaptive_loads.fetch_add(1,Ordering::Relaxed);
                    if let Some(block)=self.probe(app,idx,&shard,Some(end)).await{return self.selected(&shard,block,bbox,selection,true);}
                    break; // At most one new subdivision query in foreground.
                }
            }
            self.fallback.fetch_add(1,Ordering::Relaxed);return None;
        }
        if !c.multiband(){
            if !contains(key.bbox(),bbox){self.fallback.fetch_add(1,Ordering::Relaxed);return None;}
            return match self.obtain(app,idx,&key).await{
                Some(block)=>self.selected(&key,block,bbox,selection,false),
                None=>{self.fallback.fetch_add(1,Ordering::Relaxed);None}
            };
        }
        let covered=contains(key.bbox(),bbox);
        let split=self.split_key(app,idx,tile).filter(|k|contains(k.bbox(),bbox));
        // Prefer complete persisted coverage before any database probe,
        // including earlier configured bands and neighboring proven halos.
        // A missing/uncovered current band is not evidence that an older
        // covering ancestor is absent.
        if covered{if let Some(block)=self.lookup(&key).await{return self.selected(&key,block,bbox,selection,false);}}
        if let Some(split)=&split{if let Some(block)=self.lookup(split).await{return self.selected(split,block,bbox,selection,true);}}
        if let Some(value)=self.reuse_regions(app,idx,c,tile,&key,split.as_ref(),bbox,selection).await{return Some(value);}
        if !covered&&split.is_none(){
            self.uncovered_fallbacks.fetch_add(1,Ordering::Relaxed);self.fallback.fetch_add(1,Ordering::Relaxed);return None;
        }
        let deadline=(key.parent.z<14).then(||tokio::time::Instant::now()+COARSE_PROBE_BUDGET);
        if covered{
            if let Some(block)=self.probe(app,idx,&key,deadline).await{return self.selected(&key,block,bbox,selection,false);}
        }
        // At most one additional bounded probe, only for density/unsupported
        // raw block or previously rejected coarse preparation. Never spend a
        // second live DB timeout on unavailable connections or exact-query
        // errors. A local topology ambiguity still uses exact child SQL.
        let reason=self.cooldown.lock().unwrap().get(&key);
        let may_split=!covered||matches!(reason,Some("feature_budget"|"unsupported_or_block_budget"|"prefetch_timeout"|"parent_probe_timeout"));
        if may_split{
            if let Some(split)=split{
                let end=deadline.unwrap_or_else(||tokio::time::Instant::now()+COARSE_PROBE_BUDGET);
                if tokio::time::Instant::now()<end{
                    self.adaptive_loads.fetch_add(1,Ordering::Relaxed);
                    if let Some(block)=self.probe(app,idx,&split,Some(end)).await{return self.selected(&split,block,bbox,selection,true);}
                }
            }
        }
        self.fallback.fetch_add(1,Ordering::Relaxed);None
    }
    /// Queue the most recent visible regions after successful foreground
    /// paint (including PNG hits). No admission lease or SQL on this path.
    pub(super) fn schedule_background(app:&Shared,tile:Tile){
        let parent=&app.source_cache.parent;let Some(c)=parent.config.filter(|c|c.background)else{return};
        if tile.is_metatile()||!super::admission::is_interactive_render()||!parent.affects_render(app){return;}
        if !app.layers.iter().any(|l|l.cfg.visible&&l.cfg.opacity>0.&&l.dsn.is_some()&&(super::source_cache::managed_regional_source(l).is_none()||super::source_cache::managed_regional_generation(l).is_some())){return;}
        let Some(band)=c.requested_start(tile.z).and_then(|z|ancestor(tile,z))else{return};
        let owner=Arc::as_ptr(app) as usize;
        let current=parent.coverage_owner.load(Ordering::Relaxed);
        if current!=0&&current!=owner{return;}
        *parent.background_target.lock().unwrap()=Some((owner,band));
        let mut queue=background_queue().lock().unwrap();
        for region in c.viewport(tile){
            let ancestor_only=region!=band;
            let demand=BackgroundDemand{
                app:Arc::downgrade(app),band:region,ancestor_only,
                tile:if ancestor_only{region}else{tile},requested:Instant::now(),
                attempts:0,visited:HashSet::new(),exact_attempts:0,exact_visited:HashSet::new(),
            };
            let(merged,dropped)=queue.offer(demand);
            parent.background_enqueued.fetch_add(1,Ordering::Relaxed);
            if merged{parent.background_coalesced.fetch_add(1,Ordering::Relaxed);}
            if dropped{parent.background_evicted.fetch_add(1,Ordering::Relaxed);}
        }
        if queue.running{return;}queue.running=true;queue.generation=queue.generation.wrapping_add(1);let generation=queue.generation;drop(queue);
        tokio::spawn(Self::drain_background(BackgroundWorkerGuard(generation)));
    }
    async fn drain_background(_worker:BackgroundWorkerGuard){
        loop{
            // Wait for a continuous quiet period; do not throw away the
            // last visible tile merely because other viewport tiles render.
            let mut idle_since=None;
            loop{
                {let mut queue=background_queue().lock().unwrap();queue.pending.retain(|d|!d.expired());
                if queue.pending.is_empty(){queue.running=false;return;}}
                if super::admission::background_idle(){
                    if idle_since.get_or_insert_with(Instant::now).elapsed()>=BACKGROUND_IDLE_GRACE{break;}
                }else{idle_since=None;}
                tokio::time::sleep(BACKGROUND_POLL).await;
            }
            let Some(mut demand)=background_queue().lock().unwrap().pending.pop_back()else{continue;};
            if demand.expired(){continue;}
            let Some(app)=demand.app.upgrade()else{continue;};let parent=&app.source_cache.parent;
            let Some(c)=parent.config.filter(|c|c.background)else{continue;};
            let step=parent.background_step(&app,c,&mut demand).await;
            if step==BackgroundStep::Done{parent.background_drained.fetch_add(1,Ordering::Relaxed);continue;}
            background_queue().lock().unwrap().resume(demand);
        }
    }
    /// Only activity on a previously viewed detailed managed band can
    /// admit sibling shards. A failed coarse range is never marked ready
    /// by its children; the actual child read still proves full native BBOX
    /// membership and falls back to exact SQL when a shard is incomplete.
    async fn descendant_candidate(&self,app:&Shared,idx:usize,coarse:&Key,target:Tile,c:Settings,visited:&mut HashSet<Key>)->Option<Key>{
        if coarse.parent.z<DESCENDANT_MIN_ZOOM||coarse.simplification.is_some()||!coarse.name.ends_with(".managed.bin"){return None;}
        let children=descendant_tiles(coarse.parent,target,c.max);
        // If a full immediate child also rejects, first try a smaller halo
        // on the SAME ancestor core. One proven volume may replace all
        // deeper full-halo queries. Ordinary sparse child paths stay intact.
        let mut dense_child=false;
        for child in &children{
            if !super::admission::background_idle(){return None;}
            let key=self.descendant_key(app,idx,coarse,*child)?;
            let reason=self.cooldown.lock().unwrap().get(&key);
            if matches!(reason,Some("feature_budget"|"unsupported_or_block_budget"))||self.density_rejected(&key).await{dense_child=true;break;}
        }
        let mut compact=None;
        if dense_child{
            for padding in COMPACT_HALOS{
                if !super::admission::background_idle(){return None;}
                let key=self.descendant_key_with_padding(app,idx,coarse,coarse.parent,padding)?;
                if self.lookup(&key).await.is_some(){compact=Some(key);break;}
                if visited.contains(&key)||self.cooled(&key)||self.density_rejected(&key).await{continue;}
                return Some(key);
            }
        }
        let mut pending=VecDeque::from(children);
        for _ in 0..DESCENDANT_INSPECTIONS{
            if !super::admission::background_idle(){return None;}
            let key=self.descendant_key(app,idx,coarse,pending.pop_front()?)?;
            // Check the durable density ledger before interpreting visited:
            // a previously rejected child can itself need subdivision.
            let reason=self.cooldown.lock().unwrap().get(&key);
            if matches!(reason,Some("feature_budget"|"unsupported_or_block_budget"))||self.density_rejected(&key).await{
                let next=descendant_tiles(key.parent,target,c.max);
                // All further cores lie in these immediate children, whose
                // full native halos conservatively contain their descendants.
                // Never skip an uncovered child or admit a union.
                if compact.as_ref().is_none_or(|anchor|!next.iter().all(|tile|contains(anchor.bbox(),tile.lonlat_bounds(PADDING)))){pending.extend(next);}
                continue;
            }
            if visited.contains(&key)||self.cooled(&key){continue;}
            if self.lookup(&key).await.is_some(){
                // Remember only bounded positive probes in this idle demand.
                if visited.len()<DESCENDANT_INSPECTIONS{visited.insert(key);}
                continue;
            }
            return Some(key);
        }
        None
    }
    fn descendant_key(&self,app:&Shared,idx:usize,coarse:&Key,parent:Tile)->Option<Key>{
        self.descendant_key_with_padding(app,idx,coarse,parent,PADDING as u16)
    }
    fn descendant_key_with_padding(&self,app:&Shared,idx:usize,coarse:&Key,parent:Tile,padding:u16)->Option<Key>{
        let identity=app.source_identities[idx]?;let epoch=app.source_cache.source_epoch();
        let mut name=parent_vector_disk::block_name_variant(&coarse.prefix,&identity.filter,&epoch,coarse.revision,parent,padding,None);
        name.truncate(name.len()-4);name.push_str(".managed.bin");
        Some(Key{prefix:coarse.prefix.clone(),name,revision:coarse.revision,parent,padding,simplification:None})
    }
    /// A rejected immediate child's native volume itself may be too dense
    /// for the parent-row cap. Deeper sibling shards cannot answer that
    /// larger BBOX. Warm its exact saved composite raw result instead.
    /// No union, truncation, new source query contract or fake coverage.
    async fn exact_child_candidate(&self,app:&Shared,idx:usize,coarse:&Key,target:Tile,c:Settings,visited:&mut HashSet<String>)->Option<(Tile,ExactTicket)>{
        if !self.exact_enabled()||coarse.parent.z<DESCENDANT_MIN_ZOOM||coarse.simplification.is_some()||!coarse.name.ends_with(".managed.bin"){return None;}
        for child in descendant_tiles(coarse.parent,target,c.max){
            if !super::admission::background_idle(){return None;}
            let key=self.descendant_key(app,idx,coarse,child)?;
            let reason=self.cooldown.lock().unwrap().get(&key);
            if !matches!(reason,Some("feature_budget"|"unsupported_or_block_budget"))&&!self.density_rejected(&key).await{continue;}
            let Some(ticket)=super::source_cache::saved_exact_warm_ticket(app,idx,child)else{continue;};
            if visited.contains(&ticket.name){continue;}
            if self.exact_lookup(app,idx,&ticket).await.is_some(){
                if visited.len()<BACKGROUND_EXACT_ATTEMPTS*4{visited.insert(ticket.name);}
                continue;
            }
            return Some((child,ticket));
        }
        None
    }
    async fn background_step(&self,app:&Shared,c:Settings,demand:&mut BackgroundDemand)->BackgroundStep{
        if !super::admission::background_idle(){return BackgroundStep::Retry;}
        let band=demand.band;let tile=demand.tile;let owner=Arc::as_ptr(app) as usize;
        let previous={let plan=self.coverage.lock().unwrap();let current=self.coverage_owner.load(Ordering::Relaxed);if current!=0&&current!=owner{return BackgroundStep::Done;}if current==0{self.coverage_owner.store(owner,Ordering::Relaxed);}plan.clone().filter(|p|p.tile==band)};
        let rows=self.planned_rows(app,band,c,previous.as_ref());
        // Older recently viewed regions still fill on disk, but cannot
        // replace the latest interactive band's readiness in the UI.
        {let target=self.background_target.lock().unwrap();if *target==Some((owner,band)){
            let mut plan=self.coverage.lock().unwrap();if self.coverage_owner.load(Ordering::Relaxed)!=owner{return BackgroundStep::Done;}*plan=Some(Coverage{tile:band,rows:rows.iter().map(|(_,r)|r.clone()).collect(),at:Instant::now()});
        }}
        if rows.is_empty(){return BackgroundStep::Done;}
        let start=self.cursor.lock().unwrap().get(&band).copied().unwrap_or(0)%rows.len();let mut seen=HashSet::new();
        for off in 0..rows.len(){let pos=(start+off)%rows.len();let(idx,row)=&rows[pos];
            if self.coverage_owner.load(Ordering::Relaxed)!=owner{return BackgroundStep::Done;}
            if !super::admission::background_idle(){return BackgroundStep::Retry;}
            let Some(coarse)=row.key.as_ref()else{continue;};
            let candidate=if demand.ancestor_only{
                // One bounded managed volume per signature. Refinements
                // and exact children require actual demand in this band.
                if !coarse.name.ends_with(".managed.bin")||row.status=="ready"{continue;}
                // Match the exact foreground halo at regional scales. Keep
                // overview probes bounded even for very wide styles.
                if c.strict&&band.z>=8{
                    let requested=super::source_cache::saved_composite_bbox(&app.layers[*idx].cfg.style,band);
                    let keys=self.managed_demand_keys(app,*idx,c,band,coarse,requested);
                    let Some(key)=keys.first().filter(|k|k.parent==band)else{continue;};
                    if self.managed_ready(&keys,requested,None,false).await.1{continue;}
                    key.clone()
                }else{
                    if self.lookup(coarse).await.is_some(){continue;}
                    coarse.clone()
                }
            }else if c.strict&&band.z==c.strict_anchor&&coarse.name.ends_with(".managed.bin"){
                // Only a same-anchor volume can satisfy future strict children.
                // Keep speculative work out of the dense recovery path.
                if row.status=="ready"||self.lookup(coarse).await.is_some()||self.density_rejected(coarse).await{continue;}
                // Foreground strict and latent idle sources share the same
                // canonical durable paged identity and the same join lock.
                // A verified manifest (including zero pages) is sufficient
                // to suppress speculative duplicate SQL, not to serve pixels:
                // actual selection still validates every relevant page.
                let Some(manifest)=paged_manifest_key(coarse)else{continue;};
                if self.lookup(&manifest).await.is_some_and(|raw|parse_paged_manifest(&raw).is_some())||self.cooled(&manifest)||self.density_rejected(&manifest).await{continue;}
                coarse.clone()
            }else if coarse.name.ends_with(".managed.bin"){
                let bbox=tile.lonlat_bounds(PADDING);let covered=contains(coarse.bbox(),bbox);
                if row.status=="ready"&&covered{continue;}
                // A lower managed foreground demand may have persisted a
                // wider same-band or earlier complete covering parent.
                // Do not schedule a redundant canonical probe for that exact
                // viewport. This is coverage-only, not a new ready row.
                if c.strict&&!c.strict_for(tile.z){
                    let requested=super::source_cache::saved_composite_bbox(&app.layers[*idx].cfg.style,tile);
                    let keys=self.managed_demand_keys(app,*idx,c,tile,coarse,requested);
                    if self.managed_ready(&keys,requested,None,false).await.1{continue;}
                }
                // Earlier detailed bands can already cover the entire
                // current parent including its halo. Avoid a redundant
                // speculative query; this is not a new complete row.
                if band.z>=DESCENDANT_MIN_ZOOM&&coarse.simplification.is_none(){
                    if let Some(keys)=self.reusable_region_candidates(app,*idx,c,band,coarse,None,coarse.bbox()){
                        let keys=keys.into_iter().map(|(k,_,_)|k).collect::<Vec<_>>();
                        if self.managed_ready(&keys,coarse.bbox(),None,false).await.1{continue;}
                    }
                }
                let splits=self.managed_splits(app,*idx,tile,coarse,bbox);
                let mut ready=self.managed_ready(&splits.ready,bbox,None,false).await.1;
                if !ready&&band.z>=DESCENDANT_MIN_ZOOM{
                    if let Some(keys)=self.reusable_region_candidates(app,*idx,c,tile,coarse,None,bbox){
                        let keys=keys.into_iter().map(|(k,_,_)|k).collect::<Vec<_>>();
                        // A verified covering compact/earlier raw block
                        // avoids redundant target-path SQL. Continue sibling
                        // planning if the coarse volume itself is dense.
                        ready=self.managed_ready(&keys,bbox,None,false).await.1;
                    }
                }
                let reason=self.cooldown.lock().unwrap().get(coarse);
                let dense=matches!(reason,Some("feature_budget"|"unsupported_or_block_budget"))||self.density_rejected(coarse).await;
                if dense&&!(c.strict&&band.z==c.strict_anchor)&&demand.exact_attempts<BACKGROUND_EXACT_ATTEMPTS{
                    if let Some((child,ticket))=self.exact_child_candidate(app,*idx,coarse,tile,c,&mut demand.exact_visited).await{
                        if !super::admission::background_idle(){return BackgroundStep::Retry;}
                        let Ok(_permit)=app.permits.clone().try_acquire_owned()else{return BackgroundStep::Retry;};
                        demand.exact_attempts+=1;self.background_exact_started.fetch_add(1,Ordering::Relaxed);
                        self.cursor.lock().unwrap().put(band,pos+1);
                        let result=tokio::select!{biased;
                            _=async{loop{if !super::admission::background_idle(){break;}tokio::time::sleep(BACKGROUND_POLL).await;}}=>None,
                            result=tokio::time::timeout(BACKGROUND_ONE,async{super::source_cache::warm_saved_exact(app,*idx,child).await&&self.exact_lookup(app,*idx,&ticket).await.is_some()})=>Some(result),
                        };
                        let outcome=match result{
                            Some(Ok(true))=>{self.background_exact_completed.fetch_add(1,Ordering::Relaxed);demand.exact_visited.insert(ticket.name);"ready"},
                            Some(_)=>{demand.exact_visited.insert(ticket.name);"unproven"},
                            None=>{self.background_preempted.fetch_add(1,Ordering::Relaxed);"preempted"},
                        };
                        self.background_exact_finished.fetch_add(1,Ordering::Relaxed);
                        tracing::debug!(target:super::observability::TARGET,layer=super::observability::safe_id(&app.layers[*idx].cfg.id),child_zoom=child.z,child_x=child.x,child_y=child.y,outcome,"parent_background_exact_attempt");
                        return BackgroundStep::Attempted;
                    }
                    if !super::admission::background_idle(){return BackgroundStep::Retry;}
                }
                if demand.attempts>=BACKGROUND_ATTEMPTS{continue;}
                if dense||(!covered&&!splits.query.is_empty()){
                    let mut candidate=None;
                    if !ready{
                        for shard in splits.query{if demand.visited.contains(&shard)||self.cooled(&shard)||self.density_rejected(&shard).await{continue;}candidate=Some(shard);break;}
                    }
                    // A z14 seed does not yet have a particular requested
                    // child. Progressively warm each quadrant instead of
                    // silently ending the dense source's idle work.
                    if candidate.is_none()&&dense&&!(c.strict&&band.z==c.strict_anchor){
                        candidate=self.descendant_candidate(app,*idx,coarse,tile,c,&mut demand.visited).await;
                        if !super::admission::background_idle(){return BackgroundStep::Retry;}
                    }
                    let Some(shard)=candidate else{continue;};shard
                }else if row.status=="ready"||ready{continue;}else{coarse.clone()}
            }else if row.status=="ready"{continue;}else if let Some(reason)=self.cooldown.lock().unwrap().get(coarse){
                if !c.multiband()||!matches!(reason,"feature_budget"|"unsupported_or_block_budget"){continue;}let Some(split)=self.split_key(app,*idx,tile)else{continue;};split
            }else{coarse.clone()};
            if demand.attempts>=BACKGROUND_ATTEMPTS||demand.visited.contains(&candidate)||!seen.insert(candidate.clone())||self.cooled(&candidate){continue;}
            let Ok(_permit)=app.permits.clone().try_acquire_owned()else{return BackgroundStep::Retry;};
            self.cursor.lock().unwrap().put(band,pos+1);
            self.background_started.fetch_add(1,Ordering::Relaxed);demand.attempts+=1;
            let started=Instant::now();
            // Foreground preempts in at most one poll interval. No speculative
            // output becomes ready until the disk write and revision fence pass.
            let manifest=if c.strict&&band.z==c.strict_anchor&&candidate.parent.z==c.strict_anchor&&candidate.name.ends_with(".managed.bin")&&candidate.simplification.is_none(){paged_manifest_key(&candidate)}else{None};
            let result=tokio::select!{biased;
                _=async{loop{if !super::admission::background_idle(){break;}tokio::time::sleep(BACKGROUND_POLL).await;}}=>None,
                result=tokio::time::timeout(BACKGROUND_ONE,async{if let Some(key)=&manifest{self.obtain_paged(app,*idx,&candidate,key).await}else{self.obtain(app,*idx,&candidate).await}})=>Some(result),
            };
            let outcome=match result{
                Some(Ok(Some(block)))=>{self.ready(manifest.as_ref().unwrap_or(&candidate),&block,None);self.background_completed.fetch_add(1,Ordering::Relaxed);demand.visited.insert(candidate.clone());"ready"},
                Some(Ok(None))=>{demand.visited.insert(candidate.clone());"rejected"},
                Some(Err(_))=>{if manifest.is_none(){self.reject(&candidate,"prefetch_timeout");}demand.visited.insert(candidate.clone());"timeout"},
                None=>{self.background_skipped.fetch_add(1,Ordering::Relaxed);self.background_preempted.fetch_add(1,Ordering::Relaxed);"preempted"},
            };
            self.background_finished.fetch_add(1,Ordering::Relaxed);
            tracing::debug!(target:super::observability::TARGET,layer=super::observability::safe_id(&app.layers[*idx].cfg.id),parent_zoom=candidate.parent.z,parent_x=candidate.parent.x,parent_y=candidate.parent.y,padding=candidate.padding,outcome,duration_ms=super::observability::milliseconds(started.elapsed()),"parent_background_attempt");
            return BackgroundStep::Attempted;
        }
        BackgroundStep::Done
    }
    fn planned_rows(&self,app:&Shared,tile:Tile,c:Settings,previous:Option<&Coverage>)->Vec<(usize,CoverageRow)>{
        let mut rows=Vec::new();let Some(end)=c.end(tile.z)else{return rows;};for(idx,l)in app.layers.iter().enumerate(){
            // The raw managed identity includes the full inherited filter,
            // not style/zoom. At detailed scales it can safely serve later
            // bands too, so include newly visible source signatures now.
            // Never speculate on world-scale or mutable external sources.
            let layer_end=if c.background&&tile.z>=DESCENDANT_MIN_ZOOM&&l.cfg.postgis_simplify_m.is_none()&&self.disk.as_ref().is_some_and(|d|d.managed_unlimited())&&super::source_cache::managed_regional_generation(l).is_some(){c.max}else{end};
            if !l.cfg.visible||l.cfg.opacity<=0.||l.dsn.is_none()||!(tile.z..=layer_end).any(|z|z>=l.cfg.min_zoom&&z<=l.cfg.max_zoom&&l.cfg.scale_range().includes(super::scale_visibility::xyz(z))){continue;}
            let key=self.key(app,idx,tile);
            if key.is_none()&&super::source_cache::managed_regional_source(l).is_some()&&super::source_cache::managed_regional_generation(l).is_none(){
                rows.push((idx,CoverageRow{id:l.cfg.id.clone(),key:None,status:"unsupported",reason:Some("managed_attestation_missing"),source_ms:None}));continue;
            }
            let old=previous.and_then(|p|p.rows.iter().find(|r|r.id==l.cfg.id&&r.key==key));
            let row=if let Some(old)=old{let(status,reason)=self.live_row(old);CoverageRow{id:l.cfg.id.clone(),key:key.clone(),status,reason,source_ms:if status=="ready"{old.source_ms}else{None}}}else{CoverageRow{id:l.cfg.id.clone(),status:if key.is_some(){"pending"}else{"unsupported"},key:key.clone(),reason:if key.is_some(){None}else{Some("unsupported_or_disk_unavailable")},source_ms:None}};
            rows.push((idx,row));
        }rows
    }
    /// A saved paint revision keeps raw block identities; a new filter/source,
    /// zoom eligibility or layer tree changes only the coverage plan. Older
    /// in-flight snapshots may finish data reads but cannot replace the UI's
    /// coverage plan with their obsolete layer list.
    pub(super) fn reconcile(&self,app:&Shared){let Some(c)=self.config else{return};let owner=Arc::as_ptr(app) as usize;
        let previous={let plan=self.coverage.lock().unwrap();self.coverage_owner.store(owner,Ordering::Relaxed);plan.clone()};
        if let Some(previous)=previous{let tile=previous.tile;let rows=self.planned_rows(app,tile,c,Some(&previous)).into_iter().map(|(_,r)|r).collect();let mut plan=self.coverage.lock().unwrap();if self.coverage_owner.load(Ordering::Relaxed)==owner{*plan=Some(Coverage{tile,rows,at:Instant::now()});}}
    }
    // Record ALL eligible layers. Eight distinct deferred source attempts per
    // parent render, even if an active enabled layer was not in the paint list.
    // A round-robin cursor advances before awaiting each bounded request, so
    // dense/unavailable/slow layers cannot starve the rest of the plan.
    pub(super) async fn prefetch(&self,app:&Shared,tile:Tile,scheduled:&[(usize,i32)]){
        let Some(c)=self.config else{return};if c.background||!c.is_start(tile.z)||tile.is_metatile(){return;}
        let owner=Arc::as_ptr(app) as usize;let previous={let plan=self.coverage.lock().unwrap();let current=self.coverage_owner.load(Ordering::Relaxed);if current!=0&&current!=owner{return;}if current==0{self.coverage_owner.store(owner,Ordering::Relaxed);}plan.clone().filter(|p|p.tile==tile)};
        let deadline=tokio::time::Instant::now()+PREFETCH_BUDGET;
        let active_keys:HashSet<Key>=scheduled.iter().filter_map(|(idx,_)|self.key(app,*idx,tile)).collect();
        let mut rows=Vec::new();let mut deferred=Vec::new();let mut seen=HashSet::new();
        for(idx,row)in self.planned_rows(app,tile,c,previous.as_ref()){
            if let Some(k)=&row.key{if !active_keys.contains(k)&&row.status!="ready"&&seen.insert(k.clone()){deferred.push((idx,k.clone()));}}
            rows.push(row);
        }
        {let mut plan=self.coverage.lock().unwrap();if self.coverage_owner.load(Ordering::Relaxed)!=owner{return;}*plan=Some(Coverage{tile,rows,at:Instant::now()});}
        if deferred.is_empty(){return;}
        // Cursor is a position in the current remaining ordered list. Changes
        // to the list are harmless; modulo prevents out-of-range positions.
        let start=self.cursor.lock().unwrap().get(&tile).copied().unwrap_or(0)%deferred.len();let mut attempted=0;
        for off in 0..deferred.len(){let pos=(start+off)%deferred.len();let(idx,key)=&deferred[pos];
            if tokio::time::Instant::now()>=deadline||self.coverage_owner.load(Ordering::Relaxed)!=owner{break;}
            let Ok(existing)=tokio::time::timeout_at(deadline,self.lookup(key)).await else{break;};if let Some(b)=existing{self.ready(key,&b,None);continue;}
            if self.cooled(key){continue;}if attempted>=8{break;}attempted+=1;
            self.cursor.lock().unwrap().put(tile,pos+1);
            let one=deadline.min(tokio::time::Instant::now()+PREFETCH_ONE);
            let outcome=tokio::time::timeout_at(one,async{
                let _permit=app.permits.clone().acquire_owned().await.ok()?;self.prefetch.fetch_add(1,Ordering::Relaxed);self.obtain(app,*idx,key).await
            }).await;
            match outcome{Ok(Some(b))=>{self.ready(key,&b,None);},Ok(None)=>{},Err(_)=>self.reject(key,"prefetch_timeout")}
        }
    }
}
#[cfg(test)]mod coverage_tests{
    use super::*;
    fn block()->Arc<Vec<u8>>{let mut b=parent_vector_disk::now_ms().unwrap().to_le_bytes().to_vec();b.extend([1,0,0,0,0]);Arc::new(b)}
    fn key(prefix:String,filter:u8,revision:u64,tile:Tile)->Key{let name=parent_vector_disk::block_name(&prefix,&[filter;32],&[3;32],revision,tile);Key{prefix,name,revision,parent:tile,padding:PADDING as u16,simplification:None}}
    #[cfg(feature="packed-parent-cache")]
    #[test]fn experimental_packed_native_subset_exact_and_corruption_fails_closed(){
        use std::{fs::File,io::Write};
        let j:GeoJson=serde_json::from_value(serde_json::json!({"type":"FeatureCollection","features":[
            {"type":"Feature","geometry":{"type":"Point","coordinates":[0.125,0.25]},"properties":{"name":"Лес","rank":9,"nested":{"a":true,"b":null},"float":0.8125},"_native_bounds":[0.125,0.25,0.125,0.25],"_native_valid":true,"_native_ewkb":null},
            {"type":"Feature","geometry":{"type":"Point","coordinates":[2.0,2.0]},"properties":{"name":"other","rank":2},"_native_bounds":[2.0,2.0,2.0,2.0],"_native_valid":true,"_native_ewkb":null}
        ]})).unwrap();
        let data=sources::PostgisTileData{geojson:j,bytes:Vec::new(),native_srid:4326,native_geos:None,cacheable:true,large_budget:None};
        let ms=parent_vector_disk::now_ms().unwrap();
        let original=build(data,ms).unwrap();
        let name="packed-fixture";let identity=[99;32];
        let packed=super::super::parent_packed::encode(name,identity,&original).unwrap();
        let dir=tempfile::tempdir().unwrap();let path=dir.path().join("packed");
        let write=|v:&[u8]|{let mut f=File::create(&path).unwrap();f.write_all(&[0;32]).unwrap();f.write_all(v).unwrap();};
        write(&packed);
        for (bounds,complete) in [([-0.5,-0.5,0.5,0.5],false),([-5.0,-5.0,5.0,5.0],true),([10.0,10.0,11.0,11.0],false)]{
            let got=super::super::parent_packed::subset(File::open(&path).unwrap(),packed.len()as u64+32,name,identity,ms,bounds,complete).unwrap();
            let a=read(&original[8..],bounds,complete,None).unwrap();
            let b=read(&got.raw[8..],bounds,complete,None).unwrap();
            assert_eq!(serde_json::to_vec(&a.0).unwrap(),serde_json::to_vec(&b.0).unwrap());assert_eq!(a.1,b.1);
        }
        let bounds=[-0.5,-0.5,0.5,0.5];
        assert!(super::super::parent_packed::subset(File::open(&path).unwrap(),packed.len()as u64+32,name,[0;32],ms,bounds,false).is_err());
        let mut bad=packed.clone();bad[64]^=1;write(&bad);
        assert!(super::super::parent_packed::subset(File::open(&path).unwrap(),bad.len()as u64+32,name,identity,ms,bounds,false).is_err());
        let mut bad=packed.clone();let n=u64::from_le_bytes(bad[24..32].try_into().unwrap())as usize;let first=bad.len()-n;bad[first]^=1;write(&bad);
        assert!(super::super::parent_packed::subset(File::open(&path).unwrap(),bad.len()as u64+32,name,identity,ms,bounds,false).is_err());
    }
    #[test]
    fn stored_canonical_rows_keep_typed_keys_duplicates_and_exact_order(){
        let bbox=[-1.,-1.,1.,1.];
        let point=|label:&str,x:f64|->Feature{
            serde_json::from_value(serde_json::json!({"type":"Feature","properties":{"label":label,"integer":42,"real":1.25,"enabled":true,"nested":{"a":[null,"Русский"]}},"geometry":{"type":"Point","coordinates":[x,0.123456789]},"_native_bounds":[x,0.123456789,x,0.123456789],"_native_valid":true,"_native_ewkb":null})).unwrap()
        };
        let features=vec![point("z",0.125),point("a",0.375),point("a",0.375)];
        let mut canonical=features.iter().cloned().map(|mut f|{f.foreign_members=None;feature_bytes(&f)}).collect::<Vec<_>>();
        canonical.sort();
        let data=sources::PostgisTileData{geojson:GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features,foreign_members:None}),bytes:Vec::new(),native_srid:4326,native_geos:None,cacheable:true,large_budget:None};
        let raw=build(data,1).unwrap();
        let (mut selected,_)=read_rows(&raw[8..],bbox,false,None).unwrap();
        assert_eq!(selected.len(),3);
        for (encoded,feature) in &selected{assert_eq!(*encoded,feature_bytes(feature).as_slice());}
        selected.sort_unstable_by(|a,b|a.0.cmp(b.0));
        assert_eq!(selected.iter().map(|(encoded,_)|encoded.to_vec()).collect::<Vec<_>>(),canonical);
        let (ordinary,_)=read(&raw[8..],bbox,false,None).unwrap();
        let GeoJson::FeatureCollection(ordinary)=ordinary else{panic!()};
        assert_eq!(ordinary.features.iter().map(feature_bytes).collect::<Vec<_>>(),canonical);
    }
    #[tokio::test]
    async fn paged_parent_requires_final_manifest_and_preserves_duplicate_rows_and_digest(){
        let dir=tempfile::tempdir().unwrap();let disk=ParentDisk::test_open(dir.path().join("pages"),u64::MAX,Duration::from_secs(30));
        let c=ParentCache::new(CacheBudget::new(16*MIB),Some(Settings::parse("14",22,Duration::from_secs(30)).unwrap()),Some(disk.clone()),None);
        let tile=Tile::new(14,9904,5245).unwrap();let prefix=parent_vector_disk::source_prefix(Some("pages"),&[93;32]);
        let mut base=key(prefix.clone(),1,0,tile);base.name.truncate(base.name.len()-4);base.name.push_str(".managed.bin");
        let manifest=paged_manifest_key(&base).unwrap();let bbox=tile.lonlat_bounds(0.);
        let xy=[(bbox[0]+bbox[2])/2.,(bbox[1]+bbox[3])/2.];let at=parent_vector_disk::now_ms().unwrap();
        let data=|label:&str|sources::PostgisTileData{
            geojson:GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:vec![serde_json::from_value(serde_json::json!({"type":"Feature","properties":{"label":label},"geometry":{"type":"Point","coordinates":xy},"_native_bounds":[xy[0],xy[1],xy[0],xy[1]],"_native_valid":true,"_native_ewkb":null})).unwrap()],foreign_members:None}),
            bytes:Vec::new(),native_srid:4326,native_geos:None,cacheable:true,large_budget:None
        };
        let raw=Arc::new(build(data("same"),at).unwrap());let(tag,entry)=page_entry(&raw).unwrap();
        for i in 0..2{let page=parent_vector_disk::page_payload_name(&prefix,&manifest.name,i).unwrap();assert!(disk.store(prefix.clone(),0,page,raw.clone()).await);}
        // Two synced ordinal pages alone must not be visible.
        assert!(c.ready_paged(&[base.clone()],bbox,None,20).await.is_none());
        let mut published=at.to_le_bytes().to_vec();published.extend(PAGED_MAGIC);published.extend(serde_json::to_vec(&PagedManifest{tag,pages:vec![entry.clone(),entry]}).unwrap());
        let published=Arc::new(published);assert!(disk.store(prefix.clone(),0,manifest.name.clone(),published.clone()).await);
        let(j,_,_,_)=c.ready_paged(&[base],bbox,None,20).await.unwrap().unwrap();let GeoJson::FeatureCollection(features)=j else{panic!()};assert_eq!(features.features.len(),2);assert_eq!(feature_bytes(&features.features[0]),feature_bytes(&features.features[1]));
        // A valid but replaced page under the same ordinal has a mismatched
        // manifest digest. Neither the old nor an incomplete union may serve.
        let page=parent_vector_disk::page_payload_name(&prefix,&manifest.name,0).unwrap();
        assert!(disk.store(prefix.clone(),0,page,Arc::new(build(data("replacement"),at).unwrap())).await);
        assert!(matches!(c.selected_paged(&manifest,published.clone(),bbox,None,20).await,Err(StrictParentError::Unavailable)));
        assert!(disk.refresh(prefix).await.is_ok());assert!(c.selected_paged(&manifest,published,bbox,None,20).await.is_err());
    }
    #[tokio::test]
    async fn committed_empty_paged_manifest_is_a_complete_durable_selection(){
        let dir=tempfile::tempdir().unwrap();
        let disk=ParentDisk::test_open(dir.path().join("empty-pages"),u64::MAX,Duration::from_secs(30));
        let c=ParentCache::new(CacheBudget::new(16*MIB),Some(Settings::parse("14",22,Duration::from_secs(30)).unwrap()),Some(disk.clone()),None);
        let tile=Tile::new(14,9904,5245).unwrap();let prefix=parent_vector_disk::source_prefix(Some("empty-pages"),&[95;32]);
        let mut base=key(prefix.clone(),1,0,tile);base.name.truncate(base.name.len()-4);base.name.push_str(".managed.bin");
        let manifest=paged_manifest_key(&base).unwrap();let bbox=tile.lonlat_bounds(0.);
        assert!(c.ready_paged(&[base.clone()],bbox,None,20).await.is_none());
        let mut bytes=parent_vector_disk::now_ms().unwrap().to_le_bytes().to_vec();bytes.extend(PAGED_MAGIC);
        bytes.extend(serde_json::to_vec(&PagedManifest{tag:2,pages:Vec::new()}).unwrap());
        assert!(parse_paged_manifest(&bytes).is_some());
        assert!(disk.store(prefix.clone(),0,manifest.name.clone(),Arc::new(bytes)).await);
        let(j,_,_,guard)=c.ready_paged(&[base],bbox,None,20).await.unwrap().unwrap();
        let GeoJson::FeatureCollection(features)=j else{panic!()};assert!(features.features.is_empty()&&guard.is_none());
    }
    #[tokio::test]
    async fn dense_paged_selection_preserves_all_rows_and_holds_native_reservation(){
        let dir=tempfile::tempdir().unwrap();
        let disk=ParentDisk::test_open(dir.path().join("dense-pages"),u64::MAX,Duration::from_secs(30));
        let c=ParentCache::new(CacheBudget::new(16*MIB),Some(Settings::parse("14",22,Duration::from_secs(30)).unwrap()),Some(disk.clone()),None);
        let tile=Tile::new(14,9904,5245).unwrap();let prefix=parent_vector_disk::source_prefix(Some("dense-pages"),&[94;32]);
        let mut base=key(prefix.clone(),1,0,tile);base.name.truncate(base.name.len()-4);base.name.push_str(".managed.bin");
        let manifest=paged_manifest_key(&base).unwrap();let bbox=tile.lonlat_bounds(0.);
        let xy=[(bbox[0]+bbox[2])/2.,(bbox[1]+bbox[3])/2.];let at=parent_vector_disk::now_ms().unwrap();
        let feature:Feature=serde_json::from_value(serde_json::json!({"type":"Feature","properties":{"label":"same"},"geometry":{"type":"Point","coordinates":xy},"_native_bounds":[xy[0],xy[1],xy[0],xy[1]],"_native_valid":true,"_native_ewkb":null})).unwrap();
        let data=sources::PostgisTileData{geojson:GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features:vec![feature;7001],foreign_members:None}),bytes:Vec::new(),native_srid:4326,native_geos:None,cacheable:true,large_budget:None};
        let raw=Arc::new(build(data,at).unwrap());let(tag,entry)=page_entry(&raw).unwrap();
        for i in 0..3{let page=parent_vector_disk::page_payload_name(&prefix,&manifest.name,i).unwrap();assert!(disk.store(prefix.clone(),0,page,raw.clone()).await);}
        let mut published=at.to_le_bytes().to_vec();published.extend(PAGED_MAGIC);published.extend(serde_json::to_vec(&PagedManifest{tag,pages:vec![entry.clone(),entry.clone(),entry]}).unwrap());
        let published=Arc::new(published);assert!(disk.store(prefix.clone(),0,manifest.name.clone(),published.clone()).await);
        let(j,_,_,guard)=c.selected_paged(&manifest,published,bbox,None,15).await.unwrap();
        assert!(guard.is_some(),"large child must carry reservation into native scene");
        let GeoJson::FeatureCollection(features)=j else{panic!()};assert_eq!(features.features.len(),21_003);
        assert!(features.features.iter().all(|f| f.properties.as_ref().and_then(|p|p.get("label")).and_then(|v|v.as_str())==Some("same")));
    }
    #[cfg(feature="packed-parent-cache")]
    #[test]
    fn packed_pages_are_only_for_selective_high_zoom_requests(){
        let page=PagedEntry{bounds:[0.,0.,100.,100.],rows:1,bytes:1024*1024,digest:[0;32]};
        let small=[10.,10.,11.,11.];
        for z in 0..20{assert!(!packed_page_worthwhile(&page,small,0.,z));}
        for z in 20..=22{assert!(packed_page_worthwhile(&page,small,0.,z));}
        assert!(!packed_page_worthwhile(&page,page.bounds,0.,22));
    }
    #[test]
    fn detailed_density_quadrants_are_distinct_bounded_and_cover_each_descendant(){
        let root=Tile::new(14,9904,5245).unwrap();
        let target=Tile::new(22,root.x*256+240,root.y*256+90).unwrap();
        let children=descendant_tiles(root,target,22);
        assert_eq!(children.len(),4);
        assert_eq!(children.iter().copied().collect::<HashSet<_>>().len(),4);
        assert_eq!(Some(children[0]),ancestor(target,15));
        for child in children{
            assert_eq!(ancestor(child,14),Some(root));
            for descendant in descendant_tiles(child,target,22){
                assert!(contains(child.lonlat_bounds(PADDING),descendant.lonlat_bounds(PADDING)));
            }
        }
        assert!(descendant_tiles(target,target,22).is_empty());
    }
    #[test]
    fn compact_halo_covers_every_z_plus_two_core_and_is_addressable(){
        let root=Tile::new(14,9904,5245).unwrap();
        let settings=Settings::parse("14,18",22,Duration::from_secs(300)).unwrap();
        for child in descendant_tiles(root,root,22){
            for tile in descendant_tiles(child,child,22){
                let bbox=tile.lonlat_bounds(PADDING);
                assert!(contains(root.lonlat_bounds(384.),bbox));
                let primary=Key{prefix:"test".into(),name:"current.managed.bin".into(),revision:0,parent:root,padding:1200,simplification:None};
                assert!(region_tiles(settings,tile,&primary,None,bbox).iter().any(|(t,p,_,_)|*t==root&&*p==384));
                for z in [18,22]{
                    let later=Tile::new(z,tile.x<<(z-tile.z),tile.y<<(z-tile.z)).unwrap();
                    let primary=Key{prefix:"test".into(),name:"current.managed.bin".into(),revision:0,parent:ancestor(later,18).unwrap(),padding:1200,simplification:None};
                    assert!(region_tiles(settings,later,&primary,None,later.lonlat_bounds(PADDING)).iter().any(|(t,p,_,_)|*t==root&&*p==384));
                }
            }
        }
        // A z+1 edge does not fit the compact halo. Never treat it ready.
        let child=Tile::new(15,root.x*2,root.y*2).unwrap();
        assert!(!contains(root.lonlat_bounds(384.),child.lonlat_bounds(PADDING)));
    }
    #[test]
    fn managed_ancestor_variants_are_addressable_through_zoom22(){
        let c=Settings::parse("1,4,8,12,16,20",22,Duration::from_secs(300)).unwrap();
        let tile=Tile::new(22,2_535_000,1_341_000).unwrap();
        let primary=Key{prefix:"test".into(),name:"current.managed.bin".into(),revision:0,parent:ancestor(tile,20).unwrap(),padding:1200,simplification:None};
        let bbox=tile.lonlat_bounds(32.);
        let old=ancestor(tile,14).unwrap();
        let candidates=region_tiles(c,tile,&primary,None,bbox);
        assert!(candidates.iter().any(|(t,p,_,o)|*t==old&&*p==512&&*o==RegionOrigin::Ancestor));
        assert!(candidates.len()<=REGION_KEYS);
        assert!(candidates.iter().all(|(t,p,_,_)|contains(t.lonlat_bounds(f64::from(*p)),bbox)));
    }
    #[tokio::test]
    async fn ready_region_reuse_exact_native_cpu_and_durable_fence(){
        use map_tile_render_gpu::{geometry::{Scene,Style},gpu::{cpu,png}};
        let c=Settings::parse("14,16",20,Duration::from_secs(1)).unwrap();
        let tile=Tile::new(16,39620,20960).unwrap();
        let bounds=tile.lonlat_bounds(32.);
        let prefix=parent_vector_disk::source_prefix(Some("region-fixture"),&[7;32]);
        let make=|parent:Tile,padding:u16,filter:u8,revision:u64|Key{
            name:parent_vector_disk::block_name_variant(&prefix,&[filter;32],&[3;32],revision,parent,padding,None),
            prefix:prefix.clone(),parent,padding,revision,simplification:None
        };
        let current=make(tile,c.padding(16,false),2,0);
        let earlier=ancestor(tile,14).unwrap();
        let older=make(earlier,c.padding(14,false),2,0);
        let candidates=region_tiles(c,tile,&current,None,bounds);
        assert!(candidates.iter().any(|(t,p,_,o)|*t==earlier&&*p==older.padding&&*o==RegionOrigin::Ancestor));
        assert!(candidates.len()<=REGION_KEYS);
        assert!(candidates.iter().all(|(t,p,_,_)|contains(t.lonlat_bounds(f64::from(*p)),bounds)));
        let mut simplified=current.clone();simplified.simplification=Some(20f64.to_bits());
        assert!(!region_tiles(c,tile,&simplified,None,bounds).iter().any(|(_,_,_,o)|*o==RegionOrigin::Ancestor));
        let neighbor=Tile::new(14,earlier.x+1,earlier.y).unwrap();
        let neighbor_key=make(neighbor,c.padding(14,false),2,0);
        assert!(candidates.iter().any(|(t,p,_,_)|*t==neighbor&&*p==neighbor_key.padding));
        // Real renderer input: one ordinary point in the requested region,
        // one latent filtered point in it, and one outside the child BBOX.
        let [w,s,e,n]=tile.lonlat_bounds(0.);
        let center=[(w+e)/2.,(s+n)/2.];
        let outside=[older.bbox()[0]+1e-5,center[1]];
        assert!(outside[0]<bounds[0]);
        let point=|position:[f64;2],kind:&str|->Feature{
            serde_json::from_value(serde_json::json!({"type":"Feature","properties":{"kind":kind},"geometry":{"type":"Point","coordinates":position},"_native_bounds":[position[0],position[1],position[0],position[1]],"_native_valid":true,"_native_ewkb":null})).unwrap()
        };
        let inside=point(center,"shown");let latent=point([center[0]+(e-w)/8.,center[1]],"hidden");
        let collection=|features:Vec<Feature>|GeoJson::FeatureCollection(geojson::FeatureCollection{bbox:None,features,foreign_members:None});
        let native=collection(vec![inside.clone(),latent,point(outside,"shown")]);
        let data=sources::PostgisTileData{geojson:native,bytes:vec![],native_srid:4326,native_geos:None,cacheable:true,large_budget:None};
        let raw=Arc::new(build(data,parent_vector_disk::now_ms().unwrap()).unwrap());
        let root=tempfile::tempdir().unwrap();
        let disk=ParentDisk::test_open(root.path().join("parent"),32*MIB as u64,c.ttl);
        assert!(disk.store(older.prefix.clone(),older.revision,older.name.clone(),raw).await);
        assert!(disk.indexed_source(&prefix,0));drop(disk);
        // Cold restart: the index is reconstructed but no raw block is in RAM.
        let disk=ParentDisk::test_open(root.path().join("parent"),32*MIB as u64,c.ttl);
        let cache=ParentCache::new(CacheBudget::new(32*MIB),Some(c),Some(disk.clone()),None);
        assert_eq!(cache.stats()["ram_entries"],0);
        let selection=sources::ZoomSelection{field:"kind".into(),default:true,exceptions:vec!["hidden".into()]};
        let wrong=make(earlier,older.padding,9,0);
        let list=vec![(wrong,false,RegionOrigin::Ancestor),(older.clone(),false,RegionOrigin::Ancestor)];
        let began=Instant::now();
        let (actual,at,_)=cache.reuse_ready(&list,bounds,Some(&selection)).await.expect("cold persisted ancestor hit");
        let cold=began.elapsed();
        assert_eq!(cache.stats()["loads_started"],0,"no SQL/probe on reuse");
        assert_eq!(cache.stats()["ancestor_reuse_hits"],1);
        let mut expected=inside;expected.foreign_members=None;
        let oracle=collection(vec![expected]);
        assert_eq!(serde_json::to_value(&actual).unwrap(),serde_json::to_value(&oracle).unwrap());
        let style=Style{point:[0.8,0.2,0.1,1.],radius:7.,generalize:false,..Default::default()};
        let render=|json|png(&cpu(&Scene::new(json).unwrap().vertices(tile,&style).unwrap())).unwrap();
        assert_eq!(render(actual),render(oracle));
        let began=Instant::now();
        assert!(cache.reuse_ready(&list,bounds,Some(&selection)).await.is_some());
        let warm=began.elapsed();
        assert!(at.elapsed()<c.ttl&&cache.stats()["ram_hits"].as_u64().unwrap()>=1);
        let wrong_only=vec![(make(earlier,older.padding,9,0),false,RegionOrigin::Ancestor)];
        assert!(cache.reuse_ready(&wrong_only,bounds,None).await.is_none(),"different filter never aliases");
        // Even a still-reachable in-memory block may not outlive source TTL.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(cache.reuse_ready(&list,bounds,Some(&selection)).await.is_none());
        assert_eq!(cache.stats()["loads_started"],0);
        disk.refresh(prefix.clone()).await.unwrap();
        assert!(!disk.indexed_source(&prefix,0));
        assert!(cache.reuse_ready(&list,bounds,None).await.is_none());
        println!("READY REGION PASS: persisted earlier band cold {:.2}ms warm {:.2}ms, native PNG exact, no SQL; filtered, expired and invalidated entries rejected",cold.as_secs_f64()*1000.,warm.as_secs_f64()*1000.);
    }
    #[test]fn viewport_uses_visible_ancestors_only(){
        let mut c=Settings::parse("1,4,8,12,14,18",22,Duration::from_secs(300)).unwrap();
        c.strict=true;
        for z in [8,12,14,15,17,18,20,22]{
            let t=Tile::new(z,(1<<z)-1,0).unwrap();
            let bands=c.viewport(t).collect::<Vec<_>>();
            let expected=[1,4,8,12,14].into_iter().filter(|&v|v<=z)
                .map(|v|Tile::new(v,(1<<v)-1,0).unwrap()).collect::<Vec<_>>();
            assert_eq!(bands,expected);
        }
        c.strict=false;
        assert_eq!(c.viewport(Tile::new(22,0,0).unwrap()).last().unwrap().z,18);
    }
    #[test]fn multiband_identity_and_coverage(){
        let c=Settings::parse("1,4,8,12,14",20,Duration::from_secs(300)).unwrap();
        assert_eq!((c.start(1),c.end(1),c.start(7),c.end(7),c.start(13),c.end(13),c.start(20)),(Some(1),Some(3),Some(4),Some(7),Some(12),Some(13),Some(14)));
        assert_eq!(c.start(0),None);assert_eq!(c.start(21),None);
        for invalid in ["","1,","1,1","8,4","0","21"," 4","1, 4","4,22"]{assert!(Settings::parse(invalid,20,Duration::from_secs(300)).is_err(),"{invalid}");}
        assert_eq!((c.padding(1,false),c.padding(2,true),c.padding(4,true),c.padding(14,false),c.padding(16,true)),(32,32,128,1200,256));
        let p=parent_vector_disk::source_prefix(None,&[1;32]);let tile=Tile::new(12,2100,1400).unwrap();
        let k=|padding,simplification|parent_vector_disk::block_name_variant(&p,&[2;32],&[3;32],0,tile,padding,simplification);
        assert_eq!(k(1200,None),parent_vector_disk::block_name(&p,&[2;32],&[3;32],0,tile));
        assert_ne!(k(256,None),k(256,Some(60f64.to_bits())));
        assert_ne!(k(256,Some(60f64.to_bits())),k(256,Some(61f64.to_bits())));
        assert_ne!(k(32,None),k(128,None));
        let legacy=Settings::parse("14",20,Duration::from_secs(300)).unwrap();assert_eq!(legacy.padding(14,false),1200);assert!(!legacy.multiband());
    }
    #[tokio::test]async fn native_geometry_predicate_real_if_configured(){
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN")else{return};
        let child=Tile::new(18,158453,83917).unwrap();let parent=Tile::new(14,child.x>>4,child.y>>4).unwrap();let bbox=child.lonlat_bounds(PADDING);let coverage=parent.lonlat_bounds(PADDING);
        let local=parent_native_geos::local_version().expect("native CI GEOS C API required for topology proof");
        for table in ["map_tile_test.parent_geom","map_tile_test.parent_geom4326"]{
            let data=sources::postgis_parent_data(&dsn,table,"geom",coverage,None).await.unwrap();let server=data.native_geos.clone().expect("PostGIS GEOS version");
            let native_srid=data.native_srid;
            eprintln!("NATIVE GEOS FIXTURE: {table} PostGIS GEOS {server:?}, renderer {local:?}, SRID {native_srid}, bbox {bbox:?}");
            let block=build(data,parent_vector_disk::now_ms().unwrap()).unwrap();
            let raw=&block[8..];let (native,epsilon)=native_bbox(bbox,raw[0]).unwrap();let version:[u8;3]=raw[1..4].try_into().unwrap();
            let mut proof=parent_native_geos::Proof::new(version,native_srid,native,epsilon)
                .unwrap_or_else(||panic!("compatible native rectangle proof required: server {version:?}, renderer {local:?}, rect {native:?}"));
            let count=u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
            for i in 0..count{let row=&raw[HEADER+i*ROW..HEADER+(i+1)*ROW];
                let a=std::array::from_fn(|j|f64::from_le_bytes(row[j*8..j*8+8].try_into().unwrap()));
                let word=|at:usize|u32::from_le_bytes(row[at..at+4].try_into().unwrap()) as usize;
                let f:Feature=serde_json::from_slice(&raw[word(32)..word(32)+word(36)]).unwrap();
                let ewkb=&raw[word(40)..word(40)+word(44)];let decision=proof.classify(ewkb,a);
                eprintln!("NATIVE GEOS ROW: id={:?} bounds={a:?} valid={} ewkb={} head={:02x?} proof={decision:?}",f.properties.as_ref().and_then(|p|p.get("id")),row[48],ewkb.len(),&ewkb[..ewkb.len().min(9)]);
            }
            let (selected,count)=read(raw,bbox,false,None).unwrap_or_else(||panic!("ordinary native topology must be provable for {table}"));
            assert!(count>=5,"must prove both inclusion and hole exclusion: {count}");let mut exact=sources::postgis_geojson_data(&dsn,table,"geom",bbox).await.unwrap().geojson;canonicalize(&mut exact);
            let GeoJson::FeatureCollection(c)=&selected else{panic!("features")};let mut ids=c.features.iter().map(|f|f.properties.as_ref().unwrap()["id"].as_str().unwrap()).collect::<Vec<_>>();ids.sort_unstable();assert_eq!(ids,vec!["cross_poly","multi","multi_line","road"]);
            assert_eq!(serde_json::to_vec(&selected).unwrap(),serde_json::to_vec(&exact).unwrap(),"complete renderer geometries and typed attrs must match exact child SQL");
            println!("NATIVE GEOS EXACT: {table} PostGIS GEOS {server}, renderer {local:?}, {count} local decisions, all 4 exact IDs/full geometry; donut excluded");
        }
        // An overview block keeps native membership while rendering the
        // exact same configured simplified projection as the direct query.
        let table=map_tile_render_gpu::catalog::TableRef{id:"overview".into(),schema:"map_tile_test".into(),table:"parent_geom".into(),geometry_column:"geom".into()};
        let tolerance=60.;
        let data=sources::postgis_parent_simplified_data(&dsn,&table,coverage,None,tolerance).await.unwrap();
        let block=build(data,parent_vector_disk::now_ms().unwrap()).unwrap();
        let (selected,count)=read(&block[8..],bbox,false,None).expect("native overview proof");
        assert!(count>=5);
        let mut exact=sources::postgis_geojson_filtered_zoom_simplified_data(&dsn,&table,bbox,None,None,Some(tolerance)).await.unwrap().geojson;
        canonicalize(&mut exact);assert_eq!(serde_json::to_vec(&selected).unwrap(),serde_json::to_vec(&exact).unwrap(),"overview output and original native membership match exact configured SQL");
        let data=sources::postgis_parent_data(&dsn,"map_tile_test.parent_near","geom",coverage,None).await.unwrap();let block=build(data,parent_vector_disk::now_ms().unwrap()).unwrap();assert!(read(&block[8..],bbox,false,None).is_none(),"near boundary must use exact child SQL");
        match sources::postgis_parent_data(&dsn,"map_tile_test.parent_invalid","geom",coverage,None).await{Ok(data)=>{let block=build(data,parent_vector_disk::now_ms().unwrap()).unwrap();assert!(read(&block[8..],bbox,false,None).is_none(),"server-invalid child geometry cannot be accepted by local proof");},Err(_)=>{/* parent invalid query rejected; original exact child SQL retained */}}
        println!("NATIVE GEOS FALLBACK: near-boundary and invalid rejected");
    }
    #[tokio::test]async fn managed_eviction_expiry_revision_and_cooldown_are_live(){
        let t=tempfile::tempdir().unwrap();let ttl=Duration::from_secs(30);let disk=ParentDisk::test_open(t.path().join("vectors"),100,ttl);let c=ParentCache::new(CacheBudget::new(1024),Some(Settings::parse("14",20,ttl).unwrap()),Some(disk.clone()),None);let tile=Tile::new(14,1,1).unwrap();let prefix=parent_vector_disk::source_prefix(Some("one"),&[1;32]);let a=key(prefix.clone(),1,0,tile);let b=key(prefix.clone(),2,0,tile);let third=key(prefix.clone(),3,0,tile);let raw=block();let ms=parent_vector_disk::source_timestamp(&raw).unwrap();
        assert!(disk.store(a.prefix.clone(),a.revision,a.name.clone(),raw.clone()).await);assert!(c.insert_ram(&a,raw.clone()).is_some());
        *c.coverage.lock().unwrap()=Some(Coverage{tile,at:Instant::now(),rows:vec![CoverageRow{id:"a".into(),key:Some(a.clone()),status:"ready",source_ms:Some(ms),reason:None}]});
        assert_eq!(c.stats()["coverage"]["complete"],true);assert!(c.ram(&a).is_some());
        for k in [&b,&third]{assert!(disk.store(k.prefix.clone(),k.revision,k.name.clone(),raw.clone()).await);}
        let coverage=c.stats()["coverage"].clone();assert_eq!(coverage["complete"],false);assert_eq!(coverage["layers"][0]["status"],"pending");assert_eq!(coverage["layers"][0]["reason"],"disk_missing_or_evicted");assert!(c.ram(&a).is_none());
        // A ready report retains the original fill timestamp, never the
        // current report time. Even with the file present, old age is pending.
        *c.coverage.lock().unwrap()=Some(Coverage{tile,at:Instant::now(),rows:vec![CoverageRow{id:"b".into(),key:Some(b.clone()),status:"ready",source_ms:Some(ms-31_000),reason:None}]});
        assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"expired");
        c.reject(&b,"feature_budget");assert!(c.cooled(&b));assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"feature_budget");
        c.cooldown.lock().unwrap().entries.put(b.clone(),Rejected{until:Instant::now()-Duration::from_secs(1),reason:"feature_budget"});assert!(!c.cooled(&b));assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"retry_available");
        assert!(disk.refresh(prefix.clone()).await.unwrap()>=1);assert_eq!(c.stats()["coverage"]["layers"][0]["reason"],"source_refreshed");assert!(c.insert_ram(&b,raw.clone()).is_none());
        let new=key(prefix.clone(),2,1,tile);assert!(disk.store(new.prefix.clone(),new.revision,new.name.clone(),raw.clone()).await);assert!(c.insert_ram(&new,raw).is_some());
    }
    #[test]fn regional_default_only_applies_strict_to_compatible_managed_sources(){
        let c=Settings::parse("1,4,8,12,14,18",22,Duration::from_secs(300)).unwrap();
        let regional=c.regional_default(14,15,true,true);
        assert!(regional.strict&&regional.strict_managed_only&&regional.background);
        assert_eq!(regional.regional_auto,Some("strict_managed"));
        assert_eq!(regional.for_source(true).requested_start(22),Some(14));
        assert_eq!(regional.for_source(false).requested_start(22),Some(18));
        assert!(!regional.for_source(false).strict_for(22));
        let custom=Settings::parse("1,4,8,12,18",22,Duration::from_secs(300)).unwrap();
        assert_eq!(custom.regional_default(14,15,true,true).regional_auto,Some("anchor_incompatible"));
        assert!(!custom.regional_default(14,15,true,true).strict);
        assert_eq!(c.regional_default(14,15,true,false).regional_auto,Some("finite_disk_legacy"));
        assert_eq!(c.regional_default(14,15,false,true).regional_auto,Some("no_managed_generation"));
        let custom_anchor=custom.regional_default(12,13,true,true);
        assert!(custom_anchor.strict);assert_eq!(custom_anchor.requested_start(22),Some(12));
    }
    #[test]fn strict_anchor_overrides_only_requested_high_zoom_and_never_uses_child_key(){
        let mut c=Settings::parse("1,4,8,12,14,18",22,Duration::from_secs(300)).unwrap();
        c.strict=true;c.strict_anchor=14;c.strict_min=18;c.background=true;
        assert_eq!(c.requested_start(10),Some(8));assert_eq!(c.requested_start(14),Some(14));assert_eq!(c.requested_start(17),Some(14));
        for z in 18..=22{assert!(c.strict_for(z));assert_eq!(c.requested_start(z),Some(14));}
        assert_eq!(c.start(19),Some(18),"configured legacy bands remain intact");
        c.strict=false;assert_eq!(c.requested_start(19),Some(18));
    }
    #[tokio::test]async fn strict_flight_retains_single_result_after_first_waiter_cancel(){
        let f=Arc::new(StrictFlight::new());let mut first=f.result.subscribe();let mut second=f.result.subscribe();
        assert_eq!(f.result.receiver_count(),2);drop(first);assert_eq!(f.result.receiver_count(),1);
        let bytes=Arc::new(vec![1,2,3]);f.result.send_replace(Some(Ok(bytes.clone())));
        second.changed().await.unwrap();let value=second.borrow().clone().unwrap().unwrap();assert!(Arc::ptr_eq(&value,&bytes));
        let p=StrictPending::enter().unwrap();drop(p);
    }

    #[tokio::test]async fn parent_admission_keeps_revision_and_replacement_fences_after_shared_read(){
        // Finite compatibility storage and managed unlimited direct storage
        // must both refuse pending bytes read before a refresh/replacement.
        for quota in [1<<20,u64::MAX]{
            let t=tempfile::tempdir().unwrap();
            let ttl=Duration::from_secs(30);
            let d=ParentDisk::test_open(t.path().join("vectors"),quota,ttl);
            let c=ParentCache::new(CacheBudget::new(1<<20),Some(Settings::parse("14",20,ttl).unwrap()),Some(d.clone()),None);
            let tile=Tile::new(14,1,1).unwrap();
            let prefix=parent_vector_disk::source_prefix(Some("admission"),&[19;32]);
            let old=key(prefix.clone(),1,0,tile);
            let original=block();
            assert!(d.store(prefix.clone(),0,old.name.clone(),original.clone()).await);
            let pending=d.lookup_for_parent_admission(prefix.clone(),0,old.name.clone()).await.unwrap();
            assert_eq!(d.refresh(prefix.clone()).await.unwrap(),1);
            assert!(c.insert_ram(&old,pending).is_none());
            assert!(c.ram(&old).is_none());
            let fresh=key(prefix.clone(),1,1,tile);
            assert!(d.store(prefix.clone(),1,fresh.name.clone(),original.clone()).await);
            let pending=d.lookup_for_parent_admission(prefix.clone(),1,fresh.name.clone()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
            let replacement=block();
            assert_ne!(parent_vector_disk::source_timestamp(&pending),parent_vector_disk::source_timestamp(&replacement));
            assert!(d.store(prefix.clone(),1,fresh.name.clone(),replacement.clone()).await);
            assert!(c.insert_ram(&fresh,pending).is_none());
            assert!(c.ram(&fresh).is_none());
            let current=d.lookup_for_parent_admission(prefix.clone(),1,fresh.name.clone()).await.unwrap();
            let admitted=c.insert_ram(&fresh,current.clone()).unwrap();
            assert!(Arc::ptr_eq(&admitted,&current));
            assert_eq!(admitted.as_slice(),replacement.as_slice());
        }
    }

}
