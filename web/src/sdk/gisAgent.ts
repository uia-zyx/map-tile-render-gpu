import {getJson,postJson} from '../api/client';
import {normalizeStyle} from '../domain';
import type {Style} from '../domain/types';
export type AgentModel={id:string;declared_context_tokens:number;input_byte_budget:number;bytes_per_token:number};
export type AgentStatus={enabled:boolean;router:string|null;models:AgentModel[];max_steps:number;max_layers:number;total_timeout_seconds:number;max_reference_bytes:number;max_tool_bytes:number;max_reply_bytes:number;read_only:true;raw_sql:false;sample_columns:string[];sample_consent_required:true;tools:string[];draft_proposals?:boolean;typed_symbol_preview?:boolean;python_execution?:false;video_input?:false};
export type AgentRequest={model:string;expected_router?:string;message:string;context?:string;layers?:string[];consent?:boolean;sample_consent?:boolean;sample_columns?:string[];reference?:{text:string;consent:true}};
export type ToolObservation={tool:string;layer:string|null;result:unknown};
export type AgentProposal={layer_id:string;style:Style|null;visible:boolean|null;opacity:number|null;mode?:'style_patch';style_patch?:Record<string,unknown>;base_style_fields?:Record<string,unknown>};
export type AgentSymbolProposal={layer_id:string;title:string;svg:string;preview_png:string;width:number;height:number;shape_count:number;review_only:true};
export type AgentResponse={reply:string;trace:ToolObservation[];model:string;read_only:true;complete:boolean;stop_reason?:'step_limit'|'repeated_tool';preview_only?:true;proposals?:AgentProposal[];symbol_proposals?:AgentSymbolProposal[]};
const forbidden=(key:string)=>['__proto__','prototype','constructor'].includes(key);
function checkedPatch(value:unknown):Record<string,unknown>{
 if(!value||typeof value!=='object'||Array.isArray(value)||Object.keys(value).length>40||contextBytes(JSON.stringify(value))>24576)throw Error('Неверные изменения стиля агента');
 const patch=value as Record<string,unknown>;
 if(Object.keys(patch).some(k=>forbidden(k)||k.length>128))throw Error('Неверные изменения стиля агента');
 return patch;
}
/** Apply exactly the server-validated canonical members to the current
 * draft. Never regenerate unrelated properties from a basic/style template. */
function orderedJson(value:unknown):string{
 if(value===undefined)return 'undefined';
 if(Array.isArray(value))return '['+value.map(orderedJson).join(',')+']';
 if(value&&typeof value==='object')return '{'+Object.keys(value).sort().map(k=>JSON.stringify(k)+':'+orderedJson((value as Record<string,unknown>)[k])).join(',')+'}';
 return JSON.stringify(value)??'undefined';
}
export function applyAgentStylePatch(current:Style,value:unknown,expected:unknown):Style{
 const patch=checkedPatch(value),base=checkedPatch(expected);
 if(Object.keys(base).length!==Object.keys(patch).length||Object.keys(patch).some(k=>!Object.prototype.hasOwnProperty.call(base,k)))throw Error('Неверная исходная версия стиля');
 const next:Record<string,unknown>={...current},expectedStyle:Record<string,unknown>={...current};
 for(const [key,v] of Object.entries(base)){if(v===null)delete expectedStyle[key];else expectedStyle[key]=v;}
 const actual=normalizeStyle(current),before=normalizeStyle(expectedStyle);
 if(!actual||!before||Object.keys(patch).some(key=>orderedJson((actual as unknown as Record<string,unknown>)[key])!==orderedJson((before as unknown as Record<string,unknown>)[key])))throw Error('Исходные поля стиля изменились. Запросите новое предложение.');
 for(const [key,v] of Object.entries(patch)){
  if(v===null){
   if(!Object.prototype.hasOwnProperty.call(next,key))throw Error('Неверное удаление поля стиля');
   delete next[key];
  }else next[key]=v;
 }
 const validated=normalizeStyle(next);
 if(!validated)throw Error('Несовместимые настройки стиля');
 const normalized=validated as unknown as Record<string,unknown>;
 for(const [key,v] of Object.entries(patch)){
  if(v!==null&&normalized[key]===undefined){
   // Default false flags may serialize as absent, but only when the
   // already-typed current style had that explicit flag.
   if(v===false&&Object.prototype.hasOwnProperty.call(current,key))delete next[key];
   else throw Error('Редактор не поддерживает предложенное поле стиля');
  }
 }
 return next as unknown as Style;
}
export function validatedAgentProposals(raw:unknown,ids:string[],complete:boolean,previewOnly:unknown):AgentProposal[]{
 if(raw===undefined)return []; // older read-only server
 if(previewOnly!==true||!Array.isArray(raw)||raw.length>ids.length||!complete&&raw.length>0)throw Error('Неверные предложения агента');
 const seen=new Set<string>();
 return raw.map(value=>{
  if(!value||typeof value!=='object')throw Error('Неверное предложение агента');
  const p=value as AgentProposal;
  const extended=p.mode==='style_patch';
  if(Object.keys(p).some(key=>!['layer_id','style','visible','opacity',...(extended?['mode','style_patch','base_style_fields']:[])].includes(key))||!ids.includes(p.layer_id)||seen.has(p.layer_id)||p.visible!==null&&typeof p.visible!=='boolean'||p.opacity!==null&&(typeof p.opacity!=='number'||!Number.isFinite(p.opacity)||p.opacity<0||p.opacity>1))throw Error('Неверное предложение агента');
  if(extended){
   const style_patch=checkedPatch(p.style_patch),base_style_fields=checkedPatch(p.base_style_fields);
   if(Object.keys(base_style_fields).length!==Object.keys(style_patch).length||Object.keys(style_patch).some(k=>!Object.prototype.hasOwnProperty.call(base_style_fields,k)))throw Error('Неверная исходная версия стиля');
   if(p.style!==null||!Object.keys(style_patch).length&&p.visible===null&&p.opacity===null)throw Error('Пустое изменение стиля агента');
   seen.add(p.layer_id);return {layer_id:p.layer_id,style:null,visible:p.visible,opacity:p.opacity,mode:'style_patch',style_patch,base_style_fields};
  }
  const keys=['fill','stroke','point','width','radius','generalize'];
  if(p.style!==null&&(!p.style||typeof p.style!=='object'||Object.keys(p.style).length!==keys.length||keys.some(k=>!Object.prototype.hasOwnProperty.call(p.style,k))))throw Error('Неверный основной стиль');
  const style=p.style===null?null:normalizeStyle(p.style);
  if(p.style!==null&&!style||!style&&p.visible===null&&p.opacity===null)throw Error('Пустой или неверный стиль агента');
  seen.add(p.layer_id);return {layer_id:p.layer_id,style,visible:p.visible,opacity:p.opacity};
 });
}
// The server creates this canonical static SVG itself and decodes it with
// the native allowlist. On the client we display only decoded PNG, never
// insert raw SVG into the DOM; download also validates its small grammar.
function canonicalSymbol(svg:string,count:number):boolean{
 const root='<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">';
 if(!svg.startsWith(root)||!svg.endsWith('</svg>')||contextBytes(svg)>24576)return false;
 let remaining=svg.slice(root.length,-6),n=0;
 const geometries:Record<string,string[]>={rect:['x','y','width','height'],circle:['cx','cy','r'],ellipse:['cx','cy','rx','ry'],line:['x1','y1','x2','y2'],polygon:['points'],polyline:['points'],path:['d']};
 while(remaining){
  const match=remaining.match(/^<(rect|circle|ellipse|line|polygon|polyline|path) ([^<>]+)\/>/);
  if(!match)return false;remaining=remaining.slice(match[0].length);n++;
  let attrs=match[2];const seen=new Set<string>();const allowed=[...geometries[match[1]],'fill','stroke','stroke-width','stroke-linecap','stroke-linejoin'];
  while(attrs){const a=attrs.match(/^([a-z0-9-]+)="([^"]*)"(?: |$)/);if(!a||seen.has(a[1])||!allowed.includes(a[1]))return false;attrs=attrs.slice(a[0].length);seen.add(a[1]);const [key,v]=a.slice(1);
   if(key==='fill'||key==='stroke'){if(!/^(?:none|#[0-9a-f]{3}|#[0-9a-f]{6}|#[0-9a-f]{8})$/i.test(v))return false;}
   else if(key==='stroke-linecap'||key==='stroke-linejoin'){if(v!=='round')return false;}
   else if(key==='d'){if(!v||v.length>1024||!/^[-+0-9.,\sMmLlHhVvCcSsQqTtAaZz]+$/.test(v))return false;}
   else if(key==='points'){if(!v||!/^[-+0-9.,\s]+$/.test(v))return false;}
   else if(!/^-?(?:\d+(?:\.\d*)?|\.\d+)$/.test(v)||!Number.isFinite(Number(v)))return false;
  }
  if(allowed.some(k=>!seen.has(k)))return false;
 }
 return n===count&&n>=1&&n<=32;
}
export function validatedAgentSymbols(raw:unknown,ids:string[],complete:boolean,previewOnly:unknown):AgentSymbolProposal[]{
 if(raw===undefined)return [];
 if(previewOnly!==true||!Array.isArray(raw)||raw.length>4||!complete&&raw.length>0)throw Error('Неверные предложения символов');
 const seen=new Set<string>();return raw.map(v=>{
  if(!v||typeof v!=='object')throw Error('Неверное предложение символа');const p=v as AgentSymbolProposal;
  if(Object.keys(p).some(k=>!['layer_id','title','svg','preview_png','width','height','shape_count','review_only'].includes(k))||!ids.includes(p.layer_id)||seen.has(p.layer_id)||p.review_only!==true||typeof p.title!=='string'||!p.title.trim()||Array.from(p.title).length>80||p.width!==256||p.height!==256||!Number.isInteger(p.shape_count)||typeof p.svg!=='string'||!canonicalSymbol(p.svg,p.shape_count)||typeof p.preview_png!=='string'||p.preview_png.length>175000||!/^data:image\/png;base64,iVBOR[A-Za-z0-9+/]*={0,2}$/.test(p.preview_png))throw Error('Неверное предложение символа');
  seen.add(p.layer_id);return p;
 });
}
export const contextBytes=(value:string)=>new TextEncoder().encode(value).length;
/** Same-origin project-scoped SDK. Never stores or exposes provider credentials.
 * Metadata, scalar samples and reference text require distinct opt-ins. */
export class GisAgentClient{
 constructor(private prefix=''){}
 async status(signal?:AbortSignal):Promise<AgentStatus>{const s=await getJson<AgentStatus>('/ai/agent/status',signal);if(s.read_only!==true||s.raw_sql!==false||s.sample_consent_required!==true||!Array.isArray(s.models)||!Array.isArray(s.tools)||!Array.isArray(s.sample_columns)||!Number.isInteger(s.max_layers)||s.max_layers<1||s.max_layers>128||!Number.isInteger(s.max_steps)||s.max_steps<2||s.max_steps>12)throw Error('Неверные возможности агента');return s;}
 async run(body:AgentRequest,signal?:AbortSignal):Promise<AgentResponse>{
  const scope=!!body.layers?.length||!!body.context;
  if(!body.message.trim()||contextBytes(body.message)>32768||contextBytes(body.context??'')>4000000||body.layers&&body.layers.length>128||scope&&!body.consent||(scope||body.reference)&&!body.expected_router||body.reference&&(!body.reference.consent||!body.reference.text.trim()||contextBytes(body.reference.text)>65536)||body.sample_columns?.length&&!body.sample_consent||body.sample_consent&&(!body.layers?.length||!body.sample_columns?.length))throw Error('Проверьте контекст и разрешение передачи данных');
  const r=await postJson<AgentResponse>(this.prefix+'/ai/agent',body,signal);
  if(r.read_only!==true||typeof r.reply!=='string'||typeof r.complete!=='boolean'||r.model!==body.model||!Array.isArray(r.trace)||r.trace.length>12||!r.complete&&r.stop_reason!=='step_limit'&&r.stop_reason!=='repeated_tool')throw Error('Неверный ответ агента');return {...r,proposals:validatedAgentProposals(r.proposals,body.layers??[],r.complete,r.preview_only),symbol_proposals:validatedAgentSymbols(r.symbol_proposals,body.layers??[],r.complete,r.preview_only)};
 }
}
