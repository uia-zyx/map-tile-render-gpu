/** One saved-composite speculative lane. No client-side image is retained:
 * the normal server cache validates revision, expiration and source lineage
 * again when an actual visible request arrives. */
const HALF=20037508.342789244;
export type PrefetchTile=readonly [number,number,number];
export type PrefetchView={z:number;center:readonly number[];extent:readonly number[]};
const key=([z,x,y]:PrefetchTile)=>z+'/'+x+'/'+y;
const COUNT=4,IDLE_MS=500,REQUEST_MS=4000,RECENT_MS=10000,RECENT_MAX=128;
export function directionalTiles(old:PrefetchView|null,next:PrefetchView):PrefetchTile[]{
 const {z,center,extent}=next;
 if(!old||old.z!==z||!Number.isInteger(z)||z<8||z>22||
    center.length<2||old.center.length<2||extent.length!==4||
    ![...center,...old.center,...extent].every(Number.isFinite))return [];
 const world=2**z, span=2*HALF/world, dx=(center[0]-old.center[0])/span,dy=(old.center[1]-center[1])/span;
 if(Math.max(Math.abs(dx),Math.abs(dy))<0.125)return [];
 const clamp=(v:number)=>Math.max(0,Math.min(world-1,v));
 const loX=clamp(Math.floor((extent[0]+HALF)/span)),hiX=clamp(Math.floor((extent[2]+HALF)/span-1e-10));
 const loY=clamp(Math.floor((HALF-extent[3])/span)),hiY=clamp(Math.floor((HALF-extent[1])/span-1e-10));
 if(loX>hiX||loY>hiY)return [];
 // A single strip immediately beyond the leading edge. Center-first order,
 // independent of viewport width; no full-world tile enumeration.
 const horizontal=Math.abs(dx)>=Math.abs(dy);
 const ahead=horizontal?(dx>0?hiX+1:loX-1):(dy>0?hiY+1:loY-1);
 if(ahead<0||ahead>=world)return [];
 const range=horizontal?[loY,hiY]:[loX,hiX];
 const middle=Math.max(range[0],Math.min(range[1],Math.floor(horizontal?(HALF-center[1])/span:(center[0]+HALF)/span)));
 const out:PrefetchTile[]=[];
 for(let off=0;out.length<COUNT&&off<=range[1]-range[0];off++){
  for(const n of off===0?[middle]:[middle-off,middle+off]){
   if(n<range[0]||n>range[1]||out.length>=COUNT)continue;
   out.push(horizontal?[z,ahead,n]:[z,n,ahead]);
  }
 }
 return out;
}
type Driver={ready:()=>boolean;request:(tile:PrefetchTile,signal:AbortSignal)=>Promise<boolean>};
export class DirectionalPrefetch{
 private last:PrefetchView|null=null;
 private queue:PrefetchTile[]=[];
 private recent=new Map<string,number>();
 private timer:ReturnType<typeof setTimeout>|null=null;
 private active:AbortController|null=null;
 private blocked=false;
 private visible=false;
 private disposed=false;
 constructor(private readonly driver:Driver){}
 private cancel(){
  if(this.timer!==null){clearTimeout(this.timer);this.timer=null;}
  const active=this.active;this.active=null;active?.abort();
 }
 private remember(tile:PrefetchTile){
  const k=key(tile);this.recent.delete(k);this.recent.set(k,Date.now());
  while(this.recent.size>RECENT_MAX)this.recent.delete(this.recent.keys().next().value!);
 }
 private known(tile:PrefetchTile){const t=this.recent.get(key(tile));return t!==undefined&&Date.now()-t<RECENT_MS;}
 /** Called before pan/zoom begins; old successful keys remain safe hints only. */
 pause(){this.cancel();this.queue=[];}
 /** New saved style, refresh or source identity: never reuse old hints. */
 reset(view:PrefetchView|null=null){this.pause();this.recent.clear();this.last=view;this.blocked=false;this.visible=false;}
 moved(view:PrefetchView){
  this.pause();
  const old=this.last;this.last=view;
  if(old&&old.z!==view.z){this.recent.clear();this.visible=false;}
  if(!this.blocked)this.queue=directionalTiles(old,view).filter(t=>!this.known(t));
  this.wake();
 }
 /** Any visible request immediately interrupts an active speculative lane. */
 visibleStarted(){this.cancel();}
 visibleDone(tile:PrefetchTile,success:boolean){
  if(!success){this.failVisible();return;}
  this.visible=true;this.remember(tile);this.wake();
 }
 /** Do not speculate from an incomplete/failed source generation. */
 failVisible(){this.blocked=true;this.pause();}
 dispose(){this.disposed=true;this.pause();this.recent.clear();}
 private wake(){
  if(this.disposed||this.blocked||!this.visible||!this.driver.ready()||this.timer!==null||this.active||!this.queue.length)return;
  this.timer=setTimeout(()=>{this.timer=null;void this.run();},IDLE_MS);
 }
 private async run(){
  if(this.disposed||this.blocked||!this.driver.ready()||this.active)return;
  let tile=this.queue.shift();
  while(tile&&this.known(tile))tile=this.queue.shift();
  if(!tile)return;
  const ctrl=new AbortController();this.active=ctrl;
  const limit=setTimeout(()=>ctrl.abort(),REQUEST_MS);
  let ok=false;
  try{ok=await this.driver.request(tile,ctrl.signal);}catch{/* optional work is never retried */}
  finally{clearTimeout(limit);}
  if(this.active!==ctrl)return; // canceled by motion/visible load/source change
  this.active=null;
  if(ok&&!ctrl.signal.aborted){this.remember(tile);this.wake();}
  else this.queue=[]; // backpressure, partial response, timeout: stop batch
 }
}
export function tileTemplateUrl(template:string,[z,x,y]:PrefetchTile){
 return template.replace('{z}',String(z)).replace('{x}',String(x)).replace('{y}',String(y));
}
