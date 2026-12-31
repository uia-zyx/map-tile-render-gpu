import {StudioButton} from "./StudioGlassControls";
import {useTranslation} from '../../i18n';
import {useEffect,useRef,useState} from 'react';
import {ArrowRight,BookOpen,Search,X} from 'lucide-react';
import {searchGuide,guideAction,guideDocsHref,type GuideContext,type GuideGoal,type GuideTarget} from '../../domain/ui/guideDomain';

type Props={initial:GuideGoal;scope:string;context:GuideContext;onClose:()=>void;onOpen:(target:GuideTarget)=>void};
export function StudioGuide({initial,scope,context,onClose,onOpen}:Props){
 const {t:tr,language}=useTranslation();
 const dialog=useRef<HTMLDialogElement>(null),search=useRef<HTMLInputElement>(null);
 const [query,setQuery]=useState(''),[selected,setSelected]=useState<GuideGoal>(initial);
 useEffect(()=>{
  const element=dialog.current;if(element&&!element.open){element.showModal();search.current?.focus();}
  return()=>{if(element?.open)element.close();};
 },[]);
 const matches=searchGuide(query,tr);
 const lesson=matches.find(item=>item.id===selected)??matches[0];
 const action=lesson?guideAction(lesson,context):null;
 return <dialog ref={dialog} className="studio-guide" aria-labelledby="studio-guide-title" onCancel={event=>{event.preventDefault();onClose();}}>
  <header className="studio-guide-header">
   <div><span className="eyebrow"><BookOpen size={16}/>{" "+tr("ПОМОЩЬ В РАБОТЕ")}</span><h2 id="studio-guide-title">{tr("Гид по студии")}</h2><p>{tr("Выберите, что хотите сделать. Откроем нужный инструмент, не меняя карту.")}</p></div>
   <StudioButton className="icon-btn" type="button" aria-label={tr("Закрыть гид")} onClick={onClose}><X size={20}/></StudioButton>
  </header>
  <div className="studio-guide-scroll">
   <div className="studio-guide-search search"><Search size={18}/><input ref={search} aria-label={tr("Поиск по гиду")} value={query} onChange={event=>setQuery(event.target.value)} placeholder={tr("Например, загрузить GeoJSON, SVG, экспорт…")}/>{query&&<StudioButton type="button" className="text-button" aria-label={tr("Сбросить поиск по гиду")} onClick={()=>{setQuery('');search.current?.focus();}}><X size={16}/></StudioButton>}</div>
   <p className="small muted" role="status">{query.trim()?tr("Найдено тем: {count}",{count:matches.length}):tr("Основные действия")}</p>
   <div className="studio-guide-layout">
    <nav className="studio-guide-topics" aria-label={tr("Темы гида")}>{matches.map(item=><button key={item.id} type="button" aria-pressed={lesson?.id===item.id} onClick={()=>setSelected(item.id)}>{item.title}<ArrowRight size={14}/></button>)}</nav>
    {lesson&&action?<article className="studio-guide-lesson" aria-label={lesson.title}>
     <span className="eyebrow">{tr("ШАГ ЗА ШАГОМ")}</span><h3>{lesson.title}</h3><p className="studio-guide-description">{lesson.description}</p>
     <ol>{lesson.steps.map(step=><li key={step}>{step}</li>)}</ol>
     {lesson.note&&<p className="studio-guide-note">{lesson.note}</p>}
     {action.reason&&<p className="notice warning">{tr(action.reason)}</p>}
     <StudioButton className="primary" type="button" onClick={()=>onOpen(action.target)}>{tr(action.label)}<ArrowRight size={16}/></StudioButton>
    </article>:<div className="empty-panel"><Search size={24}/><strong>{tr("Не нашли такую тему")}</strong><p>{tr("Попробуйте «слои», «стиль» или «экспорт».")}</p><StudioButton className="secondary" type="button" onClick={()=>{setQuery('');search.current?.focus();}}>{tr("Показать все темы")}</StudioButton></div>}
   </div>
  </div>
  <footer className="studio-guide-footer"><span className="small muted">{tr("Справочник API, форматы и ограничения")}</span><a href={guideDocsHref(scope,language)}>{tr("Полная документация")+" "}<ArrowRight size={15}/></a></footer>
 </dialog>;
}
