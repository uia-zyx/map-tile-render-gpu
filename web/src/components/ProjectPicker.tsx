import {useEffect,useState} from 'react';
import {FolderOpen,Plus,Save,Settings2} from 'lucide-react';
import {optionalJson,postJson} from '../api';
import type {ActiveProject,ProjectSummary} from '../types';
type PresetOption={id:string;title:string};
type Props={selected:string;onSelect:(id:string)=>void;onSave:()=>void;onEdit:()=>void;saving:boolean;canSave:boolean;notice:string;hideActions?:boolean};
export function ProjectPicker(p:Props){
 const [projects,setProjects]=useState<ProjectSummary[]>([]),[enabled,setEnabled]=useState(false),[creating,setCreating]=useState(false),[cloneBase,setCloneBase]=useState(true),[presets,setPresets]=useState<PresetOption[]>([]),[preset,setPreset]=useState(''),[title,setTitle]=useState(''),[slug,setSlug]=useState(''),[busy,setBusy]=useState(false),[error,setError]=useState('');
 useEffect(()=>{const ctrl=new AbortController();optionalJson<{enabled:boolean;projects:ProjectSummary[];presets?:PresetOption[]}>('/api/projects',ctrl.signal).then(r=>{if(ctrl.signal.aborted)return;setEnabled(r?.enabled===true);setProjects(Array.isArray(r?.projects)?r.projects:[]);setPresets(Array.isArray(r?.presets)?r.presets.filter(x=>['russian-topo','osm-overview','usgs-civil','european-topo'].includes(x.id)&&typeof x.title==='string'):[]);}).catch(()=>{});return()=>ctrl.abort();},[]);
 async function create(){if(busy||!title.trim()||!slug.match(/^[A-Za-z0-9_-]{1,80}$/))return;setBusy(true);setError('');try{
   const res=await postJson<ActiveProject>('/api/projects/'+encodeURIComponent(slug),{title:title.trim(),clone_configured:cloneBase,...(preset?{preset}:{})});
   if(!res.applied||res.id!==slug)throw Error('Проект не активирован');
   p.onSelect(res.id);
 }catch(e){setError(e instanceof Error?e.message:'Не удалось создать проект');}finally{setBusy(false);}}
 if(!enabled&&!p.selected)return null;
 return <section className="project-picker" aria-label="Проекты">
  <div className="eyebrow"><FolderOpen size={15}/> ПРОЕКТЫ</div>
  <div className="project-select-row"><select aria-label="Выбрать проект" value={p.selected} onChange={e=>p.onSelect(e.target.value)}><option value="">Карта сервера (демо)</option>{projects.map(pr=><option key={pr.id} value={pr.id}>{pr.title}</option>)}{p.selected&&!projects.some(pr=>pr.id===p.selected)&&<option value={p.selected}>{p.selected}</option>}</select>
  <button className="icon-btn" disabled={!enabled} aria-label="Создать проект" title="Создать проект" onClick={()=>setCreating(v=>!v)}><Plus size={18}/></button></div>
  {creating&&<form className="project-form" onSubmit={e=>{e.preventDefault();void create();}}><label>Название<input aria-label="Название проекта" value={title} onChange={e=>setTitle(e.target.value)} maxLength={100} required/></label><label>Идентификатор (slug)<input aria-label="Идентификатор проекта" value={slug} onChange={e=>setSlug(e.target.value)} pattern="[A-Za-z0-9_-]{1,80}" maxLength={80} required placeholder="my-map"/></label>{presets.length>0&&<label>Пример оформления<select aria-label="Пример оформления" value={preset} onChange={e=>setPreset(e.target.value)}><option value="">Без готового примера</option>{presets.map(x=><option key={x.id} value={x.id}>{x.title}</option>)}</select></label>}<label className="checkbox-row"><input type="checkbox" disabled={!!preset} checked={cloneBase||!!preset} onChange={e=>setCloneBase(e.target.checked)}/> Скопировать слои серверной карты</label><small>{preset?"Готовый стиль и локальная библиотека гражданских символов будут установлены в этот проект.":cloneBase?"Проект получает независимые настройки; данные оператора только для чтения.":"Пустой проект: добавьте источники на странице данных, слои — на карте."}</small><button className="primary wide" disabled={busy||!title.trim()||!/^[A-Za-z0-9_-]{1,80}$/.test(slug)}>{busy?'Создаём…':'Создать и открыть'}</button>{error&&<div role="alert" className="notice warning">{error}</div>}</form>}
  {p.selected&&!p.hideActions&&<><button className="secondary wide" disabled={!p.canSave||p.saving} onClick={p.onEdit}><Settings2 size={15}/> Источники и группы</button><button className="primary wide" disabled={!p.canSave||p.saving} onClick={p.onSave}><Save size={15}/>{p.saving?'Сохранение…':'Сохранить настройки проекта'}</button><details className="project-save-help"><summary>Что сохраняется?</summary><small>Сохранение применяет стили, видимость и прозрачность к серверным тайлам, WMS и ZIP; текущий вид карты также сохраняется. Группы и фильтры остаются в структуре проекта.</small></details></>}
  {p.notice&&<div role="status" className="notice">{p.notice}</div>}
 </section>;
}
