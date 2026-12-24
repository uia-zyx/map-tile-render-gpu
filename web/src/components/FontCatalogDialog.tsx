import {useEffect,useRef,useState} from 'react';
import {Type,X,Search,Check} from 'lucide-react';
import type {FontFace} from '../types';
import {fontKey} from '../domain';
import {categoryLabels,filterFontCatalog,fontDisplayName,fontPreviewUrl,normalizeFontCatalog} from '../fontCatalogDomain';
import type {FontCatalogEntry,FontCategory} from '../fontCatalogDomain';
export {fontDisplayName};
const PAGE_SIZE=6;
function FontCard({entry,selected,onSelect}:{entry:FontCatalogEntry;selected:boolean;onSelect:()=>void}){
 const [status,setStatus]=useState<'loading'|'ready'|'error'>('loading');
 return <button type="button" className="font-card" disabled={status!=='ready'} aria-pressed={selected} onClick={onSelect}>
  <span className="font-card-title"><strong>{fontDisplayName(entry.face)}</strong>{selected&&<Check size={18}/>}</span>
  <span className="font-card-preview"><img src={fontPreviewUrl(entry.face)} alt="Москва · Monaco 123" onLoad={()=>setStatus('ready')} onError={()=>setStatus('error')}/>{status==='error'&&<small>Предпросмотр недоступен</small>}</span>
  <span className="font-card-meta">{categoryLabels[entry.category]} · Латиница / Кириллица</span>
  <small>{entry.license} · {entry.package}</small>
 </button>;
}
export function FontCatalogDialog({faces,selected,close,onSelect}:{faces:FontFace[];selected:string;close:()=>void;onSelect:(f:FontFace)=>void}){
 const dialog=useRef<HTMLDialogElement>(null),[entries,setEntries]=useState<FontCatalogEntry[]>([]),[loading,setLoading]=useState(true),[error,setError]=useState('');
 const [query,setQuery]=useState(''),[category,setCategory]=useState<FontCategory|'all'>('all'),[weight,setWeight]=useState<FontFace['font_weight']|'all'>('all'),[slant,setSlant]=useState<FontFace['font_slant']|'all'>('all'),[page,setPage]=useState(0);
 useEffect(()=>{dialog.current?.showModal();const controller=new AbortController();fetch('/fonts',{signal:controller.signal,cache:'no-store'}).then(r=>{if(!r.ok)throw Error('Сервер не предоставил каталог');return r.json();}).then(data=>{if(!controller.signal.aborted){const result=normalizeFontCatalog(data,faces);setEntries(result);if(!result.length)setError('Нет подтверждённых начертаний.');}}).catch(()=>{if(!controller.signal.aborted)setError('Каталог недоступен; используйте список начертаний в редакторе.');}).finally(()=>{if(!controller.signal.aborted)setLoading(false);});return()=>controller.abort();},[]);
 const matched=filterFontCatalog(entries,query,category,weight,slant),pages=Math.max(1,Math.ceil(matched.length/PAGE_SIZE)),safePage=Math.min(page,pages-1);
 return <dialog ref={dialog} className="font-catalog-modal" aria-label="Библиотека шрифтов" onCancel={e=>{e.preventDefault();close();}}>
  <header className="font-catalog-header"><div><h2><Type size={21}/> Библиотека шрифтов</h2><p className="small muted">Только установленные на сервере начертания. PNG-пример отрисован тем же движком, что и подписи карты.</p></div><button type="button" className="icon-btn" onClick={close} aria-label="Закрыть библиотеку шрифтов"><X size={21}/></button></header>
  <div className="font-catalog-filters"><label className="field font-search"><span><Search size={14}/> Поиск по семейству или начертанию</span><input autoFocus aria-label="Поиск шрифтов" placeholder="Например, Noto Serif или курсив" maxLength={80} value={query} onChange={e=>{setQuery(e.target.value);setPage(0);}}/></label><div className="font-catalog-selects"><label className="field">Тип<select value={category} onChange={e=>{setCategory(e.target.value as FontCategory|'all');setPage(0);}}><option value="all">Все типы</option>{Object.entries(categoryLabels).map(([v,n])=><option key={v} value={v}>{n}</option>)}</select></label><label className="field">Вес<select value={weight} onChange={e=>{setWeight(e.target.value as typeof weight);setPage(0);}}><option value="all">Все</option><option value="regular">Обычный</option><option value="bold">Полужирный</option></select></label><label className="field">Наклон<select value={slant} onChange={e=>{setSlant(e.target.value as typeof slant);setPage(0);}}><option value="all">Все</option><option value="normal">Прямой</option><option value="italic">Курсив</option></select></label></div></div>
  {loading?<p role="status">Загрузка доступных шрифтов…</p>:error?<p role="alert" className="warning-text">{error}</p>:<><p className="small muted" role="status">Найдено {matched.length} из {entries.length} начертаний. Проверены базовые латинские и русские буквы и цифры.</p><div className="font-catalog-grid">{matched.slice(safePage*PAGE_SIZE,(safePage+1)*PAGE_SIZE).map(entry=><FontCard key={fontKey(entry.face)} entry={entry} selected={fontKey(entry.face)===selected} onSelect={()=>onSelect(entry.face)}/>)}</div>{!matched.length&&<p>Шрифты не найдены. Измените поиск или фильтры.</p>}<footer className="font-catalog-footer"><button type="button" className="secondary" disabled={safePage===0} onClick={()=>setPage(safePage-1)}>Назад</button><span>Страница {safePage+1} из {pages}</span><button type="button" className="secondary" disabled={safePage+1===pages} onClick={()=>setPage(safePage+1)}>Далее</button></footer></>}
 </dialog>;
}
