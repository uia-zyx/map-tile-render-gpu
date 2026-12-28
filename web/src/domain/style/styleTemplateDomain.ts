import {normalizeStyle} from '..';
import {catalogTemplates,templateCategories,type TemplateCategory} from './styleTemplateCatalog';
import type {Style,Template,Rgba} from '../types';
export type TemplateGeometry='point'|'line'|'polygon'|'any';
export type TemplatePreset=Template&{id:string;geometry:TemplateGeometry;description:string;category:TemplateCategory;englishName?:string};
const rgba=(r:number,g:number,b:number,a=1):Rgba=>[r/255,g/255,b/255,a];
const base:Style={fill:rgba(143,177,190,.65),stroke:rgba(36,68,85),point:rgba(37,99,235),width:1.6,radius:5,generalize:true};
const make=(id:string,name:string,geometry:TemplateGeometry,description:string,paint:Partial<Style>):TemplatePreset=>({id,name,geometry,description,category:'basic',style:{...structuredClone(base),...paint}});
export const builtinTemplates:TemplatePreset[]=[
 make('point-simple','Контрастная точка','point','Круглый маркер', {point:rgba(30,99,219),radius:6}),
 make('point-square','Квадратный маркер','point','Компактный квадрат',{point:rgba(30,150,115),radius:6,symbol:{shape:'square',anchor:'center'}}),
 make('point-diamond','Ромб','point','Контрастный знак',{point:rgba(203,109,26),radius:7,symbol:{shape:'diamond',anchor:'center'}}),
 make('line-solid','Сплошная линия','line','Чёткий контур',{stroke:rgba(30,99,219),width:2.5}),
 make('line-dash','Штриховая линия','line','Ритмичный штрих',{stroke:rgba(44,91,125),width:2.5,dash:[8,5]}),
 make('line-casing','Линия с обводкой','line','Двойной контур',{stroke:rgba(248,245,236),width:3,casing:{color:rgba(69,92,112),width:5}}),
 make('polygon-solid','Мягкая заливка','polygon','Цвет и контур',{fill:rgba(156,197,173,.76),stroke:rgba(41,104,75),width:1.5}),
 make('polygon-outline','Только контур','polygon','Прозрачная область',{fill:rgba(255,255,255,0),stroke:rgba(199,99,40),width:2.5}),
 make('polygon-hatch','Штриховка','polygon','Диагональный узор',{fill:rgba(241,220,171,.45),stroke:rgba(140,106,65),width:1,hatch:{color:rgba(140,106,65,.75),spacing:9,width:1,angle:45}}),
 ...catalogTemplates,
];
export function templateGeometry(value?:string):TemplateGeometry{
 const s=(value??'').toLowerCase();if(/^(multi)?point$/.test(s))return 'point';if(/^(multi)?linestring$/.test(s))return 'line';if(/^(multi)?polygon$/.test(s))return 'polygon';return 'any';
}
export const isTemplateGeometry=(v:unknown):v is TemplateGeometry=>typeof v==='string'&&['point','line','polygon','any'].includes(v);
export function compatibleTemplate(t:Template,geometry:TemplateGeometry){
 return geometry==='any'||!t.geometry||t.geometry==='any'||geometry===t.geometry;
}
export function templateSearch(t:Template,query:string,localized:string){
 const key=query.trim().toLocaleLowerCase();const p=t as Partial<TemplatePreset>;return !key||key.split(/\s+/).every(word=>[t.name,localized,p.englishName??'',p.id??'',p.description??'',p.category?templateCategories[p.category]:''].some(v=>v.toLocaleLowerCase().includes(word)));
}
export function templatePortable(s:Style){return !s.spatial_mask&&!s.pattern&&!s.point_asset;}
export function validTemplateTitle(value:unknown):value is string {
 return typeof value==='string'&&value.trim().length>0&&value.trim().length<=80&&!/[\u0000-\u001f\u007f-\u009f]/.test(value);
}
export function templateFromDraft(name:string,style:Style,geometry:TemplateGeometry):Template|null{
 const clean=normalizeStyle(style);return clean&&validTemplateTitle(name)?{name:name.trim(),style:structuredClone(clean),geometry}:null;
}
/** Applying a style copy must not replace the target's independent feature constraints. */
export function applyTemplate(t:Template,target:Style,preset=false):Style{
 const result=structuredClone(t.style);
 for(const key of ['feature_filter','feature_zoom'] as const){
  if(target[key]===undefined)delete result[key];else Object.assign(result,{[key]:structuredClone(target[key])});
 }
 // Built-ins are appearance-only, not a way to disable existing labels/generalization.
 if(preset){
  for(const key of ['label','generalize','generalization','point_declutter','building_aggregation'] as const){
   if(target[key]===undefined)delete result[key];else Object.assign(result,{[key]:structuredClone(target[key])});
  }
 }
 return result;
}
const MAX_TEXT=128*1024;
const plainObject=(v:unknown):v is Record<string,unknown>=>!!v&&typeof v==='object'&&!Array.isArray(v);
const keysAllowed=(v:Record<string,unknown>,keys:string[])=>Object.keys(v).every(k=>keys.includes(k));
function sameJson(a:unknown,b:unknown):boolean{
 if(a===b)return true;if(Array.isArray(a)&&Array.isArray(b))return a.length===b.length&&a.every((v,i)=>sameJson(v,b[i]));
 if(!plainObject(a)||!plainObject(b))return false;
 const ak=Object.keys(a).sort(),bk=Object.keys(b).sort();return ak.length===bk.length&&ak.every((k,i)=>k===bk[i]&&sameJson(a[k],b[k]));
}
/** Native template files are deliberately self-contained, no asset IDs or layer-linked masks. */
export function exportTemplate(t:Template):string|null{
 const clean=templateFromDraft(t.name,t.style,t.geometry??'any');
 if(!clean||!templatePortable(clean.style))return null;
 return JSON.stringify({format:'rustmap-style-template',version:1,template:clean},null,2);
}
export function importTemplate(text:string):Template|null{
 if(new TextEncoder().encode(text).length>MAX_TEXT)return null;
 try{
  const v:unknown=JSON.parse(text);
  if(!plainObject(v)||!keysAllowed(v,['format','version','template'])||v.format!=='rustmap-style-template'||v.version!==1||!plainObject(v.template)||!keysAllowed(v.template,['name','style','geometry']))return null;
  const t=v.template;
  if(!validTemplateTitle(t.name)||!isTemplateGeometry(t.geometry))return null;
  const clean=normalizeStyle(t.style);
  // Reject unsupported or silently discarded style options instead of changing imported paint.
  if(!clean||!templatePortable(clean)||!sameJson(t.style,clean))return null;
  return {name:t.name.trim(),geometry:t.geometry,style:structuredClone(clean)};
 }catch{return null;}
}
