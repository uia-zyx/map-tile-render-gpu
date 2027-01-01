import {useEffect,useState} from 'react';
import {useTranslation} from '../../i18n';
import type {ObliqueCamera} from './ObliqueControls';
import {isScenePresets,presetCamera,presetUsable,type PresetContext,type ScenePresets} from './scenePresets';
export function ScenePresetsPanel({defaults,context,onApply,currentProject,onChooseProject}:{defaults:ObliqueCamera;context:PresetContext;onApply:(v:ObliqueCamera)=>void;currentProject?:string;onChooseProject?:(id:string)=>void}){
 const {t,language}=useTranslation();const [open,setOpen]=useState(false),[catalog,setCatalog]=useState<ScenePresets|null>(null),[missing,setMissing]=useState(false),[selected,setSelected]=useState(''),[projects,setProjects]=useState<string[]>([]);
 useEffect(()=>{if(!open)return;const ctrl=new AbortController();setMissing(false);if(onChooseProject)fetch('/api/projects',{signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(v=>{if(!ctrl.signal.aborted&&Array.isArray(v?.projects))setProjects(v.projects.flatMap((p:{id?:unknown})=>typeof p?.id==='string'?[p.id]:[]))}).catch(()=>{});fetch('/scene3d/gallery/presets.json',{signal:ctrl.signal}).then(r=>{if(!r.ok)throw Error('Presets unavailable');return r.json()}).then(v=>{if(!isScenePresets(v))throw Error('Invalid presets');if(!ctrl.signal.aborted)setCatalog(v)}).catch(()=>{if(!ctrl.signal.aborted)setMissing(true)});return()=>ctrl.abort()},[open]);
 const items=catalog?.items.filter(p=>p.mode==='both'||p.mode===(context.live?'live':'png'))??[];
 const current=items.find(p=>p.id===selected);
 return <section className="scene-gallery"><button className="secondary wide" type="button" aria-expanded={open} onClick={()=>setOpen(!open)}>{t('Готовые примеры рендера')}</button>
 {open&&<div className="scene-gallery-body">
 {missing?<small role="status">{t('Не удалось загрузить готовые параметры рендера.')}</small>:!catalog?<small role="status">{t('Загрузка примеров…')}</small>:<>
 <label className="field">{t('Пример')}<select value={selected} onChange={e=>setSelected(e.target.value)} aria-label={t('Готовые примеры рендера')}><option value="">{t('Выберите пример')}</option>{items.map(p=><option key={p.id} value={p.id} disabled={!presetUsable(p,context)}>{language==='ru'?p.title_ru:p.title}{p.experimental?' · '+t('Экспериментально'):''}{p.recommended_zoom?' · z'+p.recommended_zoom:''}</option>)}</select></label>
 {current&&<><small>{language==='ru'?current.description_ru:current.description}</small><small>{t('Рекомендованный проект')}: {current.project_style}</small>{onChooseProject&&current.project_style!==currentProject&&projects.includes(current.project_style)&&<button type="button" className="secondary wide" onClick={()=>onChooseProject(current.project_style)}>{t('Выбрать рекомендованный стиль')}</button>}{current.recommended_zoom&&<small>{t('Рекомендуемый масштаб')}: z{current.recommended_zoom}{current.min_zoom?' · z'+current.min_zoom+'–'+(current.max_zoom??22):''}</small>}<button className="secondary wide" type="button" disabled={!presetUsable(current,context)} onClick={()=>{const camera=presetCamera(current,defaults,context);if(camera)onApply(camera)}}>{t('Применить параметры рендера')}</button><small>{t('Стиль и данные текущего проекта не меняются.')}</small></>}
 </>}
 </div>}</section>;
}
