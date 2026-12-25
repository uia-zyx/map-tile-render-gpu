import {useEffect,useMemo,useRef,useState} from 'react';
import {CheckCircle2,Download,FileText,MapPin,SquareDashed,X} from 'lucide-react';
import type {Bounds,Layer,Renderer} from '../types';
import {download} from '../domain';
import {optionalJson,postJson} from '../api';
import type {SharedComposite} from '../sharedComposite';
import {buildSheetRequest,centerFromBounds,parseCenter,parseSheetCaps,parseSheetPlan,pngDimensions,pngPrintResolution,sheetProjectionFamilies,type SheetCaps,type SheetPlan,type SheetTemplate,type SheetOrder,type SheetSeriesMode,type SheetSeries} from '../sheetDomain';
import {familyNames,familyProjections,projectionChoice,type ProjectionFamily,type ProjectionRecord} from '../projectionDomain';

type Props={active:boolean;prefix:string;bounds:Bounds|null;layers:Layer[];renderer:Renderer;single:boolean;shared?:SharedComposite|null;projections?:ProjectionRecord[]};
const labels:Record<SheetTemplate,{title:string;subtitle:string;description:string}>={
 soviet:{title:'Советский',subtitle:'По мотивам топографических листов СССР',description:'СК-42 или ГСК-2011 в зарегистрированных зонах; вне их — адаптированный лист WGS 84 / UTM без исторической номенклатуры.'},
 european:{title:'Европейский',subtitle:'Современный топографический лист',description:'ETRS89/UTM в зоне применимости; иначе адаптация WGS 84/UTM.'},
 american:{title:'Американский',subtitle:'По мотивам USGS · 7,5′ или метрический лист',description:'NAD83/UTM в зоне применимости; вне неё — адаптированный WGS 84/UTM.'}
};
const seriesLabels:Record<SheetSeries,string>={sk42_indexed:'Разграфка СК-42',gsk2011_indexed:'Разграфка ГСК-2011',us_7_5:'Квадрангл 7,5′ (по мотивам USGS)',us_30_60:'Квадрангл 30′ × 60′ (по мотивам USGS)',custom_metric:'Адаптированный метрический лист'};
const fmt=(n:number)=>n.toLocaleString('ru-RU',{maximumFractionDigits:2});
const scaleLabel=(n:number)=>'1:'+n.toLocaleString('ru-RU');
const initialCenter=(b:Bounds|null)=>centerFromBounds(b)?.map(v=>v.toFixed(7))??['',''];
const msg=(e:unknown)=>e instanceof Error?e.message:'Неизвестная ошибка';

function SheetSchematic({plan,title}:{plan:SheetPlan;title:string}){
 const [x,y,w,h]=plan.map_rect,side=plan.pixels;
 const box={left:100*x/side+'%',top:100*y/side+'%',width:100*w/side+'%',height:100*h/side+'%'};
 return <div className="sheet-layout-card">
  <div className="sheet-schematic" aria-label="Схема рамки картографического листа">
   <div className="sheet-schematic-title">{title.trim()||'Топографический лист'}</div>
   <div className="sheet-schematic-map" style={box}><span>Область карты</span></div>
   <div className="sheet-schematic-footer"><span>{scaleLabel(plan.scale)}</span><i/><span>Легенда</span></div>
  </div>
  <small>Схема размещения рамки и полей, не изображение карты. Карта, сетка, подписи и легенда формируются сервером в оригинальном PNG.</small>
 </div>;
}
export function SheetPanel(p:Props){
 const [caps,setCaps]=useState<SheetCaps|null>(null),[checking,setChecking]=useState(true),[capError,setCapError]=useState('');
 const [template,setTemplate]=useState<SheetTemplate>('soviet'),[scale,setScale]=useState(25000),[pixels,setPixels]=useState('10000'),[dpi,setDpi]=useState('300'),[title,setTitle]=useState(''),[order,setOrder]=useState<SheetOrder>('saved');
 const [projectionFamily,setProjectionFamily]=useState<ProjectionFamily|'auto'>('auto'),[projectionCrs,setProjectionCrs]=useState(''),[series,setSeries]=useState<SheetSeriesMode>('auto');
 const registry=p.projections??[];
 const [center,setCenter]=useState<string[]>(()=>initialCenter(p.bounds));
 const [plan,setPlan]=useState<{signature:string;value:SheetPlan}|null>(null),[busy,setBusy]=useState<'plan'|'render'|null>(null),[status,setStatus]=useState(''),[error,setError]=useState('');
 const controller=useRef<AbortController|null>(null),lastSignature=useRef('');
 const endpoint=p.prefix+'/exports/sheets';
 useEffect(()=>{setCenter(initialCenter(p.bounds));},[p.bounds]);
 useEffect(()=>{
  const ctrl=new AbortController();setChecking(true);setCaps(null);setCapError('');
  optionalJson<unknown>(endpoint+'/capabilities',ctrl.signal).then(raw=>{
   if(ctrl.signal.aborted)return;
   const parsed=parseSheetCaps(raw);
   if(!parsed){setCapError('Этот сервер не предоставляет оригинальные картографические листы. WMS и XYZ остаются доступны.');return;}
   setCaps(parsed);setOrder('saved');setProjectionFamily('auto');setProjectionCrs('');setSeries(parsed.series_modes?.includes('auto')?'auto':parsed.series_modes?.[0]??'auto');
   const t=parsed.templates.find(t=>t.id==='soviet')??parsed.templates[0];
   setTemplate(t.id);setScale(t.scales.includes(25000)?25000:t.scales[0]);
   setPixels(String(parsed.max_pixels));setDpi(String(Math.min(parsed.max_dpi,Math.max(parsed.min_dpi,300))));
  }).catch(e=>{if(!ctrl.signal.aborted)setCapError('Не удалось получить возможности экспорта: '+msg(e));}).finally(()=>{if(!ctrl.signal.aborted)setChecking(false);});
  return()=>{ctrl.abort();controller.current?.abort();};
 },[endpoint]);
 const selected=caps?.templates.find(t=>t.id===template),families=sheetProjectionFamilies(template).filter(f=>registry.some(q=>q.family===f)),zoneChoices=projectionFamily==='auto'?[]:familyProjections(registry,projectionFamily),selectedZone=zoneChoices.find(q=>q.crs===projectionCrs);
 const resolved=useMemo(()=>buildSheetRequest({caps,template,center:parseCenter(center[0],center[1]),pixels:Number(pixels),scale,dpi:Number(dpi),title,layers:p.layers,renderer:p.renderer,single:p.single,shared:p.shared,order,projectionFamily,projectionCrs,registry,series}),[caps,template,center,pixels,scale,dpi,title,p.layers,p.renderer,p.single,p.shared,order,projectionFamily,projectionCrs,registry,series]);
 const signature=resolved.request?JSON.stringify(resolved.request):'';
 const readyPlan=plan?.signature===signature?plan.value:null;
 useEffect(()=>{
  if(lastSignature.current===signature)return;
  lastSignature.current=signature;
  if(controller.current){controller.current.abort();controller.current=null;setBusy(null);}
  setPlan(null);setStatus('');setError('');
 },[signature]);
 function chooseTemplate(id:SheetTemplate){
  const t=caps?.templates.find(t=>t.id===id);if(!t)return;
  setTemplate(id);setProjectionFamily('auto');setProjectionCrs('');if(!t.scales.includes(scale))setScale(t.scales.includes(25000)?25000:t.scales[0]);
 }
 function cancel(){
  const wasRendering=busy==='render';controller.current?.abort();controller.current=null;setBusy(null);
  setStatus(wasRendering?'Ожидание файла отменено. Сервер может закончить уже начатую операцию.':'Проверка отменена.');setError('');
 }
 async function checkPlan(){
  if(!caps||!resolved.request||busy)return;
  const ctrl=new AbortController();controller.current=ctrl;setBusy('plan');setPlan(null);setError('');setStatus('Сервер рассчитывает границы, проекцию и масштаб…');
  try{
   const r=await postJson<unknown>(endpoint+'/plan',resolved.request,ctrl.signal);
   if(ctrl.signal.aborted||controller.current!==ctrl)return;
   const verified=parseSheetPlan(r,resolved.request,caps,registry);
   if(!verified)throw Error('Сервер вернул неполный или несогласованный план.');
   setPlan({signature,value:verified});setStatus('Параметры листа подтверждены сервером.');
  }catch(e){if(!ctrl.signal.aborted&&controller.current===ctrl){setError(msg(e));setStatus('');}}
  finally{if(controller.current===ctrl){controller.current=null;setBusy(null);}}
 }
 async function exportSheet(){
  if(!caps||!readyPlan||!resolved.request||busy)return;
  const request=resolved.request,actualDpi=readyPlan.dpi,ctrl=new AbortController();controller.current=ctrl;setBusy('render');setError('');setStatus('Сервер формирует оригинальный PNG. Большой лист может занять несколько минут…');
  try{
   const response=await fetch(endpoint,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(request),signal:ctrl.signal});
   if(!response.ok||!response.headers.get('content-type')?.includes('image/png')){
    const detail=await response.json().catch(()=>null);throw Error('HTTP '+response.status+(typeof detail?.error==='string'?' · '+detail.error.slice(0,240):' · не получен PNG'));
   }
   const blob=await response.blob();
   if(ctrl.signal.aborted||controller.current!==ctrl)return;
   const header=new Uint8Array(await blob.slice(0,65536).arrayBuffer());
   const dimensions=pngDimensions(header),density=pngPrintResolution(header),expectedDensity=Math.round(actualDpi/.0254);
   if(dimensions?.[0]!==request.pixels||dimensions?.[1]!==request.pixels)throw Error('Размер PNG не совпадает с подтверждённым планом.');
   if(density?.[0]!==expectedDensity||density?.[1]!==expectedDensity)throw Error('Физическая плотность PNG не совпадает с подтверждённым DPI.');
   if(ctrl.signal.aborted||controller.current!==ctrl)return;
   download(blob,'topographic-'+request.template+'-'+request.scale+'-'+request.pixels+'x'+request.pixels+'.png');
   setStatus('Получен оригинал '+request.pixels+' × '+request.pixels+' px · '+actualDpi+' DPI ('+fmt(blob.size/1048576)+' МБ). Файл передан на скачивание.');
  }catch(e){if(!ctrl.signal.aborted&&controller.current===ctrl){setError(msg(e));setStatus('');}}
  finally{if(controller.current===ctrl){controller.current=null;setBusy(null);}}
 }
 return <div className="sheet-panel">
  <div className="section-title"><FileText size={17}/> Картографический лист</div>
  <p className="small muted">Единый серверный PNG на бумаге: рамка, координатная сетка, выноски, легенда и масштаб. Авторское оформление по мотивам картографических традиций, не официальный топографический документ.</p>
  {checking?<p role="status" className="small muted">Проверяем возможности сервера…</p>:!caps?<div className="notice" role="status">{capError}</div>:<>
   <fieldset className="sheet-fields" disabled={!!busy}>
    <legend>1 · Формат карты</legend>
    <div className="sheet-templates">{caps.templates.map(t=><label key={t.id} className={'sheet-template'+(template===t.id?' selected':'')}>
     <input type="radio" name="sheet-template" value={t.id} checked={template===t.id} onChange={()=>chooseTemplate(t.id)}/>
     <span><strong>{labels[t.id].title}</strong><small>{labels[t.id].subtitle}</small></span>
    </label>)}</div>
    {selected&&<p className="small muted">{labels[selected.id].description}</p>}
    {caps.series_modes&&<><label className="field">Разграфка листа<select aria-label="Тип листа" value={series} onChange={e=>setSeries(e.target.value as SheetSeriesMode)}>{caps.series_modes.map(mode=><option key={mode} value={mode}>{mode==='auto'?'По картографической серии (где доступно)':'Произвольный метрический лист'}</option>)}</select></label>
     <p className="small muted">{series==='auto'?'Сервер выбирает лист серии по центру и масштабу, если серия поддерживается. Реальная плотность печати может быть ниже указанной, чтобы сохранить номинальный масштаб и границы листа.':'Свободные границы вокруг центра по масштабу и заданному DPI; без официальной номенклатуры.'}</p></>}
    <fieldset className="sheet-subfields"><legend>2 · Координаты и масштаб</legend>
     <div className="field-grid"><label className="field">Долгота, °<input aria-label="Долгота центра листа" type="number" step="any" min="-180" max="180" value={center[0]} onChange={e=>setCenter([e.target.value,center[1]])}/></label>
     <label className="field">Широта, °<input aria-label="Широта центра листа" type="number" step="any" min="-85.05112878" max="85.05112878" value={center[1]} onChange={e=>setCenter([center[0],e.target.value])}/></label></div>
     <p className="small muted"><MapPin size={13}/> Центр WGS 84. Сервер выбирает корректную зону проекции для шаблона и территории. Оформление не ограничивает территорию. В автоматическом режиме UTM выбирается по долготе и полушарию центра; историческая разграфка применяется только в зарегистрированных зонах.</p>
     {families.length>0&&<><label className="field">Система координат листа<select aria-label="Система координат листа" value={projectionFamily} onChange={e=>{setProjectionFamily(e.target.value as ProjectionFamily|'auto');setProjectionCrs('');}}><option value="auto">Автоматически по шаблону и территории</option>{families.map(f=><option key={f} value={f}>{familyNames[f]}</option>)}</select></label>
      {projectionFamily!=='auto'&&<label className="field">Зона листа<select aria-label="Зона листа" value={projectionCrs} onChange={e=>setProjectionCrs(e.target.value)}><option value="">Автоматически по области и полушарию</option>{projectionFamily==='utm_wgs84'?<><optgroup label="Северное полушарие">{zoneChoices.filter(q=>q.area.south>=0).map(q=><option key={q.crs} value={q.crs}>{projectionChoice(q)}</option>)}</optgroup><optgroup label="Южное полушарие">{zoneChoices.filter(q=>q.area.north<=0).map(q=><option key={q.crs} value={q.crs}>{projectionChoice(q)}</option>)}</optgroup></>:zoneChoices.map(q=><option key={q.crs} value={q.crs}>{projectionChoice(q)}</option>)}</select></label>}
      {selectedZone&&<p className="small muted">{selectedZone.area.name} · долгота {selectedZone.area.west}°…{selectedZone.area.east}°{selectedZone.area.west>selectedZone.area.east?' (через антимеридиан)':''}</p>}</>}
     <label className="field">Масштаб печати<select aria-label="Масштаб листа" value={scale} onChange={e=>setScale(Number(e.target.value))}>{selected?.scales.map(s=><option key={s} value={s}>{scaleLabel(s)}</option>)}</select></label>
     <div className="sheet-presets" role="group" aria-label="Пресеты масштаба">{selected?.scales.map(s=><button type="button" className="secondary" key={s} aria-label={'Масштаб '+scaleLabel(s)} aria-pressed={scale===s} onClick={()=>setScale(s)}>{scaleLabel(s)}</button>)}</div>
     {template==='american'&&<small className="muted">{series==='auto'&&[24000,25000].includes(scale)?'Формат 7,5′: лист строится по границам квадрангла.':series==='auto'&&scale===100000?'Формат 30′ × 60′: лист строится по границам квадрангла.':'Метрический формат по мотивам USGS; не официальный квадрангл.'}</small>}
    </fieldset>
    <fieldset className="sheet-subfields"><legend>3 · Размер оригинала</legend>
     <div className="sheet-presets" role="group" aria-label="Пресеты разрешения">{[2000,4000,6000,8000,10000].filter(n=>n>=caps.min_pixels&&n<=caps.max_pixels).map(n=><button type="button" className="secondary" key={n} aria-label={'Разрешение листа '+n+' пикселей'} aria-pressed={Number(pixels)===n} onClick={()=>setPixels(String(n))}>{n/1000}K</button>)}</div>
     <div className="field-grid"><label className="field">Сторона PNG, px<input aria-label="Размер листа в пикселях" type="number" min={caps.min_pixels} max={caps.max_pixels} step="1" value={pixels} onChange={e=>setPixels(e.target.value)}/></label><label className="field">{caps.series_modes&&series==='auto'?'Макс. плотность, DPI':'Плотность, DPI'}<input aria-label="Плотность DPI" type="number" min={caps.min_dpi} max={caps.max_dpi} step="1" value={dpi} onChange={e=>setDpi(e.target.value)}/></label></div>
     <div className="sheet-size-note"><strong>{pixels||'—'} × {pixels||'—'} px</strong>{Number(pixels)>0&&Number(dpi)>0&&<small>{readyPlan?'Подтверждённый размер бумаги':'Размер бумаги при указанном DPI'} ≈ {fmt(Number(pixels)/(readyPlan?.dpi??Number(dpi))*25.4)} × {fmt(Number(pixels)/(readyPlan?.dpi??Number(dpi))*25.4)} мм</small>}</div>
     <label className="field">Название листа<input aria-label="Название картографического листа" value={title} maxLength={120} placeholder="Топографический лист" onChange={e=>setTitle(e.target.value)}/></label>
     <p className="small muted">До {caps.max_pixels} × {caps.max_pixels} px. Сервер рисует оформление листа в выходном разрешении; PNG остаётся растром, а чёткость объектов карты зависит от детализации источников. До {caps.max_layers} выбранных слоёв, до {caps.max_active_layers} активных на масштабе и {fmt(caps.max_tiles)} тайлов.</p>
     <label className="field">Порядок отрисовки<select aria-label="Порядок слоёв листа" value={order} onChange={e=>setOrder(e.target.value as SheetOrder)}>{caps.orders.map(o=><option key={o.id} value={o.id}>{o.id==='civil'?'Гидрография первой (гражданский)':'Сохранённый порядок проекта'}</option>)}</select></label>
     <p className="small muted">{order==='civil'?'Известные тематические слои группируются: фон, гидрография, остальные объекты, точки и подписи. Порядок внутри групп сохраняется. Произвольные слои не классифицируются по названию.':'Лист повторяет сохранённый порядок проекта. При необходимости измените его в каталоге и сохраните настройки.'}</p>
     <details className="sheet-layer-order"><summary>Сохранённый порядок ({p.layers.length})</summary><ol>{p.layers.map(l=><li key={l.id}>{l.title}</li>)}</ol></details>
    </fieldset>
   </fieldset>
   {!resolved.request&&<p className="warning-text small" role="status">{resolved.reason}</p>}
   <button id="sheetPlan" type="button" className="secondary wide" disabled={!resolved.request||!!busy} onClick={checkPlan}><SquareDashed size={16}/> Проверить параметры листа</button>
   {readyPlan&&<section className="sheet-plan" aria-label="Подтверждённый план листа">
    <strong className="sheet-plan-heading"><CheckCircle2 size={16}/> План подтверждён</strong>
    <dl><dt>Проекция</dt><dd>{readyPlan.crs} · {readyPlan.projection}</dd>{registry.find(q=>q.crs===readyPlan.crs)?.zone!=null&&<><dt>Зона</dt><dd>{registry.find(q=>q.crs===readyPlan.crs)?.zone}</dd></>}{readyPlan.series&&<><dt>Серия</dt><dd>{seriesLabels[readyPlan.series]}</dd></>}{readyPlan.sheet_index&&<><dt>Номенклатура</dt><dd>{readyPlan.sheet_index}</dd></>}{readyPlan.geographic_bounds&&<><dt>Границы серии, °</dt><dd>{readyPlan.geographic_bounds.map(v=>v.toFixed(6)).join('; ')}</dd></>}<dt>Оригинал</dt><dd>{readyPlan.pixels} × {readyPlan.pixels} px</dd><dt>Масштаб</dt><dd>{scaleLabel(readyPlan.scale)} при {readyPlan.dpi} DPI{readyPlan.requested_dpi!=null&&readyPlan.requested_dpi!==readyPlan.dpi&&' (запрошено '+readyPlan.requested_dpi+')'}</dd><dt>Область карты</dt><dd>{fmt(readyPlan.ground_width_m/1000)} × {fmt(readyPlan.ground_height_m/1000)} км</dd><dt>Границы в CRS, м</dt><dd>{readyPlan.projected_bbox.map(fmt).join('; ')}</dd><dt>Детализация</dt><dd>XYZ z{readyPlan.source_zoom} · {fmt(readyPlan.tile_count)} тайлов</dd></dl>
    {readyPlan.warning&&<p className="warning-text small">{readyPlan.warning}</p>}
    <SheetSchematic plan={readyPlan} title={title}/>
    {readyPlan.render_layers.length>0&&<details className="sheet-layer-order"><summary>Фактический порядок снизу вверх ({readyPlan.render_layers.length})</summary><ol>{readyPlan.render_layers.map((id,i)=><li key={i}>{p.layers.find(l=>l.id===id)?.title??id}</li>)}</ol></details>}
    {readyPlan.legend_layers.length>0&&<details><summary>Слои легенды ({readyPlan.legend_layers.length})</summary><ul>{readyPlan.legend_layers.map((l,i)=><li key={i}>{l}</li>)}</ul></details>}
   </section>}
   <button id="exportSheet" className="primary wide" type="button" disabled={!readyPlan||!resolved.request||!!busy} onClick={exportSheet}><Download size={17}/> {busy==='render'?'Формируем PNG…':'Скачать оригинальный PNG'}</button>
   {busy&&<button type="button" className="secondary wide" onClick={cancel}><X size={15}/> Отменить ожидание</button>}
   {status&&<p className="notice" role="status" aria-live="polite">{status}</p>}
   {error&&<p className="warning-text small" role="alert">{error}</p>}
  </>}
 </div>;
}
