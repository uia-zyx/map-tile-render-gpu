import {getJson,postJson} from '../api/client';
import {normalizeStyle} from '../domain';
import type {Style} from '../domain/types';
export type AgentModel={id:string;declared_context_tokens:number;input_byte_budget:number;bytes_per_token:number};
export type AgentStatus={enabled:boolean;router:string|null;models:AgentModel[];max_steps:number;max_layers:number;total_timeout_seconds:number;max_reference_bytes:number;max_tool_bytes:number;max_reply_bytes:number;read_only:true;raw_sql:false;sample_columns:string[];sample_consent_required:true;tools:string[];draft_proposals?:boolean};
export type AgentRequest={model:string;expected_router?:string;message:string;context?:string;layers?:string[];consent?:boolean;sample_consent?:boolean;sample_columns?:string[];reference?:{text:string;consent:true}};
export type ToolObservation={tool:string;layer:string|null;result:unknown};
export type AgentProposal={layer_id:string;style:Style|null;visible:boolean|null;opacity:number|null;mode?:'style_patch';style_patch?:Record<string,unknown>;base_style_fields?:Record<string,unknown>};
export type AgentResponse={reply:string;trace:ToolObservation[];model:string;read_only:true;complete:boolean;stop_reason?:'step_limit'|'repeated_tool';preview_only?:true;proposals?:AgentProposal[]};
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
  if(r.read_only!==true||typeof r.reply!=='string'||typeof r.complete!=='boolean'||r.model!==body.model||!Array.isArray(r.trace)||r.trace.length>12||!r.complete&&r.stop_reason!=='step_limit'&&r.stop_reason!=='repeated_tool')throw Error('Неверный ответ агента');return {...r,proposals:validatedAgentProposals(r.proposals,body.layers??[],r.complete,r.preview_only)};
 }
}
