/** One saved-composite speculative lane. No client-side image is retained:
 * the normal server cache validates revision, expiration and source lineage
 * again when an actual visible request arrives. */
const HALF=20037508.342789244;
export type PrefetchTile=readonly [number,number,number];
export type PrefetchView={z:number;center:readonly number[];extent:readonly number[]};
const key=([z,x,y]:PrefetchTile)=>z+'/'+x+'/'+y;
const COUNT=4,IDLE_MS=500,INITIAL_IDLE_MS=1500,REQUEST_MS=4000,RECENT_MS=10000,RECENT_MAX=128;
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
/** Predict one focal adjacent-scale tile and one neighbor per cardinal edge.
 * Zooming out is predicted only after actual zoom-out intent; no coarse sweep.
 * Sorted by recent pan direction, then the focal scale, then the other edges.
 * At most five exact coordinates, independent of viewport dimensions. */
export function intentTiles(old:PrefetchView|null,next:PrefetchView,minZoom=8,maxZoom=22):PrefetchTile[]{
 const {z,center,extent}=next;
 if(!Number.isInteger(z)||z<Math.max(8,minZoom)||z>Math.min(22,maxZoom)||center.length<2||extent.length!==4||
    ![...center,...extent].every(Number.isFinite)||extent[0]>extent[2]||extent[1]>extent[3])return [];
 const world=2**z,span=2*HALF/world;
 const clamp=(n:number)=>Math.max(0,Math.min(world-1,n));
 const x=clamp(Math.floor((center[0]+HALF)/span)),y=clamp(Math.floor((HALF-center[1])/span));
 const loX=clamp(Math.floor((extent[0]+HALF)/span)),hiX=clamp(Math.floor((extent[2]+HALF)/span-1e-10));
 const loY=clamp(Math.floor((HALF-extent[3])/span)),hiY=clamp(Math.floor((HALF-extent[1])/span-1e-10));
 const candidates:{tile:PrefetchTile;dx:number;dy:number}[]=[
  {tile:[z,hiX+1,y],dx:1,dy:0},{tile:[z,loX-1,y],dx:-1,dy:0},
  {tile:[z,x,hiY+1],dx:0,dy:1},{tile:[z,x,loY-1],dx:0,dy:-1},
 ];
 const edges=candidates.filter(e=>e.tile[1]>=0&&e.tile[1]<world&&e.tile[2]>=0&&e.tile[2]<world);
 const dx=old?.z===z?(center[0]-old.center[0])/span:0,dy=old?.z===z?(old.center[1]-center[1])/span:0;
 const pan=Number.isFinite(dx)&&Number.isFinite(dy)&&Math.max(Math.abs(dx),Math.abs(dy))>=.125;
 if(pan)edges.sort((a,b)=>(b.dx*dx+b.dy*dy)-(a.dx*dx+a.dy*dy));
 const zoomOut=!!old&&old.z>z;
 const target=zoomOut&&z-1>=Math.max(8,minZoom)?z-1:z+1;
 const focal:PrefetchTile|null=target<=Math.min(22,maxZoom)?[target,
  Math.max(0,Math.min(2**target-1,Math.floor((center[0]+HALF)/(2*HALF/2**target)))),
  Math.max(0,Math.min(2**target-1,Math.floor((HALF-center[1])/(2*HALF/2**target))))]:null;
 const out:PrefetchTile[]=edges.map(e=>e.tile);
 if(focal)out.splice(pan?1:0,0,focal);
 return out;
}
type Driver={ready:()=>boolean;trace?:(event:string,state:unknown)=>void;request:(tile:PrefetchTile,signal:AbortSignal)=>Promise<boolean>};
export class DirectionalPrefetch{
 private last:PrefetchView|null=null;
 private queue:PrefetchTile[]=[];
 private recent=new Map<string,number>();
 private timer:ReturnType<typeof setTimeout>|null=null;
 private active:AbortController|null=null;
 private deadline:ReturnType<typeof setTimeout>|null=null;
 private blocked=false;
 private visible=false;
 private initial=true;
 private visibleZooms=new Set<number>();
 private disposed=false;
 constructor(private readonly driver:Driver,private readonly minZoom=8,private readonly maxZoom=22){}
 private trace(event:string){this.driver.trace?.(event,{queue:this.queue.map(key),zoom:this.last?.z,center:this.last?.center,active:!!this.active,blocked:this.blocked,visible:this.visible,visibleZooms:[...this.visibleZooms],ready:this.driver.ready()});}
 private cancel(){
  if(this.timer!==null){clearTimeout(this.timer);this.timer=null;}
  if(this.deadline!==null){clearTimeout(this.deadline);this.deadline=null;}
  // Retain ownership until fetch actually settles, even after abort.
  this.active?.abort();
 }
 private remember(tile:PrefetchTile){
  const k=key(tile);this.recent.delete(k);this.recent.set(k,Date.now());
  while(this.recent.size>RECENT_MAX)this.recent.delete(this.recent.keys().next().value!);
 }
 private known(tile:PrefetchTile){const t=this.recent.get(key(tile));return t!==undefined&&Date.now()-t<RECENT_MS;}
 /** Called before pan/zoom begins; old successful keys remain safe hints only. */
 pause(){this.cancel();this.queue=[];this.trace('pause');}
 /** New saved style, refresh or source identity: never reuse old hints. */
 reset(view:PrefetchView|null=null){this.pause();this.recent.clear();this.last=view;this.blocked=false;this.visible=false;this.initial=true;this.visibleZooms.clear();
  if(view)this.queue=intentTiles(null,view,this.minZoom,this.maxZoom);}
 moved(view:PrefetchView){
  this.pause();
  const old=this.last;this.last=view;
  if(old&&old.z!==view.z)this.visible=this.visibleZooms.has(view.z);
  if(old&&(old.z!==view.z||Math.hypot(view.center[0]-old.center[0],view.center[1]-old.center[1])>2*HALF/2**view.z*.125))this.initial=false;
  if(!this.blocked)this.queue=intentTiles(old,view,this.minZoom,this.maxZoom).filter(t=>!this.known(t));
  this.trace('moved');this.wake();
 }
 /** Any visible request immediately interrupts an active speculative lane. */
 visibleStarted(){this.cancel();this.trace('visibleStarted');}
 visibleDone(tile:PrefetchTile,success:boolean){
  if(!success){this.failVisible();return;}
  this.visibleZooms.add(tile[0]);if(!this.last||tile[0]===this.last.z)this.visible=true;this.remember(tile);this.trace('visibleDone');this.wake();
 }
 /** Do not speculate from an incomplete/failed source generation. */
 failVisible(){this.blocked=true;this.pause();this.trace('failVisible');}
 dispose(){this.disposed=true;this.pause();this.recent.clear();}
 private wake(){
  this.trace('wake');
  if(this.disposed||this.blocked||!this.visible||!this.driver.ready()||this.timer!==null||this.active||!this.queue.length)return;
  this.timer=setTimeout(()=>{this.timer=null;void this.run();},this.initial?INITIAL_IDLE_MS:IDLE_MS);
 }
 private async run(){
  this.trace('run');
  if(this.disposed||this.blocked||!this.driver.ready()||this.active)return;
  let tile=this.queue.shift();
  while(tile&&this.known(tile))tile=this.queue.shift();
  if(!tile)return;
  const ctrl=new AbortController();this.active=ctrl;
  let timedOut=false;
  const limit=setTimeout(()=>{timedOut=true;ctrl.abort();},REQUEST_MS);this.deadline=limit;
  let ok=false;
  try{ok=await this.driver.request(tile,ctrl.signal);}catch{/* optional work is never retried */}
  finally{clearTimeout(limit);if(this.deadline===limit)this.deadline=null;}
  if(this.active!==ctrl)return;
  this.active=null;
  if(this.disposed)return;
  if(ctrl.signal.aborted&&!timedOut){this.wake();return;} // a newer visible intent may now be ready
  if(ok&&!ctrl.signal.aborted){this.initial=false;this.remember(tile);this.wake();}
  else this.queue=[]; // backpressure, partial response, timeout: stop batch
 }
}
export function tileTemplateUrl(template:string,[z,x,y]:PrefetchTile){
 return template.replace('{z}',String(z)).replace('{x}',String(x)).replace('{y}',String(y));
}
