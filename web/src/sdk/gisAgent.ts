import {getJson,postJson} from '../api';
import {normalizeStyle} from '../domain';
import type {Style} from '../types';
export type AgentModel={id:string;declared_context_tokens:number;input_byte_budget:number;bytes_per_token:number};
export type AgentStatus={enabled:boolean;router:string|null;models:AgentModel[];max_steps:number;max_layers:number;total_timeout_seconds:number;max_reference_bytes:number;max_tool_bytes:number;max_reply_bytes:number;read_only:true;raw_sql:false;sample_columns:string[];sample_consent_required:true;tools:string[];draft_proposals?:boolean};
export type AgentRequest={model:string;expected_router?:string;message:string;context?:string;layers?:string[];consent?:boolean;sample_consent?:boolean;sample_columns?:string[];reference?:{text:string;consent:true}};
export type ToolObservation={tool:string;layer:string|null;result:unknown};
export type AgentProposal={layer_id:string;style:Style|null;visible:boolean|null;opacity:number|null};
export type AgentResponse={reply:string;trace:ToolObservation[];model:string;read_only:true;complete:boolean;stop_reason?:'step_limit'|'repeated_tool';preview_only?:true;proposals?:AgentProposal[]};
export function validatedAgentProposals(raw:unknown,ids:string[],complete:boolean,previewOnly:unknown):AgentProposal[]{
 if(raw===undefined)return []; // older read-only server
 if(previewOnly!==true||!Array.isArray(raw)||raw.length>ids.length||!complete&&raw.length>0)throw Error('Неверные предложения агента');
 const seen=new Set<string>();
 return raw.map(value=>{
  if(!value||typeof value!=='object')throw Error('Неверное предложение агента');
  const p=value as AgentProposal;
  if(Object.keys(p).some(key=>!['layer_id','style','visible','opacity'].includes(key))||!ids.includes(p.layer_id)||seen.has(p.layer_id)||p.visible!==null&&typeof p.visible!=='boolean'||p.opacity!==null&&(typeof p.opacity!=='number'||!Number.isFinite(p.opacity)||p.opacity<0||p.opacity>1))throw Error('Неверное предложение агента');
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
