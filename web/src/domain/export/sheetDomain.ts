import type {Bounds,Renderer,Layer} from '../types';
import {HALF,validBounds} from '..';
import {compositeIsDraft,type SharedComposite} from '../render/sharedComposite';
import type {ProjectionFamily,ProjectionRecord} from '../map/projectionDomain';

export const SHEET_TEMPLATES=['soviet','european','american'] as const;
export type SheetTemplate=typeof SHEET_TEMPLATES[number];
export type SheetOrder='saved'|'civil';
export type SheetFormat='png'|'pdf';
export type SheetSeriesMode='auto'|'custom';
export type SheetSeries='sk42_indexed'|'gsk2011_indexed'|'us_7_5'|'us_30_60'|'custom_metric';
export type SheetOrderCaps={id:SheetOrder;title:string;description:string};
export type SheetTemplateCaps={id:SheetTemplate;title:string;scales:number[];description:string};
export type SheetCaps={available:true;templates:SheetTemplateCaps[];min_pixels:number;max_pixels:number;min_dpi:number;max_dpi:number;max_tiles:number;max_layers:number;max_active_layers:number;orders:SheetOrderCaps[];max_seconds:number;max_concurrent:1;format:'png';formats?:SheetFormat[];series_modes?:SheetSeriesMode[];min_actual_dpi?:number;job_progress?:boolean};
export type SheetProgress={stage:'preparing'|'native'|'layout'|'download';completed:number;total:number;cancelled:boolean};
export type SheetRequest={template:SheetTemplate;center:[number,number];pixels:number;scale:number;dpi:number;layers:string[];order:SheetOrder;crs?:string;family?:ProjectionFamily;series?:SheetSeriesMode;title?:string;renderer?:'cpu'|'gpu';priorities?:number[];buffer?:number;format?:SheetFormat;legend_page?:boolean};
export type SheetPlan={template:SheetTemplate;crs:string;projection:string;scale:number;dpi:number;pixels:number;map_rect:[number,number,number,number];projected_bbox:[number,number,number,number];ground_width_m:number;ground_height_m:number;source_zoom:number;tile_count:number;warning:string;legend_layers:string[];render_layers:string[];requested_dpi?:number;series?:SheetSeries;sheet_index?:string|null;geographic_bounds?:[number,number,number,number]|null;output_format?:SheetFormat;legend_page?:boolean};
const object=(v:unknown):v is Record<string,unknown>=>!!v&&typeof v==='object'&&!Array.isArray(v);
const integer=(v:unknown,min:number,max:number):v is number=>typeof v==='number'&&Number.isInteger(v)&&v>=min&&v<=max;
const number=(v:unknown):v is number=>typeof v==='number'&&Number.isFinite(v);
const str=(v:unknown,max:number):v is string=>typeof v==='string'&&v.length<=max&&!/[\u0000-\u001f\u007f-\u009f]/.test(v);
const template=(v:unknown):v is SheetTemplate=>SHEET_TEMPLATES.includes(v as SheetTemplate);
const scales=[24000,25000,50000,100000,200000];
export const sheetProjectionFamilies=(template:SheetTemplate):ProjectionFamily[]=>template==='soviet'?['sk42','gsk2011','utm_wgs84']:template==='european'?['etrs89','utm_wgs84']:['nad83','utm_wgs84'];

export function parseSheetCaps(raw:unknown):SheetCaps|null{
 if(!object(raw)||raw.available!==true||raw.format!=='png'||raw.max_concurrent!==1||!integer(raw.min_pixels,1000,10000)||!integer(raw.max_pixels,raw.min_pixels,10000)||!integer(raw.min_dpi,96,600)||!integer(raw.max_dpi,raw.min_dpi,600)||!integer(raw.max_layers,1,128)||!integer(raw.max_active_layers,1,raw.max_layers)||!Array.isArray(raw.orders)||raw.orders.length<1||raw.orders.length>2||!integer(raw.max_tiles,1,100000)||!integer(raw.max_seconds,1,7200)||!Array.isArray(raw.templates)||!raw.templates.length||raw.templates.length>3)return null;
 if(raw.job_progress!==undefined&&typeof raw.job_progress!=='boolean')return null;
 if(raw.formats!==undefined&&(!Array.isArray(raw.formats)||!raw.formats.includes('png')||raw.formats.some(v=>v!=='png'&&v!=='pdf')||new Set(raw.formats).size!==raw.formats.length))return null;
 const seen=new Set<string>();
 for(const t of raw.templates){
  if(!object(t)||!template(t.id)||seen.has(t.id)||!str(t.title,200)||!str(t.description,1000)||!Array.isArray(t.scales)||!t.scales.length||t.scales.some(s=>!scales.includes(s))||new Set(t.scales).size!==t.scales.length)return null;
  seen.add(t.id);
 }
 const modeIds=new Set<string>();
 for(const o of raw.orders){if(!object(o)||!['saved','civil'].includes(o.id as string)||modeIds.has(o.id as string)||!str(o.title,200)||!str(o.description,1000))return null;modeIds.add(o.id as string);}
 if(!modeIds.has('saved'))return null;
 if(raw.series_modes!==undefined&&(!Array.isArray(raw.series_modes)||!raw.series_modes.length||raw.series_modes.some(v=>!['auto','custom'].includes(v))||new Set(raw.series_modes).size!==raw.series_modes.length||!integer(raw.min_actual_dpi,1,raw.min_dpi)))return null;
 return raw as unknown as SheetCaps;
}

export function parseSheetProgress(raw:unknown,maxTiles:number):SheetProgress|null{
 if(!object(raw)||!['preparing','native','layout','download'].includes(raw.stage as string)||!integer(raw.total,0,maxTiles)||!integer(raw.completed,0,raw.total)||typeof raw.cancelled!=='boolean')return null;
 if(raw.stage!=='preparing'&&raw.total===0||['layout','download'].includes(raw.stage as string)&&raw.completed!==raw.total)return null;
 return raw as unknown as SheetProgress;
}

export function centerFromBounds(b:Bounds|null):[number,number]|null{
 if(!validBounds(b))return null;
 const [x0,y0,x1,y1]=b!;
 return [(x0+x1)/2/HALF*180,Math.atan(Math.sinh((y0+y1)/2/HALF*Math.PI))*180/Math.PI];
}
export function parseCenter(lon:string,lat:string):[number,number]|null{
 if(!lon.trim()||!lat.trim())return null;
 const x=Number(lon),y=Number(lat);
 return Number.isFinite(x)&&Number.isFinite(y)&&Math.abs(x)<=180&&Math.abs(y)<=85.05112878?[x,y]:null;
}
export function validSheetTitle(v:string){return Array.from(v).length<=120&&!/[\u0000-\u001f\u007f-\u009f]/.test(v);}
export function buildSheetRequest({caps,template:id,center,pixels,scale,dpi,title,layers,renderer,single,shared,order,projectionFamily='auto',projectionCrs='',registry=[],series='auto',format='png',legendPage=false}:{caps:SheetCaps|null;template:SheetTemplate;center:[number,number]|null;pixels:number;scale:number;dpi:number;title:string;layers:Layer[];renderer:Renderer;single:boolean;shared?:SharedComposite|null;order:SheetOrder;projectionFamily?:ProjectionFamily|'auto';projectionCrs?:string;registry?:ProjectionRecord[];series?:SheetSeriesMode;format?:SheetFormat;legendPage?:boolean}):{request:SheetRequest|null;reason:string}{
 if(!caps)return {request:null,reason:'Сервер не подтвердил экспорт листов.'};
 if(format==='pdf'&&!caps.formats?.includes('pdf'))return {request:null,reason:'Сервер не подтвердил экспорт PDF.'};
 const t=caps.templates.find(t=>t.id===id);
 if(!caps.orders.some(o=>o.id===order))return {request:null,reason:'Сервер не подтвердил этот порядок слоёв.'};
 if(!t||!t.scales.includes(scale))return {request:null,reason:'Выберите поддерживаемый масштаб шаблона.'};
 if(projectionFamily!=='auto'&&(!sheetProjectionFamilies(id).includes(projectionFamily)||!registry.some(p=>p.family===projectionFamily)||projectionCrs&&!registry.some(p=>p.crs===projectionCrs&&p.family===projectionFamily)))return {request:null,reason:'Выберите поддерживаемую систему и зону для этого шаблона.'};
 if(caps.series_modes&&!caps.series_modes.includes(series))return {request:null,reason:'Сервер не подтвердил этот режим листа.'};
 if(!center||center.some(v=>!Number.isFinite(v))||Math.abs(center[0])>180||Math.abs(center[1])>85.05112878)return {request:null,reason:'Выберите центр на карте или укажите долготу и широту.'};
 if(!integer(pixels,caps.min_pixels,caps.max_pixels)||!integer(dpi,caps.min_dpi,caps.max_dpi))return {request:null,reason:'Проверьте размер PNG и DPI.'};
 if(!validSheetTitle(title))return {request:null,reason:'Название: до 120 символов без управляющих символов.'};
 const active=layers.filter(l=>l.visible&&l.opacity>0);
 if(!single||!shared)return {request:null,reason:'Выберите режим «Единый серверный PNG» и видимые слои.'};
 if(compositeIsDraft(shared)||active.some(l=>l.override!=null))return {request:null,reason:'Сохраните стили и композицию проекта перед экспортом листа.'};
 if(!active.length||active.length>caps.max_layers||shared.layers.length!==active.length||shared.layers.some((id,i)=>active[i].id!==id)||shared.priorities.length!==active.length||shared.priorities.some(v=>!integer(v,-1000,1000))||!integer(shared.buffer,0,32))return {request:null,reason:'Состав слоёв или приоритеты превышают ограничения экспорта.'};
 return {request:{template:id,center,pixels,scale,dpi,layers:shared.layers.slice(),order,...(caps.series_modes?{series}:{}),...(projectionFamily==='auto'?{}:projectionCrs?{crs:projectionCrs}:{family:projectionFamily}),...(title.trim()?{title:title.trim()}:{}),...(renderer!=='auto'?{renderer}:{}),priorities:shared.priorities.slice(),buffer:shared.buffer,...(format==='pdf'?{format,legend_page:legendPage}:{})},reason:''};
}
export function parseSheetPlan(raw:unknown,request:SheetRequest,caps:SheetCaps,registry:ProjectionRecord[]=[]):SheetPlan|null{
 if(!object(raw)||raw.template!==request.template||raw.scale!==request.scale||!integer(raw.dpi,request.series==='auto'?(caps.min_actual_dpi??caps.min_dpi):request.dpi,request.dpi)||raw.pixels!==request.pixels||typeof raw.crs!=='string'||!/^EPSG:[1-9][0-9]{2,6}$/.test(raw.crs)||!str(raw.projection,256)||!str(raw.warning,2000)||!integer(raw.source_zoom,0,22)||!integer(raw.tile_count,1,caps.max_tiles)||!number(raw.ground_width_m)||raw.ground_width_m<=0||!number(raw.ground_height_m)||raw.ground_height_m<=0||!Array.isArray(raw.map_rect)||raw.map_rect.length!==4||!raw.map_rect.every(n=>integer(n,0,request.pixels))||raw.map_rect[2]<=0||raw.map_rect[3]<=0||raw.map_rect[0]+raw.map_rect[2]>request.pixels||raw.map_rect[1]+raw.map_rect[3]>request.pixels||!Array.isArray(raw.projected_bbox)||raw.projected_bbox.length!==4||!raw.projected_bbox.every(number)||raw.projected_bbox[0]>=raw.projected_bbox[2]||raw.projected_bbox[1]>=raw.projected_bbox[3]||!Array.isArray(raw.legend_layers)||raw.legend_layers.length>caps.max_active_layers||raw.legend_layers.some(v=>!str(v,256))||!Array.isArray(raw.render_layers)||raw.render_layers.length>caps.max_active_layers||raw.render_layers.some(v=>!str(v,256)))return null;
 if(request.format==='pdf'&&(raw.output_format!=='pdf'||raw.legend_page!==!!request.legend_page))return null;
 if(request.crs&&raw.crs!==request.crs||request.family&&!registry.some(p=>p.crs===raw.crs&&p.family===request.family))return null;
 if(request.series!==undefined){
  if(raw.requested_dpi!==request.dpi||!['sk42_indexed','gsk2011_indexed','us_7_5','us_30_60','custom_metric'].includes(raw.series as string)||request.series==='custom'&&raw.series!=='custom_metric'||!(raw.sheet_index===null||str(raw.sheet_index,200))||!(raw.geographic_bounds===null||Array.isArray(raw.geographic_bounds)&&raw.geographic_bounds.length===4&&raw.geographic_bounds.every(number)&&Math.abs(raw.geographic_bounds[0])<=180&&Math.abs(raw.geographic_bounds[2])<=180&&raw.geographic_bounds[1]>=-90&&raw.geographic_bounds[3]<=90&&raw.geographic_bounds[1]<raw.geographic_bounds[3]))return null;
 }
 return raw as unknown as SheetPlan;
}
/** Read only the PNG signature and IHDR dimensions. No client-side re-rendering. */
export function pngDimensions(bytes:Uint8Array):[number,number]|null{
 if(bytes.byteLength<24||![137,80,78,71,13,10,26,10].every((v,i)=>bytes[i]===v)||![0,0,0,13,73,72,68,82].every((v,i)=>bytes[i+8]===v))return null;
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength);
 const w=v.getUint32(16),h=v.getUint32(20);
 return w&&h?[w,h]:null;
}

/** PNG physical pixel density (pixels/metre) from pHYs before IDAT. */
export function pngPrintResolution(bytes:Uint8Array):[number,number]|null{
 if(!pngDimensions(bytes))return null;
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength);
 for(let pos=8;pos+12<=bytes.byteLength;){
  const len=v.getUint32(pos),end=pos+12+len;
  if(end>bytes.byteLength)return null;
  const type=v.getUint32(pos+4);
  if(type===0x70485973)return len===9&&v.getUint8(pos+16)===1?[v.getUint32(pos+8),v.getUint32(pos+12)]:null;
  if(type===0x49444154)return null;
  pos=end;
 }
 return null;
}

/** PDF signature and terminal marker; never mistake an HTML error for a PDF. */
export function validPdfFile(header:Uint8Array,tail:Uint8Array){
 return new TextDecoder().decode(header.slice(0,8)).match(/^%PDF-[0-9]\.[0-9]$/)!==null&&/%%EOF\s*$/.test(new TextDecoder().decode(tail));
}
