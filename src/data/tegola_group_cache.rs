//! Group-sharded physical Tegola keys, one immutable generation.
//! No second vector store and no persisted aggregate. Exact group batches
//! are encoded once by the producer and verified by the native validator.
use super::*;

#[cfg(unix)]
enum BatchReceipt{Pending,Ready,Published{groups:BTreeSet<String>,raw_sha:String,validated:ValidatedMvtTile}}
fn group_key(map:&str,name:&str,t:Tile)->String{format!("{map}/{name}/{}/{}/{}",t.z,t.x,t.y)}
#[cfg(unix)] static GROUP_LOCKS:OnceLock<std::sync::Mutex<std::collections::HashMap<FlightKey,std::sync::Weak<tokio::sync::Mutex<()>>>>>=OnceLock::new();
#[cfg(unix)] static GROUP_WAITERS:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
#[cfg(unix)]
fn group_lock(key:FlightKey)->Result<Arc<tokio::sync::Mutex<()>>>{
    let mut locks=GROUP_LOCKS.get_or_init(||std::sync::Mutex::new(std::collections::HashMap::new())).lock().map_err(|_|anyhow::anyhow!("Tegola group coordination unavailable"))?;
    locks.retain(|_,v|v.strong_count()>0);
    if let Some(lock)=locks.get(&key).and_then(std::sync::Weak::upgrade){return Ok(lock);}
    ensure!(locks.len()<MAX_COLD_FLIGHTS,"Tegola cold cache queue full");
    let lock=Arc::new(tokio::sync::Mutex::new(()));locks.insert(key,Arc::downgrade(&lock));Ok(lock)
}
impl TegolaProjectCache{
    pub(super) fn all_groups(&self)->BTreeSet<String>{self.specs.iter().map(|s|s.layer.name.clone()).collect()}
    fn check_groups(&self,groups:&BTreeSet<String>)->Result<()>{
        ensure!(self.group_layout&&(1..=MAX_PROJECT_GROUPS).contains(&groups.len())&&groups.iter().all(|n|self.specs.iter().any(|s|s.layer.name==*n)),"invalid exact Tegola source group selection");Ok(())
    }
    fn ordinary_group_proof(&self,anchor:Tile,name:&str)->Result<Option<(Proof,Vec<u8>)>>{
        let components=[self.map.clone(),name.to_owned(),anchor.z.to_string(),anchor.x.to_string(),format!("{}.rms-proof.json",anchor.y)];
        let Some(proof)=mvt_decode::read_bounded_file(&self.root,&components,4096)? else{return Ok(None);};
        let p:Proof=serde_json::from_slice(&proof).context("invalid Tegola group publication proof")?;
        ensure!(p.format==PROOF_FORMAT&&p.validation_profile==PROFILE&&p.map==self.map&&p.key==group_key(&self.map,name,anchor)&&p.z==anchor.z&&p.x==anchor.x&&p.y==anchor.y&&lowercase_hex(&p.sha256,64)&&p.bytes>0&&p.bytes<=mvt_decode::MAX_COMPRESSED_BYTES,"Tegola publication proof mismatch");
        Ok(Some((p,proof)))
    }
    /// Routing hint only, for an adaptive-capable generation whose ordinary
    /// batch has already published. Actual reads still authenticate the full
    /// byte digest, receipt stability and source membership before use.
    pub async fn has_ordinary_group_proof_async(&self,target:Tile,name:&str)->Result<bool>{
        let permit=permit().await?;let local=self.clone();let name=name.to_owned();
        tokio::task::spawn_blocking(move||{
            let _permit=permit;local.check_groups(&BTreeSet::from([name.clone()]))?;
            let anchor=local.anchor(target)?;
            Ok(local.ordinary_group_proof(anchor,&name)?.is_some())
        }).await?
    }
    fn read_group_shard(&self,anchor:Tile,name:&str)->Result<Option<Vec<u8>>>{
        let components=[self.map.clone(),name.to_owned(),anchor.z.to_string(),anchor.x.to_string(),format!("{}.rms-proof.json",anchor.y)];
        if self.has_ready_paged_parent(anchor,name)?{
            ensure!(mvt_decode::read_bounded_file(&self.root,&components,4096)?.is_none(),"conflicting original parent representations");
            bail!("original paged parent already ready");
        }
        let Some((p,proof))=self.ordinary_group_proof(anchor,name)? else{return Ok(None);};
        let tile=[self.map.clone(),name.to_owned(),anchor.z.to_string(),anchor.x.to_string(),anchor.y.to_string()];
        let bytes=mvt_decode::read_bounded_file(&self.root,&tile,mvt_decode::MAX_COMPRESSED_BYTES)?.context("Tegola publication proof without tile")?;
        ensure!(bytes.len()==p.bytes&&hash(&bytes)==p.sha256,"Tegola published tile digest mismatch");
        ensure!(mvt_decode::read_bounded_file(&self.root,&components,4096)?.as_ref()==Some(&proof),"Tegola group publication changed during read");
        Ok(Some(bytes))
    }
    fn read_selected_group_shards(&self,target:Tile,groups:&BTreeSet<String>)->Result<(Vec<(String,Vec<u8>)>,BTreeSet<String>)>{
        self.check_groups(groups)?;let anchor=self.anchor(target)?;let mut ready=Vec::new();let mut missing=BTreeSet::new();let mut compressed=0usize;
        // Keep manifest physical layer ordering, independent of user input.
        for spec in &self.specs{let name=&spec.layer.name;if !groups.contains(name){continue;}
            if let Some(bytes)=self.read_group_shard(anchor,name)?{compressed=compressed.checked_add(bytes.len()).context("group compressed budget overflow")?;ensure!(compressed<=mvt_decode::MAX_COMPRESSED_BYTES,"group compressed budget exceeded");ready.push((name.clone(),bytes));}else{missing.insert(name.clone());}
        }Ok((ready,missing))
    }
    pub(super) fn read_ready_groups(&self,target:Tile,groups:&BTreeSet<String>)->Result<Option<TegolaProjectTile>>{
        let anchor=self.anchor(target)?;
        let (ready,missing)=self.read_selected_group_shards(target,groups)?;
        if !missing.is_empty(){return Ok(None);}
        let (raw_sha,bytes)=mvt_decode::assemble_group_shards(&ready)?;
        Ok(Some(TegolaProjectTile{encoded:TegolaCacheTile{anchor,bytes},map:self.map.clone(),groups:Some(groups.clone()),group_raw_sha:Some(raw_sha),validated:None}))
    }
    pub async fn read_ready_groups_async(&self,target:Tile,groups:&BTreeSet<String>)->Result<Option<TegolaProjectTile>>{
        let permit=permit().await?;let local=self.clone();let selected=groups.clone();
        tokio::task::spawn_blocking(move||{let _permit=permit;local.read_ready_groups(target,&selected)}).await?
    }
    #[cfg(unix)]
    async fn missing_groups_async(&self,target:Tile,groups:&BTreeSet<String>)->Result<BTreeSet<String>>{
        let permit=permit().await?;let local=self.clone();let selected=groups.clone();
        tokio::task::spawn_blocking(move||{let _permit=permit;local.read_selected_group_shards(target,&selected).map(|(_,m)|m)}).await?
    }
    /// Ready reads never wait on generation or a cold permit. Same physical
    /// parent requests serialize only cold subset fills and recheck all
    /// selected group proofs before fetching remaining groups. A joined/
    /// cancelled caller cannot interrupt another caller's publication.
    #[cfg(unix)]
    pub async fn acquire_groups_with<F,Fut,Lease>(&self,target:Tile,groups:&BTreeSet<String>,cold_prepare:F)->Result<TegolaProjectTile>
    where F:FnOnce()->Fut+Send+'static,Fut:std::future::Future<Output=Result<Lease>>+Send+'static,Lease:Send+'static{
        use std::sync::atomic::Ordering::Relaxed;
        if let Some(tile)=self.read_ready_groups_async(target,groups).await?{WARM_HITS.fetch_add(1,Relaxed);return Ok(tile);}
        let anchor=self.anchor(target)?;
        let waiting=GROUP_WAITERS.get_or_init(||Arc::new(tokio::sync::Semaphore::new(64))).clone().try_acquire_owned().context("Tegola cold cache queue full")?;
        let lock=group_lock(FlightKey{root:self.root.clone(),map:self.map.clone(),anchor})?;
        let local=self.clone();let selected=groups.clone();let (mut tx,rx)=tokio::sync::oneshot::channel();
        tokio::spawn(async move{
            let _waiting=waiting;
            let result=async{
                let _lock=wait_for_live_caller(&mut tx,async{tokio::time::timeout(Duration::from_secs(30),lock.lock_owned()).await.context("Tegola cold cache queue busy")}).await?;
                if let Some(tile)=local.read_ready_groups_async(anchor,&selected).await?{return Ok(tile);}
                let _cold=wait_for_live_caller(&mut tx,cold_permit()).await?;
                if let Some(tile)=local.read_ready_groups_async(anchor,&selected).await?{return Ok(tile);}
                ensure!(!tx.is_closed(),"Tegola cold cache waiter cancelled before producer admission");
                let _lease=cold_prepare().await.map_err(|e|CacheFault::at(e,"producer_start",Some(anchor),None))?;
                // Another process may hold a prepared subset. Do not query
                // the overlapping key: wait boundedly, recheck durable shards,
                // and issue SQL only for remaining missing groups.
                let mut candidate=None;
                for _ in 0..24{
                    let missing=local.missing_groups_async(anchor,&selected).await?;
                    if missing.is_empty(){break;}
                    match local.acquire_group_batch(anchor,&missing).await?{
                        BatchReceipt::Ready=>{},
                        BatchReceipt::Pending=>tokio::time::sleep(Duration::from_millis(250)).await,
                        BatchReceipt::Published{groups,raw_sha,validated}=>{
                            if groups==selected{candidate=Some((raw_sha,validated));}
                        }
                    }
                }
                let mut ready=local.read_ready_groups_async(anchor,&selected).await?.context("Tegola group publication not complete")?;
                // Reuse only the already-validated exact selected aggregate
                // whose raw frame digest was reassembled from all durable
                // group proofs. No separately retained scene or byte cache.
                if let Some((sha,validated))=candidate{
                    if ready.group_raw_sha.as_deref()==Some(sha.as_str()){ready.validated=Some(validated);}
                }
                Ok(ready)
            }.await.map_err(|e:anyhow::Error|CacheFault::at(e,"group_acquire",Some(anchor),None));
            let _=tx.send(result);
        });
        rx.await.context("Tegola group leader interrupted")?
    }
    #[cfg(unix)]
    async fn acquire_group_batch(&self,anchor:Tile,groups:&BTreeSet<String>)->Result<BatchReceipt>{
        use std::sync::atomic::Ordering::Relaxed;
        let reply=self.rpc(serde_json::json!({"op":"prepare_groups","z":anchor.z,"x":anchor.x,"y":anchor.y,"groups":groups})).await.map_err(|e|CacheFault::at(e,"ipc_prepare_groups",Some(anchor),None))?;
        if !reply.ok&&reply.error.as_deref()==Some("group_pending"){return Ok(BatchReceipt::Pending);}
        if !reply.ok{
            if reply.group_sizes.len()<=groups.len()&&!reply.group_sizes.is_empty()&&reply.group_sizes.iter().all(|v|groups.contains(&v.group)&&v.expanded_bytes<=32*1024*1024&&v.compressed_bytes<=32*1024*1024&&v.features<=32*1024*1024){
                for v in &reply.group_sizes{tracing::warn!(target:"map_observability",message="tegola_group_size_diagnostic",source_z=anchor.z,source_x=anchor.x,source_y=anchor.y,group=v.group.as_str(),compressed_bytes=v.compressed_bytes,expanded_bytes=v.expanded_bytes,features=v.features);}
            }
            // Same sanitized receipt mapper as legacy prepare.
            reply.verify(&self.map,anchor,"producer_prepare_groups")?;
            unreachable!();
        }
        ensure!(reply.z==Some(anchor.z)&&reply.x==Some(anchor.x)&&reply.y==Some(anchor.y)&&reply.key.as_deref()==Some(key(&self.map,anchor).as_str()),"invalid Tegola group batch identity");
        if reply.hit{ensure!(!reply.prepared&&reply.groups.is_empty(),"invalid Tegola group hit receipt");return Ok(BatchReceipt::Ready);}
        ensure!(reply.prepared&&reply.groups.len()>0&&reply.groups.len()<=groups.len(),"invalid Tegola group batch receipt");
        let token=reply.token.as_deref().filter(|v|lowercase_hex(v,32)).context("invalid Tegola pending token")?.to_owned();
        let digest=reply.sha256.as_deref().filter(|v|lowercase_hex(v,64)).context("invalid Tegola group bundle digest")?.to_owned();
        let raw_sha=reply.aggregate_sha256.as_deref().filter(|v|lowercase_hex(v,64)).context("invalid Tegola aggregate digest")?.to_owned();
        let size=reply.bytes.filter(|v|*v>0&&*v<=mvt_decode::MAX_GROUP_BUNDLE_BYTES).context("invalid Tegola group bundle size")?;
        let components=[format!(".pending-{}",self.map),format!("{token}.groups")];
        ensure!(reply.staging_key.as_deref()==Some(format!("{}/{}",components[0],components[1]).as_str()),"Tegola pending group path identity mismatch");
        let actual=reply.groups.iter().map(|v|v.group.clone()).collect::<BTreeSet<_>>();
        ensure!(actual.len()==reply.groups.len()&&actual.is_subset(groups),"Tegola group receipt differs from authorized subset");
        let receipts=reply.groups.clone();let selected=actual.clone();let local=self.clone();let sha=digest.clone();let expected_raw_sha=raw_sha.clone();let permit=permit().await?;
        COLD_STARTED.fetch_add(1,Relaxed);
        let checked=tokio::task::spawn_blocking(move||->Result<ValidatedMvtTile>{
            let _permit=permit;
            let bytes=mvt_decode::read_bounded_file(&local.root,&components,mvt_decode::MAX_GROUP_BUNDLE_BYTES)?.context("Tegola pending group bundle unavailable")?;
            ensure!(bytes.len()==size&&hash(&bytes)==sha,"Tegola pending digest mismatch");
            let bundle=mvt_decode::parse_group_bundle(&bytes)?;
            ensure!(bundle.raw_sha==expected_raw_sha&&mvt_decode::group_receipts(&bundle.shards)==receipts,"Tegola group bundle receipt mismatch");
            // Validate only the exact authorized subset, all membership,
            // source point coordinates, ordered line measures and properties.
            let validated=local.validate_native_for(anchor,&bundle.encoded,Some(&selected))?;
            COLD_VALIDATED.fetch_add(1,Relaxed);Ok(validated)
        }).await?;
        let validated=match checked{Ok(v)=>v,Err(e)=>{let _=self.rpc(serde_json::json!({"op":"abort_groups","token":token,"sha256":digest})).await;return Err(e);}};
        let committed=self.rpc(serde_json::json!({"op":"commit_groups","token":token,"sha256":digest})).await?;
        if !committed.ok{committed.verify(&self.map,anchor,"producer_commit_groups")?;unreachable!();}
        ensure!(committed.z==Some(anchor.z)&&committed.x==Some(anchor.x)&&committed.y==Some(anchor.y)&&committed.key==reply.key&&!committed.prepared&&committed.sha256==reply.sha256&&committed.aggregate_sha256==reply.aggregate_sha256&&committed.bytes==reply.bytes&&committed.groups==reply.groups,"Tegola group commit identity mismatch");
        Ok(BatchReceipt::Published{groups:actual,raw_sha,validated})
    }
}

#[cfg(test)]
mod selected_tests{
    use super::*;
    #[test]fn selected_native_groups_keep_frozen_source_visibility_and_partial_metadata()->Result<()>{
        use geozero::mvt::{Tile as MvtTile,Message,tile};
        let root=tempfile::tempdir()?;let a="l_aa".to_owned();let b="l_bb".to_owned();
        let member=mvt_decode::membership_token(&None)?;
        let spec_a=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:a.clone(),fields:BTreeMap::new(),filter:None},geometry_kind:MvtGeometryKind::Point};
        let spec_b=ProjectMvtLayerSpec{layer:MvtLayerSpec{name:b.clone(),fields:BTreeMap::from([(mvt_decode::NATIVE_POINT_COORDINATE_FIELD.into(),"String".into())]),filter:None},geometry_kind:MvtGeometryKind::Point};
        let cache=TegolaProjectCache{root:root.path().to_owned(),socket:root.path().join("no-producer.sock"),map:"rms_0123456789abcdef01234567".into(),project:"fixture".into(),data_revision:"fixture".into(),cap:14,group_layout:true,decoded_layer_allowance:8388608,specs:vec![spec_a,spec_b],native_projections:BTreeMap::new(),measured_layers:BTreeSet::new(),compact_measured_layers:BTreeSet::new(),exact_point_layers:BTreeSet::from([b.clone()]),original_geometry_layers:BTreeMap::new(),original_page_groups:BTreeMap::new(),original_page_xyz_groups:BTreeSet::new(),member_contracts:BTreeMap::new(),visibility:BTreeMap::from([(a.clone(),BTreeMap::from([(member.clone(),1u32<<14)])),(b.clone(),BTreeMap::from([(member,1u32<<9)]))])};
        let frame=tile::Feature{id:None,tags:vec![],r#type:Some(1),geometry:vec![9,0,0]};
        let raw=MvtTile{layers:vec![tile::Layer{version:2,name:a.clone(),features:vec![frame],keys:vec![],values:vec![],extent:Some(4096)}]}.encode_to_vec();
        let selected=BTreeSet::from([a.clone()]);
        let valid=cache.validate_native_for(Tile::new(14,5000,5000)?,&raw,Some(&selected))?;
        ensure!(valid.layers().len()==1&&valid.layers()[0].name()==a,"unselected exact Point metadata interfered with subset");
        let err=cache.validate_native_for(Tile::new(9,156,156)?,&raw,Some(&selected)).err().context("inactive source payload unexpectedly valid")?;
        let fault=CacheFault::from_error(&err,"test",None);
        ensure!(fault.cause=="source_visibility_invalid"&&fault.class==CacheFaultClass::InvalidData,"disabled source visibility not retained");
        ensure!(cache.validate_native_for(Tile::new(14,5000,5000)?,&raw,Some(&BTreeSet::from([b.clone()]))).is_err(),"unexpected physical group accepted");
        let empty=cache.validate_native_for(Tile::new(14,5000,5000)?,&[],Some(&BTreeSet::from([b])))?;
        ensure!(empty.layers().len()==1,"explicit empty declared group omitted from typed result");
        println!("TEGOLA_SHARD_SOURCE_VISIBILITY_PASS selected exact metadata + inactive source rejected");Ok(())
    }
}
