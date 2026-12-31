import {useEffect,useLayoutEffect,useRef,useState,type FormEvent} from 'react';
import {Search,MapPin,X,LoaderCircle} from 'lucide-react';
import {useTranslation} from '../../i18n';
import './placeSearch.css';
export type Place={name:string;lat:number;lon:number;bbox:[number,number,number,number]|null};
function validPlace(value:unknown):value is Place {
 if(!value||typeof value!=='object')return false;
 const p=value as Place;
 return typeof p.name==='string'&&p.name.length>0&&p.name.length<=600&&Number.isFinite(p.lat)&&Math.abs(p.lat)<=90&&Number.isFinite(p.lon)&&Math.abs(p.lon)<=180&&(p.bbox==null||(Array.isArray(p.bbox)&&p.bbox.length===4&&p.bbox.every(Number.isFinite)&&p.bbox[0]>=-180&&p.bbox[2]<=180&&p.bbox[1]>=-90&&p.bbox[3]<=90&&p.bbox[0]<p.bbox[2]&&p.bbox[1]<p.bbox[3]));
}
export function PlaceSearch({onChoose}:{onChoose:(p:Place)=>void}){
 const {t,language}=useTranslation();
 const [open,setOpen]=useState(false),[available,setAvailable]=useState<boolean|null>(null),[mode,setMode]=useState<'public'|'custom'|'disabled'>('disabled'),[reason,setReason]=useState(''),[query,setQuery]=useState(''),[results,setResults]=useState<Place[]|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState('');
 const trigger=useRef<HTMLButtonElement>(null),input=useRef<HTMLInputElement>(null),request=useRef<AbortController|null>(null);
 const trimmed=query.trim(),queryBytes=new TextEncoder().encode(trimmed).length,validQuery=Array.from(trimmed).length>=2&&Array.from(trimmed).length<=200&&queryBytes<=512;
 // Keep focus in the compact map search, not in OpenLayers' keyboard target.
 useLayoutEffect(()=>{if(open)input.current?.focus({preventScroll:true});},[open]);
 useEffect(()=>()=>request.current?.abort(),[]);
 function close(){request.current?.abort();request.current=null;setOpen(false);setBusy(false);setError('');setResults(null);trigger.current?.focus({preventScroll:true});}
 useEffect(()=>{if(!open)return;const controller=new AbortController();setAvailable(null);setMode('disabled');setReason('');setError('');
  fetch('/search/places/status',{cache:'no-store',signal:controller.signal}).then(r=>r.ok?r.json():null).then(v=>{if(!controller.signal.aborted){setAvailable(v?.enabled===true);setMode(v?.mode==='public'?'public':v?.mode==='custom'?'custom':'disabled');setReason(v?.reason==='public_viewer'?'public_viewer':v?.reason==='public_lock'?'public_lock':v?.reason==='unavailable'||v?.reason==='invalid_endpoint'?'unavailable':'')}}).catch(()=>{if(!controller.signal.aborted)setAvailable(false)});return()=>controller.abort();
 },[open]);
 async function submit(event:FormEvent){
  event.preventDefault();const q=trimmed;if(!available||busy||request.current||!validQuery)return;
  const controller=new AbortController();request.current=controller;setBusy(true);setError('');setResults(null);
  try{
   const r=await fetch('/search/places',{method:'POST',headers:{'Content-Type':'application/json'},cache:'no-store',body:JSON.stringify({query:q,language}),signal:controller.signal});
   if(controller.signal.aborted)return;
   if(r.status===429){setError('Подождите и повторите поиск');return}
   if(!r.ok){setError('Поиск временно недоступен');return}
   const value=await r.json();if(!controller.signal.aborted){if(!Array.isArray(value.results)||value.results.length>8)throw Error('invalid');setResults(value.results.filter(validPlace))}
  }catch{if(!controller.signal.aborted)setError('Поиск временно недоступен')}
  finally{if(request.current===controller){request.current=null;setBusy(false)}}
 }
 return <><div className="tool-stack"><button ref={trigger} data-tool-help="search" title={t("Поиск места")} aria-label={t("Поиск места")} aria-expanded={open} aria-controls={open?'studio-place-search':undefined} aria-pressed={open} onClick={()=>open?close():setOpen(true)}><Search/></button></div>
 {open&&<section id="studio-place-search" className="place-search" aria-label={t("Поиск адресов и мест")} onKeyDown={e=>{if(e.key==='Escape'){e.preventDefault();e.stopPropagation();close()}}}>
 <form onSubmit={submit}><input ref={input} value={query} onChange={e=>{request.current?.abort();request.current=null;setBusy(false);setQuery(e.target.value);setResults(null);setError('')}} onKeyDown={e=>{if(e.key==='Enter'&&!e.nativeEvent.isComposing){
 // The browser's implicit form submit is not reliable for every keyboard
 // input path (including map keyboard interactions). Request one native
 // submission explicitly, and prevent a second implicit one.
 e.preventDefault();e.stopPropagation();if(available&&validQuery&&!busy&&!request.current)e.currentTarget.form?.requestSubmit();
 }}} maxLength={200} placeholder={t("Адрес или название")} aria-label={t("Адрес или название")} autoComplete="off"/><button type="submit" className="place-search-submit" disabled={!available||busy||!validQuery} aria-label={t("Найти место")} title={t("Найти место")}>{busy?<LoaderCircle className="spinning" size={17}/>:<Search size={17}/>}</button><button type="button" className="place-search-close" aria-label={t("Закрыть поиск")} title={t("Закрыть поиск")} onClick={close}><X size={15}/></button></form>
 {available===false&&reason==='public_viewer'&&<p role="status">{t("Поиск недоступен в публичном просмотре")}</p>}
 {available===false&&reason!=='public_viewer'&&<p role="status">{t(reason==='public_lock'?"Публичный поиск занят другим сервером или недоступна папка проектов":reason==='unavailable'?"Проверьте настройку поиска на сервере":"Поиск не настроен на сервере")} · <code>MAP_NOMINATIM_ENDPOINT</code><br/>{t("Для локального публичного поиска после чтения правил")} <code>MAP_NOMINATIM_PUBLIC=1</code> · <a href="https://operations.osmfoundation.org/policies/nominatim/" target="_blank" rel="noreferrer">{t("Правила Nominatim")}</a></p>}
 {available===true&&<p className="place-search-notice">{mode==='public'?<>OSMF Nominatim · {t("Только ручной поиск, до 1 запроса/с на приложение. Не вводите личные данные.")} <a href="https://operations.osmfoundation.org/policies/nominatim/" target="_blank" rel="noreferrer">{t("Правила Nominatim")}</a> · <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">© OpenStreetMap contributors</a></>:t("Запрос передаётся настроенному сервису. Не вводите конфиденциальные данные.")}</p>}
 {queryBytes>512&&<p role="status">{t("Слишком длинный запрос поиска")}</p>}
 {error&&<p role="alert">{t(error)}</p>}
 {results&&<><ul aria-label={t("Результаты поиска")}>{results.map((p,i)=><li key={i}><button type="button" onClick={()=>{onChoose(p);close()}}><MapPin size={15}/><span>{p.name}</span></button></li>)}</ul>{results.length===0&&<p role="status">{t("Места не найдены")}</p>}<a className="place-search-attribution" href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">© OpenStreetMap contributors</a></>}
 </section>}</>;
}
