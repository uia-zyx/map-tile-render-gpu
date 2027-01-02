import {useEffect,useState} from 'react';
import type {HomeView} from '../../domain/types';
import {useTranslation} from '../../i18n';
import type {ObliqueCamera} from './ObliqueControls';
import './cameraShootingControls.css';
type Props={camera:ObliqueCamera;onChange:(value:ObliqueCamera)=>void;live?:boolean;view?:HomeView};
export const cameraTilts=[0,30,45,60] as const;
export const cameraDirections=[0,45,90,135,180,225,270,315] as const;
export const cameraTiltRange={min:0,max:60,step:1} as const;
export const cameraBearingRange={min:0,max:359,step:1} as const;
/** Server azimuth describes the camera's position, not the heading of its sightline. */
export const cameraLookBearing=(azimuth:number)=>(azimuth+180)%360;
export const cameraAzimuthForBearing=(bearing:number)=>(bearing+180)%360;
export function parseCameraAngle(raw:string,min:number,max:number):number|null{
 const value=Number(raw);return /^\d+$/.test(raw)&&Number.isInteger(value)&&value>=min&&value<=max?value:null;
}
const tiltNames=['Строго сверху','Небольшой наклон','Объёмный вид','Сильный наклон'];
const directions=['Север','Северо-восток','Восток','Юго-восток','Юг','Юго-запад','Запад','Северо-запад'];
const shortDirections=['С','СВ','В','ЮВ','Ю','ЮЗ','З','СЗ'];
export function groundPixelAtZoom(z:number,latitude:number){
 return 2*20037508.342789244/(256*2**z)*Math.cos(latitude*Math.PI/180);
}
export const sensorPresets={
 clean:{sensor:'none',gsdCm:10,blur:0,haze:0,noise:0,noiseKind:0,motion:0,motionAngle:0,contrast:100,exposure:0,saturation:100,gamma:100,shadows:0,highlights:0},
 optical:{sensor:'optical',gsdCm:70,blur:1,haze:5,noise:2,noiseKind:2,motion:0,motionAngle:0,contrast:105,exposure:0,saturation:90,gamma:100,shadows:0,highlights:0},
 mono:{sensor:'mono',gsdCm:10,blur:0,haze:0,noise:0,noiseKind:0,motion:0,motionAngle:0,contrast:100,exposure:0,saturation:100,gamma:100,shadows:0,highlights:0},
 pan:{sensor:'pan',gsdCm:70,blur:1,haze:5,noise:2,noiseKind:2,motion:0,motionAngle:0,contrast:105,exposure:0,saturation:100,gamma:100,shadows:0,highlights:0},
 weak:{sensor:'optical',gsdCm:70,blur:2,haze:8,noise:12,noiseKind:2,motion:2,motionAngle:0,contrast:120,exposure:-70,saturation:75,gamma:100,shadows:0,highlights:0},
 nightFilm:{sensor:'optical',gsdCm:70,blur:1,haze:0,noise:20,noiseKind:1,motion:0,motionAngle:0,contrast:110,exposure:-80,saturation:70,gamma:85,shadows:-40,highlights:0,lighting:'night',blenderLight:'preset',sunAzimuth:undefined,sunElevation:undefined},
} satisfies Record<string,Partial<ObliqueCamera>>;
export function applySensorPreset(c:ObliqueCamera,preset:keyof typeof sensorPresets):ObliqueCamera{
 return {...c,...sensorPresets[preset]};
}
function ExactCameraAngle({title,value,min,max,onChange,disabled=false}:{title:string;value:number;min:number;max:number;onChange:(value:number)=>void;disabled?:boolean}){
 const {t}=useTranslation();const [draft,setDraft]=useState(String(value));
 useEffect(()=>setDraft(String(value)),[value]);
 const parsed=parseCameraAngle(draft,min,max);
 const commit=()=>{if(parsed===null){setDraft(String(value));return;}if(parsed!==value)onChange(parsed);};
 return <div className="camera-exact-angle">
  <label className="field">{title} <output>{value}°</output><input aria-label={title} type="range" min={min} max={max} step="1" value={value} disabled={disabled} onChange={e=>onChange(Number(e.target.value))}/></label>
  <label className="field">{t('Точно, °')}<input aria-label={title+' · '+t('Точно, °')} type="number" inputMode="numeric" min={min} max={max} step="1" value={draft} disabled={disabled} aria-invalid={parsed===null} onChange={e=>setDraft(e.target.value)} onBlur={commit} onKeyDown={e=>{if(e.key==='Enter'){e.preventDefault();e.currentTarget.blur();}else if(e.key==='Escape'){setDraft(String(value));}}}/></label>
 </div>;
}
export function CameraAngles({camera,onChange,live}:Props){
 const {t,language}=useTranslation();
 const bearing=cameraLookBearing(camera.azimuth);
 const angle=camera.tilt*Math.PI/180,az=bearing*Math.PI/180;
 const disabled=!live&&camera.tilt===0;
 const tipX=76+49*Math.sin(angle),tipY=70-49*Math.cos(angle);
 const compassX=65+30*Math.sin(az),compassY=52-30*Math.cos(az);
 return <section className="camera-shooting-panel">
  <strong>{t('Положение камеры')}</strong>
  {!live&&<><svg className="camera-shooting-diagram" role="img" aria-label={t('Схема наклона камеры')} viewBox="0 0 152 94">
   <path d="M12 70H140" stroke="currentColor" opacity=".65"/><path d="M76 70V12" stroke="currentColor" strokeDasharray="3 3" opacity=".55"/>
   <path d="M43 70V55H61V70M87 70V47H103V70" stroke="currentColor" fill="none" opacity=".65"/>
   <path d={`M76 70L${tipX} ${tipY}`} stroke="var(--accent,#3497ef)" strokeWidth="2.5"/><circle cx={tipX} cy={tipY} r="5" fill="var(--accent,#3497ef)"/>
   <path d={`M76 46 A24 24 0 0 1 ${76+24*Math.sin(angle)} ${70-24*Math.cos(angle)}`} fill="none" stroke="var(--accent,#3497ef)" strokeWidth="1.5"/>
   <text x="10" y="12" fontSize="10" fill="currentColor">{t('Вид сбоку')}</text><text x="10" y="86" fontSize="10" fill="currentColor">{t('Поверхность')}</text><text x="111" y="15" fontSize="11" fill="currentColor">{camera.tilt}°</text>
  </svg>
  <ExactCameraAngle title={t('Угол съёмки от вертикали')} value={camera.tilt} min={cameraTiltRange.min} max={cameraTiltRange.max} onChange={tilt=>onChange({...camera,tilt})}/>
  <div className="camera-angle-options" role="group" aria-label={t('Угол наклона камеры')}>{cameraTilts.map((v,i)=><button type="button" className="secondary" key={v} title={t(tiltNames[i])} aria-pressed={camera.tilt===v} onClick={()=>onChange({...camera,tilt:v})}><b>{v}°</b><span>{t(tiltNames[i])}</span></button>)}</div>
  <small>{t('Угол от вертикали (off-nadir) задаётся от 0° до 60° с шагом 1°. 0° — строго сверху; увеличение угла открывает боковые стороны зданий. Карта остаётся ориентированной на север.')}</small></>}
  <div className="camera-compass-row">
   <svg className="camera-compass" role="img" aria-label={t('Схема направления взгляда')} viewBox="0 0 130 104">
    <circle cx="65" cy="52" r="30" fill="none" stroke="currentColor" opacity=".5"/><path d="M65 20V84M33 52H97" stroke="currentColor" opacity=".2"/>
    <path d={`M65 52L${compassX} ${compassY}`} stroke="var(--accent,#3497ef)" strokeWidth="3" opacity={!live&&camera.tilt===0?.35:1}/><circle cx={compassX} cy={compassY} r="4" fill="var(--accent,#3497ef)"/>
    {[[65,15,0],[108,55,2],[65,97,4],[22,55,6]].map(([x,y,i])=><text key={i} x={x} y={y} textAnchor="middle" fontSize="10" fill="currentColor">{language==='ru'?shortDirections[i]:['N','NE','E','SE','S','SW','W','NW'][i]}</text>)}
   </svg>
   <div><strong>{t('Направление взгляда')}</strong><p>{bearing}° · {t(directions[Math.round(bearing/45)%8])}</p><small>{t('Камера находится с противоположной стороны: {azimuth}°.',{azimuth:camera.azimuth})}</small></div>
  </div>
  <ExactCameraAngle title={t('Направление взгляда')} value={bearing} min={cameraBearingRange.min} max={cameraBearingRange.max} disabled={disabled} onChange={value=>onChange({...camera,azimuth:cameraAzimuthForBearing(value)})}/>
  <div className="camera-direction-options" role="group" aria-label={t('Быстрый выбор направления взгляда')}>{cameraDirections.map((v,i)=><button type="button" className="secondary" key={v} title={t(directions[i])} aria-label={t(directions[i])+' '+v+'°'} disabled={disabled} aria-pressed={bearing===v} onClick={()=>onChange({...camera,azimuth:cameraAzimuthForBearing(v)})}>{language==='ru'?shortDirections[i]:['N','NE','E','SE','S','SW','W','NW'][i]} <span>{v}°</span></button>)}</div>
  <small>{t(live?'Направление взгляда перемещает камеру по кругу. Наклон в Live 3D меняется мышью или жестом.':'Направление взгляда измеряется по часовой стрелке от севера: 0° — на север, 90° — на восток. При съёмке строго сверху (0°) направление не влияет на изображение.')}</small>
  <small>{t(live?'Live 3D использует перспективную камеру и интерактивное вращение.':'PNG использует геопривязанную ортографическую проекцию, а не физическую перспективу спутника. Высота и фокусное расстояние объектива здесь не задаются.')}</small>
 </section>;
}
const profileLabels:Record<keyof typeof sensorPresets,string>={clean:'Без имитации',optical:'Оптическая',mono:'Чистый ЧБ',pan:'Панхроматическая',weak:'Слабый сигнал',nightFilm:'Тёмная ночь · плёнка'};
export function ShootingSettings({camera,onChange,view}:Props){
 const {t}=useTranslation();
 const optics=!['none','mono'].includes(camera.sensor);
 const source=view&&groundPixelAtZoom(Math.floor(view.zoom),camera.gsdLatitude??view.lat);
 const selectedPreset=(Object.keys(sensorPresets) as (keyof typeof sensorPresets)[]).find(k=>Object.entries(sensorPresets[k]).every(([key,v])=>v===undefined?camera[key as keyof ObliqueCamera]===undefined:(camera[key as keyof ObliqueCamera]??(key==='gamma'?100:0))===v));
 const slider=(key:'blur'|'haze'|'noise'|'motion'|'motionAngle'|'contrast'|'exposure'|'saturation'|'shadows'|'highlights',title:string,min:number,max:number,defaultValue:number,unit:string,help:string)=>{const v=camera[key]??defaultValue;return <label key={key} className="field camera-slider">{title} <output>{v}{unit}</output><input aria-label={title} type="range" min={min} max={max} value={v} onChange={e=>onChange({...camera,[key]:Number(e.target.value)})}/><small>{t(help)}</small></label>};
 return <section className="camera-shooting-panel">
  <strong>{t('Профиль съёмки')}</strong>
  <div className="camera-shooting-presets" role="group" aria-label={t('Готовые профили съёмки')}>{(Object.keys(sensorPresets) as (keyof typeof sensorPresets)[]).map(k=><button type="button" className="secondary" key={k} aria-pressed={selectedPreset===k} onClick={()=>onChange(applySensorPreset(camera,k))}>{t(profileLabels[k])}</button>)}</div>
  <small>{t('Профили не меняют геометрию, сезон и угол съёмки. «Тёмная ночь · плёнка» также выбирает ночное освещение без солнца, затемняет средние тона и включает сильное синтетическое зерно.')}</small>
  <label className="field">{t('Имитация съёмки')}<select aria-label={t('Имитация съёмки')} value={camera.sensor} onChange={e=>onChange({...camera,sensor:e.target.value as ObliqueCamera['sensor']})}>{Object.entries({none:'Обычный 3D',optical:'Оптическая цветная',mono:'Чистый монохром',pan:'Панхроматическая',pixel:'Пиксель-арт'}).map(([v,n])=><option key={v} value={v}>{t(n)}</option>)}</select></label>
  {camera.sensor==='none'&&<small>{t('Обработка сенсора отключена: рендер без размытия, матричного шума, цветовой коррекции и имитации GSD.')}</small>}
  {optics&&<>
   <strong>{t('Разрешение и оптика')}</strong>
   <label className="field camera-slider">{t('Размер пикселя (м/пикс.)')} <output>{(camera.gsdCm/100).toFixed(2)} {t('м/пикс.')}</output><input aria-label={t('Размер пикселя (м/пикс.)')} type="range" min="10" max="1000" step="1" value={camera.gsdCm} onChange={e=>onChange({...camera,gsdCm:Number(e.target.value)})}/></label>
   <div className="camera-gsd-presets" role="group" aria-label={t('Быстрый выбор GSD')}>{[10,30,50,70,100,143,200,500,1000].map(v=><button className="secondary" type="button" key={v} aria-pressed={camera.gsdCm===v} onClick={()=>onChange({...camera,gsdCm:v})}>{v/100} {t('м')}</button>)}</div>
   <small>{t('GSD: участок земли, соответствующий одному пикселю. 0,7 м/пикс. означает примерно 6 пикселей на 4-метровый автомобиль, если исходное разрешение позволяет.')}</small>
   {source!==undefined&&Number.isFinite(source)&&<small>{t('Ориентировочный шаг растра на текущем масштабе и широте: {source} м/пикс. Фактический GSD показывается после рендера.',{source:source.toFixed(2)})}{source>camera.gsdCm/100&&' '+t('Запрошенный GSD меньше расчётного шага: новых деталей не появится.')}</small>}
   {slider('blur','Оптическое размытие',0,8,0,' px','Радиус размытия в пикселях исходного рендера. 0 сохраняет резкость.')}
   {slider('haze','Дымка',0,60,0,'%','Смешивает цвет пикселей с серо-голубым оттенком. Это обработка кадра, не объёмный туман.')}
   <strong>{t('Шум и смаз движения')}</strong>
   <label className="field">{t('Тип шума')}<select aria-label={t('Тип шума')} value={camera.noiseKind} onChange={e=>onChange({...camera,noiseKind:Number(e.target.value)})}>{['Нет','Зерно','Фотонный (имитация)','Полосы матрицы'].map((v,i)=><option key={i} value={i}>{t(v)}</option>)}</select></label>
   {camera.noiseKind!==0&&slider('noise','Шум',0,20,0,'','Амплитуда случайного изменения яркости пикселя. Синтетический шум не является измеренным ISO.')}
   {slider('motion','Смазывание движения',0,8,0,' px','Смаз вдоль выбранного направления. Значение — радиус в пикселях.')}
   {(camera.motion??0)>0&&slider('motionAngle','Направление вибрации',0,359,0,'°','0° — горизонтальный смаз, 90° — вертикальный.')}
   <details className="scene-advanced"><summary>{t('Дополнительные эффекты съёмки')}</summary><label className="field">{t('Опорная широта GSD (необязательно)')}<input aria-label={t('Опорная широта GSD (необязательно)')} type="number" min="-85.051129" max="85.051129" step="0.01" value={camera.gsdLatitude??''} placeholder={t('Центр проекта')} onChange={e=>{const v=e.target.value===''?undefined:Number(e.target.value);if(v===undefined||Number.isFinite(v)&&Math.abs(v)<=85.051129)onChange({...camera,gsdLatitude:v})}}/></label><small>{t('Широта учитывает масштаб проекции EPSG:3857. По умолчанию используется широта центра проекта.')}</small></details>
  </>}
  {camera.sensor!=='none'&&<>
   <strong>{t('Тоновая коррекция')}</strong>
   {slider('contrast','Контраст',0,200,100,'%','100% — без коррекции. Контраст меняет яркость вокруг среднего серого; выше 100% тёмные участки темнеют, светлые светлеют.')}
   {slider('exposure','Экспозиция',-100,100,0,'','−100 уменьшает линейную яркость вдвое, +100 удваивает её. 0 — без коррекции. Не физическая выдержка.')}
   {!['pan','mono'].includes(camera.sensor)&&slider('saturation','Насыщенность',0,200,100,'%','0% — серые тона, 100% — исходный цвет; больше 100% усиливает цвет.')}
   <label className="field camera-slider">{t('Гамма')} <output>{((camera.gamma??100)/100).toFixed(2)}</output><input aria-label={t('Гамма')} type="range" min="50" max="200" value={camera.gamma??100} onChange={e=>onChange({...camera,gamma:Number(e.target.value)})}/><small>{t('Меняет средние тона: выше 1 делает их светлее, ниже 1 — темнее. Чёрная и белая точки остаются на месте.')}</small></label>
   {slider('shadows','Тени кадра',-100,100,0,'','Поднимает или затемняет преимущественно тёмные и средние участки кадра, не изменяя геометрические тени.')}
   {slider('highlights','Светлые участки',-100,100,0,'','Поднимает или приглушает преимущественно яркие участки кадра. Не восстанавливает детали, уже потерянные при рендере.')}
   <button type="button" className="secondary wide" onClick={()=>onChange({...camera,contrast:100,exposure:0,saturation:100,gamma:100,shadows:0,highlights:0})}>{t('Сбросить тоновую коррекцию')}</button>

   <small>{t(camera.sensor==='mono'?'Монохром сохраняет исходное разрешение PNG и не имитирует оптику.':'Синтетический рендер, не спутниковый снимок. Фактическое разрешение зависит от исходных данных и масштаба карты.')}</small>
  </>}
 </section>;
}
