import type {Layer,Renderer} from './types';
export type SharedComposite={layers:string[];priorities:number[];buffer:number};
export const MAX_SHARED_LAYERS=32,LEGACY_SHARED_LAYERS=8;
export const sharedLayerLimit=(advertised?:number)=>Number.isInteger(advertised)&&advertised!>0?Math.min(advertised!,MAX_SHARED_LAYERS):LEGACY_SHARED_LAYERS;
export function possibleSharedOverlay(l:Layer){
 const s=l.style;if(!s)return false;
 if(s.label)return true;
 return !['LineString','Polygon'].includes(l.geometry_type??'Unknown')&&(s.civil_symbols|| (s.point_asset?s.point_asset.opacity>0:s.radius>0&&s.point[3]>0));
}
export function sharedSelection(layers:Layer[],priority:Record<string,number>,buffer:number,advertised?:number):{config:SharedComposite|null;reason:string}{
 const active=layers.filter(l=>l.visible&&l.opacity>0);
 const max=sharedLayerLimit(advertised);
 if(!active.length||active.length>max)return {config:null,reason:`Включите от 1 до ${max} слоёв; остальные отключите.`};
 if(active.some(l=>l.override!=null||l.serverOpacity===undefined||l.opacity!==l.serverOpacity))return {config:null,reason:'Сохраните стили и прозрачность в проекте или отмените несохранённые изменения.'};
 const values=active.map((l,i)=>Object.prototype.hasOwnProperty.call(priority,l.id)?priority[l.id]:i);
 if(!Number.isFinite(buffer)||buffer<0||buffer>32||values.some(v=>!Number.isInteger(v)||v< -1000||v>1000))return {config:null,reason:'Отступ 0–32 px, приоритеты –1000…1000.'};
 return {config:{layers:active.map(l=>l.id),priorities:values,buffer},reason:''};
}
export function compositeTileUrl(c:SharedComposite,renderer:Renderer,prefix='',absolute=false){
 const q=new URLSearchParams({layers:c.layers.join(','),buffer:String(c.buffer),priorities:c.priorities.join(',')});
 if(renderer!=='auto')q.set('renderer',renderer);
 return (absolute?location.origin:'')+prefix+'/composite/{z}/{x}/{y}.png?'+q;
}
export function applyWmsShared(q:URLSearchParams,c:SharedComposite){
 q.set('LAYERS',c.layers.join(','));q.set('DECLUTTER','shared');q.set('BUFFER',String(c.buffer));q.set('PRIORITIES',c.priorities.join(','));
}

/** Only consecutive saved, fully opaque road layers can be rendered as one PNG.
 * Retain order and fall back for dirty styles/opacity; no hidden persistence. */
export function roadNetworkGroups(layers:Layer[]):(Layer|{id:string;group:SharedComposite})[]{
 const active=layers.filter(l=>l.visible&&l.opacity>0),out:(Layer|{id:string;group:SharedComposite})[]=[];
 let run:Layer[]=[];const flush=()=>{if(run.length>1){out.push({id:'@roads:'+run.map(l=>l.id).join(','),group:{layers:run.map(l=>l.id),priorities:run.map((_,i)=>i),buffer:4}})}else out.push(...run);run=[];};
 for(const l of active){if(l.style?.road_attributes&&!l.override&&l.opacity===1&&l.serverOpacity===1&&!['raster','hillshade'].includes(l.kind)){run.push(l);if(run.length===MAX_SHARED_LAYERS)flush();}else{flush();out.push(l);}}
 flush();return out;
}
