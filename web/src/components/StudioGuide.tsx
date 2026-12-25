import {useEffect,useRef,useState} from 'react';
import {ArrowRight,BookOpen,Search,X} from 'lucide-react';
import {searchGuide,guideAction,guideDocsHref,type GuideContext,type GuideGoal,type GuideTarget} from '../guideDomain';

type Props={initial:GuideGoal;scope:string;context:GuideContext;onClose:()=>void;onOpen:(target:GuideTarget)=>void};
export function StudioGuide({initial,scope,context,onClose,onOpen}:Props){
 const dialog=useRef<HTMLDialogElement>(null),search=useRef<HTMLInputElement>(null);
 const [query,setQuery]=useState(''),[selected,setSelected]=useState<GuideGoal>(initial);
 useEffect(()=>{
  const element=dialog.current;if(element&&!element.open){element.showModal();search.current?.focus();}
  return()=>{if(element?.open)element.close();};
 },[]);
 const matches=searchGuide(query);
 const lesson=matches.find(item=>item.id===selected)??matches[0];
 const action=lesson?guideAction(lesson,context):null;
 return <dialog ref={dialog} className="studio-guide" aria-labelledby="studio-guide-title" onCancel={event=>{event.preventDefault();onClose();}}>
  <header className="studio-guide-header">
   <div><span className="eyebrow"><BookOpen size={16}/> ПОМОЩЬ В РАБОТЕ</span><h2 id="studio-guide-title">Гид по студии</h2><p>Выберите, что хотите сделать. Откроем нужный инструмент, не меняя карту.</p></div>
   <button className="icon-btn" type="button" aria-label="Закрыть гид" onClick={onClose}><X size={20}/></button>
  </header>
  <div className="studio-guide-scroll">
   <div className="studio-guide-search search"><Search size={18}/><input ref={search} aria-label="Поиск по гиду" value={query} onChange={event=>setQuery(event.target.value)} placeholder="Например, загрузить GeoJSON, SVG, экспорт…"/>{query&&<button type="button" className="text-button" aria-label="Сбросить поиск по гиду" onClick={()=>{setQuery('');search.current?.focus();}}><X size={16}/></button>}</div>
   <p className="small muted" role="status">{query.trim()?'Найдено тем: '+matches.length:'Основные действия'}</p>
   <div className="studio-guide-layout">
    <nav className="studio-guide-topics" aria-label="Темы гида">{matches.map(item=><button key={item.id} type="button" aria-pressed={lesson?.id===item.id} onClick={()=>setSelected(item.id)}>{item.title}<ArrowRight size={14}/></button>)}</nav>
    {lesson&&action?<article className="studio-guide-lesson" aria-label={lesson.title}>
     <span className="eyebrow">ШАГ ЗА ШАГОМ</span><h3>{lesson.title}</h3><p className="studio-guide-description">{lesson.description}</p>
     <ol>{lesson.steps.map(step=><li key={step}>{step}</li>)}</ol>
     {lesson.note&&<p className="studio-guide-note">{lesson.note}</p>}
     {action.reason&&<p className="notice warning">{action.reason}</p>}
     <button className="primary" type="button" onClick={()=>onOpen(action.target)}>{action.label}<ArrowRight size={16}/></button>
    </article>:<div className="empty-panel"><Search size={24}/><strong>Не нашли такую тему</strong><p>Попробуйте «слои», «стиль» или «экспорт».</p><button className="secondary" type="button" onClick={()=>{setQuery('');search.current?.focus();}}>Показать все темы</button></div>}
   </div>
  </div>
  <footer className="studio-guide-footer"><span className="small muted">Справочник API, форматы и ограничения</span><a href={guideDocsHref(scope)}>Полная документация <ArrowRight size={15}/></a></footer>
 </dialog>;
}
