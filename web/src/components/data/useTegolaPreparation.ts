import {useEffect,useRef,useState} from 'react';
import {postJson} from '../../api/client';
import type {Health} from '../../domain/types';
export type TegolaIssue={id:string;reason:string};
export type TegolaPlan={compile_ready:boolean;maplibre_style_compatible:boolean;query_groups:number;issues:TegolaIssue[];maplibre_unsupported:TegolaIssue[];native_fidelity_issues:TegolaIssue[]};
type Input={prefix:string;revision:string|null;health:Health|null;dirty:boolean;busy:boolean;onChanged:(compatible:boolean)=>void};
export const nativePlanCompatible=(plan:TegolaPlan|null)=>!!plan?.compile_ready&&Array.isArray(plan.issues)&&plan.issues.length===0&&Array.isArray(plan.native_fidelity_issues)&&!plan.native_fidelity_issues.some(i=>i.reason!=='exact_point_coordinate_preview');
export function useTegolaPreparation(input:Input){
 const [cap,setCap]=useState(14),[planned,setPlanned]=useState<{key:string;value:TegolaPlan}|null>(null),[phase,setPhase]=useState<'planning'|'activating'|null>(null),[error,setError]=useState('');
 const latest=useRef(input);latest.current=input;
 const action=useRef<AbortController|null>(null);
 const state=input.health?.tegola_cache;
 const planKey=JSON.stringify([input.prefix,input.revision,cap]);
 const plan=planned?.key===planKey?planned.value:null;
 const canPlan=!!input.prefix&&!!input.revision&&!input.dirty&&!input.busy&&!phase&&input.health?.public_viewer!==true;
 const canPrepare=canPlan&&state?.activation_enabled===true;
 useEffect(()=>{action.current?.abort();action.current=null;setPlanned(null);setError('');setPhase(null);return()=>action.current?.abort();},[input.prefix,input.revision,cap]);
 useEffect(()=>{if(state?.available&&[14,18,22].includes(state.maxzoom??0))setCap(state.maxzoom!);},[state?.available,state?.maxzoom]);
 function unchanged(start:Input){const n=latest.current;return n.prefix===start.prefix&&n.revision===start.revision&&!n.dirty&&!n.busy&&n.health?.public_viewer!==true;}
 async function run(mode:'plan'|'prepare'|'activate'){
  if(action.current||!canPlan||(mode!=='plan'&&!canPrepare)||(mode==='activate'&&!nativePlanCompatible(plan)))return;
  const start=latest.current,ctrl=new AbortController();action.current=ctrl;setError('');
  try{
   let p=plan;
   if(mode!=='activate'){
    setPhase('planning');setPlanned(null);
    p=await postJson<TegolaPlan>(start.prefix+'/tegola/plan',{revision:start.revision,cache_maxzoom:cap},ctrl.signal);
    if(ctrl.signal.aborted||!unchanged(start))return;
    if(typeof p.compile_ready!=='boolean'||typeof p.maplibre_style_compatible!=='boolean'||![p.issues,p.maplibre_unsupported,p.native_fidelity_issues].every(Array.isArray))throw Error('Invalid Tegola plan');
    setPlanned({key:planKey,value:p});
   }
   if(mode==='plan'||!nativePlanCompatible(p)||ctrl.signal.aborted||!unchanged(start)||latest.current.health?.tegola_cache?.activation_enabled!==true)return;
   setPhase('activating');
   const result=await postJson<{active:boolean;style_revision:string;maplibre_style_compatible:boolean}>(start.prefix+'/tegola/activate',{revision:start.revision,cache_maxzoom:cap,allow_quantized_preview:true,offline_only:false},ctrl.signal);
   if(ctrl.signal.aborted)return;
   if(!result.active||result.style_revision!==start.revision||typeof result.maplibre_style_compatible!=='boolean')throw Error('Tegola activation not confirmed');
   latest.current.onChanged(result.maplibre_style_compatible);
  }catch(e){if(!ctrl.signal.aborted)setError(String(e));}finally{if(action.current===ctrl){action.current=null;setPhase(null);}}
 }
 return {cap,setCap,plan,phase,error,canPlan,canPrepare,canActivate:canPrepare&&nativePlanCompatible(plan),check:()=>run('plan'),prepare:()=>run('prepare'),activate:()=>run('activate')};
}
export type TegolaPreparation=ReturnType<typeof useTegolaPreparation>;
