import {translate} from "../../i18n";
import {normalizeBlendMode} from '../style/blendDomain';
import {layerAtZoom} from '..';
import type {Layer} from '../types';
export const MAX_VECTOR_PREVIEW_LAYERS=16,MAX_MIXED_PREVIEW_LAYERS=32;
export type MapMode='single'|'layers'|'vector';
export const mvtTileUrl=(id:string,prefix='')=>prefix+'/mvt/'+encodeURIComponent(id)+'/{z}/{x}/{y}.pbf';
/** The server's eligibility flag describes the saved geometry/profile. Never
 * infer eligibility from a client override or from source geometry type. */
export function mvtLayerEligible(l:Layer){
 return l.mvtEligible===true&&!!l.style&&!l.override&&!['raster','hillshade'].includes(l.kind)&&normalizeBlendMode(l.blend_mode)==='normal'&&normalizeBlendMode(l.serverBlendMode)==='normal';
}
export function vectorPreviewPlan(layers:Layer[],enabled:boolean,zoom?:number){
 const active=layers.filter(l=>l.visible&&l.opacity>0),visible=zoom===undefined?active:active.filter(l=>layerAtZoom(l,zoom));
 const vectors=visible.filter(mvtLayerEligible),rasters=visible.filter(l=>!mvtLayerEligible(l));
 const reason=!enabled?translate('Векторные тайлы выключены на сервере.'):active.some(l=>l.override)?translate('Сохраните изменения стилей или выберите единый PNG для черновика.'):active.some(l=>normalizeBlendMode(l.blend_mode)!=='normal'||normalizeBlendMode(l.serverBlendMode)!=='normal')?translate('Для смешивания слоёв используйте единый серверный PNG.'):!active.some(mvtLayerEligible)?translate('Нет совместимых сохранённых векторных слоёв. Выберите многослойный PNG.'):zoom!==undefined&&(vectors.length>MAX_VECTOR_PREVIEW_LAYERS||visible.length>MAX_MIXED_PREVIEW_LAYERS)?translate("На одном масштабе максимум {vectors} MVT и {total} слоёв всего. Отключите часть слоёв или выберите единый PNG.",{vectors:MAX_VECTOR_PREVIEW_LAYERS,total:MAX_MIXED_PREVIEW_LAYERS}):'';
 return {reason,vectors,rasters,visible};
}
/** An exact integer-zoom source is recreated on zoom/revision changes. Its
 * view interval never renders another integer zoom's geometry even during
 * animation. This intentionally tolerates a short blank while zoom settles. */
export function vectorZoomWindow(zoom:number){
 const z=Math.max(0,Math.min(22,Math.round(zoom)));
 return {z,minZoom:z-.499,maxZoom:z+.499};
}
