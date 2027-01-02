import {defaultBounces,bounceKeys,updateBounce,type BlenderAdvanced,type BounceSettings,type FocusSettings} from '../../domain/render/blenderAdvanced';
import {useEffect,useRef,useState} from 'react';
import {createPortal} from 'react-dom';
import type {HomeView,Layer} from '../../domain/types';
import {useTranslation} from '../../i18n';
import './blenderPreview.css';

export type BlenderCapability={available:boolean;reason?:string;local_operator_only?:boolean;max_size?:number;timeout_secs?:number;cycles_devices?:string[];default_device?:string;default_engine?:string;water_styles?:string[]};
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
async function request(path:string,options:RequestInit={}):Promise<Response>{
 const response=await fetch(path,{...options,cache:'no-store',credentials:'same-origin'});
 if(!response.ok){const detail=await response.json().catch(()=>null);throw new RequestError(response.status,typeof detail?.error==='string'?`HTTP ${response.status} · ${detail.error.slice(0,200)}`:`HTTP ${response.status}`)}return response;
}
const cancelPath=(prefix:string,id:string)=>`${prefix}/blender/jobs/${id}/cancel`;

export function BlenderControls({prefix,revision,capability,layers,getView,fallbackHeight,visible,defaultTilt}:Props){
 const {t}=useTranslation(),root=useRef<HTMLDivElement>(null),[engine,setEngine]=useState<'cycles'|'eevee'>('cycles'),[device,setDevice]=useState('cpu'),[denoise,setDenoise]=useState(false),[view,setView]=useState(defaultTilt===0?'nadir':'oblique'),[size,setSize]=useState(Math.min(512,capability.max_size??512)),[samples,setSamples]=useState(32),[job,setJob]=useState<Job|null>(null),[error,setError]=useState(''),[preview,setPreview]=useState<string|null>(null),[open,setOpen]=useState(false);
 const startRequest=useRef<AbortController|null>(null),latest=useRef({prefix,job});latest.current={prefix,job};
 const active=!!job&&busyStates.has(job.state);
 const url=job?`${prefix}/blender/jobs/${job.id}`:null;
 const options=Array.from(new Set([64,128,256,512,1024,2048,4096,8192,capability.max_size??512].filter(v=>v<=(capability.max_size??512)))).sort((a,b)=>a-b);
 useEffect(()=>()=>{const v=latest.current;if(v.job&&busyStates.has(v.job.state))void request(cancelPath(v.prefix,v.job.id),{method:'POST',keepalive:true}).catch(()=>{});startRequest.current?.abort()},[]);
 useEffect(()=>{if(!url||!active)return;const ctrl=new AbortController();let timer:number|undefined;
  async function poll(){try{const next=await (await request(url!,{signal:ctrl.signal})).json() as Job;if(!ctrl.signal.aborted&&latest.current.job?.id===next.id)setJob(next)}catch(e){if(!ctrl.signal.aborted&&!(e instanceof RequestError&&e.status===404&&startRequest.current)){setError(e instanceof Error?e.message:String(e));if(e instanceof RequestError&&e.status===404)setJob(previous=>previous?{...previous,state:'failed'}:previous)}}finally{if(!ctrl.signal.aborted)timer=window.setTimeout(poll,1200)}}
  void poll();return()=>{ctrl.abort();if(timer!==undefined)window.clearTimeout(timer)}},[url,active]);
 useEffect(()=>{if(!url||job?.state!=='rendered')return;const ctrl=new AbortController();let objectUrl:string|undefined;
  void (async()=>{try{const response=await request(url+'/image',{signal:ctrl.signal});const blob=await response.blob();if(!ctrl.signal.aborted){if(blob.type!=='image/png')throw Error('Invalid Blender image');objectUrl=URL.createObjectURL(blob);setPreview(objectUrl);setOpen(true)}}catch(e){if(!ctrl.signal.aborted)setError(e instanceof Error?e.message:String(e))}})();
  return()=>{ctrl.abort();if(objectUrl)URL.revokeObjectURL(objectUrl);setPreview(null);setOpen(false)}},[url,job?.state]);
 async function start(){if(active||startRequest.current||!capability.available)return;setError('');const tile=centerXyz(getView());if(!tile){setError(t('Blender: выберите масштаб z11–22'));return}
  const selected=layers.filter(l=>l.visible&&l.opacity>0).map(l=>l.id);if(!selected.length){setError(t('Выберите видимые слои'));return}
  const id=identifier(),ctrl=new AbortController();startRequest.current=ctrl;setPreview(null);setOpen(false);setJob({id,state:'preparing'});
  try{const response=await request(`${prefix}/blender/jobs`,{method:'POST',signal:ctrl.signal,headers:{'Content-Type':'application/json'},body:JSON.stringify({id,...tile,layers:selected,revision:revision??null,engine,device:engine==='eevee'?'cpu':device,denoise:engine==='cycles'&&denoise,view,size,samples,fallback_height:fallbackHeight})});const next=await response.json() as Job;if(!ctrl.signal.aborted)setJob(next)}catch(e){if(!ctrl.signal.aborted){setError(e instanceof Error?e.message:String(e));setJob({id,state:'failed'})}}finally{if(startRequest.current===ctrl)startRequest.current=null}
 }
 async function cancel(){if(!job||!active)return;setError('');try{const next=await (await request(cancelPath(prefix,job.id),{method:'POST'})).json() as Job;setJob(next)}catch(e){if(e instanceof RequestError&&e.status===404&&startRequest.current){startRequest.current.abort();startRequest.current=null;setJob({...job,state:'cancelled'})}else setError(e instanceof Error?e.message:String(e))}}
 const render=job?.metadata?.render,portal=root.current?.closest('.map-viewport');
 return <div ref={root} hidden={!visible} className="blender-controls-content">
  <small>{t('Экспериментальный рендер Blender одного тайла в центре карты. Сохранённая геометрия и рельеф; без подложки и эффектов съёмки/погоды PNG.')}</small>
  <small>{t('Локальный режим оператора. Публичный доступ и прокси отключены.')}</small>
  <label className="field">{t('Движок Blender')}<select value={engine} disabled={active} aria-label={t('Движок Blender')} onChange={e=>setEngine(e.target.value as 'cycles'|'eevee')}><option value="cycles">Cycles</option><option value="eevee">Eevee</option></select></label>
  {engine==='cycles'&&<><label className="field">{t('Устройство Cycles')}<select value={device} disabled={active} onChange={e=>setDevice(e.target.value)} aria-label={t('Устройство Cycles')}>{(capability.cycles_devices??['cpu']).map(v=><option key={v} value={v}>{v==='oneapi'?'oneAPI':v==='optix'?'OptiX':v.toUpperCase()}</option>)}</select></label><label className="checkbox-row"><input type="checkbox" checked={denoise} disabled={active} onChange={e=>setDenoise(e.target.checked)}/>{t('Шумоподавление Cycles')}</label></>}
  <small>{t('Устройство проверяется во время запуска. Аппаратный GPU заранее не подтверждён.')}</small>
  <div className="blender-options"><label className="field">{t('Размер снимка, пикс.') }<select value={size} disabled={active} onChange={e=>setSize(Number(e.target.value))}>{options.map(v=><option key={v}>{v}</option>)}</select></label><label className="field">{t('Сэмплы Blender')}<select value={samples} disabled={active} onChange={e=>setSamples(Number(e.target.value))}>{[8,16,32,64,128,256,512,1024,2048,4096].map(v=><option key={v}>{v}</option>)}</select></label></div>
  <label className="field">{t('Камера Blender')}<select value={view} disabled={active} onChange={e=>setView(e.target.value)}><option value="nadir">{t('Сверху')}</option><option value="oblique">{t('Под углом')}</option></select></label>
  <button type="button" className="primary wide" disabled={active} onClick={()=>void start()}>{t('Рендерить центр карты')}</button>
  {active&&<button type="button" className="secondary wide" disabled={job?.state==='cancelling'} onClick={()=>void cancel()}>{t('Отменить рендер Blender')}</button>}
  {job&&<small role="status">{t(statuses[job.state]??job.state)}{job.error?' · '+t(reasons[job.error]??job.error):''}</small>}{error&&<small role="alert" className="blender-error">{error}</small>}
  {preview&&<button type="button" className="secondary wide" onClick={()=>setOpen(true)}>{t('Показать результат Blender')}</button>}
  {preview&&open&&portal&&createPortal(<div className="blender-preview-overlay"><section className="blender-preview-card" aria-label={t('Предпросмотр Blender')}><header><strong>{render?.engine==='eevee'?'Eevee':'Cycles'} · {t('Предпросмотр Blender')}</strong><button type="button" className="secondary" onClick={()=>setOpen(false)} aria-label={t('Закрыть')}>×</button></header><img src={preview} alt={t('Синтетический рендер тайла Blender')}/><small>{job?.xyz?.join('/')??''} · {render?.size??size} × {render?.size??size} px · {render?.source_faces??0} {t('граней')} · {render?.render_seconds?.toFixed(2)??'—'} {t('с')}</small><small>{render?.device?.selection??''} · {job?.metadata?.terrain_surface??'—'} · GLB {job?.metadata?.source_sha256?.slice(0,12)??'—'}</small><small>{t('Не геопривязанный тайловый слой и не спутниковый снимок.')}</small><a className="secondary" href={preview} download={`rustmap-blender-${job?.xyz?.join('-')??'preview'}.png`}>{t('Скачать PNG')}</a></section></div>,portal)}
 </div>
}

export function BlenderAdvancedControls({engine,advanced,samples,denoise,device,tilt,cloudAvailable,onChange}:{
 engine:'cycles'|'eevee';advanced?:BlenderAdvanced;samples:number;denoise:boolean;device?:string;tilt:number;cloudAvailable:boolean;onChange:(value:BlenderAdvanced|undefined)=>void;
}){
 const {t}=useTranslation(),cfg=advanced??{},b=cfg.bounces,a=cfg.adaptive,f=cfg.focus;
 const patch=(value:Partial<BlenderAdvanced>)=>onChange({...cfg,...value});
 const titles:Record<keyof BounceSettings,string>={max:'Максимум отскоков',diffuse:'Рассеянные',glossy:'Глянцевые отражения',transmission:'Преломления',transparent:'Прозрачные',volume:'Объёмные'};
 return <details className="blender-advanced-controls" style={{border:'1px solid var(--line)',borderRadius:8,padding:8}}>
  <summary style={{cursor:'pointer',fontWeight:600}}>{t('Расширенные настройки Blender')}</summary>
  <div style={{display:'grid',gap:7,paddingTop:8}}>
  <button type="button" className="secondary" onClick={()=>onChange(undefined)}>{t('Сбросить расширенные настройки')}</button>
  {engine==='cycles'?<>
   <label className="checkbox-row"><input type="checkbox" checked={!!b} onChange={e=>patch({bounces:e.target.checked?{...defaultBounces}:undefined})}/>{t('Настроить отскоки лучей вручную')}</label>
   {b&&<>{(['max',...bounceKeys] as const).map(key=><label key={key} className="field">{t(titles[key])} · {b[key]}<input aria-label={t(titles[key])} type="range" min="0" max={key==='max'?64:b.max} value={b[key]} onChange={e=>patch({bounces:updateBounce(b,key,Number(e.target.value))})}/></label>)}
   <small>{t('Отскоки определяют, сколько отражений, преломлений и рассеяний рассчитывает Cycles. Меньший лимит ускоряет рендер, но может потерять свет в глубоких объёмах и прозрачных участках.')}</small></>}
   <label className="field">{t('Адаптивные выборки')}<select aria-label={t('Адаптивные выборки')} value={a===undefined?'default':a.enabled?'on':'off'} onChange={e=>patch({adaptive:e.target.value==='default'?undefined:e.target.value==='on'?{enabled:true,threshold_milli:10,min_samples:0}:{enabled:false}})}><option value="default">{t('По умолчанию Blender')}</option><option value="on">{t('Включено')}</option><option value="off">{t('Выключено')}</option></select></label>
   {a?.enabled&&<>
    <label className="field">{t('Порог шума')}<input aria-label={t('Порог шума')} type="number" min="0" max="1" step=".001" value={(a.threshold_milli??10)/1000} onChange={e=>patch({adaptive:{...a,threshold_milli:Math.max(0,Math.min(1000,Math.round(Number(e.target.value)*1000)))}})}/></label>
    <label className="field">{t('Минимум выборок (0 — авто)')}<input aria-label={t('Минимум выборок (0 — авто)')} type="number" min="0" max={samples} value={Math.min(a.min_samples??0,samples)} onChange={e=>patch({adaptive:{...a,min_samples:Math.max(0,Math.min(samples,Math.round(Number(e.target.value))))}})}/></label>
    <small>{t('Адаптивный режим прекращает выборки в уже чистых пикселях. Чем меньше порог, тем больше время; 0 выбирает порог автоматически.')}</small>
   </>}
   <label className="field">{t('Оптическая глубина резкости Cycles')}<select aria-label={t('Оптическая глубина резкости Cycles')} disabled={tilt!==0} value={f?.mode??'off'} onChange={e=>{const mode=e.target.value as FocusSettings['mode']|'off';patch({focus:mode==='off'?undefined:{mode,aperture_cm:f?.aperture_cm??10000,...(mode==='height'?{height_m:f?.height_m??1200}:{})}});}}><option value="off">{t('Выключено')}</option><option value="ground">{t('Фокус на опорной поверхности')}</option><option value="cloud" disabled={!cloudAvailable}>{t('Фокус на объёмном облаке')}</option><option value="height">{t('Фокус на заданной высоте')}</option></select></label>
   {tilt!==0&&<small>{t('Глубина резкости доступна только при взгляде строго сверху (0°), чтобы сохранять геопривязку.')}</small>}
   {f?.mode==='cloud'&&!cloudAvailable&&<small>{t('Включите объёмные облака, чтобы активировать фокус на облаке.')}</small>}
   {f&&tilt===0&&<>{f.mode==='height'&&<label className="field">{t('Высота от опорной поверхности, м')}<input type="number" aria-label={t('Высота от опорной поверхности, м')} min="-1000" max="20000" step="1" value={f.height_m??1200} onChange={e=>patch({focus:{...f,height_m:Math.min(20000,Math.max(-1000,Math.round(Number(e.target.value))))}})}/></label>}
    <label className="field">{t('Виртуальный диаметр диафрагмы, м')}<input type="number" aria-label={t('Виртуальный диаметр диафрагмы, м')} min=".01" max="2000" step=".01" value={f.aperture_cm/100} onChange={e=>patch({focus:{...f,aperture_cm:Math.max(1,Math.min(200000,Math.round(Number(e.target.value)*100)))}})}/></label>
    <small>{t('Настоящая глубина резкости Cycles: выбранная высота резкая, прочие размываются в зависимости от расстояния. Большая виртуальная диафрагма усиливает эффект; на километровых сценах это художественная имитация, не реальные параметры космической камеры.')}</small>
   </>}
   {denoise&&<><label className="field">{t('Алгоритм шумоподавления')}<select aria-label={t('Алгоритм шумоподавления')} value={cfg.denoiser==='optix'&&device!=='optix'?'':cfg.denoiser??''} onChange={e=>patch({denoiser:(e.target.value||undefined) as BlenderAdvanced['denoiser']})}><option value="">{t('По умолчанию Blender')}</option><option value="oidn_cpu">Open Image Denoise (CPU)</option><option value="optix" disabled={device!=='optix'}>NVIDIA OptiX</option></select></label><small>{t('Open Image Denoise использует CPU. OptiX требует выбранного устройства OptiX. Наличие алгоритма проверяется при запуске Blender; при несовместимости будет ошибка, а не незаметная замена.')}</small></>}
  </>:<>
   <label className="field">{t('Трассировка лучей Eevee Next')}<select aria-label={t('Трассировка лучей Eevee Next')} value={cfg.eevee_raytracing===undefined?'default':cfg.eevee_raytracing?'on':'off'} onChange={e=>patch({eevee_raytracing:e.target.value==='default'?undefined:e.target.value==='on'})}><option value="default">{t('По умолчанию Blender')}</option><option value="on">{t('Включено')}</option><option value="off">{t('Выключено')}</option></select></label>
   <small>{t('Экранная трассировка Eevee Next требует Blender 4.2 или новее. Это приближённые отражения и рассеянный свет, а не трассировка путей Cycles; несовместимая сборка вернёт ошибку.')}</small>
  </>}
  </div>
 </details>;
}
