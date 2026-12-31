import {useEffect,useState} from 'react';
import {useTranslation} from '../../i18n';
export type ObliqueCamera={tilt:number;azimuth:number;lighting:'day'|'night';fallbackHeight:number;sensor:"none"|"optical"|"pan"|"pixel";gsdCm:number;blur:number;haze:number;noise:number;noiseKind:number};
export const defaultObliqueCamera:ObliqueCamera={tilt:45,azimuth:135,lighting:'day',fallbackHeight:10,sensor:"none",gsdCm:100,blur:2,haze:8,noise:3,noiseKind:1};
export function ObliqueControls({camera,onChange,live=false}:{camera:ObliqueCamera;onChange:(c:ObliqueCamera)=>void;live?:boolean}){
 const {t}=useTranslation();const [backend,setBackend]=useState<string>('');
 useEffect(()=>{const ctrl=new AbortController();fetch('/tiles3d/capabilities',{signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(v=>{if(!ctrl.signal.aborted&&typeof v?.renderer==='string')setBackend(v.renderer)}).catch(()=>{});return()=>ctrl.abort()},[]);
 return <details className="oblique-controls"><summary>{live?t('Live 3D'):t(camera.sensor==='none'?'3D PNG':'Синтетическая съёмка')} · {t(camera.lighting==='day'?'День':'Ночь')}{!live&&' · '+camera.tilt+'°'}</summary><div className="oblique-control-menu">
 <label className="field">{t('Освещение')}<select aria-label={t('Освещение')} value={camera.lighting} onChange={e=>onChange({...camera,lighting:e.target.value==='night'?'night':'day'})}><option value="day">{t('День')}</option><option value="night">{t('Ночь')}</option></select></label>
 {!live&&<label className="field">{t('Наклон 3D')}<select aria-label={t('Наклон 3D')} value={camera.tilt} onChange={e=>onChange({...camera,tilt:Number(e.target.value)})}>{[0,30,45,60].map(v=><option key={v} value={v}>{v}°</option>)}</select></label>}
 <label className="field">{t('Азимут камеры')}<select aria-label={t('Азимут камеры')} value={camera.azimuth} onChange={e=>onChange({...camera,azimuth:Number(e.target.value)})}>{[0,45,90,135,180,225,270,315].map(v=><option key={v} value={v}>{v}°</option>)}</select></label>
 <label className="field">{t('Оценка высоты, м')}<select aria-label={t('Оценка высоты, м')} value={camera.fallbackHeight} onChange={e=>onChange({...camera,fallbackHeight:Number(e.target.value)})}>{[5,10,15,20,30,50].map(v=><option key={v} value={v}>{v}</option>)}</select></label>
 {!live&&<label className="field">{t('Имитация съёмки')}<select aria-label={t('Имитация съёмки')} value={camera.sensor} onChange={e=>onChange({...camera,sensor:e.target.value as ObliqueCamera['sensor']})}><option value="none">{t('Обычный 3D')}</option><option value="optical">{t('Оптическая цветная')}</option><option value="pan">{t('Панхроматическая')}</option><option value="pixel">{t('Пиксель-арт')}</option></select></label>}
 {!live&&camera.sensor!=='none'&&<>
 <label className="field">{t('Размер пикселя (м/пикс.)')}<select aria-label={t('Размер пикселя (м/пикс.)')} value={camera.gsdCm} onChange={e=>onChange({...camera,gsdCm:Number(e.target.value)})}>{[10,30,70,100,143,200,500,1000].map(v=><option key={v} value={v}>{v/100} {t("м/пикс.")} · {(100/v).toFixed(2)} {t("пикс./м")}</option>)}</select></label>
 <label className="field">{t('Оптическое размытие')} · {camera.blur} px<input aria-label={t('Оптическое размытие')} type="range" min="0" max="8" value={camera.blur} onChange={e=>onChange({...camera,blur:Number(e.target.value)})}/></label>
 <label className="field">{t('Дымка')} · {camera.haze}%<input aria-label={t('Дымка')} type="range" min="0" max="60" value={camera.haze} onChange={e=>onChange({...camera,haze:Number(e.target.value)})}/></label>
 <label className="field">{t('Тип шума')}<select aria-label={t('Тип шума')} value={camera.noiseKind} onChange={e=>onChange({...camera,noiseKind:Number(e.target.value)})}>{['Нет','Зерно','Фотонный (имитация)','Полосы матрицы'].map((v,i)=><option key={i} value={i}>{t(v)}</option>)}</select></label>
 <label className="field">{t('Шум')} · {camera.noise}<input aria-label={t('Шум')} type="range" min="0" max="20" value={camera.noise} onChange={e=>onChange({...camera,noise:Number(e.target.value)})}/></label>
 <small>{t('Синтетическое изображение, не спутниковый снимок. GSD приблизительный, в проекции EPSG:3857; новых деталей не создаёт.')}</small></>}
 <small>{live?t('Live 3D · OGC 3D Tiles'):t('Экспериментальные 3D · серверные стили')+(backend?' · '+backend:'')}</small></div></details>
}
