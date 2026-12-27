//! Private local-project revision journal. Active JSON remains the runtime
//! authority; a prepared sidecar commit is reconciled against its digest.
use super::{exists, checked_file, checked_dir, ProjectDraft};
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest,Sha256};
use std::{collections::BTreeMap,fs::File,io::{Read,Write},path::Path,time::{SystemTime,UNIX_EPOCH}};

pub const LIMIT:usize=16;
const MAX_FILE:usize=6*1024*1024;
#[derive(Debug)]
pub struct RevisionConflict;
impl std::fmt::Display for RevisionConflict {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("project revision conflict")}
}
impl std::error::Error for RevisionConflict {}

#[derive(Clone,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Revision {
    sequence:u64,
    created_ms:u64,
    reason:String,
    #[serde(default,skip_serializing_if="Option::is_none")]
    restored_from:Option<String>,
    digest:String,
    draft:Value,
}
impl Revision {
    fn id(&self)->String{format!("{}-{}",self.sequence,self.digest)}
    fn summary(&self,current:bool)->Value{
        json!({"revision":self.id(),"created_ms":self.created_ms,"reason":self.reason,"current":current,"restored_from":self.restored_from})
    }
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    version:u8,
    next:u64,
    entries:Vec<Revision>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pending:Option<Revision>,
}
impl Default for Journal {
    fn default()->Self{Self{version:1,next:1,entries:Vec::new(),pending:None}}
}
fn digest(data:&Value)->Result<String>{
    Ok(Sha256::digest(serde_json::to_vec(data)?).iter().map(|b|format!("{b:02x}")).collect())
}
fn now_ms()->u64{
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().min(u64::MAX as u128) as u64
}
pub fn enabled()->bool{std::env::var("MAP_PUBLIC_VIEWER").as_deref()!=Ok("1")}
pub fn valid_revision(s:&str)->bool{
    let Some((seq,hash))=s.split_once('-')else{return false;};
    seq.len()<=20&&seq.parse::<u64>().is_ok_and(|n|n>0)&&hash.len()==64&&hash.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))
}
pub fn expected_header(s:&str)->Option<&str>{
    s.strip_prefix('"').and_then(|v|v.strip_suffix('"')).or(Some(s)).filter(|v|valid_revision(v))
}
impl Journal {
    fn validate(&self)->Result<()> {
        ensure!(self.version==1&&self.entries.len()<=LIMIT,"invalid revision journal");
        let mut last=0;
        for r in self.entries.iter().chain(self.pending.iter()) {
            ensure!(r.sequence>last&&r.sequence<self.next,"invalid revision sequence");
            ensure!(r.digest==digest(&r.draft)?,"invalid revision digest");
            ensure!(matches!(r.reason.as_str(),"initial"|"save"|"rollback"|"recovered"),"invalid revision journal");
            ensure!(r.restored_from.as_deref().is_none_or(valid_revision),"invalid revision journal");
            last=r.sequence;
        }
        Ok(())
    }
    fn allocate(&mut self,draft:Value,reason:&str,restored_from:Option<String>,created_ms:u64)->Result<Revision>{
        let sequence=self.next;
        self.next=self.next.checked_add(1).context("revision sequence exhausted")?;
        let hash=digest(&draft)?;
        Ok(Revision{sequence,created_ms,reason:reason.into(),restored_from,digest:hash,draft})
    }
    pub(super) fn load(root:&Path,project:&Path,active:Option<&ProjectDraft>)->Result<Self>{
        let path=project.join(".revision-history.json");
        let mut book=if exists(&path)?{
            let meta=checked_file(root,&path)?;ensure!(meta.len()<=MAX_FILE as u64,"revision journal exceeds budget");
            let mut raw=Vec::new();File::open(&path)?.take(MAX_FILE as u64+1).read_to_end(&mut raw)?;
            ensure!(raw.len()<=MAX_FILE,"revision journal exceeds budget");
            let book:Self=serde_json::from_slice(&raw)?;book.validate()?;book
        }else{Self::default()};
        let Some(active)=active else{return Ok(book);};
        let value=serde_json::to_value(active)?;
        let current=digest(&value)?;
        if let Some(pending)=book.pending.take(){
            // The one atomic active.json replacement is the commit point.
            if pending.digest==current {book.entries.push(pending);}
        }
        if book.entries.last().is_none_or(|head|head.digest!=current){
            let reason=if book.entries.is_empty(){"initial"}else{"recovered"};
            let row=book.allocate(value,reason,None,if reason=="initial"{0}else{now_ms()})?;
            book.entries.push(row);
        }
        if book.entries.len()>LIMIT{let excess=book.entries.len()-LIMIT;book.entries.drain(..excess);}
        Ok(book)
    }
    pub(super) fn head(&self)->Option<String>{self.entries.last().map(Revision::id)}
    pub(super) fn require(&self,expected:Option<&str>)->Result<()> {
        if let Some(want)=expected{
            if self.head().as_deref()!=Some(want){return Err(RevisionConflict.into());}
        }
        Ok(())
    }
    /// Persist the bounded journal before the authoritative active.json
    /// replace. No post-commit write can make a successful save appear failed.
    pub(super) fn prepare(&mut self,root:&Path,project:&Path,draft:&ProjectDraft,reason:&str,target:Option<&str>)->Result<String>{
        let value=serde_json::to_value(draft)?;
        let hash=digest(&value)?;
        if let Some(head)=self.entries.last(){
            if head.digest==hash{return Ok(head.id());}
        }
        ensure!(target.is_none_or(valid_revision),"invalid rollback revision");
        let row=self.allocate(value,reason,target.map(str::to_owned),now_ms())?;
        let id=row.id();self.pending=Some(row);
        self.validate()?;
        let path=project.join(".revision-history.json");
        checked_dir(root,project)?;if exists(&path)?{checked_file(root,&path)?;}
        let data=serde_json::to_vec(self)?;ensure!(data.len()<=MAX_FILE,"revision journal exceeds budget");
        let mut tmp=tempfile::NamedTempFile::new_in(project)?;
        tmp.write_all(&data)?;tmp.as_file().sync_all()?;tmp.persist(path).map_err(|e|e.error)?;
        // fsync directory on Unix so prepared history survives a process or power interruption.
        #[cfg(unix)]
        File::open(project)?.sync_all()?;
        Ok(id)
    }
    pub(super) fn list(&self)->Value{
        let head=self.head();
        json!({"enabled":true,"limit":LIMIT,"current_revision":head,
            "revisions":self.entries.iter().rev().map(|r|r.summary(head.as_deref()==Some(r.id().as_str()))).collect::<Vec<_>>()})
    }
    fn target(&self,id:&str)->Option<&Revision>{
        if !valid_revision(id){return None;}
        self.entries.iter().find(|r|r.id()==id)
    }
    pub(super) fn draft(&self,id:&str)->Result<Option<ProjectDraft>>{
        let Some(row)=self.target(id)else{return Ok(None);};
        let draft=serde_json::from_value(row.draft.clone())?;
        Ok(Some(draft))
    }
    pub(super) fn diff(&self,id:&str)->Result<Option<Value>>{
        let Some(target)=self.target(id)else{return Ok(None);};
        let current=self.entries.last().ok_or_else(||anyhow!("missing current revision"))?;
        Ok(Some(diff(&current.draft,&target.draft,current.id(),target.id())))
    }
}
fn flatten(nodes:&Value,out:&mut BTreeMap<String,Value>,order:&mut Vec<String>,parent:&str){
    for node in nodes.as_array().into_iter().flatten(){
        if let Some(id)=node["id"].as_str(){
            let position=format!("{parent}/{id}");
            order.push(position.clone());
            let mut local=node.clone();
            if let Some(obj)=local.as_object_mut(){obj.remove("children");}
            out.insert(id.to_owned(),local);
            flatten(&node["children"],out,order,&position);
        }
    }
}
fn diff(current:&Value,target:&Value,current_revision:String,target_revision:String)->Value {
    // Metadata only: never return source IDs, query/filter values, file paths,
    // map coordinates, style JSON, credentials, or raw snapshots.
    let mut a=BTreeMap::new();let mut b=BTreeMap::new();let mut order_a=Vec::new();let mut order_b=Vec::new();
    flatten(&current["nodes"],&mut a,&mut order_a,"");flatten(&target["nodes"],&mut b,&mut order_b,"");
    let add=b.keys().filter(|k|!a.contains_key(*k)).count();
    let remove=a.keys().filter(|k|!b.contains_key(*k)).count();
    let changed=a.iter().filter(|(k,v)|b.get(*k).is_some_and(|x|x!=*v)).count();
    let metadata=["title","view","sources","style_library","palettes"].into_iter()
        .filter(|key|current[*key]!=target[*key]).collect::<Vec<_>>();
    json!({"current_revision":current_revision,"target_revision":target_revision,
        "metadata":metadata,"nodes":{"added":add,"removed":remove,"changed":changed,"order_changed":order_a!=order_b}})
}

#[cfg(test)]
mod tests{
    use super::*;
    fn draft(title:&str)->ProjectDraft{serde_json::from_value(json!({"title":title,"sources":[],"nodes":[]})).unwrap()}
    #[test]
    fn prepared_journal_survives_either_side_of_active_replace()->Result<()>{
        let dir=tempfile::tempdir()?;let project=dir.path().join("p");std::fs::create_dir(&project)?;
        let original=draft("original");let updated=draft("updated");
        let mut history=Journal::load(dir.path(),&project,Some(&original))?;
        let initial=history.head().unwrap();let prepared=history.prepare(dir.path(),&project,&updated,"save",None)?;
        assert_ne!(initial,prepared);
        let before=Journal::load(dir.path(),&project,Some(&original))?;
        assert_eq!(before.head(),Some(initial.clone()));assert!(before.target(&prepared).is_none());
        let after=Journal::load(dir.path(),&project,Some(&updated))?;
        assert_eq!(after.head(),Some(prepared.clone()));
        assert!(after.require(Some(&initial)).unwrap_err().downcast_ref::<RevisionConflict>().is_some());
        assert_eq!(after.draft(&initial)?.unwrap().title,"original");
        assert_eq!(after.diff(&initial)?.unwrap()["metadata"],json!(["title"]));
        Ok(())
    }
    #[test]
    fn canonical_json_digest_survives_numeric_roundtrip()->Result<()>{
        // Preset styles contain f32 colors, sizes and opacity; ProjectDraft
        // views include f64 coordinates. The JSON float_roundtrip feature
        // preserves their exact representation when journaling and reopening.
        let mut values=Vec::new();
        for n in 1..8192 {
            let f=n as f32/8191.0;
            values.push(json!([f, f64::from(f), n as f64/97.0]));
        }
        let original=json!({"colors":values,"view":[55.756278445332199,37.617515441234567]});
        let read:Value=serde_json::from_slice(&serde_json::to_vec(&original)?)?;
        assert_eq!(digest(&original)?,digest(&read)?);
        Ok(())
    }
    #[test]
    fn history_retention_and_rollback_identity_are_bounded()->Result<()>{
        let dir=tempfile::tempdir()?;let project=dir.path().join("p");std::fs::create_dir(&project)?;
        let mut current=draft("first");
        let mut h=Journal::load(dir.path(),&project,Some(&current))?;
        let first=h.head().unwrap();
        for n in 0..25 {
            let next=draft(&format!("title {n}"));
            let rev=h.prepare(dir.path(),&project,&next,"save",None)?;
            current=next;h=Journal::load(dir.path(),&project,Some(&current))?;
            assert_eq!(h.head(),Some(rev));
            assert!(h.entries.len()<=LIMIT);
        }
        assert!(h.target(&first).is_none());
        let earliest=h.entries.first().unwrap().id();
        let old=h.draft(&earliest)?.unwrap();
        let restored=h.prepare(dir.path(),&project,&old,"rollback",Some(&earliest))?;
        assert_ne!(restored,earliest);
        h=Journal::load(dir.path(),&project,Some(&old))?;
        assert_eq!(h.entries.last().unwrap().restored_from.as_deref(),Some(earliest.as_str()));
        assert_eq!(h.head(),Some(restored));assert_eq!(h.entries.len(),LIMIT);
        Ok(())
    }
}
