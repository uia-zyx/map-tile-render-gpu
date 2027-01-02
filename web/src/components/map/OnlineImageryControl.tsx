import {useEffect,useRef,useState} from 'react';
import {Download,Globe} from 'lucide-react';
import {getJson,postJson} from '../../api/client';
import type {Bounds} from '../../domain/types';
import type {AssetRef} from '../../domain/project/projectEditDomain';
import {GIBS_ID,validRegionalRequest,type RegionalRequest} from '../../domain/project/onlineImagery';
import {useTranslation} from '../../i18n';
type Dataset={id:string;title_ru:string;title_en:string;attribution:string;source_url:string;license_url:string;provider:string};
type Job={id:string;dataset_id:string;state:'running'|'publishing'|'complete'|'failed'|'cancelled';stage?:string;bytes?:number;total_bytes?:number;error_code?:string;result?:{regional:RegionalRequest|null;receipt:{kind:string;asset?:AssetRef};dataset:Dataset;sha256:string}};
export function OnlineImageryControl({prefix,disabled,getBounds,onAttach}:{prefix:string;disabled:boolean;getBounds:()=>Bounds|null;onAttach:(asset:AssetRef,date:string)=>Promise<void>}){
 const {t}=useTranslation();
 const [date,setDate]=useState(()=>new Date(Date.now()-2*86400000).toISOString().slice(0,10)),[job,setJob]=useState<Job|null>(null),[provider,setProvider]=useState<Dataset|null>(null);
 const [busy,setBusy]=useState(false),[status,setStatus]=useState(''),[error,setError]=useState(false);
 const mounted=useRef(false),active=useRef<AbortController|null>(null),autoAttach=useRef(false),currentAttach=useRef(onAttach);currentAttach.current=onAttach;
 const running=job?.state==='running'||job?.state==='publishing';
 const base=prefix+'/assets/online';
 const fail=(message:string)=>{setStatus(message);setError(true)};
 useEffect(()=>{mounted.current=true;const c=new AbortController();getJson<{regional_imagery?:Dataset;latest:Job|null}>(base,c.signal).then(result=>{
  if(c.signal.aborted)return;
  if(result.regional_imagery?.id===GIBS_ID)setProvider(result.regional_imagery);else fail('Онлайн-снимки не настроены на сервере.');
  if(result.latest?.dataset_id===GIBS_ID)setJob(result.latest);
 }).catch(()=>{if(!c.signal.aborted)fail('Каталог онлайн-снимков недоступен.');});
 return()=>{mounted.current=false;c.abort();active.current?.abort();autoAttach.current=false;};},[base]);
 async function attach(next:Job){
  const r=next.result;if(!r||r.dataset?.id!==GIBS_ID||!r.regional||r.receipt?.kind!=='asset'||!r.receipt.asset){fail('Сервер не подтвердил растровый файл NASA.');return;}
  setBusy(true);setError(false);setStatus('Подключаем снимок к проекту…');
  try{await currentAttach.current(r.receipt.asset,r.regional.date);if(mounted.current)setStatus('Снимок подключён как подложка.');}
  catch(e){if(mounted.current)fail(e instanceof Error?e.message:'Снимок сохранён в Store, но не подключён.');}
  finally{if(mounted.current)setBusy(false);}
 }
 useEffect(()=>{
  if(!job||!running)return;
  const c=new AbortController(),timer=setTimeout(()=>getJson<Job>(base+'/'+encodeURIComponent(job.id),c.signal).then(next=>{
   if(c.signal.aborted)return;setJob(next);
   if(next.state==='complete'&&autoAttach.current){autoAttach.current=false;void attach(next);}
   else if(next.state==='failed'){autoAttach.current=false;fail(next.error_code==='provider_unavailable'?'Поставщик не отвечает. Проверьте сеть сервера.':next.error_code==='resource_limit'?'Недостаточно места для загрузки снимка.':'Онлайн-снимок не прошёл проверку или недоступен.');}
   else if(next.state==='cancelled'){autoAttach.current=false;setStatus('Загрузка отменена.');}
  }).catch(()=>{if(!c.signal.aborted){fail('Не удалось получить статус. Повторите проверку.');setJob(j=>j?{...j}:j);}}),1000);
  return()=>{clearTimeout(timer);c.abort();};
 },[base,job,running]);
 async function start(){
  if(!provider||disabled||busy||running)return; const regional=validRegionalRequest(getBounds(),date);
  if(!regional){fail('Откройте видимую область карты и укажите действительную дату.');return;}
  // Existing validated receipt can be connected again instead of downloaded.
  if(job?.state==='complete'&&job.result?.regional?.date===regional.date&&job.result?.regional?.bbox.every((v,i)=>v===regional.bbox[i])){await attach(job);return;}
  const c=new AbortController();active.current=c;autoAttach.current=true;setBusy(true);setError(false);setStatus('');
  try{const next=await postJson<Job>(base,{dataset_id:GIBS_ID,regional},c.signal);if(mounted.current&&!c.signal.aborted){setJob(next);if(next.state==='complete'){autoAttach.current=false;await attach(next);}}}
  catch(e){autoAttach.current=false;if(mounted.current&&!c.signal.aborted)fail(e instanceof Error&&e.message.includes('429')?'Уже выполняется другая загрузка.':'Не удалось начать загрузку снимка.');}
  finally{if(active.current===c)active.current=null;if(mounted.current&&!c.signal.aborted)setBusy(false);}
 }
 async function cancel(){if(!running||!job)return;autoAttach.current=false;try{const r=await fetch(base+'/'+encodeURIComponent(job.id),{method:'DELETE'});if(!r.ok)throw Error();setJob(await r.json());}catch{fail('Отмена загрузки не подтверждена сервером.');}}
 return <div className="notice" style={{display:'grid',gap:6}}>
  <strong><Globe size={14} aria-hidden="true"/> {t('Онлайн-подложка · NASA GIBS')}</strong>
  <small>{t('Цветной спутниковый снимок Terra MODIS, исходная детализация около 250 м. На большом зуме он не покажет отдельные дома и деревья; облака и пропуски возможны. Это не HD-снимок.')}</small>
  <small>{t('Снимок охватывает текущую область. При переходе в другую область загрузите новый снимок.')}</small>
  {provider&&<small><a href={provider.source_url} target="_blank" rel="noreferrer">NASA GIBS</a> · {provider.attribution}</small>}
  <label className="field">{t('Дата снимка (UTC)')}<input type="date" min="2000-01-01" max={new Date().toISOString().slice(0,10)} value={date} disabled={busy||running} onChange={e=>setDate(e.target.value)}/></label>
  <button type="button" className="secondary" disabled={disabled||busy||running||!provider} onClick={()=>void start()}><Download size={15}/> {t('Скачать видимую область и подключить')}</button>
  {disabled&&<small>{t('Сначала сохраните проект. Загрузку снимка выполняйте в 3D PNG.')}</small>}
  {running&&<div role="status">{t(job?.state==='publishing'?'Сохраняем проверенный GeoTIFF…':job?.stage==='convert'?'Проверяем геопривязку…':'Скачиваем снимок…')}{job?.total_bytes!=null&&<progress style={{width:'100%'}} value={job.bytes??0} max={job.total_bytes}/>}<button type="button" className="secondary" onClick={()=>void cancel()}>{t('Отмена')}</button></div>}
  {job?.state==='complete'&&!busy&&<button type="button" className="secondary" disabled={disabled} onClick={()=>void attach(job)}>{t('Подключить ранее скачанный снимок')}</button>}
  {status&&<span role={error?'alert':'status'}>{t(status)}</span>}
 </div>;
}
