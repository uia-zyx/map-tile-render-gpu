import {useEffect,useState} from 'react';
import {useTranslation} from '../../i18n';
export type ObliqueCamera={tilt:number;azimuth:number;lighting:'day'|'night';fallbackHeight:number};
export const defaultObliqueCamera:ObliqueCamera={tilt:45,azimuth:135,lighting:'day',fallbackHeight:10};
export function ObliqueControls({camera,onChange}:{camera:ObliqueCamera;onChange:(c:ObliqueCamera)=>void}){
 const {t}=useTranslation();const [backend,setBackend]=useState<string>('');
 useEffect(()=>{const ctrl=new AbortController();fetch('/tiles3d/capabilities',{signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(v=>{if(!ctrl.signal.aborted&&typeof v?.renderer==='string')setBackend(v.renderer)}).catch(()=>{});return()=>ctrl.abort()},[]);
 return <details className="oblique-controls"><summary>{t('3D PNG')} · {t(camera.lighting==='day'?'День':'Ночь')} · {camera.tilt}°</summary><div className="oblique-control-menu">
 <label className="field">{t('Освещение')}<select aria-label={t('Освещение')} value={camera.lighting} onChange={e=>onChange({...camera,lighting:e.target.value==='night'?'night':'day'})}><option value="day">{t('День')}</option><option value="night">{t('Ночь')}</option></select></label>
 <label className="field">{t('Наклон 3D')}<select aria-label={t('Наклон 3D')} value={camera.tilt} onChange={e=>onChange({...camera,tilt:Number(e.target.value)})}>{[0,30,45,60].map(v=><option key={v} value={v}>{v}°</option>)}</select></label>
 <label className="field">{t('Азимут камеры')}<select aria-label={t('Азимут камеры')} value={camera.azimuth} onChange={e=>onChange({...camera,azimuth:Number(e.target.value)})}>{[0,45,90,135,180,225,270,315].map(v=><option key={v} value={v}>{v}°</option>)}</select></label>
 <label className="field">{t('Оценка высоты, м')}<select aria-label={t('Оценка высоты, м')} value={camera.fallbackHeight} onChange={e=>onChange({...camera,fallbackHeight:Number(e.target.value)})}>{[5,10,15,20,30,50].map(v=><option key={v} value={v}>{v}</option>)}</select></label>
 <small>{t('Экспериментальные 3D · серверные стили')+(backend?' · '+backend:'')}</small></div></details>
}
