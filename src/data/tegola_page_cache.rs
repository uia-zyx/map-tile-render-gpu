//! Complete-feature native parent pages, same private Tegola file namespace.
//! Cold validates every page before the producer publishes the final receipt;
//! warm selects only conservative intersecting page bounds and never uses SQL.
use super::*;
use std::io::{Seek,SeekFrom};
const PAGE_STAGE_LIMIT:usize=32*1024*1024;
const MAX_PARENT_PAGES:usize=128;
const MAX_PARENT_FEATURES:usize=200_000;
#[derive(Clone,Debug,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
struct PageDescriptor{id:u32,features:u32,wkb_bytes:u64,bbox:[f64;4],bytes:u32,sha256:String}
#[derive(Clone,Debug,Deserialize,serde::Serialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct PageAdmission{id:u32,decoded_bytes:u32}
#[derive(Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
struct ParentReceipt{format:String,map:String,group:String,z:u8,x:u32,y:u32,bundle_sha256:String,pages:Vec<PageDescriptor>,budgets:Vec<PageAdmission>}
fn parent_key(map:&str,group:&str,t:Tile)->String{format!("{map}/{group}/{}/{}/{}",t.z,t.x,t.y)}
fn receipt_parts(map:&str,group:&str,t:Tile)->[String;5]{[map.to_owned(),group.to_owned(),t.z.to_string(),t.x.to_string(),format!("{}.rms-pages.json",t.y)]}
fn page_xyz(id:u32,t:Tile)->Result<Option<(Tile,u32)>>{
 if id&0x80000000==0{return Ok(None)}
 let depth=((id>>24)&3) as u8;let x=(id>>20)&15;let y=(id>>16)&15;let part=id&0xffff;
 ensure!(id&0x7c000000==0&&t.z+depth<=22&&x<1<<depth&&y<1<<depth&&(part as usize)<MAX_PARENT_PAGES,"invalid original page XYZ identity");
 Ok(Some((Tile::new(t.z+depth,t.x<<depth|x,t.y<<depth|y)?,part)))
}
fn page_parts(map:&str,group:&str,id:u32,t:Tile)->Result<[String;5]>{
 let (name,physical)=if let Some((node,part))=page_xyz(id,t)?{
   let name=format!("{group}_xyz_a_{:02}",t.z);(if part==0{name}else{format!("{name}_p_{part:04x}")},node)
 }else{(format!("{group}_p_{id:08x}"),t)};
 Ok([map.to_owned(),name,physical.z.to_string(),physical.x.to_string(),physical.y.to_string()])
}
fn validate_page_xyz(d:&PageDescriptor,anchor:Tile,expected:bool)->Result<()>{
 let node=page_xyz(d.id,anchor)?;ensure!(node.is_some()==expected,"original page XYZ profile mismatch");
 if let Some((node,_))=node{
  if node.z>anchor.z{
   let bounds=node.lonlat_bounds(0.);
   // Full source envelope must fit its physical node. Keep the existing
   // exact descriptor envelope for reads; the tolerance is only a numeric
   // projection witness and never shrinks the conservative selection.
   ensure!(d.bbox[0]>=bounds[0]-1e-8&&d.bbox[1]>=bounds[1]-1e-8&&d.bbox[2]<=bounds[2]+1e-8&&d.bbox[3]<=bounds[3]+1e-8,"original page outside XYZ ownership");
  }
 }
 Ok(())
}

fn valid_bounds(b:[f64;4])->bool{b.iter().all(|v|v.is_finite())&&b[0]>=-180.&&b[2]<=180.&&b[1]>=-90.&&b[3]<=90.&&b[0]<=b[2]&&b[1]<=b[3]}
fn intersects(a:[f64;4],b:[f64;4])->bool{a[0]<=b[2]&&a[2]>=b[0]&&a[1]<=b[3]&&a[3]>=b[1]}
/// Request-local native selection. Source publication still validates and
/// seals every complete feature in the physical parent. Each logical member
/// can have a different exact saved style search rectangle.
#[derive(Clone,Debug)]
pub struct OriginalPageSelection{bbox:[f64;4],members:Option<BTreeMap<String,[f64;4]>>}
fn bounds_union(a:[f64;4],b:[f64;4])->[f64;4]{[a[0].min(b[0]),a[1].min(b[1]),a[2].max(b[2]),a[3].max(b[3])]}
fn bounds_contains(a:[f64;4],b:[f64;4])->bool{a[0]<=b[0]&&a[1]<=b[1]&&a[2]>=b[2]&&a[3]>=b[3]}
impl OriginalPageSelection{
    pub fn all(bbox:[f64;4])->Self{Self{bbox,members:None}}
    pub fn one(member:Option<&str>,bbox:[f64;4])->Self{match member{Some(name)=>Self{bbox,members:Some(BTreeMap::from([(name.to_owned(),bbox)]))},None=>Self::all(bbox)}}
    pub fn include(&mut self,member:Option<&str>,bbox:[f64;4]){
        self.bbox=bounds_union(self.bbox,bbox);
        if let Some(name)=member{if let Some(members)=&mut self.members{members.entry(name.to_owned()).and_modify(|b|*b=bounds_union(*b,bbox)).or_insert(bbox);}}else{self.members=None;}
    }
    pub fn covers(&self,member:Option<&str>,bbox:[f64;4])->bool{
        match (&self.members,member){(None,_)=>bounds_contains(self.bbox,bbox),(Some(m),Some(name))=>m.get(name).is_some_and(|b|bounds_contains(*b,bbox)),_=>false}
    }
    pub fn identity(&self)->Vec<(String,[u64;4])>{
        self.members.as_ref().map(|m|m.iter().map(|(name,b)|(name.clone(),b.map(f64::to_bits))).collect()).unwrap_or_else(||vec![(String::new(),self.bbox.map(f64::to_bits))])
    }
    fn check(&self,cache:&TegolaProjectCache,group:&str)->Result<()>{
        ensure!(valid_bounds(self.bbox),"invalid original page selection bbox");
        if let Some(m)=&self.members{
            let allowed=cache.memberships(group).context("original page source lacks logical memberships")?;
            ensure!(!m.is_empty()&&m.len()<=mvt_decode::MAX_MEMBERS&&m.iter().all(|(name,b)|allowed.contains_key(name)&&valid_bounds(*b)&&bounds_contains(self.bbox,*b)),"invalid original page logical selection");
        }
        Ok(())
    }
}
fn validate_descriptor(d:&PageDescriptor)->Result<()>{
    ensure!(d.features>0&&d.features<=20_000&&d.wkb_bytes>0&&d.wkb_bytes<=4*1024*1024&&d.bytes>0&&d.bytes as usize<=mvt_decode::MAX_COMPRESSED_BYTES&&lowercase_hex(&d.sha256,64)&&valid_bounds(d.bbox),"invalid original page descriptor");Ok(())
}
fn page_witness(tile:&ValidatedMvtTile,d:&PageDescriptor,scheduled:bool)->Result<Vec<[u8;16]>>{
    let w=tile.original_page_witness()?;
    ensure!(w.ids.len()==d.features as usize&&w.wkb_bytes as u64==d.wkb_bytes&&w.vertices<=250_000,"original page feature witness mismatch");
    if scheduled{ensure!(w.bounds[0]>=d.bbox[0]-1e-12&&w.bounds[1]>=d.bbox[1]-1e-12&&w.bounds[2]<=d.bbox[2]+1e-12&&w.bounds[3]<=d.bbox[3]+1e-12,"original page bounds do not contain source geometry");}
    else{ensure!(w.bounds.into_iter().zip(d.bbox).all(|(a,b)|(a-b).abs()<=1e-12),"original page bounds differ from source geometry");}
    Ok(w.ids.to_vec())
}
fn read_descriptor(r:&mut impl Read)->Result<PageDescriptor>{
    let mut h=[0u8;84];r.read_exact(&mut h)?;
    let id=u32::from_be_bytes(h[0..4].try_into()?);let features=u32::from_be_bytes(h[4..8].try_into()?);let wkb_bytes=u64::from_be_bytes(h[8..16].try_into()?);
    let mut bbox=[0.;4];for (i,v) in bbox.iter_mut().enumerate(){*v=f64::from_bits(u64::from_be_bytes(h[16+8*i..24+8*i].try_into()?));}
    let bytes=u32::from_be_bytes(h[48..52].try_into()?);let sha256=h[52..].iter().map(|b|format!("{b:02x}")).collect::<String>();
    let d=PageDescriptor{id,features,wkb_bytes,bbox,bytes,sha256};validate_descriptor(&d)?;Ok(d)
}
impl TegolaProjectCache{
    pub fn original_paged_scheduled_source(&self,group:&str)->bool{self.original_page_groups.get(group).copied().unwrap_or(false)}
    fn page_receipt(&self,anchor:Tile,group:&str)->Result<Option<(ParentReceipt,Vec<u8>)>>{
        ensure!(self.original_paged_source(group),"unknown original paged source");
        let Some(bytes)=mvt_decode::read_bounded_file(&self.root,&receipt_parts(&self.map,group,anchor),128*1024)? else{return Ok(None)};
        let p:ParentReceipt=serde_json::from_slice(&bytes)?;
        ensure!(p.format=="rms-tegola-complete-pages-v1"&&p.map==self.map&&p.group==group&&(p.z,p.x,p.y)==(anchor.z,anchor.x,anchor.y)&&lowercase_hex(&p.bundle_sha256,64)&&p.pages.len()<=MAX_PARENT_PAGES&&p.pages.len()==p.budgets.len(),"original page parent receipt mismatch");
        let mut previous=None;let mut total=0usize;let mut stored_bytes=7usize;
        for (d,b) in p.pages.iter().zip(&p.budgets){validate_descriptor(d)?;validate_page_xyz(d,anchor,self.original_page_xyz_groups.contains(group))?;ensure!(previous.is_none_or(|v|d.id>v)&&b.id==d.id&&b.decoded_bytes>0&&b.decoded_bytes as usize<=self.decoded_layer_allowance,"invalid original page admission receipt");previous=Some(d.id);total=total.checked_add(d.features as usize).context("original parent feature count overflow")?;ensure!(total<=MAX_PARENT_FEATURES,"original parent feature budget exceeded");stored_bytes=stored_bytes.checked_add(d.bytes as usize+84).context("original parent storage budget overflow")?;ensure!(stored_bytes<=PAGE_STAGE_LIMIT,"original parent page staging budget exceeded");}
        Ok(Some((p,bytes)))
    }
    fn paged_parent_summary(&self,target:Tile,group:&str)->Result<Option<(usize,String)>>{
        if !self.original_paged_source(group){return Ok(None)}
        let anchor=self.anchor(target)?;let Some((receipt,_))=self.page_receipt(anchor,group)? else{return Ok(None)};
        let ordinary=[self.map.clone(),group.to_owned(),anchor.z.to_string(),anchor.x.to_string(),format!("{}.rms-proof.json",anchor.y)];
        ensure!(mvt_decode::read_bounded_file(&self.root,&ordinary,4096)?.is_none(),"conflicting original parent representations");
        let bytes=receipt.pages.iter().map(|d|d.bytes as usize).sum();
        Ok(Some((bytes,receipt.bundle_sha256)))
    }
    pub(super) fn has_ready_paged_parent(&self,target:Tile,group:&str)->Result<bool>{Ok(self.paged_parent_summary(target,group)?.is_some())}
    pub async fn paged_parent_summary_async(&self,target:Tile,group:&str)->Result<Option<(usize,String)>>{
        let permit=permit().await?;let local=self.clone();let group=group.to_owned();
        tokio::task::spawn_blocking(move||{let _permit=permit;local.paged_parent_summary(target,&group)}).await?
    }
    pub async fn has_ready_paged_parent_async(&self,target:Tile,group:&str)->Result<bool>{Ok(self.paged_parent_summary_async(target,group).await?.is_some())}
    fn read_ready_paged_group(&self,target:Tile,group:&str,selection:&OriginalPageSelection)->Result<Option<ValidatedMvtTile>>{
        let request_start=std::time::Instant::now();
        selection.check(self,group)?;let bbox=selection.bbox;let anchor=self.anchor(target)?;
        let Some((receipt,proof))=self.page_receipt(anchor,group)? else{return Ok(None)};
        let ordinary=[self.map.clone(),group.to_owned(),anchor.z.to_string(),anchor.x.to_string(),format!("{}.rms-proof.json",anchor.y)];
        ensure!(mvt_decode::read_bounded_file(&self.root,&ordinary,4096)?.is_none(),"conflicting original parent representations");
        let selected=receipt.pages.iter().zip(&receipt.budgets).filter(|(d,_)|intersects(d.bbox,bbox)).collect::<Vec<_>>();
        let scheduled=self.original_page_groups[group];let mut reservation=None;
        let names=BTreeSet::from([group.to_owned()]);let mut pages=Vec::new();
        let mut retained=0usize;let mut retained_features=0usize;let mut retained_vertices=0usize;let mut retained_wkb_bytes=0usize;let mut retained_previous_charge=0usize;
        let selected_pages=selected.len();
        let proof_ms=request_start.elapsed().as_secs_f64()*1000.;
        let mut read_hash_ms=0.;let mut native_decode_ms=0.;let mut witness_select_ms=0.;let mut selected_compressed_bytes=0usize;
        // Scheduled geometry can have a smaller final envelope than its
        // indexed pre-simplification source. Keep conservative whole-page
        // selection until a versioned per-feature original envelope exists.
        if scheduled{
            let mut total=0usize;let mut count=0usize;
            for (d,b) in &selected{total=total.checked_add(b.decoded_bytes as usize).context("selected original page budget overflow")?;count=count.checked_add(d.features as usize).context("selected original page feature overflow")?;}
            if total>self.decoded_layer_allowance||count>20_000{
                tracing::warn!(event="tegola_original_page_admission",phase="scheduled_page_presum",source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,source_group=group,parent_pages=receipt.pages.len(),selected_pages,selected_decoded_bytes=total,decoded_byte_limit=self.decoded_layer_allowance,selected_features=count,feature_limit=20_000usize,"scheduled original page selection exceeds bounded admission");
                ensure!(total<=self.decoded_layer_allowance,"selected original page aggregate budget exceeded");bail!("selected original page feature budget exceeded");
            }
            mvt_decode::reserve_dense(self.decoded_layer_allowance,total,&mut reservation)?;
        }
        let mut page_candidates=0usize;let mut candidate_decoded_bytes=0usize;
        for (d,b) in selected{
            page_candidates=page_candidates.checked_add(d.features as usize).context("selected original page feature overflow")?;
            candidate_decoded_bytes=candidate_decoded_bytes.checked_add(b.decoded_bytes as usize).context("selected original page budget overflow")?;
            // The one-page temporary decode and all retained complete features
            // share the existing project dense allowance, BEFORE allocation.
            let scratch_and_retained=retained.checked_add(b.decoded_bytes as usize).context("selected original page budget overflow")?;
            if !scheduled{
                if scratch_and_retained>self.decoded_layer_allowance{
                    tracing::warn!(event="tegola_original_page_admission",phase="scratch_and_retained",source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,source_group=group,retained_decoded_bytes=retained,retained_previous_charge,retained_wkb_bytes,retained_features,retained_vertices,next_page_decoded_bytes=b.decoded_bytes,decoded_byte_limit=self.decoded_layer_allowance,"original page scratch plus retained features exceeds bounded admission");
                    bail!("selected original page scratch budget exceeded");
                }
                mvt_decode::reserve_dense(self.decoded_layer_allowance,scratch_and_retained,&mut reservation)?;
            }
            let stage_start=std::time::Instant::now();
            let raw=mvt_decode::read_bounded_file(&self.root,&page_parts(&self.map,group,d.id,anchor)?,mvt_decode::MAX_COMPRESSED_BYTES)?.context("original page receipt without file")?;
            ensure!(raw.len()==d.bytes as usize&&hash(&raw)==d.sha256,"original page digest mismatch");
            selected_compressed_bytes=selected_compressed_bytes.checked_add(raw.len()).context("selected compressed page bytes overflow")?;
            read_hash_ms+=stage_start.elapsed().as_secs_f64()*1000.;
            let stage_start=std::time::Instant::now();
            let mut tile=self.validate_native_for_with_reservation(anchor,&raw,Some(&names),reservation.clone())?;
            native_decode_ms+=stage_start.elapsed().as_secs_f64()*1000.;
            let stage_start=std::time::Instant::now();
            ensure!(tile.decoded_budget_bytes()==b.decoded_bytes as usize,"original page decoded admission differs from receipt");
            page_witness(&tile,d,scheduled)?;
            if !scheduled{
                let (features,vertices,wkb_bytes,previous_charge)=tile.retain_original_page_bbox(bbox,selection.members.as_ref())?;
                retained_wkb_bytes=retained_wkb_bytes.checked_add(wkb_bytes).context("selected original page WKB overflow")?;
                retained_previous_charge=retained_previous_charge.checked_add(previous_charge).context("selected original page budget overflow")?;
                retained=retained.checked_add(tile.decoded_budget_bytes()).context("selected original page budget overflow")?;
                retained_features=retained_features.checked_add(features).context("selected original page feature overflow")?;
                retained_vertices=retained_vertices.checked_add(vertices).context("selected original page vertex overflow")?;
                if retained_features>20_000||retained_vertices>250_000{
                    tracing::warn!(event="tegola_original_page_admission",phase="retained_complete_features",source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,source_group=group,retained_features,retained_vertices,retained_wkb_bytes,retained_previous_charge,retained_decoded_bytes=retained,"retained complete features exceed bounded geometry admission");
                    ensure!(retained_features<=20_000,"selected original page feature budget exceeded");bail!("selected original page geometry budget exceeded");
                }
                if features==0{witness_select_ms+=stage_start.elapsed().as_secs_f64()*1000.;continue;}
            }
            witness_select_ms+=stage_start.elapsed().as_secs_f64()*1000.;
            pages.push(tile);
        }
        if !scheduled{
            tracing::debug!(event="tegola_original_page_selection",source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,source_group=group,parent_pages=receipt.pages.len(),selected_pages,page_candidates,candidate_decoded_bytes,retained_features,retained_vertices,retained_wkb_bytes,retained_previous_charge,retained_decoded_bytes=retained,"selected complete native features without clipping");
        }
        let merge_start=std::time::Instant::now();
        let result=if pages.is_empty(){self.validate_native_for_with_reservation(anchor,&[],Some(&names),reservation)?}else{ValidatedMvtTile::merge_original_pages(pages,reservation)?};
        ensure!(mvt_decode::read_bounded_file(&self.root,&receipt_parts(&self.map,group,anchor),128*1024)?.as_ref()==Some(&proof),"original page parent receipt changed during read");
        tracing::debug!(target:"map_observability",message="tegola_original_page_stage_timings",source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,source_group=group,scheduled,parent_pages=receipt.pages.len(),selected_pages,selected_compressed_bytes,page_candidates,candidate_decoded_bytes,proof_ms,read_hash_ms,native_decode_ms,witness_select_ms,merge_recheck_ms=merge_start.elapsed().as_secs_f64()*1000.,total_ms=request_start.elapsed().as_secs_f64()*1000.);
        Ok(Some(result))
    }
    pub async fn read_ready_paged_group_async(&self,target:Tile,group:&str,bbox:[f64;4])->Result<Option<ValidatedMvtTile>>{
        self.read_ready_paged_group_selection_async(target,group,OriginalPageSelection::all(bbox)).await
    }
    pub async fn read_ready_paged_group_selection_async(&self,target:Tile,group:&str,selection:OriginalPageSelection)->Result<Option<ValidatedMvtTile>>{
        let permit=permit().await?;let local=self.clone();let group=group.to_owned();
        tokio::task::spawn_blocking(move||{let _permit=permit;local.read_ready_paged_group(target,&group,&selection)}).await?
    }
    #[cfg(unix)]
    fn validate_staged_pages(&self,anchor:Tile,group:&str,components:&[String],size:usize,digest:&str)->Result<Vec<PageAdmission>>{
        mvt_decode::with_bounded_file(&self.root,components,PAGE_STAGE_LIMIT,|f,n|{
            ensure!(n==size,"original page stage size mismatch");
            let mut h=Sha256::new();let mut buf=[0u8;65536];loop{let n=f.read(&mut buf)?;if n==0{break;}h.update(&buf[..n]);}
            ensure!(h.finalize().iter().map(|b|format!("{b:02x}")).collect::<String>()==digest,"original page stage digest mismatch");
            f.seek(SeekFrom::Start(0))?;let mut header=[0u8;7];f.read_exact(&mut header)?;
            let count=u16::from_be_bytes(header[5..].try_into()?) as usize;ensure!(&header[..5]==b"RMSP1"&&count<=MAX_PARENT_PAGES,"invalid original page stage header");
            let names=BTreeSet::from([group.to_owned()]);let mut ids=BTreeSet::new();let mut admissions=Vec::with_capacity(count);let mut previous=None;
            for _ in 0..count{let d=read_descriptor(f)?;validate_page_xyz(&d,anchor,self.original_page_xyz_groups.contains(group))?;ensure!(previous.is_none_or(|v|d.id>v),"invalid original page stage order");previous=Some(d.id);
                let mut raw=vec![0u8;d.bytes as usize];f.read_exact(&mut raw)?;ensure!(hash(&raw)==d.sha256,"original page stage digest mismatch");
                let tile=self.validate_native_for(anchor,&raw,Some(&names))?;
                for id in page_witness(&tile,&d,self.original_page_groups[group])?{ensure!(ids.insert(id),"duplicate original feature across parent pages");ensure!(ids.len()<=MAX_PARENT_FEATURES,"original parent feature budget exceeded");}
                admissions.push(PageAdmission{id:d.id,decoded_bytes:u32::try_from(tile.decoded_budget_bytes())?});
            }
            let mut extra=[0u8;1];ensure!(f.read(&mut extra)?==0,"original page stage trailing data");Ok(admissions)
        })?.context("original page stage unavailable")
    }
    #[cfg(unix)]
    async fn publish_paged_parent(&self,anchor:Tile,group:&str)->Result<bool>{
        let reply=self.rpc(serde_json::json!({"op":"prepare_pages","z":anchor.z,"x":anchor.x,"y":anchor.y,"groups":[group]})).await?;
        if !reply.ok&&reply.error.as_deref()==Some("group_pending"){return Ok(false);}
        if !reply.ok{reply.verify(&self.map,anchor,"producer_prepare_pages")?;unreachable!()}
        let key=parent_key(&self.map,group,anchor);
        ensure!(reply.z==Some(anchor.z)&&reply.x==Some(anchor.x)&&reply.y==Some(anchor.y)&&reply.key.as_deref()==Some(key.as_str()),"invalid original page prepare response");
        if reply.hit{ensure!(!reply.prepared,"invalid original page hit response");return Ok(true)}
        ensure!(reply.prepared,"original page prepare not staged");let token=reply.token.as_deref().filter(|v|lowercase_hex(v,32)).context("invalid original page token")?.to_owned();
        let digest=reply.sha256.as_deref().filter(|v|lowercase_hex(v,64)).context("invalid original page stage digest")?.to_owned();
        let size=reply.bytes.filter(|v|*v>=7&&*v<=PAGE_STAGE_LIMIT).context("invalid original page stage size")?;
        let components=[format!(".pending-{}",self.map),format!("{token}.pages")];ensure!(reply.staging_key.as_deref()==Some(format!("{}/{}",components[0],components[1]).as_str()),"invalid original page stage key");
        let local=self.clone();let name=group.to_owned();let sha=digest.clone();let permit=permit().await?;
        COLD_STARTED.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let checked=tokio::task::spawn_blocking(move||{let _permit=permit;local.validate_staged_pages(anchor,&name,&components,size,&sha)}).await?;
        let admissions=match checked{Ok(v)=>v,Err(e)=>{let _=self.rpc(serde_json::json!({"op":"abort_pages","token":token,"sha256":digest})).await;return Err(e);}};
        COLD_VALIDATED.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let commit=self.rpc(serde_json::json!({"op":"commit_pages","token":token,"sha256":digest,"page_budgets":admissions})).await?;
        if !commit.ok{commit.verify(&self.map,anchor,"producer_commit_pages")?;unreachable!()}
        ensure!(commit.z==Some(anchor.z)&&commit.x==Some(anchor.x)&&commit.y==Some(anchor.y)&&commit.key.as_deref()==Some(key.as_str())&&commit.sha256==reply.sha256&&commit.bytes==reply.bytes&&!commit.prepared,"original page commit response mismatch");Ok(true)
    }
    #[cfg(unix)]
    pub async fn acquire_paged_group<F,Fut,Lease>(&self,target:Tile,group:&str,bbox:[f64;4],cold_prepare:F)->Result<ValidatedMvtTile>
    where F:FnOnce()->Fut+Send+'static,Fut:std::future::Future<Output=Result<Lease>>+Send+'static,Lease:Send+'static{
        self.acquire_paged_group_selection(target,group,OriginalPageSelection::all(bbox),cold_prepare).await
    }
    #[cfg(unix)]
    pub async fn acquire_paged_group_selection<F,Fut,Lease>(&self,target:Tile,group:&str,selection:OriginalPageSelection,cold_prepare:F)->Result<ValidatedMvtTile>
    where F:FnOnce()->Fut+Send+'static,Fut:std::future::Future<Output=Result<Lease>>+Send+'static,Lease:Send+'static{
        if let Some(tile)=self.read_ready_paged_group_selection_async(target,group,selection.clone()).await?{WARM_HITS.fetch_add(1,std::sync::atomic::Ordering::Relaxed);return Ok(tile)}
        let anchor=self.anchor(target)?;let local=self.clone();let group=group.to_owned();let lock=page_lock((self.root.clone(),self.map.clone(),anchor,group.clone()))?;
        let waiting=PAGE_WAITERS.get_or_init(||Arc::new(tokio::sync::Semaphore::new(64))).clone().try_acquire_owned().context("Tegola cold cache queue full")?;
        let (mut tx,rx)=tokio::sync::oneshot::channel();tokio::spawn(async move{
            let _waiting=waiting;
            let result=async{
                let _lock=wait_for_live_caller(&mut tx,async{tokio::time::timeout(Duration::from_secs(30),lock.lock_owned()).await.context("Tegola cold cache queue busy")}).await?;
                if let Some(tile)=local.read_ready_paged_group_selection_async(anchor,&group,selection.clone()).await?{return Ok(tile)}
                let _cold=wait_for_live_caller(&mut tx,cold_permit()).await?;// A sibling may have published while we waited on the global permit.
                if let Some(tile)=local.read_ready_paged_group_selection_async(anchor,&group,selection.clone()).await?{return Ok(tile)}
                ensure!(!tx.is_closed(),"Tegola cold cache waiter cancelled before producer admission");
                let _lease=cold_prepare().await?;
                for _ in 0..24{
                    if let Some(tile)=local.read_ready_paged_group_selection_async(anchor,&group,selection.clone()).await?{return Ok(tile)}
                    if local.publish_paged_parent(anchor,&group).await?{break;}tokio::time::sleep(Duration::from_millis(250)).await;
                }
                local.read_ready_paged_group_selection_async(anchor,&group,selection.clone()).await?.context("original page parent publication incomplete")
            }.await.map_err(|e:anyhow::Error|CacheFault::at(e,"original_page_acquire",Some(anchor),None));let _=tx.send(result);
        });rx.await.context("original page leader interrupted")?
    }
}
#[cfg(unix)] type PageFlightKey=(PathBuf,String,Tile,String);
#[cfg(unix)] static PAGE_LOCKS:OnceLock<std::sync::Mutex<std::collections::HashMap<PageFlightKey,std::sync::Weak<tokio::sync::Mutex<()>>>>>=OnceLock::new();
#[cfg(unix)] static PAGE_WAITERS:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
#[cfg(unix)] fn page_lock(key:PageFlightKey)->Result<Arc<tokio::sync::Mutex<()>>>{
    let mut locks=PAGE_LOCKS.get_or_init(||std::sync::Mutex::new(std::collections::HashMap::new())).lock().map_err(|_|anyhow::anyhow!("original page coordination unavailable"))?;
    locks.retain(|_,v|v.strong_count()>0);if let Some(lock)=locks.get(&key).and_then(|v|v.upgrade()){return Ok(lock)}
    ensure!(locks.len()<MAX_COLD_FLIGHTS,"Tegola cold cache queue full");let lock=Arc::new(tokio::sync::Mutex::new(()));locks.insert(key,Arc::downgrade(&lock));Ok(lock)
}
