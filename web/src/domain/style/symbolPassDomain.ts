import type {Rgba,Style} from '../types';
import {expressionCondition,type ExpressionCondition} from './styleExpressionDomain';
export type PassMode='all'|'any'|'none';
export type SymbolPass={title:string;min_zoom:number;max_zoom:number;mode:PassMode;conditions:ExpressionCondition[];fill:Rgba;stroke:Rgba;width:number;dash?:[number,number]|null};
export const PASS_LIMIT=8;
const record=(v:unknown,keys:string[]):v is Record<string,unknown>=>!!v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).every(k=>keys.includes(k));
const color=(v:unknown):v is Rgba=>Array.isArray(v)&&v.length===4&&v.every(n=>typeof n==='number'&&Number.isFinite(n)&&n>=0&&n<=1);
const range=(n:unknown,min:number,max:number):n is number=>typeof n==='number'&&Number.isFinite(n)&&n>=min&&n<=max;
export function normalizeSymbolPasses(raw:unknown):SymbolPass[]|null{
 if(!Array.isArray(raw)||!raw.length||raw.length>PASS_LIMIT)return null;
 const output:SymbolPass[]=[];
 for(const r of raw){
  if(!record(r,['title','min_zoom','max_zoom','mode','conditions','fill','stroke','width','dash'])||
    typeof r.title!=='string'||!r.title.trim()||new TextEncoder().encode(r.title).length>128||/[\u0000-\u001f\u007f-\u009f]/.test(r.title)||
    !range(r.min_zoom,0,22)||!Number.isInteger(r.min_zoom)||!range(r.max_zoom,r.min_zoom,22)||!Number.isInteger(r.max_zoom)||
    !['all','any','none'].includes(r.mode as string)||!Array.isArray(r.conditions)||r.conditions.length>8||(!r.conditions.length&&r.mode!=='all')||!r.conditions.every(expressionCondition)||
    !color(r.fill)||!color(r.stroke)||!range(r.width,0,64)||
    (r.dash!=null&&(!Array.isArray(r.dash)||r.dash.length!==2||!r.dash.every(n=>range(n,.5,256)))))return null;
  output.push({title:r.title,min_zoom:r.min_zoom,max_zoom:r.max_zoom,mode:r.mode as PassMode,conditions:structuredClone(r.conditions),fill:[...r.fill],stroke:[...r.stroke],width:r.width,...(r.dash?{dash:[...(r.dash as [number,number])] as [number,number]}:{})});
 }
 return new TextEncoder().encode(JSON.stringify(output)).length<=12*1024?output:null;
}
export function symbolPassConflicts(s:Style):string[]{
 const fields:[unknown,string][]=[[s.polygon_fills,'Компоненты заливки'],[s.expressions,'Правила оформления'],[s.feature_fill,'Категориальная заливка'],[s.spatial_mask,'Пространственная маска'],[s.pattern,'Узор'],[s.hatch,'Штриховка полигона'],[s.casing,'Обводка линии'],[s.line_options,'Расширенные настройки линий'],[s.road_options||s.road_attributes,'Стиль по дорожным атрибутам'],[s.symbol||s.point_outline||s.point_declutter||s.point_asset||s.civil_symbols,'Символы точек'],[s.building_aggregation||s.generalization?.aggregate_buildings,'Группировка полигонов']];
 return fields.filter(([v])=>!!v).map(([,label])=>label);
}
export function hasSymbolPasses(s:Style):boolean{return Array.isArray(s.symbol_passes)&&s.symbol_passes.length>0;}
export function validSymbolPassStyle(s:Style):boolean{return s.symbol_passes==null||normalizeSymbolPasses(s.symbol_passes)!==null&&symbolPassConflicts(s).length===0;}
export function firstSymbolPass(s:Style,title:string):SymbolPass{return {title,min_zoom:0,max_zoom:22,mode:'all',conditions:[],fill:[...s.fill],stroke:[...s.stroke],width:s.width,...(s.dash?{dash:[...s.dash]}:{})};}
