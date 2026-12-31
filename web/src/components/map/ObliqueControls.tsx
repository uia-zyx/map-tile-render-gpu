import {useEffect,useRef,useState} from 'react';
import {useTranslation} from '../../i18n';
import type {Layer,HomeView} from '../../domain/types';
import {fetchWeather,type SceneWeather,type WeatherSample} from './weatherSource';
import {Settings2} from 'lucide-react';
import {SceneGallery} from './SceneGallery';
import {normalizeSolar,solarPresets,solarLabels,type SolarPreset} from './solarProfile';
import {ScenePresetsPanel} from './ScenePresetsPanel';
export type RenderQuality='auto'|'performance'|'high';
export type SceneSeason='spring'|'summer'|'autumn'|'winter';
export type ObliqueCamera={renderer?:'raster'|'raytrace';rayRelief?:number;gsdLatitude?:number;contrast?:number;exposure?:number;saturation?:number;lightQuality?:number;ambient?:number;ao?:number;shadow?:number;shadowSoftness?:number;weather?:SceneWeather;weatherIntensity?:number;season?:SceneSeason;weatherSeed?:number;quality?:RenderQuality;liveQuality?:RenderQuality;imagery?:string;imageryOpacity?:number;imageryRoofs?:boolean;imageryBlend?:'normal'|'multiply';tilt:number;azimuth:number;lighting:SolarPreset;fallbackHeight:number;sensor:"none"|"optical"|"pan"|"pixel"|"mono";motion?:number;motionAngle?:number;gsdCm:number;blur:number;haze:number;noise:number;noiseKind:number};
export const defaultObliqueCamera:ObliqueCamera={lightQuality:0,ambient:50,ao:60,shadow:70,shadowSoftness:2,weather:'clear',weatherIntensity:0,season:'summer',weatherSeed:1,tilt:45,azimuth:135,lighting:'day',fallbackHeight:10,quality:'auto',liveQuality:'auto',imagery:'none',imageryOpacity:100,imageryRoofs:false,imageryBlend:'normal',sensor:"none",gsdCm:100,blur:2,haze:8,noise:3,noiseKind:1,motion:0,motionAngle:0,contrast:100,exposure:0,saturation:100};
export function ObliqueControls({camera,onChange,live=false,layers=[],getView}:{camera:ObliqueCamera;onChange:(c:ObliqueCamera)=>void;live?:boolean;layers?:Layer[];getView?:()=>HomeView}){
 const {t}=useTranslation();const [backend,setBackend]=useState<string>('');const [rayAvailable,setRayAvailable]=useState(false);const [availableLighting,setAvailableLighting]=useState(['day','night']);const [tab,setTab]=useState<'camera'|'lighting'|'sensor'|'imagery'|'weather'>('camera');
 const selectedTab=live&&tab==='sensor'?'camera':tab;
 const rasterLayers=layers.filter(l=>l.kind==='raster'&&!l.external_mbtiles);
 const rayEnabled=!live&&camera.renderer==='raytrace';
 const quality=live?(camera.liveQuality??'auto'):(camera.quality??'auto');
 useEffect(()=>{const ctrl=new AbortController();fetch('/tiles3d/capabilities',{signal:ctrl.signal}).then(r=>r.ok?r.json():null).then(v=>{if(!ctrl.signal.aborted){if(typeof v?.renderer==='string')setBackend(v.renderer);setRayAvailable(v?.raytrace?.available===true);if(Array.isArray(v?.lighting))setAvailableLighting(v.lighting.filter((x:unknown)=>typeof x==='string'))}}).catch(()=>{});return()=>ctrl.abort()},[]);
 return <details className="oblique-controls"><summary aria-label={t('Редактор камеры и рендера')} title={t('Редактор камеры и рендера')}><Settings2 size={17} aria-hidden="true"/></summary><div className="oblique-control-menu">
 <div className="scene-editor-heading"><strong>{t('Редактор камеры и рендера')}</strong><button type="button" className="secondary" onClick={()=>onChange({...defaultObliqueCamera})}>{t('Сбросить')}</button></div>
 <div role="group" aria-label={t('Настройки рендера')} className="scene-editor-tabs">
 {(['camera','lighting','weather','imagery',...(!live?['sensor']:[])] as const).map(v=><button type="button" key={v} className="secondary" aria-pressed={selectedTab===v} onClick={()=>setTab(v as typeof tab)}>{t(v==='camera'?'Камера':v==='lighting'?'Освещение':v==='sensor'?'Съёмка':v==='weather'?'Погода':'Подложка')}</button>)}</div>
 {selectedTab==='lighting'&&<>
 <label className="field">{t('Освещение')}<select aria-label={t('Освещение')} value={camera.lighting} onChange={e=>onChange({...camera,lighting:normalizeSolar(e.target.value)})}>{solarPresets.filter(key=>availableLighting.includes(key)||camera.lighting===key).map(key=><option key={key} value={key}>{t(solarLabels[key])}</option>)}</select></label>
 {rayEnabled?<>{([['ambient','Рассеянный свет',100,50],['shadow','Интенсивность теней',100,70],['shadowSoftness','Мягкость теней',8,2],['rayRelief','Микрорельеф материалов',200,100]] as [keyof ObliqueCamera,string,number,number][]).map(([key,title,max,fallback])=><label key={key} className="field">{t(title)} · {Number(camera[key]??fallback)}{key==='rayRelief'?'%':''}<input aria-label={t(title)} type="range" min="0" max={max} value={Number(camera[key]??fallback)} onChange={e=>onChange({...camera,[key]:Number(e.target.value)})}/></label>)}
 <small>{t('Трассировка лучей CPU: PBR-текстуры, мягкие тени, шероховатые отражения и микрорельеф. Высота микрорельефа влияет на вид текстуры, а не на геометрию. Аппаратный RT и полный GI не поддерживаются.')}</small></>:<>
 <label className="field">{t('Качество освещения')}<select aria-label={t('Качество освещения')} value={camera.lightQuality??0} onChange={e=>onChange({...camera,lightQuality:Number(e.target.value)})}>{(['Стандартное','Быстрое','Сбалансированное','Высокое качество'] as const).map((v,i)=><option value={i} key={v}>{t(v)}</option>)}</select></label>
 {live&&(camera.lightQuality??0)===0&&['cloudy','rain','snow'].includes(camera.weather??'clear')&&<><label className="field">{t('Интенсивность теней')} · {camera.shadow??70}<input aria-label={t('Интенсивность теней')} type="range" min="0" max="100" value={camera.shadow??70} onChange={e=>onChange({...camera,shadow:Number(e.target.value)})}/></label><small>{t('Стандартное освещение: только облачные тени.')}</small></>}
 {(camera.lightQuality??0)>0&&<>
 {([['ambient','Рассеянный свет',100,50],...(!live?[['ao','Ambient occlusion',100,60]]:[]),['shadow','Интенсивность теней',100,70],['shadowSoftness','Мягкость теней',8,2]] as [keyof ObliqueCamera,string,number,number][]).map(([key,title,max,fallback])=><label key={key} className="field">{t(title)} · {Number(camera[key]??fallback)}<input aria-label={t(title)} type="range" min="0" max={max} value={Number(camera[key]??fallback)} onChange={e=>onChange({...camera,[key]:Number(e.target.value)})}/></label>)}
 <small>{t(live?'Интерактивные тени и свет окружения. AO доступна в серверном PNG.':'Тени по геометрии, локальная AO и приближённый рассеянный свет; не трассировка глобального света.')}</small></>}</>}
 </>}
 {selectedTab==='camera'&&<>
 {!live&&(rayAvailable||rayEnabled)&&<><label className="checkbox-row"><input type="checkbox" aria-label={t('Трассировка лучей · CPU')} checked={rayEnabled} disabled={!rayAvailable&&!rayEnabled} onChange={e=>onChange({...camera,renderer:e.target.checked?'raytrace':'raster'})}/>{t('Трассировка лучей · CPU')}</label>{rayEnabled&&<small>{t('Экспериментальный CPU PBR-режим. Может быть значительно медленнее; отдельные эффекты GPU не поддерживаются.')}</small>}</>}
 {!live&&<label className="field">{t('Наклон 3D')}<select aria-label={t('Наклон 3D')} value={camera.tilt} onChange={e=>onChange({...camera,tilt:Number(e.target.value)})}>{[0,30,45,60].map(v=><option key={v} value={v}>{v}°</option>)}</select></label>}
 <label className="field">{t('Азимут камеры')}<select aria-label={t('Азимут камеры')} value={camera.azimuth} onChange={e=>onChange({...camera,azimuth:Number(e.target.value)})}>{[0,45,90,135,180,225,270,315].map(v=><option key={v} value={v}>{v}°</option>)}</select></label>
 <label className="field">{t('Оценка высоты слоёв без 3D-стиля, м')}<select aria-label={t('Оценка высоты слоёв без 3D-стиля, м')} value={camera.fallbackHeight} onChange={e=>onChange({...camera,fallbackHeight:Number(e.target.value)})}>{[5,10,15,20,30,50].map(v=><option key={v} value={v}>{v}</option>)}</select></label>
 <label className="field">{t('Качество сглаживания')}<select aria-label={t('Качество сглаживания')} value={quality} onChange={e=>onChange({...camera,[live?'liveQuality':'quality']:e.target.value as RenderQuality})}><option value="auto">{t('Автоматическое')}</option><option value="performance">{t('Производительность')}</option><option value="high">{t('Высокое качество')}</option></select></label>
 </>}
 {selectedTab==='weather'&&<>
 <label className="field">{t('Условия атмосферы')}<select aria-label={t('Условия атмосферы')} value={camera.weather??'clear'} onChange={e=>onChange({...camera,weather:e.target.value as SceneWeather,weatherIntensity:e.target.value==='clear'?0:(camera.weather??'clear')==='clear'?65:camera.weatherIntensity??65})}>{([['clear','Ясно'],['cloudy','Облачно'],['fog','Туман'],['rain','Дождь'],['snow','Снег']] as const).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label>
 {(camera.weather??'clear')!=='clear'&&<label className="field">{t('Интенсивность погоды')} · {camera.weatherIntensity??65}%<input aria-label={t('Интенсивность погоды')} type="range" min="0" max="100" value={camera.weatherIntensity??65} onChange={e=>onChange({...camera,weatherIntensity:Number(e.target.value)})}/></label>}
 <label className="field">{t('Сезон')}<select aria-label={t('Сезон')} value={camera.season??'summer'} onChange={e=>onChange({...camera,season:e.target.value as SceneSeason})}>{([['spring','Весна'],['summer','Лето'],['autumn','Осень'],['winter','Зима']] as const).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label>
 {(camera.weather??'clear')!=='clear'&&<details className="scene-advanced"><summary>{t('Вариант погодной сцены')}</summary><label className="field">{t('Вариант погодной сцены')}<input aria-label={t('Вариант погодной сцены')} type="number" min="0" max="4294967295" value={camera.weatherSeed??1} onChange={e=>{const n=Number(e.target.value);if(Number.isInteger(n)&&n>=0&&n<=4294967295)onChange({...camera,weatherSeed:n})}}/></label></details>}
 <small>{t(live?'Объёмные облака масштабированы к сцене; осадки и тени имитируются.':'Атмосферные эффекты и сезоны имитируются; осадки и облака не являются спутниковыми наблюдениями.')}</small>
 </>}
 {selectedTab==='imagery'&&<>
 <label className="field">{t('Подложка поверхности')}<select aria-label={t('Подложка поверхности')} value={camera.imagery??'none'} onChange={e=>onChange({...camera,imagery:e.target.value})}><option value="none">{t('Без снимка')}</option><option value="auto" disabled={!rasterLayers.length}>{t('Видимые растровые слои')}</option>{camera.imagery&&camera.imagery!=='none'&&camera.imagery!=='auto'&&!rasterLayers.some(l=>l.id===camera.imagery)&&<option value={camera.imagery} disabled>{t('Недоступная подложка')}: {camera.imagery}</option>}{rasterLayers.map(l=><option key={l.id} value={l.id}>{l.title}</option>)}</select></label>
 {(camera.imagery??'none')!=='none'&&<><label className="field">{t('Непрозрачность подложки')} · {camera.imageryOpacity??100}%<input aria-label={t('Непрозрачность подложки')} type="range" min="0" max="100" value={camera.imageryOpacity??100} onChange={e=>onChange({...camera,imageryOpacity:Number(e.target.value)})}/></label>
 <label className="checkbox-row"><input type="checkbox" aria-label={t('Проецировать снимок на крыши')} checked={camera.imageryRoofs??false} onChange={e=>onChange({...camera,imageryRoofs:e.target.checked})}/>{t('Проецировать снимок на крыши')}</label>
 <label className="field">{t('Смешивание подложки')}<select aria-label={t('Смешивание подложки')} value={camera.imageryBlend??'normal'} onChange={e=>onChange({...camera,imageryBlend:e.target.value as 'normal'|'multiply'})}><option value="normal">{t('Обычное')}</option><option value="multiply">{t('Умножение')}</option></select></label></>}
 <small>{t('Подложка сохраняет геопривязку. Сгенерированные здания и растительность остаются условными.')}</small></>}
 {selectedTab==='sensor'&&!live&&<>
 <label className="field">{t('Имитация съёмки')}<select aria-label={t('Имитация съёмки')} value={camera.sensor} onChange={e=>onChange({...camera,sensor:e.target.value as ObliqueCamera['sensor']})}><option value="none">{t('Обычный 3D')}</option><option value="optical">{t('Оптическая цветная')}</option><option value="mono">{t('Чистый монохром')}</option><option value="pan">{t('Панхроматическая')}</option><option value="pixel">{t('Пиксель-арт')}</option></select></label>
 {camera.sensor!=='none'&&camera.sensor!=='mono'&&<>
 <label className="field">{t('Размер пикселя (м/пикс.)')}<select aria-label={t('Размер пикселя (м/пикс.)')} value={camera.gsdCm} onChange={e=>onChange({...camera,gsdCm:Number(e.target.value)})}>{[10,30,70,100,143,200,500,1000].map(v=><option key={v} value={v}>{v/100} {t("м/пикс.")} · {(100/v).toFixed(2)} {t("пикс./м")}</option>)}</select></label>
 <label className="field">{t('Оптическое размытие')} · {camera.blur} px<input aria-label={t('Оптическое размытие')} type="range" min="0" max="8" value={camera.blur} onChange={e=>onChange({...camera,blur:Number(e.target.value)})}/></label>
 <label className="field">{t('Дымка')} · {camera.haze}%<input aria-label={t('Дымка')} type="range" min="0" max="60" value={camera.haze} onChange={e=>onChange({...camera,haze:Number(e.target.value)})}/></label>
 <details className="scene-advanced"><summary>{t('Дополнительные эффекты съёмки')}</summary><div className="scene-editor-content"><label className="field">{t('Тип шума')}<select aria-label={t('Тип шума')} value={camera.noiseKind} onChange={e=>onChange({...camera,noiseKind:Number(e.target.value)})}>{['Нет','Зерно','Фотонный (имитация)','Полосы матрицы'].map((v,i)=><option key={i} value={i}>{t(v)}</option>)}</select></label>
 {camera.noiseKind!==0&&<label className="field">{t('Шум')} · {camera.noise}<input aria-label={t('Шум')} type="range" min="0" max="20" value={camera.noise} onChange={e=>onChange({...camera,noise:Number(e.target.value)})}/></label>}
 <label className="field">{t('Смазывание движения')} · {camera.motion??0} px<input aria-label={t('Смазывание движения')} type="range" min="0" max="8" value={camera.motion??0} onChange={e=>onChange({...camera,motion:Number(e.target.value)})}/></label>
 {(camera.motion??0)>0&&<label className="field">{t('Направление вибрации')} · {camera.motionAngle??0}°<input aria-label={t('Направление вибрации')} type="range" min="0" max="359" value={camera.motionAngle??0} onChange={e=>onChange({...camera,motionAngle:Number(e.target.value)})}/></label>}
 <label className="field">{t('Опорная широта GSD (необязательно)')}<input aria-label={t('Опорная широта GSD (необязательно)')} type="number" min="-85.051129" max="85.051129" step="0.01" value={camera.gsdLatitude??''} placeholder={t('Центр проекта')} onChange={e=>{const v=e.target.value===''?undefined:Number(e.target.value);if(v===undefined||Number.isFinite(v)&&Math.abs(v)<=85.051129)onChange({...camera,gsdLatitude:v})}}/></label></div></details>
 </>}
 {camera.sensor!=='none'&&<>
 {([['contrast','Контраст',0,200,100],['exposure','Экспозиция',-100,100,0],...(['pan','mono'].includes(camera.sensor)?[]:[['saturation','Насыщенность',0,200,100]])] as [keyof ObliqueCamera,string,number,number,number][]).map(([key,title,min,max,fallback])=><label key={key} className="field">{t(title)} · {Number(camera[key]??fallback)}<input aria-label={t(title)} type="range" min={min} max={max} value={Number(camera[key]??fallback)} onChange={e=>onChange({...camera,[key]:Number(e.target.value)})}/></label>)}
 <small>{t(camera.sensor==='mono'?'Монохром сохраняет исходное разрешение PNG и не имитирует оптику.':'Синтетический рендер, не спутниковый снимок. Размер пикселя — наземный GSD на опорной широте; более мелкая выборка не создаёт новых исходных деталей.')}</small></>}
 </>}
 {getView&&<details className="scene-advanced" hidden={selectedTab!=='weather'}><summary>{t('Погодные данные')}</summary><WeatherSource currentView={getView} apply={sample=>onChange({...camera,weather:sample.weather,weatherIntensity:sample.intensity})}/></details>}
 {selectedTab==='camera'&&<><ScenePresetsPanel defaults={defaultObliqueCamera} context={{live,rayAvailable,lighting:availableLighting,imagery:rasterLayers.length>0}} onApply={onChange}/><SceneGallery/></>}
 <small>{live?t('Live 3D · OGC 3D Tiles'):t('Экспериментальные 3D · серверные стили')+(rayEnabled?' · cpu-bvh-raytrace':backend?' · '+backend:'')}</small></div></details>
}

/** Single URL encoding for all supported server render controls. UI-only Live quality never reaches PNG. */
export function obliqueParams(c:ObliqueCamera,layers:string[]):URLSearchParams{
 const q=new URLSearchParams({tilt:String(c.tilt),azimuth:String(c.azimuth),lighting:c.lighting,fallback_height:String(c.fallbackHeight),sensor:c.sensor,gsd_cm:String(c.gsdCm),blur:String(c.blur),haze:String(c.haze),noise:String(c.noise),noise_kind:String(c.noiseKind),layers:layers.join(',')});
 if(c.quality&&c.quality!=='auto')q.set('quality',c.quality);
 if(c.imagery&&c.imagery!=='none'){q.set('imagery',c.imagery);q.set('imagery_opacity',String(c.imageryOpacity??100));q.set('imagery_blend',c.imageryBlend??'normal');if(c.imageryRoofs)q.set('imagery_roofs','true')}
 if(c.renderer==='raytrace'){q.set('renderer','raytrace');q.set('light_quality','0');q.set('shadow',String(c.shadow??70));q.set('shadow_softness',String(c.shadowSoftness??2));q.set('ambient',String(c.ambient??50));q.set('ray_relief',String(c.rayRelief??100))}
 else if(c.lightQuality){q.set('light_quality',String(c.lightQuality));q.set('ambient',String(c.ambient??50));q.set('ao',String(c.ao??60));q.set('shadow',String(c.shadow??70));q.set('shadow_softness',String(c.shadowSoftness??2))}
 if(c.weather&&c.weather!=='clear'){q.set('weather',c.weather);q.set('weather_intensity',String(c.weatherIntensity??65));q.set('weather_seed',String(c.weatherSeed??1))}
 if(c.season&&c.season!=='summer')q.set('season',c.season);
 if(c.gsdLatitude!==undefined)q.set('gsd_latitude',String(c.gsdLatitude));if(c.contrast!==undefined&&c.contrast!==100)q.set('contrast',String(c.contrast));if(c.exposure)q.set('exposure',String(c.exposure));if(c.saturation!==undefined&&c.saturation!==100)q.set('saturation',String(c.saturation));
 if(c.motion){q.set('motion',String(c.motion));q.set('motion_angle',String(c.motionAngle??0))}
 return q;
}

function WeatherSource({currentView,apply}:{currentView:()=>HomeView;apply:(sample:WeatherSample)=>void}){
 const {t}=useTranslation(),[sample,setSample]=useState<WeatherSample|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState(false),[auto,setAuto]=useState(false);
 const active=useRef<AbortController|null>(null),latest=useRef({currentView,apply});latest.current={currentView,apply};
 const load=async()=>{if(active.current)return;const controller=new AbortController();active.current=controller;setBusy(true);setError(false);const timeout=window.setTimeout(()=>controller.abort(),12000);
  try{const weather=await fetchWeather(latest.current.currentView(),controller.signal);if(!controller.signal.aborted){setSample(weather);latest.current.apply(weather);}}
  catch{setError(true)}finally{window.clearTimeout(timeout);if(active.current===controller){active.current=null;setBusy(false)}}
 };
 useEffect(()=>{if(!auto)return;const id=window.setInterval(()=>void load(),15*60*1000);return()=>window.clearInterval(id)},[auto]);
 useEffect(()=>()=>{active.current?.abort();active.current=null},[]);
 return <div className="scene-weather-source"><strong>{t('Погодные данные')}</strong>
 <small>{t('Open-Meteo: бесплатный API только для некоммерческого использования. Передаются координаты центра карты, округлённые до 0,01°.')}</small>
 <button type="button" className="secondary wide" disabled={busy} onClick={()=>void load()}>{t(busy?'Загрузка погоды…':'Получить погоду в центре карты')}</button>
 <label className="checkbox-row"><input aria-label={t('Обновлять каждые 15 минут')} type="checkbox" checked={auto} onChange={e=>{setAuto(e.target.checked);if(e.target.checked)void load()}}/>{t('Обновлять каждые 15 минут')}</label>
 {sample&&<small role="status">{sample.temperature.toFixed(1)} °C · {t('Облачность')} {sample.cloudCover}% · {sample.time} · {sample.lat.toFixed(2)}, {sample.lon.toFixed(2)} · <a href="https://open-meteo.com/" target="_blank" rel="noreferrer">Open-Meteo (CC BY 4.0)</a></small>}
 {error&&<small role="alert">{t('Погода недоступна. Текущие ручные настройки сохранены.')}</small>}
 </div>;
}
