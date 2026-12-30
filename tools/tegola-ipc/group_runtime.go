//go:build linux

package main

import (
 "context"
 "crypto/rand"
 "crypto/sha256"
 "encoding/hex"
 "io"
 "os"
 "path/filepath"
 "syscall"
 "time"

 "github.com/go-spatial/geom/slippy"
  "github.com/go-spatial/tegola/cache"
)

type pendingGroupBatch struct {
 key cache.Key // parent lock identity only, never persisted
 token,sha,path string
 size int
 rawSHA string
 receipts []groupReceipt
 expires time.Time
 publishing bool
}
func (r *runtime) expireGroupsLocked(){
 now:=time.Now()
 for k,e:=range r.groupPending{
  if !e.publishing&&!now.Before(e.expires){os.Remove(e.path);delete(r.groupPending,k);delete(r.groupTokens,e.token)}
 }
 for token,e:=range r.groupFinished{if !now.Before(e.expires){delete(r.groupFinished,token)}}
}
func (r *runtime) finishGroupsLocked(e *pendingGroupBatch,abort bool,result response){
 os.Remove(e.path);delete(r.groupPending,e.key.String());delete(r.groupTokens,e.token)
 if len(r.groupFinished)>=64{for k:=range r.groupFinished{delete(r.groupFinished,k);break}}
 r.groupFinished[e.token]=finishedEntry{sha:e.sha,abort:abort,expires:time.Now().Add(pendingTTL),result:result}
}
func (r *runtime) groupLayerSelection(names []string)(map[string]bool,error){
 allowed:=map[string]bool{}
 for _,l:=range r.m.Layers{allowed[l.MVTName()]=true}
 selected:=map[string]bool{}
 for _,n:=range names{if !groupName(n)||!allowed[n]||selected[n]{return nil,errGroupSelection};selected[n]=true}
 if len(selected)==0||len(selected)>maxProjectLayers{return nil,errGroupSelection};return selected,nil
}
type groupSelectionError struct{}
func(groupSelectionError)Error()string{return "invalid exact source group selection"}
var errGroupSelection=groupSelectionError{}
func groupKey(parent cache.Key,group string)cache.Key{parent.LayerName=group;return parent}
// Verify the durable fence before reuse. An unproven shard is never a hit.
func(r *runtime) groupReady(ctx context.Context,key cache.Key)([]byte,bool,string){
 k:=key.String();if !safeParents(r.root,k){return nil,false,"cache_path_invalid"}
 p:=filepath.Join(r.root,k);info,err:=os.Lstat(p)
 if err==nil&&(!info.Mode().IsRegular()||info.Size()<0||info.Size()>maxTile){return nil,false,"cache_file_invalid"}
 if err!=nil&&!os.IsNotExist(err){return nil,false,"cache_read_failed"}
 raw,hit,err:=r.c.Get(ctx,&key);if err!=nil{return nil,false,"cache_read_failed"}
 if !hit{if _,e:=os.Lstat(p+".rms-proof.json");e==nil||!os.IsNotExist(e){return nil,false,"cache_proof_without_file"};return nil,false,""}
 if !validGzip(raw){return nil,false,"cache_format_invalid"}
 valid,err:=r.readProof(p,proofExpected(key,raw));if err!=nil{return nil,false,"cache_proof_mismatch"}
 return raw,valid,""
}
func (r *runtime) prepareGroups(ctx context.Context,req request)response{
 if !r.groupLayout||req.Z==nil||req.X==nil||req.Y==nil||req.Token!=""||req.SHA!=""{return response{Error:"invalid_request"}}
 z,x,y:=*req.Z,*req.X,*req.Y
 if z>22||x>=1<<z||y>=1<<z{return response{Error:"xyz_out_of_range"}}
 if z>r.cap{shift:=z-r.cap;x>>=shift;y>>=shift;z=r.cap}
 chosen,err:=r.groupLayerSelection(req.Groups);if err!=nil{return response{Error:"invalid_group_selection"}}
 parent:=cache.Key{MapName:r.m.Name,Z:z,X:x,Y:y};k:=parent.String()
 lock:=r.shard(k);lock.Lock();defer lock.Unlock()
 if ctx.Err()!=nil{return response{Error:"deadline"}}
 m:=r.m;m.Layers=nil;missing:=[]string{}
 // Retain original exact map layer ordering, never substring matching.
 for _,l:=range r.m.Layers{
  n:=l.MVTName();if !chosen[n]{continue}
  if r.pageSQL[n]!=""{if _,pageReady,err:=readCompleteParentReceipt(r.root,parent,n);err!=nil{return response{Error:"cache_proof_mismatch"}}else if pageReady{if _,ordinaryReady,code:=r.groupReady(ctx,groupKey(parent,n));code!=""||ordinaryReady{return response{Error:"cache_proof_collision"}};return response{Error:"paged_parent_ready"}}
    r.pageMu.Lock();r.expirePagesLocked();pending:=r.pagePending[groupKey(parent,n).String()]!=nil;r.pageMu.Unlock();if pending{return response{Error:"group_pending"}}
  }
  _,ready,code:=r.groupReady(ctx,groupKey(parent,n));if code!=""{return response{Error:code}}
  if !ready{m.Layers=append(m.Layers,l);missing=append(missing,n)}
 }
 if len(missing)==0{return response{OK:true,Hit:true,Z:z,X:x,Y:y,Key:k}}
 r.groupMu.Lock();r.expireGroupsLocked()
 if r.groupPending[k]!=nil{r.groupMu.Unlock();return response{Error:"group_pending"}}
 if len(r.groupPending)+r.groupReserved>=maxPending{r.groupMu.Unlock();return response{Error:"pending_budget"}}
 r.groupReserved++;r.groupMu.Unlock()
 defer func(){r.groupMu.Lock();r.groupReserved--;r.groupMu.Unlock()}()
 random:=make([]byte,16);if _,err=rand.Read(random);err!=nil{return response{Error:"token_failed"}}
 token:=hex.EncodeToString(random);reserve,err:=r.reserveRoot(ctx,token)
 if err!=nil{return response{Error:"root_pending_budget"}};defer os.Remove(reserve)
 raw,err:=m.Encode(ctx,slippy.Tile{Z:slippy.Zoom(z),X:x,Y:y},nil)
 if err!=nil{return encodeFailure(ctx,err)}
 if code,expanded:=gzipFailure(raw);code!=""{failure:=response{Error:code,Bytes:len(raw),ExpandedBytes:expanded};if code=="compressed_budget"||code=="expanded_budget"{if len(missing)==1{if size,err:=inspectSingleGroupSize(raw,missing[0]);err==nil{failure.GroupSizes=[]groupSizeDiagnostic{size}}}else{failure.GroupSizes,_=inspectGroupSizes(raw,missing)}};return failure}
 bundle,err:=splitGroupBundle(raw,missing);if err!=nil{if err.Error()=="sum compressed group budget"{return response{Error:"group_compressed_budget",Bytes:len(raw)}};return response{Error:"group_frame_or_budget"}}
 packed,err:=bundle.pack();if err!=nil{if err.Error()=="sum compressed group budget"{return response{Error:"group_compressed_budget",Bytes:len(raw)}};return response{Error:"group_frame_or_budget"}}
 if ctx.Err()!=nil{return response{Error:"deadline"}}
 stage:=filepath.Join(r.pendingDir,token+".groups");f,err:=os.OpenFile(stage,os.O_WRONLY|os.O_CREATE|os.O_EXCL|syscall.O_NOFOLLOW,0600)
 if err!=nil{return response{Error:"stage_write_failed"}}
 if _,err=f.Write(packed);err==nil{err=f.Sync()};closeErr:=f.Close()
 if err!=nil||closeErr!=nil{os.Remove(stage);return response{Error:"stage_write_failed"}}
 digest:=sha256.Sum256(packed)
 e:=&pendingGroupBatch{key:parent,token:token,sha:hex.EncodeToString(digest[:]),path:stage,size:len(packed),rawSHA:hex.EncodeToString(bundle.rawSHA[:]),receipts:bundle.receipts(),expires:time.Now().Add(pendingTTL)}
 r.groupMu.Lock();r.groupPending[k]=e;r.groupTokens[token]=e;r.groupMu.Unlock()
 return response{OK:true,Prepared:true,Z:z,X:x,Y:y,Key:k,Token:token,StagingKey:filepath.Base(r.pendingDir)+"/"+filepath.Base(stage),Bytes:e.size,SHA256:e.sha,AggregateSHA:e.rawSHA,Groups:e.receipts}
}
func(r *runtime) publishGroups(ctx context.Context,req request,abort bool)response{
 if !r.groupLayout||req.Z!=nil||req.X!=nil||req.Y!=nil||len(req.Groups)!=0||len(req.Token)!=32||len(req.SHA)!=64{return response{Error:"invalid_token"}}
 r.groupMu.Lock();r.expireGroupsLocked();e:=r.groupTokens[req.Token];finished,done:=r.groupFinished[req.Token];r.groupMu.Unlock()
 if done&&finished.sha==req.SHA&&finished.abort==abort{return finished.result}
 if e==nil||e.sha!=req.SHA{return response{Error:"stale_token"}}
 lock:=r.shard(e.key.String());lock.Lock();defer lock.Unlock()
 r.groupMu.Lock()
 if r.groupTokens[req.Token]!=e||!time.Now().Before(e.expires){finished,done:=r.groupFinished[req.Token];r.groupMu.Unlock();if done&&finished.sha==req.SHA&&finished.abort==abort{return finished.result};return response{Error:"stale_token"}}
 if abort{out:=response{OK:true};r.finishGroupsLocked(e,true,out);r.groupMu.Unlock();return out}
 e.publishing=true;r.groupMu.Unlock()
 defer func(){r.groupMu.Lock();if r.groupTokens[e.token]==e{e.publishing=false};r.groupMu.Unlock()}()
 if ctx.Err()!=nil{return response{Error:"deadline"}}
 info,err:=os.Lstat(e.path);if err!=nil||!info.Mode().IsRegular()||info.Size()!=int64(e.size){return response{Error:"stage_file_invalid"}}
 f,err:=os.OpenFile(e.path,os.O_RDONLY|syscall.O_NOFOLLOW,0);if err!=nil{return response{Error:"stage_read_failed"}}
 packed,err:=io.ReadAll(io.LimitReader(f,groupMaxBundle+1));f.Close()
 if err!=nil||len(packed)!=e.size{return response{Error:"stage_read_failed"}}
 sum:=sha256.Sum256(packed);if hex.EncodeToString(sum[:])!=e.sha{return response{Error:"stage_hash_mismatch"}}
 bundle,err:=unpackGroupBundle(packed);if err!=nil||hex.EncodeToString(bundle.rawSHA[:])!=e.rawSHA{return response{Error:"group_frame_or_budget"}}
 // Before touching durable files, validate exact authorized selected set
 // and existing proof identity for every shard. Group proofs publish only
 // validated bytes and remain independently reusable after a crash.
 receipts:=bundle.receipts();if len(receipts)!=len(e.receipts){return response{Error:"stage_hash_mismatch"}}
 for i,s:=range bundle.shards{if r.pageSQL[s.name]!=""{if _,ready,err:=readCompleteParentReceipt(r.root,e.key,s.name);err!=nil{return response{Error:"cache_proof_mismatch"}}else if ready{return response{Error:"paged_parent_ready"}};r.pageMu.Lock();pending:=r.pagePending[groupKey(e.key,s.name).String()]!=nil;r.pageMu.Unlock();if pending{return response{Error:"group_pending"}}};if receipts[i]!=e.receipts[i]{return response{Error:"stage_hash_mismatch"}};raw,ready,code:=r.groupReady(ctx,groupKey(e.key,s.name));if code!=""{return response{Error:code}};if ready&&proofExpected(groupKey(e.key,s.name),raw).SHA!=receipts[i].SHA{return response{Error:"cache_proof_collision"}}}
 for _,s:=range bundle.shards{
  key:=groupKey(e.key,s.name);_,ready,code:=r.groupReady(ctx,key);if code!=""{return response{Error:code}}
  if ready{continue};if ctx.Err()!=nil{return response{Error:"deadline"}}
  path:=filepath.Join(r.root,key.String())
  if _,err:=os.Lstat(path+"-tmp");err==nil||!os.IsNotExist(err){return response{Error:"cache_temp_collision"}}
  if err=r.c.Set(ctx,&key,s.gzip);err!=nil{return response{Error:"cache_write_failed"}}
  published,err:=os.OpenFile(path,os.O_RDONLY|syscall.O_NOFOLLOW,0);if err!=nil{return response{Error:"cache_sync_failed"}};err=published.Sync();published.Close();if err!=nil{return response{Error:"cache_sync_failed"}}
  dir,err:=os.Open(filepath.Dir(path));if err!=nil{return response{Error:"cache_sync_failed"}};err=dir.Sync();dir.Close();if err!=nil{return response{Error:"cache_sync_failed"}}
  if err=r.writeProof(path,proofExpected(key,s.gzip));err!=nil{return response{Error:"cache_proof_publish_failed"}}
 }
 out:=response{OK:true,Z:e.key.Z,X:e.key.X,Y:e.key.Y,Key:e.key.String(),Bytes:e.size,SHA256:e.sha,AggregateSHA:e.rawSHA,Groups:e.receipts}
 r.groupMu.Lock();r.finishGroupsLocked(e,false,out);r.groupMu.Unlock();return out
}
