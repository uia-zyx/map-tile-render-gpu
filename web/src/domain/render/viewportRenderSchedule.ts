/** Coalesce MapLibre's moveend/resize notifications without stopping an
 * identical in-flight render. Real movement stops both pending and active
 * work, so an old debounce callback cannot start while the camera is moving. */
export function viewportRenderSchedule<T>(
 read:()=>{key:string;value:T}|null,
 run:(value:T,key:string,controller:AbortController)=>Promise<void>,
 isMoving:()=>boolean,
 delay=250
){
 let timer:ReturnType<typeof setTimeout>|undefined;
 let current:AbortController|null=null;
 let identity='';
 let disposed=false;
 const clear=()=>{clearTimeout(timer);timer=undefined;};
 const abort=()=>{current?.abort();current=null;};
 const schedule=()=>{
  clear();
  if(disposed||isMoving())return;
  timer=setTimeout(()=>{
   timer=undefined;
   if(disposed||isMoving())return;
   const next=read();
   if(!next){abort();identity='';return;}
   if(next.key===identity)return;
   abort();identity=next.key;
   const ctrl=new AbortController();current=ctrl;
   void run(next.value,next.key,ctrl).finally(()=>{
    if(current===ctrl)current=null;
   });
  },delay);
 };
 return {
  schedule,
  moving:()=>{
   // MapLibre.resize emits synthetic movestart/moveend although the camera
   // itself is stationary. Leave identical pending/active renders alone.
   if(!isMoving())return false;
   clear();if(current){abort();identity='';}return true;
  },
  current:()=>current,
  dispose:()=>{disposed=true;clear();abort();}
 };
}
