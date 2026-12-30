import {useEffect,useState} from 'react';

/** A status request is cheap, but an idle archive panel used to poll forever.
 *  Read at entry/refresh/visibility return; poll only a current running job.
 *  A mutation suspends and cancels outstanding reads before its result is used. */
export type ArchiveJobState='idle'|'running'|'publishing'|'complete'|'failed'|'cancelled';
export const archiveJobRunning=(state:ArchiveJobState)=>state==='running'||state==='publishing';
export function archivePollDelay(state:ArchiveJobState,failed:boolean,failures:number):number|null{
 if(!archiveJobRunning(state))return null;
 return failed?Math.min(10000,1500*2**Math.min(3,failures)):1200;
}
export function useArchiveJobStatus<T extends {state:ArchiveJobState}>(endpoint:string,busy:boolean,initial:T){
 const [job,setJob]=useState<T>(initial),[statusUnavailable,setUnavailable]=useState(false),[refreshKey,setRefreshKey]=useState(0);
 // A mutation moves the state; restarting the effect performs one authoritative
 // read and then either follows the running job or stops at its terminal state.
 useEffect(()=>{
  if(busy)return;
  let live=true,timer:ReturnType<typeof setTimeout>|undefined,controller:AbortController|undefined,failures=0;
  let state=job.state;
  const clear=()=>{clearTimeout(timer);controller?.abort();controller=undefined;};
  const visible=()=>document.visibilityState!=='hidden';
  const poll=async()=>{
   if(!live||!visible()||controller)return;
   const ctrl=new AbortController();controller=ctrl;
   let failed=false;
   try{
    const response=await fetch(endpoint,{cache:'no-store',signal:ctrl.signal});
    if(!response.ok)throw Error('Archive status unavailable');
    const next=await response.json() as T;
    if(!live||ctrl.signal.aborted)return;
    state=next.state;failures=0;setUnavailable(false);
    setJob(old=>JSON.stringify(old)===JSON.stringify(next)?old:next);
   }catch{
    if(!live||ctrl.signal.aborted)return;
    failed=true;failures++;setUnavailable(true);
   }finally{
    if(controller===ctrl)controller=undefined;
    if(live&&!ctrl.signal.aborted&&visible()){
     const delay=archivePollDelay(state,failed,failures);
     if(delay!==null)timer=setTimeout(()=>void poll(),delay);
    }
   }
  };
  const visibility=()=>{clear();if(visible())void poll();};
  document.addEventListener('visibilitychange',visibility);
  void poll();
  return()=>{live=false;clear();document.removeEventListener('visibilitychange',visibility);};
 },[endpoint,busy,refreshKey]); // State returned by a poll is handled by that same effect.
 return {job,setJob,statusUnavailable,refresh:()=>setRefreshKey(n=>n+1)};
}
