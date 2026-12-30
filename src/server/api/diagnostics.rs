//! Private, bounded diagnostics owned by one immutable active render snapshot.
//! Reports contain only operator-visible stable IDs and safe failure codes.
//! The receipt is not an authentication mechanism; project routing enforces scope.
use map_tile_render_gpu::source_failure::SourceFailureKind;
use serde::Serialize;
use std::{collections::{BTreeSet,VecDeque},sync::{Mutex,atomic::{AtomicU64,Ordering}},time::{Duration,Instant}};
use sha2::{Digest,Sha256};

/// Internal distinction between an explicitly recoverable configured source
/// and every other render failure. Strict callers always receive their
/// original sanitized ApiError; only explicit composite preview may omit.
pub(super) enum SourceRenderFailure {
    Recoverable{kind:SourceFailureKind,source_idx:usize,strict:super::ApiError},
    Fatal(super::ApiError),
}
impl From<super::ApiError> for SourceRenderFailure{fn from(e:super::ApiError)->Self{Self::Fatal(e)}}
impl SourceRenderFailure {
    // Retain typed source errors before reducing them to the same sanitized
    // strict HTTP failure. All other errors still abort the composite.
    pub fn from_source(e:anyhow::Error,source_idx:usize)->Self{
        let kind=e.downcast_ref::<map_tile_render_gpu::source_failure::SourceFailure>().map(|f|f.0);
        let strict=super::fail(e);
        match kind{Some(kind)=>Self::Recoverable{kind,source_idx,strict},None=>Self::Fatal(strict)}
    }
    pub fn strict(self)->super::ApiError{match self{Self::Recoverable{strict,..}|Self::Fatal(strict)=>strict}}
    pub fn recoverable(&self)->Option<(SourceFailureKind,usize)>{match self{Self::Recoverable{kind,source_idx,..}=>Some((*kind,*source_idx)),Self::Fatal(_)=>None}}
}
const MAX_REPORTS:usize=32;
const MAX_ISSUES:usize=128;
const TTL:Duration=Duration::from_secs(60);
static NEXT_ID:AtomicU64=AtomicU64::new(1);
#[derive(Clone,Copy,Debug,Serialize)]
pub(super) struct DiagnosticTile {pub z:u8,pub x:u32,pub y:u32}
#[derive(Clone,Debug,Serialize)]
pub(super) struct LayerIssue {
    pub layer_id:String,
    pub source_alias:Option<String>,
    pub code:SourceFailureKind,
    /// A target depending on a failed mask must omit its entire geometry.
    pub mask_source_id:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub reason:Option<String>,
}
#[derive(Clone,Debug,Serialize)]
pub(super) struct Report {
    pub tile:DiagnosticTile,
    pub requested:usize,
    pub rendered:usize,
    pub issues:Vec<LayerIssue>,
    pub all_failed:bool,
}
pub(super) fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=80&&id.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_'||c==b'-')}
impl Report {
    pub fn new(tile:DiagnosticTile,requested:usize,rendered:usize,issues:Vec<LayerIssue>)->Option<Self>{
        if tile.z>22||tile.x>=1u32<<tile.z||tile.y>=1u32<<tile.z || requested>MAX_ISSUES||rendered>requested||issues.is_empty()||issues.len()>MAX_ISSUES||rendered+issues.len()!=requested{return None;}
        let mut layer_ids=BTreeSet::new();
        if issues.iter().any(|i|!valid_id(&i.layer_id)||!layer_ids.insert(i.layer_id.as_str())||i.source_alias.as_ref().is_some_and(|v|!valid_id(v))||i.mask_source_id.as_ref().is_some_and(|v|!valid_id(v))||i.reason.as_ref().is_some_and(|v|!valid_id(v))){return None;}
        drop(layer_ids);Some(Self{tile,requested,rendered,issues,all_failed:rendered==0})
    }
}
struct Entry {id:String,expires:Instant,report:Report}
#[derive(Default)]
pub(super) struct DiagnosticStore{entries:Mutex<VecDeque<Entry>>}
impl DiagnosticStore{
    pub fn record(&self,report:Report)->String{self.record_at(report,Instant::now())}
    fn record_at(&self,report:Report,now:Instant)->String{
        let seq=NEXT_ID.fetch_add(1,Ordering::Relaxed);
        let mut hash=Sha256::new();hash.update(seq.to_be_bytes());hash.update(std::process::id().to_be_bytes());
        hash.update(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos().to_be_bytes());
        let id=hash.finalize()[..16].iter().map(|b|format!("{b:02x}")).collect::<String>();
        let mut items=self.entries.lock().unwrap_or_else(|e|e.into_inner());items.retain(|e|e.expires>now);
        while items.len()>=MAX_REPORTS{items.pop_front();}items.push_back(Entry{id:id.clone(),expires:now+TTL,report});id
    }
    pub fn get(&self,id:&str)->Option<Report>{self.get_at(id,Instant::now())}
    fn get_at(&self,id:&str,now:Instant)->Option<Report>{
        if id.len()!=32||!id.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()){return None;}
        let mut items=self.entries.lock().unwrap_or_else(|e|e.into_inner());items.retain(|e|e.expires>now);items.iter().find(|e|e.id==id).map(|e|e.report.clone())
    }
    pub fn receipt_count(&self)->usize{let now=Instant::now();let mut items=self.entries.lock().unwrap_or_else(|e|e.into_inner());items.retain(|e|e.expires>now);items.len()}
}
pub(super) async fn receipt(app:super::Shared,id:String)->super::ApiResult<super::Response>{
    use super::{ApiError,StatusCode,IntoResponse,Json,header};
    if super::request_guard::public_viewer_enabled(){return Err(ApiError(StatusCode::FORBIDDEN,"partial diagnostics disabled in public viewer".into()));}
    let report=app.diagnostics.get(&id).ok_or_else(||ApiError(StatusCode::NOT_FOUND,"partial diagnostics receipt expired or unavailable".into()))?;
    Ok(([(header::CACHE_CONTROL,"no-store")],Json(report)).into_response())
}
pub(super) async fn root_receipt(super::State(app):super::State<super::Shared>,super::AxPath(id):super::AxPath<String>)->super::ApiResult<super::Response>{receipt(app,id).await}
#[cfg(test)]
mod tests{
    use super::*;
    fn report()->Report{Report::new(DiagnosticTile{z:2,x:1,y:2},2,1,vec![LayerIssue{layer_id:"roads".into(),source_alias:Some("configured-db".into()),code:SourceFailureKind::MissingRelation,mask_source_id:None,reason:None}]).unwrap()}
    #[test]
    fn receipts_expire_and_are_snapshot_private(){let a=DiagnosticStore::default();let b=DiagnosticStore::default();let now=Instant::now();let id=a.record_at(report(),now);assert!(a.get_at(&id,now+Duration::from_secs(59)).is_some());assert!(b.get_at(&id,now).is_none());assert!(a.get_at(&id,now+Duration::from_secs(60)).is_none());assert_ne!(id,b.record_at(report(),now));}
    #[test]
    fn bounded_issues_and_reports(){let a=DiagnosticStore::default();let now=Instant::now();let old=a.record_at(report(),now);for _ in 0..MAX_REPORTS{a.record_at(report(),now);}assert_eq!(a.receipt_count(),MAX_REPORTS);assert!(a.get_at(&old,now).is_none());let issue=report().issues.pop().unwrap();assert!(Report::new(DiagnosticTile{z:1,x:0,y:0},2,0,vec![issue.clone(),issue.clone()]).is_none());assert!(Report::new(DiagnosticTile{z:1,x:0,y:0},1,0,vec![issue]).unwrap().all_failed);}
}
