import {useTranslation} from '../../i18n';
import {useEffect,useRef,useState} from 'react';
import {Type,X,Search,Check} from 'lucide-react';
import type {FontFace} from '../../domain/types';
import {fontKey} from '../../domain';
import {categoryLabels,filterFontCatalog,fontDisplayName,fontPreviewUrl,normalizeFontCatalog} from '../../domain/style/fontCatalogDomain';
import type {FontCatalogEntry,FontCategory} from '../../domain/style/fontCatalogDomain';
export {fontDisplayName};
const PAGE_SIZE=6;
function FontCard({entry,selected,onSelect}:{entry:FontCatalogEntry;selected:boolean;onSelect:()=>void}){
 const {t}=useTranslation();
 const [status,setStatus]=useState<'loading'|'ready'|'error'>('loading');
 return <button type="button" className="font-card" disabled={status!=='ready'} aria-pressed={selected} onClick={onSelect}>
  <span className="font-card-title"><strong>{fontDisplayName(entry.face).split(' · ').map((part,i)=>i?t(part):part).join(' · ')}</strong>{selected&&<Check size={18}/>}</span>
  <span className="font-card-preview"><img src={fontPreviewUrl(entry.face)} alt={t("Москва · Atlas 123")} onLoad={()=>setStatus('ready')} onError={()=>setStatus('error')}/>{status==='error'&&<small>{t("Предпросмотр недоступен")}</small>}</span>
  <span className="font-card-meta">{t(categoryLabels[entry.category])}{" "+t("· Латиница / Кириллица")}</span>
  <small>{entry.installed_name?entry.installed_name+" · ":null}{entry.verified_release?entry.verified_release+" · https://gisinfo.ru/products/rulfonts.htm":entry.license} · {entry.package}</small>
 </button>;
}
export function FontCatalogDialog({faces,selected,close,onSelect}:{faces:FontFace[];selected:string;close:()=>void;onSelect:(f:FontFace)=>void}){
 const {t}=useTranslation();
 const dialog=useRef<HTMLDialogElement>(null),[entries,setEntries]=useState<FontCatalogEntry[]>([]),[loading,setLoading]=useState(true),[error,setError]=useState('');
 const [query,setQuery]=useState(''),[category,setCategory]=useState<FontCategory|'all'>('all'),[weight,setWeight]=useState<FontFace['font_weight']|'all'>('all'),[slant,setSlant]=useState<FontFace['font_slant']|'all'>('all'),[page,setPage]=useState(0);
 useEffect(()=>{dialog.current?.showModal();const controller=new AbortController();fetch('/fonts',{signal:controller.signal,cache:'no-store'}).then(r=>{if(!r.ok)throw Error('Сервер не предоставил каталог');return r.json();}).then(data=>{if(!controller.signal.aborted){const result=normalizeFontCatalog(data,faces);setEntries(result);if(!result.length)setError('Нет подтверждённых начертаний.');}}).catch(()=>{if(!controller.signal.aborted)setError('Каталог недоступен; используйте список начертаний в редакторе.');}).finally(()=>{if(!controller.signal.aborted)setLoading(false);});return()=>controller.abort();},[]);
 const matched=filterFontCatalog(entries,"",category,weight,slant).filter(entry=>{if(!query.trim())return true;const q=query.trim().toLocaleLowerCase();return filterFontCatalog([entry],query,category,weight,slant).length>0||[t(categoryLabels[entry.category]),fontDisplayName(entry.face).split(" · ").map((name,i)=>i?t(name):name).join(" · ")].join(" ").toLocaleLowerCase().includes(q);}),pages=Math.max(1,Math.ceil(matched.length/PAGE_SIZE)),safePage=Math.min(page,pages-1);
 return <dialog ref={dialog} className="font-catalog-modal" aria-label={t("Библиотека шрифтов")} onCancel={e=>{e.preventDefault();close();}}>
  <header className="font-catalog-header"><div><h2><Type size={21}/>{" "+t("Библиотека шрифтов")}</h2><p className="small muted">{t("Только установленные на сервере начертания. PNG-пример отрисован тем же движком, что и подписи карты.")}</p></div><button type="button" className="icon-btn" onClick={close} aria-label={t("Закрыть библиотеку шрифтов")}><X size={21}/></button></header>
  <div className="font-catalog-filters"><label className="field font-search"><span><Search size={14}/>{" "+t("Поиск по семейству или начертанию")}</span><input autoFocus aria-label={t("Поиск шрифтов")} placeholder={t("Например, Noto Serif или курсив")} maxLength={80} value={query} onChange={e=>{setQuery(e.target.value);setPage(0);}}/></label><div className="font-catalog-selects"><label className="field">{t("Тип")}<select value={category} onChange={e=>{setCategory(e.target.value as FontCategory|'all');setPage(0);}}><option value="all">{t("Все типы")}</option>{Object.entries(categoryLabels).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label><label className="field">{t("Вес")}<select value={weight} onChange={e=>{setWeight(e.target.value as typeof weight);setPage(0);}}><option value="all">{t("Все")}</option><option value="regular">{t("Обычный")}</option><option value="bold">{t("Полужирный")}</option></select></label><label className="field">{t("Наклон")}<select value={slant} onChange={e=>{setSlant(e.target.value as typeof slant);setPage(0);}}><option value="all">{t("Все")}</option><option value="normal">{t("Прямой")}</option><option value="italic">{t("Курсив")}</option></select></label></div></div>
  {loading?<p role="status">{t("Загрузка доступных шрифтов…")}</p>:error?<p role="alert" className="warning-text">{t(error)}</p>:<><p className="small muted" role="status">{t("Найдено {count} из {total} начертаний. Проверены базовые латинские и русские буквы и цифры.", {count:matched.length,total:entries.length})}</p><div className="font-catalog-grid">{matched.slice(safePage*PAGE_SIZE,(safePage+1)*PAGE_SIZE).map(entry=><FontCard key={fontKey(entry.face)} entry={entry} selected={fontKey(entry.face)===selected} onSelect={()=>onSelect(entry.face)}/>)}</div>{!matched.length&&<p>{t("Шрифты не найдены. Измените поиск или фильтры.")}</p>}<footer className="font-catalog-footer"><button type="button" className="secondary" disabled={safePage===0} onClick={()=>setPage(safePage-1)}>{t("Назад")}</button><span>{t("Страница {page} из {total}", {page:safePage+1,total:pages})}</span><button type="button" className="secondary" disabled={safePage+1===pages} onClick={()=>setPage(safePage+1)}>{t("Далее")}</button></footer></>}
 </dialog>;
}
