import {mergeBasicStyle,normalizeStyle} from '..';
import {normalizeBlendMode} from '../style/blendDomain';
import type {Layer,Style} from '../types';
export const PROJECT_AI_BATCH=8,PROJECT_AI_MAX=128;
export type ProjectProposal={layer_id:string;style:Style|null;visible:boolean|null;opacity:number|null};
export type ProjectBatch={reply:string;proposals:ProjectProposal[];coverage:string[];snapshot:string;batch_count:number;preview_only:true;database_metadata:{layer_id:string;available:boolean}[]};
export const layerFingerprint=(layers:Layer[])=>JSON.stringify(layers.map(l=>[l.id,l.kind,l.title,l.visible,l.opacity,normalizeBlendMode(l.blend_mode),l.style,l.override,l.min_zoom,l.max_zoom,l.min_scale_denominator??null,l.max_scale_denominator??null,l.hillshade]));
export function validateProjectBatch(raw:ProjectBatch,ids:string[],snapshot:string|null,batchCount:number):ProjectBatch{
 if(raw?.preview_only!==true||typeof raw.reply!=='string'||!raw.reply.trim()||typeof raw.snapshot!=='string'||!/^[a-f0-9]{64}$/.test(raw.snapshot)||snapshot!==null&&raw.snapshot!==snapshot||raw.batch_count!==batchCount||!Array.isArray(raw.coverage)||raw.coverage.length!==ids.length||raw.coverage.some((id,i)=>id!==ids[i])||!Array.isArray(raw.proposals)||raw.proposals.length>ids.length||!Array.isArray(raw.database_metadata))throw Error('Неполный ответ проекта или изменение версии. Предложения не применены.');
 const seen=new Set<string>();const proposals=raw.proposals.map(p=>{if(!ids.includes(p.layer_id)||seen.has(p.layer_id)||p.visible!==null&&typeof p.visible!=='boolean'||p.opacity!==null&&(typeof p.opacity!=='number'||!Number.isFinite(p.opacity)||p.opacity<0||p.opacity>1))throw Error('Неверные параметры предложения');seen.add(p.layer_id);const style=p.style===null?null:normalizeStyle(p.style);if(p.style!==null&&(!style||typeof p.style.generalize!=='boolean'))throw Error('Неверный формат стиля');if(style===null&&p.visible===null&&p.opacity===null)throw Error('Пустое изменение');return {...p,style}});
 const metaSeen=new Set<string>();for(const m of raw.database_metadata){if(!ids.includes(m.layer_id)||metaSeen.has(m.layer_id)||typeof m.available!=='boolean')throw Error('Неверный отчёт о метаданных');metaSeen.add(m.layer_id)}
 return {...raw,proposals};
}
/** A single update preserving all non-AI style fields and all unproposed layers. */
export function applyProjectProposals(layers:Layer[],proposals:ProjectProposal[],expected:string):Layer[]{
 if(layerFingerprint(layers)!==expected)throw Error('Карта изменилась во время диалога. Сформируйте новое предложение.');
 const byId=new Map<string,ProjectProposal>();for(const p of proposals){const l=layers.find(l=>l.id===p.layer_id);if(!l||byId.has(p.layer_id)||p.style&&!(l.override??l.style))throw Error('Неверный или растровый слой в предложении');byId.set(p.layer_id,p)}
 return layers.map(l=>{const p=byId.get(l.id);if(!p)return l;return {...l,...(p.style?{override:mergeBasicStyle((l.override??l.style)!,p.style)}:{}),...(p.visible!==null?{visible:p.visible}:{}),...(p.opacity!==null?{opacity:p.opacity}:{})}});
}
