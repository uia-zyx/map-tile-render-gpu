import {StudioButton} from "../layout/StudioGlassControls";
import {useTranslation} from '../../i18n';
import {localText,serverDiagnostic,type LocalText} from '../../i18n/exportMessages';
import {useEffect,useMemo,useRef,useState} from 'react';
import {CheckCircle2,Download,FileText,MapPin,SquareDashed,X} from 'lucide-react';
import type {Bounds,Layer,Renderer} from '../../domain/types';
import {download} from '../../domain';
import {optionalJson,postJson} from '../../api/client';
import type {SharedComposite} from '../../domain/render/sharedComposite';
import {buildSheetRequest,centerFromBounds,parseCenter,parseSheetCaps,parseSheetPlan,parseSheetProgress,pngDimensions,pngPrintResolution,validPdfFile,sheetProjectionFamilies,type SheetCaps,type SheetPlan,type SheetProgress,type SheetFormat,type SheetTemplate,type SheetOrder,type SheetSeriesMode,type SheetSeries} from '../../domain/export/sheetDomain';
import {familyNames,familyProjections,projectionChoice,type ProjectionFamily,type ProjectionRecord} from '../../domain/map/projectionDomain';

type Props={active:boolean;prefix:string;bounds:Bounds|null;layers:Layer[];renderer:Renderer;single:boolean;shared?:SharedComposite|null;projections?:ProjectionRecord[]};
const labels:Record<SheetTemplate,{title:string;subtitle:string;description:string}>={
 soviet:{title:'Советский',subtitle:'По мотивам топографических листов СССР',description:'СК-42 или ГСК-2011 в зарегистрированных зонах; вне их — адаптированный лист WGS 84 / UTM без исторической номенклатуры.'},
 european:{title:'Европейский',subtitle:'Современный топографический лист',description:'ETRS89/UTM в зоне применимости; иначе адаптация WGS 84/UTM.'},
 american:{title:'Американский',subtitle:'По мотивам USGS · 7,5′ или метрический лист',description:'NAD83/UTM в зоне применимости; вне неё — адаптированный WGS 84/UTM.'}
};
const seriesLabels:Record<SheetSeries,string>={sk42_indexed:'Разграфка СК-42',gsk2011_indexed:'Разграфка ГСК-2011',us_7_5:'Квадрангл 7,5′ (по мотивам USGS)',us_30_60:'Квадрангл 30′ × 60′ (по мотивам USGS)',custom_metric:'Адаптированный метрический лист'};
const fmt=(n:number,language:'ru'|'en'='ru')=>n.toLocaleString(language,{maximumFractionDigits:2});
const scaleLabel=(n:number,language:'ru'|'en'='ru')=>'1:'+n.toLocaleString(language);
const initialCenter=(b:Bounds|null)=>centerFromBounds(b)?.map(v=>v.toFixed(7))??['',''];
const msg=(e:unknown)=>e instanceof Error?e.message:'Неизвестная ошибка';

function SheetSchematic({plan,title}:{plan:SheetPlan;title:string}){
 const {t:tr,language}=useTranslation();
 const [x,y,w,h]=plan.map_rect,side=plan.pixels;
 const box={left:100*x/side+'%',top:100*y/side+'%',width:100*w/side+'%',height:100*h/side+'%'};
 return <div className="sheet-layout-card">
  <div className="sheet-schematic" aria-label={tr("Схема рамки картографического листа")}>
   <div className="sheet-schematic-title">{title.trim()||tr("Картографический лист")}</div>
   <div className="sheet-schematic-map" style={box}><span>{tr("Область карты")}</span></div>
   <div className="sheet-schematic-footer"><span>{scaleLabel(plan.scale,language)}</span><i/><span>{tr(plan.output_format==='pdf'?"Оформление":"Легенда")}</span></div>
  </div>
  <small>{tr(plan.output_format==='pdf'?"Схема расположения полей, не изображение карты. Первый лист PDF имеет подтверждённый физический размер; условные образцы слоёв могут быть вынесены на отдельную страницу.":"Схема размещения рамки и полей, не изображение карты. Карта, сетка, подписи и легенда формируются сервером в оригинальном PNG.")}</small>
 </div>;
}
export function SheetPanel(p:Props){
 const {t:tr,language}=useTranslation();
 const [caps,setCaps]=useState<SheetCaps|null>(null),[checking,setChecking]=useState(true),[capError,setCapError]=useState<LocalText>('');
 const [template,setTemplate]=useState<SheetTemplate>('soviet'),[scale,setScale]=useState(25000),[pixels,setPixels]=useState('10000'),[dpi,setDpi]=useState('300'),[title,setTitle]=useState(''),[order,setOrder]=useState<SheetOrder>('saved');
 const [format,setFormat]=useState<SheetFormat>('png'),[legendPage,setLegendPage]=useState(true);
 const [projectionFamily,setProjectionFamily]=useState<ProjectionFamily|'auto'>('auto'),[projectionCrs,setProjectionCrs]=useState(''),[series,setSeries]=useState<SheetSeriesMode>('auto');
 const registry=p.projections??[];
 const [center,setCenter]=useState<string[]>(()=>initialCenter(p.bounds));
 const [plan,setPlan]=useState<{signature:string;value:SheetPlan}|null>(null),[busy,setBusy]=useState<'plan'|'render'|null>(null),[status,setStatus]=useState<LocalText>(''),[error,setError]=useState('');
 const controller=useRef<AbortController|null>(null),lastSignature=useRef('');
 const jobRef=useRef<{id:string;endpoint:string}|null>(null);
 const [progress,setProgress]=useState<SheetProgress|null>(null);
 function releaseJob(){
  const job=jobRef.current;if(!job)return false;jobRef.current=null;
  void fetch(job.endpoint+'/cancel',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({id:job.id}),keepalive:true}).catch(()=>{});
  return true;
 }
 const endpoint=p.prefix+'/exports/sheets';
 useEffect(()=>{setCenter(initialCenter(p.bounds));},[p.bounds]);
 useEffect(()=>{
  const ctrl=new AbortController();setChecking(true);setCaps(null);setCapError('');
  optionalJson<unknown>(endpoint+'/capabilities',ctrl.signal).then(raw=>{
   if(ctrl.signal.aborted)return;
   const parsed=parseSheetCaps(raw);
   if(!parsed){setCapError("Этот сервер не предоставляет оригинальные картографические листы. WMS и XYZ остаются доступны.");return;}
   setCaps(parsed);setFormat('png');setLegendPage(true);setOrder('saved');setProjectionFamily('auto');setProjectionCrs('');setSeries(parsed.series_modes?.includes('auto')?'auto':parsed.series_modes?.[0]??'auto');
   const t=parsed.templates.find(t=>t.id==='soviet')??parsed.templates[0];
   setTemplate(t.id);setScale(t.scales.includes(25000)?25000:t.scales[0]);
   setPixels(String(parsed.max_pixels));setDpi(String(Math.min(parsed.max_dpi,Math.max(parsed.min_dpi,300))));
  }).catch(e=>{if(!ctrl.signal.aborted)setCapError({key:"Не удалось получить возможности экспорта: {detail}",values:{detail:msg(e)}});}).finally(()=>{if(!ctrl.signal.aborted)setChecking(false);});
  return()=>{ctrl.abort();releaseJob();controller.current?.abort();};
 },[endpoint]);
 const selected=caps?.templates.find(t=>t.id===template),families=sheetProjectionFamilies(template).filter(f=>registry.some(q=>q.family===f)),zoneChoices=projectionFamily==='auto'?[]:familyProjections(registry,projectionFamily),selectedZone=zoneChoices.find(q=>q.crs===projectionCrs);
 const resolved=useMemo(()=>buildSheetRequest({caps,template,center:parseCenter(center[0],center[1]),pixels:Number(pixels),scale,dpi:Number(dpi),title,layers:p.layers,renderer:p.renderer,single:p.single,shared:p.shared,order,projectionFamily,projectionCrs,registry,series,format,legendPage}),[caps,template,center,pixels,scale,dpi,title,p.layers,p.renderer,p.single,p.shared,order,projectionFamily,projectionCrs,registry,series,format,legendPage]);
 const signature=resolved.request?JSON.stringify(resolved.request):'';
 const readyPlan=plan?.signature===signature?plan.value:null;
 useEffect(()=>{
  if(lastSignature.current===signature)return;
  lastSignature.current=signature;
  if(controller.current){releaseJob();controller.current.abort();controller.current=null;setBusy(null);setProgress(null);}
  setPlan(null);setStatus('');setError('');
 },[signature]);
 function chooseTemplate(id:SheetTemplate){
  const t=caps?.templates.find(t=>t.id===id);if(!t)return;
  setTemplate(id);setProjectionFamily('auto');setProjectionCrs('');if(!t.scales.includes(scale))setScale(t.scales.includes(25000)?25000:t.scales[0]);
 }
 function cancel(){
  const wasRendering=busy==='render',requested=releaseJob();controller.current?.abort();controller.current=null;setBusy(null);setProgress(null);
  setStatus(wasRendering?(requested?'Запрошена отмена экспорта на сервере.':'Ожидание файла отменено. Сервер может закончить уже начатую операцию.'):'Проверка отменена.');setError('');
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
  const request=resolved.request,actualDpi=readyPlan.dpi,ctrl=new AbortController();controller.current=ctrl;setBusy('render');setError('');const isPdf=request.format==='pdf';setStatus(isPdf?'Сервер формирует гибридный PDF…':'Сервер формирует оригинальный PNG. Большой лист может занять несколько минут…');
  setProgress(null);
  const job=caps.job_progress?{endpoint,id:Array.from(crypto.getRandomValues(new Uint8Array(16)),v=>v.toString(16).padStart(2,'0')).join('')}:null;
  if(job)jobRef.current=job;
  let polling:ReturnType<typeof setTimeout>|undefined;
  async function poll(){
   if(!job||ctrl.signal.aborted||controller.current!==ctrl)return;
   try{
    const reply=await optionalJson<unknown>(job.endpoint+'/progress?id='+job.id,ctrl.signal);
    if(!ctrl.signal.aborted&&controller.current===ctrl){const parsed=parseSheetProgress(reply,caps!.max_tiles);if(parsed)setProgress(parsed);}
   }catch{/* A transient progress error does not fail the actual export. */}
   if(!ctrl.signal.aborted&&controller.current===ctrl)polling=setTimeout(poll,1000);
  }
  if(job)polling=setTimeout(poll,450);
  try{
   const response=await fetch(endpoint,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(job?{...request,job_id:job.id}:request),signal:ctrl.signal});
   if(!response.ok||!response.headers.get('content-type')?.includes(isPdf?'application/pdf':'image/png')){
    const detail=await response.json().catch(()=>null);throw Error('HTTP '+response.status+(typeof detail?.error==='string'?' · '+detail.error.slice(0,240):(isPdf?' · PDF не получен':' · не получен PNG')));
   }
   const blob=await response.blob();
   if(ctrl.signal.aborted||controller.current!==ctrl)return;
   const header=new Uint8Array(await blob.slice(0,65536).arrayBuffer());
   if(isPdf){
    const tail=new Uint8Array(await blob.slice(Math.max(0,blob.size-4096)).arrayBuffer());
    if(!validPdfFile(header,tail))throw Error('Сервер вернул неполный PDF.');
    if(ctrl.signal.aborted||controller.current!==ctrl)return;
    download(blob,'topographic-'+request.template+'-'+request.scale+'-'+request.pixels+'.pdf');
    setStatus({key:'Получен PDF · {dpi} DPI · {pages} стр. ({size} МБ). Файл передан на скачивание.',values:{dpi:actualDpi,pages:request.legend_page?2:1,size:Math.round(blob.size/1048576*100)/100}});
    return;
   }
   const dimensions=pngDimensions(header),density=pngPrintResolution(header),expectedDensity=Math.round(actualDpi/.0254);
   if(dimensions?.[0]!==request.pixels||dimensions?.[1]!==request.pixels)throw Error('Размер PNG не совпадает с подтверждённым планом.');
   if(density?.[0]!==expectedDensity||density?.[1]!==expectedDensity)throw Error('Физическая плотность PNG не совпадает с подтверждённым DPI.');
   if(ctrl.signal.aborted||controller.current!==ctrl)return;
   download(blob,'topographic-'+request.template+'-'+request.scale+'-'+request.pixels+'x'+request.pixels+'.png');
   setStatus({key:'Получен оригинал {pixels} × {pixels} px · {dpi} DPI ({size} МБ). Файл передан на скачивание.',values:{pixels:request.pixels,dpi:actualDpi,size:Math.round(blob.size/1048576*100)/100}});
  }catch(e){if(!ctrl.signal.aborted&&controller.current===ctrl){setError(msg(e));setStatus('');}}
  finally{if(polling!==undefined)clearTimeout(polling);if(jobRef.current===job)jobRef.current=null;if(controller.current===ctrl){controller.current=null;setBusy(null);setProgress(null);}}
 }
 return <div className="sheet-panel">
  <div className="section-title"><FileText size={17}/>{" "+tr("Картографический лист")}</div>
  <p className="small muted">{tr(format==='pdf'?"PDF: карта и векторное оформление рамки, сетки и масштаба. Не официальный документ.":"Единый PNG: карта, рамка, сетка, выноски, легенда и масштаб. Не официальный документ.")}</p>
  {checking?<p role="status" className="small muted">{tr("Проверяем возможности сервера…")}</p>:!caps?<div className="notice" role="status">{localText(tr,capError,language)}</div>:<>
   <fieldset className="sheet-fields" disabled={!!busy}>
    <legend>{tr("1 · Формат карты")}</legend>
    <div className="sheet-templates">{caps.templates.map(t=><label key={t.id} className={'sheet-template'+(template===t.id?' selected':'')}>
     <input type="radio" name="sheet-template" value={t.id} checked={template===t.id} onChange={()=>chooseTemplate(t.id)}/>
     <span><strong>{tr(labels[t.id].title)}</strong><small>{tr(labels[t.id].subtitle)}</small></span>
    </label>)}</div>
    {selected&&<p className="small muted">{tr(labels[selected.id].description)}</p>}
    {caps.series_modes&&<><label className="field">{tr("Разграфка листа")}<select aria-label={tr("Тип листа")} value={series} onChange={e=>setSeries(e.target.value as SheetSeriesMode)}>{caps.series_modes.map(mode=><option key={mode} value={mode}>{mode==='auto'?tr("По картографической серии (где доступно)"):tr("Произвольный метрический лист")}</option>)}</select></label>
     <p className="small muted">{series==='auto'?tr("При наличии серии лист выбирается по центру и масштабу. DPI может снизиться для сохранения масштаба и границ."):tr("Свободные границы вокруг центра по масштабу и заданному DPI; без официальной номенклатуры.")}</p></>}
    <fieldset className="sheet-subfields"><legend>{tr("2 · Координаты и масштаб")}</legend>
     <div className="field-grid"><label className="field">{tr("Долгота, °")}<input aria-label={tr("Долгота центра листа")} type="number" step="any" min="-180" max="180" value={center[0]} onChange={e=>setCenter([e.target.value,center[1]])}/></label>
     <label className="field">{tr("Широта, °")}<input aria-label={tr("Широта центра листа")} type="number" step="any" min="-85.05112878" max="85.05112878" value={center[1]} onChange={e=>setCenter([center[0],e.target.value])}/></label></div>
     <p className="small muted"><MapPin size={13}/>{" "+tr("Центр WGS 84. Автовыбор UTM по долготе и полушарию. Историческая разграфка — только в зарегистрированных зонах; оформление территорию не ограничивает.")}</p>
     {families.length>0&&<><label className="field">{tr("Система координат листа")}<select aria-label={tr("Система координат листа")} value={projectionFamily} onChange={e=>{setProjectionFamily(e.target.value as ProjectionFamily|'auto');setProjectionCrs('');}}><option value="auto">{tr("Автоматически по шаблону и территории")}</option>{families.map(f=><option key={f} value={f}>{tr(familyNames[f])}</option>)}</select></label>
      {projectionFamily!=='auto'&&<label className="field">{tr("Зона листа")}<select aria-label={tr("Зона листа")} value={projectionCrs} onChange={e=>setProjectionCrs(e.target.value)}><option value="">{tr("Автоматически по области и полушарию")}</option>{projectionFamily==='utm_wgs84'?<><optgroup label={tr("Северное полушарие")}>{zoneChoices.filter(q=>q.area.south>=0).map(q=><option key={q.crs} value={q.crs}>{projectionChoice(q,tr)}</option>)}</optgroup><optgroup label={tr("Южное полушарие")}>{zoneChoices.filter(q=>q.area.north<=0).map(q=><option key={q.crs} value={q.crs}>{projectionChoice(q,tr)}</option>)}</optgroup></>:zoneChoices.map(q=><option key={q.crs} value={q.crs}>{projectionChoice(q,tr)}</option>)}</select></label>}
      {selectedZone&&<p className="small muted">{selectedZone.area.name}{" "+tr("· долгота")+" "}{selectedZone.area.west}°…{selectedZone.area.east}°{selectedZone.area.west>selectedZone.area.east?" "+tr("(через антимеридиан)"):''}</p>}</>}
     <label className="field">{tr("Масштаб печати")}<select aria-label={tr("Масштаб листа")} value={scale} onChange={e=>setScale(Number(e.target.value))}>{selected?.scales.map(s=><option key={s} value={s}>{scaleLabel(s,language)}</option>)}</select></label>
     <div className="sheet-presets" role="group" aria-label={tr("Пресеты масштаба")}>{selected?.scales.map(s=><StudioButton type="button" className="secondary" key={s} aria-label={tr("Масштаб {scale}",{scale:scaleLabel(s,language)})} aria-pressed={scale===s} onClick={()=>setScale(s)}>{scaleLabel(s,language)}</StudioButton>)}</div>
     {template==='american'&&<small className="muted">{series==='auto'&&[24000,25000].includes(scale)?tr("Формат 7,5′: лист строится по границам квадрангла."):series==='auto'&&scale===100000?tr("Формат 30′ × 60′: лист строится по границам квадрангла."):tr("Метрический формат по мотивам USGS; не официальный квадрангл.")}</small>}
    </fieldset>
    <fieldset className="sheet-subfields"><legend>{tr("3 · Размер оригинала")}</legend>
     {caps.formats?.includes('pdf')&&<><label className="field">{tr("Формат файла листа")}<select aria-label={tr("Формат файла листа")} value={format} onChange={e=>setFormat(e.target.value as SheetFormat)}><option value="png">PNG · {tr("Растровый лист")}</option><option value="pdf">PDF · {tr("Векторное оформление")}</option></select></label>
       {format==='pdf'&&<><p className="small muted">{tr("Гибридный PDF: растровая карта, векторные рамка, сетка и текст. Печать 100%.")}</p><label className="small"><input type="checkbox" checked={legendPage} onChange={e=>setLegendPage(e.target.checked)}/> {tr("Слои карты отдельной страницей")}</label></>}</>}
     <div className="sheet-presets" role="group" aria-label={tr("Пресеты разрешения")}>{[2000,4000,6000,8000,10000].filter(n=>n>=caps.min_pixels&&n<=caps.max_pixels).map(n=><StudioButton type="button" className="secondary" key={n} aria-label={tr("Разрешение листа {pixels} пикселей",{pixels:n})} aria-pressed={Number(pixels)===n} onClick={()=>setPixels(String(n))}>{n/1000}K</StudioButton>)}</div>
     <div className="field-grid"><label className="field">{tr(format==='pdf'?"Сторона листа, px":"Сторона PNG, px")}<input aria-label={tr("Размер листа в пикселях")} type="number" min={caps.min_pixels} max={caps.max_pixels} step="1" value={pixels} onChange={e=>setPixels(e.target.value)}/></label><label className="field">{caps.series_modes&&series==='auto'?tr("Макс. плотность, DPI"):tr("Плотность, DPI")}<input aria-label={tr("Плотность DPI")} type="number" min={caps.min_dpi} max={caps.max_dpi} step="1" value={dpi} onChange={e=>setDpi(e.target.value)}/></label></div>
     <div className="sheet-size-note"><strong>{pixels||'—'} × {pixels||'—'} px</strong>{Number(pixels)>0&&Number(dpi)>0&&<small>{readyPlan?tr("Подтверждённый размер бумаги"):tr("Размер бумаги при указанном DPI")} ≈ {fmt(Number(pixels)/(readyPlan?.dpi??Number(dpi))*25.4,language)} × {fmt(Number(pixels)/(readyPlan?.dpi??Number(dpi))*25.4,language)}{" "+tr("мм")}</small>}</div>
     <label className="field">{tr("Название листа")}<input aria-label={tr("Название картографического листа")} value={title} maxLength={120} placeholder={tr("Картографический лист")} onChange={e=>setTitle(e.target.value)}/></label>
     <p className="small muted">{tr("До")+" "}{caps.max_pixels} × {caps.max_pixels}{" "+tr(format==='pdf'?"px. Чёткость растрового изображения карты зависит от исходных данных; оформление PDF остаётся векторным. До":"px. Сервер рисует оформление листа в выходном разрешении; PNG остаётся растром, а чёткость объектов карты зависит от детализации источников. До")+" "}{caps.max_layers}{" "+tr("выбранных слоёв, до")+" "}{caps.max_active_layers}{" "+tr("активных на масштабе и")+" "}{fmt(caps.max_tiles,language)}{" "+tr("тайлов.")}</p>
     <label className="field">{tr("Порядок отрисовки")}<select aria-label={tr("Порядок слоёв листа")} value={order} onChange={e=>setOrder(e.target.value as SheetOrder)}>{caps.orders.map(o=><option key={o.id} value={o.id}>{o.id==='civil'?tr("Гидрография первой"):tr("Сохранённый порядок проекта")}</option>)}</select></label>
     <p className="small muted">{order==='civil'?tr("Порядок: фон, гидрография, объекты, точки, подписи. Внутри групп порядок сохраняется; имена не классифицируются."):tr("Лист повторяет сохранённый порядок проекта. При необходимости измените его в каталоге и сохраните настройки.")}</p>
     <details className="sheet-layer-order"><summary>{tr("Сохранённый порядок (")}{p.layers.length})</summary><ol>{p.layers.map(l=><li key={l.id}>{l.title}</li>)}</ol></details>
    </fieldset>
   </fieldset>
   {!resolved.request&&<p className="warning-text small" role="status">{tr(resolved.reason)}</p>}
   <StudioButton data-tool-help="sheet-plan" id="sheetPlan" type="button" className="secondary wide" disabled={!resolved.request||!!busy} onClick={checkPlan}><SquareDashed size={16}/>{" "+tr("Проверить параметры листа")}</StudioButton>
   {readyPlan&&<section className="sheet-plan" aria-label={tr("Подтверждённый план листа")}>
    <strong className="sheet-plan-heading"><CheckCircle2 size={16}/>{" "+tr("План подтверждён")}</strong>
    <dl><dt>{tr("Проекция")}</dt><dd>{readyPlan.crs} · {readyPlan.projection}</dd>{registry.find(q=>q.crs===readyPlan.crs)?.zone!=null&&<><dt>{tr("Зона")}</dt><dd>{registry.find(q=>q.crs===readyPlan.crs)?.zone}</dd></>}{readyPlan.series&&<><dt>{tr("Серия")}</dt><dd>{tr(seriesLabels[readyPlan.series])}</dd></>}{readyPlan.sheet_index&&<><dt>{tr("Номенклатура")}</dt><dd>{readyPlan.sheet_index}</dd></>}{readyPlan.geographic_bounds&&<><dt>{tr("Границы серии, °")}</dt><dd>{readyPlan.geographic_bounds.map(v=>v.toFixed(6)).join('; ')}</dd></>}<dt>{tr("Оригинал")}</dt><dd>{readyPlan.pixels} × {readyPlan.pixels} px</dd><dt>{tr("Масштаб")}</dt><dd>{scaleLabel(readyPlan.scale,language)}{" "+tr("при")+" "}{readyPlan.dpi} DPI{readyPlan.requested_dpi!=null&&readyPlan.requested_dpi!==readyPlan.dpi&&" "+tr("(запрошено")+" "+readyPlan.requested_dpi+')'}</dd><dt>{tr("Область карты")}</dt><dd>{fmt(readyPlan.ground_width_m/1000,language)} × {fmt(readyPlan.ground_height_m/1000,language)}{" "+tr("км")}</dd><dt>{tr("Границы в CRS, м")}</dt><dd>{readyPlan.projected_bbox.map(v=>fmt(v,language)).join('; ')}</dd><dt>{tr("Детализация")}</dt><dd>{caps.job_progress&&"WMS Single · "}XYZ z{readyPlan.source_zoom} · {fmt(readyPlan.tile_count,language)}{" "+tr(caps.job_progress?"внутренних тайлов":"тайлов")}</dd></dl>
    {readyPlan.warning&&<p className="warning-text small">{serverDiagnostic(readyPlan.warning,language)}</p>}
    <SheetSchematic plan={readyPlan} title={title}/>
    {readyPlan.render_layers.length>0&&<details className="sheet-layer-order"><summary>{tr("Фактический порядок снизу вверх (")}{readyPlan.render_layers.length})</summary><ol>{readyPlan.render_layers.map((id,i)=><li key={i}>{p.layers.find(l=>l.id===id)?.title??id}</li>)}</ol></details>}
    {readyPlan.legend_layers.length>0&&<details><summary>{tr("Слои легенды (")}{readyPlan.legend_layers.length})</summary><ul>{readyPlan.legend_layers.map((l,i)=><li key={i}>{l}</li>)}</ul></details>}
   </section>}
   <StudioButton data-tool-help="sheet-export" id="exportSheet" className="primary wide" type="button" disabled={!readyPlan||!resolved.request||!!busy} onClick={exportSheet}><Download size={17}/> {busy==='render'?tr(format==='pdf'?"Формируем PDF…":"Формируем PNG…"):tr(format==='pdf'?"Скачать гибридный PDF":"Скачать оригинальный PNG")}</StudioButton>
   {busy==='render'&&progress&&<div className="sheet-plan" role="status" aria-live="polite">
    {progress.stage==='native'?<><label>{tr("Отрисовка исходных блоков: {done}/{total}",{done:progress.completed,total:progress.total})}<progress style={{width:'100%'}} value={progress.completed} max={progress.total}/></label></>:<span>{tr(progress.stage==='preparing'?"Подготовка карты…":progress.stage==='layout'?"Перепроецирование и оформление…":"Передача файла…")}</span>}
   </div>}
   {busy&&<StudioButton type="button" className="secondary wide" onClick={cancel}><X size={15}/>{" "+tr(busy==='render'&&caps.job_progress?"Отменить экспорт":"Отменить ожидание")}</StudioButton>}
   {status&&<p className="notice" role="status" aria-live="polite">{localText(tr,status,language)}</p>}
   {error&&<p className="warning-text small" role="alert">{serverDiagnostic(tr(error),language)}</p>}
  </>}
 </div>;
}
