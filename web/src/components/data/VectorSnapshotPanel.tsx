import {StudioButton} from "../layout/StudioGlassControls";
import {useRef,useState} from 'react';
import {Database,HardDrive,Square,RefreshCw} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {useArchiveJobStatus} from './useArchiveJobStatus';
type Plan={scope:string;layer_count:number;available_bytes:number;reserve_bytes:number;operator_max_bytes:number;requested_max_bytes:number;source_rows_estimate?:number|null;source_relation_bytes_estimate?:number|null;unsupported_layers?:{id:string;reason:string}[]};
type Job={id?:string;state:'idle'|'running'|'publishing'|'complete'|'failed'|'cancelled';features?:number;raw_bytes?:number;layers?:number;finished_layers?:number;config?:string|null};
export function VectorSnapshotPanel({prefix,revision,disabled,layerIds,layerTitles={}}:{prefix:string;revision:string|null;disabled:boolean;layerIds:string[];layerTitles?:Record<string,string>}){
 const {language}=useTranslation(),ru=language==='ru',msg=(r:string,e:string)=>ru?r:e;
 const [gib,setGib]=useState(8),[planned,setPlanned]=useState<{key:string;value:Plan}|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState(''),[excluded,setExcluded]=useState<string[]>([]);
 const budgetInput=useRef<HTMLInputElement>(null);
 const validBudget=(n:number)=>Number.isInteger(n)&&n>=1&&n<=8192;
 const endpoint=prefix+'/vector-snapshot';
 const {job,setJob,statusUnavailable,refresh}=useArchiveJobStatus<Job>(endpoint,busy,{state:'idle'});
 const selected=layerIds.filter(id=>!excluded.includes(id));
 const running=job.state==='running'||job.state==='publishing';
 const requestFor=(budget:number)=>({revision,layer_ids:selected,max_bytes:budget*1024**3});
 const planKey=JSON.stringify(requestFor(gib));
 const plan=planned?.key===planKey?planned.value:null;
 const bytes=(value:number|undefined|null)=>value==null?'—':(value/1024**3).toLocaleString(language,{maximumFractionDigits:2})+' GiB';
 async function action(kind:'plan'|'start'|'cancel'){
  if(busy)return;
  // Read the visible field at submission as well as on input. A browser
  // autofill/number spinner can change the DOM before React publishes state.
  const budget=budgetInput.current?.valueAsNumber??gib;
  const request=requestFor(budget),key=JSON.stringify(request);
  if(kind!=='cancel'){
   setGib(budget);
   if(disabled||running||!revision||!selected.length||!validBudget(budget)){setPlanned(null);return;}
   if(kind==='start'&&(planned?.key!==key||planned.value.requested_max_bytes!==request.max_bytes||planned.value.layer_count!==selected.length||!!planned.value.unsupported_layers?.length)){setPlanned(null);return;}
  }
  if(kind==='plan')setPlanned(null);
  setBusy(true);setError('');
  try{
   const url=kind==='plan'?endpoint+'/plan':kind==='cancel'?endpoint+'/cancel':endpoint;
   const response=await fetch(url,{method:'POST',headers:{'Content-Type':'application/json'},body:kind==='cancel'?undefined:JSON.stringify(request)});
   if(!response.ok)throw Error();
   if(kind==='plan'){const result=await response.json() as Plan;if(result.requested_max_bytes!==request.max_bytes||result.layer_count!==selected.length)throw Error('Snapshot plan differs from request');setPlanned({key,value:result});}else{setJob(await response.json() as Job);if(kind==='start')setPlanned(null);}
  }catch{setError(msg('Операция недоступна: проверьте сохранённый каталог, выбранные слои и диск.','Operation unavailable: check the saved catalog, selected layers and disk.'));}
  finally{setBusy(false);}
 }
 return <section className="data-card data-vector-snapshot offline-vector-snapshot">
  <h2><HardDrive size={18}/> {msg('Автономный векторный кэш','Offline vector cache')}<StudioButton type="button" className="icon-btn archive-status-refresh" disabled={busy} title={msg('Обновить статус','Refresh status')} aria-label={msg('Обновить статус снимка','Refresh snapshot status')} onClick={refresh}><RefreshCw size={15}/></StudioButton></h2>
  <p className="small muted">{msg('Все доступные геометрии выбранных PostGIS-слоёв для рендера z0–22 без базы. Источники и фильтры фиксируются; стиль и исходный проект можно менять.','All available geometry in selected PostGIS layers for z0–22 rendering without a database. Source and filters are frozen; style and original project remain editable.')}</p>
  <label className="field">{msg('Максимальный размер архива, GiB','Maximum archive size, GiB')}<input type="number" min={1} max={8192} step={1} ref={budgetInput} defaultValue={8} disabled={busy||running} onInput={e=>{setGib(e.currentTarget.valueAsNumber);setPlanned(null);}}/></label>
  <details className="data-disclosure snapshot-layer-selection"><summary>{msg('Сохранённые слои PostGIS','Saved PostGIS layers')} · {selected.length}/{layerIds.length}</summary>
  {layerIds.length?<div className="snapshot-layer-list">{layerIds.map(id=><label key={id} className="checkbox-row"><input type="checkbox" data-snapshot-layer={id} aria-label={layerTitles[id]??id} disabled={disabled||busy||running} checked={!excluded.includes(id)} onChange={e=>{setExcluded(old=>e.target.checked?old.filter(x=>x!==id):[...old,id]);setPlanned(null);}}/><span>{layerTitles[id]??id}</span></label>)}</div>:<p className="small muted">{msg('Нет сохранённых PostGIS-слоёв.','No saved PostGIS layers.')}</p>}
 </details>
 <details className="data-disclosure"><summary>{msg('Требования к источникам','Source requirements')}</summary><small className="muted">{msg('Нужны сохранённые слои одного PostGIS-каталога. 3D, неподдерживаемые координатные системы и внешние символы не пропускаются: архив отклоняется. Уточните выбор слоёв.','Select saved catalog layers from one PostGIS database. 3D, unsupported coordinate systems and external symbols are not omitted: capture is rejected. Refine layer selection.')}</small></details>
  <div className="source-tree-actions"><StudioButton type="button" className="secondary" disabled={disabled||busy||running||!revision||!selected.length||!validBudget(gib)} onClick={()=>void action('plan')}><Database size={16}/> {msg('Проверить и оценить','Check and estimate')}</StudioButton>{job.state==='running'&&<StudioButton type="button" className="secondary" disabled={busy} onClick={()=>void action('cancel')}><Square size={14}/> {msg('Отменить','Cancel')}</StudioButton>}</div>
  {plan&&<div className="data-add-form">{!!plan.unsupported_layers?.length&&<div className="notice warning" role="alert"><strong>{msg('Снимок не может включить выбранные слои.','The snapshot cannot include these selected layers.')}</strong><ul>{plan.unsupported_layers.map(item=><li key={item.id}>{layerTitles[item.id]??item.id} · {item.reason==='unsupported_dimension'?msg('Требуется 2D-геометрия','2D geometry required'):item.reason==='unsupported_srid'?msg('Требуется EPSG:3857 или EPSG:4326','EPSG:3857 or EPSG:4326 required'):msg('Неподдерживаемый источник','Unsupported source')}</li>)}</ul><small>{msg('Измените выбор и выполните проверку снова.','Change layer selection and run the check again.')}</small></div>}<dl className="metadata-grid">
   <dt>{msg('Свободное место','Free space')}</dt><dd>{bytes(plan.available_bytes)}</dd><dt>{msg('Резерв диска','Disk reserve')}</dt><dd>{bytes(plan.reserve_bytes)}</dd>
   <dt>{msg('Оценка размера исходных таблиц','Estimated source table size')}</dt><dd>{bytes(plan.source_relation_bytes_estimate)}</dd><dt>{msg('Оценка строк до фильтров','Estimated rows before filters')}</dt><dd>{plan.source_rows_estimate?.toLocaleString(language)??'—'}</dd>
   </dl><p className="small muted">{msg('Оценка по статистике БД; размер и время архива зависят от данных. Для больших баз возможны часы работы.','Database statistics only; archive size and time depend on the data. Large sources may take hours.')}</p>
   <StudioButton type="button" className="primary" disabled={disabled||busy||running||!revision||selected.length!==plan.layer_count||!validBudget(gib)||plan.requested_max_bytes!==requestFor(gib).max_bytes||!!plan.unsupported_layers?.length} data-tool-help="snapshot" onClick={()=>void action('start')}>{msg('Создать кэш всей доступной территории','Create cache of all available territory')}</StudioButton></div>}
  {job.state!=='idle'&&<div role="status" className="small muted">{({running:msg('Создание архива','Creating archive'),publishing:msg('Проверка и сохранение','Verifying and publishing'),complete:msg('Готово','Ready'),failed:msg('Ошибка. Неполная копия не опубликована.','Failed. Incomplete copy was not published.'),cancelled:msg('Отменено','Cancelled'),idle:''})[job.state]} · {job.features?.toLocaleString(language)??0} {msg('геометрий','features')} · {job.finished_layers??0}/{job.layers??0} {msg('слоёв','layers')} · {bytes(job.raw_bytes)}
   {job.state==='complete'&&job.config&&<><p>{msg('Конфигурация отдельного автономного рендера:','Independent offline renderer configuration:')}</p><code>{job.config}</code><p>{msg('Запустите отдельный экземпляр с MAP_CONFIG на этот файл и новым MAP_PROJECTS_DIR. Текущий проект не заменён.','Launch a separate instance with MAP_CONFIG pointing to this file and a new MAP_PROJECTS_DIR. The current project was not replaced.')}</p></>}</div>}
  {statusUnavailable&&<p className="small muted" role="alert">{msg('Статус снимка недоступен. Обновите статус.','Snapshot status unavailable. Refresh status.')}</p>}
   {error&&<p role="alert" className="notice warning">{error}</p>}
 </section>;
}
