import {useEffect,useState} from 'react';
import {useTranslation} from '../../i18n';
import type {ObliqueCamera} from './ObliqueControls';
import {isScenePresets,presetCamera,presetUsable,primaryScenePresets,type PresetContext,type ScenePresets} from './scenePresets';

function matches(camera:ObliqueCamera,target:ObliqueCamera,live:boolean){
 // Compare the operator-facing controls, not transient geographical GSD or
 // the renderer's implicit default. A manually edited camera is not labelled
 // as a recipe that it no longer matches.
 const keys=Object.keys(target) as (keyof ObliqueCamera)[];
 return keys.every(k=>k==='gsdLatitude'||(!live&&k==='liveQuality')||(live&&['sensor','blur','gsdCm','haze','noise','noiseKind','motion','motionAngle','contrast','exposure','saturation'].includes(k))
  ||(k==='renderer'?(camera.renderer??'raster')===(target.renderer??'raster'):camera[k]===target[k]));
}
export function ScenePresetsPanel({camera,defaults,context,onApply}:{camera:ObliqueCamera;defaults:ObliqueCamera;context:PresetContext;onApply:(v:ObliqueCamera)=>void}){
 const {t,language}=useTranslation();const [catalog,setCatalog]=useState<ScenePresets|null>(null),[missing,setMissing]=useState(false);
 useEffect(()=>{const ctrl=new AbortController();fetch('/scene3d/gallery/presets.json',{signal:ctrl.signal}).then(r=>{if(!r.ok)throw Error('Presets unavailable');return r.json()}).then(v=>{if(!isScenePresets(v)||primaryScenePresets(v).length!==6)throw Error('Invalid primary presets');if(!ctrl.signal.aborted)setCatalog(v)}).catch(()=>{if(!ctrl.signal.aborted)setMissing(true)});return()=>ctrl.abort()},[]);
 const items=catalog?primaryScenePresets(catalog).filter(p=>p.mode==='both'||p.mode===(context.live?'live':'png')):[];
 const selected=items.find(p=>{const target=presetCamera(p,defaults,context);return target&&matches(camera,target,context.live)});
 const caption=t(missing?'Недоступно':catalog?'Съёмка':'Загрузка примеров…');
 return <><select className="photo-profile-select" aria-label={t('Профиль съёмки')} title={t('Синтетическая съёмка · параметры камеры. Стиль и данные текущего проекта не меняются.')} value={selected?.id??''} disabled={!catalog||missing}
  onChange={e=>{const p=items.find(p=>p.id===e.target.value);if(!p)return;const next=presetCamera(p,defaults,context);if(next)onApply(next)}}>
  <option value="" disabled>{caption}</option>{items.map(p=><option key={p.id} value={p.id} disabled={!presetUsable(p,context)}>{language==='ru'?p.title_ru:p.title}</option>)}
 </select><select className="photo-profile-select" aria-label={t('Сезон материалов')} title={t('Меняет сезон поверхности независимо от погоды и камеры.')} value={camera.season??'summer'} onChange={e=>onApply({...camera,season:e.target.value as ObliqueCamera['season']})}>{([['spring','Весна'],['summer','Лето'],['autumn','Осень'],['winter','Зима']] as const).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></>;
}
/** Explicit opt-in to a different project, never a camera preset side effect. */
export function PhotoStyleRecommendation({currentProject,onChooseProject}:{currentProject?:string;onChooseProject?:(id:string)=>void}){
 const {t}=useTranslation();const [available,setAvailable]=useState(false);
 useEffect(()=>{if(!onChooseProject||currentProject==='scene-aerial')return;const ctrl=new AbortController();fetch('/api/projects',{signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(v=>{if(!ctrl.signal.aborted)setAvailable(Array.isArray(v?.projects)&&v.projects.some((p:{id?:unknown})=>p.id==='scene-aerial'))}).catch(()=>{});return()=>ctrl.abort()},[currentProject,!!onChooseProject]);
 return <section className="scene-gallery"><small>{t('Единая реалистичная сцена: четыре сезона, дневная и ночная монохромная съёмка.')}</small><small>{t('Стиль и данные текущего проекта не меняются.')}</small>{available&&currentProject!=='scene-aerial'&&onChooseProject&&<button type="button" className="secondary wide" onClick={()=>onChooseProject('scene-aerial')}>{t('Выбрать рекомендованный стиль')} · Aerial</button>}</section>;
}
