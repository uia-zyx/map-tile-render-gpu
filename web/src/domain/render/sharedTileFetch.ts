import {boundedErrorJson} from './renderHttpError';

const delays=[200,400] as const;
const legacyBusy=new Set(['shared renderer busy; retry','expanded renderer busy; retry']);

function abortableDelay(ms:number,signal:AbortSignal){
 return new Promise<void>(resolve=>{
  if(signal.aborted){resolve();return;}
  const finish=()=>{clearTimeout(timer);signal.removeEventListener('abort',finish);resolve();};
  const timer=setTimeout(finish,ms);
  signal.addEventListener('abort',finish,{once:true});
 });
}

function retryDelay(response:Response,backoff:number){
 const retryAfter=response.headers.get('retry-after');
 if(retryAfter===null)return backoff;
 const seconds=/^\d{1,10}$/.test(retryAfter)?Number(retryAfter):NaN;
 const wait=Number.isFinite(seconds)?seconds*1000:Date.parse(retryAfter)-Date.now();
 return Number.isFinite(wait)?Math.max(backoff,Math.min(2000,wait)):backoff;
}

function discard(response:Response){
 void response.body?.cancel().catch(()=>{});
}

/** Keep transient admission retries inside the pending tile request so
 * MapLibre can replace its ancestor fallback as soon as the exact tile arrives. */
export async function fetchSharedTile(
 request:()=>Promise<Response>,signal:AbortSignal,current:()=>boolean,
 pause:(ms:number,signal:AbortSignal)=>Promise<void>=abortableDelay
):Promise<Response|undefined>{
 const live=()=>!signal.aborted&&current();
 for(let attempt=0;live();attempt++){
  const response=await request();
  if(!live()){discard(response);return;}
  const backoff=delays[attempt];
  if(backoff===undefined||(response.status!==503&&response.status!==429))return response;
  const detail=await boundedErrorJson(response.clone()) as {error?:unknown;code?:unknown;retryable?:unknown}|null;
  if(!live()){discard(response);return;}
  const admission=detail?.retryable===true&&(
   (response.status===503&&detail.code==='render_queue_timeout')||
   (response.status===429&&detail.code==='render_queue_full')
  );
  const busy=response.status===503&&detail?.code===undefined&&typeof detail?.error==='string'&&legacyBusy.has(detail.error);
  if(!admission&&!busy)return response;
  discard(response);
  await pause(retryDelay(response,backoff),signal);
 }
}
