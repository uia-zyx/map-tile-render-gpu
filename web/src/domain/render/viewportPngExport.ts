const SIZE=256;
const MAX_AXIS=8192,MAX_PIXELS=32*1024*1024;
type Tile={x:number;y:number;column:number;row:number};
export type PngPlan={z:number;width:number;height:number;tiles:Tile[]};
export type PngSelection={z:number;west:number;south:number;east:number;north:number;lon:number;lat:number};
const wrap=(x:number,n:number)=>((x%n)+n)%n;
const yAt=(lat:number,n:number)=>Math.max(0,Math.min(n,(1-Math.asinh(Math.tan(Math.max(-85.0511287798066,Math.min(85.0511287798066,lat))*Math.PI/180))/Math.PI)*n/2));
const xAt=(lon:number,n:number)=>(lon+180)/360*n;
// Treat an almost integral floating tile edge as exact, avoiding a spurious row.
const edge=(v:number)=>Math.abs(v-Math.round(v))<1e-8?Math.round(v):v;
export function planViewportPng(s:PngSelection,centerOnly:boolean):PngPlan{
 if(!Number.isInteger(s.z)||s.z<0||s.z>22||![s.west,s.south,s.east,s.north,s.lon,s.lat].every(Number.isFinite))throw Error('Карта ещё не готова.');
 const n=2**s.z;
 if(centerOnly)return {z:s.z,width:SIZE,height:SIZE,tiles:[{x:wrap(Math.floor(edge(xAt(s.lon,n))),n),y:Math.min(n-1,Math.floor(edge(yAt(s.lat,n)))),column:0,row:0}]};
 // MapLibre reports unwrapped longitude bounds with world copies; a wrapped
 // east bound (e.g. west=179, east=-179) represents a dateline crossing.
 let east=s.east;
 if(east<s.west)east+=360*Math.ceil((s.west-east)/360);
 const left=Math.floor(edge(xAt(s.west,n))),right=Math.ceil(edge(xAt(east,n)));
 const top=Math.floor(edge(yAt(s.north,n))),bottom=Math.ceil(edge(yAt(s.south,n)));
 const columns=right-left,rows=bottom-top,width=columns*SIZE,height=rows*SIZE;
 if(!Number.isSafeInteger(columns)||!Number.isSafeInteger(rows)||east<=s.west||s.north<=s.south||columns<1||rows<1)throw Error('Нет тайлов в видимой области.');
 // Never truncate the requested rectangle. A full repeated world can exceed
 // browser canvas resources even with tiny PNG inputs.
 if(width>MAX_AXIS||height>MAX_AXIS||width*height>MAX_PIXELS)throw Error('PNG слишком велик для памяти браузера. Уменьшите размер окна карты.');
 const tiles:Tile[]=[];
 for(let row=0;row<rows;row++)for(let column=0;column<columns;column++)tiles.push({x:wrap(left+column,n),y:top+row,column,row});
 return {z:s.z,width,height,tiles};
}
const abortError=()=>new DOMException('Aborted','AbortError');
export async function assertTilePng(blob:Blob){
 const header=new Uint8Array(await blob.slice(0,24).arrayBuffer());
 const magic=[137,80,78,71,13,10,26,10];
 if(header.length!==24||!magic.every((v,i)=>header[i]===v)||String.fromCharCode(...header.slice(12,16))!=='IHDR')throw Error('Сервер вернул некорректный PNG.');
 const view=new DataView(header.buffer);
 if(view.getUint32(16)!==SIZE||view.getUint32(20)!==SIZE)throw Error('Сервер вернул PNG неожиданного размера.');
}
export async function exportViewportPng(plan:PngPlan,load:(tile:Tile,signal:AbortSignal)=>Promise<Blob>,controller:AbortController,progress:(done:number,total:number)=>void):Promise<Blob>{
 const {signal}=controller;
 if(signal.aborted)throw abortError();
 if(plan.tiles.length===1){const blob=await load(plan.tiles[0],signal);await assertTilePng(blob);if(signal.aborted)throw abortError();progress(1,1);return blob;}
 const canvas=document.createElement('canvas');
 try{
  canvas.width=plan.width;canvas.height=plan.height;
  const ctx=canvas.getContext('2d',{alpha:true});if(!ctx||canvas.width!==plan.width||canvas.height!==plan.height)throw Error('Недостаточно памяти для сборки PNG.');
  ctx.imageSmoothingEnabled=false;
  let next=0,done=0,failed:unknown;
  const worker=async()=>{try{while(!signal.aborted&&next<plan.tiles.length){
   const tile=plan.tiles[next++],blob=await load(tile,signal);await assertTilePng(blob);if(signal.aborted)throw abortError();
   const bitmap=await createImageBitmap(blob);
   try{if(signal.aborted)throw abortError();ctx.drawImage(bitmap,tile.column*SIZE,tile.row*SIZE);progress(++done,plan.tiles.length);}finally{bitmap.close();}
  }}catch(error){if(!signal.aborted){failed=error;controller.abort();}}};
  await Promise.all(Array.from({length:Math.min(4,plan.tiles.length)},worker));
  if(failed)throw failed;if(signal.aborted)throw abortError();
  if(done!==plan.tiles.length)throw Error('Не все тайлы получены. PNG не сохранён.');
  const result=await new Promise<Blob>((resolve,reject)=>canvas.toBlob(blob=>blob?resolve(blob):reject(Error('Недостаточно памяти для сборки PNG.')),'image/png'));
  if(signal.aborted)throw abortError();return result;
 }finally{canvas.width=canvas.height=0;}
}
