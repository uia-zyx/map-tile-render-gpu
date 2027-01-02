import {StudioButton} from "../layout/StudioGlassControls";
import {useTranslation,translateIssue} from "../../i18n";
import {useEffect,useState} from 'react';
import {FolderOpen,Plus,Save,Settings2,RefreshCw} from 'lucide-react';
import {optionalJson,postJson} from '../../api/client';
import type {ActiveProject,ProjectSummary} from '../../domain/types';
import {projectSlug,availableProjectSlug} from '../../domain/ui/projectSlug';
import {projectCatalog} from '../../domain/ui/projectCatalog';
type PresetOption={id:string;title:string};
type Props={selected:string;onSelect:(id:string)=>void;onSave:()=>void;onEdit:()=>void;saving:boolean;canSave:boolean;notice:string;hideActions?:boolean;currentTitle?:string};
export function ProjectPicker(p:Props){
 const {t,language,setLanguage}=useTranslation();
 const [projects,setProjects]=useState<ProjectSummary[]>([]),[enabled,setEnabled]=useState(false),[creating,setCreating]=useState(false),[cloneBase,setCloneBase]=useState(true),[presets,setPresets]=useState<PresetOption[]>([]),[preset,setPreset]=useState(''),[title,setTitle]=useState(''),[slug,setSlug]=useState(''),[busy,setBusy]=useState(false),[error,setError]=useState(''),[loadState,setLoadState]=useState<'loading'|'ready'|'unavailable'|'error'>('loading'),[attempt,setAttempt]=useState(0),[manualSlug,setManualSlug]=useState(false);
 const [showLegacy,setShowLegacy]=useState(false);
 const ids=projects.map(p=>p.id),validSlug=availableProjectSlug(slug,ids);
 const catalog=projectCatalog(projects,p.selected,showLegacy);
 const option=(pr:ProjectSummary)=><option key={pr.id} value={pr.id}>{p.selected===pr.id&&p.currentTitle!==undefined?p.currentTitle:pr.title}</option>;
 useEffect(()=>{setLoadState('loading');setEnabled(false);const ctrl=new AbortController();optionalJson<{enabled:boolean;projects:ProjectSummary[];presets?:PresetOption[]}>('/api/projects',ctrl.signal).then(r=>{if(ctrl.signal.aborted)return;setLoadState(r?.enabled===true?'ready':'unavailable');setEnabled(r?.enabled===true);setProjects(Array.isArray(r?.projects)?r.projects:[]);setPresets(Array.isArray(r?.presets)?r.presets.filter(x=>['russian-topo','osm-overview','usgs-civil','european-topo','city-light','city-night','soviet-civil','swiss-topo','us-topo'].includes(x.id)&&typeof x.title==='string'):[]);}).catch(()=>{if(!ctrl.signal.aborted)setLoadState('error');});return()=>ctrl.abort();},[attempt]);
 async function create(){if(busy||!enabled||!title.trim()||!validSlug)return;setBusy(true);setError('');try{
   const res=await postJson<ActiveProject>('/api/projects/'+encodeURIComponent(slug),{title:title.trim(),clone_configured:cloneBase,...(preset?{preset}:{})});
   if(!res.applied||res.id!==slug)throw Error("Проект не активирован");
   p.onSelect(res.id);
 }catch(e){setError(e instanceof Error?e.message:"Не удалось создать проект");}finally{setBusy(false);}}

 return <section className="project-picker" aria-label={t("Проекты")}>
  <div className="eyebrow"><FolderOpen size={15}/> {t("ПРОЕКТЫ")}</div>
  <div className="project-select-row"><select aria-label={t("Выбрать проект")} value={p.selected} onChange={e=>p.onSelect(e.target.value)}><option value="">{t("Карта сервера (демо)")}</option>{catalog.primary&&<optgroup label={t("Реалистичная съёмка · 6 профилей")}>{option(catalog.primary)}</optgroup>}{catalog.regular.map(option)}{catalog.currentLegacy&&<optgroup label={t("Текущий старый проект")}>{option(catalog.currentLegacy)}</optgroup>}{catalog.legacy.length>0&&<optgroup label={t("Прежние примеры 3D")}>{catalog.legacy.map(option)}</optgroup>}{p.selected&&!projects.some(pr=>pr.id===p.selected)&&<option value={p.selected}>{p.selected}</option>}</select>
  <StudioButton className="icon-btn" disabled={!enabled||busy} aria-label={t("Создать проект")} title={t("Создать проект")} onClick={()=>setCreating(v=>!v)}><Plus size={18}/></StudioButton></div>
  {(catalog.hiddenCount>0||catalog.legacy.length>0||catalog.currentLegacy)&&<div className="project-catalog-actions">
    {catalog.currentLegacy&&catalog.primary&&<StudioButton type="button" className="secondary" onClick={()=>p.onSelect(catalog.primary!.id)}>{t("Открыть реалистичную сцену")}</StudioButton>}
    <StudioButton type="button" className="secondary" aria-expanded={showLegacy} onClick={()=>setShowLegacy(v=>!v)}>{showLegacy?t("Скрыть прежние примеры 3D"):t("Показать прежние примеры 3D")+' ('+catalog.hiddenCount+')'}</StudioButton>
    <small>{t("Старые проекты сохранены; сезон и тип съёмки выбираются на карте.")}</small>
  </div>}
  {loadState!=='ready'&&<div className="project-list-status" role="status"><span>{loadState==='loading'?t("Загружаем проекты…"):loadState==='error'?t("Список проектов недоступен."):t("Сохранение проектов отключено на сервере.")}</span>{loadState==='error'&&<StudioButton type="button" className="icon-btn" aria-label={t("Повторить загрузку проектов")} title={t("Повторить загрузку проектов")} onClick={()=>setAttempt(n=>n+1)}><RefreshCw size={15}/></StudioButton>}</div>}
  {creating&&enabled&&<form className="project-form" onSubmit={e=>{e.preventDefault();void create();}}><label>{t("Название")}<input aria-label={t("Название проекта")} value={title} onChange={e=>{setTitle(e.target.value);if(!manualSlug)setSlug(projectSlug(e.target.value,ids));}} maxLength={100} required/></label><label>{t("Идентификатор проекта")}<input aria-label={t("Идентификатор проекта")} value={slug} onChange={e=>{setManualSlug(true);setSlug(e.target.value);}} pattern="[A-Za-z0-9_\-]{1,80}" maxLength={80} required placeholder="my-map"/>{slug&&!validSlug&&<small className="warning-text" role="alert">{t("Идентификатор уже занят или недопустим.")}</small>}</label>{presets.length>0&&<label>{t("Пример оформления")}<select aria-label={t("Пример оформления")} value={preset} onChange={e=>setPreset(e.target.value)}><option value="">{t("Без готового примера")}</option>{presets.map(x=><option key={x.id} value={x.id}>{t(x.title)}</option>)}</select></label>}<label className="checkbox-row"><input type="checkbox" disabled={!!preset} checked={cloneBase||!!preset} onChange={e=>setCloneBase(e.target.checked)}/> {t("Скопировать слои серверной карты")}</label><small>{preset?t("Будут добавлены стиль и библиотека символов."):cloneBase?t("Проект получает независимые настройки; данные оператора только для чтения."):t("Пустой проект: добавьте источники на странице данных, слои — на карте.")}</small><StudioButton className="primary wide" disabled={busy||!title.trim()||!validSlug}>{busy?t("Создаём…"):t("Создать и открыть")}</StudioButton>{error&&<div role="alert" className="notice warning">{translateIssue(t,error)}</div>}</form>}
  {p.selected&&!p.hideActions&&<><StudioButton className="secondary wide" disabled={!p.canSave||p.saving} onClick={p.onEdit}><Settings2 size={15}/> {t("Источники и группы")}</StudioButton><StudioButton className="primary wide" disabled={!p.canSave||p.saving} onClick={p.onSave}><Save size={15}/>{p.saving?t("Сохранение…"):t("Сохранить настройки проекта")}</StudioButton><details className="project-save-help"><summary>{t("Что сохраняется?")}</summary><small>{t("Сохраняются стили, видимость, прозрачность, вид карты, группы и фильтры. Действует в тайлах, WMS и ZIP.")}</small></details></>}
  {p.notice&&<div role="status" className="notice">{translateIssue(t,p.notice)}</div>}
 </section>;
}
