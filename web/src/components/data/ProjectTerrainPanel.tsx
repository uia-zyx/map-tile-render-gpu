import {useEffect,useRef,useState} from 'react';
import {Database,Mountain,Plus,Upload} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {localText,type LocalText} from '../../i18n/exportMessages';
import {getJson} from '../../api/client';
import {defaultHillshadeSettings,validHillshadeSettings} from '../../domain/style/hillshadeDomain';
import {assetTitle,flatNodes,type AssetRef,type UploadedAsset} from '../../domain/project/projectEditDomain';
import {isDemPath,terrainDraft,terrainHome,type DemAsset} from '../../domain/project/projectTerrainDomain';
import type {BlendMode,HomeView,ProjectDraft} from '../../domain/types';
type Props={prefix:string;project:ProjectDraft;canCreate:boolean;onApply:(next:ProjectDraft,view?:HomeView)=>Promise<void>};
export function ProjectTerrainPanel({prefix,project,canCreate,onApply}:Props){
 const {t,language}=useTranslation();
 const [assets,setAssets]=useState<AssetRef[]>([]),[dem,setDem]=useState(''),[demInfo,setDemInfo]=useState<DemAsset['metadata']|null>(null),[file,setFile]=useState<File|null>(null),[confirmed,setConfirmed]=useState(false),[busy,setBusy]=useState(''),[error,setError]=useState<LocalText>(''),[loading,setLoading]=useState(true);
 const [color,setColor]=useState(true),[shade,setShade]=useState(true),[contours,setContours]=useState(true),[labels,setLabels]=useState(true),[under,setUnder]=useState(true),[interval,setInterval]=useState(10),[shadeSettings,setShadeSettings]=useState(()=>({...defaultHillshadeSettings(),mode:'regular' as const,azimuth:315,altitude:45,scale:1})),[shadeBlend,setShadeBlend]=useState<BlendMode>('soft-light'),[shadeOpacity,setShadeOpacity]=useState(.65);
 const controller=useRef<AbortController|null>(null),fileRef=useRef<HTMLInputElement>(null);
 useEffect(()=>{const ctrl=new AbortController();controller.current=ctrl;setLoading(true);getJson<{assets:AssetRef[]}>(prefix+'/assets',ctrl.signal).then(result=>{if(ctrl.signal.aborted)return;const found=result.assets.filter(a=>isDemPath(a.path));setAssets(found);setDem(old=>found.some(a=>a.path===old)?old:found[0]?.path??'');}).catch(()=>{if(!ctrl.signal.aborted)setError('Не удалось получить ЦМР проекта.')}).finally(()=>{if(!ctrl.signal.aborted)setLoading(false)});return()=>controller.current?.abort();},[prefix]);
 const fileValid=!!file&&/\.tiff?$/i.test(file.name)&&file.size>0&&file.size<=32*1024*1024;
 async function response<T>(url:string,init:RequestInit):Promise<T>{const r=await fetch(url,init);if(!r.ok){const result=await r.json().catch(()=>null);throw Error('HTTP '+r.status+(typeof result?.error==='string'?' · '+result.error.slice(0,250):''));}return r.json();}
 async function upload(){
  if(!fileValid||!file||!confirmed||busy||!canCreate)return;
  controller.current?.abort();const ctrl=new AbortController();controller.current=ctrl;setBusy('Проверяем модель высот…');setError('');
  try{const item=await response<DemAsset>(prefix+'/terrain/dem/import?name='+encodeURIComponent(file.name)+'&units=metres',{method:'POST',headers:{'Content-Type':'application/octet-stream'},body:file,signal:ctrl.signal});if(ctrl.signal.aborted)return;if(!isDemPath(item.path)||item.metadata?.kind!=='dem')throw Error('Сервер не подтвердил ЦМР.');setAssets(all=>[...all.filter(a=>a.path!==item.path),item]);setDem(item.path);setDemInfo(item.metadata);setFile(null);setConfirmed(false);if(fileRef.current)fileRef.current.value='';}
  catch(e){if(!ctrl.signal.aborted)setError({key:'Не удалось загрузить ЦМР: {detail}',values:{detail:e instanceof Error?e.message:'неизвестно'}});}
  finally{if(!ctrl.signal.aborted)setBusy('');}
 }
 const count=Number(color)+Number(shade)+Number(contours),room=flatNodes(project.nodes).length+count+1<=128&&project.sources.length+count<=128;
 const valid=canCreate&&!loading&&assets.some(a=>a.path===dem)&&count>0&&room&&(!contours||Number.isFinite(interval)&&interval>=1&&interval<=1000)&&(!shade||validHillshadeSettings(shadeSettings)&&Number.isFinite(shadeOpacity)&&shadeOpacity>=0&&shadeOpacity<=1);
 async function create(){
  const raw=assets.find(a=>a.path===dem);if(!raw||!valid||busy)return;
  controller.current?.abort();const ctrl=new AbortController();controller.current=ctrl;setError('');
  let preparedColor:UploadedAsset|undefined,preparedContours:UploadedAsset|undefined;
  const derive=(tool:'color_relief'|'contours')=>response<UploadedAsset>(prefix+'/terrain/derive',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({asset_path:dem,tool,...(tool==='contours'?{interval_m:interval,offset_m:0,index_every:5}:{})}),signal:ctrl.signal});
  try{
   if(color){setBusy('Рассчитываем цветной рельеф…');preparedColor=await derive('color_relief');}
   if(ctrl.signal.aborted)return;
   if(contours){setBusy('Строим горизонтали…');preparedContours=await derive('contours');}
   if(ctrl.signal.aborted)return;
   setBusy('Сохраняем слои рельефа…');
   const next=terrainDraft(project,{dem:raw,color:preparedColor,contours:preparedContours},{shade,shadeSettings,shadeBlend,shadeOpacity,under,labels,titles:{group:t('Рельеф из ЦМР'),color:t('Цветной рельеф'),shade:t('Теневой рельеф'),contours:t('Горизонтали')}});
   const bounds=preparedColor?.metadata.kind==='raster'?preparedColor.metadata.bounds_wgs84:demInfo?.bounds_wgs84;
   await onApply(next,terrainHome(bounds));
  }catch(e){if(!ctrl.signal.aborted)setError({key:'Рельеф не сохранён в проекте: {detail}',values:{detail:e instanceof Error?e.message:'неизвестно'}});}
  finally{if(!ctrl.signal.aborted)setBusy('');}
 }
 return <section className="inspector-section project-terrain-panel" aria-label={t('Рельеф проекта из ЦМР')}>
  <div className="section-title"><Mountain size={18}/>{' '+t('Создать рельеф')}</div>
  <p className="small muted">{t('Одна числовая модель высот в метрах. Обычный RGB-снимок не содержит высот.')}</p>
  {!canCreate&&<p className="notice warning">{t('Сначала сохраните изменения проекта.')}</p>}
  {loading?<p className="small muted">{t('Загрузка ЦМР проекта…')}</p>:<label className="field">{t('Модель высот проекта')}<select aria-label={t('Модель высот проекта')} disabled={!!busy||!canCreate} value={dem} onChange={e=>{setDem(e.target.value);setDemInfo(null);}}><option value="">{t('Выберите ЦМР')}</option>{assets.map(a=><option key={a.path} value={a.path}>{assetTitle(a)}</option>)}</select></label>}
  <details className="inspector-section" open={!assets.length||undefined}><summary><Upload size={15}/>{' '+t('Загрузить ЦМР GeoTIFF')}</summary>
   <label className="field">{t('Файл ЦМР')}<input ref={fileRef} type="file" accept=".tif,.tiff" aria-label={t('Файл ЦМР')} disabled={!!busy||!canCreate} onChange={e=>{setFile(e.target.files?.[0]??null);setConfirmed(false);}}/></label>
   <label className="checkbox-row"><input type="checkbox" checked={confirmed} disabled={!!busy||!fileValid||!canCreate} onChange={e=>setConfirmed(e.target.checked)}/>{t('В первом и единственном канале — числовые высоты в метрах')}</label>
   <small className="muted">{t('До 32 МБ и 1 000 000 ячеек; известная система координат. RGB и обычные 8-битные изображения не подходят.')}</small>
   <button className="secondary wide" disabled={!fileValid||!confirmed||!!busy||!canCreate} onClick={()=>void upload()}><Database size={15}/>{' '+t('Добавить модель высот')}</button>
  </details>
  {demInfo&&<span className="tag">{demInfo.width}×{demInfo.height} · EPSG:{demInfo.target_epsg} · {Math.round(demInfo.min_elevation)}–{Math.round(demInfo.max_elevation)} {t('м')}</span>}
  <div className="style-block">
   <label className="checkbox-row"><input type="checkbox" checked={color} disabled={!!busy} onChange={e=>setColor(e.target.checked)}/>{t('Цветной рельеф')}</label>
   <label className="checkbox-row"><input type="checkbox" checked={shade} disabled={!!busy} onChange={e=>setShade(e.target.checked)}/>{t('Теневой рельеф')}</label>
   <label className="checkbox-row"><input type="checkbox" checked={contours} disabled={!!busy} onChange={e=>setContours(e.target.checked)}/>{t('Горизонтали')}</label>
   {contours&&<><label className="field">{t('Сечение горизонталей, м')}<input type="number" aria-label={t('Сечение горизонталей, м')} value={Number.isFinite(interval)?interval:''} min={1} max={1000} step="any" disabled={!!busy} onChange={e=>setInterval(e.target.valueAsNumber)}/></label><label className="checkbox-row"><input type="checkbox" checked={labels} disabled={!!busy} onChange={e=>setLabels(e.target.checked)}/>{t('Подписать высоты горизонталей')}</label></>}
   {shade&&<details className="inspector-section"><summary>{t('Освещение и смешивание')}</summary>
    <div className="field-grid"><label className="field">{t('Азимут света, °')}<input aria-label={t('Азимут света, °')} type="number" min={0} max={360} value={Number.isFinite(shadeSettings.azimuth)?shadeSettings.azimuth:''} disabled={!!busy} onChange={e=>setShadeSettings(s=>({...s,azimuth:e.target.valueAsNumber}))}/></label><label className="field">{t('Высота солнца, °')}<input aria-label={t('Высота солнца, °')} type="number" min={0} max={90} value={Number.isFinite(shadeSettings.altitude)?shadeSettings.altitude:''} disabled={!!busy} onChange={e=>setShadeSettings(s=>({...s,altitude:e.target.valueAsNumber}))}/></label></div>
    <label className="field">{t('Усиление высот')}<input aria-label={t('Усиление высот')} type="number" min={.01} max={100} step={.1} value={Number.isFinite(shadeSettings.z_factor)?shadeSettings.z_factor:''} disabled={!!busy} onChange={e=>setShadeSettings(s=>({...s,z_factor:e.target.valueAsNumber}))}/></label>
    <label className="field">{t('Смешивание теневого рельефа')}<select aria-label={t('Смешивание теневого рельефа')} value={shadeBlend} disabled={!!busy} onChange={e=>setShadeBlend(e.target.value as BlendMode)}><option value="normal">{t('Обычное')}</option><option value="multiply">{t('Умножение')}</option><option value="soft-light">{t('Мягкий свет')}</option></select></label>
    <label className="field">{t('Непрозрачность теневого рельефа')} <input type="range" min={0} max={1} step={.05} value={shadeOpacity} disabled={!!busy} onChange={e=>setShadeOpacity(Number(e.target.value))}/><output>{Math.round(shadeOpacity*100)}%</output></label>
   </details>}
  </div>
  <label className="checkbox-row"><input type="checkbox" checked={under} disabled={!!busy} onChange={e=>setUnder(e.target.checked)}/>{t('Разместить группу под остальными слоями')}</label>
  {!room&&<small className="warning-text">{t('Лимит слоёв или источников проекта.')}</small>}
  <button className="primary wide" disabled={!valid||!!busy} onClick={()=>void create()}><Plus size={16}/>{' '+t('Создать рельеф и сохранить')}</button>
  {busy&&<div className="notice" role="status">{t(busy)}</div>}
  {error&&<div className="notice warning" role="alert">{localText(t,error,language)}</div>}
  <small className="muted">{t('Результат — слои в проекте, общие для PNG, WMS и экспорта. Исходная ЦМР не копируется для каждого слоя.')}</small>
 </section>;
}
