import {translate} from "../../i18n";
import {normalizeBlendMode} from "../style/blendDomain";
import type {BlendMode,Layer,Renderer,Style} from '../types';
import {hex,tileUrl,layerAtZoom} from '..';
import {mvtLayerEligible,mvtTileUrl} from './vectorPreviewDomain';
export type PreviewLayer={id:string;opacity?:number;blend_mode?:BlendMode;style?:Style};
export type SharedComposite={layers:string[];priorities:number[];buffer:number;preview?:PreviewLayer[]};
export const MAX_SHARED_LAYERS=32,LEGACY_SHARED_LAYERS=8,MAX_COMPOSITE_LAYERS=128;
export const sharedLayerLimit=(advertised?:number)=>Number.isInteger(advertised)&&advertised!>0?Math.min(advertised!,MAX_SHARED_LAYERS):LEGACY_SHARED_LAYERS;
export function possibleSharedOverlay(l:Layer){
 const s=l.override??l.style;if(!s)return false;
 if(s.label)return true;
 return !['LineString','Polygon'].includes(l.geometry_type??'Unknown')&&(s.civil_symbols||!!s.expressions?.point||!!s.expressions?.radius|| (s.point_asset?s.point_asset.opacity>0:s.radius>0&&s.point[3]>0));
}
export function sharedSelection(layers:Layer[],priority:Record<string,number>,buffer:number,advertised?:number,previewLimit?:number):{config:SharedComposite|null;reason:string}{
 const active=layers.filter(l=>l.visible&&l.opacity>0);
 const max=Number.isInteger(previewLimit)&&previewLimit!>0?Math.min(previewLimit!,MAX_COMPOSITE_LAYERS):sharedLayerLimit(advertised);
 if(!active.length||active.length>max)return {config:null,reason:translate("Включите от 1 до {max} слоёв; остальные отключите.",{max})};
 const changedBlend=(l:Layer)=>normalizeBlendMode(l.blend_mode)!==normalizeBlendMode(l.serverBlendMode);
 const dirty=active.some(l=>l.override!=null||l.serverOpacity===undefined||l.opacity!==l.serverOpacity||changedBlend(l));
 if(dirty&&!previewLimit)return {config:null,reason:translate('Сохраните стили, прозрачность и смешивание в проекте или отмените несохранённые изменения.')};
 const values=active.map((l,i)=>Object.prototype.hasOwnProperty.call(priority,l.id)?priority[l.id]:i);
 if(!Number.isFinite(buffer)||buffer<0||buffer>32||values.some(v=>!Number.isInteger(v)||v< -1000||v>1000))return {config:null,reason:translate('Отступ 0–32 px, приоритеты –1000…1000.')};
 const config:SharedComposite={layers:active.map(l=>l.id),priorities:values,buffer};
 // Short saved requests retain GET and the same cache entry. Large maps and
 // drafts use bounded JSON. No style is persisted by the preview endpoint.
 if(dirty||active.length>sharedLayerLimit(advertised)){
  config.preview=active.map(l=>({id:l.id,...(l.serverOpacity!==l.opacity?{opacity:l.opacity}:{}),...(l.override?{style:l.override}:{}),...(changedBlend(l)?{blend_mode:normalizeBlendMode(l.blend_mode)}:{})}));
 }
 return {config,reason:''};
}
export function compositeIsDraft(c:SharedComposite|null|undefined){return c?.preview?.some(l=>l.style!==undefined||l.opacity!==undefined||l.blend_mode!==undefined)??false;}
export function compositeBody(c:SharedComposite,renderer:Renderer,recoverSources=false):string|undefined{
 if(!c.preview&&!recoverSources)return undefined;
 return JSON.stringify({layers:c.preview??c.layers.map(id=>({id})),priorities:c.priorities,buffer:c.buffer,...(renderer!=='auto'?{renderer}:{}),...(recoverSources?{recover_sources:true}:{})});
}
export function compositeTileUrl(c:SharedComposite,renderer:Renderer,prefix='',absolute=false,recoverSources=false,operatorPreviewBinding?:string){
 if(operatorPreviewBinding&&recoverSources)return (absolute?location.origin:'')+prefix+'/tegola/preview/composite/{z}/{x}/{y}.png?binding='+encodeURIComponent(operatorPreviewBinding);
 if(c.preview||recoverSources)return (absolute?location.origin:'')+prefix+'/composite/{z}/{x}/{y}.png';
 const q=new URLSearchParams({layers:c.layers.join(','),buffer:String(c.buffer),priorities:c.priorities.join(',')});
 if(renderer!=='auto')q.set('renderer',renderer);
 return (absolute?location.origin:'')+prefix+'/composite/{z}/{x}/{y}.png?'+q;
}
// Enforce the effective server range in external viewers, including on overzoom.
// MapLibre source maxzoom by itself allows overzooming, so also bound style layers.
function exportedZoom(l:Layer):{minzoom:number;maxzoom:number}|null{
 const zs=Array.from({length:Math.max(0,l.max_zoom-l.min_zoom+1)},(_,i)=>l.min_zoom+i).filter(z=>layerAtZoom(l,z));
 return zs.length?{minzoom:zs[0],maxzoom:zs[zs.length-1]}:null;
}
function exportedLayers(layers:Layer[]){
 return layers.filter(l=>l.visible&&l.opacity>0).flatMap(l=>{const z=exportedZoom(l);return z?[{l,z}]:[];});
}
// MapLibre-style interoperability for servers exposing raster XYZ, not MVT:
 // each underlying vector or raster layer has its own server-rendered PNG source.
export function rasterMapStyle(layers:Layer[],renderer:Renderer,prefix:string,origin=location.origin,attribution?:string){
 const active=exportedLayers(layers);
 return {version:8,name:'Map Tile Studio · PNG слои',sources:Object.fromEntries(active.map(({l,z})=>[l.id,{type:'raster',tiles:[origin+tileUrl(l,renderer,false,prefix)],tileSize:256,...z,scheme:'xyz',...(attribution?{attribution}:{})}])),layers:active.map(({l,z})=>({id:l.id,type:'raster',source:l.id,minzoom:z.minzoom,maxzoom:z.maxzoom+1,paint:{'raster-opacity':l.opacity}}))};
}
/**
 * External MapLibre GL style: true geometry-only vector sources for server
 * eligible basic layers, unchanged raster XYZ for advanced or raster/DEM
 * layers. The in-app OpenLayers MVT mode uses the same saved profile.
 */
export function vectorMapStyle(layers:Layer[],renderer:Renderer,prefix:string,origin=location.origin,attribution?:string){
 const active=exportedLayers(layers),sources:Record<string,unknown>={},styleLayers:Record<string,unknown>[]=[],fallback:string[]=[];
 for(const {l,z} of active){
  const style=l.style;
  if(!mvtLayerEligible(l)||!style){
   sources[l.id]={type:'raster',tiles:[origin+tileUrl(l,renderer,false,prefix)],tileSize:256,...z,scheme:'xyz',...(attribution?{attribution}:{})};
   styleLayers.push({id:l.id,type:'raster',source:l.id,minzoom:z.minzoom,maxzoom:z.maxzoom+1,paint:{'raster-opacity':l.opacity}});
   if(!['raster','hillshade'].includes(l.kind))fallback.push(l.id);
   continue;
  }
  sources[l.id]={type:'vector',tiles:[origin+mvtTileUrl(l.id,prefix)],...z,scheme:'xyz',...(attribution?{attribution}:{})};
  const common={source:l.id,'source-layer':'data',minzoom:z.minzoom,maxzoom:z.maxzoom+1};
  if(style.fill[3]>0)styleLayers.push({...common,id:l.id+':fill',type:'fill',filter:['==',['geometry-type'],'Polygon'],paint:{'fill-color':hex(style.fill),'fill-opacity':style.fill[3]*l.opacity}});
  if(style.width>0&&style.stroke[3]>0)styleLayers.push({...common,id:l.id+':line',type:'line',filter:['any',['==',['geometry-type'],'Polygon'],['==',['geometry-type'],'LineString']],layout:{'line-cap':'round','line-join':'round'},paint:{'line-color':hex(style.stroke),'line-width':style.width,'line-opacity':style.stroke[3]*l.opacity}});
  if(style.radius>0&&style.point[3]>0)styleLayers.push({...common,id:l.id+':circle',type:'circle',filter:['==',['geometry-type'],'Point'],paint:{'circle-color':hex(style.point),'circle-radius':style.radius,'circle-opacity':style.point[3]*l.opacity}});
 }
 return {version:8,name:'Map Tile Studio · MVT + PNG',metadata:{'map-tile-studio:geometry-only':true,'map-tile-studio:raster-fallback':fallback,'map-tile-studio:note':'Geometry-only MVT, no attributes/IDs, saved filters and visible geometry. Advanced symbols/masks use raster PNG. No pixel-identical server styling claim.'},sources,layers:styleLayers};
}
export function applyWmsShared(q:URLSearchParams,c:SharedComposite){
 q.set('LAYERS',c.layers.join(','));q.set('DECLUTTER','shared');q.set('BUFFER',String(c.buffer));q.set('PRIORITIES',c.priorities.join(','));
}

/** Only consecutive saved, fully opaque graded line layers can be rendered as one PNG.
 * Retain order and fall back for dirty styles/opacity; no hidden persistence. */
export function roadNetworkGroups(layers:Layer[]):(Layer|{id:string;group:SharedComposite})[]{
 const active=layers.filter(l=>l.visible&&l.opacity>0),out:(Layer|{id:string;group:SharedComposite})[]=[];
 let run:Layer[]=[];const flush=()=>{if(run.length>1){out.push({id:'@roads:'+run.map(l=>l.id).join(','),group:{layers:run.map(l=>l.id),priorities:run.map((_,i)=>i),buffer:4}})}else out.push(...run);run=[];};
 for(const l of active){if((l.style?.road_attributes||l.style?.line_grade)&&!l.override&&l.opacity===1&&l.serverOpacity===1&&normalizeBlendMode(l.blend_mode)==='normal'&&normalizeBlendMode(l.serverBlendMode)==='normal'&&!['raster','hillshade'].includes(l.kind)){run.push(l);if(run.length===MAX_SHARED_LAYERS)flush();}else{flush();out.push(l);}}
 flush();return out;
}
