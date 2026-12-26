/** Converts a bounded paint/layout subset of MapLibre Style Spec v8 to inert
 * appearance templates. Never resolves sources, source-layer, sprite, glyphs,
 * URLs, filters or layer visibility. No imported layer is created. */
import {normalizeStyle} from './domain';
import {fieldPath,expressionScalar,type ExpressionInput,type ExpressionValue,type StyleExpression,type StyleExpressions} from './styleExpressionDomain';
import {templateFromDraft,type TemplateGeometry} from './styleTemplateDomain';
import type {Rgba,Style,Template,LabelStyle} from './types';
const plain=(v:unknown):v is Record<string,unknown>=>!!v&&typeof v==='object'&&!Array.isArray(v);
const asNumber=(v:unknown,min:number,max:number):number|null=>typeof v==='number'&&Number.isFinite(v)&&v>=min&&v<=max?v:null;
function color(v:unknown):Rgba|null{
 if(typeof v!=='string')return null;const t=v.trim().toLowerCase();
 const named:Record<string,string>={black:'#000',white:'#fff',red:'#f00',blue:'#00f',green:'#008000',yellow:'#ff0',gray:'#808080',grey:'#808080',orange:'#ffa500',purple:'#800080',transparent:'#0000'};
 const h=named[t]??t;
 if(/^#[0-9a-f]{3,4}$/.test(h)||/^#[0-9a-f]{6}([0-9a-f]{2})?$/.test(h)){
  const s=h.length<=5?h.slice(1).split('').map(x=>x+x).join(''):h.slice(1);
  return [parseInt(s.slice(0,2),16)/255,parseInt(s.slice(2,4),16)/255,parseInt(s.slice(4,6),16)/255,s.length===8?parseInt(s.slice(6,8),16)/255:1];
 }
 const r=/^rgba?\(\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)(?:\s*,\s*(\d+(?:\.\d+)?|\.\d+))?\s*\)$/.exec(t);
 if(!r)return null;const [a,b,c,d]=r.slice(1).map(Number);
 return [a,b,c].every(x=>x>=0&&x<=255)&&(r[4]===undefined||d>=0&&d<=1)?[a/255,b/255,c/255,r[4]===undefined?1:d]:null;
}
const scalarColor=(v:unknown)=>color(v);
const num=(max:number)=>(v:unknown)=>asNumber(v,0,max);
function input(v:unknown):ExpressionInput|null{
 if(!Array.isArray(v))return null;if(v.length===1&&v[0]==='zoom')return {kind:'zoom'};
 if(v.length===2&&v[0]==='get'&&fieldPath(v[1]))return {kind:'field',field:v[1]};return null;
}
function expression<T extends ExpressionValue>(raw:unknown,parse:(v:unknown)=>T|null):StyleExpression<T>|null{
 if(!Array.isArray(raw))return null;
 if(raw[0]==='match'&&raw.length>=5&&raw.length%2===1){
  const i=input(raw[1]),fallback=parse(raw.at(-1));if(!i||fallback===null)return null;
  const branches=[];for(let n=2;n<raw.length-1;n+=2){
   const value=parse(raw[n+1]);if(value===null)return null;const ks=Array.isArray(raw[n])?raw[n]:[raw[n]];
   for(const key of ks){if(!expressionScalar(key))return null;branches.push({key,value});}
  }
  return branches.length<=16?{op:'match',input:i,branches,fallback}:null;
 }
 if(raw[0]==='step'&&raw.length>=5&&raw.length%2===1){
  const i=input(raw[1]),fallback=parse(raw[2]);if(!i||fallback===null)return null;const stops=[];
  for(let n=3;n<raw.length;n+=2){const at=asNumber(raw[n],-1e12,1e12),value=parse(raw[n+1]);if(at===null||value===null)return null;stops.push({at,value});}
  return stops.length<=16?{op:'step',input:i,stops,fallback}:null;
 }
 if(raw[0]==='interpolate'&&raw.length>=7&&raw.length%2===1&&Array.isArray(raw[1])&&raw[1].length===1&&raw[1][0]==='linear'){
  const i=input(raw[2]);if(!i)return null;const stops=[];
  for(let n=3;n<raw.length;n+=2){const at=asNumber(raw[n],-1e12,1e12),value=parse(raw[n+1]);if(at===null||value===null)return null;stops.push({at,value});}
  return stops.length<=16?{op:'interpolate',input:i,stops,fallback:stops[0].value}:null;
 }
 return null;
}
const b:Style={fill:[0,0,0,1],stroke:[0,0,0,1],point:[0,0,0,1],width:1,radius:5,generalize:true};
const geometry:Record<string,TemplateGeometry>={fill:'polygon',line:'line',circle:'point',symbol:'any'};
const MAX_JSON=2*1024*1024,MAX_LAYERS=1000,MAX_TEMPLATES=100;
export type MapLibreImportResult={templates:Template[];skippedLayers:number;unsupportedProperties:number};
export function importMapLibreTemplates(text:string):MapLibreImportResult|null{
 if(new TextEncoder().encode(text).length>MAX_JSON)return null;
 try{
  const v:unknown=JSON.parse(text);
  if(!plain(v)||v.version!==8||!Array.isArray(v.layers)||v.layers.length>MAX_LAYERS)return null;
  const out:MapLibreImportResult={templates:[],skippedLayers:0,unsupportedProperties:0};
  for(const raw of v.layers){
   if(!plain(raw)||typeof raw.id!=='string'||typeof raw.type!=='string'||!Object.hasOwn(geometry,raw.type)||out.templates.length>=MAX_TEMPLATES){out.skippedLayers++;continue;}
   const paint=plain(raw.paint)?raw.paint:{},layout=plain(raw.layout)?raw.layout:{},style=structuredClone(b),expr:StyleExpressions={};
   const seenPaint=new Set<string>(),seenLayout=new Set<string>();let g=geometry[raw.type],fields=0;
   // Count precisely what was not translated (including filters and zoom bounds).
   function read<T>(obj:Record<string,unknown>,key:string,parse:(v:unknown)=>T|null,set:(v:T)=>void,seen:Set<string>){
    if(!Object.hasOwn(obj,key))return;
    const value=parse(obj[key]);if(value!==null){set(value);seen.add(key);fields++;}
   }
   function prop<K extends 'fill'|'stroke'|'point'|'width'|'radius'>(key:string,k:K,parse:(v:unknown)=>Style[K]|null){
    if(!Object.hasOwn(paint,key))return;
    const x=parse(paint[key]);if(x!==null){style[k]=x;seenPaint.add(key);fields++;return;}
    const e=expression(paint[key],parse as (v:unknown)=>ExpressionValue|null);
    if(e){Object.assign(expr,{[k]:e});seenPaint.add(key);fields++;}
   }
   function opacity(key:string,target:'fill'|'stroke'|'point'){
    if(!Object.hasOwn(paint,key))return;const x=asNumber(paint[key],0,1);
    // Exact constant alpha can be folded only into a constant color; otherwise
    // use renderer global alpha expression for one painted geometry.
    if(x!==null&&!expr[target]){style[target][3]*=x;seenPaint.add(key);fields++;return;}
    const e=x!==null?{op:'literal' as const,value:x}:expression(paint[key],num(1));
    if(e){expr.opacity=e;seenPaint.add(key);fields++;}
   }
   if(raw.type==='fill'){
    style.width=0;prop('fill-color','fill',scalarColor);prop('fill-outline-color','stroke',scalarColor);
    if(seenPaint.has('fill-outline-color'))style.width=1;opacity('fill-opacity','fill');
    if(style.width>0&&typeof paint['fill-opacity']==='number'&&seenPaint.has('fill-opacity')&&!expr.opacity)style.stroke[3]*=paint['fill-opacity'];
   }else if(raw.type==='line'){
    style.fill[3]=0;prop('line-color','stroke',scalarColor);prop('line-width','width',num(64));opacity('line-opacity','stroke');
    if(!expr.width&&Array.isArray(paint['line-dasharray'])&&paint['line-dasharray'].length===2){
     const d=paint['line-dasharray'].map(x=>typeof x==='number'?x*style.width:NaN);
     if(d.every(x=>Number.isFinite(x)&&x>=.5&&x<=256)){style.dash=d as [number,number];seenPaint.add('line-dasharray');fields++;}
    }
    const cap=layout['line-cap'],join=layout['line-join'];
    if(!Object.keys(expr).length&&(['butt','round','square'].includes(String(cap))||['round','bevel','miter'].includes(String(join)))){
     style.line_options={cap:['butt','round','square'].includes(String(cap))?cap as 'butt'|'round'|'square':'butt',join:['round','bevel','miter'].includes(String(join))?join as 'round'|'bevel'|'miter':'miter',miter_limit:2,width_stops:[]};
     if(cap===style.line_options.cap)seenLayout.add('line-cap');if(join===style.line_options.join)seenLayout.add('line-join');fields++;
    }
   }else if(raw.type==='circle'){
    style.fill[3]=0;style.width=0;prop('circle-color','point',scalarColor);prop('circle-radius','radius',num(64));opacity('circle-opacity','point');
    const w=asNumber(paint['circle-stroke-width'],0,4),c=color(paint['circle-stroke-color']??'#000'),a=asNumber(paint['circle-stroke-opacity']??1,0,1);
    if(w!==null&&c&&a!==null&&!expr.opacity){c[3]*=a;style.point_outline={width:w,color:c};for(const k of ['circle-stroke-width','circle-stroke-color','circle-stroke-opacity'])if(Object.hasOwn(paint,k))seenPaint.add(k);fields++;}
   }else{
    const field=layout['text-field'];const legacy=typeof field==='string'?/^\{([^{}]+)\}$/.exec(field):null;
    const f=legacy?.[1]??(Array.isArray(field)&&field[0]==='get'&&field.length===2?field[1]:null);
    if(!fieldPath(f)){out.skippedLayers++;continue;}
    const label:LabelStyle={field:f,size:16,color:[0,0,0,1],halo:[1,1,1,0],halo_width:0,placement:'auto',suffix:'',repeat_distance:0,min_zoom:0,max_zoom:22};
    style.fill[3]=style.stroke[3]=style.point[3]=0;style.width=style.radius=0;
    seenLayout.add('text-field');fields++;
    read(layout,'text-size',v=>asNumber(v,8,32),v=>label.size=v,seenLayout);
    read(paint,'text-color',color,v=>label.color=v,seenPaint);
    read(paint,'text-halo-color',color,v=>label.halo=v,seenPaint);
    read(paint,'text-halo-width',v=>asNumber(v,0,3),v=>label.halo_width=v,seenPaint);
    read(paint,'text-opacity',num(1),v=>{label.color[3]*=v;label.halo[3]*=v;},seenPaint);
    if(layout['symbol-placement']==='line'){label.placement='line';g='line';seenLayout.add('symbol-placement');}
    else if(layout['symbol-placement']==='point'){label.placement='point';seenLayout.add('symbol-placement');}
    style.label=label;
   }
   if(Object.keys(expr).length)style.expressions=expr;
   out.unsupportedProperties+=Object.keys(paint).filter(x=>!seenPaint.has(x)).length+Object.keys(layout).filter(x=>!seenLayout.has(x)).length+['filter','minzoom','maxzoom'].filter(k=>Object.hasOwn(raw,k)).length;
   // Only emit a verified native style. No source/filter copied, including
   // MapLibre's unrelated source-layer names and URL references.
   const clean=normalizeStyle(style),name=('ML · '+raw.id.replace(/[\u0000-\u001f\u007f-\u009f]/g,'').trim()).slice(0,80);
   if(!clean||!fields||name==='ML · '){out.skippedLayers++;continue;}
   const t=templateFromDraft(name,clean,g);if(t)out.templates.push(t);else out.skippedLayers++;
  }
  return out;
 }catch{return null;}
}
export function batchTemplateNames(existing:Template[],incoming:Template[],limit=100):{templates:Template[];skipped:number}{
 const names=new Set(existing.map(x=>x.name)),result:Template[]=[];
 for(const item of incoming){if(existing.length+result.length>=limit)break;let name=item.name,i=2;
  while(names.has(name)){const end=' ('+i+++')';name=item.name.slice(0,80-end.length)+end;}names.add(name);result.push({...structuredClone(item),name});
 }
 return {templates:result,skipped:incoming.length-result.length};
}
