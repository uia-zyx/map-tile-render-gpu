import {useEffect,useRef,useState,useId,useMemo} from 'react';
import {Check,ChevronLeft,ChevronRight,Download,FolderOpen,Layers3,Plus,Search,Trash2,X} from 'lucide-react';
import {useTranslation} from '../../i18n';
import type {Style,Template,Rgba} from '../../domain/types';
import {applyTemplate,builtinTemplates,compatibleTemplate,exportTemplate,importTemplate,templateFromDraft,templateGeometry,templatePortable,templateSearch,validTemplateTitle,type TemplateGeometry} from '../../domain/style/styleTemplateDomain';
import {importMapLibreTemplates,batchTemplateNames} from '../../domain/style/mapLibreTemplateImport';
import {templateCategories,type TemplateCategory} from '../../domain/style/styleTemplateCatalog';
import type {TemplatePreset} from '../../domain/style/styleTemplateDomain';
import {filterTemplateVariants,materializeTemplateVariant,variantPalettes} from '../../domain/style/styleTemplateVariants';
import './styleTemplateGallery.css';
const PAGE_SIZE=24;

const color=(c:Rgba)=>'rgba('+c.slice(0,3).map(v=>Math.round(v*255)).join(',')+','+c[3]+')';
function StyleSample({style,geometry,paper,label}:{style:Style;geometry:TemplateGeometry;paper?:string;label:string}){
 const s=style.symbol_passes?.[0]??style;
 const id='template-hatch-'+useId().replace(/:/g,'');
 const lineWidth=Math.min(9,Math.max(0,s.width)),radius=Math.min(14,Math.max(1,style.radius));
 return <svg className="template-sample" viewBox="0 0 128 68" role="img" aria-label={label} style={paper?{backgroundColor:paper}:undefined}>
   <path d="M0 17H128 M0 34H128 M0 51H128 M32 0V68 M64 0V68 M96 0V68" stroke="currentColor" opacity=".09" fill="none"/>
   {geometry==='polygon'||geometry==='any'?<><path d="M18 45 34 14 92 12 111 42 73 57Z" fill={color(s.fill)} stroke={color(s.stroke)} strokeWidth={lineWidth}/>
    {style.hatch&&<><defs><pattern id={id} width={Math.min(16,style.hatch.spacing)} height={Math.min(16,style.hatch.spacing)} patternUnits="userSpaceOnUse" patternTransform={'rotate('+style.hatch.angle+')'}><path d="M0 0V16" stroke={color(style.hatch.color)} strokeWidth={Math.min(3,style.hatch.width)}/></pattern></defs><path d="M18 45 34 14 92 12 111 42 73 57Z" fill={'url(#'+id+')'}/></>}</>:null}
   {geometry==='line'?<>{style.casing&&<path d="M15 48 43 23 72 39 113 18" fill="none" stroke={color(style.casing.color)} strokeWidth={Math.min(12,style.casing.width)} strokeLinecap="round" strokeLinejoin="round"/>}<path d="M15 48 43 23 72 39 113 18" fill="none" stroke={color(s.stroke)} strokeWidth={lineWidth} strokeDasharray={style.dash?.join(' ')} strokeLinecap="round" strokeLinejoin="round"/></>:null}
   {geometry==='point'?style.symbol?.shape==='square'?<rect x={64-radius} y={34-radius} width={radius*2} height={radius*2} fill={color(style.point)}/>:style.symbol?.shape==='diamond'?<path d={'M64 '+(34-radius)+' L'+(64+radius)+' 34 64 '+(34+radius)+' '+(64-radius)+' 34Z'} fill={color(style.point)}/>:style.symbol?.shape==='triangle'?<path d={'M64 '+(34-radius)+' L'+(64+radius)+' '+(34+radius)+' '+(64-radius)+' '+(34+radius)+'Z'} fill={color(style.point)}/>:<circle cx="64" cy="34" r={radius} fill={color(style.point)} stroke={style.point_outline?color(style.point_outline.color):'none'} strokeWidth={style.point_outline?.width??0}/>:null}
 </svg>;
}
type Props={draft:Style;geometryType?:string;templates:Template[];projectTemplates?:Template[];capabilities:{symbol:boolean;dash:boolean;casing:boolean;hatch:boolean};validate:(style:Style)=>Style|null;onSave:(t:Template)=>boolean;onImport:(t:Template[])=>boolean;onDelete:(name:string)=>boolean;onChoose:(style:Style)=>void;onClose:()=>void};
export function StyleTemplateGallery(p:Props){
 const {t,language}=useTranslation(),dialog=useRef<HTMLDialogElement>(null),file=useRef<HTMLInputElement>(null),[tab,setTab]=useState<'builtin'|'local'|'project'>('builtin'),[query,setQuery]=useState(''),[category,setCategory]=useState<TemplateCategory|'all'>('all'),[name,setName]=useState(''),[message,setMessage]=useState(''),[erase,setErase]=useState<string|null>(null),[palette,setPalette]=useState('all'),[page,setPage]=useState(0);
 const geometry=templateGeometry(p.geometryType);
 useEffect(()=>{const d=dialog.current;if(d&&!d.open)d.showModal();return()=>{if(d?.open)d.close();};},[]);
 const presets=builtinTemplates.filter(x=>compatibleTemplate(x,geometry)&&(!x.style.symbol||p.capabilities.symbol)&&(!x.style.dash||p.capabilities.dash)&&(!x.style.casing||p.capabilities.casing)&&(!x.style.hatch||p.capabilities.hatch));
 const cards:Template[]=tab==='builtin'?presets:tab==='local'?p.templates:p.projectTemplates??[];
 const display=(x:Template)=>tab==='builtin'?(language==='en'?(x as TemplatePreset).englishName??t(x.name):x.name):x.name;
 const filtered=cards.filter(x=>compatibleTemplate(x,geometry)&&(tab!=='builtin'||(palette==='all'&&(category==='all'||(x as TemplatePreset).category===category)))&&templateSearch(x,query,display(x)));
 const variants=useMemo(()=>tab==='builtin'?filterTemplateVariants({geometry,category,palette,query,capabilities:p.capabilities}):[],[tab,geometry,category,palette,query,p.capabilities.symbol,p.capabilities.dash,p.capabilities.casing,p.capabilities.hatch]);
 const total=filtered.length+variants.length,lastPage=Math.max(0,Math.ceil(total/PAGE_SIZE)-1),currentPage=Math.min(page,lastPage),start=currentPage*PAGE_SIZE;
 const visible=[...filtered.slice(start,start+PAGE_SIZE).map(template=>({template,paper:undefined as string|undefined})),...variants.slice(Math.max(0,start-filtered.length),Math.max(0,start+PAGE_SIZE-filtered.length)).map(v=>({template:materializeTemplateVariant(v),paper:v.paper}))];
 const availableCategories=Object.entries(templateCategories).filter(([k])=>presets.some(x=>x.category===k));
 useEffect(()=>{setPage(0)},[tab,category,palette,query,geometry]);
 function choose(x:Template){const style=applyTemplate(x,p.draft,tab==='builtin');if(!p.validate(style)){setMessage('Шаблон несовместим с текущим слоем');return;}p.onChoose(style);p.onClose();}
 function save(){const clean=p.validate(p.draft),value=clean?templateFromDraft(name,clean,geometry):null;if(!value){setMessage('Проверьте значения стиля');return;}if(p.templates.some(x=>x.name===value.name)){setMessage('Шаблон с таким именем уже есть');return;}if(p.onSave(value)){setName('');setTab('local');setMessage('Копия сохранена');}else setMessage('Не удалось сохранить в браузере');}
 function download(x:Template){const text=exportTemplate(x);if(!text){setMessage('Шаблон содержит ресурсы проекта и не переносится отдельно');return;}const url=URL.createObjectURL(new Blob([text],{type:'application/json'}));const a=document.createElement('a');a.href=url;a.download='rustmap-style.json';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);}
 async function load(f?:File){if(!f)return;setMessage('');try{
   if(f.size>2*1024*1024)throw Error();const text=await f.text(),native=importTemplate(text);
   if(native){if(p.templates.some(x=>x.name===native.name)){setMessage('Шаблон с таким именем уже есть');return;}if(!p.onSave(native))throw Error();setMessage('Шаблон импортирован');}
   else{const ml=importMapLibreTemplates(text);if(!ml||!ml.templates.length)throw Error();const batch=batchTemplateNames(p.templates,ml.templates,p.templates.length+Math.max(0,100-p.templates.filter(v=>templatePortable(v.style)).length));if(!batch.templates.length||!p.onImport(batch.templates)){setMessage('Нет места для новых шаблонов');return;}
    setMessage(t('MapLibre: импортировано {count}, пропущено {skipped}, неподдерживаемые параметры: {properties}',{count:batch.templates.length,skipped:ml.skippedLayers+batch.skipped,properties:ml.unsupportedProperties}));
   }
   setTab('local');setQuery('');
  }catch{setMessage('Неверный или непереносимый файл шаблона');}finally{if(file.current)file.current.value='';}}

 const tabs=[['builtin','Готовые'],['local','Мои шаблоны'],['project','Стили проекта']] as const;
 return <dialog ref={dialog} className="style-template-modal" aria-label={t('Галерея шаблонов')} onCancel={e=>{e.preventDefault();p.onClose();}}>
 <header><h2><Layers3 size={19}/> {t('Галерея шаблонов')}</h2><button className="icon-btn" type="button" title={t('Закрыть')} aria-label={t('Закрыть')} onClick={p.onClose}><X size={20}/></button></header>
 <nav className="style-template-tabs">{tabs.filter(([k])=>k!=='project'||!!p.projectTemplates?.length).map(([k,label])=><button type="button" key={k} className={tab===k?'primary':'secondary'} aria-pressed={tab===k} onClick={()=>{setTab(k);setQuery('');setCategory('all');setPalette('all');setPage(0);setErase(null);setMessage('');}}>{t(label)}</button>)}</nav>
 <div className="style-template-search"><Search size={16}/><input aria-label={t('Поиск шаблонов')} placeholder={t('Поиск шаблонов')} value={query} onChange={e=>{setQuery(e.target.value);setPage(0)}}/></div>
 {tab==='builtin'&&<div className="style-template-filter"><label>{t('Категория шаблона')}<select aria-label={t('Категория шаблона')} value={category} onChange={e=>setCategory(e.target.value as TemplateCategory|'all')}><option value="all">{t('Все категории')}</option>{availableCategories.map(([k,label])=><option key={k} value={k}>{t(label)}</option>)}</select></label><label>{t('Палитра')}<select aria-label={t('Палитра')} value={palette} onChange={e=>{setPalette(e.target.value);setPage(0)}}><option value="all">{t('Все палитры')}</option>{variantPalettes.map(v=><option key={v.id} value={v.id}>{language==='en'?v.en:v.ru}</option>)}</select></label></div>}
 <div className="style-template-pager"><span role="status">{t('Найдено: {count}',{count:total})}</span><button type="button" className="icon-btn" title={t('Предыдущая страница')} aria-label={t('Предыдущая страница')} disabled={currentPage===0} onClick={()=>setPage(currentPage-1)}><ChevronLeft size={18}/></button><span aria-live="polite">{currentPage+1} / {lastPage+1}</span><button type="button" className="icon-btn" title={t('Следующая страница')} aria-label={t('Следующая страница')} disabled={currentPage===lastPage} onClick={()=>setPage(currentPage+1)}><ChevronRight size={18}/></button></div>
 <div className="style-template-grid">
 {visible.map(({template:x,paper})=><article key={tab+':'+((x as TemplatePreset).id??x.name)} className="style-template-card">
  <StyleSample style={x.style} geometry={x.geometry&&x.geometry!=='any'?x.geometry:geometry} paper={paper} label={display(x)}/>
  <strong title={display(x)}>{display(x)}</strong>
  <div className="style-template-actions"><button type="button" className="primary" onClick={()=>choose(x)}><Check size={14}/> {t('В черновик')}</button><button type="button" className="icon-btn" title={t('Экспорт шаблона')} aria-label={t('Экспорт шаблона')+' '+x.name} onClick={()=>download(x)}><Download size={15}/></button>
  {tab==='local'&&<button type="button" className="icon-btn" title={t('Удалить')} aria-label={t('Удалить')+' '+x.name} onClick={()=>setErase(x.name)}><Trash2 size={15}/></button>}</div>
  {erase===x.name&&tab==='local'&&<div className="style-template-actions"><button type="button" className="secondary" onClick={()=>{if(p.onDelete(x.name)){setErase(null);setMessage('Шаблон удалён');}}}>{t('Удалить')}</button><button type="button" className="secondary" onClick={()=>setErase(null)}>{t('Отмена')}</button></div>}
 </article>)}
 {!total&&<p className="muted">{t('Нет подходящих шаблонов')}</p>}</div>
 <footer><div className="style-template-save"><input aria-label={t('Имя шаблона')} placeholder={t('Имя новой копии')} maxLength={80} value={name} onChange={e=>setName(e.target.value)}/><button type="button" className="secondary" disabled={!validTemplateTitle(name)} onClick={save}><Plus size={16}/> {t('Сохранить копию')}</button></div>
 <button type="button" className="secondary" onClick={()=>file.current?.click()}><FolderOpen size={16}/> {t('Импорт JSON / MapLibre')}</button><input ref={file} type="file" accept=".json,application/json" hidden onChange={e=>void load(e.target.files?.[0])}/>
 </footer>{message&&<p className="style-template-status" role="status">{t(message)}</p>}
 <small className="style-template-note">{t('Образцы условные. Применяется копия, фильтр слоя сохраняется.')}</small></dialog>;
}
