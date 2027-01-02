import {useEffect,useRef,useState} from 'react';
import {createPortal} from 'react-dom';
import type {HomeView,Layer} from '../../domain/types';
import {useTranslation} from '../../i18n';
import './blenderPreview.css';

export type BlenderCapability={available:boolean;reason?:string;max_size?:number;timeout_secs?:number;cycles_devices?:string[]};
type Job={id:string;state:string;error?:string|null;xyz?:number[];metadata?:{source_sha256?:string;terrain_surface?:string;terrain_grounding?:string;render?:{engine?:string;blender?:string;device?:{selection?:string};render_seconds?:number;source_faces?:number;unique_mesh_faces?:number;unique_meshes?:number;size?:number;denoise?:boolean}}};
type Props={prefix:string;revision?:string;capability:BlenderCapability;layers:Layer[];getView:()=>HomeView;fallbackHeight:number;visible:boolean;defaultTilt:number};
const busyStates=new Set(['preparing','rendering','cancelling']);
const statuses:Record<string,string>={preparing:'Подготовка исходной геометрии…',rendering:'Blender выполняет рендер…',cancelling:'Отмена запрошена…',rendered:'Предпросмотр готов',failed:'Blender не завершил рендер',cancelled:'Рендер отменён'};
const reasons:Record<string,string>={device_unavailable:'Выбранное устройство Blender недоступно',denoiser_unavailable:'Сборка Blender не поддерживает шумоподавление',render_timeout:'Истекло время рендера Blender',blender_launch_failed:'Не удалось запустить установленный Blender',native_glb_preparation_failed:'Не удалось подготовить исходный GLB',blender_worker_failed:'Ошибка Blender при рендере'};

export function centerXyz(view:HomeView):{z:number;x:number;y:number}|null{
 const z=Math.floor(view.zoom);if(![view.lon,view.lat,view.zoom].every(Number.isFinite)||z<11||z>22||Math.abs(view.lat)>85.051129)return null;
 const n=2**z,lon=((view.lon+180)%360+360)%360,lat=view.lat*Math.PI/180;
 return {z,x:Math.min(n-1,Math.floor(lon/360*n)),y:Math.max(0,Math.min(n-1,Math.floor((1-Math.asinh(Math.tan(lat))/Math.PI)/2*n)))};
}
function identifier(){return Array.from(crypto.getRandomValues(new Uint8Array(16)),b=>b.toString(16).padStart(2,'0')).join('')}
class RequestError extends Error{constructor(public status:number,message:string){super(message)}}
async function request(path:string,token:string,options:RequestInit={}):Promise<Response>{
 const response=await fetch(path,{...options,cache:'no-store',credentials:'same-origin',headers:{...options.headers,Authorization:`Bearer ${token}`}});
 if(!response.ok){const detail=await response.json().catch(()=>null);throw new RequestError(response.status,typeof detail?.error==='string'?`HTTP ${response.status} · ${detail.error.slice(0,200)}`:`HTTP ${response.status}`)}return response;
}
const cancelPath=(prefix:string,id:string)=>`${prefix}/blender/jobs/${id}/cancel`;

export function BlenderControls({prefix,revision,capability,layers,getView,fallbackHeight,visible,defaultTilt}:Props){
 const {t}=useTranslation(),root=useRef<HTMLDivElement>(null),[token,setToken]=useState(''),[engine,setEngine]=useState<'cycles'|'eevee'>('cycles'),[device,setDevice]=useState('cpu'),[denoise,setDenoise]=useState(true),[view,setView]=useState(defaultTilt===0?'nadir':'oblique'),[size,setSize]=useState(Math.min(512,capability.max_size??512)),[samples,setSamples]=useState(32),[job,setJob]=useState<Job|null>(null),[error,setError]=useState(''),[preview,setPreview]=useState<string|null>(null),[open,setOpen]=useState(false);
 const startRequest=useRef<AbortController|null>(null),latest=useRef({prefix,token,job});latest.current={prefix,token,job};
 const active=!!job&&busyStates.has(job.state);
 const url=job?`${prefix}/blender/jobs/${job.id}`:null;
 const options=Array.from(new Set([64,128,256,512,1024,2048,4096,8192,capability.max_size??512].filter(v=>v<=(capability.max_size??512)))).sort((a,b)=>a-b);
 useEffect(()=>()=>{const v=latest.current;if(v.job&&busyStates.has(v.job.state)&&v.token)void request(cancelPath(v.prefix,v.job.id),v.token,{method:'POST',keepalive:true}).catch(()=>{});startRequest.current?.abort()},[]);
 useEffect(()=>{if(!url||!active||!token)return;const ctrl=new AbortController();let timer:number|undefined;
  async function poll(){try{const next=await (await request(url!,token,{signal:ctrl.signal})).json() as Job;if(!ctrl.signal.aborted&&latest.current.job?.id===next.id)setJob(next)}catch(e){if(!ctrl.signal.aborted&&!(e instanceof RequestError&&e.status===404&&startRequest.current)){setError(e instanceof Error?e.message:String(e));if(e instanceof RequestError&&e.status===404)setJob(previous=>previous?{...previous,state:'failed'}:previous)}}finally{if(!ctrl.signal.aborted)timer=window.setTimeout(poll,1200)}}
  void poll();return()=>{ctrl.abort();if(timer!==undefined)window.clearTimeout(timer)}},[url,active,token]);
 useEffect(()=>{if(!url||job?.state!=='rendered'||!token)return;const ctrl=new AbortController();let objectUrl:string|undefined;
  void (async()=>{try{const response=await request(url+'/image',token,{signal:ctrl.signal});const blob=await response.blob();if(!ctrl.signal.aborted){if(blob.type!=='image/png')throw Error('Invalid Blender image');objectUrl=URL.createObjectURL(blob);setPreview(objectUrl);setOpen(true)}}catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error?e.message:String(e))}})();
  return()=>{ctrl.abort();if(objectUrl)URL.revokeObjectURL(objectUrl);setPreview(null);setOpen(false)}},[url,job?.state,token]);
 async function start(){if(active||startRequest.current||!capability.available)return;setError('');const tile=centerXyz(getView());if(!tile){setError(t('Blender: выберите масштаб z11–22'));return}
  const selected=layers.filter(l=>l.visible&&l.opacity>0).map(l=>l.id);if(!selected.length){setError(t('Выберите видимые слои'));return}
  const id=identifier(),ctrl=new AbortController();startRequest.current=ctrl;setPreview(null);setOpen(false);setJob({id,state:'preparing'});
  try{const response=await request(`${prefix}/blender/jobs`,token,{method:'POST',signal:ctrl.signal,headers:{'Content-Type':'application/json'},body:JSON.stringify({id,...tile,layers:selected,revision:revision??null,engine,device:engine==='eevee'?'cpu':device,denoise:engine==='cycles'&&denoise,view,size,samples,fallback_height:fallbackHeight})});const next=await response.json() as Job;if(!ctrl.signal.aborted)setJob(next)}catch(e){if(!ctrl.signal.aborted){setError(e instanceof Error?e.message:String(e));setJob({id,state:'failed'})}}finally{if(startRequest.current===ctrl)startRequest.current=null}
 }
 async function cancel(){if(!job||!active||!token)return;setError('');try{const next=await (await request(cancelPath(prefix,job.id),token,{method:'POST'})).json() as Job;setJob(next)}catch(e){if(e instanceof RequestError&&e.status===404&&startRequest.current){startRequest.current.abort();startRequest.current=null;setJob({...job,state:'cancelled'})}else setError(e instanceof Error?e.message:String(e))}}
 const render=job?.metadata?.render,portal=root.current?.closest('.map-viewport');
 return <div ref={root} hidden={!visible} className="blender-controls-content">
  <small>{t('Экспериментальный рендер Blender одного тайла в центре карты. Сохранённая геометрия и рельеф; без подложки и эффектов съёмки/погоды PNG.')}</small>
  <label className="field">{t('Токен оператора Blender')}<input type="password" autoComplete="off" value={token} disabled={active} onChange={e=>setToken(e.target.value)} aria-label={t('Токен оператора Blender')}/></label>
  <label className="field">{t('Движок Blender')}<select value={engine} disabled={active} aria-label={t('Движок Blender')} onChange={e=>setEngine(e.target.value as 'cycles'|'eevee')}><option value="cycles">Cycles</option><option value="eevee">Eevee</option></select></label>
  {engine==='cycles'&&<><label className="field">{t('Устройство Cycles')}<select value={device} disabled={active} onChange={e=>setDevice(e.target.value)} aria-label={t('Устройство Cycles')}>{(capability.cycles_devices??['cpu']).map(v=><option key={v} value={v}>{v==='oneapi'?'oneAPI':v==='optix'?'OptiX':v.toUpperCase()}</option>)}</select></label><label className="checkbox-row"><input type="checkbox" checked={denoise} disabled={active} onChange={e=>setDenoise(e.target.checked)}/>{t('Шумоподавление Cycles')}</label></>}
  <small>{t('Устройство проверяется во время запуска. Аппаратный GPU заранее не подтверждён.')}</small>
  <div className="blender-options"><label className="field">{t('Размер снимка, пикс.') }<select value={size} disabled={active} onChange={e=>setSize(Number(e.target.value))}>{options.map(v=><option key={v}>{v}</option>)}</select></label><label className="field">{t('Сэмплы Blender')}<select value={samples} disabled={active} onChange={e=>setSamples(Number(e.target.value))}>{[8,16,32,64,128,256,512,1024,2048,4096].map(v=><option key={v}>{v}</option>)}</select></label></div>
  <label className="field">{t('Камера Blender')}<select value={view} disabled={active} onChange={e=>setView(e.target.value)}><option value="nadir">{t('Сверху')}</option><option value="oblique">{t('Под углом')}</option></select></label>
  <button type="button" className="primary wide" disabled={active||token.length<32} onClick={()=>void start()}>{t('Рендерить центр карты')}</button>
  {active&&<button type="button" className="secondary wide" disabled={job?.state==='cancelling'} onClick={()=>void cancel()}>{t('Отменить рендер Blender')}</button>}
  {job&&<small role="status">{t(statuses[job.state]??job.state)}{job.error?' · '+t(reasons[job.error]??job.error):''}</small>}{error&&<small role="alert" className="blender-error">{error}</small>}
  {preview&&<button type="button" className="secondary wide" onClick={()=>setOpen(true)}>{t('Показать результат Blender')}</button>}
  {preview&&open&&portal&&createPortal(<div className="blender-preview-overlay"><section className="blender-preview-card" aria-label={t('Предпросмотр Blender')}><header><strong>{render?.engine==='eevee'?'Eevee':'Cycles'} · {t('Предпросмотр Blender')}</strong><button type="button" className="secondary" onClick={()=>setOpen(false)} aria-label={t('Закрыть')}>×</button></header><img src={preview} alt={t('Синтетический рендер тайла Blender')}/><small>{job?.xyz?.join('/')??''} · {render?.size??size} × {render?.size??size} px · {render?.source_faces??0} {t('граней')} · {render?.render_seconds?.toFixed(2)??'—'} {t('с')}</small><small>{render?.device?.selection??''} · {job?.metadata?.terrain_surface??'—'} · GLB {job?.metadata?.source_sha256?.slice(0,12)??'—'}</small><small>{t('Не геопривязанный тайловый слой и не спутниковый снимок.')}</small><a className="secondary" href={preview} download={`rustmap-blender-${job?.xyz?.join('-')??'preview'}.png`}>{t('Скачать PNG')}</a></section></div>,portal)}
 </div>
}
