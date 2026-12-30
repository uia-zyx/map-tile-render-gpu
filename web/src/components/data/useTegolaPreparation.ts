import {useEffect,useRef,useState} from 'react';
import {postJson} from '../../api/client';
import type {Health} from '../../domain/types';
export type TegolaIssue={id:string;reason:string};
export type TegolaPlan={compile_ready:boolean;native_confirmation_ready?:boolean;native_automatic_ready?:boolean;partial_preview_ready?:boolean;maplibre_style_compatible:boolean;query_groups:number;issues:TegolaIssue[];maplibre_unsupported:TegolaIssue[];native_fidelity_issues:TegolaIssue[]};
type Input={prefix:string;revision:string|null;health:Health|null;dirty:boolean;busy:boolean;onChanged:(compatible:boolean)=>void;onPartial?:(binding:string,issues:TegolaIssue[])=>void};
// These are server-authorized native profiles with bounded source/geometry
// coverage and actual round-trip PNG tests, not generic fidelity overrides.
// Unknown or genuinely unsupported warnings still prevent automatic/full
// activation. The server independently validates generation/readiness.
const supportedNativeProfiles=new Set(['exact_point_coordinate_preview','native_complete_geometry_bounded_preview','managed_zero_buffer_mask_quantized_preview']);
export const nativePlanCompatible=(plan:TegolaPlan|null)=>!!plan?.compile_ready&&Array.isArray(plan.issues)&&plan.issues.length===0&&Array.isArray(plan.native_fidelity_issues)&&(plan.native_automatic_ready===true||plan.native_fidelity_issues.every(i=>supportedNativeProfiles.has(i.reason)));
export const nativePlanConfirmable=(plan:TegolaPlan|null)=>!!plan?.compile_ready&&Array.isArray(plan.issues)&&plan.issues.length===0&&Array.isArray(plan.native_fidelity_issues)&&(plan.native_confirmation_ready===true||(plan.native_fidelity_issues.some(i=>i.reason==='coarser_overlay_quantization')&&plan.native_fidelity_issues.every(i=>supportedNativeProfiles.has(i.reason)||i.reason==='coarser_overlay_quantization')));
const retryDelay=(signal:AbortSignal,ms:number)=>new Promise<boolean>(resolve=>{
 if(signal.aborted){resolve(false);return;}
 const done=(ok:boolean)=>{clearTimeout(timer);signal.removeEventListener('abort',abort);resolve(ok);};
 const abort=()=>done(false);
 const timer=setTimeout(()=>done(true),ms);
 signal.addEventListener('abort',abort,{once:true});
});
export function useTegolaPreparation(input:Input){
 const [cap,setCap]=useState(14),[planned,setPlanned]=useState<{key:string;value:TegolaPlan}|null>(null),[phase,setPhase]=useState<'planning'|'activating'|null>(null),[error,setError]=useState('');
 const latest=useRef(input);latest.current=input;
 const action=useRef<AbortController|null>(null);
 const state=input.health?.tegola_cache;
 const planKey=JSON.stringify([input.prefix,input.revision,cap]);
 const plan=planned?.key===planKey?planned.value:null;
 const canPlan=!!input.prefix&&!!input.revision&&!input.dirty&&!input.busy&&!phase&&input.health?.public_viewer!==true;
 const canPrepare=canPlan&&state?.activation_enabled===true;
 const requiresConfirmation=!nativePlanCompatible(plan)&&nativePlanConfirmable(plan);
 useEffect(()=>{action.current?.abort();action.current=null;setPlanned(null);setError('');setPhase(null);return()=>action.current?.abort();},[input.prefix,input.revision,cap]);
 useEffect(()=>{if(state?.available&&[14,18,22].includes(state.maxzoom??0))setCap(state.maxzoom!);},[state?.available,state?.maxzoom]);
 function unchanged(start:Input){const n=latest.current;return n.prefix===start.prefix&&n.revision===start.revision&&!n.dirty&&!n.busy&&n.health?.public_viewer!==true;}
 async function run(mode:'plan'|'prepare'|'activate'){
  if(action.current||!canPlan||(mode!=='plan'&&!canPrepare)||(mode==='activate'&&!nativePlanCompatible(plan)&&!nativePlanConfirmable(plan)&&!plan?.partial_preview_ready))return;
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
   const full=nativePlanCompatible(p)||(mode==='activate'&&nativePlanConfirmable(p));
   if(mode==='plan'||!full&&(nativePlanConfirmable(p)||!p?.partial_preview_ready)||ctrl.signal.aborted||!unchanged(start)||latest.current.health?.tegola_cache?.activation_enabled!==true)return;
   setPhase('activating');
   const body={revision:start.revision,cache_maxzoom:cap,allow_quantized_preview:true,offline_only:false};
   // A compiled subset may only bind the private operator preview. If a
   // full, otherwise compatible plan fails its actual readiness probe, the
   // private endpoint may also diagnose the typed source-local runtime fault.
   const activate=async(operator_partial_preview:boolean)=>{
    let response:Response|null=null;
    for(const delay of [0,500,1500,3500]){
     if(delay>0&&(!await retryDelay(ctrl.signal,delay)||!unchanged(start)))throw Error('Tegola activation cancelled');
     response=await fetch(start.prefix+'/tegola/activate',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({...body,operator_partial_preview,automatic:mode!=='activate'}),signal:ctrl.signal,cache:'no-store'});
     if(![429,503].includes(response.status)||delay===3500)break;
     // Busy generation admission does not change the pointer. The next
     // bounded attempt can use the completed worker instead of asking the operator.
     await response.body?.cancel().catch(()=>{});
    }
    if(!response)throw Error('Tegola activation unavailable');
    const data=await response.json().catch(()=>null);
    if(!response.ok){
     if(!operator_partial_preview&&response.status===422&&data?.code==='tegola_activation_readiness')return null;
     throw Error('HTTP '+response.status+(typeof data?.error==='string'?' · '+data.error.slice(0,180):''));
    }
    return data as {active:boolean;style_revision:string;maplibre_style_compatible:boolean;preview_active?:boolean;preview_binding?:string;issues?:TegolaIssue[]};
   };
   let result=await activate(!!p?.partial_preview_ready&&!full);
   if(result===null&&!ctrl.signal.aborted&&unchanged(start))result=await activate(true);
   if(ctrl.signal.aborted||!unchanged(start))return;
   if(result?.preview_active===true&&result.active===false&&result.style_revision===start.revision&&typeof result.preview_binding==='string'&&/^[0-9a-f]{64}$/.test(result.preview_binding)&&Array.isArray(result.issues)){
    latest.current.onPartial?.(result.preview_binding,result.issues);return;
   }
   if(!result?.active||result.style_revision!==start.revision||typeof result.maplibre_style_compatible!=='boolean')throw Error('Tegola activation not confirmed');
   latest.current.onChanged(result.maplibre_style_compatible);
  }catch(e){if(!ctrl.signal.aborted)setError(String(e));}finally{if(action.current===ctrl){action.current=null;setPhase(null);}}
 }
 return {cap,setCap,plan,phase,error,canPlan,canPrepare,requiresConfirmation,canActivate:canPrepare&&(nativePlanCompatible(plan)||requiresConfirmation||plan?.partial_preview_ready===true),check:()=>run('plan'),prepare:()=>run('prepare'),activate:()=>run('activate')};
}
export type TegolaPreparation=ReturnType<typeof useTegolaPreparation>;
