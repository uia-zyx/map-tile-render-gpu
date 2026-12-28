import {useEffect,useRef,useState} from 'react';
import {useTranslation} from '../../i18n';
import type {AssetRef} from '../../domain/project/projectEditDomain';
type Kind='imagery'|'dem'|'categorical';
type Compression='deflate'|'zstd'|'jpeg';
type Job={id:string;state:'running'|'publishing'|'complete'|'failed'|'cancelled';stage:string;result?:{asset:AssetRef;manifest:{input_bytes:number;output_bytes:number;overview_sizes:number[][]};manifest_saved:boolean};error?:string};
type Props={prefix:string;sourceId:string;dem:boolean;onReady:(asset:AssetRef)=>void};
export function CogPreparation({prefix,sourceId,dem,onReady}:Props){
 const {language}=useTranslation(),ru=language==='ru';
 const msg=(r:string,e:string)=>ru?r:e;
 const [kind,setKind]=useState<Kind>(dem?'dem':'imagery'),[compression,setCompression]=useState<Compression>('deflate'),[block,setBlock]=useState(512),[mode,setMode]=useState(false);
 const [job,setJob]=useState<Job|null>(null),[pending,setPending]=useState(false),[error,setError]=useState(''),[cancelling,setCancelling]=useState(false);
 const key='rustmap:cog:'+prefix+':'+sourceId;
 const ready=useRef(onReady);ready.current=onReady;
 const completed=useRef('');
 const running=job?.state==='running'||job?.state==='publishing';
 const terminal=(j:Job)=>j.state==='complete'||j.state==='cancelled'||j.state==='failed';
 const base=prefix+'/assets/cog';
 useEffect(()=>{
  let id:string|null=null;try{id=sessionStorage.getItem(key);}catch{}
  if(!id)return;const controller=new AbortController();
  fetch(base+'/'+encodeURIComponent(id),{signal:controller.signal}).then(async res=>{if(!res.ok)throw Error();return await res.json() as Job;}).then(j=>{if(!controller.signal.aborted)setJob(j);}).catch(()=>{try{sessionStorage.removeItem(key);}catch{}});
  return()=>controller.abort();
 },[base,key]);
 useEffect(()=>{
  if(!job)return;
  if(terminal(job)){
   try{sessionStorage.removeItem(key);}catch{}
   if(job.state==='complete'&&job.result&&completed.current!==job.id){completed.current=job.id;ready.current(job.result.asset);}
   setCancelling(false);return;
  }
  const controller=new AbortController();
  const timer=setTimeout(()=>{fetch(base+'/'+encodeURIComponent(job.id),{signal:controller.signal}).then(async res=>{if(!res.ok)throw Error();return await res.json() as Job;}).then(setJob).catch(()=>{if(!controller.signal.aborted)setError(msg('Статус недоступен. Повторите проверку, не запускайте повторно.','Status unavailable. Retry the check, do not start a duplicate.'));});},700);
  return()=>{clearTimeout(timer);controller.abort();};
 },[job,base,key,ru]);
 async function start(){
  if(pending||running)return;setPending(true);setError('');setCancelling(false);setJob(null);
  try{
   const res=await fetch(base,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({source_id:sourceId,options:{kind,compression,block_size:block,jpeg_quality:85,categorical_nearest:!mode}})});
   if(!res.ok)throw Error(res.status===429?msg('Подготовка занята, повторите позже.','Preparation is busy; retry later.'):msg('Не удалось начать. Сохраните источник и проверьте GeoTIFF.','Could not start. Save the source and verify the GeoTIFF.'));
   const j=await res.json() as Job;setJob(j);try{sessionStorage.setItem(key,j.id);}catch{}
  }catch(e){setError(e instanceof Error?e.message:msg('Ошибка подготовки','Preparation failed'));}
  finally{setPending(false);}
 }
 async function cancel(){if(!job||job.state!=='running')return;setCancelling(true);setError('');
  try{const res=await fetch(base+'/'+encodeURIComponent(job.id),{method:'DELETE'});if(!res.ok)throw Error();setJob(await res.json() as Job);}
  catch{setCancelling(false);setError(msg('Отмена не подтверждена сервером.','Cancellation was not confirmed by the server.'));}
 }
 async function retry(){if(!job)return;setError('');try{const res=await fetch(base+'/'+encodeURIComponent(job.id));if(!res.ok)throw Error();setJob(await res.json() as Job);}catch{setError(msg('Статус недоступен.','Status unavailable.'));}}
 const stages:Record<string,string>={inspect:msg('Проверка','Inspecting'),convert:msg('Построение блоков и пирамиды','Tiling and overviews'),verify:msg('Проверка результата','Verifying'),publish:msg('Сохранение','Publishing'),complete:msg('Готово','Ready'),cancelled:msg('Отменено','Cancelled'),failed:msg('Ошибка','Failed')};
 const mib=(n:number)=>(n/1048576).toFixed(2)+' MiB';
 return <details className="data-disclosure"><summary>{msg('Подготовить оптимизированный COG','Prepare optimized COG')}</summary>
  <div className="data-add-form">
   <label className="field">{msg('Данные','Data')}<select disabled={running||pending||dem} value={kind} onChange={e=>{setKind(e.target.value as Kind);if(e.target.value!=='imagery')setCompression('deflate');}}><option value="imagery">{msg('Снимок','Imagery')}</option><option value="dem">DEM</option><option value="categorical">{msg('Категории','Categorical')}</option></select></label>
   <label className="field">{msg('Сжатие','Compression')}<select value={compression} disabled={running||pending} onChange={e=>setCompression(e.target.value as Compression)}><option value="deflate">DEFLATE ({msg('без потерь','lossless')})</option><option value="zstd">ZSTD ({msg('без потерь','lossless')})</option>{kind==='imagery'&&<option value="jpeg">JPEG ({msg('с потерями, качество 85','lossy, quality 85')})</option>}</select></label>
   <label className="field">{msg('Размер блока','Block size')}<select value={block} disabled={running||pending} onChange={e=>setBlock(Number(e.target.value))}>{[128,256,512,1024].map(v=><option key={v}>{v}</option>)}</select></label>
   {kind==='categorical'&&<label className="field">{msg('Обзорные уровни','Overview pixels')}<select disabled={running||pending} value={mode?'mode':'nearest'} onChange={e=>setMode(e.target.value==='mode')}><option value="nearest">Nearest</option><option value="mode">Mode</option></select></label>}
   <p className="small muted">{msg('Новый файл в библиотеке. Исходник, слои и CRS не меняются.','New file in the library. Source, layers and CRS stay unchanged.')}</p>
   <button type="button" className="secondary" disabled={pending||running} onClick={()=>void start()}>{msg('Создать COG','Create COG')}</button>
   {job&&<p role="status" className="small muted">{cancelling?msg('Отмена запрошена','Cancellation requested'):stages[job.stage]??job.state}{job.result&&<> · {mib(job.result.manifest.input_bytes)} → {mib(job.result.manifest.output_bytes)} · {job.result.manifest.overview_sizes.length} {msg('уровней','levels')}{!job.result.manifest_saved&&' · '+msg('Манифест не сохранён','Manifest not saved')}</>}</p>}
   {job?.state==='running'&&<button type="button" className="secondary" disabled={cancelling} onClick={()=>void cancel()}>{msg('Отменить','Cancel')}</button>}
   {job?.state==='failed'&&<p role="alert" className="small warning-text">{msg('Подготовка не удалась: формат, маска, лимит или место на диске.','Preparation failed: format, mask, limits or disk space.')}</p>}
   {error&&<p role="alert" className="notice warning">{error}{running&&<button type="button" className="secondary" onClick={()=>void retry()}>{msg('Проверить','Check')}</button>}</p>}
  </div>
 </details>;
}
