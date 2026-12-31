import {StudioButton} from "../layout/StudioGlassControls";
import {useEffect,useState} from 'react';
import {Globe,Download} from 'lucide-react';
import {useTranslation} from '../../i18n';
import {getJson,postJson} from '../../api/client';
import type {AssetRef} from '../../domain/project/projectEditDomain';
type Dataset={id:string;title_ru:string;title_en:string;provider:string;kind:'geojson'|'osm_pbf'|'raster_zip';url:string;source_url:string;license:string;license_url:string;attribution:string;limit_bytes:number;checksum:string|null};
type Receipt={kind:'asset';asset:AssetRef}|{kind:'osm_pbf';path:string;size_bytes:number};
type Staged={dataset_id:string;path:string;sha256:string;size_bytes:number};
type Job={id:string;dataset_id:string;state:'running'|'publishing'|'complete'|'failed'|'cancelled';stage?:string;bytes?:number;total_bytes?:number|null;error_code?:string;result?:{dataset:Dataset;receipt:Receipt;sha256:string;checksum_verified:boolean}};
const mib=(n:number)=>(n/1048576).toFixed(2)+' MiB';
export function OnlineDataCatalog({prefix,onReady}:{prefix:string;onReady:(asset:AssetRef)=>void}){
 const {language}=useTranslation(),ru=language==='ru',msg=(r:string,e:string)=>ru?r:e;
 const base=prefix+'/assets/online';
 const [expanded,setExpanded]=useState(false),[items,setItems]=useState<Dataset[]>([]),[staged,setStaged]=useState<Staged[]>([]),[selected,setSelected]=useState(''),[job,setJob]=useState<Job|null>(null),[busy,setBusy]=useState(false),[error,setError]=useState(''),[cancelRequested,setCancelRequested]=useState(false);
 const running=job?.state==='running'||job?.state==='publishing';
 useEffect(()=>{
  if(!expanded)return;const ctrl=new AbortController();
  getJson<{datasets:Dataset[];latest:Job|null;staged:Staged[]}>(base,ctrl.signal).then(data=>{if(!ctrl.signal.aborted){setItems(data.datasets);setStaged(data.staged);setSelected(old=>data.datasets.some(d=>d.id===old)?old:data.latest?.dataset_id??data.datasets[0]?.id??'');setJob(data.latest);setError('');}}).catch(()=>{if(!ctrl.signal.aborted)setError(msg('Каталог недоступен.','Catalog unavailable.'));});
  return()=>ctrl.abort();
 },[base,expanded,ru]);
 useEffect(()=>{
  if(!job||!running)return;
  const ctrl=new AbortController();
  const timer=setTimeout(()=>getJson<Job>(base+'/'+encodeURIComponent(job.id),ctrl.signal).then(next=>{if(!ctrl.signal.aborted){setJob(next);setError('');if(next.state!=='running')setCancelRequested(false);}}).catch(()=>{if(!ctrl.signal.aborted)setError(msg('Статус недоступен. Не запускайте повторно; обновите статус.','Status unavailable. Refresh before restarting.'));}),1000);
  return()=>{clearTimeout(timer);ctrl.abort();};
 },[base,job,running,ru]);
 const dataset=items.find(d=>d.id===selected);
 async function start(){
  if(!dataset||busy||running)return;setBusy(true);setError('');setCancelRequested(false);
  try{setJob(await postJson<Job>(base,{dataset_id:dataset.id}));}
  catch(e){setError(e instanceof Error&&e.message.includes('429')?msg('Уже выполняется загрузка.','A download is already running.'):msg('Не удалось начать загрузку.','Unable to start the download.'));}
  finally{setBusy(false);}
 }
 async function cancel(){if(!job||job.state!=='running')return;setCancelRequested(true);
  try{const r=await fetch(base+'/'+encodeURIComponent(job.id),{method:'DELETE'});if(!r.ok)throw Error();setJob(await r.json() as Job);}
  catch{setCancelRequested(false);setError(msg('Отмена не подтверждена сервером.','Cancellation was not confirmed.'));}
 }
 async function refresh(){if(!job)return;try{setJob(await getJson<Job>(base+'/'+encodeURIComponent(job.id)));setError('');}catch{setError(msg('Статус недоступен.','Status unavailable.'));}}
 const issues:Record<string,string>={checksum_failed:msg('Контрольная сумма не совпала. Повторите позже; файл не сохранён.','Checksum mismatch; retry later. No file was saved.'),provider_redirect_rejected:msg('Поставщик перенаправил загрузку на неподтверждённый адрес.','The provider redirected the download to an unverified address.'),provider_unavailable:msg('Источник не отвечает. Проверьте сеть сервера.','Provider unavailable. Check the server network.'),resource_limit:msg('Превышен лимит файла или места для загрузок.','File or staging quota exceeded.'),already_staged:msg('Этот снимок уже скачан либо недоступна запись на диск.','Extract is already staged or disk publication failed.'),invalid_dataset_or_storage:msg('Формат, данные или хранилище не прошли проверку.','Dataset format, contents or storage did not pass validation.')};
 const receipt=job?.result?.receipt;
 return <section className="data-card" aria-label={msg('Открытые онлайн-данные','Open online data')}>
  <div className="data-section-heading"><h2><Globe size={18}/> {msg('Открытые онлайн-данные','Open online data')}</h2></div>
  <details className="data-disclosure" open={expanded} onToggle={e=>setExpanded(e.currentTarget.open)}>
   <summary>{msg('Каталог источников и регионов','Sources and regions')}</summary>
   <div className="data-add-form">
    <label className="field">{msg('Набор данных','Dataset')}<select value={selected} disabled={busy||running||!items.length} onChange={e=>setSelected(e.target.value)}>
     {[...new Set(items.map(item=>item.provider))].map(provider=><optgroup key={provider} label={provider}>{items.filter(d=>d.provider===provider).map(d=><option key={d.id} value={d.id}>{ru?d.title_ru:d.title_en}</option>)}</optgroup>)}
    </select></label>
    {dataset&&<div className="small muted">
     <p>{dataset.kind==='osm_pbf'?'OSM PBF':dataset.kind==='raster_zip'?'GeoTIFF · 4096 × 2048':'GeoJSON'} · {msg('Лимит','Limit')} {mib(dataset.limit_bytes)} · <a href={dataset.license_url} target="_blank" rel="noreferrer">{dataset.license}</a></p>
     <p>{dataset.attribution} · <a href={dataset.source_url} target="_blank" rel="noreferrer">{msg('Страница источника','Source page')}</a> · <a href={dataset.url} target="_blank" rel="noreferrer">{msg('Файл','File')}</a></p>
     <p>{dataset.kind==='osm_pbf'?msg('Скачивание полного регионального PBF для существующего импорта PostGIS. Активные данные не изменяются автоматически.','Download the regional OSM extract for the existing PostGIS importer. Active data is not automatically replaced.'):dataset.kind==='raster_zip'?msg('Геопривязанный обзорный растр автоматически преобразуется в GeoTIFF 4096 × 2048. Это визуальная подложка, не цифровая модель высот.','Georeferenced overview automatically converted to 4096 × 2048 GeoTIFF. Visual backdrop, not an elevation model.'):msg('После проверки данные появятся в библиотеке проекта, затем их можно подключить к карте.','After verification, the dataset appears in the project library and can be added to the map.')}</p>
    </div>}
    <StudioButton className="secondary wide" type="button" data-tool-help="online" disabled={!dataset||busy||running} onClick={()=>void start()}><Download size={16}/> {msg('Скачать в проект','Download to project')}</StudioButton>
    {running&&<div role="status" className="small muted">
     {cancelRequested?msg('Отменяем…','Cancelling…'):job?.state==='publishing'?msg('Проверено, сохраняем…','Verified, publishing…'):job?.stage==='convert'?msg('Подготавливаем обзорный GeoTIFF…','Preparing overview GeoTIFF…'):msg('Загружаем…','Downloading…')}
     {job?.bytes!==undefined&&<> · {mib(job.bytes)}{job.total_bytes!=null&&' / '+mib(job.total_bytes)}</>}
     <progress style={{width:'100%'}} value={job?.total_bytes!=null?job.bytes:undefined} max={job?.total_bytes??undefined}/>
     {job?.state==='running'&&<StudioButton type="button" className="secondary" disabled={cancelRequested} onClick={()=>void cancel()}>{msg('Отменить','Cancel')}</StudioButton>}
    </div>}
    {job?.state==='cancelled'&&<p role="status" className="small muted">{msg('Загрузка отменена, неполный файл не сохранён.','Cancelled; partial file was not saved.')}</p>}
    {job?.state==='failed'&&<p role="alert" className="notice warning">{issues[job.error_code??'']??msg('Не удалось скачать данные.','Download failed.')}</p>}
    {job?.state==='complete'&&receipt&&<div role="status" className="small">
     <p>{msg('Загрузка завершена','Download complete')} · {mib(receipt.kind==='asset'?receipt.asset.size_bytes:receipt.size_bytes)} · {job.result?.checksum_verified?msg('Контрольная сумма проверена','Checksum verified'):msg('SHA-256 рассчитан','SHA-256 calculated')}</p>
     {receipt.kind==='asset'?<StudioButton className="secondary" type="button" onClick={()=>onReady(receipt.asset)}>{msg('Подключить файл к проекту','Select file for project')}</StudioButton>:<>
      <p>{msg('PBF сохранён относительно папки проектов сервера. Для импорта укажите путь к этому файлу в OSM_PBF и сумму в OSM_SHA256 (см. examples/README.md), затем запустите явный региональный импорт.','PBF saved relative to the project root on the server. Set OSM_PBF to this file and OSM_SHA256 to the checksum (see examples/README.md), then run the explicit regional import.')}</p>
      <code style={{overflowWrap:'anywhere'}}>{receipt.path}</code>
     </>}
     <details><summary>{msg('SHA-256 источника','Source SHA-256')}</summary><code style={{overflowWrap:'anywhere'}}>{job.result?.sha256}</code></details>
    </div>}
    {error&&<p role="alert" className="notice warning">{error}{running&&<StudioButton type="button" className="secondary" onClick={()=>void refresh()}>{msg('Обновить статус','Refresh status')}</StudioButton>}</p>}
    {staged.length>0&&<details><summary>{msg('Ранее скачанные PBF','Previously downloaded PBF')} · {staged.length}</summary>{staged.filter(v=>receipt?.kind!=='osm_pbf'||receipt.path!==v.path).map(v=><div key={v.path} className="small muted"><p>{items.find(d=>d.id===v.dataset_id)?.[ru?'title_ru':'title_en']??v.dataset_id} · {mib(v.size_bytes)}</p><code style={{overflowWrap:'anywhere'}}>{v.path}</code><details><summary>OSM_SHA256</summary><code style={{overflowWrap:'anywhere'}}>{v.sha256}</code></details></div>)}<p className="small muted">{msg('Контрольная сумма из имени файла будет перепроверена импортером.','The importer rechecks the checksum from the file name.')}</p></details>}
    <p className="small muted">{msg('PDF: обычный документ не является геоданными. Геопривязанный GeoPDF сперва преобразуйте в GeoTIFF.','Ordinary PDF is not geodata. Convert georeferenced GeoPDF to GeoTIFF first.')}</p>
   </div>
  </details>
 </section>;
}
