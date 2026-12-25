import {useEffect,useMemo,useState} from 'react';
import {Download,FileJson,Image,SquareDashed,LocateFixed,Layers3} from 'lucide-react';
import type {Bounds,ExportCaps,Layer,Renderer} from '../types';
import {clamp,download,layerAtZoom,wmsScaleDenominator,scaleIncludes,exportPart,tileCount,tileRange,tileUrl,validBounds,validCaps,wmsPlan,wmsFailureMessage,WMS_MAX_LAYERS,WMS_MAX_DIM,WMS_MAX_TILES} from '../domain';
import {optionalJson} from '../api';
import {SheetPanel} from './SheetPanel';
import {applyWmsShared,compositeIsDraft,compositeTileUrl,sharedLayerLimit,type SharedComposite} from '../sharedComposite';
type Props={single:boolean;shared?:SharedComposite|null;prefix?:string;layers:Layer[];renderer:Renderer;paper:boolean;zoom:number;bounds:Bounds|null;selecting:boolean;onBounds:(b:Bounds|null)=>void;selectRegion:()=>void;viewRegion:()=>void};
export function ExportPanel(p:Props){
 const [format,setFormat]=useState<'sheet'|'technical'>('sheet');
 const [coords,setCoords]=useState<string[]>(['','','','']),[w,setW]=useState(1024),[h,setH]=useState(768),[caps,setCaps]=useState<ExportCaps|null>(null),[busy,setBusy]=useState(false),[status,setStatus]=useState(''),[group,setGroup]=useState(0),[part,setPart]=useState(0);
 useEffect(()=>{setCoords(p.bounds?p.bounds.map(v=>String(Math.round(v*100)/100)):['','','','']);if(p.bounds){const ratio=(p.bounds[2]-p.bounds[0])/(p.bounds[3]-p.bounds[1]);setW(ratio>=1?1024:clamp(Math.round(1024*ratio),1,2048));setH(ratio>=1?clamp(Math.round(1024/ratio),1,2048):1024);}setPart(0);},[p.bounds]);
 useEffect(()=>{const ctrl=new AbortController();optionalJson<unknown>((p.prefix??'')+'/exports/xyz/capabilities',ctrl.signal).then(v=>setCaps(validCaps(v)?v:null)).catch(()=>setCaps(null));return()=>ctrl.abort();},[p.prefix]);
 const blocked=p.single&&(!p.shared||compositeIsDraft(p.shared)||p.shared.layers.length>32);
 const active=p.layers.filter(l=>l.visible&&l.opacity>0),xyz=p.single?active:active.filter(l=>layerAtZoom(l,p.zoom)),valid=validBounds(p.bounds),range=valid?tileRange(p.bounds!,p.zoom):null,count=range?tileCount(range):0;
 const exportLimit=caps?(p.single?sharedLayerLimit(caps.max_shared_layers):caps.max_layers):0;
 // Shared export is one composition; splitting its layer list would change placement.
 const groups=caps&&!p.single?Math.max(1,Math.ceil(xyz.length/exportLimit)):1,idx=Math.min(group,groups-1),chosen=caps?(p.single?(xyz.length<=exportLimit?xyz:[]):xyz.slice(idx*exportLimit,(idx+1)*exportLimit)):[];
 const partition=useMemo(()=>caps&&range&&chosen.length?exportPart(range,chosen.length,caps.max_tiles,part):null,[caps,range?.x_min,range?.x_max,range?.y_min,range?.y_max,chosen.length,part]);
 function editCoord(i:number,value:string){const next=[...coords];next[i]=value;setCoords(next);}
 function applyCoords(){const b=coords.map(Number);if(coords.some(v=>!v.trim())||!validBounds(b)){setStatus('Укажите корректные границы EPSG:3857');return;}p.onBounds(b);setStatus('Область обновлена.');}
 const wms=wmsPlan(p.bounds,w,h,active.length);
 async function exportWms(){
  if(blocked||!wms||!p.bounds||busy)return;setBusy(true);setStatus('Сервер формирует PNG…');
  const q=new URLSearchParams({SERVICE:'WMS',VERSION:'1.1.1',REQUEST:'GetMap',SRS:'EPSG:3857',BBOX:p.bounds!.join(','),WIDTH:String(w),HEIGHT:String(h),LAYERS:active.map(l=>l.id).join(','),STYLES:'',FORMAT:'image/png',TRANSPARENT:p.paper?'FALSE':'TRUE'});
  if(p.paper)q.set('BGCOLOR','0xF4EDDD');if(p.renderer!=='auto')q.set('renderer',p.renderer);if(p.shared)applyWmsShared(q,p.shared);
  try{const r=await fetch((p.prefix??'')+'/wms?'+q);if(!r.ok||!r.headers.get('content-type')?.includes('image/png'))throw Error(wmsFailureMessage(r.status,await r.text()));download(await r.blob(),'map-wms-'+w+'x'+h+'.png');setStatus('PNG получен и передан на скачивание.');}catch(e){setStatus('Не удалось сформировать PNG: '+(e instanceof Error?e.message:'ошибка'));}finally{setBusy(false);}
 }
 function plan(){if(blocked||!range||!xyz.length)return;const composite=p.shared?{format:'xyz-composite-plan-v1',crs:'EPSG:3857',bbox:p.bounds,zoom:p.zoom,tile_size:256,tile_range:range,tiles:count,shared_declutter:p.shared,url:compositeTileUrl(p.shared,p.renderer,p.prefix,true),note:'План общего PNG, изображения не включены.'}:null;download(new Blob([JSON.stringify(composite??{format:'xyz-render-plan-v1',crs:'EPSG:3857',bbox:p.bounds,zoom:p.zoom,tile_size:256,tile_range:range,tiles_per_layer:count,layers:xyz.map(l=>({id:l.id,title:l.title,opacity:l.opacity,url:tileUrl(l,p.renderer,true,p.prefix)})),note:'План описывает запросы, тайлы не включены.'},null,2)],{type:'application/json'}),'xyz-plan-z'+p.zoom+'.json');setStatus('План XYZ передан на скачивание; изображения не рендерились.');}
 function zip(){
  if(blocked||!caps||!partition||!chosen.length||p.shared&&!caps.shared_composite)return;
  const request={zoom:p.zoom,tile_range:partition.range,...(partition.parts===1?{bbox:p.bounds}:{}),layers:p.shared?p.shared.layers.map(id=>({id})):chosen.map(l=>({id:l.id,style:l.override??null,opacity:l.opacity})),renderer:p.renderer,...(p.shared?{shared_declutter:{buffer:p.shared.buffer,priorities:p.shared.priorities}}:{})};
  const form=document.createElement('form');form.method='POST';form.action=(p.prefix??'')+'/exports/xyz/download';form.target='_blank';form.style.display='none';
  const field=document.createElement('input');field.type='hidden';field.name='request';field.value=JSON.stringify(request);form.appendChild(field);document.body.appendChild(form);form.submit();form.remove();
  setStatus('Запрошен ZIP. Браузер начнёт скачивание после ответа сервера. Проверяйте manifest.json внутри архива: возможны частичные результаты.');
 }
 return <div className="export-pane">
  <div className="section-title"><SquareDashed size={17}/> Экспорт карты</div>
  <div className="tabs export-mode-tabs" role="tablist" aria-label="Формат экспорта" onKeyDown={e=>{if(!['ArrowLeft','ArrowRight','Home','End'].includes(e.key))return;e.preventDefault();const next=e.key==='Home'?'sheet':e.key==='End'?'technical':format==='sheet'?'technical':'sheet';setFormat(next);document.getElementById(next==='sheet'?'export-sheet-tab':'export-technical-tab')?.focus();}}>
   <button id="export-sheet-tab" role="tab" tabIndex={format==='sheet'?0:-1} aria-selected={format==='sheet'} aria-controls="export-sheet-panel" onClick={()=>setFormat('sheet')}>Картографический лист</button>
   <button id="export-technical-tab" role="tab" tabIndex={format==='technical'?0:-1} aria-selected={format==='technical'} aria-controls="export-technical-panel" onClick={()=>setFormat('technical')}>WMS / XYZ</button>
  </div>
  <p className="muted small">{format==='sheet'?'Центр листа можно выбрать из текущего вида или прямоугольника. Размер области листа зависит от масштаба, DPI и формата.':'Выберите прямоугольник или текущий вид. Координаты в метрах EPSG:3857.'}</p>
  <div className="field-grid"><button className="secondary" id="selectRegion" onClick={p.selectRegion}><SquareDashed size={16}/>{p.selecting?'Отменить':'На карте'}</button><button className="secondary" id="viewRegion" onClick={p.viewRegion}><LocateFixed size={16}/> Текущий вид</button></div>
  <details className="inspector-section"><summary>Координаты области · EPSG:3857</summary><div className="field-grid region-grid">{['Запад, м','Юг, м','Восток, м','Север, м'].map((l,i)=><label className="field" key={l}>{l}<input type="number" step="any" value={coords[i]} onChange={e=>editCoord(i,e.target.value)}/></label>)}</div>
  <div className="field-grid"><button className="secondary" onClick={applyCoords}>Применить границы</button><button className="text-button" onClick={()=>p.onBounds(null)}>Сбросить</button></div></details>
  <section id="export-sheet-panel" role="tabpanel" aria-labelledby="export-sheet-tab" hidden={format!=='sheet'}>
   <SheetPanel active={format==='sheet'} prefix={p.prefix??''} bounds={p.bounds} layers={active} renderer={p.renderer} shared={p.shared} single={p.single}/>
  </section>
  <section id="export-technical-panel" role="tabpanel" aria-labelledby="export-technical-tab" hidden={format!=='technical'}>
  {blocked&&<div className="notice" role="status">Экспорт единой карты требует от 1 до 32 видимых слоёв и сохранённых стилей/прозрачности. Режим не переключается автоматически.</div>}
  {!blocked&&valid&&range?<div className="export-estimate" id="regionEstimate"><span className="eyebrow"><Layers3 size={14}/> XYZ z{p.zoom}</span><strong>{(count*(p.shared?1:xyz.length)).toLocaleString('ru-RU')} <small>PNG тайлов</small></strong><span>{p.shared?`Общий PNG · ${xyz.length} слоёв`:`${count.toLocaleString('ru-RU')} на слой · ${xyz.length} слоёв на масштабе`}</span></div>:<p className="muted small" id="regionEstimate">{blocked?"Общий экспорт недоступен.":"Область не выбрана."}</p>}
  <div className="inspector-section"><div className="section-title"><Image size={16}/> PNG · WMS</div><div className="field-grid"><label className="field">Ширина, px<input type="number" min="1" max={WMS_MAX_DIM} value={w} onChange={e=>setW(Number(e.target.value))}/></label><label className="field">Высота, px<input type="number" min="1" max={WMS_MAX_DIM} value={h} onChange={e=>setH(Number(e.target.value))}/></label></div>
   <p className="small muted">WMS использует серверные стили и прозрачность; не включает черновики редактора. Лимит {WMS_MAX_DIM}×{WMS_MAX_DIM}, до {WMS_MAX_LAYERS} слоёв и {WMS_MAX_TILES} операций слой×тайл. {p.shared&&"Включена общая раскладка; итоговые размеры могут менять выбранный сервером уровень XYZ."}</p>
   {wms?<p id="wmsEstimate" className="small muted">Оценка: {active.length} слоёв · 1:{Math.round(wmsScaleDenominator(p.bounds!,w,h)).toLocaleString("ru-RU")} · в диапазоне {active.filter(l=>scaleIncludes(l,wmsScaleDenominator(p.bounds!,w,h))&&wms.zoom>=l.min_zoom&&wms.zoom<=l.max_zoom).length} · XYZ z{wms.zoom} · {wms.layerTiles}/{WMS_MAX_TILES} операций.{wms.zoom<wms.requestedZoom&&<strong> Для соблюдения бюджета детализация снизится с z{wms.requestedZoom}; размер PNG не изменится, размеры знаков и надписей могут измениться при масштабировании.</strong>}</p>:active.length>WMS_MAX_LAYERS?<p id="wmsEstimate" className="small muted">Выбрано {active.length} слоёв. Отключите лишние (максимум {WMS_MAX_LAYERS}).</p>:null}
   <button id="exportWms" className="primary wide" disabled={blocked||!wms||busy} onClick={exportWms}><Download size={16}/>{busy?'Готовим PNG…':'Скачать PNG'}</button>
  </div>
  <div className="inspector-section"><div className="section-title"><Download size={16}/> Пакет тайлов · ZIP</div>
   {!caps?<p className="muted small">Серверный ZIP-экспорт недоступен. Можно скачать план запросов ниже.</p>:<>
    <p className="small muted">До {caps.max_tiles.toLocaleString('ru-RU')} тайлов × слои за часть · {exportLimit} слоёв · {Math.round(caps.max_bytes/1048576)} МБ. {p.shared?"Общий архив PNG: приоритеты, отступ и состав слоёв записаны в manifest.json. Используются сохранённые стили, прозрачность и смешивание.":"Учитывает применённые стили. Прозрачность и режим смешивания слоя сохраняются в manifest.json; PNG отдельных слоёв не компонуются."}</p>
    {p.shared&&xyz.length>exportLimit&&<p className="small muted">Общий архив не делится по слоям. Уменьшите число слоёв до {exportLimit}.</p>}
    {groups>1&&<label className="field">Группа слоёв из {groups}<input type="number" min={1} max={groups} value={idx+1} onChange={e=>{setGroup(clamp(Math.floor(Number(e.target.value)||1)-1,0,groups-1));setPart(0);}}/></label>}
    {partition&&partition.parts>1&&<label className="field">Часть области из {partition.parts.toLocaleString('ru-RU')}<input type="number" min={1} max={partition.parts} value={Math.min(part,partition.parts-1)+1} onChange={e=>setPart(clamp(Math.floor(Number(e.target.value)||1)-1,0,partition.parts-1))}/><span className="small muted">{tileCount(partition.range)*(p.shared?1:chosen.length)} тайлов в выбранной части</span></label>}
    <button className="primary wide" disabled={blocked||!partition||!xyz.length||!!p.shared&&!caps.shared_composite} onClick={zip}><Download size={16}/> Скачать ZIP с PNG</button>
   </>}
   <button className="secondary wide" id="exportXyz" onClick={plan} disabled={blocked||!range||!xyz.length}><FileJson size={16}/> Скачать план XYZ</button><p className="small muted">План содержит только адреса запросов. Изображения в JSON не входят.</p>
  </div>
  </section>
  {status&&<div className="notice" role="status">{status}</div>}
 </div>
}
