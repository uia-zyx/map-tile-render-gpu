import {getJson,postJson} from '../api';
export type AgentModel={id:string;declared_context_tokens:number;input_byte_budget:number;bytes_per_token:number};
export type AgentStatus={enabled:boolean;router:string|null;models:AgentModel[];max_steps:number;read_only:true;raw_sql:false;sample_columns:string[];tools:string[]};
export type AgentRequest={model:string;expected_router?:string;message:string;context?:string;layers?:string[];consent?:boolean};
export type ToolObservation={tool:string;layer:string|null;result:unknown};
export type AgentResponse={reply:string;trace:ToolObservation[];model:string;read_only:true;complete:boolean};
export const contextBytes=(value:string)=>new TextEncoder().encode(value).length;
/** Same-origin project-scoped SDK. Never stores or exposes provider credentials.
 * Consumers opt in explicitly to transmitting layer data on each request. */
export class GisAgentClient{
 constructor(private prefix=''){}
 async status(signal?:AbortSignal):Promise<AgentStatus>{const s=await getJson<AgentStatus>('/ai/agent/status',signal);if(s.read_only!==true||s.raw_sql!==false||!Array.isArray(s.models)||!Array.isArray(s.tools))throw Error('Неверные возможности агента');return s;}
 async run(body:AgentRequest,signal?:AbortSignal):Promise<AgentResponse>{if(!body.message.trim()||contextBytes(body.message)>32768||contextBytes(body.context??'')>4000000||body.layers&&body.layers.length>8||body.layers?.length&&!body.consent)throw Error('Проверьте контекст и разрешение передачи данных');const r=await postJson<AgentResponse>(this.prefix+'/ai/agent',body,signal);if(r.read_only!==true||typeof r.reply!=='string'||typeof r.complete!=='boolean'||r.model!==body.model||!Array.isArray(r.trace)||r.trace.length>4)throw Error('Неверный ответ агента');return r;}
}
