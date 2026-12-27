/** Shared renderer admission is bounded on the server. Retry only its exact
 * transient busy response, not a source failure, partial PNG or other status.
 * The caller's two request lanes remain held through this bounded backoff. */
import {boundedErrorJson} from './renderHttpError';
const delays=[200,400,800,1600,3200] as const;
function abortableDelay(ms:number,signal:AbortSignal){
 return new Promise<void>((resolve)=>{
  if(signal.aborted){resolve();return;}
  const finish=()=>{clearTimeout(timer);signal.removeEventListener('abort',finish);resolve();};
  const timer=setTimeout(finish,ms);signal.addEventListener('abort',finish,{once:true});
 });
}
export async function fetchSharedTile(
 request:()=>Promise<Response>,signal:AbortSignal,current:()=>boolean,
 pause:(ms:number,signal:AbortSignal)=>Promise<void>=abortableDelay
):Promise<Response|undefined>{
 if(signal.aborted||!current())return;
 let response=await request();
 for(const ms of delays){
  if(response.status!==503||signal.aborted||!current())break;
  const detail=await boundedErrorJson(response.clone()) as {error?:unknown;code?:unknown}|null;
  if(detail?.code!==undefined||detail?.error!=='shared renderer busy; retry')break;
  await pause(ms,signal);
  if(signal.aborted||!current())return;
  response=await request();
 }
 return signal.aborted||!current()?undefined:response;
}
