import {useEffect,useRef,useState} from 'react';
import {Download,Globe,RefreshCw} from 'lucide-react';
import {getJson,postJson} from '../../api/client';
import type {Bounds} from '../../domain/types';
import type {AssetRef} from '../../domain/project/projectEditDomain';
import {isGibsId,GIBS_PROVIDERS,newestSource,dateAvailable,validRegionalRequest,type RegionalRequest,type GibsId,type ImageryDates} from '../../domain/project/onlineImagery';
import {useTranslation} from '../../i18n';
type Job={id:string;dataset_id:string;state:'running'|'publishing'|'complete'|'failed'|'cancelled';stage?:string;bytes?:number;total_bytes?:number;error_code?:string;result?:{regional:RegionalRequest|null;receipt:{kind:string;asset?:AssetRef};dataset:{id:string};sha256:string}};
const errorMessages:Record<string,string>={provider_unavailable:'Поставщик не отвечает. Проверьте сеть сервера.',resource_limit:'Недостаточно места для загрузки снимка.',imagery_date_unavailable:'Эта дата не опубликована для выбранного спутника. Обновите список дат.',imagery_empty:'На этой дате для видимой области нет данных. Выберите другой спутник или дату.',imagery_georeference:'Поставщик вернул снимок с неверной геопривязкой.',imagery_catalog_unavailable:'Каталог дат NASA недоступен. Повторите проверку.',imagery_format:'Поставщик не вернул GeoTIFF. Попробуйте другую дату.'};
export function OnlineImageryControl({prefix,disabled,getBounds,onAttach}:{prefix:string;disabled:boolean;getBounds:()=>Bounds|null;onAttach:(asset:AssetRef,date:string)=>Promise<void>}){
 const {t}=useTranslation();
 const [date,setDate]=useState(''),[job,setJob]=useState<Job|null>(null),[sources,setSources]=useState<ImageryDates[]>([]),[sourceId,setSourceId]=useState<GibsId|'auto'>('auto');
 const [busy,setBusy]=useState(false),[status,setStatus]=useState(''),[error,setError]=useState(false),[catalogBusy,setCatalogBusy]=useState(true),[reload,setReload]=useState(0);
 const mounted=useRef(false),active=useRef<AbortController|null>(null),autoAttach=useRef(false),currentAttach=useRef(onAttach);currentAttach.current=onAttach;
 const running=job?.state==='running'||job?.state==='publishing';
 const base=prefix+'/assets/online';
 const provider=sourceId==='auto'?newestSource(sources):sources.find(s=>s.dataset.id===sourceId);
 const selectedDate=sourceId==='auto'?provider?.latest??'':date;
 const fail=(message:string)=>{setStatus(message);setError(true)};
 useEffect(()=>{mounted.current=true;const c=new AbortController();getJson<{latest:Job|null}>(base,c.signal).then(result=>{
  if(!c.signal.aborted&&isGibsId(result.latest?.dataset_id))setJob(result.latest);
 }).catch(()=>{if(!c.signal.aborted)fail('Каталог онлайн-снимков недоступен.');});
 return()=>{mounted.current=false;c.abort();active.current?.abort();autoAttach.current=false;};},[base]);
 useEffect(()=>{const c=new AbortController();setCatalogBusy(true);setError(false);setStatus('');
  getJson<{sources:ImageryDates[]}>(base+'/imagery-dates',c.signal).then(result=>{
   if(c.signal.aborted)return;
   const valid=result.sources?.filter(s=>isGibsId(s.dataset.id)&&dateAvailable(s,s.latest))??[];
   if(!valid.length){setSources([]);fail('Каталог дат NASA недоступен. Повторите проверку.');return;}
   setSources(valid);setSourceId('auto');setDate(newestSource(valid)?.latest??'');
  }).catch(()=>{if(!c.signal.aborted){setSources([]);fail('Каталог дат NASA недоступен. Повторите проверку.');}}).finally(()=>{if(!c.signal.aborted)setCatalogBusy(false);});
  return()=>c.abort();
 },[base,reload]);
 async function attach(next:Job){
  const r=next.result;if(!r||!isGibsId(r.dataset?.id)||r.dataset.id!==next.dataset_id||!r.regional||r.receipt?.kind!=='asset'||!r.receipt.asset){fail('Сервер не подтвердил растровый файл NASA.');return;}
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
   else if(next.state==='failed'){autoAttach.current=false;fail(errorMessages[next.error_code??'']??'Онлайн-снимок не прошёл проверку или недоступен.');}
   else if(next.state==='cancelled'){autoAttach.current=false;setStatus('Загрузка отменена.');}
  }).catch(()=>{if(!c.signal.aborted){fail('Не удалось получить статус. Повторите проверку.');setJob(j=>j?{...j}:j);}}),1000);
  return()=>{clearTimeout(timer);c.abort();};
 },[base,job,running]);
 async function start(){
  if(!provider||disabled||busy||running||!dateAvailable(provider,selectedDate))return;const regional=validRegionalRequest(getBounds(),selectedDate);
  if(!regional){fail('Откройте видимую область карты и укажите действительную дату.');return;}
  if(job?.state==='complete'&&job.dataset_id===provider.dataset.id&&job.result?.regional?.date===regional.date&&job.result?.regional?.bbox.every((v,i)=>v===regional.bbox[i])){await attach(job);return;}
  const c=new AbortController();active.current=c;autoAttach.current=true;setBusy(true);setError(false);setStatus('');
  try{const next=await postJson<Job>(base,{dataset_id:provider.dataset.id,regional},c.signal);if(mounted.current&&!c.signal.aborted){setJob(next);if(next.state==='complete'){autoAttach.current=false;await attach(next);}}}
  catch(e){autoAttach.current=false;if(mounted.current&&!c.signal.aborted)fail(e instanceof Error&&e.message.includes('429')?'Уже выполняется другая загрузка.':'Не удалось начать загрузку снимка.');}
  finally{if(active.current===c)active.current=null;if(mounted.current&&!c.signal.aborted)setBusy(false);}
 }
 async function cancel(){if(!running||!job)return;autoAttach.current=false;try{const r=await fetch(base+'/'+encodeURIComponent(job.id),{method:'DELETE'});if(!r.ok)throw Error();setJob(await r.json());}catch{fail('Отмена загрузки не подтверждена сервером.');}}
 const locked=busy||running||catalogBusy;
 const dateList=provider?.dates??[];
 return <div className="notice" style={{display:'grid',gap:6}}>
  <strong><Globe size={14} aria-hidden="true"/> {t('Онлайн-подложка · NASA GIBS')}</strong>
  <small>{t('Цветные ежедневные снимки NASA. Исходная детализация 250–375 м, отдельные дома не видны. Облачность и пропуски возможны.')}</small>
  <small>{t('Снимок охватывает текущую область. При переходе в другую область загрузите новый снимок.')}</small>
  <label className="field">{t('Спутник')}<select value={sourceId} disabled={locked||!sources.length} onChange={e=>{const id=e.target.value as GibsId|'auto';setSourceId(id);setDate((id==='auto'?newestSource(sources):sources.find(s=>s.dataset.id===id))?.latest??'');setError(false);setStatus('');}}>
   <option value="auto">{t('Самый свежий снимок (авто)')}</option>{sources.map(s=><option key={s.dataset.id} value={s.dataset.id}>{GIBS_PROVIDERS[s.dataset.id]} · {s.latest} · {s.nominal_m} {t('м')}</option>)}
  </select></label>
  {provider&&<small><a href={provider.dataset.source_url} target="_blank" rel="noreferrer">NASA GIBS</a> · {GIBS_PROVIDERS[provider.dataset.id]} · {provider.nominal_m} {t('м')} · {provider.latest}<br/>{provider.dataset.attribution}</small>}
  {sourceId==='auto'?<small>{t('Дата автоматически берётся из актуального каталога NASA (UTC). Для другой даты выберите спутник.')}</small>:<>
  <label className="field">{t('Доступные даты (UTC)')}<select value={dateList.includes(date)?date:'custom'} disabled={locked} onChange={e=>{if(e.target.value!=='custom')setDate(e.target.value);else if(dateList.includes(date))setDate('');}}>{dateList.map(d=><option key={d} value={d}>{d}</option>)}<option value="custom">{t('Другая дата…')}</option></select></label>
  {!dateList.includes(date)&&<label className="field">{t('Дата снимка (UTC)')}<input type="date" min={provider?.ranges.at(-1)?.start??'2000-01-01'} max={provider?.latest} value={date} disabled={locked} onChange={e=>setDate(e.target.value)}/></label>}
  {date&&!dateAvailable(provider,date)&&<small role="alert">{t('Эта дата не опубликована для выбранного спутника. Обновите список дат.')}</small>}
  </>}
  <button type="button" className="secondary" disabled={locked} onClick={()=>setReload(v=>v+1)}><RefreshCw size={14}/> {t(catalogBusy?'Проверяем даты NASA…':'Обновить список дат')}</button>
  <button type="button" className="secondary" disabled={disabled||locked||!dateAvailable(provider,selectedDate)} onClick={()=>void start()}><Download size={15}/> {t('Скачать видимую область и подключить')}</button>
  {disabled&&<small>{t('Сначала сохраните проект. Загрузку снимка выполняйте в 3D PNG.')}</small>}
  {running&&<div role="status">{t(job?.state==='publishing'?'Сохраняем проверенный GeoTIFF…':job?.stage==='convert'?'Проверяем геопривязку…':'Скачиваем снимок…')}{job?.total_bytes!=null&&<progress style={{width:'100%'}} value={job.bytes??0} max={job.total_bytes}/>}<button type="button" className="secondary" onClick={()=>void cancel()}>{t('Отмена')}</button></div>}
  {job?.state==='complete'&&!busy&&<button type="button" className="secondary" disabled={disabled} onClick={()=>void attach(job)}>{t('Подключить ранее скачанный снимок')}</button>}
  {status&&<span role={error?'alert':'status'}>{t(status)}</span>}
 </div>;
}
