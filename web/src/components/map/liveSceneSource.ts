import type {TegolaCacheStatus} from '../../domain/types';

/** Physical source-area cap only when the visible geometry consists of
 * clipped MVT. Complete retained or local geometry can still use z11–22. */
export function liveSourceZoomLimit(cache:TegolaCacheStatus|undefined,visibleIds:readonly string[],directSql:boolean):number|undefined{
 if(directSql||!cache?.selected||!cache.available||!Array.isArray(cache.live3d_volume_source_ids)||!Array.isArray(cache.live3d_clipped_source_ids))return undefined;
 const cap=cache.maxzoom;if(typeof cap!=='number'||!Number.isInteger(cap)||cap<0||cap>22)return undefined;
 if(!visibleIds.some(id=>cache.live3d_clipped_source_ids!.includes(id))||visibleIds.some(id=>cache.live3d_volume_source_ids!.includes(id)))return undefined;
 return cap;
}

const queueCodes=new Set(['render_queue_timeout','render_queue_full']);
function waitForRetry(ms:number,signal:AbortSignal):Promise<void>{
 return new Promise((resolve,reject)=>{
  if(signal.aborted){reject(signal.reason??new DOMException('Aborted','AbortError'));return}
  const abort=()=>{clearTimeout(timer);reject(signal.reason??new DOMException('Aborted','AbortError'))};
  const timer=setTimeout(()=>{signal.removeEventListener('abort',abort);resolve()},ms);
  signal.addEventListener('abort',abort,{once:true});
 });
}
/** Only explicitly retryable, typed admission errors may retry. Never retry
 * unauthorized, invalid geometry, source coverage, or generic HTTP errors. */
export async function fetchLiveModel(url:string,signal:AbortSignal,onWaiting:()=>void,fetcher:typeof fetch=fetch,wait=waitForRetry):Promise<Response>{
 for(let attempt=0;;attempt++){
  signal.throwIfAborted();
  const response=await fetcher(url,{signal});
  if(response.ok)return response;
  let body:unknown;
  try{body=await response.json()}catch{body=undefined}
  signal.throwIfAborted();
  const problem=body&&typeof body==='object'?body as Record<string,unknown>:{};
  const queueBusy=(response.status===429||response.status===503||response.status===504)&&problem.retryable===true&&typeof problem.code==='string'&&queueCodes.has(problem.code);
  if(queueBusy){
   if(attempt>=2)throw new Error('queue-busy');
   onWaiting();await wait(400*2**attempt,signal);continue;
  }
  const message=typeof problem.error==='string'?problem.error.slice(0,240):'';
  if(message.includes('region has no supported 3D geometry'))throw new Error('empty-region');
  throw new Error(message||('HTTP '+response.status));
 }
}
