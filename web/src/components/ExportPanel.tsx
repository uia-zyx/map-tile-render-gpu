import {useTranslation} from '../i18n';
import {localText,serverDiagnostic,type LocalText} from '../i18n/exportMessages';
import {useEffect,useMemo,useRef,useState} from 'react';
import {Download,FileJson,Image,SquareDashed,LocateFixed,Layers3,X} from 'lucide-react';
import type {Bounds,ExportCaps,Layer,Renderer} from '../types';
import {clamp,download,layerAtZoom,wmsScaleDenominator,scaleIncludes,exportPart,tileCount,tileRange,tileUrl,validBounds,validCaps,wmsPlan,wmsFailureMessage,wmsSizeValid,parseWmsLimits,WMS_LEGACY_LIMITS,type WmsLimits} from '../domain';
import {optionalJson,postJson} from '../api';
import {familyNames,familyProjections,projectionChoice,geographicBounds,parseProjectionRegistry,projectedWmsRequest,parseProjectedWmsPlan,type ProjectionFamily,type ProjectionRecord,type ProjectedWmsPlan,type WmsVersion} from '../projectionDomain';
import {SheetPanel} from './SheetPanel';
import {pngDimensions} from '../sheetDomain';
import {applyWmsShared,compositeIsDraft,compositeTileUrl,sharedLayerLimit,type SharedComposite} from '../sharedComposite';
type Props={single:boolean;shared?:SharedComposite|null;prefix?:string;layers:Layer[];renderer:Renderer;paper:boolean;zoom:number;bounds:Bounds|null;selecting:boolean;onBounds:(b:Bounds|null)=>void;selectRegion:()=>void;viewRegion:()=>void};
export function ExportPanel(p:Props){
 const {t:tr,language}=useTranslation();
 const [format,setFormat]=useState<'sheet'|'technical'>('sheet');
 const [coords,setCoords]=useState<string[]>(['','','','']),[w,setW]=useState(1024),[h,setH]=useState(768),[caps,setCaps]=useState<ExportCaps|null>(null),[busy,setBusy]=useState(false),[status,setStatus]=useState<LocalText>(''),[group,setGroup]=useState(0),[part,setPart]=useState(0);
 const [wmsLimits,setWmsLimits]=useState<WmsLimits>(WMS_LEGACY_LIMITS),[wmsChecking,setWmsChecking]=useState(true);
 const [projections,setProjections]=useState<ProjectionRecord[]>([]),[projectionFamily,setProjectionFamily]=useState<ProjectionFamily>('mercator'),[targetCrs,setTargetCrs]=useState(''),[version,setVersion]=useState<WmsVersion>('1.1.1');
 const [projectedPlan,setProjectedPlan]=useState<{signature:string;value:ProjectedWmsPlan}|null>(null),[projectionBusy,setProjectionBusy]=useState(false);
 const wmsRequest=useRef<AbortController|null>(null),projectionRequest=useRef<AbortController|null>(null),sizeTouched=useRef(false),projectionSignatureRef=useRef('');
 useEffect(()=>{setCoords(p.bounds?p.bounds.map(String):['','','','']);if(p.bounds&&!sizeTouched.current){const ratio=(p.bounds[2]-p.bounds[0])/(p.bounds[3]-p.bounds[1]);setW(ratio>=1?1024:clamp(Math.round(1024*ratio),1,2048));setH(ratio>=1?clamp(Math.round(1024/ratio),1,2048):1024);}setPart(0);},[p.bounds]);
 useEffect(()=>{const ctrl=new AbortController();optionalJson<unknown>((p.prefix??'')+'/exports/xyz/capabilities',ctrl.signal).then(v=>setCaps(validCaps(v)?v:null)).catch(()=>setCaps(null));return()=>ctrl.abort();},[p.prefix]);
 useEffect(()=>{
  const ctrl=new AbortController();setWmsChecking(true);setWmsLimits(WMS_LEGACY_LIMITS);setProjections([]);setProjectionFamily('mercator');setTargetCrs('');setProjectedPlan(null);
  optionalJson<unknown>((p.prefix??'')+'/wms/capabilities',ctrl.signal).then(raw=>{if(!ctrl.signal.aborted)setWmsLimits(parseWmsLimits(raw)??WMS_LEGACY_LIMITS);}).catch(()=>{}).finally(()=>{if(!ctrl.signal.aborted)setWmsChecking(false);});
  optionalJson<unknown>((p.prefix??'')+'/wms/projections',ctrl.signal).then(raw=>{if(!ctrl.signal.aborted)setProjections(parseProjectionRegistry(raw));}).catch(()=>{});
  return()=>{ctrl.abort();wmsRequest.current?.abort();wmsRequest.current=null;projectionRequest.current?.abort();projectionRequest.current=null;};
 },[p.prefix]);
 const blocked=p.single&&(!p.shared||compositeIsDraft(p.shared)||p.shared.layers.length>32);
 const active=p.layers.filter(l=>l.visible&&l.opacity>0),xyz=p.single?active:active.filter(l=>layerAtZoom(l,p.zoom)),valid=validBounds(p.bounds),range=valid?tileRange(p.bounds!,p.zoom):null,count=range?tileCount(range):0;
 const exportLimit=caps?(p.single?sharedLayerLimit(caps.max_shared_layers):caps.max_layers):0;
 // Shared export is one composition; splitting its layer list would change placement.
 const groups=caps&&!p.single?Math.max(1,Math.ceil(xyz.length/exportLimit)):1,idx=Math.min(group,groups-1),chosen=caps?(p.single?(xyz.length<=exportLimit?xyz:[]):xyz.slice(idx*exportLimit,(idx+1)*exportLimit)):[];
 const partition=useMemo(()=>caps&&range&&chosen.length?exportPart(range,chosen.length,caps.max_tiles,part):null,[caps,range?.x_min,range?.x_max,range?.y_min,range?.y_max,chosen.length,part]);
 function editCoord(i:number,value:string){const next=[...coords];next[i]=value;setCoords(next);}
 function applyCoords(){const b=coords.map(Number);if(coords.some(v=>!v.trim())||!validBounds(b)){setStatus('Укажите корректные границы EPSG:3857');return;}p.onBounds(b);setStatus('Область обновлена.');}
 const projected=projectionFamily!=='mercator',geo=geographicBounds(p.bounds),wms=projected?null:wmsPlan(p.bounds,w,h,active.length,wmsLimits),wmsSizeOk=wmsSizeValid(w,h,wmsLimits),largeWms=Math.max(w,h)>wmsLimits.small_max_dim;
 const availableFamilies=(Object.keys(familyNames) as ProjectionFamily[]).filter(f=>f==='mercator'||wmsLimits.large_native_resolution&&projections.some(q=>q.family===f));
 const zoneChoices=familyProjections(projections,projectionFamily),selectedZone=zoneChoices.find(q=>q.crs===targetCrs);
 const projRequest=projectedWmsRequest(p.bounds,w,h,version,projectionFamily,targetCrs,projections,wmsLimits,active.length),projSignature=projRequest?JSON.stringify(projRequest):'';
 const readyProjection=projectedPlan?.signature===projSignature?projectedPlan.value:null;
 const projBudget=!!readyProjection&&active.length>=1&&active.length<=wmsLimits.max_layers&&readyProjection.tile_count*active.length<=wmsLimits.max_layer_tiles;
 const renderReady=projected?projBudget:!!wms;
 useEffect(()=>{
  if(projectionSignatureRef.current===projSignature)return;
  projectionSignatureRef.current=projSignature;
  projectionRequest.current?.abort();projectionRequest.current=null;setProjectionBusy(false);setProjectedPlan(null);
 },[projSignature]);
 function chooseProjection(f:ProjectionFamily){setProjectionFamily(f);setTargetCrs('');setStatus('');}
 function cancelProjection(){projectionRequest.current?.abort();projectionRequest.current=null;setProjectionBusy(false);setStatus('Проверка зоны отменена.');}
 async function checkProjection(){
  if(!projRequest||busy||projectionBusy)return;const ctrl=new AbortController();projectionRequest.current=ctrl;setProjectionBusy(true);setProjectedPlan(null);setStatus('Сервер рассчитывает границы в выбранной зоне…');
  try{const raw=await postJson<unknown>((p.prefix??'')+'/wms/plan',projRequest,ctrl.signal);if(ctrl.signal.aborted||projectionRequest.current!==ctrl)return;
   const verified=parseProjectedWmsPlan(raw,projRequest,projections,wmsLimits);if(!verified)throw Error('Сервер вернул несогласованные границы, оси CRS или лимиты.');
   setProjectedPlan({signature:projSignature,value:verified});setStatus('Зона и BBOX подтверждены сервером.');
  }catch(e){if(!ctrl.signal.aborted&&projectionRequest.current===ctrl)setStatus({key:'Не удалось подтвердить зону: {detail}',values:{detail:e instanceof Error?e.message:'ошибка'}});}
  finally{if(projectionRequest.current===ctrl){projectionRequest.current=null;setProjectionBusy(false);}}
 }
 function cancelWms(){wmsRequest.current?.abort();wmsRequest.current=null;setBusy(false);setStatus('Ожидание файла отменено. Сервер может закончить уже начатую отрисовку.');}
 async function exportWms(){
  if(blocked||!renderReady||!p.bounds||busy||projectionBusy)return;
  const ctrl=new AbortController(),width=w,height=h,bbox=projected?readyProjection!.wms_bbox.slice():[...p.bounds],ids=active.map(l=>l.id),crs=projected?readyProjection!.crs:'EPSG:3857';
  wmsRequest.current=ctrl;setBusy(true);setStatus({key:'Сервер формирует один PNG {width} × {height} px. Большая карта может занять несколько минут.',values:{width,height}});
  const q=new URLSearchParams({SERVICE:'WMS',VERSION:version,REQUEST:'GetMap',[version==='1.3.0'?'CRS':'SRS']:crs,BBOX:bbox.join(','),WIDTH:String(width),HEIGHT:String(height),LAYERS:ids.join(','),STYLES:'',FORMAT:'image/png',TRANSPARENT:p.paper?'FALSE':'TRUE'});
  if(p.paper)q.set('BGCOLOR','0xF4EDDD');if(p.renderer!=='auto')q.set('renderer',p.renderer);if(p.shared)applyWmsShared(q,p.shared);
  try{
   const r=await fetch((p.prefix??'')+'/wms?'+q,{signal:ctrl.signal});
   if(!r.ok)throw Error(wmsFailureMessage(r.status,await r.text()));
   if(!r.headers.get('content-type')?.includes('image/png'))throw Error('Сервер не вернул PNG.');
   const blob=await r.blob();if(ctrl.signal.aborted||wmsRequest.current!==ctrl)return;
   const dimensions=pngDimensions(new Uint8Array(await blob.slice(0,24).arrayBuffer()));
   if(dimensions?.[0]!==width||dimensions?.[1]!==height)throw Error('Размер PNG не совпадает с запрошенными шириной и высотой.');
   if(ctrl.signal.aborted||wmsRequest.current!==ctrl)return;
   download(blob,'map-wms-'+width+'x'+height+'.png');setStatus({key:'Получен один WMS PNG {width} × {height} px. Файл передан на скачивание.',values:{width,height}});
  }catch(e){if(!ctrl.signal.aborted&&wmsRequest.current===ctrl)setStatus({key:'Не удалось сформировать PNG: {detail}',values:{detail:e instanceof Error?e.message:'ошибка'}});}
  finally{if(wmsRequest.current===ctrl){wmsRequest.current=null;setBusy(false);}}
 }
 function plan(){if(busy||blocked||!range||!xyz.length)return;const composite=p.shared?{format:'xyz-composite-plan-v1',crs:'EPSG:3857',bbox:p.bounds,zoom:p.zoom,tile_size:256,tile_range:range,tiles:count,shared_declutter:p.shared,url:compositeTileUrl(p.shared,p.renderer,p.prefix,true),note:tr('План общего PNG, изображения не включены.')}:null;download(new Blob([JSON.stringify(composite??{format:'xyz-render-plan-v1',crs:'EPSG:3857',bbox:p.bounds,zoom:p.zoom,tile_size:256,tile_range:range,tiles_per_layer:count,layers:xyz.map(l=>({id:l.id,title:l.title,opacity:l.opacity,url:tileUrl(l,p.renderer,true,p.prefix)})),note:tr('План описывает запросы, тайлы не включены.')},null,2)],{type:'application/json'}),'xyz-plan-z'+p.zoom+'.json');setStatus('План XYZ передан на скачивание; изображения не рендерились.');}
 function zip(){
  if(busy||blocked||!caps||!partition||!chosen.length||p.shared&&!caps.shared_composite)return;
  const request={zoom:p.zoom,tile_range:partition.range,...(partition.parts===1?{bbox:p.bounds}:{}),layers:p.shared?p.shared.layers.map(id=>({id})):chosen.map(l=>({id:l.id,style:l.override??null,opacity:l.opacity})),renderer:p.renderer,...(p.shared?{shared_declutter:{buffer:p.shared.buffer,priorities:p.shared.priorities}}:{})};
  const form=document.createElement('form');form.method='POST';form.action=(p.prefix??'')+'/exports/xyz/download';form.target='_blank';form.style.display='none';
  const field=document.createElement('input');field.type='hidden';field.name='request';field.value=JSON.stringify(request);form.appendChild(field);document.body.appendChild(form);form.submit();form.remove();
  setStatus('Запрошен ZIP. Браузер начнёт скачивание после ответа сервера. Проверяйте manifest.json внутри архива: возможны частичные результаты.');
 }
 return <div className="export-pane">
  <div className="section-title"><SquareDashed size={17}/>{" "+tr("Экспорт карты")}</div>
  <div className="tabs export-mode-tabs" role="tablist" aria-label={tr("Формат экспорта")} onKeyDown={e=>{if(!['ArrowLeft','ArrowRight','Home','End'].includes(e.key))return;e.preventDefault();const next=e.key==='Home'?'sheet':e.key==='End'?'technical':format==='sheet'?'technical':'sheet';setFormat(next);document.getElementById(next==='sheet'?'export-sheet-tab':'export-technical-tab')?.focus();}}>
   <button id="export-sheet-tab" role="tab" tabIndex={format==='sheet'?0:-1} aria-selected={format==='sheet'} aria-controls="export-sheet-panel" onClick={()=>setFormat('sheet')}>{tr("Картографический лист")}</button>
   <button id="export-technical-tab" role="tab" tabIndex={format==='technical'?0:-1} aria-selected={format==='technical'} aria-controls="export-technical-panel" onClick={()=>setFormat('technical')}>WMS / XYZ</button>
  </div>
  <p className="muted small">{format==='sheet'?tr("Центр листа можно выбрать из текущего вида или прямоугольника. Размер области листа зависит от масштаба, DPI и формата."):tr("Выберите прямоугольник или текущий вид. Координаты в метрах EPSG:3857.")}</p>
  <div className="field-grid"><button className="secondary" id="selectRegion" onClick={p.selectRegion}><SquareDashed size={16}/>{p.selecting?tr("Отменить"):tr("На карте")}</button><button className="secondary" id="viewRegion" onClick={p.viewRegion}><LocateFixed size={16}/>{" "+tr("Текущий вид")}</button></div>
  <details className="inspector-section"><summary>{tr("Координаты области · EPSG:3857")}</summary><div className="field-grid region-grid">{[tr("Запад, м"),tr("Юг, м"),tr("Восток, м"),tr("Север, м")].map((l,i)=><label className="field" key={l}>{l}<input type="number" step="any" value={coords[i]} onChange={e=>editCoord(i,e.target.value)}/></label>)}</div>
  <div className="field-grid"><button className="secondary" onClick={applyCoords}>{tr("Применить границы")}</button><button className="text-button" onClick={()=>p.onBounds(null)}>{tr("Сбросить")}</button></div></details>
  <section id="export-sheet-panel" role="tabpanel" aria-labelledby="export-sheet-tab" hidden={format!=='sheet'}>
   <SheetPanel active={format==='sheet'} prefix={p.prefix??''} bounds={p.bounds} layers={active} renderer={p.renderer} shared={p.shared} single={p.single} projections={projections}/>
  </section>
  <section id="export-technical-panel" role="tabpanel" aria-labelledby="export-technical-tab" hidden={format!=='technical'}>
  {blocked&&<div className="notice" role="status">{tr("Экспорт единой карты требует от 1 до 32 видимых слоёв и сохранённых стилей/прозрачности. Режим не переключается автоматически.")}</div>}
  {!blocked&&valid&&range?<div className="export-estimate" id="regionEstimate"><span className="eyebrow"><Layers3 size={14}/> XYZ z{p.zoom}</span><strong>{(count*(p.shared?1:xyz.length)).toLocaleString(language==='en'?'en-US':'ru-RU')} <small>{tr("PNG тайлов")}</small></strong><span>{p.shared?tr("Общий PNG · {layers} слоёв",{layers:xyz.length}):tr("{tiles} на слой · {layers} слоёв на масштабе",{tiles:count.toLocaleString(language),layers:xyz.length})}</span></div>:<p className="muted small" id="regionEstimate">{blocked?tr("Общий экспорт недоступен."):tr("Область не выбрана.")}</p>}
  <div className="inspector-section"><div className="section-title"><Image size={16}/>{" "+tr("WMS · одна область, один PNG")}</div>
   <label className="field">{tr("Проекция WMS")}<select aria-label={tr("Проекция WMS")} value={projectionFamily} onChange={e=>chooseProjection(e.target.value as ProjectionFamily)} disabled={busy||projectionBusy}>{availableFamilies.map(f=><option key={f} value={f}>{tr(familyNames[f])}</option>)}</select></label>
   {projected&&<><label className="field">{tr("Зона проекции")}<select aria-label={tr("Зона WMS")} value={targetCrs} onChange={e=>{setTargetCrs(e.target.value);setStatus('');}} disabled={busy||projectionBusy}><option value="">{tr("Автоматически по области")}</option>{zoneChoices.map(q=><option key={q.crs} value={q.crs}>{projectionChoice(q,tr)}</option>)}</select></label>
    {selectedZone&&<p className="small muted">{selectedZone.area.name}{" "+tr("· долгота")+" "}{selectedZone.area.west}°…{selectedZone.area.east}°{selectedZone.area.west>selectedZone.area.east?" "+tr("(через антимеридиан)"):''}</p>}
    <p className="small muted">{tr("Весь лист должен находиться в одной допустимой зоне. Сервер проверит охват и рассчитает точный BBOX; при пересечении границы зоны уменьшите область.")}</p></>}
   <label className="field">{tr("Версия WMS")}<select aria-label={tr("Версия WMS")} value={version} onChange={e=>setVersion(e.target.value as WmsVersion)} disabled={busy||projectionBusy}><option value="1.1.1">{tr("1.1.1 · восток, север")}</option><option value="1.3.0">{tr("1.3.0 · порядок осей CRS")}</option></select></label>
   {geo&&<div className="small muted" aria-label={tr("Выбранная географическая область")}>{tr("Область WGS 84 (запад, юг, восток, север):")+" "}<strong>{geo.map(v=>v.toFixed(6)).join('; ')}</strong></div>}
   <div className="field-grid"><label className="field">{tr("Ширина, px")}<input aria-label={tr("Ширина WMS, px")} type="number" min="1" max={wmsLimits.max_dim} step="1" value={w} onChange={e=>{sizeTouched.current=true;setW(Number(e.target.value));}}/></label><label className="field">{tr("Высота, px")}<input aria-label={tr("Высота WMS, px")} type="number" min="1" max={wmsLimits.max_dim} step="1" value={h} onChange={e=>{sizeTouched.current=true;setH(Number(e.target.value));}}/></label></div>
   <p className="small muted">{tr("Выбранная область и размеры передаются одним GetMap. Сервер возвращает единственное изображение без нарезки или склейки в браузере. Используются сохранённые стили и прозрачность.")}</p>
   <p className="small muted" id="wmsCapability">{wmsChecking?tr("Проверяем лимит WMS…"):wmsLimits.large_native_resolution?tr("Сервер подтвердил большой экспорт."):tr("Расширенный лимит не подтверждён; используется безопасный обычный WMS.")}{" "+tr("До")+" "}{wmsLimits.max_dim} × {wmsLimits.max_dim} px, {wmsLimits.max_layers}{" "+tr("слоёв.")}</p>
   {!wmsSizeOk?<p className="small warning-text" id="wmsEstimate">{tr("Укажите целые размеры от 1 до")+" "}{wmsLimits.max_dim}{" "+tr("px, не более")+" "}{wmsLimits.max_pixels.toLocaleString(language==='en'?'en-US':'ru-RU')}{" "+tr("пикселей.")}</p>:active.length<1||active.length>wmsLimits.max_layers?<p className="small warning-text" id="wmsEstimate">{tr("Выбрано")+" "}{active.length}{" "+tr("слоёв. Допустимо от 1 до")+" "}{wmsLimits.max_layers}.</p>:!valid?<p className="small muted" id="wmsEstimate">{tr("Выберите область на карте или текущий вид.")}</p>:projected?<><button id="wmsProjectionPlan" className="secondary wide" disabled={!projRequest||busy||projectionBusy} onClick={checkProjection}><SquareDashed size={16}/>{" "+tr("Проверить зону и границы")}</button>
    {readyProjection&&<section className="sheet-plan" aria-label={tr("Подтверждённая проекция WMS")}><strong className="sheet-plan-heading">{tr("Зона подтверждена")}</strong><dl><dt>{tr("Проекция")}</dt><dd>{readyProjection.crs} · {readyProjection.projection}</dd><dt>{tr("Зона")}</dt><dd>{readyProjection.zone??'—'}</dd><dt>{tr("Границы E/N, м")}</dt><dd>{readyProjection.projected_bbox.map(v=>v.toLocaleString(language==='en'?'en-US':'ru-RU',{maximumFractionDigits:3})).join('; ')}</dd><dt>BBOX WMS {version}</dt><dd>{readyProjection.wms_bbox.join('; ')} · {version==='1.3.0'&&readyProjection.axis_order==='north_east'?tr("север, восток"):tr("восток, север")}</dd><dt>{tr("Масштаб")}</dt><dd>1:{Math.round(readyProjection.scale_denominator).toLocaleString(language==='en'?'en-US':'ru-RU')}</dd><dt>{tr("Работа")}</dt><dd>XYZ z{readyProjection.source_zoom} · {readyProjection.tile_count}{" "+tr("тайлов ·")+" "}{readyProjection.tile_count*active.length}/{wmsLimits.max_layer_tiles}{" "+tr("операций (оценка)")}</dd></dl>{readyProjection.warning&&<p className="warning-text small">{serverDiagnostic(readyProjection.warning,language)}</p>}{!projBudget&&<p className="warning-text small">{tr("Выбранные слои превышают расчётный бюджет; уменьшите их число.")}</p>}</section>}
    {!readyProjection&&<p className="small muted">{tr("Сначала подтвердите серверные границы и проекцию.")}</p>}</>:wms?<p id="wmsEstimate" className="small muted">{tr("Оценка:")+" "}{active.length}{" "+tr("слоёв · 1:")}{Math.round(wmsScaleDenominator(p.bounds!,w,h)).toLocaleString(language==='en'?'en-US':"ru-RU")}{" "+tr("· в диапазоне")+" "}{active.filter(l=>scaleIncludes(l,wmsScaleDenominator(p.bounds!,w,h))&&wms.zoom>=l.min_zoom&&wms.zoom<=l.max_zoom).length} · XYZ z{wms.zoom} · {wms.large?wms.tiles+'/'+wmsLimits.max_tiles+" "+tr("тайлов,")+" "+wms.layerTiles+'/'+wmsLimits.max_layer_tiles:wms.layerTiles+'/'+wmsLimits.small_max_layer_tiles}{" "+tr("операций слой×тайл.")}{wms.large?<strong>{" "+tr("Большой WMS не снижает расчётную детализацию для соблюдения бюджета; сервер может отклонить слишком сложный запрос.")}</strong>:wms.zoom<wms.requestedZoom&&<strong>{" "+tr("Для соблюдения бюджета детализация снизится с z")}{wms.requestedZoom}{tr("; размер PNG не изменится, размеры знаков и надписей могут измениться при масштабировании.")}</strong>}</p>:<p className="small warning-text" id="wmsEstimate">{largeWms?tr("Выбранная область, размер и слои превышают расчётный бюджет большого WMS. Уменьшите размер или область, отключите часть слоёв. Детализация не будет снижена автоматически."):tr("Не удалось уложить запрос в лимит WMS.")}</p>}
   <button id="exportWms" className="primary wide" disabled={blocked||!renderReady||busy||projectionBusy} onClick={exportWms}><Download size={16}/>{busy?tr("Готовим PNG…"):tr("Скачать один PNG")}</button>
   {busy&&<button type="button" className="secondary wide" onClick={cancelWms}><X size={15}/>{" "+tr("Отменить ожидание")}</button>}{projectionBusy&&<button type="button" className="secondary wide" onClick={cancelProjection}><X size={15}/>{" "+tr("Отменить проверку")}</button>}
  </div>
  <div className="inspector-section"><div className="section-title"><Download size={16}/>{" "+tr("Пакет тайлов · ZIP")}</div>
   {!caps?<p className="muted small">{tr("Серверный ZIP-экспорт недоступен. Можно скачать план запросов ниже.")}</p>:<>
    <p className="small muted">{tr("До")+" "}{caps.max_tiles.toLocaleString(language==='en'?'en-US':'ru-RU')}{" "+tr("тайлов × слои за часть ·")+" "}{exportLimit}{" "+tr("слоёв ·")+" "}{Math.round(caps.max_bytes/1048576)}{" "+tr("МБ.")+" "}{p.shared?tr("Общий архив PNG: приоритеты, отступ и состав слоёв записаны в manifest.json. Используются сохранённые стили, прозрачность и смешивание."):tr("Учитывает применённые стили. Прозрачность и режим смешивания слоя сохраняются в manifest.json; PNG отдельных слоёв не компонуются.")}</p>
    {p.shared&&xyz.length>exportLimit&&<p className="small muted">{tr("Общий архив не делится по слоям. Уменьшите число слоёв до")+" "}{exportLimit}.</p>}
    {groups>1&&<label className="field">{tr("Группа слоёв из")+" "}{groups}<input type="number" min={1} max={groups} value={idx+1} onChange={e=>{setGroup(clamp(Math.floor(Number(e.target.value)||1)-1,0,groups-1));setPart(0);}}/></label>}
    {partition&&partition.parts>1&&<label className="field">{tr("Часть области из")+" "}{partition.parts.toLocaleString(language==='en'?'en-US':'ru-RU')}<input type="number" min={1} max={partition.parts} value={Math.min(part,partition.parts-1)+1} onChange={e=>setPart(clamp(Math.floor(Number(e.target.value)||1)-1,0,partition.parts-1))}/><span className="small muted">{tileCount(partition.range)*(p.shared?1:chosen.length)}{" "+tr("тайлов в выбранной части")}</span></label>}
    <button className="primary wide" disabled={busy||blocked||!partition||!xyz.length||!!p.shared&&!caps.shared_composite} onClick={zip}><Download size={16}/>{" "+tr("Скачать ZIP с PNG")}</button>
   </>}
   <button className="secondary wide" id="exportXyz" onClick={plan} disabled={busy||blocked||!range||!xyz.length}><FileJson size={16}/>{" "+tr("Скачать план XYZ")}</button><p className="small muted">{tr("План содержит только адреса запросов. Изображения в JSON не входят.")}</p>
  </div>
  </section>
  {status&&<div className="notice" role="status">{localText(tr,status,language)}</div>}
 </div>
}
