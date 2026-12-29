import {useEffect,useState} from 'react';
import {Database,HardDrive,Square} from 'lucide-react';
import {useTranslation} from '../../i18n';
type Plan={scope:string;layer_count:number;available_bytes:number;reserve_bytes:number;operator_max_bytes:number;requested_max_bytes:number;source_rows_estimate?:number|null;source_relation_bytes_estimate?:number|null};
type Job={id?:string;state:'idle'|'running'|'publishing'|'complete'|'failed'|'cancelled';features?:number;raw_bytes?:number;layers?:number;finished_layers?:number;config?:string|null};
export function VectorSnapshotPanel({prefix,revision,disabled,layerIds}:{prefix:string;revision:string|null;disabled:boolean;layerIds:string[]}){
 const {language}=useTranslation(),ru=language==='ru',msg=(r:string,e:string)=>ru?r:e;
 const [gib,setGib]=useState(8),[plan,setPlan]=useState<Plan|null>(null),[job,setJob]=useState<Job>({state:'idle'}),[busy,setBusy]=useState(false),[error,setError]=useState('');
 const endpoint=prefix+'/vector-snapshot',ids=layerIds.join('\0');
 const running=job.state==='running'||job.state==='publishing',request={revision,layer_ids:layerIds,max_bytes:gib*1024**3};
 useEffect(()=>{setPlan(null);},[revision,gib,ids]);
 useEffect(()=>{
  let stopped=false;let timer:ReturnType<typeof setTimeout>;
  const poll=async()=>{try{const res=await fetch(endpoint);if(!res.ok)throw Error();const j=await res.json() as Job;if(!stopped){setJob(j);if(j.state==='running'||j.state==='publishing')timer=setTimeout(poll,1200);}}catch{if(!stopped)setError(msg('Статус снимка недоступен.','Snapshot status unavailable.'));}};
  void poll();return()=>{stopped=true;clearTimeout(timer);};
 },[endpoint,job.id,job.state,ru]);
 const bytes=(value:number|undefined|null)=>value==null?'—':(value/1024**3).toLocaleString(language,{maximumFractionDigits:2})+' GiB';
 async function action(kind:'plan'|'start'|'cancel'){
  if(busy)return;setBusy(true);setError('');
  try{
   const url=kind==='plan'?endpoint+'/plan':kind==='cancel'?endpoint+'/cancel':endpoint;
   const response=await fetch(url,{method:'POST',headers:{'Content-Type':'application/json'},body:kind==='cancel'?undefined:JSON.stringify(request)});
   if(!response.ok)throw Error();
   if(kind==='plan')setPlan(await response.json() as Plan);else{setJob(await response.json() as Job);if(kind==='start')setPlan(null);}
  }catch{setError(msg('Операция недоступна: проверьте сохранённый каталог, выбранные слои и диск.','Operation unavailable: check the saved catalog, selected layers and disk.'));}
  finally{setBusy(false);}
 }
 return <section className="data-card data-vector-snapshot">
  <h2><HardDrive size={18}/> {msg('Автономный векторный кэш','Offline vector cache')}</h2>
  <p className="small muted">{msg('Сохранить все доступные геометрии выбранных PostGIS-слоёв. Область и детализация зависят от исходной базы, а не от текущего масштаба карты.','Save all available geometry from selected PostGIS layers. Area and detail depend on the source database, not the current zoom.')}</p>
  <p className="small muted">{msg('Независимая копия для рендера z0–22 без PostGIS. Источники и SQL-фильтры фиксируются, оформление можно менять. Исходный проект остаётся редактируемым.','Independent z0–22 render copy without PostGIS. Sources and SQL filters are frozen; paint remains editable. The original project stays editable.')}</p>
  <label className="field">{msg('Максимальный размер архива, GiB','Maximum archive size, GiB')}<input type="number" min={1} max={8192} step={1} value={gib} disabled={busy||running} onChange={e=>setGib(Number(e.target.value))}/></label>
  <p className="small muted">{msg('Сохранённые слои PostGIS','Saved PostGIS layers')}: {layerIds.length}</p>
  <div className="source-tree-actions"><button type="button" className="secondary" disabled={disabled||busy||running||!revision||!layerIds.length||!Number.isInteger(gib)||gib<1||gib>8192} onClick={()=>void action('plan')}><Database size={16}/> {msg('Проверить и оценить','Check and estimate')}</button>{job.state==='running'&&<button type="button" className="secondary" disabled={busy} onClick={()=>void action('cancel')}><Square size={14}/> {msg('Отменить','Cancel')}</button>}</div>
  {plan&&<div className="data-add-form"><dl className="metadata-grid">
   <dt>{msg('Свободное место','Free space')}</dt><dd>{bytes(plan.available_bytes)}</dd><dt>{msg('Резерв диска','Disk reserve')}</dt><dd>{bytes(plan.reserve_bytes)}</dd>
   <dt>{msg('Оценка размера исходных таблиц','Estimated source table size')}</dt><dd>{bytes(plan.source_relation_bytes_estimate)}</dd><dt>{msg('Оценка строк до фильтров','Estimated rows before filters')}</dt><dd>{plan.source_rows_estimate?.toLocaleString(language)??'—'}</dd>
   </dl><p className="small muted">{msg('Оценка по статистике БД; размер и время архива зависят от данных. Для больших баз возможны часы работы.','Database statistics only; archive size and time depend on the data. Large sources may take hours.')}</p>
   <button type="button" className="primary" disabled={disabled||busy||running||!revision} onClick={()=>void action('start')}>{msg('Создать кэш всей доступной территории','Create cache of all available territory')}</button></div>}
  {job.state!=='idle'&&<div role="status" className="small muted">{({running:msg('Создание архива','Creating archive'),publishing:msg('Проверка и сохранение','Verifying and publishing'),complete:msg('Готово','Ready'),failed:msg('Ошибка. Неполная копия не опубликована.','Failed. Incomplete copy was not published.'),cancelled:msg('Отменено','Cancelled'),idle:''})[job.state]} · {job.features?.toLocaleString(language)??0} {msg('геометрий','features')} · {job.finished_layers??0}/{job.layers??0} {msg('слоёв','layers')} · {bytes(job.raw_bytes)}
   {job.state==='complete'&&job.config&&<><p>{msg('Конфигурация отдельного автономного рендера:','Independent offline renderer configuration:')}</p><code>{job.config}</code><p>{msg('Запустите отдельный экземпляр с MAP_CONFIG на этот файл и новым MAP_PROJECTS_DIR. Текущий проект не заменён.','Launch a separate instance with MAP_CONFIG pointing to this file and a new MAP_PROJECTS_DIR. The current project was not replaced.')}</p></>}</div>}
  {error&&<p role="alert" className="notice warning">{error}</p>}
 </section>;
}
