import {useTranslation} from '../i18n';
import {localText,type LocalText} from '../i18n/exportMessages';
import {useEffect,useRef,useState} from 'react';
import {Download,MapPin,Mountain,RefreshCw,X} from 'lucide-react';
import {optionalJson} from '../api';
import {ProjectTerrainPanel} from './ProjectTerrainPanel';
import type {Bounds,HomeView,ProjectDraft} from '../types';
import {toLonLat} from 'ol/proj';
import {HillshadeOptions} from './HillshadeOptions';
import {defaultHillshadeSettings,validHillshadeSettings} from '../hillshadeDomain';
import {download,clampBounds} from '../domain';
import GeoJSON from 'ol/format/GeoJSON';
import VectorSource from 'ol/source/Vector';
import {parsePreviewExtent,type TerrainPreview,type ContourPreview} from '../terrainPreviewDomain';

type Tool='contours'|'spots'|'hillshade'|'slope'|'aspect'|'color_relief'|'tri'|'subset';
type Source={id:string;title:string;target_epsg:number;window_enabled?:boolean};
type TerrainStatus={enabled:boolean;sources:Source[];max_cells:number;max_bytes:number;max_seconds:number;download_only:boolean;tools:Tool[];preview_tools?:Tool[];window?:{supported:boolean;max_source_bytes:number;max_cells:number;resolution_m_min:number;resolution_m_max:number;units:string;tool:string}};
const tools:Record<Tool,{label:string;description:string;vector?:boolean}>={
 contours:{label:'Горизонтали',description:'Изолинии по значениям ЦМР, в метрах. Поле ELEV для подписи; координаты GeoJSON в WGS 84.',vector:true},
 spots:{label:'Вершины и впадины',description:'Локальные экстремумы ЦМР: сравнение окрестности, минимальный перепад и расстояние. ELEV — приблизительная высота поверхности, не геодезическая отметка.',vector:true},
 hillshade:{label:'Отмывка рельефа',description:'Серый геопривязанный растр освещённости рельефа.'},
 slope:{label:'Уклон',description:'Геопривязанный растр уклонов в градусах.'},
 aspect:{label:'Экспозиция склонов',description:'Азимут склонов в градусах от севера; плоские ячейки не имеют экспозиции.'},
 color_relief:{label:'Цветной рельеф',description:'Цветовая шкала по диапазону высот выбранной ЦМР, без абсолютной легенды. NoData прозрачна.'},
 tri:{label:'Расчленённость рельефа (TRI)',description:'Индекс различий высот в окрестности, в метрах.'},
 subset:{label:'Выделенный фрагмент ЦМР',description:'Числовой GeoTIFF в метрах с координатами и NoData. Его можно загрузить в проект для цветного рельефа, отмывки и горизонталей.'}
};
const within=(n:number,min:number,max:number)=>Number.isFinite(n)&&n>=min&&n<=max;
type Props={mapExtent?:()=>Bounds|null;selectedBounds?:Bounds|null;prefix?:string;project?:ProjectDraft|null;canCreate?:boolean;onProjectApply?:(next:ProjectDraft,view?:HomeView)=>Promise<void>;single:boolean;contours:ContourPreview|null;onContours:(value:ContourPreview)=>void;onClearContours:()=>void;onFitContours:()=>void;preview:TerrainPreview|null;opacity:number;onPreview:(value:TerrainPreview)=>void;onOpacity:(value:number)=>void;onClear:()=>void;onFit:()=>void};
export function TerrainPanel({mapExtent,selectedBounds,prefix,project,canCreate=false,onProjectApply,single,contours,onContours,onClearContours,onFitContours,preview,opacity,onPreview,onOpacity,onClear,onFit}:Props){
 const {t:tr,language}=useTranslation();
 const [info,setInfo]=useState<TerrainStatus|null>(null),[loading,setLoading]=useState(true),[error,setError]=useState<LocalText>(''),[dem,setDem]=useState(''),[tool,setTool]=useState<Tool>('contours'),[interval,setInterval]=useState(10),[offset,setOffset]=useState(0),[indexEvery,setIndexEvery]=useState(5),[neighborhood,setNeighborhood]=useState(2),[prominence,setProminence]=useState(2),[spacing,setSpacing]=useState(5),[busy,setBusy]=useState(false),[message,setMessage]=useState('');
 const [windowed,setWindowed]=useState(false),[windowBounds,setWindowBounds]=useState<[string,string,string,string]>(['','','','']),[resolution,setResolution]=useState(30);
 const [shade,setShade]=useState(()=>defaultHillshadeSettings(true));
 const request=useRef<AbortController|null>(null);
 async function refresh(){
  request.current?.abort();const ctrl=new AbortController();request.current=ctrl;setLoading(true);setError('');setMessage('');
  try{const data=await optionalJson<TerrainStatus>('/terrain/status',ctrl.signal);if(ctrl.signal.aborted)return;
   if(!data||!Array.isArray(data.sources)||!Array.isArray(data.tools)||data.download_only!==true){setInfo(null);return;}
   setInfo(data);setDem(old=>data.sources.some(s=>s.id===old)?old:data.sources[0]?.id||'');setTool(old=>data.tools.includes(old)?old:data.tools[0]||'contours');
  }catch{if(!ctrl.signal.aborted)setError('Не удалось получить список ЦМР.');}finally{if(!ctrl.signal.aborted)setLoading(false);}
 }
 useEffect(()=>{void refresh();return()=>request.current?.abort();},[]);
 const selectedSource=info?.sources.find(s=>s.id===dem);
 const canWindow=info?.window?.supported===true&&info.window.units==='metres'&&selectedSource?.window_enabled===true;
 useEffect(()=>{setWindowed(canWindow);if(!canWindow)setTool(old=>old==='subset'?'contours':old);setMessage('');},[dem,canWindow]);
 const activeWindow=canWindow&&windowed;
 const parsedBounds=windowBounds.map(v=>v.trim()===''?NaN:Number(v)) as [number,number,number,number];
 const validWindow=!activeWindow||(within(parsedBounds[0],-180,180)&&within(parsedBounds[2],-180,180)&&parsedBounds[0]<parsedBounds[2]&&within(parsedBounds[1],-80,84)&&within(parsedBounds[3],-80,84)&&parsedBounds[1]<parsedBounds[3]&&within(resolution,info!.window!.resolution_m_min,info!.window!.resolution_m_max));
 function fillWindow(b:Bounds|null|undefined){if(!b)return;const a=toLonLat([b[0],b[1]]),c=toLonLat([b[2],b[3]]);setWindowBounds([a[0],a[1],c[0],c[1]].map(v=>v.toFixed(7)) as [string,string,string,string]);}
 const vector=tools[tool]?.vector===true;
 const valid=!!info?.enabled&&info.sources.some(s=>s.id===dem)&&info.tools.includes(tool)&&
  validWindow&&(tool!=='subset'||activeWindow)&&
  (tool!=='hillshade'||validHillshadeSettings(shade))&&
  (tool!=='contours'||within(interval,1,1000)&&within(offset,-1000,1000)&&Number.isInteger(indexEvery)&&within(indexEvery,2,10))&&
  (tool!=='spots'||within(neighborhood,1,5)&&Number.isInteger(neighborhood)&&within(prominence,.1,1000)&&within(spacing,1,100)&&Number.isInteger(spacing));
 async function derive(showOnMap=false){
  if(!valid||busy||showOnMap&&single)return;request.current?.abort();const ctrl=new AbortController();request.current=ctrl;setBusy(true);setMessage('Сервер рассчитывает данные по ЦМР…');setError('');
  const payload={dem_id:dem,tool,...(activeWindow?{bounds_wgs84:parsedBounds,resolution_m:resolution}:{}),...(tool==='contours'?{interval_m:interval,offset_m:offset,index_every:indexEvery}:tool==='spots'?{neighborhood,prominence_m:prominence,spacing_cells:spacing}:tool==='hillshade'?{hillshade:shade}:{})};
  try{
   const r=await fetch(showOnMap?'/terrain/preview':'/terrain/derive',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),signal:ctrl.signal});
   if(!r.ok){const detail=await r.json().catch(()=>null);throw Error('HTTP '+r.status+(detail?.error?' · '+String(detail.error).slice(0,200):''));}
   const mime=r.headers.get('content-type')||'';
   if(!(vector?mime.includes('application/geo+json'):showOnMap?mime.includes('image/png'):mime.includes('image/tiff')))throw Error('Неверный формат ответа');
   const data=await r.blob();if(!data.size||data.size>info!.max_bytes)throw Error('Размер файла вне лимита');
   if(ctrl.signal.aborted)return;
   if(showOnMap&&tool==='contours'){
    const geojson=JSON.parse(await data.text());
    if(ctrl.signal.aborted)return;
    if(geojson?.type!=='FeatureCollection'||!Array.isArray(geojson.features)||!geojson.features.length)throw Error('Нет горизонталей для выбранного сечения');
    const source=new VectorSource({features:new GeoJSON().readFeatures(geojson,{dataProjection:'EPSG:4326',featureProjection:'EPSG:3857'})});
    const bounds=source.getExtent();const extent=bounds?clampBounds(bounds):null;source.dispose();
    if(!extent)throw Error('Некорректная геометрия горизонталей');
    onContours({geojson,extent,title:info!.sources.find(s=>s.id===dem)?.title??dem,interval,indexEvery});
    setMessage('Горизонтали наложены на карту. Отмывка сохранена.');
   }else if(showOnMap){
    const extent=parsePreviewExtent(r.headers.get('x-map-extent'));if(!extent)throw Error('Некорректная геопривязка результата');
    onPreview({blob:data,extent,title:info!.sources.find(s=>s.id===dem)?.title??dem});setMessage('Отмывка отображена на карте. Настройки проекта не изменены.');
   }else{download(data,dem+'-'+tool+(vector?'.geojson':'.tif'));setMessage('Файл рассчитан и передан на скачивание. Для публикации зарегистрируйте его как источник проекта.');}
  }catch(e){if(!ctrl.signal.aborted){setMessage('');setError({key:'Ошибка расчёта: {detail}',values:{detail:e instanceof Error?e.message:'неизвестно'}});}}finally{if(!ctrl.signal.aborted)setBusy(false);}
 }
 return <div className="export-pane">
  {project&&prefix&&onProjectApply&&<ProjectTerrainPanel prefix={prefix} project={project} canCreate={canCreate} onApply={onProjectApply}/>}
  <details className="inspector-section" open={!project||undefined}><summary>{tr("Дополнительный анализ рельефа")}</summary><div className="export-pane">
  <div className="section-title"><Mountain size={18}/>{" "+tr("Анализ рельефа")}</div>
  {single&&<p className="notice">{tr("Единый PNG показывает зарегистрированные слои рельефа. Для временного наложения результата анализа выберите «Многослойная карта / JSON» в настройках режима карты.")}</p>}
  <p className="small muted">{tr("Расчёт из реальной цифровой модели высот (ЦМР), зарегистрированной администратором. Высоты — в метрах.")}</p>
  {loading?<p className="small muted">{tr("Загрузка списка моделей…")}</p>:!info?.enabled?<div className="notice">{tr("ЦМР не зарегистрированы. Настройте MAP_DEM_CONFIG на сервере. Демо-высоты не генерируются.")}</div>:<>
   <label className="field">{tr("Модель высот")}<select id="terrain-source" value={dem} disabled={busy} onChange={e=>setDem(e.target.value)}>{info.sources.map(s=><option key={s.id} value={s.id}>{s.title} · EPSG:{s.target_epsg}</option>)}</select></label>
   {canWindow&&<details className="inspector-section" open><summary>{tr("Область ЦМР")}</summary><div className="export-pane">
     <label className="checkbox-row"><input id="terrain-window" type="checkbox" checked={windowed} disabled={busy||tool==='subset'} onChange={e=>setWindowed(e.target.checked)}/>{tr("Рассчитывать только выбранную область")}</label>
     {activeWindow&&<><div className="field-action"><button type="button" className="secondary" disabled={busy||!mapExtent?.()} onClick={()=>fillWindow(mapExtent?.())}>{tr("Текущая область карты")}</button>{selectedBounds&&<button type="button" className="secondary" disabled={busy} onClick={()=>fillWindow(selectedBounds)}>{tr("Выделенная область карты")}</button>}</div>
       <div className="field-grid">{['Запад, °','Юг, °','Восток, °','Север, °'].map((label,i)=><label className="field" key={label}>{tr(label)}<input id={'terrain-bound-'+i} type="number" step="any" value={windowBounds[i]} disabled={busy} onChange={e=>setWindowBounds(old=>old.map((v,j)=>j===i?e.target.value:v) as [string,string,string,string])}/></label>)}</div>
       <label className="field">{tr("Размер ячейки, м")}<input id="terrain-resolution" type="number" min={info.window!.resolution_m_min} max={info.window!.resolution_m_max} step="any" value={Number.isFinite(resolution)?resolution:''} disabled={busy} onChange={e=>setResolution(e.target.valueAsNumber)}/></label>
       <p className="small muted">{tr("Сервер проверяет точный размер в выбранной UTM-зоне. Область не уменьшается автоматически; при превышении лимита сократите область или увеличьте размер ячейки.")}</p></>}
   </div></details>}
   <label className="field">{tr("Операция")}<select id="terrain-tool" value={tool} disabled={busy} onChange={e=>{setTool(e.target.value as Tool);if(e.target.value==='subset')setWindowed(true);setMessage('');}}>{info.tools.filter(t=>tools[t]&&(t!=='subset'||canWindow)).map(t=><option key={t} value={t}>{tr(tools[t].label)}</option>)}</select></label>
   <p className="small muted">{tr(tools[tool]?.description??'')}</p>
   {tool==='contours'&&<div className="field-grid"><label className="field">{tr("Сечение, м")}<input type="number" min={1} max={1000} step="any" value={interval} disabled={busy} onChange={e=>setInterval(e.target.valueAsNumber)}/></label><label className="field">{tr("Смещение, м")}<input type="number" min={-1000} max={1000} step="any" value={offset} disabled={busy} onChange={e=>setOffset(e.target.valueAsNumber)}/></label></div>}
   {tool==='contours'&&<label className="field">{tr("Утолщённая каждая N-я")}<input aria-label={tr("Утолщённая каждая N-я")} type="number" min={2} max={10} value={indexEvery} disabled={busy} onChange={e=>setIndexEvery(e.target.valueAsNumber)}/></label>}
   {tool==='spots'&&<><label className="field">{tr("Радиус окрестности, ячеек")}<input type="number" min={1} max={5} value={neighborhood} disabled={busy} onChange={e=>setNeighborhood(e.target.valueAsNumber)}/></label><label className="field">{tr("Минимальный локальный перепад, м")}<input type="number" min={.1} max={1000} step="any" value={prominence} disabled={busy} onChange={e=>setProminence(e.target.valueAsNumber)}/></label><label className="field">{tr("Расстояние между отметками, ячеек")}<input type="number" min={1} max={100} value={spacing} disabled={busy} onChange={e=>setSpacing(e.target.valueAsNumber)}/></label><p className="small muted">{tr("У края и рядом с NoData отметки пропускаются. Это локальный перепад, а не абсолютная топографическая высота вершины.")}</p></>}
   {tool==='hillshade'&&<HillshadeOptions value={shade} onChange={setShade} disabled={busy} derived/>}
   <div className="export-estimate"><span className="eyebrow">{vector?tr("Векторный результат"):tr("Геопривязанный растр")}</span><strong>{vector?'GeoJSON':'GeoTIFF'}</strong><span>{tr(activeWindow?"Выбранная область · до":"Вся выбранная ЦМР · до")+" "}{info.max_cells.toLocaleString(language==='en'?'en-US':'ru-RU')}{" "+tr("ячеек ·")+" "}{Math.round(info.max_bytes/1048576)}{" "+tr("МБ ·")+" "}{info.max_seconds}{" "+tr("с")}</span></div>
   {(tool==='hillshade'||tool==='contours')&&info.preview_tools?.includes(tool)&&<button className="primary wide" disabled={!valid||busy||single} onClick={()=>void derive(true)}><Mountain size={16}/>{busy?tr("Расчёт…"):tool==='contours'?tr("Показать горизонтали на карте"):preview?tr("Обновить отмывку на карте"):tr("Показать рельеф на карте")}</button>}
   <button className={(tool==='hillshade'||tool==='contours')&&info.preview_tools?.includes(tool)?'secondary wide':'primary wide'} disabled={!valid||busy} onClick={()=>void derive()}><Download size={16}/>{busy?tr("Расчёт…"):tr("Рассчитать и скачать")}</button>
   {tool==='subset'&&<p className="small muted">{tr("Скачайте выделенный GeoTIFF и выберите его в «Рельеф проекта из ЦМР», чтобы создать три слоя.")}</p>}
   <p className="small muted">{tr("Файл не меняет слои автоматически. Для публикации нужно зарегистрировать результат на сервере (вектор GeoJSON — поле подписи ELEV; растровый GeoTIFF — GDAL-источник).")}</p>
  </>}
  {contours&&<div className="inspector-section"><div className="section-title">{tr("Горизонтали на карте")}</div><p className="small muted">{contours.title}{" "+tr("· сечение")+" "}{contours.interval}{" "+tr("м · основные")+" "}{contours.interval*contours.indexEvery}{" "+tr("м")}</p><button className="secondary wide" onClick={onFitContours}><MapPin size={15}/>{" "+tr("Перейти к горизонталям")}</button><button className="secondary wide" onClick={onClearContours}><X size={15}/>{" "+tr("Убрать горизонтали")}</button></div>}
  {preview&&<div className="inspector-section"><div className="section-title"><Mountain size={16}/>{" "+tr("Отмывка на карте")}</div><p className="small muted">{preview.title}{" "+tr("· временное наложение")}</p>
   <label className="field">{tr("Интенсивность рельефа")+" "}<input type="range" min={0} max={1} step={.05} value={opacity} onChange={e=>onOpacity(e.target.valueAsNumber)}/><output>{Math.round(opacity*100)}%</output></label>
   <button className="secondary wide" onClick={onFit}><MapPin size={15}/>{" "+tr("Перейти к области ЦМР")}</button>
   <button className="secondary wide" onClick={()=>{onClear();setMessage('');}}><X size={15}/>{" "+tr("Убрать отмывку с карты")}</button>
  </div>}
  <button className="secondary wide" disabled={loading||busy} onClick={()=>void refresh()}><RefreshCw size={15}/>{" "+tr("Обновить источники")}</button>
  {error&&<div className="notice" role="alert">{localText(tr,error,language)}</div>}{message&&<div className="notice" role="status">{tr(message)}</div>}
  </div></details>
 </div>
}
