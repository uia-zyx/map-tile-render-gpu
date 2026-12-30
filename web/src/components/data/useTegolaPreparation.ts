import {useEffect,useRef,useState} from 'react';
import {postJson} from '../../api/client';
import type {Health} from '../../domain/types';
export type TegolaIssue={id:string;reason:string};
export type TegolaPlan={compile_ready:boolean;native_confirmation_ready?:boolean;safe_automatic_native?:boolean;explicit_native_confirmation_required?:boolean;partial_preview_ready?:boolean;maplibre_style_compatible:boolean;query_groups:number;issues:TegolaIssue[];maplibre_unsupported:TegolaIssue[];native_fidelity_issues:TegolaIssue[]};
type Input={auto?:boolean;prepareOnSelect?:boolean;prefix:string;revision:string|null;health:Health|null;dirty:boolean;busy:boolean;onChanged:(compatible:boolean)=>void;onPartial?:(binding:string,issues:TegolaIssue[])=>void};
// These are server-authorized native profiles with bounded source/geometry
// coverage and actual round-trip PNG tests, not generic fidelity overrides.
// Unknown or genuinely unsupported warnings still prevent automatic/full
// activation. The server independently validates generation/readiness.
const supportedNativeProfiles=new Set(['exact_point_coordinate_preview','native_complete_geometry_bounded_preview','managed_zero_buffer_mask_quantized_preview']);
function parsePlan(value:unknown):TegolaPlan|null{
 if(!value||typeof value!=='object')return null;
 const plan=value as TegolaPlan;
 return typeof plan.compile_ready==='boolean'&&typeof plan.maplibre_style_compatible==='boolean'&&
  [plan.issues,plan.maplibre_unsupported,plan.native_fidelity_issues].every(Array.isArray)?plan:null;
}
const completeNativePlan=(plan:TegolaPlan|null):plan is TegolaPlan=>!!plan?.compile_ready&&Array.isArray(plan.issues)&&plan.issues.length===0&&Array.isArray(plan.native_fidelity_issues);
export const nativePlanCompatible=(plan:TegolaPlan|null)=>completeNativePlan(plan)&&plan.native_fidelity_issues.every(i=>supportedNativeProfiles.has(i.reason));
export const nativePlanAutomatic=(plan:TegolaPlan|null)=>completeNativePlan(plan)&&plan.safe_automatic_native===true;
export function nativePlanConfirmable(plan:TegolaPlan|null){
 if(!completeNativePlan(plan)||nativePlanAutomatic(plan))return false;
 if(typeof plan.explicit_native_confirmation_required==='boolean')return plan.explicit_native_confirmation_required;
 return plan.native_confirmation_ready===true||
  (plan.native_fidelity_issues.some(i=>i.reason==='coarser_overlay_quantization')&&
   plan.native_fidelity_issues.every(i=>supportedNativeProfiles.has(i.reason)||i.reason==='coarser_overlay_quantization'));
}
const caps=[14,18,22];
const capKey=(prefix:string)=>'map-tile-gpu.tegola-cap.'+prefix;
function storedCap(prefix:string){
 try{const value=Number(localStorage.getItem(capKey(prefix)));return caps.includes(value)?value:null;}catch{return null;}
}
export function useTegolaPreparation(input:Input){
 const [selectedCap,selectCap]=useState(()=>storedCap(input.prefix));
 const [planned,setPlanned]=useState<{key:string;value:TegolaPlan}|null>(null),[phase,setPhase]=useState<'planning'|'activating'|null>(null),[error,setError]=useState('');
 const latest=useRef(input);latest.current=input;
 const action=useRef<AbortController|null>(null),attempted=useRef<string|null>(null);
 const state=input.health?.tegola_cache;
 const cap=selectedCap??(state?.available&&caps.includes(state.maxzoom??0)?state.maxzoom!:14);
 function setCap(value:number){
  if(!caps.includes(value))return;
  selectCap(value);
  try{localStorage.setItem(capKey(input.prefix),String(value));}catch{}
 }
 const planKey=JSON.stringify([input.prefix,input.revision,cap]);
 const latestPlanKey=useRef(planKey);latestPlanKey.current=planKey;
 const plan=planned?.key===planKey?planned.value:null;
 const canPlan=!!input.prefix&&!!input.revision&&!input.dirty&&!input.busy&&!phase&&input.health?.public_viewer!==true;
 const canPrepare=canPlan&&state?.activation_enabled===true;
 const requiresConfirmation=nativePlanConfirmable(plan);
 useEffect(()=>{
  action.current?.abort();action.current=null;attempted.current=null;setPlanned(null);setError('');setPhase(null);
  return()=>{action.current?.abort();};
 },[planKey]);
 useEffect(()=>{
  if(input.dirty&&action.current){action.current.abort();action.current=null;attempted.current=null;setPhase(null);}
 },[input.dirty]);
 function unchanged(start:Input){
  const n=latest.current;
  return latestPlanKey.current===planKey&&n.prefix===start.prefix&&n.revision===start.revision&&!n.dirty&&!n.busy&&n.health?.public_viewer!==true;
 }
 async function run(mode:'plan'|'prepare'|'activate'|'automatic'|'selection'){
  if(action.current||!canPlan||(mode!=='plan'&&!canPrepare)||(mode==='activate'&&!nativePlanCompatible(plan)&&!nativePlanConfirmable(plan)&&!plan?.partial_preview_ready))return;
  const start=latest.current,ctrl=new AbortController();action.current=ctrl;setError('');
  try{
   let p=plan;
   if(mode!=='activate'){
    setPhase('planning');setPlanned(null);
    p=parsePlan(await postJson<unknown>(start.prefix+'/tegola/plan',{revision:start.revision,cache_maxzoom:cap},ctrl.signal));
    if(ctrl.signal.aborted||!unchanged(start))return;
    if(!p)throw Error('Invalid Tegola plan');
    setPlanned({key:planKey,value:p});
   }
   const safe=nativePlanAutomatic(p);
   const exactSelection=mode==='selection'&&completeNativePlan(p)&&p.native_fidelity_issues.length===0;
   const full=safe||nativePlanCompatible(p)||(mode==='activate'&&nativePlanConfirmable(p));
   if(mode==='plan'||(mode==='automatic'&&!safe)||(mode==='selection'&&!safe&&!exactSelection)||!full&&(nativePlanConfirmable(p)||!p?.partial_preview_ready)||ctrl.signal.aborted||!unchanged(start)||latest.current.health?.tegola_cache?.activation_enabled!==true)return;
   setPhase('activating');
   const activate=async(operator_partial_preview:boolean)=>{
    const automatic_native=safe&&!operator_partial_preview&&mode!=='activate';
    const exact_native=exactSelection&&!automatic_native;
    const body={revision:start.revision,cache_maxzoom:cap,allow_quantized_preview:!(automatic_native||exact_native),...(automatic_native?{automatic_native:true}:{}),...(exact_native?{exact_native:true}:{}),offline_only:false,operator_partial_preview};
    const response=await fetch(start.prefix+'/tegola/activate',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),signal:ctrl.signal,cache:'no-store'});
    const data=await response.json().catch(()=>null);
    if(!response.ok){
     const latestPlan=response.status===422?parsePlan(data):null;
     if(latestPlan&&!ctrl.signal.aborted&&unchanged(start))setPlanned({key:planKey,value:latestPlan});
     // An explicitly triggered preparation can still diagnose a failed
     // readiness probe in the private preview. Automatic setup stays full.
     if(mode!=='automatic'&&mode!=='selection'&&!operator_partial_preview&&response.status===422&&data?.code==='tegola_activation_readiness')return null;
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
  }catch(e){if(!ctrl.signal.aborted&&unchanged(start))setError(String(e));}finally{if(action.current===ctrl){action.current=null;setPhase(null);}}
 }
 useEffect(()=>{
  const current=state?.available&&state.style_revision===input.revision&&(selectedCap===null||state.maxzoom===cap);
  const managed=input.auto&&state?.required===true;
  if((!managed&&!input.prepareOnSelect)||!canPrepare||current||attempted.current===planKey||action.current)return;
  attempted.current=planKey;
  void run(managed?'automatic':'selection');
 },[input.auto,input.prepareOnSelect,canPrepare,state?.required,state?.available,state?.style_revision,state?.maxzoom,selectedCap,cap,planKey]);
 return {cap,setCap,plan,phase,error,canPlan,canPrepare,requiresConfirmation,canActivate:canPrepare&&(nativePlanCompatible(plan)||requiresConfirmation||plan?.partial_preview_ready===true),check:()=>run('plan'),prepare:()=>run('prepare'),activate:()=>run('activate')};
}
export type TegolaPreparation=ReturnType<typeof useTegolaPreparation>;
