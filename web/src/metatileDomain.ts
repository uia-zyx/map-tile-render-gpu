import {translate} from './i18n';
import {renderHttpError,boundedErrorJson,type KnownRenderLayer} from './renderHttpError';
import {layerAtZoom,tileScaleDenominator} from './domain';
import type {Layer,Renderer} from './types';
import type {SharedComposite} from './sharedComposite';

export type MetaSpan=1|2|4;
export type MetaCapabilities={enabled:boolean;spans:number[];renderers:string[];single_expanded_pass:boolean;max_layers:number;cache_ttl_seconds:number};
export type WmsWorkerCapabilities={tile_workers?:{small:number;large:number;maximum:number}};
export function supportsMetatile(c:MetaCapabilities|null,span:MetaSpan){
 return !!c&&c.enabled===true&&c.single_expanded_pass===true&&Array.isArray(c.spans)&&c.spans.includes(span)&&Array.isArray(c.renderers)&&c.renderers.includes('cpu');
}
export function metatileReason(span:MetaSpan,c:MetaCapabilities|null,renderer:Renderer,shared:SharedComposite|null,layers:Layer[],zoom:number,hasDraftTree=false){
 if(span===1)return '';
 if(!supportsMetatile(c,span))return translate('Сервер не подтвердил этот размер метатайла.');
 if(renderer!=='cpu')return translate('Для метатайлов выберите CPU в настройках рендера.');
 if(!shared)return translate('Сначала выберите совместимые видимые слои.');
 if(!Number.isInteger(c!.max_layers)||c!.max_layers<1||shared.layers.length>Math.min(c!.max_layers,32))return translate('Для метатайлов допускается до 32 слоёв.');
 if(shared.preview||hasDraftTree)return translate('Для метатайлов сохраните изменения проекта.');
 if(2**zoom<span)return translate('На этом масштабе выберите меньший размер метатайла.');
 const selected=new Set(shared.layers);
 const incompatible=layers.filter(l=>selected.has(l.id)&&layerAtZoom(l,zoom)&&l.opacity>0).find(l=>{
  const s=l.style;if(!s)return false;
  const a=s.building_aggregation;
  return !!(s.spatial_mask||s.pattern||s.point_asset||s.civil_symbols||
      (s.generalize&&a&&zoom>=a.min_zoom&&zoom<=a.max_zoom&&
       (a.min_scale_denominator==null||tileScaleDenominator(zoom)*Math.cos(a.reference_latitude*Math.PI/180)>=a.min_scale_denominator)));
 });
 return incompatible?translate('Метатайл пока не поддерживает сложные знаки, маски, шаблоны и объединение объектов. Слой: {name}',{name:incompatible.title}):'';
}
export function metaGroup(z:number,x:number,y:number,span:Exclude<MetaSpan,1>){
 const n=2**z;
 if(!Number.isInteger(z)||z<0||z>22||!Number.isInteger(x)||!Number.isInteger(y)||x<0||y<0||x>=n||y>=n||span>n)throw Error('Invalid native tile for metatile');
 const gx=Math.floor(x/span)*span,gy=Math.floor(y/span)*span;
 return {z,x:gx,y:gy,cx:x-gx,cy:y-gy};
}
export function metatileUrl(config:SharedComposite,span:Exclude<MetaSpan,1>,prefix=''){
 const query=new URLSearchParams({layers:config.layers.join(','),buffer:String(config.buffer),priorities:config.priorities.join(','),renderer:'cpu',span:String(span)});
 return prefix+'/metatiles/{z}/{x}/{y}.png?'+query.toString();
}
type ImageOps<T>={
 load:(url:string,signal:AbortSignal,size:number)=>Promise<T>;
 crop:(image:T,cx:number,cy:number)=>Promise<Blob>;
 release:(image:T)=>void;
 now?:()=>number;
}
type Entry<T>={promise:Promise<T>;value?:T;readyAt:number;users:number;removed:boolean};
const abortError=()=>new DOMException('Aborted','AbortError');
/** One queue and one in-flight request per aligned group. Only the current
 * source generation is retained; no cross-project/style reuse in the browser. */
export class MetatileGroupLoader<T>{
 private groups=new Map<string,Entry<T>>();
 private tail:Promise<void>=Promise.resolve();
 private controller=new AbortController();
 private now:()=>number;
 constructor(private template:string,private span:Exclude<MetaSpan,1>,private ops:ImageOps<T>,private ttlMs=30_000,private maxEntries=8){
  this.now=ops.now??Date.now;
 }
 private release(entry:Entry<T>){
  if(entry.removed&&entry.users===0&&entry.value!==undefined){
   this.ops.release(entry.value);entry.value=undefined;
  }
 }
 private remove(key:string,entry:Entry<T>){
  if(this.groups.get(key)===entry)this.groups.delete(key);
  entry.removed=true;this.release(entry);
 }
 private trim(){
  for(const [key,entry] of this.groups){
   if(entry.users===0&&entry.value!==undefined&&this.now()-entry.readyAt>=this.ttlMs)this.remove(key,entry);
  }
  while(this.groups.size>this.maxEntries){
   const old=[...this.groups].find(([,e])=>e.users===0&&e.value!==undefined);
   if(!old)break;
   this.remove(old[0],old[1]);
  }
 }
 clear(){
  this.controller.abort();this.controller=new AbortController();
  for(const [key,entry] of this.groups)this.remove(key,entry);
  // Preserve the serialized tail so a new generation does not immediately
  // compete with its own just-cancelled HTTP request.
 }
 async tile(z:number,x:number,y:number,signal:AbortSignal):Promise<Blob>{
  if(signal.aborted)throw abortError();
  const g=metaGroup(z,x,y,this.span),key=g.z+'/'+g.x+'/'+g.y;
  this.trim();
  let entry=this.groups.get(key);
  if(!entry){
   const generation=this.controller.signal;
   const url=this.template.replace('{z}',String(g.z)).replace('{x}',String(g.x)).replace('{y}',String(g.y));
   const next:Entry<T>={promise:undefined as unknown as Promise<T>,readyAt:0,users:0,removed:false};
   next.promise=this.tail.then(async()=>{
    if(generation.aborted)throw abortError();
    const image=await this.ops.load(url,generation,256*this.span);
    if(generation.aborted){this.ops.release(image);throw abortError();}
    next.value=image;next.readyAt=this.now();this.trim();return image;
   }).catch(error=>{this.remove(key,next);throw error;});
   this.tail=next.promise.then(()=>{},()=>{});
   entry=next;this.groups.set(key,entry);
  }else{
   this.groups.delete(key);this.groups.set(key,entry);
  }
  entry.users++;
  try{
   const image=await entry.promise;
   if(signal.aborted||entry.removed)throw abortError();
   return await this.ops.crop(image,g.cx,g.cy);
  }finally{entry.users--;this.release(entry);this.trim();}
 }
}
const browserOps=(layers:readonly KnownRenderLayer[]):ImageOps<ImageBitmap>=>({
 async load(url,signal,size){
  let response=await fetch(url,{signal,cache:'no-store'});
  for(const delay of [200,400,800]){
   if(response.status!==503)break;
   const detail=await boundedErrorJson(response.clone()) as {error?:unknown;code?:unknown}|null;
   if(detail?.code!==undefined||(detail?.error!=='expanded renderer busy; retry'&&detail?.error!=='shared renderer busy; retry'))break;
   await new Promise(resolve=>setTimeout(resolve,delay));
   if(signal.aborted)throw abortError();
   response=await fetch(url,{signal,cache:'no-store'});
  }
  if(!response.ok||!response.headers.get('content-type')?.includes('image/png')){
   throw await renderHttpError(response,layers);
  }
  if(response.headers.get('x-map-partial')==='true')throw Error('Partial metatile response is not permitted');
  const image=await createImageBitmap(await response.blob());
  if(image.width!==size||image.height!==size){image.close();throw Error('Invalid metatile dimensions');}
  return image;
 },
 crop(image,cx,cy){
  const canvas=document.createElement('canvas');canvas.width=canvas.height=256;
  const ctx=canvas.getContext('2d');if(!ctx)throw Error('Canvas unavailable');
  ctx.drawImage(image,cx*256,cy*256,256,256,0,0,256,256);
  return new Promise((resolve,reject)=>canvas.toBlob(blob=>blob?resolve(blob):reject(Error('PNG encoding failed')),'image/png'));
 },
 release(image){image.close();}
});
export function browserMetatileLoader(template:string,span:Exclude<MetaSpan,1>,layers:readonly KnownRenderLayer[]=[]){
 return new MetatileGroupLoader(template,span,browserOps(layers));
}
