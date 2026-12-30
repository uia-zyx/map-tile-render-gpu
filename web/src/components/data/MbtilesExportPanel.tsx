import {useEffect,useState} from 'react';
import {Database,Download,Square} from 'lucide-react';
import {useTranslation} from '../../i18n';
import type {Bounds} from '../../domain/types';

const LAT=85.0511287798066;
const WORLD:Bounds=[-180,-LAT,180,LAT];
const GIB=1024**3;
type Profile={omitted_layers:string[];vector_layers:{id:string}[];map:string;data_revision:string;native_lossless:false;maplibre_style_compatible:boolean;converted_original_groups?:string[]};
type Plan={total:number;profile:Profile};
type Job={id?:string;state:'idle'|'running'|'publishing'|'complete'|'failed'|'cancelled';done?:number;total?:number;bytes?:number;profile?:Profile;file?:string;phase?:string;current_tile?:[number,number,number]|null;tile_limit?:number;max_bytes?:number;tegola?:{available:boolean;maxzoom?:number;style_revision?:string}};
export function MbtilesExportPanel({prefix,revision,disabled,directSql,bounds,layerTitles}:{prefix:string;revision:string|null;disabled:boolean;directSql?:boolean;bounds:Bounds|null;layerTitles:Record<string,string>}){
 const {language}=useTranslation(),ru=language==='ru',msg=(r:string,e:string)=>ru?r:e;
 const [extent,setExtent]=useState<string[]>(['','','','']),[min,setMin]=useState(0),[max,setMax]=useState(14),[gib,setGib]=useState(2),[subset,setSubset]=useState(false),[busy,setBusy]=useState(false),[error,setError]=useState(''),[job,setJob]=useState<Job>({state:'idle'}),[plan,setPlan]=useState<Plan|null>(null);
 const endpoint=prefix+'/mbtiles/export',running=job.state==='running'||job.state==='publishing',cap=job.tegola?.maxzoom??22;
 const coords=extent.map(Number),validExtent=extent.every(s=>s.trim()!=='')&&coords.every(Number.isFinite)&&coords[0]>=-180&&coords[2]<=180&&coords[0]<coords[2]&&coords[1]>=-LAT&&coords[3]<=LAT&&coords[1]<coords[3];
 const ready=!!revision&&job.tegola?.available===true&&job.tegola.style_revision===revision;
 const valid=validExtent&&Number.isInteger(min)&&Number.isInteger(max)&&min>=0&&min<=max&&max<=cap&&Number.isFinite(gib)&&gib>=1/1024&&gib<=8;
 const request={revision,bounds:coords,minzoom:min,maxzoom:max,max_bytes:Math.floor(gib*GIB),allow_portable_subset:subset};
 useEffect(()=>{setPlan(null);},[revision,extent,min,max,gib,subset]);
 useEffect(()=>{if(job.tegola?.maxzoom!==undefined)setMax(old=>Math.min(old,job.tegola!.maxzoom!));},[job.tegola?.maxzoom]);
 useEffect(()=>{
  let stopped=false;let timer:ReturnType<typeof setTimeout>;
  const poll=async()=>{try{const res=await fetch(endpoint,{cache:'no-store'});if(!res.ok)throw Error();const status=await res.json() as Job;if(!stopped){setJob(status);timer=setTimeout(poll,status.state==='running'||status.state==='publishing'?1200:5000);}}catch{if(!stopped){setError(msg('Статус MBTiles недоступен.','MBTiles status is unavailable.'));timer=setTimeout(poll,5000);}}};
  void poll();return()=>{stopped=true;clearTimeout(timer);};
 },[endpoint,ru]);
 async function action(kind:'plan'|'start'|'cancel'){
  if(busy)return;setBusy(true);setError('');
  try{
   const url=kind==='plan'?endpoint+'/plan':kind==='cancel'?endpoint+'/cancel':endpoint;
   const res=await fetch(url,{method:'POST',headers:{'Content-Type':'application/json'},body:kind==='cancel'?undefined:JSON.stringify(request)});
   const value=await res.json();
   if(!res.ok)throw Error(ru?'Операция недоступна. Проверьте поколение Tegola, область, масштаб, размер и совместимость источников.':(typeof value?.error==='string'?value.error:'Operation unavailable. Check Tegola generation, extent, zoom, storage and source compatibility.'));
   if(kind==='plan')setPlan(value as Plan);
   else{setJob(old=>({...old,...value}));if(kind==='start')setPlan(null);}
  }catch(e){setError(e instanceof Error?e.message:msg('Операция недоступна.','Operation unavailable.'));}
  finally{setBusy(false);}
 }
 function chooseExtent(next:Bounds){setExtent(next.map(n=>String(n)));}
 const locked=running||busy||disabled;
 return <section className="data-card data-vector-snapshot">
   <h2><Database size={18}/> MBTiles · {msg('Векторные тайлы','Vector tiles')}</h2>
   <p className="small muted">{msg('Автоматически сформировать стандартный PBF-архив выбранной области и физических зумов из кэша Tegola. Его можно подключить к другому экземпляру без PostgreSQL. Это не точная копия исходной геометрии, растров или полного стиля.','Automatically build a standard PBF archive of the selected extent and physical zooms from Tegola. Mount it in another instance without PostgreSQL. It is not a lossless copy of original geometry, rasters or the full style.')}</p>
   {!ready&&<p className="small muted">{directSql?msg('Прямой SQL включён. Для нового MBTiles выберите кеш Tegola в настройках.','Direct SQL is enabled. Choose Tegola cache in Settings to create a new MBTiles.'):msg('Для экспорта требуется активное сохранённое поколение Tegola.','An active saved Tegola generation is required to export.')}</p>}
   <div className="source-tree-actions">
    <button className="secondary" type="button" disabled={locked||!bounds} onClick={()=>bounds&&chooseExtent([Math.max(-180,bounds[0]),Math.max(-LAT,bounds[1]),Math.min(180,bounds[2]),Math.min(LAT,bounds[3])])}>{msg('Область карты','Current map extent')}</button>
    <button className="secondary" type="button" disabled={locked} onClick={()=>chooseExtent(WORLD)}>{msg('Весь мир','Whole world')}</button>
   </div>
   <div className="snapshot-layer-list">{[msg('Запад','West'),msg('Юг','South'),msg('Восток','East'),msg('Север','North')].map((label,i)=><label className="field" key={i}>{label}<input type="number" step="any" value={extent[i]} disabled={locked} onChange={e=>setExtent(old=>old.map((v,k)=>k===i?e.target.value:v))}/></label>)}</div>
   <div className="snapshot-layer-list">
    <label className="field">{msg('Минимальный зум','Minimum zoom')}<input type="number" min={0} max={cap} value={min} disabled={locked} onChange={e=>setMin(Number(e.target.value))}/></label>
    <label className="field">{msg('Максимальный зум','Maximum zoom')}<input type="number" min={0} max={cap} value={max} disabled={locked} onChange={e=>setMax(Number(e.target.value))}/></label>
    <label className="field">{msg('Лимит архива, GiB','Archive limit, GiB')}<input type="number" min={1/1024} max={8} step="any" value={gib} disabled={locked} onChange={e=>setGib(Number(e.target.value))}/></label>
   </div>
   <label className="checkbox-row"><input type="checkbox" checked={subset} disabled={locked} onChange={e=>setSubset(e.target.checked)}/><span>{msg('Только готовые PBF-группы (без преобразования нативных геометрий)','Ready PBF groups only (skip conversion of native geometry)')}</span></label>
   <small className="muted">{msg('Зумы ограничены физической детализацией поколения; для больших областей уменьшайте максимальный зум.','Zooms are limited by the physical generation detail; reduce maximum zoom for large extents.')}{job.tile_limit&&<> · {msg('Лимит тайлов','Tile limit')}: {job.tile_limit.toLocaleString(language)}</>}</small>
   <div className="source-tree-actions"><button type="button" className="secondary" disabled={locked||!ready||!valid} onClick={()=>void action('plan')}>{msg('Проверить и рассчитать','Check and estimate')}</button>{job.state==='running'&&<button type="button" className="secondary" disabled={busy} onClick={()=>void action('cancel')}><Square size={14}/>{msg('Отменить','Cancel')}</button>}</div>
   {plan&&<div className="data-add-form"><strong>{plan.total.toLocaleString(language)} {msg('тайлов для проверки','tiles to process')} · {plan.profile.vector_layers.length} {msg('групп','groups')}</strong>
    {!!plan.profile.converted_original_groups?.length&&<p className="small muted">{msg('Преобразуются группы исходных геометрий:','Original geometry groups to convert:')} {plan.profile.converted_original_groups.length}</p>}
    {!!plan.profile.omitted_layers.length&&<p className="notice warning">{msg('Не включаются:','Excluded:')} {plan.profile.omitted_layers.map(id=>layerTitles[id]??id).join(', ')}</p>}
    <button className="primary" type="button" disabled={locked||!ready||!valid} onClick={()=>void action('start')}><Database size={16}/> {msg('Создать MBTiles','Create MBTiles')}</button>
   </div>}
   {job.state!=='idle'&&<div role="status" className="small muted">{({running:msg('Создание архива','Creating archive'),publishing:msg('Проверка и сохранение','Verifying and publishing'),complete:msg('Готово','Ready'),failed:msg('Ошибка. Неполная копия не опубликована.','Failed. Incomplete archive was not published.'),cancelled:msg('Отменено. Готовые исходные тайлы остаются в кэше.','Cancelled. Ready source tiles remain cached.'),idle:''})[job.state]} · {(job.done??0).toLocaleString(language)}/{(job.total??0).toLocaleString(language)} · {((job.bytes??0)/1024**2).toLocaleString(language,{maximumFractionDigits:1})} MiB
    {job.state==='failed'&&job.phase&&<p className="notice warning">{msg('Этап ошибки:','Failure stage:')} {({prepare:msg('Подготовка','Preparation'),source:msg('Исходные данные или конвертация','Source data or conversion'),write:msg('Запись и лимиты диска','Writing and disk limits'),validate:msg('Проверка архива','Archive validation'),publish:msg('Сохранение','Publishing')} as Record<string,string>)[job.phase]??job.phase}{job.current_tile&&' · '+job.current_tile.join('/')}</p>}
    {job.state==='complete'&&job.id&&<p><a className="secondary" href={endpoint+'/'+encodeURIComponent(job.id)} download="map.mbtiles"><Download size={16}/> {msg('Скачать MBTiles','Download MBTiles')}</a></p>}
   </div>}
   {error&&<p role="alert" className="notice warning">{error}</p>}
 </section>;
}
